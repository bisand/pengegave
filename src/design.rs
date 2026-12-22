//! Occasions, wrapping papers and the printable gift card. One source for the colours
//! and motifs the recipient page, the card and its PDF all use, so they always match.

use std::{
    fmt::Write,
    sync::{Arc, LazyLock},
};

use ct_codecs::{Base64, Encoder};
use svg2pdf::usvg;
use ttf_parser::Face;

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
    /// Flat colour below the pattern, so no white hairlines show between its tiles. The
    /// tiles are taller than the strip where they can be, for the same reason.
    base: &'static str,
}

/// Must match the `.papir-*` rules in page.rs (the CSS versions of the same papers).
pub const PAPERS: &[Paper] = &[
    Paper {
        key: "klassisk",
        name: "Klassisk",
        band: "#f2c14e",
        defs: "",
        fill: "#c8102e",
        base: "#c8102e",
    },
    Paper {
        key: "gull",
        name: "Gull",
        band: "#a4161a",
        defs: "<linearGradient id=\"papir\" x1=\"0\" y1=\"0\" x2=\"1\" y2=\"1\">\
               <stop offset=\"0\" stop-color=\"#f7d774\"/><stop offset=\".55\" stop-color=\"#c9962b\"/>\
               <stop offset=\"1\" stop-color=\"#f3d27a\"/></linearGradient>",
        fill: "url(#papir)",
        base: "#c9962b",
    },
    Paper {
        key: "stripete",
        name: "Stripete",
        band: "#e63946",
        defs: "<pattern id=\"papir\" y=\"-100\" width=\"7\" height=\"200\" patternUnits=\"userSpaceOnUse\" \
               patternTransform=\"rotate(45)\"><rect width=\"7\" height=\"200\" fill=\"#f5f5f5\"/>\
               <rect width=\"3.5\" height=\"200\" fill=\"#1d4e89\"/></pattern>",
        fill: "url(#papir)",
        base: "#f5f5f5",
    },
    Paper {
        key: "prikkete",
        name: "Prikkete",
        band: "#ffe066",
        defs: "<pattern id=\"papir\" width=\"5.5\" height=\"5.5\" patternUnits=\"userSpaceOnUse\">\
               <rect width=\"5.5\" height=\"5.5\" fill=\"#e85d9e\"/>\
               <circle cx=\"2.75\" cy=\"2.75\" r=\".8\" fill=\"#fff\"/></pattern>",
        fill: "url(#papir)",
        base: "#e85d9e",
    },
    Paper {
        key: "kraft",
        name: "Kraftpapir",
        band: "#efe6d2",
        defs: "",
        fill: "#b08454",
        base: "#b08454",
    },
    Paper {
        key: "gronn",
        name: "Grønn",
        band: "#f2c14e",
        defs: "",
        fill: "#1b5e3b",
        base: "#1b5e3b",
    },
    Paper {
        key: "solv",
        name: "Sølv",
        band: "#1d3557",
        defs: "<linearGradient id=\"papir\" x1=\"0\" y1=\"0\" x2=\"1\" y2=\"1\">\
               <stop offset=\"0\" stop-color=\"#eceff3\"/><stop offset=\".55\" stop-color=\"#9aa3ae\"/>\
               <stop offset=\"1\" stop-color=\"#e3e7ec\"/></linearGradient>",
        fill: "url(#papir)",
        base: "#9aa3ae",
    },
    Paper {
        key: "sno",
        name: "Snødryss",
        band: "#e63946",
        defs: "<pattern id=\"papir\" width=\"6\" height=\"6\" patternUnits=\"userSpaceOnUse\">\
               <rect x=\"0\" y=\"0\" width=\"6\" height=\"6\" fill=\"#1f3f6b\"/>\
               <circle cx=\"1.5\" cy=\"1.5\" r=\"0.7\" fill=\"#fff\"/><circle cx=\"4.5\" cy=\"4.5\" r=\"0.4\" fill=\"#fff\"/></pattern>",
        fill: "url(#papir)",
        base: "#1f3f6b",
    },
    Paper {
        key: "skotsk",
        name: "Skotskrutet",
        band: "#f2c14e",
        defs: "<pattern id=\"papir\" y=\"7\" width=\"7\" height=\"10\" patternUnits=\"userSpaceOnUse\">\
               <rect x=\"0\" y=\"0\" width=\"7\" height=\"10\" fill=\"#b3202c\"/>\
               <rect x=\"2.25\" y=\"0\" width=\"2.5\" height=\"10\" fill=\"#0f3d2e\" fill-opacity=\".8\"/>\
               <rect x=\"0\" y=\"3.25\" width=\"7\" height=\"2.5\" fill=\"#0f3d2e\" fill-opacity=\".8\"/>\
               <rect x=\"3.4\" y=\"0\" width=\"0.2\" height=\"10\" fill=\"#f2c14e\"/><rect x=\"0\" y=\"4.4\" width=\"7\" height=\"0.2\" fill=\"#f2c14e\"/></pattern>",
        fill: "url(#papir)",
        base: "#b3202c",
    },
    Paper {
        key: "rutete",
        name: "Rutete",
        band: "#e85d9e",
        defs: "<pattern id=\"papir\" width=\"4\" height=\"4\" patternUnits=\"userSpaceOnUse\">\
               <rect x=\"0\" y=\"0\" width=\"4\" height=\"4\" fill=\"#fff\"/>\
               <rect x=\"0\" y=\"0\" width=\"2\" height=\"4\" fill=\"#2f8f83\" fill-opacity=\".5\"/>\
               <rect x=\"0\" y=\"0\" width=\"4\" height=\"2\" fill=\"#2f8f83\" fill-opacity=\".5\"/></pattern>",
        fill: "url(#papir)",
        base: "#fff",
    },
    Paper {
        key: "regnbue",
        name: "Regnbue",
        band: "#ffffff",
        defs: "<pattern id=\"papir\" y=\"-100\" width=\"12\" height=\"200\" patternUnits=\"userSpaceOnUse\" patternTransform=\"rotate(45)\">\
               <rect x=\"0\" y=\"0\" width=\"2\" height=\"200\" fill=\"#e63946\"/>\
               <rect x=\"2\" y=\"0\" width=\"2\" height=\"200\" fill=\"#f4a261\"/>\
               <rect x=\"4\" y=\"0\" width=\"2\" height=\"200\" fill=\"#ffd166\"/>\
               <rect x=\"6\" y=\"0\" width=\"2\" height=\"200\" fill=\"#52b788\"/>\
               <rect x=\"8\" y=\"0\" width=\"2\" height=\"200\" fill=\"#3a86c8\"/>\
               <rect x=\"10\" y=\"0\" width=\"2\" height=\"200\" fill=\"#8e5bb5\"/></pattern>",
        fill: "url(#papir)",
        base: "#e63946",
    },
];

pub fn paper(key: &str) -> Option<&'static Paper> {
    PAPERS.iter().find(|p| p.key == key)
}

/// Print sizes. All are ISO A, so one layout scales to each.
pub const SIZES: &[(&str, &str, u32, u32)] = &[
    ("a6", "A6 postkort", 105, 148),
    ("a5", "A5", 148, 210),
    ("a4", "A4 helt ark", 210, 297),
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

/// A colour theme for the giver app: a daisyUI theme's colours (MIT) as this app's tokens,
/// converted from oklch to hex. Only the themes whose text pairs pass WCAG AA are listed;
/// see "Themes" in docs/DESIGN.md before adding one.
pub struct Theme {
    pub key: &'static str,
    pub dark: bool,
    vars: &'static str,
    /// The page background (`--papp`), for the browser's theme-color.
    pub page: &'static str,
}

/// What "Som telefonen" wears in light and in dark.
pub const LIGHT: &str = "papir";
pub const DARK: &str = "kveld";

pub const THEMES: &[Theme] = &[
    // Not daisyUI: paper. Ink on cream, one deep green; the gift's paper is the colour.
    Theme {
        key: "papir",
        dark: false,
        vars: "--blekk:#141311;--papp:#f3efe6;--lapp:#fffdf8;--band:#0f5c45;--knapptekst:#ffffff;--sol:#f2c14e;--pa-sol:#2b1d00;--gronn:#0f5c45;--pa-gronn:#ffffff;--fare:#a32d2d;--pa-fare:#ffffff;--natt:#141311;--pa-natt:#f3efe6;--dempet:#5f5c54;--kant:#857f72",
        page: "#f3efe6",
    },
    // The same desk in the evening: cream ink on a warm near-black, never blue-grey.
    Theme {
        key: "kveld",
        dark: true,
        vars: "--blekk:#ece7dc;--papp:#191815;--lapp:#24221e;--band:#7fd1ae;--knapptekst:#0b2a20;--sol:#f2c14e;--pa-sol:#2b1d00;--gronn:#7fd1ae;--pa-gronn:#0b2a20;--fare:#ef8f88;--pa-fare:#2a0806;--natt:#0f0e0c;--pa-natt:#ece7dc;--dempet:#aaa598;--kant:#827d71",
        page: "#191815",
    },
    Theme {
        key: "light",
        dark: false,
        vars: "--blekk:#18181b;--papp:#f8f8f8;--lapp:#ffffff;--band:#422ad5;--knapptekst:#e0e7ff;--sol:#fcb700;--pa-sol:#793205;--gronn:#00d390;--pa-gronn:#004c39;--fare:#ff627d;--pa-fare:#4d0218;--natt:#09090b;--pa-natt:#e4e4e7;--dempet:#69696b;--kant:#8b8b8d",
        page: "#f8f8f8",
    },
    Theme {
        key: "emerald",
        dark: false,
        vars: "--blekk:#333c4d;--papp:#e8e8e8;--lapp:#ffffff;--band:#66cc8a;--knapptekst:#223d30;--sol:#ffbe00;--pa-sol:#000000;--gronn:#00a96e;--pa-gronn:#000000;--fare:#ff5861;--pa-fare:#000000;--natt:#333c4d;--pa-natt:#f9fafb;--dempet:#5c6371;--kant:#7a808b",
        page: "#e8e8e8",
    },
    Theme {
        key: "synthwave",
        dark: true,
        vars: "--blekk:#a1b1ff;--papp:#120b3d;--lapp:#09002f;--band:#f861b4;--knapptekst:#500323;--sol:#fede1c;--pa-sol:#733e0a;--gronn:#00d3bb;--pa-gronn:#002d2c;--fare:#ec8c78;--pa-fare:#201047;--natt:#422ad5;--pa-natt:#c6d2ff;--dempet:#747cc1;--kant:#5d62a1",
        page: "#120b3d",
    },
    Theme {
        key: "cyberpunk",
        dark: false,
        vars: "--blekk:#000000;--papp:#f7e83a;--lapp:#fff248;--band:#ff6596;--knapptekst:#180408;--sol:#ffbe00;--pa-sol:#000000;--gronn:#00a96e;--pa-gronn:#000000;--fare:#ff5861;--pa-fare:#000000;--natt:#111a3b;--pa-natt:#fff248;--dempet:#66611d;--kant:#8c8528",
        page: "#f7e83a",
    },
    Theme {
        key: "halloween",
        dark: true,
        vars: "--blekk:#cdcdcd;--papp:#0b0908;--lapp:#1b1816;--band:#ff8f00;--knapptekst:#131616;--sol:#d97708;--pa-sol:#110500;--gronn:#18a34a;--pa-gronn:#000a02;--fare:#f35248;--pa-fare:#140202;--natt:#2f1b05;--pa-natt:#d2ccc7;--dempet:#868584;--kant:#6b6968",
        page: "#0b0908",
    },
    Theme {
        key: "forest",
        dark: true,
        vars: "--blekk:#cac9c9;--papp:#161212;--lapp:#1b1717;--band:#1fb854;--knapptekst:#000000;--sol:#ffbe00;--pa-sol:#000000;--gronn:#00a96e;--pa-gronn:#000000;--fare:#ff5861;--pa-fare:#000000;--natt:#19362d;--pa-natt:#cdd3d1;--dempet:#848282;--kant:#6a6767",
        page: "#161212",
    },
    Theme {
        key: "aqua",
        dark: true,
        vars: "--blekk:#b8e6fe;--papp:#162455;--lapp:#1a368b;--band:#13ecf3;--knapptekst:#015355;--sol:#d97708;--pa-sol:#431700;--gronn:#18a34a;--pa-gronn:#000a02;--fare:#ff7265;--pa-fare:#180403;--natt:#05176c;--pa-natt:#90baff;--dempet:#88b1dc;--kant:#698ec5",
        page: "#162455",
    },
    Theme {
        key: "lofi",
        dark: false,
        vars: "--blekk:#000000;--papp:#f5f5f5;--lapp:#ffffff;--band:#0d0d0d;--knapptekst:#ffffff;--sol:#ffce69;--pa-sol:#170f04;--gronn:#69fec3;--pa-gronn:#04160e;--fare:#ff9181;--pa-fare:#180706;--natt:#000000;--pa-natt:#ffffff;--dempet:#666666;--kant:#8c8c8c",
        page: "#f5f5f5",
    },
    Theme {
        key: "fantasy",
        dark: false,
        vars: "--blekk:#1f2937;--papp:#e8e8e8;--lapp:#ffffff;--band:#6d0076;--knapptekst:#e3cee4;--sol:#ffbe00;--pa-sol:#000000;--gronn:#00a96e;--pa-gronn:#000000;--fare:#ff5861;--pa-fare:#000000;--natt:#1f2937;--pa-natt:#cdd0d3;--dempet:#575e69;--kant:#797f87",
        page: "#e8e8e8",
    },
    Theme {
        key: "wireframe",
        dark: false,
        vars: "--blekk:#161616;--papp:#f5f5f5;--lapp:#ffffff;--band:#d4d4d4;--knapptekst:#242424;--sol:#963b00;--pa-sol:#fde484;--gronn:#006044;--pa-gronn:#a3f2ce;--fare:#9d0410;--pa-fare:#fec8c8;--natt:#d4d4d4;--pa-natt:#242424;--dempet:#686868;--kant:#8a8a8a",
        page: "#f5f5f5",
    },
    Theme {
        key: "luxury",
        dark: true,
        vars: "--blekk:#dca54d;--papp:#171618;--lapp:#09090b;--band:#ffffff;--knapptekst:#161616;--sol:#e2d563;--pa-sol:#121003;--gronn:#87d03a;--pa-gronn:#061001;--fare:#ff6f6f;--pa-fare:#160404;--natt:#331800;--pa-natt:#ffe7a4;--dempet:#a77e3c;--kant:#7d5f2f",
        page: "#171618",
    },
    Theme {
        key: "dracula",
        dark: true,
        vars: "--blekk:#f8f8f3;--papp:#232530;--lapp:#282a36;--band:#ff79c6;--knapptekst:#16050e;--sol:#f1fa8c;--pa-sol:#141507;--gronn:#51fa7b;--pa-gronn:#021505;--fare:#ff5555;--pa-fare:#160202;--natt:#414558;--pa-natt:#d6d7db;--dempet:#909194;--kant:#7b7c81",
        page: "#232530",
    },
    Theme {
        key: "cmyk",
        dark: false,
        vars: "--blekk:#161616;--papp:#eeeeee;--lapp:#ffffff;--band:#45aeee;--knapptekst:#020b13;--sol:#ee8134;--pa-sol:#130601;--gronn:#823290;--pa-gronn:#e6d5e9;--fare:#e93f33;--pa-fare:#130101;--natt:#1a1a1a;--pa-natt:#cbcbcb;--dempet:#686868;--kant:#7f7f7f",
        page: "#eeeeee",
    },
    Theme {
        key: "acid",
        dark: false,
        vars: "--blekk:#000000;--papp:#eeeeee;--lapp:#f8f8f8;--band:#ff00ff;--knapptekst:#180017;--sol:#ffe200;--pa-sol:#161200;--gronn:#00ff8a;--pa-gronn:#001607;--fare:#ff0000;--pa-fare:#190000;--natt:#140151;--pa-natt:#c7cadc;--dempet:#636363;--kant:#898989",
        page: "#eeeeee",
    },
    Theme {
        key: "lemonade",
        dark: false,
        vars: "--blekk:#151614;--papp:#e1e6d9;--lapp:#f8fdef;--band:#419400;--knapptekst:#010800;--sol:#d7d3b0;--pa-sol:#11100c;--gronn:#b9dbc6;--pa-gronn:#0d110e;--fare:#efc6c2;--pa-fare:#140e0e;--natt:#343300;--pa-natt:#d2d3c7;--dempet:#646760;--kant:#7b7e76",
        page: "#e1e6d9",
    },
    Theme {
        key: "night",
        dark: true,
        vars: "--blekk:#c9cbd0;--papp:#0c1425;--lapp:#0f172a;--band:#3abdf7;--knapptekst:#010d15;--sol:#f4bf51;--pa-sol:#140d02;--gronn:#2fd4bf;--pa-gronn:#01100d;--fare:#fb7085;--pa-fare:#150406;--natt:#1e293b;--pa-natt:#cdd0d4;--dempet:#7e838d;--kant:#636874",
        page: "#0c1425",
    },
    Theme {
        key: "coffee",
        dark: true,
        vars: "--blekk:#c59f61;--papp:#1e151d;--lapp:#261b25;--band:#db924c;--knapptekst:#110802;--sol:#ffd260;--pa-sol:#161003;--gronn:#9db787;--pa-gronn:#090c07;--fare:#fc9581;--pa-fare:#150806;--natt:#120c12;--pa-natt:#c9c7c9;--dempet:#a58555;--kant:#856a49",
        page: "#1e151d",
    },
    Theme {
        key: "nord",
        dark: false,
        vars: "--blekk:#2e3440;--papp:#e5e9f0;--lapp:#eceff4;--band:#5e81ac;--knapptekst:#03060b;--sol:#ebcb8b;--pa-sol:#130f07;--gronn:#a3be8d;--pa-gronn:#0a0d07;--fare:#bf616a;--pa-fare:#0d0304;--natt:#4c566a;--pa-natt:#d8dee9;--dempet:#5e636d;--kant:#7a7f88",
        page: "#e5e9f0",
    },
    Theme {
        key: "sunset",
        dark: true,
        vars: "--blekk:#9fb9d0;--papp:#0e171e;--lapp:#121c22;--band:#ff865b;--knapptekst:#160603;--sol:#f1c892;--pa-sol:#140f08;--gronn:#addfad;--pa-gronn:#0b120b;--fare:#ffbbbd;--pa-fare:#160d0d;--natt:#1b262c;--pa-natt:#94a0a9;--dempet:#758a9c;--kant:#596a79",
        page: "#0e171e",
    },
];

pub fn theme(key: &str) -> Option<&'static Theme> {
    THEMES.iter().find(|t| t.key == key)
}

/// The default pair on `.app`, then one `.farge-{key}` class per theme (later, so it wins).
pub fn theme_css() -> String {
    let rule = |sel: &str, t: &Theme| {
        let scheme = if t.dark { "dark" } else { "light" };
        format!("{sel}{{{};color-scheme:{scheme}}}", t.vars)
    };
    let default = |key| rule(".app", theme(key).expect("a listed theme"));
    let mut css = format!(
        "{}@media (prefers-color-scheme:dark){{{}}}",
        default(LIGHT),
        default(DARK)
    );
    for t in THEMES {
        css += &rule(&format!(".farge-{}", t.key), t);
    }
    css
}

const FAMILY: &str = "'Fraunces 72pt Soft', serif";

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
///
/// It is the app's envelope on paper (docs/DESIGN.md): cream, the gift's paper as a strip
/// across the top, the occasion's motif as the stamp. The sheet itself stays white, with
/// a margin every home printer can keep, so it costs little ink and nothing is cut off.
pub fn card_svg(c: &Card) -> String {
    draw(c, false)
}

fn draw(c: &Card, pdf: bool) -> String {
    const INK: &str = "#1a1230";
    const MUTED: &str = "#5d5870";
    const ITALIC: &str = "font-style=\"italic\"";
    let (_, _, w, h) = size(c.size);
    let o = c.occasion;
    let p = c.paper;
    let mut s = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}mm\" height=\"{h}mm\" \
         viewBox=\"0 0 105 148.5\" font-family=\"{FAMILY}\" role=\"img\" \
         aria-label=\"Gavekort til {to}\"><defs>{defs}\
         <clipPath id=\"kort\"><rect x=\"7\" y=\"7\" width=\"91\" height=\"134.5\" rx=\"3\"/></clipPath></defs>\
         <rect width=\"105\" height=\"148.5\" fill=\"#fff\"/>\
         <g clip-path=\"url(#kort)\"><rect x=\"7\" y=\"7\" width=\"91\" height=\"134.5\" fill=\"#fffdf8\"/>\
         <rect x=\"7\" y=\"7\" width=\"91\" height=\"9\" fill=\"{base}\"/>\
         <rect x=\"7\" y=\"7\" width=\"91\" height=\"9\" fill=\"{fill}\"/></g>\
         <rect x=\"7\" y=\"7\" width=\"91\" height=\"134.5\" rx=\"3\" fill=\"none\" stroke=\"{INK}\" stroke-opacity=\".28\" stroke-width=\".3\"/>\
         <rect x=\"72\" y=\"23\" width=\"19\" height=\"22\" rx=\"1\" fill=\"{bg}\"/>\
         <rect x=\"70.6\" y=\"21.6\" width=\"21.8\" height=\"24.8\" rx=\"1.4\" fill=\"none\" stroke=\"{INK}\" stroke-opacity=\".4\" stroke-width=\".3\" stroke-dasharray=\"1 .8\"/>\
         <g transform=\"translate(74 26.5) scale(.15)\">{motif}</g>\
         <text x=\"14\" y=\"29\" font-size=\"4.2\" fill=\"{MUTED}\">Til</text>",
        to = esc(c.to),
        defs = p.defs,
        base = p.base,
        fill = p.fill,
        bg = o.bg,
        motif = (o.motif)(o.accent, o.fg),
    );
    // The name beside the stamp: two lines at most, smaller when it is long.
    let name = wrap(c.to, 14, 2);
    let (pt, lead) = if name.len() > 1 || cols(c.to) > 10 {
        (7.0, 8.2)
    } else {
        (10.0, 10.0)
    };
    let mut y: f32 = 29.0;
    let ty = Type {
        size: pt,
        style: "font-weight=\"600\"",
        fill: INK,
    };
    for l in &name {
        y += lead;
        s += &line(l, 14.0, y, false, &ty, pdf);
    }
    y = y.max(47.0) + 9.0;
    // Room for four lines above the QR code, or five in a smaller size.
    let message = c.message.unwrap_or("");
    let (pt, lead, lines) = match wrap(message, 42, 5) {
        l if l.len() <= 4 => (4.4, 5.6, l),
        _ => (3.5, 4.5, wrap(message, 52, 5)),
    };
    let ty = Type {
        size: pt,
        style: ITALIC,
        fill: INK,
    };
    for l in &lines {
        s += &line(l, 14.0, y, false, &ty, pdf);
        y += lead;
    }
    let _ = write!(
        s,
        "<rect x=\"30.5\" y=\"80\" width=\"44\" height=\"44\" rx=\"2\" fill=\"#fff\" stroke=\"{INK}\" stroke-opacity=\".28\" stroke-width=\".3\"/>{qr}\
         <text x=\"52.5\" y=\"130.5\" text-anchor=\"middle\" font-size=\"3.8\" font-weight=\"600\" fill=\"{INK}\">Skann koden for å åpne gaven</text>\
         {from}</svg>",
        qr = qr_path(c.url, 34.5, 84.0, 36.0),
        from = line(
            &format!("fra {}", c.from),
            52.5,
            136.5,
            true,
            &Type {
                size: 4.4,
                style: ITALIC,
                fill: MUTED,
            },
            pdf,
        ),
    );
    s
}

/// Splits text into runs: (emoji, text). An emoji is what only the emoji font has.
fn runs(s: &str) -> Vec<(bool, String)> {
    static FACES: LazyLock<[Face; 2]> = LazyLock::new(|| {
        [FONT_REGULAR, FONT_EMOJI].map(|f| Face::parse(f, 0).expect("an embedded font"))
    });
    let has = |i: usize, c| FACES[i].glyph_index(c).is_some();
    let mut runs: Vec<(bool, String)> = Vec::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        let emoji = if joins(c) {
            runs.last().is_some_and(|r| r.0)
        } else {
            matches!(chars.peek(), Some('\u{fe0f}' | '\u{20e3}')) || (has(1, c) && !has(0, c))
        };
        match runs.last_mut() {
            Some(r) if r.0 == emoji => r.1.push(c),
            _ => runs.push((emoji, c.into())),
        }
    }
    runs
}

/// Joiner, variation selectors, keycap and flag tags: part of the emoji before them.
fn joins(c: char) -> bool {
    matches!(
        c,
        '\u{200d}' | '\u{fe0e}' | '\u{fe0f}' | '\u{20e3}' | '\u{e0020}'..='\u{e007f}'
    )
}

/// Roughly how many letters wide the text is: an emoji takes the room of three.
fn cols(s: &str) -> usize {
    let len = |(emoji, t): (bool, String)| {
        t.chars().filter(|c| !joins(*c)).count() * if emoji { 3 } else { 1 }
    };
    runs(s).into_iter().map(len).sum()
}

/// How a line of text on the card looks, besides its colour.
struct Type {
    size: f32,
    style: &'static str,
    fill: &'static str,
}

/// One line of text at (x, y), or centred on x.
///
/// For the PDF, emojis become pictures between the pieces of text: usvg gives up on ❤️ and
/// 👨‍👩‍👧 (several characters, one glyph) in a line of letters, and svg2pdf has no colour glyphs.
fn line(text: &str, x: f32, y: f32, middle: bool, ty: &Type, pdf: bool) -> String {
    let attrs = format!(
        "font-size=\"{}\" {} fill=\"{}\"",
        ty.size, ty.style, ty.fill
    );
    let runs = runs(text);
    if !pdf || !runs.iter().any(|r| r.0) {
        let anchor = if middle {
            " text-anchor=\"middle\""
        } else {
            ""
        };
        let t = esc(text);
        return format!("<text x=\"{x}\" y=\"{y}\"{anchor} {attrs}>{t}</text>");
    }
    let put = |x: f32, y: f32, t: &str| {
        let t = esc(t);
        format!("<text xml:space=\"preserve\" x=\"{x}\" y=\"{y}\" {attrs}>{t}</text>")
    };
    // Every piece, drawn from x = 0, with how far it moves the next one.
    let (mut out, mut at) = (String::new(), 0.0);
    for (emoji, t) in &runs {
        let (piece, w) = if *emoji {
            picture(t, ty.size)
        } else {
            let w = tree(FAMILY, 1.0, 1.0, &put(0.0, 0.0, t)).map_or(0.0, |t| advance(&t));
            (put(0.0, 0.0, t), w)
        };
        let _ = write!(out, "<g transform=\"translate({at} 0)\">{piece}</g>");
        at += w;
    }
    let x = if middle { x - at / 2.0 } else { x };
    format!("<g transform=\"translate({x} {y})\">{out}</g>")
}

/// Emojis as an `<image>` on the baseline at x = 0, and how wide they are.
fn picture(emojis: &str, size: f32) -> (String, f32) {
    // 600 dpi on an A6 card, 300 on A4.
    const PX_PER_MM: f32 = 24.0;
    let (up, h) = (size * 1.05, size * 1.4);
    let text = format!("<text y=\"{up}\" font-size=\"{size}\">{emojis}</text>");
    let draw = || {
        let tree = tree("Noto Color Emoji", 100.0, h, &text)?;
        let w = advance(&tree);
        // The card is 91 mm wide; nothing past that is seen, so the picture stays small.
        let px = |mm: f32| (mm.min(100.0) * PX_PER_MM).ceil() as u32;
        let mut map = resvg::tiny_skia::Pixmap::new(px(w), px(h))?;
        let scale = usvg::Transform::from_scale(PX_PER_MM, PX_PER_MM);
        resvg::render(&tree, scale, &mut map.as_mut());
        let png = Base64::encode_to_string(map.encode_png().ok()?).ok()?;
        let image = format!(
            "<image y=\"-{up}\" width=\"{}\" height=\"{}\" href=\"data:image/png;base64,{png}\"/>",
            map.width() as f32 / PX_PER_MM,
            map.height() as f32 / PX_PER_MM,
        );
        Some((image, w))
    };
    draw().unwrap_or_default()
}

fn tree(family: &str, w: f32, h: f32, body: &str) -> Option<usvg::Tree> {
    let svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" \
         font-family=\"{family}\">{body}</svg>"
    );
    usvg::Tree::from_str(&svg, &options()).ok()
}

/// How far the tree's one line of text reaches.
fn advance(t: &usvg::Tree) -> f32 {
    match t.root().children().first() {
        Some(usvg::Node::Text(t)) => t.bounding_box().width(),
        _ => 0.0,
    }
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

/// Wraps to at most `lines` lines (the last one gets "…"). Keeps the text's own line breaks
/// and evens out each paragraph (no lone last word).
fn wrap(text: &str, width: usize, lines: usize) -> Vec<String> {
    let mut out: Vec<String> = text.lines().flat_map(|p| paragraph(p, width)).collect();
    if out.len() > lines {
        out.truncate(lines);
        out[lines - 1].push('…');
    }
    out
}

fn paragraph(text: &str, width: usize) -> Vec<String> {
    let mut out = greedy(text, width);
    let n = out.len();
    for w in (1..width).rev() {
        let tighter = greedy(text, w);
        if n < 2 || tighter.len() > n {
            break;
        }
        out = tighter;
    }
    if out.is_empty() {
        out.push(String::new()); // a blank line
    }
    out
}

fn greedy(text: &str, width: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        match out.last_mut() {
            Some(l) if cols(l) + 1 + cols(word) <= width => {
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

/// Colour emoji for names and greetings on the PDF: Fraunces has none (OFL, Noto-LICENSE.txt).
const FONT_EMOJI: &[u8] = include_bytes!("../static/fonts/Noto-COLRv1.ttf");

static FONTS: LazyLock<Arc<usvg::fontdb::Database>> = LazyLock::new(|| {
    let mut db = usvg::fontdb::Database::new();
    for f in [FONT_REGULAR, FONT_ITALIC, FONT_SEMIBOLD, FONT_EMOJI] {
        db.load_font_source(usvg::fontdb::Source::Binary(Arc::new(f)));
    }
    Arc::new(db)
});

fn options() -> usvg::Options<'static> {
    usvg::Options {
        fontdb: FONTS.clone(),
        // Millimetres become PDF points here. svg2pdf's own dpi option does not reach
        // gradients and patterns: they came out a third too big, gold as one flat colour.
        dpi: 72.0,
        ..Default::default()
    }
}

pub fn card_pdf(c: &Card) -> Result<Vec<u8>, String> {
    let tree = usvg::Tree::from_str(&draw(c, true), &options()).map_err(|e| e.to_string())?;
    let pdf = svg2pdf::to_pdf(&tree, Default::default(), Default::default())
        .map_err(|e| e.to_string())?;
    Ok(print_actual_size(pdf))
}

/// Appends an incremental update that asks viewers not to scale when printing
/// (`/PrintScaling /None`), so an A6 card comes out of an A4 printer at 10,5 × 14,8 cm.
/// Print dialogs that insist on "fit to page" still win; the card page says so.
fn print_actual_size(mut pdf: Vec<u8>) -> Vec<u8> {
    let text = String::from_utf8_lossy(&pdf).into_owned();
    let after = |key: &str| -> Option<String> {
        let i = text.rfind(key)? + key.len();
        Some(
            text[i..]
                .trim_start()
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect(),
        )
    };
    let (Some(root), Some(size), Some(prev)) = (after("/Root"), after("/Size"), after("startxref"))
    else {
        return pdf;
    };
    let catalog = match text.find(&format!("{root} 0 obj")) {
        Some(i) => &text[i..],
        None => return pdf,
    };
    let Some(pages) = catalog.find("/Pages").map(|i| {
        catalog[i + 6..]
            .trim_start()
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect::<String>()
    }) else {
        return pdf;
    };
    let info = after("/Info")
        .filter(|s| !s.is_empty())
        .map(|i| format!(" /Info {i} 0 R"))
        .unwrap_or_default();
    let obj_at = pdf.len() + 1;
    let obj = format!(
        "\n{root} 0 obj\n<< /Type /Catalog /Pages {pages} 0 R /ViewerPreferences << /PrintScaling /None >> >>\nendobj\n"
    );
    let xref_at = obj_at - 1 + obj.len();
    let tail = format!(
        "xref\n{root} 1\n{obj_at:010} 00000 n \ntrailer\n<< /Size {size} /Root {root} 0 R{info} /Prev {prev} >>\nstartxref\n{xref_at}\n%%EOF\n"
    );
    pdf.extend_from_slice(obj.as_bytes());
    pdf.extend_from_slice(tail.as_bytes());
    pdf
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
        assert_eq!(
            wrap("Kjære Ola!\r\n\r\nGod jul", 40, 4),
            ["Kjære Ola!", "", "God jul"]
        );
        assert_eq!(wrap("🎉 🎉 🎉", 7, 3), ["🎉 🎉", "🎉"]);
        assert!(wrap("", 10, 3).is_empty());
    }

    #[test]
    fn every_card_renders_to_pdf() {
        for o in OCCASIONS {
            for p in PAPERS {
                let card = Card {
                    to: "Mormor & Ola <3",
                    from: "Kari",
                    message: Some("God jul! Kjøp deg noe fint, æøå."),
                    url: "https://pengegave.eu/g/abc",
                    occasion: o,
                    paper: p,
                    size: "a6",
                };
                let pdf = card_pdf(&card).unwrap_or_else(|e| panic!("{} {}: {e}", o.key, p.key));
                assert!(pdf.starts_with(b"%PDF"));
                // A6 is 105 × 148 mm = 297.6 × 419.5 pt, and it prints at that size.
                let text = String::from_utf8_lossy(&pdf);
                assert!(
                    text.contains("/MediaBox [0 0 297.6378 419.52756]"),
                    "{}",
                    o.key
                );
                assert!(text.contains("/PrintScaling /None") && text.ends_with("%%EOF\n"));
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
    fn emojis_become_pictures_between_the_text() {
        let card = Card {
            to: "Phillip 🎅🏽",
            from: "Pappa 👨‍👩‍👧",
            message: Some("God Jul 🎉 Vi er glad i deg!! ❤️\n1️⃣ 🇳🇴"),
            url: "https://pengegave.eu/g/abc",
            occasion: &OCCASIONS[0],
            paper: &PAPERS[0],
            size: "a6",
        };
        let svg = draw(&card, true);
        assert_eq!(svg.matches("<image ").count(), 6);
        fn letters(g: &usvg::Group, out: &mut String) {
            for n in g.children() {
                match n {
                    usvg::Node::Group(g) => letters(g, out),
                    usvg::Node::Text(t) => {
                        for g in t.layouted().iter().flat_map(|s| &s.positioned_glyphs) {
                            assert_ne!(g.id.0, 0, "no glyph for {:?}", g.text);
                            *out += &g.text;
                        }
                    }
                    _ => {}
                }
            }
        }
        let mut text = String::new();
        letters(
            usvg::Tree::from_str(&svg, &options()).unwrap().root(),
            &mut text,
        );
        for t in ["Phillip ", "God Jul ", " Vi er glad i deg!! ", "fra Pappa "] {
            assert!(text.contains(t), "{t:?} in {text:?}");
        }
        assert!(!draw(&card, false).contains("<image"));

        // One picture spans the skin tone, the joiners, the keycap and the flag.
        for one in ["🎅🏽", "👨‍👩‍👧", "❤️", "1️⃣", "🇳🇴"] {
            let (image, w) = picture(one, 10.0);
            assert!(image.contains("data:image/png"), "{one}");
            assert!((10.0..14.0).contains(&w), "{one} is {w} wide");
        }
        // Longer than the card: cut, not a huge picture.
        assert!(picture(&"🎉".repeat(500), 4.4).0.len() < 2_000_000);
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
