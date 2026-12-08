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
| Identifiers | Device ID | The push address Apple gives the phone for notifications. Today only the web app stores one; the iOS app does once native push ships. Declared now so the label stays right. |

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
