# Flutter tracker

The Flutter application tracks one session per run. Keep the tracker running
through game crashes and reconnects. The [archive audit](audits/tracker/2026-12-27.md)
records the evidence, edge cases and performance measurements for these rules.

## Data flow

1. [HuntFinder](../lib/hunt_finder.dart) selects the most recently modified
   `Game.log` across Steam libraries and both game folder names. It falls back
   to the two settings locations. The engine retries discovery every five
   seconds until it finds a file. It then follows that path for this session.
2. [GameLogReader](../lib/game_log_reader.dart) consumes a snapshot at each
   poll. It retains the byte offset, incomplete UTF-8 and an unfinished line.
   A complete NVIDIA video name in quotes may be delivered before the newline.
   The subsequent suffix and terminator cannot deliver the event twice.
3. [GameLogParser](../lib/tracking/game_log_parser.dart) returns one typed
   event or `null`. It checks the source before matching the record's syntax.
   Most lines require no allocation of tokens or regular expression matches.
4. [MatchTracker](../lib/tracking/match_tracker.dart) consumes events in file
   order and updates [HuntBundle](../lib/hunt_bundle.dart). Its inputs and
   outputs are synchronous. It has no file, clock, Flutter or audio dependency.
5. [TrackerEngine](../lib/tracker.dart) sends accepted changes to the UI,
   kill stream, OBS and audio queue. It serializes `stats.txt` writes once per
   changed read batch. A delayed sound cannot change the captured streak or
   prevent another kill reaching OBS. The WebSocket payload stays at version 1.

## What counts

| Observation | Decision |
| --- | --- |
| Startup snapshot | Scan with `MatchTracker(initialScan: true)`, then call `finishInitialScan()`. An active game counts as one match with zero live kills and deaths. Skip old results, sounds and OBS events. |
| `CGameLobby::OnGameStarting()` | Remember the incoming lobby ID as a string. The ID can also come from `eLFSMI_ReconnectFastforward`. A connection attempt alone earns no match. |
| `PrepareLevel` or `Level system is loading` | Normalize quotes and case. A playable level plus `CMetaMissionBag state: MissionStarted` activates scoring. A bag restored in the menu is insufficient. After a lobby is identified the bag may arrive before its level. |
| Repeated active bag, duplicate map record | No change to counters. The two level formats can appear together. |
| Same unfinished lobby | Resume once the level and mission are ready. Preserve match count, K/D, per-match counts, both streaks and history. |
| Different lobby | Start a new match even on the same map. Roll current numbers into totals. Reset the per-match streak. Only a death resets the overall streak. |
| Missing lobby ID on either side | Resume only with a positive `MissionReconnectSuccess` or reconnect fast-forward and the same map. A reconnect offer, menu check or matching map alone cannot establish identity. |
| `[LocalMission\|ShootingRange]`, loading banner for `levels/shooting`, or the shooting level | Stop scoring immediately. Ignore highlights and outcomes until another playable level and mission start. A UI mention of the range does nothing. |
| `Saved` or `Failed to save` NVIDIA video in an active game | `HUNTER_KILLED` increments kills and both streaks. `PLAYER_DOWNED` increments deaths and resets both streaks. The failure refers to saving the video. Two identical lines at the same second can be separate kills. |
| `ContentsDumped` or `Empty` during play | Close scoring. EAC may still supply one terminal result before the next level. |
| `MissionRequested` | Record extraction once. Ignore trailing bag updates and repeated disconnects. |
| `UserRequested` or `GameSessionEnded` | Record loss once, following the existing result convention. A down alone never decides a result. |
| `Unknown`, `NetServerShutdown`, crash or missing result | Do not invent an outcome. A menu or log replacement stops live scoring but retains the last unfinished match as a reconnect candidate. |

**Limits.** Only the latest unfinished match is resumable. The tracker keeps
no persistent session checkpoint. A log lacking a playable level or a valid
mission start cannot authorize scoring. A new training level would need an
explicit exclusion. Results use the game's disconnect reason as a proxy.
A manual exit may have a different meaning to the player.

## File replacement

The engine calls `logReplaced()` before consuming a new log. Truncation or a
mismatch in the first 256 bytes or the 256 bytes before the cursor resets the
reader and discards its incomplete line. A missing file preserves the cursor
for a retry. The reader checks the samples on growth or changed metadata, and
every tenth idle poll because Windows may defer timestamps. Two different
files sharing both samples can look alike. This trade-off bounds the extra
I/O and keeps the normal path incremental.

## Verify or extend

Run from the repository root with Flutter dependencies installed. For replay,
pass the Hunt user directory, its LogBackups directory, or individual files in
chronological order. Directory mode sorts game backups by launch timestamp,
falls back to modification time, and reads the current log last if present.

```powershell
flutter test --no-pub
flutter analyze --no-pub
dart tool/replay_tracker.dart 'D:\SteamLibrary\steamapps\common\Hunt Showdown 1896\user'
```

Replay treats all supplied bytes as live input and signals a log replacement
between files. It prints aggregate numbers only. It never connects to OBS,
plays sounds, writes statistics or changes the game files.

For a new log format, add a minimal anonymized positive and negative example
in [match_tracker_test.dart](../test/match_tracker_test.dart). Map the form
to an existing event where possible. For a new decision, extend the sealed
event family, the exhaustive state transition and the bundle update. Keep
output effects in the engine. Check [reader tests](../test/game_log_reader_test.dart)
for record boundaries and [engine tests](../test/tracker_engine_test.dart)
for file, sound and OBS behavior. Compare replay counts against the same
input files before and after a change. Never commit original logs.
