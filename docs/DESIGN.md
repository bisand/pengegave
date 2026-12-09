# Design: giver app

The giver app (`/app`, later the iOS and Android shells) has one job that matters:
when a gift is opened, get the giver from the push to "money sent" without thinking.
Many givers are grandparents on a phone. Large type, high contrast and one obvious
next step beat everything else.

The recipient page (`/g/{token}`) is the show: themed, animated, the gift's own paper.
The giver app is the quiet side of the same gift. It borrows only one thing from the
show, the gift's wrapping paper, so each gift is recognisable at a glance.

## Tokens and themes

The app's colours come from daisyUI's themes (MIT): only the colour values, converted from
oklch to hex in `design::THEMES`. No Tailwind, no daisyUI classes, no build step.
`design::theme_css()` writes them out as this app's tokens. "Som telefonen" wears
`emerald` in light and `dim` in dark; Innstillinger → Fargetema pins any listed theme per
device (cookie `pg_utseende`, body class `farge-{key}`).

| Token | daisyUI colour | Use |
|---|---|---|
| `--blekk` | base-content | Text, focus ring, selected pill |
| `--papp` | base-200 | Page background, theme-color |
| `--lapp` | base-100 | Raised surfaces |
| `--band` / `--knapptekst` | primary / primary-content | Primary buttons, step numbers |
| `--sol` / `--pa-sol` | warning / warning-content | "Åpnet! Send pengene": pill, list row, the header's ribbon |
| `--gronn` / `--pa-gronn` | success / success-content | Sent, confirmations |
| `--fare` / `--pa-fare` | error / error-content | Destructive buttons, error boxes |
| `--natt` / `--pa-natt` | neutral / neutral-content | The home header |
| `--dempet` | base-content mixed toward base-100 | Secondary text, placeholders (≥ 4.5:1) |
| `--kant` | base-content mixed toward base-100 | Input and secondary button borders (≥ 3:1) |

A theme is listed only if every pair above passes WCAG 2.2 AA (4.5:1 for text on both
`--papp` and `--lapp`, and for each fill with its content colour). 20 of daisyUI 5.8's 35
themes pass; the rest (dark, cupcake, bumblebee, corporate, retro, valentine, garden,
pastel, black, autumn, business, winter, caramellatte, abyss, silk) are left out. Status
colours are always a fill with its content colour, never coloured text on the page, and
never the only signal: a waiting gift also sorts first and says so in bold.

The one loud element is the home screen's header: a night-coloured box lid seen from
above with one ribbon and a flat bow in the theme's warning colour, "Gavene dine" and how many gifts wait.
One ribbon, never a cross: a cross on a coloured field reads as a flag.

Focus is one 3px ring in the text colour on every page, the gift page included.
Text sizes are in rem so the reader's own text size setting applies. Touch targets are
at least 44px.

Type: Fraunces 72pt Soft (OFL, `static/fonts/`), a warm, softly rounded serif, for
headings, names on tags and amounts; it is also the printed card's and the recipient
page's face, so app, card and unwrapping read as one gift. `system-ui` for running text
and buttons. Scale from 17px: 14 / 17 / 20 / 34 / 48. Amounts use tabular lining figures.

Radii follow hierarchy, not one value: 20px for the gift tag and the home header,
14px for buttons and inputs, 999px for status pills.

## The unwrapping

The recipient page is the show, in CSS only. Waiting: the box hops now and then, stars
twinkle. Opened, one sequence of about four seconds: the box shakes harder and harder and
squashes, the lid spins off, light and rotating rays pour out, confetti fountains up in two
waves and rains over the whole screen, the card rises out of the box with a gold glint and
the amount pops. `prefers-reduced-motion` skips all of it and shows the card at once.

## Layout

```
┌ app bar (safe-area top) ─────────────┐
│ ‹ Gavene dine                         │  back on every subpage
├───────────────────────────────────────┤
│ ▓▓▓▓ the gift's wrapping paper ▓▓▓▓▓ │  gift tag: the one memorable element
│ ▓  ┌ tag ───────────────────┐  ▓▓▓▓▓ │
│ ▓  │ Til Phillip             │       │
│ ▓  │ fra Ola og Kari         │       │
│ ▓  └─────────────────────────┘       │
│ ● Åpnet – send pengene                │  status pill (gold when waiting)
│ 2 500 kr                              │  the amount, largest type on the page
│ 1  Kopier beløpet         [Kopier]    │  a real sequence, so numbered
│ 2  Åpne Vipps, send til Phillip       │
│ 3  [Jeg har sendt pengene]            │
│                                       │
│ Avbryt gaven (quiet, at the bottom)   │
└ safe-area bottom ─────────────────────┘
```

Left aligned, one column, max 480px. Touch targets at least 48px.

## Occasions and the printed card

`src/design.rs` is the one source for occasions (colours plus a motif), gift papers and
card sizes. The recipient page, the printed card and the app's choice swatches all read
from it, so a gift looks the same on paper and on screen: the same motif above
"Til {name}", the same paper on the box and on the card's top strip, the same serif
(Fraunces Soft, OFL, embedded and served from `/fonts`). A new occasion is one line in
`OCCASIONS` plus a motif function; the card PDF test renders every occasion × paper.

## Navigation

- Push tap opens the gift itself. If the app is already open, that window navigates
  there and reloads, never shows a stale page.
- Every page but the list has a back link in the app bar. Standalone PWAs and native
  shells have no browser back button.
- Gifts waiting for you sort first in the list and carry the ribbon marker.

## Native shells

Same server-rendered pages in a WebView; the tokens above map to the platform:
safe-area insets are honoured (`viewport-fit=cover`), dark mode follows the system,
and the app bar is a plain link a native navigation bar can replace.
