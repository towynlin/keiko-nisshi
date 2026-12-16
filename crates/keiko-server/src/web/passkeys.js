// Passkey ceremonies for /login and /passkeys. Served from /passkeys.js (CSP script-src 'self').
"use strict";

const b64 = (buf) =>
  btoa(String.fromCharCode(...new Uint8Array(buf)))
    .replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
const unb64 = (s) =>
  Uint8Array.from(atob(s.replace(/-/g, "+").replace(/_/g, "/")), (c) => c.charCodeAt(0));

async function post(path, body) {
  const resp = await fetch(path, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(body || {}),
  });
  const json = await resp.json().catch(() => ({}));
  if (!resp.ok) throw new Error(json.error || "HTTP " + resp.status);
  return json;
}

function status(msg) {
  const el = document.getElementById("passkey-status");
  if (el) el.textContent = msg;
}

async function register() {
  const o = await post("/api/passkeys/register/start");
  o.challenge = unb64(o.challenge);
  o.user.id = unb64(o.user.id);
  o.excludeCredentials = o.excludeCredentials.map((c) => ({ ...c, id: unb64(c.id) }));
  const cred = await navigator.credentials.create({ publicKey: o });
  const name = document.getElementById("passkey-name");
  await post("/api/passkeys/register/finish", {
    name: name ? name.value : "",
    clientDataJSON: b64(cred.response.clientDataJSON),
    attestationObject: b64(cred.response.attestationObject),
  });
  location.reload();
}

async function login() {
  const o = await post("/api/passkeys/login/start");
  o.challenge = unb64(o.challenge);
  const cred = await navigator.credentials.get({ publicKey: o });
  await post("/api/passkeys/login/finish", {
    id: b64(cred.rawId),
    clientDataJSON: b64(cred.response.clientDataJSON),
    authenticatorData: b64(cred.response.authenticatorData),
    signature: b64(cred.response.signature),
  });
  location.href = "/app/";
}

function bind(id, fn) {
  const el = document.getElementById(id);
  if (!el) return;
  if (!window.PublicKeyCredential) {
    el.disabled = true;
    status("This browser doesn't support passkeys.");
    return;
  }
  el.addEventListener("click", () => {
    status("");
    fn().catch((e) => status("Passkey failed: " + e.message));
  });
}

bind("passkey-register", register);
bind("passkey-login", login);
