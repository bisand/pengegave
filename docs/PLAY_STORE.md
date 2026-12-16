# Google Play Console

What to fill in for the Android app (`eu.pengegave.app`). The answers match
`docs/APP_STORE.md` and `/personvern` (`PRIVACY` in `src/app.rs`): if the app starts storing
something new, update all three.

## App

| Field | Value |
|---|---|
| Package name | `eu.pengegave.app` (`native/tauri.android.conf.json`; cannot change after the first upload) |
| App name | Pengegave |
| Default language | Norwegian Bokmål (nb-NO) |
| App or game | App |
| Free or paid | Free |
| Category | Lifestyle |
| Privacy policy | https://pengegave.eu/personvern |
| Contact website | https://pengegave.eu/hjelp |

Store text: the same as "Store text" in `docs/APP_STORE.md`. Play has fewer fields:

| Play field | Limit | Take from App Store |
|---|---|---|
| App name | 30 | Name |
| Short description | 80 | Subtitle, or: "Gi penger som en ekte gave, med QR-kode og gavepapir." (55) |
| Full description | 4000 | Description, unchanged |

No keywords field on Play; the description carries them. Do not use "Vipps" in the title or
short description (Play metadata policy: no other companies' trademarks).

## Data safety

**Does your app collect or share any of the required user data types?** Yes.
**Is all of the user data collected by your app encrypted in transit?** Yes (HTTPS only).
**Do you provide a way for users to request that their data is deleted?** Yes: Innstillinger →
«Slett kontoen» in the app, and on the web at https://pengegave.eu/app/innstillinger (Play
requires a web link for account deletion; enter https://pengegave.eu/hjelp, which explains it).

**Shared with third parties:** none. The mail service (postbud) and Firebase Cloud Messaging
are service providers acting for us, which Play does not count as sharing. The Firebase
Messaging SDK is the only third-party SDK; it handles the push token and the Firebase
installation ID, both covered by "Device or other IDs".

Every type below: **collected**, **not shared**, **not processed ephemerally**, purpose **App
functionality** only (email also **Account management**).

| Play category | Data type | Required? | Why |
|---|---|---|---|
| Personal info | Name | Optional | The "fra" name a giver writes on a gift. |
| Personal info | Email address | Optional | Login and gift cards by email. The server stores only an HMAC; postbud deletes the message and the address after 30 days. |
| App activity | Other user-generated content | Required | The recipient's name, the greeting, the amount and the gift paper. |
| Device or other IDs | Device or other IDs | Required | The random device key and the account it belongs to, and the FCM push token once notifications are on. |

**Not collected:** Location, Financial info (no payment, card or bank data; money moves in
Vipps, outside the app), Health and fitness, Messages, Photos and videos (the QR scanner reads
the camera on the phone and sends nothing), Audio, Files and docs, Calendar, Contacts, App
info and performance (no crash reporting, no analytics), Web browsing, other App activity.

## Content and policy forms

- **Content rating** (IARC questionnaire): no violence, sexual content, gambling, user-to-user
  chat or location sharing → expect PEGI 3 / Everyone. "Does the app let users exchange
  money?" No: it never moves money.
- **Target audience:** 18+ (the giver handles money; the recipient needs no app). Not
  designed for children.
- **Ads:** No ads.
- **Financial features** declaration: "My app doesn't provide any financial features" (it
  does not transfer money; the giver uses a separate payment app).
- **Government app:** No. **News app:** No. **Health:** No.
- **App access:** everything works without login; no test account needed. Instructions as in
  "Notes for the reviewer" in `docs/APP_STORE.md`.

## Signing

Use **Play App Signing** (required for new apps): Google holds the app signing key, we keep an
**upload key**.

```sh
keytool -genkeypair -v -keystore ~/pengegave-upload.jks -alias upload \
  -keyalg RSA -keysize 4096 -validity 10000
```

The upload key is `~/pengegave-upload.jks` (alias `upload`, made 2026-12-11, SHA-256
`AF:D6:D3:F5:B0:6C:2B:EF:CA:D8:F5:89:B9:15:6C:C7:E7:CB:F7:5F:74:73:89:45:34:93:7F:32:A2:68:9B:65`).
Its password is in `native/gen/android/keystore.properties`, which `.gitignore` keeps out of the
repo (`*.jks` must never be committed either):

```text
storeFile=/Users/<you>/pengegave-upload.jks
keyAlias=upload
password=<store and key password>
```

`app/build.gradle.kts` signs release builds with it when the file exists; without it they come
out unsigned. Losing the upload key is recoverable (Play Console → App integrity → request an
upload key reset), losing the app signing key is not, which is why Google holds that one.

**App Links need both fingerprints.** After the first upload, Play Console → Test and release →
App integrity → App signing shows the SHA-256 of the app signing key (what phones see) and of
the upload key. Set both, comma-separated, on the server:

```text
ANDROID_CERT_SHA256=AA:BB:...,CC:DD:...
```

Add the debug key's fingerprint too while testing debug builds on a phone
(`keytool -list -v -keystore ~/.android/debug.keystore -storepass android`). Unset, the server
answers 404 on `/.well-known/assetlinks.json` and gift links open in the browser instead.
Check with Google's tester: `https://digitalassetlinks.googleapis.com/v1/statements:list?source.web.site=https://pengegave.eu&relation=delegate_permission/common.handle_all_urls`,
and on a phone with `adb shell pm get-app-links eu.pengegave.app`.

## SDK levels

| Setting | Value | Where |
|---|---|---|
| `targetSdk` | 37 (what Tauri generates; above Play's minimum, check Play Console for the current one) | `native/gen/android/app/build.gradle.kts` |
| `compileSdk` | 37 | same |
| `minSdk` | 24 (Tauri's default, Android 7.0) | `bundle.android.minSdkVersion` in `tauri.conf.json` |
| `versionCode` | from `version` (`MAJOR*1000000 + MINOR*1000 + PATCH`), or `bundle.android.versionCode` | `tauri.conf.json` |

Every upload needs a higher `versionCode` than the last.

## Build

```sh
cd native
cargo tauri android build --aab                    # all four ABIs, release .aab
cargo tauri android build --aab --target aarch64 --target armv7   # phones only
```

The `.aab` lands in `gen/android/app/build/outputs/bundle/universalRelease/`.

## Checklist before the first release

- [ ] Google Play developer account (organization account needs a D-U-N-S number; personal
      accounts must run a closed test with 12 testers for 14 days before production).
- [x] Firebase project, `google-services.json` committed, `fcm` secret on the server (see
      "Push on Android" in `native/README.md`); then a real push from an opened gift.
- [x] Upload key made, signing wired into Gradle.
- [ ] `ANDROID_CERT_SHA256` set in `deploy/app.yaml` (after the first upload).
- [ ] Real-device test: scan a gift with the in-app scanner, open a gift link from another app
      (App Link), tap «Send … i Vipps» with Vipps installed.
- [x] Screenshots: `docs/google-play/01-gave.png` … `05-oversikt.png` (1080×1920), feature
      graphic `docs/google-play/feature-graphic.png` (1024×500); 512×512 icon `static/ikon-512.png`.
- [ ] Data safety, content rating, target audience, ads, financial features (above).
- [ ] Countries: Norway only (Vipps is Norwegian; the UI is Norwegian only).
