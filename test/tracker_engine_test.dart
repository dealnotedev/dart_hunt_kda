import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:hunt_stats/app_logger.dart';
import 'package:hunt_stats/generated/assets.dart';
import 'package:hunt_stats/hunt_bundle.dart';
import 'package:hunt_stats/hunt_events_server.dart';
import 'package:hunt_stats/hunt_finder.dart';
import 'package:hunt_stats/tracker.dart';

class _Finder extends HuntFinder {
  _Finder(this.file);
  final File file;

  @override
  Future<File> findHuntGameLogFile() async => file;
}

Future<void> _until(bool Function() ready) async {
  final timeout = Stopwatch()..start();
  while (!ready()) {
    if (timeout.elapsed > const Duration(seconds: 5)) fail('Tracker timed out');
    await Future<void>.delayed(const Duration(milliseconds: 10));
  }
}

const _menu =
    "<01:17:29> [CryNetwork] 4 Game_Context ==== PrepareLevel 'menu' (server) ====\n";
const _lobby =
    '<01:17:44> [Hunt Online] [CG] CGameLobby::OnGameStarting() Lobby: 1234\n';
const _map =
    "<01:17:47> [CryNetwork] 1616 Game_Context ==== PrepareLevel 'levels/creek' (client) ====\n";
const _started = '<01:18:09> CMetaMissionBag state: MissionStarted\n';
const _kill = "<01:25:01> [Geforce Experience] Saved video 'HUNTER_KILLED'";
const _down =
    "<01:25:01> [Error] [Geforce Experience] Failed to save video 'PLAYER_DOWNED': NVGSDK_ERR_GROUP_NOT_FOUND\n";
const _range =
    "<01:26:20> [CryNetwork] 3042 Game_Context ==== PrepareLevel 'levels/shooting' (server) ====\n";

void main() {
  test(
    'stop interrupts discovery retries without starting a second watcher',
    () async {
      final temp = Directory.systemTemp.createTempSync('hunt_discovery_');
      addTearDown(() => temp.deleteSync(recursive: true));
      final log = AppLogger(file: File('${temp.path}/hunt_stats.log'));
      final tracker = TrackerEngine(
        updateInterval: const Duration(seconds: 1),
        events: HuntEventsServer(logger: log),
        huntFinder: HuntFinder(
          logger: log,
          steamDirectory: temp,
          settingsFiles: [],
        ),
        statsFile: File('${temp.path}/stats.txt'),
        logger: log,
      );
      final run = tracker.startTracking();
      await tracker.startTracking().timeout(const Duration(seconds: 1));
      await _until(
        () => log.file.readAsStringSync().contains('checking settings.json'),
      );
      tracker.stopTracking();
      await run.timeout(const Duration(seconds: 1));
      expect(
        log.file.readAsStringSync(),
        contains('Tracking is already running'),
      );
    },
  );

  test(
    'file rotation, range, stats.txt and real OBS client share accepted events',
    () async {
      final temp = Directory.systemTemp.createTempSync('hunt_engine_');
      addTearDown(() => temp.deleteSync(recursive: true));
      final file = File('${temp.path}/Game.log');
      final stats = File('${temp.path}/stats.txt');
      final log = AppLogger(file: File('${temp.path}/hunt_stats.log'));
      final server = HuntEventsServer(requestedPort: 0, logger: log);
      await server.start();
      final socket = await WebSocket.connect(
        'ws://127.0.0.1:${server.port}/v1/events',
      );
      final messages = <Map<String, dynamic>>[];
      socket.listen((data) => messages.add(jsonDecode(data as String)));
      addTearDown(() async {
        await socket.close();
        await server.close();
      });
      await _until(() => messages.isNotEmpty);
      expect(messages.single['type'], 'ready');

      // The old highlight already has a closing quote, but no newline.
      file.writeAsStringSync('$_lobby$_map$_started$_kill');
      final sounds = <String>[];
      final audio = Completer<void>();
      final tracker = TrackerEngine(
        updateInterval: const Duration(milliseconds: 5),
        events: server,
        huntFinder: _Finder(file),
        statsFile: stats,
        logger: log,
        playSound: (asset, {fallback}) {
          sounds.add(asset);
          return audio.future;
        },
      );
      final kills = <KillInfo>[];
      final subscription = tracker.kills.listen(kills.add);
      final watching = tracker.startTracking();
      addTearDown(() async {
        tracker.stopTracking();
        audio.complete();
        await watching;
        await subscription.cancel();
      });
      await _until(() => tracker.bundle.current.matches == 1);
      expect(tracker.bundle.current.totalKills, 0);
      expect(sounds, isEmpty);
      file.writeAsStringSync('\r\n$_kill', mode: FileMode.append);
      await _until(() => kills.length == 1 && sounds.isNotEmpty);
      expect(sounds, [Assets.assetsSxKill1]);

      // Overwrite with a larger file between polls. A restored bag in menu
      // must not start a new match. A blocked audio sink must not block OBS.
      file.writeAsStringSync(
        '$_menu<01:17:35> CMetaMissionBag state: Empty\n$_started'
        '<01:17:44> [Warning] [ReconnectFlow] [Reconnect] [MissionReconnectSuccess]\n'
        '$_lobby$_started$_map$_started$_down$_kill\n'
        '<01:28:57> [EAC] Client disconnected by server. Cause : MissionRequested. Reason: .\n'
        '$_started$_menu$_range$_started$_kill\n$_down$_menu$_kill\n',
      );
      await _until(
        () =>
            messages.length >= 3 &&
            tracker.state.map == "'menu'" &&
            log.file.readAsStringSync().contains(
              'matches=1; kills=2; deaths=1',
            ),
      );
      expect(tracker.bundle.current.history, [true]);
      expect(tracker.bundle.current.matches, 1);
      expect(tracker.bundle.current.currentMatchKills, 2);
      expect(tracker.bundle.current.currentMatchDeaths, 1);
      expect(tracker.state.activeMatch, isFalse);
      expect(stats.readAsStringSync(), contains('1 game, current:'));
      expect(stats.readAsStringSync(), contains('2/1'));
      expect(kills.map((k) => k.inMatch), [1, 2]);
      expect(messages.map((m) => m['type']), ['ready', 'kill', 'kill']);
      expect(messages.last['in_match'], 2);
      expect(messages.last['in_match_streak'], 1);
      expect(messages.last['total_streak'], 1);
      expect(messages.last['text'], 'Double Kill');
      expect(
        log.file.readAsStringSync(),
        contains('resumed, map=levels/creek'),
      );
    },
  );
}
