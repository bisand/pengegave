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
      body, tag: giftId, icon: "/ikon.svg", badge: "/ikon.svg", data: { giftId },
    });
  })());
});

self.addEventListener("notificationclick", (e) => {
  e.notification.close();
  e.waitUntil(self.clients.openWindow(`/app/gave/${e.notification.data.giftId}`));
});
