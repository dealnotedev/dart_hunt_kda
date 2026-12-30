#![windows_subsystem = "windows"]

use hunt_stats::{Mode, error, run};

fn main() {
    let mut silent = false;
    let mut path = None;
    let mut mode = Mode::default();
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        if arg == "-silent" || arg == "--silent" {
            silent = true;
        } else if arg == "--direct" {
            mode = Mode::Direct;
        } else if arg == "--no-overlay" {
            mode = Mode::NoOverlay;
        } else if arg == "--game-log" {
            let Some(file) = args.next() else {
                error("Specify a Game.log path after --game-log.");
                return;
            };
            path = Some(file.into());
        }
    }
    if mode == Mode::NoOverlay && path.is_some() {
        error("--no-overlay does not use Game.log. Use --direct to include map and match context.");
        return;
    }
    if let Err(e) = run(silent, path, mode) {
        error(&format!("Cannot run Hunt: Stats.\n{e}"));
    }
}
