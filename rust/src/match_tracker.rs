//! Match identity and lifecycle. The current log can disappear while its
//! unfinished match remains eligible for a reconnect.

use crate::{parser::Event, session::Session};

/// One accepted change in log order. Only live changes can trigger output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    MapLoaded,
    Started,
    Resumed,
    Kill,
    Death,
    Finished(bool),
}

#[derive(Default)]
pub struct MatchTracker {
    mission: Mission,
    session: Session,
}

impl MatchTracker {
    /// Recover the mission context without replaying earlier kills, results,
    /// map sounds or OBS notifications. Only an ongoing game counts at launch.
    pub fn restore(events: impl IntoIterator<Item = Event>) -> Self {
        let mut tracker = Self::default();
        for event in events {
            tracker.mission.advance(event);
        }
        if tracker.is_active() {
            tracker.session.record(Change::Started);
        } else {
            tracker.mission.unfinished = None;
        }
        tracker
    }

    pub fn session(&self) -> &Session {
        &self.session
    }

    pub fn is_active(&self) -> bool {
        self.mission.phase == Phase::Active
    }

    pub fn map(&self) -> Option<&str> {
        self.mission.map.as_deref()
    }

    /// A game restart invalidates the current level, not the session.
    pub fn log_replaced(&mut self) {
        self.mission.reset_level(None);
    }

    pub fn apply(&mut self, event: Event) -> Option<Change> {
        let change = self.mission.advance(event)?;
        self.session.record(change);
        Some(change)
    }
}

#[derive(Default, PartialEq, Eq)]
enum Phase {
    #[default]
    Idle,
    Loading,
    Active,
    Closing,
    Finished,
    Range,
}

struct MatchIdentity {
    lobby: Option<String>,
    map: String,
}

#[derive(Default)]
struct Mission {
    phase: Phase,
    map: Option<String>,
    lobby: Option<String>,
    reconnecting: bool,
    started_before_map: bool,
    unfinished: Option<MatchIdentity>,
    last_finished_id: Option<String>,
}

impl Mission {
    fn reset_level(&mut self, map: Option<String>) {
        self.map = map;
        self.phase = Phase::Idle;
        self.lobby = None;
        self.reconnecting = false;
        self.started_before_map = false;
    }

    fn advance(&mut self, event: Event) -> Option<Change> {
        use Phase::*;

        match event {
            Event::Lobby { id, reconnect } => {
                if self.lobby.as_ref() == Some(&id) && matches!(self.phase, Active | Loading) {
                    return None;
                }
                self.reconnecting |= reconnect;
                self.phase = if self.last_finished_id.as_ref() == Some(&id) {
                    Finished
                } else {
                    Loading
                };
                self.lobby = Some(id);
                self.map = None;
                self.started_before_map = false;
            }
            Event::Reconnect => self.reconnecting = true,
            Event::Map(name) => return self.load(name),
            Event::Started => {
                // A restored bag in the menu precedes the reconnect decision.
                if self.phase == Loading {
                    if self.map.is_some() {
                        return Some(self.start());
                    }
                    self.started_before_map = true;
                }
            }
            Event::Closed => {
                self.started_before_map = false;
                // ContentsDumped may precede EAC. Stop scoring immediately
                // but leave room for one result before the next level.
                if self.phase == Active {
                    self.phase = Closing;
                }
            }
            Event::Kill => return (self.phase == Active).then_some(Change::Kill),
            Event::Death => return (self.phase == Active).then_some(Change::Death),
            Event::Finished(extracted) => {
                if matches!(self.phase, Active | Closing) {
                    self.last_finished_id = self.unfinished.take()?.lobby;
                    self.phase = Finished;
                    return Some(Change::Finished(extracted));
                }
            }
        }
        None
    }

    fn load(&mut self, name: String) -> Option<Change> {
        let range = name == "levels/shooting";
        if range || name == "menu" {
            self.reset_level(Some(name));
            if range {
                self.phase = Phase::Range;
            }
            return None;
        }

        // PrepareLevel and "Level system is loading" describe the same load.
        let same_map = self.map.as_ref() == Some(&name);
        if same_map && matches!(self.phase, Phase::Active | Phase::Loading) {
            return None;
        }
        if self.phase == Phase::Finished && self.map.is_none() {
            // Stale lobby notification for an already finished match.
            return None;
        }
        if self.phase == Phase::Finished || (self.map.is_some() && !same_map) {
            self.lobby = None;
        }
        self.map = Some(name);
        self.phase = Phase::Loading;
        Some(if self.started_before_map {
            self.start()
        } else {
            Change::MapLoaded
        })
    }

    fn start(&mut self) -> Change {
        let map = self
            .map
            .as_ref()
            .expect("a mission requires a playable level");
        let mut lobby = self.lobby.clone();
        let resume =
            self.unfinished
                .as_ref()
                .is_some_and(|previous| match (&previous.lobby, &lobby) {
                    (Some(old), Some(new)) => old == new,
                    _ => self.reconnecting && previous.map == *map,
                });
        if resume && lobby.is_none() {
            lobby = self.unfinished.take().and_then(|previous| previous.lobby);
        }
        self.unfinished = Some(MatchIdentity {
            lobby,
            map: map.clone(),
        });
        self.phase = Phase::Active;
        self.started_before_map = false;
        self.reconnecting = false;
        if resume {
            Change::Resumed
        } else {
            Change::Started
        }
    }
}
