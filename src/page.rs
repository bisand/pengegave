//! The recipient's page, `/g/{token}`: server-rendered HTML, one cached stylesheet,
//! no JavaScript. Tapping the gift posts a plain form; the reply plays the unwrapping
//! in CSS. Works on any phone browser the QR code opens in.

use std::{f32::consts::TAU, fmt::Write, sync::LazyLock};

use axum::{
    Router,
    extract::{Path, State},
    http::{StatusCode, header},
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
        .route("/", get(|| async { Redirect::to("/app") }))
        .merge(
            Router::new()
                .route("/g/{token}", get(gift_page))
                .route("/g/{token}/open", post(open_page))
                .route_layer(limit.clone()),
        )
}

const CSP: &str = "default-src 'none'; style-src 'self'; media-src 'self'; \
                   form-action 'self'; frame-ancestors 'none'; base-uri 'none'";

async fn gift_page(State(s): State<AppState>, Path(tok): Path<String>) -> Response {
    match api::find_public(&s, &tok).await {
        Ok(g) => html(StatusCode::OK, &render(&tok, &g)),
        Err(ApiError::NotFound) => html(StatusCode::NOT_FOUND, &not_found()),
        Err(e) => e.into_response(),
    }
}

/// Post/redirect/get, so a reload never re-posts. Opening twice is harmless anyway.
async fn open_page(State(s): State<AppState>, Path(tok): Path<String>) -> Response {
    match api::open(&s, &tok).await {
        Ok(_) | Err(ApiError::Locked(_)) => Redirect::to(&format!("/g/{tok}")).into_response(),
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
         <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
         <meta name=\"robots\" content=\"noindex\">\
         <title>{title}</title><link rel=\"stylesheet\" href=\"/stil.css?v={v}\">{head}</head>\
         <body class=\"{class}\"><main>{main}</main></body></html>",
        v = *CSS_HASH,
    )
}

const BOX: &str =
    "<span class=\"eske\"><span class=\"lokk\"><span class=\"sloyfe\"></span></span></span>";

fn render(tok: &str, g: &PublicGift) -> String {
    let to = esc(&g.recipient_label);
    let class = format!("tema-{} papir-{}", esc(&g.theme), esc(&g.wrapping));
    let main = if g.status == "created" {
        if g.locked_until().is_some() {
            format!(
                "<h1>Til {to}</h1><div class=\"scene\"><span class=\"gave\">{BOX}</span></div>\
                 <p class=\"hint\">Denne gaven kan ikke åpnes ennå. Kom tilbake senere!</p>"
            )
        } else {
            format!(
                "<h1>Til {to}</h1><form method=\"post\" action=\"/g/{tok}/open\">\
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
             <section class=\"kort\"><h1>Til {to}</h1>\
             <p class=\"belop\">{amount}</p>{from}{message}{sent}</section>\
             <audio src=\"/lyd/apne.wav\" autoplay></audio>",
            amount = kroner(g.amount_nok),
        )
    };
    layout(&format!("En gave til {to}"), &class, &main)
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
fn names(n: &[String]) -> String {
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
    let mut css = BASE_CSS.to_string();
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
*{box-sizing:border-box}
html,body{margin:0;min-height:100%}
body{min-height:100vh;font:17px/1.45 system-ui,-apple-system,"Segoe UI",Roboto,sans-serif;color:var(--fg);
 background:radial-gradient(circle at 50% 30%,color-mix(in srgb,var(--bg) 80%,#fff) 0,var(--bg) 70%);overflow-x:hidden}
main{max-width:420px;margin:0 auto;padding:32px 20px 48px;text-align:center}
h1{font-size:1.6rem;margin:.2em 0 .4em;letter-spacing:.01em}
.hint{opacity:.85}

.tema-jul{--bg:#0f3d2e;--fg:#fdf6e3;--aksent:#f2c14e}
.tema-bursdag{--bg:#3d1a5b;--fg:#fff;--aksent:#ff7bac}
.tema-bryllup{--bg:#efe4d8;--fg:#3b2f2f;--aksent:#c08497}
.tema-konfirmasjon{--bg:#dce8f8;--fg:#13294b;--aksent:#2f6fd6}
.tema-annet{--bg:#1f2430;--fg:#f4f4f4;--aksent:#7bdff2}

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

/* giver app */
.app{--bg:#1f2430;--fg:#f4f4f4;--aksent:#7bdff2}
.app main{text-align:left}
.topp{display:flex;justify-content:space-between;align-items:center;margin-bottom:16px}
.topp a{color:var(--fg);text-decoration:none;font-weight:700}
a{color:var(--aksent)}
.knapp{display:inline-block;width:100%;margin:8px 0;padding:14px 18px;border:0;border-radius:12px;background:var(--aksent);
 color:#111;font:inherit;font-weight:700;text-align:center;text-decoration:none;cursor:pointer}
[hidden]{display:none!important}
.knapp.sekundar{background:transparent;color:var(--fg);border:2px solid currentColor}
.knapp.fare{background:#e5484d;color:#fff}
.knapp:focus-visible,input:focus-visible,textarea:focus-visible{outline:3px solid #fff;outline-offset:2px}
.liste{list-style:none;padding:0;margin:16px 0}
.liste a{display:flex;flex-wrap:wrap;justify-content:space-between;gap:4px 12px;padding:14px 16px;margin-bottom:10px;border-radius:14px;
 background:rgba(255,255,255,.08);color:var(--fg);text-decoration:none}
.liste small{opacity:.75;width:100%}
.skjema label{display:block;margin:12px 0;font-weight:600}
.skjema input:not([type=radio]):not([type=checkbox]),.skjema textarea,.del input{display:block;width:100%;margin-top:6px;padding:12px;border:0;
 border-radius:10px;font:inherit;background:#fff;color:#111}
.skjema fieldset{border:0;padding:0;margin:16px 0}
.skjema legend{font-weight:600;margin-bottom:6px}
.valg{display:flex;flex-wrap:wrap;gap:8px}
.valg label{margin:0;font-weight:400;display:flex;align-items:center;gap:6px;padding:8px 12px;border-radius:999px;background:rgba(255,255,255,.08)}
.prove{display:inline-block;width:22px;height:22px;border-radius:5px;background:var(--papir);box-shadow:inset 0 0 0 1px rgba(0,0,0,.2)}
details{margin:16px 0;padding:12px 16px;border-radius:14px;background:rgba(255,255,255,.06)}
summary{cursor:pointer;font-weight:600}
.feil{padding:12px 16px;border-radius:12px;background:#e5484d;color:#fff}
.qr{display:block;width:100%;max-width:280px;margin:16px auto;padding:12px;border-radius:12px;background:#fff}
.tall{display:flex;gap:12px;margin:16px 0}
.tall div{flex:1;padding:12px;border-radius:12px;background:rgba(255,255,255,.08)}
.tall b{display:block;font-size:1.4rem}
.konto{margin-top:28px;opacity:.85}
.lenke{all:unset;color:var(--aksent);text-decoration:underline;cursor:pointer}

@media (prefers-reduced-motion:reduce){
 *,*::before,*::after{animation-duration:1ms!important;animation-delay:0s!important;animation-iteration-count:1!important}
 .konfetti,.lys{display:none}}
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
