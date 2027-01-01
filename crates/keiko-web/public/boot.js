// Loads the app. Static, so the CSP needs no inline script; Trunk.toml fills in the data-* paths.
// A reminder sets a badge (ADR 0005). Clear it when the app opens or comes back, and when it's
// left, in case the reminder came while it was open.
function clearBadge() {
  navigator.clearAppBadge?.().catch(() => {});
}
clearBadge();
document.addEventListener("visibilitychange", clearBadge);
window.addEventListener("pageshow", clearBadge);

if ("serviceWorker" in navigator) {
  navigator.serviceWorker.register("/app/sw.js", { scope: "/app/" });
}
const boot = document.getElementById("boot");
const { default: init } = await import(boot.dataset.js);
await init({ module_or_path: boot.dataset.wasm });
