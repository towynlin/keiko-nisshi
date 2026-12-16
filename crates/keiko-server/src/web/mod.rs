//! Server-rendered HTML pages (maud, escaped by default; no external assets).
//! The only JS is `/passkeys.js`, for the WebAuthn browser API.

pub mod home;
pub mod layout;
pub mod passkeys;
pub mod write;
