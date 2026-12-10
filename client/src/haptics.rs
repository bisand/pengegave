//! Force feedback. Browsers: the Vibration API (Android Chrome; iOS ignores it).
//! The iOS app: a navigation to `/app/haptikk?m=…`, which the shell catches and turns
//! into UIKit feedback, the same way "Slå på varsler" reaches it.
//!
//! `opening` plays a waiting gift's opening once per device (body class `spill`, see the
//! CSS in src/page.rs) with taps in step with it, and the recipient page's unwrapping too.

use wasm_bindgen::{JsCast, prelude::*};

#[derive(Clone, Copy)]
pub enum Kind {
    Light,
    Medium,
    Success,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Light => "lett",
            Kind::Medium => "medium",
            Kind::Success => "suksess",
        }
    }
    fn pattern(self) -> &'static [u32] {
        match self {
            Kind::Light => &[12],
            Kind::Medium => &[30],
            Kind::Success => &[20, 60, 50],
        }
    }
}

pub fn buzz(kind: Kind) {
    let Some(window) = web_sys::window() else {
        return;
    };
    let in_app = window
        .document()
        .and_then(|d| d.dyn_into::<web_sys::HtmlDocument>().ok())
        .and_then(|d| d.cookie().ok())
        .is_some_and(|c| c.split(';').any(|kv| kv.trim() == "app=ios"));
    if in_app {
        let _ = window
            .location()
            .assign(&format!("/app/haptikk?m={}", kind.name()));
        return;
    }
    let pattern = js_sys::Array::new();
    for ms in kind.pattern() {
        pattern.push(&JsValue::from(*ms));
    }
    let _ = window.navigator().vibrate_with_pattern(&pattern);
}

fn later(ms: i32, kind: Kind) {
    let Some(window) = web_sys::window() else {
        return;
    };
    let f = Closure::once_into_js(move || buzz(kind));
    let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(f.unchecked_ref(), ms);
}

/// In step with the CSS: the envelope lands, the strip tears, the amount pops.
const GIVER: [(i32, Kind); 3] = [
    (400, Kind::Light),
    (850, Kind::Medium),
    (1350, Kind::Success),
];
/// The recipient page's unwrapping: shake, lid off, amount.
const RECIPIENT: [(i32, Kind); 3] = [
    (200, Kind::Light),
    (750, Kind::Medium),
    (2100, Kind::Success),
];

pub fn opening() {
    let Some(window) = web_sys::window() else {
        return;
    };
    let Some(doc) = window.document() else {
        return;
    };
    let Some(body) = doc.body() else {
        return;
    };
    let reduced = window
        .match_media("(prefers-reduced-motion: reduce)")
        .ok()
        .flatten()
        .is_some_and(|m| m.matches());
    if reduced {
        return;
    }
    if body.class_list().contains("fest") {
        // Once per gift on this device: coming back from Vipps must not replay it.
        let key = format!(
            "pg-sett:{}",
            window.location().pathname().unwrap_or_default()
        );
        let seen = window.local_storage().ok().flatten().map(|st| {
            st.get_item(&key).ok().flatten().is_some() || st.set_item(&key, "1").is_err()
        });
        if seen == Some(true) {
            return;
        }
        let _ = body.class_list().add_1("spill");
        for (ms, kind) in GIVER {
            later(ms, kind);
        }
    } else if doc.query_selector(".scene.apnet").ok().flatten().is_some() {
        for (ms, kind) in RECIPIENT {
            later(ms, kind);
        }
    }
}
