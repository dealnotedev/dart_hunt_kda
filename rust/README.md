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

## Tracking a session

Keep the tracker running across game restarts. On launch it reads the current log in order. An active game appears as one match with zero kills and deaths. Old results, sounds and OBS events are skipped. Exiting the tracker resets the session. Statistics stay in memory. The app writes neither `stats.txt` nor a diagnostic log.

| Situation | Decision |
| --- | --- |
| Joining a game | A playable level and `MissionStarted` are both required. After a lobby is identified they may arrive in either order. A mission restored in the menu does not start a match. |
| Reconnect or game crash | The latest unfinished lobby survives a menu visit or log replacement. Rejoining that ID keeps the match, all counters, both streaks and history. A different ID starts a new match even on the same map. |
| Missing ID on either side | Require the same map and a confirmed `MissionReconnectSuccess` or reconnect fast-forward. A reconnect offer alone is insufficient. |
| Shooting range | A local range mission, its loading banner or `levels/shooting` stops scoring. Range and menu highlights and results are ignored. A UI mention alone has no effect. |
| Highlights | Count each saved or failed NVIDIA kill or down in an active match, including separate events with identical timestamps. |
| End of play | `ContentsDumped` and `Empty` stop scoring. One EAC result can still arrive before the next level. `MissionRequested` means extraction. `UserRequested` and `GameSessionEnded` mean loss. Unknown reasons and crashes leave the result open. |

A video record has no lobby ID. A delayed range highlight first delivered during the next active match cannot be distinguished from live play. If the game omits a required level or start record, the tracker waits for a valid one. See the [shared rules](../docs/tracker.md) and [scenario checks and limits](../docs/audits/tracker/2026-12-27-scenarios.md).

### Extending the tracker

1. [GameLog](src/game_log.rs) polls once a second. It keeps partial records as bytes and commits the cursor only after a successful read. A complete video name can arrive before its newline and is delivered once. A temporary read failure keeps the cursor.
2. [The parser](src/parser.rs) maps individual records to typed events. Add anonymized positive and negative records here when a new game build changes its log format.
3. [MatchTracker](src/match_tracker.rs) decides which events count. The desktop app uses `restore` for startup and `log_replaced` before processing a replacement. Extend the transitions and [scenario tests](tests/match_scenarios.rs) together. [Session](src/session.rs) updates counters only for accepted changes.
4. [The watcher](src/tracker.rs) publishes live kills to OBS, queues sounds and updates the banner once per changed batch. A full audio queue can skip a sound without delaying scoring or OBS.

The reader checks the first 256 bytes and up to 256 bytes before the cursor on growth, metadata changes and every tenth idle poll. Truncation or a sample mismatch discards the unfinished line and starts a new file. A rewrite with identical samples can go undetected. Rewriting old events after truncation can count them again.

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

## Offline replay

Run in `rust/` to process backups and the current log as live input. The example uses the same reader, parser and match tracker as the app. It signals a replacement between files, leaves the logs untouched and runs without the window, audio or OBS.

```powershell
cargo run --locked --release --example replay_tracker -- 'D:\SteamLibrary\steamapps\common\Hunt Showdown 1896\user'
```

You can also supply a `LogBackups` directory or individual files in chronological order. Directory mode sorts backups by launch time and reads `Game.log` last. If any launch date is missing it orders the backups by modification time. For copied files with unreliable dates, specify their order explicitly.

Add `--trace` immediately after `--` for one CSV row per accepted match or score change. Columns are action, matches, kills, deaths, match kills, match deaths, session streak, match streak, active and history (`1` for extraction, `0` for loss). Rows contain no player or lobby IDs.

The 27 December 2026 comparison of 43 backups and the current log matched Flutter across all 1,333 changes. Both counted 277 matches, 2 resumes, 415 kills, 363 downs, 72 extractions, 204 losses and one unresolved match. The range and menu excluded four kills and five downs. Startup and subsequent counts also agreed at 8,580 event boundaries within the files. These counts apply to that snapshot only.

## Tests

Run these commands inside `rust/`.

```powershell
cargo test --all-targets --locked
cargo clippy --all-targets --locked -- -D warnings
cargo fmt --all --check
```
