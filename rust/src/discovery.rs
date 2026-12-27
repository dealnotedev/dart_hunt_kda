use std::{
    env, fs,
    path::{Path, PathBuf},
};

const GAME_LOG: &str = "user/Game.log";

/// Try Steam first. The caller retries discovery while waiting for the game.
pub fn find_log() -> Option<PathBuf> {
    steam_dir()
        .and_then(|root| steam_log(&root))
        .or_else(|| settings_log(env::current_exe().ok()?.parent()?))
        .or_else(|| settings_log(&env::current_dir().ok()?))
}

fn settings_log(directory: &Path) -> Option<PathBuf> {
    let text = fs::read_to_string(directory.join("settings.json")).ok()?;
    let settings: serde_json::Value =
        serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
    let root = settings.get("hunt_path")?.as_str()?.trim();
    if root.is_empty() {
        return None;
    }
    let path = directory.join(root).join(GAME_LOG);
    path.is_file().then_some(path)
}

fn steam_log(steam: &Path) -> Option<PathBuf> {
    let mut libraries = vec![steam.to_owned()];
    for folder in ["config", "steamapps"] {
        if let Ok(vdf) = fs::read_to_string(steam.join(folder).join("libraryfolders.vdf")) {
            for library in library_paths(&vdf) {
                if !libraries.contains(&library) {
                    libraries.push(library);
                }
            }
        }
    }

    libraries
        .iter()
        .flat_map(|library| {
            let common = library.join("steamapps/common");
            ["Hunt Showdown", "Hunt Showdown 1896"].map(|game| common.join(game).join(GAME_LOG))
        })
        .filter_map(|path| {
            let metadata = path.metadata().ok()?;
            metadata
                .is_file()
                .then_some((metadata.modified().ok()?, path))
        })
        .max_by_key(|(modified, _)| *modified)
        .map(|(_, path)| path)
}

// Steam writes one key/value pair per line. Older versions stored library paths
// directly under a numeric key. Requiring an absolute path skips numeric app IDs.
fn library_paths(vdf: &str) -> impl Iterator<Item = PathBuf> + '_ {
    vdf.lines().filter_map(|line| {
        let (key, value) = line.trim_start().split_once(char::is_whitespace)?;
        let key = key.trim_matches('"');
        if !key.eq_ignore_ascii_case("path") && key.parse::<u32>().is_err() {
            return None;
        }
        let (value, _) = value.trim_start().strip_prefix('"')?.split_once('"')?;
        let path = PathBuf::from(value.replace(r"\\", r"\"));
        path.is_absolute().then_some(path)
    })
}

#[cfg(windows)]
fn steam_dir() -> Option<PathBuf> {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt, ptr::null_mut};
    use windows_sys::{
        Win32::{
            Foundation::ERROR_SUCCESS,
            System::Registry::{
                HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RRF_SUBKEY_WOW6432KEY,
                RegGetValueW,
            },
        },
        core::w,
    };

    let keys = [
        (HKEY_LOCAL_MACHINE, w!("InstallPath"), RRF_SUBKEY_WOW6432KEY),
        (HKEY_CURRENT_USER, w!("SteamPath"), 0),
    ];
    for (hive, name, view) in keys {
        let mut buffer = [0u16; 32_768];
        let mut bytes = std::mem::size_of_val(&buffer) as u32;
        // SAFETY: The registry names are NUL-terminated. The byte count covers
        // the writable UTF-16 buffer, and RegGetValueW terminates REG_SZ values.
        let status = unsafe {
            RegGetValueW(
                hive,
                w!(r"SOFTWARE\Valve\Steam"),
                name,
                RRF_RT_REG_SZ | view,
                null_mut(),
                buffer.as_mut_ptr().cast(),
                &mut bytes,
            )
        };
        if status == ERROR_SUCCESS && bytes > 2 {
            let path = PathBuf::from(OsString::from_wide(&buffer[..bytes as usize / 2 - 1]));
            if path.is_dir() {
                return Some(path);
            }
        }
    }
    None
}

#[cfg(not(windows))]
fn steam_dir() -> Option<PathBuf> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, UNIX_EPOCH};

    #[test]
    fn discovers_newest_steam_log_across_libraries_and_game_names() {
        let steam = env::temp_dir().join(format!("hunt-steam-{}", std::process::id()));
        fs::create_dir(&steam).unwrap();
        let other = steam.join("Бібліотека Steam");
        fs::create_dir(steam.join("config")).unwrap();
        let vdf = format!(
            "\"libraryfolders\"\n{{\n\t\"2\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t}}\n}}",
            other.display().to_string().replace('\\', r"\\")
        );
        fs::write(steam.join("config/libraryfolders.vdf"), vdf).unwrap();
        let old = steam.join("steamapps/common/Hunt Showdown/user/Game.log");
        let new = other.join("steamapps/common/Hunt Showdown 1896/user/Game.log");
        for (path, seconds) in [(&old, 100), (&new, 200)] {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::File::create(path)
                .unwrap()
                .set_modified(UNIX_EPOCH + Duration::from_secs(seconds))
                .unwrap();
        }
        assert_eq!(steam_log(&steam), Some(new));
        fs::remove_dir_all(&steam).unwrap();
    }

    #[test]
    fn retries_invalid_settings_and_waits_for_the_file() {
        let dir = env::temp_dir().join(format!("hunt-settings-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let settings = dir.join("settings.json");
        fs::write(&settings, "{").unwrap();
        assert_eq!(settings_log(&dir), None);
        fs::write(&settings, r#"{"hunt_path":"Game"}"#).unwrap();
        assert_eq!(settings_log(&dir), None);
        fs::create_dir_all(dir.join("Game/user")).unwrap();
        let path = dir.join("Game/user/Game.log");
        fs::write(&path, []).unwrap();
        assert_eq!(settings_log(&dir), Some(path));
        fs::remove_dir_all(&dir).unwrap();
    }
}
