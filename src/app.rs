//! The giver app at `/app`: server-rendered pages and plain form posts. The device's
//! bearer lives in an HttpOnly cookie, made at the first post. The only client code is
//! the Rust/WASM module in `client/` (push button) and `static/sw.js`.

use axum::{
    Form, Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Redirect, Response},
    routing::get,
};
use serde::Deserialize;

use crate::{
    AppState,
    api::{self, DEVICE_COOKIE, Device, GiftView, Join, NewGift, Spleis, THEMES, WRAPPINGS},
    error::{ApiError, ApiResult},
    page::{esc, html_with_csp, kroner, layout_with_head},
};

const DAY: i64 = 24 * 60 * 60;
const CSP: &str = "default-src 'none'; style-src 'self'; img-src 'self'; script-src 'self' \
                   'wasm-unsafe-eval'; connect-src 'self'; manifest-src 'self'; worker-src 'self'; \
                   form-action 'self'; frame-ancestors 'none'; base-uri 'none'";
const HEAD: &str = "<link rel=\"manifest\" href=\"/manifest.webmanifest\">\
                    <meta name=\"theme-color\" content=\"#1f2430\">\
                    <link rel=\"icon\" href=\"/ikon.svg\">\
                    <script type=\"module\" src=\"/boot.js\"></script>";

pub fn router(limit: &crate::Limit) -> Router<AppState> {
    Router::new()
        .route("/app", get(home))
        .route("/app/ny", get(new_form).post(create))
        .route("/app/gave/{id}", get(gift))
        .route("/app/gave/{id}/sendt", axum::routing::post(sent))
        .route("/app/gave/{id}/avbryt", axum::routing::post(cancel))
        .route("/app/logg-inn", get(login_form).post(login_start))
        .route("/app/logg-inn/kode", axum::routing::post(login_code))
        .route("/app/logg-ut", axum::routing::post(logout))
        .route("/sw.js", get(|| asset("text/javascript", "no-cache", SW)))
        .route(
            "/boot.js",
            get(|| asset("text/javascript", "no-cache", BOOT)),
        )
        .route(
            "/pkg/client.js",
            get(|| asset("text/javascript", "max-age=300", GLUE)),
        )
        .route(
            "/pkg/client_bg.wasm",
            get(|| asset("application/wasm", "max-age=300", WASM)),
        )
        .route(
            "/manifest.webmanifest",
            get(|| asset("application/manifest+json", "max-age=3600", MANIFEST)),
        )
        .route(
            "/ikon.svg",
            get(|| asset("image/svg+xml", "max-age=86400", ICON)),
        )
        .merge(
            Router::new()
                .route("/app/join/{jt}", get(join_form).post(join))
                .route_layer(limit.clone()),
        )
}

// ---------- assets ----------

const SW: &[u8] = include_bytes!("../static/sw.js");
const BOOT: &[u8] = include_bytes!("../static/boot.js");
// Built from client/ by scripts/build-client.sh and committed, so `cargo test` needs no
// wasm toolchain. The CI image job rebuilds them before building the server.
const GLUE: &[u8] = include_bytes!("../static/pkg/client.js");
const WASM: &[u8] = include_bytes!("../static/pkg/client_bg.wasm");
const ICON: &[u8] = include_bytes!("../static/ikon.svg");
// shortcut: SVG icon only; iOS wants a PNG apple-touch-icon for a sharp home-screen icon.
const MANIFEST: &[u8] =
    br##"{"name":"Pengegave","short_name":"Pengegave","start_url":"/app","scope":"/",
"display":"standalone","background_color":"#1f2430","theme_color":"#1f2430","lang":"nb",
"icons":[{"src":"/ikon.svg","sizes":"any","type":"image/svg+xml","purpose":"any"}]}"##;

async fn asset(kind: &'static str, cache: &'static str, body: &'static [u8]) -> Response {
    let cache = if cache == "no-cache" {
        "no-cache".to_string()
    } else {
        format!("public, {cache}")
    };
    (
        [
            (header::CONTENT_TYPE, kind.to_string()),
            (header::CACHE_CONTROL, cache),
        ],
        body,
    )
        .into_response()
}

// ---------- device cookie ----------

/// The caller's device, or a new one plus the `Set-Cookie` that remembers it.
async fn ensure_device(s: &AppState, headers: &HeaderMap) -> ApiResult<(Device, Option<String>)> {
    if let Some(dev) = api::authenticate(s, headers).await? {
        return Ok((dev, None));
    }
    let (new, dev) = api::new_device(s).await?;
    let secure = if s.base_url.starts_with("https://") {
        "; Secure"
    } else {
        ""
    };
    let cookie = format!(
        "{DEVICE_COOKIE}={}; Path=/; Max-Age={}; HttpOnly; SameSite=Lax{secure}",
        new.bearer,
        2 * 365 * DAY
    );
    Ok((dev, Some(cookie)))
}

fn redirect(to: &str, cookie: Option<String>) -> Response {
    let mut res = Redirect::to(to).into_response();
    if let Some(c) = cookie.and_then(|c| c.parse().ok()) {
        res.headers_mut().insert(header::SET_COOKIE, c);
    }
    res
}

fn page(title: &str, main: &str) -> Response {
    let main = format!("<header class=\"topp\"><a href=\"/app\">🎁 Pengegave</a></header>{main}");
    html_with_csp(
        StatusCode::OK,
        &layout_with_head(title, "app", HEAD, &main),
        CSP,
    )
}

/// A user-facing reason, or `None` for a server fault (answered with a 500).
fn reason(e: &ApiError) -> Option<&'static str> {
    Some(match e {
        ApiError::BadRequest("amount_nok is outside the allowed range") => {
            "Beløpet er utenfor det som er tillatt."
        }
        ApiError::BadRequest("min_nok is above max_nok") => {
            "Minstebeløpet er høyere enn høyestebeløpet."
        }
        ApiError::BadRequest("deadline is in the past") => "Fristen har allerede gått ut.",
        ApiError::BadRequest("invalid email") => "Det ser ikke ut som en e-postadresse.",
        ApiError::BadRequest("wrong code") => "Feil kode. Prøv igjen.",
        ApiError::BadRequest("code expired") => "Koden er utløpt. Be om en ny.",
        ApiError::BadRequest("no code requested") => "Be om en kode først.",
        ApiError::BadRequest(_) => "Sjekk feltene og prøv igjen.",
        ApiError::TooMany(_) => "Vent litt før du ber om en ny kode.",
        ApiError::Unavailable(_) => "Vi fikk ikke sendt e-posten. Prøv igjen om litt.",
        ApiError::Conflict("already joined") => "Du er allerede med i denne spleisen.",
        ApiError::Conflict("the spleis is closed") => "Spleisen er stengt.",
        ApiError::Conflict("the spleis is not opened yet") => "Vent til gaven er åpnet.",
        ApiError::Conflict(_) => "Gaven er allerede sendt eller avbrutt.",
        ApiError::NotFound => "Fant ikke gaven.",
        ApiError::Unauthorized | ApiError::Locked(_) | ApiError::Db(_) => return None,
    })
}

/// The error as a message above the form, or as its own response for server faults.
fn error_box(e: ApiError) -> Result<String, Response> {
    match reason(&e) {
        Some(r) => Ok(format!("<p class=\"feil\" role=\"alert\">{r}</p>")),
        None => Err(e.into_response()),
    }
}

// ---------- pages ----------

async fn home(State(s): State<AppState>, headers: HeaderMap) -> Result<Response, ApiError> {
    let dev = api::authenticate(&s, &headers).await?;
    let gifts = match &dev {
        Some(dev) => api::list(&s, dev).await?,
        None => Vec::new(),
    };
    let account = if dev.as_ref().is_some_and(|d| d.signed_in) {
        "<form class=\"konto\" method=\"post\" action=\"/app/logg-ut\">Logget inn · \
         <button class=\"lenke\">Logg ut</button></form>"
    } else {
        "<p class=\"konto\"><a href=\"/app/logg-inn\">Logg inn</a> for å se gavene dine på alle enhetene dine.</p>"
    };
    let push = if gifts.is_empty() {
        ""
    } else {
        "<p id=\"push-status\" class=\"hint\" aria-live=\"polite\"></p>\
         <button id=\"push\" class=\"knapp sekundar\" hidden>🔔 Slå på varsler</button>"
    };
    let list = if gifts.is_empty() {
        "<p class=\"hint\">Du har ingen gaver ennå. Lag en, skriv ut QR-koden og pakk den inn. \
         Når gaven åpnes, får du beskjed og sender pengene selv i Vipps.</p>"
            .to_string()
    } else {
        let items: String = gifts
            .iter()
            .map(|g| {
                format!(
                    "<li><a href=\"/app/gave/{id}\"><strong>Til {to}</strong><span>{amount}</span>\
                     <small>{state}</small></a></li>",
                    id = esc(&g.id),
                    to = esc(&g.recipient_label),
                    amount = kroner(g.my_amount_nok),
                    state = esc(&state_text(g)),
                )
            })
            .collect();
        format!("<ul class=\"liste\">{items}</ul>")
    };
    Ok(page(
        "Pengegave",
        &format!(
            "<h1>Dine gaver</h1>{push}<a class=\"knapp\" href=\"/app/ny\">+ Ny gave</a>{list}{account}"
        ),
    ))
}

fn state_text(g: &GiftView) -> String {
    match g.status.as_str() {
        "created" if g.join_url.is_some() || g.givers > 1 => {
            let who = if g.givers == 1 { "giver" } else { "givere" };
            format!("Spleis, {} {who} · ikke åpnet", g.givers)
        }
        "created" => "Ikke åpnet ennå".into(),
        "opened" if g.my_sent_at.is_none() => "Åpnet! Send pengene".into(),
        "opened" => "Åpnet · du har sendt".into(),
        "sent" => "Sendt 🎉".into(),
        _ => "Avbrutt".into(),
    }
}

/// Every field as text: an empty number field must not fail the whole form.
#[derive(Deserialize, Default)]
struct GiftForm {
    #[serde(default)]
    recipient_label: String,
    #[serde(default)]
    from_label: String,
    #[serde(default)]
    amount_nok: String,
    #[serde(default)]
    message: String,
    #[serde(default)]
    theme: String,
    #[serde(default)]
    wrapping: String,
    #[serde(default)]
    spleis: String,
    #[serde(default)]
    min_nok: String,
    #[serde(default)]
    max_nok: String,
    #[serde(default)]
    deadline: String,
}

fn number(s: &str) -> Option<i64> {
    s.trim().replace([' ', '\u{a0}'], "").parse().ok()
}

impl GiftForm {
    fn to_gift(&self) -> Result<NewGift, ApiError> {
        let spleis = (!self.spleis.is_empty())
            .then(|| -> Result<Spleis, ApiError> {
                Ok(Spleis {
                    min_nok: number(&self.min_nok),
                    max_nok: number(&self.max_nok),
                    deadline: match self.deadline.trim() {
                        "" => None,
                        d => Some(end_of_day(d).ok_or(ApiError::BadRequest("bad date"))?),
                    },
                })
            })
            .transpose()?;
        Ok(NewGift {
            recipient_label: self.recipient_label.clone(),
            from_label: self.from_label.clone(),
            amount_nok: number(&self.amount_nok).ok_or(ApiError::BadRequest("amount"))?,
            message: Some(self.message.trim().to_string()).filter(|m| !m.is_empty()),
            theme: self.theme.clone(),
            wrapping: self.wrapping.clone(),
            unlock_at: None,
            spleis,
        })
    }
}

async fn new_form() -> Response {
    page("Ny gave", &gift_form(&GiftForm::default(), ""))
}

fn gift_form(f: &GiftForm, error: &str) -> String {
    let radios = |name: &str, options: &[&str], chosen: &str, swatch: bool| -> String {
        let chosen = if options.contains(&chosen) {
            chosen
        } else {
            options[0]
        };
        options
            .iter()
            .map(|o| {
                format!(
                    "<label><input type=\"radio\" name=\"{name}\" value=\"{o}\"{c}>{s}{label}</label>",
                    c = if *o == chosen { " checked" } else { "" },
                    s = if swatch { format!("<span class=\"prove papir-{o}\"></span>") } else { String::new() },
                    label = capitalize(o),
                )
            })
            .collect()
    };
    format!(
        "<h1>Ny gave</h1>{error}<form class=\"skjema\" method=\"post\" action=\"/app/ny\">\
         <label>Til<input name=\"recipient_label\" required maxlength=\"60\" placeholder=\"Mormor\" value=\"{to}\"></label>\
         <label>Fra<input name=\"from_label\" required maxlength=\"60\" placeholder=\"Ola og Kari\" value=\"{from}\"></label>\
         <label>Beløp (kr)<input name=\"amount_nok\" type=\"number\" inputmode=\"numeric\" min=\"1\" max=\"100000\" required value=\"{amount}\"></label>\
         <label>Hilsen<textarea name=\"message\" maxlength=\"500\" rows=\"3\" placeholder=\"God jul!\">{message}</textarea></label>\
         <fieldset><legend>Anledning</legend><div class=\"valg\">{themes}</div></fieldset>\
         <fieldset><legend>Gavepapir</legend><div class=\"valg\">{wrappings}</div></fieldset>\
         <details{open}><summary>Spleis med andre</summary>\
         <label><input type=\"checkbox\" name=\"spleis\" value=\"1\"{checked}> La andre bli med</label>\
         <p class=\"hint\">Du får en lenke å dele. Ingen ser hva de andre gir, bare totalen når gaven åpnes.</p>\
         <label>Minst (kr)<input name=\"min_nok\" type=\"number\" inputmode=\"numeric\" min=\"1\" value=\"{min}\"></label>\
         <label>Høyst (kr)<input name=\"max_nok\" type=\"number\" inputmode=\"numeric\" min=\"1\" value=\"{max}\"></label>\
         <label>Frist for å bli med<input name=\"deadline\" type=\"date\" value=\"{deadline}\"></label>\
         </details><button class=\"knapp\">Lag gaven</button></form>",
        to = esc(&f.recipient_label),
        from = esc(&f.from_label),
        amount = esc(&f.amount_nok),
        message = esc(&f.message),
        themes = radios("theme", THEMES, &f.theme, false),
        wrappings = radios("wrapping", WRAPPINGS, &f.wrapping, true),
        open = if f.spleis.is_empty() { "" } else { " open" },
        checked = if f.spleis.is_empty() { "" } else { " checked" },
        min = esc(&f.min_nok),
        max = esc(&f.max_nok),
        deadline = esc(&f.deadline),
    )
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

async fn create(
    State(s): State<AppState>,
    headers: HeaderMap,
    Form(f): Form<GiftForm>,
) -> Response {
    let result = async {
        let gift = f.to_gift()?;
        let (dev, cookie) = ensure_device(&s, &headers).await?;
        let v = api::create(&s, &dev, gift).await?;
        Ok::<_, ApiError>(redirect(&format!("/app/gave/{}", v.id), cookie))
    }
    .await;
    match result {
        Ok(r) => r,
        Err(e) => match error_box(e) {
            Ok(b) => page("Ny gave", &gift_form(&f, &b)),
            Err(r) => r,
        },
    }
}

async fn gift(
    State(s): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let Some(dev) = api::authenticate(&s, &headers).await? else {
        return Ok(Redirect::to("/app").into_response());
    };
    let g = api::view(&s, &dev, &id).await?;
    let id = esc(&g.id);
    let to = esc(&g.recipient_label);
    let mut main = format!(
        "<h1>Til {to}</h1><p class=\"hint\">{}</p>",
        esc(&state_text(&g))
    );

    main += &format!(
        "<div class=\"tall\"><div>Din del<b>{}</b></div><div>{}<b>{}</b></div></div>",
        kroner(g.my_amount_nok),
        if g.total_nok.is_some() {
            "Til sammen"
        } else {
            "Givere"
        },
        g.total_nok
            .map(kroner)
            .unwrap_or_else(|| g.givers.to_string()),
    );

    if g.status == "opened" && g.my_sent_at.is_none() {
        main += &format!(
            "<p>Send {amount} til {to} i Vipps, og trykk «Jeg har sendt» etterpå.</p>\
             <button id=\"kopier\" class=\"knapp sekundar\" data-belop=\"{digits}\" hidden>\
             Kopier beløpet ({amount})</button>\
             <a class=\"knapp\" href=\"vipps://\">Åpne Vipps og send til {to}</a>\
             <form method=\"post\" action=\"/app/gave/{id}/sendt\">\
             <button class=\"knapp sekundar\">Jeg har sendt pengene</button></form>",
            amount = kroner(g.my_amount_nok),
            // Vipps has no public link that pre-fills a person's number or an amount
            // (docs/ARCHITECTURE.md), so the amount goes via the clipboard.
            digits = g.my_amount_nok,
        );
    }
    if g.status == "created" {
        if let Some(url) = &g.url {
            main += &format!(
                "<h2>QR-koden</h2><p>Skriv den ut og pakk den inn i gaven, eller send lenken.</p>\
                 <img class=\"qr\" src=\"/api/gifts/{id}/qr.svg\" alt=\"QR-kode til gaven\">\
                 <label class=\"del\">Lenke til {to}<input readonly value=\"{url}\"></label>",
                url = esc(url),
            );
        }
        if let Some(join) = &g.join_url {
            let limits = match (g.min_nok, g.max_nok) {
                (Some(a), Some(b)) => format!(" Beløp mellom {} og {}.", kroner(a), kroner(b)),
                (Some(a), None) => format!(" Minst {}.", kroner(a)),
                (None, Some(b)) => format!(" Høyst {}.", kroner(b)),
                (None, None) => String::new(),
            };
            let deadline = g
                .join_deadline
                .map(|d| format!(" Frist {}.", date(d)))
                .unwrap_or_default();
            main += &format!(
                "<h2>Spleis</h2><p>Del lenken med dem som vil være med.{limits}{deadline}</p>\
                 <label class=\"del\">Lenke for å bli med<input readonly value=\"{join}\"></label>",
                join = esc(join),
            );
        }
    }
    if g.is_organizer && matches!(g.status.as_str(), "created" | "opened") {
        main += &format!(
            "<details><summary>Avbryt gaven</summary>\
             <p>QR-koden slutter å virke. Det kan ikke angres.</p>\
             <form method=\"post\" action=\"/app/gave/{id}/avbryt\">\
             <button class=\"knapp fare\">Ja, avbryt gaven</button></form></details>"
        );
    }
    Ok(page(&format!("Til {to}"), &main))
}

async fn sent(
    State(s): State<AppState>,
    dev: Device,
    Path(id): Path<String>,
) -> ApiResult<Redirect> {
    api::send_share(&s, &dev, &id).await?;
    Ok(Redirect::to(&format!("/app/gave/{id}")))
}

async fn cancel(
    State(s): State<AppState>,
    dev: Device,
    Path(id): Path<String>,
) -> ApiResult<Redirect> {
    api::cancel(&s, &dev, &id).await?;
    Ok(Redirect::to("/app"))
}

#[derive(Deserialize, Default)]
struct JoinForm {
    #[serde(default)]
    from_label: String,
    #[serde(default)]
    amount_nok: String,
}

async fn join_form(
    State(s): State<AppState>,
    Path(jt): Path<String>,
) -> Result<Response, ApiError> {
    join_page(&s, &jt, &JoinForm::default(), "").await
}

async fn join_page(
    s: &AppState,
    jt: &str,
    f: &JoinForm,
    error: &str,
) -> Result<Response, ApiError> {
    let p = api::preview(s, jt).await?;
    let to = esc(&p.recipient_label);
    let mut main = format!(
        "<h1>Spleis til {to}</h1><p>{org} har startet en pengegave til {to}. \
         Det du gir, ser bare du. Når {to} åpner gaven, får alle beskjed om totalen \
         og sender sin del selv i Vipps.</p>{error}",
        org = esc(&p.organizer),
    );
    if !p.open {
        main += "<p class=\"feil\">Spleisen er stengt.</p>";
        return Ok(page("Spleis", &main));
    }
    if let Some(d) = p.join_deadline {
        main += &format!("<p class=\"hint\">Frist {}.</p>", date(d));
    }
    main += &format!(
        "<form class=\"skjema\" method=\"post\" action=\"/app/join/{jt}\">\
         <label>Navnet ditt, slik {to} ser det<input name=\"from_label\" required maxlength=\"60\" value=\"{from}\"></label>\
         <label>Beløp (kr)<input name=\"amount_nok\" type=\"number\" inputmode=\"numeric\" required \
         min=\"{min}\" max=\"{max}\" value=\"{amount}\"></label>\
         <button class=\"knapp\">Bli med</button></form>",
        jt = esc(jt),
        from = esc(&f.from_label),
        amount = esc(&f.amount_nok),
        min = p.min_nok.unwrap_or(1),
        max = p.max_nok.unwrap_or(100_000),
    );
    Ok(page("Spleis", &main))
}

async fn join(
    State(s): State<AppState>,
    headers: HeaderMap,
    Path(jt): Path<String>,
    Form(f): Form<JoinForm>,
) -> Result<Response, ApiError> {
    let result = async {
        let j = Join {
            from_label: f.from_label.clone(),
            amount_nok: number(&f.amount_nok).ok_or(ApiError::BadRequest("amount"))?,
        };
        let (dev, cookie) = ensure_device(&s, &headers).await?;
        let v = api::join_gift(&s, &dev, &jt, j).await?;
        Ok::<_, ApiError>(redirect(&format!("/app/gave/{}", v.id), cookie))
    }
    .await;
    match result {
        Ok(r) => Ok(r),
        Err(e) => match error_box(e) {
            Ok(b) => join_page(&s, &jt, &f, &b).await,
            Err(r) => Ok(r),
        },
    }
}

// ---------- login ----------

#[derive(Deserialize, Default)]
struct LoginForm {
    #[serde(default)]
    email: String,
    #[serde(default)]
    code: String,
}

const LOGIN_INTRO: &str = "<h1>Logg inn</h1><p>Skriv e-postadressen din, så sender vi deg en kode. \
    Da ser du gavene dine på alle enhetene dine, og gaver du har laget her blir med.</p>\
    <p class=\"hint\">Vi lagrer ikke adressen, bare et fingeravtrykk av den som kjenner deg igjen.</p>";

async fn login_form() -> Response {
    page("Logg inn", &email_form("", ""))
}

fn email_form(email: &str, error: &str) -> String {
    format!(
        "{LOGIN_INTRO}{error}<form class=\"skjema\" method=\"post\" action=\"/app/logg-inn\">\
         <label>E-post<input name=\"email\" type=\"email\" autocomplete=\"email\" required \
         maxlength=\"254\" value=\"{}\"></label><button class=\"knapp\">Send kode</button></form>",
        esc(email)
    )
}

fn code_form(error: &str) -> String {
    format!(
        "<h1>Skriv inn koden</h1><p>Vi har sendt en kode på seks sifre. Den gjelder i 15 minutter.</p>{error}\
         <form class=\"skjema\" method=\"post\" action=\"/app/logg-inn/kode\">\
         <label>Kode<input name=\"code\" inputmode=\"numeric\" autocomplete=\"one-time-code\" \
         pattern=\"[0-9]{{6}}\" maxlength=\"6\" required></label>\
         <button class=\"knapp\">Logg inn</button></form>\
         <p class=\"hint\"><a href=\"/app/logg-inn\">Fikk du ingen e-post? Prøv igjen.</a></p>"
    )
}

async fn login_start(
    State(s): State<AppState>,
    headers: HeaderMap,
    Form(f): Form<LoginForm>,
) -> Response {
    let result = async {
        let (dev, cookie) = ensure_device(&s, &headers).await?;
        crate::login::start(&s, &dev, &f.email).await?;
        Ok::<_, ApiError>(cookie)
    }
    .await;
    match result {
        Ok(cookie) => {
            let mut res = page("Skriv inn koden", &code_form(""));
            if let Some(c) = cookie.and_then(|c| c.parse().ok()) {
                res.headers_mut().insert(header::SET_COOKIE, c);
            }
            res
        }
        Err(e) => match error_box(e) {
            Ok(b) => page("Logg inn", &email_form(&f.email, &b)),
            Err(r) => r,
        },
    }
}

async fn login_code(State(s): State<AppState>, dev: Device, Form(f): Form<LoginForm>) -> Response {
    match crate::login::verify(&s, &dev, &f.code).await {
        Ok(()) => Redirect::to("/app").into_response(),
        Err(e) => match error_box(e) {
            Ok(b) => page("Skriv inn koden", &code_form(&b)),
            Err(r) => r,
        },
    }
}

async fn logout(State(s): State<AppState>, dev: Device) -> ApiResult<Redirect> {
    crate::login::logout(&s, &dev).await?;
    Ok(Redirect::to("/app"))
}

// ---------- dates ----------

// shortcut: Oslo as UTC+1 all year, so summer deadlines end at 01:00 the next day.
// Pull in a tz crate if that hour ever matters.
const OSLO: i64 = 3600;

/// "2026-12-24" -> the end of that day in Oslo, as unix seconds.
fn end_of_day(s: &str) -> Option<i64> {
    let mut p = s.splitn(3, '-').map(|x| x.parse::<i64>().ok());
    let (y, m, d) = (p.next()??, p.next()??, p.next()??);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    Some((days_from_civil(y, m, d) + 1) * DAY - OSLO)
}

/// The Oslo date a deadline from [`end_of_day`] falls on, as "24.12.2026".
fn date(t: i64) -> String {
    let (y, m, d) = civil_from_days((t + OSLO - 1).div_euclid(DAY));
    format!("{d}.{m}.{y}")
}

/// Days since 1970-01-01 (Howard Hinnant's algorithm).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_round_trip() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2000, 3, 1), 11_017);
        for day in [-1000, 0, 11_016, 20_811, 50_000] {
            let (y, m, d) = civil_from_days(day);
            assert_eq!(days_from_civil(y, m, d), day);
        }
        // Christmas Eve 2026 ends at 23:00 UTC in Oslo's winter time.
        assert_eq!(end_of_day("2026-12-24"), Some(1_798_153_200));
        assert_eq!(date(end_of_day("2026-12-24").unwrap()), "24.12.2026");
        assert_eq!(end_of_day("2026-13-01"), None);
        assert_eq!(end_of_day("bad"), None);
    }

    #[test]
    fn numbers_tolerate_spaces() {
        assert_eq!(number(" 1 500 "), Some(1500));
        assert_eq!(number(""), None);
    }
}
