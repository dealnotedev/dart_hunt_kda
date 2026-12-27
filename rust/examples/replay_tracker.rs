//! Replay real logs as live input without the desktop app, audio or OBS.
//! Usage: cargo run --release --example replay_tracker -- [--trace] <user-dir|LogBackups|file ...>

use hunt_stats::{
    Change, MatchTracker,
    game_log::{Batch, GameLog},
    parser::Event,
};
use std::{
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
    time::Instant,
};

fn main() -> io::Result<()> {
    let mut args = env::args_os().skip(1).peekable();
    let trace = args.next_if(|a| a == "--trace").is_some();
    let mut files: Vec<_> = args.map(PathBuf::from).collect();
    if let [dir] = files.as_slice()
        && dir.is_dir()
    {
        files = discover(dir)?;
    }
    if files.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Supply a Hunt user directory, LogBackups, or log files in chronological order.",
        ));
    }

    let mut tracker = MatchTracker::default();
    let mut output = io::BufWriter::new(io::stdout().lock());
    let (mut resumed, mut ignored_kills, mut ignored_deaths) = (0u64, 0u64, 0u64);
    let start = Instant::now();
    for (i, path) in files.iter().enumerate() {
        // Every file is a distinct game process. Replay the first snapshot
        // as live data instead of suppressing its historical notifications.
        let Batch::Initial(events) = GameLog::default().poll(path)? else {
            unreachable!("the first poll always produces a snapshot");
        };
        if i != 0 {
            tracker.log_replaced();
        }
        for event in events {
            let kill = event == Event::Kill;
            let death = event == Event::Death;
            let Some(change) = tracker.apply(event) else {
                ignored_kills += u64::from(kill);
                ignored_deaths += u64::from(death);
                continue;
            };
            resumed += u64::from(change == Change::Resumed);
            if trace {
                write_change(&mut output, &tracker, change)?;
            }
        }
    }
    if !trace {
        let s = tracker.session();
        let extracted = s.history.iter().filter(|&&ok| ok).count();
        writeln!(
            output,
            "files={} elapsed_ms={}",
            files.len(),
            start.elapsed().as_millis()
        )?;
        writeln!(
            output,
            "matches={} resumed={resumed} extracted={extracted} lost={} unresolved={}",
            s.matches,
            s.history.len() - extracted,
            s.matches as usize - s.history.len()
        )?;
        writeln!(
            output,
            "kills={} deaths={} ignored_kills={ignored_kills} ignored_deaths={ignored_deaths}",
            s.kills, s.deaths
        )?;
    }
    output.flush()
}

/// Emit the counters after each match decision. No player or lobby identifiers.
fn write_change(out: &mut impl Write, tracker: &MatchTracker, change: Change) -> io::Result<()> {
    let action = match change {
        Change::Started => "started",
        Change::Resumed => "resumed",
        Change::Kill => "kill",
        Change::Death => "death",
        Change::Finished(true) => "extracted",
        Change::Finished(false) => "lost",
        Change::MapLoaded => return Ok(()),
    };
    let s = tracker.session();
    write!(
        out,
        "{action},{},{},{},{},{},{},{},{},",
        s.matches,
        s.kills,
        s.deaths,
        s.match_kills,
        s.match_deaths,
        s.streak,
        s.match_streak,
        tracker.is_active()
    )?;
    for result in &s.history {
        out.write_all(if *result { b"1" } else { b"0" })?;
    }
    writeln!(out)
}

fn discover(root: &Path) -> io::Result<Vec<PathBuf>> {
    let backups = root.join("LogBackups");
    let dir = if backups.is_dir() {
        backups.as_path()
    } else {
        root
    };
    let mut archive = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("Game Build(") && name.ends_with(".log") && entry.file_type()?.is_file()
        {
            archive.push((
                launch_time(&name),
                entry.metadata()?.modified()?,
                entry.path(),
            ));
        }
    }
    // Copied backups can have identical filesystem times.
    if archive.iter().all(|entry| entry.0.is_some()) {
        archive.sort_by(|a, b| (a.0, &a.2).cmp(&(b.0, &b.2)));
    } else {
        archive.sort_by(|a, b| (a.1, &a.2).cmp(&(b.1, &b.2)));
    }
    let mut files: Vec<_> = archive.into_iter().map(|(_, _, path)| path).collect();
    let current = root.join("Game.log");
    if current.is_file() {
        files.push(current);
    }
    Ok(files)
}

// Game Build(14) 19 Dec 26 (00 15 10).log
fn launch_time(name: &str) -> Option<[u8; 6]> {
    let mut fields = name
        .strip_suffix(").log")?
        .split_once(") ")?
        .1
        .split_ascii_whitespace();
    let day = fields.next()?.parse().ok()?;
    let month = fields.next()?;
    let month = "Jan Feb Mar Apr May Jun Jul Aug Sep Oct Nov Dec"
        .split_ascii_whitespace()
        .position(|m| m == month)? as u8
        + 1;
    let year = fields.next()?.parse().ok()?;
    let hour = fields.next()?.strip_prefix('(')?.parse().ok()?;
    let minute = fields.next()?.parse().ok()?;
    let second = fields.next()?.parse().ok()?;
    Some([year, month, day, hour, minute, second])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn order_by_calendar_instead_of_build_or_day() {
        assert_eq!(
            launch_time("Game Build(65) 31 Dec 26 (23 58 01).log"),
            Some([26, 12, 31, 23, 58, 1])
        );
        assert_eq!(
            launch_time("Game Build(1) 01 Jan 27 (00 03 04).log"),
            Some([27, 1, 1, 0, 3, 4])
        );
        assert_eq!(launch_time("Game Build(2) unknown.log"), None);
    }
}
