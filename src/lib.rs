//! pengegave.eu — giftable QR codes that notify the giver to send a Vipps gift.
//!
//! No money and no phone numbers pass through this service. See docs/ARCHITECTURE.md.

pub mod api;
pub mod app;
pub mod error;
pub mod login;
pub mod mail;
pub mod notify;
pub mod page;
pub mod token;

use std::time::{SystemTime, UNIX_EPOCH};

use axum::Router;
use sqlx::{PgPool, postgres::PgListener};
use tokio::sync::broadcast;

use mail::{DynMailer, LogMailer};
use notify::DynNotifier;

/// Postgres channel that carries `"{token} {status}"` between replicas.
const CHANNEL: &str = "gift_status";

/// A status change on a gift, broadcast to open recipient pages (SSE).
#[derive(Debug, Clone)]
pub struct StatusEvent {
    pub token: String,
    pub status: String,
}

#[derive(Clone)]
pub struct AppState {
    pub db: PgPool,
    pub notifier: DynNotifier,
    /// Fed by [`listen`], so every replica sees every change.
    pub events: broadcast::Sender<StatusEvent>,
    /// Public base URL put into QR codes, e.g. "https://pengegave.eu".
    pub base_url: String,
    pub mailer: DynMailer,
    /// HMAC key for `account.email_hash`. Must stay the same forever and on every
    /// replica: a new key makes every address look new.
    pub email_key: std::sync::Arc<[u8]>,
}

impl AppState {
    pub fn new(db: PgPool, notifier: DynNotifier, base_url: impl Into<String>) -> Self {
        let (events, _) = broadcast::channel(1024);
        Self {
            db,
            notifier,
            events,
            base_url: base_url.into(),
            mailer: std::sync::Arc::new(LogMailer),
            email_key: std::sync::Arc::from(&b"dev-only-email-key"[..]),
        }
    }

    /// Tells every replica's SSE streams about a status change.
    pub async fn publish(&self, token: &str, status: &str) -> Result<(), sqlx::Error> {
        sqlx::query("SELECT pg_notify($1, $2)")
            .bind(CHANNEL)
            .bind(format!("{token} {status}"))
            .execute(&self.db)
            .await?;
        Ok(())
    }
}

/// Forwards Postgres notifications into `state.events`. Runs for the life of the process;
/// `PgListener` reconnects on its own after a dropped connection.
pub async fn listen(state: AppState) -> Result<(), sqlx::Error> {
    let mut listener = PgListener::connect_with(&state.db).await?;
    listener.listen(CHANNEL).await?;
    loop {
        let n = listener.recv().await?;
        if let Some((token, status)) = n.payload().split_once(' ') {
            let _ = state.events.send(StatusEvent {
                token: token.into(),
                status: status.into(),
            });
        }
    }
}

pub fn app(state: AppState) -> Router {
    api::router()
        .merge(page::router())
        .merge(app::router())
        .with_state(state)
}

pub async fn migrate(db: &PgPool) -> Result<(), sqlx::migrate::MigrateError> {
    sqlx::migrate!("./migrations").run(db).await
}

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after 1970")
        .as_secs() as i64
}
