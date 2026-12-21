//! Native shell around the server-rendered giver app. No JavaScript of our own: the
//! WebView shows https://pengegave.eu/app, Rust decides where each navigation goes,
//! and the barcode scanner's Swift (iOS) or Kotlin (Android) side is driven from Rust.

use std::sync::atomic::{AtomicBool, Ordering};

use tauri::{AppHandle, Manager, Url, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_deep_link::DeepLinkExt;
use tauri_plugin_opener::OpenerExt;

const BASE: &str = "https://pengegave.eu";
/// Server link that starts the in-app scanner; in a browser it shows instructions.
const SCAN_PATH: &str = "/app/skann";
/// Where the web client sends "Slå på varsler" in the app; we ask iOS or Android instead.
const PUSH_PATH: &str = "/app/varsler";
/// `?m=lett|medium|suksess` from the web client: UIKit haptics, the page stays.
const HAPTIC_PATH: &str = "/app/haptikk";
/// `?m=mork|lys` from the web client in the Android app: whether the page under the status bar
/// is dark, so the clock and icons can turn light (iOS adapts by itself).
const STATUS_PATH: &str = "/app/statuslinje";

/// True while the camera is up.
static SCANNING: AtomicBool = AtomicBool::new(false);

#[derive(Debug, PartialEq)]
enum Route {
    /// Our server: stays in the WebView.
    App,
    /// "Skann QR-kode": we open the camera instead.
    Scan,
    /// "Slå på varsler": we ask the system for notifications.
    Push,
    /// Force feedback for the opening animation.
    Haptic,
    /// The page's colour under the Android status bar.
    StatusBar,
    /// Pages bundled in `dist/`.
    Local,
    /// The gift card PDF: the share sheet (print, Files, Mail) instead of a full-screen PDF.
    Pdf,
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
        _ if url.path() == PUSH_PATH => Route::Push,
        _ if url.path() == HAPTIC_PATH => Route::Haptic,
        _ if url.path() == STATUS_PATH => Route::StatusBar,
        _ if url.path().ends_with(".pdf") => Route::Pdf,
        _ => Route::App,
    }
}

/// The gift page a scanned code points at, or None for anything else.
#[cfg_attr(not(mobile), allow(dead_code))]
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
            // A gift page (also right after making one) is where push matters: ask once.
            #[cfg(mobile)]
            if url.path().starts_with("/app/gave/") {
                push::ask_once(app);
            }
            true
        }
        Route::Scan => {
            start_scan(app);
            false
        }
        Route::Push => {
            #[cfg(mobile)]
            push::ask(app);
            false
        }
        Route::Haptic => {
            #[cfg(target_os = "ios")]
            haptic::play(url.query().unwrap_or(""));
            false
        }
        Route::StatusBar => {
            #[cfg(target_os = "android")]
            push::status_bar(app, url.query() == Some("m=mork"));
            false
        }
        Route::Pdf => {
            #[cfg(target_os = "ios")]
            pdf::open(app, url);
            cfg!(not(target_os = "ios")) // elsewhere the WebView shows it, as before
        }
        Route::External => {
            stop_scan(app);
            #[cfg(not(target_os = "android"))]
            let _ = app.opener().open_url(url.as_str(), None::<&str>);
            // Android runs this callback on the UI thread, and the opener's Kotlin side needs
            // that thread too: calling it here hangs the app (ANR).
            #[cfg(target_os = "android")]
            {
                let (app, url) = (app.clone(), url.to_string());
                std::thread::spawn(move || app.opener().open_url(url, None::<&str>));
            }
            false
        }
    }
}

fn go(app: &AppHandle, url: Url) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.navigate(url);
    }
}

#[cfg(mobile)]
mod scanner {
    use tauri::{
        Runtime,
        plugin::{Builder, PluginHandle, TauriPlugin},
    };
    // Links the plugin's Swift package / Android library; its own Rust side only offers a JS API.
    use tauri_plugin_barcode_scanner as _;

    #[cfg(target_os = "ios")]
    tauri::ios_plugin_binding!(init_plugin_barcode_scanner);

    pub struct Scanner<R: Runtime>(pub PluginHandle<R>);

    pub fn init<R: Runtime>() -> TauriPlugin<R> {
        Builder::new("pengegave-scanner")
            .setup(|app, api| {
                use tauri::Manager;
                #[cfg(target_os = "ios")]
                let handle = api.register_ios_plugin(init_plugin_barcode_scanner)?;
                #[cfg(target_os = "android")]
                let handle = api
                    .register_android_plugin("app.tauri.barcodescanner", "BarcodeScannerPlugin")?;
                app.manage(Scanner(handle));
                Ok(())
            })
            .build()
    }

    #[derive(serde::Deserialize)]
    pub struct Scanned {
        pub content: String,
    }
}

#[cfg(mobile)]
fn start_scan(app: &AppHandle) {
    use scanner::{Scanned, Scanner};
    if SCANNING.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    // run_mobile_plugin blocks until a code is read, and the native side needs the main thread.
    std::thread::spawn(move || {
        let scanner = &app.state::<Scanner<tauri::Wry>>().0;
        // iOS asks for the camera inside "scan"; Android's "scan" fails until it is granted.
        #[cfg(target_os = "android")]
        let _ = scanner.run_mobile_plugin::<serde_json::Value>("requestPermissions", ());
        go(&app, local("skann.html"));
        let args = serde_json::json!({ "windowed": true, "formats": ["QR_CODE"] });
        let res = scanner.run_mobile_plugin::<Scanned>("scan", args);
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

#[cfg(mobile)]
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

/// UIKit feedback generators, on the main thread (navigation callbacks run there).
#[cfg(target_os = "ios")]
mod haptic {
    use objc2::{class, msg_send, rc::Retained, runtime::AnyObject};

    pub fn play(query: &str) {
        // UIImpactFeedbackStyle: 0 light, 1 medium; UINotificationFeedbackType: 0 success.
        let impact = |style: i64| unsafe {
            let g: Retained<AnyObject> = msg_send![msg_send![class!(UIImpactFeedbackGenerator), alloc], initWithStyle: style];
            let _: () = msg_send![&g, impactOccurred];
        };
        match query {
            "m=lett" => impact(0),
            "m=medium" => impact(1),
            "m=suksess" => unsafe {
                let g: Retained<AnyObject> = msg_send![
                    msg_send![class!(UINotificationFeedbackGenerator), alloc],
                    init
                ];
                let _: () = msg_send![&g, notificationOccurred: 0i64];
            },
            _ => {}
        }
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

/// WKWebView would show the card PDF full-screen, with no way back and no print. The WebView
/// downloads it instead, with its own cookies (the device cookie), and the share sheet offers
/// print, Files and Mail. The `pdf=app` cookie tells the web client to leave the link alone.
#[cfg(target_os = "ios")]
mod pdf {
    use std::{cell::OnceCell, path::PathBuf};

    use block2::{DynBlock, RcBlock};
    use objc2::{
        DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, rc::Retained,
        runtime::AnyObject,
    };
    use objc2_foundation::{NSArray, NSObject, NSString, NSURL};
    use objc2_ui_kit::UIView;
    use tauri::{AppHandle, Manager, Url};

    define_class!(
        /// WKDownloadDelegate; holds the WKWebView the share sheet comes up over.
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "PengegavePdf"]
        #[ivars = Retained<AnyObject>]
        struct Saver;

        impl Saver {
            #[unsafe(method(download:decideDestinationUsingResponse:suggestedFilename:completionHandler:))]
            fn destination(
                &self,
                _download: &AnyObject,
                _response: &AnyObject,
                _name: &NSString,
                done: &DynBlock<dyn Fn(*mut NSURL)>,
            ) {
                let _ = std::fs::remove_file(file()); // WebKit will not overwrite
                done.call((Retained::as_ptr(&file_url()).cast_mut(),));
            }

            #[unsafe(method(downloadDidFinish:))]
            fn finished(&self, _download: &AnyObject) {
                share(self.ivars());
            }

            #[unsafe(method(download:didFailWithError:resumeData:))]
            fn failed(&self, _download: &AnyObject, _error: &AnyObject, _resume: *mut AnyObject) {}
        }
    );

    thread_local! {
        static SAVER: OnceCell<Retained<Saver>> = const { OnceCell::new() };
    }

    fn file() -> PathBuf {
        std::env::temp_dir().join("gavekort.pdf")
    }

    fn file_url() -> Retained<NSURL> {
        NSURL::fileURLWithPath(&NSString::from_str(&file().to_string_lossy()))
    }

    pub fn open(app: &AppHandle, url: &Url) {
        let Some(window) = app.get_webview_window("main") else {
            return;
        };
        let url = url.to_string();
        let _ = window.with_webview(move |wv| {
            let mtm = MainThreadMarker::new().expect("main thread");
            let webview =
                unsafe { Retained::retain(wv.inner().cast::<AnyObject>()) }.expect("webview");
            let saver = SAVER.with(|s| {
                s.get_or_init(|| {
                    let s = Saver::alloc(mtm).set_ivars(webview.clone());
                    unsafe { msg_send![super(s), init] }
                })
                .clone()
            });
            let Some(url) = NSURL::URLWithString(&NSString::from_str(&url)) else {
                return;
            };
            // The delegate is weak; `SAVER` keeps it alive.
            let done = RcBlock::new(move |download: *mut AnyObject| {
                if !download.is_null() {
                    let _: () = unsafe { msg_send![download, setDelegate: &*saver] };
                }
            });
            unsafe {
                let request: Retained<AnyObject> =
                    msg_send![objc2::class!(NSURLRequest), requestWithURL: &*url];
                let _: () =
                    msg_send![&webview, startDownloadUsingRequest: &*request, completionHandler: &*done];
            }
        });
    }

    fn share(webview: &AnyObject) {
        let items = NSArray::from_retained_slice(&[file_url()]);
        unsafe {
            let sheet: Retained<AnyObject> = msg_send![
                msg_send![objc2::class!(UIActivityViewController), alloc],
                initWithActivityItems: &*items,
                applicationActivities: None::<&AnyObject>
            ];
            // iPad shows the sheet as a popover, which needs an anchor: the middle of the page.
            let pop: *mut AnyObject = msg_send![&sheet, popoverPresentationController];
            if !pop.is_null() {
                let view = &*(webview as *const AnyObject).cast::<UIView>();
                let mut at = view.bounds();
                at.origin.x = at.size.width / 2.0;
                at.origin.y = at.size.height / 2.0;
                at.size.width = 0.0;
                at.size.height = 0.0;
                let _: () = msg_send![pop, setSourceView: webview];
                let _: () = msg_send![pop, setSourceRect: at];
                let _: () = msg_send![pop, setPermittedArrowDirections: 0usize];
            }
            let window: *mut AnyObject = msg_send![webview, window];
            let mut top: *mut AnyObject = msg_send![window, rootViewController];
            loop {
                let next: *mut AnyObject = msg_send![top, presentedViewController];
                if next.is_null() {
                    break;
                }
                top = next;
            }
            let _: () = msg_send![
                top,
                presentViewController: &*sheet,
                animated: true,
                completion: None::<&DynBlock<dyn Fn()>>
            ];
        }
    }
}

/// APNs. The device token reaches the server as the `apns` cookie, which the server reads
/// with the device cookie on the next request. `app=ios` tells the web client to send
/// "Slå på varsler" to [`PUSH_PATH`] instead of trying Web Push. A tapped push opens the gift.
#[cfg(target_os = "ios")]
mod push {
    use std::{
        ptr::NonNull,
        sync::{
            Mutex, OnceLock,
            atomic::{AtomicBool, Ordering},
        },
    };

    use block2::{DynBlock, RcBlock};
    use objc2::{
        AllocAnyThread, define_class, msg_send,
        rc::Retained,
        runtime::{AnyClass, AnyObject, Bool, ProtocolObject, Sel},
        sel,
    };
    use objc2_foundation::{
        NSData, NSDictionary, NSError, NSHTTPCookie, NSHTTPCookieDomain, NSHTTPCookieName,
        NSHTTPCookiePath, NSHTTPCookieSecure, NSHTTPCookieValue, NSObject, NSObjectProtocol,
        NSString,
    };
    use objc2_user_notifications::{
        UNAuthorizationOptions, UNAuthorizationStatus, UNNotification,
        UNNotificationPresentationOptions, UNNotificationResponse, UNNotificationSettings,
        UNUserNotificationCenter, UNUserNotificationCenterDelegate,
    };
    use tauri::{AppHandle, Manager, Url};
    use tauri_plugin_opener::OpenerExt;

    use super::{BASE, go};

    static APP: OnceLock<AppHandle> = OnceLock::new();
    /// A gift whose push was tapped before the window was there (cold start).
    static PENDING: Mutex<Option<String>> = Mutex::new(None);
    /// The user tapped "Slå på varsler": reload the page once the token is in.
    static ASKED: AtomicBool = AtomicBool::new(false);

    define_class!(
        #[unsafe(super(NSObject))]
        #[name = "PengegavePush"]
        struct Delegate;

        unsafe impl NSObjectProtocol for Delegate {}

        unsafe impl UNUserNotificationCenterDelegate for Delegate {
            /// In the foreground too, as a banner.
            #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
            fn will_present(
                &self,
                _center: &UNUserNotificationCenter,
                _n: &UNNotification,
                done: &DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
            ) {
                done.call((UNNotificationPresentationOptions::Banner
                    | UNNotificationPresentationOptions::List
                    | UNNotificationPresentationOptions::Sound,));
            }

            #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
            fn did_receive(
                &self,
                _center: &UNUserNotificationCenter,
                response: &UNNotificationResponse,
                done: &DynBlock<dyn Fn()>,
            ) {
                let info = response.notification().request().content().userInfo();
                let id = info
                    .objectForKey(&NSString::from_str("gift_id"))
                    .and_then(|v| v.downcast::<NSString>().ok())
                    .map(|v| v.to_string());
                if let Some(id) = id.filter(|id| gift_id(id)) {
                    match APP.get() {
                        Some(app) => go(app, gift_url(&id)),
                        None => *PENDING.lock().unwrap() = Some(id),
                    }
                }
                done.call(());
            }
        }
    );

    /// Gift ids are UUIDs; anything else in a payload is ignored.
    fn gift_id(id: &str) -> bool {
        !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
    }

    fn gift_url(id: &str) -> Url {
        Url::parse(BASE)
            .and_then(|u| u.join(&format!("/app/gave/{id}")))
            .expect("valid gift url")
    }

    /// Before the event loop: iOS delivers a tap that launched the app right at launch.
    pub fn early() {
        let center = UNUserNotificationCenter::currentNotificationCenter();
        let delegate: Retained<Delegate> =
            unsafe { msg_send![super(Delegate::alloc().set_ivars(())), init] };
        center.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        std::mem::forget(delegate); // the center holds its delegate weakly
    }

    /// In `setup`, once the window exists. Main thread.
    pub fn install(app: &AppHandle) {
        let _ = APP.set(app.clone());
        if let Some(id) = PENDING.lock().unwrap().take() {
            go(app, gift_url(&id));
        }
        // tao declares the app delegate; UIKit looks these up when the token arrives.
        let cls = AnyClass::get(c"AppDelegate").expect("tao's AppDelegate");
        unsafe {
            let add = |sel: Sel, imp: objc2::runtime::Imp| {
                objc2::ffi::class_addMethod(
                    (cls as *const AnyClass).cast_mut(),
                    sel,
                    imp,
                    c"v@:@@".as_ptr(),
                )
            };
            add(
                sel!(application:didRegisterForRemoteNotificationsWithDeviceToken:),
                std::mem::transmute::<
                    extern "C-unwind" fn(&AnyObject, Sel, &AnyObject, &NSData),
                    objc2::runtime::Imp,
                >(registered),
            );
            add(
                sel!(application:didFailToRegisterForRemoteNotificationsWithError:),
                std::mem::transmute::<
                    extern "C-unwind" fn(&AnyObject, Sel, &AnyObject, &NSError),
                    objc2::runtime::Imp,
                >(failed),
            );
        }
        set_cookie("app", "ios", None);
        set_cookie("pdf", "app", None); // see `pdf`
        // Tokens can change; Apple asks for a fresh one every launch.
        with_status(|s| {
            if allowed(s) {
                register();
            }
        });
    }

    /// "Slå på varsler": ask, or send the user to Settings if they said no before.
    pub fn ask(app: &AppHandle) {
        let app = app.clone();
        with_status(move |status| {
            if allowed(status) {
                ASKED.store(true, Ordering::SeqCst);
                register();
            } else if status == UNAuthorizationStatus::Denied {
                let _ = app.opener().open_url("app-settings:", None::<&str>);
            } else {
                let center = UNUserNotificationCenter::currentNotificationCenter();
                let done = RcBlock::new(|granted: Bool, _: *mut NSError| {
                    if granted.as_bool() {
                        ASKED.store(true, Ordering::SeqCst);
                        register();
                    }
                });
                center.requestAuthorizationWithOptions_completionHandler(
                    UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound,
                    &done,
                );
            }
        });
    }

    /// Like [`ask`], but only while iOS has never asked: no Settings detour, no repeat.
    pub fn ask_once(app: &AppHandle) {
        let app = app.clone();
        with_status(move |status| {
            if status == UNAuthorizationStatus::NotDetermined {
                ask(&app);
            }
        });
    }

    fn allowed(s: UNAuthorizationStatus) -> bool {
        s == UNAuthorizationStatus::Authorized
            || s == UNAuthorizationStatus::Provisional
            || s == UNAuthorizationStatus::Ephemeral
    }

    fn with_status(f: impl Fn(UNAuthorizationStatus) + 'static) {
        let done = RcBlock::new(move |s: NonNull<UNNotificationSettings>| {
            f(unsafe { s.as_ref() }.authorizationStatus())
        });
        UNUserNotificationCenter::currentNotificationCenter()
            .getNotificationSettingsWithCompletionHandler(&done);
    }

    /// Any thread: UIKit wants this on the main one.
    fn register() {
        unsafe {
            let ui: *mut AnyObject = msg_send![objc2::class!(UIApplication), sharedApplication];
            let _: () = msg_send![
                ui,
                performSelectorOnMainThread: sel!(registerForRemoteNotifications),
                withObject: std::ptr::null::<AnyObject>(),
                waitUntilDone: false
            ];
        }
    }

    extern "C-unwind" fn registered(_: &AnyObject, _: Sel, _: &AnyObject, token: &NSData) {
        let hex: String = token.to_vec().iter().map(|b| format!("{b:02x}")).collect();
        // Reload the page the user is on, so it sees the new cookie (the button goes away).
        let here = ASKED
            .swap(false, Ordering::SeqCst)
            .then(|| APP.get()?.get_webview_window("main")?.url().ok())
            .flatten();
        set_cookie("apns", &hex, here);
    }

    extern "C-unwind" fn failed(_: &AnyObject, _: Sel, _: &AnyObject, err: &NSError) {
        ASKED.store(false, Ordering::SeqCst);
        eprintln!("APNs registration failed: {err:?}");
    }

    /// A session cookie for our site in the WebView's own store; set again every launch.
    fn set_cookie(name: &str, value: &str, then: Option<Url>) {
        let vals = [name, value, "pengegave.eu", "/", "TRUE"].map(NSString::from_str);
        let vals: Vec<&AnyObject> = vals.iter().map(|v| v.as_ref()).collect();
        let keys = unsafe {
            [
                NSHTTPCookieName,
                NSHTTPCookieValue,
                NSHTTPCookieDomain,
                NSHTTPCookiePath,
                NSHTTPCookieSecure,
            ]
        };
        let props = NSDictionary::from_slices(&keys, &vals);
        let Some(cookie) = (unsafe { NSHTTPCookie::cookieWithProperties(&props) }) else {
            return;
        };
        let done = RcBlock::new(move || {
            if let (Some(app), Some(url)) = (APP.get(), then.clone()) {
                go(app, url);
            }
        });
        unsafe {
            let store: *mut AnyObject =
                msg_send![objc2::class!(WKWebsiteDataStore), defaultDataStore];
            let jar: *mut AnyObject = msg_send![store, httpCookieStore];
            let _: () = msg_send![jar, setCookie: &*cookie, completionHandler: &*done];
        }
    }
}

/// FCM. The Kotlin side (`gen/android/.../Push.kt`) asks for the permission, puts the token
/// in the WebView's `fcm` cookie and opens a tapped push; MainActivity sets `app=android`.
#[cfg(target_os = "android")]
mod push {
    use tauri::{
        AppHandle, Manager, Runtime,
        plugin::{Builder, PluginHandle, TauriPlugin},
    };

    pub struct Push<R: Runtime>(PluginHandle<R>);

    pub fn init<R: Runtime>() -> TauriPlugin<R> {
        Builder::new("pengegave-push")
            .setup(|app, api| {
                app.manage(Push(
                    api.register_android_plugin("eu.pengegave.app", "PushPlugin")?,
                ));
                Ok(())
            })
            .build()
    }

    /// Off the UI thread, which the Kotlin side needs (see `Route::External`).
    fn run(app: &AppHandle, command: &'static str, args: serde_json::Value) {
        let app = app.clone();
        std::thread::spawn(move || {
            let push = &app.state::<Push<tauri::Wry>>().0;
            let _ = push.run_mobile_plugin::<serde_json::Value>(command, args);
        });
    }

    /// Light clock and icons over a dark page, dark ones over a light page. In this plugin
    /// because it is the shell's only Kotlin plugin.
    pub fn status_bar(app: &AppHandle, dark: bool) {
        run(app, "statusBar", serde_json::json!({ "dark": dark }));
    }

    /// "Slå på varsler": ask, or open the notification settings if Android asked before.
    pub fn ask(app: &AppHandle) {
        run(app, "ask", serde_json::Value::Null);
    }

    /// Like [`ask`], but only while Android has never asked.
    pub fn ask_once(app: &AppHandle) {
        run(app, "askOnce", serde_json::Value::Null);
    }

    #[derive(serde::Deserialize)]
    struct Pending {
        url: Option<tauri::Url>,
    }

    /// In `setup`, before the window: the gift whose push was tapped to launch the app, to
    /// start on. (Setup runs on Rust's own thread, not Android's UI thread.)
    pub fn pending(app: &AppHandle) -> Option<tauri::Url> {
        let push = &app.state::<Push<tauri::Wry>>().0;
        let Pending { url } = push.run_mobile_plugin("pending", ()).ok()?;
        url.filter(|u| super::route(u) == super::Route::App)
    }
}

#[cfg(not(mobile))]
fn start_scan(app: &AppHandle) {
    go(app, local("uten-kamera.html"));
}

#[cfg(not(mobile))]
fn stop_scan(_: &AppHandle) {
    SCANNING.store(false, Ordering::SeqCst);
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(target_os = "ios")]
    push::early();
    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_deep_link::init());
    #[cfg(mobile)]
    let builder = builder.plugin(scanner::init());
    #[cfg(target_os = "android")]
    let builder = builder.plugin(push::init());
    builder
        .setup(|app| {
            let handle = app.handle().clone();
            let start = Url::parse(BASE)?.join("/app")?;
            #[cfg(target_os = "android")]
            let start = push::pending(app.handle()).unwrap_or(start);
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
            #[cfg(target_os = "ios")]
            push::install(app.handle());
            #[cfg(not(target_os = "ios"))]
            let _ = window;
            // Universal Links / App Links: a gift QR code scanned with the camera, or a shared link.
            // Through on_navigation, so /app/skann and /app/varsler links work from outside too.
            let open = |app: &AppHandle, urls: Vec<Url>| {
                if let Some(url) = urls
                    .into_iter()
                    .find(|u| matches!(route(u), Route::App | Route::Scan | Route::Push))
                {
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
        assert_eq!(r("https://pengegave.eu/app/varsler"), Route::Push);
        assert_eq!(r("https://pengegave.eu/app/haptikk?m=lett"), Route::Haptic);
        assert_eq!(
            r("https://pengegave.eu/app/statuslinje?m=mork"),
            Route::StatusBar
        );
        assert_eq!(
            r("https://pengegave.eu/app/gave/abc/kort.pdf?storrelse=a6"),
            Route::Pdf
        );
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
