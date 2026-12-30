# Hunt Stats with NVIDIA Overlay switched off

[Download the Windows x64 ZIP](https://github.com/dealnotedev/dart_hunt_kda/raw/refs/heads/feature/nvidia-passive-observer/rust/no-overlay/hunt_no_overlay-windows-x64.zip). Extract it and run **hunt_no_overlay.exe** before launching Hunt. You can use the included EXE without installing Rust or editing your Steam launch options.

This is an experimental **active receiver** for players who keep NVIDIA Overlay disabled and do not need NVIDIA Highlights clips. It opens a local endpoint for the game's Highlights SDK. It receives the requests directly and counts kills and downs in the banner. It does not use `Game.log`, record video, install a driver, change services or modify the game. There is no need to run `hunt_observer.exe` or connect OBS for this test.

## First run

1. Exit Hunt and any previous Hunt Stats or observer instances. Use **Exit** in the system tray to close a running banner. Close any other Highlights receiver you started.
2. Keep NVIDIA Overlay off. Leave your driver and NVIDIA services as they are.
3. Launch `hunt_no_overlay.exe` once as your normal Windows user. Wait for **Waiting for Hunt**. If it shows **Busy**, see below before starting the game.
4. Launch Hunt normally. If Hunt offers its own Highlights settings, allow **Hunter killed** and **Player downed**. The game still needs to generate these requests. The app cannot enable them for you.
5. Check the status during match loading and after one known kill and one down. The counter on the right is session kills / downs. The adjacent number is their ratio. Hover over the tray icon for the full status.
6. Right-click the banner or its tray icon and choose **Exit** to release the endpoint. The window's close button only hides the banner. Restart to reset the session.

**Requirements.** Hunt must be able to load its compatible MessageBus transport. The receiver supplies the local server, while the game supplies the client. This ZIP does not contain NVIDIA libraries. Even with the overlay disabled an NVIDIA component may still own the endpoint. The app will never take it away. Native NVIDIA clip recording cannot share this receiver.

## What the banner means

| Status | Interpretation |
| --- | --- |
| Waiting for Hunt | The receiver is listening. If you started Hunt first, exit it fully and launch it again while the receiver is ready. |
| Joined | A client joined the channel. The SDK handshake has not completed yet. |
| Connected | The SDK instance passed the PID and Hunt checks. |
| Ready | The game registered both expected event types. This state may return after a group closes. |
| In group | A group is open and both types are configured. Look for the first event. |
| Live | A matching event arrived with both types configured. Verify the counters against what happened in your match. |
| Busy / Unavailable | The endpoint is occupied, access was denied, or the receiver could not open it. It retries every five seconds. If the endpoint stays unavailable, this setup cannot use direct mode. |
| Incomplete setup | One or both event IDs are missing. Only registered types can count. |
| Rejected / PID mismatch | The client could not be identified as Hunt, attempted a request before initialization, or supplied a mismatched process ID. |
| No group / Unknown event | The SDK sent an event without an open group or without a matching registered type. |
| SDK version / Check SDK / Encrypted | This protocol version or message format is unsupported. |

If the banner stays at **Waiting for Hunt** throughout a match, the game may have failed to initialize its transport. If present, check the newest `%LOCALAPPDATA%\NVIDIA Corporation\GfeSDK\HuntGame_*.log` for `NVGSDK_ERR_LOAD_LIBRARY` from this run. The app itself does not read those logs.

**What to report** — the order of statuses you saw, the last tray message, expected and observed K/D, the Hunt build and NVIDIA App version. Include a current SDK error code if available. No game logs or clips are needed.

## Counting and limitations

- Each distinct `HUNTER_KILLED` or `PLAYER_DOWNED` request in a configured open group contributes one event. Another down after revival can count again. The receiver remembers the last 4,096 counted request IDs per connection.
- This mode has no map, match boundaries or extraction history. Totals persist across connections until exit. For comparison, the regular tracker with `--direct` can read map and match context from `Game.log`.
- OBS can capture the banner. The existing kill-only WebSocket feed at `ws://127.0.0.1:4080/v1/events` remains available. In this mode its legacy match counters span the running session. A down resets the streak. Optional WAV files can be placed in an adjacent `assets` folder.
- A Windows test client sent 500 kills, 500 downs and one repeated request. The receiver counted 500/500 and reported zero clips. Compatibility with a live Hunt installation and its NVIDIA components still needs testing. This is a community experiment with no claim of approval by the game publisher.

## Optional verification and build

The compact EXE is unsigned. Its SHA-256 digest is `C7254B7210DAF732D8C88369D08E2A7F6F90A0D22BD93CE4F094615743581930`. To check the extracted file in PowerShell, run `Get-FileHash .\hunt_no_overlay.exe -Algorithm SHA256`.

To build from source, use stable Rust for Windows x64 MSVC with Visual Studio C++ Build Tools and a Windows SDK. Run these commands from the repository's `rust` directory.

```powershell
cargo test --all-targets --locked --no-default-features
cargo build --release --locked --no-default-features --bin hunt_no_overlay
.\target\release\hunt_no_overlay.exe
```
