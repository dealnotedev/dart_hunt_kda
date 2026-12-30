#![windows_subsystem = "windows"]

use hunt_stats::{Mode, error, run};

fn main() {
    let silent = std::env::args_os()
        .skip(1)
        .any(|arg| arg == "-silent" || arg == "--silent");
    if let Err(e) = run(silent, None, Mode::NoOverlay) {
        error(&format!("Cannot run Hunt: Stats.\n{e}"));
    }
}
