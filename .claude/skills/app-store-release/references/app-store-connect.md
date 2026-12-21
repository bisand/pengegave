# App Store Connect, TestFlight and deploy: how it went on the real release

## Access

App Store Connect has no API key here. Use the user's own browser through Claude in Chrome
(the user is signed in in Brave). Work in a new tab and close it when done. App id
**6844711660**, bundle id `eu.pengegave.ios`, team `5SX2347529`.

- Version page (the version being edited or in review):
  `https://appstoreconnect.apple.com/apps/6844711660/distribution/ios/version/inflight`
- Media Manager is reached from the version page: tab **App Previews and Screenshots** →
  link **View All Sizes in Media Manager**. Opening the `.../media-manager/iphone` URL directly
  can bounce back to the version page.
- Header: tab **Header and Search Results** on the version page, sub-tab **Header**.

Every click that changes the listing or the review state (remove from review, Remove All,
Submit for Review) is outward-facing: do it only when the user asked for that step in this
conversation.

## Screenshots

- Device tabs on the version page: "iPhone with Dynamic Island (medium display)" (required),
  "iPhone Duo", "iPad 13" display", Apple Watch.
- **Remove All** in a device tab removes that tab's screenshots from this version only; the
  files stay in the Asset Library. It asks to confirm ("Remove"). The required iPhone set stayed
  untouched when the Duo tab was cleared; still check afterwards.
- Upload: find the hidden `file-input` in the open device panel (`find "file-input in the iPhone
  Duo panel"`; its label may name another device, it still went to the open tab) and use
  `file_upload` with absolute paths. Up to 10 screenshots per device; one call must stay under
  10 MB. Processing takes about 15 s.
- Verify in Media Manager: the page lists buttons "Screenshot <file name>" per device, in order.
- New screenshots can only go live with a new version (or a version not yet submitted).

## Header

Remove (confirm), then upload `header.png` to the header panel's `file-input`. Click
**Preview**, zoom on the top of the phone: on iPhone the sides are cropped away. The first
header lost its third phone; pulling the content toward the centre fixed it.

## Submit, pull, resubmit

- Submit: **Add for Review** (top right) → the Draft Submission panel opens → **Submit for
  Review**. Status becomes "Waiting for Review".
- While Waiting for Review, screenshots and header cannot be changed. The banner offers
  "remove this version from review" → dialog → **Remove**. Status becomes "Developer Rejected"
  and everything is editable again; then Add for Review and Submit again. It goes to the back of
  the queue: the user decides.
- Release: **Automatically release this version** and **Release update to all users
  immediately** (no phased release) is what the user wants. Check it after every resubmit; it
  has carried over so far.
- What's New: the user prefers short and general, in Norwegian, e.g. "Små forbedringer og bedre
  personvern: en åpnet gave kan bare ses av den som åpnet den og giverne."
- A new version (the **+** next to iOS App → version number → **Create**) starts with the
  previous version's What's New already filled in. Click the box, **cmd+a**, then type: typing
  into it straight away appends to the old text. Zoom on the box before **Save**.

## New build to TestFlight

The user allows Claude to run the upload itself.

```sh
# bump in native/tauri.conf.json: "version" (users see it) and bundle.iOS.bundleVersion (+1 every upload)
cd native
cargo tauri ios build --export-method app-store-connect
xcodebuild -exportArchive -archivePath gen/apple/build/pengegave-app_iOS.xcarchive \
  -exportOptionsPlist ExportOptions-upload.plist -exportPath /tmp/pengegave-upload -allowProvisioningUpdates
```

"Upload succeeded … EXPORT SUCCEEDED" means done; processing in App Store Connect takes a while
before the build can be picked in the version's **Build** section. Commit the version bump
(`native: version X, build N`).

Build 10 was "Ready to Submit" in TestFlight within minutes of the upload.

### What to Test notes

TestFlight → **iOS Builds** → the build number (link) → tab **Test Information** → the
**What to Test** box → **Save** (top right). Reload to check it stuck. Norwegian, two short
paragraphs: what changed, then what to check that the simulator could not (Universal Links, a
tapped push). The build page lives at `.../apps/6844711660/testflight/ios/<build uuid>`; opening
`.../apps/6844711660/testflight/ios` lands on the build list. If it bounces to the login page,
the user signs in themselves.

A missing push on a TestFlight build is not explained by "it is a test build": TestFlight uses
the production APNs gateway, like the App Store. Check first that the gift was really opened in
production (`SELECT status, count(*) FROM gift GROUP BY status` in postgres-1; see the cluster
note): no `opened` row means the server never saw the opening and sent nothing. The server logs
only failed pushes (`APNs push failed`), not sent ones.

## Deploy the server (Flux)

Only when the user says to deploy. CI builds `ghcr.io/bisand/pengegave:sha-<short>` for every
push to main.

```sh
gh run list --branch main --commit <sha> --json databaseId,status -q '.[0].databaseId'   # the run id
gh run watch <id> --exit-status        # in the background; jobs "test" and "image" must pass
sed -i '' 's/newTag: sha-.*/newTag: sha-<short>/' deploy/kustomization.yaml
git commit -am "deploy: pin image sha-<short>" && git push origin main
```

There is no `flux` CLI here; nudge Flux and watch the rollout:

```sh
export KUBECONFIG=~/.kube/glugg.yaml
T=$(date +%s)
kubectl -n pengegave annotate --overwrite gitrepository/pengegave reconcile.fluxcd.io/requestedAt=$T
sleep 15
kubectl -n pengegave annotate --overwrite kustomization/pengegave reconcile.fluxcd.io/requestedAt=$T
kubectl -n pengegave rollout status deploy/pengegave --timeout=300s
kubectl -n pengegave get deploy pengegave -o jsonpath='{.spec.template.spec.containers[0].image}'
curl -s https://pengegave.eu/healthz; curl -s -o /dev/null -w "%{http_code}\n" https://pengegave.eu/app
kubectl -n pengegave logs deploy/pengegave --since=5m | grep -ci "error\|panic"
```

Migrations run at startup; check `_sqlx_migrations` in `postgres-1` when one was added.
