/// A fact from a single record. MatchTracker decides whether it counts.
sealed class GameEvent {
  const GameEvent();
}

enum Highlight implements GameEvent { kill, death }

enum Mission implements GameEvent {
  started,
  dumped,
  empty,
  reconnect,
  shootingRange,
}

enum Outcome implements GameEvent { extracted, lost }

final class LobbyStarting extends GameEvent {
  const LobbyStarting(this.id, {this.reconnect = false});
  final String id;
  final bool reconnect;
}

final class LevelLoaded extends GameEvent {
  const LevelLoaded(this.name);
  final String name;
}

/// Stateless parser shared by startup, live tailing and offline replay.
/// Reject unrelated lines before tokenization or regular expression matching.
abstract final class GameLogParser {
  static final _highlight = RegExp(
    r"^<[^>]+>\s+(?:\[Error\]\s+)?\[Geforce Experience\]\s+"
    r"(?:Saved|Failed to save)\s+video\s+'(HUNTER_KILLED|PLAYER_DOWNED)'(?=$|[ :\t])",
  );
  static final _level = RegExp(
    r'''(?:^|\s)(?:PrepareLevel|Level system is loading)\s+(['"]?)(menu|levels/[\w/-]+)\1(?=\s|$)''',
    caseSensitive: false,
  );
  static final _lobby = RegExp(r'\bLobby:\s+([1-9]\d*)(?:\s|$)');
  static final _bag = RegExp(r'CMetaMissionBag\s+state:\s+(\w+)');
  static final _cause = RegExp(
    r'\[EAC\]\s+Client disconnected by server\.\s+Cause\s*:\s*(\w+)\.',
  );

  /// Only a closed, correctly sourced video name can precede a delayed newline.
  static bool isCompleteHighlight(String line) => _highlight.hasMatch(line);

  static GameEvent? parse(
    String line, {
    void Function(String)? onUnknownHighlight,
  }) {
    final end = line.indexOf('>');
    if (end < 1 || !line.startsWith('<')) return null;
    var start = end + 1;
    while (start < line.length && line.codeUnitAt(start) <= 32) {
      start++;
    }
    if (start == line.length) return null;

    if (line.startsWith('CMetaMissionBag', start)) {
      return switch (_bag.firstMatch(line)?[1]) {
        'MissionStarted' => Mission.started,
        'Empty' => Mission.empty,
        'ContentsDumped' => Mission.dumped,
        _ => null,
      };
    }
    if (line.startsWith('[Geforce Experience]', start) ||
        line.startsWith('[Error]', start)) {
      if (!line.contains('[Geforce Experience]', start)) return null;
      final event = switch (_highlight.firstMatch(line)?[1]) {
        'HUNTER_KILLED' => Highlight.kill,
        'PLAYER_DOWNED' => Highlight.death,
        _ => null,
      };
      if (event == null &&
          (line.contains('HUNTER_KILLED') || line.contains('PLAYER_DOWNED'))) {
        onUnknownHighlight?.call(line);
      }
      return event;
    }
    if (line.startsWith('[EAC]', start)) {
      return switch (_cause.firstMatch(line)?[1]) {
        'MissionRequested' => Outcome.extracted,
        'GameSessionEnded' || 'UserRequested' => Outcome.lost,
        _ => null,
      };
    }
    if (line.startsWith('[Hunt Online]', start)) {
      final reconnect = line.contains('eLFSMI_ReconnectFastforward', start);
      if (reconnect || line.contains('CGameLobby::OnGameStarting()', start)) {
        final id = _lobby.firstMatch(line)?[1];
        if (id != null) return LobbyStarting(id, reconnect: reconnect);
        if (reconnect) return Mission.reconnect;
      }
      return null;
    }
    if (line.startsWith('[Warning]', start)) {
      if (line.contains('[MissionReconnectSuccess]', start) &&
          line.contains('[ReconnectFlow]', start)) {
        return Mission.reconnect;
      }
      return null;
    }
    if (line.startsWith('[LocalMission|ShootingRange]', start) ||
        (line.startsWith('=', start) &&
            line.contains(' Loading level levels/shooting ', start))) {
      return Mission.shootingRange;
    }
    if (line.startsWith('Level system is loading', start) ||
        line.startsWith('PrepareLevel', start) ||
        ((line.startsWith('[CryNetwork]', start) ||
                line.startsWith('=', start)) &&
            line.contains('PrepareLevel', start))) {
      final name = _level.firstMatch(line)?[2];
      if (name != null) return LevelLoaded(name.toLowerCase());
    }
    return null;
  }
}
