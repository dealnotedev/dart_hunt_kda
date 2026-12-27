## What is this?

![Session statistics](./screens/kda_preview.png)

A minimal application for displaying **Hunt: Showdown** statistics for the current session.

The Flutter app in this directory is the main version. The [Rust version](./rust/README.md) uses the same WAV files in [assets](./assets/).

## Available statistics

- Number of matches
- Deaths, including a separate count for the current match
- Kills, including a separate count for the current match
- K/D ratio
- Match results in chronological order: successful extraction or death

> [!TIP]
> Place a `kill.wav` or `death.wav` file in the assets directory to play a sound when you get a kill or die.

## Setup

1. Download the latest application version (2.0.0 or later) from GitHub [Releases](https://github.com/dealnotedev/dart_hunt_kda/releases).
2. Enable more detailed game logs by adding `+log_writetofileverbosity 3` to the game's launch options in Steam.

   ![Steam launch options](./screens/steam.png)

3. Enable **Nvidia Highlights** recording for **Hunter killed** and **Player downed**. There is currently no solution for Radeon or other GPUs.
4. Optionally, clear `\steamapps\common\Hunt Showdown\user\logbackups` periodically to remove accumulated old logs.

> [!TIP]
> To capture the statistics banner in OBS on Windows 11, use the `Windows 10 (1903 and up)` capture method.

![OBS capture method](./screens/obs_capture.png)

## OBS kill events

Hunt Stats publishes live kills at `ws://127.0.0.1:4080/v1/events`.
Any number of OBS sources may connect; they receive the same new events and
reconnect if Hunt Stats restarts. No previous kills are replayed to new clients.
The listener belongs to Hunt Stats, so OBS sources do not compete for port 4080.
This replaces the old outgoing HTTP `/kill` requests. Updating both applications
is required. Tracking and local statistics still work without connected sources.

## Diagnostics

The application starts a fresh UTF-8 `hunt_stats.log` beside its `.exe` at every
launch, regardless of the working directory. The application directory
must be writable. The log records Steam libraries, candidate and selected
`Game.log` paths, the selection source (Steam or `settings.json`), initial mission
state, new log data, recognized events, statistics, `stats.txt` writes, audio,
WebSocket connections and broadcasts, startup/shutdown, and errors with stacks.
A heartbeat records reader progress and counters every minute, even when
`Game.log` does not change.

For zero statistics, run the application, play a match, and copy `hunt_stats.log`
before restarting. Existing kills and deaths are not replayed on startup.

If automatic Steam discovery fails, `settings.json` is checked beside the
executable and then in the working directory every five seconds. Its `hunt_path`
must point to the game directory.
