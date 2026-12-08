//! Occasions, wrapping papers and the printable gift card. One source for the colours
//! and motifs the recipient page, the card and its PDF all use, so they always match.

use std::{
    fmt::Write,
    sync::{Arc, LazyLock},
};

use svg2pdf::usvg;

use crate::page::esc;

pub struct Occasion {
    pub key: &'static str,
    pub name: &'static str,
    pub bg: &'static str,
    pub fg: &'static str,
    pub accent: &'static str,
    /// SVG elements in a 100×100 box. Gets (accent, fg).
    motif: fn(&str, &str) -> String,
}

pub const OCCASIONS: &[Occasion] = &[
    Occasion {
        key: "jul",
        name: "Jul",
        bg: "#0f3d2e",
        fg: "#fdf6e3",
        accent: "#f2c14e",
        motif: jul,
    },
    Occasion {
        key: "nyttar",
        name: "Nyttår",
        bg: "#14213d",
        fg: "#f7f3e8",
        accent: "#e5c07b",
        motif: nyttar,
    },
    Occasion {
        key: "paske",
        name: "Påske",
        bg: "#fff1b8",
        fg: "#3d3415",
        accent: "#e08a1e",
        motif: paske,
    },
    Occasion {
        key: "bursdag",
        name: "Bursdag",
        bg: "#3d1a5b",
        fg: "#ffffff",
        accent: "#ff7bac",
        motif: bursdag,
    },
    Occasion {
        key: "morsdag",
        name: "Morsdag",
        bg: "#fde2e4",
        fg: "#5a2a3a",
        accent: "#d1495b",
        motif: morsdag,
    },
    Occasion {
        key: "farsdag",
        name: "Farsdag",
        bg: "#1d3557",
        fg: "#f1faee",
        accent: "#a8dadc",
        motif: farsdag,
    },
    Occasion {
        key: "bryllup",
        name: "Bryllup",
        bg: "#efe4d8",
        fg: "#3b2f2f",
        accent: "#b5838d",
        motif: bryllup,
    },
    Occasion {
        key: "konfirmasjon",
        name: "Konfirmasjon",
        bg: "#dce8f8",
        fg: "#13294b",
        accent: "#2f6fd6",
        motif: konfirmasjon,
    },
    Occasion {
        key: "dap",
        name: "Dåp og ny baby",
        bg: "#e6f2fb",
        fg: "#1b3a4b",
        accent: "#6aa9de",
        motif: dap,
    },
    Occasion {
        key: "student",
        name: "Eksamen",
        bg: "#2b2d42",
        fg: "#ffffff",
        accent: "#ef233c",
        motif: student,
    },
    Occasion {
        key: "takk",
        name: "Takk",
        bg: "#e9f5db",
        fg: "#283618",
        accent: "#6a994e",
        motif: takk,
    },
    Occasion {
        key: "annet",
        name: "Annet",
        bg: "#1f2430",
        fg: "#f4f4f4",
        accent: "#7bdff2",
        motif: annet,
    },
];

pub fn occasion(key: &str) -> Option<&'static Occasion> {
    OCCASIONS.iter().find(|o| o.key == key)
}

pub struct Paper {
    pub key: &'static str,
    pub name: &'static str,
    /// The ribbon colour on this paper.
    pub band: &'static str,
    /// `<defs>` content defining `#papir`, or empty for a flat colour.
    defs: &'static str,
    fill: &'static str,
}

/// Must match the `.papir-*` rules in page.rs (the CSS versions of the same papers).
pub const PAPERS: &[Paper] = &[
    Paper {
        key: "klassisk",
        name: "Klassisk",
        band: "#f2c14e",
        defs: "",
        fill: "#c8102e",
    },
    Paper {
        key: "gull",
        name: "Gull",
        band: "#a4161a",
        defs: "<linearGradient id=\"papir\" x1=\"0\" y1=\"0\" x2=\"1\" y2=\"1\">\
               <stop offset=\"0\" stop-color=\"#f7d774\"/><stop offset=\".55\" stop-color=\"#c9962b\"/>\
               <stop offset=\"1\" stop-color=\"#f3d27a\"/></linearGradient>",
        fill: "url(#papir)",
    },
    Paper {
        key: "stripete",
        name: "Stripete",
        band: "#e63946",
        defs: "<pattern id=\"papir\" width=\"7\" height=\"7\" patternUnits=\"userSpaceOnUse\" \
               patternTransform=\"rotate(45)\"><rect width=\"7\" height=\"7\" fill=\"#f5f5f5\"/>\
               <rect width=\"3.5\" height=\"7\" fill=\"#1d4e89\"/></pattern>",
        fill: "url(#papir)",
    },
    Paper {
        key: "prikkete",
        name: "Prikkete",
        band: "#ffe066",
        defs: "<pattern id=\"papir\" width=\"5.5\" height=\"5.5\" patternUnits=\"userSpaceOnUse\">\
               <rect width=\"5.5\" height=\"5.5\" fill=\"#e85d9e\"/>\
               <circle cx=\"2.75\" cy=\"2.75\" r=\".8\" fill=\"#fff\"/></pattern>",
        fill: "url(#papir)",
    },
    Paper {
        key: "kraft",
        name: "Kraftpapir",
        band: "#efe6d2",
        defs: "",
        fill: "#b08454",
    },
];

pub fn paper(key: &str) -> Option<&'static Paper> {
    PAPERS.iter().find(|p| p.key == key)
}

/// Print sizes. All are ISO A, so one layout scales to each.
pub const SIZES: &[(&str, &str, u32, u32)] = &[
    ("a6", "A6, postkort (10,5 × 14,8 cm)", 105, 148),
    ("a5", "A5 (14,8 × 21 cm)", 148, 210),
    ("a4", "A4, helt ark (21 × 29,7 cm)", 210, 297),
];

pub fn size(key: &str) -> &'static (&'static str, &'static str, u32, u32) {
    SIZES.iter().find(|s| s.0 == key).unwrap_or(&SIZES[0])
}

/// The motif alone, for the recipient page.
pub fn motif_svg(o: &Occasion) -> String {
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 100 100\">{}</svg>",
        (o.motif)(o.accent, o.fg)
    )
}

/// CSS custom properties per occasion, for the recipient page.
pub fn occasion_css() -> String {
    OCCASIONS.iter().fold(String::new(), |mut css, o| {
        let _ = write!(
            css,
            ".tema-{}{{--bg:{};--fg:{};--aksent:{}}}",
            o.key, o.bg, o.fg, o.accent
        );
        css
    })
}

pub struct Card<'a> {
    pub to: &'a str,
    pub from: &'a str,
    pub message: Option<&'a str>,
    pub url: &'a str,
    pub occasion: &'a Occasion,
    pub paper: &'a Paper,
    pub size: &'a str,
}

/// The card in millimetres on a 105 × 148.5 canvas, scaled to the chosen A size.
pub fn card_svg(c: &Card) -> String {
    let (_, _, w, h) = size(c.size);
    let o = c.occasion;
    let p = c.paper;
    let mut s = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}mm\" height=\"{h}mm\" \
         viewBox=\"0 0 105 148.5\" font-family=\"'Fraunces 72pt Soft', serif\" role=\"img\" \
         aria-label=\"Gavekort til {to}\"><defs>{defs}</defs>\
         <rect width=\"105\" height=\"148.5\" fill=\"{bg}\"/>\
         <rect width=\"105\" height=\"20\" fill=\"{fill}\"/>\
         <rect x=\"74\" width=\"7\" height=\"20\" fill=\"{band}\"/>\
         <ellipse cx=\"72.5\" cy=\"20\" rx=\"5\" ry=\"2.6\" fill=\"none\" stroke=\"{band}\" stroke-width=\"1.6\"/>\
         <ellipse cx=\"82.5\" cy=\"20\" rx=\"5\" ry=\"2.6\" fill=\"none\" stroke=\"{band}\" stroke-width=\"1.6\"/>\
         <circle cx=\"77.5\" cy=\"20\" r=\"1.8\" fill=\"{band}\"/>\
         <g transform=\"translate(39.5 25) scale(.26)\">{motif}</g>\
         <text x=\"52.5\" y=\"64\" text-anchor=\"middle\" font-size=\"10\" font-weight=\"600\" fill=\"{fg}\">Til {to}</text>",
        to = esc(c.to),
        defs = p.defs,
        bg = o.bg,
        fill = p.fill,
        band = p.band,
        motif = (o.motif)(o.accent, o.fg),
        fg = o.fg,
    );
    for (i, line) in wrap(c.message.unwrap_or(""), 40, 3).iter().enumerate() {
        let _ = write!(
            s,
            "<text x=\"52.5\" y=\"{y}\" text-anchor=\"middle\" font-size=\"4.4\" font-style=\"italic\" fill=\"{fg}\">{l}</text>",
            y = 72.0 + i as f32 * 5.6,
            fg = o.fg,
            l = esc(line),
        );
    }
    let _ = write!(
        s,
        "<rect x=\"30.5\" y=\"88\" width=\"44\" height=\"44\" rx=\"3\" fill=\"#fff\"/>{qr}\
         <text x=\"52.5\" y=\"138\" text-anchor=\"middle\" font-size=\"3.8\" fill=\"{fg}\">Skann koden for å åpne gaven</text>\
         <text x=\"52.5\" y=\"144.2\" text-anchor=\"middle\" font-size=\"4.4\" font-style=\"italic\" fill=\"{fg}\">fra {from}</text></svg>",
        qr = qr_path(c.url, 34.5, 92.0, 36.0),
        fg = o.fg,
        from = esc(c.from),
    );
    s
}

/// The QR code as one path, `size` mm square at (x, y).
fn qr_path(url: &str, x: f32, y: f32, size: f32) -> String {
    let Ok(code) = qrcode::QrCode::with_error_correction_level(url.as_bytes(), qrcode::EcLevel::M)
    else {
        return String::new();
    };
    let n = code.width();
    let mut d = String::new();
    for (i, c) in code.to_colors().iter().enumerate() {
        if *c == qrcode::Color::Dark {
            let _ = write!(d, "M{} {}h1v1h-1z", i % n, i / n);
        }
    }
    format!(
        "<path transform=\"translate({x} {y}) scale({k})\" d=\"{d}\" fill=\"#111\"/>",
        k = size / n as f32
    )
}

/// Greedy word wrap to `width` characters, at most `lines` lines (the last one gets "…").
/// Wraps to at most `lines` lines, as evenly as the line count allows (no lone last word).
fn wrap(text: &str, width: usize, lines: usize) -> Vec<String> {
    let mut out = greedy(text, width);
    if out.len() > 1 && out.len() <= lines {
        let mut w = width;
        while w > 1 && greedy(text, w - 1).len() == out.len() {
            w -= 1;
        }
        out = greedy(text, w);
    }
    if out.len() > lines {
        out.truncate(lines);
        out[lines - 1].push('…');
    }
    out
}

fn greedy(text: &str, width: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        match out.last_mut() {
            Some(l) if l.chars().count() + 1 + word.chars().count() <= width => {
                l.push(' ');
                l.push_str(word);
            }
            _ => out.push(word.to_string()),
        }
    }
    out
}

pub const FONT_REGULAR: &[u8] = include_bytes!("../static/fonts/Fraunces72ptSoft-Regular.otf");
pub const FONT_ITALIC: &[u8] = include_bytes!("../static/fonts/Fraunces72ptSoft-Italic.otf");
pub const FONT_SEMIBOLD: &[u8] = include_bytes!("../static/fonts/Fraunces72ptSoft-SemiBold.otf");

static FONTS: LazyLock<Arc<usvg::fontdb::Database>> = LazyLock::new(|| {
    let mut db = usvg::fontdb::Database::new();
    for f in [FONT_REGULAR, FONT_ITALIC, FONT_SEMIBOLD] {
        db.load_font_data(f.to_vec());
    }
    Arc::new(db)
});

pub fn card_pdf(svg: &str) -> Result<Vec<u8>, String> {
    let opt = usvg::Options {
        fontdb: FONTS.clone(),
        ..Default::default()
    };
    let tree = usvg::Tree::from_str(svg, &opt).map_err(|e| e.to_string())?;
    svg2pdf::to_pdf(&tree, Default::default(), Default::default()).map_err(|e| e.to_string())
}

// ---------- motifs (100×100) ----------

fn star(cx: f32, cy: f32, r: f32, inner: f32, points: usize) -> String {
    let mut d = String::from("M");
    for i in 0..points * 2 {
        let a = std::f32::consts::PI * i as f32 / points as f32 - std::f32::consts::FRAC_PI_2;
        let rr = if i % 2 == 0 { r } else { inner };
        let _ = write!(d, "{:.1} {:.1} ", cx + rr * a.cos(), cy + rr * a.sin());
    }
    d + "Z"
}

fn jul(a: &str, f: &str) -> String {
    format!(
        "<path d=\"{}\" fill=\"{a}\"/><circle cx=\"16\" cy=\"20\" r=\"3\" fill=\"{f}\" opacity=\".6\"/>\
         <circle cx=\"86\" cy=\"30\" r=\"2.5\" fill=\"{f}\" opacity=\".6\"/><circle cx=\"80\" cy=\"84\" r=\"3\" fill=\"{f}\" opacity=\".6\"/>",
        star(50.0, 52.0, 40.0, 17.0, 5)
    )
}

fn nyttar(a: &str, f: &str) -> String {
    let mut s = String::new();
    for i in 0..12 {
        let t = std::f32::consts::TAU * i as f32 / 12.0;
        let (c, n) = (t.cos(), t.sin());
        let _ = write!(
            s,
            "<line x1=\"{:.1}\" y1=\"{:.1}\" x2=\"{:.1}\" y2=\"{:.1}\" stroke=\"{}\" stroke-width=\"4\" stroke-linecap=\"round\"/>",
            50.0 + 14.0 * c,
            50.0 + 14.0 * n,
            50.0 + 40.0 * c,
            50.0 + 40.0 * n,
            if i % 2 == 0 { a } else { f },
        );
    }
    s + &format!("<circle cx=\"50\" cy=\"50\" r=\"5\" fill=\"{a}\"/>")
}

fn paske(a: &str, f: &str) -> String {
    format!(
        "<path d=\"M50 6C72 6 86 42 86 61C86 82 70 95 50 95C30 95 14 82 14 61C14 42 28 6 50 6Z\" fill=\"{a}\"/>\
         <polyline points=\"16,58 25,50 34,58 43,50 52,58 61,50 70,58 79,50 86,56\" fill=\"none\" stroke=\"{f}\" stroke-width=\"4\" stroke-linejoin=\"round\"/>\
         <circle cx=\"36\" cy=\"76\" r=\"4\" fill=\"{f}\"/><circle cx=\"50\" cy=\"80\" r=\"4\" fill=\"{f}\"/><circle cx=\"64\" cy=\"76\" r=\"4\" fill=\"{f}\"/>"
    )
}

fn bursdag(a: &str, f: &str) -> String {
    format!(
        "<path d=\"M50 72C50 82 40 86 46 98\" fill=\"none\" stroke=\"{f}\" stroke-width=\"2\"/>\
         <ellipse cx=\"50\" cy=\"38\" rx=\"25\" ry=\"31\" fill=\"{a}\"/>\
         <path d=\"M45 73L50 67L55 73Z\" fill=\"{a}\"/>\
         <ellipse cx=\"41\" cy=\"26\" rx=\"5\" ry=\"9\" fill=\"#fff\" opacity=\".35\" transform=\"rotate(25 41 26)\"/>"
    )
}

fn morsdag(a: &str, f: &str) -> String {
    let mut s = String::new();
    for i in 0..5 {
        let t = std::f32::consts::TAU * i as f32 / 5.0 - std::f32::consts::FRAC_PI_2;
        let _ = write!(
            s,
            "<circle cx=\"{:.1}\" cy=\"{:.1}\" r=\"17\" fill=\"{a}\"/>",
            50.0 + 21.0 * t.cos(),
            50.0 + 21.0 * t.sin()
        );
    }
    s + &format!("<circle cx=\"50\" cy=\"50\" r=\"12\" fill=\"{f}\"/>")
}

fn farsdag(a: &str, f: &str) -> String {
    format!(
        "<path d=\"M50 50L10 26Q6 50 10 74Z\" fill=\"{a}\"/><path d=\"M50 50L90 26Q94 50 90 74Z\" fill=\"{a}\"/>\
         <rect x=\"40\" y=\"39\" width=\"20\" height=\"22\" rx=\"6\" fill=\"{f}\"/>"
    )
}

fn bryllup(a: &str, f: &str) -> String {
    format!(
        "<circle cx=\"37\" cy=\"56\" r=\"23\" fill=\"none\" stroke=\"{a}\" stroke-width=\"7\"/>\
         <circle cx=\"63\" cy=\"56\" r=\"23\" fill=\"none\" stroke=\"{f}\" stroke-width=\"7\" opacity=\".75\"/>\
         <path d=\"{}\" fill=\"{a}\"/>",
        star(63.0, 22.0, 9.0, 4.0, 4)
    )
}

fn konfirmasjon(a: &str, f: &str) -> String {
    let mut s = format!(
        "<path d=\"M22 90C40 70 56 40 82 10\" fill=\"none\" stroke=\"{f}\" stroke-width=\"3\" stroke-linecap=\"round\"/>"
    );
    for (x, y, r) in [
        (34.0, 70.0, -60.0),
        (48.0, 52.0, -40.0),
        (62.0, 34.0, -60.0),
        (54.0, 66.0, 20.0),
        (68.0, 46.0, 30.0),
        (76.0, 22.0, 20.0),
    ] {
        let _ = write!(
            s,
            "<ellipse cx=\"{x}\" cy=\"{y}\" rx=\"12\" ry=\"5.5\" fill=\"{a}\" transform=\"rotate({r} {x} {y})\"/>"
        );
    }
    s
}

fn dap(a: &str, f: &str) -> String {
    format!(
        "<path d=\"M62 10A40 40 0 1 0 90 72A32 32 0 1 1 62 10Z\" fill=\"{a}\"/>\
         <path d=\"{}\" fill=\"{f}\"/><path d=\"{}\" fill=\"{f}\" opacity=\".7\"/>",
        star(74.0, 32.0, 8.0, 3.5, 5),
        star(86.0, 50.0, 5.0, 2.2, 5)
    )
}

fn student(a: &str, f: &str) -> String {
    format!(
        "<path d=\"M28 48V66C28 74 72 74 72 66V48\" fill=\"{f}\"/>\
         <path d=\"M50 24L94 42L50 60L6 42Z\" fill=\"{f}\"/>\
         <path d=\"M50 42L82 52V72\" fill=\"none\" stroke=\"{a}\" stroke-width=\"3\"/>\
         <circle cx=\"82\" cy=\"76\" r=\"5\" fill=\"{a}\"/><circle cx=\"50\" cy=\"42\" r=\"4\" fill=\"{a}\"/>"
    )
}

fn takk(a: &str, _f: &str) -> String {
    format!(
        "<path d=\"M50 88C20 66 8 50 8 34C8 20 18 12 30 12C40 12 46 18 50 26C54 18 60 12 70 12C82 12 92 20 92 34C92 50 80 66 50 88Z\" fill=\"{a}\"/>"
    )
}

fn annet(a: &str, f: &str) -> String {
    let mut s = String::new();
    for (i, (x, y, r)) in [
        (20, 24, 20),
        (48, 14, -30),
        (78, 26, 50),
        (30, 54, -10),
        (62, 48, 30),
        (86, 62, -40),
        (18, 82, 35),
        (50, 80, -20),
        (76, 88, 10),
    ]
    .iter()
    .enumerate()
    {
        let c = if i % 2 == 0 { a } else { f };
        let _ = write!(
            s,
            "<rect x=\"{}\" y=\"{}\" width=\"12\" height=\"6\" rx=\"2\" fill=\"{c}\" transform=\"rotate({r} {x} {y})\"/>",
            x - 6,
            y - 3
        );
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_and_truncates() {
        assert_eq!(
            wrap("God jul og godt nytt år", 10, 3),
            ["God jul", "og godt", "nytt år"]
        );
        assert_eq!(
            wrap("God jul og godt nytt år! Kjøp deg noe fint.", 40, 3),
            ["God jul og godt nytt", "år! Kjøp deg noe fint."]
        );
        assert_eq!(wrap("a b c d", 1, 2), ["a", "b…"]);
        assert!(wrap("", 10, 3).is_empty());
    }

    #[test]
    fn every_card_renders_to_pdf() {
        for o in OCCASIONS {
            for p in PAPERS {
                let svg = card_svg(&Card {
                    to: "Mormor & Ola <3",
                    from: "Kari",
                    message: Some("God jul! Kjøp deg noe fint, æøå."),
                    url: "https://pengegave.eu/g/abc",
                    occasion: o,
                    paper: p,
                    size: "a6",
                });
                let pdf = card_pdf(&svg).unwrap_or_else(|e| panic!("{} {}: {e}", o.key, p.key));
                assert!(pdf.starts_with(b"%PDF"));
                // The text is set in the embedded face, not dropped for a missing font.
                assert!(
                    pdf.windows(8).any(|w| w == b"Fraunces"),
                    "{} {}",
                    o.key,
                    p.key
                );
            }
        }
    }

    #[test]
    fn a4_is_a4() {
        let svg = card_svg(&Card {
            to: "X",
            from: "Y",
            message: None,
            url: "https://pengegave.eu/g/abc",
            occasion: &OCCASIONS[0],
            paper: &PAPERS[0],
            size: "a4",
        });
        assert!(svg.contains("width=\"210mm\" height=\"297mm\""));
    }
}
