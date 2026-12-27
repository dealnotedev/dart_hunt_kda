use crate::{
    audio::{self, Cue, announcement},
    discovery,
    server::Server,
};
use hunt_stats::{
    Change, MatchTracker,
    game_log::{Batch, GameLog},
    session::Session,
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

/// Return whether visible statistics changed. Only send accepted live events
/// to OBS and audio. Capture each kill's numbers before processing the next line.
fn apply(
    tracker: &mut MatchTracker,
    batch: Batch,
    server: Option<&Server>,
    sounds: &SyncSender<Cue>,
) -> bool {
    let events = match batch {
        Batch::Initial(events) => {
            *tracker = MatchTracker::restore(events);
            return tracker.is_active();
        }
        Batch::Replaced(events) => {
            tracker.log_replaced();
            events
        }
        Batch::Appended(events) => events,
    };
    let mut changed = false;
    for event in events {
        let Some(change) = tracker.apply(event) else {
            continue;
        };
        let cue = match change {
            Change::MapLoaded => Cue::Map(match tracker.map() {
                Some("levels/creek") => "creek",
                Some("levels/colorado") => "colorado",
                Some("levels/cemetery") => "cemetery",
                Some("levels/civilwar") => "civilwar",
                _ => continue,
            }),
            Change::Resumed => continue,
            Change::Started | Change::Finished(_) => {
                changed = true;
                continue;
            }
            Change::Death => {
                changed = true;
                Cue::Death
            }
            Change::Kill => {
                changed = true;
                let s = tracker.session();
                if let Some(server) = server {
                    server.publish_kill(
                        announcement(s.match_kills).1,
                        s.match_kills,
                        s.match_streak,
                        s.streak,
                    );
                }
                Cue::Kill(s.match_kills)
            }
        };
        let _ = sounds.try_send(cue);
    }
    changed
}

pub fn watch(mut path: Option<PathBuf>, stop: Receiver<()>, mut notify: impl FnMut(Snapshot)) {
    let mut server = None;
    let sounds = audio::start();
    let mut reader = GameLog::default();
    let mut tracker = MatchTracker::default();
    let mut tracking = false;
    let mut retry = 0;
    loop {
        let mut changed = false;
        if retry == 0 {
            if server.is_none() {
                server = Server::bind(4080).ok();
                changed = server.is_some();
            }
            if path.is_none() {
                path = discovery::find_log();
            }
        }
        retry = (retry + 1) % 5;

        if let Some(path) = &path {
            let result = reader.poll(path);
            changed |= tracking != result.is_ok();
            tracking = result.is_ok();
            if let Ok(batch) = result {
                changed |= apply(&mut tracker, batch, server.as_ref(), &sounds);
            }
        }
        if changed {
            notify(Snapshot {
                session: tracker.session().clone(),
                tracking,
                obs_online: server.is_some(),
            });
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
    use hunt_stats::parser::Event;
    use serde_json::{Value, json};
    use std::{fs, io::Write, net::TcpStream, sync::mpsc};

    const ENTER: &str = "<01:12:19> [Hunt Online] [CG] CGameLobby::OnGameStarting() Lobby: 101\n\
        <01:12:27> [CryNetwork] 4 Game_Context ==== PrepareLevel 'levels/civilwar' (client) ====\n\
        <01:12:28> Level system is loading \"levels/civilwar\"\n\
        <01:12:43> CMetaMissionBag state: MissionStarted\n";
    const KILL: &str = "<01:14:09> [Geforce Experience] Saved video 'HUNTER_KILLED'";
    const DEATH: &str = "<01:14:22> [Geforce Experience] Saved video 'PLAYER_DOWNED'";

    #[test]
    fn one_log_batch_keeps_sound_order_and_individual_kill_numbers() {
        let path = std::env::temp_dir().join(format!("hunt-batch-{}.log", std::process::id()));
        fs::write(&path, format!("{KILL}\n")).unwrap();
        let mut reader = GameLog::default();
        let mut tracker = MatchTracker::default();
        let (sounds, cues) = mpsc::sync_channel(5);
        assert!(!apply(
            &mut tracker,
            reader.poll(&path).unwrap(),
            None,
            &sounds
        ));
        let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();
        writeln!(
            file,
            "{ENTER}{KILL}\n{DEATH}\n\
            <01:15:00> [Error] [Geforce Experience] Failed to save video 'HUNTER_KILLED': NVGSDK_ERR_IPC_FAILED"
        )
        .unwrap();
        drop(file);
        assert!(apply(
            &mut tracker,
            reader.poll(&path).unwrap(),
            None,
            &sounds
        ));
        assert!(!apply(
            &mut tracker,
            reader.poll(&path).unwrap(),
            None,
            &sounds
        ));
        fs::remove_file(path).unwrap();
        let s = tracker.session();
        assert_eq!((s.matches, s.kills, s.deaths), (1, 2, 1));
        assert_eq!(
            cues.try_iter().collect::<Vec<_>>(),
            [Cue::Map("civilwar"), Cue::Kill(1), Cue::Death, Cue::Kill(2),]
        );
    }

    #[test]
    fn restart_and_range_share_one_filter_for_obs_audio_and_banner() {
        let server = Server::bind(0).unwrap();
        let stream = TcpStream::connect(server.addr).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let url = format!("ws://{}/v1/events", server.addr);
        let (mut obs, _) = tungstenite::client(url, stream).unwrap();
        let mut message =
            || -> Value { serde_json::from_str(obs.read().unwrap().to_text().unwrap()).unwrap() };
        assert_eq!(message()["type"], "ready");

        let path = std::env::temp_dir().join(format!("hunt-obs-{}.log", std::process::id()));
        let mut reader = GameLog::default();
        let mut tracker = MatchTracker::default();
        let (sounds, cues) = mpsc::sync_channel(8);
        let mut poll = |tracker: &mut MatchTracker| {
            apply(tracker, reader.poll(&path).unwrap(), Some(&server), &sounds)
        };
        // A complete highlight in the startup snapshot has no line ending yet.
        fs::write(&path, format!("{ENTER}{KILL}")).unwrap();
        assert!(poll(&mut tracker));
        assert!(cues.try_recv().is_err());
        assert_eq!(tracker.session().kills, 0);
        write!(
            fs::OpenOptions::new().append(true).open(&path).unwrap(),
            "\r\n{KILL}"
        )
        .unwrap();
        assert!(poll(&mut tracker));
        assert_eq!(message()["in_match"], 1);

        fs::write(
            &path,
            format!(
                "<01:17:29> PrepareLevel 'menu' (server)\n\
             <01:17:35> CMetaMissionBag state: MissionStarted\n\
             <01:17:44> [Warning] [ReconnectFlow] [Reconnect] [MissionReconnectSuccess]\n\
             <01:17:44> [Hunt Online] [CG] CGameLobby::OnGameStarting() Lobby: 101\n\
             <01:17:47> CMetaMissionBag state: MissionStarted\n\
             <01:17:47> PrepareLevel 'levels/civilwar' (client)\n\
             {DEATH}\n{KILL}\n\
             <01:28:57> [EAC] Client disconnected by server. Cause : MissionRequested. Reason: .\n\
             <01:29:12> PrepareLevel 'menu' (server)\n\
             <01:30:00> [LocalMission|ShootingRange] Successfully generated local mission data!\n\
             <01:30:01> PrepareLevel 'levels/shooting' (server)\n\
             <01:30:02> CMetaMissionBag state: MissionStarted\n\
             {KILL}\n{DEATH}\n<01:32:01> PrepareLevel 'menu' (server)\n{KILL}\n"
            ),
        )
        .unwrap();
        assert!(poll(&mut tracker));
        fs::remove_file(&path).unwrap();
        let s = tracker.session();
        assert_eq!((s.matches, s.match_kills, s.match_deaths), (1, 2, 1));
        assert_eq!(s.history, [true]);
        assert!(!tracker.is_active());
        assert_eq!(
            message(),
            json!({
                "version":1, "type":"kill", "text":"Double Kill", "in_match":2,
                "in_match_streak":1, "total_streak":1
            })
        );
        assert_eq!(
            cues.try_iter().collect::<Vec<_>>(),
            [Cue::Kill(1), Cue::Death, Cue::Kill(2),]
        );
        // A sentinel verifies no range kill or startup replay was queued.
        server.publish_kill("end", 0, 0, 0);
        assert_eq!(message()["text"], "end");
    }

    #[test]
    fn full_sound_queue_does_not_block_scoring_or_the_result() {
        let mut tracker =
            MatchTracker::restore([Event::Map("levels/creek".into()), Event::Started]);
        let (sounds, cues) = mpsc::sync_channel(1);
        let events = vec![
            Event::Kill,
            Event::Kill,
            Event::Death,
            Event::Kill,
            Event::Finished(true),
        ];
        assert!(apply(&mut tracker, Batch::Appended(events), None, &sounds));
        assert_eq!(cues.try_iter().collect::<Vec<_>>(), [Cue::Kill(1)]);
        let s = tracker.session();
        assert_eq!((s.kills, s.deaths, s.match_streak, s.streak), (3, 1, 1, 1));
        assert_eq!(s.history, [true]);
    }

    #[test]
    fn unchanged_or_ignored_events_do_not_redraw_the_banner() {
        let mut tracker = MatchTracker::default();
        let (sounds, cues) = mpsc::sync_channel(1);
        let events = vec![
            Event::Map("levels/shooting".into()),
            Event::Started,
            Event::Death,
            Event::Kill,
            Event::Finished(false),
        ];
        assert!(!apply(&mut tracker, Batch::Appended(events), None, &sounds));
        assert!(cues.try_recv().is_err());
    }
}
