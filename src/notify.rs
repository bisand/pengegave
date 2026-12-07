//! Telling the giver that a gift was opened.
//!
//! The push payload carries only the gift id. The PWA fetches the details itself,
//! so nothing sensitive passes through Apple's or Google's push services.

use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct PushTarget {
    pub endpoint: String,
    pub p256dh: String,
    pub auth: String,
}

pub trait Notifier: Send + Sync {
    fn gift_opened(&self, target: &PushTarget, gift_id: &str);
}

/// Logs instead of sending. Replace with a Web Push (VAPID) implementation.
pub struct LogNotifier;

impl Notifier for LogNotifier {
    fn gift_opened(&self, target: &PushTarget, gift_id: &str) {
        tracing::info!(endpoint = %target.endpoint, gift_id, "would send push: gift opened");
    }
}

pub type DynNotifier = Arc<dyn Notifier>;
