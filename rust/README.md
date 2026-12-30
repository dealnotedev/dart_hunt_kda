# Hunt: Stats for Windows (Rust)

A native Windows banner for **Hunt: Showdown** session statistics. The single executable runs alongside NVIDIA Highlights by default. NVIDIA handles recording. Hunt Stats has no video capture, encoder, clip library or background service.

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

For a smaller executable run `cargo build --release --locked --no-default-features` inside `rust/`. Both variants have the same output path. The compact build keeps the tray icon, banner, event receiver, OBS endpoint and optional external WAV playback. It omits the embedded WAVs. The default build includes them. The receiver uses the existing Win32 bindings and Rust standard library. No Python, protobuf runtime, extra DLLs or capture tools are distributed.

Drag the banner to move it and drag an edge to resize. Closing the window hides it in the system tray. Click the tray icon to restore it. Right-click the icon or the banner to exit. Use `-silent` to start in the tray. The interface uses Ukrainian on Ukrainian Windows and English otherwise.

## Overlay off, session K/D without Game.log

[Download the compact Windows x64 build](https://github.com/dealnotedev/dart_hunt_kda/raw/refs/heads/feature/nvidia-passive-observer/rust/no-overlay/hunt_no_overlay-windows-x64.zip) · [Test guide and status messages](no-overlay/README.md)

Run `hunt_no_overlay.exe` before Hunt with NVIDIA Overlay switched off. The equivalent option on the regular executable is `hunt_stats.exe --no-overlay`. This active receiver skips discovery and all log reads. The banner shows the SDK connection stage, session K/D and totals. It has no per-match context. Both modes below remain available in the regular tracker. To build the compact standalone executable from `rust/`, run `cargo build --release --locked --no-default-features --bin hunt_no_overlay`.

## NVIDIA recording and live K/D (default)

1. Leave NVIDIA App and its overlay running. Enable **Hunter killed** and **Player downed** in Hunt's Highlights settings.
2. Keep `+log_writetofileverbosity 3` in the Steam launch options for Hunt so the game writes the typed results.
3. Launch Hunt Stats normally, without `--direct`. The order of startup does not matter for pipe ownership. Existing events in the initial log snapshot are skipped.

The tracker never opens the NVIDIA pipe in this mode. It uses Windows change notifications and a 100 ms fallback check to read new `Game.log` records. An explicit `Saved video` or `Failed to save video` with the quoted ID `HUNTER_KILLED` or `PLAYER_DOWNED` counts once, as soon as the closing quote is visible. The game can delay writing the record. A failed save can count toward K/D even when NVIDIA has no clip.

The tray shows `Game.log · reading` when the file is readable and `NVIDIA · K/D received` after the first recognized result. Check NVIDIA's gallery separately for actual clips. If no results arrive, check log verbosity and both Highlights settings. The application never switches automatically to direct mode.

## Experimental observer for a running NVIDIA App

The [standalone observer](examples/hunt_observer.rs) tests whether an existing local NVIDIA server delivers typed Highlights requests to a separate client. It sends one JOIN under its own identity. It uses no game log, recorder or SDK commands. Whether NVIDIA forwards these events and keeps recording in a live match has not been established. The observer reports candidates in its own console and leaves banner and OBS counters alone. The [English test guide](observer/README.md) includes a ready-to-run Windows x64 download.

Run these commands inside `rust/`. The flag belongs to the observer. Hunt needs no additional launch options for this experiment.

```powershell
cargo build --release --locked --no-default-features --example hunt_observer
.\target\release\examples\hunt_observer.exe --observe
```

## Direct SDK mode without NVIDIA recording

Use `hunt_stats.exe --direct` only when you want the experimental metadata receiver to own the endpoint. This mode can count K/D without `Game.log` or a change to Steam launch options. The file still provides match and map context when available.

1. Start one copy of Hunt Stats **before launching Hunt**. Hover over the tray icon to see independent Highlights, Game.log and OBS states.
2. Launch Hunt with its in-game Highlights integration enabled for **Hunter killed** and **Player downed** if the game offers these controls. Check for `ready` and then `live` after a known event.
3. Verify both counters against a match. This receiver has been tested with a separate SDK protocol client on Windows. Compatibility with a live Hunt build and its driver setup still needs verification.

| Highlights state | Meaning |
| --- | --- |
| waiting for Hunt | The local pipe is open. The receiver is waiting for a recognized Hunt SDK instance. |
| SDK connected | The SDK supplied a matching client PID and a recognized Hunt name. |
| ready | Hunt registered both event types. |
| group open | A group is open and both types are configured. |
| live | An event has arrived on the configured connection. |
| incomplete config | Only registered types count. One or both expected types are missing. |
| pipe busy / denied, unavailable | The receiver could not open the pipe. It retries every five seconds. |
| unsupported data | The last client sent invalid or unsupported protocol data. The listener accepts a new connection. |

**One owner at a time.** Hunt Stats serves the local `\\.\pipe\NvMessageBusBroadcast` endpoint for plaintext SDK v1 requests. NVIDIA App or another recorder can already own the endpoint. Hunt Stats never takes it from another process, changes services, installs a DLL or modifies the game. While Hunt Stats owns the pipe, other Highlights applications may be unable to use it. Exit Hunt Stats to release it. This mode provides no NVIDIA clip recording.

Hunt must be able to load its own compatible MessageBus transport and send events. If the tray stays at `waiting for Hunt`, check for SDK startup errors such as `NVGSDK_ERR_LOAD_LIBRARY` in `%LOCALAPPDATA%\NVIDIA Corporation\GfeSDK\HuntGame_*.log` if available. The executable does not supply that transport. A zero counter while disconnected tells you nothing about the actual number of kills.

Only a configured `SetVideoHighlight` request in an open group can count. `HUNTER_KILLED` adds a kill. `PLAYER_DOWNED` adds a down, including a repeat down after revival. These counts may differ from permanent deaths or profile stats. The receiver tracks the last 4,096 counted request IDs per connection, preserving distinct rapid events in arrival order. Successful replies acknowledge metadata. The clip count stays zero. The protocol follows the community [MessageBus and SDK schemas](https://github.com/Mlovo/HuntOpenHighlights/tree/v0.2.5/proto).

## Map and match boundaries

Hunt Stats picks the newest `user\Game.log` from Steam libraries containing `Hunt Showdown` or `Hunt Showdown 1896`. When Steam discovery fails, it checks `settings.json` beside the executable and in the working directory every five seconds. Set `hunt_path` to the game folder.

```json
{
  "hunt_path": "D:\\SteamLibrary\\steamapps\\common\\Hunt Showdown 1896"
}
```

To bypass discovery, run `hunt_stats.exe --game-log "D:\Games\Hunt Showdown 1896\user\Game.log"`.

At startup, only the latest mission state and map are restored. In direct mode the tracker checks the file once a second and when each live event arrives. It ignores video results in this mode to prevent double counting. Missing or delayed map or boundary records can affect per-match statistics.

The app keeps statistics in memory and never writes `stats.txt` or a diagnostic log. Exit and restart to reset the session.

## Sounds

Both apps use the WAV files in [the repository's assets folder](../assets/). Rebuild after editing a shared sound. Only the Rust icon lives in [rust/assets](./assets/).

The default build includes four map sounds and 13 announcements. Kill numbers count from the start of each match, with announcement 13 repeated for higher counts. Place custom WAV files in an `assets` folder next to the executable. Existing installations can also use `data\flutter_assets\assets`.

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
cargo test --locked --no-default-features
cargo clippy --all-targets --locked -- -D warnings
cargo fmt --all --check
```

The default-mode test appends 103 results to a temporary open file and checks the session, sound cues and match transition. The direct transport test uses a private pipe named with the test process ID. It covers exclusive ownership, reconnecting after an oversized frame, fragmented reads, duplicate requests and shutdown while a client is still connected.
