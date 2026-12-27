import 'dart:async';
import 'dart:io';

import 'package:hunt_stats/hunt_events_server.dart';
import 'package:hunt_stats/app_logger.dart';
import 'package:hunt_stats/game_log_reader.dart';
import 'package:hunt_stats/generated/assets.dart';
import 'package:hunt_stats/hunt_bundle.dart';
import 'package:hunt_stats/hunt_finder.dart';
import 'package:hunt_stats/observable_value.dart';
import 'package:hunt_stats/ringtone.dart';
import 'package:hunt_stats/text_stats_generator.dart';

class TrackerEngine {
  final _gameEventSubject = StreamController<_BaseEvent>.broadcast();

  final Duration updateInterval;

  final HuntFinder _huntFinder;
  final _log = AppLogger.instance;
  bool _tracking = false;

  final bundle = ObservableValue(
    current: HuntBundle(
      killStreak: 0,
      currentMatchKillStreak: 0,
      assists: 0,
      history: [],
      kills: 0,
      deaths: 0,
      currentMatchAssists: 0,
      currentMatchDeaths: 0,
      currentMatchKills: 0,
      matches: 0,
    ),
  );

  final _textGenerator = TextStatsGenerator(
    tableWidth: 32,
    style: TableStyle.simple,
  );

  final _kills = StreamController<KillInfo>.broadcast();

  Stream<KillInfo> get kills => _kills.stream;

  TrackerEngine({
    required this.updateInterval,
    required this.events,
    HuntFinder? huntFinder,
  }) : _huntFinder = huntFinder ?? HuntFinder() {
    _log.info('Tracker', 'Engine created; polling interval=$updateInterval');
    _gameEventSubject.stream.listen(_handleGameEvent);
    _kills.stream.listen(_sendKillBroadcast);
  }

  final HuntEventsServer events;

  void _sendKillBroadcast(KillInfo kill) {
    _log.info(
      'Broadcast',
      'Publishing kill over WebSocket; in_match=${kill.inMatch}; in_match_streak=${kill.inMatchStreak}; total_streak=${kill.totalStreak}',
    );
    final attrs = _createKillAttrs(kill.inMatch);
    events.publishKill(
      text: attrs.text,
      inMatch: kill.inMatch,
      inMatchStreak: kill.inMatchStreak,
      totalStreak: kill.totalStreak,
    );
  }

  bool? _missionActive;
  String? _lastMap;

  static _KillAttrs _createKillAttrs(int streak) {
    switch (streak) {
      case 1:
        return _KillAttrs(text: 'First Blood', audio: Assets.assetsSxKill1);

      case 2:
        return _KillAttrs(text: 'Double Kill', audio: Assets.assetsSxKill2);

      case 3:
        return _KillAttrs(text: 'Multi Kill', audio: Assets.assetsSxKill3);

      case 4:
        return _KillAttrs(text: 'Rampage', audio: Assets.assetsSxKill4);

      case 5:
        return _KillAttrs(text: 'Killing Spree', audio: Assets.assetsSxKill5);

      case 6:
        return _KillAttrs(text: 'Dominating', audio: Assets.assetsSxKill6);

      case 7:
        return _KillAttrs(text: 'Unstoppable', audio: Assets.assetsSxKill7);

      case 8:
        return _KillAttrs(text: 'Mega Kill', audio: Assets.assetsSxKill8);

      case 9:
        return _KillAttrs(text: 'Ultra Kill', audio: Assets.assetsSxKill9);

      case 10:
        return _KillAttrs(text: 'Whicked Sick', audio: Assets.assetsSxKill10);

      case 11:
        return _KillAttrs(text: 'Monster Kill', audio: Assets.assetsSxKill11);

      case 12:
        return _KillAttrs(text: 'Holy Shit', audio: Assets.assetsSxKill12);
      case 13:
      default:
        return _KillAttrs(text: 'God Like', audio: Assets.assetsSxKill13);
    }
  }

  TrackerState get state =>
      TrackerState(activeMatch: _missionActive, map: _lastMap);

  Completer<void>? _soundCompleter;

  Future<void> _handleGameEvent(_BaseEvent info) async {
    try {
      await _applyGameEvent(info);
    } catch (error, stackTrace) {
      _log.error(
        'Events',
        'Failed to handle ${info.runtimeType}',
        error,
        stackTrace,
      );
    }
  }

  Future<void> _applyGameEvent(_BaseEvent info) async {
    _log.info('Events', 'Handling ${info.runtimeType}');
    if (info is _HuntFound) {
      _log.info('Tracker', 'Tracking Game.log: ${info.attributes}');
    }
    if (info is _MapLoading) {
      _log.info('Mission', 'Map loading: ${info.levelName}');
      _lastMap = info.levelName;

      await _playMapSound(info.levelName);
    }

    bool writeFileStats = false;

    if (info is _StatsEvent) {
      switch (info.type) {
        case _StatsType.kill:
          final updated = bundle.set(bundle.current.addKill());
          _kills.add(
            KillInfo(
              inMatch: updated.currentMatchKills,
              totalStreak: updated.killStreak,
              inMatchStreak: updated.currentMatchKillStreak,
            ),
          );
          break;

        case _StatsType.death:
          bundle.set(bundle.current.addDeath());
          break;
      }

      _logBundle('Applied ${info.type.name}');
      await _soundCompleter?.future;

      switch (info.type) {
        case _StatsType.kill:
          final attrs = _createKillAttrs(bundle.current.currentMatchKills);
          if (await RingtonePlayer.isAssetExists(attrs.audio)) {
            RingtonePlayer.play(attrs.audio);
          } else {
            RingtonePlayer.play('assets/kill.wav');
          }
          break;

        case _StatsType.death:
          RingtonePlayer.play('assets/death.wav');
          break;
      }

      _soundCompleter = Completer();

      await Future.delayed(const Duration(seconds: 1));

      _soundCompleter?.complete();
      _soundCompleter = null;
    }

    if (info is _StatsEvent) {
      writeFileStats = true;
    }

    if (info is _MissionState) {
      final missionActive = info.state == 'MissionStarted';
      _log.info(
        'Mission',
        'Mission state=${info.state}; active=$_missionActive -> $missionActive',
      );

      if (_missionActive != missionActive) {
        _missionActive = missionActive;

        if (missionActive) {
          bundle.set(bundle.current.resetMatchData());
          _logBundle('New match started');
          writeFileStats = true;
        }
      }
    }

    if (writeFileStats) {
      await _textGenerator.write(bundle: bundle.current, file: _textStatsFile);
    }

    if (info is _MatchFinishReason) {
      bundle.set(bundle.current.addMatchResult(success: info.success));
      _logBundle('Match finished; success=${info.success}');
    }
  }

  void _logBundle(String reason) {
    final current = bundle.current;
    _log.info(
      'Statistics',
      '$reason; matches=${current.matches}; kills=${current.totalKills}; deaths=${current.totalDeaths}; current_match_kills=${current.currentMatchKills}; current_match_deaths=${current.currentMatchDeaths}; kill_streak=${current.killStreak}; history=${current.history}',
    );
  }

  File get _textStatsFile {
    final dir = File(Platform.resolvedExecutable).parent;
    return File('${dir.path}/stats.txt');
  }

  Future<void> _playMapSound(String mapName) async {
    switch (mapName) {
      case '\'menu\'':
        break;
      case '\'levels/colorado\'':
        RingtonePlayer.play(Assets.assetsColorado);
        break;
      case '\'levels/creek\'':
        RingtonePlayer.play(Assets.assetsCreek);
        break;
      case '\'levels/cemetery\'':
        RingtonePlayer.play(Assets.assetsCemetery);
        break;
      case '\'levels/civilwar\'':
        RingtonePlayer.play(Assets.assetsCivilwar);
        break;
    }
  }

  Future<void> startTracking() async {
    if (_tracking) {
      _log.warning('Tracker', 'Tracking is already running');
      return;
    }
    _tracking = true;
    _log.info('Tracker', 'Starting tracking');
    _logBundle(
      'Initial statistics; existing kills and deaths are not replayed',
    );
    try {
      await _trackGameLog();
    } catch (error, stackTrace) {
      _log.error(
        'Tracker',
        'Tracking stopped after an error; statistics will no longer update',
        error,
        stackTrace,
      );
    } finally {
      _tracking = false;
      _log.info('Tracker', 'Tracking stopped');
    }
  }

  void stopTracking() {
    _log.info('Tracker', 'Stop requested');
    _tracking = false;
  }

  Future<void> _trackGameLog() async {
    await _textGenerator.write(bundle: bundle.current, file: _textStatsFile);

    final logFile = await _huntFinder.findHuntGameLogFile();
    if (!_tracking) return;
    _gameEventSubject.add(_HuntFound(logFile.path));

    final reader = GameLogReader(logFile);
    var initialScanPending = true;
    var lastHeartbeat = DateTime.now();
    var lastChange = lastHeartbeat;
    String? lastReadError;
    while (_tracking) {
      if (!initialScanPending || lastReadError != null) {
        await Future.delayed(updateInterval);
        if (!_tracking) break;
      }

      try {
        final size = await logFile.length();
        if (initialScanPending) {
          _log.info(
            'Reader',
            'Scanning initial mission state: ${logFile.absolute.path}; size=$size',
          );
          reader.reset();
          final initial = await _findMissionState(reader, size);
          if (!_tracking) break;
          if (initial.state case final state?) {
            _gameEventSubject.add(_MissionState(state: state));
          }
          if (initial.map case final map?) {
            _gameEventSubject.add(_MapLoading(map));
          }
          initialScanPending = false;
          lastChange = DateTime.now();
          _log.info(
            'Reader',
            'Watching ${logFile.absolute.path}; initial offset=${reader.offset} bytes; only new kill/death events are counted',
          );
        } else {
          if (size < reader.offset) {
            _log.warning(
              'Reader',
              'Game.log truncated or replaced; previous offset=${reader.offset}; size=$size; reading from start',
            );
            reader.reset();
          }
          if (size > reader.offset) {
            lastChange = DateTime.now();
            await _readNewData(reader, size);
          }
        }

        if (lastReadError != null) {
          _log.info(
            'Reader',
            'Game.log reading resumed; offset=${reader.offset}',
          );
          lastReadError = null;
        }
        final now = DateTime.now();
        if (now.difference(lastHeartbeat) >= const Duration(minutes: 1)) {
          _log.info(
            'Reader',
            'Heartbeat; file=${logFile.absolute.path}; size=$size; offset=${reader.offset}; seconds_since_change=${now.difference(lastChange).inSeconds}',
          );
          _logBundle('Heartbeat');
          lastHeartbeat = now;
        }
      } on FileSystemException catch (error, stackTrace) {
        if (error is PathNotFoundException) reader.reset();
        final description = error.toString();
        if (description != lastReadError) {
          _log.error(
            'Reader',
            'Cannot read Game.log; retrying after $updateInterval; offset=${reader.offset}',
            error,
            stackTrace,
          );
          lastReadError = description;
        }
      }
    }
  }

  Future<void> _readNewData(GameLogReader reader, int size) async {
    final start = Stopwatch()..start();
    final startOffset = reader.offset;
    var lines = 0;
    var statsEvents = 0;
    var highlightsLines = 0;
    _log.info(
      'Reader',
      'Reading new data; file=${reader.file.absolute.path}; offset=$startOffset; size=$size',
    );

    await reader.readTo(size, (s) {
      lines++;
      try {
        final parts = s.split(' ').map((e) => e.trim()).toList();
        if (s.contains('Geforce Experience') ||
            s.contains('HUNTER_KILLED') ||
            s.contains('PLAYER_DOWNED')) {
          highlightsLines++;
          _log.info('Highlights', 'Source line: $s');
        }

        //<22:00:31> [EAC] Client disconnected by server. Cause : GameSessionEnded. Reason: Remote disconnected: PlayerKickManager.
        //<21:26:24> [EAC] Client disconnected by server. Cause : UserRequested. Reason: Remote disconnected: User requested to leave mission.
        //<21:41:16> [EAC] Client disconnected by server. Cause : MissionRequested. Reason: Remote disconnected: (null).

        final eacIndex = parts.indexOf('[EAC]');
        if (eacIndex != -1 &&
            parts[eacIndex + 1] == 'Client' &&
            parts[eacIndex + 2] == 'disconnected' &&
            parts[eacIndex + 3] == 'by' &&
            parts[eacIndex + 4] == 'server.' &&
            parts[eacIndex + 5] == 'Cause' &&
            parts[eacIndex + 6] == ':') {
          final reason = parts[eacIndex + 7];
          _log.info('Parser', 'Disconnect reason=$reason; source=$s');
          switch (reason) {
            case 'GameSessionEnded.':
            case 'UserRequested.':
              _gameEventSubject.add(_MatchFinishReason(success: false));
              break;

            case 'MissionRequested.':
              _gameEventSubject.add(_MatchFinishReason(success: true));
              break;
          }
        }

        final map = _findMissionMap(parts);
        if (map != null) {
          _log.info('Parser', 'Map recognized: $map; source=$s');
          _gameEventSubject.add(_MapLoading(map));
        }

        //<21:08:36> [Error] [Geforce Experience] Failed to save video 'PLAYER_DOWNED': NVGSDK_ERR_IPC_FAILED
        //<21:08:36> [Error] [Geforce Experience] Failed to save video 'HUNTER_KILLED': NVGSDK_ERR_IPC_FAILED
        //<21:14:11> [Geforce Experience] Saved video 'PLAYER_DOWNED'
        //<20:46:16> [Geforce Experience] Saved video 'HUNTER_KILLED'

        final savedIndex = parts.indexOf('Saved');
        final saveIndex = parts.indexOf('save');

        final preVideoIndex = savedIndex != -1 ? savedIndex : saveIndex;

        _StatsType? statsType;

        if (preVideoIndex != -1 && parts[preVideoIndex + 1] == 'video') {
          final videoType = parts[preVideoIndex + 2].replaceAll(':', '');

          switch (videoType) {
            case '\'HUNTER_KILLED\'':
              statsType = _StatsType.kill;
              break;

            case '\'PLAYER_DOWNED\'':
              statsType = _StatsType.death;
              break;
          }
        }

        if (statsType != null) {
          statsEvents++;
          _log.info('Parser', 'Recognized ${statsType.name}; source=$s');
          _gameEventSubject.add(_StatsEvent(type: statsType));
        } else if (s.contains('HUNTER_KILLED') || s.contains('PLAYER_DOWNED')) {
          _log.warning(
            'Parser',
            'Kill/death marker was not recognized as an event; source=$s',
          );
        }

        final state = _findMissionBag(parts);
        if (state != null) {
          _log.info('Parser', 'Mission state recognized: $state; source=$s');
          _gameEventSubject.add(_MissionState(state: state));
        }
      } catch (error, stackTrace) {
        _log.error(
          'Parser',
          'Cannot parse appended line $lines at read offset=$startOffset; source=$s',
          error,
          stackTrace,
        );
      }
    }, isCompleteWithoutNewline: _isCompleteHighlight);

    _log.info(
      'Reader',
      'Read completed; bytes=${reader.offset - startOffset}; lines=$lines; highlights_lines=$highlightsLines; stats_events=$statsEvents; next_offset=${reader.offset}; elapsed_ms=${start.elapsedMilliseconds}',
    );
  }

  static final _highlightRecord = RegExp(
    r"^<[^>]+>\s+(?:\[Error\]\s+)?\[Geforce Experience\]\s+"
    r"(?:Saved|Failed to save) video '(?:HUNTER_KILLED|PLAYER_DOWNED)'(?=$|[ :\t])",
  );

  static bool _isCompleteHighlight(String line) =>
      _highlightRecord.hasMatch(line);

  static String? _findMissionMap(List<String> parts) {
    final index = parts.indexOf('PrepareLevel');
    if (index != -1) {
      return parts[index + 1].trim().toLowerCase();
    } else {
      return null;
    }
  }

  Future<({String? state, String? map})> _findMissionState(
    GameLogReader reader,
    int size,
  ) async {
    String? state;
    String? map;
    var lines = 0;
    var highlightsLines = 0;

    await reader.readTo(size, (s) {
      lines++;
      if (s.contains('HUNTER_KILLED') || s.contains('PLAYER_DOWNED')) {
        highlightsLines++;
      }
      try {
        final parts = s.split(' ');
        state = _findMissionBag(parts) ?? state;
        map = _findMissionMap(parts) ?? map;
      } catch (error, stackTrace) {
        _log.error(
          'Parser',
          'Cannot parse initial line $lines; source=$s',
          error,
          stackTrace,
        );
      }
    }, isCompleteWithoutNewline: _isCompleteHighlight);

    _log.info(
      'Reader',
      'Initial scan completed; lines=$lines; mission_state=$state; map=$map; existing_highlights_lines=$highlightsLines',
    );
    if (state == null) {
      _log.warning('Reader', 'No mission state found in Game.log');
    }
    if (highlightsLines == 0) {
      _log.warning(
        'Highlights',
        'No existing kill/death markers in Game.log. Check Steam +log_writetofileverbosity 3 and NVIDIA Highlights (Hunter killed / Player downed) if kills/deaths remain zero',
      );
    }
    return (state: state, map: map);
  }

  static String? _findMissionBag(List<String> parts) {
    final index = parts.indexOf('CMetaMissionBag');
    if (index != -1) {
      return parts[index + 2];
    } else {
      return null;
    }
  }
}

enum _StatsType { kill, death }

class _StatsEvent extends _BaseEvent {
  final _StatsType type;

  _StatsEvent({required this.type});
}

class _MissionState extends _BaseEvent {
  /// One of MissionStarted, ContentsDumped, Empty
  final String state;

  _MissionState({required this.state});
}

class _MatchFinishReason extends _BaseEvent {
  final bool success;

  _MatchFinishReason({required this.success});
}

class _MapLoading extends _BaseEvent {
  final String levelName;

  _MapLoading(this.levelName);
}

class _HuntFound extends _BaseEvent {
  final String attributes;

  _HuntFound(this.attributes);
}

class _KillAttrs {
  final String text;
  final String audio;

  _KillAttrs({required this.text, required this.audio});
}

abstract class _BaseEvent {}

class TrackerState {
  final bool? activeMatch;
  final String? map;

  TrackerState({required this.activeMatch, required this.map});
}
