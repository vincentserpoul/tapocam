// Offline shell only: the app is useless without the hub, so API calls are
// never cached. Hashed assets are cached on first use.
const CACHE = "tapocam-v2";
self.addEventListener("install", (e) => {
  // One by one, ignoring failures: "/" redirects to the login when signed out.
  const shell = ["/", "/manifest.webmanifest", "/icon.svg", "/icon-192.png"];
  e.waitUntil(caches.open(CACHE).then((c) => Promise.allSettled(shell.map((u) => c.add(u)))));
  self.skipWaiting();
});
self.addEventListener("activate", (e) => {
  e.waitUntil(caches.keys().then((ks) => Promise.all(ks.filter((k) => k !== CACHE).map((k) => caches.delete(k)))));
  self.clients.claim();
});
self.addEventListener("fetch", (e) => {
  const url = new URL(e.request.url);
  if (e.request.method !== "GET" || url.pathname.startsWith("/api/") || url.pathname.startsWith("/auth/")) return;
  if (e.request.mode === "navigate") {
    e.respondWith(fetch(e.request).catch(() => caches.match("/")));
    return;
  }
  e.respondWith(
    caches.match(e.request).then(
      (hit) =>
        hit ||
        fetch(e.request).then((res) => {
          if (res.ok && url.pathname.startsWith("/assets/")) {
            const copy = res.clone();
            caches.open(CACHE).then((c) => c.put(e.request, copy));
          }
          return res;
        }),
    ),
  );
});
