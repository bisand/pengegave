# Pengegave for iOS

A Tauri 2 shell around the giver app at https://pengegave.eu/app. No JavaScript of our own:
`src/lib.rs` decides where each navigation goes.

- **pengegave.eu** stays in the app. Other addresses (Vipps, `vipps://`) open in the system.
- **"Skann QR-kode"** (link in the app bar, `/app/skann`) opens the camera through the
  barcode-scanner plugin, driven from Rust. A gift link (`https://pengegave.eu/g/{token}`)
  opens; any other code shows `dist/ikke-gave.html`. Browsers get a help page instead.
- **Universal Links**: with the app installed, `https://pengegave.eu/g/*` and `/app/*` open in
  the app (deep-link plugin, configured in `tauri.conf.json`).
- `dist/` holds the bundled pages: the transparent scan overlay and two error pages.

## Before the first build

1. Install CocoaPods (Tauri's iOS init requires it; `gem install` needs sudo, so use Homebrew):
   ```sh
   brew install cocoapods
   ```
2. Generate the Xcode project, and commit `gen/apple` afterwards:
   ```sh
   cd native && cargo tauri ios init
   ```
   Check that `gen/apple/pengegave-app_iOS/pengegave-app_iOS.entitlements` lists
   `applinks:pengegave.eu` under `com.apple.developer.associated-domains` (the deep-link plugin
   writes it on build).

## What you must fill in

| What | Where |
| --- | --- |
| Apple Team ID (10 characters, developer.apple.com → Membership) | `"bundle": { "iOS": { "developmentTeam": "XXXXXXXXXX" } }` in `tauri.conf.json`, or `APPLE_DEVELOPMENT_TEAM` when building |
| Bundle id | `identifier` in `tauri.conf.json`, now `eu.pengegave.app`. Register it at developer.apple.com with the **Associated Domains** capability |
| Signing | Xcode → Settings → Accounts: sign in with the team. Automatic signing is enough for device testing |
| AASA on the server | `APPLE_APP_ID=<TeamID>.eu.pengegave.app` in the server's env (deploy). Unset, `/.well-known/apple-app-site-association` answers 404 and Universal Links stay off |

Apple's CDN caches the AASA file; after deploying, check
`https://app-site-association.cdn-apple.com/a/v1/pengegave.eu`. During development you can put
`applinks:pengegave.eu?mode=developer` in the entitlements and enable Associated Domains
Development under Settings → Developer on the phone to skip the CDN.

## Run

```sh
cd native
cargo tauri ios dev                      # simulator: pick one from the list
cargo tauri ios dev --open               # or open Xcode and run from there
cargo tauri ios dev "<your iPhone>"      # device: needs the team and signing above
cargo tauri ios build                    # release .ipa
cargo test && cargo clippy --all-targets -- -D warnings
```

The simulator has no camera: "Skann QR-kode" shows `dist/uten-kamera.html` there. Test
scanning and Universal Links on a device. Test a Universal Link on the simulator with
`xcrun simctl openurl booted https://pengegave.eu/g/<token>`.

## Not done yet

- Native push (APNs): the server sends Web Push only, and WKWebView in an app does not get
  Web Push. Needs an APNs key, a device-token route and an `ApnsNotifier` beside
  `WebPushNotifier`. Until then the app shows gifts, but pushes go to the browser or home-screen
  PWA. A tap on an APNs push should open `/app/gave/{id}` the same way a Universal Link does.
- Android.
