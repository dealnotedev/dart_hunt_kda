## Test Hunt Stats with NVIDIA Overlay off

[Download Hunt No Overlay for Windows x64](https://github.com/dealnotedev/dart_hunt_kda/raw/refs/heads/feature/nvidia-passive-observer/rust/no-overlay/hunt_no_overlay-windows-x64.zip) · [Setup and troubleshooting](./rust/no-overlay/README.md)

Exit Hunt and the old observer. Extract the ZIP, run `hunt_no_overlay.exe`, wait for **Waiting for Hunt**, then launch the game normally. The banner counts session kills and downs directly from the game's Highlights requests. It uses no Game.log or extra Steam launch options. It needs a free local endpoint and a working game-side SDK transport. This mode does not record NVIDIA clips.

## Earlier experiment with NVIDIA Overlay on

[Download the Windows x64 ZIP](https://github.com/dealnotedev/dart_hunt_kda/raw/refs/heads/feature/nvidia-passive-observer/rust/observer/hunt_observer-windows-x64.zip) · [English test guide](./rust/observer/README.md)

Extract the ZIP and run `.\hunt_observer.exe --observe` in PowerShell. This experiment checks whether NVIDIA App delivers kill and down events to a second client while keeping its own clips. It needs no Game.log or changes to Hunt's launch options. The setup below applies to the regular tracker.

## What is this?

![Session statistics](./screens/kda_preview.png)

A minimal application for displaying **Hunt: Showdown** statistics for the current session.

The setup below is for the Flutter app. The [native Windows version](./rust/README.md) also runs alongside NVIDIA Highlights by default. Its optional `--direct` mode is for use without NVIDIA clip recording.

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
