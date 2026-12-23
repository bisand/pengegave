//! The recipient's page, `/g/{token}`: server-rendered HTML, one cached stylesheet,
//! no JavaScript. Tapping the gift posts a plain form; the reply plays the unwrapping
//! in CSS. Works on any phone browser the QR code opens in.

use std::{f32::consts::TAU, fmt::Write, sync::LazyLock};

use axum::{
    Router,
    extract::{Path, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{Html, IntoResponse, Redirect, Response},
    routing::{get, post},
};

use crate::{
    AppState,
    api::{self, PublicGift},
    error::ApiError,
};

pub fn router(crowd: &crate::Limit) -> Router<AppState> {
    Router::new()
        .route("/stil.css", get(css))
        .route("/lyd/apne.wav", get(chime))
        .route("/fonts/{file}", get(font))
        .route("/motiv/{file}", get(motif))
        .route("/", get(|| async { Redirect::to("/app") }))
        .route("/.well-known/apple-app-site-association", get(aasa))
        .route("/.well-known/assetlinks.json", get(assetlinks))
        .route("/app/skann", get(scan_help))
        .merge(
            Router::new()
                .route("/g/{token}", get(gift_page))
                .route("/g/{token}/open", post(open_page))
                .route_layer(crowd.clone()),
        )
}

const CSP: &str = "default-src 'none'; style-src 'self'; media-src 'self'; img-src 'self'; font-src 'self'; \
                   script-src 'self' 'wasm-unsafe-eval'; connect-src 'self'; form-action 'self'; frame-ancestors 'none'; base-uri 'none'";

/// Universal Links: with the iOS app installed, gift links and the giver app open in it.
async fn aasa(State(s): State<AppState>) -> Response {
    let Some(id) = s.apple_app_id else {
        return StatusCode::NOT_FOUND.into_response();
    };
    axum::Json(serde_json::json!({ "applinks": { "details": [{
        "appIDs": [id],
        "components": [{ "/": "/g/*" }, { "/": "/app" }, { "/": "/app/*" }],
    }] } }))
    .into_response()
}

/// Package name of the Android app (`native/tauri.android.conf.json`).
const ANDROID_PACKAGE: &str = "eu.pengegave.app";

/// Android App Links: with the app installed, gift links and the giver app open in it.
async fn assetlinks(State(s): State<AppState>) -> Response {
    let Some(certs) = s.android_cert_sha256 else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let certs: Vec<&str> = certs.split(',').map(str::trim).collect();
    axum::Json(serde_json::json!([{
        "relation": ["delegate_permission/common.handle_all_urls"],
        "target": {
            "namespace": "android_app",
            "package_name": ANDROID_PACKAGE,
            "sha256_cert_fingerprints": certs,
        },
    }]))
    .into_response()
}

/// The native app intercepts this link and opens the camera; a browser lands here.
async fn scan_help() -> Response {
    html(
        StatusCode::OK,
        &layout(
            "Skann QR-kode",
            "app",
            "<header class=\"topp\"><a class=\"tilbake\" href=\"/app\">Gavene dine</a></header>\
             <div class=\"bunke en\" aria-hidden=\"true\"><span class=\"konv papir-klassisk\">\
             <span class=\"strimmel\"></span><span class=\"stempel\"></span></span></div>\
             <h1 class=\"hode\">Skann QR-koden på kortet</h1>\
             <article class=\"tekst\"><ol class=\"steg\">\
             <li><strong>Åpne Kamera.</strong> Det vanlige kameraet på telefonen, ikke en egen app.</li>\
             <li><strong>Pek på koden.</strong> Hold telefonen rolig over QR-koden på gavekortet.</li>\
             <li><strong>Trykk på lenken.</strong> Den dukker opp på skjermen, og gaven åpnes.</li>\
             </ol></article>\
             <p class=\"hint\">Har du Pengegave-appen, skanner du rett i appen med knappen øverst til høyre.</p>",
        ),
    )
}

async fn gift_page(
    State(s): State<AppState>,
    headers: HeaderMap,
    Path(tok): Path<String>,
) -> Response {
    let seen = async {
        let g = api::find_public(&s, &tok).await?;
        let dev = api::authenticate(&s, &headers).await?;
        let ok = api::may_see(&s, &g, dev.as_ref()).await?;
        Ok::<_, ApiError>((g, ok, dev.is_some_and(|d| d.signed_in)))
    };
    match seen.await {
        Ok((g, true, signed_in)) => html(StatusCode::OK, &render(&s.base_url, &tok, &g, signed_in)),
        Ok((_, false, _)) => html(StatusCode::CONFLICT, &taken()),
        Err(ApiError::NotFound) => html(StatusCode::NOT_FOUND, &not_found()),
        Err(e) => e.into_response(),
    }
}

/// Post/redirect/get, so a reload never re-posts. Opening twice is harmless anyway.
/// The opener's device (a new one for a first-time visitor) gets the gift under Mottatt.
async fn open_page(
    State(s): State<AppState>,
    headers: HeaderMap,
    Path(tok): Path<String>,
) -> Response {
    let (dev, cookie) = match crate::app::ensure_device(&s, &headers).await {
        Ok(d) => d,
        Err(e) => return e.into_response(),
    };
    match api::open(&s, &tok, Some(&dev.account_id)).await {
        Ok(_) | Err(ApiError::Locked(_)) => crate::app::redirect(&format!("/g/{tok}"), cookie),
        Err(ApiError::NotFound) => html(StatusCode::NOT_FOUND, &not_found()),
        Err(e) => e.into_response(),
    }
}

pub(crate) fn html(status: StatusCode, body: &str) -> Response {
    html_with_csp(status, body, CSP)
}

pub(crate) fn html_with_csp(status: StatusCode, body: &str, csp: &str) -> Response {
    (
        status,
        [
            (header::CONTENT_SECURITY_POLICY, csp),
            (header::CACHE_CONTROL, "no-store"),
            (header::REFERRER_POLICY, "no-referrer"),
        ],
        Html(body.to_string()),
    )
        .into_response()
}

/// The Rust/WASM client: feedback on bad networks, and the Android app's status bar colour.
const BOOT: &str = "<script type=\"module\" src=\"/boot.js\"></script>";

fn layout(title: &str, class: &str, main: &str) -> String {
    layout_with_head(title, class, BOOT, main)
}

pub(crate) fn layout_with_head(title: &str, class: &str, head: &str, main: &str) -> String {
    format!(
        "<!doctype html><html lang=\"nb\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width,initial-scale=1,viewport-fit=cover\">\
         <meta name=\"robots\" content=\"noindex\">\
         <title>{title}</title><link rel=\"stylesheet\" href=\"/stil.css?v={v}\">{ICON_LINKS}{head}</head>\
         <body class=\"{class}\"><main>{main}</main></body></html>",
        v = *CSS_HASH,
    )
}

// Bump ?v= when the icon changes: browsers keep favicons long past max-age.
const ICON_LINKS: &str = "<link rel=\"icon\" href=\"/ikon.svg?v=4\" type=\"image/svg+xml\">\
     <link rel=\"apple-touch-icon\" href=\"/ikon-180.png?v=4\">";

/// The bow; it takes the ribbon colour through `currentColor`.
pub(crate) const BOW: &str = "<svg class=\"sloyfe\" viewBox=\"0 0 124 58\" aria-hidden=\"true\">\
     <path fill=\"currentColor\" fill-rule=\"evenodd\" d=\"M62 52C46 18 6 2 6 27c0 23 36 27 56 25zM53 44C41 26 18 16 18 28c0 12 21 16 35 16z\"/>\
     <g transform=\"translate(124 0) scale(-1 1)\"><path fill=\"currentColor\" fill-rule=\"evenodd\" d=\"M62 52C46 18 6 2 6 27c0 23 36 27 56 25zM53 44C41 26 18 16 18 28c0 12 21 16 35 16z\"/></g>\
     <rect x=\"51\" y=\"36\" width=\"22\" height=\"20\" rx=\"7\" fill=\"currentColor\"/></svg>";

const STARS: &str = "<span class=\"stjerner\" aria-hidden=\"true\"><span></span><span></span><span></span><span></span><span></span><span></span></span>";

/// Without a login a received gift lives only in this browser's cookie.
pub(crate) const KEEP_IT: &str = "<p class=\"behold\"><a href=\"/app/logg-inn\">Logg inn</a> for å ta vare på \
     gaven. Uten innlogging finnes den bare i denne nettleseren og forsvinner hvis du sletter \
     nettleserdata eller bytter telefon.</p>";

/// The App Store id of the iOS app, for Safari's Smart App Banner.
const APP_STORE_ID: &str = "6844711660";

fn render(base_url: &str, tok: &str, g: &PublicGift, signed_in: bool) -> String {
    let to = esc(&g.recipient_label);
    let class = format!("tema-{} papir-{}", esc(&g.theme), esc(&g.wrapping));
    // The same motif as on the printed card, so the card and the unwrapping match.
    let motif = format!(
        "<img class=\"motiv\" src=\"/motiv/{}.svg\" alt=\"\" width=\"80\" height=\"80\">",
        esc(&g.theme)
    );
    // The native app has no browser chrome: without these links an opened gift is a dead end.
    let back = "<header class=\"topp\"><a class=\"tilbake\" href=\"/app\">Gavene dine</a></header>";
    let boks = format!("<span class=\"eske\"><span class=\"lokk\">{BOW}</span></span>");
    let main = if g.status == "created" {
        if g.locked_until().is_some() {
            format!(
                "{motif}<p class=\"til\">En gave til</p><h1>{to}</h1>\
                 <div class=\"scene\"><span class=\"gave\">{boks}</span></div>\
                 <p class=\"hint\">Denne gaven kan ikke åpnes ennå. Kom tilbake senere!</p>"
            )
        } else {
            // The box is a button, and so is the button: nobody should have to guess
            // that a picture can be tapped.
            format!(
                "{motif}<p class=\"til\">En gave til</p><h1>{to}</h1>\
                 <form method=\"post\" action=\"/g/{tok}/open\">\
                 <div class=\"scene\">{STARS}<button class=\"gave vent\" aria-label=\"Åpne gaven\" tabindex=\"-1\">{boks}</button></div>\
                 <button class=\"ferdig stor\">Åpne gaven</button></form>",
                tok = esc(tok),
            )
        }
    } else {
        let from = if g.from.is_empty() {
            String::new()
        } else {
            format!("<p class=\"fra\">fra {}</p>", esc(&names(&g.from)))
        };
        let message = g
            .message
            .as_deref()
            .map(|m| format!("<blockquote>{}</blockquote>", esc(m)))
            .unwrap_or_default();
        // What happens next: the money is not here yet, and the recipient should know why.
        let sent = if g.status == "sent" {
            "<p class=\"sendt ja\">Pengene er sendt</p>"
        } else {
            "<p class=\"sendt\">Giveren har fått beskjed og sender pengene i Vipps.</p>"
        };
        let confetti = "<span></span>".repeat(CONFETTI);
        format!(
            "<div class=\"scene apnet\" aria-hidden=\"true\"><span class=\"straler\"></span><span class=\"lys\"></span>\
             <span class=\"gave\">{boks}</span><span class=\"konfetti\">{confetti}</span></div>\
             <section class=\"kort\"><span class=\"strimmel\"></span><span class=\"stempel\">{motif}</span>\
             <p class=\"til\">Til</p><h1>{to}</h1>\
             <p class=\"belop\">{amount}</p>{from}{message}{sent}</section>\
             <a class=\"ferdig\" href=\"/app?vis=mottatt\">Ferdig</a>{keep}\
             <audio src=\"/lyd/apne.wav\" autoplay></audio>",
            amount = kroner(g.amount_nok),
            keep = if signed_in { "" } else { KEEP_IT },
        )
    };
    // Safari on iOS offers the app above the page; "Open" lands on this same gift.
    let banner = format!(
        "<meta name=\"apple-itunes-app\" content=\"app-id={APP_STORE_ID}, app-argument={}/g/{}\">",
        esc(base_url),
        esc(tok)
    );
    layout_with_head(
        &format!("En gave til {to}"),
        &class,
        &format!("{banner}{BOOT}"),
        &format!("{back}{main}"),
    )
}

/// What a person sees when a page fails, instead of the API's JSON or an empty response
/// (`lib.rs` swaps it in for every page that is not under `/api/`).
pub(crate) fn error_page(status: StatusCode) -> String {
    let (title, text, href, button) = match status {
        StatusCode::NOT_FOUND => (
            "Fant ikke siden",
            "Lenken er feil, eller gaven er slettet.",
            "/app",
            "Til Pengegave",
        ),
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => (
            "Denne siden er ikke din",
            "Den hører til en annen telefon eller konto. Logg inn med e-posten du brukte da du laget gaven.",
            "/app/logg-inn",
            "Logg inn",
        ),
        StatusCode::TOO_MANY_REQUESTS => (
            "Vent litt",
            "Det kom mange forespørsler herfra på kort tid. Prøv igjen om et øyeblikk.",
            "",
            "Prøv igjen",
        ),
        s if s.is_server_error() => (
            "Noe gikk galt hos oss",
            "Gavene dine ligger trygt. Prøv igjen om litt.",
            "",
            "Prøv igjen",
        ),
        _ => (
            "Det gikk ikke",
            "Gå tilbake og prøv en gang til.",
            "/app",
            "Til Pengegave",
        ),
    };
    layout(
        title,
        "app",
        &format!(
            "<header class=\"topp\"><a class=\"tilbake\" href=\"/app\">Gavene dine</a></header>\
             <div class=\"bunke en\" aria-hidden=\"true\"><span class=\"konv papir-kraft\">\
             <span class=\"strimmel\"></span><span class=\"stempel\"></span></span></div>\
             <h1 class=\"hode\">{title}</h1><p>{text}</p>\
             <a class=\"knapp\" href=\"{href}\">{button}</a>"
        ),
    )
}

/// Someone else opened this gift: it is theirs now, and its contents stay with them.
fn taken() -> String {
    layout(
        "Gaven er allerede åpnet",
        "tema-annet papir-klassisk",
        "<header class=\"topp\"><a class=\"tilbake\" href=\"/app\">Gavene dine</a></header>\
<div class=\"bunke en\" aria-hidden=\"true\"><span class=\"konv\"><span class=\"strimmel\"></span><span class=\"stempel\"></span></span></div>\
         <h1>Gaven er allerede åpnet</h1><p class=\"hint\">Bare den som åpnet gaven, kan se den. \
         Åpnet du den selv i en annen nettleser eller på en annen telefon? Logg inn med samme \
         e-post begge steder, så finner du den under Mottatt.</p>",
    )
}

fn not_found() -> String {
    layout(
        "Fant ikke gaven",
        "tema-annet papir-klassisk",
        "<div class=\"bunke en\" aria-hidden=\"true\"><span class=\"konv\"><span class=\"strimmel\"></span><span class=\"stempel\"></span></span></div>\
         <h1>Fant ikke gaven</h1><p class=\"hint\">Lenken er feil, eller gaven er trukket tilbake.</p>\
         <a class=\"ferdig stor\" href=\"/app\">Til Pengegave</a>",
    )
}

pub(crate) fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// "Mormor", "Mormor og Ola", "Mormor, Ola og Kari".
pub(crate) fn names(n: &[String]) -> String {
    match n {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} og {last}", rest.join(", ")),
    }
}

/// 12500 -> "12 500 kr" (narrow no-break space, Norwegian style).
pub(crate) fn kroner(n: i64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push('\u{202f}');
        }
        out.push(c);
    }
    out + "\u{a0}kr"
}

// ---------- assets ----------

/// Fraunces 72pt Soft (OFL, static/fonts/OFL.txt): the card's typeface, on the page too.
pub(crate) async fn font(Path(file): Path<String>, req: HeaderMap) -> Response {
    const FONTS: [(&str, &[u8]); 3] = [
        ("Fraunces72ptSoft-Regular.otf", crate::design::FONT_REGULAR),
        ("Fraunces72ptSoft-Italic.otf", crate::design::FONT_ITALIC),
        (
            "Fraunces72ptSoft-SemiBold.otf",
            crate::design::FONT_SEMIBOLD,
        ),
    ];
    static GZ: LazyLock<[Vec<u8>; 3]> = LazyLock::new(|| FONTS.map(|(_, raw)| gzip(raw)));
    let Some(i) = FONTS.iter().position(|(name, _)| *name == file) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let res = (
        [
            (header::CONTENT_TYPE, "font/otf"),
            (header::CACHE_CONTROL, "public, max-age=31536000, immutable"),
        ],
        FONTS[i].1,
    );
    or_gzip(&req, res.into_response(), &GZ[i])
}

async fn motif(Path(file): Path<String>) -> Response {
    let Some(o) = file.strip_suffix(".svg").and_then(crate::design::occasion) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    (
        [
            (header::CONTENT_TYPE, "image/svg+xml"),
            (header::CACHE_CONTROL, "public, max-age=86400"),
        ],
        crate::design::motif_svg(o),
    )
        .into_response()
}

pub(crate) const CONFETTI: usize = 64;

static CSS: LazyLock<String> = LazyLock::new(|| {
    let colors = [
        "var(--aksent)",
        "#ffffff",
        "#f2c14e",
        "#ff6b6b",
        "#4cc9a4",
        "#5aa9e6",
    ];
    let mut css =
        BASE_CSS.to_string() + &crate::design::theme_css() + &crate::design::occasion_css();
    for i in 0..CONFETTI {
        // A fountain: each piece is thrown up to its own peak, then falls past the screen's
        // bottom. Fixed hashes instead of randomness, so every page looks the same.
        let h = |m: usize, n: usize| ((i * m) % n) as f32 / n as f32;
        let _ = write!(
            css,
            ".konfetti span:nth-child({n}){{--x:{x:.0}px;--y:{y:.0}px;--r:{r}deg;background:{c};\
             animation-delay:{d:.2}s;animation-duration:{t:.2}s;{shape}}}",
            n = i + 1,
            x = (h(7919, 29) - 0.5) * 380.0,
            y = -120.0 - 230.0 * h(104_729, 17),
            r = 360 + (i * 97) % 720,
            c = colors[i % colors.len()],
            // two waves: the burst, then a second throw half a second later
            d = 0.75 + 0.15 * h(31, 7) + if i.is_multiple_of(3) { 0.55 } else { 0.0 },
            t = 2.6 + 1.4 * h(53, 11),
            shape = match i % 4 {
                0 => "border-radius:50%;height:10px",
                1 => "width:6px;height:18px",
                _ => "",
            },
        );
    }
    css
});

/// Changes whenever the stylesheet does, so a day-long cache never serves a stale one.
static CSS_HASH: LazyLock<u64> = LazyLock::new(|| {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    CSS.hash(&mut h);
    h.finish()
});

async fn css(req: HeaderMap) -> Response {
    static GZ: LazyLock<Vec<u8>> = LazyLock::new(|| gzip(CSS.as_bytes()));
    let res = (
        [
            (header::CONTENT_TYPE, "text/css; charset=utf-8"),
            (header::CACHE_CONTROL, "public, max-age=86400"),
        ],
        CSS.as_str(),
    );
    or_gzip(&req, res.into_response(), &GZ)
}

pub(crate) fn gzip(raw: &[u8]) -> Vec<u8> {
    let mut out = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    std::io::Write::write_all(&mut out, raw)
        .and_then(|()| out.finish())
        .expect("writing to memory")
}

/// `res`, with `gz` as its body when the client takes gzip. Each file is packed once per
/// process, so a request costs no CPU. Only for files that are the same for everyone:
/// the size of a compressed page could leak what it says.
pub(crate) fn or_gzip(req: &HeaderMap, mut res: Response, gz: &'static [u8]) -> Response {
    let takes_gzip = req
        .get_all(header::ACCEPT_ENCODING)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .any(|e| e.trim() == "gzip");
    let h = res.headers_mut();
    h.insert(header::VARY, HeaderValue::from_static("accept-encoding"));
    if takes_gzip {
        h.insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
        *res.body_mut() = gz.into();
    }
    res
}

/// A rising four-note chime, synthesized once: no audio file to license or ship.
static CHIME: LazyLock<Vec<u8>> = LazyLock::new(|| {
    const RATE: u32 = 22_050;
    let notes = [
        (0.0, 1046.5),
        (0.11, 1318.5),
        (0.22, 1568.0),
        (0.33, 2093.0),
    ];
    let len = (RATE as f32 * 1.8) as usize;
    let mut pcm = vec![0f32; len];
    for (start, freq) in notes {
        let first = (start * RATE as f32) as usize;
        for (i, out) in pcm.iter_mut().enumerate().skip(first) {
            let t = (i - first) as f32 / RATE as f32;
            *out += (TAU * freq * t).sin() * (-t * 3.0).exp() * 0.2
                + (TAU * 2.0 * freq * t).sin() * (-t * 7.0).exp() * 0.06;
        }
    }
    let data = (len * 2) as u32;
    let mut wav = Vec::with_capacity(44 + len * 2);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&RATE.to_le_bytes());
    wav.extend_from_slice(&(RATE * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data.to_le_bytes());
    for s in pcm {
        wav.extend_from_slice(&((s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16).to_le_bytes());
    }
    wav
});

async fn chime() -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "audio/wav"),
            (header::CACHE_CONTROL, "public, max-age=604800"),
        ],
        CHIME.as_slice(),
    )
}

const BASE_CSS: &str = r#"
@font-face{font-family:"Fraunces 72pt Soft";src:url(/fonts/Fraunces72ptSoft-Regular.otf) format("opentype");font-display:swap}
@font-face{font-family:"Fraunces 72pt Soft";font-style:italic;src:url(/fonts/Fraunces72ptSoft-Italic.otf) format("opentype");font-display:swap}
@font-face{font-family:"Fraunces 72pt Soft";font-weight:600;src:url(/fonts/Fraunces72ptSoft-SemiBold.otf) format("opentype");font-display:swap}
*{box-sizing:border-box}
html,body{margin:0;min-height:100%}
/* rem, not px: the reader's own text size setting is honoured */
/* the plain colour under the gradient is what Safari paints behind its own bars */
body{min-height:100vh;font:1.0625rem/1.5 system-ui,-apple-system,"Segoe UI",Roboto,sans-serif;color:var(--fg);
 background:radial-gradient(circle at 50% 30%,color-mix(in srgb,var(--bg) 82%,#fff) 0,var(--bg) 70%) var(--bg);overflow-x:hidden}
main{max-width:420px;margin:0 auto;padding:32px 20px 48px;text-align:center}
h1{font:600 2rem/1.15 "Fraunces 72pt Soft",Georgia,serif;margin:.2em 0 .4em}
.motiv{display:block;margin:0 auto;width:80px;height:80px}
.kort .motiv{width:56px;height:56px;margin-bottom:4px}
.fra,blockquote{font-family:"Fraunces 72pt Soft",Georgia,serif}
/* one focus ring everywhere, in the text colour: at least 3:1 on every page colour */
a:focus-visible,button:focus-visible,input:focus-visible,textarea:focus-visible,summary:focus-visible{outline:3px solid var(--fg);outline-offset:3px}

.papir-klassisk{--papir:#c8102e;--band:#f2c14e}
.papir-gull{--papir:linear-gradient(135deg,#f7d774,#c9962b 55%,#f3d27a);--band:#a4161a}
.papir-stripete{--papir:repeating-linear-gradient(45deg,#1d4e89 0 14px,#f5f5f5 14px 28px);--band:#e63946}
.papir-prikkete{--papir:radial-gradient(circle,#fff 3px,transparent 4px) 0 0/22px 22px,#e85d9e;--band:#ffe066}
.papir-kraft{--papir:#b08454;--band:#efe6d2}
.papir-gronn{--papir:#1b5e3b;--band:#f2c14e}
.papir-solv{--papir:linear-gradient(135deg,#eceff3,#9aa3ae 55%,#e3e7ec);--band:#1d3557}
.papir-sno{--papir:radial-gradient(circle at 25% 25%,#fff 2.5px,transparent 3.2px) 0 0/22px 22px,radial-gradient(circle at 75% 75%,#fff 1.4px,transparent 2px) 0 0/22px 22px,#1f3f6b;--band:#e63946}
.papir-skotsk{--papir:linear-gradient(90deg,transparent 9px,#0f3d2ecc 9px 13.5px,#f2c14e 13.5px 14.5px,#0f3d2ecc 14.5px 19px,transparent 19px) 0 0/28px 28px,linear-gradient(transparent 9px,#0f3d2ecc 9px 13.5px,#f2c14e 13.5px 14.5px,#0f3d2ecc 14.5px 19px,transparent 19px) 0 0/28px 28px,#b3202c;--band:#f2c14e}
.papir-rutete{--papir:linear-gradient(90deg,#2f8f8380 50%,transparent 50%) 0 0/16px 16px,linear-gradient(#2f8f8380 50%,transparent 50%) 0 0/16px 16px,#fff;--band:#e85d9e}
.papir-regnbue{--papir:repeating-linear-gradient(135deg,#e63946 0px 8px,#f4a261 8px 16px,#ffd166 16px 24px,#52b788 24px 32px,#3a86c8 32px 40px,#8e5bb5 40px 48px);--band:#fff}

/* the present: paper, one ribbon, a bow, soft shading and a shadow on the floor */
.scene{position:relative;height:300px;display:flex;align-items:flex-end;justify-content:center}
.gave{all:unset;display:block;position:relative;cursor:pointer;padding:0 14px 20px;border-radius:12px}
.gave:focus-visible{outline:3px solid var(--fg);outline-offset:6px}
.gave::before{content:"";position:absolute;left:4%;right:4%;bottom:4px;height:30px;border-radius:50%;
 background:radial-gradient(closest-side,rgba(0,0,0,.45),transparent)}
.eske{position:relative;display:block;width:180px;height:140px;border-radius:6px;background:var(--papir)}
.eske::before,.lokk::before{content:"";position:absolute;left:50%;top:0;bottom:0;width:26px;margin-left:-13px;background:var(--band)}
.eske::after,.lokk::after{content:"";position:absolute;inset:0;border-radius:inherit;
 background:linear-gradient(90deg,rgba(255,255,255,.16),transparent 28%,transparent 62%,rgba(0,0,0,.24))}
.lokk{position:absolute;left:-12px;right:-12px;top:-42px;height:42px;border-radius:6px;background:var(--papir);
 box-shadow:0 6px 6px -2px rgba(0,0,0,.3);transform-origin:20% 100%}
.sloyfe{position:absolute;left:50%;bottom:100%;width:124px;height:58px;margin:0 0 -12px -62px;color:var(--band);
 filter:drop-shadow(0 2px 1px rgba(0,0,0,.3))}

/* waiting: the box hops now and then, stars twinkle around it */
.vent .eske{animation:vent 3.2s ease-in-out infinite;transform-origin:50% 100%}
@keyframes vent{0%,80%,100%{transform:none}84%{transform:scale(1.05,.94)}88%{transform:translateY(-14px) rotate(-3deg) scale(.97,1.04)}
 92%{transform:rotate(3deg)}96%{transform:scale(1.03,.97)}}
.stjerner span{position:absolute;width:18px;height:18px;background:var(--aksent);opacity:0;
 clip-path:polygon(50% 0,61% 39%,100% 50%,61% 61%,50% 100%,39% 61%,0 50%,39% 39%);animation:blink 3s ease-in-out infinite}
.stjerner span:nth-child(even){background:var(--fg);width:12px;height:12px}
.stjerner span:nth-child(1){left:8%;top:34%}
.stjerner span:nth-child(2){right:10%;top:22%;animation-delay:.5s}
.stjerner span:nth-child(3){right:4%;top:62%;animation-delay:1.1s}
.stjerner span:nth-child(4){left:14%;top:74%;animation-delay:1.6s}
.stjerner span:nth-child(5){left:24%;top:8%;animation-delay:2.1s}
.stjerner span:nth-child(6){right:24%;top:2%;animation-delay:2.6s}
@keyframes blink{0%,100%{transform:scale(.2) rotate(0);opacity:0}50%{transform:scale(1) rotate(45deg);opacity:.9}}

/* opening, one sequence: shake harder and harder, the lid blasts off, light and rays pour out,
   confetti fountains up and rains over the whole screen, the card rises out of the box */
.apnet .eske{animation:rist .7s ease-in both,sprett .5s cubic-bezier(.3,1.6,.5,1) .7s both,synk .8s ease-in 1.7s forwards;transform-origin:50% 100%}
@keyframes rist{0%{transform:none}15%{transform:rotate(-2deg)}30%{transform:rotate(3deg)}45%{transform:rotate(-5deg) scale(1.03)}
 60%{transform:rotate(6deg) scale(1.05)}75%{transform:rotate(-7deg) scale(1.07)}90%{transform:rotate(5deg) scale(1.08)}100%{transform:scale(1.12,.86)}}
@keyframes sprett{from{transform:scale(1.12,.86)}to{transform:none}}
@keyframes synk{to{transform:translateY(30px) scale(.8);opacity:.35}}
.apnet .lokk{animation:lokk 1.2s cubic-bezier(.2,.8,.3,1) .68s forwards}
@keyframes lokk{60%{opacity:1}to{transform:translate(110px,-440px) rotate(260deg);opacity:0}}
.lys{position:absolute;left:50%;bottom:120px;width:120px;height:120px;margin-left:-60px;border-radius:50%;
 background:radial-gradient(circle,#fff 0,var(--aksent) 35%,transparent 70%);opacity:0;animation:lys 1.5s ease-out .7s}
@keyframes lys{0%{transform:scale(.2);opacity:1}100%{transform:scale(5);opacity:0}}
.straler{position:absolute;left:50%;bottom:-100px;width:560px;height:560px;margin-left:-280px;border-radius:50%;opacity:0;
 background:repeating-conic-gradient(color-mix(in srgb,var(--aksent) 60%,transparent) 0 7deg,transparent 7deg 22.5deg);
 -webkit-mask:radial-gradient(closest-side,#000 15%,transparent);mask:radial-gradient(closest-side,#000 15%,transparent);
 animation:straler 3.8s ease-out .7s both}
@keyframes straler{0%{transform:scale(.2) rotate(0);opacity:0}12%{opacity:1}55%{opacity:.7}100%{transform:scale(1.15) rotate(80deg);opacity:0}}
/* fixed and clipped, so falling pieces cross the whole screen without making the page scroll */
.konfetti{position:fixed;inset:0;z-index:5;overflow:hidden;pointer-events:none}
.konfetti span{position:absolute;left:50%;top:250px;width:9px;height:15px;border-radius:2px;opacity:0;animation:konfetti 3s both}
@keyframes konfetti{0%{transform:translate(0,0) scale(.3);opacity:1;animation-timing-function:cubic-bezier(.1,.7,.3,1)}
 30%{transform:translate(calc(var(--x)*.75),var(--y)) rotate(calc(var(--r)*.4)) rotateX(calc(var(--r)*.8));opacity:1;animation-timing-function:cubic-bezier(.45,0,.85,.6)}
 90%{opacity:1}
 100%{transform:translate(var(--x),95vh) rotate(var(--r)) rotateX(calc(var(--r)*3));opacity:0}}

/* the card out of the box is the app's envelope: cream, the gift's paper as its strip,
   the occasion's motif as the stamp (docs/DESIGN.md) */
body:not(.app) main>.til{margin:0;font-size:1.05rem;color:inherit;opacity:.85}
.kort{position:relative;margin:-70px auto 0;padding:30px 20px 22px;border-radius:8px;background:#fffdf8;color:#1a1230;overflow:hidden;text-align:left;
 box-shadow:0 20px 50px rgba(0,0,0,.3);animation:opp 1s cubic-bezier(.2,1.5,.4,1) 1.3s both}
@keyframes opp{from{transform:translateY(90px) scale(.5);opacity:0}to{transform:none;opacity:1}}
.kort::after{content:"";position:absolute;inset:0;pointer-events:none;
 background:linear-gradient(110deg,transparent 42%,rgba(242,193,78,.4) 50%,transparent 58%) 120% 0/250% 100% no-repeat;animation:glans 1.2s ease-out 2.3s both}
@keyframes glans{to{background-position:-20% 0}}
.kort .strimmel{height:12px;border-radius:0}
.kort .stempel{top:24px;right:16px;width:58px;height:66px;display:grid;place-items:center;background:var(--bg);border-color:rgba(26,18,48,.35)}
.kort .motiv{width:44px;height:44px;margin:0}
.kort .til{color:#5d5870;opacity:1}
.kort h1{font-size:1.7rem;margin:0;padding-right:70px;color:#1a1230}
.belop{font:600 3.2rem/1.1 "Fraunces 72pt Soft",Georgia,serif;font-variant-numeric:lining-nums;margin:.25em 0 .1em;animation:pop .5s ease-out 2.1s both}
@keyframes pop{0%{transform:scale(.6);opacity:0}70%{transform:scale(1.12)}100%{transform:none;opacity:1}}
.kort .belop{transform-origin:0 50%}
.fra{font-size:1.1rem;font-style:italic;margin:0 0 .8em;color:#5d5870}
blockquote{margin:0;padding:12px 16px;border-radius:10px;background:#f3f0ea;font-style:italic;white-space:pre-line}
.sendt{position:relative;margin:16px 0 0;padding:14px 0 0 24px;border-top:1px solid rgba(26,18,48,.14);font-size:.95rem;color:#5d5870}
.sendt::before{content:"";position:absolute;left:2px;top:20px;width:10px;height:10px;border-radius:50%;border:2px solid #8a8696;box-sizing:border-box}
.sendt.ja{color:#0f5c45;font-weight:700}
.sendt.ja::before{background:#0f5c45;border-color:#0f5c45}
.behold{max-width:340px;margin:18px auto 0;font-size:.95rem;animation:opp .8s ease-out 2.8s both}
.behold a{color:inherit;font-weight:600}
.app .behold{animation:none;max-width:none;margin:0 0 12px}
.ferdig{display:inline-block;min-height:52px;margin-top:22px;padding:14px 40px;border:0;border-radius:999px;background:var(--fg);color:var(--bg);
 font:inherit;font-weight:700;text-decoration:none;cursor:pointer;animation:opp .8s ease-out 2.6s both}
.ferdig.stor{display:block;width:100%;max-width:320px;margin:8px auto 0;animation:none;text-align:center}
.ferdig:active{transform:scale(.98)}
.brett .ferdig{opacity:.85}
.brett .gave{cursor:default}
.brett .lenke{display:block;width:max-content;margin:14px auto 0;padding:10px;color:inherit;opacity:.8}

/* giver app: docs/DESIGN.md */
/* Colours come from the chosen theme: design::theme_css(). */
.app{--fg:var(--blekk);--bg:var(--papp);--aksent:var(--band)}
body.app{background:var(--papp);color:var(--blekk);
 padding:env(safe-area-inset-top) env(safe-area-inset-right) env(safe-area-inset-bottom) env(safe-area-inset-left)}
.app main{max-width:480px;padding:8px 20px 56px;text-align:left}
.app h1,.app h2,.sum,.merke{font-family:"Fraunces 72pt Soft",Georgia,serif}
.app h1{font-size:2.1rem;font-weight:600;line-height:1.1;margin:.25em 0 .5em}
.app h2{font-size:1.4rem;font-weight:600;margin:1.6em 0 .4em}
/* not the envelope, which is ink on cream in every theme; :where keeps the weight at one class */
.app a:where(:not(.konv)){color:inherit}
.dempet,.hint{color:var(--dempet)}
body:not(.app) .hint{color:inherit}

.topp{display:flex;align-items:center;min-height:52px;margin:0 -4px 8px}
.merke{font-weight:600;font-size:1.35rem}
.skann{margin-left:auto;display:inline-flex;align-items:center;justify-content:center;width:48px;min-height:48px;text-decoration:none}

.tilbake{display:inline-flex;align-items:center;gap:6px;min-height:48px;padding:0 4px;font-weight:600;text-decoration:none;color:inherit}
.tilbake::before{content:"";width:10px;height:10px;border:solid currentColor;border-width:0 0 2.5px 2.5px;transform:rotate(45deg);margin-right:2px}

.knapp{display:block;width:100%;min-height:52px;margin:10px 0;padding:14px 18px;border:0;border-radius:999px;
 background:var(--band);color:var(--knapptekst);font:inherit;font-weight:700;text-align:center;text-decoration:none;cursor:pointer}
.app a.knapp{color:var(--knapptekst)}
.knapp.sekundar,.app a.knapp.sekundar{background:transparent;color:var(--blekk);box-shadow:inset 0 0 0 2px var(--kant)}
.knapp.fare,.feil{background:var(--fare);color:var(--pa-fare)}
.knapp:active{transform:scale(.98)}
[hidden]{display:none!important}

/* the desk (docs/DESIGN.md): the headline says what needs you */
.hode{font-size:2.2rem;margin:.3em 0 .5em}
.del-hode{display:flex;justify-content:space-between;align-items:baseline;margin:1.4em 0 .2em;font:600 .95rem/1.3 system-ui,sans-serif;color:var(--dempet)}
.midt{text-align:center}
.midt a{font-weight:600}
.bunn{display:flex;justify-content:center;gap:0 28px;flex-wrap:wrap;margin:28px 0 0;color:var(--dempet)}
.bunn a{padding:12px 0;font-weight:600;text-decoration:none}
/* "Ny gave": a labelled pill, never a bare plus (a plus alone means nothing to a first-time giver) */
.app a.pluss{position:fixed;z-index:10;right:calc(20px + env(safe-area-inset-right));bottom:calc(20px + env(safe-area-inset-bottom));
 display:inline-flex;align-items:center;gap:8px;height:56px;padding:0 22px 0 16px;border-radius:999px;background:var(--blekk);color:var(--papp);
 font-weight:700;text-decoration:none;box-shadow:0 6px 18px rgba(0,0,0,.25)}
.pluss span{font:300 2rem/1 system-ui,sans-serif;margin-top:-3px}
.app main{padding-bottom:110px}
.rader{list-style:none;margin:0 0 20px;padding:0}
.rader li{border-bottom:1px solid var(--kant)}
.rader a{display:flex;justify-content:space-between;align-items:center;gap:12px;padding:14px 0;font-weight:600;text-decoration:none}
.rader a::after{content:"›";color:var(--dempet)}
.rader small{display:block;font-weight:400;color:var(--dempet);font-size:.9rem}
.rader form{display:flex;justify-content:space-between;align-items:center;padding:4px 0;font-weight:600}
.rader .lenke{padding:10px 0}
.skjema .del-hode{margin-top:1.6em}
.skjema details{margin:10px 0 0;padding:10px 16px}
.skjema details .valg{margin-top:10px}
details.stille{margin-top:28px;background:transparent;padding:0}
details.stille summary{color:var(--dempet)}

/* the envelope: cream paper, the gift's wrapping as its strip, a dashed stamp.
   One shape on every screen: the list row, the waiting gift, the gift page, the first run. */
.konv{position:relative;display:flex;align-items:center;gap:14px;min-height:64px;margin:0 0 8px;padding:14px 14px 12px;
 border-radius:6px;background:#fffdf8;color:#1a1230;text-decoration:none;border:1px solid rgba(26,18,48,.14);
 box-shadow:0 1px 2px rgba(26,18,48,.08)}
.strimmel{position:absolute;left:0;right:0;top:0;height:7px;border-radius:5px 5px 0 0;background:var(--papir)}
.stempel{position:absolute;right:14px;top:16px;width:26px;height:30px;border:1.5px dashed rgba(26,18,48,.4);border-radius:2px}
.konv-tekst{flex:1;min-width:0}
.konv-tekst strong{display:block;font:600 1.2rem/1.2 "Fraunces 72pt Soft",Georgia,serif}
.konv-tekst small{display:block;color:#5d5870;font-size:.9rem}
.rad-belop{font-weight:700;font-variant-numeric:tabular-nums;white-space:nowrap;font-family:"Fraunces 72pt Soft",Georgia,serif;font-size:1.1rem}
.liste{list-style:none;padding:0;margin:4px 0 0}
.konv.hel,.konv.stor{display:block;padding:24px 18px 18px}
.konv.hel .strimmel,.konv.stor .strimmel{height:10px}
.konv.hel small,.til{display:block;margin:0;color:#5d5870;font-size:.9rem}
.konv.hel strong,.konv.stor h1{display:block;margin:0;font:600 1.6rem/1.15 "Fraunces 72pt Soft",Georgia,serif;color:#1a1230}
.konv.hel em{display:block;margin:2px 0 0;font-style:normal;font-weight:700;color:#7a4b00}
/* the paper classes set --band (the ribbon); the envelope is always ink on cream, so its button is always the green */
.konv.hel .knapp{margin:14px 0 0;background:#0f5c45;color:#fff}
.konv .fra{margin:.2em 0 0;color:#5d5870;font-size:1rem;font-style:italic}
.sum{margin:.4em 0 0;font-size:2.8rem;font-weight:600;line-height:1.05;font-variant-numeric:lining-nums tabular-nums;color:#1a1230}
.konv .dempet{color:#5d5870;margin:.2em 0 0}
.bunke{position:relative;height:150px;margin:8px 0 4px}
.bunke .konv{position:absolute;left:12%;top:36px;width:66%;height:90px;transform:rotate(-6deg);margin:0}
.bunke .konv+.konv{left:22%;top:20px;transform:rotate(4deg)}
.bunke.en{height:110px}
.bunke.en .konv{left:18%;top:10px;transform:rotate(-3deg)}
.kode{font:600 1.7rem/1.2 ui-monospace,SFMono-Regular,Menlo,monospace;letter-spacing:.12em;text-align:center;text-transform:uppercase}
.piller{display:flex;gap:8px;margin:18px 0 14px;overflow-x:auto}
.piller a{display:inline-flex;align-items:center;min-height:44px;padding:0 16px;border-radius:999px;background:var(--lapp);color:var(--blekk);text-decoration:none;font-weight:600;white-space:nowrap}
.piller a[aria-current]{box-shadow:inset 0 0 0 2px var(--blekk)}

/* the timeline: where the gift is */
.tidslinje{list-style:none;margin:22px 0 6px;padding:0}
.tidslinje li{position:relative;padding:0 0 18px 28px;color:var(--dempet)}
.tidslinje li::before{content:"";position:absolute;left:3px;top:6px;width:10px;height:10px;border-radius:50%;border:2px solid var(--kant);box-sizing:border-box}
.tidslinje li:not(:last-child)::after{content:"";position:absolute;left:7px;top:18px;bottom:2px;width:2px;background:var(--kant)}
.tidslinje li.na{color:var(--blekk);font-weight:600}
.tidslinje li.na::before{background:var(--band);border-color:var(--band)}

/* the opened gift waiting for its giver: the whole page wears the paper */
body.fest{background:var(--papir);--blekk:#fff;--dempet:rgba(255,255,255,.82);--kant:rgba(255,255,255,.7);--band:#fff;--knapptekst:#1a1230}
body.fest::before{content:"";position:fixed;inset:0;background:rgba(10,8,20,.42);pointer-events:none}
.fest main{position:relative;z-index:1}
.fest .konv.stor{margin-top:8px;box-shadow:0 18px 40px rgba(0,0,0,.35)}
.fest .konfetti{display:none}
/* the opening: played once by the WASM client (body.spill), then haptics in step */
.spill .konv.stor{animation:konv-inn .7s cubic-bezier(.2,.9,.3,1.1) both}
.spill .konv.stor .strimmel{transform-origin:50% 0;animation:strimmel .5s ease-in .7s both}
.spill .konv.stor .sum{animation:pop .5s cubic-bezier(.3,1.6,.5,1) 1.3s both}
.spill .tidslinje,.spill #vipps,.spill #vipps-hint,.spill #vipps+p+form{animation:opp .6s ease-out 1.5s both}
.spill .konfetti{display:block}
.spill .konfetti span{top:40%;animation-delay:1.3s}
@keyframes konv-inn{from{transform:translateY(60vh) rotate(-4deg);opacity:0}60%{transform:translateY(-8px) rotate(1deg);opacity:1}to{transform:none}}
@keyframes strimmel{to{transform:scaleY(2.6);opacity:0}}

.hilsen{margin:20px 0;padding:14px 16px;border-radius:14px;background:var(--lapp);color:var(--blekk);font:italic 1.15rem/1.45 "Fraunces 72pt Soft",Georgia,serif;white-space:pre-line}
.fest .hilsen,.fest details{background:rgba(255,255,255,.14)}
.steg{list-style:none;counter-reset:steg;margin:24px 0 8px;padding:0}
.steg li{counter-increment:steg;position:relative;padding:0 0 18px 46px}
.steg li::before{content:counter(steg);position:absolute;left:0;top:0;width:32px;height:32px;border-radius:50%;
 display:grid;place-items:center;background:var(--band);color:var(--knapptekst);font-weight:700;font-size:.95rem}
.steg li:not(:last-child)::after{content:"";position:absolute;left:15px;top:38px;bottom:4px;width:2px;background:color-mix(in srgb,var(--band) 35%,transparent)}
.steg p{margin:4px 0 0;font-weight:600}
.konto{margin:8px 0 0;color:var(--dempet)}
.konto a,.konto .lenke{display:inline-block;padding:12px 0}
.tekst{line-height:1.55}.tekst ul{padding-left:1.2em}.tekst li{margin:.45em 0}
.tekst h2{font-size:1.25rem;margin:1.8em 0 .3em;padding-top:.9em;border-top:1px solid var(--kant)}
.tekst .ingress{font-size:1.2rem;line-height:1.45}
.tekst .steg li{padding-bottom:22px}
.tekst .steg strong{display:block;font-size:1.1rem}
.lenke{all:unset;color:var(--blekk);text-decoration:underline;cursor:pointer}

/* forms */
.skjema label{display:block;margin:14px 0;font-weight:600}
.skjema input:not([type=radio]):not([type=checkbox]),.skjema textarea,.del input{display:block;width:100%;min-height:52px;margin-top:6px;padding:12px 14px;
 border:2px solid var(--kant);border-radius:14px;font:inherit;background:var(--lapp);color:var(--blekk)}
/* faint enough that nobody takes the example for something already typed */
::placeholder{color:var(--dempet);opacity:.55}
.skjema fieldset{border:0;padding:0;margin:18px 0}
.skjema legend{font-weight:600;margin-bottom:8px}
.valg{display:flex;flex-wrap:wrap;gap:8px}
.valg label{margin:0;font-weight:500;display:flex;align-items:center;gap:8px;min-height:44px;padding:8px 14px;border-radius:999px;background:var(--lapp)}
.valg label:has(:checked){box-shadow:inset 0 0 0 2px var(--blekk);font-weight:700}
.valg label:has(:focus-visible){outline:3px solid var(--fg);outline-offset:3px}
.valg input{accent-color:var(--band)}
.prove{display:inline-block;width:22px;height:22px;border-radius:5px;background:var(--papir);box-shadow:inset 0 0 0 1px rgba(0,0,0,.2)}
/* the new gift: the envelope redraws as you type; papers are swatches you can tell apart at a glance */
.forhand{margin:4px 0 18px;pointer-events:none}
.forhand .navn{margin:0;font:600 1.6rem/1.15 "Fraunces 72pt Soft",Georgia,serif;color:#1a1230}
.prover label{padding:4px;min-height:52px;background:transparent;gap:10px}
.prover .prove{width:40px;height:40px;border-radius:50%}
.prover label:has(:checked){box-shadow:none}
.prover label:has(:checked) .prove{outline:3px solid var(--blekk);outline-offset:3px}
.prover input{position:absolute;opacity:0;width:1px;height:1px}
.rad-valg{display:flex;gap:10px;align-items:center;font-weight:600}
.ny details{margin:18px 0}
.ny details fieldset{margin-top:8px}
/* a theme sample: its page and its button colour */
.prove[class*=farge-]{background:linear-gradient(90deg,var(--papp) 50%,var(--band) 50%)}
details{margin:20px 0;padding:14px 16px;border-radius:14px;background:var(--lapp)}
summary{cursor:pointer;font-weight:600;min-height:28px}
.feil{padding:12px 16px;border-radius:14px}
.qr{display:block;width:100%;max-width:280px;margin:16px auto;padding:14px;border-radius:14px;background:#fff}
.del{display:block;font-weight:600}
.kort-forhand{margin:8px 0 4px}
.kort-forhand svg{display:block;width:100%;max-width:340px;height:auto;margin:0 auto;border-radius:4px;box-shadow:0 12px 30px rgba(0,0,0,.22)}
.melding{padding:12px 16px;border-radius:14px;background:var(--gronn);color:var(--pa-gronn);font-weight:600}

/* Bad networks (client/src/net.rs): a bar while a page loads, a note when it is slow or gone. */
body.laster::before{content:"";position:fixed;z-index:20;top:0;left:0;right:0;height:3px;
 background:linear-gradient(90deg,transparent,var(--aksent) 40%,var(--aksent) 60%,transparent) 0 0/40% 100% no-repeat;
 animation:laster 1.1s linear infinite,frem .2s .3s both}
@keyframes laster{from{background-position:-70% 0}to{background-position:170% 0}}
@keyframes frem{from{opacity:0}}
[aria-busy=true]{cursor:progress;opacity:.7}
.gave[aria-busy=true]{opacity:1}
.gave[aria-busy=true] .eske{animation:rist .8s ease-in-out infinite;transform-origin:50% 100%}
#nett{position:fixed;z-index:20;left:16px;right:16px;bottom:calc(16px + env(safe-area-inset-bottom));max-width:420px;
 margin:0 auto;padding:12px 16px;border-radius:14px;background:var(--fg);color:var(--bg);font-weight:600;
 text-align:center;box-shadow:0 8px 24px rgba(0,0,0,.25);animation:pop .25s ease-out}
#nett[hidden]{display:none}

/* short screens (a folding phone, closed or open): the wrapped gift and its button fit without scrolling */
@media (max-height:700px){
body:not(.app) main{padding-top:12px;padding-bottom:16px}
main>.motiv{width:48px;height:48px}
.scene{height:170px}
.scene .gave{transform:scale(.72);transform-origin:50% 100%}
}
/* in between (the app on a folding phone has no browser bars): room for the wrapped gift at full size */
@media (min-height:621px) and (max-height:700px){
.scene:not(.apnet){height:250px}
.scene:not(.apnet) .gave{transform:none}
}
@media (prefers-reduced-motion:reduce){
 *,*::before,*::after{animation-duration:1ms!important;animation-delay:0s!important;animation-iteration-count:1!important}
 .konfetti,.lys,.straler,.stjerner{display:none}
 body.laster::before{background:var(--aksent)}}
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_paper_has_a_css_version() {
        for p in crate::design::PAPERS {
            let rule = format!(".papir-{}{{--papir:", p.key);
            assert!(BASE_CSS.contains(&rule), "{}", p.key);
        }
    }

    #[test]
    fn escapes_html() {
        assert_eq!(
            esc(r#"<a href="x">'&'</a>"#),
            "&lt;a href=&quot;x&quot;&gt;&#39;&amp;&#39;&lt;/a&gt;"
        );
    }

    #[test]
    fn joins_names_in_norwegian() {
        let n = |v: &[&str]| names(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(n(&[]), "");
        assert_eq!(n(&["Mormor"]), "Mormor");
        assert_eq!(n(&["Mormor", "Ola"]), "Mormor og Ola");
        assert_eq!(n(&["Mormor", "Ola", "Kari"]), "Mormor, Ola og Kari");
    }

    #[test]
    fn formats_kroner() {
        assert_eq!(kroner(500), "500\u{a0}kr");
        assert_eq!(kroner(12500), "12\u{202f}500\u{a0}kr");
        assert_eq!(kroner(100000), "100\u{202f}000\u{a0}kr");
    }

    #[test]
    fn chime_is_a_valid_wav() {
        assert_eq!(&CHIME[..4], b"RIFF");
        let riff = u32::from_le_bytes(CHIME[4..8].try_into().unwrap()) as usize;
        assert_eq!(riff + 8, CHIME.len());
    }
}
