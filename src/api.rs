//! HTTP API. Giver routes need `Authorization: Bearer <device_id>.<secret>`;
//! recipient routes are public and keyed by the gift token.

use std::convert::Infallible;

use axum::{
    Json, Router,
    extract::{FromRequestParts, Path, State},
    http::{StatusCode, header, request::Parts},
    response::{
        IntoResponse,
        sse::{Event, KeepAlive, Sse},
    },
    routing::{get, post, put},
};
use futures_util::{Stream, StreamExt, stream};
use serde::{Deserialize, Serialize};
use tokio_stream::wrappers::BroadcastStream;

use crate::{
    AppState, StatusEvent,
    error::{ApiError, ApiResult},
    notify::PushTarget,
    now, token,
};

const DAY: i64 = 24 * 60 * 60;
const MAX_LABEL: usize = 60;
const MAX_MESSAGE: usize = 500;
const THEMES: &[&str] = &["jul", "bursdag", "bryllup", "konfirmasjon", "annet"];

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/devices", post(create_device))
        .route("/api/devices/me/push", put(set_push))
        .route("/api/gifts", post(create_gift).get(list_gifts))
        .route("/api/gifts/{id}", get(get_gift).delete(cancel_gift))
        .route("/api/gifts/{id}/qr.svg", get(gift_qr))
        .route("/api/gifts/{id}/sent", post(mark_sent))
        .route("/api/g/{token}", get(public_gift))
        .route("/api/g/{token}/open", post(open_gift))
        .route("/api/g/{token}/events", get(gift_events))
}

// ---------- auth ----------

/// The calling giver's device, from the bearer token.
pub struct Device {
    pub id: String,
}

impl FromRequestParts<AppState> for Device {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, ApiError> {
        let bearer = parts
            .headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .ok_or(ApiError::Unauthorized)?;
        let (id, secret) = bearer.split_once('.').ok_or(ApiError::Unauthorized)?;
        let stored: Option<String> =
            sqlx::query_scalar("SELECT secret_hash FROM device WHERE id = ?")
                .bind(id)
                .fetch_optional(&state.db)
                .await?;
        match stored {
            Some(hash) if constant_eq(hash.as_bytes(), token::hash_secret(secret).as_bytes()) => {
                Ok(Device { id: id.to_string() })
            }
            _ => Err(ApiError::Unauthorized),
        }
    }
}

fn constant_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

// ---------- devices ----------

#[derive(Serialize)]
struct NewDevice {
    device_id: String,
    /// Shown once. The client stores `"{device_id}.{secret}"` as its bearer token.
    bearer: String,
}

async fn create_device(State(s): State<AppState>) -> ApiResult<impl IntoResponse> {
    let id = uuid::Uuid::now_v7().to_string();
    let secret = token::device_secret();
    sqlx::query("INSERT INTO device (id, secret_hash, created_at) VALUES (?, ?, ?)")
        .bind(&id)
        .bind(token::hash_secret(&secret))
        .bind(now())
        .execute(&s.db)
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(NewDevice {
            bearer: format!("{id}.{secret}"),
            device_id: id,
        }),
    ))
}

#[derive(Deserialize)]
struct PushSubscription {
    endpoint: String,
    p256dh: String,
    auth: String,
}

async fn set_push(
    State(s): State<AppState>,
    dev: Device,
    Json(sub): Json<PushSubscription>,
) -> ApiResult<StatusCode> {
    if !sub.endpoint.starts_with("https://") {
        return Err(ApiError::BadRequest("endpoint must be https"));
    }
    sqlx::query("UPDATE device SET push_endpoint = ?, push_p256dh = ?, push_auth = ? WHERE id = ?")
        .bind(sub.endpoint)
        .bind(sub.p256dh)
        .bind(sub.auth)
        .bind(dev.id)
        .execute(&s.db)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------- gifts (giver) ----------

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct Gift {
    pub id: String,
    pub token: String,
    pub recipient_label: String,
    pub amount_nok: i64,
    pub message: Option<String>,
    pub theme: String,
    pub unlock_at: Option<i64>,
    pub status: String,
    pub opened_at: Option<i64>,
    pub sent_at: Option<i64>,
    pub created_at: i64,
}

const GIFT_COLS: &str = "id, token, recipient_label, amount_nok, message, theme, unlock_at, \
                         status, opened_at, sent_at, created_at";

#[derive(Deserialize)]
struct NewGift {
    recipient_label: String,
    amount_nok: i64,
    message: Option<String>,
    theme: String,
    unlock_at: Option<i64>,
}

#[derive(Serialize)]
struct CreatedGift {
    #[serde(flatten)]
    gift: Gift,
    url: String,
}

async fn create_gift(
    State(s): State<AppState>,
    dev: Device,
    Json(g): Json<NewGift>,
) -> ApiResult<impl IntoResponse> {
    let label = g.recipient_label.trim();
    if label.is_empty() || label.chars().count() > MAX_LABEL {
        return Err(ApiError::BadRequest(
            "recipient_label must be 1-60 characters",
        ));
    }
    if !(1..=100_000).contains(&g.amount_nok) {
        return Err(ApiError::BadRequest("amount_nok must be 1-100000"));
    }
    if g.message
        .as_deref()
        .is_some_and(|m| m.chars().count() > MAX_MESSAGE)
    {
        return Err(ApiError::BadRequest("message is too long"));
    }
    if !THEMES.contains(&g.theme.as_str()) {
        return Err(ApiError::BadRequest("unknown theme"));
    }
    let t = now();
    let id = uuid::Uuid::now_v7().to_string();
    let tok = token::gift_token();
    sqlx::query(
        "INSERT INTO gift (id, token, device_id, recipient_label, amount_nok, message, theme, \
         unlock_at, status, created_at, purge_after) VALUES (?, ?, ?, ?, ?, ?, ?, ?, 'created', ?, ?)",
    )
    .bind(&id)
    .bind(&tok)
    .bind(&dev.id)
    .bind(label)
    .bind(g.amount_nok)
    .bind(&g.message)
    .bind(&g.theme)
    .bind(g.unlock_at)
    .bind(t)
    .bind(t + 365 * DAY)
    .execute(&s.db)
    .await?;
    let gift = owned_gift(&s, &dev, &id).await?;
    let url = format!("{}/g/{}", s.base_url, gift.token);
    Ok((StatusCode::CREATED, Json(CreatedGift { gift, url })))
}

async fn owned_gift(s: &AppState, dev: &Device, id: &str) -> ApiResult<Gift> {
    sqlx::query_as(&format!(
        "SELECT {GIFT_COLS} FROM gift WHERE id = ? AND device_id = ?"
    ))
    .bind(id)
    .bind(&dev.id)
    .fetch_optional(&s.db)
    .await?
    .ok_or(ApiError::NotFound)
}

async fn list_gifts(State(s): State<AppState>, dev: Device) -> ApiResult<Json<Vec<Gift>>> {
    let gifts = sqlx::query_as(&format!(
        "SELECT {GIFT_COLS} FROM gift WHERE device_id = ? ORDER BY created_at DESC"
    ))
    .bind(&dev.id)
    .fetch_all(&s.db)
    .await?;
    Ok(Json(gifts))
}

async fn get_gift(
    State(s): State<AppState>,
    dev: Device,
    Path(id): Path<String>,
) -> ApiResult<Json<Gift>> {
    Ok(Json(owned_gift(&s, &dev, &id).await?))
}

async fn gift_qr(
    State(s): State<AppState>,
    dev: Device,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    let gift = owned_gift(&s, &dev, &id).await?;
    let url = format!("{}/g/{}", s.base_url, gift.token);
    let code = qrcode::QrCode::with_error_correction_level(url.as_bytes(), qrcode::EcLevel::M)
        .map_err(|_| ApiError::BadRequest("could not encode QR"))?;
    let svg = code
        .render::<qrcode::render::svg::Color>()
        .min_dimensions(256, 256)
        .build();
    Ok(([(header::CONTENT_TYPE, "image/svg+xml")], svg))
}

async fn mark_sent(
    State(s): State<AppState>,
    dev: Device,
    Path(id): Path<String>,
) -> ApiResult<Json<Gift>> {
    let t = now();
    let done = sqlx::query(
        "UPDATE gift SET status = 'sent', sent_at = ?, purge_after = ? \
         WHERE id = ? AND device_id = ? AND status IN ('created', 'opened')",
    )
    .bind(t)
    .bind(t + 30 * DAY)
    .bind(&id)
    .bind(&dev.id)
    .execute(&s.db)
    .await?;
    let gift = owned_gift(&s, &dev, &id).await?;
    if done.rows_affected() == 1 {
        let _ = s.events.send(StatusEvent {
            token: gift.token.clone(),
            status: gift.status.clone(),
        });
    } else if gift.status != "sent" {
        return Err(ApiError::Conflict("gift is cancelled"));
    }
    Ok(Json(gift))
}

async fn cancel_gift(
    State(s): State<AppState>,
    dev: Device,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    let done = sqlx::query(
        "UPDATE gift SET status = 'cancelled' WHERE id = ? AND device_id = ? AND status IN ('created', 'opened')",
    )
    .bind(&id)
    .bind(&dev.id)
    .execute(&s.db)
    .await?;
    if done.rows_affected() == 0 {
        owned_gift(&s, &dev, &id).await?; // 404 if not ours
        return Err(ApiError::Conflict("gift is already sent or cancelled"));
    }
    Ok(StatusCode::NO_CONTENT)
}

// ---------- recipient (public) ----------

#[derive(Serialize, sqlx::FromRow)]
pub struct PublicGift {
    pub recipient_label: String,
    pub amount_nok: i64,
    pub message: Option<String>,
    pub theme: String,
    pub unlock_at: Option<i64>,
    pub status: String,
}

async fn find_public(s: &AppState, tok: &str) -> ApiResult<PublicGift> {
    sqlx::query_as(
        "SELECT recipient_label, amount_nok, message, theme, unlock_at, status \
         FROM gift WHERE token = ? AND status != 'cancelled'",
    )
    .bind(tok)
    .fetch_optional(&s.db)
    .await?
    .ok_or(ApiError::NotFound)
}

/// Before unlock_at only the wrapping is shown: no message, no amount.
async fn public_gift(
    State(s): State<AppState>,
    Path(tok): Path<String>,
) -> ApiResult<Json<PublicGift>> {
    let mut g = find_public(&s, &tok).await?;
    if g.unlock_at.is_some_and(|u| now() < u) {
        g.message = None;
        g.amount_nok = 0;
    }
    Ok(Json(g))
}

/// Idempotent: only the first call moves `created -> opened` and notifies the giver.
async fn open_gift(
    State(s): State<AppState>,
    Path(tok): Path<String>,
) -> ApiResult<Json<PublicGift>> {
    let g = find_public(&s, &tok).await?;
    if let Some(u) = g.unlock_at.filter(|u| now() < *u) {
        return Err(ApiError::Locked(u));
    }
    let opened = sqlx::query(
        "UPDATE gift SET status = 'opened', opened_at = ? WHERE token = ? AND status = 'created'",
    )
    .bind(now())
    .bind(&tok)
    .execute(&s.db)
    .await?;
    if opened.rows_affected() == 1 {
        let row: (String, Option<String>, Option<String>, Option<String>) = sqlx::query_as(
            "SELECT g.id, d.push_endpoint, d.push_p256dh, d.push_auth \
             FROM gift g JOIN device d ON d.id = g.device_id WHERE g.token = ?",
        )
        .bind(&tok)
        .fetch_one(&s.db)
        .await?;
        if let (gift_id, Some(endpoint), Some(p256dh), Some(auth)) = row {
            s.notifier.gift_opened(
                &PushTarget {
                    endpoint,
                    p256dh,
                    auth,
                },
                &gift_id,
            );
        }
        let _ = s.events.send(StatusEvent {
            token: tok.clone(),
            status: "opened".into(),
        });
    }
    Ok(Json(find_public(&s, &tok).await?))
}

/// SSE: the current status first, then every change for this gift.
async fn gift_events(
    State(s): State<AppState>,
    Path(tok): Path<String>,
) -> ApiResult<Sse<impl Stream<Item = Result<Event, Infallible>>>> {
    let rx = s.events.subscribe();
    let current = find_public(&s, &tok).await?.status;
    let first = stream::once(async move { Ok(Event::default().event("status").data(current)) });
    let changes = BroadcastStream::new(rx).filter_map(move |ev| {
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
    Ok(Sse::new(first.chain(changes)).keep_alive(KeepAlive::default()))
}
