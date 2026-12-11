# Pengegave for iOS and Android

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

## Android

Same shell, same `src/lib.rs`. `gen/android` (the Gradle project) is committed; the package
name is `eu.pengegave.app`, set in `tauri.android.conf.json` (iOS keeps `eu.pengegave.ios`).
Store answers and the release checklist: `docs/PLAY_STORE.md`.

What works as on iOS:

- **Routing**: pengegave.eu stays in the WebView, everything else (`vipps://`, other sites)
  goes to the system through the opener plugin (an `ACTION_VIEW` intent), from a thread of its
  own: on Android the navigation callback runs on the UI thread, which the opener needs too.
  Checked in the emulator: `https://` opens Chrome; `vipps://` fires the intent, which nothing
  resolves without Vipps installed (then the tap does nothing, as on iOS). Whether Vipps
  claims `vipps://` on Android needs a phone with Vipps.
- **"Skann QR-kode"**: the barcode-scanner plugin's Kotlin side (CameraX + ML Kit), driven from
  Rust as on iOS. Android asks for the camera on the first scan (`requestPermissions`).
- **App Links**: `https://pengegave.eu/g/*` and `/app*` open in the app once the server serves
  `/.well-known/assetlinks.json` with the signing certificate's SHA-256 (`ANDROID_CERT_SHA256`,
  comma-separated; unset = 404). The deep-link plugin writes the `autoVerify` intent filter
  into `AndroidManifest.xml` on every build.
- **Haptics**: the web client's `navigator.vibrate`, which Android WebView supports (the
  scanner plugin adds the `VIBRATE` permission). No `/app/haptikk` round trip as on iOS.
- **Back**: the system back gesture goes back in the WebView (Tauri's activity).

Not there yet:

- **Pull-to-refresh.** Would need a `SwipeRefreshLayout` around the WebView in Kotlin.

### Toolchain

Installed on this Mac without Android Studio:

```sh
brew install openjdk@17 android-commandlinetools      # the temurin cask needs sudo
export JAVA_HOME=/opt/homebrew/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home
export ANDROID_HOME=~/Library/Android/sdk NDK_HOME=~/Library/Android/sdk/ndk/29.0.14206865
yes | sdkmanager --sdk_root=$ANDROID_HOME --licenses
sdkmanager --sdk_root=$ANDROID_HOME "cmdline-tools;latest" "platform-tools" "platforms;android-37.0" \
  "build-tools;37.0.0" "ndk;29.0.14206865" "emulator" "system-images;android-36;google_apis_playstore;arm64-v8a"
$ANDROID_HOME/cmdline-tools/latest/bin/avdmanager create avd -n pengegave \
  -k "system-images;android-36;google_apis_playstore;arm64-v8a" -d pixel_8
rustup target add aarch64-linux-android armv7-linux-androideabi i686-linux-android x86_64-linux-android
```

Put the three exports in your shell profile; `cargo tauri android` needs them.

### Run

```sh
cd native
~/Library/Android/sdk/emulator/emulator -avd pengegave &    # or plug in a phone with USB debugging
cargo tauri android dev                                     # builds, installs and starts it
cargo tauri android build --debug --apk --target aarch64    # just the .apk
adb install -r gen/android/app/build/outputs/apk/universal/debug/app-universal-debug.apk
adb shell am start -a android.intent.action.VIEW -d https://pengegave.eu/g/<token>   # a gift link
cargo tauri android build --aab                             # release bundle for Play (needs signing)
```

The emulator's camera shows a test pattern, so the scanner opens but never reads a code; test
scanning on a phone. `adb exec-out screencap` shows the camera area black; `adb emu screenrecord
screenshot out.png` captures it. The launcher caches icons: after changing the icon, clear it
with `adb shell pm clear com.google.android.apps.nexuslauncher`.

To test App Links before the server knows the signing key, approve the domain by hand:
`adb shell pm set-app-links-user-selection --user 0 --package eu.pengegave.app true pengegave.eu`.
Debug builds allow WebView debugging: `adb forward tcp:9333 localabstract:webview_devtools_remote_$(adb shell pidof eu.pengegave.app)`,
then `chrome://inspect` or the DevTools protocol on port 9333.

### Icon

Android draws adaptive icons: a foreground layer on a background colour, cut to the
launcher's shape. The foreground is `icons/app-icon.svg` shrunk to 66 % so the banknote stays
inside the round mask; the background is `#0f5c45`. To regenerate, put this next to a copy of
the SVG and run `cargo tauri icon <dir>/m.json -o <dir>/out`, then copy
`<dir>/out/android/*` into `gen/android/app/src/main/res/`:

```json
{ "default": "app-icon.svg", "bg_color": "#0f5c45", "android_fg": "fg.svg" }
```

`fg.svg` is `<svg viewBox="0 0 512 512"><svg x="87" y="87" width="338" height="338"
viewBox="0 0 512 512">…the inside of app-icon.svg…</svg></svg>`. (`android_fg_scale` does not
shrink SVGs.) Never run `cargo tauri icon` straight into `icons/` for Android: it rewrites the
iOS icons too.

### Push on Android (FCM)

Android WebView has no Web Push (no `PushManager`, no `Notification`), so the app uses
Firebase Cloud Messaging, Android's counterpart to APNs, the same way the iOS shell uses APNs:

- `MainActivity` sets the `app=android` cookie before the first page loads; the web client then
  sends «Slå på varsler» to `/app/varsler`, which the shell catches (`push::ask` in
  `src/lib.rs`) and hands to `PushPlugin` in `gen/android/app/src/main/java/eu/pengegave/app/Push.kt`.
- `PushPlugin` asks for `POST_NOTIFICATIONS` (Android 13+), or opens the app's notification
  settings if Android asked before. A gift page asks once, as on iOS.
- With permission, it fetches the FCM token on every launch and puts it in the `fcm` cookie;
  the server stores it on the device the `pg_enhet` cookie names (`device.fcm_token`).
- The server (`FcmNotifier` in `src/notify.rs`) sends through the FCM HTTP v1 API with a
  service account key: the same fixed text as APNs and `data: {gift_id}`, nothing personal.
  A token FCM calls `UNREGISTERED` is cleared.
- Android shows the push itself while the app is in the background; `PushService` shows it
  while the app is open. A tap opens `/app/gave/{gift_id}`, from a cold start too (the shell
  starts the window on it, `push::pending`).
- Only `firebase-messaging` is added (no Analytics, no Crashlytics).

Without `gen/android/app/google-services.json` the app builds and runs with push off
(`FirebaseApp` is not set up, `Push.register` does nothing). To turn it on:

1. Create a Firebase project (console.firebase.google.com; Google Analytics: off) and add an
   Android app with package `eu.pengegave.app`.
2. Download `google-services.json` into `gen/android/app/` and commit it (it is the project's
   public config, not a secret).
3. Project settings → Service accounts → Generate new private key. Put it on the server as
   the `fcm` secret (`deploy/kustomization.yaml`); `FCM_SERVICE_ACCOUNT_FILE` points at it.
   Unset or missing, Android pushes are only logged.

Checked against production in the emulator (its Play image has Google Play services): a gift
opened from another device shows «Gaven din er åpnet» with the app in the background, open,
or killed, and a tap opens the gift in each case. To repeat: allow notifications, give a gift,
open its `/g/` link elsewhere. To test a killed app, `adb shell run-as eu.pengegave.app kill
<pid>` after the push arrives (Android keeps the task, recreates the activity with its old
intent and hands the tap to `onNewIntent`). The server logs `FCM push failed` with Google's
answer if something is off.
