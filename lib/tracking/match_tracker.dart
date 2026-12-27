import 'package:hunt_stats/hunt_bundle.dart';
import 'package:hunt_stats/tracking/game_log_parser.dart';

/// Only accepted changes may trigger output. A resume preserves the entire bundle.
enum MatchChange { mapLoaded, started, resumed, kill, death, extracted, lost }

enum _Phase { idle, loading, active, closing, finished, range }

/// Synchronous session state, independent of file polling, sound and the UI.
/// Feed events in file order. Never de-duplicate Highlights by timestamp.
class MatchTracker {
  MatchTracker({bool initialScan = false}) : _scanning = initialScan;

  bool _scanning;
  HuntBundle _bundle = HuntBundle.empty;
  HuntBundle get bundle => _bundle;

  _Phase _phase = _Phase.idle;
  bool get active => _phase == _Phase.active;
  String? _map;
  String? get map => _map;

  // The loading screen and menu can outlive a Game.log. Only an unfinished
  // match can be resumed. Keep its identity separate from the incoming lobby.
  ({String? id, String map})? _unfinished;
  String? _lastFinishedId;
  String? _lobby;
  bool _reconnecting = false;
  bool _startedBeforeMap = false;

  void logReplaced() => _resetLevel(null);

  void _resetLevel(String? level) {
    _map = level;
    _phase = _Phase.idle;
    _lobby = null;
    _reconnecting = false;
    _startedBeforeMap = false;
  }

  /// Bootstrap remembers the current level and pending transitions only.
  /// Existing results and videos must never become live notifications.
  void finishInitialScan() {
    if (!_scanning) return;
    _scanning = false;
    if (active) {
      _bundle = _bundle.resetMatchData();
    } else {
      _unfinished = null;
    }
  }

  MatchChange? apply(GameEvent event) {
    final change = _advance(event);
    if (_scanning || change == null) return null;
    _bundle = switch (change) {
      MatchChange.started => _bundle.resetMatchData(),
      MatchChange.kill => _bundle.addKill(),
      MatchChange.death => _bundle.addDeath(),
      MatchChange.extracted => _bundle.addMatchResult(success: true),
      MatchChange.lost => _bundle.addMatchResult(success: false),
      MatchChange.mapLoaded || MatchChange.resumed => _bundle,
    };
    return change;
  }

  MatchChange? _advance(GameEvent event) {
    switch (event) {
      case LobbyStarting(:final id, :final reconnect):
        if (_lobby == id && (active || _phase == _Phase.loading)) return null;
        _reconnecting |= reconnect;
        _lobby = id;
        _map = null;
        _phase = id == _lastFinishedId ? _Phase.finished : _Phase.loading;
        _startedBeforeMap = false;
      case Mission.reconnect:
        _reconnecting = true;
      case Mission.shootingRange:
        _enterRange();
      case LevelLoaded(:final name):
        return _load(name);
      case Mission.started:
        if (_phase != _Phase.loading) return null;
        if (_map == null) {
          // The post-crash log can restore the bag before PrepareLevel.
          _startedBeforeMap = true;
          return null;
        }
        return _start();
      case Mission.dumped:
      case Mission.empty:
        _startedBeforeMap = false;
        // EAC can arrive on either side of ContentsDumped. Stop accepting
        // Highlights, but retain one result slot until the next level.
        if (active) _phase = _Phase.closing;
      case Highlight.kill:
        return active ? MatchChange.kill : null;
      case Highlight.death:
        return active ? MatchChange.death : null;
      case Outcome.extracted:
      case Outcome.lost:
        if ((!active && _phase != _Phase.closing) || _unfinished == null) {
          return null;
        }
        _lastFinishedId = _unfinished!.id;
        _unfinished = null;
        _phase = _Phase.finished;
        return event == Outcome.extracted
            ? MatchChange.extracted
            : MatchChange.lost;
    }
    return null;
  }

  void _enterRange() {
    _resetLevel('levels/shooting');
    _phase = _Phase.range;
  }

  MatchChange? _load(String name) {
    if (name == 'menu') {
      _resetLevel(name);
      return null;
    }
    if (name == 'levels/shooting') {
      _enterRange();
      return null;
    }
    // PrepareLevel and "Level system is loading" normally describe one load.
    if (_map == name && (active || _phase == _Phase.loading)) return null;
    // A repeated OnGameStarting for the last finished ID is stale.
    if (_phase == _Phase.finished && _map == null) {
      return null;
    }
    // A new map without its own OnGameStarting must not inherit the old ID.
    if (_phase == _Phase.finished || (_map != null && _map != name)) {
      _lobby = null;
    }
    _map = name;
    _phase = _Phase.loading;
    return _startedBeforeMap ? _start() : MatchChange.mapLoaded;
  }

  MatchChange _start() {
    final previous = _unfinished;
    final knownIds = previous?.id != null && _lobby != null;
    final resume =
        previous != null &&
        (knownIds
            ? previous.id == _lobby
            : _reconnecting && previous.map == _map);
    _unfinished = (id: _lobby ?? (resume ? previous.id : null), map: _map!);
    _phase = _Phase.active;
    _startedBeforeMap = false;
    _reconnecting = false;
    return resume ? MatchChange.resumed : MatchChange.started;
  }
}
