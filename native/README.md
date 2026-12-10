# Pengegave for iOS

A Tauri 2 shell around the giver app at https://pengegave.eu/app. No JavaScript of our own:
`src/lib.rs` decides where each navigation goes.

- **pengegave.eu** stays in the app. Other addresses (Vipps, `vipps://`) open in the system.
- **"Skann QR-kode"** (link in the app bar, `/app/skann`) opens the camera through the
  barcode-scanner plugin, driven from Rust. A gift link (`https://pengegave.eu/g/{token}`)
  opens; any other code shows `dist/ikke-gave.html`. Browsers get a help page instead.
- **Universal Links**: with the app installed, `https://pengegave.eu/g/*` and `/app/*` open in
  the app (deep-link plugin, configured in `tauri.conf.json`).
- **Native scrolling**: bounce and pull-to-refresh (`UIRefreshControl`) on the WKWebView, set up
  from Rust with objc2; wry turns bounce off by default.
- `dist/` holds the bundled pages: the transparent scan overlay and two error pages.

## Before the first build

`gen/apple` (the Xcode project) is committed. Building needs CocoaPods
(`brew install cocoapods`; Tauri's own attempt uses `gem install`, which needs sudo).
The deep-link plugin keeps `applinks:pengegave.eu` in
`gen/apple/pengegave-app_iOS/pengegave-app_iOS.entitlements` on every build.

Tauri refuses to build for the simulator unless a simulator runtime matching Xcode's SDK is
installed (`Xcode Simulator SDK 27.2 is not installed`). Either install it
(`xcodebuild -downloadPlatform iOS`, several GB) or build anyway with an older runtime by
putting a fake `xcrun` first on PATH that answers `simctl list runtimes --json` with
`{"runtimes":[{"isAvailable":true,"version":"99.0","name":"iOS 99.0"}]}` and passes
everything else to `/usr/bin/xcrun`. The app targets iOS 16, so it runs on the older runtime.

## What you must fill in

| What | Where |
| --- | --- |
| Apple Team ID | `5SX2347529`, set as `bundle.iOS.developmentTeam` in `tauri.conf.json` |
| Bundle id | `identifier` in `tauri.conf.json`, now `eu.pengegave.ios`. Register it at developer.apple.com with the **Associated Domains** capability |
| Signing | Xcode → Settings → Accounts: sign in with the team. Automatic signing is enough for device testing |
| AASA on the server | `APPLE_APP_ID=5SX2347529.eu.pengegave.ios`, set in `deploy/app.yaml`. Unset, `/.well-known/apple-app-site-association` answers 404 and Universal Links stay off |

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
cargo tauri ios build --debug --target aarch64-sim   # .app for the simulator
cargo tauri ios build                    # release .ipa (needs signing)
cargo test && cargo clippy --all-targets -- -D warnings
```

The simulator has no camera: "Skann QR-kode" shows `dist/uten-kamera.html` there. Test
scanning and Universal Links on a device. Test a Universal Link on the simulator with
`xcrun simctl openurl booted https://pengegave.eu/g/<token>`.

## TestFlight

Raise `bundle.iOS.bundleVersion` in `tauri.conf.json` for every upload (`version` is the
version users see). Then:

To do: version releases with semver. Bump `version` (MAJOR.MINOR.PATCH) for every release
that reaches testers or the store, not only the build number.

```sh
cd native
cargo tauri ios build --export-method app-store-connect
xcodebuild -exportArchive -archivePath gen/apple/build/pengegave-app_iOS.xcarchive \
  -exportOptionsPlist ExportOptions-upload.plist -exportPath /tmp/pengegave-upload -allowProvisioningUpdates
```

The upload uses the Apple account signed in to Xcode. The app record (`eu.pengegave.ios`)
must exist in App Store Connect first. Store answers: `docs/APP_STORE.md`.

## Icon

`icons/app-icon.svg` is a banknote squeezed by a gold ribbon on the app's deep green (`#0f5c45`), square (iOS rounds the
corners). The web icons are the same drawing: `static/ikon.svg` with rounded corners, `ikon-512.png` from it and
`ikon-180.png` from the square one (`sips -s format png -z 512 512 in.svg --out out.png`); bump `?v=` where they are linked. After
changing it, regenerate and strip the alpha channel App Store Connect rejects:

```sh
cargo tauri icon icons/app-icon.svg --ios-color "#0f5c45" && rm -rf icons/android
for f in gen/apple/Assets.xcassets/AppIcon.appiconset/*.png; do
  sips -s format jpeg -s formatOptions 100 "$f" --out /tmp/i.jpg && sips -s format png /tmp/i.jpg --out "$f"
done
```

## Push (APNs)

- "Slå på varsler" in the app goes to `/app/varsler`; the shell catches it and asks iOS (or opens
  Settings if the user said no before). A link to `https://pengegave.eu/app/varsler` does the same.
- With permission, the app registers every launch and puts the device token in the WebView's
  `apns` cookie. The server stores it on the device the `pg_enhet` cookie names (`device.apns_token`).
  `app=ios` tells the web client it runs here.
- A tap on a push opens `/app/gave/{gift_id}`, also from a cold start.
- Server side: `ApnsNotifier` in `src/notify.rs`, needs `APNS_KEY_FILE` (.p8), `APNS_KEY_ID` and
  `APPLE_APP_ID`. The key ("Pengegave APNs", BL75RYFJ52) is Production-only and limited to
  `eu.pengegave.ios`: TestFlight and App Store builds. Builds run from Xcode use the sandbox and
  need a second, Sandbox key plus `APNS_SANDBOX=1` on a test server.
- The bundle id needs the **Push Notifications** capability at developer.apple.com (automatic
  signing adds it). `aps-environment` is in the entitlements; export switches it to production.
- Simulator test: `xcrun simctl push booted eu.pengegave.ios payload.apns` with
  `{"aps":{"alert":"Test"},"gift_id":"<id>"}`.

## Privacy manifest

`gen/apple/pengegave-app_iOS/PrivacyInfo.xcprivacy` declares the collected data (same as
`docs/APP_STORE.md`) and the required-reason APIs found in the binary: file timestamps (Rust std
`stat`), system boot time (`systemUptime`) and active keyboards. After adding a dependency, check
again with `nm -u` / `strings` on the built `Pengegave.debug.dylib`.

## Not done yet

- Android.
