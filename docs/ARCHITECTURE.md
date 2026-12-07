# Pengegave – arkitektur

Pengegave er en budtjeneste, ikke en betalingstjeneste. QR-koden varsler giveren, og giveren vippser selv.

## Prinsipper

- **Ingen telefonnumre.** Giveren vet hvem gaven er til og velger mottakeren selv i Vipps. Systemet lagrer bare et navn giveren skriver, for eksempel «Mormor».
- **Ingen penger gjennom systemet.** Ingen betalingslisens, ingen Vipps-avtale og ingen avregning. Beløpet er bare tekst i et varsel.
- **Ingen kontoer.** Giverens enhet får en hemmelig nøkkel ved første bruk. Det er alt som trengs for å eie gaver og få varsler.
- **Misbruk koster lite.** Den som skanner en kode, kan bare utløse et varsel. Pengene går alltid til personen giveren selv velger i Vipps.

## Flyt

```mermaid
sequenceDiagram
    participant G as Giver (PWA)
    participant S as pengegave.eu
    participant M as Mottaker
    participant V as Vipps-appen
    G->>S: 1 Lag gave (Mormor, 500 kr)
    S->>G: 2 Token og QR-kode
    G-->>M: 3 QR-koden pakkes inn og gis bort
    M->>S: 4 Skanner og pakker opp
    S->>G: 5 Push: «Mormor åpnet gaven»
    G->>V: 6 Vippser 500 kr
    G->>S: 7 Markerer som sendt
    S->>M: 8 SSE: «Gaven er sendt!»
```

Bare steg 6 skjer i Vipps, og det gjør giveren selv. Steg 3 er fysisk: QR-koden ligger i pakken.

## Komponenter

Alt skrives i Rust. Det eneste unntaket er service workeren, siden nettleseren krever JavaScript der.

| Del | Valg | Status |
| --- | --- | --- |
| API | Rust, axum 0.8 | Ferdig (`src/api.rs`) |
| Database | SQLite (WAL) via `sqlx` | Ferdig (`migrations/`) |
| Giver-app | Leptos-PWA på `/app` | Ikke startet |
| Mottakerside | Leptos-rute `/g/{token}`, server-rendret | Ikke startet |
| Varsler | Web Push med VAPID (crate `web-push`) | Grensesnitt klart, `LogNotifier` i bruk |
| Sanntid | Server-Sent Events | Ferdig (`/api/g/{token}/events`) |
| QR | crate `qrcode`, SVG | Ferdig |
| Service worker | `sw.js`, ca. 30 linjer JS | Ikke startet |
| Drift | Én binær på en VPS i EØS, Caddy for TLS | Ikke startet |

På iPhone kommer Web Push bare når PWA-en er lagt til på Hjem-skjermen (iOS 16.4 og nyere).

## API

Giverens kall krever `Authorization: Bearer <device_id>.<secret>`. Mottakerens kall er åpne og bruker bare gave-tokenet.

| Metode og sti | Hvem | Gjør |
| --- | --- | --- |
| `POST /api/devices` | Giver | Oppretter en enhet og returnerer bearer-nøkkelen (vises bare én gang) |
| `PUT /api/devices/me/push` | Giver | Lagrer eller fornyer Web Push-abonnementet |
| `POST /api/gifts` | Giver | Lager en gave og returnerer token og URL |
| `GET /api/gifts` | Giver | Lister egne gaver med status |
| `GET /api/gifts/{id}` | Giver | Én gave |
| `GET /api/gifts/{id}/qr.svg` | Giver | QR-koden for utskrift |
| `POST /api/gifts/{id}/sent` | Giver | Markerer gaven som vippset |
| `DELETE /api/gifts/{id}` | Giver | Avbryter gaven |
| `GET /api/g/{token}` | Mottaker | Tema, melding, mottakernavn og status; innholdet skjules før `unlock_at` |
| `POST /api/g/{token}/open` | Mottaker | Åpner gaven; første kall sender varsel, senere kall gjør ingenting |
| `GET /api/g/{token}/events` | Mottaker | SSE-strøm med statusendringer |

Varselet inneholder bare `gift_id`. Service workeren åpner `/app/gift/{id}`, og appen henter detaljene der.

## Status

`created` → `opened` → `sent`, eller `created`/`opened` → `cancelled`. Overgangene er betingede `UPDATE ... WHERE status = ?`, så en dobbel skanning gir aldri to varsler.

## Sikkerhet og personvern

- **Token:** 128 bit fra `OsRng`, base62 (22 tegn).
- **Engangsåpning:** `opened` settes atomisk. Giveren ser tidspunktet.
- **Låst til dato:** `unlock_at` håndheves på serveren.
- **Enhetsnøkkel:** 256 bit, lagres i IndexedDB hos giveren og bare som SHA-256 på serveren.
- **Rate limiting:** `tower-governor` på de offentlige rutene (ikke lagt inn ennå).
- **Persondata:** Bare mottakernavn og melding. Slettes 30 dager etter `sent`, ellers etter ett år (`purge_after`; slettejobben er ikke laget ennå).
- **Navn:** «Vipps» brukes bare beskrivende, aldri i logo eller merkevare.

## Overgangen til Vipps

Overgangen er udokumentert og må testes. Knappen «Vippse 500 kr til Mormor»:

1. Kopierer beløpet til utklippstavlen.
2. Prøver å åpne Vipps med `vipps://`. Det er udokumentert, så det kan slutte å virke uten varsel.
3. Viser en reserveskjerm hvis appen ikke åpnes: «Åpne Vipps, velg Mormor, lim inn 500 kr», med en knapp for å markere gaven som sendt.

## Åpne spørsmål

- Skal beløpet vises for mottakeren, eller bare «Du har fått en pengegave»?
- Hva gjør giveren uten push? E-postvarsel krever at vi lagrer e-postadresser.
- Skal én QR-kode kunne ha flere givere (spleis)?
