//! Telling givers that a gift was opened.
//!
//! The push payload carries only the gift id. The app fetches the details itself,
//! so nothing personal passes through Apple's, Google's or Mozilla's push services.

use std::sync::Arc;

use ct_codecs::{Base64UrlSafeNoPadding, Encoder};
use web_push::{
    ContentEncoding, PartialVapidSignatureBuilder, SubscriptionInfo, Urgency,
    VapidSignatureBuilder, WebPushError, WebPushMessageBuilder,
};

#[derive(Debug, Clone)]
pub struct PushTarget {
    pub endpoint: String,
    pub p256dh: String,
    pub auth: String,
}

pub trait Notifier: Send + Sync {
    /// Must not block: called inside the request.
    fn gift_opened(&self, target: &PushTarget, gift_id: &str);

    /// VAPID public key for the client's `pushManager.subscribe`, base64url.
    fn public_key(&self) -> Option<String> {
        None
    }
}

/// Logs instead of sending. Used when no VAPID key is configured.
pub struct LogNotifier;

impl Notifier for LogNotifier {
    fn gift_opened(&self, target: &PushTarget, gift_id: &str) {
        tracing::info!(endpoint = %target.endpoint, gift_id, "would send push: gift opened");
    }
}

pub type DynNotifier = Arc<dyn Notifier>;

/// Web Push with VAPID (RFC 8291 encryption, RFC 8292 auth). Cheap to clone.
#[derive(Clone)]
pub struct WebPushNotifier {
    vapid: PartialVapidSignatureBuilder,
    public_key: String,
    /// `mailto:` or `https:` contact the push services may use.
    subject: String,
    http: reqwest::Client,
    /// To forget subscriptions the push service says are gone.
    db: sqlx::PgPool,
}

impl WebPushNotifier {
    /// `pem` is a P-256 private key, e.g. from
    /// `openssl ecparam -name prime256v1 -genkey -noout -out vapid.pem`.
    pub fn new(pem: &[u8], subject: String, db: sqlx::PgPool) -> Result<Self, WebPushError> {
        let vapid = VapidSignatureBuilder::from_pem_no_sub(pem)?;
        let public_key = Base64UrlSafeNoPadding::encode_to_string(vapid.get_public_key())
            .map_err(|_| WebPushError::InvalidCryptoKeys)?;
        Ok(Self {
            vapid,
            public_key,
            subject,
            db,
            http: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(10))
                // A push service never redirects; following one could reach internal hosts.
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .map_err(|_| WebPushError::Unspecified)?,
        })
    }

    async fn send(&self, target: PushTarget, gift_id: String) -> Result<(), WebPushError> {
        let info = SubscriptionInfo::new(target.endpoint, target.p256dh, target.auth);
        let mut sig = self.vapid.clone().add_sub_info(&info);
        sig.add_claim("sub", self.subject.as_str());
        let payload = serde_json::json!({ "gift_id": gift_id }).to_string();
        let mut msg = WebPushMessageBuilder::new(&info);
        msg.set_payload(ContentEncoding::Aes128Gcm, payload.as_bytes());
        msg.set_vapid_signature(sig.build()?);
        msg.set_ttl(24 * 60 * 60);
        msg.set_urgency(Urgency::High);
        let req = web_push::request_builder::build_request::<Vec<u8>>(msg.build()?);

        let mut out = self.http.post(req.uri().to_string());
        for (k, v) in req.headers() {
            out = out.header(k.as_str(), v.as_bytes());
        }
        let res = out
            .body(req.into_body())
            .send()
            .await
            .map_err(|_| WebPushError::Unspecified)?;
        let status = http02_status(res.status().as_u16());
        let body = res.bytes().await.unwrap_or_default().to_vec();
        web_push::request_builder::parse_response(status, body)
    }
}

/// web-push speaks http 0.2, reqwest http 1.
fn http02_status(code: u16) -> http02::StatusCode {
    http02::StatusCode::from_u16(code).unwrap_or(http02::StatusCode::INTERNAL_SERVER_ERROR)
}

impl Notifier for WebPushNotifier {
    fn gift_opened(&self, target: &PushTarget, gift_id: &str) {
        let (this, target, gift_id) = (self.clone(), target.clone(), gift_id.to_string());
        tokio::spawn(async move {
            let endpoint = target.endpoint.clone();
            match this.send(target, gift_id.clone()).await {
                Ok(()) => {}
                // 404/410: the browser dropped the subscription; stop trying it.
                Err(WebPushError::EndpointNotFound(_) | WebPushError::EndpointNotValid(_)) => {
                    tracing::info!(gift_id, "push subscription gone, clearing it");
                    let r = sqlx::query(
                        "UPDATE device SET push_endpoint = NULL, push_p256dh = NULL, \
                         push_auth = NULL WHERE push_endpoint = $1",
                    )
                    .bind(endpoint)
                    .execute(&this.db)
                    .await;
                    if let Err(e) = r {
                        tracing::warn!(error = %e, "could not clear push subscription");
                    }
                }
                Err(e) => tracing::warn!(gift_id, error = %e, "push failed"),
            }
        });
    }

    fn public_key(&self) -> Option<String> {
        Some(self.public_key.clone())
    }
}
