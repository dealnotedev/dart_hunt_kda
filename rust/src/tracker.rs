use crate::{
    audio, discovery,
    game_log::{Event, GameLog},
    highlights::{self, Status, Update},
    log_watch::LogWatch,
    server::Server,
    session::{Cue, Session, announcement},
};
use std::{
    path::PathBuf,
    sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TryRecvError},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Nvidia,
    Direct,
    NoOverlay,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Detection {
    #[default]
    Waiting,
    Observed,
    Direct(Status),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub session: Session,
    pub no_overlay: bool,
    pub tracking: bool,
    pub highlights: Detection,
    pub obs_online: bool,
}

fn apply(
    session: &mut Session,
    events: impl IntoIterator<Item = Event>,
    server: Option<&Server>,
    sounds: &SyncSender<Cue>,
) {
    for event in events {
        let Some(cue) = session.apply(event) else {
            continue;
        };
        if let (
            Some(server),
            Cue::Kill {
                number,
                streak,
                total_streak,
            },
        ) = (server, cue)
        {
            server.publish_kill(announcement(number).1, number, streak, total_streak);
        }
        let _ = sounds.try_send(cue);
    }
}

pub fn watch(path: Option<PathBuf>, mode: Mode, stop: Receiver<()>, notify: impl FnMut(Snapshot)) {
    let run = |updates| track(path, mode, stop, updates, audio::start(), 4080, notify);
    // Select one source for the lifetime of the process. Even probing by
    // binding the pipe could prevent NVIDIA from starting its own recorder.
    match mode {
        Mode::Nvidia => run(None),
        Mode::Direct | Mode::NoOverlay => highlights::listen(|updates| run(Some(updates))),
    }
}

fn track(
    mut path: Option<PathBuf>,
    mode: Mode,
    stop: Receiver<()>,
    updates: Option<Receiver<Update>>,
    sounds: SyncSender<Cue>,
    port: u16,
    mut notify: impl FnMut(Snapshot),
) {
    let mut server = None;
    let mut changes = None;
    let mut reader = if updates.is_some() {
        GameLog::default()
    } else {
        GameLog::with_highlights()
    };
    let mut state = Snapshot {
        no_overlay: mode == Mode::NoOverlay,
        ..Snapshot::default()
    };
    if updates.is_some() {
        state.highlights = Detection::Direct(Status::Waiting);
    }
    let mut retry = Instant::now();
    let mut poll = retry;
    let mut combat = None;
    while matches!(stop.try_recv(), Err(TryRecvError::Empty)) {
        let mut changed = false;
        if Instant::now() >= retry {
            retry = Instant::now() + Duration::from_secs(5);
            if server.is_none() {
                server = Server::bind(port).ok();
                state.obs_online = server.is_some();
                changed = state.obs_online;
            }
            if !state.no_overlay && path.is_none() {
                path = discovery::find_log();
            }
            if updates.is_none() && changes.is_none() {
                changes = path.as_deref().and_then(LogWatch::open);
            }
        }
        // Direct mode drains already-written match boundaries before each
        // request. NVIDIA mode reads all records in their original order.
        if !state.no_overlay && (updates.is_none() || combat.is_some() || Instant::now() >= poll) {
            poll = Instant::now() + Duration::from_secs(1);
            if let Some(path) = &path {
                let result = reader.poll(path);
                changed |= state.tracking != result.is_ok();
                state.tracking = result.is_ok();
                if let Ok(events) = result {
                    changed |= !events.is_empty();
                    if updates.is_none()
                        && events
                            .iter()
                            .any(|event| matches!(event, Event::Kill | Event::Death))
                    {
                        state.highlights = Detection::Observed;
                    }
                    apply(&mut state.session, events, server.as_ref(), &sounds);
                } else if updates.is_none() {
                    state.highlights = Detection::Waiting;
                }
            }
        }
        if let Some(event) = combat.take() {
            apply(&mut state.session, [event], server.as_ref(), &sounds);
            changed = true;
        }
        if changed {
            notify(state.clone());
        }
        let Some(updates) = &updates else {
            // Also check every 100 ms in case the filesystem delayed or
            // dropped a notification. An unavailable watcher falls back to polling.
            if let Some(watch) = &changes {
                if watch.wait(100).is_err() {
                    changes = None;
                }
            } else if !matches!(
                stop.recv_timeout(Duration::from_millis(100)),
                Err(RecvTimeoutError::Timeout)
            ) {
                break;
            }
            continue;
        };
        match updates.recv_timeout(Duration::from_millis(100)) {
            Ok(Update::State(status)) => {
                state.highlights = Detection::Direct(status);
                notify(state.clone());
            }
            Ok(Update::Combat(event)) => combat = Some(event),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, io::Write, sync::mpsc};

    #[test]
    fn no_overlay_counts_direct_events_and_ignores_even_an_existing_log() {
        let path = std::env::temp_dir().join(format!("hunt-no-overlay-{}.log", std::process::id()));
        fs::write(
            &path,
            "CMetaMissionBag state: MissionStarted\nPrepareLevel 'levels/creek'\n",
        )
        .unwrap();
        let (_stop, shutdown) = mpsc::channel();
        let (tx, updates) = mpsc::channel();
        let (sounds, cues) = mpsc::sync_channel(16);
        let mut snapshots = Vec::new();
        for update in [
            Update::State(Status::Ready),
            Update::State(Status::InGroup),
            Update::State(Status::Live),
            Update::Combat(Event::Kill),
            Update::Combat(Event::Death),
            Update::State(Status::Waiting),
            Update::State(Status::Live),
            Update::Combat(Event::Kill),
        ] {
            tx.send(update).unwrap();
        }
        drop(tx);
        track(
            Some(path.clone()),
            Mode::NoOverlay,
            shutdown,
            Some(updates),
            sounds,
            0,
            |s| snapshots.push(s),
        );
        fs::remove_file(path).unwrap();
        assert!(
            snapshots
                .iter()
                .all(|s| s.no_overlay && !s.tracking && s.session.matches == 0)
        );
        let last = snapshots.last().unwrap();
        assert_eq!((last.session.kills, last.session.deaths), (2, 1));
        assert_eq!(last.highlights, Detection::Direct(Status::Live));
        assert_eq!(
            cues.try_iter().collect::<Vec<_>>(),
            [
                Cue::Kill {
                    number: 1,
                    streak: 1,
                    total_streak: 1
                },
                Cue::Death,
                Cue::Kill {
                    number: 2,
                    streak: 1,
                    total_streak: 1
                }
            ]
        );
    }

    #[test]
    fn nvidia_mode_follows_an_open_game_log_without_owning_the_pipe() {
        assert!(matches!(Mode::default(), Mode::Nvidia));
        let path = std::env::temp_dir().join(format!("hunt-live-{}.log", std::process::id()));
        let mut file = fs::File::create(&path).unwrap();
        const K: &str = "<21:20:01> [Geforce Experience] Saved video 'HUNTER_KILLED'";
        const D: &str = "<21:20:01> [Geforce Experience] Saved video 'PLAYER_DOWNED'";
        writeln!(file, "{K}\nCMetaMissionBag state: MissionStarted").unwrap();
        let (tx, rx) = mpsc::channel();
        let (stop, shutdown) = mpsc::channel();
        let (sounds, cues) = mpsc::sync_channel(128);
        let next = || rx.recv_timeout(Duration::from_secs(3)).unwrap();
        let input = path.clone();
        let worker = std::thread::spawn(move || {
            track(Some(input), Mode::Nvidia, shutdown, None, sounds, 0, |s| {
                let _ = tx.send(s);
            });
        });
        let initial = next();
        assert!(initial.tracking);
        assert_eq!(initial.highlights, Detection::Waiting);
        assert_eq!((initial.session.matches, initial.session.kills), (1, 0));

        let mut elapsed = Vec::new();
        for i in 0..100 {
            let start = Instant::now();
            // No newline after the highlight until the NEXT event.
            let record = if i % 4 < 2 { K } else { D };
            write!(file, "\r\n{record}").unwrap();
            let s = next();
            elapsed.push(start.elapsed());
            assert_eq!(s.highlights, Detection::Observed);
            assert_eq!(s.session.kills + s.session.deaths, i + 1);
        }
        elapsed.sort();
        eprintln!(
            "Synthetic append to snapshot, p50 {:?}, p95 {:?}",
            elapsed[49], elapsed[94]
        );
        write!(file, "\r\n{K}\r\n{D}\nCMetaMissionBag state: Empty\nCMetaMissionBag state: MissionStarted\n{K}").unwrap();
        let mut s = next().session;
        while s.kills + s.deaths < 103 {
            s = next().session;
        }
        assert_eq!(
            (s.kills, s.deaths, s.matches, s.match_kills, s.match_deaths),
            (52, 51, 2, 1, 0)
        );
        drop(stop);
        worker.join().unwrap();
        assert_eq!(cues.try_iter().count(), 103);
        drop(file);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn only_live_events_count_even_if_the_same_kills_are_logged() {
        let path = std::env::temp_dir().join(format!("hunt-batch-{}.log", std::process::id()));
        fs::write(&path, "Saved video 'HUNTER_KILLED'\n").unwrap();
        let mut reader = GameLog::default();
        assert!(reader.poll(&path).unwrap().is_empty());
        let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();
        writeln!(
            file,
            "PrepareLevel 'levels/civilwar'\nCMetaMissionBag state: MissionStarted\n\
                        Saved video 'HUNTER_KILLED'\nSaved video 'PLAYER_DOWNED'\n\
                        Failed to save video 'HUNTER_KILLED': NVGSDK_ERR_IPC_FAILED"
        )
        .unwrap();
        drop(file);
        let mut session = Session::default();
        let (sounds, cues) = mpsc::sync_channel(5);
        apply(&mut session, reader.poll(&path).unwrap(), None, &sounds);
        assert_eq!((session.matches, session.kills, session.deaths), (1, 0, 0));
        apply(
            &mut session,
            [Event::Kill, Event::Death, Event::Kill],
            None,
            &sounds,
        );
        assert!(reader.poll(&path).unwrap().is_empty());
        fs::remove_file(path).unwrap();
        assert_eq!((session.matches, session.kills, session.deaths), (1, 2, 1));
        assert_eq!(
            cues.try_iter().collect::<Vec<_>>(),
            [
                Cue::Map("civilwar"),
                Cue::Kill {
                    number: 1,
                    streak: 1,
                    total_streak: 1
                },
                Cue::Death,
                Cue::Kill {
                    number: 2,
                    streak: 1,
                    total_streak: 1
                },
            ]
        );
    }
}
