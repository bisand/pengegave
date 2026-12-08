// Service worker. Browsers only run these as JavaScript, so this file stays tiny;
// everything else is Rust. The push payload carries only {gift_id}; the details are
// fetched here with the device cookie, so nothing personal passes the push service.
self.addEventListener("install", () => self.skipWaiting());
self.addEventListener("activate", (e) => e.waitUntil(self.clients.claim()));

self.addEventListener("push", (e) => {
  const giftId = e.data ? e.data.json().gift_id : null;
  e.waitUntil((async () => {
    let title = "Gaven er åpnet! 🎁";
    let body = "Trykk for å se den og sende pengene.";
    try {
      const g = await (await fetch(`/api/gifts/${giftId}`)).json();
      title = `${g.recipient_label} har åpnet gaven! 🎁`;
      body = g.givers > 1
        ? `${g.total_nok} kr til sammen. Din del er ${g.my_amount_nok} kr. Trykk for å sende den.`
        : `Trykk for å sende ${g.my_amount_nok} kr.`;
    } catch (_) { /* offline or signed out: the generic text will do */ }
    await self.registration.showNotification(title, {
      body, tag: giftId, icon: "/ikon-512.png?v=2", badge: "/ikon-512.png?v=2", data: { giftId },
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
