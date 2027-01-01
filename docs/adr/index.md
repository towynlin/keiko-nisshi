# Decision records

* [ADR 0001 — Host the server on a Fly Machine, not Sprites](0001-hosting.md) - Run keiko-server on a Fly Machine with TCP passthrough, because Sprites terminate TLS in Fly's proxy and break the post-quantum-only policy.
* [ADR 0002 — Use jiff for dates, times and time zones](0002-time-library.md) - Use jiff instead of chrono and chrono-tz, because chrono-tz is unmaintained and jiff bundles the tz database for wasm.
* [ADR 0003 — Build and run on public Chainguard images](0003-container-images.md) - Use public cgr.dev/chainguard rust and glibc-dynamic images, pinned by digest, rather than distroless or an authenticated org registry.
* [ADR 0004 — Leptos CSR app, built with trunk, embedded in the server](0004-frontend.md) - The web app is a Leptos client-side-rendered PWA built with trunk and embedded in keiko-server at build time, served under /app/.
* [ADR 0005 — Declarative web push, 30 minutes after Leave](0005-web-push.md) - Prompt for the journal with a fixed-text Declarative Web Push that iOS shows without waking the app, keep anything private out of classical web push encryption, and let the server decide when to idle out.
* [ADR 0006 — Aizome visual design and self-hosted fonts](0006-visual-design.md) - Indigo and white-thread styling with progress drawn as sashiko stitches, one stylesheet for the PWA and the server's pages, and fonts served from our own origin.
