use crate::game_log::Event;
use std::cmp::Ordering;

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
    Kill {
        number: u32,
        streak: u32,
        total_streak: u32,
    },
    Death,
    Map(&'static str),
}

pub fn announcement(number: u32) -> (usize, &'static str) {
    let index = (number as usize).clamp(1, ANNOUNCEMENTS.len());
    (index, ANNOUNCEMENTS[index - 1])
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Session {
    pub matches: u32,
    pub history: Vec<bool>,
    pub kills: u32,
    pub deaths: u32,
    pub match_kills: u32,
    pub match_deaths: u32,
    active: bool,
    streak: u32,
    match_streak: u32,
}

impl Session {
    pub fn apply(&mut self, event: Event) -> Option<Cue> {
        match event {
            Event::Mission(active) => {
                if active && !self.active {
                    self.matches += 1;
                    self.match_kills = 0;
                    self.match_deaths = 0;
                    self.match_streak = 0;
                }
                self.active = active;
            }
            Event::Finished(extracted) => {
                // EAC can disconnect before the final MissionStarted message.
                // Only the mission state itself marks the transition to idle.
                self.history.push(extracted);
            }
            Event::Kill => {
                self.kills += 1;
                self.match_kills += 1;
                self.streak += 1;
                self.match_streak += 1;
                return Some(Cue::Kill {
                    number: self.match_kills,
                    streak: self.match_streak,
                    total_streak: self.streak,
                });
            }
            Event::Death => {
                self.deaths += 1;
                self.match_deaths += 1;
                self.streak = 0;
                self.match_streak = 0;
                return Some(Cue::Death);
            }
            Event::Map(map) => {
                return Some(Cue::Map(match map.as_str() {
                    "levels/creek" => "creek",
                    "levels/colorado" => "colorado",
                    "levels/cemetery" => "cemetery",
                    "levels/civilwar" => "civilwar",
                    _ => return None,
                }));
            }
        }
        None
    }

    pub fn kd(&self) -> f64 {
        self.kills as f64 / self.deaths as f64
    }

    pub fn trend(&self) -> Ordering {
        let before =
            (self.kills - self.match_kills) as f64 / (self.deaths - self.match_deaths) as f64;
        let now = self.kd();
        if before.is_finite() && before > 0.0 && now.is_finite() && now > 0.0 {
            now.total_cmp(&before)
        } else {
            Ordering::Equal
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Event::*;

    #[test]
    fn live_events_keep_trade_order_without_a_game_log() {
        let mut s = Session::default();
        s.apply(Kill);
        s.apply(Kill);
        assert_eq!(s.apply(Death), Some(Cue::Death));
        assert_eq!(
            s.apply(Kill),
            Some(Cue::Kill {
                number: 3,
                streak: 1,
                total_streak: 1
            })
        );
        assert_eq!((s.matches, s.kills, s.deaths), (0, 3, 1));
    }

    #[test]
    fn match_transitions_preserve_session_but_reset_match_counters() {
        let mut s = Session::default();
        assert!(s.kd().is_nan());
        s.apply(Mission(true));
        s.apply(Kill);
        s.apply(Mission(true));
        assert!(s.kd().is_infinite());
        assert_eq!((s.matches, s.match_kills), (1, 1));
        s.apply(Death);
        assert_eq!(
            s.apply(Kill),
            Some(Cue::Kill {
                number: 2,
                streak: 1,
                total_streak: 1
            })
        );
        s.apply(Finished(true));
        s.apply(Mission(false));
        assert_eq!((s.match_kills, s.match_deaths), (2, 1));
        s.apply(Mission(true));
        assert_eq!((s.matches, s.match_kills, s.match_deaths), (2, 0, 0));
        assert_eq!(
            s.apply(Kill),
            Some(Cue::Kill {
                number: 1,
                streak: 1,
                total_streak: 2
            })
        );
        assert_eq!(s.trend(), Ordering::Greater);
        s.apply(Death);
        assert_eq!(s.kd(), 1.5);
        assert_eq!(s.trend(), Ordering::Less);
        s.apply(Finished(false));
        assert_eq!(s.history, [true, false]);
    }

    #[test]
    fn disconnect_can_precede_the_last_mission_heartbeat() {
        let mut s = Session::default();
        for event in [
            Mission(true),
            Kill,
            Finished(false),
            Mission(true),
            Mission(false),
        ] {
            s.apply(event);
        }
        assert_eq!((s.matches, s.match_kills), (1, 1));
        assert_eq!(s.history, [false]);
        s.apply(Mission(true));
        assert_eq!((s.matches, s.match_kills), (2, 0));
    }

    #[test]
    fn announcement_depends_on_match_kills_and_caps_at_thirteen() {
        assert_eq!(announcement(1), (1, "First Blood"));
        assert_eq!(announcement(2), (2, "Double Kill"));
        assert_eq!(announcement(20), (13, "God Like"));
        let mut s = Session::default();
        assert_eq!(s.apply(Map("levels/creek".into())), Some(Cue::Map("creek")));
        assert_eq!(s.apply(Map("menu".into())), None);
    }
}
