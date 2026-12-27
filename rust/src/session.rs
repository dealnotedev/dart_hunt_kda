use crate::Change;
use std::cmp::Ordering;

/// Only counters and history cross the thread boundary into the banner.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Session {
    pub matches: u32,
    pub history: Vec<bool>,
    pub kills: u32,
    pub deaths: u32,
    pub match_kills: u32,
    pub match_deaths: u32,
    pub streak: u32,
    pub match_streak: u32,
}

impl Session {
    pub(crate) fn record(&mut self, change: Change) {
        match change {
            Change::Started => {
                self.matches += 1;
                self.match_kills = 0;
                self.match_deaths = 0;
                self.match_streak = 0;
            }
            Change::Finished(extracted) => self.history.push(extracted),
            Change::Kill => {
                self.kills += 1;
                self.match_kills += 1;
                self.streak += 1;
                self.match_streak += 1;
            }
            Change::Death => {
                self.deaths += 1;
                self.match_deaths += 1;
                self.streak = 0;
                self.match_streak = 0;
            }
            Change::MapLoaded | Change::Resumed => {}
        }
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
    use Change::*;

    #[test]
    fn trends_and_streaks_compare_against_previous_matches() {
        let mut s = Session::default();
        assert!(s.kd().is_nan());
        s.record(Started);
        s.record(Kill);
        assert!(s.kd().is_infinite());
        s.record(Death);
        s.record(Kill);
        assert_eq!(
            (s.match_kills, s.match_deaths, s.streak, s.match_streak),
            (2, 1, 1, 1)
        );
        s.record(Finished(true));
        s.record(Started);
        assert_eq!((s.matches, s.match_kills, s.match_deaths), (2, 0, 0));
        s.record(Kill);
        assert_eq!((s.streak, s.match_streak), (2, 1));
        assert_eq!(s.trend(), Ordering::Greater);
        s.record(Death);
        assert_eq!(s.kd(), 1.5);
        assert_eq!(s.trend(), Ordering::Less);
        s.record(Finished(false));
        assert_eq!(s.history, [true, false]);
    }
}
