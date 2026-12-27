//! Incremental snapshots of a growing Game.log. The session decides which
//! events count, including how to bootstrap and when to resume a match.
use crate::parser::{Event, parse};
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;
use std::time::SystemTime;

const SAMPLE: usize = 256;
const BLOCK: usize = 32 * 1024;
const VERIFY_EVERY: u8 = 10;

#[derive(Debug, PartialEq, Eq)]
pub enum Batch {
    /// All recognized startup records in file order, including old highlights.
    Initial(Vec<Event>),
    Appended(Vec<Event>),
    /// Discard the previous file's partial line before consuming these records.
    Replaced(Vec<Event>),
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Stamp {
    len: u64,
    created: Option<SystemTime>,
    modified: Option<SystemTime>,
}

#[derive(Default)]
pub struct GameLog {
    stamp: Option<Stamp>,
    idle_polls: u8,
    cursor: CursorState,
}

impl GameLog {
    pub fn poll(&mut self, path: &Path) -> io::Result<Batch> {
        // A temporarily missing path can return with the same contents. Force
        // verification on recovery, retaining the last committed cursor.
        let meta = fs::metadata(path).inspect_err(|_| self.idle_polls = VERIFY_EVERY)?;
        let stamp = Stamp {
            len: meta.len(),
            created: meta.created().ok(),
            modified: meta.modified().ok(),
        };
        self.read_snapshot(stamp, || File::open(path))
    }

    fn read_snapshot<R: Read + Seek>(
        &mut self,
        stamp: Stamp,
        open: impl FnOnce() -> io::Result<R>,
    ) -> io::Result<Batch> {
        // Windows may defer timestamps while the writer stays open. Check
        // unchanged metadata periodically and every size change immediately.
        if self.stamp == Some(stamp) && self.idle_polls + 1 < VERIFY_EVERY {
            self.idle_polls += 1;
            return Ok(Batch::Appended(Vec::new()));
        }

        self.idle_polls = VERIFY_EVERY;
        let mut file = open()?;
        let initial = self.stamp.is_none();
        let mut offset = self.stamp.map_or(0, |s| s.len);
        let replaced = stamp.len < offset || !self.cursor.matches(&mut file, offset)?;
        let mut events = Vec::new();
        if replaced || stamp.len != offset {
            // Stage only the byte samples and unfinished record. If any read
            // fails, neither the events nor the advanced cursor escape.
            let mut next = if replaced {
                file.rewind()?;
                offset = 0;
                CursorState::default()
            } else {
                self.cursor.clone()
            };
            next.read(&mut file, offset, stamp.len, &mut events)?;
            self.cursor = next;
        }
        self.stamp = Some(stamp);
        self.idle_polls = 0;
        Ok(if initial {
            Batch::Initial(events)
        } else if replaced {
            Batch::Replaced(events)
        } else {
            Batch::Appended(events)
        })
    }
}

#[derive(Clone)]
struct CursorState {
    head: [u8; SAMPLE],
    tail: [u8; SAMPLE],
    pending: Vec<u8>,
    delivered: bool,
}

impl Default for CursorState {
    fn default() -> Self {
        Self {
            head: [0; SAMPLE],
            tail: [0; SAMPLE],
            pending: Vec::new(),
            delivered: false,
        }
    }
}

impl CursorState {
    // A successful comparison positions the same handle at the first unread
    // byte. Files identical at both probes are indistinguishable on purpose.
    fn matches(&self, file: &mut (impl Read + Seek), offset: u64) -> io::Result<bool> {
        let mut bytes = [0; SAMPLE];
        let n = offset.min(SAMPLE as u64) as usize;
        file.read_exact(&mut bytes[..n])?;
        if bytes[..n] != self.head[..n] {
            return Ok(false);
        }
        if offset <= SAMPLE as u64 {
            return Ok(true);
        }
        file.seek(SeekFrom::Start(offset - SAMPLE as u64))?;
        file.read_exact(&mut bytes)?;
        Ok(bytes == self.tail)
    }

    fn remember(&mut self, offset: u64, bytes: &[u8]) {
        if offset < SAMPLE as u64 {
            let dest = &mut self.head[offset as usize..];
            let n = dest.len().min(bytes.len());
            dest[..n].copy_from_slice(&bytes[..n]);
        }
        // Right-align a partial sample until at least SAMPLE bytes exist.
        let n = bytes.len().min(SAMPLE);
        self.tail.copy_within(n.., 0);
        self.tail[SAMPLE - n..].copy_from_slice(&bytes[bytes.len() - n..]);
    }

    fn read(
        &mut self,
        file: &mut impl Read,
        mut offset: u64,
        end: u64,
        events: &mut Vec<Event>,
    ) -> io::Result<()> {
        let mut buffer = [0; BLOCK];
        while offset < end {
            let n = (end - offset).min(BLOCK as u64) as usize;
            let block = &mut buffer[..n];
            file.read_exact(block)?;
            self.remember(offset, block);
            offset += n as u64;
            for part in block.split_inclusive(|b| matches!(b, b'\r' | b'\n')) {
                let terminated = matches!(part.last(), Some(b'\r' | b'\n'));
                if self.delivered {
                    self.delivered = !terminated;
                    continue;
                }
                if !terminated {
                    // Keep raw bytes, including any incomplete UTF-8 sequence.
                    self.pending.extend_from_slice(part);
                    continue;
                }
                // The normal path parses directly from the read buffer.
                let line = &part[..part.len() - 1];
                let line = if self.pending.is_empty() {
                    line
                } else {
                    self.pending.extend_from_slice(line);
                    &self.pending
                };
                if !line.is_empty()
                    && let Some(event) = parse(line)
                {
                    events.push(event);
                }
                self.pending.clear();
            }
        }
        // Only a complete highlight can be emitted before the line ending.
        // Ignore any later suffix, then resume at the next CR or LF.
        if let Some(event @ (Event::Kill | Event::Death)) = parse(&self.pending) {
            events.push(event);
            self.pending.clear();
            self.delivered = true;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::Event::{Death, Kill, Started};
    use std::io::Cursor;

    const KILL: &str = "<00:14:09> [Geforce Experience] Saved video 'HUNTER_KILLED'";
    const DEATH: &str =
        "<00:15:00> [Error] [Geforce Experience] Failed to save video 'PLAYER_DOWNED'";
    const START: &str = "<00:14:08> CMetaMissionBag state: MissionStarted";

    fn stamp(len: usize) -> Stamp {
        Stamp {
            len: len as u64,
            ..Stamp::default()
        }
    }

    fn poll(reader: &mut GameLog, text: &str) -> Batch {
        reader
            .read_snapshot(stamp(text.len()), || Ok(Cursor::new(text)))
            .unwrap()
    }

    #[test]
    fn startup_preserves_order_and_does_not_replay_a_delayed_newline() {
        let mut reader = GameLog::default();
        let text = format!("{DEATH}\n{START}\r\n{KILL}");
        assert_eq!(
            poll(&mut reader, &text),
            Batch::Initial(vec![Death, Started, Kill])
        );
        let appended = format!("{text} suffix\r\n{KILL}\n{KILL}\n");
        assert_eq!(
            poll(&mut reader, &appended),
            Batch::Appended(vec![Kill, Kill])
        );
    }

    #[test]
    fn split_utf8_crlf_and_early_highlights_are_consumed_once() {
        let mut reader = GameLog::default();
        let prefix = "їжа🎯\r\n";
        let text = format!("{prefix}{KILL} suffix\r\n{DEATH}: NVGSDK_ERR_IPC_FAILED\r{START}");
        assert_eq!(poll(&mut reader, ""), Batch::Initial(vec![]));
        for end in 1..=text.len() {
            let batch = reader
                .read_snapshot(stamp(end), || Ok(Cursor::new(&text)))
                .unwrap();
            let expected = if end == prefix.len() + KILL.len() {
                vec![Kill]
            } else if end == text.find(DEATH).unwrap() + DEATH.len() {
                vec![Death]
            } else {
                vec![]
            };
            assert_eq!(batch, Batch::Appended(expected), "at byte {end}");
            if end < prefix.len() - 1 {
                assert_eq!(reader.cursor.pending, text.as_bytes()[..end]);
            }
        }
        assert_eq!(
            poll(&mut reader, &format!("{text}\n")),
            Batch::Appended(vec![Started])
        );
    }

    #[test]
    fn replacement_and_truncation_drop_fragments_and_do_not_synthesize_events() {
        let mut reader = GameLog::default();
        let header = "x".repeat(600);
        assert_eq!(
            poll(&mut reader, &format!("{header}\n<00:14")),
            Batch::Initial(vec![])
        );
        assert_eq!(
            poll(&mut reader, &format!("{header}\n{DEATH}")),
            Batch::Replaced(vec![Death])
        );
        assert_eq!(poll(&mut reader, ""), Batch::Replaced(vec![]));
        assert_eq!(poll(&mut reader, KILL), Batch::Appended(vec![Kill]));
    }

    #[test]
    fn unchanged_metadata_avoids_opening_until_periodic_header_check() {
        let mut reader = GameLog::default();
        let tail = "z".repeat(600);
        let old = format!("{KILL}\n{tail}");
        let new = old.replace("HUNTER_KILLED", "PLAYER_DOWNED");
        assert_eq!(new.len(), old.len());
        assert_eq!(poll(&mut reader, &old), Batch::Initial(vec![Kill]));
        for _ in 1..VERIFY_EVERY {
            let batch = reader.read_snapshot::<File>(stamp(new.len()), || panic!("idle open"));
            assert_eq!(batch.unwrap(), Batch::Appended(vec![]));
        }
        assert_eq!(poll(&mut reader, &new), Batch::Replaced(vec![Death]));
    }

    #[test]
    fn temporary_disappearance_preserves_cursor_and_fragment() {
        let mut reader = GameLog::default();
        let log = format!("{KILL}\n{DEATH}");
        assert_eq!(
            poll(&mut reader, &log[..log.len() - 2]),
            Batch::Initial(vec![Kill])
        );
        assert!(reader.poll(Path::new("")).is_err());
        assert_eq!(poll(&mut reader, &log), Batch::Appended(vec![Death]));
    }

    #[test]
    fn failed_read_after_a_full_block_retries_from_last_commit() {
        let mut reader = GameLog::default();
        assert_eq!(poll(&mut reader, &KILL[..20]), Batch::Initial(vec![]));
        let text = format!("{KILL}\n{}\n{DEATH}\n", "x".repeat(BLOCK));
        let failed = reader.read_snapshot(stamp(text.len() + 1), || Ok(Cursor::new(&text)));
        assert_eq!(failed.unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
        assert_eq!(poll(&mut reader, &text), Batch::Appended(vec![Kill, Death]));
        assert_eq!(poll(&mut reader, &text), Batch::Appended(vec![]));
    }

    #[test]
    fn growth_reads_only_two_bounded_probes_and_the_new_bytes() {
        let mut reader = GameLog::default();
        let old = "noise\n".repeat(100_000);
        assert_eq!(poll(&mut reader, &old), Batch::Initial(vec![]));
        let text = format!("{old}{KILL}\n");
        struct Meter<'a> {
            file: Cursor<&'a str>,
            bytes: usize,
        }
        impl Read for Meter<'_> {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                let n = self.file.read(buf)?;
                self.bytes += n;
                Ok(n)
            }
        }
        impl Seek for Meter<'_> {
            fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
                self.file.seek(pos)
            }
        }
        let mut input = Meter {
            file: Cursor::new(&text),
            bytes: 0,
        };
        let batch = reader
            .read_snapshot(stamp(text.len()), || Ok(&mut input))
            .unwrap();
        assert_eq!(batch, Batch::Appended(vec![Kill]));
        assert_eq!(input.bytes, 2 * SAMPLE + KILL.len() + 1);
    }
}
