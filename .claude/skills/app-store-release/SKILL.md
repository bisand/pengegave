---
name: app-store-release
description: Make App Store screenshots, the product page header and iPhone Duo shots for Pengegave from the real iOS app, upload them to App Store Connect, and ship an iOS version (TestFlight upload, submit for review, pull and resubmit, release settings, production deploy pin). Use this whenever the user talks about App Store screenshots, store images, captions, the header or search-results art, iPad or iPhone Duo sizes, App Store Connect, TestFlight, submitting or releasing a version of the iOS app, or "what we did last time for the store", even if they do not say "App Store".
---

# App Store assets and releases for Pengegave

Pengegave's iOS app is a Tauri 2 shell around `https://pengegave.eu/app` (`native/`). Store
assets are captioned frames around **screenshots of the running app**, never of the web page in
a browser: the user rejected browser captures because they show Safari chrome or a layout the
app does not have. Everything here was worked out on a real release; the reasons are given so
you can adapt when something changes.

Bundled scripts (in `scripts/`, run from the repo root):

| Script | Does |
| --- | --- |
| `seed-demo.sh <server.log>` | Demo gifts on a local server, giver signed in as `demo@pengegave.test` |
| `screenshot-build.sh` | Throwaway simulator build pointed at the local server; reverts itself |
| `frame.py slides.json` | Captioned frames at App Store Connect's exact pixel sizes |
| `cap.mjs plan.json` | Headless Chrome screenshots over CDP (used by `frame.py`) |

## 1. Demo data on a local server

Real gifts in production must not show up in store art, and demo gifts must not be made in
production. Run the server locally (Postgres from CLAUDE.md; this machine has it on port
**55432**, not 5432):

```sh
cargo build --release
DATABASE_URL=postgres://pengegave:pengegave@localhost:55432/pengegave BASE_URL=http://127.0.0.1:3077 \
  LISTEN_ADDR=127.0.0.1:3077 EMAIL_HASH_KEY=local-screenshot-key-0123456789abcdef \
  ./target/release/pengegave > /tmp/pg-server.log 2>&1   # run in the background
.claude/skills/app-store-release/scripts/seed-demo.sh /tmp/pg-server.log
```

Without `POSTBUD_URL` the login code is only logged, which is how both the script and you (in
the simulator) get it: `grep -o 'code="[A-Z0-9-]*"'` on the log. A code belongs to the device
that asked for it, so the app must start its own login.

## 2. A throwaway app build

`native/src/lib.rs` hard-codes `BASE = "https://pengegave.eu"`. `screenshot-build.sh` points it
at `http://127.0.0.1:3077`, lets `PG_START` pick the first page, builds for the simulator and
restores the file. Check `git status` afterwards: that change must never be committed or shipped.

## 3. Capture in the simulator

Use the iOS simulator tool (`mcp__Claude_Code_iOS_Simulator__control`) with an explicit
`device` (another session may have changed the default). Per device:

```sh
U=<udid>   # xcrun simctl list devices available
xcrun simctl uninstall $U eu.pengegave.ios; xcrun simctl install $U <app path from the build>
xcrun simctl status_bar $U override --time 9:41 --batteryState charged --batteryLevel 100 --wifiBars 3
SIMCTL_CHILD_PG_START=/g/<token> xcrun simctl launch --terminate-running-process $U eu.pengegave.ios
```

- **Recipient screens first, on a fresh install** (no login): `/g/<Mormor token>` shows the wrapped
  gift; opening it shows the card. Then uninstall/install again for the giver.
- **Giver screens**: launch with `PG_START=/app/logg-inn`, tap the field, type
  `demo@pengegave.test`, press return, read the code from the log, type it, press return. Then
  relaunch with `/app`, `/app/gave/<id>` and `/app/gave/<id>/kort`. Dismiss the notification
  permission alert with "Don't Allow" and relaunch so it is not in the shot.
- Wait out animations (confetti, the box opening): about 7-9 s after launch.
- Save the tool's screenshots: each result names its PNG under the session's `tool-results/`
  folder, at the device's native pixel size. Copy it right away. `xcrun simctl io screenshot`
  failed on the Duo ("Invalid argument"), the tool's PNGs did not.

### iPhone Duo

The Duo is a book-style foldable. **Closed**: the outer screen is portrait, 466x678 pt
(1398x2034 px), hinge on the left, status bar in a column on the right with the camera hole top
right. **Unfolded**: the inner screen is **landscape**, 951x669 pt (2853x2007 px). Portrait
frames look like an iPad; that was the user's first complaint.

The app has a Duo feature (`client/src/duo.rs`): on a closed Duo a waiting gift says "Brett ut
telefonen for å åpne gaven", and unfolding opens it. Capture it as it happens: launch on the
gift with `set_posture closed`, screenshot, `set_posture open`, wait, screenshot. The user wants
the unfolded inner screen visible, so the first Duo slide shows both phones (see `closed` in
`frame.py`).

## 4. Frames

The five captions, in this order (Norwegian, short, the same on every device):

| name | title | sub | screen |
| --- | --- | --- | --- |
| 01-gave | Gi penger som en ekte gave | Pakket inn, med navn og hilsen (Duo: Brett ut telefonen, så åpner gaven seg) | wrapped gift (Duo: closed + opened) |
| 02-kort | Skriv ut et gavekort | QR-koden på kortet er selve gaven | card page |
| 03-apne | Mottakeren skanner og åpner | Ingen app trengs for å åpne gaven | opened gift (recipient) |
| 04-vipps | Du får beskjed når gaven åpnes | Så sender du pengene i Vipps | giver's gift page after opening |
| 05-oversikt | Alle gavene på ett sted | Og spleis med flere | giver's home |

Write a `slides.json` (format in the docstring of `frame.py`) with absolute screenshot paths and
run `python3 .claude/skills/app-store-release/scripts/frame.py slides.json`. It checks the output
size. Look at every frame before uploading (shrink with `sips -Z 800` and read the image).

| Slot in App Store Connect | Pixels | Device for the capture |
| --- | --- | --- |
| iPhone with Dynamic Island (medium display), **required**, used for all iPhones | 1206x2622 | make `iphone` (1320x2868) then `sips -z 2622 1206` |
| iPad 13" display | 2064x2752 | iPad Pro 13-inch simulator, device `ipad` |
| iPhone Duo | 2853x2007 landscape (portrait 2007x2853 also accepted) | iPhone Duo simulator, device `duo` |
| Header (Header and Search Results tab) | 3840x1646 (or 5244x2950) | device `header`, three iPhone screens |

The header is cropped hard on iPhone: keep the title and the three phones inside the middle
~60 % of the width, then check Apple's **Preview** on that tab before submitting.

Keep the finished files in `docs/app-store/` (`01-gave.png`, `iphone-6.3/`, `ipad-*.png`,
`duo-*.png`, `header.png`) and commit them on a branch.

## Google Play (Android emulator)

Same demo server and captions; devices `android` (1080x1920 frames from the Pixel 8 AVD
`pengegave`, 1080x2400) and `feature` (the 1024x500 feature graphic, `screens` like the header).
Files go in `docs/google-play/`. What differs from iOS:

- Build: `JAVA_HOME=/opt/homebrew/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home`, BASE in
  `native/src/lib.rs` set to `http://127.0.0.1:3077` (revert after; `git -C <repo>` in the trap,
  the build `cd`s into `native/`), `cargo tauri android build --debug --apk --target aarch64`.
- `adb reverse tcp:3077 tcp:3077` so the emulator reaches the local server.
- Links from outside (`am start -d`) are ignored for any host but pengegave.eu, so steer the
  debug WebView over CDP: `adb forward tcp:9333 localabstract:webview_devtools_remote_<pid>`,
  then `Page.navigate` / `Runtime.evaluate` (log in by filling the forms). Remove that forward
  before `frame.py`: `cap.mjs` uses port 9333 too.
- The shell sets its `app=android` cookie for pengegave.eu only; set it with
  `document.cookie` on 127.0.0.1, or the home page shows the browser's push hint.
- Clean status bar: `adb shell settings put global sysui_demo_allowed 1`, then the
  `com.android.systemui.demo` broadcasts (clock 0941, battery 100, mobile hide, notifications off).

## 5. Upload and release

Read `references/app-store-connect.md` before touching App Store Connect: it has the URLs, how
the Media Manager behaves, the review lock, TestFlight upload and the deploy pin.

The two things that cost a release slot when done wrong:

- **Screenshots and the header are locked while a version is Waiting for Review.** Changing them
  means "remove this version from review", which sends it to the back of the queue. That is the
  user's call every time: ask, with the trade-off, before pulling a version from review.
- Finish all assets before submitting. Two resubmits in one day happened because the Duo set was
  wrong; check every frame against the real device first.

## Afterwards

- Uninstall the throwaway build from the simulators, `xcrun simctl status_bar <udid> clear`, stop
  the local server you started (by its pid, nothing else).
- `git status`: only `docs/app-store/` changes belong in the commit.
