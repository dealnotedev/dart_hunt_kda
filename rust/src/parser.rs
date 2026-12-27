//! Recognize individual Game.log records. The session owns ordering and eligibility.
//! Keep these sources in sync with lib/tracking/game_log_parser.dart.

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Lobby { id: String, reconnect: bool },
    Reconnect,
    Map(String),
    Started,
    Closed,
    Kill,
    Death,
    Finished(bool),
}

/// Accept a single record with or without its line ending. Only Kill/Death
/// are safe to deliver before the line ends, once the video name is closed.
pub fn parse(bytes: &[u8]) -> Option<Event> {
    let timestamp = bytes.strip_prefix(b"<")?;
    let end = timestamp.iter().position(|&b| b == b'>')?;
    if end == 0 {
        return None;
    }
    let raw = &timestamp[end + 1..];
    let body = raw.trim_ascii_start();
    // Compare source prefixes before decoding. A malformed UTF-8 suffix in a
    // diagnostic must not hide a valid event in the ASCII part of the line.
    let text = || String::from_utf8_lossy(body.trim_ascii_end());

    if body.starts_with(b"CMetaMissionBag") {
        let line = text();
        let state = after(after(&line, "CMetaMissionBag")?, "state:")?;
        // Match the first word. A punctuation suffix is harmless, but a
        // glued identifier such as MissionStartedSchematyc2 is ambiguous.
        let word = state
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .next()?;
        return match word {
            "MissionStarted" => Some(Event::Started),
            "ContentsDumped" | "Empty" => Some(Event::Closed),
            _ => None,
        };
    }
    if body.starts_with(b"[Geforce Experience]") || body.starts_with(b"[Error]") {
        if raw.len() == body.len() {
            return None;
        }
        return highlight(&text());
    }
    if body.starts_with(b"[EAC]") {
        let line = text();
        let reason = after(after(&line, "[EAC]")?, "Client disconnected by server.")?
            .strip_prefix("Cause")?
            .trim_ascii_start()
            .strip_prefix(':')?
            .trim_ascii_start()
            .split_once('.')?
            .0;
        return match reason {
            "MissionRequested" => Some(Event::Finished(true)),
            "GameSessionEnded" | "UserRequested" => Some(Event::Finished(false)),
            _ => None,
        };
    }
    if body.starts_with(b"[Hunt Online]") {
        return lobby(&text());
    }
    if body.starts_with(b"[Warning]") {
        let line = text();
        return (line.contains("[MissionReconnectSuccess]") && line.contains("[ReconnectFlow]"))
            .then_some(Event::Reconnect);
    }
    if body.starts_with(b"[LocalMission|ShootingRange]")
        || (body.starts_with(b"=") && text().contains(" Loading level levels/shooting "))
    {
        return Some(Event::Map("levels/shooting".into()));
    }
    if body.starts_with(b"Level system is loading") {
        let line = text();
        return level(
            after(&line, "Level system is loading")?
                .split_ascii_whitespace()
                .next()?,
        );
    }
    if body.starts_with(b"PrepareLevel")
        || body.starts_with(b"[CryNetwork]")
        || body.starts_with(b"=")
    {
        let line = text();
        if line.contains("PrepareLevel") {
            let mut words = line.split_ascii_whitespace();
            words.find(|&word| word == "PrepareLevel")?;
            return level(words.next()?);
        }
    }
    None
}

// Require a token boundary while allowing variable spacing in game output.
fn after<'a>(line: &'a str, prefix: &str) -> Option<&'a str> {
    let rest = line.strip_prefix(prefix)?;
    rest.as_bytes()
        .first()?
        .is_ascii_whitespace()
        .then(|| rest.trim_ascii_start())
}

fn highlight(line: &str) -> Option<Event> {
    let source = after(line, "[Error]").unwrap_or(line);
    let action = after(source, "[Geforce Experience]")?;
    let video = after(action, "Saved").or_else(|| after(action, "Failed to save"))?;
    let name = after(video, "video")?;
    match name.split([' ', ':', '\t']).next()? {
        "'HUNTER_KILLED'" => Some(Event::Kill),
        "'PLAYER_DOWNED'" => Some(Event::Death),
        _ => None,
    }
}

fn lobby(line: &str) -> Option<Event> {
    let reconnect = line.contains("eLFSMI_ReconnectFastforward");
    if !reconnect && !line.contains("CGameLobby::OnGameStarting()") {
        return None;
    }
    // Lobby IDs are opaque decimal strings. Keep all digits without narrowing.
    let mut words = line.split_ascii_whitespace();
    if words.any(|word| word == "Lobby:")
        && let Some(id) = words.next()
        && !id.starts_with('0')
        && id.bytes().all(|b| b.is_ascii_digit())
    {
        return Some(Event::Lobby {
            id: id.into(),
            reconnect,
        });
    }
    reconnect.then_some(Event::Reconnect)
}

fn level(token: &str) -> Option<Event> {
    // Current logs use single or double quotes. Older builds omit both.
    let name = match *token.as_bytes().first()? {
        quote @ (b'\'' | b'"') => token[1..].strip_suffix(quote as char)?,
        _ => token,
    };
    if !name.eq_ignore_ascii_case("menu") {
        let (prefix, path) = name.split_once('/')?;
        if !prefix.eq_ignore_ascii_case("levels")
            || path.is_empty()
            || !path
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'/' | b'-'))
        {
            return None;
        }
    }
    Some(Event::Map(name.to_ascii_lowercase()))
}

#[cfg(test)]
mod tests {
    use super::{Event, Event::*, parse};

    fn record(body: &str) -> Option<Event> {
        parse(format!("<01:17:44> {body}\r\n").as_bytes())
    }

    #[test]
    fn reconnect_requires_success_or_fast_forward_and_keeps_the_lobby() {
        let id = "2132000000000000001";
        for (source, reconnect) in [
            ("[CG] CGameLobby::OnGameStarting()", false),
            (
                "CLobbyFsm::Update() processing event(EImpulse::eLFSMI_ReconnectFastforward) in state(eLS_Lobby).",
                true,
            ),
        ] {
            assert_eq!(
                record(&format!("[Hunt Online] {source} Lobby: {id}")),
                Some(Lobby {
                    id: id.into(),
                    reconnect
                })
            );
        }
        assert_eq!(
            record(
                "[Warning] SCHEMATYC: [VIGWARN] [ReconnectFlow] [Reconnect] [MissionReconnectSuccess]"
            ),
            Some(Reconnect)
        );
        assert_eq!(
            record("[Hunt Online] event(EImpulse::eLFSMI_ReconnectFastforward)"),
            Some(Reconnect)
        );
        for body in [
            "[Warning] [ReconnectFlow] [RequestMissionReconnectStatusSuccess] [CanReconnect=true]",
            "[Warning] [Login] Entered state Check_Reconnect",
            "[Hunt Online] [CG] CGameLobby::OnGameStarting() Lobby: 0",
            "[Hunt Online] [CG] CGameLobby::OnGameStarting() Lobby: 123bad",
            "[Hunt Online] mission=example, Lobby: 123",
        ] {
            assert_eq!(record(body), None, "{body}");
        }
    }

    #[test]
    fn current_legacy_and_shooting_range_maps() {
        for (body, name) in [
            (
                "[CryNetwork] 3042 Game_Context ==== PrepareLevel 'levels/shooting' (server) ====",
                "levels/shooting",
            ),
            (
                "[LocalMission|ShootingRange] Successfully generated local mission data!",
                "levels/shooting",
            ),
            ("==== Loading level levels/shooting ====", "levels/shooting"),
            ("PrepareLevel 'Levels/Creek' (client)", "levels/creek"),
            (
                "==== PrepareLevel levels/future_map ====",
                "levels/future_map",
            ),
            (
                "Level system is loading \"levels/cemetery\"",
                "levels/cemetery",
            ),
            ("Level system is loading \"menu\"", "menu"),
        ] {
            assert_eq!(record(body), Some(Map(name.into())), "{body}");
        }
        for body in [
            "[Chat] PrepareLevel 'menu' (server)",
            "PrepareLevel 'levels/creek",
            "PrepareLevel 'levels/creek\"",
            "PrepareLevel levels/",
            "Starting UI state machine 'shootingrange/StateMachine'...",
            "[Warning] SCHEMATYC: ShootingRange",
        ] {
            assert_eq!(record(body), None, "{body}");
        }
    }

    #[test]
    fn mission_bag_and_disconnect_causes_are_separate_facts() {
        assert_eq!(
            record("CMetaMissionBag state: MissionStarted"),
            Some(Started)
        );
        assert_eq!(
            record("CMetaMissionBag state: MissionStarted."),
            Some(Started)
        );
        assert_eq!(record("CMetaMissionBag state: Empty"), Some(Closed));
        assert_eq!(
            record("CMetaMissionBag state: ContentsDumped"),
            Some(Closed)
        );
        assert_eq!(
            record("CMetaMissionBag state: MissionStartedSchematyc2::UIFlow"),
            None
        );
        for (cause, expected) in [
            ("UserRequested", Some(Finished(false))),
            ("GameSessionEnded", Some(Finished(false))),
            ("MissionRequested", Some(Finished(true))),
            ("NetServerShutdown", None),
            ("Unknown", None),
        ] {
            assert_eq!(
                record(&format!(
                    "[EAC] Client disconnected by server. Cause : {cause}. Reason: ..."
                )),
                expected
            );
        }
    }

    #[test]
    fn highlights_require_a_source_and_a_closed_video_name_even_before_crlf() {
        let kill = b"<00:14:09> [Geforce Experience] Saved video 'HUNTER_KILLED'";
        for end in 0..kill.len() {
            assert_eq!(parse(&kill[..end]), None);
        }
        assert_eq!(parse(kill), Some(Kill));
        assert_eq!(
            record(
                "[Error] [Geforce Experience] Failed to save video 'PLAYER_DOWNED': NVGSDK_ERR_IPC_FAILED"
            ),
            Some(Death)
        );
        assert_eq!(
            record("[Geforce Experience] Saved video 'PLAYER_DOWNED'"),
            Some(Death)
        );
        assert_eq!(
            parse(b"[Geforce Experience] Saved video 'HUNTER_KILLED'"),
            None
        );
        assert_eq!(parse(b"<01:17:44> [Error] [Geforce Experience] Failed to save video 'HUNTER_KILLED': \xff\r"), Some(Kill));
        for body in [
            "[Chat] [Geforce Experience] Saved video 'HUNTER_KILLED'",
            "Saved video 'HUNTER_KILLED'",
            "[Geforce Experience] Failed to save video 'HUNTER_KILLED",
            "[Geforce Experience] Saved video 'HUNTER_KILLED'and more",
            "[Geforce Experience] Saved video 'OTHER'",
        ] {
            assert_eq!(record(body), None, "{body}");
        }
    }
}
