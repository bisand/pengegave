//! End to end: device -> gift -> open (once) -> sent.

use std::sync::{Arc, Mutex};

use axum::{
    body::Body,
    http::{Request, StatusCode, header},
};
use http_body_util::BodyExt;
use pengegave::{
    AppState, app, migrate,
    notify::{Notifier, PushTarget},
};
use serde_json::{Value, json};
use sqlx::sqlite::SqlitePoolOptions;
use tower::ServiceExt;

#[derive(Default)]
struct Recorder(Mutex<Vec<String>>);

impl Notifier for Recorder {
    fn gift_opened(&self, _: &PushTarget, gift_id: &str) {
        self.0.lock().unwrap().push(gift_id.to_string());
    }
}

async fn setup() -> (axum::Router, Arc<Recorder>) {
    let db = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    migrate(&db).await.unwrap();
    let rec = Arc::new(Recorder::default());
    (
        app(AppState::new(db, rec.clone(), "https://pengegave.eu")),
        rec,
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
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[tokio::test]
async fn full_gift_flow() {
    let (app, rec) = setup().await;

    let (st, dev) = call(&app, "POST", "/api/devices", None, None).await;
    assert_eq!(st, StatusCode::CREATED);
    let bearer = dev["bearer"].as_str().unwrap().to_string();

    let (st, _) = call(
        &app,
        "PUT",
        "/api/devices/me/push",
        Some(&bearer),
        Some(json!({"endpoint": "https://push.example/abc", "p256dh": "k", "auth": "a"})),
    )
    .await;
    assert_eq!(st, StatusCode::NO_CONTENT);

    let (st, gift) = call(
        &app,
        "POST",
        "/api/gifts",
        Some(&bearer),
        Some(json!({
            "recipient_label": "Mormor", "amount_nok": 500, "message": "God jul!", "theme": "jul"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let id = gift["id"].as_str().unwrap();
    let tok = gift["token"].as_str().unwrap();
    assert_eq!(gift["url"], format!("https://pengegave.eu/g/{tok}"));

    // Opening twice notifies once.
    let (st, opened) = call(&app, "POST", &format!("/api/g/{tok}/open"), None, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(opened["status"], "opened");
    call(&app, "POST", &format!("/api/g/{tok}/open"), None, None).await;
    assert_eq!(rec.0.lock().unwrap().as_slice(), [id.to_string()]);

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

    let (_, public) = call(&app, "GET", &format!("/api/g/{tok}"), None, None).await;
    assert_eq!(public["status"], "sent");
}

#[tokio::test]
async fn auth_and_ownership() {
    let (app, _) = setup().await;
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
        Some(json!({
            "recipient_label": "Ola", "amount_nok": 100, "theme": "bursdag"
        })),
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
}

#[tokio::test]
async fn locked_gift_hides_content() {
    let (app, rec) = setup().await;
    let (_, d) = call(&app, "POST", "/api/devices", None, None).await;
    let bearer = d["bearer"].as_str().unwrap();
    let (_, g) = call(
        &app,
        "POST",
        "/api/gifts",
        Some(bearer),
        Some(json!({
            "recipient_label": "Kari", "amount_nok": 300, "message": "Hemmelig", "theme": "jul",
            "unlock_at": 4_102_444_800i64
        })),
    )
    .await;
    let tok = g["token"].as_str().unwrap();

    let (_, public) = call(&app, "GET", &format!("/api/g/{tok}"), None, None).await;
    assert_eq!(public["message"], Value::Null);
    assert_eq!(public["amount_nok"], 0);
    let (st, _) = call(&app, "POST", &format!("/api/g/{tok}/open"), None, None).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert!(rec.0.lock().unwrap().is_empty());
}
