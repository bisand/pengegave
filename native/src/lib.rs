//! Native shell around the server-rendered giver app. No JavaScript of our own: the
//! WebView shows https://pengegave.eu/app, Rust decides where each navigation goes,
//! and the barcode scanner's Swift side is driven from Rust.

use std::sync::atomic::{AtomicBool, Ordering};

use tauri::{AppHandle, Manager, Url, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_deep_link::DeepLinkExt;
use tauri_plugin_opener::OpenerExt;

const BASE: &str = "https://pengegave.eu";
/// Server link that starts the in-app scanner; in a browser it shows instructions.
const SCAN_PATH: &str = "/app/skann";

/// True while the camera is up.
static SCANNING: AtomicBool = AtomicBool::new(false);

#[derive(Debug, PartialEq)]
enum Route {
    /// Our server: stays in the WebView.
    App,
    /// "Skann QR-kode": we open the camera instead.
    Scan,
    /// Pages bundled in `dist/`.
    Local,
    /// Vipps and the rest of the web: handed to the system.
    External,
}

fn route(url: &Url) -> Route {
    let base = Url::parse(BASE).expect("valid BASE");
    match url.scheme() {
        "tauri" | "about" => Route::Local,
        _ if url.host_str() == Some("tauri.localhost") => Route::Local,
        _ if url.origin() != base.origin() => Route::External,
        _ if url.path() == SCAN_PATH && url.query().is_none() => Route::Scan,
        _ => Route::App,
    }
}

/// The gift page a scanned code points at, or None for anything else.
#[cfg_attr(not(target_os = "ios"), allow(dead_code))]
fn gift_url(scanned: &str) -> Option<Url> {
    let url = Url::parse(scanned.trim()).ok()?;
    let token = url.path().strip_prefix("/g/")?;
    let ok = route(&url) == Route::App
        && !token.is_empty()
        && token
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    ok.then_some(url)
}

fn local(page: &str) -> Url {
    #[cfg(any(target_os = "ios", target_os = "macos"))]
    let origin = "tauri://localhost/";
    #[cfg(not(any(target_os = "ios", target_os = "macos")))]
    let origin = "http://tauri.localhost/";
    Url::parse(origin)
        .and_then(|u| u.join(page))
        .expect("valid page")
}

fn on_navigation(app: &AppHandle, url: &Url) -> bool {
    match route(url) {
        Route::Local => true,
        Route::App => {
            stop_scan(app); // "Avbryt" on the scan page leads back here
            true
        }
        Route::Scan => {
            start_scan(app);
            false
        }
        Route::External => {
            stop_scan(app);
            let _ = app.opener().open_url(url.as_str(), None::<&str>);
            false
        }
    }
}

fn go(app: &AppHandle, url: Url) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.navigate(url);
    }
}

#[cfg(target_os = "ios")]
mod scanner {
    use tauri::{
        Runtime,
        plugin::{Builder, PluginHandle, TauriPlugin},
    };
    // Links the plugin's Swift package; its own Rust side only offers a JS API.
    use tauri_plugin_barcode_scanner as _;

    tauri::ios_plugin_binding!(init_plugin_barcode_scanner);

    pub struct Scanner<R: Runtime>(pub PluginHandle<R>);

    pub fn init<R: Runtime>() -> TauriPlugin<R> {
        Builder::new("pengegave-scanner")
            .setup(|app, api| {
                use tauri::Manager;
                app.manage(Scanner(
                    api.register_ios_plugin(init_plugin_barcode_scanner)?,
                ));
                Ok(())
            })
            .build()
    }

    #[derive(serde::Deserialize)]
    pub struct Scanned {
        pub content: String,
    }
}

#[cfg(target_os = "ios")]
fn start_scan(app: &AppHandle) {
    use scanner::{Scanned, Scanner};
    if SCANNING.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    // run_mobile_plugin blocks until a code is read, and the Swift side needs the main thread.
    std::thread::spawn(move || {
        go(&app, local("skann.html"));
        let args = serde_json::json!({ "windowed": true, "formats": ["QR_CODE"] });
        let res = app
            .state::<Scanner<tauri::Wry>>()
            .0
            .run_mobile_plugin::<Scanned>("scan", args);
        let still_here = SCANNING.swap(false, Ordering::SeqCst);
        match res {
            Ok(s) => go(
                &app,
                gift_url(&s.content).unwrap_or_else(|| local("ikke-gave.html")),
            ),
            Err(_) if still_here => go(&app, local("uten-kamera.html")),
            Err(_) => {} // cancelled: the user has already left the scan page
        }
    });
}

#[cfg(target_os = "ios")]
fn stop_scan(app: &AppHandle) {
    if SCANNING.swap(false, Ordering::SeqCst) {
        let app = app.clone();
        std::thread::spawn(move || {
            let _ = app
                .state::<scanner::Scanner<tauri::Wry>>()
                .0
                .run_mobile_plugin::<serde_json::Value>("cancel", ());
        });
    }
}

/// wry turns bounce off; put back iOS scrolling: bounce and pull-to-refresh.
#[cfg(target_os = "ios")]
mod scroll {
    use std::ffi::c_void;

    use objc2::{
        DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, rc::Retained,
        runtime::AnyObject, sel,
    };
    use objc2_foundation::NSObject;
    use objc2_ui_kit::{UIControlEvents, UIRefreshControl, UIScrollView};

    define_class!(
        /// Target of the refresh control; holds the WKWebView it reloads.
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "PengegaveRefresh"]
        #[ivars = Retained<AnyObject>]
        struct Refresh;

        impl Refresh {
            #[unsafe(method(refresh:))]
            fn refresh(&self, _sender: &AnyObject) {
                let _: *mut AnyObject = unsafe { msg_send![&**self.ivars(), reload] };
            }
        }
    );

    fn scroll_view(webview: &AnyObject) -> Retained<UIScrollView> {
        unsafe { msg_send![webview, scrollView] }
    }

    /// `webview` is the WKWebView from `PlatformWebview::inner`; runs on the main thread.
    pub fn install(webview: *mut c_void) {
        let mtm = MainThreadMarker::new().expect("main thread");
        let webview = unsafe { Retained::retain(webview.cast::<AnyObject>()) }.expect("webview");
        // wry draws a transparent page over systemBackground (black in dark mode); opaque,
        // WebKit fills the overscroll area with the page's own colour.
        let _: () = unsafe { msg_send![&webview, setOpaque: true] };
        // Swipe from the left edge goes back, as in Safari: out of a gift opened from the scanner.
        let _: () = unsafe { msg_send![&webview, setAllowsBackForwardNavigationGestures: true] };
        let scroll = scroll_view(&webview);
        scroll.setBounces(true);
        scroll.setAlwaysBounceVertical(true);
        let control = UIRefreshControl::new(mtm);
        let target = Refresh::alloc(mtm).set_ivars(webview);
        let target: Retained<Refresh> = unsafe { msg_send![super(target), init] };
        unsafe {
            control.addTarget_action_forControlEvents(
                Some(&target),
                sel!(refresh:),
                UIControlEvents::ValueChanged,
            )
        };
        scroll.setRefreshControl(Some(&control));
        // WebKit's content view would paint over the spinner.
        let layer: *mut AnyObject = unsafe { msg_send![&control, layer] };
        let _: () = unsafe { msg_send![layer, setZPosition: 1.0f64] };
        scroll.bringSubviewToFront(&control);
        let tint: *mut AnyObject = unsafe { msg_send![objc2::class!(UIColor), labelColor] };
        let _: () = unsafe { msg_send![&control, setTintColor: tint] };
        std::mem::forget(target); // controls hold targets weakly; this one lives as long as the app
    }

    /// Hides the spinner once the reloaded page is in, and keeps it below the status bar.
    pub fn loaded(webview: *mut c_void) {
        let webview = unsafe { &*webview.cast::<AnyObject>() };
        let scroll = scroll_view(webview);
        if let Some(control) = scroll.refreshControl() {
            control.endRefreshing();
            // The page handles safe areas itself (viewport-fit=cover), so the control starts
            // under the status bar and Dynamic Island; draw it below them instead.
            let mut bounds = control.bounds();
            bounds.origin.y = -scroll.safeAreaInsets().top;
            control.setBounds(bounds);
        }
    }
}

#[cfg(not(target_os = "ios"))]
fn start_scan(app: &AppHandle) {
    go(app, local("uten-kamera.html"));
}

#[cfg(not(target_os = "ios"))]
fn stop_scan(_: &AppHandle) {
    SCANNING.store(false, Ordering::SeqCst);
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_deep_link::init());
    #[cfg(target_os = "ios")]
    let builder = builder.plugin(scanner::init());
    builder
        .setup(|app| {
            let handle = app.handle().clone();
            let start = Url::parse(BASE)?.join("/app")?;
            let window = WebviewWindowBuilder::new(app, "main", WebviewUrl::External(start))
                .title("Pengegave")
                .on_navigation(move |url| on_navigation(&handle, url))
                .on_page_load(|_w, _p| {
                    #[cfg(target_os = "ios")]
                    if _p.event() == tauri::webview::PageLoadEvent::Finished {
                        let _ = _w.with_webview(|wv| scroll::loaded(wv.inner()));
                    }
                })
                .build()?;
            #[cfg(target_os = "ios")]
            window.with_webview(|wv| scroll::install(wv.inner()))?;
            #[cfg(not(target_os = "ios"))]
            let _ = window;
            // Universal Links: a gift QR code scanned with the iPhone camera, or a shared link.
            let open = |app: &AppHandle, urls: Vec<Url>| {
                if let Some(url) = urls.into_iter().find(|u| route(u) == Route::App) {
                    go(app, url);
                }
            };
            if let Ok(Some(urls)) = app.deep_link().get_current() {
                open(app.handle(), urls); // the link that launched the app
            }
            let handle = app.handle().clone();
            app.deep_link()
                .on_open_url(move |e| open(&handle, e.urls()));
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running the app");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(s: &str) -> Route {
        route(&Url::parse(s).unwrap())
    }

    #[test]
    fn routes() {
        assert_eq!(r("https://pengegave.eu/app"), Route::App);
        assert_eq!(r("https://pengegave.eu/app/skann"), Route::Scan);
        assert_eq!(r("https://pengegave.eu/app/skann?feil=1"), Route::App);
        assert_eq!(r("tauri://localhost/skann.html"), Route::Local);
        assert_eq!(r("vipps://"), Route::External);
        assert_eq!(r("https://pengegave.eu.evil.com/g/abc"), Route::External);
        assert_eq!(r("http://pengegave.eu/app"), Route::External);
    }

    #[test]
    fn only_gift_links_pass() {
        assert!(gift_url("https://pengegave.eu/g/AbC_12-x").is_some());
        assert!(gift_url(" https://pengegave.eu/g/abc\n").is_some());
        for bad in [
            "https://pengegave.eu/g/",
            "https://pengegave.eu/app",
            "https://evil.com/g/abc",
            "https://pengegave.eu/g/abc/open",
            "javascript:alert(1)",
            "hei",
        ] {
            assert!(gift_url(bad).is_none(), "{bad}");
        }
    }
}
