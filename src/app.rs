//! The giver app at `/app`: server-rendered pages and plain form posts. The device's
//! bearer lives in an HttpOnly cookie, made at the first post. The only client code is
//! the Rust/WASM module in `client/` (push button) and `static/sw.js`.

use axum::{
    Form, Router,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Redirect, Response},
    routing::get,
};
use serde::Deserialize;

use crate::{
    AppState,
    api::{self, DEVICE_COOKIE, Device, GiftView, Join, NewGift, Spleis},
    design,
    error::{ApiError, ApiResult},
    login,
    page::{esc, html_with_csp, kroner, layout_with_head},
};

const DAY: i64 = 24 * 60 * 60;
const CSP: &str = "default-src 'none'; style-src 'self'; img-src 'self'; font-src 'self'; script-src 'self' \
                   'wasm-unsafe-eval'; connect-src 'self'; manifest-src 'self'; worker-src 'self'; \
                   form-action 'self'; frame-ancestors 'none'; base-uri 'none'";
const HEAD: &str = "<link rel=\"manifest\" href=\"/manifest.webmanifest\">\
                    <script type=\"module\" src=\"/boot.js\"></script>";
/// Page background, light and dark (`--papp` in the CSS), for the browser and status bar.
const BG_LIGHT: &str = "#f6f4fa";
const BG_DARK: &str = "#1a1230";

/// The bow on the home present, in gold: boxy loops with a fold across them, a small knot
/// and thin tails. Drawn as the left half, mirrored for the right.
const BOW: &str = "<svg class=\"sloyfe-hode\" viewBox=\"0 0 120 80\" aria-hidden=\"true\">\
<defs><linearGradient id=\"sloyfe-gull\" x1=\"0\" y1=\"8\" x2=\"0\" y2=\"74\" gradientUnits=\"userSpaceOnUse\"><stop offset=\"0\" stop-color=\"#fbe6a2\"/><stop offset=\".45\" stop-color=\"#e6b85a\"/><stop offset=\"1\" stop-color=\"#c08a2e\"/></linearGradient><linearGradient id=\"sloyfe-mork\" x1=\"0\" y1=\"8\" x2=\"0\" y2=\"74\" gradientUnits=\"userSpaceOnUse\"><stop offset=\"0\" stop-color=\"#b88a35\"/><stop offset=\"1\" stop-color=\"#7e5718\"/></linearGradient></defs>\
<g><path fill=\"url(#sloyfe-mork)\" d=\"M55 36C51 51 43 64 31 76l8 2C50 66 57 51 61 37z\"/><path fill=\"url(#sloyfe-gull)\" d=\"M55 36C50 50 42 63 31 76l5 0C47 64 54 50 58 37z\"/><path fill=\"url(#sloyfe-gull)\" d=\"M57 25C46 14 30 5 19 5 11 5 8 13 8 27s3 22 11 22c10 0 26-6 38-14z\"/><path fill=\"url(#sloyfe-mork)\" d=\"M57 27C45 24 31 21 18 22c-2 4-2 10 0 13 13 0 27-1 39-4z\"/><path fill=\"url(#sloyfe-gull)\" d=\"M57 29c-13-1-26-1-38 0 12 1 26 2 38 1z\"/><path fill=\"#fff\" opacity=\".45\" d=\"M50 18C40 12 28 8 20 8c-5 0-8 3-9 9 3-4 6-6 10-6 9 0 19 3 29 7z\"/></g>\
<g transform=\"translate(120 0) scale(-1 1)\"><path fill=\"url(#sloyfe-mork)\" d=\"M55 36C51 51 43 64 31 76l8 2C50 66 57 51 61 37z\"/><path fill=\"url(#sloyfe-gull)\" d=\"M55 36C50 50 42 63 31 76l5 0C47 64 54 50 58 37z\"/><path fill=\"url(#sloyfe-gull)\" d=\"M57 25C46 14 30 5 19 5 11 5 8 13 8 27s3 22 11 22c10 0 26-6 38-14z\"/><path fill=\"url(#sloyfe-mork)\" d=\"M57 27C45 24 31 21 18 22c-2 4-2 10 0 13 13 0 27-1 39-4z\"/><path fill=\"url(#sloyfe-gull)\" d=\"M57 29c-13-1-26-1-38 0 12 1 26 2 38 1z\"/><path fill=\"#fff\" opacity=\".45\" d=\"M50 18C40 12 28 8 20 8c-5 0-8 3-9 9 3-4 6-6 10-6 9 0 19 3 29 7z\"/></g>\
<rect fill=\"url(#sloyfe-mork)\" x=\"52\" y=\"21\" width=\"16\" height=\"18\" rx=\"5\"/><rect fill=\"url(#sloyfe-gull)\" x=\"54\" y=\"21\" width=\"12\" height=\"17\" rx=\"4\"/></svg>";

/// The device's chosen look: "auto" (follow the phone), "lys" or "mork". A cookie, so it
/// needs no account and no script.
const LOOK_COOKIE: &str = "pg_utseende";

tokio::task_local! {
    static LOOK: &'static str;
}

/// Reads the look cookie once per request, for [`shell`] to use.
async fn look_scope(req: axum::extract::Request, next: axum::middleware::Next) -> Response {
    let look = req
        .headers()
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .find_map(|c| c.trim().strip_prefix(LOOK_COOKIE)?.strip_prefix('='))
        .and_then(|v| ["lys", "mork"].into_iter().find(|l| *l == v))
        .unwrap_or("auto");
    LOOK.scope(look, next.run(req)).await
}

fn look() -> &'static str {
    LOOK.try_with(|l| *l).unwrap_or("auto")
}

pub fn router(limit: &crate::Limit, login: &crate::Limit) -> Router<AppState> {
    Router::new()
        .route("/app", get(home))
        .route("/app/gave/{id}", get(gift))
        .route("/app/gave/{id}/sendt", axum::routing::post(sent))
        .route("/app/gave/{id}/avbryt", axum::routing::post(cancel))
        .route("/app/gave/{id}/arkiver", axum::routing::post(archive))
        .route("/app/gave/{id}/slett", axum::routing::post(delete))
        .route("/app/innstillinger", get(settings).post(save_settings))
        .route("/app/gave/{id}/kort", get(card).post(card_design))
        .route("/app/logg-ut", axum::routing::post(logout))
        .route("/app/slett-konto", axum::routing::post(delete_account))
        .route("/om", get(|| async { info_page("Slik virker det", ABOUT) }))
        .route(
            "/personvern",
            get(|| async { info_page("Personvern", PRIVACY) }),
        )
        .route("/hjelp", get(|| async { info_page("Hjelp", HELP) }))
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
        .route(
            "/favicon.ico",
            get(|| asset("image/x-icon", "max-age=86400", FAVICON)),
        )
        .route(
            "/ikon-180.png",
            get(|| asset("image/png", "max-age=86400", ICON_180)),
        )
        .route(
            "/ikon-512.png",
            get(|| asset("image/png", "max-age=86400", ICON_512)),
        )
        .merge(
            Router::new()
                // Anything that creates devices, sends mail or renders a PDF.
                .route("/app/ny", get(new_form).post(create))
                .route("/app/gave/{id}/kort.pdf", get(card_pdf))
                .route("/app/gave/{id}/kort/send", axum::routing::post(card_mail))
                .route("/app/logg-inn", get(login_form))
                .route("/app/logg-inn/kode", axum::routing::post(login_code))
                .route("/app/join/{jt}", get(join_form).post(join))
                .route_layer(limit.clone()),
        )
        .merge(
            Router::new()
                .route("/app/logg-inn", axum::routing::post(login_start))
                .route_layer(login.clone()),
        )
        .layer(axum::middleware::from_fn(look_scope))
}

// ---------- assets ----------

const SW: &[u8] = include_bytes!("../static/sw.js");
const BOOT: &[u8] = include_bytes!("../static/boot.js");
// Built from client/ by scripts/build-client.sh and committed, so `cargo test` needs no
// wasm toolchain. The CI image job rebuilds them before building the server.
const GLUE: &[u8] = include_bytes!("../static/pkg/client.js");
const WASM: &[u8] = include_bytes!("../static/pkg/client_bg.wasm");
// The app icon (a banknote tied with a gold ribbon). The PNGs are copies of the iOS
// app's icons in native/icons; replace all of them together.
const ICON: &[u8] = include_bytes!("../static/ikon.svg");
const FAVICON: &[u8] = include_bytes!("../static/favicon.ico");
const ICON_180: &[u8] = include_bytes!("../static/ikon-180.png");
const ICON_512: &[u8] = include_bytes!("../static/ikon-512.png");
const MANIFEST: &[u8] =
    br##"{"name":"Pengegave","short_name":"Pengegave","start_url":"/app","scope":"/",
"display":"standalone","background_color":"#f6f4fa","theme_color":"#f6f4fa","lang":"nb",
"icons":[{"src":"/ikon.svg?v=2","sizes":"any","type":"image/svg+xml","purpose":"any"},\n{"src":"/ikon-512.png?v=2","sizes":"512x512","type":"image/png","purpose":"any maskable"}]}"##;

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

// ---------- about, privacy, help ----------

const INFO_LINKS: &str = "<a href=\"/om\">Slik virker det</a> · <a href=\"/personvern\">Personvern</a> · \
     <a href=\"/hjelp\">Hjelp</a>";

/// Who answers for the service and its data, named on the privacy and help pages.
const OPERATOR: &str = "Bogentech AS (org.nr. 935 115 086)";
const SUPPORT: &str = "support@bogentech.no";

fn info_page(title: &str, body: &str) -> Response {
    let body = body
        .replace("{OPERATOR}", OPERATOR)
        .replace("{SUPPORT}", SUPPORT);
    page(title, &format!("<article class=\"tekst\">{body}</article>"))
}

const ABOUT: &str = "<h1>Slik virker det</h1>\
<p>Pengegave gjør pengegaver til noe du kan pakke inn og gi bort.</p>\
<ol class=\"steg\">\
<li><strong>Lag gaven.</strong> Skriv hvem den er til, hvor mye du vil gi og en hilsen. \
Du får en QR-kode på et gavekort du kan skrive ut eller sende til deg selv.</li>\
<li><strong>Gi bort kortet.</strong> Mottakeren skanner koden med kameraet og pakker opp gaven \
på telefonen. Mottakeren trenger ingen app eller konto.</li>\
<li><strong>Send pengene.</strong> Du får et varsel når gaven er åpnet. Da sender du pengene \
selv i Vipps, og merker gaven som sendt.</li></ol>\
<h2>Spleis</h2>\
<p>Flere kan gi en gave sammen. Hver giver ser bare sitt eget beløp. Summen vises først når \
gaven er åpnet, og ingen ser hva de andre ga.</p>\
<h2>Det Pengegave ikke gjør</h2>\
<p>Pengegave flytter aldri penger og ser aldri kontoen din. Kontoen din har ikke telefonnummer \
eller e-postadresse. Pengegave er ikke laget av eller knyttet til Vipps.</p>";

const PRIVACY: &str = "<h1>Personvern</h1>\
<p>{OPERATOR} er ansvarlig for opplysningene i Pengegave. Spørsmål om personvern sender du til \
<a href=\"mailto:{SUPPORT}\">{SUPPORT}</a>.</p>\
<h2>Det vi lagrer</h2><ul>\
<li><strong>Enheten din.</strong> En tilfeldig nøkkel i en informasjonskapsel på telefonen, så den \
kjenner igjen gavene dine. Hos oss ligger bare en hash av nøkkelen.</li>\
<li><strong>Gavene.</strong> Det du skriver: hvem gaven er til, hvem den er fra, hilsenen, beløpet og \
gavepapiret, og når gaven ble laget, åpnet og sendt.</li>\
<li><strong>Varsler.</strong> Slår du på varsler, lagrer vi adressen som Apple, Google eller Mozilla gir \
telefonen din for varsler. Selve varselet inneholder bare et gavenummer, ingen navn eller beløp.</li>\
<li><strong>Innlogging.</strong> E-postadressen din lagres ikke. Vi lagrer en kodet verdi som kjenner igjen \
kontoen, men som ikke kan gjøres om til adressen. Innloggingskoden og gavekort du ber om på e-post, \
sendes gjennom vår egen e-posttjeneste. E-posten og adressen slettes der etter 30 dager. \
Adresser som ikke kan ta imot e-post, huskes bare som en kodet verdi.</li>\
<li><strong>Utseende.</strong> Velger du lyst eller mørkt utseende, huskes valget i en informasjonskapsel.</li></ul>\
<p>Den som åpner en gave, trenger ingen konto. Telefonen får en nøkkel som over, og gaven knyttes til den, \
så du finner den igjen under Mottatt. Giverne ser bare at og når gaven ble åpnet, ikke hvem som åpnet den. \
En mottatt gave forsvinner når giverne sletter den.</p>\
<h2>Det vi ikke gjør</h2>\
<p>Ingen analyseverktøy, ingen reklame og ingen skript fra andre. Vi selger eller deler ikke opplysninger, \
og vi flytter aldri penger.</p>\
<h2>Hvor lenge</h2><ul>\
<li>Avbrutte gaver slettes etter 30 dager.</li>\
<li>Gaver som aldri blir sendt, slettes etter ett år.</li>\
<li>Sendte gaver ligger i arkivet ditt til du sletter dem.</li>\
<li>En enhet uten gaver og uten innlogging slettes etter 30 dager.</li>\
<li>Innloggingskoder slettes når de går ut, etter 15 minutter.</li></ul>\
<h2>Hvor</h2>\
<p>Opplysningene ligger på servere hos Hetzner i Falkenstein i Tyskland.</p>\
<h2>Grunnlag og rettigheter</h2>\
<p>Vi behandler opplysningene for å levere tjenesten du ber om (personvernforordningen artikkel 6 nr. 1 \
bokstav b). Du kan be om innsyn, retting og sletting. Du sletter kontoen og alle gavene dine selv under \
Innstillinger. Du kan også klage til Datatilsynet.</p>";

const HELP: &str = "<h1>Hjelp</h1>\
<h2>Mottakeren får ikke åpnet gaven</h2>\
<p>Be mottakeren skanne QR-koden med kameraet på telefonen. En gave med dato kan ikke åpnes før \
den dagen. En avbrutt gave kan ikke åpnes.</p>\
<h2>Jeg får ikke varsler</h2>\
<p>Trykk «Slå på varsler» på forsiden og tillat varsler. På iPhone virker varsler bare når Pengegave \
er lagt til på Hjem-skjermen eller installert som app.</p>\
<h2>Hvordan sender jeg pengene?</h2>\
<p>Når gaven er åpnet, viser gaven en knapp som kopierer beløpet og en som åpner Vipps. Velg mottakeren \
i Vipps, lim inn beløpet og send. Trykk så «Jeg har sendt pengene».</p>\
<h2>Kan jeg angre?</h2>\
<p>Du kan avbryte en gave til pengene er sendt. Avbrutte gaver kan slettes.</p>\
<h2>Gavene mine på flere telefoner</h2>\
<p>Logg inn med e-postadressen din på hver telefon. Da deler de samme gaver.</p>\
<h2>Slette kontoen</h2>\
<p>Gå til Innstillinger og velg «Slett kontoen».</p>\
<h2>Kontakt</h2>\
<p>Skriv til <a href=\"mailto:{SUPPORT}\">{SUPPORT}</a>.</p>";

// ---------- device cookie ----------

/// The caller's device, or a new one plus the `Set-Cookie` that remembers it.
pub(crate) async fn ensure_device(
    s: &AppState,
    headers: &HeaderMap,
) -> ApiResult<(Device, Option<String>)> {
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

pub(crate) fn redirect(to: &str, cookie: Option<String>) -> Response {
    let mut res = Redirect::to(to).into_response();
    if let Some(c) = cookie.and_then(|c| c.parse().ok()) {
        res.headers_mut().insert(header::SET_COOKIE, c);
    }
    res
}

/// A subpage: the app bar leads back to the list (standalone apps have no back button).
fn page(title: &str, main: &str) -> Response {
    subpage(title, "/app", "Gavene dine", main)
}

fn subpage(title: &str, back: &str, back_text: &str, main: &str) -> Response {
    shell(
        title,
        &format!("<a class=\"tilbake\" href=\"{back}\">{back_text}</a>"),
        main,
    )
}

fn shell(title: &str, bar: &str, main: &str) -> Response {
    // The native app opens the camera on this link; browsers get instructions.
    let scan = "<a class=\"skann\" href=\"/app/skann\">Skann QR-kode</a>";
    let main = format!("<header class=\"topp\">{bar}{scan}</header>{main}");
    html_with_csp(
        StatusCode::OK,
        &layout_with_head(
            title,
            match look() {
                "lys" => "app utseende-lys",
                "mork" => "app utseende-mork",
                _ => "app",
            },
            &format!(
                "{HEAD}{}",
                match look() {
                    "lys" => format!("<meta name=\"theme-color\" content=\"{BG_LIGHT}\">"),
                    "mork" => format!("<meta name=\"theme-color\" content=\"{BG_DARK}\">"),
                    _ => format!(
                        "<meta name=\"theme-color\" content=\"{BG_LIGHT}\" media=\"(prefers-color-scheme: light)\">\
                         <meta name=\"theme-color\" content=\"{BG_DARK}\" media=\"(prefers-color-scheme: dark)\">"
                    ),
                }
            ),
            &main,
        ),
        CSP,
    )
}

/// Opened and not yet sent by this giver: the one state that needs them.
fn waiting(g: &GiftView) -> bool {
    g.status == "opened" && g.my_sent_at.is_none()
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
        ApiError::BadRequest("not your address") => {
            "Det er ikke adressen du logget inn med. Kortet sendes bare til deg selv."
        }
        ApiError::BadRequest("code expired") => "Koden er utløpt. Be om en ny.",
        ApiError::BadRequest("no code requested") => "Be om en kode først.",
        ApiError::BadRequest("days must be 1 to 3650") => "Velg mellom 1 og 3650 dager.",
        ApiError::BadRequest(_) => "Sjekk feltene og prøv igjen.",
        ApiError::TooMany(_) => "Vent litt før du ber om en ny kode.",
        ApiError::Unavailable(_) => "Vi fikk ikke sendt e-posten. Prøv igjen om litt.",
        ApiError::Conflict("already joined") => "Du er allerede med i denne spleisen.",
        ApiError::Conflict("the spleis is closed") => "Spleisen er stengt.",
        ApiError::Conflict("the spleis is not opened yet") => "Vent til gaven er åpnet.",
        ApiError::Conflict("gift is already opened") => "Gaven er åpnet, så designet ligger fast.",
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

#[derive(Deserialize, Default)]
struct HomeQuery {
    #[serde(default)]
    vis: String,
}

/// The shelves of the home list, as (query value, tab label).
const SHELVES: [(&str, &str); 4] = [
    ("", "Aktive"),
    ("arkiv", "Arkiv"),
    ("avbrutt", "Avbrutt"),
    ("mottatt", "Mottatt"),
];

fn shelf_link(g: &GiftView) -> (&'static str, &'static str) {
    if g.status == "cancelled" {
        ("/app?vis=avbrutt", "Avbrutte gaver")
    } else if g.my_archived_at.is_some() {
        ("/app?vis=arkiv", "Arkivet")
    } else {
        ("/app", "Gavene dine")
    }
}

async fn home(
    State(s): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<HomeQuery>,
) -> Result<Response, ApiError> {
    let dev = api::authenticate(&s, &headers).await?;
    let shelf = match q.vis.as_str() {
        "arkiv" => api::Shelf::Archive,
        "avbrutt" => api::Shelf::Cancelled,
        _ => api::Shelf::Active,
    };
    // Mottatt: gifts this account opened, not ones it gave.
    let on_received = q.vis == "mottatt";
    let gifts = match &dev {
        Some(dev) if !on_received => api::list(&s, dev, shelf).await?,
        _ => Vec::new(),
    };
    let tabs: String = SHELVES
        .iter()
        .map(|(key, label)| {
            let href = if key.is_empty() {
                "/app".to_string()
            } else {
                format!("/app?vis={key}")
            };
            let current = if *key == q.vis.as_str()
                || (key.is_empty() && shelf == api::Shelf::Active && !on_received)
            {
                " aria-current=\"page\""
            } else {
                ""
            };
            format!("<a href=\"{href}\"{current}>{label}</a>")
        })
        .collect();
    let waiting_n = gifts.iter().filter(|g| waiting(g)).count();
    let tag = match waiting_n {
        0 => String::new(),
        1 => "<p>Én gave venter på deg</p>".to_string(),
        n => format!("<p>{n} gaver venter på deg</p>"),
    };
    // Settings belong to an account, which a first-time visitor doesn't have yet.
    let settings = if dev.is_some() {
        "<p class=\"konto\"><a href=\"/app/innstillinger\">Innstillinger</a></p>"
    } else {
        ""
    };
    let tabs = if dev.is_some() {
        format!("<nav class=\"hyller\" aria-label=\"Gaver\">{tabs}</nav>")
    } else {
        String::new()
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
         <button id=\"push\" class=\"knapp sekundar\" hidden>Slå på varsler når gaver åpnes</button>"
    };
    let mut gifts = gifts;
    gifts.sort_by_key(|g| !waiting(g)); // stable: the newest-first order stays within each group
    let list = if on_received {
        let got = match &dev {
            Some(dev) => api::received(&s, dev).await?,
            None => Vec::new(),
        };
        let keep = if dev.as_ref().is_some_and(|d| d.signed_in) || got.is_empty() {
            ""
        } else {
            crate::page::KEEP_IT
        };
        format!("{keep}{}", received_list(&got))
    } else if gifts.is_empty() && shelf == api::Shelf::Archive {
        "<p class=\"hint\">Arkivet er tomt. Gaver som er åpnet og betalt, havner her, \
         av seg selv etter en stund eller når du arkiverer dem.</p>"
            .to_string()
    } else if gifts.is_empty() && shelf == api::Shelf::Cancelled {
        "<p class=\"hint\">Ingen avbrutte gaver.</p>".to_string()
    } else if gifts.is_empty() {
        "<p class=\"hint\">Du har ingen gaver ennå. Lag en, skriv ut QR-koden og pakk den inn. \
         Når gaven åpnes, får du beskjed og sender pengene selv i Vipps.</p>"
            .to_string()
    } else {
        let items: String = gifts
            .iter()
            .map(|g| {
                format!(
                    "<li><a class=\"rad{venter}\" href=\"/app/gave/{id}\">\
                     <span class=\"pakke papir-{wrap}\" aria-hidden=\"true\"></span>\
                     <span class=\"rad-tekst\"><strong>Til {to}</strong><small>{state}</small></span>\
                     <span class=\"rad-belop\">{amount}</span></a></li>",
                    venter = if waiting(g) { " venter" } else { "" },
                    wrap = esc(&g.wrapping),
                    id = esc(&g.id),
                    to = esc(&g.recipient_label),
                    amount = kroner(g.my_amount_nok),
                    state = match (shelf, g.sent_at) {
                        (api::Shelf::Archive, Some(t)) => format!("Sendt {}", date(t)),
                        _ => esc(&state_text(g)),
                    },
                )
            })
            .collect();
        format!("<ul class=\"liste\">{items}</ul>")
    };
    Ok(shell(
        "Pengegave",
        "<span class=\"merke\">Pengegave</span>",
        &format!(
            "<section class=\"pakkehode\">{BOW}\
             <div class=\"lapp-kort\"><h1>Gavene dine</h1>{tag}</div></section>{tabs}{list}<a class=\"knapp\" href=\"/app/ny\">Lag en ny gave</a>{push}{account}{settings}<p class=\"konto\">{INFO_LINKS}</p>"
        ),
    ))
}

fn received_list(got: &[api::ReceivedGift]) -> String {
    if got.is_empty() {
        return "<p class=\"hint\">Gaver du åpner, havner her, så du ser hva du har fått og fra hvem.</p>"
            .to_string();
    }
    let items: String = got
        .iter()
        .map(|g| {
            format!(
                "<li><a class=\"rad\" href=\"/g/{tok}\">\
                 <span class=\"pakke papir-{wrap}\" aria-hidden=\"true\"></span>\
                 <span class=\"rad-tekst\"><strong>Fra {from}</strong><small>Åpnet {when}</small></span>\
                 <span class=\"rad-belop\">{amount}</span></a></li>",
                tok = esc(&g.token),
                wrap = esc(&g.wrapping),
                from = match crate::page::names(&g.from) {
                    n if n.is_empty() => "ukjent".to_string(),
                    n => esc(&n),
                },
                when = date(g.opened_at),
                amount = kroner(g.amount_nok),
            )
        })
        .collect();
    format!("<ul class=\"liste\">{items}</ul>")
}

fn state_text(g: &GiftView) -> String {
    match g.status.as_str() {
        "created" if g.join_url.is_some() || g.givers > 1 => {
            let who = if g.givers == 1 { "giver" } else { "givere" };
            format!("Spleis, {} {who} · ikke åpnet", g.givers)
        }
        "created" => "Ikke åpnet ennå".into(),
        "opened" if g.my_sent_at.is_none() => "Åpnet! Send pengene".into(),
        "opened" => "Åpnet. Du har sendt din del".into(),
        "sent" => "Pengene er sendt".into(),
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
        themes = choices("theme", &occasions(), &f.theme, false),
        wrappings = choices("wrapping", &papers(), &f.wrapping, true),
        open = if f.spleis.is_empty() { "" } else { " open" },
        checked = if f.spleis.is_empty() { "" } else { " checked" },
        min = esc(&f.min_nok),
        max = esc(&f.max_nok),
        deadline = esc(&f.deadline),
    )
}

fn occasions() -> Vec<(&'static str, &'static str)> {
    design::OCCASIONS.iter().map(|o| (o.key, o.name)).collect()
}

fn papers() -> Vec<(&'static str, &'static str)> {
    design::PAPERS.iter().map(|p| (p.key, p.name)).collect()
}

/// Radio pills; `swatch` adds a sample of the wrapping paper.
fn choices(name: &str, options: &[(&str, &str)], chosen: &str, swatch: bool) -> String {
    let chosen = options
        .iter()
        .find(|o| o.0 == chosen)
        .unwrap_or(&options[0])
        .0;
    options
        .iter()
        .map(|(key, label)| {
            format!(
                "<label><input type=\"radio\" name=\"{name}\" value=\"{key}\"{c}>{s}{label}</label>",
                c = if *key == chosen { " checked" } else { "" },
                s = if swatch {
                    format!("<span class=\"prove papir-{key}\"></span>")
                } else {
                    String::new()
                },
            )
        })
        .collect()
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
    let spleis = g.givers > 1 || g.join_url.is_some();
    let pill = match () {
        _ if waiting(&g) => " venter",
        _ if g.my_sent_at.is_some() || g.status == "sent" => " ferdig",
        _ => "",
    };
    // The gift tag on the gift's own wrapping paper: how the giver recognises it.
    let mut main = format!(
        "<section class=\"lapp papir-{wrap}\"><div class=\"lapp-kort\">\
         <h1>Til {to}</h1><p>fra {from}</p></div></section>\
         <p class=\"status{pill}\">{state}</p>\
         <p class=\"sum\">{amount}</p>{share}",
        wrap = esc(&g.wrapping),
        from = esc(&g.from_label),
        state = esc(&state_text(&g)),
        amount = kroner(g.my_amount_nok),
        share = match (spleis, g.total_nok) {
            (true, Some(t)) => format!(
                "<p class=\"dempet\">Din del av {} til sammen</p>",
                kroner(t)
            ),
            (true, None) => format!(
                "<p class=\"dempet\">Din del. {} givere så langt</p>",
                g.givers
            ),
            _ => String::new(),
        },
    );

    if waiting(&g) {
        // A real sequence, so numbered. Step 1 needs the WASM client (clipboard) and
        // stays hidden without it; the CSS counter keeps the numbering right either way.
        main += &format!(
            "<ol class=\"steg\">\
             <li hidden><p>Kopier beløpet, så du kan lime det inn i Vipps.</p>\
             <button id=\"kopier\" class=\"knapp sekundar\" data-belop=\"{digits}\">Kopier {amount}</button></li>\
             <li><p>Send {amount} til {to} i Vipps.</p>\
             <a class=\"knapp sekundar\" href=\"vipps://\">Åpne Vipps</a></li>\
             <li><p>Kom tilbake hit og si fra.</p>\
             <form method=\"post\" action=\"/app/gave/{id}/sendt\">\
             <button class=\"knapp\">Jeg har sendt pengene</button></form></li></ol>",
            amount = kroner(g.my_amount_nok),
            // Vipps has no public link that pre-fills a person's number or an amount
            // (docs/ARCHITECTURE.md), so the amount goes via the clipboard.
            digits = g.my_amount_nok,
        );
    }
    if let Some(m) = g.message.as_deref() {
        main += &format!("<blockquote class=\"hilsen\">{}</blockquote>", esc(m));
    }
    if g.status == "created" {
        if let Some(url) = &g.url {
            main += &format!(
                "<a class=\"knapp\" href=\"/app/gave/{id}/kort\">Lag et gavekort å skrive ut</a>\
                 <h2>QR-koden</h2><p>Eller skriv ut bare koden, eller send lenken.</p>\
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
    if g.status == "sent" && g.my_archived_at.is_none() {
        main += &format!(
            "<form method=\"post\" action=\"/app/gave/{id}/arkiver\">\
             <button class=\"knapp sekundar\">Flytt til arkivet</button></form>"
        );
    }
    if let Some(t) = g.my_archived_at {
        main += &format!("<p class=\"hint\">Arkivert {}.</p>", date(t));
    }
    if g.status == "cancelled" || g.my_archived_at.is_some() {
        let what = if g.status == "cancelled" && g.is_organizer {
            "Gaven slettes for godt."
        } else {
            "Gaven forsvinner fra listen din. De andre giverne beholder sin."
        };
        main += &format!(
            "<details><summary>Slett gaven</summary><p>{what} Det kan ikke angres.</p>\
             <form method=\"post\" action=\"/app/gave/{id}/slett\">\
             <button class=\"knapp fare\">Ja, slett gaven</button></form></details>"
        );
    }
    let (back, back_text) = shelf_link(&g);
    Ok(subpage(&format!("Til {to}"), back, back_text, &main))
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

async fn archive(
    State(s): State<AppState>,
    dev: Device,
    Path(id): Path<String>,
) -> ApiResult<Redirect> {
    api::archive(&s, &dev, &id).await?;
    Ok(Redirect::to("/app"))
}

async fn delete(
    State(s): State<AppState>,
    dev: Device,
    Path(id): Path<String>,
) -> ApiResult<Redirect> {
    let back = shelf_link(&api::view(&s, &dev, &id).await?).0;
    api::delete(&s, &dev, &id).await?;
    Ok(Redirect::to(back))
}

#[derive(Deserialize, Default)]
struct SettingsForm {
    #[serde(default)]
    dager: String,
    #[serde(default)]
    utseende: String,
}

#[derive(Deserialize, Default)]
struct SettingsQuery {
    #[serde(default)]
    lagret: String,
}

async fn settings(
    State(s): State<AppState>,
    dev: Device,
    Query(q): Query<SettingsQuery>,
) -> ApiResult<Response> {
    let notice = if q.lagret.is_empty() {
        ""
    } else {
        "<p class=\"melding\" role=\"status\">Lagret.</p>"
    };
    settings_page(&s, &dev, notice).await
}

async fn settings_page(s: &AppState, dev: &Device, notice: &str) -> ApiResult<Response> {
    let days = api::archive_after(s, dev)
        .await?
        .map(|d| d.to_string())
        .unwrap_or_default();
    let looks = choices(
        "utseende",
        &[
            ("auto", "Som telefonen"),
            ("lys", "Lyst"),
            ("mork", "Mørkt"),
        ],
        look(),
        false,
    );
    Ok(page(
        "Innstillinger",
        &format!(
            "<h1>Innstillinger</h1>{notice}\
             <form class=\"skjema\" method=\"post\" action=\"/app/innstillinger\">\
             <fieldset><legend>Utseende</legend><div class=\"valg\">{looks}</div></fieldset>\
             <label for=\"dager\">Flytt gaver til arkivet automatisk, så mange dager etter at pengene er sendt</label>\
             <input id=\"dager\" name=\"dager\" type=\"number\" inputmode=\"numeric\" min=\"1\" max=\"3650\" value=\"{days}\">\
             <p class=\"hint\">La feltet stå tomt for å arkivere selv. Arkiverte gaver beholdes til du sletter dem.</p>\
             <button class=\"knapp\">Lagre</button></form>\
             <details><summary>Slett kontoen</summary>\
             <p>Alle gavene dine slettes, også andelene andre har gitt i spleiser du har startet, \
             og det du har gitt i andres spleiser. Alle enheter som er logget inn på kontoen, logges ut. \
             Det kan ikke angres.</p>\
             <form method=\"post\" action=\"/app/slett-konto\">\
             <button class=\"knapp fare\">Slett kontoen og alle gavene</button></form></details>\
             <p class=\"konto\">{INFO_LINKS}</p>"
        ),
    ))
}

async fn save_settings(
    State(s): State<AppState>,
    dev: Device,
    Form(f): Form<SettingsForm>,
) -> ApiResult<Response> {
    let days = match f.dager.trim() {
        "" => None,
        d => match d.parse() {
            Ok(d) => Some(d),
            Err(_) => {
                return settings_page(
                    &s,
                    &dev,
                    "<p class=\"feil\">Skriv et helt antall dager.</p>",
                )
                .await;
            }
        },
    };
    if let Err(e) = api::set_archive_after(&s, &dev, days).await {
        return match error_box(e) {
            Ok(b) => settings_page(&s, &dev, &b).await,
            Err(r) => Ok(r),
        };
    }
    // Redirect, so the next page already wears the new look.
    let look = ["lys", "mork"].into_iter().find(|l| *l == f.utseende);
    let cookie = match look {
        Some(l) => format!(
            "{LOOK_COOKIE}={l}; Path=/; Max-Age={}; SameSite=Lax",
            2 * 365 * DAY
        ),
        None => format!("{LOOK_COOKIE}=; Path=/; Max-Age=0; SameSite=Lax"),
    };
    Ok((
        [(header::SET_COOKIE, cookie)],
        Redirect::to("/app/innstillinger?lagret=1"),
    )
        .into_response())
}

// ---------- gift card ----------

#[derive(Deserialize, Default)]
struct CardQuery {
    #[serde(default)]
    storrelse: String,
    #[serde(default)]
    sendt: String,
}

#[derive(Deserialize, Default)]
struct CardForm {
    #[serde(default)]
    theme: String,
    #[serde(default)]
    wrapping: String,
    #[serde(default)]
    storrelse: String,
    #[serde(default)]
    email: String,
}

/// The organizer's gift and its recipient URL (only they have the QR code).
async fn card_gift(s: &AppState, dev: &Device, id: &str) -> ApiResult<(GiftView, String)> {
    let g = api::view(s, dev, id).await?;
    let url = g.url.clone().ok_or(ApiError::NotFound)?;
    Ok((g, url))
}

fn card_svg(g: &GiftView, url: &str, size: &str) -> String {
    design::card_svg(&design::Card {
        to: &g.recipient_label,
        from: &g.from_label,
        message: g.message.as_deref(),
        url,
        occasion: design::occasion(&g.theme).unwrap_or(&design::OCCASIONS[0]),
        paper: design::paper(&g.wrapping).unwrap_or(&design::PAPERS[0]),
        size,
    })
}

async fn card(
    State(s): State<AppState>,
    dev: Device,
    Path(id): Path<String>,
    Query(q): Query<CardQuery>,
) -> ApiResult<Response> {
    let notice = if q.sendt.is_empty() {
        ""
    } else {
        "<p class=\"melding\" role=\"status\">Sendt. Sjekk e-posten din.</p>"
    };
    card_page(&s, &dev, &id, &q.storrelse, notice).await
}

async fn card_page(
    s: &AppState,
    dev: &Device,
    id: &str,
    size: &str,
    notice: &str,
) -> ApiResult<Response> {
    let (g, url) = card_gift(s, dev, id).await?;
    let size = design::size(size);
    let to = esc(&g.recipient_label);
    let gid = esc(&g.id);
    let sizes: Vec<(&str, &str)> = design::SIZES.iter().map(|z| (z.0, z.1)).collect();
    let design_form = if g.status == "created" {
        format!(
            "<form class=\"skjema\" method=\"post\" action=\"/app/gave/{gid}/kort\">\
             <fieldset><legend>Anledning</legend><div class=\"valg\">{themes}</div></fieldset>\
             <fieldset><legend>Gavepapir</legend><div class=\"valg\">{papers}</div></fieldset>\
             <fieldset><legend>Størrelse</legend><div class=\"valg\">{sizes}</div></fieldset>\
             <button class=\"knapp sekundar\">Vis kortet med disse valgene</button></form>\
             <p class=\"dempet\">Anledning og gavepapir gjelder også når {to} åpner gaven.</p>",
            themes = choices("theme", &occasions(), &g.theme, false),
            papers = choices("wrapping", &papers(), &g.wrapping, true),
            sizes = choices("storrelse", &sizes, size.0, false),
        )
    } else {
        "<p class=\"dempet\">Gaven er åpnet, så designet ligger fast.</p>".to_string()
    };
    let mail = if dev.signed_in {
        format!(
            "<form class=\"skjema\" method=\"post\" action=\"/app/gave/{gid}/kort/send\">\
             <input type=\"hidden\" name=\"storrelse\" value=\"{z}\">\
             <label>E-postadressen du logget inn med<input type=\"email\" name=\"email\" required \
             autocomplete=\"email\"></label>\
             <button class=\"knapp sekundar\">Send PDF-en til meg</button></form>",
            z = size.0,
        )
    } else {
        "<p class=\"dempet\"><a href=\"/app/logg-inn\">Logg inn</a> for å få kortet på e-post.</p>"
            .to_string()
    };
    let main = format!(
        "<h1>Gavekort til {to}</h1>{notice}\
         <div class=\"kort-forhand\">{svg}</div>\
         <a class=\"knapp\" href=\"/app/gave/{gid}/kort.pdf?storrelse={z}\">Last ned PDF ({z_up})</a>\
         <p class=\"dempet\">Åpne PDF-en for å skrive den ut eller dele den.</p>\
         <h2>Send på e-post</h2>{mail}<h2>Velg design</h2>{design_form}",
        svg = card_svg(&g, &url, size.0),
        z = size.0,
        z_up = size.0.to_uppercase(),
    );
    Ok(subpage(
        &format!("Gavekort til {to}"),
        &format!("/app/gave/{gid}"),
        &format!("Til {to}"),
        &main,
    ))
}

async fn card_design(
    State(s): State<AppState>,
    dev: Device,
    Path(id): Path<String>,
    Form(f): Form<CardForm>,
) -> ApiResult<Redirect> {
    api::set_design(&s, &dev, &id, &f.theme, &f.wrapping).await?;
    let size = design::size(&f.storrelse).0;
    Ok(Redirect::to(&format!(
        "/app/gave/{id}/kort?storrelse={size}"
    )))
}

async fn card_pdf(
    State(s): State<AppState>,
    dev: Device,
    Path(id): Path<String>,
    Query(q): Query<CardQuery>,
) -> ApiResult<Response> {
    let (g, url) = card_gift(&s, &dev, &id).await?;
    let pdf = design::card_pdf(&card_svg(&g, &url, design::size(&q.storrelse).0)).map_err(|e| {
        tracing::error!(error = %e, "gift card PDF failed");
        ApiError::Unavailable("could not make the PDF")
    })?;
    Ok((
        [
            (header::CONTENT_TYPE, "application/pdf"),
            (
                header::CONTENT_DISPOSITION,
                "inline; filename=\"gavekort.pdf\"",
            ),
            (header::CACHE_CONTROL, "no-store"),
        ],
        pdf,
    )
        .into_response())
}

/// Only to the address the giver signed in with: the card holds the gift's QR code,
/// and this must not become a way to mail strangers. The address is never stored.
async fn card_mail(
    State(s): State<AppState>,
    dev: Device,
    Path(id): Path<String>,
    Form(f): Form<CardForm>,
) -> ApiResult<Response> {
    let size = design::size(&f.storrelse).0;
    let result = async {
        let email = login::own_address(&s, &dev, &f.email).await?;
        let (g, url) = card_gift(&s, &dev, &id).await?;
        let pdf = design::card_pdf(&card_svg(&g, &url, size))
            .map_err(|_| ApiError::Unavailable("could not make the PDF"))?;
        s.mailer
            .send_card(&email, &g.recipient_label, pdf)
            .await
            .map_err(|e| {
                tracing::warn!(error = %e, "could not send gift card");
                ApiError::Unavailable("mail failed")
            })
    }
    .await;
    match result {
        Ok(()) => Ok(
            Redirect::to(&format!("/app/gave/{id}/kort?storrelse={size}&sendt=1")).into_response(),
        ),
        Err(e) => match error_box(e) {
            Ok(b) => card_page(&s, &dev, &id, size, &b).await,
            Err(r) => Ok(r),
        },
    }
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
        "<h1>Skriv inn koden</h1><p>Vi har sendt deg en kode på åtte tegn, som ABCD-1234. Den gjelder i 15 minutter.</p>{error}\
         <form class=\"skjema\" method=\"post\" action=\"/app/logg-inn/kode\">\
         <label>Kode<input name=\"code\" autocomplete=\"one-time-code\" autocapitalize=\"characters\" \
         autocorrect=\"off\" spellcheck=\"false\" maxlength=\"12\" required></label>\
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

async fn delete_account(State(s): State<AppState>, dev: Device) -> ApiResult<Response> {
    api::delete_account(&s, &dev).await?;
    let mut res = Redirect::to("/app").into_response();
    let gone = format!("{DEVICE_COOKIE}=; Path=/; Max-Age=0; HttpOnly; SameSite=Lax");
    res.headers_mut()
        .insert(header::SET_COOKIE, gone.parse().expect("ascii cookie"));
    Ok(res)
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
