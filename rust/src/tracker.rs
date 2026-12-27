use crate::{
    audio, discovery,
    game_log::{Event, GameLog},
    server::Server,
    session::{Cue, Session, announcement},
};
use std::{
    path::PathBuf,
    sync::mpsc::{Receiver, RecvTimeoutError, SyncSender},
    time::Duration,
};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub session: Session,
    pub tracking: bool,
    pub obs_online: bool,
}

fn apply(
    session: &mut Session,
    events: Vec<Event>,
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

pub fn watch(mut path: Option<PathBuf>, stop: Receiver<()>, mut notify: impl FnMut(Snapshot)) {
    let mut server = None;
    let sounds = audio::start();
    let mut reader = GameLog::default();
    let mut state = Snapshot::default();
    let mut retry = 0;
    loop {
        let mut changed = false;
        if retry == 0 {
            if server.is_none() {
                server = Server::bind(4080).ok();
                state.obs_online = server.is_some();
                changed = state.obs_online;
            }
            if path.is_none() {
                path = discovery::find_log();
            }
        }
        retry = (retry + 1) % 5;

        if let Some(path) = &path {
            let result = reader.poll(path);
            changed |= state.tracking != result.is_ok();
            state.tracking = result.is_ok();
            if let Ok(events) = result {
                changed |= !events.is_empty();
                apply(&mut state.session, events, server.as_ref(), &sounds);
            }
        }
        if changed {
            notify(state.clone());
        }
        if !matches!(
            stop.recv_timeout(Duration::from_secs(1)),
            Err(RecvTimeoutError::Timeout)
        ) {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, io::Write, sync::mpsc};

    #[test]
    fn one_log_batch_keeps_sound_order_and_individual_kill_numbers() {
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
