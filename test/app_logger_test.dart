import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:hunt_stats/app_logger.dart';
import 'package:path/path.dart' as path;

void main() {
  late Directory directory;
  late File file;

  setUp(() {
    directory = Directory.systemTemp.createTempSync('hunt_stats_logger_');
    file = File(path.join(directory.path, AppLogger.fileName));
  });

  tearDown(() => directory.deleteSync(recursive: true));

  test('default log location is beside the executable', () {
    expect(
      AppLogger().file.parent.path,
      File(Platform.resolvedExecutable).parent.path,
    );
  });

  test('starts a fresh log and appends UTF-8 diagnostics', () {
    file.writeAsStringSync('previous session\n');
    final logger = AppLogger(file: file);
    logger.startSession(['-silent']);
    logger.info('Discovery', r'Selected Game.log: D:\Ігри\Hunt\user\Game.log');

    final contents = file.readAsStringSync();
    expect(contents, isNot(contains('previous session')));
    expect(contents.split('\n').first, contains('Session started'));
    expect(contents, contains('arguments=[-silent]'));
    expect(contents, contains('Working directory:'));
    expect(contents, contains(r'D:\Ігри\Hunt\user\Game.log'));
    expect(
      contents,
      matches(RegExp(r'\d{4}-\d{2}-\d{2}T.*Z \[\d+\] \[INFO\] \[Discovery\]')),
    );
  });

  test('includes error and stack trace with stage on every line', () {
    AppLogger(file: file).error(
      'Reader',
      'Cannot read Game.log',
      StateError('read failed'),
      StackTrace.fromString('frame one\nframe two'),
    );

    final lines = file.readAsLinesSync();
    expect(lines, hasLength(3));
    expect(lines.every((line) => line.contains('[ERROR] [Reader]')), isTrue);
    expect(lines.first, contains('read failed'));
    expect(lines.last, contains('frame two'));
  });

  test('continues appending after the log exceeds 5 MiB', () {
    final logger = AppLogger(file: file);
    logger.startSession([]);
    logger.info('Tracker', 'x' * (6 * 1024 * 1024));
    final length = file.lengthSync();

    logger.info('Tracker', 'new entry');

    expect(length, greaterThan(6 * 1024 * 1024));
    expect(file.lengthSync(), greaterThan(length));
    expect(directory.listSync(), hasLength(1));
  });

  test('a write failure does not throw and writing can recover', () {
    final target = Directory(file.path)..createSync();
    final logger = AppLogger(file: file);
    expect(() => logger.startSession([]), returnsNormally);
    target.deleteSync();

    logger.info('Tracker', 'recovered');
    expect(file.readAsStringSync(), contains('recovered'));
  });
}
