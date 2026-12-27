import 'dart:io';

import 'package:hunt_stats/game_log_reader.dart';
import 'package:hunt_stats/tracking/game_log_parser.dart';
import 'package:hunt_stats/tracking/match_tracker.dart';

/// Replays all events as live input without starting the UI, audio or OBS.
/// Pass the Hunt user directory, LogBackups, or a chronological list of files.
Future<void> main(List<String> args) async {
  if (args.isEmpty || args.contains('--help') || args.contains('-h')) {
    stdout.writeln(
      'Usage: dart run tool/replay_tracker.dart <user-dir|LogBackups|Game*.log ...>',
    );
    if (args.isEmpty) exitCode = 64;
    return;
  }

  try {
    final files = args.length == 1 && Directory(args.single).existsSync()
        ? _discover(Directory(args.single))
        : args.map(File.new).toList();
    if (files.isEmpty || files.any((file) => !file.existsSync())) {
      stderr.writeln(
        'Provide an existing Game.log, backup files or a Hunt log directory.',
      );
      exitCode = 66;
      return;
    }
    await _replay(files);
  } on FileSystemException catch (error) {
    stderr.writeln('Cannot read logs. ${error.message}');
    exitCode = 74;
  }
}

Future<void> _replay(List<File> files) async {
  final tracker = MatchTracker();
  var bytes = 0, lines = 0, resumed = 0, ignoredKills = 0, ignoredDeaths = 0;

  void onLine(String line) {
    lines++;
    final event = GameLogParser.parse(line);
    if (event == null) return;
    final change = tracker.apply(event);
    if (change == MatchChange.resumed) resumed++;
    if (change == null) {
      if (event == Highlight.kill) ignoredKills++;
      if (event == Highlight.death) ignoredDeaths++;
    }
  }

  final watch = Stopwatch()..start();
  for (final (index, file) in files.indexed) {
    if (index > 0) tracker.logReplaced();
    final result = await GameLogReader(
      file,
    ).poll(onLine, isCompleteWithoutNewline: GameLogParser.isCompleteHighlight);
    bytes += result.bytesRead;
  }
  watch.stop();

  final stats = tracker.bundle;
  stdout.writeln(
    'files=${files.length} bytes=$bytes lines=$lines elapsed_ms=${watch.elapsedMilliseconds}\n'
    'matches=${stats.matches} resumed=$resumed extracted=${stats.extracted} lost=${stats.losses} '
    'unresolved=${stats.matches - stats.history.length}\n'
    'kills=${stats.totalKills} deaths=${stats.totalDeaths} '
    'ignored_kills=$ignoredKills ignored_deaths=$ignoredDeaths',
  );
}

List<File> _discover(Directory root) {
  final backups = Directory.fromUri(root.uri.resolve('LogBackups/'));
  final directory = backups.existsSync() ? backups : root;
  final archive = <({File file, DateTime date})>[];
  final pattern = RegExp(r'^Game Build\(\d+\).*\.log$', caseSensitive: false);
  for (final file in directory.listSync(followLinks: false).whereType<File>()) {
    final name = file.uri.pathSegments.last;
    if (pattern.hasMatch(name)) {
      archive.add((
        file: file,
        date: _backupDate(name) ?? file.lastModifiedSync(),
      ));
    }
  }
  archive.sort((a, b) {
    final order = a.date.compareTo(b.date);
    return order != 0 ? order : a.file.path.compareTo(b.file.path);
  });
  final current = File.fromUri(root.uri.resolve('Game.log'));
  return [
    for (final entry in archive) entry.file,
    if (current.existsSync()) current,
  ];
}

// Copied backups can share modification times. Prefer their game launch dates.
final _stamp = RegExp(
  r'(\d\d?) ([A-Za-z]{3}) (\d\d) \((\d\d) (\d\d) (\d\d)\)\.log$',
);
final _months = 'Jan Feb Mar Apr May Jun Jul Aug Sep Oct Nov Dec'.split(' ');

DateTime? _backupDate(String name) {
  final stamp = _stamp.firstMatch(name);
  if (stamp == null) return null;
  final month = _months.indexOf(stamp[2]!) + 1;
  if (month == 0) return null;
  int number(int index) => int.parse(stamp[index]!);
  return DateTime(
    2000 + number(3),
    month,
    number(1),
    number(4),
    number(5),
    number(6),
  );
}
