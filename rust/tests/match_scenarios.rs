//! Synthetic equivalents of the Flutter match and reconnect scenarios.
//! Exercise the same public interface used by the native watcher and replay.
use hunt_stats::{
    Change, MatchTracker,
    parser::{Event, Event::*},
    session::Session,
};

fn lobby(id: &str) -> Event {
    Lobby {
        id: id.into(),
        reconnect: false,
    }
}

fn creek() -> Event {
    Map("levels/creek".into())
}

fn menu() -> Event {
    Map("menu".into())
}

fn feed(tracker: &mut MatchTracker, events: impl IntoIterator<Item = Event>) {
    for event in events {
        tracker.apply(event);
    }
}

#[test]
fn two_reconnects_preserve_the_score_at_every_pair_of_boundaries() {
    let fight = [Kill, Kill, Death, Kill, Kill];
    for first in 0..=fight.len() {
        for second in first..=fight.len() {
            let mut t = MatchTracker::default();
            feed(&mut t, [lobby("101"), creek(), Started]);
            feed(&mut t, fight[..first].iter().cloned());

            // Same file, intervening Empty and a stale event from the menu.
            let before = t.session().clone();
            feed(&mut t, [Closed, menu(), Death, lobby("101"), creek()]);
            assert_eq!(t.apply(Started), Some(Change::Resumed));
            assert_eq!(t.session(), &before);
            feed(&mut t, fight[first..second].iter().cloned());

            // Game crash. The next log restores the bag before PrepareLevel.
            let at_crash = t.session().clone();
            t.log_replaced();
            assert!(!t.is_active());
            feed(
                &mut t,
                [menu(), Started, Reconnect, lobby("101"), Started, Kill],
            );
            assert_eq!(t.apply(creek()), Some(Change::Resumed));
            assert_eq!(t.session(), &at_crash);
            feed(&mut t, fight[second..].iter().cloned());
            feed(&mut t, [Finished(true), Started, Finished(false), Closed]);

            assert_eq!(
                t.session(),
                &Session {
                    matches: 1,
                    history: vec![true],
                    kills: 4,
                    deaths: 1,
                    match_kills: 4,
                    match_deaths: 1,
                    streak: 2,
                    match_streak: 2,
                },
                "disconnects after {first} and {second} events"
            );
        }
    }
}

#[test]
fn aborted_load_never_opens_a_match_or_result_slot() {
    for cut in 0..=2 {
        let mut t = MatchTracker::default();
        feed(&mut t, [lobby("101"), creek()].into_iter().take(cut));
        t.log_replaced();
        feed(
            &mut t,
            [
                menu(),
                Started,
                Reconnect,
                lobby("101"),
                Started,
                Kill,
                Finished(false),
            ],
        );
        assert_eq!(t.session(), &Session::default());
        assert_eq!(t.apply(creek()), Some(Change::Started));
        assert_eq!(t.apply(Started), None);
        assert_eq!(t.apply(creek()), None);
        assert_eq!(t.session().matches, 1);
    }
}

#[test]
fn new_id_wins_over_reconnect_and_matching_map() {
    let mut t = MatchTracker::default();
    feed(&mut t, [lobby("101"), creek(), Started, Kill, Kill]);
    t.log_replaced();
    feed(&mut t, [menu(), Started, Reconnect, lobby("102"), creek()]);
    assert_eq!(t.apply(Started), Some(Change::Started));
    feed(&mut t, [Kill, Closed, Finished(true)]);
    assert_eq!(
        t.session(),
        &Session {
            matches: 2,
            history: vec![true],
            kills: 3,
            match_kills: 1,
            streak: 3,
            match_streak: 1,
            ..Session::default()
        }
    );
}

#[test]
fn cancelled_reconnect_does_not_claim_the_next_game() {
    let mut t = MatchTracker::default();
    feed(&mut t, [lobby("101"), creek(), Started, Kill]);
    t.log_replaced();
    feed(
        &mut t,
        [
            menu(),
            Reconnect,
            lobby("101"),
            Started,
            menu(),
            lobby("102"),
            creek(),
            Started,
            Death,
        ],
    );
    let s = t.session();
    assert_eq!((s.matches, s.match_kills, s.match_deaths), (2, 0, 1));
    assert!(s.history.is_empty());
}

#[test]
fn missing_id_requires_positive_reconnect_on_the_same_level() {
    let mut t = MatchTracker::default();
    feed(&mut t, [lobby("101"), creek(), Started, Kill]);
    t.log_replaced();
    feed(&mut t, [menu(), Started, Reconnect, creek()]);
    assert_eq!(t.apply(Started), Some(Change::Resumed));
    // The known ID survives an anonymous reconnect.
    feed(&mut t, [menu(), lobby("101"), creek()]);
    assert_eq!(t.apply(Started), Some(Change::Resumed));
    feed(&mut t, [menu(), creek()]);
    assert_eq!(t.apply(Started), Some(Change::Started));
    feed(&mut t, [menu(), Reconnect, Map("levels/future_map".into())]);
    assert_eq!(t.apply(Started), Some(Change::Started));
    assert_eq!(t.session().matches, 3);
}

#[test]
fn repeated_range_visits_and_late_menu_highlights_are_silent() {
    let mut t = MatchTracker::default();
    feed(
        &mut t,
        [lobby("101"), creek(), Started, Kill, Finished(true), menu()],
    );
    let before = t.session().clone();
    for _ in 0..3 {
        for event in [
            Map("levels/shooting".into()),
            Started,
            Kill,
            Death,
            Finished(false),
            menu(),
            Kill,
        ] {
            assert_eq!(t.apply(event), None);
        }
    }
    assert_eq!(t.session(), &before);
    feed(&mut t, [lobby("102"), creek(), Started, Kill]);
    let s = t.session();
    assert_eq!(
        (s.matches, s.kills, s.match_kills, s.streak, s.match_streak),
        (2, 2, 1, 2, 1)
    );
    assert_eq!(s.history, [true]);
}

#[test]
fn entering_range_without_a_menu_closes_scoring_immediately() {
    let mut t = MatchTracker::default();
    feed(&mut t, [lobby("101"), creek(), Started, Kill]);
    let before = t.session().clone();
    feed(
        &mut t,
        [
            Map("levels/shooting".into()),
            Kill,
            Started,
            Death,
            Finished(false),
        ],
    );
    assert!(!t.is_active());
    assert_eq!(t.session(), &before);
}

#[test]
fn each_lobby_has_at_most_one_result_even_when_eac_arrives_late() {
    let mut t = MatchTracker::default();
    feed(
        &mut t,
        [
            lobby("101"),
            creek(),
            Started,
            Death,
            Closed,
            Kill,
            Finished(false),
            Finished(false),
            Started,
            menu(),
        ],
    );
    feed(
        &mut t,
        [
            lobby("102"),
            creek(),
            Started,
            Death,
            Finished(true),
            Started,
            Closed,
            menu(),
        ],
    );
    feed(
        &mut t,
        [lobby("102"), creek(), Started, Kill, Finished(false)],
    );
    let s = t.session();
    assert_eq!((s.matches, s.kills, s.deaths), (2, 0, 2));
    assert_eq!(s.history, [false, true]);
}

#[test]
fn fresh_tracker_at_every_boundary_suppresses_the_prefix_only() {
    let events = [
        lobby("101"),
        creek(),
        Started,
        Kill,
        Death,
        Kill,
        Finished(true),
        Started,
        Closed,
        menu(),
    ];
    for cut in 0..=events.len() {
        let mut t = MatchTracker::restore(events[..cut].iter().cloned());
        let active = (3..=6).contains(&cut);
        assert_eq!(t.is_active(), active, "cut={cut}");
        assert_eq!(
            t.session(),
            &Session {
                matches: u32::from(active),
                ..Session::default()
            }
        );
        let suffix = &events[cut..];
        feed(&mut t, suffix.iter().cloned());
        let kills = suffix.iter().filter(|e| **e == Kill).count() as u32;
        let deaths = u32::from(suffix.contains(&Death));
        let ends = suffix.contains(&Finished(true));
        assert_eq!(
            t.session(),
            &Session {
                matches: u32::from(ends),
                history: vec![true; usize::from(ends)],
                kills,
                deaths,
                match_kills: kills,
                match_deaths: deaths,
                streak: u32::from(kills > 0),
                match_streak: u32::from(kills > 0),
            },
            "cut={cut}"
        );
    }
}

#[test]
fn startup_in_range_menu_or_between_dump_and_eac_is_idle() {
    for end in [
        vec![menu(), Started],
        vec![Map("levels/shooting".into()), Started],
        vec![Closed],
    ] {
        let mut t = MatchTracker::restore(
            [lobby("101"), creek(), Started, Kill]
                .into_iter()
                .chain(end),
        );
        feed(&mut t, [Death, Finished(true)]);
        assert!(!t.is_active());
        assert_eq!(t.session(), &Session::default());
    }
}
