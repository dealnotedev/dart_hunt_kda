import 'package:flutter_test/flutter_test.dart';
import 'package:hunt_stats/tracking/game_log_parser.dart';
import 'package:hunt_stats/tracking/match_tracker.dart';

const menu =
    "[CryNetwork] 4 Game_Context ==== PrepareLevel 'menu' (server) ====";
const creek =
    "[CryNetwork] 10 Game_Context ==== PrepareLevel 'levels/creek' (client) ====";
const range =
    "[CryNetwork] 11 Game_Context ==== PrepareLevel 'levels/shooting' (server) ====";
const started = 'CMetaMissionBag state: MissionStarted';
const dumped = 'CMetaMissionBag state: ContentsDumped';
const empty = 'CMetaMissionBag state: Empty';
const kill = "[Geforce Experience] Saved video 'HUNTER_KILLED'";
const death =
    "[Error] [Geforce Experience] Failed to save video 'PLAYER_DOWNED': NVGSDK_ERR_GROUP_NOT_FOUND";
const success =
    '[Warning] SCHEMATYC: [VIGWARN] [ReconnectFlow] [Reconnect] [MissionReconnectSuccess]';
const disconnect = '[EAC] Client disconnected by server. Cause : ';
const exit = '${disconnect}MissionRequested. Reason: Remote disconnected: .';
const leave =
    '${disconnect}UserRequested. Reason: Remote disconnected: User requested to leave mission.';
const lobby = '[Hunt Online] [CG] CGameLobby::OnGameStarting() Lobby: ';

void main() {
  late MatchTracker tracker;
  setUp(() => tracker = MatchTracker());

  List<MatchChange> feed(List<String> lines) {
    final changes = <MatchChange>[];
    for (final line in lines) {
      final event = GameLogParser.parse('<01:17:29> $line');
      if (event != null) {
        final result = tracker.apply(event);
        if (result != null) changes.add(result);
      }
    }
    return changes;
  }

  test('reconnect across a crash preserves kills, deaths, both streaks and history', () {
    feed(['${lobby}1234', creek, started, kill, death, kill]);
    tracker.logReplaced();
    feed([menu, empty, started, kill]);
    expect(tracker.active, isFalse);
    expect(tracker.bundle.matches, 1);
    expect(tracker.bundle.totalKills, 2);
    final changes = feed([
      success,
      '${lobby}1234',
      '${disconnect}NetServerShutdown. Reason: Nub destroyed.',
      started,
      creek,
      'Level system is loading "levels/creek"',
      started,
      started,
      kill,
    ]);
    expect(changes, contains(MatchChange.resumed));
    expect(tracker.bundle.matches, 1);
    expect(tracker.bundle.currentMatchKills, 3);
    expect(tracker.bundle.currentMatchDeaths, 1);
    expect(tracker.bundle.killStreak, 2);
    expect(tracker.bundle.currentMatchKillStreak, 2);
    feed([exit, exit, started, dumped, leave, menu, kill]);
    expect(tracker.bundle.history, [true]);
    expect(tracker.bundle.totalKills, 3);
    expect(tracker.active, isFalse);
  });

  test('same lobby without rotation resumes. Different ID wins over stale reconnect', () {
    feed([
      '${lobby}42',
      creek,
      started,
      kill,
      dumped,
      menu,
      empty,
      '${lobby}42',
      creek,
      started,
      kill,
    ]);
    expect(tracker.bundle.matches, 1);
    expect(tracker.bundle.currentMatchKills, 2);
    tracker.logReplaced();
    feed([menu, started, success, '${lobby}43', creek, started, kill]);
    expect(tracker.bundle.matches, 2);
    expect(tracker.bundle.totalKills, 3);
    expect(tracker.bundle.currentMatchKills, 1);
    expect(tracker.bundle.currentMatchKillStreak, 1);
    expect(tracker.bundle.killStreak, 3);
    expect(tracker.bundle.history, isEmpty);
  });

  test('shooting range and late menu events never change statistics', () {
    feed([
      menu,
      empty,
      started,
      kill,
      range,
      started,
      kill,
      death,
      leave,
      menu,
      kill,
    ]);
    expect(tracker.bundle.matches, 0);
    expect(tracker.bundle.totalKills, 0);
    expect(tracker.bundle.totalDeaths, 0);
    expect(tracker.bundle.history, isEmpty);
    feed(['${lobby}1', creek, started, kill, exit, dumped, menu]);
    final before = tracker.bundle;
    feed([
      '[LocalMission|ShootingRange] Successfully generated local mission data!',
      started,
      kill,
      empty,
      range,
      started,
      kill,
      death,
      leave,
      menu,
      kill,
      death,
    ]);
    expect(tracker.bundle, same(before));
    feed(['${lobby}2', creek, started, death, leave]);
    expect(tracker.bundle.history, [true, false]);
    expect(tracker.bundle.matches, 2);
    expect(tracker.bundle.totalKills, 1);
    expect(tracker.bundle.totalDeaths, 1);
  });

  test(
    'startup in a match restores one match without replaying any history',
    () {
      tracker = MatchTracker(initialScan: true);
      expect(
        feed([
          '${lobby}1',
          creek,
          started,
          kill,
          exit,
          menu,
          '${lobby}2',
          creek,
          started,
          kill,
          death,
        ]),
        isEmpty,
      );
      tracker.finishInitialScan();
      expect(tracker.active, isTrue);
      expect(tracker.bundle.matches, 1);
      expect(tracker.bundle.totalKills, 0);
      expect(tracker.bundle.totalDeaths, 0);
      expect(tracker.bundle.history, isEmpty);
      feed([kill, exit]);
      expect(tracker.bundle.currentMatchKills, 1);
      expect(tracker.bundle.history, [true]);
    },
  );

  test('startup in menu, range or between dump and EAC is idle', () {
    for (final end in [
      [menu, started],
      [range, started],
      [dumped],
      [leave, started],
    ]) {
      tracker = MatchTracker(initialScan: true);
      feed(['${lobby}1', creek, started, kill, ...end]);
      tracker.finishInitialScan();
      feed([death, exit]);
      expect(tracker.active, isFalse);
      expect(tracker.bundle.matches, 0);
      expect(tracker.bundle.totalDeaths, 0);
      expect(tracker.bundle.history, isEmpty);
    }
  });

  test('restored menu bag and a reconnect offer do not start a match', () {
    tracker = MatchTracker(initialScan: true);
    feed([menu, started, '[Warning] [ReconnectFlow] [CanReconnect=true]']);
    tracker.finishInitialScan();
    expect(tracker.bundle.matches, 0);
    feed([success, '${lobby}2', started, creek, started, kill]);
    expect(tracker.bundle.matches, 1);
    expect(tracker.bundle.currentMatchKills, 1);
  });

  test('late EAC after dump counts once, a down need not be a loss', () {
    feed([
      '${lobby}10',
      creek,
      started,
      death,
      dumped,
      kill,
      leave,
      leave,
      started,
      menu,
      '${lobby}11',
      creek,
      started,
      death,
      exit,
      started,
      dumped,
      menu,
      '${lobby}12',
      creek,
      started,
      '${disconnect}GameSessionEnded. Reason: PlayerKickManager.',
    ]);
    expect(tracker.bundle.matches, 3);
    expect(tracker.bundle.totalKills, 0);
    expect(tracker.bundle.totalDeaths, 2);
    expect(tracker.bundle.history, [false, true, false]);
    feed([menu, '${lobby}12', creek, started, death, exit]);
    expect(tracker.bundle.matches, 3);
    expect(tracker.bundle.history, [false, true, false]);
  });

  test('no lobby ID requires explicit reconnect success and the same map', () {
    feed(['Level system is loading "levels/creek"', started, kill]);
    tracker.logReplaced();
    feed([menu, started, success, creek, started, kill]);
    expect(tracker.bundle.matches, 1);
    expect(tracker.bundle.currentMatchKills, 2);
    feed([
      menu,
      '[Warning] [ReconnectFlow] [CanReconnect=true]',
      creek,
      started,
      kill,
    ]);
    expect(tracker.bundle.matches, 2);
    expect(tracker.bundle.currentMatchKills, 1);
    feed([menu, success, '==== PrepareLevel levels/future_map ====', started]);
    expect(tracker.bundle.matches, 3);
    expect(tracker.bundle.currentMatchKills, 0);
  });

  test('fast-forward alone carries the ID even before OnGameStarting', () {
    const fastForward =
        '[Hunt Online] CLobbyFsm::Update() transition from state(eLS_Lobby) to (eLS_PreGame) by event(EImpulse::eLFSMI_ReconnectFastforward) Lobby: ';
    feed([
      '${lobby}41',
      creek,
      started,
      kill,
      menu,
      '${fastForward}41',
      creek,
      started,
      kill,
      menu,
      '${fastForward}42',
      creek,
      started,
      kill,
    ]);
    expect(tracker.bundle.matches, 2);
    expect(tracker.bundle.currentMatchKills, 1);
  });

  test('range loading immediately blocks stale active events, independent of menu', () {
    for (final marker in [
      '==== Loading level levels/shooting ====',
      '[LocalMission|ShootingRange] Successfully generated local mission data!',
      'Level system is loading "levels/shooting"',
      "PrepareLevel 'levels/shooting' (client)",
    ]) {
      tracker = MatchTracker();
      feed([
        '${lobby}42',
        creek,
        started,
        kill,
        marker,
        kill,
        started,
        death,
        leave,
      ]);
      expect(tracker.active, isFalse, reason: marker);
      expect(tracker.bundle.matches, 1);
      expect(tracker.bundle.totalKills, 1);
      expect(tracker.bundle.totalDeaths, 0);
      expect(tracker.bundle.history, isEmpty);
    }
  });

  test(
    'a new level cannot inherit a lobby ID from a missing exit sequence',
    () {
      feed([
        '${lobby}42',
        creek,
        started,
        kill,
        'PrepareLevel levels/future_map',
        started,
        death,
      ]);
      expect(tracker.bundle.matches, 2);
      expect(tracker.bundle.currentMatchKills, 0);
      expect(tracker.bundle.currentMatchDeaths, 1);
    },
  );

  test(
    'two identical highlights are two kills and unrelated records are inert',
    () {
      feed([
        '${lobby}42',
        creek,
        started,
        kill,
        "[Chat] PrepareLevel 'menu' (server)",
        '[Warning] [Login] Entered state Check_Reconnect',
        'CMetaMissionBag state: MissionStartedSchematyc2::UIFlow',
        "Starting UI state machine 'shootingrange/StateMachine'...",
        '${disconnect}Unknown. Reason: Nub destroyed.',
        '${disconnect}NetServerShutdown. Reason: Nub destroyed.',
        '[EAC]',
        'CMetaMissionBag',
        'PrepareLevel',
        'Saved video',
        kill,
      ]);
      expect(tracker.active, isTrue);
      expect(tracker.bundle.currentMatchKills, 2);
      expect(tracker.bundle.history, isEmpty);
    },
  );

  test('new NVIDIA video syntax can be diagnosed without counting it', () {
    const record =
        "<01:17:29> [Geforce Experience] Unknown video 'PLAYER_DOWNED'";
    final warnings = <String>[];
    expect(
      GameLogParser.parse(record, onUnknownHighlight: warnings.add),
      isNull,
    );
    expect(warnings, [record]);
  });

  test('only complete NVIDIA saved or failed video records count', () {
    for (final body in [
      kill,
      death,
      "[Geforce Experience] Saved video 'PLAYER_DOWNED'",
      "[Error] [Geforce Experience] Failed to save video 'HUNTER_KILLED': NVGSDK_ERR_IPC_FAILED",
    ]) {
      final line = '<01:17:29> $body';
      expect(GameLogParser.isCompleteHighlight(line), isTrue);
      expect(GameLogParser.parse(line), isA<Highlight>());
    }
    for (final body in [
      '[Chat] $kill',
      'Saved video',
      "Saved video 'PLAYER_DOWNED'",
      "[Geforce Experience] Failed to save video 'HUNTER_KILLED",
      "[Geforce Experience] Saved video 'HUNTER_KILLED'and more",
      "[Geforce Experience] Saved video 'OTHER'",
    ]) {
      final line = '<01:17:29> $body';
      expect(GameLogParser.isCompleteHighlight(line), isFalse);
      expect(GameLogParser.parse(line), isNull);
    }
  });
}
