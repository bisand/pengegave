// Service worker. Browsers only run these as JavaScript, so this file stays tiny;
// everything else is Rust. The push payload carries only {gift_id}; the details are
// fetched here with the device cookie, so nothing personal passes the push service.
// Browsers replace a worker only when these bytes change, not its headers: bump on a header fix.
// v2: CSP with connect-src (v1 ran without it, so every fetch failed).
// v3: notification text and offline page in the desk style.
self.addEventListener("install", () => self.skipWaiting());
self.addEventListener("activate", (e) => e.waitUntil(self.clients.claim()));

// Without coverage a page load fails: show a page that says so, not the browser's error.
self.addEventListener("fetch", (e) => {
  if (e.request.mode !== "navigate") return;
  e.respondWith(fetch(e.request).catch(() => new Response(OFFLINE, {
    status: 503, headers: { "content-type": "text/html; charset=utf-8", "cache-control": "no-store" },
  })));
});
const OFFLINE = `<!doctype html><html lang="nb"><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1,viewport-fit=cover">
<title>Uten nett</title><style>
body{margin:0;min-height:100vh;display:grid;place-items:center;padding:24px;box-sizing:border-box;
font:17px/1.45 system-ui,-apple-system,sans-serif;background:#f3efe6;color:#141311;text-align:center}
a{display:inline-block;margin-top:8px;padding:14px 28px;border-radius:999px;background:#0f5c45;color:#fff;
font-weight:700;text-decoration:none}
@media (prefers-color-scheme:dark){body{background:#191815;color:#ece7dc}a{background:#7fd1ae;color:#0b2a20}}
</style>
<main><h1>Du er uten nett</h1><p>Siden kunne ikke lastes. Prøv igjen når du har dekning.</p>
<a href="">Prøv igjen</a></main></html>`;

self.addEventListener("push", (e) => {
  const giftId = e.data ? e.data.json().gift_id : null;
  e.waitUntil((async () => {
    // The app's own words (docs/DESIGN.md): who opened it, then the one thing to do.
    const kr = (n) => `${Number(n).toLocaleString("nb-NO")} kr`;
    let title = "Gaven din er åpnet";
    let body = "Trykk for å sende pengene.";
    try {
      const g = await (await fetch(`/api/gifts/${giftId}`)).json();
      title = `${g.recipient_label} har åpnet gaven`;
      body = g.givers > 1
        ? `Din del er ${kr(g.my_amount_nok)} av ${kr(g.total_nok)}. Trykk for å sende den.`
        : `Trykk for å sende ${kr(g.my_amount_nok)}.`;
    } catch (_) { /* offline or signed out: the generic text will do */ }
    await self.registration.showNotification(title, {
      body, tag: giftId, icon: "/ikon-512.png?v=3", badge: "/ikon-512.png?v=3", data: { giftId },
    });
  })());
});

// An already open app window is sent to the gift (a fresh load, never a stale page);
// otherwise a new one opens there.
self.addEventListener("notificationclick", (e) => {
  e.notification.close();
  const url = new URL(`/app/gave/${e.notification.data.giftId}`, self.location.origin).href;
  e.waitUntil((async () => {
    const open = await self.clients.matchAll({ type: "window", includeUncontrolled: true });
    for (const c of open) {
      try { return await (await c.navigate(url)).focus(); } catch (_) { /* try the next */ }
    }
    return self.clients.openWindow(url);
  })());
});
