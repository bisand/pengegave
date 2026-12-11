//! HTTP API. Giver routes need `Authorization: Bearer <device_id>.<secret>`;
//! recipient routes are public and keyed by the gift token.
//!
//! Every gift has one or more givers (`contribution`). A spleis is a gift with a
//! join token: other givers join with it until the deadline or until the gift is
//! opened. Each giver sees only their own amount; after opening everyone sees the total.

use std::{convert::Infallible, net::IpAddr};

use axum::{
    Json, Router,
    extract::{FromRequestParts, Path, State},
    http::{HeaderMap, StatusCode, header, request::Parts},
    response::{
        IntoResponse,
        sse::{Event, KeepAlive, Sse},
    },
    routing::{get, post, put},
};
use futures_util::{Stream, StreamExt, stream};
use serde::{Deserialize, Serialize};
use tokio_stream::wrappers::BroadcastStream;
use tower_governor::key_extractor::{KeyExtractor, SmartIpKeyExtractor};

use crate::{
    AppState, StatusEvent,
    error::{ApiError, ApiResult},
    notify::PushTarget,
    now, token,
};

const DAY: i64 = 24 * 60 * 60;
const MAX_LABEL: usize = 60;
const MAX_MESSAGE: usize = 500;
const MAX_NOK: i64 = 100_000;

pub fn router(limit: &crate::Limit, login: &crate::Limit) -> Router<AppState> {
    Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route("/api/push/key", get(push_key))
        .route("/api/logout", post(logout))
        .route("/api/gifts/{id}", get(get_gift).delete(cancel_gift))
        .route("/api/gifts/{id}/qr.svg", get(gift_qr))
        .route("/api/gifts/{id}/sent", post(mark_sent))
        .merge(
            Router::new()
                // Anything that creates rows or sends mail.
                .route("/api/devices", post(create_device))
                .route("/api/devices/me/push", put(set_push))
                .route("/api/login/verify", post(login_verify))
                .route("/api/gifts", post(create_gift).get(list_gifts))
                .route("/api/join/{join_token}", get(join_preview).post(join))
                .route("/api/g/{token}", get(public_gift))
                .route("/api/g/{token}/open", post(open_gift))
                .route("/api/g/{token}/events", get(gift_events))
                .route_layer(limit.clone()),
        )
        .merge(
            Router::new()
                .route("/api/login", post(login_start))
                .route_layer(login.clone()),
        )
}

// ---------- auth ----------

/// The web app keeps the bearer in this HttpOnly cookie; native apps send the header.
pub const DEVICE_COOKIE: &str = "pg_enhet";
/// Set by the iOS app (never by the server): its APNs device token, hex.
const APNS_COOKIE: &str = "apns";
/// Set by the Android app (never by the server): its FCM registration token.
const FCM_COOKIE: &str = "fcm";

/// The calling giver's device, from `Authorization: Bearer` or the device cookie.
pub struct Device {
    pub id: String,
    /// Owns the gifts. Shared by every device logged in with the same email.
    pub account_id: String,
    /// Logged in with an email code, as opposed to an anonymous device account.
    pub signed_in: bool,
}

impl FromRequestParts<AppState> for Device {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, ApiError> {
        authenticate(state, &parts.headers)
            .await?
            .ok_or(ApiError::Unauthorized)
    }
}

/// `None` when there are no credentials or they don't match a device.
pub async fn authenticate(s: &AppState, headers: &HeaderMap) -> ApiResult<Option<Device>> {
    let header = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "));
    let cookie = |name: &str| {
        headers
            .get_all(header::COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .flat_map(|v| v.split(';'))
            .find_map(|c| c.trim().strip_prefix(name)?.strip_prefix('='))
            .map(str::to_owned)
    };
    let Some((id, secret)) = header
        .map(str::to_owned)
        .or_else(|| cookie(DEVICE_COOKIE))
        .and_then(|b| b.split_once('.').map(|(a, b)| (a.to_owned(), b.to_owned())))
    else {
        return Ok(None);
    };
    let stored: Option<(String, String, bool)> = sqlx::query_as(
        "SELECT d.secret_hash, d.account_id, a.email_hash IS NOT NULL \
         FROM device d JOIN account a ON a.id = d.account_id WHERE d.id = $1",
    )
    .bind(&id)
    .fetch_optional(&s.db)
    .await?;
    let dev = stored
        .filter(|(hash, ..)| constant_eq(hash.as_bytes(), token::hash_secret(&secret).as_bytes()))
        .map(|(_, account_id, signed_in)| Device {
            id,
            account_id,
            signed_in,
        });
    let tokens = [
        (APNS_COOKIE, "apns_token", apns_token as fn(&str) -> bool),
        (FCM_COOKIE, "fcm_token", fcm_token),
    ];
    for (name, column, valid) in tokens {
        let (Some(dev), Some(t)) = (&dev, cookie(name).filter(|t| valid(t))) else {
            continue;
        };
        // The token follows the phone: off any other device row (an earlier login), onto this one.
        sqlx::query(&format!(
            "WITH off AS (UPDATE device SET {column} = NULL WHERE {column} = $1 AND id <> $2) \
             UPDATE device SET {column} = $1 WHERE id = $2 AND {column} IS DISTINCT FROM $1"
        ))
        .bind(t)
        .bind(&dev.id)
        .execute(&s.db)
        .await?;
    }
    Ok(dev)
}

/// APNs device tokens are 32 bytes today; Apple says to expect them to grow.
fn apns_token(t: &str) -> bool {
    (64..=200).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_hexdigit())
}

/// FCM registration tokens: about 160 characters today, of `[A-Za-z0-9_:-]`.
fn fcm_token(t: &str) -> bool {
    (32..=4096).contains(&t.len())
        && t.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_:-".contains(&b))
}

pub(crate) fn constant_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

// ---------- validation ----------

fn check_label<'a>(s: &'a str, err: &'static str) -> ApiResult<&'a str> {
    let s = s.trim();
    // No control characters: a name ends up in mail subjects and on one line of the card.
    if s.is_empty() || s.chars().count() > MAX_LABEL || s.chars().any(char::is_control) {
        return Err(ApiError::BadRequest(err));
    }
    Ok(s)
}

fn check_amount(amount: i64, min: Option<i64>, max: Option<i64>) -> ApiResult<()> {
    if !(min.unwrap_or(1)..=max.unwrap_or(MAX_NOK)).contains(&amount) {
        return Err(ApiError::BadRequest(
            "amount_nok is outside the allowed range",
        ));
    }
    Ok(())
}

// ---------- devices ----------

#[derive(Serialize)]
pub struct NewDevice {
    pub device_id: String,
    /// Shown once. The client stores `"{device_id}.{secret}"` as its bearer token.
    pub bearer: String,
}

/// A device with an anonymous account of its own.
pub async fn new_device(s: &AppState) -> ApiResult<(NewDevice, Device)> {
    let id = uuid::Uuid::now_v7().to_string();
    let secret = token::device_secret();
    let mut tx = s.db.begin().await?;
    let account_id = new_account(&mut tx).await?;
    sqlx::query(
        "INSERT INTO device (id, account_id, secret_hash, created_at) VALUES ($1, $2, $3, $4)",
    )
    .bind(&id)
    .bind(&account_id)
    .bind(token::hash_secret(&secret))
    .bind(now())
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    let dev = Device {
        id: id.clone(),
        account_id,
        signed_in: false,
    };
    Ok((
        NewDevice {
            bearer: format!("{id}.{secret}"),
            device_id: id,
        },
        dev,
    ))
}

pub(crate) async fn new_account(tx: &mut sqlx::PgConnection) -> ApiResult<String> {
    let id = uuid::Uuid::now_v7().to_string();
    sqlx::query("INSERT INTO account (id, created_at) VALUES ($1, $2)")
        .bind(&id)
        .bind(now())
        .execute(tx)
        .await?;
    Ok(id)
}

async fn create_device(State(s): State<AppState>) -> ApiResult<impl IntoResponse> {
    Ok((StatusCode::CREATED, Json(new_device(&s).await?.0)))
}

/// The browser's own `PushSubscription.toJSON()` shape.
#[derive(Deserialize)]
struct PushSubscription {
    endpoint: String,
    keys: PushKeys,
}

#[derive(Deserialize)]
struct PushKeys {
    p256dh: String,
    auth: String,
}

async fn set_push(
    State(s): State<AppState>,
    dev: Device,
    Json(sub): Json<PushSubscription>,
) -> ApiResult<StatusCode> {
    if !push_service(&sub.endpoint) || sub.keys.p256dh.len() > 200 || sub.keys.auth.len() > 100 {
        return Err(ApiError::BadRequest("not a push subscription"));
    }
    sqlx::query(
        "UPDATE device SET push_endpoint = $1, push_p256dh = $2, push_auth = $3 WHERE id = $4",
    )
    .bind(sub.endpoint)
    .bind(sub.keys.p256dh)
    .bind(sub.keys.auth)
    .bind(dev.id)
    .execute(&s.db)
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Only the browsers' push services: the server POSTs to this URL, so anything else
/// would let a client aim it at internal addresses.
fn push_service(endpoint: &str) -> bool {
    const HOSTS: [&str; 4] = [
        "fcm.googleapis.com",
        ".push.apple.com",
        ".push.services.mozilla.com",
        ".notify.windows.com",
    ];
    let Ok(url) = reqwest::Url::parse(endpoint) else {
        return false;
    };
    let host = url.host_str().unwrap_or("");
    endpoint.len() <= 1024
        && url.scheme() == "https"
        && url.port().is_none()
        && HOSTS
            .iter()
            .any(|h| host == h.trim_start_matches('.') || (h.starts_with('.') && host.ends_with(h)))
}

/// The VAPID public key (base64url) the client passes to `pushManager.subscribe`.
async fn push_key(State(s): State<AppState>) -> ApiResult<String> {
    s.notifier.public_key().ok_or(ApiError::NotFound)
}

// ---------- login ----------

#[derive(Deserialize)]
struct LoginStart {
    email: String,
}

async fn login_start(
    State(s): State<AppState>,
    dev: Device,
    Json(l): Json<LoginStart>,
) -> ApiResult<StatusCode> {
    crate::login::start(&s, &dev, &l.email).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct LoginVerify {
    code: String,
}

async fn login_verify(
    State(s): State<AppState>,
    dev: Device,
    Json(l): Json<LoginVerify>,
) -> ApiResult<StatusCode> {
    crate::login::verify(&s, &dev, &l.code).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn logout(State(s): State<AppState>, dev: Device) -> ApiResult<StatusCode> {
    crate::login::logout(&s, &dev).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------- gifts (givers) ----------

/// A gift as one giver sees it.
#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct GiftView {
    pub id: String,
    pub recipient_label: String,
    pub message: Option<String>,
    pub theme: String,
    pub wrapping: String,
    pub unlock_at: Option<i64>,
    pub status: String,
    pub opened_at: Option<i64>,
    pub sent_at: Option<i64>,
    pub created_at: i64,
    pub is_organizer: bool,
    pub from_label: String,
    pub my_amount_nok: i64,
    pub my_sent_at: Option<i64>,
    /// When this giver moved it to their archive.
    pub my_archived_at: Option<i64>,
    pub givers: i64,
    /// Only once the gift is opened. Nobody ever sees another giver's share.
    pub total_nok: Option<i64>,
    /// Organizer only: the recipient's token and URL, and the spleis join URL.
    pub token: Option<String>,
    pub url: Option<String>,
    pub join_url: Option<String>,
    pub min_nok: Option<i64>,
    pub max_nok: Option<i64>,
    pub join_deadline: Option<i64>,
}

/// $1 = device id, $2 = base URL.
const VIEW: &str = "SELECT g.id, g.recipient_label, g.message, g.theme, g.wrapping, g.unlock_at, \
     g.status, g.opened_at, g.sent_at, g.created_at, g.account_id = c.account_id AS is_organizer, \
     c.from_label, c.amount_nok AS my_amount_nok, c.sent_at AS my_sent_at, \
     c.archived_at AS my_archived_at, \
     (SELECT COUNT(*) FROM contribution x WHERE x.gift_id = g.id) AS givers, \
     CASE WHEN g.status IN ('opened', 'sent') THEN \
       (SELECT SUM(x.amount_nok)::BIGINT FROM contribution x WHERE x.gift_id = g.id) END AS total_nok, \
     CASE WHEN g.account_id = c.account_id THEN g.token END AS token, \
     CASE WHEN g.account_id = c.account_id THEN $2 || '/g/' || g.token END AS url, \
     CASE WHEN g.account_id = c.account_id THEN $2 || '/app/join/' || g.join_token END AS join_url, \
     g.min_nok, g.max_nok, g.join_deadline \
     FROM gift g JOIN contribution c ON c.gift_id = g.id AND c.account_id = $1";

pub async fn view(s: &AppState, dev: &Device, id: &str) -> ApiResult<GiftView> {
    sqlx::query_as(&format!("{VIEW} WHERE g.id = $3"))
        .bind(&dev.account_id)
        .bind(&s.base_url)
        .bind(id)
        .fetch_optional(&s.db)
        .await?
        .ok_or(ApiError::NotFound)
}

#[derive(Deserialize)]
pub struct NewGift {
    pub recipient_label: String,
    /// Shown to the recipient, e.g. "Ola og Kari".
    pub from_label: String,
    /// The organizer's own share.
    pub amount_nok: i64,
    pub message: Option<String>,
    pub theme: String,
    #[serde(default = "default_wrapping")]
    pub wrapping: String,
    pub unlock_at: Option<i64>,
    /// Present to let others join.
    pub spleis: Option<Spleis>,
}

fn default_wrapping() -> String {
    crate::design::PAPERS[0].key.into()
}

#[derive(Deserialize)]
pub struct Spleis {
    pub min_nok: Option<i64>,
    pub max_nok: Option<i64>,
    pub deadline: Option<i64>,
}

async fn create_gift(
    State(s): State<AppState>,
    dev: Device,
    Json(g): Json<NewGift>,
) -> ApiResult<impl IntoResponse> {
    Ok((StatusCode::CREATED, Json(create(&s, &dev, g).await?)))
}

pub async fn create(s: &AppState, dev: &Device, g: NewGift) -> ApiResult<GiftView> {
    let label = check_label(
        &g.recipient_label,
        "recipient_label must be 1-60 characters",
    )?;
    let from = check_label(&g.from_label, "from_label must be 1-60 characters")?;
    if g.message
        .as_deref()
        .is_some_and(|m| m.chars().count() > MAX_MESSAGE)
    {
        return Err(ApiError::BadRequest("message is too long"));
    }
    check_design(&g.theme, &g.wrapping)?;
    let t = now();
    let (min, max, deadline) = match &g.spleis {
        Some(sp) => {
            for v in [sp.min_nok, sp.max_nok].into_iter().flatten() {
                check_amount(v, None, None)?;
            }
            if sp.min_nok.zip(sp.max_nok).is_some_and(|(a, b)| a > b) {
                return Err(ApiError::BadRequest("min_nok is above max_nok"));
            }
            if sp.deadline.is_some_and(|d| d <= t) {
                return Err(ApiError::BadRequest("deadline is in the past"));
            }
            (sp.min_nok, sp.max_nok, sp.deadline)
        }
        None => (None, None, None),
    };
    check_amount(g.amount_nok, min, max)?;

    let id = uuid::Uuid::now_v7().to_string();
    let mut tx = s.db.begin().await?;
    sqlx::query(
        "INSERT INTO gift (id, token, account_id, recipient_label, message, theme, wrapping, \
         unlock_at, status, created_at, purge_after, join_token, min_nok, max_nok, join_deadline) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, 'created', $9, $10, $11, $12, $13, $14)",
    )
    .bind(&id)
    .bind(token::gift_token())
    .bind(&dev.account_id)
    .bind(label)
    .bind(&g.message)
    .bind(&g.theme)
    .bind(&g.wrapping)
    .bind(g.unlock_at)
    .bind(t)
    .bind(t + 365 * DAY)
    .bind(g.spleis.is_some().then(token::gift_token))
    .bind(min)
    .bind(max)
    .bind(deadline)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO contribution (gift_id, account_id, from_label, amount_nok, created_at) \
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(&id)
    .bind(&dev.account_id)
    .bind(from)
    .bind(g.amount_nok)
    .bind(t)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    view(s, dev, &id).await
}

/// Every gift this device organizes or has joined.
async fn list_gifts(State(s): State<AppState>, dev: Device) -> ApiResult<Json<Vec<GiftView>>> {
    Ok(Json(list(&s, &dev, Shelf::All).await?))
}

/// Which of a giver's gifts to list.
#[derive(Clone, Copy, PartialEq)]
pub enum Shelf {
    All,
    Active,
    Archive,
    Cancelled,
}

pub async fn list(s: &AppState, dev: &Device, shelf: Shelf) -> ApiResult<Vec<GiftView>> {
    let filter = match shelf {
        Shelf::All => "ORDER BY g.created_at DESC",
        Shelf::Active => {
            "WHERE g.status <> 'cancelled' AND c.archived_at IS NULL ORDER BY g.created_at DESC"
        }
        Shelf::Archive => "WHERE c.archived_at IS NOT NULL ORDER BY g.sent_at DESC",
        Shelf::Cancelled => "WHERE g.status = 'cancelled' ORDER BY g.created_at DESC",
    };
    // shortcut: newest 200 only, add paging when a device has more.
    Ok(sqlx::query_as(&format!("{VIEW} {filter} LIMIT 200"))
        .bind(&dev.account_id)
        .bind(&s.base_url)
        .fetch_all(&s.db)
        .await?)
}

async fn get_gift(
    State(s): State<AppState>,
    dev: Device,
    Path(id): Path<String>,
) -> ApiResult<Json<GiftView>> {
    Ok(Json(view(&s, &dev, &id).await?))
}

async fn gift_qr(
    State(s): State<AppState>,
    dev: Device,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    let url = view(&s, &dev, &id).await?.url.ok_or(ApiError::NotFound)?;
    let code = qrcode::QrCode::with_error_correction_level(url.as_bytes(), qrcode::EcLevel::M)
        .map_err(|_| ApiError::BadRequest("could not encode QR"))?;
    let svg = code
        .render::<qrcode::render::svg::Color>()
        .min_dimensions(256, 256)
        .build();
    Ok(([(header::CONTENT_TYPE, "image/svg+xml")], svg))
}

/// Marks the caller's own share as sent. The gift becomes `sent` when every share is.
/// In a spleis this waits until the gift is opened, because the total is fixed only then.
async fn mark_sent(
    State(s): State<AppState>,
    dev: Device,
    Path(id): Path<String>,
) -> ApiResult<Json<GiftView>> {
    Ok(Json(send_share(&s, &dev, &id).await?))
}

pub async fn send_share(s: &AppState, dev: &Device, id: &str) -> ApiResult<GiftView> {
    let t = now();
    let done = sqlx::query(
        "UPDATE contribution c SET sent_at = $1 FROM gift g \
         WHERE c.gift_id = $2 AND c.account_id = $3 AND c.sent_at IS NULL AND g.id = c.gift_id \
         AND (g.status = 'opened' OR (g.status = 'created' AND g.join_token IS NULL))",
    )
    .bind(t)
    .bind(id)
    .bind(&dev.account_id)
    .execute(&s.db)
    .await?;
    if done.rows_affected() == 0 {
        let v = view(s, dev, id).await?;
        return match (v.my_sent_at, v.status.as_str()) {
            (Some(_), _) => Ok(v),
            (None, "cancelled") => Err(ApiError::Conflict("gift is cancelled")),
            _ => Err(ApiError::Conflict("the spleis is not opened yet")),
        };
    }
    let all_sent: Option<String> = sqlx::query_scalar(
        "UPDATE gift SET status = 'sent', sent_at = $1 \
         WHERE id = $2 AND status IN ('created', 'opened') \
         AND NOT EXISTS (SELECT 1 FROM contribution WHERE gift_id = $2 AND sent_at IS NULL) \
         RETURNING token",
    )
    .bind(t)
    .bind(id)
    .fetch_optional(&s.db)
    .await?;
    if let Some(tok) = all_sent {
        s.publish(&tok, "sent").await?;
    }
    view(s, dev, id).await
}

/// Organizer only.
async fn cancel_gift(
    State(s): State<AppState>,
    dev: Device,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    cancel(&s, &dev, &id).await?;
    Ok(StatusCode::NO_CONTENT)
}

fn check_design(theme: &str, wrapping: &str) -> ApiResult<()> {
    if crate::design::occasion(theme).is_none() {
        return Err(ApiError::BadRequest("unknown theme"));
    }
    if crate::design::paper(wrapping).is_none() {
        return Err(ApiError::BadRequest("unknown wrapping"));
    }
    Ok(())
}

/// Occasion and paper can change until the gift is opened, so a reprinted card and
/// the unwrapping always match.
pub async fn set_design(
    s: &AppState,
    dev: &Device,
    id: &str,
    theme: &str,
    wrapping: &str,
) -> ApiResult<()> {
    check_design(theme, wrapping)?;
    let done = sqlx::query(
        "UPDATE gift SET theme = $3, wrapping = $4 \
         WHERE id = $1 AND account_id = $2 AND status = 'created'",
    )
    .bind(id)
    .bind(&dev.account_id)
    .bind(theme)
    .bind(wrapping)
    .execute(&s.db)
    .await?;
    if done.rows_affected() == 0 {
        if !view(s, dev, id).await?.is_organizer {
            return Err(ApiError::NotFound);
        }
        return Err(ApiError::Conflict("gift is already opened"));
    }
    Ok(())
}

pub async fn cancel(s: &AppState, dev: &Device, id: &str) -> ApiResult<()> {
    let done = sqlx::query(
        "UPDATE gift SET status = 'cancelled', purge_after = $3 \
         WHERE id = $1 AND account_id = $2 AND status IN ('created', 'opened')",
    )
    .bind(id)
    .bind(&dev.account_id)
    .bind(crate::now() + 30 * DAY)
    .execute(&s.db)
    .await?;
    if done.rows_affected() == 0 {
        if !view(s, dev, id).await?.is_organizer {
            return Err(ApiError::NotFound);
        }
        return Err(ApiError::Conflict("gift is already sent or cancelled"));
    }
    Ok(())
}

/// Moves a sent gift to the caller's archive. Archiving twice is fine.
pub async fn archive(s: &AppState, dev: &Device, id: &str) -> ApiResult<()> {
    sqlx::query(
        "UPDATE contribution c SET archived_at = $3 FROM gift g \
         WHERE c.gift_id = $1 AND c.account_id = $2 AND g.id = c.gift_id \
         AND g.status = 'sent' AND c.archived_at IS NULL",
    )
    .bind(id)
    .bind(&dev.account_id)
    .bind(now())
    .execute(&s.db)
    .await?;
    let v = view(s, dev, id).await?;
    if v.my_archived_at.is_none() {
        return Err(ApiError::Conflict("only sent gifts can be archived"));
    }
    Ok(())
}

/// Deletes a cancelled gift, or the caller's share of an archived one. A cancelled gift
/// goes entirely when its organizer deletes it; otherwise the gift goes with its last share.
pub async fn delete(s: &AppState, dev: &Device, id: &str) -> ApiResult<()> {
    let v = view(s, dev, id).await?;
    let mut tx = s.db.begin().await?;
    if v.status == "cancelled" && v.is_organizer {
        sqlx::query("DELETE FROM gift WHERE id = $1 AND account_id = $2 AND status = 'cancelled'")
            .bind(id)
            .bind(&dev.account_id)
            .execute(&mut *tx)
            .await?;
    } else {
        let done = sqlx::query(
            "DELETE FROM contribution c USING gift g \
             WHERE c.gift_id = $1 AND c.account_id = $2 AND g.id = c.gift_id \
             AND (g.status = 'cancelled' OR c.archived_at IS NOT NULL)",
        )
        .bind(id)
        .bind(&dev.account_id)
        .execute(&mut *tx)
        .await?;
        if done.rows_affected() == 0 {
            return Err(ApiError::Conflict("archive or cancel the gift first"));
        }
        sqlx::query(
            "DELETE FROM gift WHERE id = $1 \
             AND NOT EXISTS (SELECT 1 FROM contribution WHERE gift_id = $1)",
        )
        .bind(id)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Days after sending before a gift moves to the archive by itself; `None` = never.
pub async fn archive_after(s: &AppState, dev: &Device) -> ApiResult<Option<i32>> {
    Ok(
        sqlx::query_scalar("SELECT archive_after_days FROM account WHERE id = $1")
            .bind(&dev.account_id)
            .fetch_one(&s.db)
            .await?,
    )
}

pub async fn set_archive_after(s: &AppState, dev: &Device, days: Option<i32>) -> ApiResult<()> {
    if days.is_some_and(|d| !(1..=3650).contains(&d)) {
        return Err(ApiError::BadRequest("days must be 1 to 3650"));
    }
    sqlx::query("UPDATE account SET archive_after_days = $2 WHERE id = $1")
        .bind(&dev.account_id)
        .bind(days)
        .execute(&s.db)
        .await?;
    Ok(())
}

/// Deletes the account and everything it owns: its gifts (with every giver's share in
/// them), its shares in others' gifts, and every device logged in to it.
pub async fn delete_account(s: &AppState, dev: &Device) -> ApiResult<()> {
    let mut tx = s.db.begin().await?;
    for q in [
        "DELETE FROM gift WHERE account_id = $1",
        "DELETE FROM contribution WHERE account_id = $1",
        "DELETE FROM device WHERE account_id = $1",
        "DELETE FROM account WHERE id = $1",
    ] {
        sqlx::query(q)
            .bind(&dev.account_id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

// ---------- spleis ----------

/// What a would-be giver sees before joining. No amounts.
#[derive(Serialize, sqlx::FromRow)]
pub struct JoinPreview {
    pub recipient_label: String,
    pub organizer: String,
    pub theme: String,
    pub wrapping: String,
    pub min_nok: Option<i64>,
    pub max_nok: Option<i64>,
    pub join_deadline: Option<i64>,
    pub open: bool,
}

async fn join_preview(
    State(s): State<AppState>,
    Path(jt): Path<String>,
) -> ApiResult<Json<JoinPreview>> {
    Ok(Json(preview(&s, &jt).await?))
}

pub async fn preview(s: &AppState, jt: &str) -> ApiResult<JoinPreview> {
    sqlx::query_as(
        "SELECT g.recipient_label, c.from_label AS organizer, g.theme, g.wrapping, \
         g.min_nok, g.max_nok, g.join_deadline, \
         (g.status = 'created' AND (g.join_deadline IS NULL OR g.join_deadline > $2)) AS open \
         FROM gift g JOIN contribution c ON c.gift_id = g.id AND c.account_id = g.account_id \
         WHERE g.join_token = $1 AND g.status != 'cancelled'",
    )
    .bind(jt)
    .bind(now())
    .fetch_optional(&s.db)
    .await?
    .ok_or(ApiError::NotFound)
}

#[derive(Deserialize)]
pub struct Join {
    pub from_label: String,
    pub amount_nok: i64,
}

async fn join(
    State(s): State<AppState>,
    dev: Device,
    Path(jt): Path<String>,
    Json(j): Json<Join>,
) -> ApiResult<impl IntoResponse> {
    Ok((
        StatusCode::CREATED,
        Json(join_gift(&s, &dev, &jt, j).await?),
    ))
}

pub async fn join_gift(s: &AppState, dev: &Device, jt: &str, j: Join) -> ApiResult<GiftView> {
    let from = check_label(&j.from_label, "from_label must be 1-60 characters")?;
    let (id, min, max): (String, Option<i64>, Option<i64>) = sqlx::query_as(
        "SELECT id, min_nok, max_nok FROM gift WHERE join_token = $1 AND status != 'cancelled'",
    )
    .bind(jt)
    .fetch_optional(&s.db)
    .await?
    .ok_or(ApiError::NotFound)?;
    check_amount(j.amount_nok, min, max)?;
    // FOR SHARE waits for a concurrent open, so nobody joins a gift that is already opened.
    let done = sqlx::query(
        "INSERT INTO contribution (gift_id, account_id, from_label, amount_nok, created_at) \
         SELECT id, $2, $3, $4, $5 FROM gift WHERE id = $1 AND status = 'created' \
         AND (join_deadline IS NULL OR join_deadline > $5) FOR SHARE \
         ON CONFLICT DO NOTHING",
    )
    .bind(&id)
    .bind(&dev.account_id)
    .bind(from)
    .bind(j.amount_nok)
    .bind(now())
    .execute(&s.db)
    .await?;
    if done.rows_affected() == 0 {
        return Err(match view(s, dev, &id).await {
            Ok(_) => ApiError::Conflict("already joined"),
            Err(_) => ApiError::Conflict("the spleis is closed"),
        });
    }
    view(s, dev, &id).await
}

// ---------- recipient (public) ----------

/// What the recipient sees. Content (amount, givers, message) only once opened.
#[derive(Serialize, sqlx::FromRow)]
pub struct PublicGift {
    #[serde(skip)]
    pub id: String,
    pub recipient_label: String,
    pub amount_nok: i64,
    /// Giver names, e.g. ["Mormor", "Ola og Kari"].
    #[sqlx(skip)]
    pub from: Vec<String>,
    pub message: Option<String>,
    pub theme: String,
    pub wrapping: String,
    pub unlock_at: Option<i64>,
    pub status: String,
    #[serde(skip)]
    pub recipient_account_id: Option<String>,
}

impl PublicGift {
    pub fn locked_until(&self) -> Option<i64> {
        self.unlock_at.filter(|u| now() < *u)
    }
}

pub async fn find_public(s: &AppState, tok: &str) -> ApiResult<PublicGift> {
    let mut g: PublicGift = sqlx::query_as(
        "SELECT g.id, g.recipient_label, \
         (SELECT SUM(amount_nok)::BIGINT FROM contribution WHERE gift_id = g.id) AS amount_nok, \
         g.message, g.theme, g.wrapping, g.unlock_at, g.status, g.recipient_account_id \
         FROM gift g WHERE g.token = $1 AND g.status != 'cancelled'",
    )
    .bind(tok)
    .fetch_optional(&s.db)
    .await?
    .ok_or(ApiError::NotFound)?;
    if g.status == "created" {
        g.message = None;
        g.amount_nok = 0;
    } else {
        g.from = sqlx::query_scalar(
            "SELECT c.from_label FROM contribution c JOIN gift g ON g.id = c.gift_id \
             WHERE c.gift_id = $1 ORDER BY c.account_id = g.account_id DESC, c.created_at, c.from_label",
        )
        .bind(&g.id)
        .fetch_all(&s.db)
        .await?;
    }
    Ok(g)
}

/// A gift this account opened: what the recipient sees under Mottatt.
#[derive(sqlx::FromRow)]
pub struct ReceivedGift {
    pub token: String,
    pub wrapping: String,
    pub amount_nok: i64,
    /// Giver names, organizer first, as on the gift page.
    pub from: Vec<String>,
    pub opened_at: i64,
}

pub async fn received(s: &AppState, dev: &Device) -> ApiResult<Vec<ReceivedGift>> {
    Ok(sqlx::query_as(
        "SELECT g.token, g.wrapping, g.opened_at, \
         (SELECT SUM(amount_nok)::BIGINT FROM contribution WHERE gift_id = g.id) AS amount_nok, \
         ARRAY(SELECT c.from_label FROM contribution c WHERE c.gift_id = g.id \
               ORDER BY c.account_id = g.account_id DESC, c.created_at, c.from_label) AS \"from\" \
         FROM gift g WHERE g.recipient_account_id = $1 AND g.status IN ('opened', 'sent') \
         ORDER BY g.opened_at DESC",
    )
    .bind(&dev.account_id)
    .fetch_all(&s.db)
    .await?)
}

/// An opened gift belongs to whoever opened it: only that account and the givers may see
/// it again. Gifts opened before openers were recorded stay visible to the link.
pub async fn may_see(s: &AppState, g: &PublicGift, dev: Option<&Device>) -> ApiResult<bool> {
    let Some(owner) = g.recipient_account_id.as_deref() else {
        return Ok(true);
    };
    let Some(dev) = dev else { return Ok(false) };
    if dev.account_id == owner {
        return Ok(true);
    }
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM contribution WHERE gift_id = $1 AND account_id = $2)",
    )
    .bind(&g.id)
    .bind(&dev.account_id)
    .fetch_one(&s.db)
    .await?)
}

/// Idempotent: only the first call moves `created -> opened`, notifies every giver and
/// records `recipient` (the opener's account), so the gift is listed as received there.
pub async fn open(s: &AppState, tok: &str, recipient: Option<&str>) -> ApiResult<PublicGift> {
    let g = find_public(s, tok).await?;
    if let Some(u) = g.locked_until() {
        return Err(ApiError::Locked(u));
    }
    let opened = sqlx::query(
        "UPDATE gift SET status = 'opened', opened_at = $1, recipient_account_id = $3 \
         WHERE token = $2 AND status = 'created'",
    )
    .bind(now())
    .bind(tok)
    .bind(recipient)
    .execute(&s.db)
    .await?;
    if opened.rows_affected() == 1 {
        type Row = (
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
        );
        let targets: Vec<Row> = sqlx::query_as(
            "SELECT d.push_endpoint, d.push_p256dh, d.push_auth, d.apns_token, d.fcm_token \
             FROM contribution c JOIN device d ON d.account_id = c.account_id \
             WHERE c.gift_id = $1 AND (d.push_endpoint IS NOT NULL OR d.apns_token IS NOT NULL \
             OR d.fcm_token IS NOT NULL)",
        )
        .bind(&g.id)
        .fetch_all(&s.db)
        .await?;
        for (endpoint, p256dh, auth, apns, fcm) in targets {
            if let (Some(endpoint), Some(p256dh), Some(auth)) = (endpoint, p256dh, auth) {
                let web = PushTarget::Web {
                    endpoint,
                    p256dh,
                    auth,
                };
                s.notifier.gift_opened(&web, &g.id);
            }
            if let Some(token) = apns {
                s.notifier.gift_opened(&PushTarget::Apns(token), &g.id);
            }
            if let Some(token) = fcm {
                s.notifier.gift_opened(&PushTarget::Fcm(token), &g.id);
            }
        }
        s.publish(tok, "opened").await?;
    }
    find_public(s, tok).await
}

async fn public_gift(
    State(s): State<AppState>,
    headers: HeaderMap,
    Path(tok): Path<String>,
) -> ApiResult<Json<PublicGift>> {
    let g = find_public(&s, &tok).await?;
    let dev = authenticate(&s, &headers).await?;
    if !may_see(&s, &g, dev.as_ref()).await? {
        return Err(ApiError::Conflict("already opened by someone else"));
    }
    Ok(Json(g))
}

/// Needs a device, as the page does: the opener is recorded, and once someone has opened
/// the gift, only they and the givers see what is inside.
async fn open_gift(
    State(s): State<AppState>,
    dev: Device,
    Path(tok): Path<String>,
) -> ApiResult<Json<PublicGift>> {
    let g = open(&s, &tok, Some(&dev.account_id)).await?;
    if !may_see(&s, &g, Some(&dev)).await? {
        return Err(ApiError::Conflict("already opened by someone else"));
    }
    Ok(Json(g))
}

/// Open event streams one client IP may hold on a replica. Generous, because carrier NAT
/// puts many phones behind one address; it only stops one client from holding thousands.
const STREAMS_PER_IP: usize = 100;

/// One open event stream, counted against its IP until the stream is dropped.
struct StreamSlot {
    streams: std::sync::Arc<std::sync::Mutex<std::collections::HashMap<IpAddr, usize>>>,
    ip: IpAddr,
}

impl StreamSlot {
    fn take(s: &AppState, ip: IpAddr) -> ApiResult<Self> {
        let mut open = s.streams.lock().expect("stream counts");
        let n = open.entry(ip).or_default();
        if *n >= STREAMS_PER_IP {
            return Err(ApiError::TooMany("too many open event streams"));
        }
        *n += 1;
        Ok(Self {
            streams: s.streams.clone(),
            ip,
        })
    }
}

impl Drop for StreamSlot {
    fn drop(&mut self) {
        let mut open = self.streams.lock().expect("stream counts");
        if let Some(n) = open.get_mut(&self.ip) {
            *n -= 1;
            if *n == 0 {
                open.remove(&self.ip);
            }
        }
    }
}

/// SSE: the current status first, then every change for this gift.
async fn gift_events(
    State(s): State<AppState>,
    Path(tok): Path<String>,
    req: axum::extract::Request,
) -> ApiResult<Sse<impl Stream<Item = Result<Event, Infallible>>>> {
    // The same client address the rate limit uses; behind Traefik, the real client's.
    let ip = SmartIpKeyExtractor
        .extract(&req)
        .unwrap_or(IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED));
    let rx = s.events.subscribe();
    let current = find_public(&s, &tok).await?.status;
    let slot = StreamSlot::take(&s, ip)?;
    let first = stream::once(async move { Ok(Event::default().event("status").data(current)) });
    let changes = BroadcastStream::new(rx).filter_map(move |ev| {
        let _held = &slot; // the slot lives as long as the stream
        let tok = tok.clone();
        async move {
            match ev {
                Ok(StatusEvent { token, status }) if token == tok => {
                    Some(Ok(Event::default().event("status").data(status)))
                }
                _ => None,
            }
        }
    });
    let mut down = s.shutdown.subscribe();
    let stop = async move {
        let _ = down.wait_for(|d| *d).await;
    };
    Ok(Sse::new(first.chain(changes.take_until(Box::pin(stop)))).keep_alive(KeepAlive::default()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn event_streams_are_capped_per_ip() {
        let db = sqlx::PgPool::connect_lazy("postgres://unused").expect("lazy pool");
        let s = AppState::new(db, std::sync::Arc::new(crate::notify::LogNotifier), "");
        let (a, b): (IpAddr, IpAddr) = ([10, 0, 0, 1].into(), [10, 0, 0, 2].into());
        let mut held: Vec<_> = (0..STREAMS_PER_IP)
            .map(|_| StreamSlot::take(&s, a).expect("under the cap"))
            .collect();
        assert!(StreamSlot::take(&s, a).is_err());
        assert!(
            StreamSlot::take(&s, b).is_ok(),
            "other clients are not affected"
        );
        held.pop();
        assert!(
            StreamSlot::take(&s, a).is_ok(),
            "a closed stream frees its slot"
        );
        drop(held);
        assert!(s.streams.lock().unwrap().is_empty());
    }
}
