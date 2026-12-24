// App-shell cache: cache-first for hashed assets, network-first for everything else under /app/.
// While offline, everything is cache-first: in airplane mode, a request from an iOS home-screen
// app pops up a system alert.
const CACHE = "keiko-app-v1";
const SHELL = "/app/";
// trunk filehash: name-<hex>.ext and name-<hex>_bg.wasm (the hex isn't zero-padded).
const HASHED = /-[0-9a-f]{12,16}(_bg)?\.[a-z]+$/;

self.addEventListener("install", (e) => {
  e.waitUntil(caches.open(CACHE).then((c) => c.add(SHELL)).then(() => self.skipWaiting()));
});

self.addEventListener("activate", (e) => {
  e.waitUntil(
    caches.keys()
      .then((keys) => Promise.all(keys.filter((k) => k !== CACHE).map((k) => caches.delete(k))))
      .then(() => self.clients.claim()),
  );
});

self.addEventListener("fetch", (e) => {
  const req = e.request;
  const url = new URL(req.url);
  if (req.method !== "GET" || url.origin !== location.origin || !url.pathname.startsWith("/app/")) {
    return;
  }
  e.respondWith(HASHED.test(url.pathname) ? cacheFirst(req) : networkFirst(req));
});

async function cacheFirst(req) {
  const hit = await caches.match(req);
  if (hit) return hit;
  const resp = await fetch(req);
  if (resp.ok) (await caches.open(CACHE)).put(req, resp.clone());
  return resp;
}

async function networkFirst(req) {
  const cache = await caches.open(CACHE);
  // Every navigation gets the same shell, so cache it under one key.
  const key = req.mode === "navigate" ? SHELL : req;
  if (!self.navigator.onLine) {
    const hit = await cache.match(key);
    if (hit) return hit;
  }
  try {
    const resp = await fetch(req);
    if (resp.ok) cache.put(key, resp.clone());
    return resp;
  } catch (err) {
    const hit = await cache.match(key);
    if (hit) return hit;
    throw err;
  }
}

// A push is empty (ADR 0005): ask our own server what it's about. iOS revokes the
// subscription if a push shows nothing, so always show something.
self.addEventListener("push", (e) => {
  e.waitUntil(notify());
});

async function notify() {
  let body = "How did class go?";
  let url = SHELL;
  try {
    const resp = await fetch("/api/push/notice", { signal: AbortSignal.timeout(10000) });
    if (resp.ok) {
      const { notice } = await resp.json();
      if (notice) {
        body = notice.question ?? body;
        url = `/app/write/${encodeURIComponent(notice.session_id)}`;
      } else {
        body = "Notifications work.";
      }
    }
  } catch {
    // Offline or slow: the generic question, opening Home.
  }
  await self.registration.showNotification("稽古日誌", {
    body,
    icon: "/app/icons/icon-192.png",
    // One at a time. Without renotify, replacing one that's still showing makes no alert.
    tag: "session",
    renotify: true,
    data: { url },
  });
}

// The browser replaced or dropped the subscription: tell the server, or pushes stop. Not every
// browser sends this event, and it fails when signed out, so the app also checks on load.
self.addEventListener("pushsubscriptionchange", (e) => {
  e.waitUntil(resubscribe(e.newSubscription));
});

async function resubscribe(replacement) {
  const manager = self.registration.pushManager;
  let sub = replacement ?? (await manager.getSubscription());
  if (!sub) {
    const resp = await fetch("/api/push/key");
    if (!resp.ok) throw new Error(`push key: HTTP ${resp.status}`);
    const { key } = await resp.json();
    sub = await manager.subscribe({ userVisibleOnly: true, applicationServerKey: key });
  }
  const resp = await fetch("/api/push/subscribe", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ endpoint: sub.endpoint }),
  });
  if (!resp.ok) throw new Error(`push subscribe: HTTP ${resp.status}`);
}

self.addEventListener("notificationclick", (e) => {
  e.notification.close();
  e.waitUntil(self.clients.openWindow(e.notification.data?.url ?? SHELL));
});
