#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
fn main() {
    bobamanager::win::window::main();
}

#[cfg(not(windows))]
fn main() {
    eprintln!("bobamanager only runs on Windows. Try: cargo run --example preview");
}
