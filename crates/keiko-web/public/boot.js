// Loads the app. Static, so the CSP needs no inline script; Trunk.toml fills in the data-* paths.
if ("serviceWorker" in navigator) {
  navigator.serviceWorker.register("/app/sw.js", { scope: "/app/" });
}
const boot = document.getElementById("boot");
const { default: init } = await import(boot.dataset.js);
await init({ module_or_path: boot.dataset.wasm });
