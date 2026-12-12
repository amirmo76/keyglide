#![windows_subsystem = "windows"]

mod hooks;
mod input;
mod remap;
mod tray;

fn main() {
    if let Err(error) = tray::run() {
        tray::show_error(&error);
    }
}
