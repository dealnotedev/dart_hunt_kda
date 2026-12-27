import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:hunt_stats/app_logger.dart';
import 'package:hunt_stats/hunt_finder.dart';
import 'package:path/path.dart' as path;

void main() {
  late Directory steam;
  late File settings;
  late HuntFinder finder;
  setUp(() {
    steam = Directory.systemTemp.createTempSync('hunt_finder_');
    addTearDown(() => steam.deleteSync(recursive: true));
    settings = File(path.join(steam.path, 'settings.json'));
    finder = HuntFinder(
      logger: AppLogger(file: File(path.join(steam.path, 'diagnostics.log'))),
      steamDirectory: steam,
      settingsFiles: [settings],
    );
  });

  test(
    'detects delayed creation in a noncontiguous library and picks newest',
    () async {
      final vdf = File(path.join(steam.path, 'config', 'libraryfolders.vdf'));
      vdf.createSync(recursive: true);
      vdf.writeAsStringSync('''
"libraryfolders"
{
  "2"
  {
    "path" "${steam.path}"
  }
}
''');
      expect(await finder.findHuntGameLogFile(), isNull);
      final games = path.join(steam.path, 'steamapps', 'common');
      final old = File(path.join(games, 'Hunt Showdown', 'user', 'Game.log'));
      old.createSync(recursive: true);
      old.setLastModifiedSync(DateTime.utc(2020));
      final recent = File(
        path.join(games, 'Hunt Showdown 1896', 'user', 'Game.log'),
      );
      recent.createSync(recursive: true);
      expect((await finder.findHuntGameLogFile())?.path, recent.path);
    },
  );

  test('invalid settings can be fixed while waiting for the game', () async {
    settings.writeAsStringSync('{');
    expect(await finder.findHuntGameLogFile(), isNull);
    settings.writeAsStringSync(jsonEncode({'hunt_path': steam.path}));
    final log = File(path.join(steam.path, 'user', 'Game.log'));
    log.createSync(recursive: true);
    expect((await finder.findHuntGameLogFile())?.path, log.path);
  });
}
