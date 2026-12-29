//! Experimental second client. Never creates a server or claims an SDK role.
//! One presence announcement, then only reads frames delivered on its own handle.
#[allow(dead_code)]
#[path = "../src/highlights/wire.rs"]
mod wire;

use std::{
    collections::VecDeque,
    fs::{File, OpenOptions},
    io::{self, ErrorKind, IsTerminal, Read, Write},
    os::windows::fs::OpenOptionsExt,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{Storage::FileSystem::SECURITY_IDENTIFICATION, System::Com::CoCreateGuid},
    core::GUID,
};
use wire::{Fields, Msg};

const PIPE: &str = r"\\.\pipe\NvMessageBusBroadcast";
const MAX_FRAME: usize = 4 * 1024 * 1024;
const SYSTEM: &str = "HuntStats";
const MODULE: &str = "Observer";

fn open(name: &str) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .security_qos_flags(SECURITY_IDENTIFICATION)
        .open(name)
}

fn announce(writer: &mut impl Write) -> io::Result<String> {
    let mut guid = GUID::default();
    // SAFETY: Windows initializes the UUID at this valid output address.
    if unsafe { CoCreateGuid(&mut guid) } < 0 {
        return Err(io::Error::other("Cannot create JOIN ID"));
    }
    let [a, b, c, d, e, f, g, h] = guid.data4;
    let id = format!(
        "{:08x}-{:04x}-{:04x}-{a:02x}{b:02x}-{c:02x}{d:02x}{e:02x}{f:02x}{g:02x}{h:02x}",
        guid.data1, guid.data2, guid.data3
    );
    let hello = Msg::default()
        .put(1, &id)
        .put(2, SYSTEM)
        .put(3, MODULE)
        .num(5, 1);
    let mut frame = (hello.0.len() as u32).to_be_bytes().to_vec();
    frame.extend_from_slice(&hello.0);
    writer.write_all(&frame)?;
    Ok(id)
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Stats {
    joined: bool,
    sdk_peer: bool,
    configured: bool,
    kills: u64,
    downs: u64,
    duplicates: u64,
    addressed_to_sdk: u64,
}

#[derive(Default)]
struct Observer {
    stats: Stats,
    // Retain only recent matching request tokens. Never print IDs or payloads.
    seen: VecDeque<String>,
}

fn sdk_peer(peer: &Fields<'_>, system: u32, module: u32) -> bool {
    peer.get(system) == Some(b"NvNode") && peer.get(module) == Some(b"SDKAPI")
}

impl Observer {
    fn receive(&mut self, frame: &[u8], reference: &str) -> io::Result<()> {
        let bus = Fields::parse(frame)?;
        if bus.get(22).is_some() || bus.get(200).is_some() {
            return Err(io::Error::new(
                ErrorKind::Unsupported,
                "Encrypted transport unsupported",
            ));
        }
        if bus.get(10) == Some(reference.as_bytes())
            && let Some(status) = bus.get(21)
        {
            let code = Fields::parse(status)?.num(1);
            if code == Some(2) {
                self.stats.joined = true;
                for peer in bus.all(15) {
                    self.stats.sdk_peer |= sdk_peer(&Fields::parse(peer)?, 1, 2);
                }
            }
            return Ok(());
        }
        if bus.num(5) == Some(1) {
            self.stats.sdk_peer |= sdk_peer(&bus, 2, 3);
            return Ok(());
        }
        if !self.stats.joined {
            return Ok(());
        }
        let Some(generic) = bus.get(20) else {
            return Ok(());
        };
        let to_sdk = sdk_peer(&bus, 6, 7);
        // Only consider SDKAPI deliveries, broadcasts, or our own address.
        if !to_sdk && !matches!(bus.get(6), None | Some([]) | Some(b"HuntStats")) {
            return Ok(());
        }
        let Ok(msg) = Fields::parse(generic) else {
            return Ok(());
        };
        if msg.num(1) != Some(1) {
            return Ok(());
        }
        let Some(request) = msg
            .get(2)
            .and_then(|data| Fields::parse(data).ok())
            .and_then(|m| m.get(1))
            .and_then(|bytes| Fields::parse(bytes).ok())
        else {
            return Ok(());
        };
        if request.num(1) != Some(1) || request.num(2).is_none() || request.num(5).is_none() {
            return Ok(());
        }
        if let Some(config) = request.get(16) {
            if let Ok(config) = Fields::parse(config) {
                self.stats.configured |= config
                    .all(3)
                    .filter_map(|item| Fields::parse(item).ok())
                    .any(|d| matches!(d.get(1), Some(b"HUNTER_KILLED" | b"PLAYER_DOWNED")));
            }
            return Ok(());
        }
        let Some(video) = request.get(14).and_then(|bytes| Fields::parse(bytes).ok()) else {
            return Ok(());
        };
        let kill = match video.get(3) {
            Some(b"HUNTER_KILLED") => true,
            Some(b"PLAYER_DOWNED") => false,
            _ => return Ok(()),
        };
        let (Ok(id), Ok(_)) = (bus.text(1), video.text(2)) else {
            return Ok(());
        };
        if self.seen.iter().any(|old| old == id) {
            self.stats.duplicates += 1;
            return Ok(());
        }
        if self.seen.len() == 4096 {
            self.seen.pop_front();
        }
        self.seen.push_back(id.to_owned());
        if kill {
            self.stats.kills += 1;
        } else {
            self.stats.downs += 1;
        }
        self.stats.addressed_to_sdk += u64::from(to_sdk);
        Ok(())
    }
}

fn listen(
    reader: &mut impl Read,
    reference: &str,
    mut report: impl FnMut(Stats),
) -> io::Result<()> {
    let mut observer = Observer::default();
    let mut frame = Vec::new();
    loop {
        let mut header = [0; 4];
        reader.read_exact(&mut header)?;
        let size = u32::from_be_bytes(header) as usize;
        if !(1..=MAX_FRAME).contains(&size) {
            return Err(ErrorKind::InvalidData.into());
        }
        frame.resize(size, 0);
        reader.read_exact(&mut frame)?;
        let previous = observer.stats;
        observer.receive(&frame, reference)?;
        if previous != observer.stats {
            report(observer.stats);
        }
    }
}

enum Notice {
    Sent,
    Update(Stats),
    Closed(io::Error),
    Stop,
}

fn connect(tx: &mpsc::SyncSender<Notice>) -> io::Result<()> {
    let mut file = open(PIPE)?;
    let id = announce(&mut file)?;
    let _ = tx.send(Notice::Sent);
    listen(&mut file, &id, |stats| {
        let _ = tx.send(Notice::Update(stats));
    })
}

fn run() -> io::Result<()> {
    let started = Instant::now();
    let (tx, rx) = mpsc::sync_channel(64);
    let end = tx.clone();
    thread::spawn(move || {
        if let Err(e) = connect(&tx) {
            let _ = tx.send(Notice::Closed(e));
        }
    });
    if io::stdin().is_terminal() {
        thread::spawn(move || {
            let _ = io::stdin().read_line(&mut String::new());
            let _ = end.send(Notice::Stop);
        });
    }
    println!("Hunt observer | experimental | Enter to stop | 60 min limit");
    println!(
        "Only exact SDK video requests count as candidates. Check them against your own Hunt clips."
    );
    let mut stats = Stats::default();
    let mut heartbeat = started + Duration::from_secs(15);
    loop {
        let limit = if stats.joined { 3600 } else { 8 };
        let deadline = started + Duration::from_secs(limit);
        let remaining = deadline
            .min(heartbeat)
            .saturating_duration_since(Instant::now());
        match rx.recv_timeout(remaining) {
            Ok(Notice::Sent) => {
                println!("JOIN sent as HuntStats/Observer. Waiting for confirmation.")
            }
            Ok(Notice::Update(update)) => {
                let label = if update.kills > stats.kills {
                    "HUNTER_KILLED"
                } else if update.downs > stats.downs {
                    "PLAYER_DOWNED"
                } else if update.duplicates > stats.duplicates {
                    "duplicate"
                } else {
                    "status"
                };
                println!(
                    "+{}ms {label}  joined={} sdk_peer={} config={} K={} D={} to_sdk={} duplicates={}",
                    started.elapsed().as_millis(),
                    update.joined,
                    update.sdk_peer,
                    update.configured,
                    update.kills,
                    update.downs,
                    update.addressed_to_sdk,
                    update.duplicates
                );
                stats = update;
            }
            Ok(Notice::Closed(e)) => {
                eprintln!("Last state: {stats:?}");
                return Err(e);
            }
            Ok(Notice::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if Instant::now() >= deadline {
            if !stats.joined {
                return Err(io::Error::new(
                    ErrorKind::TimedOut,
                    "No confirmed JOIN in 8 s",
                ));
            }
            break;
        }
        if Instant::now() >= heartbeat {
            println!(
                "+{}s  joined={} sdk_peer={} config={} K={} D={} to_sdk={} duplicates={}",
                started.elapsed().as_secs(),
                stats.joined,
                stats.sdk_peer,
                stats.configured,
                stats.kills,
                stats.downs,
                stats.addressed_to_sdk,
                stats.duplicates
            );
            heartbeat = Instant::now() + Duration::from_secs(15);
        }
    }
    println!(
        "Finished. Candidate K={} D={} to_sdk={} duplicates={}",
        stats.kills, stats.downs, stats.addressed_to_sdk, stats.duplicates
    );
    Ok(())
}

fn main() -> std::process::ExitCode {
    if std::env::args_os().skip(1).ne(["--observe"]) {
        println!(
            "Usage: hunt_observer.exe --observe\nSends one JOIN on an existing local bus. No server, Game.log or recording."
        );
        return std::process::ExitCode::SUCCESS;
    }
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Observer stopped: {e}. No fallback. No recording settings changed.");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ack(reference: &str) -> Msg {
        Msg::default()
            .put(10, reference)
            .put(21, Msg::default().num(1, 2))
            .put(15, Msg::default().put(1, "NvNode").put(2, "SDKAPI"))
    }

    fn request(id: &str, method: u32, body: Msg) -> Msg {
        let req = Msg::default()
            .num(1, 1)
            .num(2, 0)
            .num(5, 1)
            .put(method, body);
        let payload = Msg::default().put(1, req);
        Msg::default()
            .put(1, id)
            .put(2, "game")
            .put(3, "test")
            .put(6, "NvNode")
            .put(7, "SDKAPI")
            .put(20, Msg::default().num(1, 1).put(2, payload))
    }

    fn event(id: &str, name: &str) -> Msg {
        request(id, 14, Msg::default().put(2, "g").put(3, name))
    }

    #[test]
    fn framed_stream_with_and_without_sdk_delivery() {
        let mut input = Vec::new();
        let append = |bytes: &mut Vec<u8>, msg: Msg| {
            bytes.extend_from_slice(&(msg.0.len() as u32).to_be_bytes());
            bytes.extend_from_slice(&msg.0);
        };
        append(&mut input, ack("mine"));
        let mut last = Stats::default();
        let eof = listen(&mut input.as_slice(), "mine", |s| last = s).unwrap_err();
        assert_eq!(eof.kind(), ErrorKind::UnexpectedEof);
        assert!(last.joined && last.sdk_peer);
        assert_eq!((last.kills, last.downs), (0, 0));
        for i in 0..1000 {
            let name = if i % 2 == 0 {
                "HUNTER_KILLED"
            } else {
                "PLAYER_DOWNED"
            };
            append(&mut input, event(&i.to_string(), name));
        }
        append(&mut input, event("999", "PLAYER_DOWNED"));
        let mut last = Stats::default();
        let eof = listen(&mut input.as_slice(), "mine", |s| {
            assert!(s.kills == s.downs || s.kills == s.downs + 1);
            last = s;
        })
        .unwrap_err();
        assert_eq!(eof.kind(), ErrorKind::UnexpectedEof);
        assert_eq!(
            (
                last.kills,
                last.downs,
                last.duplicates,
                last.addressed_to_sdk
            ),
            (500, 500, 1, 1000)
        );
    }

    #[test]
    fn one_presence_announcement_without_sdk_commands() {
        let mut bytes = Vec::new();
        let id = announce(&mut bytes).unwrap();
        assert_eq!(
            u32::from_be_bytes(bytes[..4].try_into().unwrap()) as usize,
            bytes.len() - 4
        );
        let join = Fields::parse(&bytes[4..]).unwrap();
        assert_eq!(join.text(1).unwrap(), id);
        assert_eq!(join.text(2).unwrap(), "HuntStats");
        assert_eq!(join.text(3).unwrap(), "Observer");
        assert_eq!(join.num(5), Some(1));
        for field in [6, 7, 20, 21, 22, 200] {
            assert!(join.get(field).is_none());
        }
    }

    #[test]
    fn presence_configuration_and_other_frames_are_not_kills() {
        let mut observer = Observer::default();
        observer.receive(&ack("unrelated").0, "me").unwrap();
        observer
            .receive(&event("early", "HUNTER_KILLED").0, "me")
            .unwrap();
        assert_eq!(observer.stats, Stats::default());
        observer.receive(&ack("me").0, "me").unwrap();
        let config = request(
            "config",
            16,
            Msg::default().put(3, Msg::default().put(1, "HUNTER_KILLED")),
        );
        observer.receive(&config.0, "me").unwrap();
        observer
            .receive(&event("unknown", "HUNTER_KILLED_2").0, "me")
            .unwrap();
        let response = Msg::default().put(20, Msg::default().num(1, 2).put(2, "PLAYER_DOWNED"));
        observer.receive(&response.0, "me").unwrap();
        assert_eq!(
            observer.stats,
            Stats {
                joined: true,
                sdk_peer: true,
                configured: true,
                ..Stats::default()
            }
        );
        for (id, name) in [
            ("a", "HUNTER_KILLED"),
            ("b", "HUNTER_KILLED"),
            ("c", "PLAYER_DOWNED"),
            ("a", "HUNTER_KILLED"),
        ] {
            observer.receive(&event(id, name).0, "me").unwrap();
        }
        let s = observer.stats;
        assert_eq!(
            (s.kills, s.downs, s.duplicates, s.addressed_to_sdk),
            (2, 1, 1, 3)
        );
    }

    #[test]
    fn fails_closed_on_encryption_invalid_length_or_incomplete_input() {
        let mut observer = Observer::default();
        for tag in [22, 200] {
            let frame = Msg::default().put(tag, []);
            assert_eq!(
                observer.receive(&frame.0, "me").unwrap_err().kind(),
                ErrorKind::Unsupported
            );
        }
        for frame in [&[0u8, 0, 0, 0][..], &[255, 255, 255, 255], &[0, 0, 0, 2, 1]] {
            assert!(listen(&mut &frame[..], "me", |_| panic!("unexpected event")).is_err());
        }
    }
}
