# CLAUDE.md

pengegave.eu: giftable QR codes. The recipient scans, the giver gets a push, the giver sends the money in Vipps themselves.
Read `docs/ARCHITECTURE.md` before changing anything.

## Hard rules

- Rust everywhere. The only JavaScript allowed is the service worker (`sw.js`), because browsers require it.
- Never store phone numbers. Never move money. Never integrate a Vipps payment API.
- Push payloads carry only `gift_id`, nothing personal.
- Gift status only moves forward, via conditional `UPDATE ... WHERE status = $n`.
- In a spleis no giver ever sees another giver's amount; the total only after opening.
- The app is stateless; cross-replica events go through Postgres `LISTEN/NOTIFY`.
- No analytics, no third-party scripts.

## Commands

```sh
docker run -d --rm --name pengegave-pg -e POSTGRES_USER=pengegave -e POSTGRES_PASSWORD=pengegave \
  -e POSTGRES_DB=pengegave -p 5432:5432 postgres:17-alpine
export DATABASE_URL=postgres://pengegave:pengegave@localhost:5432/pengegave
cargo test                                   # unit + end-to-end tests, a fresh database per test
cargo clippy --all-targets -- -D warnings
cargo fmt
cargo run                                    # http://localhost:3000, migrates at startup
```

Env: `DATABASE_URL`, `BASE_URL` (put into QR codes), `LISTEN_ADDR`, `DB_MAX_CONNECTIONS`, `VAPID_KEY_FILE` (P-256 PEM; unset = pushes are only logged), `VAPID_SUBJECT`.

## Layout

- `src/api.rs` – JSON routes, auth extractor, spleis, open/notify logic
- `src/page.rs` – recipient HTML page `/g/{token}`, CSS animation, synthesized chime
- `src/notify.rs` – `Notifier` trait, `WebPushNotifier` (VAPID), `LogNotifier`
- `deploy/` – Kustomize for the Hetzner cluster (CNPG Postgres, Deployment, Ingress); Flux applies it
- `src/token.rs` – gift tokens, device secrets, hashing
- `migrations/` – sqlx migrations, run at startup
- `tests/flow.rs` – end-to-end tests through the router

## Next up

1. Giver PWA on `/app` (Rust/WASM): create gift, join spleis, push subscribe, `sw.js`, manifest.
2. Native iOS/Android shells (Tauri 2) around the same UI, with native push.
3. Rate limiting on `/api/g/*`, `/g/*` and `/api/join/*` with `tower-governor`.
4. Purge job for rows past `purge_after`; clear device push fields on 404/410.
5. Test `vipps://` from Safari and Chrome on iOS and Android.
