//! End to end through the router, on a fresh Postgres database per test
//! (`#[sqlx::test]` needs DATABASE_URL pointing at a server it may create databases on).

use std::sync::{Arc, Mutex};

use axum::{
    body::Body,
    http::{Request, StatusCode, header},
};
use http_body_util::BodyExt;
use pengegave::{
    AppState, app,
    notify::{Notifier, PushTarget},
};
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;

#[derive(Default)]
struct Recorder(Mutex<Vec<(String, String)>>);

impl Notifier for Recorder {
    fn gift_opened(&self, target: &PushTarget, gift_id: &str) {
        self.0
            .lock()
            .unwrap()
            .push((target.endpoint.clone(), gift_id.to_string()));
    }
}

impl Recorder {
    fn endpoints(&self) -> Vec<String> {
        let mut e: Vec<_> = self.0.lock().unwrap().iter().map(|r| r.0.clone()).collect();
        e.sort();
        e
    }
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

/// A device with a push subscription at `https://push.example/{name}`.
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
            json!({"endpoint": format!("https://push.example/{name}"), "p256dh": "k", "auth": "a"}),
        ),
    )
    .await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    bearer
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
    let (st, opened) = call(&app, "POST", &format!("/api/g/{tok}/open"), None, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(opened["status"], "opened");
    assert_eq!(opened["amount_nok"], 500);
    assert_eq!(opened["from"], json!(["Ola"]));
    assert_eq!(opened["wrapping"], "gull");
    call(&app, "POST", &format!("/api/g/{tok}/open"), None, None).await;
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

    let (_, public) = call(&app, "GET", &format!("/api/g/{tok}"), None, None).await;
    assert_eq!(public["status"], "sent");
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
    let (_, opened) = call(&app, "POST", &format!("/api/g/{tok}/open"), None, None).await;
    assert_eq!(opened["amount_nok"], 600);
    // Organizer first; the rest by join time (seconds), then name.
    assert_eq!(opened["from"][0], "Ola");
    assert_eq!(opened["from"].as_array().unwrap().len(), 3);
    assert_eq!(
        rec.endpoints(),
        [
            "https://push.example/a-org",
            "https://push.example/b",
            "https://push.example/c"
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

    let (st, _) = call(&app, "POST", &format!("/api/g/{tok}/open"), None, None).await;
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
    assert!(page.contains("Til &lt;Kari&gt;"), "escaped: {page}");
    assert!(page.contains("papir-stripete"));
    assert!(
        !page.contains("Gratulerer"),
        "content hidden before opening"
    );

    let post = Request::post(format!("/g/{tok}/open"))
        .body(Body::empty())
        .unwrap();
    let (st, _) = send(&app, post).await;
    assert_eq!(st, StatusCode::SEE_OTHER);
    assert_eq!(rec.0.lock().unwrap().len(), 1);

    let (_, body) = send(&app, get(format!("/g/{tok}"))).await;
    let page = String::from_utf8(body).unwrap();
    assert!(page.contains("class=\"scene apnet\""));
    assert!(page.contains("Gratulerer!"));
    assert!(page.contains("1\u{202f}500\u{a0}kr"));

    let (st, _) = send(&app, get("/g/nope".into())).await;
    assert_eq!(st, StatusCode::NOT_FOUND);
}
