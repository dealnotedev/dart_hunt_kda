import 'package:flutter_test/flutter_test.dart';
import 'package:hunt_stats/tracking/game_log_parser.dart';
import 'package:hunt_stats/tracking/match_tracker.dart';

const _lobby = LobbyStarting('101');
const _creek = LevelLoaded('levels/creek');
const _menu = LevelLoaded('menu');
const _enter = [_lobby, _creek, Mission.started];

/// Check the whole scoring state, including streaks that span two matches.
void _expectScore(
  MatchTracker tracker, {
  required int matches,
  required (int, int) total,
  required (int, int) current,
  required (int, int) streaks,
  required List<bool> history,
  required String reason,
}) {
  final b = tracker.bundle;
  expect(b.matches, matches, reason: reason);
  expect((b.totalKills, b.totalDeaths), total, reason: reason);
  expect((b.currentMatchKills, b.currentMatchDeaths), current, reason: reason);
  expect((b.killStreak, b.currentMatchKillStreak), streaks, reason: reason);
  expect(b.history, history, reason: reason);
}

void main() {
  test('a crash during loading cannot manufacture a match or a result', () {
    for (final progress in [0, 1, 2]) {
      final tracker = MatchTracker();
      _enter.take(progress).forEach(tracker.apply);
      tracker.logReplaced();
      for (final event in [
        _menu,
        Mission.started,
        Mission.reconnect,
        _lobby,
        Mission.started,
        Highlight.kill,
        Outcome.lost,
      ]) {
        expect(tracker.apply(event), isNull);
      }
      expect(tracker.bundle.matches, 0);
      expect(tracker.apply(_creek), MatchChange.started);
      expect(tracker.apply(Mission.started), isNull);
      tracker.apply(Highlight.kill);
      tracker.apply(Outcome.extracted);
      _expectScore(
        tracker,
        matches: 1,
        total: (1, 0),
        current: (1, 0),
        streaks: (1, 1),
        history: [true],
        reason: 'progress=$progress',
      );
    }
  });

  test(
    'two reconnects at every pair of boundaries preserve kills and streaks',
    () {
      const fight = [
        Highlight.kill,
        Highlight.kill,
        Highlight.death,
        Highlight.kill,
        Highlight.kill,
      ];
      for (var first = 0; first <= fight.length; first++) {
        for (var second = first; second <= fight.length; second++) {
          final tracker = MatchTracker();
          _enter.forEach(tracker.apply);
          final scenario = 'disconnects after $first and $second events';
          fight.take(first).forEach(tracker.apply);
          final before = tracker.bundle;
          // Network interruption in the same file.
          for (final event in [
            Mission.empty,
            _menu,
            Highlight.death,
            _lobby,
            _creek,
          ]) {
            tracker.apply(event);
          }
          expect(
            tracker.apply(Mission.started),
            MatchChange.resumed,
            reason: scenario,
          );
          expect(tracker.bundle, same(before), reason: scenario);

          fight.getRange(first, second).forEach(tracker.apply);
          final atCrash = tracker.bundle;
          // The game restarts and restores the bag before loading the level.
          tracker.logReplaced();
          for (final event in [
            _menu,
            Mission.started,
            Mission.reconnect,
            _lobby,
            Mission.started,
          ]) {
            tracker.apply(event);
          }
          expect(tracker.apply(_creek), MatchChange.resumed, reason: scenario);
          expect(tracker.bundle, same(atCrash), reason: scenario);
          fight.skip(second).forEach(tracker.apply);
          tracker.apply(Outcome.extracted);
          tracker.apply(Mission.started);
          tracker.apply(Outcome.lost);
          _expectScore(
            tracker,
            matches: 1,
            total: (4, 1),
            current: (4, 1),
            streaks: (2, 2),
            history: [true],
            reason: scenario,
          );
        }
      }
    },
  );

  test('a cancelled reconnect followed by another lobby on the same map', () {
    final tracker = MatchTracker();
    for (final event in [..._enter, Highlight.kill, Highlight.kill]) {
      tracker.apply(event);
    }
    tracker.logReplaced();
    for (final event in [
      _menu,
      Mission.reconnect,
      _lobby,
      Mission.started,
      _menu,
      const LobbyStarting('102'),
      _creek,
      Mission.started,
      Highlight.kill,
      Mission.dumped,
      Outcome.extracted,
    ]) {
      tracker.apply(event);
    }
    _expectScore(
      tracker,
      matches: 2,
      total: (3, 0),
      current: (1, 0),
      streaks: (3, 1),
      history: [true],
      reason: 'first outcome unknown',
    );
  });

  test('range visits between games leave the cross-match streak intact', () {
    final tracker = MatchTracker();
    for (final event in [..._enter, Highlight.kill, Outcome.extracted, _menu]) {
      tracker.apply(event);
    }
    final before = tracker.bundle;
    for (var i = 0; i < 3; i++) {
      for (final event in [
        Mission.shootingRange,
        const LevelLoaded('levels/shooting'),
        Mission.started,
        Highlight.kill,
        Highlight.death,
        Outcome.lost,
        _menu,
        Highlight.kill,
      ]) {
        expect(tracker.apply(event), isNull);
      }
    }
    expect(tracker.bundle, same(before));
    for (final event in [
      const LobbyStarting('102'),
      _creek,
      Mission.started,
      Highlight.kill,
    ]) {
      tracker.apply(event);
    }
    _expectScore(
      tracker,
      matches: 2,
      total: (2, 0),
      current: (1, 0),
      streaks: (2, 1),
      history: [true],
      reason: 'after shooting range',
    );
  });

  test('fresh tracker at every boundary counts only new events', () {
    const events = [
      ..._enter,
      Highlight.kill,
      Highlight.death,
      Highlight.kill,
      Outcome.extracted,
      Mission.started,
      Mission.dumped,
      _menu,
    ];
    for (var cut = 0; cut <= events.length; cut++) {
      final tracker = MatchTracker(initialScan: true);
      for (final event in events.take(cut)) {
        expect(tracker.apply(event), isNull);
      }
      tracker.finishInitialScan();
      final active =
          cut >= _enter.length && cut <= events.indexOf(Outcome.extracted);
      expect(tracker.active, active, reason: 'cut=$cut');
      expect(tracker.bundle.matches, active ? 1 : 0);
      expect(tracker.bundle.totalKills + tracker.bundle.totalDeaths, 0);
      expect(tracker.bundle.history, isEmpty);

      final remaining = events.skip(cut);
      remaining.forEach(tracker.apply);
      final kills = remaining.where((event) => event == Highlight.kill).length;
      final deaths = remaining
          .where((event) => event == Highlight.death)
          .length;
      final streak = kills > 0 ? 1 : 0;
      final ends = remaining.contains(Outcome.extracted);
      _expectScore(
        tracker,
        matches: ends ? 1 : 0,
        total: (kills, deaths),
        current: (kills, deaths),
        streaks: (streak, streak),
        history: [if (ends) true],
        reason: 'cut=$cut',
      );
      expect(tracker.active, isFalse);
    }
  });
}
