# Design: giver app

The giver app (`/app`, later the iOS and Android shells) has one job that matters:
when a gift is opened, get the giver from the push to "money sent" without thinking.
Many givers are grandparents on a phone. Large type, high contrast and one obvious
next step beat everything else.

The recipient page (`/g/{token}`) is the show: themed, animated, the gift's own paper.
The giver app is the quiet side of the same gift. It borrows only one thing from the
show, the gift's wrapping paper, so each gift is recognisable at a glance.

## Tokens

| Token | Light | Dark | Use |
|---|---|---|---|
| `--blekk` (ink) | `#1c2541` | `#eef1f8` | Text, primary buttons |
| `--papp` (card stock) | `#e8ecf3` | `#121829` | Page background |
| `--lapp` (gift tag) | `#ffffff` | `#1d2540` | Raised surfaces |
| `--band` (ribbon) | `#c8102e` | `#ff5a6e` | "Needs you" markers only |
| `--gronn` (done) | `#21785a` | `#5fd3a6` | Sent, confirmations |
| `--dempet` (muted) | `#56607a` | `#9aa4bf` | Secondary text |

Ribbon red is the only loud colour and means one thing: this gift is waiting for you.

Type is the platform's own, so the web app, iOS (SF) and Android (Roboto) feel native:
`ui-rounded` (SF Pro Rounded) for headings and amounts, `system-ui` for text.
Scale from 17px: 14 / 17 / 20 / 28 / 40. Amounts use tabular figures.

Radii follow hierarchy, not one value: 20px for the gift tag, 14px for buttons and
inputs, 999px for status pills.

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
(Libertinus Serif, OFL, embedded and served from `/fonts`). A new occasion is one line in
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
