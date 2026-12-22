//! End to end through the router, on a fresh Postgres database per test
//! (`#[sqlx::test]` needs DATABASE_URL pointing at a server it may create databases on).

use std::sync::{Arc, Mutex};

use axum::{
    Extension, Router,
    body::Body,
    extract::ConnectInfo,
    http::{Request, StatusCode, header},
};
use http_body_util::BodyExt;
use pengegave::{
    AppState,
    notify::{Notifier, PushTarget},
};
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;

#[derive(Default)]
struct Recorder(Mutex<Vec<(String, String)>>);

impl Notifier for Recorder {
    fn gift_opened(&self, target: &PushTarget, gift_id: &str) {
        let to = match target {
            PushTarget::Web { endpoint, .. } => endpoint.clone(),
            PushTarget::Apns(token) => format!("apns:{token}"),
            PushTarget::Fcm(token) => format!("fcm:{token}"),
        };
        self.0.lock().unwrap().push((to, gift_id.to_string()));
    }
}

impl Recorder {
    fn endpoints(&self) -> Vec<String> {
        let mut e: Vec<_> = self.0.lock().unwrap().iter().map(|r| r.0.clone()).collect();
        e.sort();
        e
    }
}

/// The app as one client at `ip` sees it (the rate limit keys on the peer address).
fn app_from(state: AppState, ip: [u8; 4]) -> Router {
    pengegave::app(state).layer(Extension(ConnectInfo(std::net::SocketAddr::from((ip, 1)))))
}

fn app(state: AppState) -> Router {
    app_from(state, [127, 0, 0, 1])
}

fn setup(db: PgPool) -> (axum::Router, Arc<Recorder>) {
    let rec = Arc::new(Recorder::default());
    (
        app(AppState::new(db, rec.clone(), "https://pengegave.eu")),
        rec,
    )
}

async fn send(app: &axum::Router, req: Request<Body>) -> (StatusCode, Vec<u8>) {
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    (
        status,
        res.into_body().collect().await.unwrap().to_bytes().to_vec(),
    )
}

async fn call(
    app: &axum::Router,
    method: &str,
    uri: &str,
    bearer: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut req = Request::builder().method(method).uri(uri);
    if let Some(b) = bearer {
        req = req.header(header::AUTHORIZATION, format!("Bearer {b}"));
    }
    let req = match body {
        Some(v) => req
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(v.to_string())),
        None => req.body(Body::empty()),
    }
    .unwrap();
    let (status, bytes) = send(app, req).await;
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

/// A device with a push subscription at `https://fcm.googleapis.com/fcm/send/{name}`.
async fn device(app: &axum::Router, name: &str) -> String {
    let (st, dev) = call(app, "POST", "/api/devices", None, None).await;
    assert_eq!(st, StatusCode::CREATED);
    let bearer = dev["bearer"].as_str().unwrap().to_string();
    let (st, _) = call(
        app,
        "PUT",
        "/api/devices/me/push",
        Some(&bearer),
        Some(
            json!({"endpoint": format!("https://fcm.googleapis.com/fcm/send/{name}"), "keys": {"p256dh": "k", "auth": "a"}}),
        ),
    )
    .await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    bearer
}

/// Opens a gift through the API as a new device, as a recipient's phone would.
async fn open(app: &axum::Router, tok: &str) -> (StatusCode, Value) {
    let (_, dev) = call(app, "POST", "/api/devices", None, None).await;
    let bearer = dev["bearer"].as_str().unwrap().to_string();
    call(
        app,
        "POST",
        &format!("/api/g/{tok}/open"),
        Some(&bearer),
        None,
    )
    .await
}

#[sqlx::test]
async fn full_gift_flow(db: PgPool) {
    let (app, rec) = setup(db);
    let bearer = device(&app, "mor").await;

    let (st, gift) = call(
        &app,
        "POST",
        "/api/gifts",
        Some(&bearer),
        Some(json!({
            "recipient_label": "Mormor", "from_label": "Ola", "amount_nok": 500,
            "message": "God jul!", "theme": "jul", "wrapping": "gull"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{gift}");
    let id = gift["id"].as_str().unwrap();
    let tok = gift["token"].as_str().unwrap();
    assert_eq!(gift["url"], format!("https://pengegave.eu/g/{tok}"));
    assert_eq!(gift["join_url"], Value::Null);
    assert_eq!(gift["total_nok"], Value::Null);

    // Nothing to see before opening.
    let (_, public) = call(&app, "GET", &format!("/api/g/{tok}"), None, None).await;
    assert_eq!(public["amount_nok"], 0);
    assert_eq!(public["message"], Value::Null);

    // Opening twice notifies once.
    let (st, opened) = open(&app, tok).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(opened["status"], "opened");
    assert_eq!(opened["amount_nok"], 500);
    assert_eq!(opened["from"], json!(["Ola"]));
    assert_eq!(opened["wrapping"], "gull");
    // Someone else with the link learns nothing: not by opening again, not without a device.
    let (st, other) = open(&app, tok).await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(other.get("amount_nok"), None);
    let (st, _) = call(&app, "POST", &format!("/api/g/{tok}/open"), None, None).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    assert_eq!(rec.0.lock().unwrap().len(), 1);
    assert_eq!(rec.0.lock().unwrap()[0].1, id);

    let (st, sent) = call(
        &app,
        "POST",
        &format!("/api/gifts/{id}/sent"),
        Some(&bearer),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(sent["status"], "sent");
    assert_eq!(sent["total_nok"], 500);

    // The giver still sees it; a stranger with the link does not.
    let (_, public) = call(&app, "GET", &format!("/api/g/{tok}"), Some(&bearer), None).await;
    assert_eq!(public["status"], "sent");
    let (st, _) = call(&app, "GET", &format!("/api/g/{tok}"), None, None).await;
    assert_eq!(st, StatusCode::CONFLICT);
}

#[sqlx::test]
async fn spleis_flow(db: PgPool) {
    let (app, rec) = setup(db);
    let org = device(&app, "a-org").await;
    let b = device(&app, "b").await;
    let c = device(&app, "c").await;
    let late = device(&app, "late").await;

    let (st, gift) = call(
        &app,
        "POST",
        "/api/gifts",
        Some(&org),
        Some(json!({
            "recipient_label": "Kari", "from_label": "Ola", "amount_nok": 200, "theme": "bursdag",
            "spleis": {"min_nok": 100, "max_nok": 500, "deadline": 4_102_444_800i64}
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{gift}");
    let id = gift["id"].as_str().unwrap();
    let tok = gift["token"].as_str().unwrap();
    let join_url = gift["join_url"].as_str().unwrap();
    let jt = join_url.rsplit('/').next().unwrap();

    let (st, preview) = call(&app, "GET", &format!("/api/join/{jt}"), None, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(preview["organizer"], "Ola");
    assert_eq!(preview["open"], true);
    assert_eq!(preview.get("amount_nok"), None);

    // Outside min/max.
    let (st, _) = call(
        &app,
        "POST",
        &format!("/api/join/{jt}"),
        Some(&b),
        Some(json!({"from_label": "Per", "amount_nok": 50})),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    let (st, _) = call(
        &app,
        "POST",
        &format!("/api/join/{jt}"),
        Some(&b),
        Some(json!({"from_label": "Per", "amount_nok": 501})),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    let (st, joined) = call(
        &app,
        "POST",
        &format!("/api/join/{jt}"),
        Some(&b),
        Some(json!({"from_label": "Per", "amount_nok": 300})),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{joined}");
    assert_eq!(joined["is_organizer"], false);
    assert_eq!(joined["my_amount_nok"], 300);
    assert_eq!(
        joined["token"],
        Value::Null,
        "only the organizer gets the recipient's QR"
    );
    let (st, _) = call(
        &app,
        "POST",
        &format!("/api/join/{jt}"),
        Some(&b),
        Some(json!({"from_label": "Per", "amount_nok": 300})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    call(
        &app,
        "POST",
        &format!("/api/join/{jt}"),
        Some(&c),
        Some(json!({"from_label": "Lise", "amount_nok": 100})),
    )
    .await;

    // Before opening nobody sees a total, and nobody sees another giver's share.
    let (_, mine) = call(&app, "GET", &format!("/api/gifts/{id}"), Some(&org), None).await;
    assert_eq!(mine["givers"], 3);
    assert_eq!(mine["my_amount_nok"], 200);
    assert_eq!(mine["total_nok"], Value::Null);
    let (_, list) = call(&app, "GET", "/api/gifts", Some(&c), None).await;
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(list[0]["my_amount_nok"], 100);

    // Not opened yet: nobody can mark their share sent, and only the organizer can cancel.
    let (st, _) = call(
        &app,
        "POST",
        &format!("/api/gifts/{id}/sent"),
        Some(&b),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    let (st, _) = call(&app, "DELETE", &format!("/api/gifts/{id}"), Some(&b), None).await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    // Opening notifies every giver and closes the spleis.
    let (_, opened) = open(&app, tok).await;
    assert_eq!(opened["amount_nok"], 600);
    // Organizer first; the rest by join time (seconds), then name.
    assert_eq!(opened["from"][0], "Ola");
    assert_eq!(opened["from"].as_array().unwrap().len(), 3);
    assert_eq!(
        rec.endpoints(),
        [
            "https://fcm.googleapis.com/fcm/send/a-org",
            "https://fcm.googleapis.com/fcm/send/b",
            "https://fcm.googleapis.com/fcm/send/c"
        ]
    );
    let (st, _) = call(
        &app,
        "POST",
        &format!("/api/join/{jt}"),
        Some(&late),
        Some(json!({"from_label": "Sen", "amount_nok": 100})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    let (_, preview) = call(&app, "GET", &format!("/api/join/{jt}"), None, None).await;
    assert_eq!(preview["open"], false);

    let (_, theirs) = call(&app, "GET", &format!("/api/gifts/{id}"), Some(&b), None).await;
    assert_eq!(theirs["total_nok"], 600);

    // Sent once every giver has sent their share.
    for (who, status) in [(&org, "opened"), (&b, "opened"), (&c, "sent")] {
        let (st, g) = call(
            &app,
            "POST",
            &format!("/api/gifts/{id}/sent"),
            Some(who),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{g}");
        assert_eq!(g["status"], status);
    }
    let (st, _) = call(
        &app,
        "POST",
        &format!("/api/gifts/{id}/sent"),
        Some(&c),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "marking sent again is harmless");
}

#[sqlx::test]
async fn spleis_rejects_bad_limits_and_past_deadline(db: PgPool) {
    let (app, _) = setup(db);
    let org = device(&app, "org").await;
    let base = json!({"recipient_label": "Kari", "from_label": "Ola", "amount_nok": 200, "theme": "annet"});
    for spleis in [
        json!({"min_nok": 300, "max_nok": 100}),
        json!({"deadline": 1}),
        json!({"min_nok": 300}), // the organizer's own 200 is below the minimum
    ] {
        let mut body = base.clone();
        body["spleis"] = spleis;
        let (st, _) = call(&app, "POST", "/api/gifts", Some(&org), Some(body)).await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
    }
}

#[sqlx::test]
async fn auth_and_ownership(db: PgPool) {
    let (app, _) = setup(db);
    let (_, a) = call(&app, "POST", "/api/devices", None, None).await;
    let (_, b) = call(&app, "POST", "/api/devices", None, None).await;
    let (a, b) = (a["bearer"].as_str().unwrap(), b["bearer"].as_str().unwrap());

    let (st, _) = call(&app, "GET", "/api/gifts", None, None).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    let (st, _) = call(&app, "GET", "/api/gifts", Some("nope.nope"), None).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    let (_, g) = call(
        &app,
        "POST",
        "/api/gifts",
        Some(a),
        Some(json!({"recipient_label": "Ola", "from_label": "Kari", "amount_nok": 100, "theme": "bursdag"})),
    )
    .await;
    let (st, _) = call(
        &app,
        "GET",
        &format!("/api/gifts/{}", g["id"].as_str().unwrap()),
        Some(b),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    // Names are one line: they end up in mail subjects.
    let (st, _) = call(
        &app,
        "POST",
        "/api/gifts",
        Some(a),
        Some(
            json!({"recipient_label": "Ola\r\nBcc: x@example.no", "from_label": "Kari",
            "amount_nok": 100, "theme": "bursdag"}),
        ),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
}

#[sqlx::test]
async fn locked_gift_cannot_open(db: PgPool) {
    let (app, rec) = setup(db);
    let bearer = device(&app, "x").await;
    let (_, g) = call(
        &app,
        "POST",
        "/api/gifts",
        Some(&bearer),
        Some(json!({
            "recipient_label": "Kari", "from_label": "Ola", "amount_nok": 300, "message": "Hemmelig",
            "theme": "jul", "unlock_at": 4_102_444_800i64
        })),
    )
    .await;
    let tok = g["token"].as_str().unwrap();

    let (st, _) = open(&app, tok).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert!(rec.0.lock().unwrap().is_empty());
}

#[sqlx::test]
async fn recipient_page_opens_with_a_form_post(db: PgPool) {
    let (app, rec) = setup(db);
    let bearer = device(&app, "x").await;
    let (_, g) = call(
        &app,
        "POST",
        "/api/gifts",
        Some(&bearer),
        Some(json!({
            "recipient_label": "<Kari>", "from_label": "Ola", "amount_nok": 1500,
            "message": "Gratulerer!", "theme": "konfirmasjon", "wrapping": "stripete"
        })),
    )
    .await;
    let tok = g["token"].as_str().unwrap();
    let get = |uri: String| Request::get(uri).body(Body::empty()).unwrap();

    let (st, body) = send(&app, get(format!("/g/{tok}"))).await;
    let page = String::from_utf8(body).unwrap();
    assert_eq!(st, StatusCode::OK);
    assert!(
        page.contains("<h1>&lt;Kari&gt;</h1>") && !page.contains("<Kari>"),
        "escaped: {page}"
    );
    assert!(page.contains("papir-stripete"));
    // The client adds feedback on bad networks, so the page must be allowed to load it.
    assert!(page.contains("src=\"/boot.js\""));
    // Safari's Smart App Banner, opening this gift in the app.
    assert!(
        page.contains("name=\"apple-itunes-app\" content=\"app-id=6844711660, app-argument=")
            && page.contains(&format!("/g/{tok}\">")),
        "{page}"
    );
    let res = app.clone().oneshot(get(format!("/g/{tok}"))).await.unwrap();
    let csp = res.headers()[header::CONTENT_SECURITY_POLICY]
        .to_str()
        .unwrap();
    assert!(
        csp.contains("script-src 'self' 'wasm-unsafe-eval'") && csp.contains("connect-src 'self'")
    );
    assert!(
        !page.contains("Gratulerer"),
        "content hidden before opening"
    );

    let (st, _, opener) = form(&app, &format!("/g/{tok}/open"), None, "").await;
    assert_eq!(st, StatusCode::SEE_OTHER);
    assert_eq!(rec.0.lock().unwrap().len(), 1);
    let opener = opener.unwrap().split(';').next().unwrap().to_string();

    // The opener sees it again and again; the link alone shows nothing more.
    for _ in 0..2 {
        let (_, page) = self::page(&app, &format!("/g/{tok}"), Some(&opener)).await;
        assert!(page.contains("class=\"scene apnet\""));
        assert!(page.contains("Gratulerer!"));
        assert!(page.contains("1\u{202f}500\u{a0}kr"));
    }
    let (st, body) = send(&app, get(format!("/g/{tok}"))).await;
    let page = String::from_utf8(body).unwrap();
    assert_eq!(st, StatusCode::CONFLICT);
    assert!(page.contains("allerede åpnet") && !page.contains("Gratulerer"));
    let (st, _) = call(&app, "GET", &format!("/api/g/{tok}"), None, None).await;
    assert_eq!(st, StatusCode::CONFLICT);
    // The giver may still look.
    let (st, _) = call(&app, "GET", &format!("/api/g/{tok}"), Some(&bearer), None).await;
    assert_eq!(st, StatusCode::OK);

    let (st, _) = send(&app, get("/g/nope".into())).await;
    assert_eq!(st, StatusCode::NOT_FOUND);
}

/// A form post, optionally with a cookie. Returns status, Location and Set-Cookie.
async fn form(
    app: &axum::Router,
    uri: &str,
    cookie: Option<&str>,
    body: &str,
) -> (StatusCode, String, Option<String>) {
    let mut req =
        Request::post(uri).header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
    if let Some(c) = cookie {
        req = req.header(header::COOKIE, c);
    }
    let res = app
        .clone()
        .oneshot(req.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let h = |n| {
        res.headers()
            .get(n)
            .map(|v| v.to_str().unwrap().to_string())
    };
    (
        res.status(),
        h(header::LOCATION).unwrap_or_default(),
        h(header::SET_COOKIE),
    )
}

async fn page(app: &axum::Router, uri: &str, cookie: Option<&str>) -> (StatusCode, String) {
    let mut req = Request::get(uri);
    if let Some(c) = cookie {
        req = req.header(header::COOKIE, c);
    }
    let (st, body) = send(app, req.body(Body::empty()).unwrap()).await;
    (st, String::from_utf8_lossy(&body).into_owned())
}

#[sqlx::test]
async fn giver_app_with_cookie(db: PgPool) {
    let (app, rec) = setup(db);

    // First post makes the device and remembers it in an HttpOnly cookie.
    let (st, location, set_cookie) = form(
        &app,
        "/app/ny",
        None,
        "recipient_label=Mormor&from_label=Ola&amount_nok=1+000&message=Hei&theme=jul\
         &wrapping=kraft&spleis=1&min_nok=100&max_nok=&deadline=2099-12-24",
    )
    .await;
    assert_eq!(st, StatusCode::SEE_OTHER);
    let set_cookie = set_cookie.expect("device cookie");
    assert!(set_cookie.contains("HttpOnly") && set_cookie.contains("SameSite=Lax"));
    let org = set_cookie.split(';').next().unwrap().to_string();
    let id = location.strip_prefix("/app/gave/").unwrap().to_string();

    let (_, home) = page(&app, "/app", Some(&org)).await;
    assert!(home.contains("Til Mormor") && home.contains("id=\"push\""));
    let (st, gift) = page(&app, &location, Some(&org)).await;
    assert_eq!(st, StatusCode::OK);
    assert!(gift.contains("qr.svg") && gift.contains("24.12.2099"));
    let jt = gift
        .split("/app/join/")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap()
        .to_string();

    // The cookie authenticates the JSON API too (the service worker and the WASM client use it).
    let (st, _) = call(&app, "GET", &format!("/api/gifts/{id}"), None, None).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    let req = Request::put("/api/devices/me/push")
        .header(header::COOKIE, &org)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            json!({"endpoint": "https://fcm.googleapis.com/fcm/send/org", "keys": {"p256dh": "k", "auth": "a"}})
                .to_string(),
        ))
        .unwrap();
    assert_eq!(send(&app, req).await.0, StatusCode::NO_CONTENT);

    // Joining: below the minimum re-renders the form with a message, then a valid join.
    let (st, join) = page(&app, &format!("/app/join/{jt}"), None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(join.contains("Spleis til Mormor") && join.contains("min=\"100\""));
    let (st, _, _) = form(
        &app,
        &format!("/app/join/{jt}"),
        None,
        "from_label=Per&amount_nok=50",
    )
    .await;
    assert_eq!(st, StatusCode::OK, "error shown on the form");
    let (st, location, cookie) = form(
        &app,
        &format!("/app/join/{jt}"),
        None,
        "from_label=Per&amount_nok=200",
    )
    .await;
    assert_eq!(st, StatusCode::SEE_OTHER);
    assert_eq!(location, format!("/app/gave/{id}"));
    let per = cookie.unwrap().split(';').next().unwrap().to_string();
    let (_, gift) = page(&app, &location, Some(&per)).await;
    assert!(
        !gift.contains("qr.svg"),
        "only the organizer sees the QR code"
    );

    // Opening notifies the organizer (the only one with push), then both mark their share sent.
    let tok: String = {
        let req = Request::get(format!("/api/gifts/{id}"))
            .header(header::COOKIE, &org)
            .body(Body::empty())
            .unwrap();
        let (_, b) = send(&app, req).await;
        serde_json::from_slice::<Value>(&b).unwrap()["token"]
            .as_str()
            .unwrap()
            .to_string()
    };
    form(&app, &format!("/g/{tok}/open"), None, "").await;
    assert_eq!(rec.endpoints(), ["https://fcm.googleapis.com/fcm/send/org"]);
    let (_, gift) = page(&app, &location, Some(&per)).await;
    assert!(gift.contains("vipps://") && gift.contains("1\u{202f}200\u{a0}kr"));
    // The Vipps link carries the bare number the client copies in the tap.
    assert!(gift.contains("id=\"vipps\"") && gift.contains("data-belop=\"200\""));
    for c in [&org, &per] {
        let (st, _, _) = form(&app, &format!("/app/gave/{id}/sendt"), Some(c), "").await;
        assert_eq!(st, StatusCode::SEE_OTHER);
    }
    let (_, home) = page(&app, "/app", Some(&per)).await;
    assert!(home.contains("Pengene er sendt"));

    // Static PWA pieces are served.
    for uri in [
        "/sw.js",
        "/boot.js",
        "/manifest.webmanifest",
        "/pkg/client_bg.wasm",
    ] {
        assert_eq!(page(&app, uri, None).await.0, StatusCode::OK, "{uri}");
    }
}

#[sqlx::test]
async fn big_files_are_gzipped_only_when_asked(db: PgPool) {
    let app = app(AppState::new(
        db,
        Arc::new(Recorder::default()),
        "https://pengegave.eu",
    ));
    let get = async |uri: &str, accept: Option<&str>| {
        let mut req = Request::get(uri);
        if let Some(a) = accept {
            req = req.header("accept-encoding", a);
        }
        let res = app
            .clone()
            .oneshot(req.body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK, "{uri}");
        let h = |n: &str| res.headers().get(n).map(|v| v.to_str().unwrap().to_owned());
        let (encoding, kind) = (h("content-encoding"), h("content-type"));
        assert_eq!(h("vary").as_deref(), Some("accept-encoding"), "{uri}");
        let body = res.into_body().collect().await.unwrap().to_bytes();
        (encoding, kind, body)
    };
    for uri in [
        "/stil.css",
        "/pkg/client.js",
        "/pkg/client_bg.wasm",
        "/fonts/Fraunces72ptSoft-Regular.otf",
        "/fonts/Fraunces72ptSoft-Italic.otf",
        "/fonts/Fraunces72ptSoft-SemiBold.otf",
    ] {
        let (encoding, kind, raw) = get(uri, None).await;
        assert_eq!(encoding, None, "{uri}");
        for refused in ["br", "gzip;q=0"] {
            let (encoding, _, body) = get(uri, Some(refused)).await;
            assert!(encoding.is_none() && body == raw, "{uri} {refused}");
        }
        let (encoding, packed_kind, packed) = get(uri, Some("gzip, deflate, br, zstd")).await;
        assert_eq!(encoding.as_deref(), Some("gzip"), "{uri}");
        assert_eq!(packed_kind, kind, "{uri}");
        assert!(packed.len() * 4 < raw.len() * 3, "{uri}");
        let mut unpacked = Vec::new();
        std::io::Read::read_to_end(
            &mut flate2::read::GzDecoder::new(&packed[..]),
            &mut unpacked,
        )
        .unwrap();
        assert!(unpacked == raw, "{uri}");
    }
}

#[derive(Default)]
struct Mailbox(Mutex<Vec<(String, String)>>);

impl pengegave::mail::Mailer for Mailbox {
    fn send_code<'a>(
        &'a self,
        to: &'a str,
        code: &'a str,
    ) -> futures_util::future::BoxFuture<'a, Result<(), String>> {
        self.0.lock().unwrap().push((to.into(), code.into()));
        Box::pin(async { Ok(()) })
    }

    fn send_card<'a>(
        &'a self,
        to: &'a str,
        recipient: &'a str,
        pdf: Vec<u8>,
    ) -> futures_util::future::BoxFuture<'a, Result<(), String>> {
        assert!(pdf.starts_with(b"%PDF"));
        self.0
            .lock()
            .unwrap()
            .push((to.into(), format!("kort til {recipient}")));
        Box::pin(async { Ok(()) })
    }
}

impl Mailbox {
    fn last_code(&self) -> String {
        self.0.lock().unwrap().last().unwrap().1.clone()
    }
}

#[sqlx::test]
async fn email_login_joins_devices(db: PgPool) {
    let rec = Arc::new(Recorder::default());
    let mail = Arc::new(Mailbox::default());
    let mut state = AppState::new(db.clone(), rec.clone(), "https://pengegave.eu");
    state.mailer = mail.clone();
    let app = app(state);

    // Two phones, each with a gift made before logging in.
    let phone = device(&app, "phone").await;
    let laptop = device(&app, "laptop").await;
    for (who, to) in [(&phone, "Mormor"), (&laptop, "Morfar")] {
        call(
            &app,
            "POST",
            "/api/gifts",
            Some(who),
            Some(json!({
                "recipient_label": to, "from_label": "Ola", "amount_nok": 100, "theme": "jul"
            })),
        )
        .await;
    }

    let (st, _) = call(
        &app,
        "POST",
        "/api/login",
        Some(&phone),
        Some(json!({"email": "nope"})),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    let (st, _) = call(
        &app,
        "POST",
        "/api/login",
        Some(&phone),
        Some(json!({"email": "  Ola@Example.NO "})),
    )
    .await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    assert_eq!(mail.0.lock().unwrap()[0].0, "ola@example.no");
    let (st, _) = call(
        &app,
        "POST",
        "/api/login",
        Some(&phone),
        Some(json!({"email": "ola@example.no"})),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::TOO_MANY_REQUESTS,
        "one code a minute per device"
    );

    let code = mail.last_code();
    let wrong = if code == "000000" { "111111" } else { "000000" };
    let (st, _) = call(
        &app,
        "POST",
        "/api/login/verify",
        Some(&phone),
        Some(json!({"code": wrong})),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    let (st, _) = call(
        &app,
        "POST",
        "/api/login/verify",
        Some(&phone),
        Some(json!({"code": code})),
    )
    .await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    let (st, _) = call(
        &app,
        "POST",
        "/api/login/verify",
        Some(&phone),
        Some(json!({"code": code})),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "a code works once");

    // The laptop logs in with the same address and brings its gift along.
    call(
        &app,
        "POST",
        "/api/login",
        Some(&laptop),
        Some(json!({"email": "ola@example.no"})),
    )
    .await;
    let (st, _) = call(
        &app,
        "POST",
        "/api/login/verify",
        Some(&laptop),
        Some(json!({"code": mail.last_code()})),
    )
    .await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    for who in [&phone, &laptop] {
        let (_, list) = call(&app, "GET", "/api/gifts", Some(who), None).await;
        assert_eq!(list.as_array().unwrap().len(), 2, "{list}");
    }

    // Opening pushes to every device on the account.
    let (_, list) = call(&app, "GET", "/api/gifts", Some(&phone), None).await;
    let tok = list[0]["token"].as_str().unwrap();
    open(&app, tok).await;
    assert_eq!(
        rec.endpoints(),
        [
            "https://fcm.googleapis.com/fcm/send/laptop",
            "https://fcm.googleapis.com/fcm/send/phone"
        ]
    );

    // Nothing but a keyed hash of the address is stored.
    let stored: Vec<String> =
        sqlx::query_scalar("SELECT email_hash FROM account WHERE email_hash IS NOT NULL")
            .fetch_all(&db)
            .await
            .unwrap();
    assert_eq!(stored.len(), 1);
    assert!(!stored[0].contains('@') && stored[0].len() == 64);

    // Logging out leaves the gifts with the account, not the device.
    let (st, _) = call(&app, "POST", "/api/logout", Some(&laptop), None).await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    let (_, list) = call(&app, "GET", "/api/gifts", Some(&laptop), None).await;
    assert_eq!(list.as_array().unwrap().len(), 0);
    let (_, list) = call(&app, "GET", "/api/gifts", Some(&phone), None).await;
    assert_eq!(list.as_array().unwrap().len(), 2);
}

#[sqlx::test]
async fn login_without_gifts_shows_settings(db: PgPool) {
    let mail = Arc::new(Mailbox::default());
    let mut state = AppState::new(db, Arc::new(Recorder::default()), "https://pengegave.eu");
    state.mailer = mail.clone();
    let app = app(state);

    let (_, _, cookie) = form(&app, "/app/logg-inn", None, "email=ola@example.no").await;
    let cookie = cookie.unwrap();
    let me = cookie.split(';').next().unwrap();
    assert!(
        page(&app, "/app", Some(me))
            .await
            .1
            .contains("Logg inn</a>")
    );
    let code = mail.last_code();
    let (st, loc, _) = form(
        &app,
        "/app/logg-inn/kode",
        Some(me),
        &format!("code={code}"),
    )
    .await;
    assert_eq!((st, loc.as_str()), (StatusCode::SEE_OTHER, "/app"));
    let home = page(&app, "/app", Some(me)).await.1;
    assert!(home.contains("/app/innstillinger") && !home.contains("Logg inn</a>"));
}

#[sqlx::test]
async fn login_code_locks_after_five_tries(db: PgPool) {
    let mail = Arc::new(Mailbox::default());
    let mut state = AppState::new(db, Arc::new(Recorder::default()), "https://pengegave.eu");
    state.mailer = mail.clone();
    let app = app(state);
    let dev = device(&app, "x").await;
    call(
        &app,
        "POST",
        "/api/login",
        Some(&dev),
        Some(json!({"email": "kari@example.no"})),
    )
    .await;
    let code = mail.last_code();
    let wrong = if code == "000000" { "111111" } else { "000000" };
    for _ in 0..5 {
        call(
            &app,
            "POST",
            "/api/login/verify",
            Some(&dev),
            Some(json!({"code": wrong})),
        )
        .await;
    }
    let (st, body) = call(
        &app,
        "POST",
        "/api/login/verify",
        Some(&dev),
        Some(json!({"code": code})),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"], "code expired");
}

/// Asks for two unknown addresses in turn until one is refused; returns how many got through.
/// Give `max` as twice the limit: two separate budgets would not run out by then.
async fn until_refused(app: &Router, paths: [&str; 2], max: usize) -> usize {
    for i in 0..max {
        let req = Request::get(paths[i % 2]).body(Body::empty()).unwrap();
        match send(app, req).await.0 {
            StatusCode::NOT_FOUND => {}
            StatusCode::TOO_MANY_REQUESTS => return i,
            s => panic!("{}: {s}", paths[i % 2]),
        }
    }
    panic!("never refused in {max} requests");
}

#[sqlx::test]
async fn token_routes_are_rate_limited_per_ip(db: PgPool) {
    let state = AppState::new(db, Arc::new(Recorder::default()), "https://pengegave.eu");
    let guesser = app_from(state, [203, 0, 113, 7]);
    // The API and the HTML route share the budget.
    let paths = ["/api/join/gjett", "/app/join/gjett"];
    assert!(until_refused(&guesser, paths, 120).await >= 60);
    // Gifts have a budget of their own, so they still open from this address.
    let (s, _) = call(&guesser, "GET", "/api/g/gjett", None, None).await;
    assert_eq!(s, StatusCode::NOT_FOUND);

    // Another client (as Traefik reports it) still gets through.
    let req = Request::get("/api/join/gjett")
        .header("x-forwarded-for", "198.51.100.1")
        .body(Body::empty())
        .unwrap();
    assert_eq!(send(&guesser, req).await.0, StatusCode::NOT_FOUND);
    // Routes outside the limit stay open for the guesser.
    let req = Request::get("/healthz").body(Body::empty()).unwrap();
    assert_eq!(send(&guesser, req).await.0, StatusCode::OK);
}

#[sqlx::test]
async fn many_phones_behind_one_address_can_open_gifts(db: PgPool) {
    let state = AppState::new(db, Arc::new(Recorder::default()), "https://pengegave.eu");
    let network = app_from(state, [203, 0, 113, 7]);
    let paths = ["/g/gjett", "/api/g/gjett"];
    assert!(until_refused(&network, paths, 1200).await >= 600);
}

#[sqlx::test]
async fn many_phones_behind_one_address_can_log_in(db: PgPool) {
    let mail = Arc::new(Mailbox::default());
    let mut state = AppState::new(db, Arc::new(Recorder::default()), "https://pengegave.eu");
    state.mailer = mail.clone();
    let network = app_from(state, [203, 0, 113, 7]);
    let mut asked = 0;
    let refused = loop {
        let body = format!("email=ola{asked}@example.no");
        match form(&network, "/app/logg-inn", None, &body).await.0 {
            StatusCode::OK if asked < 120 => asked += 1,
            s => break s,
        }
    };
    assert_eq!(refused, StatusCode::TOO_MANY_REQUESTS);
    assert!(asked >= 60, "{asked}");
    assert_eq!(mail.0.lock().unwrap().len(), asked);
    // They all get to type their code: form, code page and check are outside that limit.
    for _ in 0..40 {
        for path in ["/app/logg-inn", "/app/logg-inn/kode"] {
            assert_eq!(page(&network, path, None).await.0, StatusCode::OK);
        }
    }
}

#[sqlx::test]
async fn gift_card_print_design_and_mail(db: PgPool) {
    let mail = Arc::new(Mailbox::default());
    let mut state = AppState::new(
        db.clone(),
        Arc::new(Recorder::default()),
        "https://pengegave.eu",
    );
    state.mailer = mail.clone();
    let app = app(state);

    let (_, location, set_cookie) = form(
        &app,
        "/app/ny",
        None,
        "recipient_label=Mormor&from_label=Ola&amount_nok=500&message=God+jul&theme=jul&wrapping=kraft",
    )
    .await;
    let me = set_cookie.unwrap().split(';').next().unwrap().to_string();
    let card = format!("{location}/kort");

    let (st, html) = page(&app, &card, Some(&me)).await;
    assert_eq!(st, StatusCode::OK);
    assert!(html.contains("<svg") && html.contains("Til Mormor"));
    assert_eq!(page(&app, &card, None).await.0, StatusCode::UNAUTHORIZED);

    // Change the text and the design; the recipient page follows.
    let (st, loc, _) = form(
        &app,
        &card,
        Some(&me),
        "recipient_label=Bestemor&from_label=Ola+og+Kari&message=God+p%C3%A5ske&theme=paske&wrapping=prikkete&storrelse=a5",
    )
    .await;
    assert_eq!(
        (st, loc.as_str()),
        (StatusCode::SEE_OTHER, &*format!("{card}?storrelse=a5"))
    );
    let (_, html) = page(&app, &card, Some(&me)).await;
    assert!(html.contains("#fff1b8"), "påske colours on the card");
    for text in ["Til Bestemor", "fra Ola og Kari", "God påske"] {
        assert!(html.contains(text), "{text}");
    }
    for bad in [
        "recipient_label=X&from_label=Y&theme=nope&wrapping=kraft",
        "recipient_label=+&from_label=Y&theme=jul&wrapping=kraft",
    ] {
        let (st, _, _) = form(&app, &card, Some(&me), bad).await;
        assert_ne!(st, StatusCode::SEE_OTHER, "{bad} is refused");
    }
    let (_, html) = page(&app, &card, Some(&me)).await;
    assert!(html.contains("Til Bestemor") && html.contains("God påske"));

    let req = Request::get(format!("{card}.pdf?storrelse=a4"))
        .header(header::COOKIE, &me)
        .body(Body::empty())
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.headers()[header::CONTENT_TYPE], "application/pdf");

    // Mail goes only to the address the giver logged in with.
    let (st, _, _) = form(
        &app,
        &format!("{card}/send"),
        Some(&me),
        "email=ola@example.no",
    )
    .await;
    assert_eq!(st, StatusCode::OK, "not logged in: error on the page");
    assert!(mail.0.lock().unwrap().is_empty());
    form(&app, "/app/logg-inn", Some(&me), "email=ola@example.no").await;
    let code = mail.last_code();
    form(
        &app,
        "/app/logg-inn/kode",
        Some(&me),
        &format!("code={code}"),
    )
    .await;
    let (st, _, _) = form(
        &app,
        &format!("{card}/send"),
        Some(&me),
        "email=per@example.no",
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(mail.0.lock().unwrap().len(), 1, "no card to someone else");
    let (st, loc, _) = form(
        &app,
        &format!("{card}/send"),
        Some(&me),
        "email=Ola@Example.no&storrelse=a6",
    )
    .await;
    assert_eq!(st, StatusCode::SEE_OTHER);
    assert!(loc.ends_with("sendt=1"));
    assert_eq!(
        mail.0.lock().unwrap().last().unwrap(),
        &(
            "ola@example.no".to_string(),
            "kort til Bestemor".to_string()
        )
    );

    // Once opened, the card is fixed.
    sqlx::query("UPDATE gift SET status = 'opened', opened_at = 1")
        .execute(&db)
        .await
        .unwrap();
    let late = "recipient_label=Per&from_label=Ola&message=Nei&theme=jul&wrapping=kraft";
    let (st, _, _) = form(&app, &card, Some(&me), late).await;
    assert_eq!(st, StatusCode::OK, "the page again, with the reason");
    let (_, html) = page(&app, &card, Some(&me)).await;
    assert!(html.contains("Til Bestemor") && html.contains("fra Ola og Kari"));

    // The recipient page carries the same motif, served as SVG.
    let (st, svg) = page(&app, "/motiv/paske.svg", None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(svg.starts_with("<svg"));
    assert_eq!(
        page(&app, "/motiv/x.svg", None).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        page(&app, "/fonts/Fraunces72ptSoft-Regular.otf", None)
            .await
            .0,
        StatusCode::OK
    );
}

#[sqlx::test]
async fn apple_app_site_association(db: PgPool) {
    let path = "/.well-known/apple-app-site-association";
    let mut state = AppState::new(db, Arc::new(Recorder::default()), "https://pengegave.eu");
    let (st, _) = page(&app(state.clone()), path, None).await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    state.apple_app_id = Some("TEAM123456.eu.pengegave.ios".into());
    let res = app(state)
        .oneshot(Request::get(path).body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.headers()[header::CONTENT_TYPE], "application/json");
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let v: Value = serde_json::from_slice(&body).unwrap();
    let d = &v["applinks"]["details"][0];
    assert_eq!(d["appIDs"][0], "TEAM123456.eu.pengegave.ios");
    assert_eq!(d["components"][0]["/"], "/g/*");
}

#[sqlx::test]
async fn android_asset_links(db: PgPool) {
    let path = "/.well-known/assetlinks.json";
    let mut state = AppState::new(db, Arc::new(Recorder::default()), "https://pengegave.eu");
    let (st, _) = page(&app(state.clone()), path, None).await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    state.android_cert_sha256 = Some("AA:BB, CC:DD".into());
    let res = app(state)
        .oneshot(Request::get(path).body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.headers()[header::CONTENT_TYPE], "application/json");
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let v: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        v[0]["relation"][0],
        "delegate_permission/common.handle_all_urls"
    );
    assert_eq!(v[0]["target"]["package_name"], "eu.pengegave.app");
    assert_eq!(
        v[0]["target"]["sha256_cert_fingerprints"],
        serde_json::json!(["AA:BB", "CC:DD"])
    );
}

#[sqlx::test]
async fn scan_link_and_browser_help(db: PgPool) {
    let (app, _) = setup(db);
    let (_, home) = page(&app, "/app", None).await;
    assert!(home.contains("href=\"/app/skann\""));
    let (st, help) = page(&app, "/app/skann", None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(help.contains("Åpne Kamera"));
}

#[sqlx::test]
async fn purge_deletes_expired_gifts_and_codes(db: PgPool) {
    let (app, _) = setup(db.clone());
    let dev = device(&app, "phone").await;
    let mut ids = vec![];
    for to in ["Mormor", "Morfar"] {
        let (_, g) = call(
            &app,
            "POST",
            "/api/gifts",
            Some(&dev),
            Some(json!({"recipient_label": to, "from_label": "Ola", "amount_nok": 100, "theme": "jul"})),
        )
        .await;
        ids.push(g["id"].as_str().unwrap().to_string());
    }
    // Cancelling shortens the keep time from a year to 30 days.
    let (st, _) = call(
        &app,
        "DELETE",
        &format!("/api/gifts/{}", ids[0]),
        Some(&dev),
        None,
    )
    .await;
    assert!(st.is_success(), "{st}");

    let now = pengegave::now();
    assert_eq!(pengegave::purge(&db, now).await.unwrap(), 0);
    assert_eq!(pengegave::purge(&db, now + 31 * 86400).await.unwrap(), 1);
    let (st, _) = call(
        &app,
        "GET",
        &format!("/api/gifts/{}", ids[0]),
        Some(&dev),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    assert_eq!(pengegave::purge(&db, now + 366 * 86400).await.unwrap(), 1);
}

#[sqlx::test]
async fn archive_delete_and_auto_archive(db: PgPool) {
    let (app, _) = setup(db.clone());
    let new = |to: &str| {
        format!("recipient_label={to}&from_label=Ola&amount_nok=100&theme=jul&wrapping=kraft")
    };
    let (_, loc, set_cookie) = form(&app, "/app/ny", None, &new("Mormor")).await;
    let me = set_cookie.unwrap().split(';').next().unwrap().to_string();
    let sent_id = loc.strip_prefix("/app/gave/").unwrap().to_string();
    let (_, loc, _) = form(&app, "/app/ny", Some(&me), &new("Morfar")).await;
    let cancelled_id = loc.strip_prefix("/app/gave/").unwrap().to_string();
    let (_, loc, _) = form(&app, "/app/ny", Some(&me), &new("Tante")).await;
    let auto_id = loc.strip_prefix("/app/gave/").unwrap().to_string();

    // Open and pay two, cancel one.
    for id in [&sent_id, &auto_id] {
        let req = Request::get(format!("/api/gifts/{id}"))
            .header(header::COOKIE, &me)
            .body(Body::empty())
            .unwrap();
        let tok = serde_json::from_slice::<Value>(&send(&app, req).await.1).unwrap()["token"]
            .as_str()
            .unwrap()
            .to_string();
        open(&app, &tok).await;
        form(&app, &format!("/app/gave/{id}/sendt"), Some(&me), "").await;
    }
    form(
        &app,
        &format!("/app/gave/{cancelled_id}/avbryt"),
        Some(&me),
        "",
    )
    .await;

    // Cancelled lives only under Avbrutt; it can't be archived, but it can be deleted.
    let (_, active) = page(&app, "/app", Some(&me)).await;
    assert!(active.contains("Til Mormor") && !active.contains("Til Morfar"));
    let (_, cancelled) = page(&app, "/app?vis=avbrutt", Some(&me)).await;
    assert!(cancelled.contains("Til Morfar") && !cancelled.contains("Til Mormor"));
    let (st, _, _) = form(
        &app,
        &format!("/app/gave/{cancelled_id}/arkiver"),
        Some(&me),
        "",
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);

    // A sent gift can't be deleted until it is archived.
    let (st, _, _) = form(&app, &format!("/app/gave/{sent_id}/slett"), Some(&me), "").await;
    assert_eq!(st, StatusCode::CONFLICT);
    let (st, loc, _) = form(&app, &format!("/app/gave/{sent_id}/arkiver"), Some(&me), "").await;
    assert_eq!((st, loc.as_str()), (StatusCode::SEE_OTHER, "/app"));
    let (_, active) = page(&app, "/app", Some(&me)).await;
    assert!(!active.contains("Til Mormor"));
    let (_, archive) = page(&app, "/app?vis=arkiv", Some(&me)).await;
    assert!(archive.contains("Til Mormor"));

    // The purge leaves sent gifts alone; it only takes the cancelled one after 30 days.
    let now = pengegave::now();
    assert_eq!(pengegave::purge(&db, now + 400 * 86400).await.unwrap(), 1);
    assert!(
        page(&app, "/app?vis=arkiv", Some(&me))
            .await
            .1
            .contains("Til Mormor")
    );

    // Auto-archive follows the account's setting; off means never.
    let (st, _, _) = form(&app, "/app/innstillinger", Some(&me), "dager=0").await;
    assert_eq!(st, StatusCode::OK, "0 is refused on the page");
    form(&app, "/app/innstillinger", Some(&me), "dager=").await;
    assert_eq!(
        pengegave::auto_archive(&db, now + 400 * 86400)
            .await
            .unwrap(),
        0
    );
    form(&app, "/app/innstillinger", Some(&me), "dager=7").await;
    assert!(
        page(&app, "/app/innstillinger", Some(&me))
            .await
            .1
            .contains("value=\"7\"")
    );
    assert_eq!(
        pengegave::auto_archive(&db, now + 6 * 86400).await.unwrap(),
        0
    );
    assert_eq!(
        pengegave::auto_archive(&db, now + 8 * 86400).await.unwrap(),
        1
    );
    assert!(
        page(&app, "/app?vis=arkiv", Some(&me))
            .await
            .1
            .contains("Til Tante")
    );

    // Deleting from the archive removes it for good.
    let (st, loc, _) = form(&app, &format!("/app/gave/{sent_id}/slett"), Some(&me), "").await;
    assert_eq!(
        (st, loc.as_str()),
        (StatusCode::SEE_OTHER, "/app?vis=arkiv")
    );
    assert_eq!(
        page(&app, &format!("/app/gave/{sent_id}"), Some(&me))
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM gift")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(left, 1, "only Tante's gift is left");
}

#[sqlx::test]
async fn every_response_has_security_headers(db: PgPool) {
    let (app, _) = setup(db);
    for uri in ["/app", "/motiv/jul.svg", "/api/gifts", "/nope"] {
        let res = app
            .clone()
            .oneshot(Request::get(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        let h = res.headers();
        assert!(
            h[header::STRICT_TRANSPORT_SECURITY]
                .to_str()
                .unwrap()
                .contains("max-age="),
            "{uri}"
        );
        assert_eq!(h[header::X_CONTENT_TYPE_OPTIONS], "nosniff", "{uri}");
        assert!(h.contains_key("permissions-policy"), "{uri}");
        assert!(h.contains_key(header::CONTENT_SECURITY_POLICY), "{uri}");
    }
    // A page keeps its own, richer CSP.
    let res = app
        .clone()
        .oneshot(Request::get("/app").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert!(
        res.headers()[header::CONTENT_SECURITY_POLICY]
            .to_str()
            .unwrap()
            .contains("script-src 'self'")
    );
    // The service worker fetches pages and gift details itself; its CSP must allow that.
    let res = app
        .oneshot(Request::get("/sw.js").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert!(
        res.headers()[header::CONTENT_SECURITY_POLICY]
            .to_str()
            .unwrap()
            .contains("connect-src 'self'")
    );
}

#[sqlx::test]
async fn wrong_guesses_never_lock_out_the_owner(db: PgPool) {
    let mail = Arc::new(Mailbox::default());
    let mut state = AppState::new(db, Arc::new(Recorder::default()), "https://pengegave.eu");
    state.mailer = mail.clone();
    let app = app(state);
    let login = |dev: String| {
        let app = app.clone();
        async move {
            call(
                &app,
                "POST",
                "/api/login",
                Some(&dev),
                Some(json!({"email": "ola@example.no"})),
            )
            .await
            .0
        }
    };
    // An attacker burns codes on six devices, every guess wrong.
    for _ in 0..6 {
        let dev = device(&app, "x").await;
        assert_eq!(login(dev.clone()).await, StatusCode::NO_CONTENT);
        for _ in 0..6 {
            call(
                &app,
                "POST",
                "/api/login/verify",
                Some(&dev),
                Some(json!({"code": "0000-0000"})),
            )
            .await;
        }
    }
    // The owner still gets a code, and typing it loosely still works.
    let owner = device(&app, "owner").await;
    let (st, _) = call(
        &app,
        "POST",
        "/api/login",
        Some(&owner),
        Some(json!({"email": "ola@example.no"})),
    )
    .await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    let code = mail.last_code();
    assert_eq!(code.len(), 9, "{code}");
    let typed = code.replace('-', " ").to_lowercase();
    let (st, _) = call(
        &app,
        "POST",
        "/api/login/verify",
        Some(&owner),
        Some(json!({"code": typed})),
    )
    .await;
    assert_eq!(st, StatusCode::NO_CONTENT);
}

#[sqlx::test]
async fn login_codes_per_address_are_capped(db: PgPool) {
    let mail = Arc::new(Mailbox::default());
    let mut state = AppState::new(db, Arc::new(Recorder::default()), "https://pengegave.eu");
    state.mailer = mail.clone();
    // Each sender from its own address, so only the per-address cap applies.
    let mut statuses = Vec::new();
    for i in 0..11u8 {
        let app = app_from(state.clone(), [10, 0, 0, i]);
        let dev = device(&app, "x").await;
        let (st, _) = call(
            &app,
            "POST",
            "/api/login",
            Some(&dev),
            Some(json!({"email": "Ola@example.no"})),
        )
        .await;
        statuses.push(st);
    }
    assert!(
        statuses[..10].iter().all(|s| *s == StatusCode::NO_CONTENT),
        "{statuses:?}"
    );
    assert_eq!(statuses[10], StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(mail.0.lock().unwrap().len(), 10);
}

#[sqlx::test]
async fn push_endpoint_must_be_a_push_service(db: PgPool) {
    let (app, _) = setup(db.clone());
    let dev = device(&app, "x").await;
    for bad in [
        "https://10.0.0.1/x",
        "http://fcm.googleapis.com/x",
        "https://fcm.googleapis.com.evil.example/x",
        "https://evilpush.apple.com/x",
        "https://fcm.googleapis.com:8443/x",
    ] {
        let (st, _) = call(
            &app,
            "PUT",
            "/api/devices/me/push",
            Some(&dev),
            Some(json!({"endpoint": bad, "keys": {"p256dh": "k", "auth": "a"}})),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{bad}");
    }
    for good in [
        "https://web.push.apple.com/abc",
        "https://updates.push.services.mozilla.com/wpush/v2/x",
    ] {
        let (st, _) = call(
            &app,
            "PUT",
            "/api/devices/me/push",
            Some(&dev),
            Some(json!({"endpoint": good, "keys": {"p256dh": "k", "auth": "a"}})),
        )
        .await;
        assert_eq!(st, StatusCode::NO_CONTENT, "{good}");
    }
    // A first-time visitor has no account yet, so no settings link.
    let (st, home) = page(&app, "/app", None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(!home.contains("/app/innstillinger"));
    // An idle anonymous device with no gifts is purged after 30 days.
    let n = || async {
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM device")
            .fetch_one(&db)
            .await
            .unwrap()
    };
    assert_eq!(n().await, 1);
    pengegave::purge(&db, pengegave::now() + 31 * 86400)
        .await
        .unwrap();
    assert_eq!(n().await, 0);
}

#[sqlx::test]
async fn look_follows_the_phone_unless_chosen(db: PgPool) {
    let (app, _) = setup(db);
    let (_, _, set_cookie) = form(
        &app,
        "/app/ny",
        None,
        "recipient_label=Mormor&from_label=Ola&amount_nok=100&theme=jul&wrapping=kraft",
    )
    .await;
    let me = set_cookie.unwrap().split(';').next().unwrap().to_string();
    let (_, home) = page(&app, "/app", Some(&me)).await;
    assert!(home.contains("<body class=\"app\">") && home.contains("prefers-color-scheme: dark"));

    let (st, loc, look) = form(
        &app,
        "/app/innstillinger",
        Some(&me),
        "utseende=kveld&dager=30",
    )
    .await;
    assert_eq!(
        (st, loc.as_str()),
        (StatusCode::SEE_OTHER, "/app/innstillinger?lagret=1")
    );
    let look = look.unwrap().split(';').next().unwrap().to_string();
    assert_eq!(look, "pg_utseende=kveld");
    let both = format!("{me}; {look}");
    let (_, home) = page(&app, "/app", Some(&both)).await;
    assert!(home.contains("<body class=\"app farge-kveld\">"));
    assert!(
        home.contains("content=\"#191815\">"),
        "one theme-color, the dark one"
    );
    // The retired dark default still means dark.
    let (_, home) = page(&app, "/app", Some(&format!("{me}; pg_utseende=dim"))).await;
    assert!(home.contains("<body class=\"app farge-kveld\">"));
    // Anything else falls back to following the phone.
    let (_, home) = page(&app, "/app", Some(&format!("{me}; pg_utseende=<x>"))).await;
    assert!(home.contains("<body class=\"app\">"));
}

#[sqlx::test]
async fn info_pages_and_account_deletion(db: PgPool) {
    let (app, _) = setup(db.clone());
    for (uri, text) in [
        ("/om", "Slik virker det"),
        ("/personvern", "Bogentech AS"),
        ("/hjelp", "support@bogentech.no"),
    ] {
        let (st, body) = page(&app, uri, None).await;
        assert_eq!(st, StatusCode::OK, "{uri}");
        assert!(body.contains(text), "{uri}");
    }
    let (_, home) = page(&app, "/app", None).await;
    assert!(home.contains("href=\"/personvern\""));

    let new = |to: &str| {
        format!("recipient_label={to}&from_label=Ola&amount_nok=100&theme=jul&wrapping=kraft")
    };
    let (_, _, c) = form(&app, "/app/ny", None, &new("Mormor")).await;
    let me = c.unwrap().split(';').next().unwrap().to_string();
    let (_, _, c) = form(&app, "/app/ny", None, &new("Morfar")).await;
    let other = c.unwrap().split(';').next().unwrap().to_string();

    let (_, settings) = page(&app, "/app/innstillinger", Some(&me)).await;
    assert!(settings.contains("/app/slett-konto"));
    let (st, loc, cleared) = form(&app, "/app/slett-konto", Some(&me), "").await;
    assert_eq!((st, loc.as_str()), (StatusCode::SEE_OTHER, "/app"));
    assert!(cleared.unwrap().contains("Max-Age=0"));

    // Everything of mine is gone; the other device keeps its gift.
    let (_, home) = page(&app, "/app", Some(&me)).await;
    assert!(!home.contains("Til Mormor"));
    let (_, home) = page(&app, "/app", Some(&other)).await;
    assert!(home.contains("Til Morfar"));
    let (gifts, devices): (i64, i64) =
        sqlx::query_as("SELECT (SELECT count(*) FROM gift), (SELECT count(*) FROM device)")
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!((gifts, devices), (1, 1));
}

#[sqlx::test]
async fn every_page_links_the_current_icons(db: PgPool) {
    let (app, _) = setup(db);
    for (uri, kind) in [
        ("/ikon.svg", "image/svg+xml"),
        ("/favicon.ico", "image/x-icon"),
        ("/ikon-180.png", "image/png"),
        ("/ikon-512.png", "image/png"),
    ] {
        let res = app
            .clone()
            .oneshot(Request::get(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK, "{uri}");
        assert_eq!(res.headers()[header::CONTENT_TYPE], kind, "{uri}");
    }
    for uri in ["/app", "/personvern", "/app/skann", "/g/finnesikke"] {
        let (_, body) = page(&app, uri, None).await;
        assert!(body.contains("/ikon.svg?v=4"), "{uri}");
        assert!(body.contains("rel=\"apple-touch-icon\""), "{uri}");
    }
}

#[sqlx::test]
async fn opened_gifts_are_received_by_the_opener(db: PgPool) {
    let (app, _) = setup(db);
    let body = "recipient_label=Kari&from_label=Ola&amount_nok=250&theme=jul&wrapping=kraft";
    let (_, loc, set_cookie) = form(&app, "/app/ny", None, body).await;
    let giver = set_cookie.unwrap().split(';').next().unwrap().to_string();
    let id = loc.strip_prefix("/app/gave/").unwrap();
    let req = Request::get(format!("/api/gifts/{id}"))
        .header(header::COOKIE, &giver)
        .body(Body::empty())
        .unwrap();
    let tok = serde_json::from_slice::<Value>(&send(&app, req).await.1).unwrap()["token"]
        .as_str()
        .unwrap()
        .to_string();

    // A first-time visitor who opens the gift gets a device, and the gift is theirs.
    let (st, location, set_cookie) = form(&app, &format!("/g/{tok}/open"), None, "").await;
    assert_eq!(
        (st, location.as_str()),
        (StatusCode::SEE_OTHER, &*format!("/g/{tok}"))
    );
    let kari = set_cookie
        .expect("recipient device")
        .split(';')
        .next()
        .unwrap()
        .to_string();
    let (_, mine) = page(&app, "/app?vis=mottatt", Some(&kari)).await;
    assert!(mine.contains(&format!("href=\"/g/{tok}\"")), "{mine}");
    assert!(mine.contains("Fra Ola") && mine.contains("250\u{a0}kr"));

    // A way out of the gift page, back to the app.
    let (_, gift_page) = page(&app, &format!("/g/{tok}"), Some(&kari)).await;
    assert!(gift_page.contains("href=\"/app\"") && gift_page.contains(">Ferdig</a>"));
    // Not signed in: told to log in, or the gift lives only in this browser.
    assert!(
        gift_page.contains("href=\"/app/logg-inn\"")
            && mine.contains("href=\"/app/logg-inn\">Logg inn</a> for å ta vare")
    );

    // Opening again, by anyone, doesn't move it; the giver never gets it as received.
    let (_, _, other) = form(&app, &format!("/g/{tok}/open"), None, "").await;
    let other = other.unwrap().split(';').next().unwrap().to_string();
    for who in [&other, &giver] {
        let (_, list) = page(&app, "/app?vis=mottatt", Some(who)).await;
        assert!(
            !list.contains(&tok) && list.contains("Gaver du åpner"),
            "{list}"
        );
    }
}

#[sqlx::test]
async fn app_tokens_from_cookies_get_the_push(db: PgPool) {
    let (app, rec) = setup(db);
    let gift = |bearer: String| {
        let app = app.clone();
        async move {
            let (st, g) = call(
                &app,
                "POST",
                "/api/gifts",
                Some(&bearer),
                Some(json!({"recipient_label": "Mormor", "from_label": "Ola", "amount_nok": 500, "theme": "jul", "wrapping": "gull"})),
            )
            .await;
            assert_eq!(st, StatusCode::CREATED, "{g}");
            (
                g["id"].as_str().unwrap().to_string(),
                g["token"].as_str().unwrap().to_string(),
            )
        }
    };
    let new = || async {
        let (_, d) = call(&app, "POST", "/api/devices", None, None).await;
        d["bearer"].as_str().unwrap().to_string()
    };
    let visit = |bearer: &str, cookie: &str| {
        Request::get("/app")
            .header(header::COOKIE, format!("pg_enhet={bearer}; {cookie}"))
            .body(Body::empty())
            .unwrap()
    };
    let token = "ab".repeat(32);
    let fcm = "dQw4w9WgXcQ:APA91bH-x_".repeat(6);
    let (old, phone, android) = (new().await, new().await, new().await);
    // Logged in as someone else earlier on the same phone, then here: only the latest keeps it.
    send(&app, visit(&old, &format!("apns={token}"))).await;
    send(&app, visit(&phone, &format!("apns={token}"))).await;
    send(&app, visit(&phone, "apns=not-hex")).await; // ignored, the good one stays
    send(&app, visit(&old, &format!("fcm={fcm}"))).await;
    send(&app, visit(&android, &format!("fcm={fcm}"))).await;
    send(&app, visit(&android, "fcm=no<html>")).await;
    let (_, tok_old) = gift(old).await;
    let (id, tok) = gift(phone).await;
    let (id_a, tok_a) = gift(android).await;
    form(&app, &format!("/g/{tok_old}/open"), None, "").await;
    form(&app, &format!("/g/{tok}/open"), None, "").await;
    form(&app, &format!("/g/{tok_a}/open"), None, "").await;
    assert_eq!(
        rec.endpoints(),
        [format!("apns:{token}"), format!("fcm:{fcm}")]
    );
    let sent = rec.0.lock().unwrap().clone();
    assert_eq!(sent[0].1, id);
    assert_eq!(sent[1].1, id_a);
}

#[sqlx::test]
async fn failed_pages_are_pages(db: PgPool) {
    let (app, _) = setup(db);
    let (st, body) = page(&app, "/app/finnes-ikke", None).await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    assert!(body.contains("Fant ikke siden") && body.contains("href=\"/app\""));
    // A gift that is not this device's: a page with a way in, not the API's JSON.
    let (st, body) = page(
        &app,
        "/app/gave/01a25f4d-d1f8-77c7-a92d-e25d4767d211/kort",
        None,
    )
    .await;
    assert!(
        st.is_client_error() && body.contains("<h1 class=\"hode\">"),
        "{st}"
    );
    // The API keeps answering in JSON.
    let (st, body) = page(
        &app,
        "/api/gifts/01a25f4d-d1f8-77c7-a92d-e25d4767d211",
        None,
    )
    .await;
    assert!(st.is_client_error() && body.starts_with('{'), "{st} {body}");
}

/// Starts a POST and hangs up at once, as a phone that loses its connection.
fn post_and_hang_up(app: &Router, uri: &str, bearer: &str) {
    let req = Request::post(uri)
        .header(header::AUTHORIZATION, format!("Bearer {bearer}"))
        .body(Body::empty())
        .unwrap();
    let answered = futures_util::FutureExt::now_or_never(app.clone().oneshot(req));
    assert!(answered.is_none(), "{uri} answered before the hang-up");
}

async fn soon(what: &str, done: impl AsyncFn() -> bool) {
    for _ in 0..100 {
        if done().await {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("never happened: {what}");
}

/// An unopened spleis by `givers`, the first as organizer: (gift id, token).
async fn spleis_of(app: &Router, givers: &[String]) -> (String, String) {
    let (st, gift) = call(
        app,
        "POST",
        "/api/gifts",
        Some(&givers[0]),
        Some(json!({
            "recipient_label": "Kari", "from_label": "Ola", "amount_nok": 200, "theme": "bursdag",
            "spleis": {"deadline": 4_102_444_800i64}
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{gift}");
    let jt = gift["join_url"].as_str().unwrap().rsplit('/').next();
    for g in &givers[1..] {
        let (st, _) = call(
            app,
            "POST",
            &format!("/api/join/{}", jt.unwrap()),
            Some(g),
            Some(json!({"from_label": "Per", "amount_nok": 300})),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
    }
    let s = |k: &str| gift[k].as_str().unwrap().to_string();
    (s("id"), s("token"))
}

#[sqlx::test]
async fn a_lost_connection_stops_nothing_halfway(db: PgPool) {
    let (app, rec) = setup(db);
    let giver = device(&app, "org").await;
    let opener = device(&app, "opener").await;
    let (id, tok) = spleis_of(&app, std::slice::from_ref(&giver)).await;

    post_and_hang_up(&app, &format!("/api/g/{tok}/open"), &opener);
    soon("the giver's push", async || !rec.endpoints().is_empty()).await;

    post_and_hang_up(&app, &format!("/api/gifts/{id}/sent"), &giver);
    soon("the gift is sent", async || {
        let uri = format!("/api/gifts/{id}");
        call(&app, "GET", &uri, Some(&giver), None).await.1["status"] == "sent"
    })
    .await;
}

#[sqlx::test]
async fn a_share_and_its_gift_are_sent_together(db: PgPool) {
    let (app, _) = setup(db.clone());
    let giver = device(&app, "org").await;
    let (id, tok) = spleis_of(&app, std::slice::from_ref(&giver)).await;
    open(&app, &tok).await;
    let uri = format!("/api/gifts/{id}/sent");

    // The database fails on the second write: the first must not stand alone.
    sqlx::raw_sql(
        "CREATE FUNCTION fail() RETURNS trigger LANGUAGE plpgsql AS \
         $$ BEGIN RAISE EXCEPTION 'down'; END $$; \
         CREATE TRIGGER down BEFORE UPDATE ON gift FOR EACH ROW EXECUTE FUNCTION fail()",
    )
    .execute(&db)
    .await
    .unwrap();
    let (st, _) = call(&app, "POST", &uri, Some(&giver), None).await;
    assert_eq!(st, StatusCode::INTERNAL_SERVER_ERROR);
    sqlx::query("DROP TRIGGER down ON gift")
        .execute(&db)
        .await
        .unwrap();

    let (st, gift) = call(&app, "POST", &uri, Some(&giver), None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(gift["status"], "sent");
}

#[sqlx::test]
async fn givers_marking_at_the_same_moment_finish_the_gift(db: PgPool) {
    let (app, _) = setup(db.clone());
    let mut givers = Vec::new();
    for name in ["a", "b", "c", "d", "e"] {
        givers.push(device(&app, name).await);
    }
    let (id, tok) = spleis_of(&app, &givers).await;
    open(&app, &tok).await;
    // Slow commits, so each giver looks for unsent shares while the others are not yet visible.
    sqlx::raw_sql(
        "CREATE FUNCTION slow() RETURNS trigger LANGUAGE plpgsql AS \
         $$ BEGIN PERFORM pg_sleep(0.1); RETURN NULL; END $$; \
         CREATE CONSTRAINT TRIGGER slow AFTER UPDATE ON contribution \
         DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION slow()",
    )
    .execute(&db)
    .await
    .unwrap();
    let uri = format!("/api/gifts/{id}/sent");
    let all = givers
        .iter()
        .map(|g| call(&app, "POST", &uri, Some(g), None));
    for (st, _) in futures_util::future::join_all(all).await {
        assert_eq!(st, StatusCode::OK);
    }
    let (_, gift) = call(
        &app,
        "GET",
        &format!("/api/gifts/{id}"),
        Some(&givers[0]),
        None,
    )
    .await;
    assert_eq!(gift["status"], "sent");
}
