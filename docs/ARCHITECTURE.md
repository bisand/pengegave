# Pengegave – arkitektur

Pengegave er en budtjeneste, ikke en betalingstjeneste. QR-koden varsler giveren, og giveren vippser selv.

## Prinsipper

- **Ingen telefonnumre.** Giveren vet hvem gaven er til og velger mottakeren selv i Vipps. Systemet lagrer bare et navn giveren skriver, for eksempel «Mormor».
- **Ingen penger gjennom systemet.** Ingen betalingslisens, ingen Vipps-avtale og ingen avregning. Beløpet er bare tekst i et varsel.
- **Kontoer uten persondata.** Giverens enhet får en hemmelig nøkkel og en anonym konto ved første bruk. Vil man se gavene på flere enheter, logger man inn med e-post og en engangskode. Vi lagrer bare en HMAC av adressen, ikke selve adressen.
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
```

Bare steg 6 skjer i Vipps, og det gjør giveren selv. Steg 3 er fysisk: QR-koden ligger i pakken.

## Komponenter

Alt skrives i Rust. Det eneste unntaket er service workeren, siden nettleseren krever JavaScript der.

| Del | Valg | Status |
| --- | --- | --- |
| API | Rust, axum 0.8, tilstandsløs | Ferdig (`src/api.rs`) |
| Database | PostgreSQL via `sqlx` (CloudNativePG i drift) | Ferdig (`migrations/`) |
| Mottakerside | Server-rendret HTML på `/g/{token}`, ett CSS-ark, ingen JS; åpning med CSS-animasjon og en syntetisert lyd | Ferdig (`src/page.rs`) |
| Giver-app | PWA på `/app`: server-rendrede sider og vanlige skjema; Rust/WASM (`client/`) for varsel-knappen og tilbakemelding på tregt nett og uten nett (skjema sendes med fetch, så siden blir stående hvis nettet faller ut; også på gavesiden) | Ferdig (`src/app.rs`) |
| Varsler | Web Push med VAPID (`web-push` for kryptering, `reqwest`/rustls for sending) | Ferdig (`src/notify.rs`) |
| QR | crate `qrcode`, SVG | Ferdig |
| Service worker | `static/sw.js`, ca. 50 linjer JS: viser varselet, åpner gaven ved trykk, viser en egen «Du er uten nett»-side når en side ikke kan lastes | Ferdig |
| Native apper | iOS og Android rundt samme web-UI (Tauri 2), native push | iOS-skall i `native/` (QR-skanning, Universal Links, APNs-push); Android-skall (QR-skanning, App Links, FCM-push) |
| Drift | Statisk musl-binær i scratch-image, Hetzner-klyngen (k3s, Flux) | Manifester i `deploy/`, ikke rullet ut |

## Skalering

Appen holder ingen tilstand. Alle replikaer kan svare på alle kall. Kubernetes kjører tre replikaer og skalerer selv opp til seks når det er travelt (`HorizontalPodAutoscaler` i `deploy/app.yaml`); hver replika bruker høyst `DB_MAX_CONNECTIONS` (standard 10) tilkoblinger. Mottakersiden er én HTML-side på ca. 2 kB pluss et CSS-ark og en lydfil som caches.

På iPhone kommer Web Push bare når PWA-en er lagt til på Hjem-skjermen (iOS 16.4 og nyere).

## API

Giverens kall krever `Authorization: Bearer <device_id>.<secret>`. Mottakerens kall er åpne og bruker bare gave-tokenet.

| Metode og sti | Hvem | Gjør |
| --- | --- | --- |
| `POST /api/devices` | Giver | Oppretter en enhet og returnerer bearer-nøkkelen (vises bare én gang) |
| `PUT /api/devices/me/push` | Giver | Lagrer eller fornyer Web Push-abonnementet |
| `GET /api/push/key` | Giver | VAPID-nøkkelen til `pushManager.subscribe` |
| `POST /api/login` | Giver | Sender en kode på åtte tegn til e-posten |
| `POST /api/login/verify` | Giver | Sjekker koden og kobler enheten til kontoen |
| `POST /api/logout` | Giver | Gir enheten en ny anonym konto |
| `POST /api/gifts` | Giver | Lager en gave (med `spleis` for å la andre bli med) |
| `GET /api/gifts` | Giver | Gaver enheten har laget eller blitt med i |
| `GET /api/gifts/{id}` | Giver | Én gave, slik denne giveren ser den |
| `GET /api/gifts/{id}/qr.svg` | Arrangør | QR-koden for utskrift |
| `POST /api/gifts/{id}/sent` | Giver | Markerer egen andel som vippset |
| `DELETE /api/gifts/{id}` | Arrangør | Avbryter gaven |
| `GET /api/join/{join_token}` | Alle | Hvem gaven er til, arrangør, min/maks, frist; ingen beløp |
| `POST /api/join/{join_token}` | Giver | Blir med i spleisen med navn og beløp |
| `GET /api/g/{token}` | Mottaker | Tema, innpakning og status; beløp, givere og melding først etter åpning |
| `POST /api/g/{token}/open` | Mottaker | Åpner gaven; første kall varsler alle givere, senere kall gjør ingenting |
| `GET /g/{token}`, `POST /g/{token}/open` | Mottaker | Nettsiden QR-koden åpner |

## Giver-appen

- **Enhet:** Første innsending lager en enhet og lagrer nøkkelen i en HttpOnly-cookie (`SameSite=Lax`, to år). JSON-API-et godtar både cookien og `Authorization: Bearer`, så service workeren og native apper bruker samme API.
- **Sider:** `/app` (dine gaver), `/app/ny`, `/app/gave/{id}` (QR, lenker, Vipps, «Jeg har sendt»), `/app/join/{join_token}`.
- **Varsler:** Knappen spør om tillatelse i selve trykket (Safari krever det), abonnerer med VAPID-nøkkelen og sender abonnementet til `PUT /api/devices/me/push`. Service workeren henter detaljene med cookien og viser «Mormor har åpnet gaven» og «Trykk for å sende 500 kr.» (i spleis: «Din del er 500 kr av 1 500 kr …»). iOS- og Android-appen får den faste teksten «Gaven din er åpnet», siden APNs- og FCM-meldingen ikke bærer noe personlig.
- **Mottatt:** Den som åpner en gave, får den: `POST /g/{token}/open` lager en enhet om nettleseren ikke har en, og den første åpningen setter `gift.recipient_account_id`. Fanen Mottatt viser gavene kontoen har åpnet, med lenke til `/g/{token}`. Etter åpningen viser `/g/{token}` og `GET /api/g/{token}` gaven bare til mottakeren og giverne; andre får 409 og «Gaven er allerede åpnet». Gaver åpnet før dette ble innført, har ingen mottaker og er åpne for lenken. Giverne ser aldri hvem som åpnet. Mottakersiden har «Gavene dine» øverst og «Ferdig» under en åpnet gave, og i iOS-appen går sveip fra venstre kant tilbake, så en gave aldri er en blindvei.
- **Hyller:** Listen har fire faner: Aktive, Arkiv, Avbrutt og Mottatt. Arkivet gjelder hver giver for seg (`contribution.archived_at`); bare sendte gaver kan arkiveres, og bare arkiverte eller avbrutte kan slettes. En arrangør som sletter en avbrutt gave, sletter den helt. Sendte gaver flyttes til arkivet av seg selv `account.archive_after_days` dager etter sending (30 som standard, tomt = aldri), innstilt på `/app/innstillinger`.
- **Gavekort:** `/app/gave/{id}/kort` viser et kort å skrive ut med mottakerens navn, hilsenen, QR-koden og motivet for anledningen. Arrangøren kan endre navnene, hilsenen, anledningen og gavepapiret så lenge gaven ikke er åpnet; det gjelder også mottakersiden. Størrelsen er A6, A5 eller A4. `kort.pdf` lager PDF-en på serveren. «Send på e-post» krever innlogging og sender bare til adressen man logget inn med, fordi vi ikke lagrer adresser: den skrives inn på nytt, og HMAC-en må stemme med kontoen.
- **iPhone:** Web Push virker bare når appen er lagt til på Hjem-skjermen, og den har egne cookies. Logg inn i hjem-skjerm-appen med samme e-post, så kommer gavene fra Safari med.

## Innlogging

- **Konto:** Gaver og andeler eies av en konto, og enheter hører til en konto. Varsler går til alle enhetene på kontoen.
- **Kode:** `POST /api/login` sender en kode på åtte tegn (Crockford base32, «ABCD-1234») via postbud (klyngens e-posttjeneste). Koden gjelder i 15 minutter og tåler fem feil forsøk. Små bokstaver, mellomrom og bindestrek godtas, og O, I og L leses som 0 og 1.
- **Grenser mot misbruk:** Én kode per enhet i minuttet, ti koder i timen til samme e-postadresse (så ingen kan fylle en innboks), og 60 i støt, så én hvert sjette sekund, per IP-adresse. Takten er lav fordi postbud sender én e-post i sekundet til hver leverandør og deles med andre systemer. Feil gjetting sperrer aldri en adresse: den kunne en fremmed brukt til å stenge eieren ute. I stedet er koden så sterk (32^8 ≈ 10^12 muligheter, fem forsøk per kode) at gjetting ikke nytter, og hvert forsøk koster angriperen en e-post som havner hos offeret.
- **Adressen:** Den brukes bare til å sende koden. Databasen har `HMAC-SHA256(EMAIL_HASH_KEY, adresse)`, som finner kontoen igjen, men ikke kan gjøres om til en adresse. Derfor kan vi heller ikke sende e-post senere uten at brukeren skriver adressen på nytt.
- **Sammenslåing:** En anonym enhet som logger inn, tar med seg gavene sine inn i kontoen. En enhet som allerede er logget inn på en annen adresse, bytter konto uten å ta med noe.
- **Utlogging:** Enheten får en ny anonym konto, og gavene blir værende på e-postkontoen.

## Spleis

En gave har én arrangør og én eller flere givere. En vanlig gave er en spleis med én giver.

1. Arrangøren lager gaven med sitt eget beløp og eventuelt `spleis: {min_nok, max_nok, deadline}`, og får en `join_url` å dele.
2. Andre blir med med navn og beløp innenfor min/maks, til fristen er ute eller gaven er åpnet.
3. Hver giver ser bare sitt eget beløp og antall givere. Ingen ser andres andel, heller ikke arrangøren.
4. Når mottakeren åpner, får alle givere push, og alle ser totalen. Mottakeren ser totalen og alle navnene.
5. Hver giver vippser sin andel selv og markerer den som sendt. Gaven blir `sent` når alle andeler er sendt. I en spleis kan ingen markere før gaven er åpnet, siden totalen først da er endelig.

Bare arrangøren får mottakerens QR-kode, så ingen andre kan åpne gaven på mottakerens vegne.

Varselet inneholder bare `gift_id`. Service workeren åpner `/app/gift/{id}`, og appen henter detaljene der.

## Adminsidene

`src/admin.rs` viser alle brukere og gaver og lar en administrator rette, avbryte og slette dem. Sidene har
sin egen port (`ADMIN_ADDR`), er server-rendret og har ingen JavaScript; CSP-en tillater ingen skript.

Fire låser, hver for seg:

1. **Egen port.** Den offentlige appen har ingen rute til adminsidene, og den offentlige `Service` kjenner ikke porten.
2. **Bare tailnettet.** `deploy/admin.yaml` lager en Tailscale-Ingress, og en NetworkPolicy slipper bare inn proxyen dens.
3. **Kjent person.** Proxyen setter `Tailscale-User-Login` (og fjerner den fra klienter). Bare de som står i
   `ADMIN_TAILNET_USERS`, slipper forbi; maskiner har ingen bruker og stoppes. Uten listen starter sidene bare på localhost.
4. **Kode på e-post.** Bare en konto med `is_admin` får kode. Svaret er likt for alle adresser. Koden tåler fem forsøk, og økten varer
   i 12 timer, eller 30 minutter uten bruk.

- **Skjema:** Alt som endrer noe, krever `Sec-Fetch-Site: same-origin`. `SameSite` holder ikke alene, for andre maskiner i tailnettet er samme «site».
- **Første administrator:** `ADMIN_EMAIL` blir administrator ved oppstart hvis det ikke finnes noen. Bare HMAC-en lagres. Flere legges til på brukersiden.
- **Samme regler:** Endringer på gaver går gjennom funksjonene i `api.rs`, så status går bare framover. Lenken som åpner gaven, vises ikke.
- **Logg:** Hver endring skrives til `admin_log` før den utføres, med id-er og tailnet-bruker, og slettes etter et år.
- **Sperring av brukere finnes ikke:** en sperret giver får en ny anonym konto ved neste besøk.

## Status

`created` → `opened` → `sent`, eller `created`/`opened` → `cancelled`. Overgangene er betingede `UPDATE ... WHERE status = $n`, så en dobbel skanning gir aldri to varsler. Å bli med i en spleis tar `FOR SHARE` på gaven, så ingen blir med i en gave som åpnes i samme øyeblikk. Andelen og gaven markeres som sendt i én transaksjon, og alt som endrer noe kjører ferdig selv om telefonen mister forbindelsen.

## Sikkerhet og personvern

- **Token:** 128 bit fra `OsRng`, base62 (22 tegn).
- **Engangsåpning:** `opened` settes atomisk. Giveren ser tidspunktet.
- **Låst til dato:** `unlock_at` håndheves på serveren.
- **Enhetsnøkkel:** 256 bit, lagres i IndexedDB hos giveren og bare som SHA-256 på serveren.
- **Rate limiting:** `tower-governor` per klient-IP. Gavesidene (`/g/*` og `/api/g/*`), innloggingssiden og sjekk av innloggingskode: 600 i støt, så 20 i sekundet, fordi mobilnett kan ha svært mange telefoner bak én adresse. Det som gjetter andre tokens, lager rader eller sender e-post (`/api/join/*`, `/app/join/*`, ny gave, kort): 60 i støt, så én i sekundet. Å be om innloggingskode har sin egen grense (se Innlogging). IP-en kommer fra `X-Forwarded-For`, som Traefik setter selv og ikke tar imot fra klienter; uten proxy foran kan den forfalskes. Telleren er per replika.
- **Mottakersiden:** Streng CSP (`default-src 'none'`), alt brukerinnhold HTML-escapet, ingen skript.
- **Innsyn:** Administratorer ser gaver med navn, hilsen og beløp (se Adminsidene). Det står i personvernerklæringen.
- **Persondata:** Bare navn giverne skriver og meldingen. Avbrutte gaver slettes etter 30 dager, gaver som aldri ble sendt etter ett år (`purge_after`). Sendte gaver beholdes i arkivet til hver giver sletter sin del; gaven forsvinner med den siste. Hver replika kjører slettejobben én gang i timen; den sletter også utløpte innloggingskoder. Et push-abonnement som push-tjenesten melder borte (404/410), fjernes fra enheten. «Slett kontoen» i Innstillinger sletter kontoen, gavene den har laget (med alle andeler), andelene den har i andres gaver og alle enhetene; gaver den har mottatt, mister bare koblingen til kontoen. Personvernerklæringen står på `/personvern`, hjelp på `/hjelp`, forklaringen på `/om`.
- **Navn:** «Vipps» brukes bare beskrivende, aldri i logo eller merkevare.

## Overgangen til Vipps

Vipps har ingen offentlig lenke som åpner «send penger» med mottaker eller beløp ferdig utfylt. Utviklerdokumentasjonen beskriver bare lenker for bedriftsbetaling, og fraråder å bygge `vipps://`-lenker selv. `vipps://send?phone=…&amount=…`, som tredjepartssider nevner, ble testet på iPhone 8. desember 2026: Vipps avviste den som en ukjent QR-kode. Siden lagrer heller ikke telefonnumre.

Giverens side har derfor én knapp, «Send 500 kr i Vipps», som åpner appen med `vipps://`
(udokumentert, men virker på iPhone). WASM-klienten legger tallet på utklippstavlen i selve
trykket; uten den sier hinten at giveren skriver beløpet selv. Giveren velger mottakeren og
limer inn beløpet, og kommer tilbake og trykker «Pengene er sendt».

## Åpne spørsmål

- Hva gjør giveren uten push? E-postvarsel krever at vi lagrer selve adressen, ikke bare HMAC-en.
- Lyden spilles med `autoplay` etter at mottakeren har trykket. Chrome tillater det som regel, Safari på iPhone ikke. Lyd på iPhone krever et lite WASM-skript som spiller lyden i selve trykket.
- Låste gaver viser ikke datoen de kan åpnes, fordi siden ikke har JS for lokal tid.
