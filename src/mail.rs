//! Sending login codes. Production goes through postbud, the cluster's mail service
//! (persists, retries for two days, keeps a suppression list); dev just logs.

use std::sync::Arc;

use futures_util::future::BoxFuture;

pub trait Mailer: Send + Sync {
    fn send_code<'a>(&'a self, to: &'a str, code: &'a str) -> BoxFuture<'a, Result<(), String>>;
}

pub type DynMailer = Arc<dyn Mailer>;

/// Logs the code (not the address). For local development only.
pub struct LogMailer;

impl Mailer for LogMailer {
    fn send_code<'a>(&'a self, _to: &'a str, code: &'a str) -> BoxFuture<'a, Result<(), String>> {
        tracing::warn!(code, "no mailer configured: login code only logged");
        Box::pin(async { Ok(()) })
    }
}

/// postbud's `POST /v1/messages`.
pub struct Postbud {
    pub url: String,
    pub key: String,
    pub from: String,
    pub http: reqwest::Client,
}

impl Mailer for Postbud {
    fn send_code<'a>(&'a self, to: &'a str, code: &'a str) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            let body = serde_json::json!({
                "idempotency_key": uuid::Uuid::now_v7().to_string(),
                "from": self.from,
                "to": to,
                "subject": format!("Koden din til Pengegave: {code}"),
                "text": format!(
                    "Koden din er {code}\n\nDen gjelder i 15 minutter.\n\n\
                     Har du ikke prøvd å logge inn på pengegave.eu, kan du se bort fra denne e-posten."
                ),
            });
            self.http
                .post(format!("{}/v1/messages", self.url.trim_end_matches('/')))
                .bearer_auth(&self.key)
                .json(&body)
                .send()
                .await
                .and_then(|r| r.error_for_status())
                .map(|_| ())
                .map_err(|e| e.to_string())
        })
    }
}
