//! keiko-nisshi web app: a Leptos CSR PWA served by keiko-server under `/app/`.

mod api;
mod app;
mod components;
mod dates;
mod idb;
mod pages;
mod prompts;
mod push;
mod requirements;
mod store;

fn main() {
    leptos::mount::mount_to_body(app::App);
}
