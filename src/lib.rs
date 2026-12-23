//! pengegave.eu — giftable QR codes that notify the giver to send a Vipps gift.
//!
//! No money and no phone numbers pass through this service. See docs/ARCHITECTURE.md.

pub mod admin;
pub mod api;
pub mod app;
pub mod design;
pub mod error;
pub mod login;
pub mod mail;
pub mod notify;
pub mod page;
pub mod token;

use std::time::{SystemTime, UNIX_EPOCH};

use axum::Router;
use governor::middleware::NoOpMiddleware;
use sqlx::PgPool;
use tower_governor::{
    GovernorLayer, governor::GovernorConfigBuilder, key_extractor::SmartIpKeyExtractor,
};

use mail::{DynMailer, LogMailer};
use notify::DynNotifier;

#[derive(Clone)]
pub struct AppState {
    pub db: PgPool,
    pub notifier: DynNotifier,
    /// Public base URL put into QR codes, e.g. "https://pengegave.eu".
    pub base_url: String,
    pub mailer: DynMailer,
    /// HMAC key for `account.email_hash`. Must stay the same forever and on every
    /// replica: a new key makes every address look new.
    pub email_key: std::sync::Arc<[u8]>,
    /// "TEAMID.bundle.id" of the iOS app, for Universal Links. None = no AASA file.
    pub apple_app_id: Option<String>,
    /// SHA-256 fingerprints of the Android app's signing certificates, comma-separated
    /// ("AB:CD:..."), for App Links. None = no assetlinks.json.
    pub android_cert_sha256: Option<String>,
}

impl AppState {
    pub fn new(db: PgPool, notifier: DynNotifier, base_url: impl Into<String>) -> Self {
        Self {
            db,
            notifier,
            base_url: base_url.into(),
            mailer: std::sync::Arc::new(LogMailer),
            email_key: std::sync::Arc::from(&b"dev-only-email-key"[..]),
            apple_app_id: None,
            android_cert_sha256: None,
        }
    }
}

/// Per-IP limit on the routes that guess a token, create rows or send mail.
pub type Limit = GovernorLayer<SmartIpKeyExtractor, NoOpMiddleware, axum::body::Body>;

/// Burst of 60, then one request a second per client IP. Generous because
/// carrier NAT puts many phones behind one address.
/// shortcut: the count is per replica (2 replicas double it); move to Postgres
/// or Redis only if abuse shows up.
fn limit() -> Limit {
    governor(std::time::Duration::from_secs(1), 60)
}

/// Opening gifts and typing login codes. On Christmas Eve a mobile network can put a whole town
/// behind one address: 600, then 20 a second. Not about guessing (tokens are 128 random bits, a
/// code dies after five tries); it only keeps one address from taking all the capacity.
fn crowd_limit() -> Limit {
    governor(std::time::Duration::from_millis(50), 600)
}

/// Asking for a login code mails someone: 60 at once for a crowd behind one address, then one
/// every six seconds. Keep the pace slow: the mail relay sends one mail a second to each provider
/// (postbud, shared with other systems), and six replicas already add up to that.
fn login_limit() -> Limit {
    governor(std::time::Duration::from_secs(6), 60)
}

fn governor(period: std::time::Duration, burst: u32) -> Limit {
    let config = GovernorConfigBuilder::default()
        // Behind Traefik, which drops client-sent X-Forwarded-For/X-Real-Ip and sets its own.
        .key_extractor(SmartIpKeyExtractor)
        .period(period)
        .burst_size(burst)
        .finish()
        .expect("valid rate limit");
    let limiter = config.limiter().clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(60));
        loop {
            tick.tick().await;
            limiter.retain_recent();
        }
    });
    GovernorLayer::new(config)
}

pub fn app(state: AppState) -> Router {
    let (limit, login, crowd) = (limit(), login_limit(), crowd_limit());
    api::router(&limit, &login, &crowd)
        .merge(page::router(&crowd))
        .merge(app::router(&limit, &login, &crowd))
        .with_state(state)
        .layer(axum::middleware::from_fn(finish_writes))
        .layer(axum::middleware::from_fn(error_pages))
        .layer(axum::middleware::map_response(security_headers))
}

/// A request that changes something runs to its end even if the phone loses its connection:
/// the server drops the handler then, which could open a gift without telling the giver.
pub(crate) async fn finish_writes(
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    if req.method().is_safe() {
        return next.run(req).await;
    }
    match tokio::spawn(next.run(req)).await {
        Ok(res) => res,
        Err(e) => std::panic::resume_unwind(e.into_panic()),
    }
}

/// A page that fails shows a page: outside `/api/`, an error that is not already HTML
/// (the API's JSON, the rate limiter's text, an unknown address) becomes `page::error_page`.
async fn error_pages(
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    use axum::http::header;
    let api = req.uri().path().starts_with("/api/");
    let res = next.run(req).await;
    let status = res.status();
    let html = res
        .headers()
        .get(header::CONTENT_TYPE)
        .is_some_and(|v| v.as_bytes().starts_with(b"text/html"));
    if api || html || !(status.is_client_error() || status.is_server_error()) {
        return res;
    }
    let mut page = page::html(status, &page::error_page(status));
    for name in [header::RETRY_AFTER, header::SET_COOKIE] {
        for v in res.headers().get_all(&name) {
            page.headers_mut().append(&name, v.clone());
        }
    }
    page
}

/// Headers every response gets. Pages set their own CSP; anything else (SVG, JSON,
/// fonts) gets a locked-down one, so an SVG opened directly can't run script.
pub(crate) async fn security_headers(
    mut res: axum::response::Response,
) -> axum::response::Response {
    use axum::http::{HeaderValue, header};
    let h = res.headers_mut();
    h.insert(
        header::STRICT_TRANSPORT_SECURITY,
        HeaderValue::from_static("max-age=63072000; includeSubDomains"),
    );
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    h.insert(
        "permissions-policy",
        HeaderValue::from_static("camera=(), microphone=(), geolocation=(), payment=()"),
    );
    // Browsers' built-in PDF viewers break under a strict CSP; the card PDF carries no script.
    let pdf = h
        .get(header::CONTENT_TYPE)
        .is_some_and(|v| v == "application/pdf");
    if !pdf {
        h.entry(header::CONTENT_SECURITY_POLICY)
            .or_insert(HeaderValue::from_static(
                "default-src 'none'; style-src 'unsafe-inline'; frame-ancestors 'none'",
            ));
    }
    h.entry(header::REFERRER_POLICY)
        .or_insert(HeaderValue::from_static("no-referrer"));
    res
}

pub async fn migrate(db: &PgPool) -> Result<(), sqlx::migrate::MigrateError> {
    sqlx::migrate!("./migrations").run(db).await
}

/// Deletes unsent gifts past `purge_after` (contributions cascade), expired login
/// codes and the hour-old login mail log. Sent gifts stay until their givers delete them from the archive.
/// Idempotent, so every replica may run it. Returns the number of gifts deleted.
pub async fn purge(db: &PgPool, now: i64) -> Result<u64, sqlx::Error> {
    let gifts = sqlx::query("DELETE FROM gift WHERE purge_after < $1 AND status <> 'sent'")
        .bind(now)
        .execute(db)
        .await?
        .rows_affected();
    sqlx::query("DELETE FROM login_code WHERE expires_at < $1")
        .bind(now)
        .execute(db)
        .await?;
    sqlx::query("DELETE FROM login_mail WHERE sent_at < $1")
        .bind(now - 3600)
        .execute(db)
        .await?;
    sqlx::query("DELETE FROM admin_session WHERE expires_at < $1")
        .bind(now)
        .execute(db)
        .await?;
    sqlx::query("DELETE FROM admin_log WHERE at < $1")
        .bind(now - 365 * 24 * 3600)
        .execute(db)
        .await?;
    // Anonymous accounts that never made, joined or opened a gift in 30 days: nothing to keep.
    let idle = "SELECT a.id FROM account a WHERE a.email_hash IS NULL AND a.created_at < $1 \
        AND NOT EXISTS (SELECT 1 FROM gift g WHERE g.account_id = a.id) \
        AND NOT EXISTS (SELECT 1 FROM gift g WHERE g.recipient_account_id = a.id) \
        AND NOT EXISTS (SELECT 1 FROM contribution c WHERE c.account_id = a.id)";
    let mut tx = db.begin().await?;
    sqlx::query(&format!("DELETE FROM device WHERE account_id IN ({idle})"))
        .bind(now - 30 * 24 * 3600)
        .execute(&mut *tx)
        .await?;
    sqlx::query(&format!(
        "DELETE FROM account WHERE id IN ({idle}) \
         AND NOT EXISTS (SELECT 1 FROM device d WHERE d.account_id = account.id)"
    ))
    .bind(now - 30 * 24 * 3600)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(gifts)
}

/// Moves sent gifts to each giver's archive once their `archive_after_days` have passed.
pub async fn auto_archive(db: &PgPool, now: i64) -> Result<u64, sqlx::Error> {
    Ok(sqlx::query(
        "UPDATE contribution c SET archived_at = $1 FROM gift g, account a \
         WHERE g.id = c.gift_id AND a.id = c.account_id AND c.archived_at IS NULL \
         AND g.status = 'sent' AND a.archive_after_days IS NOT NULL \
         AND g.sent_at + a.archive_after_days * 86400 < $1",
    )
    .bind(now)
    .execute(db)
    .await?
    .rows_affected())
}

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after 1970")
        .as_secs() as i64
}
