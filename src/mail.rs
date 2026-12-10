//! Sending login codes. Production goes through postbud, the cluster's mail service
//! (persists, retries for two days, keeps a suppression list); dev just logs.

use std::sync::Arc;

use futures_util::future::BoxFuture;

pub trait Mailer: Send + Sync {
    fn send_code<'a>(&'a self, to: &'a str, code: &'a str) -> BoxFuture<'a, Result<(), String>>;

    /// The printable gift card as a PDF attachment, to the giver themself.
    fn send_card<'a>(
        &'a self,
        _to: &'a str,
        recipient: &'a str,
        pdf: Vec<u8>,
    ) -> BoxFuture<'a, Result<(), String>> {
        tracing::warn!(
            recipient,
            bytes = pdf.len(),
            "no mailer configured: gift card not sent"
        );
        Box::pin(async { Ok(()) })
    }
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
    /// A bare address; the display name is sent as `from_name`.
    pub from: String,
    /// For the one-tap link in the code mail.
    pub base_url: String,
    pub http: reqwest::Client,
}

impl Postbud {
    async fn send(&self, body: serde_json::Value) -> Result<(), String> {
        let res = self
            .http
            .post(format!("{}/v1/messages", self.url.trim_end_matches('/')))
            .bearer_auth(&self.key)
            .json(&body)
            .send()
            .await
            .map_err(|e| e.to_string())?;
        let status = res.status();
        if status.is_success() {
            return Ok(());
        }
        // postbud says why in the body (it never echoes the recipient back).
        let reason = res.text().await.unwrap_or_default();
        Err(format!("postbud {status}: {}", reason.trim()))
    }
}

impl Mailer for Postbud {
    fn send_code<'a>(&'a self, to: &'a str, code: &'a str) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(self.send(serde_json::json!({
            "idempotency_key": uuid::Uuid::now_v7().to_string(),
            "from": self.from,
            "from_name": "Pengegave",
            "to": to,
            "subject": format!("Koden din til Pengegave: {code}"),
            "text": format!(
                "Koden din er {code}\n\nDen gjelder i 15 minutter. Skriv den inn, eller trykk her på samme \
                 telefon: {base}/app/logg-inn/kode?kode={code}\n\n\
                 Har du ikke prøvd å logge inn på pengegave.eu, kan du se bort fra denne e-posten.",
                base = self.base_url.trim_end_matches('/'),
            ),
        })))
    }

    fn send_card<'a>(
        &'a self,
        to: &'a str,
        recipient: &'a str,
        pdf: Vec<u8>,
    ) -> BoxFuture<'a, Result<(), String>> {
        use ct_codecs::{Base64, Encoder};
        Box::pin(async move {
            let content = Base64::encode_to_string(&pdf).map_err(|e| e.to_string())?;
            self.send(serde_json::json!({
                "idempotency_key": uuid::Uuid::now_v7().to_string(),
                "from": self.from,
                "from_name": "Pengegave",
                "to": to,
                "subject": format!("Gavekortet til {recipient}"),
                "text": format!(
                    "Her er gavekortet til {recipient}. Skriv det ut og pakk det inn i gaven.\n\n\
                     Når {recipient} skanner koden og åpner gaven, får du beskjed i Pengegave-appen."
                ),
                "attachments": [{
                    "filename": "gavekort.pdf",
                    "content_type": "application/pdf",
                    "content_base64": content,
                }],
            }))
            .await
        })
    }
}
