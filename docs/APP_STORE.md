# App Store Connect

What to fill in for the iOS app (`eu.pengegave.ios`). Keep it in step with `/personvern`
(`PRIVACY` in `src/app.rs`): if the app starts storing something new, update both.

## URLs

| Field | Value |
|---|---|
| Privacy Policy URL | https://pengegave.eu/personvern |
| Support URL | https://pengegave.eu/hjelp |
| Marketing URL (optional) | https://pengegave.eu/om |

## App Privacy

**Do you or your third-party partners collect data from this app?** Yes.

**Tracking:** No. Nothing is used for tracking, nothing is shared with data brokers, and
there is no advertising, analytics or third-party SDK.

Every type below has the same answers: used for **App Functionality** only, **linked to
the user**, **not used for tracking**.

| Category | Data type | Why it is declared |
|---|---|---|
| Contact Info | Name | The "fra" name a giver writes on a gift. |
| Contact Info | Email Address | Login and gift cards by email. The app stores only an HMAC, but the mail service (postbud) deletes the message and the address after 30 days (postbud v0.21.0, per-tenant retention) and keeps bounced addresses only as a keyed hash. |
| User Content | Other User Content | The recipient's name, the greeting, the amount and the gift paper. |
| Identifiers | User ID | The random device key and the account it belongs to. |
| Identifiers | Device ID | The push address (APNs device token) Apple gives the phone for notifications, stored once the user turns notifications on. |

**Not collected (answer No):** Phone Number, Physical Address, Other Contact Info, Health
and Fitness, Financial Info (no payment, card or bank data; money moves in Vipps, outside
the app), Location, Sensitive Info, Contacts, Emails or Text Messages, Photos or Videos
(the QR scanner reads the camera on the phone and sends nothing), Audio, Gameplay
Content, Customer Support, Browsing History, Search History, Purchases, Usage Data,
Diagnostics, Other Data.

The resulting label: *Data Linked to You*: Contact Info, User Content, Identifiers.
*Data Used to Track You*: none.

## Account deletion

Guideline 5.1.1(v): Innstillinger → «Slett kontoen» deletes the account, its gifts and
every device logged in to it, inside the app.

The same answers are in the app's privacy manifest
(`native/gen/apple/pengegave-app_iOS/PrivacyInfo.xcprivacy`); change both together.

## App Review Information

**Sign-in required:** No. Everything can be tested without an account; login (email + code)
only syncs gifts between devices, so no demo account is needed.

**Notes for the reviewer** (paste into App Store Connect):

> Pengegave lets you give money as a gift wrapped in a QR code. The giver makes a gift in the
> app, prints or shows the QR code, and the recipient scans it to "unwrap" it. The giver then
> gets a push notification and sends the money themselves in the Vipps app. Pengegave never
> handles, holds or transfers money and has no payments or purchases; Vipps is a separate
> Norwegian person-to-person payment app.
>
> To test: tap «Lag en ny gave», fill in a name and an amount, and save. Tap «Slå på varsler»
> and allow notifications. Open the gift's link (shown under the QR code) in Safari on another
> device, or scan the QR code with another phone's camera, and tap to open the gift. The app
> gets a notification; tapping it opens the gift with the «Åpne Vipps» step.
>
> Native features: QR scanning with the camera («Skann QR-kode»), push notifications when a
> gift is opened, and Universal Links for gift links.

## Checklist before submitting

- [ ] APNs key created (Keys → Apple Push Notifications service) and the `apns` secret made
      (`deploy/kustomization.yaml`); Push Notifications capability on `eu.pengegave.ios`.
- [ ] Server with migration 0004 and the new client deployed before the build goes to review
      (the app loads pengegave.eu, so the reviewer sees the live server).
- [ ] Real-device test from TestFlight: turn on notifications, open a gift from another phone,
      tap the push.
- [ ] Screenshots: 6.9" iPhone (1320×2868) required; iPad only if iPad stays supported
      (the app is universal today, so App Store Connect asks for 13" iPad shots too).
- [ ] Description, keywords, promotional text, category (Lifestyle or Finance → pick Lifestyle:
      no money moves in the app), age rating questionnaire (all "None" → 4+).
- [ ] Copyright line, contact info for App Review (name, phone, email).
- [ ] Export compliance: answered in Info.plist (`ITSAppUsesNonExemptEncryption = false`).
- [ ] Availability: Norway (Vipps is Norwegian; the UI is Norwegian only).
