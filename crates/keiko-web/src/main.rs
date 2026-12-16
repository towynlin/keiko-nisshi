//! keiko-nisshi web app: a Leptos CSR PWA served by keiko-server under `/app/`.

mod api;
mod app;
mod components;
mod idb;
mod pages;
mod store;

fn main() {
    leptos::mount::mount_to_body(app::App);
}
