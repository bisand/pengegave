//! Feedback on bad networks. Form posts go through `fetch`, so a lost connection leaves the
//! page (and what was typed) in place with a message instead of the browser's error page.
//! Taps show a loading bar at once, a note after a few seconds of waiting, and the
//! connection's state is always visible: in a standalone app there is no browser chrome.

use std::cell::Cell;

use js_sys::{Function, Reflect};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    Document, DomParser, Element, Event, FormData, HtmlAnchorElement, HtmlFormElement,
    HtmlMediaElement, MouseEvent, RequestInit, Response, SupportedType, UrlSearchParams,
};

const OFFLINE: &str = "Du er uten nett. Prøv igjen når du har dekning.";
const SLOW: &str = "Tregt nett. Venter fortsatt på svar …";
const FAILED: &str = "Fikk ikke kontakt. Sjekk nettet og prøv igjen.";
const SLOW_MS: i32 = 3000;

thread_local! {
    /// Bumped by every load, so a late "slow" timer from an earlier one stays quiet.
    static LOAD: Cell<u32> = const { Cell::new(0) };
}

/// Once per window. Listeners sit on the window and document, so they survive page swaps.
pub fn install() {
    let (Some(window), Some(doc)) = (web_sys::window(), document()) else {
        return;
    };
    listen(&window, "offline", |_| note(Some(OFFLINE)));
    listen(&window, "online", |_| note(None));
    // Back from the browser's page cache: the load that left it is over.
    listen(&window, "pageshow", |_| done());
    // After a swap the history entry before it shows another page: load it for real.
    listen(&window, "popstate", |_| {
        let _ = web_sys::window().map(|w| w.location().reload());
    });
    listen(&doc, "submit", submit);
    listen(&doc, "click", click);
    note((!window.navigator().on_line()).then_some(OFFLINE));
}

fn listen(target: &web_sys::EventTarget, name: &str, f: fn(Event)) {
    let f = Closure::<dyn Fn(Event)>::new(f);
    let _ = target.add_event_listener_with_callback(name, f.as_ref().unchecked_ref());
    f.forget();
}

fn submit(e: Event) {
    let Some(form) = e
        .target()
        .and_then(|t| t.dyn_into::<HtmlFormElement>().ok())
    else {
        return;
    };
    if form.method() != "post" {
        return;
    }
    e.prevent_default();
    if loading() {
        return; // a second tap while the first is on its way
    }
    if !web_sys::window().is_some_and(|w| w.navigator().on_line()) {
        note(Some(OFFLINE));
        return;
    }
    let Ok(body) = FormData::new_with_form(&form)
        .and_then(|d| UrlSearchParams::new_with_str_sequence_sequence(&d))
    else {
        return;
    };
    let button: Option<Element> = Reflect::get(&e, &"submitter".into())
        .ok()
        .and_then(|b| b.dyn_into().ok());
    start(button.as_ref());
    let action = form.action();
    spawn_local(async move {
        match post(&action, &body).await {
            Ok((url, Some(html))) => show(&url, &html),
            // Not a page (a file, say): let the browser fetch it.
            Ok((url, None)) => {
                let _ = web_sys::window().map(|w| w.location().assign(&url));
            }
            Err(_) => {
                done();
                note(Some(FAILED));
            }
        }
    });
}

fn click(e: Event) {
    let Ok(m) = e.clone().dyn_into::<MouseEvent>() else {
        return;
    };
    if e.default_prevented() || m.button() != 0 || m.ctrl_key() || m.meta_key() || m.shift_key() {
        return;
    }
    let Some(a) = e
        .target()
        .and_then(|t| t.dyn_into::<Element>().ok())
        .and_then(|t| t.closest("a[href]").ok().flatten())
        .and_then(|a| a.dyn_into::<HtmlAnchorElement>().ok())
    else {
        return;
    };
    let Some(here) = web_sys::window().map(|w| w.location()) else {
        return;
    };
    let same_page = a.pathname() == here.pathname().unwrap_or_default()
        && a.search() == here.search().unwrap_or_default();
    // The native app opens the camera on /app/skann and the page stays.
    if a.origin() != here.origin().unwrap_or_default()
        || !a.target().is_empty()
        || a.has_attribute("download")
        || a.pathname() == "/app/skann"
        // A PDF is no page: the browser shows it, or the app hands it to the share sheet.
        || a.pathname().ends_with(".pdf")
        || (same_page && !a.hash().is_empty())
    {
        return;
    }
    start(None);
}

/// Returns the final URL and, when it is a page, its HTML.
async fn post(url: &str, body: &UrlSearchParams) -> Result<(String, Option<String>), JsValue> {
    let init = RequestInit::new();
    init.set_method("POST");
    init.set_body(body);
    let window = web_sys::window().ok_or("window")?;
    let res: Response = JsFuture::from(window.fetch_with_str_and_init(url, &init))
        .await?
        .dyn_into()?;
    let html = res
        .headers()
        .get("content-type")?
        .is_some_and(|t| t.starts_with("text/html"));
    let page = if html {
        JsFuture::from(res.text()?).await?.as_string()
    } else {
        None
    };
    Ok((res.url(), page))
}

/// Puts the response in place of the page, as the browser would after a form post.
fn show(url: &str, html: &str) {
    let (Some(window), Some(doc)) = (web_sys::window(), document()) else {
        return;
    };
    let swapped = (|| -> Result<(), JsValue> {
        let new = DomParser::new()?.parse_from_string(html, SupportedType::TextHtml)?;
        let body = new.body().ok_or("body")?;
        doc.set_title(&new.title());
        replace_all(&doc, &new, "meta[name=theme-color]")?;
        doc.body()
            .ok_or("body")?
            .replace_with_with_node_1(&doc.adopt_node(&body)?)?;
        if window.location().href()? != url {
            window
                .history()?
                .push_state_with_url(&JsValue::NULL, "", Some(url))?;
        }
        window.scroll_to_with_x_and_y(0.0, 0.0);
        Ok(())
    })();
    if swapped.is_err() {
        let _ = window.location().assign(url);
        return;
    }
    // Parsed elements stay inert: start the opening chime by hand (the tap allows sound).
    if let Ok(audio) = doc.query_selector_all("audio[autoplay]") {
        for i in 0..audio.length() {
            if let Some(a) = audio
                .get(i)
                .and_then(|a| a.dyn_into::<HtmlMediaElement>().ok())
            {
                let _ = a.play();
            }
        }
    }
    LOAD.with(|n| n.set(n.get() + 1));
    // Recreated empty in the new body, so screen readers hear the next note.
    note((!window.navigator().on_line()).then_some(OFFLINE));
    crate::wire_page();
}

fn replace_all(doc: &Document, new: &Document, selector: &str) -> Result<(), JsValue> {
    let head = doc.head().ok_or("head")?;
    let old = doc.query_selector_all(selector)?;
    for i in 0..old.length() {
        if let Some(n) = old.get(i) {
            let _ = head.remove_child(&n);
        }
    }
    let fresh = new.query_selector_all(selector)?;
    for i in 0..fresh.length() {
        if let Some(n) = fresh.get(i) {
            head.append_child(&doc.adopt_node(&n)?)?;
        }
    }
    Ok(())
}

/// Loading bar now, a note if it takes a while.
fn start(button: Option<&Element>) {
    let Some(body) = document().and_then(|d| d.body()) else {
        return;
    };
    let _ = body.class_list().add_1("laster");
    if let Some(b) = button {
        let _ = b.set_attribute("aria-busy", "true");
    }
    let load = LOAD.with(|n| {
        n.set(n.get() + 1);
        n.get()
    });
    let slow = Closure::once_into_js(move || {
        if loading() && LOAD.with(Cell::get) == load {
            note(Some(SLOW));
        }
    });
    if let Some(w) = web_sys::window() {
        let _ = w.set_timeout_with_callback_and_timeout_and_arguments_0(
            slow.unchecked_ref::<Function>(),
            SLOW_MS,
        );
    }
}

fn done() {
    let Some(doc) = document() else {
        return;
    };
    if let Some(body) = doc.body() {
        let _ = body.class_list().remove_1("laster");
    }
    if let Ok(busy) = doc.query_selector_all("[aria-busy]") {
        for i in 0..busy.length() {
            if let Some(b) = busy.get(i).and_then(|b| b.dyn_into::<Element>().ok()) {
                let _ = b.remove_attribute("aria-busy");
            }
        }
    }
    LOAD.with(|n| n.set(n.get() + 1));
    if web_sys::window().is_some_and(|w| w.navigator().on_line()) {
        note(None);
    }
}

fn loading() -> bool {
    document()
        .and_then(|d| d.body())
        .is_some_and(|b| b.class_list().contains("laster"))
}

/// The note at the bottom of the screen; None hides it.
fn note(text: Option<&str>) {
    let Some(doc) = document() else {
        return;
    };
    let el = match doc.get_element_by_id("nett") {
        Some(el) => el,
        None => {
            let Ok(el) = doc.create_element("p") else {
                return;
            };
            el.set_id("nett");
            let _ = el.set_attribute("role", "status");
            if let Some(body) = doc.body() {
                let _ = body.append_child(&el);
            }
            el
        }
    };
    match text {
        Some(t) => {
            el.set_text_content(Some(t));
            let _ = el.remove_attribute("hidden");
        }
        None => {
            let _ = el.set_attribute("hidden", "");
        }
    }
}

fn document() -> Option<Document> {
    web_sys::window()?.document()
}
