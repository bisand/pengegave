//! The admin pages through their own router: who gets in, and what they can change.

use std::sync::{Arc, Mutex};

use axum::{
    Extension, Router,
    body::Body,
    extract::ConnectInfo,
    http::{Request, StatusCode, header},
    response::Response,
};
use futures_util::future::BoxFuture;
use http_body_util::BodyExt;
use pengegave::{AppState, admin, mail::Mailer, notify::LogNotifier, now, purge};
use sqlx::PgPool;
use tower::ServiceExt;

const BOSS: &str = "sjef@example.no";

#[derive(Default)]
struct Mailbox(Mutex<Vec<(String, String)>>);

impl Mailer for Mailbox {
    fn send_code<'a>(&'a self, to: &'a str, code: &'a str) -> BoxFuture<'a, Result<(), String>> {
        self.0.lock().unwrap().push((to.into(), code.into()));
        Box::pin(async { Ok(()) })
    }
}

struct Pages {
    app: Router,
    db: PgPool,
    state: AppState,
    mail: Arc<Mailbox>,
}

async fn setup(db: PgPool) -> Pages {
    let mail = Arc::new(Mailbox::default());
    let mut state = AppState::new(db.clone(), Arc::new(LogNotifier), "https://pengegave.eu");
    state.mailer = mail.clone();
    admin::first_admin(&state, BOSS).await.unwrap();
    Pages {
        app: admin::app(state.clone(), Some("sjef@github, Annen@github")),
        db,
        state,
        mail,
    }
}

fn request(method: &str, uri: &str, cookie: &str) -> axum::http::request::Builder {
    Request::builder()
        .method(method)
        .uri(uri)
        .header("tailscale-user-login", "sjef@github")
        .header("sec-fetch-site", "same-origin")
        .header(header::COOKIE, cookie)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
}

fn set_cookie(res: &Response) -> String {
    let c = res.headers()[header::SET_COOKIE].to_str().unwrap();
    for flag in [
        "__Host-pg_admin=",
        "; Secure",
        "; HttpOnly",
        "; SameSite=Strict",
        "; Path=/",
    ] {
        assert!(c.contains(flag), "{c}");
    }
    c.split(';').next().unwrap().to_string()
}

fn location(res: &Response) -> &str {
    res.headers()[header::LOCATION].to_str().unwrap()
}

impl Pages {
    async fn go(&self, method: &str, uri: &str, cookie: &str, form: &str) -> Response {
        let req = request(method, uri, cookie).body(Body::from(form.to_string()));
        self.app.clone().oneshot(req.unwrap()).await.unwrap()
    }

    async fn read(&self, uri: &str, cookie: &str) -> String {
        let res = self.go("GET", uri, cookie, "").await;
        assert_eq!(res.status(), StatusCode::OK, "{uri}");
        let body = res.into_body().collect().await.unwrap().to_bytes();
        String::from_utf8(body.to_vec()).unwrap()
    }

    /// Asks for a code to `email`: the waiting browser's cookie.
    async fn ask(&self, email: &str) -> String {
        let res = self
            .go("POST", "/logg-inn", "", &format!("email={email}"))
            .await;
        assert_eq!(location(&res), "/logg-inn/kode");
        set_cookie(&res)
    }

    async fn sign_in(&self) -> String {
        let waiting = self.ask(BOSS).await;
        let code = self.mail.0.lock().unwrap().last().unwrap().1.clone();
        let res = self
            .go("POST", "/logg-inn/kode", &waiting, &format!("kode={code}"))
            .await;
        assert_eq!(location(&res), "/");
        let cookie = set_cookie(&res);
        assert_ne!(cookie, waiting, "a new secret after the login");
        cookie
    }

    async fn account(&self, id: &str, email: Option<&str>) {
        sqlx::query("INSERT INTO account (id, email_hash, created_at) VALUES ($1, $2, $3)")
            .bind(id)
            .bind(email.map(|e| pengegave::login::email_hash(&self.state.email_key, e)))
            .bind(now())
            .execute(&self.db)
            .await
            .unwrap();
    }

    /// A gift by the first of `givers`, a spleis when there are more.
    async fn gift(&self, id: &str, status: &str, givers: &[&str]) {
        sqlx::query(
            "INSERT INTO gift (id, token, account_id, recipient_label, theme, wrapping, status, \
             created_at, purge_after, join_token) \
             VALUES ($1, 'tok-' || $1, $2, 'Mor <b>', 'jul', 'gull', $3, $4, $4 + 1000, $5)",
        )
        .bind(id)
        .bind(givers[0])
        .bind(status)
        .bind(now())
        .bind((givers.len() > 1).then(|| format!("join-{id}")))
        .execute(&self.db)
        .await
        .unwrap();
        for g in givers {
            sqlx::query("INSERT INTO contribution VALUES ($1, $2, 'Fra ' || $2, 500, NULL, $3)")
                .bind(id)
                .bind(g)
                .bind(now())
                .execute(&self.db)
                .await
                .unwrap();
        }
    }

    async fn status(&self, id: &str) -> Option<String> {
        sqlx::query_scalar("SELECT status FROM gift WHERE id = $1")
            .bind(id)
            .fetch_optional(&self.db)
            .await
            .unwrap()
    }

    async fn count(&self, sql: &str) -> i64 {
        sqlx::query_scalar(sql).fetch_one(&self.db).await.unwrap()
    }
}

const READS: [&str; 7] = [
    "/",
    "/gaver",
    "/gaver/1",
    "/brukere",
    "/brukere/a",
    "/logg",
    "/utseende",
];
const WRITES: [&str; 11] = [
    "/gaver/1/kort",
    "/gaver/1/avbryt",
    "/gaver/1/sendt",
    "/gaver/1/fjern",
    "/gaver/1/slett",
    "/brukere/finn",
    "/brukere/a/logg-ut",
    "/brukere/a/admin?til=ja",
    "/brukere/a/slett",
    "/utseende",
    "/logg-ut",
];

#[sqlx::test]
async fn nothing_opens_without_signing_in(db: PgPool) {
    let p = setup(db).await;
    p.account("a", Some("a@example.no")).await;
    p.gift("1", "created", &["a"]).await;
    let waiting = p.ask(BOSS).await; // asked for a code, has not typed it
    for cookie in ["", "__Host-pg_admin=feil", waiting.as_str()] {
        for (method, uris) in [("GET", &READS[..]), ("POST", &WRITES[..])] {
            for uri in uris {
                let res = p.go(method, uri, cookie, "").await;
                assert_eq!(res.status(), StatusCode::SEE_OTHER, "{method} {uri}");
                assert_eq!(location(&res), "/logg-inn", "{method} {uri}");
            }
        }
    }
    assert_eq!(p.status("1").await.as_deref(), Some("created"));
    assert_eq!(
        p.count("SELECT COUNT(*) FROM account WHERE is_admin").await,
        1
    );

    // The public site has no route to any of it.
    let public = pengegave::app(p.state.clone()).layer(Extension(ConnectInfo(
        std::net::SocketAddr::from(([127, 0, 0, 1], 1)),
    )));
    let cookie = p.sign_in().await;
    for uri in ["/gaver", "/brukere", "/logg", "/logg-inn", "/admin.css"] {
        let req = request("GET", uri, &cookie).body(Body::empty()).unwrap();
        let res = public.clone().oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND, "{uri}");
    }
}

#[sqlx::test]
async fn only_listed_people_and_only_our_own_forms(db: PgPool) {
    let p = setup(db).await;
    let cookie = p.sign_in().await;
    let send = async |method: &str, who: Option<&str>, site: Option<&str>| {
        let mut req = Request::builder()
            .method(method)
            .uri("/utseende")
            .header(header::COOKIE, &cookie)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
        for (name, v) in [("tailscale-user-login", who), ("sec-fetch-site", site)] {
            if let Some(v) = v {
                req = req.header(name, v);
            }
        }
        let req = req.body(Body::from("utseende=nord")).unwrap();
        p.app.clone().oneshot(req).await.unwrap().status()
    };
    assert_eq!(
        send("GET", Some("annen@github"), None).await,
        StatusCode::OK
    );
    // A machine (no user) and someone else in the tailnet, even with a valid session.
    for who in [None, Some(""), Some("ukjent@github")] {
        assert_eq!(send("GET", who, None).await, StatusCode::FORBIDDEN);
    }
    let me = Some("sjef@github");
    assert_eq!(
        send("POST", me, Some("same-origin")).await,
        StatusCode::SEE_OTHER
    );
    // Other machines in the tailnet count as the same site.
    for site in [None, Some("same-site"), Some("cross-site"), Some("none")] {
        assert_eq!(send("POST", me, site).await, StatusCode::FORBIDDEN);
    }
}

#[sqlx::test]
async fn codes_go_only_to_admins_and_die_after_five_tries(db: PgPool) {
    let p = setup(db).await;
    p.account("a", Some("a@example.no")).await;
    let stranger = p.ask("a@example.no").await; // same answer, no mail
    assert!(p.mail.0.lock().unwrap().is_empty());
    let res = p
        .go("POST", "/logg-inn/kode", &stranger, "kode=AAAA-AAAA")
        .await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);

    let waiting = p.ask(BOSS).await;
    let code = p.mail.0.lock().unwrap().last().unwrap().1.clone();
    for _ in 0..5 {
        let res = p
            .go("POST", "/logg-inn/kode", &waiting, "kode=AAAA-AAAA")
            .await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    }
    let right = format!("kode={code}");
    let res = p.go("POST", "/logg-inn/kode", &waiting, &right).await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST, "locked");
}

#[sqlx::test]
async fn sessions_end(db: PgPool) {
    let p = setup(db).await;
    let gone = async |cookie: &str| p.go("GET", "/", cookie, "").await.status() == 303;

    let idle = p.sign_in().await;
    assert!(!gone(&idle).await);
    sqlx::query("UPDATE admin_session SET seen_at = seen_at - 1801")
        .execute(&p.db)
        .await
        .unwrap();
    assert!(gone(&idle).await);

    let old = p.sign_in().await;
    sqlx::query("UPDATE admin_session SET expires_at = $1")
        .bind(now() - 1)
        .execute(&p.db)
        .await
        .unwrap();
    assert!(gone(&old).await);
    purge(&p.db, now()).await.unwrap();
    assert_eq!(p.count("SELECT COUNT(*) FROM admin_session").await, 0);

    let left = p.sign_in().await;
    p.go("POST", "/logg-ut", &left, "").await;
    assert!(gone(&left).await);

    let fired = p.sign_in().await;
    sqlx::query("UPDATE account SET is_admin = false")
        .execute(&p.db)
        .await
        .unwrap();
    assert!(gone(&fired).await);
}

#[sqlx::test]
async fn gifts_can_be_changed(db: PgPool) {
    let p = setup(db).await;
    for a in ["a", "b"] {
        p.account(a, None).await;
    }
    p.gift("1", "created", &["a", "b"]).await;
    p.gift("2", "created", &["a"]).await;
    p.gift("3", "opened", &["a", "b"]).await;
    let c = p.sign_in().await;

    // Names are escaped, and the link that opens the gift is nowhere.
    let html = p.read("/gaver/1", &c).await;
    assert!(html.contains("Mor &lt;b&gt;") && !html.contains("Mor <b>"));
    assert!(!html.contains("tok-1") && !html.contains("join-1"));
    assert!(!html.contains("<script") && !html.contains("style="));

    let edit = "til=Mormor&fra=Ola&hilsen=Hei&tema=jul&papir=gull";
    let res = p.go("POST", "/gaver/1/kort", &c, edit).await;
    assert_eq!(location(&res), "/gaver/1?lagret=1");
    let html = p.read("/gaver/1", &c).await;
    assert!(html.contains("Til Mormor") && html.contains("<q>Hei</q>"));

    // Out of a spleis: not the organizer, and not once it is opened.
    let res = p.go("POST", "/gaver/1/fjern", &c, "konto=a").await;
    assert_eq!(res.status(), StatusCode::CONFLICT);
    let res = p.go("POST", "/gaver/3/fjern", &c, "konto=b").await;
    assert_eq!(res.status(), StatusCode::CONFLICT);
    p.go("POST", "/gaver/1/fjern", &c, "konto=b").await;
    let left = "SELECT COUNT(*) FROM contribution WHERE gift_id = '1'";
    assert_eq!(p.count(left).await, 1);

    // Sent when the last share is.
    p.go("POST", "/gaver/3/sendt", &c, "konto=a").await;
    assert_eq!(p.status("3").await.as_deref(), Some("opened"));
    p.go("POST", "/gaver/3/sendt", &c, "konto=b").await;
    assert_eq!(p.status("3").await.as_deref(), Some("sent"));
    let res = p.go("POST", "/gaver/3/avbryt", &c, "").await;
    assert_eq!(res.status(), StatusCode::CONFLICT);

    p.go("POST", "/gaver/2/avbryt", &c, "").await;
    assert_eq!(p.status("2").await.as_deref(), Some("cancelled"));
    p.go("POST", "/gaver/2/slett", &c, "").await;
    assert_eq!(p.status("2").await, None);

    let log = p.read("/logg", &c).await;
    assert!(log.contains("Slettet gave") && log.contains("sjef@github"));
    assert!(log.contains("Avbrøt gave (gikk ikke)"));
}

#[sqlx::test]
async fn users_can_be_changed(db: PgPool) {
    let p = setup(db).await;
    p.account("a", Some("a@example.no")).await;
    p.account("b", None).await;
    p.gift("1", "created", &["a", "b"]).await;
    for (d, a) in [("d1", "a"), ("d2", "b")] {
        sqlx::query(
            "INSERT INTO device (id, account_id, secret_hash, created_at) VALUES ($1, $2, 'x', 1)",
        )
        .bind(d)
        .bind(a)
        .execute(&p.db)
        .await
        .unwrap();
    }
    let c = p.sign_in().await;
    for uri in READS {
        p.read(uri, &c).await;
    }

    let res = p
        .go("POST", "/brukere/finn", &c, "email=%20A@example.no")
        .await;
    assert_eq!(location(&res), "/brukere/a");
    let res = p
        .go("POST", "/brukere/finn", &c, "email=x@example.no")
        .await;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);

    // Signing out would cost an anonymous user their gifts.
    p.go("POST", "/brukere/b/logg-ut", &c, "").await;
    assert_eq!(p.count("SELECT COUNT(*) FROM device").await, 2);
    p.go("POST", "/brukere/a/logg-ut", &c, "").await;
    assert_eq!(p.count("SELECT COUNT(*) FROM device").await, 1);

    let res = p.go("POST", "/brukere/b/admin?til=ja", &c, "").await;
    assert_eq!(res.status(), StatusCode::CONFLICT, "no address");
    p.go("POST", "/brukere/a/admin?til=ja", &c, "").await;
    assert_eq!(
        p.count("SELECT COUNT(*) FROM account WHERE is_admin").await,
        2
    );
    let res = p.go("POST", "/brukere/a/slett", &c, "").await;
    assert_eq!(res.status(), StatusCode::CONFLICT, "an admin");
    p.go("POST", "/brukere/a/admin?til=nei", &c, "").await;
    let me: String = sqlx::query_scalar("SELECT id FROM account WHERE is_admin")
        .fetch_one(&p.db)
        .await
        .unwrap();
    let res = p
        .go("POST", &format!("/brukere/{me}/admin?til=nei"), &c, "")
        .await;
    assert_eq!(res.status(), StatusCode::CONFLICT, "yourself");

    p.go("POST", "/brukere/a/slett", &c, "").await;
    assert_eq!(
        p.count("SELECT COUNT(*) FROM account WHERE id = 'a'").await,
        0
    );
    assert_eq!(p.status("1").await, None);

    // Seeding again changes nothing while there is an admin.
    admin::first_admin(&p.state, "ny@example.no").await.unwrap();
    assert_eq!(
        p.count("SELECT COUNT(*) FROM account WHERE is_admin").await,
        1
    );
}

#[sqlx::test]
async fn lists_filter_search_and_page(db: PgPool) {
    let p = setup(db).await;
    p.account("a", None).await;
    for i in 0..60 {
        let status = if i % 2 == 0 { "created" } else { "sent" };
        p.gift(&format!("{i:03}"), status, &["a"]).await;
    }
    let c = p.sign_in().await;
    let rows = |html: &str| html.matches("<td><a href=\"/gaver/").count();
    let first = p.read("/gaver", &c).await;
    assert_eq!(rows(&first), 50);
    assert!(first.contains("etter=010"));
    assert_eq!(rows(&p.read("/gaver?etter=010", &c).await), 10);
    assert_eq!(rows(&p.read("/gaver?vis=sent", &c).await), 30);
    assert_eq!(rows(&p.read("/gaver?q=FRA%20A", &c).await), 50);
    assert_eq!(
        rows(&p.read("/gaver?q=%25", &c).await),
        0,
        "% is not a wildcard"
    );
    let odd = p.read("/gaver?q=%22%3E%3Cb%3E", &c).await;
    assert!(odd.contains("value=\"&quot;&gt;&lt;b&gt;\"") && odd.contains("q=%22%3E%3Cb%3E"));
}
