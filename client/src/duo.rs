//! iPhone Duo: a waiting gift is opened by unfolding the phone.
//!
//! Safari has no posture API (checked on iOS 27.2), but a Duo always reports its outer
//! screen as `screen`, 466x678, and the page is wider than that only when the phone is open.
//! Closed, Safari's page is narrower (its side strip takes the rest); the app's fills the screen.
//! Any other phone, and a Duo that is already open, keeps the ordinary button.

use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{Element, HtmlFormElement, Window};

// shortcut: one known model's outer screen; add the next Duo's size when there is one.
const DUO_SCREEN: (i32, i32) = (466, 678);

/// `None`: not a Duo. `Some(open)` otherwise.
fn open(screen: (i32, i32), page_width: i32) -> Option<bool> {
    (screen == DUO_SCREEN).then_some(page_width > screen.0)
}

fn reading(window: &Window) -> Option<bool> {
    let screen = window.screen().ok()?;
    let width = window.inner_width().ok()?.as_f64()? as i32;
    open((screen.width().ok()?, screen.height().ok()?), width)
}

pub fn flip() {
    let Some(window) = web_sys::window() else {
        return;
    };
    let Some(form) = super::element_by_selector("form[action$='/open']") else {
        return;
    };
    if reading(&window) != Some(false) || form.class_list().contains("brett") {
        return;
    }
    lock(&form, true);
    let on_resize = Closure::<dyn FnMut()>::new(move || {
        let unfolded = web_sys::window().and_then(|w| reading(&w)) == Some(true);
        if unfolded && form.is_connected() && form.class_list().contains("brett") {
            lock(&form, false);
            let _ = form.unchecked_ref::<HtmlFormElement>().request_submit();
        }
    });
    let _ = window.add_event_listener_with_callback("resize", on_resize.as_ref().unchecked_ref());
    on_resize.forget();
}

/// Locked, both buttons are off and a small way out is added: nobody is kept from a gift.
fn lock(form: &Element, on: bool) {
    let _ = form.class_list().toggle_with_force("brett", on);
    for (sel, text) in [(".gave", None), (".ferdig", Some(on))] {
        let Ok(Some(button)) = form.query_selector(sel) else {
            continue;
        };
        let _ = match on {
            true => button.set_attribute("disabled", ""),
            false => button.remove_attribute("disabled"),
        };
        match text {
            Some(true) => button.set_text_content(Some("Brett ut telefonen for å åpne gaven")),
            Some(false) => button.set_text_content(Some("Åpne gaven")),
            None => {}
        }
    }
    if let Ok(Some(way_out)) = form.query_selector(".lenke") {
        way_out.remove();
    }
    if on
        && let Some(doc) = form.owner_document()
        && let Ok(way_out) = doc.create_element("button")
    {
        way_out.set_class_name("lenke");
        way_out.set_text_content(Some("Åpne likevel"));
        let _ = form.append_child(&way_out);
    }
}

#[cfg(test)]
mod tests {
    use super::open;

    #[test]
    fn only_a_closed_duo_waits_for_the_flip() {
        assert_eq!(open((466, 678), 382), Some(false));
        assert_eq!(open((466, 678), 951), Some(true));
        assert_eq!(open((466, 678), 466), Some(false)); // closed, in the app
        assert_eq!(open((402, 874), 402), None); // iPhone 17 Pro
        assert_eq!(open((1032, 1376), 1032), None); // iPad
    }
}
