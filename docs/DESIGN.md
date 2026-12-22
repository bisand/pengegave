# Design: giver app

The giver app (`/app`, later the iOS and Android shells) has one job that matters:
when a gift is opened, get the giver from the push to "money sent" without thinking.
Many givers are grandparents on a phone. Large type, high contrast and one obvious
next step beat everything else.

The recipient page (`/g/{token}`) is the show: themed, animated, the gift's own paper.
The giver app is the quiet side of the same gift. It borrows only one thing from the
show, the gift's wrapping paper, so each gift is recognisable at a glance.

## The desk

The app is a desk with post on it, not a list. One shape carries every gift on every
screen: the **envelope**, cream paper (`#fffdf8`, the printed card's colour) with the
gift's wrapping paper as a strip along its top and a dashed stamp. A list row is a small
envelope, a waiting gift on the home screen is a whole one with the amount and a button,
the gift page opens with one, and the first-run illustration is two of them on a pile.
Status is never a coloured pill: the home headline is a sentence that changes with the
state ("Én gave venter på deg", "Alt er sendt. Godt jobbet."), the gift page has a
timeline (laget, åpnet, pengene sendt) and the row's second line says it in words.

Colour is nearly absent. The page is cream (`papir` theme: ink `#141311` on `#f3efe6`,
one deep green `#0f5c45` for the single primary button per screen); the only colour is
the gift's own paper. Dark mode is the same desk in the evening (`kveld`: cream ink
`#ece7dc` on a warm near-black `#191815`, a light green button) with the envelopes still cream. The
other listed daisyUI themes still work, but the envelope stays cream in all of them.

### The opened gift

The one screen a push lands on is the celebration: `body.fest papir-{key}` puts the gift's
paper full-bleed behind a dim overlay, the envelope floats on it with a shadow, and the
button says the amount: "Send 2 500 kr i Vipps". The WASM client copies the amount in the
tap, so there is nothing to remember; without it the hint says to type it. The opening
plays once per gift per device (`localStorage`, so coming back from Vipps does not replay
it): the envelope slides up and lands, the strip tears away, the amount pops and confetti
falls, about 1.5 s, with three haptic taps in step (light, medium, success) through
`client/src/haptics.rs`: the Vibration API in browsers, and in the iOS app a navigation
to `/app/haptikk?m=…` that the shell catches and turns into UIKit feedback, like
"Slå på varsler". `prefers-reduced-motion` skips the whole opening.

## Tokens and themes

The app's colours come from daisyUI's themes (MIT): only the colour values, converted from
oklch to hex in `design::THEMES`. No Tailwind, no daisyUI classes, no build step.
`design::theme_css()` writes them out as this app's tokens. "Som telefonen" wears
`papir` in light and `kveld` in dark; Innstillinger → Fargetema pins any listed theme per
device (cookie `pg_utseende`, body class `farge-{key}`).

| Token | daisyUI colour | Use |
|---|---|---|
| `--blekk` | base-content | Text, focus ring, selected pill |
| `--papp` | base-200 | Page background, theme-color |
| `--lapp` | base-100 | Raised surfaces |
| `--band` / `--knapptekst` | primary / primary-content | Primary buttons, step numbers |
| `--sol` / `--pa-sol` | warning / warning-content | Warnings; the waiting gift says so in words, not colour |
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

The recipient page is the show, in CSS only, on the occasion's colour. Waiting: "En gave
til" and the name, the box hops now and then, stars twinkle, and below it a real button,
"Åpne gaven": the box is tappable too, but nobody should have to guess that. Opened, one
sequence of about four seconds: the box shakes harder and harder and squashes, the lid
spins off, light and rotating rays pour out, confetti fountains up in two waves and rains
over the whole screen, and the card rises out of the box with a gold glint and the amount
pops. The card is the app's envelope: cream, the gift's paper as its strip, the
occasion's motif as the stamp, then name, amount, sender, greeting and one line on what
happens next ("Giveren har fått beskjed og sender pengene i Vipps", later "Pengene er
sendt"). `prefers-reduced-motion` skips all of it and shows the card at once.

## Layout

```
┌ app bar (safe-area top) ─────────────┐
│ ‹ Gavene dine                         │  back on every subpage
├───────────────────────────────────────┤
│ ▓▓▓▓▓▓ the gift's paper, dimmed ▓▓▓▓ │  opened gift: full-bleed
│ ▓ ┌─▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀─┐ ▓▓▓▓ │  envelope, strip in the paper
│ ▓ │ Til                   ┆▪┆│ ▓▓▓▓ │  stamp
│ ▓ │ Phillip                   │ ▓▓▓▓ │
│ ▓ │ fra Ola og Kari · Konf.   │ ▓▓▓▓ │
│ ▓ │ 2 500 kr                  │ ▓▓▓▓ │  the amount, largest type on the page
│ ▓ └───────────────────────────┘ ▓▓▓▓ │
│ ● Laget 3. mai                        │  timeline
│ ● Åpnet i dag                         │
│ ○ Pengene sendt                       │
│ [ Send 2 500 kr i Vipps ]             │  one primary button
│ Beløpet kopieres når du trykker       │
│ ( Pengene er sendt )                  │
└ safe-area bottom ─────────────────────┘
```

Home: headline sentence, the waiting gifts as whole envelopes, then "Ikke åpnet ennå" and
"Sendt" as envelope rows, a floating "+" for a new gift, and a bottom row of links
(Gaver du har fått, Innstillinger). Arkivet, avbrutte gaver and the account live in
Innstillinger. Left aligned, one column, max 480px. Touch targets at least 48px.

## Occasions and the printed card

`src/design.rs` is the one source for occasions (colours plus a motif), gift papers and
card sizes. The recipient page, the printed card and the app's choice swatches all read
from it, so a gift looks the same on paper and on screen. The printed card is the app's
envelope: cream on a white sheet with a 7 mm margin every home printer can keep (little
ink, nothing cut off), the gift's paper as the strip across the top, the occasion's motif
as the stamp, "Til" and the name left-aligned, the greeting in italics, then the QR code
and the sender. The same serif everywhere (Fraunces Soft, OFL, embedded and served from
`/fonts`). A new occasion is one line in
`OCCASIONS` plus a motif function; the card PDF test renders every occasion × paper. A new paper is one entry in
`PAPERS` plus its `.papir-*` rule in `src/page.rs`. The greeting keeps its line breaks, in
at most four lines (five in a smaller size). On screen emojis are the device's own; in the
PDF they are pictures drawn from Noto Color Emoji (OFL, embedded).

## Navigation

- Push tap opens the gift itself. If the app is already open, that window navigates
  there and reloads, never shows a stale page.
- Every page but the list has a back link in the app bar. Standalone PWAs and native
  shells have no browser back button.
- Gifts waiting for you are the whole envelopes at the top of the home screen.

## Native shells

Same server-rendered pages in a WebView; the tokens above map to the platform:
safe-area insets are honoured (`viewport-fit=cover`), dark mode follows the system,
and the app bar is a plain link a native navigation bar can replace.
