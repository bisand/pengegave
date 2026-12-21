//! The giver app's only client code. Everything else is server-rendered HTML.
//!
//! Wires `#vipps` (copies the amount in the tap, then the link opens Vipps), plays the opening
//! of a waiting gift once with haptics (`haptics`), registers `/sw.js` and wires the `#push` button: ask for permission inside the
//! tap (Safari requires a user gesture), subscribe with the server's VAPID key and
//! hand the subscription to `PUT /api/devices/me/push` (the device cookie authenticates).
//! `duo` lets an iPhone Duo open a waiting gift by unfolding the phone.
//! `net` gives feedback on slow and lost connections, on the giver app and the gift page.

mod duo;
mod haptics;
mod net;

use std::{cell::RefCell, rc::Rc};

use js_sys::{JSON, Reflect, Uint8Array};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    Notification, NotificationPermission, PushManager, PushSubscriptionOptionsInit, RequestInit,
    Response, ServiceWorkerRegistration,
};

#[wasm_bindgen(start)]
pub fn start() {
    net::install();
    wire_page();
}

/// Everything tied to the page's own elements; runs again after `net` swaps the page.
fn wire_page() {
    vipps_button();
    preview();
    code_field();
    haptics::opening();
    duo::flip();
    push();
    status_bar();
    share_pdf();
}

/// In the iOS and Android apps a PDF link fills the WebView with no way back and no print:
/// hand the card to the system share sheet (print, Files, Mail) instead. The PDF is fetched
/// ahead, because the share sheet only opens inside the tap. Browsers keep the plain link.
fn share_pdf() {
    let Some(link) = element("pdf").and_then(|e| e.dyn_into::<web_sys::HtmlAnchorElement>().ok())
    else {
        return;
    };
    let Some(window) = web_sys::window() else {
        return;
    };
    let cookies = window
        .document()
        .and_then(|d| d.dyn_into::<web_sys::HtmlDocument>().ok())
        .and_then(|d| d.cookie().ok())
        .unwrap_or_default();
    let has = |c: &str| cookies.split(';').any(|kv| kv.trim() == c);
    // `pdf=app`: an app version that shows PDFs itself, which needs the plain link.
    let in_app = (has("app=ios") || has("app=android")) && !has("pdf=app");
    if !in_app || !Reflect::has(&window.navigator(), &"canShare".into()).unwrap_or(false) {
        return;
    }
    link.set_text_content(Some("Del eller skriv ut kortet"));
    let ready: Rc<RefCell<Option<web_sys::ShareData>>> = Rc::default();
    let url = link.href();
    let fill = ready.clone();
    spawn_local(async move {
        // On failure the tap says so.
        if let Ok(data) = pdf_share_data(&url).await {
            *fill.borrow_mut() = Some(data);
        }
    });
    let on_tap = Closure::<dyn FnMut(web_sys::Event)>::new(move |e: web_sys::Event| {
        e.prevent_default();
        let nav = match web_sys::window() {
            Some(w) => w.navigator(),
            None => return,
        };
        match ready.borrow().as_ref() {
            Some(data) if nav.can_share_with_data(data) => {
                // Rejected when the giver closes the sheet: nothing to report.
                let _ = nav.share_with_data(data);
            }
            Some(_) => card_hint("Kunne ikke dele PDF-en her. Send den på e-post i stedet."),
            None => card_hint("PDF-en lages fortsatt. Prøv igjen om et øyeblikk."),
        }
    });
    let _ = link.add_event_listener_with_callback("click", on_tap.as_ref().unchecked_ref());
    on_tap.forget();
}

async fn pdf_share_data(url: &str) -> Result<web_sys::ShareData, JsValue> {
    let window = web_sys::window().ok_or("window")?;
    let res: Response = JsFuture::from(window.fetch_with_str(url))
        .await?
        .dyn_into()?;
    if !res.ok() {
        return Err(format!("HTTP {}", res.status()).into());
    }
    let blob: web_sys::Blob = JsFuture::from(res.blob()?).await?.dyn_into()?;
    let opts = web_sys::FilePropertyBag::new();
    opts.set_type("application/pdf");
    let file = web_sys::File::new_with_blob_sequence_and_options(
        &js_sys::Array::of1(&blob),
        "gavekort.pdf",
        &opts,
    )?;
    let data = web_sys::ShareData::new();
    data.set_files(&js_sys::Array::of1(&file));
    Ok(data)
}

/// The hint under the PDF button.
fn card_hint(text: &str) {
    if let Some(el) = element("pdf").and_then(|a| a.next_element_sibling()) {
        el.set_text_content(Some(text));
    }
}

/// The Android app draws its status bar over the page and does not see the page's colour: tell
/// it whether the top of this page is dark, so the clock and icons stay readable. (iOS adapts.)
fn status_bar() {
    let Some(window) = web_sys::window() else {
        return;
    };
    let Some(doc) = window.document() else {
        return;
    };
    let in_app = doc
        .dyn_ref::<web_sys::HtmlDocument>()
        .and_then(|d| d.cookie().ok())
        .is_some_and(|c| c.split(';').any(|kv| kv.trim() == "app=android"));
    if !in_app {
        return;
    }
    // The first element with a colour, from what sits under the status bar up to <html>.
    let width = window
        .inner_width()
        .ok()
        .and_then(|w| w.as_f64())
        .unwrap_or(0.0);
    let mut el = doc.element_from_point((width / 2.0) as f32, 1.0);
    let mut dark = None;
    while let (Some(e), None) = (el, dark) {
        dark = window
            .get_computed_style(&e)
            .ok()
            .flatten()
            .and_then(|s| s.get_property_value("background-color").ok())
            .and_then(|c| is_dark(&c));
        el = e.parent_element();
    }
    if let Some(dark) = dark {
        let m = if dark { "mork" } else { "lys" };
        let _ = window.location().assign(&format!("/app/statuslinje?m={m}"));
    }
}

/// `rgb(r, g, b)` or `rgba(…)` as computed by the browser; None for anything else.
/// Whole numbers only: parsing decimals would add 20 KB of float code to the WASM.
fn is_dark(css: &str) -> Option<bool> {
    let inner = css.strip_prefix("rgba(").or(css.strip_prefix("rgb("))?;
    let parts: Vec<&str> = inner
        .trim_end_matches(')')
        .split(',')
        .map(str::trim)
        .collect();
    if parts.get(3) == Some(&"0") {
        return None; // transparent: the colour is somewhere else
    }
    let [r, g, b] = [0, 1, 2].map(|i| parts.get(i).and_then(|v| v.parse::<u32>().ok()));
    Some(299 * r? + 587 * g? + 114 * b? < 140_000)
}

fn push() {
    let window = web_sys::window().expect("window");
    // The gift page loads this client too, but push belongs to the giver app.
    if !window
        .location()
        .pathname()
        .is_ok_and(|p| p.starts_with("/app"))
    {
        return;
    }
    // The iOS and Android apps' WebViews have no Web Push; the app itself asks the
    // system (APNs, FCM; see native/) and puts the token in a cookie.
    let cookies = window
        .document()
        .and_then(|d| d.dyn_into::<web_sys::HtmlDocument>().ok())
        .and_then(|d| d.cookie().ok())
        .unwrap_or_default();
    let has = |c: &str| cookies.split(';').any(|kv| kv.trim().starts_with(c));
    if has("app=ios") || has("app=android") {
        if let Some(button) = element("push").filter(|_| !has("apns=") && !has("fcm=")) {
            let _ = button.remove_attribute("hidden");
            let on_tap = Closure::<dyn FnMut()>::new(|| {
                if let Some(w) = web_sys::window() {
                    let _ = w.location().assign("/app/varsler"); // caught by the app
                }
            });
            let _ =
                button.add_event_listener_with_callback("click", on_tap.as_ref().unchecked_ref());
            on_tap.forget();
        }
        return;
    }
    if !Reflect::has(&window, &"PushManager".into()).unwrap_or(false) {
        status(
            "Varsler virker ikke i denne nettleseren. På iPhone: del → «Legg til på Hjem-skjerm», og åpne appen derfra.",
        );
        return;
    }
    let _ = window.navigator().service_worker().register("/sw.js");
    let Some(button) = window.document().and_then(|d| d.get_element_by_id("push")) else {
        return;
    };
    if Notification::permission() == NotificationPermission::Granted {
        // Already allowed: refresh the subscription quietly, in case it changed.
        spawn_local(async { report(subscribe().await) });
        return;
    }
    let _ = button.remove_attribute("hidden");
    let on_tap = Closure::<dyn FnMut()>::new(|| {
        // Inside the tap, or Safari refuses to ask.
        let asked = Notification::request_permission().map(JsFuture::from);
        spawn_local(async move {
            let granted = match asked {
                Ok(p) => p.await.ok().and_then(|v| v.as_string()) == Some("granted".into()),
                Err(_) => false,
            };
            if granted {
                report(subscribe().await);
            } else {
                status(
                    "Du sa nei til varsler. Slå dem på i nettleserens innstillinger for denne siden.",
                );
            }
        });
    });
    let _ = button.add_event_listener_with_callback("click", on_tap.as_ref().unchecked_ref());
    on_tap.forget();
}

/// The amount goes on the clipboard inside the tap; the link itself opens Vipps.
/// Without this code the hint tells the giver to type it.
fn vipps_button() {
    let Some(button) = element("vipps") else {
        return;
    };
    let Some(amount) = button.get_attribute("data-belop") else {
        return;
    };
    hint("Beløpet kopieres når du trykker.");
    let on_tap = Closure::<dyn FnMut()>::new(move || {
        let Some(window) = web_sys::window() else {
            return;
        };
        haptics::buzz(haptics::Kind::Light);
        let copied = JsFuture::from(window.navigator().clipboard().write_text(&amount));
        spawn_local(async move {
            hint(match copied.await {
                Ok(_) => "Beløpet er kopiert. Lim det inn i Vipps.",
                Err(_) => "Fikk ikke kopiert. Skriv beløpet inn selv.",
            });
        });
    });
    let _ = button.add_event_listener_with_callback("click", on_tap.as_ref().unchecked_ref());
    on_tap.forget();
}

/// "abcd1234" -> "ABCD-1234": the form the mail shows. The server ignores case and dashes
/// anyway; this only makes what is typed look like what was sent.
fn code_format(typed: &str) -> String {
    let mut out = String::new();
    for c in typed.chars().filter(char::is_ascii_alphanumeric).take(8) {
        if out.len() == 4 {
            out.push('-');
        }
        out.push(c.to_ascii_uppercase());
    }
    // Someone who types the hyphen themselves gets to keep it.
    if out.len() == 4 && typed.trim_end().ends_with('-') {
        out.push('-');
    }
    out
}

/// The login code gets its hyphen as it is typed or pasted.
fn code_field() {
    let Some(input) = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.query_selector("input.kode").ok().flatten())
    else {
        return;
    };
    let field = input.clone();
    let tidy = Closure::<dyn FnMut()>::new(move || {
        let get = |key: &str| Reflect::get(&field, &key.into()).ok();
        let Some(value) = get("value").and_then(|v| v.as_string()) else {
            return;
        };
        // Only while typing at the end: rewriting mid-edit would throw the caret to the end.
        let at_end = get("selectionStart").and_then(|v| v.as_f64())
            == Some(value.encode_utf16().count() as f64);
        let tidy = code_format(&value);
        if at_end && tidy != value {
            let _ = Reflect::set(&field, &"value".into(), &tidy.into());
        }
    });
    let _ = input.add_event_listener_with_callback("input", tidy.as_ref().unchecked_ref());
    tidy.forget();
}

/// The new-gift form's envelope follows what is typed: name, sender, amount, occasion, paper.
fn preview() {
    let Some(form) = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.query_selector("form.ny").ok().flatten())
    else {
        return;
    };
    let redraw = Closure::<dyn FnMut()>::new(move || {
        let field = |name: &str| -> String {
            form.query_selector(&format!("[name={name}]"))
                .ok()
                .flatten()
                .and_then(|e| Reflect::get(&e, &"value".into()).ok())
                .and_then(|v| v.as_string())
                .unwrap_or_default()
        };
        let checked = |name: &str| {
            form.query_selector(&format!("[name={name}]:checked"))
                .ok()
                .flatten()
        };
        let set = |sel: &str, text: &str| {
            if let Some(el) = form.query_selector(sel).ok().flatten() {
                el.set_text_content(Some(text));
            }
        };
        let or = |v: String, d: &str| {
            if v.trim().is_empty() {
                d.to_string()
            } else {
                v
            }
        };
        set(".navn", &or(field("recipient_label"), "Mormor"));
        set(".avsender", &or(field("from_label"), "Ola og Kari"));
        let amount = field("amount_nok")
            .trim()
            .parse::<i64>()
            .map(kroner)
            .unwrap_or_else(|_| "500\u{a0}kr".into());
        set(".sum", &amount);
        if let Some(name) = checked("theme")
            .and_then(|r| r.parent_element())
            .and_then(|l| l.text_content())
        {
            set(".anledning", name.trim());
        }
        if let (Some(wrap), Some(env)) = (
            checked("wrapping").and_then(|r| r.get_attribute("value")),
            form.query_selector(".forhand").ok().flatten(),
        ) {
            let list = env.class_list();
            for i in (0..list.length()).rev() {
                if let Some(c) = list.item(i).filter(|c| c.starts_with("papir-")) {
                    let _ = list.remove_1(&c);
                }
            }
            let _ = list.add_1(&format!("papir-{wrap}"));
        }
    });
    let Some(form) = element_by_selector("form.ny") else {
        return;
    };
    let _ = form.add_event_listener_with_callback("input", redraw.as_ref().unchecked_ref());
    redraw.forget();
}

/// "12\u{202f}500\u{a0}kr", as the server formats it.
fn kroner(n: i64) -> String {
    let digits = n.abs().to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push('\u{202f}');
        }
        out.push(c);
    }
    format!("{out}\u{a0}kr")
}

fn element_by_selector(sel: &str) -> Option<web_sys::Element> {
    web_sys::window()?.document()?.query_selector(sel).ok()?
}

fn hint(text: &str) {
    if let Some(el) = element("vipps-hint") {
        el.set_text_content(Some(text));
    }
}

fn report(result: Result<(), JsValue>) {
    match result {
        Ok(()) => {
            status("Varsler er på. Du får beskjed når gaven åpnes.");
            if let Some(b) = element("push") {
                let _ = b.set_attribute("hidden", "");
            }
        }
        Err(e) => status(&format!(
            "Kunne ikke slå på varsler ({}).",
            e.as_string().unwrap_or_else(|| "ukjent feil".into())
        )),
    }
}

async fn subscribe() -> Result<(), JsValue> {
    let window = web_sys::window().ok_or("window")?;
    let reg: ServiceWorkerRegistration =
        JsFuture::from(window.navigator().service_worker().ready()?)
            .await?
            .dyn_into()?;
    let key = fetch_text("/api/push/key", "GET", None).await?;
    let opts = PushSubscriptionOptionsInit::new();
    opts.set_user_visible_only(true);
    opts.set_application_server_key(&Uint8Array::from(base64url(&key)?.as_slice()));
    let manager: PushManager = reg.push_manager()?;
    let sub = JsFuture::from(manager.subscribe_with_options(&opts)?).await?;
    // The browser's own JSON shape: {endpoint, keys: {p256dh, auth}}.
    let body = JSON::stringify(&sub)?.as_string().ok_or("json")?;
    fetch_text("/api/devices/me/push", "PUT", Some(&body)).await?;
    Ok(())
}

async fn fetch_text(url: &str, method: &str, json: Option<&str>) -> Result<String, JsValue> {
    let init = RequestInit::new();
    init.set_method(method);
    if let Some(body) = json {
        init.set_body(&body.into());
        let headers = web_sys::Headers::new()?;
        headers.set("content-type", "application/json")?;
        init.set_headers(&headers);
    }
    let window = web_sys::window().ok_or("window")?;
    let res: Response = JsFuture::from(window.fetch_with_str_and_init(url, &init))
        .await?
        .dyn_into()?;
    if !res.ok() {
        return Err(format!("HTTP {}", res.status()).into());
    }
    Ok(JsFuture::from(res.text()?)
        .await?
        .as_string()
        .unwrap_or_default())
}

fn base64url(s: &str) -> Result<Vec<u8>, JsValue> {
    let mut b64: String = s.trim().replace('-', "+").replace('_', "/");
    while !b64.len().is_multiple_of(4) {
        b64.push('=');
    }
    let bin = web_sys::window().ok_or("window")?.atob(&b64)?;
    Ok(bin.chars().map(|c| c as u8).collect())
}

pub(crate) fn element(id: &str) -> Option<web_sys::Element> {
    web_sys::window()?.document()?.get_element_by_id(id)
}

fn status(text: &str) {
    if let Some(el) = element("push-status") {
        el.set_text_content(Some(text));
    }
}

#[cfg(test)]
mod tests {
    use super::{code_format, is_dark};

    #[test]
    fn page_colour_decides_the_status_bar() {
        assert_eq!(is_dark("rgb(122, 16, 36)"), Some(true)); // jul red
        assert_eq!(is_dark("rgb(18, 74, 58)"), Some(true)); // green
        assert_eq!(is_dark("rgb(243, 239, 230)"), Some(false)); // the app's cream
        assert_eq!(is_dark("rgba(0, 0, 0, 0)"), None);
        assert_eq!(is_dark("color(srgb 1 1 1)"), None);
    }

    #[test]
    fn code_gets_its_hyphen() {
        assert_eq!(code_format("abcd"), "ABCD");
        assert_eq!(code_format("abcd1"), "ABCD-1");
        assert_eq!(code_format("ab cd-12 34x"), "ABCD-1234");
        assert_eq!(code_format("abcd-"), "ABCD-");
        assert_eq!(code_format("abcd-1"), "ABCD-1");
        assert_eq!(code_format("ab-"), "AB");
        // Deleting back over the hyphen does not put it straight back.
        assert_eq!(code_format("ABCD"), "ABCD");
    }
}
