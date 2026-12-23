//! The giver app at `/app`: server-rendered pages and plain form posts. The device's
//! bearer lives in an HttpOnly cookie, made at the first post. The only client code is
//! the Rust/WASM module in `client/` (push button) and `static/sw.js`.

use std::sync::LazyLock;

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
    page::{esc, gzip, html_with_csp, kroner, layout_with_head, or_gzip},
};

const DAY: i64 = 24 * 60 * 60;
const CSP: &str = "default-src 'none'; style-src 'self'; img-src 'self'; font-src 'self'; script-src 'self' \
                   'wasm-unsafe-eval'; connect-src 'self'; manifest-src 'self'; worker-src 'self'; \
                   form-action 'self'; frame-ancestors 'none'; base-uri 'none'";
const HEAD: &str = "<link rel=\"manifest\" href=\"/manifest.webmanifest\">\
                    <script type=\"module\" src=\"/boot.js\"></script>";
/// The device's colour theme: a key in `design::THEMES`, or absent to follow the phone.
/// A cookie, so it needs no account and no script.
const LOOK_COOKIE: &str = "pg_utseende";

tokio::task_local! {
    static LOOK: &'static str;
}

/// Reads the look cookie once per request, for [`shell`] to use.
pub(crate) async fn look_scope(
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let look = req
        .headers()
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .find_map(|c| c.trim().strip_prefix(LOOK_COOKIE)?.strip_prefix('='))
        // "lys" and "mork" are cookies from before there were themes; "dim" was the dark default.
        .and_then(|v| {
            design::theme(match v {
                "lys" => design::LIGHT,
                "mork" | "dim" => design::DARK,
                v => v,
            })
        })
        .map(|t| t.key)
        .unwrap_or("auto");
    LOOK.scope(look, next.run(req)).await
}

pub(crate) fn look() -> &'static str {
    LOOK.try_with(|l| *l).unwrap_or("auto")
}

/// Remembers the theme `key`; anything unknown goes back to following the phone.
pub(crate) fn look_cookie(key: &str) -> String {
    match design::theme(key) {
        Some(t) => format!(
            "{LOOK_COOKIE}={}; Path=/; Max-Age={}; SameSite=Lax",
            t.key,
            2 * 365 * DAY
        ),
        None => format!("{LOOK_COOKIE}=; Path=/; Max-Age=0; SameSite=Lax"),
    }
}

pub fn router(
    limit: &crate::Limit,
    login: &crate::Limit,
    crowd: &crate::Limit,
) -> Router<AppState> {
    Router::new()
        .route("/app", get(home))
        .route("/app/gave/{id}", get(gift))
        .route("/app/gave/{id}/sendt", axum::routing::post(sent))
        .route("/app/gave/{id}/avbryt", axum::routing::post(cancel))
        .route("/app/gave/{id}/arkiver", axum::routing::post(archive))
        .route("/app/gave/{id}/slett", axum::routing::post(delete))
        .route("/app/innstillinger", get(settings).post(save_settings))
        .route("/app/gave/{id}/kort", get(card).post(card_edit))
        .route("/app/logg-ut", axum::routing::post(logout))
        .route("/app/slett-konto", axum::routing::post(delete_account))
        .route("/om", get(|| async { info_page("Slik virker det", ABOUT) }))
        .route(
            "/personvern",
            get(|| async { info_page("Personvern", PRIVACY) }),
        )
        .route("/hjelp", get(|| async { info_page("Hjelp", HELP) }))
        .route(
            "/sw.js",
            get(|| async {
                // The worker runs under its script's CSP: without connect-src every fetch fails
                // and each page load shows "Du er uten nett".
                let mut res = asset("text/javascript", "no-cache", SW).await;
                res.headers_mut().insert(
                    header::CONTENT_SECURITY_POLICY,
                    header::HeaderValue::from_static("default-src 'none'; connect-src 'self'"),
                );
                res
            }),
        )
        .route(
            "/boot.js",
            get(|| asset("text/javascript", "no-cache", BOOT)),
        )
        .route(
            "/pkg/client.js",
            get(|req: HeaderMap| async move {
                static GZ: LazyLock<Vec<u8>> = LazyLock::new(|| gzip(GLUE));
                let res = asset("text/javascript", "max-age=300", GLUE).await;
                or_gzip(&req, res, &GZ)
            }),
        )
        .route(
            "/pkg/client_bg.wasm",
            get(|req: HeaderMap| async move {
                static GZ: LazyLock<Vec<u8>> = LazyLock::new(|| gzip(WASM));
                let res = asset("application/wasm", "max-age=300", WASM).await;
                or_gzip(&req, res, &GZ)
            }),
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
                .route("/app/join/{jt}", get(join_form).post(join))
                .route_layer(limit.clone()),
        )
        .merge(
            Router::new()
                .route("/app/logg-inn", get(login_form))
                .route("/app/logg-inn/kode", get(login_code_form).post(login_code))
                .route_layer(crowd.clone()),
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
pub(crate) const ICON: &[u8] = include_bytes!("../static/ikon.svg");
const FAVICON: &[u8] = include_bytes!("../static/favicon.ico");
const ICON_180: &[u8] = include_bytes!("../static/ikon-180.png");
const ICON_512: &[u8] = include_bytes!("../static/ikon-512.png");
const MANIFEST: &[u8] =
    br##"{"name":"Pengegave","short_name":"Pengegave","start_url":"/app","scope":"/",
"display":"standalone","background_color":"#f3efe6","theme_color":"#f3efe6","lang":"nb",
"icons":[{"src":"/ikon.svg?v=4","sizes":"any","type":"image/svg+xml","purpose":"any"},\n{"src":"/ikon-512.png?v=4","sizes":"512x512","type":"image/png","purpose":"any maskable"}]}"##;

pub(crate) async fn asset(
    kind: &'static str,
    cache: &'static str,
    body: &'static [u8],
) -> Response {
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
    let others: String = [
        ("/om", "Slik virker det"),
        ("/hjelp", "Hjelp"),
        ("/personvern", "Personvern"),
    ]
    .iter()
    .filter(|(_, t)| *t != title)
    .map(|(href, t)| format!("<a href=\"{href}\">{t}</a>"))
    .collect();
    page(
        title,
        &format!("<article class=\"tekst\">{body}</article><nav class=\"bunn\">{others}</nav>"),
    )
}

const ABOUT: &str = "<div class=\"bunke\" aria-hidden=\"true\"><span class=\"konv papir-kraft\"><span class=\"strimmel\"></span></span>\
<span class=\"konv papir-klassisk\"><span class=\"strimmel\"></span><span class=\"stempel\"></span></span></div>\
<h1 class=\"hode\">Slik virker det</h1>\
<p class=\"ingress\">Pengegave gjør pengegaver til noe du kan pakke inn og gi bort.</p>\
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

const PRIVACY: &str = "<h1 class=\"hode\">Personvern</h1>\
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
<li><strong>Innsyn hos oss.</strong> Noen få administratorer hos oss kan se og rette kontoer og gaver, også \
hilsen og beløp, for å hjelpe deg og stoppe misbruk. Alt de endrer, blir loggført.</li>\
<li><strong>Utseende.</strong> Velger du et fargetema, huskes valget i en informasjonskapsel.</li></ul>\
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
<li>Innloggingskoder slettes når de går ut, etter 15 minutter.</li>\
<li>For å hindre at noen fyller en innboks med koder, husker vi i én time hvor mange koder \
som er sendt til en adresse, som den samme kodede verdien.</li></ul>\
<h2>Hvor</h2>\
<p>Opplysningene ligger på servere hos Hetzner i Falkenstein i Tyskland.</p>\
<h2>Grunnlag og rettigheter</h2>\
<p>Vi behandler opplysningene for å levere tjenesten du ber om (personvernforordningen artikkel 6 nr. 1 \
bokstav b). Du kan be om innsyn, retting og sletting. Du sletter kontoen og alle gavene dine selv under \
Innstillinger. Du kan også klage til Datatilsynet.</p>";

const HELP: &str = "<h1 class=\"hode\">Hjelp</h1>\
<h2>Mottakeren får ikke åpnet gaven</h2>\
<p>Be mottakeren skanne QR-koden med kameraet på telefonen. En gave med dato kan ikke åpnes før \
den dagen. En avbrutt gave kan ikke åpnes.</p>\
<h2>Jeg får ikke varsler</h2>\
<p>Trykk «Slå på varsler» på forsiden og tillat varsler. På iPhone virker varsler i Pengegave-appen, \
eller når nettsiden er lagt til på Hjem-skjermen. Har du sagt nei før, sender knappen i appen deg til \
Innstillinger, der du kan slå varsler på.</p>\
<h2>Hvordan sender jeg pengene?</h2>\
<p>Når gaven er åpnet, viser den én knapp: «Send … i Vipps». Den kopierer beløpet og åpner Vipps. Velg \
mottakeren der, lim inn beløpet og send. Kom tilbake og trykk «Pengene er sendt».</p>\
<h2>Kortet skrives ut i feil størrelse</h2>\
<p>Velg «Faktisk størrelse» eller 100 % i utskriftsdialogen, ikke «Tilpass siden». Et A6-kort er \
10,5 × 14,8 cm, altså en fjerdedel av et A4-ark.</p>\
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
    shell(title, back, back_text, main, "")
}

/// `extra`: more body classes, e.g. the gift's paper for the full-bleed opened-gift page.
fn shell(title: &str, back: &str, back_text: &str, main: &str, extra: &str) -> Response {
    let bar = if back.is_empty() {
        "<span class=\"merke\">Pengegave</span>".to_string()
    } else {
        format!("<a class=\"tilbake\" href=\"{back}\">{back_text}</a>")
    };
    // The native app opens the camera on this link; browsers get instructions.
    let scan = "<a class=\"skann\" href=\"/app/skann\" aria-label=\"Skann QR-kode\" title=\"Skann QR-kode\">\
                <svg viewBox=\"0 0 24 24\" width=\"28\" height=\"28\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" aria-hidden=\"true\">\
                <path d=\"M4 8V5a1 1 0 0 1 1-1h3M16 4h3a1 1 0 0 1 1 1v3M20 16v3a1 1 0 0 1-1 1h-3M8 20H5a1 1 0 0 1-1-1v-3M4 12h16\"/></svg></a>";
    let main = format!("<header class=\"topp\">{bar}{scan}</header>{main}");
    html_with_csp(
        StatusCode::OK,
        &layout_with_head(
            title,
            &match design::theme(look()) {
                Some(t) => format!("app farge-{}{extra}", t.key),
                None => format!("app{extra}"),
            },
            &format!(
                "{HEAD}{}",
                match design::theme(look()) {
                    Some(t) => format!("<meta name=\"theme-color\" content=\"{}\">", t.page),
                    None => format!(
                        "<meta name=\"theme-color\" content=\"{}\" media=\"(prefers-color-scheme: light)\">\
                         <meta name=\"theme-color\" content=\"{}\" media=\"(prefers-color-scheme: dark)\">",
                        design::theme(design::LIGHT).map_or("", |t| t.page),
                        design::theme(design::DARK).map_or("", |t| t.page),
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
pub(crate) fn reason(e: &ApiError) -> Option<&'static str> {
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
        ApiError::Conflict("gift is already opened") => "Gaven er åpnet, så kortet ligger fast.",
        ApiError::Conflict("is an admin") => {
            "Brukeren er administrator. Fjern administratortilgangen først."
        }
        ApiError::Conflict("yourself") => "Du kan ikke fjerne din egen administratortilgang.",
        ApiError::Conflict("no address") => {
            "Bare brukere som har logget inn med e-post, kan velges."
        }
        ApiError::Conflict("not removable") => {
            "Bare andre enn arrangøren kan fjernes, og bare før gaven er åpnet."
        }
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

fn shelf_link(g: &GiftView) -> (&'static str, &'static str) {
    if g.status == "cancelled" {
        ("/app?vis=avbrutt", "Avbrutte gaver")
    } else if g.my_archived_at.is_some() {
        ("/app?vis=arkiv", "Arkivet")
    } else {
        ("/app", "Gavene dine")
    }
}

/// The desk (docs/DESIGN.md): a headline that says what needs you, the waiting gifts as
/// whole envelopes, the rest as envelope rows. Other shelves are their own pages.
async fn home(
    State(s): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<HomeQuery>,
) -> Result<Response, ApiError> {
    let Some(dev) = api::authenticate(&s, &headers).await? else {
        return Ok(first_run(false));
    };
    match q.vis.as_str() {
        "arkiv" => {
            return shelf_page(
                &s,
                &dev,
                api::Shelf::Archive,
                "Arkivet",
                "Arkivet er tomt. Gaver som er åpnet og betalt, havner her, \
                 av seg selv etter en stund eller når du arkiverer dem.",
            )
            .await;
        }
        "avbrutt" => {
            return shelf_page(
                &s,
                &dev,
                api::Shelf::Cancelled,
                "Avbrutte gaver",
                "Ingen avbrutte gaver.",
            )
            .await;
        }
        "mottatt" => {
            // Gifts this account opened, not ones it gave.
            let got = api::received(&s, &dev).await?;
            let keep = if dev.signed_in || got.is_empty() {
                ""
            } else {
                crate::page::KEEP_IT
            };
            return Ok(subpage(
                "Gaver du har fått",
                "/app",
                "Gavene dine",
                &format!(
                    "<h1>Gaver du har fått</h1><p class=\"hint\">Skannet på denne telefonen.</p>{keep}{}",
                    received_list(&got)
                ),
            ));
        }
        _ => {}
    }
    let gifts = api::list(&s, &dev, api::Shelf::Active).await?;
    if gifts.is_empty() {
        return Ok(first_run(dev.signed_in));
    }
    let (waiting_now, rest): (Vec<&GiftView>, Vec<&GiftView>) =
        gifts.iter().partition(|g| waiting(g));
    let (sent, unopened): (Vec<&GiftView>, Vec<&GiftView>) = rest
        .into_iter()
        .partition(|g| g.my_sent_at.is_some() || g.status == "sent");
    // Names the recipient: "venter på deg" would read as a gift *to* the giver.
    let headline = match (waiting_now.as_slice(), unopened.len()) {
        ([g], _) => format!("{} har<br>åpnet gaven", esc(&g.recipient_label)),
        ([_, ..], _) => format!("{} gaver<br>er åpnet", waiting_now.len()),
        ([], 0) => "Alt er sendt.<br>Godt jobbet.".to_string(),
        ([], _) => "Ingen gaver<br>er åpnet ennå".to_string(),
    };
    let heroes: String = waiting_now.iter().map(|g| hero(g)).collect();
    let section = |title: &str, list: &[&GiftView]| {
        if list.is_empty() {
            return String::new();
        }
        let rows: String = list.iter().map(|g| row(g)).collect();
        format!(
            "<h2 class=\"del-hode\">{title}<span>{}</span></h2><ul class=\"liste\">{rows}</ul>",
            list.len()
        )
    };
    // Without a login the gifts live in this browser only; the link is the way to keep them.
    let login = if dev.signed_in {
        ""
    } else {
        "<a href=\"/app/logg-inn\">Logg inn</a>"
    };
    let main = format!(
        "<h1 class=\"hode\">{headline}</h1>{heroes}{}{}\
         <p id=\"push-status\" class=\"hint\" aria-live=\"polite\"></p>\
         <button id=\"push\" class=\"knapp sekundar\" hidden>Slå på varsler når gaver åpnes</button>\
         <a class=\"pluss\" href=\"/app/ny\"><span aria-hidden=\"true\">+</span>Ny gave</a>\
         <nav class=\"bunn\"><a href=\"/app?vis=mottatt\">Gaver du har fått</a><a href=\"/app/innstillinger\">Innstillinger</a>{login}</nav>\
         <p class=\"konto midt\">{INFO_LINKS}</p>",
        section("Ikke åpnet ennå", &unopened),
        section("Sendt", &sent),
    );
    Ok(shell("Pengegave", "", "", &main, ""))
}

/// No device or no gifts yet: what this is, and the two ways in.
fn first_run(signed_in: bool) -> Response {
    let account = if signed_in {
        "<a href=\"/app/innstillinger\">Innstillinger</a>"
    } else {
        "<a href=\"/app/logg-inn\">Logg inn</a>"
    };
    shell(
        "Pengegave",
        "",
        "",
        &format!(
            "<div class=\"bunke\" aria-hidden=\"true\"><span class=\"konv papir-kraft\"><span class=\"strimmel\"></span></span>\
         <span class=\"konv papir-klassisk\"><span class=\"strimmel\"></span><span class=\"stempel\"></span></span></div>\
         <h1 class=\"hode\">Gi penger som en gave, ikke en overføring</h1>\
         <p>Lag et kort med QR-kode og pakk det inn. Når det skannes får du beskjed, \
         og sender pengene selv i Vipps.</p>\
         <a class=\"knapp\" href=\"/app/ny\">Lag din første gave</a>\
         <p class=\"midt\"><a href=\"/app/skann\">Har du fått et kort? Skann det</a></p>\
         <nav class=\"bunn\">{account}<a href=\"/om\">Slik virker det</a></nav>\
         <p class=\"konto midt\"><a href=\"/personvern\">Personvern</a> · <a href=\"/hjelp\">Hjelp</a></p>"
        ),
        "",
    )
}

async fn shelf_page(
    s: &AppState,
    dev: &Device,
    shelf: api::Shelf,
    title: &str,
    empty: &str,
) -> Result<Response, ApiError> {
    let gifts = api::list(s, dev, shelf).await?;
    let list = if gifts.is_empty() {
        format!("<p class=\"hint\">{empty}</p>")
    } else {
        let rows: String = gifts
            .iter()
            .map(|g| match (shelf, g.sent_at) {
                (api::Shelf::Archive, Some(t)) => row_with(g, &format!("Sendt {}", date(t))),
                _ => row(g),
            })
            .collect();
        format!("<ul class=\"liste\">{rows}</ul>")
    };
    Ok(subpage(
        title,
        "/app",
        "Gavene dine",
        &format!("<h1>{title}</h1>{list}"),
    ))
}

/// A waiting gift on the home screen: the whole envelope, amount and all.
fn hero(g: &GiftView) -> String {
    format!(
        "<a class=\"konv hel papir-{wrap}\" href=\"/app/gave/{id}\"><span class=\"strimmel\"></span>\
         <span class=\"stempel\"></span><small>Til</small><strong>{to}</strong>\
         <span class=\"sum\">{amount}</span><em>Åpnet {ago}</em>\
         <span class=\"knapp\">Send pengene</span></a>",
        wrap = esc(&g.wrapping),
        id = esc(&g.id),
        to = esc(&g.recipient_label),
        amount = kroner(g.my_amount_nok),
        ago = g.opened_at.map(ago).unwrap_or_default(),
    )
}

fn row(g: &GiftView) -> String {
    row_with(g, &state_text(g))
}

fn row_with(g: &GiftView, state: &str) -> String {
    format!(
        "<li><a class=\"konv papir-{wrap}\" href=\"/app/gave/{id}\"><span class=\"strimmel\"></span>\
         <span class=\"konv-tekst\"><strong>Til {to}</strong><small>{state}</small></span>\
         <span class=\"rad-belop\">{amount}</span></a></li>",
        wrap = esc(&g.wrapping),
        id = esc(&g.id),
        to = esc(&g.recipient_label),
        state = esc(state),
        amount = kroner(g.my_amount_nok),
    )
}

/// "for 3 min siden", "for 2 t siden", or the date once it is older than a day.
fn ago(t: i64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(t, |d| d.as_secs() as i64);
    match now - t {
        d if d < 60 => "nå".to_string(),
        d if d < 3600 => format!("for {} min siden", d / 60),
        d if d < DAY => format!("for {} t siden", d / 3600),
        _ => date(t),
    }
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
                "<li><a class=\"konv papir-{wrap}\" href=\"/g/{tok}\"><span class=\"strimmel\"></span>\
                 <span class=\"konv-tekst\"><strong>Fra {from}</strong><small>Åpnet {when}</small></span>\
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
        "opened" if g.my_sent_at.is_none() => "Åpnet. Send pengene".into(),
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

fn greeting(s: &str) -> Option<&str> {
    Some(s.trim()).filter(|m| !m.is_empty())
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
            message: greeting(&self.message).map(str::to_string),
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
    let wrap = design::paper(&f.wrapping).unwrap_or(&design::PAPERS[0]);
    let occasion = design::occasion(&f.theme).unwrap_or(&design::OCCASIONS[0]);
    // The envelope at the top redraws as the giver types (client/src/lib.rs); without the
    // client it shows what was typed so far, or the placeholders.
    let more_open = !(f.message.is_empty() && f.spleis.is_empty());
    format!(
        "<h1>Ny gave</h1>{error}<form class=\"skjema ny\" method=\"post\" action=\"/app/ny\">\
         <div class=\"konv stor forhand papir-{wrap}\" aria-hidden=\"true\"><span class=\"strimmel\"></span><span class=\"stempel\"></span>\
         <p class=\"til\">Til</p><p class=\"navn\">{to_or}</p>\
         <p class=\"fra\">fra <span class=\"avsender\">{from_or}</span> · <span class=\"anledning\">{occasion}</span></p>\
         <p class=\"sum\">{amount_or}</p></div>\
         <label>Til<input name=\"recipient_label\" required maxlength=\"60\" placeholder=\"Mormor\" value=\"{to}\"></label>\
         <label>Fra<input name=\"from_label\" required maxlength=\"60\" placeholder=\"Ola og Kari\" value=\"{from}\"></label>\
         <label>Beløp (kr)<input name=\"amount_nok\" type=\"number\" inputmode=\"numeric\" min=\"1\" max=\"100000\" required placeholder=\"500\" value=\"{amount}\"></label>\
         <fieldset><legend>Anledning</legend><div class=\"valg\">{themes}</div></fieldset>\
         <fieldset><legend>Gavepapir</legend><div class=\"valg prover\">{wrappings}</div></fieldset>\
         <details{more}><summary>Flere valg: hilsen og spleis</summary>\
         <label>Hilsen på kortet<textarea name=\"message\" maxlength=\"500\" rows=\"3\" placeholder=\"God jul!\">{message}</textarea></label>\
         <fieldset><legend>Spleis med andre</legend>\
         <label class=\"rad-valg\"><input type=\"checkbox\" name=\"spleis\" value=\"1\"{checked}> La andre bli med</label>\
         <p class=\"hint\">Du får en lenke å dele. Ingen ser hva de andre gir, bare totalen når gaven åpnes.</p>\
         <label>Minst (kr)<input name=\"min_nok\" type=\"number\" inputmode=\"numeric\" min=\"1\" value=\"{min}\"></label>\
         <label>Høyst (kr)<input name=\"max_nok\" type=\"number\" inputmode=\"numeric\" min=\"1\" value=\"{max}\"></label>\
         <label>Frist for å bli med<input name=\"deadline\" type=\"date\" value=\"{deadline}\"></label>\
         </fieldset></details><button class=\"knapp\">Lag gaven</button></form>",
        wrap = wrap.key,
        occasion = occasion.name,
        to = esc(&f.recipient_label),
        to_or = esc(or(&f.recipient_label, "Mormor")),
        from = esc(&f.from_label),
        from_or = esc(or(&f.from_label, "Ola og Kari")),
        amount = esc(&f.amount_nok),
        amount_or = number(&f.amount_nok).map_or("500\u{a0}kr".to_string(), kroner),
        message = esc(&f.message),
        themes = choices("theme", &occasions(), &f.theme, ""),
        wrappings = choices("wrapping", &papers(), &f.wrapping, "papir-"),
        more = if more_open { " open" } else { "" },
        checked = if f.spleis.is_empty() { "" } else { " checked" },
        min = esc(&f.min_nok),
        max = esc(&f.max_nok),
        deadline = esc(&f.deadline),
    )
}

fn or<'a>(s: &'a str, placeholder: &'a str) -> &'a str {
    if s.trim().is_empty() { placeholder } else { s }
}

pub(crate) fn occasions() -> Vec<(&'static str, &'static str)> {
    design::OCCASIONS.iter().map(|o| (o.key, o.name)).collect()
}

pub(crate) fn papers() -> Vec<(&'static str, &'static str)> {
    design::PAPERS.iter().map(|p| (p.key, p.name)).collect()
}

/// Radio pills; `swatch` is the class prefix of a colour sample ("papir-", "farge-"), or empty.
fn choices(name: &str, options: &[(&str, &str)], chosen: &str, swatch: &str) -> String {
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
                s = if swatch.is_empty() {
                    String::new()
                } else {
                    format!("<span class=\"prove {swatch}{key}\"></span>")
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
    // The envelope: the gift's paper as its strip, the name and the amount. When the gift
    // waits for this giver the whole page wears the paper (body class below) and the
    // WASM client plays the opening once.
    let mut main = format!(
        "<section class=\"konv stor papir-{wrap}\"><span class=\"strimmel\"></span><span class=\"stempel\"></span>\
         <p class=\"til\">Til</p><h1>{to}</h1><p class=\"fra\">fra {from}{occasion}</p>\
         <p class=\"sum\">{amount}</p>{share}</section>{timeline}",
        wrap = esc(&g.wrapping),
        from = esc(&g.from_label),
        occasion = design::occasion(&g.theme).map_or(String::new(), |o| format!(" · {}", o.name)),
        amount = kroner(g.my_amount_nok),
        timeline = timeline(&g),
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
        // Vipps has no public link that pre-fills a person's number or an amount
        // (docs/ARCHITECTURE.md). The WASM client copies the amount in the tap and
        // rewrites the hint; without it the giver types the amount.
        main += &format!(
            "<a id=\"vipps\" class=\"knapp\" href=\"vipps://\" data-belop=\"{digits}\">Send {amount} i Vipps</a>\
             <p id=\"vipps-hint\" class=\"hint midt\">Skriv beløpet inn selv i Vipps.</p>\
             <form method=\"post\" action=\"/app/gave/{id}/sendt\">\
             <button class=\"knapp sekundar\">Pengene er sendt</button></form>\
             <div class=\"konfetti\" aria-hidden=\"true\">{confetti}</div>",
            amount = kroner(g.my_amount_nok),
            digits = g.my_amount_nok,
            confetti = "<span></span>".repeat(crate::page::CONFETTI),
        );
    }
    if let Some(m) = g.message.as_deref() {
        main += &format!("<blockquote class=\"hilsen\">{}</blockquote>", esc(m));
    }
    if g.status == "created" {
        if let Some(url) = &g.url {
            main += &format!(
                "<p class=\"midt\"><a href=\"/app/gave/{id}/kort#endre\">Endre navn, hilsen eller utseende</a></p>\
                 <a class=\"knapp\" href=\"/app/gave/{id}/kort\">Lag et gavekort å skrive ut</a>\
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
    let fest = if waiting(&g) {
        format!(" fest papir-{}", esc(&g.wrapping))
    } else {
        String::new()
    };
    Ok(shell(&format!("Til {to}"), back, back_text, &main, &fest))
}

/// Where the gift is, as the filled and unfilled dots of its life.
fn timeline(g: &GiftView) -> String {
    let step = |done: bool, text: String| {
        let class = if done { " class=\"na\"" } else { "" };
        format!("<li{class}>{text}</li>")
    };
    let mut s = step(true, format!("Laget {}", date(g.created_at)));
    if g.status == "cancelled" {
        s += &step(true, "Avbrutt".into());
        return format!("<ol class=\"tidslinje\">{s}</ol>");
    }
    s += &match g.opened_at {
        Some(t) => step(true, format!("Åpnet {}", date(t))),
        None => step(false, "Åpnet".into()),
    };
    s += &match g.my_sent_at.or(g.sent_at) {
        Some(t) => step(true, format!("Pengene sendt {}", date(t))),
        None => step(false, "Pengene sendt".into()),
    };
    format!("<ol class=\"tidslinje\">{s}</ol>")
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
    // Three choices up front: the phone's, light, dark. The other daisyUI themes fold away.
    let main_looks = choices(
        "utseende",
        &[
            ("auto", "Som telefonen"),
            (design::LIGHT, "Lys"),
            (design::DARK, "Mørk"),
        ],
        look(),
        "farge-",
    );
    let names: Vec<String> = design::THEMES
        .iter()
        .map(|t| t.key[..1].to_uppercase() + &t.key[1..])
        .collect();
    let others: Vec<(&str, &str)> = design::THEMES
        .iter()
        .zip(&names)
        .filter(|(t, _)| t.key != design::LIGHT && t.key != design::DARK)
        .map(|(t, n)| (t.key, n.as_str()))
        .collect();
    let other_chosen = others.iter().any(|o| o.0 == look());
    let other_looks = choices_unchecked("utseende", &others, look(), "farge-");
    let account = if dev.signed_in {
        "<li><form method=\"post\" action=\"/app/logg-ut\"><span>Logget inn</span>\
         <button class=\"lenke\">Logg ut</button></form></li>"
    } else {
        "<li><a href=\"/app/logg-inn\"><span>Logg inn<small>Se gavene dine på alle enhetene dine</small></span></a></li>"
    };
    Ok(page(
        "Innstillinger",
        &format!(
            "<h1>Innstillinger</h1>{notice}\
             <h2 class=\"del-hode\">Gaver</h2>\
             <ul class=\"rader\"><li><a href=\"/app?vis=arkiv\">Arkivet</a></li>\
             <li><a href=\"/app?vis=avbrutt\">Avbrutte gaver</a></li>\
             <li><a href=\"/app?vis=mottatt\">Gaver du har fått</a></li></ul>\
             <h2 class=\"del-hode\">Konto</h2><ul class=\"rader\">{account}</ul>\
             <form class=\"skjema\" method=\"post\" action=\"/app/innstillinger\">\
             <h2 class=\"del-hode\">Utseende</h2>\
             <div class=\"valg\">{main_looks}</div>\
             <details{open}><summary>Flere farger</summary><div class=\"valg\">{other_looks}</div></details>\
             <h2 class=\"del-hode\">Arkivering</h2>\
             <label for=\"dager\">Flytt gaver til arkivet av seg selv, så mange dager etter at pengene er sendt</label>\
             <input id=\"dager\" name=\"dager\" type=\"number\" inputmode=\"numeric\" min=\"1\" max=\"3650\" value=\"{days}\">\
             <p class=\"hint\">La feltet stå tomt for å arkivere selv. Arkiverte gaver beholdes til du sletter dem.</p>\
             <button class=\"knapp\">Lagre</button></form>\
             <details class=\"stille\"><summary>Slett kontoen</summary>\
             <p>Alle gavene dine slettes, også andelene andre har gitt i spleiser du har startet, \
             og det du har gitt i andres spleiser. Alle enheter som er logget inn på kontoen, logges ut. \
             Det kan ikke angres.</p>\
             <form method=\"post\" action=\"/app/slett-konto\">\
             <button class=\"knapp fare\">Slett kontoen og alle gavene</button></form></details>\
             <p class=\"konto midt\">{INFO_LINKS}</p>",
            open = if other_chosen { " open" } else { "" },
        ),
    ))
}

/// Like [`choices`], but nothing is checked unless `chosen` is in the list: the second
/// group of one radio name.
fn choices_unchecked(name: &str, options: &[(&str, &str)], chosen: &str, swatch: &str) -> String {
    if options.iter().any(|o| o.0 == chosen) {
        choices(name, options, chosen, swatch)
    } else {
        choices(name, options, chosen, swatch).replace(" checked", "")
    }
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
    Ok((
        [(header::SET_COOKIE, look_cookie(&f.utseende))],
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
    recipient_label: String,
    #[serde(default)]
    from_label: String,
    #[serde(default)]
    message: String,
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

fn print_card<'a>(g: &'a GiftView, url: &'a str, size: &'a str) -> design::Card<'a> {
    design::Card {
        to: &g.recipient_label,
        from: &g.from_label,
        message: g.message.as_deref(),
        url,
        occasion: design::occasion(&g.theme).unwrap_or(&design::OCCASIONS[0]),
        paper: design::paper(&g.wrapping).unwrap_or(&design::PAPERS[0]),
        size,
    }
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
    // Sizes are links: the preview reloads at once. Design changes are rarer and fold away.
    let size_links: String = sizes
        .iter()
        .map(|(key, label)| {
            let current = if *key == size.0 {
                " aria-current=\"page\""
            } else {
                ""
            };
            format!("<a href=\"/app/gave/{gid}/kort?storrelse={key}\"{current}>{label}</a>")
        })
        .collect();
    let design_form = if g.status == "created" {
        format!(
            "<details><summary>Endre tekst, anledning og gavepapir</summary>\
             <form id=\"endre\" class=\"skjema\" method=\"post\" action=\"/app/gave/{gid}/kort\">\
             <input type=\"hidden\" name=\"storrelse\" value=\"{z}\">\
             <label>Til<input name=\"recipient_label\" required maxlength=\"60\" value=\"{to}\"></label>\
             <label>Fra<input name=\"from_label\" required maxlength=\"60\" value=\"{from}\"></label>\
             <label>Hilsen på kortet<textarea name=\"message\" maxlength=\"500\" rows=\"3\">{message}</textarea></label>\
             <fieldset><legend>Anledning</legend><div class=\"valg\">{themes}</div></fieldset>\
             <fieldset><legend>Gavepapir</legend><div class=\"valg prover\">{papers}</div></fieldset>\
             <p class=\"hint\">Gjelder også når {to} åpner gaven. Har du alt skrevet ut kortet, virker QR-koden på det fortsatt.</p>\
             <button class=\"knapp sekundar\">Lagre endringene</button></form></details>",
            from = esc(&g.from_label),
            message = esc(g.message.as_deref().unwrap_or("")),
            themes = choices("theme", &occasions(), &g.theme, ""),
            papers = choices("wrapping", &papers(), &g.wrapping, "papir-"),
            z = size.0,
        )
    } else {
        "<p class=\"hint\">Gaven er åpnet, så kortet ligger fast.</p>".to_string()
    };
    let mail = if dev.signed_in {
        format!(
            "<details><summary>Send PDF-en på e-post</summary>\
             <form class=\"skjema\" method=\"post\" action=\"/app/gave/{gid}/kort/send\">\
             <input type=\"hidden\" name=\"storrelse\" value=\"{z}\">\
             <label>E-postadressen du logget inn med<input type=\"email\" name=\"email\" required \
             autocomplete=\"email\"></label>\
             <button class=\"knapp sekundar\">Send PDF-en til meg</button></form></details>",
            z = size.0,
        )
    } else {
        "<p class=\"hint\"><a href=\"/app/logg-inn\">Logg inn</a> for å få kortet på e-post.</p>"
            .to_string()
    };
    let main = format!(
        "<h1>Gavekort til {to}</h1>{notice}\
         <div class=\"kort-forhand\">{svg}</div>\
         <nav class=\"piller\" aria-label=\"Størrelse\">{size_links}</nav>\
         <a class=\"knapp\" id=\"pdf\" href=\"/app/gave/{gid}/kort.pdf?storrelse={z}\">Last ned PDF ({z_up})</a>\
         <p class=\"hint midt\">Åpne PDF-en for å skrive den ut eller dele den. Skriv ut i faktisk størrelse, ikke «tilpass siden».</p>\
         {mail}{design_form}",
        svg = design::card_svg(&print_card(&g, &url, size.0)),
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

async fn card_edit(
    State(s): State<AppState>,
    dev: Device,
    Path(id): Path<String>,
    Form(f): Form<CardForm>,
) -> ApiResult<Response> {
    let size = design::size(&f.storrelse).0;
    let edit = api::CardEdit {
        recipient_label: &f.recipient_label,
        from_label: &f.from_label,
        message: greeting(&f.message),
        theme: &f.theme,
        wrapping: &f.wrapping,
    };
    match api::edit_card(&s, &dev, &id, edit).await {
        Ok(()) => {
            Ok(Redirect::to(&format!("/app/gave/{id}/kort?storrelse={size}")).into_response())
        }
        Err(e) => match error_box(e) {
            Ok(b) => card_page(&s, &dev, &id, size, &b).await,
            Err(r) => Ok(r),
        },
    }
}

async fn card_pdf(
    State(s): State<AppState>,
    dev: Device,
    Path(id): Path<String>,
    Query(q): Query<CardQuery>,
) -> ApiResult<Response> {
    let (g, url) = card_gift(&s, &dev, &id).await?;
    let pdf =
        design::card_pdf(&print_card(&g, &url, design::size(&q.storrelse).0)).map_err(|e| {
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
        let pdf = design::card_pdf(&print_card(&g, &url, size))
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

/// A sealed envelope: the code is on its way.
const LOGIN_ENVELOPE: &str = "<div class=\"bunke en\" aria-hidden=\"true\"><span class=\"konv papir-gull\">\
    <span class=\"strimmel\"></span><span class=\"stempel\"></span></span></div>";

async fn login_form() -> Response {
    page("Logg inn", &email_form("", ""))
}

fn email_form(email: &str, error: &str) -> String {
    format!(
        "{LOGIN_ENVELOPE}<h1 class=\"hode\">Logg inn</h1>\
         <p>Skriv e-postadressen din, så sender vi deg en kode. Da ser du gavene dine på alle \
         enhetene dine, og gaver du har laget her blir med.</p>{error}\
         <form class=\"skjema\" method=\"post\" action=\"/app/logg-inn\">\
         <label>E-post<input name=\"email\" type=\"email\" autocomplete=\"email\" required \
         maxlength=\"254\" placeholder=\"navn@example.no\" value=\"{}\"></label><button class=\"knapp\">Send kode</button></form>\
         <p class=\"hint\">Vi lagrer ikke adressen, bare et fingeravtrykk av den som kjenner deg igjen.</p>",
        esc(email)
    )
}

#[derive(Deserialize, Default)]
struct CodeQuery {
    #[serde(default)]
    kode: String,
}

/// The link in the code mail: the field comes filled in, one tap left.
async fn login_code_form(Query(q): Query<CodeQuery>) -> Response {
    page("Skriv inn koden", &code_form(&q.kode, ""))
}

fn code_form(code: &str, error: &str) -> String {
    format!(
        "{LOGIN_ENVELOPE}<h1 class=\"hode\">Skriv inn koden</h1>\
         <p>Vi har sendt deg en kode på åtte tegn, som ABCD-1234. Den gjelder i 15 minutter.</p>{error}\
         <form class=\"skjema\" method=\"post\" action=\"/app/logg-inn/kode\">\
         <label>Kode<input class=\"kode\" name=\"code\" autocomplete=\"one-time-code\" autocapitalize=\"characters\" \
         autocorrect=\"off\" spellcheck=\"false\" maxlength=\"12\" placeholder=\"ABCD-1234\" required value=\"{}\"></label>\
         <button class=\"knapp\">Logg inn</button></form>\
         <p class=\"hint midt\"><a href=\"/app/logg-inn\">Fikk du ingen e-post? Prøv igjen.</a></p>",
        esc(code)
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
            let mut res = page("Skriv inn koden", &code_form("", ""));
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
            Ok(b) => page("Skriv inn koden", &code_form("", &b)),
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
pub(crate) const OSLO: i64 = 3600;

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

pub(crate) fn civil_from_days(z: i64) -> (i64, i64, i64) {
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
