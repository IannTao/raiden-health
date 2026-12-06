// Keep the console hidden in release builds, but keep logs visible while
// developing with `cargo run`.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    raiden_app::run();
}
