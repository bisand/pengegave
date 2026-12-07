//! pengegave.eu — giftable QR codes that notify the giver to send a Vipps gift.
//!
//! No money and no phone numbers pass through this service. See docs/ARCHITECTURE.md.

pub mod api;
pub mod error;
pub mod notify;
pub mod token;

use std::time::{SystemTime, UNIX_EPOCH};

use axum::Router;
use sqlx::SqlitePool;
use tokio::sync::broadcast;

use notify::DynNotifier;

/// A status change on a gift, broadcast to open recipient pages (SSE).
#[derive(Debug, Clone)]
pub struct StatusEvent {
    pub token: String,
    pub status: String,
}

#[derive(Clone)]
pub struct AppState {
    pub db: SqlitePool,
    pub notifier: DynNotifier,
    pub events: broadcast::Sender<StatusEvent>,
    /// Public base URL put into QR codes, e.g. "https://pengegave.eu".
    pub base_url: String,
}

impl AppState {
    pub fn new(db: SqlitePool, notifier: DynNotifier, base_url: impl Into<String>) -> Self {
        let (events, _) = broadcast::channel(256);
        Self {
            db,
            notifier,
            events,
            base_url: base_url.into(),
        }
    }
}

pub fn app(state: AppState) -> Router {
    api::router().with_state(state)
}

pub async fn migrate(db: &SqlitePool) -> Result<(), sqlx::migrate::MigrateError> {
    sqlx::migrate!("./migrations").run(db).await
}

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after 1970")
        .as_secs() as i64
}
