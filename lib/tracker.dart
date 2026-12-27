import 'dart:async';
import 'dart:io';

import 'package:hunt_stats/app_logger.dart';
import 'package:hunt_stats/game_log_reader.dart';
import 'package:hunt_stats/generated/assets.dart';
import 'package:hunt_stats/hunt_bundle.dart';
import 'package:hunt_stats/hunt_events_server.dart';
import 'package:hunt_stats/hunt_finder.dart';
import 'package:hunt_stats/observable_value.dart';
import 'package:hunt_stats/ringtone.dart';
import 'package:hunt_stats/text_stats_generator.dart';
import 'package:hunt_stats/tracking/game_log_parser.dart';
import 'package:hunt_stats/tracking/match_tracker.dart';

/// Polls one Game.log. Match decisions are synchronous. All outputs consume
/// the same accepted changes, independently of audio playback latency.
class TrackerEngine {
  TrackerEngine({
    required this.updateInterval,
    required this.events,
    HuntFinder? huntFinder,
    AppLogger? logger,
    File? statsFile,
    Future<void> Function(String, {String? fallback})? playSound,
  }) : _huntFinder = huntFinder ?? HuntFinder(logger: logger),
       _log = logger ?? AppLogger.instance,
       _statsFile =
           statsFile ??
           File('${File(Platform.resolvedExecutable).parent.path}/stats.txt'),
       _play = playSound ?? RingtonePlayer.play;

  final Duration updateInterval;
  final HuntEventsServer events;
  final HuntFinder _huntFinder;
  final AppLogger _log;
  final File _statsFile;
  final Future<void> Function(String, {String? fallback}) _play;
  final _textGenerator = TextStatsGenerator(
    tableWidth: 32,
    style: TableStyle.simple,
  );
  final _kills = StreamController<KillInfo>.broadcast();
  Stream<KillInfo> get kills => _kills.stream;
  final bundle = ObservableValue(current: HuntBundle.empty);

  MatchTracker _session = MatchTracker(initialScan: true);
  bool _running = false;
  bool _tracking = false;
  Completer<void>? _waiting;
  Future<void> _audio = Future.value();

  TrackerState get state => TrackerState(
    activeMatch: _session.active,
    map: _session.map == null ? null : "'${_session.map}'",
  );

  Future<void> startTracking() async {
    if (_running) {
      _log.warning('Tracker', 'Tracking is already running');
      return;
    }
    _running = _tracking = true;
    _session = MatchTracker(initialScan: true);
    _audio = Future.value();
    if (bundle.current != HuntBundle.empty) bundle.set(HuntBundle.empty);
    _log.info('Tracker', 'Starting tracking, polling interval=$updateInterval');
    try {
      await _writeStats();
      while (_tracking) {
        final file = await _huntFinder.findHuntGameLogFile();
        if (!_tracking) break;
        if (file != null) {
          await _watch(GameLogReader(file));
          break;
        }
        await _wait(const Duration(seconds: 5));
      }
    } catch (error, stackTrace) {
      _log.error(
        'Tracker',
        'Tracking stopped after an error',
        error,
        stackTrace,
      );
    } finally {
      _running = _tracking = false;
      _log.info('Tracker', 'Tracking stopped');
    }
  }

  void stopTracking() {
    _tracking = false;
    final waiting = _waiting;
    if (waiting != null && !waiting.isCompleted) waiting.complete();
  }

  Future<void> _wait(Duration duration) async {
    if (!_tracking) return;
    final wake = _waiting = Completer<void>();
    final timer = Timer(duration, wake.complete);
    await wake.future;
    timer.cancel();
    _waiting = null;
  }

  Future<void> _watch(GameLogReader reader) async {
    var initial = true;
    var lastHeartbeat = DateTime.now();
    var lastChange = lastHeartbeat;
    String? lastReadError;
    void warnUnknownHighlight(String line) {
      _log.warning('Highlights', 'Unrecognized kill/death record: $line');
    }

    _log.info(
      'Reader',
      'Scanning initial mission state: ${reader.file.absolute.path}',
    );

    while (_tracking) {
      final before = bundle.current;
      final start = Stopwatch()..start();
      var lines = 0;
      var highlights = 0;
      try {
        final result = await reader.poll(
          (line) {
            if (!_tracking) return;
            lines++;
            final event = GameLogParser.parse(
              line,
              onUnknownHighlight: initial ? null : warnUnknownHighlight,
            );
            if (event == null) return;
            if (event is Highlight) highlights++;
            final change = _session.apply(event);
            if (initial) return;
            if (event is Highlight) {
              _log.info('Highlights', '${change?.name ?? "ignored"}: $line');
            }
            if (change == null) return;
            try {
              _publish(change);
            } catch (error, stackTrace) {
              // Output failures must not rewind the reader or lose later events.
              _log.error(
                'Events',
                'Cannot publish ${change.name}',
                error,
                stackTrace,
              );
            }
          },
          isCompleteWithoutNewline: GameLogParser.isCompleteHighlight,
          onReplaced: () {
            _session.logReplaced();
            _log.info(
              'Reader',
              'Game.log replaced, waiting for mission identity',
            );
          },
        );
        if (initial && _tracking) {
          _session.finishInitialScan();
          initial = false;
          if (_session.active) bundle.set(_session.bundle);
          _log.info(
            'Reader',
            'Initial scan completed: active=${_session.active}, map=${_session.map}, existing highlights=$highlights (skipped)',
          );
          if (highlights == 0) {
            _log.warning(
              'Highlights',
              'No existing kill/death markers. Check +log_writetofileverbosity 3 and NVIDIA Highlights if kills/deaths remain zero',
            );
          }
        }
        if (result.bytesRead > 0) {
          lastChange = DateTime.now();
          _log.info(
            'Reader',
            'Read ${result.bytesRead} bytes, lines=$lines, highlights=$highlights, offset=${reader.offset}, elapsed_ms=${start.elapsedMilliseconds}',
          );
        }
        if (lastReadError != null) {
          _log.info(
            'Reader',
            'Game.log reading resumed, offset=${reader.offset}',
          );
          lastReadError = null;
        }
        final now = DateTime.now();
        if (now.difference(lastHeartbeat) >= const Duration(minutes: 1)) {
          _log.info(
            'Reader',
            'Heartbeat: size=${result.size}, offset=${reader.offset}, seconds_since_change=${now.difference(lastChange).inSeconds}',
          );
          _logBundle('Heartbeat');
          lastHeartbeat = now;
        }
      } on FileSystemException catch (error, stackTrace) {
        final description = error.toString();
        if (description != lastReadError) {
          _log.error(
            'Reader',
            'Cannot read Game.log, retrying after $updateInterval at ${reader.offset}',
            error,
            stackTrace,
          );
          lastReadError = description;
        }
      }
      // At most one writer and one snapshot per batch, even for a burst of kills.
      if (before != bundle.current) await _writeStats();
      await _wait(updateInterval);
    }
  }

  Future<void> _writeStats() => _textGenerator.write(
    bundle: bundle.current,
    file: _statsFile,
    logger: _log,
  );

  void _publish(MatchChange change) {
    final current = _session.bundle;
    if (bundle.current != current) bundle.set(current);
    _logBundle(change.name);
    switch (change) {
      case MatchChange.kill:
        final kill = KillInfo(
          inMatch: current.currentMatchKills,
          totalStreak: current.killStreak,
          inMatchStreak: current.currentMatchKillStreak,
        );
        _kills.add(kill);
        final attrs = _announcement(kill.inMatch);
        _enqueueSound(attrs.audio, fallback: 'assets/kill.wav');
        events.publishKill(
          text: attrs.text,
          inMatch: kill.inMatch,
          inMatchStreak: kill.inMatchStreak,
          totalStreak: kill.totalStreak,
        );
      case MatchChange.death:
        _enqueueSound('assets/death.wav');
      case MatchChange.mapLoaded:
        final sound = _maps[_session.map];
        if (sound != null) _enqueueSound(sound, cooldown: false);
      case MatchChange.started:
      case MatchChange.resumed:
      case MatchChange.extracted:
      case MatchChange.lost:
        break;
    }
  }

  // Capture the asset at event time. A slow sound must never delay counting,
  // stats.txt or OBS, nor read the next kill's streak when its turn arrives.
  void _enqueueSound(String asset, {String? fallback, bool cooldown = true}) {
    final session = _session;
    _audio = _audio.then((_) async {
      if (!_tracking || session != _session) return;
      try {
        await _play(asset, fallback: fallback);
        if (cooldown) await Future<void>.delayed(const Duration(seconds: 1));
      } catch (error, stackTrace) {
        _log.error('Audio', 'Cannot play $asset', error, stackTrace);
      }
    });
  }

  void _logBundle(String reason) {
    final current = bundle.current;
    _log.info(
      'Statistics',
      '$reason, map=${_session.map}, matches=${current.matches}, kills=${current.totalKills}, deaths=${current.totalDeaths}, current_match_kills=${current.currentMatchKills}, current_match_deaths=${current.currentMatchDeaths}, kill_streak=${current.killStreak}, results=${current.history.length}',
    );
  }

  static const _maps = {
    'levels/colorado': Assets.assetsColorado,
    'levels/creek': Assets.assetsCreek,
    'levels/cemetery': Assets.assetsCemetery,
    'levels/civilwar': Assets.assetsCivilwar,
  };

  static ({String text, String audio}) _announcement(int number) =>
      switch (number) {
        1 => (text: 'First Blood', audio: Assets.assetsSxKill1),
        2 => (text: 'Double Kill', audio: Assets.assetsSxKill2),
        3 => (text: 'Multi Kill', audio: Assets.assetsSxKill3),
        4 => (text: 'Rampage', audio: Assets.assetsSxKill4),
        5 => (text: 'Killing Spree', audio: Assets.assetsSxKill5),
        6 => (text: 'Dominating', audio: Assets.assetsSxKill6),
        7 => (text: 'Unstoppable', audio: Assets.assetsSxKill7),
        8 => (text: 'Mega Kill', audio: Assets.assetsSxKill8),
        9 => (text: 'Ultra Kill', audio: Assets.assetsSxKill9),
        10 => (text: 'Whicked Sick', audio: Assets.assetsSxKill10),
        11 => (text: 'Monster Kill', audio: Assets.assetsSxKill11),
        12 => (text: 'Holy Shit', audio: Assets.assetsSxKill12),
        _ => (text: 'God Like', audio: Assets.assetsSxKill13),
      };
}

class TrackerState {
  final bool? activeMatch;
  final String? map;

  TrackerState({required this.activeMatch, required this.map});
}
