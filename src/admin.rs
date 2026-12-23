//! The admin pages: every user and every gift, on a listener of their own (`ADMIN_ADDR`) that
//! only the tailnet reaches (`deploy/admin.yaml`). Server-rendered, no JavaScript at all.
//!
//! Four locks, each enough to keep a stranger out: the public listener has no route here, only
//! Tailscale's proxy may connect, the tailnet user must be listed, and a code goes to the
//! admin's address. Gifts change through the same functions the givers use (`api.rs`).

use std::{
    fmt::Write,
    hash::{Hash, Hasher},
    sync::{Arc, LazyLock},
};

use axum::{
    Extension, Form, Router,
    extract::{Path, Query, Request, State},
    http::{HeaderMap, StatusCode, header},
    middleware::{Next, from_fn, from_fn_with_state, map_response},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use serde::Deserialize;

use crate::{
    AppState,
    api::{self, Device},
    app::{OSLO, asset, civil_from_days, look, occasions, papers, reason},
    design,
    error::{ApiError, ApiResult},
    login, now,
    page::{esc, gzip, html_with_csp, kroner, or_gzip},
    token,
};

const DAY: i64 = 24 * 60 * 60;
/// Signed out after this long without a click, and after `SESSION` no matter what.
const IDLE: i64 = 30 * 60;
const SESSION: i64 = 12 * 60 * 60;
/// `__Host-`: only over HTTPS (or localhost), only this host. Other machines in the tailnet
/// are the same *site*, so SameSite alone would not keep them away; see [`guard`].
const COOKIE: &str = "__Host-pg_admin";
/// Set by Tailscale's proxy, which drops it from clients. Machines (tagged nodes) have none.
const TAILNET_USER: &str = "tailscale-user-login";
const PAGE: usize = 50;
/// Days in the dashboard's charts.
const DAYS: i64 = 30;
const CSP: &str = "default-src 'none'; style-src 'self'; img-src 'self'; font-src 'self'; \
                   form-action 'self'; frame-ancestors 'none'; base-uri 'none'";

/// `users`: the tailnet logins let in, comma-separated. `None` lets anyone who connects reach
/// the login page, for local development.
pub fn app(state: AppState, users: Option<&str>) -> Router {
    let users: Option<Arc<[String]>> =
        users.map(|u| u.split(',').map(|u| u.trim().to_lowercase()).collect());
    Router::new()
        .route("/", get(dashboard))
        .route("/gaver", get(gifts))
        .route("/gaver/{id}", get(gift))
        .route("/gaver/{id}/kort", post(gift_edit))
        .route("/gaver/{id}/avbryt", post(gift_cancel))
        .route("/gaver/{id}/sendt", post(gift_sent))
        .route("/gaver/{id}/fjern", post(gift_remove))
        .route("/gaver/{id}/slett", post(gift_delete))
        .route("/brukere", get(users_page))
        .route("/brukere/finn", post(user_find))
        .route("/brukere/{id}", get(user))
        .route("/brukere/{id}/logg-ut", post(user_sign_out))
        .route("/brukere/{id}/admin", post(user_admin))
        .route("/brukere/{id}/slett", post(user_delete))
        .route("/logg", get(log_page))
        .route("/utseende", get(looks).post(save_look))
        .route("/logg-ut", post(sign_out))
        // Everything above needs an admin. Below: the way in, and files anyone may have.
        .route_layer(from_fn_with_state(state.clone(), require_admin))
        .route("/logg-inn", get(login_form).post(login_start))
        .route("/logg-inn/kode", get(code_form).post(login_code))
        .route("/admin.css", get(css))
        .route("/fonts/{file}", get(crate::page::font))
        .route(
            "/ikon.svg",
            get(|| asset("image/svg+xml", "max-age=86400", crate::app::ICON)),
        )
        .fallback(|| async { Fail(ApiError::NotFound) })
        .with_state(state)
        .layer(from_fn(crate::app::look_scope))
        .layer(from_fn(crate::finish_writes))
        .layer(from_fn_with_state(users, guard))
        .layer(map_response(crate::security_headers))
}

/// Makes `email` an admin if there is none. Keeps only its HMAC, like every address.
pub async fn first_admin(s: &AppState, email: &str) -> ApiResult<()> {
    let email = login::normalize(email).ok_or(ApiError::BadRequest("invalid email"))?;
    sqlx::query(
        "INSERT INTO account (id, email_hash, created_at, is_admin) SELECT $1, $2, $3, true \
         WHERE NOT EXISTS (SELECT 1 FROM account WHERE is_admin) \
         ON CONFLICT (email_hash) DO UPDATE SET is_admin = true",
    )
    .bind(uuid::Uuid::now_v7().to_string())
    .bind(login::email_hash(&s.email_key, &email))
    .bind(now())
    .execute(&s.db)
    .await?;
    Ok(())
}

// ---------- who gets in ----------

/// Before anything else: a listed tailnet user, and no form posted from another page.
async fn guard(State(users): State<Option<Arc<[String]>>>, req: Request, next: Next) -> Response {
    if !allowed(users.as_deref(), &req) {
        tracing::warn!(who = tailnet(req.headers()), "refused at the admin pages");
        return StatusCode::FORBIDDEN.into_response();
    }
    next.run(req).await
}

fn allowed(users: Option<&[String]>, req: &Request) -> bool {
    let who = tailnet(req.headers()).to_lowercase();
    let listed = users.is_none_or(|users| !who.is_empty() && users.contains(&who));
    // Every current browser sends this header, and no page can set it.
    let site = req.headers().get("sec-fetch-site");
    listed && (req.method().is_safe() || site.is_some_and(|v| v == "same-origin"))
}

#[derive(Clone)]
struct Admin {
    account_id: String,
    /// The tailnet login, for the log. Empty in local development.
    tailnet: String,
}

fn tailnet(h: &HeaderMap) -> String {
    let v = h.get(TAILNET_USER).and_then(|v| v.to_str().ok());
    v.unwrap_or("").into()
}

/// The hash of the session cookie: what the database knows it by.
fn session(h: &HeaderMap) -> Option<String> {
    h.get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .find_map(|c| c.trim().strip_prefix(COOKIE)?.strip_prefix('='))
        .map(token::hash_secret)
}

fn cookie(secret: &str, max_age: i64) -> [(header::HeaderName, String); 1] {
    [(
        header::SET_COOKIE,
        format!("{COOKIE}={secret}; Path=/; Max-Age={max_age}; Secure; HttpOnly; SameSite=Strict"),
    )]
}

async fn require_admin(
    State(s): State<AppState>,
    mut req: Request,
    next: Next,
) -> Result<Response, Fail> {
    let login = || Redirect::to("/logg-inn").into_response();
    let Some(hash) = session(req.headers()) else {
        return Ok(login());
    };
    let t = now();
    let row: Option<(String, i64)> = sqlx::query_as(
        "SELECT s.account_id, s.seen_at FROM admin_session s JOIN account a ON a.id = s.account_id \
         WHERE s.secret_hash = $1 AND s.code_hash IS NULL AND s.expires_at > $2 AND s.seen_at > $3 \
         AND a.is_admin",
    )
    .bind(&hash)
    .bind(t)
    .bind(t - IDLE)
    .fetch_optional(&s.db)
    .await?;
    let Some((account_id, seen_at)) = row else {
        return Ok(login());
    };
    // Once a minute is enough; a write on every click would wait for the second Postgres.
    if seen_at < t - 60 {
        sqlx::query("UPDATE admin_session SET seen_at = $2 WHERE secret_hash = $1")
            .bind(&hash)
            .bind(t)
            .execute(&s.db)
            .await?;
    }
    let tailnet = tailnet(req.headers());
    req.extensions_mut().insert(Admin {
        account_id,
        tailnet,
    });
    Ok(next.run(req).await)
}

#[derive(Deserialize)]
struct EmailForm {
    email: String,
}

#[derive(Deserialize)]
struct CodeForm {
    kode: String,
}

fn login_page(status: StatusCode, error: &str, form: &str) -> Response {
    let error = match error {
        "" => String::new(),
        e => format!("<p class=\"feil\" role=\"alert\">{e}</p>"),
    };
    document(
        status,
        "Logg inn",
        &format!(
            "<main class=\"inngang\"><p class=\"merke\">Pengegave <small>admin</small></p>{error}{form}</main>"
        ),
    )
}

const EMAIL_FORM: &str = "<form method=\"post\" action=\"/logg-inn\"><label for=\"email\">E-post</label>\
     <input id=\"email\" name=\"email\" type=\"email\" autocomplete=\"email\" required autofocus>\
     <button class=\"knapp\">Send kode</button></form>";
const CODE_FORM: &str = "<p>Er adressen en administrators, har vi sendt en kode dit. Den gjelder i 15 minutter.</p>\
     <form method=\"post\" action=\"/logg-inn/kode\"><label for=\"kode\">Kode</label>\
     <input id=\"kode\" name=\"kode\" autocomplete=\"one-time-code\" autocapitalize=\"characters\" \
     spellcheck=\"false\" maxlength=\"20\" required autofocus><button class=\"knapp\">Logg inn</button></form>\
     <p><a href=\"/logg-inn\">Be om en ny kode</a></p>";

async fn login_form() -> Response {
    login_page(StatusCode::OK, "", EMAIL_FORM)
}

async fn code_form() -> Response {
    login_page(StatusCode::OK, "", CODE_FORM)
}

/// Says the same whether or not the address is an admin's.
async fn login_start(
    State(s): State<AppState>,
    Form(f): Form<EmailForm>,
) -> Result<Response, Fail> {
    let secret = token::device_secret();
    match send_code(&s, &f.email, &secret).await {
        Ok(()) => Ok((
            cookie(&secret, login::CODE_TTL),
            Redirect::to("/logg-inn/kode"),
        )
            .into_response()),
        Err(e) => match reason(&e) {
            Some(why) => Ok(login_page(StatusCode::BAD_REQUEST, why, EMAIL_FORM)),
            None => Err(Fail(e)),
        },
    }
}

async fn send_code(s: &AppState, email: &str, secret: &str) -> ApiResult<()> {
    let email = login::normalize(email).ok_or(ApiError::BadRequest("invalid email"))?;
    let hash = login::email_hash(&s.email_key, &email);
    let admin: Option<String> =
        sqlx::query_scalar("SELECT id FROM account WHERE email_hash = $1 AND is_admin")
            .bind(&hash)
            .fetch_optional(&s.db)
            .await?;
    let Some(account_id) = admin else {
        tracing::warn!("admin code asked for by an address that is not an admin's");
        return Ok(());
    };
    // Counted apart from the giver app's codes: there a stranger can spend an address's hour.
    login::count_mail(s, &format!("admin:{hash}")).await?;
    let code = login::new_code();
    let session = token::hash_secret(secret);
    let t = now();
    sqlx::query(
        "INSERT INTO admin_session (secret_hash, account_id, code_hash, seen_at, expires_at) \
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(&session)
    .bind(&account_id)
    .bind(login::code_hash(&session, &login::normalize_code(&code)))
    .bind(t)
    .bind(t + login::CODE_TTL)
    .execute(&s.db)
    .await?;
    s.mailer.send_admin_code(&email, &code).await.map_err(|e| {
        tracing::warn!(error = %e, "could not send admin code");
        ApiError::Unavailable("could not send the email")
    })
}

async fn login_code(
    State(s): State<AppState>,
    headers: HeaderMap,
    Form(f): Form<CodeForm>,
) -> Result<Response, Fail> {
    let wrong = || {
        login_page(
            StatusCode::BAD_REQUEST,
            "Feil eller utløpt kode.",
            CODE_FORM,
        )
    };
    let Some(pending) = session(&headers) else {
        return Ok(wrong());
    };
    let t = now();
    // The try is counted before the code is looked at, so tries at the same time count too.
    let expected: Option<String> = sqlx::query_scalar(
        "UPDATE admin_session SET attempts = attempts + 1 WHERE secret_hash = $1 \
         AND code_hash IS NOT NULL AND attempts < $2 AND expires_at > $3 RETURNING code_hash",
    )
    .bind(&pending)
    .bind(login::MAX_ATTEMPTS)
    .bind(t)
    .fetch_optional(&s.db)
    .await?;
    let given = login::code_hash(&pending, &login::normalize_code(&f.kode));
    if !expected.is_some_and(|e| api::constant_eq(e.as_bytes(), given.as_bytes())) {
        tracing::warn!("wrong admin code");
        return Ok(wrong());
    }
    // A new secret for the signed-in session: one planted before the login is worth nothing.
    let secret = token::device_secret();
    let account_id: Option<String> = sqlx::query_scalar(
        "WITH used AS (DELETE FROM admin_session WHERE secret_hash = $1 AND code_hash IS NOT NULL \
           RETURNING account_id) \
         INSERT INTO admin_session (secret_hash, account_id, seen_at, expires_at) \
         SELECT $2, account_id, $3, $4 FROM used RETURNING account_id",
    )
    .bind(&pending)
    .bind(token::hash_secret(&secret))
    .bind(t)
    .bind(t + SESSION)
    .fetch_optional(&s.db)
    .await?;
    let Some(account_id) = account_id else {
        return Ok(wrong()); // used by a request at the same time
    };
    let me = Admin {
        account_id,
        tailnet: tailnet(&headers),
    };
    logged(&s, &me, "Logget inn", "", async { Ok(()) }).await?;
    Ok((cookie(&secret, SESSION), Redirect::to("/")).into_response())
}

async fn sign_out(State(s): State<AppState>, headers: HeaderMap) -> Result<Response, Fail> {
    sqlx::query("DELETE FROM admin_session WHERE secret_hash = $1")
        .bind(session(&headers))
        .execute(&s.db)
        .await?;
    Ok((cookie("", 0), Redirect::to("/logg-inn")).into_response())
}

/// Writes the log line first, so nothing is done without one, and marks it when `act` worked.
async fn logged(
    s: &AppState,
    me: &Admin,
    action: &str,
    target: &str,
    act: impl Future<Output = ApiResult<()>>,
) -> ApiResult<()> {
    let id = uuid::Uuid::now_v7().to_string();
    sqlx::query(
        "INSERT INTO admin_log (id, at, admin_id, tailnet, action, target) \
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(&id)
    .bind(now())
    .bind(&me.account_id)
    .bind(&me.tailnet)
    .bind(action)
    .bind(target)
    .execute(&s.db)
    .await?;
    act.await?;
    sqlx::query("UPDATE admin_log SET ok = true WHERE id = $1")
        .bind(&id)
        .execute(&s.db)
        .await?;
    Ok(())
}

// ---------- the page around everything ----------

/// An error as a page with the reason and a way back.
struct Fail(ApiError);

impl<E: Into<ApiError>> From<E> for Fail {
    fn from(e: E) -> Self {
        Fail(e.into())
    }
}

impl IntoResponse for Fail {
    fn into_response(self) -> Response {
        let why = match &self.0 {
            ApiError::NotFound => "Finnes ikke, eller er slettet.",
            e => reason(e).unwrap_or("Noe gikk galt. Se loggen til tjenesten."),
        };
        let status = self.0.into_response().status(); // logs database errors
        shell(
            status,
            "Det gikk ikke",
            "",
            &format!(
                "<h1>Det gikk ikke</h1><p class=\"feil\" role=\"alert\">{why}</p>\
                 <p><a href=\"/\">Til oversikten</a></p>"
            ),
        )
    }
}

type Page = Result<Response, Fail>;

fn document(status: StatusCode, title: &str, body: &str) -> Response {
    let theme = design::theme(look()).map_or(String::new(), |t| format!(" farge-{}", t.key));
    html_with_csp(
        status,
        &format!(
            "<!doctype html><html lang=\"nb\"><head><meta charset=\"utf-8\">\
             <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
             <title>{title} · Pengegave admin</title><link rel=\"icon\" href=\"/ikon.svg\" type=\"image/svg+xml\">\
             <link rel=\"stylesheet\" href=\"/admin.css?v={v}\"></head>\
             <body class=\"app{theme}\">{body}</body></html>",
            v = *CSS_HASH,
        ),
        CSP,
    )
}

/// `here`: the menu entry the page belongs to.
fn shell(status: StatusCode, title: &str, here: &str, main: &str) -> Response {
    let menu: String = [
        ("/", "Oversikt"),
        ("/gaver", "Gaver"),
        ("/brukere", "Brukere"),
        ("/logg", "Logg"),
        ("/utseende", "Utseende"),
    ]
    .iter()
    .map(|(href, name)| {
        let current = if *href == here {
            " aria-current=\"page\""
        } else {
            ""
        };
        format!("<a href=\"{href}\"{current}>{name}</a>")
    })
    .collect();
    document(
        status,
        title,
        &format!(
            "<a class=\"hopp\" href=\"#innhold\">Til innholdet</a><header>\
             <a class=\"merke\" href=\"/\">Pengegave <small>admin</small></a>\
             <nav aria-label=\"Meny\">{menu}</nav>\
             <form method=\"post\" action=\"/logg-ut\"><button class=\"lenke\">Logg ut</button></form>\
             </header><main id=\"innhold\">{main}</main>"
        ),
    )
}

fn page(title: &str, here: &str, main: &str) -> Page {
    Ok(shell(StatusCode::OK, title, here, main))
}

static CSS: LazyLock<String> =
    LazyLock::new(|| include_str!("../static/admin.css").to_string() + &design::theme_css());

static CSS_HASH: LazyLock<u64> = LazyLock::new(|| {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    CSS.hash(&mut h);
    h.finish()
});

async fn css(req: HeaderMap) -> Response {
    static GZ: LazyLock<Vec<u8>> = LazyLock::new(|| gzip(CSS.as_bytes()));
    let res = asset(
        "text/css; charset=utf-8",
        "max-age=31536000, immutable",
        CSS.as_bytes(),
    );
    or_gzip(&req, res.await, &GZ)
}

/// 12500 -> "12 500", grouped like the amounts.
fn number(n: i64) -> String {
    kroner(n).trim_end_matches("\u{a0}kr").into()
}

/// "23.12.2026 14:05", Oslo time.
fn stamp(t: i64) -> String {
    let t = t + OSLO;
    let (y, m, d) = civil_from_days(t.div_euclid(DAY));
    let s = t.rem_euclid(DAY);
    format!("{d}.{m}.{y} {:02}:{:02}", s / 3600, s / 60 % 60)
}

fn stamp_or(t: Option<i64>, none: &str) -> String {
    t.map_or_else(|| none.to_string(), stamp)
}

/// The end of an id: the start is its time, so it is the end that tells two apart.
fn short(id: &str) -> &str {
    id.get(id.len().saturating_sub(8)..).unwrap_or(id)
}

fn status_badge(status: &str) -> String {
    let name = STATUSES
        .iter()
        .find(|s| s.0 == status)
        .map_or(status, |s| s.1);
    format!("<span class=\"merkelapp {status}\">{name}</span>")
}

const STATUSES: [(&str, &str); 4] = [
    ("created", "Ikke åpnet"),
    ("opened", "Venter på penger"),
    ("sent", "Sendt"),
    ("cancelled", "Avbrutt"),
];

/// A name someone typed, linked to their account.
fn user_link(id: &str, name: Option<&str>) -> String {
    format!(
        "<a href=\"/brukere/{id}\">{}</a>",
        name.map_or_else(|| format!("Uten navn ({})", short(id)), esc)
    )
}

/// A button that first asks: the details element opens the question, no script needed.
fn confirm(summary: &str, question: &str, action: &str, button: &str) -> String {
    format!(
        "<details class=\"sikker\"><summary>{summary}</summary><p>{question}</p>\
         <form method=\"post\" action=\"{action}\"><button class=\"knapp fare\">{button}</button></form></details>"
    )
}

fn table(caption: &str, head: &[&str], rows: &str) -> String {
    if rows.is_empty() {
        return "<p class=\"tom\">Ingen treff.</p>".into();
    }
    let head: String = head
        .iter()
        .map(|h| format!("<th scope=\"col\">{h}</th>"))
        .collect();
    format!(
        "<div class=\"rull\"><table><caption class=\"skjult\">{caption}</caption>\
         <thead><tr>{head}</tr></thead><tbody>{rows}</tbody></table></div>"
    )
}

/// Links to the filters, the search field and what is chosen.
fn filters(path: &str, options: &[(&str, &str)], q: &ListQuery, label: &str) -> String {
    let links: String = options
        .iter()
        .map(|(key, name)| {
            let current = if *key == q.vis {
                " aria-current=\"true\""
            } else {
                ""
            };
            format!(
                "<a href=\"{path}?vis={key}&amp;q={}\"{current}>{name}</a>",
                query(&q.q)
            )
        })
        .collect();
    format!(
        "<div class=\"filter\"><nav aria-label=\"Filter\">{links}</nav>\
         <form role=\"search\" action=\"{path}\"><input type=\"hidden\" name=\"vis\" value=\"{vis}\">\
         <input type=\"search\" name=\"q\" value=\"{q}\" placeholder=\"{label}\" aria-label=\"{label}\">\
         <button class=\"knapp lett\">Søk</button></form></div>",
        vis = esc(&q.vis),
        q = esc(&q.q),
    )
}

/// Percent-encoded for a query string.
fn query(s: &str) -> String {
    s.bytes().fold(String::new(), |mut out, b| {
        if b.is_ascii_alphanumeric() {
            out.push(b.into());
        } else {
            let _ = write!(out, "%{b:02X}");
        }
        out
    })
}

/// The link to older rows, when `rows` holds one more than a page. Ids are UUIDv7, so the
/// primary key itself is in time order and any page is as quick as the first.
fn older<T>(path: &str, q: &ListQuery, rows: &mut Vec<T>, id: impl Fn(&T) -> &str) -> String {
    if rows.len() <= PAGE {
        return String::new();
    }
    rows.truncate(PAGE);
    format!(
        "<p class=\"blad\"><a href=\"{path}?vis={}&amp;q={}&amp;etter={}\">Eldre</a></p>",
        query(&q.vis),
        query(&q.q),
        id(&rows[PAGE - 1]),
    )
}

#[derive(Deserialize, Default)]
struct ListQuery {
    #[serde(default)]
    vis: String,
    #[serde(default)]
    q: String,
    /// Only rows older than this id.
    #[serde(default)]
    etter: String,
}

impl ListQuery {
    fn before(&self) -> &str {
        // "g" sorts after every hex digit: from the newest.
        if self.etter.is_empty() {
            "g"
        } else {
            &self.etter
        }
    }
}

// ---------- dashboard ----------

#[derive(sqlx::FromRow)]
struct Totals {
    created: i64,
    opened: i64,
    sent: i64,
    late: i64,
    nok: i64,
    users: i64,
    with_email: i64,
    devices: i64,
    reachable: i64,
}

async fn dashboard(State(s): State<AppState>) -> Page {
    let today = (now() + OSLO).div_euclid(DAY);
    let first = today - DAYS + 1;
    // shortcut: counts whole tables, fine to some hundred thousand gifts; keep counters after that.
    let totals = sqlx::query_as::<_, Totals>(
        "SELECT g.*, a.*, d.*, \
         (SELECT COALESCE(SUM(amount_nok), 0)::BIGINT FROM contribution WHERE sent_at IS NOT NULL) AS nok \
         FROM (SELECT COUNT(*) FILTER (WHERE status = 'created') AS created, \
             COUNT(*) FILTER (WHERE status = 'opened') AS opened, \
             COUNT(*) FILTER (WHERE status = 'sent') AS sent, \
             COUNT(*) FILTER (WHERE status = 'opened' AND opened_at < $1) AS late FROM gift) g, \
           (SELECT COUNT(*) AS users, COUNT(email_hash) AS with_email FROM account) a, \
           (SELECT COUNT(*) AS devices, COUNT(*) FILTER (WHERE push_endpoint IS NOT NULL \
             OR apns_token IS NOT NULL OR fcm_token IS NOT NULL) AS reachable FROM device) d",
    )
    .bind(now() - 7 * DAY)
    .fetch_one(&s.db);
    let per_day = async |column: &str| -> ApiResult<Vec<(i64, i64)>> {
        Ok(sqlx::query_as(&format!(
            "SELECT ({column} + $1) / 86400, COUNT(*) FROM gift WHERE {column} >= $2 GROUP BY 1"
        ))
        .bind(OSLO)
        .bind(first * DAY - OSLO)
        .fetch_all(&s.db)
        .await?)
    };
    let q = ListQuery::default();
    let (t, made, opened, newest) = tokio::try_join!(
        async { totals.await.map_err(ApiError::from) },
        per_day("created_at"),
        per_day("opened_at"),
        gift_rows(&s, &q, None, 10),
    )?;
    let tile = |href: &str, label: &str, value: &str, note: &str| {
        format!(
            "<a class=\"tall\" href=\"{href}\"><span>{label}</span><strong>{value}</strong><small>{note}</small></a>"
        )
    };
    let tiles = [
        tile(
            "/gaver?vis=created",
            "Ikke åpnet",
            &number(t.created),
            "gaver",
        ),
        tile(
            "/gaver?vis=opened",
            "Venter på penger",
            &number(t.opened),
            &format!("{} åpnet for over en uke siden", number(t.late)),
        ),
        tile(
            "/gaver?vis=sent",
            "Sendt",
            &number(t.sent),
            &format!("{} merket som sendt", kroner(t.nok)),
        ),
        tile(
            "/brukere",
            "Brukere",
            &number(t.users),
            &format!("{} med e-post", number(t.with_email)),
        ),
        tile(
            "/brukere",
            "Enheter",
            &number(t.devices),
            &format!("{} med varsler på", number(t.reachable)),
        ),
    ]
    .concat();
    page(
        "Oversikt",
        "/",
        &format!(
            "<h1>Oversikt</h1><div class=\"tavle\">{tiles}</div>\
             <div class=\"par\">{}{}</div>\
             <section class=\"flate\"><h2>Nyeste gaver</h2>{}</section>",
            chart("Laget per dag", first, &made),
            chart("Åpnet per dag", first, &opened),
            gift_table(&newest),
        ),
    )
}

/// One bar a day for [`DAYS`] days, with the day's number above the bar the pointer is on and
/// the same numbers as a table. `counts`: (days since 1970, gifts).
fn chart(title: &str, first: i64, counts: &[(i64, i64)]) -> String {
    let n: Vec<(String, i64)> = (first..first + DAYS)
        .map(|day| {
            let (_, m, d) = civil_from_days(day);
            let count = counts.iter().find(|c| c.0 == day).map_or(0, |c| c.1);
            (format!("{d}.{m}."), count)
        })
        .collect();
    let total: i64 = n.iter().map(|c| c.1).sum();
    let top = n.iter().map(|c| c.1).max().unwrap_or(0).max(1);
    let (mut bars, mut rows) = (String::new(), String::new());
    for (i, (day, count)) in n.iter().enumerate() {
        let x = i as i64 * 12;
        let h = count * 96 / top;
        let h = if *count > 0 { h.max(3) } else { 0 };
        let (y, r) = (124 - h, h.min(3));
        // Round at the top, square on the line.
        let bar = format!(
            "M{l} 124V{b}q0-{r} {r}-{r}h{w}q{r} 0 {r} {r}V124z",
            l = x + 2,
            b = y + r,
            w = 8 - 2 * r,
        );
        // At the edges the text leans inwards instead of running out of the picture.
        let (tx, anchor) = match i {
            0..=3 => (x, "start"),
            i if i as i64 >= DAYS - 4 => (x + 12, "end"),
            _ => (x + 6, "middle"),
        };
        let _ = write!(
            bars,
            "<g class=\"dag\"><rect x=\"{x}\" y=\"14\" width=\"12\" height=\"110\"/><path d=\"{bar}\"/>\
             <text x=\"{tx}\" y=\"{ty}\" text-anchor=\"{anchor}\">{day} {n}</text></g>",
            n = number(*count),
            ty = y - 5,
        );
        let _ = write!(rows, "<tr><td>{day}</td><td>{count}</td></tr>");
    }
    format!(
        "<section class=\"flate\"><h2>{title}</h2><p class=\"dempet\">{sum} siste {DAYS} dager, uten slettede gaver</p>\
         <svg class=\"graf\" viewBox=\"0 0 360 142\" role=\"img\" aria-label=\"{title}: {total} siste {DAYS} dager, høyest {top} på en dag\">\
         <path class=\"linje\" d=\"M0 27.5H360M0 124.5H360\"/>\
         <text class=\"akse\" x=\"0\" y=\"23\">{high}</text><text class=\"akse\" x=\"0\" y=\"138\">{from}</text>\
         <text class=\"akse\" x=\"360\" y=\"138\" text-anchor=\"end\">i dag</text>{bars}</svg>\
         <details><summary>Vis som tabell</summary>{table}</details></section>",
        from = n[0].0,
        sum = number(total),
        high = number(top),
        table = table(title, &["Dag", "Gaver"], &rows),
    )
}

// ---------- gifts ----------

#[derive(sqlx::FromRow)]
struct GiftRow {
    id: String,
    recipient_label: String,
    status: String,
    created_at: i64,
    account_id: String,
    from_label: Option<String>,
    givers: i64,
    total: i64,
}

/// Newest first; `account`: only gifts it made, gives to or received.
async fn gift_rows(
    s: &AppState,
    q: &ListQuery,
    account: Option<&str>,
    limit: usize,
) -> ApiResult<Vec<GiftRow>> {
    Ok(sqlx::query_as(
        "SELECT g.id, g.recipient_label, g.status, g.created_at, g.account_id, \
         (SELECT from_label FROM contribution c WHERE c.gift_id = g.id AND c.account_id = g.account_id), \
         t.givers, t.total \
         FROM gift g, LATERAL (SELECT COUNT(*) AS givers, COALESCE(SUM(amount_nok), 0)::BIGINT AS total \
           FROM contribution c WHERE c.gift_id = g.id) t \
         WHERE g.id < $1 AND ($2 = '' OR g.status = $2) \
         AND ($3 = '' OR g.id = $3 OR position(lower($3) IN lower(g.recipient_label)) > 0 \
           OR EXISTS (SELECT 1 FROM contribution c WHERE c.gift_id = g.id \
             AND position(lower($3) IN lower(c.from_label)) > 0)) \
         AND ($4::TEXT IS NULL OR g.account_id = $4 OR g.recipient_account_id = $4 \
           OR EXISTS (SELECT 1 FROM contribution c WHERE c.gift_id = g.id AND c.account_id = $4)) \
         ORDER BY g.id DESC LIMIT $5",
    )
    .bind(q.before())
    .bind(&q.vis)
    .bind(q.q.trim())
    .bind(account)
    .bind(limit as i64)
    .fetch_all(&s.db)
    .await?)
}

fn gift_table(gifts: &[GiftRow]) -> String {
    let rows: String = gifts
        .iter()
        .map(|g| {
            format!(
                "<tr><td><a href=\"/gaver/{id}\">{to}</a></td><td>{from}{more}</td>\
                 <td>{status}</td><td class=\"tal\">{total}</td><td class=\"tid\">{at}</td></tr>",
                id = g.id,
                to = esc(&g.recipient_label),
                from = user_link(&g.account_id, g.from_label.as_deref()),
                more = if g.givers > 1 {
                    format!(" og {} til", g.givers - 1)
                } else {
                    String::new()
                },
                status = status_badge(&g.status),
                total = kroner(g.total),
                at = stamp(g.created_at),
            )
        })
        .collect();
    table("Gaver", &["Til", "Fra", "Status", "Beløp", "Laget"], &rows)
}

async fn gifts(State(s): State<AppState>, Query(q): Query<ListQuery>) -> Page {
    let mut rows = gift_rows(&s, &q, None, PAGE + 1).await?;
    let older = older("/gaver", &q, &mut rows, |g| &g.id);
    let mut options = vec![("", "Alle")];
    options.extend(STATUSES);
    page(
        "Gaver",
        "/gaver",
        &format!(
            "<h1>Gaver</h1>{}<section class=\"flate\">{}</section>{older}",
            filters("/gaver", &options, &q, "Navn på mottaker eller giver"),
            gift_table(&rows),
        ),
    )
}

#[derive(sqlx::FromRow)]
struct GiftFull {
    account_id: String,
    recipient_account_id: Option<String>,
    recipient_label: String,
    message: Option<String>,
    theme: String,
    wrapping: String,
    unlock_at: Option<i64>,
    status: String,
    created_at: i64,
    opened_at: Option<i64>,
    sent_at: Option<i64>,
    purge_after: i64,
    spleis: bool,
    min_nok: Option<i64>,
    max_nok: Option<i64>,
    join_deadline: Option<i64>,
}

#[derive(sqlx::FromRow)]
struct Share {
    account_id: String,
    from_label: String,
    amount_nok: i64,
    created_at: i64,
    sent_at: Option<i64>,
}

#[derive(Deserialize, Default)]
struct Done {
    #[serde(default)]
    lagret: String,
}

impl Done {
    fn notice(&self) -> &'static str {
        if self.lagret.is_empty() {
            ""
        } else {
            "<p class=\"melding\" role=\"status\">Lagret.</p>"
        }
    }
}

fn facts(rows: &[(&str, String)]) -> String {
    let rows: String = rows
        .iter()
        .map(|(k, v)| format!("<div><dt>{k}</dt><dd>{v}</dd></div>"))
        .collect();
    format!("<dl>{rows}</dl>")
}

/// The gift's link and QR code are left out: they open the gift, and only its organizer has them.
async fn gift(State(s): State<AppState>, Path(id): Path<String>, Query(done): Query<Done>) -> Page {
    let g: GiftFull = sqlx::query_as(
        "SELECT account_id, recipient_account_id, recipient_label, message, theme, wrapping, unlock_at, \
         status, created_at, opened_at, sent_at, purge_after, join_token IS NOT NULL AS spleis, \
         min_nok, max_nok, join_deadline FROM gift WHERE id = $1",
    )
    .bind(&id)
    .fetch_optional(&s.db)
    .await?
    .ok_or(ApiError::NotFound)?;
    let shares: Vec<Share> = sqlx::query_as(
        "SELECT account_id, from_label, amount_nok, created_at, sent_at FROM contribution \
         WHERE gift_id = $1 ORDER BY created_at",
    )
    .bind(&id)
    .fetch_all(&s.db)
    .await?;
    let id = esc(&id);
    let unopened = g.status == "created";
    let payable = g.status == "opened" || (unopened && !g.spleis);
    let button = |what: &str, share: &Share, text: &str| {
        format!(
            "<form method=\"post\" action=\"/gaver/{id}/{what}\">\
             <input type=\"hidden\" name=\"konto\" value=\"{}\"><button class=\"lenke\">{text}</button></form>",
            share.account_id
        )
    };
    let givers: String = shares
        .iter()
        .map(|c| {
            let organizer = c.account_id == g.account_id;
            format!(
                "<tr><td>{who}{role}</td><td class=\"tal\">{amount}</td><td class=\"tid\">{joined}</td>\
                 <td class=\"tid\">{sent}</td><td>{act}</td></tr>",
                who = user_link(&c.account_id, Some(&c.from_label)),
                role = if organizer { " (arrangør)" } else { "" },
                amount = kroner(c.amount_nok),
                joined = stamp(c.created_at),
                sent = stamp_or(c.sent_at, "Nei"),
                act = if payable && c.sent_at.is_none() {
                    button("sendt", c, "Merk som sendt")
                } else if unopened && !organizer {
                    button("fjern", c, "Fjern")
                } else {
                    String::new()
                },
            )
        })
        .collect();
    let name = |list: Vec<(&'static str, &'static str)>, key: &str| {
        list.iter()
            .find(|o| o.0 == key)
            .map_or_else(|| esc(key), |o| o.1.to_string())
    };
    let mut about = vec![
        ("Status", status_badge(&g.status)),
        ("Laget", stamp(g.created_at)),
        ("Åpnet", stamp_or(g.opened_at, "Nei")),
        ("Sendt", stamp_or(g.sent_at, "Nei")),
        (
            "Mottaker",
            g.recipient_account_id
                .as_deref()
                .map_or("Ukjent".into(), |r| user_link(r, None)),
        ),
        ("Anledning", name(occasions(), &g.theme)),
        ("Gavepapir", name(papers(), &g.wrapping)),
        (
            "Hilsen",
            g.message
                .as_deref()
                .filter(|m| !m.is_empty())
                .map_or("Ingen".into(), |m| format!("<q>{}</q>", esc(m))),
        ),
    ];
    if let Some(t) = g.unlock_at {
        about.push(("Låst til", stamp(t)));
    }
    if g.spleis {
        let nok = |n: Option<i64>| n.map_or("fritt beløp".into(), kroner);
        about.push((
            "Spleis",
            format!(
                "Minst: {}<br>Mest: {}<br>Frist: {}",
                nok(g.min_nok),
                nok(g.max_nok),
                stamp_or(g.join_deadline, "ingen")
            ),
        ));
    }
    if g.status != "sent" {
        about.push(("Slettes av seg selv", stamp(g.purge_after)));
    }
    about.push(("Id", format!("<code>{id}</code>")));

    let mut act = String::new();
    if unopened {
        act += &edit_form(&id, &g, &shares);
    }
    if unopened || g.status == "opened" {
        act += &confirm(
            "Avbryt gaven",
            "Gaven kan ikke åpnes lenger, og den slettes om 30 dager. Det kan ikke angres.",
            &format!("/gaver/{id}/avbryt"),
            "Avbryt gaven",
        );
    }
    act += &confirm(
        "Slett gaven",
        "Gaven og alle andelene i den forsvinner nå, for giverne og for mottakeren. Det kan ikke angres.",
        &format!("/gaver/{id}/slett"),
        "Slett for alltid",
    );
    page(
        "Gave",
        "/gaver",
        &format!(
            "<p class=\"sti\"><a href=\"/gaver\">Gaver</a></p><h1>Til {to}</h1>{notice}\
             <div class=\"par\"><section class=\"flate\"><h2>Om gaven</h2>{about}</section>\
             <section class=\"flate\"><h2>Endre</h2>{act}</section></div>\
             <section class=\"flate\"><h2>Givere</h2>{givers}</section>",
            to = esc(&g.recipient_label),
            notice = done.notice(),
            about = facts(&about),
            givers = table(
                "Givere",
                &["Navn", "Beløp", "Ble med", "Sendt", ""],
                &givers
            ),
        ),
    )
}

fn edit_form(id: &str, g: &GiftFull, shares: &[Share]) -> String {
    let options = |list: Vec<(&str, &str)>, chosen: &str| -> String {
        list.iter()
            .map(|(key, name)| {
                let on = if *key == chosen { " selected" } else { "" };
                format!("<option value=\"{key}\"{on}>{name}</option>")
            })
            .collect()
    };
    let from = shares.iter().find(|c| c.account_id == g.account_id);
    format!(
        "<form class=\"skjema\" method=\"post\" action=\"/gaver/{id}/kort\">\
         <label for=\"til\">Til</label><input id=\"til\" name=\"til\" maxlength=\"60\" required value=\"{to}\">\
         <label for=\"fra\">Fra</label><input id=\"fra\" name=\"fra\" maxlength=\"60\" required value=\"{from}\">\
         <label for=\"hilsen\">Hilsen</label><textarea id=\"hilsen\" name=\"hilsen\" rows=\"3\" maxlength=\"500\">\n{message}</textarea>\
         <label for=\"tema\">Anledning</label><select id=\"tema\" name=\"tema\">{themes}</select>\
         <label for=\"papir\">Gavepapir</label><select id=\"papir\" name=\"papir\">{papers}</select>\
         <button class=\"knapp\">Lagre</button></form>",
        to = esc(&g.recipient_label),
        from = esc(from.map_or("", |c| &c.from_label)),
        message = esc(g.message.as_deref().unwrap_or("")),
        themes = options(occasions(), &g.theme),
        papers = options(papers(), &g.wrapping),
    )
}

/// `account_id` as the caller of the giver's own functions.
fn acting_as(account_id: String) -> Device {
    Device {
        id: String::new(),
        account_id,
        signed_in: true,
    }
}

async fn organizer(s: &AppState, gift_id: &str) -> ApiResult<Device> {
    sqlx::query_scalar("SELECT account_id FROM gift WHERE id = $1")
        .bind(gift_id)
        .fetch_optional(&s.db)
        .await?
        .map(acting_as)
        .ok_or(ApiError::NotFound)
}

#[derive(Deserialize)]
struct CardForm {
    til: String,
    fra: String,
    hilsen: String,
    tema: String,
    papir: String,
}

async fn gift_edit(
    State(s): State<AppState>,
    Extension(me): Extension<Admin>,
    Path(id): Path<String>,
    Form(f): Form<CardForm>,
) -> Page {
    logged(&s, &me, "Endret gave", &id, async {
        let card = api::CardEdit {
            recipient_label: &f.til,
            from_label: &f.fra,
            message: Some(f.hilsen.trim()).filter(|m| !m.is_empty()),
            theme: &f.tema,
            wrapping: &f.papir,
        };
        api::edit_card(&s, &organizer(&s, &id).await?, &id, card).await
    })
    .await?;
    saved(&format!("/gaver/{id}"))
}

fn saved(path: &str) -> Page {
    Ok(Redirect::to(&format!("{path}?lagret=1")).into_response())
}

async fn gift_cancel(
    State(s): State<AppState>,
    Extension(me): Extension<Admin>,
    Path(id): Path<String>,
) -> Page {
    logged(&s, &me, "Avbrøt gave", &id, async {
        api::cancel(&s, &organizer(&s, &id).await?, &id).await
    })
    .await?;
    saved(&format!("/gaver/{id}"))
}

#[derive(Deserialize)]
struct ShareForm {
    konto: String,
}

async fn gift_sent(
    State(s): State<AppState>,
    Extension(me): Extension<Admin>,
    Path(id): Path<String>,
    Form(f): Form<ShareForm>,
) -> Page {
    logged(&s, &me, "Merket andel som sendt", &id, async {
        api::send_share(&s, &acting_as(f.konto), &id).await?;
        Ok(())
    })
    .await?;
    saved(&format!("/gaver/{id}"))
}

/// Takes a giver out of a spleis. Only before it is opened: after that the total is fixed.
async fn gift_remove(
    State(s): State<AppState>,
    Extension(me): Extension<Admin>,
    Path(id): Path<String>,
    Form(f): Form<ShareForm>,
) -> Page {
    logged(&s, &me, "Fjernet giver", &id, async {
        // FOR UPDATE waits for a gift being opened right now, and then finds it opened.
        let done = sqlx::query(
            "WITH g AS (SELECT id FROM gift WHERE id = $1 AND status = 'created' \
               AND account_id <> $2 FOR UPDATE) \
             DELETE FROM contribution c USING g WHERE c.gift_id = g.id AND c.account_id = $2",
        )
        .bind(&id)
        .bind(&f.konto)
        .execute(&s.db)
        .await?;
        if done.rows_affected() == 0 {
            return Err(ApiError::Conflict("not removable"));
        }
        Ok(())
    })
    .await?;
    saved(&format!("/gaver/{id}"))
}

async fn gift_delete(
    State(s): State<AppState>,
    Extension(me): Extension<Admin>,
    Path(id): Path<String>,
) -> Page {
    logged(&s, &me, "Slettet gave", &id, async {
        let done = sqlx::query("DELETE FROM gift WHERE id = $1")
            .bind(&id)
            .execute(&s.db)
            .await?;
        if done.rows_affected() == 0 {
            return Err(ApiError::NotFound);
        }
        Ok(())
    })
    .await?;
    Ok(Redirect::to("/gaver").into_response())
}

// ---------- users ----------

#[derive(sqlx::FromRow)]
struct UserRow {
    id: String,
    created_at: i64,
    has_email: bool,
    is_admin: bool,
    name: Option<String>,
    devices: i64,
    gifts: i64,
}

fn kind(has_email: bool, is_admin: bool) -> &'static str {
    match (has_email, is_admin) {
        (_, true) => "<span class=\"merkelapp admin\">Administrator</span>",
        (true, _) => "<span class=\"merkelapp\">E-post</span>",
        _ => "<span class=\"merkelapp cancelled\">Anonym</span>",
    }
}

async fn users_page(State(s): State<AppState>, Query(q): Query<ListQuery>) -> Page {
    let mut rows: Vec<UserRow> = sqlx::query_as(
        "SELECT a.id, a.created_at, a.email_hash IS NOT NULL AS has_email, a.is_admin, \
         (SELECT from_label FROM contribution c WHERE c.account_id = a.id ORDER BY c.created_at DESC LIMIT 1) AS name, \
         (SELECT COUNT(*) FROM device d WHERE d.account_id = a.id) AS devices, \
         (SELECT COUNT(*) FROM contribution c WHERE c.account_id = a.id) AS gifts \
         FROM account a WHERE a.id < $1 \
         AND CASE $2 WHEN 'epost' THEN a.email_hash IS NOT NULL WHEN 'anonym' THEN a.email_hash IS NULL \
           WHEN 'admin' THEN a.is_admin ELSE true END \
         AND ($3 = '' OR a.id = $3 OR EXISTS (SELECT 1 FROM contribution c WHERE c.account_id = a.id \
           AND position(lower($3) IN lower(c.from_label)) > 0)) \
         ORDER BY a.id DESC LIMIT $4",
    )
    .bind(q.before())
    .bind(&q.vis)
    .bind(q.q.trim())
    .bind(PAGE as i64 + 1)
    .fetch_all(&s.db)
    .await?;
    let older = older("/brukere", &q, &mut rows, |u| &u.id);
    let list: String = rows
        .iter()
        .map(|u| {
            format!(
                "<tr><td>{}</td><td>{}</td><td class=\"tal\">{}</td><td class=\"tal\">{}</td><td class=\"tid\">{}</td></tr>",
                user_link(&u.id, u.name.as_deref()),
                kind(u.has_email, u.is_admin),
                u.gifts,
                u.devices,
                stamp(u.created_at),
            )
        })
        .collect();
    page(
        "Brukere",
        "/brukere",
        &format!(
            "<h1>Brukere</h1>{}<section class=\"flate\">{}</section>{older}\
             <section class=\"flate smal\"><h2>Finn etter e-post</h2>\
             <p class=\"dempet\">Vi lagrer ikke adresser, så den må skrives helt likt.</p>\
             <form class=\"skjema\" method=\"post\" action=\"/brukere/finn\"><label for=\"email\">E-post</label>\
             <input id=\"email\" name=\"email\" type=\"email\" required autocomplete=\"off\">\
             <button class=\"knapp\">Finn</button></form></section>",
            filters(
                "/brukere",
                &[
                    ("", "Alle"),
                    ("epost", "Med e-post"),
                    ("anonym", "Anonyme"),
                    ("admin", "Administratorer")
                ],
                &q,
                "Navn brukt på en gave",
            ),
            table(
                "Brukere",
                &[
                    "Navn på siste gave",
                    "Type",
                    "Gaver gitt",
                    "Enheter",
                    "Opprettet"
                ],
                &list
            ),
        ),
    )
}

/// A POST, so the address never ends up in a URL, a history or a log.
async fn user_find(State(s): State<AppState>, Form(f): Form<EmailForm>) -> Page {
    let email = login::normalize(&f.email).ok_or(ApiError::BadRequest("invalid email"))?;
    let id: String = sqlx::query_scalar("SELECT id FROM account WHERE email_hash = $1")
        .bind(login::email_hash(&s.email_key, &email))
        .fetch_optional(&s.db)
        .await?
        .ok_or(ApiError::NotFound)?;
    Ok(Redirect::to(&format!("/brukere/{id}")).into_response())
}

async fn user(
    State(s): State<AppState>,
    Extension(me): Extension<Admin>,
    Path(id): Path<String>,
    Query(done): Query<Done>,
) -> Page {
    let (created_at, has_email, is_admin, archive): (i64, bool, bool, Option<i32>) = sqlx::query_as(
        "SELECT created_at, email_hash IS NOT NULL, is_admin, archive_after_days FROM account WHERE id = $1",
    )
    .bind(&id)
    .fetch_optional(&s.db)
    .await?
    .ok_or(ApiError::NotFound)?;
    let names: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT from_label FROM contribution WHERE account_id = $1 ORDER BY 1 LIMIT 20",
    )
    .bind(&id)
    .fetch_all(&s.db)
    .await?;
    let devices: Vec<(String, i64, bool, bool, bool)> = sqlx::query_as(
        "SELECT id, created_at, push_endpoint IS NOT NULL, apns_token IS NOT NULL, fcm_token IS NOT NULL \
         FROM device WHERE account_id = $1 ORDER BY id DESC LIMIT 100",
    )
    .bind(&id)
    .fetch_all(&s.db)
    .await?;
    // shortcut: the newest 200, as in the giver app; page it when someone has more.
    let gifts = gift_rows(&s, &ListQuery::default(), Some(&id), 200).await?;
    let device_rows: String = devices
        .iter()
        .map(|(d, at, web, ios, android)| {
            let on: Vec<&str> = [(web, "Nettleser"), (ios, "iPhone"), (android, "Android")]
                .iter()
                .filter(|p| *p.0)
                .map(|p| p.1)
                .collect();
            format!(
                "<tr><td><code>{}</code></td><td>{}</td><td class=\"tid\">{}</td></tr>",
                short(d),
                if on.is_empty() {
                    "Av".into()
                } else {
                    on.join(", ")
                },
                stamp(*at)
            )
        })
        .collect();
    let mut act = String::new();
    if has_email {
        act += &confirm(
            "Logg ut alle enheter",
            "Alle enhetene må logge inn på nytt med kode, og får ingen varsler før det. Gavene blir på kontoen.",
            &format!("/brukere/{id}/logg-ut"),
            "Logg ut alle",
        );
    }
    if is_admin && id != me.account_id {
        act += &confirm(
            "Fjern administratortilgang",
            "Brukeren mister tilgangen til disse sidene med en gang.",
            &format!("/brukere/{id}/admin?til=nei"),
            "Fjern tilgangen",
        );
    } else if has_email && !is_admin {
        act += &confirm(
            "Gjør til administrator",
            "Brukeren får full tilgang til alle brukere og gaver. Tailnet-brukeren må også stå i ADMIN_TAILNET_USERS.",
            &format!("/brukere/{id}/admin?til=ja"),
            "Gi tilgang",
        );
    }
    if is_admin {
        act +=
            "<p class=\"dempet\">En administrator kan ikke slettes før tilgangen er fjernet.</p>";
    } else {
        act += &confirm(
            "Slett brukeren",
            "Alle gavene brukeren har laget, slettes, også andelene andre har i dem, og andelene brukeren har i \
             andres gaver. Det kan ikke angres.",
            &format!("/brukere/{id}/slett"),
            "Slett for alltid",
        );
    }
    let title = match names.as_slice() {
        [] => format!("Uten navn ({})", short(&id)),
        n => esc(&crate::page::names(n)),
    };
    page(
        "Bruker",
        "/brukere",
        &format!(
            "<p class=\"sti\"><a href=\"/brukere\">Brukere</a></p><h1>{title}</h1>{notice}\
             <div class=\"par\"><section class=\"flate\"><h2>Om brukeren</h2>{about}</section>\
             <section class=\"flate\"><h2>Endre</h2>{act}</section></div>\
             <section class=\"flate\"><h2>Gaver laget, gitt og fått</h2>{gifts}</section>\
             <section class=\"flate\"><h2>Enheter</h2>{devices}</section>",
            notice = done.notice(),
            about = facts(&[
                ("Type", kind(has_email, is_admin).into()),
                ("Opprettet", stamp(created_at)),
                (
                    "Arkiverer",
                    archive.map_or("Selv".into(), |d| format!("{d} dager etter sending")),
                ),
                ("Id", format!("<code>{}</code>", esc(&id))),
            ]),
            gifts = gift_table(&gifts),
            devices = table("Enheter", &["Enhet", "Varsler", "Opprettet"], &device_rows),
        ),
    )
}

/// The devices are forgotten; the gifts stay with the address. Anonymous accounts would lose
/// their gifts for good this way, so only for accounts with one.
async fn user_sign_out(
    State(s): State<AppState>,
    Extension(me): Extension<Admin>,
    Path(id): Path<String>,
) -> Page {
    logged(&s, &me, "Logget ut alle enheter", &id, async {
        sqlx::query(
            "DELETE FROM device d USING account a \
             WHERE d.account_id = $1 AND a.id = $1 AND a.email_hash IS NOT NULL",
        )
        .bind(&id)
        .execute(&s.db)
        .await?;
        Ok(())
    })
    .await?;
    saved(&format!("/brukere/{id}"))
}

#[derive(Deserialize)]
struct AdminQuery {
    til: String,
}

async fn user_admin(
    State(s): State<AppState>,
    Extension(me): Extension<Admin>,
    Path(id): Path<String>,
    Query(q): Query<AdminQuery>,
) -> Page {
    let on = q.til == "ja";
    let what = if on {
        "Ga administratortilgang"
    } else {
        "Fjernet administratortilgang"
    };
    logged(&s, &me, what, &id, async {
        if id == me.account_id {
            return Err(ApiError::Conflict("yourself"));
        }
        let done = sqlx::query(
            "UPDATE account SET is_admin = $2 WHERE id = $1 AND email_hash IS NOT NULL",
        )
        .bind(&id)
        .bind(on)
        .execute(&s.db)
        .await?;
        if done.rows_affected() == 0 {
            return Err(ApiError::Conflict("no address"));
        }
        Ok(())
    })
    .await?;
    saved(&format!("/brukere/{id}"))
}

async fn user_delete(
    State(s): State<AppState>,
    Extension(me): Extension<Admin>,
    Path(id): Path<String>,
) -> Page {
    logged(&s, &me, "Slettet bruker", &id, async {
        let is_admin: bool = sqlx::query_scalar("SELECT is_admin FROM account WHERE id = $1")
            .bind(&id)
            .fetch_optional(&s.db)
            .await?
            .ok_or(ApiError::NotFound)?;
        if is_admin {
            return Err(ApiError::Conflict("is an admin"));
        }
        api::delete_account(&s, &acting_as(id.clone())).await
    })
    .await?;
    Ok(Redirect::to("/brukere").into_response())
}

// ---------- log and looks ----------

async fn log_page(State(s): State<AppState>, Query(q): Query<ListQuery>) -> Page {
    let mut rows: Vec<(String, i64, String, String, String, String, bool)> = sqlx::query_as(
        "SELECT id, at, admin_id, tailnet, action, target, ok FROM admin_log \
         WHERE id < $1 ORDER BY id DESC LIMIT $2",
    )
    .bind(q.before())
    .bind(PAGE as i64 + 1)
    .fetch_all(&s.db)
    .await?;
    let older = older("/logg", &q, &mut rows, |r| &r.0);
    let list: String = rows
        .iter()
        .map(|(_, at, admin, tailnet, action, target, ok)| {
            format!(
                "<tr><td class=\"tid\">{}</td><td>{action}{}</td><td><code>{}</code></td>\
                 <td><a href=\"/brukere/{admin}\">{}</a></td></tr>",
                stamp(*at),
                if *ok { "" } else { " (gikk ikke)" },
                esc(target),
                if tailnet.is_empty() {
                    short(admin).into()
                } else {
                    esc(tailnet)
                },
            )
        })
        .collect();
    page(
        "Logg",
        "/logg",
        &format!(
            "<h1>Logg</h1><p class=\"dempet\">Alt administratorer har gjort. Slettes etter et år.</p>\
             <section class=\"flate\">{}</section>{older}",
            table("Logg", &["Når", "Hva", "Id", "Hvem"], &list)
        ),
    )
}

#[derive(Deserialize)]
struct LookForm {
    utseende: String,
}

/// Every theme as a button that wears it.
async fn looks() -> Page {
    let button = |key: &str, class: &str, name: &str| {
        let on = if key == look() {
            " aria-pressed=\"true\""
        } else {
            ""
        };
        format!(
            "<button class=\"drakt {class}\" name=\"utseende\" value=\"{key}\"{on}><i></i>{name}</button>"
        )
    };
    let all: String = design::THEMES
        .iter()
        .map(|t| button(t.key, &format!("farge-{}", t.key), t.key))
        .collect();
    page(
        "Utseende",
        "/utseende",
        &format!(
            "<h1>Utseende</h1><form class=\"drakter\" method=\"post\" action=\"/utseende\">{}{all}</form>",
            button("auto", "app", "Som maskinen"),
        ),
    )
}

async fn save_look(Form(f): Form<LookForm>) -> Response {
    (
        [(header::SET_COOKIE, crate::app::look_cookie(&f.utseende))],
        Redirect::to("/utseende"),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stamps_are_oslo_time() {
        assert_eq!(stamp(0), "1.1.1970 01:00");
        assert_eq!(stamp(1_798_153_199), "24.12.2026 23:59");
    }

    #[test]
    fn charts_survive_any_numbers() {
        assert!(chart("Laget", 0, &[]).contains("0 siste 30 dager"));
        let c = chart("Laget", 0, &[(0, 1), (29, 100_000)]);
        assert!(c.contains(">1.1. 1</text>") && c.contains(">30.1. 100\u{202f}000</text>"));
        assert!(!c.contains("--") && !c.contains("NaN"));
    }

    #[test]
    fn queries_are_encoded() {
        assert_eq!(query("Å&\"b"), "%C3%85%26%22b");
    }
}
