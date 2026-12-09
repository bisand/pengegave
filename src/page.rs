//! The recipient's page, `/g/{token}`: server-rendered HTML, one cached stylesheet,
//! no JavaScript. Tapping the gift posts a plain form; the reply plays the unwrapping
//! in CSS. Works on any phone browser the QR code opens in.

use std::{f32::consts::TAU, fmt::Write, sync::LazyLock};

use axum::{
    Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode, header},
    response::{Html, IntoResponse, Redirect, Response},
    routing::{get, post},
};

use crate::{
    AppState,
    api::{self, PublicGift},
    error::ApiError,
};

pub fn router(limit: &crate::Limit) -> Router<AppState> {
    Router::new()
        .route("/stil.css", get(css))
        .route("/lyd/apne.wav", get(chime))
        .route("/fonts/{file}", get(font))
        .route("/motiv/{file}", get(motif))
        .route("/", get(|| async { Redirect::to("/app") }))
        .route("/.well-known/apple-app-site-association", get(aasa))
        .route("/app/skann", get(scan_help))
        .merge(
            Router::new()
                .route("/g/{token}", get(gift_page))
                .route("/g/{token}/open", post(open_page))
                .route_layer(limit.clone()),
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

/// The native app intercepts this link and opens the camera; a browser lands here.
async fn scan_help() -> Response {
    html(
        StatusCode::OK,
        &layout(
            "Skann QR-kode",
            "app",
            "<header class=\"topp\"><a class=\"tilbake\" href=\"/app\">Gavene dine</a></header>\
             <h1>Skann QR-koden</h1><p>Åpne Kamera-appen og pek den mot QR-koden på gaven, \
             så åpnes gaven. Har du Pengegave-appen, skanner du rett i appen.</p>",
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
        Ok((g, true, signed_in)) => html(StatusCode::OK, &render(&tok, &g, signed_in)),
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

fn layout(title: &str, class: &str, main: &str) -> String {
    layout_with_head(title, class, "", main)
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
const ICON_LINKS: &str = "<link rel=\"icon\" href=\"/ikon.svg?v=2\" type=\"image/svg+xml\">\
     <link rel=\"apple-touch-icon\" href=\"/ikon-180.png?v=2\">";

const BOX: &str =
    "<span class=\"eske\"><span class=\"lokk\"><span class=\"sloyfe\"></span></span></span>";

/// Without a login a received gift lives only in this browser's cookie.
pub(crate) const KEEP_IT: &str = "<p class=\"behold\"><a href=\"/app/logg-inn\">Logg inn</a> for å ta vare på \
     gaven. Uten innlogging finnes den bare i denne nettleseren og forsvinner hvis du sletter \
     nettleserdata eller bytter telefon.</p>";

fn render(tok: &str, g: &PublicGift, signed_in: bool) -> String {
    let to = esc(&g.recipient_label);
    let class = format!("tema-{} papir-{}", esc(&g.theme), esc(&g.wrapping));
    // The same motif as on the printed card, so the card and the unwrapping match.
    let motif = format!(
        "<img class=\"motiv\" src=\"/motiv/{}.svg\" alt=\"\" width=\"80\" height=\"80\">",
        esc(&g.theme)
    );
    // The native app has no browser chrome: without these links an opened gift is a dead end.
    let back = "<header class=\"topp\"><a class=\"tilbake\" href=\"/app\">Gavene dine</a></header>";
    let main = if g.status == "created" {
        if g.locked_until().is_some() {
            format!(
                "{motif}<h1>Til {to}</h1><div class=\"scene\"><span class=\"gave\">{BOX}</span></div>\
                 <p class=\"hint\">Denne gaven kan ikke åpnes ennå. Kom tilbake senere!</p>"
            )
        } else {
            format!(
                "{motif}<h1>Til {to}</h1><form method=\"post\" action=\"/g/{tok}/open\">\
                 <div class=\"scene\"><button class=\"gave vent\" aria-label=\"Åpne gaven\">{BOX}</button></div>\
                 </form><p class=\"hint\">Trykk på gaven for å åpne den</p>",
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
        let sent = if g.status == "sent" {
            "<p class=\"sendt\">Pengene er sendt 🎉</p>"
        } else {
            ""
        };
        let confetti = "<span></span>".repeat(CONFETTI);
        format!(
            "<div class=\"scene apnet\" aria-hidden=\"true\"><span class=\"lys\"></span>\
             <span class=\"gave\">{BOX}</span><span class=\"konfetti\">{confetti}</span></div>\
             <section class=\"kort\">{motif}<h1>Til {to}</h1>\
             <p class=\"belop\">{amount}</p>{from}{message}{sent}</section>\
             <a class=\"ferdig\" href=\"/app?vis=mottatt\">Ferdig</a>{keep}\
             <audio src=\"/lyd/apne.wav\" autoplay></audio>",
            amount = kroner(g.amount_nok),
            keep = if signed_in { "" } else { KEEP_IT },
        )
    };
    // The client only adds feedback on bad networks; the form works without it.
    let boot = "<script type=\"module\" src=\"/boot.js\"></script>";
    layout_with_head(
        &format!("En gave til {to}"),
        &class,
        boot,
        &format!("{back}{main}"),
    )
}

/// Someone else opened this gift: it is theirs now, and its contents stay with them.
fn taken() -> String {
    layout(
        "Gaven er allerede åpnet",
        "tema-annet papir-klassisk",
        "<header class=\"topp\"><a class=\"tilbake\" href=\"/app\">Gavene dine</a></header>\
         <h1>Gaven er allerede åpnet</h1><p class=\"hint\">Bare den som åpnet gaven, kan se den. \
         Åpnet du den selv i en annen nettleser eller på en annen telefon? Logg inn med samme \
         e-post begge steder, så finner du den under Mottatt.</p>",
    )
}

fn not_found() -> String {
    layout(
        "Fant ikke gaven",
        "tema-annet papir-klassisk",
        "<h1>Fant ikke gaven</h1><p class=\"hint\">Lenken er feil, eller gaven er trukket tilbake.</p>",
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
async fn font(Path(file): Path<String>) -> Response {
    let bytes = match file.as_str() {
        "Fraunces72ptSoft-Regular.otf" => crate::design::FONT_REGULAR,
        "Fraunces72ptSoft-Italic.otf" => crate::design::FONT_ITALIC,
        "Fraunces72ptSoft-SemiBold.otf" => crate::design::FONT_SEMIBOLD,
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    (
        [
            (header::CONTENT_TYPE, "font/otf"),
            (header::CACHE_CONTROL, "public, max-age=31536000, immutable"),
        ],
        bytes,
    )
        .into_response()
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

const CONFETTI: usize = 36;

static CSS: LazyLock<String> = LazyLock::new(|| {
    let colors = [
        "var(--aksent)",
        "#ffffff",
        "#ff595e",
        "#ffca3a",
        "#8ac926",
        "#1982c4",
    ];
    let mut css = BASE_CSS.to_string() + &crate::design::occasion_css();
    for i in 0..CONFETTI {
        // Evenly around the circle, jittered by a fixed hash so every page looks the same.
        let jitter = ((i * 7919) % 13) as f32 / 13.0;
        let angle = (i as f32 + jitter) / CONFETTI as f32 * TAU;
        let dist = 140.0 + 120.0 * (((i * 104_729) % 17) as f32 / 17.0);
        let _ = write!(
            css,
            ".konfetti span:nth-child({n}){{--x:{x:.0}px;--y:{y:.0}px;--r:{r}deg;background:{c};{shape}}}",
            n = i + 1,
            x = angle.cos() * dist,
            y = angle.sin() * dist - 60.0,
            r = (i * 97) % 720,
            c = colors[i % colors.len()],
            shape = if i.is_multiple_of(3) {
                "border-radius:50%;height:10px"
            } else {
                ""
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

async fn css() -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "text/css; charset=utf-8"),
            (header::CACHE_CONTROL, "public, max-age=86400"),
        ],
        CSS.as_str(),
    )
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
body{min-height:100vh;font:17px/1.45 system-ui,-apple-system,"Segoe UI",Roboto,sans-serif;color:var(--fg);
 background:radial-gradient(circle at 50% 30%,color-mix(in srgb,var(--bg) 80%,#fff) 0,var(--bg) 70%);overflow-x:hidden}
main{max-width:420px;margin:0 auto;padding:32px 20px 48px;text-align:center}
h1{font:600 2rem/1.15 "Fraunces 72pt Soft",Georgia,serif;margin:.2em 0 .4em}
.motiv{display:block;margin:0 auto;width:80px;height:80px}
.kort .motiv{width:56px;height:56px;margin-bottom:4px}
.fra,blockquote{font-family:"Fraunces 72pt Soft",Georgia,serif}
.hint{opacity:.85}


.papir-klassisk{--papir:#c8102e;--band:#f2c14e}
.papir-gull{--papir:linear-gradient(135deg,#f7d774,#c9962b 55%,#f3d27a);--band:#a4161a}
.papir-stripete{--papir:repeating-linear-gradient(45deg,#1d4e89 0 14px,#f5f5f5 14px 28px);--band:#e63946}
.papir-prikkete{--papir:radial-gradient(circle,#fff 3px,transparent 4px) 0 0/22px 22px,#e85d9e;--band:#ffe066}
.papir-kraft{--papir:#b08454;--band:#efe6d2}

.scene{position:relative;height:300px;display:flex;align-items:flex-end;justify-content:center}
.gave{all:unset;display:block;position:relative;cursor:pointer;padding:0 14px 20px;border-radius:12px}
.gave:focus-visible{outline:3px solid var(--aksent);outline-offset:6px}
.eske{position:relative;display:block;width:180px;height:140px;border-radius:6px;background:var(--papir);
 box-shadow:0 22px 40px rgba(0,0,0,.3)}
.eske::before,.lokk::before{content:"";position:absolute;left:50%;top:0;bottom:0;width:26px;margin-left:-13px;background:var(--band)}
.lokk{position:absolute;left:-12px;right:-12px;top:-42px;height:42px;border-radius:6px;background:var(--papir);
 box-shadow:0 5px 0 rgba(0,0,0,.15);transform-origin:20% 100%}
.sloyfe{position:absolute;left:50%;top:0}
.sloyfe::before,.sloyfe::after{content:"";position:absolute;bottom:0;width:46px;height:34px;border:11px solid var(--band);border-radius:50% 50% 8px 50%}
.sloyfe::before{right:-2px;transform:rotate(-20deg)}
.sloyfe::after{left:-2px;transform:scaleX(-1) rotate(-20deg)}

.vent .eske{animation:vent 3.2s ease-in-out infinite;transform-origin:50% 100%}
@keyframes vent{0%,82%,100%{transform:none}86%{transform:rotate(-4deg)}90%{transform:rotate(4deg) translateY(-6px)}94%{transform:rotate(-2deg)}}

.apnet .eske{animation:rist .65s ease-in-out both,synk .8s ease-in 1.5s forwards;transform-origin:50% 100%}
@keyframes rist{0%,100%{transform:none}20%{transform:rotate(-6deg) scale(1.04)}40%{transform:rotate(6deg) scale(1.06)}60%{transform:rotate(-4deg)}80%{transform:rotate(3deg)}}
@keyframes synk{to{transform:translateY(30px) scale(.8);opacity:.35}}
.apnet .lokk{animation:lokk 1.1s cubic-bezier(.2,.8,.3,1) .6s forwards}
@keyframes lokk{40%{opacity:1}to{transform:translate(70px,-300px) rotate(40deg);opacity:0}}
.lys{position:absolute;left:50%;bottom:120px;width:120px;height:120px;margin-left:-60px;border-radius:50%;
 background:radial-gradient(circle,#fff 0,var(--aksent) 35%,transparent 70%);opacity:0;animation:lys 1.4s ease-out .7s}
@keyframes lys{0%{transform:scale(.2);opacity:1}100%{transform:scale(4.5);opacity:0}}
.konfetti{position:absolute;left:50%;bottom:150px}
.konfetti span{position:absolute;width:9px;height:15px;border-radius:2px;opacity:0;animation:konfetti 1.9s cubic-bezier(.1,.75,.3,1) .75s both}
@keyframes konfetti{0%{transform:translate(0,0) scale(.3);opacity:1}75%{opacity:1}
 100%{transform:translate(var(--x),calc(var(--y) + 120px)) rotate(var(--r)) scale(1);opacity:0}}

.kort{position:relative;margin:-70px auto 0;padding:22px 20px 24px;border-radius:18px;background:#fffdf8;color:#222;
 box-shadow:0 20px 50px rgba(0,0,0,.3);animation:opp 1s cubic-bezier(.2,1.5,.4,1) 1.3s both}
@keyframes opp{from{transform:translateY(90px) scale(.5);opacity:0}to{transform:none;opacity:1}}
.kort h1{font-size:1.2rem;font-weight:500;opacity:.75;margin:0}
.belop{font-size:3rem;font-weight:800;margin:.1em 0;color:color-mix(in srgb,var(--aksent) 55%,#000);animation:pop .5s ease-out 2.1s both}
@keyframes pop{0%{transform:scale(.6);opacity:0}70%{transform:scale(1.12)}100%{transform:none;opacity:1}}
.fra{font-size:1.15rem;margin:.2em 0 .8em}
blockquote{margin:0;padding:12px 16px;border-radius:12px;background:#f4f1ec;font-style:italic;white-space:pre-line}
.sendt{margin:1em 0 0;font-weight:600}
.behold{max-width:340px;margin:18px auto 0;font-size:.95rem;opacity:.9;animation:opp .8s ease-out 2.8s both}
.behold a{color:inherit;font-weight:600}
.app .behold{animation:none;max-width:none;margin:0 0 12px}
.ferdig{display:inline-block;margin-top:22px;padding:12px 32px;border-radius:14px;background:#fffdf8;color:#222;
 font-weight:600;text-decoration:none;box-shadow:0 10px 24px rgba(0,0,0,.2);animation:opp .8s ease-out 2.6s both}

/* giver app: docs/DESIGN.md */
/* A violet present on a neutral page: white gift tags, plum ink, violet ribbon, tangerine for
   "needs you". Dark is a violet night. utseende-lys/-mork override the phone's setting. */
.app{--blekk:#2b1338;--papp:#f6f4fa;--lapp:#fff;--band:#5b2ee6;--knapptekst:#fff;--sol:#ff7a2f;--gronn:#0b7a5d;--dempet:#6e5a78;color-scheme:light;--fg:var(--blekk);--bg:var(--papp);--aksent:var(--band)}
@media (prefers-color-scheme:dark){.app:not(.utseende-lys){--blekk:#fff6e0;--papp:#1a1230;--lapp:#2a2048;--band:#a98bff;--knapptekst:#1a1230;--sol:#ff9a5a;--gronn:#3ddbb0;--dempet:#b8a9d9;color-scheme:dark}}
.app.utseende-mork{--blekk:#fff6e0;--papp:#1a1230;--lapp:#2a2048;--band:#a98bff;--knapptekst:#1a1230;--sol:#ff9a5a;--gronn:#3ddbb0;--dempet:#b8a9d9;color-scheme:dark}
body.app{background:var(--papp);color:var(--blekk);
 padding:env(safe-area-inset-top) env(safe-area-inset-right) env(safe-area-inset-bottom) env(safe-area-inset-left)}
.app main{max-width:480px;padding:8px 20px 56px;text-align:left}
.app h1,.app h2,.sum,.merke,.rad-tekst strong{font-family:"Fraunces 72pt Soft",Georgia,serif}
.app h1{font-size:2.1rem;font-weight:600;line-height:1.1;margin:.25em 0 .5em}
.app h2{font-size:1.4rem;font-weight:600;margin:1.6em 0 .4em}
.app a{color:inherit}
.dempet,.hint{color:var(--dempet);opacity:1}

.topp{display:flex;align-items:center;min-height:52px;margin:0 -4px 8px}
.merke{font-weight:600;font-size:1.35rem;color:var(--band)}
.skann{margin-left:auto;display:inline-flex;align-items:center;min-height:48px;padding:0 4px;font-weight:600;text-decoration:none}

/* the one loud thing: the home screen is a wrapped present with a lid, one ribbon and a bow,
   the title on its tag. One ribbon, never a cross: a cross on a coloured field reads as a flag. */
.pakkehode{position:relative;min-height:176px;margin:30px 0 18px;padding:58px 18px 22px;border-radius:8px 8px 20px 20px;
 background:var(--band);box-shadow:0 10px 24px color-mix(in srgb,var(--band) 30%,transparent)}
.pakkehode::after{content:"";position:absolute;left:-6px;right:-6px;top:0;height:40px;border-radius:8px;
 background:color-mix(in srgb,var(--band) 82%,#000);box-shadow:0 4px 0 color-mix(in srgb,var(--band) 60%,#000)}
.pakkehode::before{content:"";position:absolute;top:0;bottom:0;right:40px;width:22px;background:linear-gradient(90deg,#c08a2e,#f6d98a 45%,#d9a948);z-index:1}
/* the bow, centred on the ribbon; bow and ribbon are gold in both looks */
.sloyfe-hode{position:absolute;right:-19px;top:-42px;width:140px;height:93px;z-index:2;overflow:visible}
.sloyfe-hode{filter:drop-shadow(0 2px 2px rgb(0 0 0/.25))}
.pakkehode .lapp-kort{z-index:3;max-width:82%}
.pakkehode h1{margin:0;white-space:nowrap}
.tilbake{display:inline-flex;align-items:center;gap:6px;min-height:48px;padding:0 4px;font-weight:600;text-decoration:none;color:inherit}
.tilbake::before{content:"";width:10px;height:10px;border:solid currentColor;border-width:0 0 2.5px 2.5px;transform:rotate(45deg);margin-right:2px}

.knapp{display:block;width:100%;min-height:52px;margin:10px 0;padding:14px 18px;border:0;border-radius:14px;
 background:var(--band);color:var(--knapptekst);font:inherit;font-weight:700;text-align:center;text-decoration:none;cursor:pointer;
 box-shadow:0 4px 0 color-mix(in srgb,var(--band) 55%,#000)}
.app a.knapp{color:var(--knapptekst)}
.knapp.sekundar,.app a.knapp.sekundar{background:var(--lapp);color:var(--blekk);box-shadow:inset 0 0 0 2px var(--band)}
.knapp.fare{background:#b3202a;color:#fff;box-shadow:none}
.knapp:active{transform:scale(.98)}
[hidden]{display:none!important}
.knapp:focus-visible,.app a:focus-visible,input:focus-visible,textarea:focus-visible,summary:focus-visible{outline:3px solid var(--sol);outline-offset:3px}

/* the gift tag on the gift's own paper */
.lapp{position:relative;padding:28px 18px 22px;border-radius:20px;background:var(--papir);overflow:hidden}
.lapp::before{content:"";position:absolute;top:0;bottom:0;right:44px;width:22px;background:var(--band);opacity:.95}
.lapp-kort{position:relative;max-width:78%;padding:16px 18px 14px 34px;border-radius:6px 14px 14px 6px;
 background:#fffdf9;color:#2b1338;box-shadow:0 10px 24px rgba(43,19,56,.3);transform:rotate(-1.5deg)}
.lapp-kort::before{content:"";position:absolute;left:12px;top:50%;width:10px;height:10px;margin-top:-5px;border-radius:50%;
 background:var(--papp);box-shadow:inset 0 0 0 2px rgba(0,0,0,.25)}
.lapp-kort h1{margin:0;font-size:1.8rem;color:#2b1338}
.lapp-kort p{margin:.15em 0 0;color:#6e5a78;font-family:"Fraunces 72pt Soft",Georgia,serif;font-style:italic;font-size:1.1rem}

.status{display:inline-flex;align-items:center;gap:8px;margin:20px 0 4px;padding:6px 14px;border-radius:999px;
 background:var(--lapp);font-weight:600;font-size:.95rem}
.status::before{content:"";width:9px;height:9px;border-radius:50%;background:var(--dempet)}
.status.venter{background:var(--sol);color:#2b1338}
.status.venter::before{background:#2b1338}
.status.ferdig{color:var(--gronn)}
.status.ferdig::before{background:var(--gronn)}
.sum{margin:.1em 0 0;font-size:3rem;font-weight:600;line-height:1.1;font-variant-numeric:lining-nums tabular-nums}
.sum+.dempet{margin-top:.2em}

.steg{list-style:none;counter-reset:steg;margin:24px 0 8px;padding:0}
.steg li{counter-increment:steg;position:relative;padding:0 0 18px 46px}
.steg li::before{content:counter(steg);position:absolute;left:0;top:0;width:32px;height:32px;border-radius:50%;
 display:grid;place-items:center;background:var(--band);color:var(--knapptekst);font-weight:700;font-size:.95rem}
.steg li:not(:last-child)::after{content:"";position:absolute;left:15px;top:38px;bottom:4px;width:2px;background:color-mix(in srgb,var(--band) 35%,transparent)}
.steg p{margin:4px 0 0;font-weight:600}
.steg .knapp{margin:10px 0 0}
.hilsen{margin:20px 0;padding:14px 16px;border-radius:14px;background:var(--lapp);color:var(--blekk);font:italic 1.15rem/1.45 "Fraunces 72pt Soft",Georgia,serif;white-space:pre-line}

/* the list */
.liste{list-style:none;padding:0;margin:8px 0 20px}
.rad{display:flex;align-items:center;gap:14px;min-height:72px;padding:12px 14px;margin-bottom:8px;border-radius:16px;
 background:var(--lapp);text-decoration:none;box-shadow:0 2px 0 color-mix(in srgb,var(--blekk) 10%,transparent)}
.rad.venter{box-shadow:inset 0 0 0 3px var(--sol)}
.pakke{flex:none;position:relative;width:40px;height:34px;margin-top:6px;border-radius:6px;background:var(--papir)}
.pakke::before{content:"";position:absolute;left:17px;top:0;bottom:0;width:6px;background:var(--band)}
.pakke::after{content:"";position:absolute;left:9px;top:-9px;width:22px;height:10px;border-radius:50%;
 box-shadow:inset 0 0 0 3.5px var(--band)}
.rad-tekst{flex:1;min-width:0}
.rad-tekst strong{display:block;font-size:1.25rem;font-weight:600}
.rad-tekst small{display:block;color:var(--dempet);font-size:.9rem}
.rad.venter .rad-tekst small{color:var(--blekk);font-weight:700}
.rad.venter .rad-tekst small::before{content:"";display:inline-block;width:9px;height:9px;margin-right:6px;border-radius:50%;background:var(--sol)}
.rad-belop{font-weight:700;font-variant-numeric:tabular-nums;white-space:nowrap}
.konto{margin-top:28px;color:var(--dempet)}
.tekst{line-height:1.55}.tekst ul{padding-left:1.2em}.tekst li{margin:.45em 0}
.hyller{display:flex;gap:6px;margin:0 0 14px;overflow-x:auto}
.hyller a{padding:8px 14px;border-radius:999px;color:var(--dempet);text-decoration:none;font-weight:600}
.hyller a[aria-current]{background:var(--blekk);color:var(--papp)}
.lenke{all:unset;color:var(--blekk);text-decoration:underline;cursor:pointer}

/* forms */
.skjema label{display:block;margin:14px 0;font-weight:600}
.skjema input:not([type=radio]):not([type=checkbox]),.skjema textarea,.del input{display:block;width:100%;min-height:52px;margin-top:6px;padding:12px 14px;
 border:2px solid color-mix(in srgb,var(--blekk) 25%,transparent);border-radius:14px;font:inherit;background:var(--lapp);color:var(--blekk)}
.skjema fieldset{border:0;padding:0;margin:18px 0}
.skjema legend{font-weight:600;margin-bottom:8px}
.valg{display:flex;flex-wrap:wrap;gap:8px}
.valg label{margin:0;font-weight:500;display:flex;align-items:center;gap:8px;min-height:44px;padding:8px 14px;border-radius:999px;background:var(--lapp)}
.valg label:has(:checked){box-shadow:inset 0 0 0 2px var(--band)}
.valg input{accent-color:var(--band)}
.prove{display:inline-block;width:22px;height:22px;border-radius:5px;background:var(--papir);box-shadow:inset 0 0 0 1px rgba(0,0,0,.2)}
details{margin:20px 0;padding:14px 16px;border-radius:14px;background:var(--lapp)}
summary{cursor:pointer;font-weight:600;min-height:28px}
.feil{padding:12px 16px;border-radius:14px;background:#b4232c;color:#fff}
.qr{display:block;width:100%;max-width:280px;margin:16px auto;padding:14px;border-radius:14px;background:#fff}
.del{display:block;font-weight:600}
.kort-forhand{margin:8px 0 4px}
.kort-forhand svg{display:block;width:100%;max-width:340px;height:auto;margin:0 auto;border-radius:4px;box-shadow:0 12px 30px rgba(0,0,0,.22)}
.melding{padding:12px 16px;border-radius:14px;background:var(--gronn);color:var(--lapp);font-weight:600}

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

@media (prefers-reduced-motion:reduce){
 *,*::before,*::after{animation-duration:1ms!important;animation-delay:0s!important;animation-iteration-count:1!important}
 .konfetti,.lys{display:none}
 body.laster::before{background:var(--aksent)}}
"#;

#[cfg(test)]
mod tests {
    use super::*;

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
