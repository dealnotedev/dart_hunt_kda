use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;
use std::time::SystemTime;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Mission(bool),
    Map(String),
    Kill,
    Death,
    Finished(bool),
}

fn parse(bytes: &[u8]) -> Option<Event> {
    let line = String::from_utf8_lossy(bytes);
    let mut words = line.split_whitespace();
    while let Some(word) = words.next() {
        match word {
            "CMetaMissionBag" => {
                return words.find_map(|state| match state {
                    "MissionStarted" => Some(Event::Mission(true)),
                    "ContentsDumped" | "Empty" => Some(Event::Mission(false)),
                    _ => None,
                });
            }
            "PrepareLevel" => {
                let map = words.next()?.trim_matches(['\'', '"']);
                return Some(Event::Map(map.to_ascii_lowercase()));
            }
            "[EAC]"
                if words.by_ref().take(6).eq([
                    "Client",
                    "disconnected",
                    "by",
                    "server.",
                    "Cause",
                    ":",
                ]) =>
            {
                return match words.next()? {
                    "MissionRequested." => Some(Event::Finished(true)),
                    "GameSessionEnded." | "UserRequested." => Some(Event::Finished(false)),
                    _ => None,
                };
            }
            _ => {}
        }
    }
    None
}

#[derive(Default, Clone)]
pub struct GameLog {
    offset: Option<u64>,
    created: Option<SystemTime>,
    tail: Vec<u8>,
    pending: Vec<u8>,
    highlights: bool,
    skip_highlight: bool,
}

// A restart can truncate and regrow Game.log past the old offset between polls.
fn tail_at(file: &mut (impl Read + Seek), end: u64) -> io::Result<Vec<u8>> {
    let len = end.min(64);
    file.seek(SeekFrom::Start(end - len))?;
    let mut tail = vec![0; len as usize];
    file.read_exact(&mut tail)?;
    Ok(tail)
}

impl GameLog {
    pub fn with_highlights() -> Self {
        Self {
            highlights: true,
            ..Self::default()
        }
    }

    fn highlight(&self) -> Option<Event> {
        if !self.highlights || self.skip_highlight {
            return None;
        }
        // Only accept a result at the start of a record, after known log prefixes.
        let mut line = std::str::from_utf8(&self.pending).ok()?.trim_start();
        if let Some(stamped) = line.strip_prefix('<') {
            let (time, rest) = stamped.split_once('>')?;
            if time.is_empty()
                || !time
                    .bytes()
                    .all(|b| b.is_ascii_digit() || matches!(b, b':' | b'.'))
            {
                return None;
            }
            line = rest.trim_start();
        }
        for prefix in ["[Error]", "[Geforce Experience]", "[GeForce Experience]"] {
            if let Some(rest) = line.strip_prefix(prefix) {
                line = rest.trim_start();
            }
        }
        let result = line
            .strip_prefix("Saved video '")
            .or_else(|| line.strip_prefix("Failed to save video '"))?;
        let (id, suffix) = result.split_once('\'')?;
        if !suffix.is_empty() && !suffix.starts_with([':', ' ', '\t', '\r', '\n']) {
            return None;
        }
        match id {
            "HUNTER_KILLED" => Some(Event::Kill),
            "PLAYER_DOWNED" => Some(Event::Death),
            _ => None,
        }
    }

    pub fn poll(&mut self, path: &Path) -> io::Result<Vec<Event>> {
        let mut file = File::open(path)?;
        let info = file.metadata()?;
        self.read_snapshot(&mut file, info.len(), info.created().ok())
    }

    fn read_snapshot(
        &mut self,
        file: &mut (impl Read + Seek),
        end: u64,
        created: Option<SystemTime>,
    ) -> io::Result<Vec<Event>> {
        let initial = self.offset.is_none();
        let mut events = Vec::new();
        let mut start = self.offset.unwrap_or(0);
        let replaced = !initial
            && (end < start || self.created != created || tail_at(file, start)? != self.tail);
        // Commit the cursor only after the whole snapshot was read successfully.
        let mut next = if replaced {
            file.rewind()?;
            start = 0;
            events.push(Event::Mission(false));
            Self {
                highlights: self.highlights,
                ..Self::default()
            }
        } else if !initial && start == end {
            return Ok(events);
        } else {
            self.clone()
        };
        let (mut mission, mut map) = (None, None);
        next.read_lines(file, end - start, |event| {
            if initial {
                match event {
                    Event::Mission(_) => mission = Some(event),
                    Event::Map(_) => map = Some(event),
                    _ => {}
                }
            } else {
                events.push(event);
            }
        })?;
        // A line already in progress at startup may still supply map or mission context.
        if initial && !next.pending.is_empty() {
            next.skip_highlight = true;
        }
        events.extend(mission);
        events.extend(map);
        next.offset = Some(end);
        next.created = created;
        next.tail = tail_at(file, end)?;
        *self = next;
        Ok(events)
    }

    fn read_lines(
        &mut self,
        input: &mut impl Read,
        mut remaining: u64,
        mut emit: impl FnMut(Event),
    ) -> io::Result<()> {
        let mut buffer = [0; 32 * 1024];
        while remaining != 0 {
            let n = remaining.min(buffer.len() as u64) as usize;
            input.read_exact(&mut buffer[..n])?;
            remaining -= n as u64;
            for part in buffer[..n].split_inclusive(|b| matches!(b, b'\r' | b'\n')) {
                self.pending.extend_from_slice(part);
                if matches!(part.last(), Some(b'\r' | b'\n')) {
                    if let Some(event) = self.highlight().or_else(|| parse(&self.pending)) {
                        emit(event);
                    }
                    self.pending.clear();
                    self.skip_highlight = false;
                }
            }
        }
        // The closing quote may arrive before the error suffix or newline.
        if let Some(event) = self.highlight() {
            emit(event);
            self.skip_highlight = true;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::Event::*;
    use super::*;
    use std::io::Cursor;

    const KILL: &str = "<00:14:09> [Geforce Experience] Saved video 'HUNTER_KILLED'";
    const DEATH: &str = "<00:15:00> [Error] [Geforce Experience] Failed to save video 'PLAYER_DOWNED': NVGSDK_ERR_IPC_FAILED";

    fn poll(reader: &mut GameLog, snapshot: &str) -> Vec<Event> {
        reader
            .read_snapshot(&mut Cursor::new(snapshot), snapshot.len() as u64, None)
            .unwrap()
    }

    #[test]
    fn startup_reports_only_latest_mission_and_map() {
        let mut reader = GameLog::default();
        let old = format!(
            "PrepareLevel 'menu'\nCMetaMissionBag -> Empty\n{DEATH}\nPrepareLevel 'Levels/Creek'\nCMetaMissionBag -> MissionStarted\n{KILL}"
        );
        assert_eq!(
            poll(&mut reader, &old),
            [Mission(true), Map("levels/creek".into())]
        );
        assert!(poll(&mut reader, &old).is_empty());
        assert!(poll(&mut reader, &format!("{old}\r\n{DEATH}\n")).is_empty());
    }

    #[test]
    fn highlights_skip_complete_and_partial_history_but_keep_match_context() {
        for old_tail in [KILL, "Saved video 'HUNTER_"] {
            let mut reader = GameLog::with_highlights();
            let old = format!(
                "{DEATH}\nPrepareLevel 'levels/creek'\nCMetaMissionBag -> MissionStarted\n{old_tail}"
            );
            assert_eq!(
                poll(&mut reader, &old),
                [Mission(true), Map("levels/creek".into())]
            );
            let suffix = if old_tail == KILL { "" } else { "KILLED'" };
            assert!(poll(&mut reader, &format!("{old}{suffix}")).is_empty());
            assert_eq!(
                poll(&mut reader, &format!("{old}{suffix}\r\n{DEATH}")),
                [Death]
            );
        }
        let mut reader = GameLog::with_highlights();
        assert!(poll(&mut reader, "PrepareLevel 'levels/cre").is_empty());
        assert_eq!(
            poll(&mut reader, "PrepareLevel 'levels/creek'\n"),
            [Map("levels/creek".into())]
        );
    }

    #[test]
    fn highlights_fire_once_per_line_as_soon_as_the_quote_arrives() {
        let mut reader = GameLog::with_highlights();
        let log = format!("їжа\r\n{KILL} suffix\r\n{KILL}\n{DEATH}\r\n");
        let mut events = Vec::new();
        for end in 0..=log.len() {
            let new = reader
                .read_snapshot(&mut Cursor::new(&log), end as u64, None)
                .unwrap();
            if end == "їжа\r\n".len() + KILL.len() {
                assert_eq!(new, [Kill]);
            }
            if end == log.find(": NVGSDK").unwrap() {
                assert_eq!(new, [Death]);
            }
            events.extend(new);
        }
        assert_eq!(events, [Kill, Kill, Death]);
    }

    #[test]
    fn highlights_require_an_anchored_result_and_exact_quoted_id() {
        let mut reader = GameLog::with_highlights();
        assert!(poll(&mut reader, "").is_empty());
        let log = format!(
            "Configured ID HUNTER_KILLED\n[Chat] {KILL}\n<player> Saved video 'PLAYER_DOWNED'\n\
             [Geforce Experience] Configured ID 'HUNTER_KILLED'\n\
             [Geforce Experience] Saved video 'HUNTER_KILLED_EXTRA'\n\
             Saved video 'PLAYER_DOWNED'x\nSaved video PLAYER_DOWNED\nsave video 'PLAYER_DOWNED'\n\
             Saved video 'PLAYER_DOWNED'\nFailed to save video 'HUNTER_KILLED': NVGSDK_ERR_IPC_FAILED\n\
             [Geforce Experience] Saved video 'HUNTER_KILLED'\n{DEATH}\n\
             <00:14:10.157> [GeForce Experience] Saved video 'PLAYER_DOWNED'"
        );
        assert_eq!(poll(&mut reader, &log), [Death, Kill, Kill, Death, Death]);
        assert!(poll(&mut reader, &log).is_empty());
    }

    #[test]
    fn highlights_survive_replacement_without_inheriting_a_fragment_or_skip_flag() {
        let mut reader = GameLog::with_highlights();
        assert!(poll(&mut reader, "").is_empty());
        assert!(poll(&mut reader, "Saved video 'HUNT").is_empty());
        assert_eq!(poll(&mut reader, KILL), [Mission(false), Kill]);
        assert_eq!(poll(&mut reader, DEATH), [Mission(false), Death]);
        assert_eq!(poll(&mut reader, ""), [Mission(false)]);
        assert_eq!(poll(&mut reader, KILL), [Kill]);
    }

    #[test]
    fn split_records_keep_mission_context_but_ignore_all_highlight_results() {
        let mut reader = GameLog::default();
        let log = format!(
            "їжа PrepareLevel 'levels/colorado'\r\nCMetaMissionBag state: MissionStarted\n\
             {KILL}\n{DEATH}\r\nSaved video 'PLAYER_DOWNED'\n\
             Failed to save video 'HUNTER_KILLED': NVGSDK_ERR_IPC_FAILED\n\
             CMetaMissionBag state: ContentsDumped\n{KILL}"
        );
        let mut events = Vec::new();
        for end in 0..=log.len() {
            events.extend(
                reader
                    .read_snapshot(&mut Cursor::new(&log), end as u64, None)
                    .unwrap(),
            );
        }
        assert_eq!(
            events,
            [Map("levels/colorado".into()), Mission(true), Mission(false)]
        );
    }

    #[test]
    fn restart_discards_a_fragment_and_tracks_the_new_file_from_byte_zero() {
        let mut reader = GameLog::default();
        assert!(poll(&mut reader, "PrepareLevel 'levels/cre").is_empty());
        let new = format!("{KILL}\nPrepareLevel 'levels/creek'\n");
        assert_eq!(
            poll(&mut reader, &new),
            [Mission(false), Map("levels/creek".into())]
        );
        assert_eq!(poll(&mut reader, ""), [Mission(false)]);
        let restarted = format!("{DEATH}\nCMetaMissionBag -> MissionStarted\n");
        assert_eq!(poll(&mut reader, &restarted), [Mission(true)]);
    }

    #[test]
    fn match_outcomes_and_incomplete_records() {
        let prefix = "[EAC] Client disconnected by server. Cause : ";
        for (reason, success) in [
            ("MissionRequested.", true),
            ("UserRequested.", false),
            ("GameSessionEnded.", false),
        ] {
            assert_eq!(
                parse(format!("{prefix}{reason} Reason: ...").as_bytes()),
                Some(Finished(success))
            );
        }
        assert_eq!(
            parse(b"CMetaMissionBag -> ContentsDumped"),
            Some(Mission(false))
        );
        for text in [
            "[EAC] Client",
            "PrepareLevel",
            "Saved video 'PLAYER_DOWN",
            "CMetaMissionBag",
            "HUNTER_KILLED",
        ] {
            assert_eq!(parse(text.as_bytes()), None);
        }
    }
}
