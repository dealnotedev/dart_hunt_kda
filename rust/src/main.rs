#![windows_subsystem = "windows"]

mod audio;
mod banner;
mod discovery;
mod game_log;
mod server;
mod session;
mod tracker;
mod window;

fn main() {
    let mut silent = false;
    let mut path = None;
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        if arg == "-silent" || arg == "--silent" {
            silent = true;
        } else if arg == "--game-log" {
            let Some(file) = args.next() else {
                window::error("Specify a Game.log path after --game-log.");
                return;
            };
            path = Some(file.into());
        }
    }
    if let Err(e) = window::run(silent, path) {
        window::error(&format!("Cannot run Hunt: Stats.\n{e}"));
    }
}
