# CLAUDE.md

pengegave.eu: giftable QR codes. The recipient scans, the giver gets a push, the giver sends the money in Vipps themselves.
Read `docs/ARCHITECTURE.md` before changing anything.

## Hard rules

- Rust everywhere. The only JavaScript allowed is the service worker (`sw.js`), because browsers require it.
- Never store phone numbers. Never move money. Never integrate a Vipps payment API.
- Push payloads carry only `gift_id`, nothing personal.
- Gift status only moves forward, via conditional `UPDATE ... WHERE status = ?`.
- No analytics, no third-party scripts.

## Commands

```sh
cargo test                                   # unit + end-to-end API tests (in-memory SQLite)
cargo clippy --all-targets -- -D warnings
cargo fmt
cargo run                                    # http://localhost:3000, creates pengegave.db
```

Env: `DATABASE_URL` (default `sqlite://pengegave.db`), `BASE_URL` (put into QR codes), `LISTEN_ADDR`.

## Layout

- `src/api.rs` – all routes, auth extractor, handlers
- `src/notify.rs` – `Notifier` trait; `LogNotifier` is a placeholder for Web Push
- `src/token.rs` – gift tokens, device secrets, hashing
- `migrations/` – sqlx migrations, run at startup
- `tests/flow.rs` – end-to-end tests through the router

## Next up

1. Web Push `Notifier` with VAPID keys (crate `web-push`).
2. Leptos (SSR + hydrate) for `/g/{token}` (recipient) and `/app` (giver PWA, manifest, `sw.js`).
3. Rate limiting on `/api/g/*` with `tower-governor`.
4. Purge job for rows past `purge_after`.
5. Test `vipps://` from Safari and Chrome on iOS and Android.
