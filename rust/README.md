# Hunt: Stats for Windows (Rust)

A native Windows banner for **Hunt: Showdown** session statistics. Rust builds a single `hunt_stats.exe` with the tray icon and sounds included.

![Hunt Stats session banner](./screens/rust_banner.png)

The banner shows matches, K/D, kills and deaths. Superscripts show the current match. Blue marks an extraction and red marks a loss. The arrow compares the current K/D with the ratio before this match. A dash means no kills or deaths yet, and ∞ means kills without a death.

## Build and run

Use stable Rust with the x64 MSVC toolchain, Visual Studio C++ Build Tools and a Windows SDK. Start in the repository root. Build inside `rust/` so Cargo loads the local MSVC configuration. Run the executable from the repository root to use the existing `settings.json`.

```powershell
Push-Location .\rust
cargo build --release --locked
Pop-Location
.\rust\target\release\hunt_stats.exe
```

The [main Flutter app](../README.md) remains in the repository root. This version builds independently of Flutter. You can copy the resulting `hunt_stats.exe` to another directory.

Drag the banner to move it and drag an edge to resize. Closing the window hides it in the system tray. Click the tray icon to restore it. Right-click the icon or the banner to exit. Use `-silent` to start in the tray. The interface uses Ukrainian on Ukrainian Windows and English otherwise.

## Game setup

1. Add `+log_writetofileverbosity 3` to the game's Steam launch options.

   ![Steam launch options](../screens/steam.png)

2. Enable **NVIDIA Highlights** for **Hunter killed** and **Player downed**. The tracker counts both saved highlights and failed attempts to save them.
3. Start Hunt Stats. Hover over the tray icon to check the game log and OBS listener status.

Hunt Stats picks the newest `user\Game.log` from Steam libraries containing `Hunt Showdown` or `Hunt Showdown 1896`. When Steam discovery fails, it checks `settings.json` beside the executable and in the working directory every five seconds. Set `hunt_path` to the game folder.

```json
{
  "hunt_path": "D:\\SteamLibrary\\steamapps\\common\\Hunt Showdown 1896"
}
```

To bypass discovery, run `hunt_stats.exe --game-log "D:\Games\Hunt Showdown 1896\user\Game.log"`.

At startup, only the latest mission state and map are restored. Once a second the tracker reads new records. Previous kills and deaths stay out of the session. The app keeps statistics in memory and never writes `stats.txt` or a diagnostic log. Exit and restart to reset the session.

## Sounds

Both apps use the WAV files in [the repository's assets folder](../assets/). Rebuild after editing a shared sound. Only the Rust icon lives in [rust/assets](./assets/).

The executable includes four map sounds and 13 announcements. Kill numbers count from the start of each match, with announcement 13 repeated for higher counts. Place custom WAV files in an `assets` folder next to the executable. Existing installations can also use `data\flutter_assets\assets`.

- `sx_kill_1.wav` through `sx_kill_13.wav` replace individual announcements. An external `kill.wav` overrides the remaining built-in announcements.
- `death.wav` plays when the player is downed.
- `cemetery.wav`, `civilwar.wav`, `colorado.wav` and `creek.wav` play on map load.

The optional local files `../assets/death.wav` and `../assets/kill.wav` are ignored by Git. If present during compilation, they are embedded as the death sound and fallback kill sound.

## OBS

For window capture on Windows 11, select `hunt_stats` and the `Windows 10 (1903 and up)` capture method.

![OBS capture method](../screens/obs_capture.png)

Connect one or more WebSocket clients to `ws://127.0.0.1:4080/v1/events`. Each client receives a `ready` message followed by live kills only. In this example the player got one kill, went down, then got a second kill in the same match. The client connected just before the second kill.

```json
{"version":1,"type":"ready"}
```

```json
{"version":1,"type":"kill","text":"Double Kill","in_match":2,"in_match_streak":1,"total_streak":1}
```

A death resets both streaks. The session streak carries over to the next match. If port 4080 is busy, the app keeps tracking, displaying statistics and playing sounds while it retries every five seconds.

## Tests

Run these commands inside `rust/`.

```powershell
cargo test --locked
cargo clippy --all-targets --locked -- -D warnings
cargo fmt --all --check
```
