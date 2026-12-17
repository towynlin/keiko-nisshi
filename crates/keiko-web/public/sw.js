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
