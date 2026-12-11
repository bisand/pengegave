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
pub enum PushTarget {
    /// A browser's `PushSubscription`.
    Web {
        endpoint: String,
        p256dh: String,
        auth: String,
    },
    /// The iOS app's APNs device token, hex.
    Apns(String),
    /// The Android app's FCM registration token.
    Fcm(String),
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
        tracing::info!(?target, gift_id, "would send push: gift opened");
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

    async fn send(
        &self,
        (endpoint, p256dh, auth): (String, String, String),
        gift_id: String,
    ) -> Result<(), WebPushError> {
        let info = SubscriptionInfo::new(endpoint, p256dh, auth);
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
        let PushTarget::Web {
            endpoint,
            p256dh,
            auth,
        } = target.clone()
        else {
            return;
        };
        let (this, gift_id) = (self.clone(), gift_id.to_string());
        tokio::spawn(async move {
            match this
                .send((endpoint.clone(), p256dh, auth), gift_id.clone())
                .await
            {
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

/// APNs with a token-based (.p8) key, for the iOS app. Cheap to clone.
#[derive(Clone)]
pub struct ApnsNotifier {
    key: openssl::ec::EcKey<openssl::pkey::Private>,
    key_id: String,
    team_id: String,
    /// The app's bundle id.
    topic: String,
    /// `https://api.push.apple.com` or the sandbox, for Xcode debug builds.
    host: String,
    http: reqwest::Client,
    db: sqlx::PgPool,
    /// Apple refuses a fresh token more often than every 20 minutes; it expires after 60.
    jwt: Arc<std::sync::Mutex<(i64, String)>>,
}

impl ApnsNotifier {
    /// `app_id` is `TEAMID.bundle.id` (`APPLE_APP_ID`); `p8` the key from developer.apple.com.
    pub fn new(
        p8: &[u8],
        key_id: String,
        app_id: &str,
        sandbox: bool,
        db: sqlx::PgPool,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let (team_id, topic) = app_id
            .split_once('.')
            .ok_or("APPLE_APP_ID is TEAMID.bundle.id")?;
        Ok(Self {
            key: openssl::pkey::PKey::private_key_from_pem(p8)?.ec_key()?,
            key_id,
            team_id: team_id.into(),
            topic: topic.into(),
            host: if sandbox {
                "https://api.sandbox.push.apple.com".into()
            } else {
                "https://api.push.apple.com".into()
            },
            http: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(10))
                .redirect(reqwest::redirect::Policy::none())
                .build()?,
            db,
            jwt: Arc::new(std::sync::Mutex::new((0, String::new()))),
        })
    }

    fn jwt(&self) -> Result<String, openssl::error::ErrorStack> {
        let now = crate::now();
        let mut cached = self.jwt.lock().expect("jwt lock");
        if now - cached.0 > 40 * 60 {
            *cached = (now, apns_jwt(&self.key, &self.key_id, &self.team_id, now)?);
        }
        Ok(cached.1.clone())
    }

    async fn send(&self, token: &str, gift_id: &str) -> Result<(), String> {
        // Apple shows this text as is; it names nothing personal, like the web push fallback.
        let payload = serde_json::json!({
            "aps": {
                "alert": { "title": "Gaven din er åpnet", "body": "Trykk for å sende pengene." },
                "sound": "default",
            },
            "gift_id": gift_id,
        });
        let res = self
            .http
            .post(format!("{}/3/device/{token}", self.host))
            .bearer_auth(self.jwt().map_err(|e| e.to_string())?)
            .header("apns-topic", &self.topic)
            .header("apns-push-type", "alert")
            .header("apns-priority", "10")
            .header("apns-expiration", (crate::now() + 24 * 60 * 60).to_string())
            .header("apns-collapse-id", gift_id)
            .json(&payload)
            .send()
            .await
            .map_err(|e| e.to_string())?;
        if res.status().is_success() {
            return Ok(());
        }
        let status = res.status().as_u16();
        Err(format!("{status} {}", res.text().await.unwrap_or_default()))
    }
}

/// ES256 provider token: `{alg, kid}.{iss, iat}`, signature as raw r || s.
fn apns_jwt(
    key: &openssl::ec::EcKey<openssl::pkey::Private>,
    key_id: &str,
    team_id: &str,
    iat: i64,
) -> Result<String, openssl::error::ErrorStack> {
    let b64 = |b: &[u8]| Base64UrlSafeNoPadding::encode_to_string(b).expect("base64");
    let head = b64(serde_json::json!({ "alg": "ES256", "kid": key_id })
        .to_string()
        .as_bytes());
    let claims = b64(serde_json::json!({ "iss": team_id, "iat": iat })
        .to_string()
        .as_bytes());
    let msg = format!("{head}.{claims}");
    let sig = openssl::ecdsa::EcdsaSig::sign(&openssl::sha::sha256(msg.as_bytes()), key)?;
    let mut raw = sig.r().to_vec_padded(32)?;
    raw.extend(sig.s().to_vec_padded(32)?);
    Ok(format!("{msg}.{}", b64(&raw)))
}

impl Notifier for ApnsNotifier {
    fn gift_opened(&self, target: &PushTarget, gift_id: &str) {
        let PushTarget::Apns(token) = target.clone() else {
            return;
        };
        let (this, gift_id) = (self.clone(), gift_id.to_string());
        tokio::spawn(async move {
            match this.send(&token, &gift_id).await {
                Ok(()) => {}
                // The app was deleted or the token belongs to the other APNs environment.
                Err(e) if e.starts_with("410") || e.contains("BadDeviceToken") => {
                    tracing::info!(gift_id, error = %e, "APNs token gone, clearing it");
                    let r =
                        sqlx::query("UPDATE device SET apns_token = NULL WHERE apns_token = $1")
                            .bind(&token)
                            .execute(&this.db)
                            .await;
                    if let Err(e) = r {
                        tracing::warn!(error = %e, "could not clear APNs token");
                    }
                }
                Err(e) => tracing::warn!(gift_id, error = %e, "APNs push failed"),
            }
        });
    }
}

/// Firebase Cloud Messaging (HTTP v1) for the Android app, with a service account key.
/// Cheap to clone.
#[derive(Clone)]
pub struct FcmNotifier {
    key: openssl::pkey::PKey<openssl::pkey::Private>,
    client_email: String,
    token_uri: String,
    /// `https://fcm.googleapis.com/v1/projects/{project_id}/messages:send`.
    send_url: String,
    http: reqwest::Client,
    db: sqlx::PgPool,
    /// Google's OAuth access token: (fetched at, token). It lives an hour.
    access: Arc<tokio::sync::Mutex<(i64, String)>>,
}

#[derive(serde::Deserialize)]
struct ServiceAccount {
    project_id: String,
    client_email: String,
    private_key: String,
    #[serde(default = "default_token_uri")]
    token_uri: String,
}

fn default_token_uri() -> String {
    "https://oauth2.googleapis.com/token".into()
}

impl FcmNotifier {
    /// `json` is a service account key from the Firebase console (Project settings →
    /// Service accounts → Generate new private key).
    pub fn new(json: &[u8], db: sqlx::PgPool) -> Result<Self, Box<dyn std::error::Error>> {
        let sa: ServiceAccount = serde_json::from_slice(json)?;
        Ok(Self {
            key: openssl::pkey::PKey::private_key_from_pem(sa.private_key.as_bytes())?,
            client_email: sa.client_email,
            token_uri: sa.token_uri,
            send_url: format!(
                "https://fcm.googleapis.com/v1/projects/{}/messages:send",
                sa.project_id
            ),
            http: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(10))
                .redirect(reqwest::redirect::Policy::none())
                .build()?,
            db,
            access: Arc::new(tokio::sync::Mutex::new((0, String::new()))),
        })
    }

    async fn access_token(&self) -> Result<String, String> {
        let now = crate::now();
        let mut cached = self.access.lock().await;
        if now - cached.0 > 50 * 60 {
            let jwt = fcm_jwt(&self.key, &self.client_email, &self.token_uri, now)
                .map_err(|e| e.to_string())?;
            let res = self
                .http
                .post(&self.token_uri)
                .header("content-type", "application/x-www-form-urlencoded")
                // A JWT is base64url and dots: nothing to escape.
                .body(format!(
                    "grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Ajwt-bearer&assertion={jwt}"
                ))
                .send()
                .await
                .map_err(|e| e.to_string())?;
            if !res.status().is_success() {
                let status = res.status().as_u16();
                return Err(format!(
                    "token {status} {}",
                    res.text().await.unwrap_or_default()
                ));
            }
            let body: serde_json::Value = res.json().await.map_err(|e| e.to_string())?;
            let token = body["access_token"].as_str().ok_or("no access_token")?;
            *cached = (now, token.to_string());
        }
        Ok(cached.1.clone())
    }

    async fn send(&self, token: &str, gift_id: &str) -> Result<(), String> {
        // Same text as APNs: nothing personal. Android shows it while the app is in the
        // background; in the foreground the app's PushService shows it.
        let msg = serde_json::json!({ "message": {
            "token": token,
            "notification": { "title": "Gaven din er åpnet", "body": "Trykk for å sende pengene." },
            "data": { "gift_id": gift_id },
            "android": {
                "priority": "high",
                "ttl": "86400s",
                "collapse_key": gift_id,
                "notification": { "channel_id": "gaver", "tag": gift_id },
            },
        } });
        let res = self
            .http
            .post(&self.send_url)
            .bearer_auth(self.access_token().await?)
            .json(&msg)
            .send()
            .await
            .map_err(|e| e.to_string())?;
        if res.status().is_success() {
            return Ok(());
        }
        let status = res.status().as_u16();
        Err(format!("{status} {}", res.text().await.unwrap_or_default()))
    }
}

/// RS256 assertion for Google's OAuth token endpoint, scoped to FCM sends.
fn fcm_jwt(
    key: &openssl::pkey::PKey<openssl::pkey::Private>,
    client_email: &str,
    aud: &str,
    iat: i64,
) -> Result<String, openssl::error::ErrorStack> {
    let b64 = |b: &[u8]| Base64UrlSafeNoPadding::encode_to_string(b).expect("base64");
    let head = b64(br#"{"alg":"RS256","typ":"JWT"}"#);
    let claims = b64(serde_json::json!({
        "iss": client_email,
        "scope": "https://www.googleapis.com/auth/firebase.messaging",
        "aud": aud,
        "iat": iat,
        "exp": iat + 3600,
    })
    .to_string()
    .as_bytes());
    let msg = format!("{head}.{claims}");
    let mut signer = openssl::sign::Signer::new(openssl::hash::MessageDigest::sha256(), key)?;
    signer.update(msg.as_bytes())?;
    Ok(format!("{msg}.{}", b64(&signer.sign_to_vec()?)))
}

impl Notifier for FcmNotifier {
    fn gift_opened(&self, target: &PushTarget, gift_id: &str) {
        let PushTarget::Fcm(token) = target.clone() else {
            return;
        };
        let (this, gift_id) = (self.clone(), gift_id.to_string());
        tokio::spawn(async move {
            match this.send(&token, &gift_id).await {
                Ok(()) => {}
                // The app was uninstalled or its data cleared.
                Err(e) if e.starts_with("404") || e.contains("UNREGISTERED") => {
                    tracing::info!(gift_id, error = %e, "FCM token gone, clearing it");
                    let r = sqlx::query("UPDATE device SET fcm_token = NULL WHERE fcm_token = $1")
                        .bind(&token)
                        .execute(&this.db)
                        .await;
                    if let Err(e) = r {
                        tracing::warn!(error = %e, "could not clear FCM token");
                    }
                }
                Err(e) => tracing::warn!(gift_id, error = %e, "FCM push failed"),
            }
        });
    }
}

/// Web Push, APNs and FCM side by side; a missing one only logs.
pub struct Push {
    pub web: Option<WebPushNotifier>,
    pub apns: Option<ApnsNotifier>,
    pub fcm: Option<FcmNotifier>,
}

impl Notifier for Push {
    fn gift_opened(&self, target: &PushTarget, gift_id: &str) {
        let n: Option<&dyn Notifier> = match target {
            PushTarget::Web { .. } => self.web.as_ref().map(|n| n as _),
            PushTarget::Apns(_) => self.apns.as_ref().map(|n| n as _),
            PushTarget::Fcm(_) => self.fcm.as_ref().map(|n| n as _),
        };
        n.unwrap_or(&LogNotifier).gift_opened(target, gift_id);
    }

    fn public_key(&self) -> Option<String> {
        self.web.as_ref().and_then(|w| w.public_key())
    }
}

#[cfg(test)]
mod tests {
    use ct_codecs::Decoder;
    use openssl::{bn::BigNum, ec::*, ecdsa::EcdsaSig, nid::Nid};

    use super::*;

    #[test]
    fn apns_jwt_verifies() {
        let key =
            EcKey::generate(&EcGroup::from_curve_name(Nid::X9_62_PRIME256V1).unwrap()).unwrap();
        let jwt = apns_jwt(&key, "KEY123", "TEAM", 1_700_000_000).unwrap();
        let (msg, sig) = jwt.rsplit_once('.').unwrap();
        let sig = ct_codecs::Base64UrlSafeNoPadding::decode_to_vec(sig, None).unwrap();
        assert_eq!(sig.len(), 64);
        let sig = EcdsaSig::from_private_components(
            BigNum::from_slice(&sig[..32]).unwrap(),
            BigNum::from_slice(&sig[32..]).unwrap(),
        )
        .unwrap();
        assert!(
            sig.verify(&openssl::sha::sha256(msg.as_bytes()), &key)
                .unwrap()
        );
        let head = msg.split('.').next().unwrap();
        let head = ct_codecs::Base64UrlSafeNoPadding::decode_to_vec(head, None).unwrap();
        assert_eq!(head, br#"{"alg":"ES256","kid":"KEY123"}"#);
    }

    #[test]
    fn fcm_jwt_verifies() {
        let key =
            openssl::pkey::PKey::from_rsa(openssl::rsa::Rsa::generate(2048).unwrap()).unwrap();
        let aud = "https://oauth2.googleapis.com/token";
        let jwt = fcm_jwt(&key, "push@p.iam.gserviceaccount.com", aud, 1_700_000_000).unwrap();
        let (msg, sig) = jwt.rsplit_once('.').unwrap();
        let sig = ct_codecs::Base64UrlSafeNoPadding::decode_to_vec(sig, None).unwrap();
        let mut v =
            openssl::sign::Verifier::new(openssl::hash::MessageDigest::sha256(), &key).unwrap();
        v.update(msg.as_bytes()).unwrap();
        assert!(v.verify(&sig).unwrap());
        let claims = msg.split('.').nth(1).unwrap();
        let claims = ct_codecs::Base64UrlSafeNoPadding::decode_to_vec(claims, None).unwrap();
        let claims: serde_json::Value = serde_json::from_slice(&claims).unwrap();
        assert_eq!(claims["aud"], aud);
        assert_eq!(claims["exp"], 1_700_003_600);
        assert_eq!(
            claims["scope"],
            "https://www.googleapis.com/auth/firebase.messaging"
        );
    }
}
