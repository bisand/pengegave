# Design: giver app

The giver app (`/app`, later the iOS and Android shells) has one job that matters:
when a gift is opened, get the giver from the push to "money sent" without thinking.
Many givers are grandparents on a phone. Large type, high contrast and one obvious
next step beat everything else.

The recipient page (`/g/{token}`) is the show: themed, animated, the gift's own paper.
The giver app is the quiet side of the same gift. It borrows only one thing from the
show, the gift's wrapping paper, so each gift is recognisable at a glance.

## Tokens

A violet present on a neutral page: white gift tags, plum ink, a violet ribbon and
tangerine for the one state that needs the giver. Dark mode is a violet night. Bright
but grown-up: solid colours, no gradients or confetti. The page stays neutral on purpose:
a yellow page with a violet/blue field reads as a Swedish flag.

| Token | Light | Dark | Use |
|---|---|---|---|
| `--blekk` (ink) | `#2b1338` | `#fff6e0` | Text |
| `--papp` (page) | `#f6f4fa` | `#1a1230` | Page background, theme-color |
| `--lapp` (gift tag) | `#ffffff` | `#2a2048` | Raised surfaces |
| `--band` (ribbon) | `#5b2ee6` | `#a98bff` | Primary buttons, step numbers, the home present |
| `--knapptekst` | `#ffffff` | `#1a1230` | Text on violet |
| `--sol` (tangerine) | `#ff7a2f` | `#ff9a5a` | "Åpnet! Send pengene" and focus rings |
| `--gronn` (done) | `#0b7a5d` | `#3ddbb0` | Sent, confirmations |
| `--dempet` (muted) | `#6e5a78` | `#b8a9d9` | Secondary text |

The one loud element is the home screen's header: a violet present with a lid, one
gold ribbon and bow (fixed gold in both looks, like the gold gift icons), "Gavene dine" written on its gift tag with how many gifts wait.
One ribbon, never a cross: a cross on a coloured field reads as a flag.
Everything else stays calm so the tangerine "needs you" marker stands out.

Look: the phone's light/dark setting by default; Innstillinger → Utseende can pin
light or dark per device (cookie `pg_utseende`, `.utseende-lys` / `.utseende-mork`).

Type: Fraunces 72pt Soft (OFL, `static/fonts/`), a warm, softly rounded serif, for
headings, names on tags and amounts; it is also the printed card's and the recipient
page's face, so app, card and unwrapping read as one gift. `system-ui` for running text
and buttons. Scale from 17px: 14 / 17 / 20 / 34 / 48. Amounts use tabular lining figures.

Radii follow hierarchy, not one value: 20px for the gift tag and the home present,
14px for buttons and inputs, 999px for status pills.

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
│ ● Åpnet – send pengene                │  status pill (ribbon red when waiting)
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
