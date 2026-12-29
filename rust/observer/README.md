# Test NVIDIA Highlights with Hunt Observer

This Windows x64 console tool checks whether NVIDIA App sends Hunt's kill and down events to a second client while it keeps recording clips. **This is an experiment.** A successful connection alone does not establish that NVIDIA forwards events.

## Quick start

1. [Download the Windows ZIP](https://github.com/dealnotedev/dart_hunt_kda/raw/refs/heads/feature/nvidia-passive-observer/rust/observer/hunt_observer-windows-x64.zip) and extract it. The folder contains `hunt_observer.exe` and this guide. You can skip the download if you already have both files.
2. Exit Hunt Stats from the tray, especially any instance using `--direct`. Keep NVIDIA App and its overlay running. Enable **Hunter killed** and **Player downed** in Hunt. First confirm that NVIDIA saves both types of clips without the observer.
3. Open PowerShell in the extracted folder as your normal Windows user. Start one observer before launching Hunt.

```powershell
.\hunt_observer.exe --observe
```

4. Launch Hunt as usual. Leave the console open. If the pipe was unavailable before Hunt started, retry once from the main menu after the first observer has exited.
5. Check one known hunter kill and one time you were downed. Note the event order, then check both clips in the NVIDIA gallery. If recording stops, press **Enter** to exit the observer and repeat the check without it.

No Rust installation, administrator access, `Game.log` or Steam launch changes are needed. The `--observe` flag belongs to the observer. Running the EXE without it prints help and exits.

## Read the result

The console shows changes immediately and prints a status line every 15 seconds. Press **Enter** to finish. A connected session ends automatically after 60 minutes.

| Console output | What it tells you |
| --- | --- |
| `JOIN sent` | The observer sent its only outgoing message, identifying itself as `HuntStats/Observer`. |
| `joined=true` | The server confirmed this client's JOIN. |
| `sdk_peer=true` | The server announced the NVIDIA SDK endpoint. |
| `config=true` | At least one expected event name appeared in a configuration message. This does not increment K or D. |
| `HUNTER_KILLED`, `K` | A matching kill request arrived. |
| `PLAYER_DOWNED`, `D` | A matching down request arrived. Another down after revival can count again. |
| `to_sdk` | Number of counted requests explicitly addressed to `NvNode/SDKAPI`. |
| `duplicates` | Repeated request IDs ignored on this connection. |
| `+…ms` | Time since the observer started. It cannot measure latency from a shot on its own. |

**Positive result** — both event types match your play in order, and NVIDIA saves the corresponding clips. A rising `to_sdk` is evidence that the server also delivered requests addressed to the SDK. Repeat the test to check consistency.

**Connected but no events** — if `joined=true` and both clips exist while K and D remain zero, this connection did not receive recognizable events. Try a second run starting from the main menu and record the result.

**Inconclusive** — a missing pipe, access denial, no confirmed JOIN within 8 seconds, unsupported encryption or a disconnect prevents a reliable test. Copy the exact error. Leave Windows permissions and NVIDIA services unchanged.

## What to report

Copy the relevant console lines or the error, plus the following details. No raw game logs, videos or account information are needed.

```text
NVIDIA App version and GPU
Hunt version
Observer started before Hunt or in the main menu
Expected event order
Observed event order and final K, D, to_sdk, duplicates
Clips saved with and without the observer
```

The observer reads only frames delivered to its own connection. It never creates a server, issues recording commands or writes an event log. It does not verify which game produced a matching request, so treat counts as candidates until you compare them with your own gameplay. The observer does not update the Hunt Stats banner or OBS.

## Optional verification and source build

The bundled EXE is unsigned. Its SHA-256 digest is `5C7CC3541D0DAC2C3F7CF0810855B6DA2046EF45DDAF349CA2E1F564227D8B4B`. Check the extracted file in PowerShell with `Get-FileHash .\hunt_observer.exe -Algorithm SHA256`.

To build your own copy, use stable Rust for x64 MSVC, Visual Studio C++ Build Tools and a Windows SDK. From the repository's `rust` directory run the following commands.

```powershell
cargo test --locked --no-default-features --example hunt_observer
cargo build --release --locked --no-default-features --example hunt_observer
.\target\release\examples\hunt_observer.exe --observe
```

The tests run offline against synthetic frames. They cover both delivery and a confirmed JOIN without K/D. Live delivery by NVIDIA App still needs validation on the gaming PC.
