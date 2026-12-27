use std::{
    env,
    ffi::OsStr,
    os::windows::ffi::OsStrExt,
    path::Path,
    ptr::{null, null_mut},
    sync::mpsc::{self, SyncSender},
    thread,
};
use windows_sys::Win32::{
    Media::Audio::{PlaySoundW, SND_FILENAME, SND_NODEFAULT, SND_RESOURCE, SND_SYNC},
    System::LibraryLoader::GetModuleHandleW,
};

// Keep the labels used by existing OBS sources, including the spelling of #10.
const ANNOUNCEMENTS: [&str; 13] = [
    "First Blood",
    "Double Kill",
    "Multi Kill",
    "Rampage",
    "Killing Spree",
    "Dominating",
    "Unstoppable",
    "Mega Kill",
    "Ultra Kill",
    "Whicked Sick",
    "Monster Kill",
    "Holy Shit",
    "God Like",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cue {
    Kill(u32),
    Death,
    Map(&'static str),
}

pub fn announcement(number: u32) -> (usize, &'static str) {
    let index = (number as usize).clamp(1, ANNOUNCEMENTS.len());
    (index, ANNOUNCEMENTS[index - 1])
}

// PlaySound is synchronous on its own thread so rapid kills are heard in order.
// Bound the backlog in case the game replaces its log with a large batch.
pub fn start() -> SyncSender<Cue> {
    let (tx, rx) = mpsc::sync_channel(32);
    thread::spawn(move || {
        let dir = env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_owned));
        for cue in rx {
            play(dir.as_deref(), cue);
        }
    });
    tx
}

fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain([0]).collect()
}

fn play(dir: Option<&Path>, cue: Cue) {
    let name = match cue {
        Cue::Kill(number) => format!("sx_kill_{}", announcement(number).0),
        Cue::Map(map) => map.to_owned(),
        Cue::Death => "death".to_owned(),
    };
    let fallback = matches!(cue, Cue::Kill(_)).then_some("kill");
    let names = std::iter::once(name.as_str()).chain(fallback);

    // External files allow replacing sounds without rebuilding the executable.
    if let Some(dir) = dir {
        for folder in ["assets", "data/flutter_assets/assets"] {
            for key in names.clone() {
                let path = dir.join(folder).join(format!("{key}.wav"));
                if path.is_file() && play_file(&path) {
                    return;
                }
            }
        }
    }
    for key in names {
        let key = wide(OsStr::new(key));
        // SAFETY: key is NUL-terminated and lives throughout synchronous playback.
        let played = unsafe {
            PlaySoundW(
                key.as_ptr(),
                GetModuleHandleW(null()),
                SND_RESOURCE | SND_SYNC | SND_NODEFAULT,
            )
        };
        if played != 0 {
            return;
        }
    }
}

fn play_file(path: &Path) -> bool {
    let path = wide(path.as_os_str());
    // SAFETY: path is a live UTF-16 filename and SND_FILENAME ignores the module.
    unsafe {
        PlaySoundW(
            path.as_ptr(),
            null_mut(),
            SND_FILENAME | SND_SYNC | SND_NODEFAULT,
        ) != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::{Win32::System::LibraryLoader::*, core::w};

    #[test]
    fn announcement_depends_on_match_kills_and_caps_at_thirteen() {
        assert_eq!(announcement(1), (1, "First Blood"));
        assert_eq!(announcement(2), (2, "Double Kill"));
        assert_eq!(announcement(20), (13, "God Like"));
    }

    #[test]
    fn embedded_sounds_match_the_shared_wav_files() {
        let shared = Path::new(env!("CARGO_MANIFEST_DIR")).join("../assets");
        let maps = ["creek", "colorado", "civilwar", "cemetery"];
        let mut keys: Vec<_> = maps.map(String::from).into();
        keys.extend((1..=13).map(|n| format!("sx_kill_{n}")));
        for name in ["kill", "death"] {
            if shared.join(format!("{name}.wav")).is_file() {
                keys.push(name.into());
            }
        }
        for name in keys {
            let source = std::fs::read(shared.join(format!("{name}.wav"))).unwrap();
            let key = wide(OsStr::new(&name));
            unsafe {
                let module = GetModuleHandleW(null());
                let res = FindResourceW(module, key.as_ptr(), w!("WAVE"));
                assert!(!res.is_null(), "{name}");
                let size = SizeofResource(module, res) as usize;
                assert_eq!(size, source.len(), "{name}");
                let data = LockResource(LoadResource(module, res));
                assert!(!data.is_null());
                let embedded = std::slice::from_raw_parts(data.cast::<u8>(), size);
                assert!(
                    embedded.starts_with(b"RIFF") && embedded.get(8..12) == Some(b"WAVE"),
                    "{name}"
                );
                assert!(
                    embedded == source,
                    "Embedded {name}.wav differs from the shared file"
                );
            }
        }
    }
}
