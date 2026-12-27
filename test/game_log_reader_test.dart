import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:hunt_stats/game_log_reader.dart';

void main() {
  late File file;
  late GameLogReader reader;
  final lines = <String>[];

  setUp(() {
    final directory = Directory.systemTemp.createTempSync('hunt_reader_');
    addTearDown(() => directory.deleteSync(recursive: true));
    file = File('${directory.path}/Game.log');
    reader = GameLogReader(file);
    lines.clear();
  });

  test('retains split UTF-8, event text and CRLF across reads', () async {
    const event = "<00:14:09> [Geforce Experience] Saved video 'HUNTER_KILLED'";
    final firstByte = utf8.encode('ї').first;
    file.writeAsBytesSync([firstByte]);
    await reader.readTo(file.lengthSync(), lines.add);
    expect(lines, isEmpty);
    expect(reader.offset, 1);

    file.writeAsBytesSync([
      utf8.encode('ї').last,
      ...utf8.encode('\r\n${event.substring(0, event.indexOf('KILLED'))}'),
    ], mode: FileMode.append);
    await reader.readTo(file.lengthSync(), lines.add);
    expect(lines, ['ї']);

    file.writeAsStringSync("KILLED'\r", mode: FileMode.append);
    await reader.readTo(file.lengthSync(), lines.add);
    file.writeAsStringSync('\n', mode: FileMode.append);
    await reader.readTo(file.lengthSync(), lines.add);
    await reader.readTo(file.lengthSync(), lines.add);
    expect(lines, ['ї', event]);
    expect(reader.offset, file.lengthSync());
  });

  test(
    'keeps bytes appended after the initial snapshot for the next read',
    () async {
      file.writeAsStringSync('old\n');
      final snapshot = file.lengthSync();
      file.writeAsStringSync('new\n', mode: FileMode.append);

      await reader.readTo(snapshot, lines.add);
      expect(lines, ['old']);
      expect(reader.offset, snapshot);

      await reader.readTo(file.lengthSync(), lines.add);
      expect(lines, ['old', 'new']);
    },
  );

  test('reset discards the unfinished line from a replaced file', () async {
    file.writeAsStringSync('incomplete');
    await reader.readTo(file.lengthSync(), lines.add);
    expect(lines, isEmpty);

    file.writeAsStringSync('new\n');
    reader.reset();
    await reader.readTo(file.lengthSync(), lines.add);
    expect(lines, ['new']);
  });

  group('poll', () {
    Future<({int size, int bytesRead})> poll() => reader.poll(
      lines.add,
      onReplaced: () => lines.add('rotation'),
      isCompleteWithoutNewline: (line) => line == 'event',
    );

    test('detects same-size replacement before the first new line', () async {
      file.writeAsStringSync('old\n');
      expect(await poll(), (size: 4, bytesRead: 4));
      file.writeAsStringSync('new\n');
      file.setLastModifiedSync(DateTime.utc(2020));
      expect(await poll(), (size: 4, bytesRead: 4));
      expect(await poll(), (size: 4, bytesRead: 0));
      expect(lines, ['old', 'rotation', 'new']);
    });

    test('rechecks unchanged timestamps and a shared suffix', () async {
      final suffix = 'x' * 1024;
      final date = DateTime.utc(2020);
      file.writeAsStringSync('old\n$suffix');
      file.setLastModifiedSync(date);
      await poll();
      file.writeAsStringSync('new\n$suffix');
      file.setLastModifiedSync(date);
      for (var i = 0; i < 12; i++) {
        await poll();
      }
      expect(lines, ['old', 'rotation', 'new']);
    });

    test(
      'larger replacement discards incomplete UTF-8 and pending lines',
      () async {
        final header = 'a' * 1024;
        file.writeAsBytesSync([...utf8.encode('$header\nold'), 0xd1]);
        await poll();
        file.writeAsStringSync('$header\nnew session\n');
        final size = file.lengthSync();
        expect(await poll(), (size: size, bytesRead: size));
        expect(lines, [header, 'rotation', header, 'new session']);
      },
    );

    test(
      'temporary disappearance preserves the offset and partial line',
      () async {
        file.writeAsStringSync('old\npar');
        await poll();
        final backup = file.renameSync('${file.path}.bak');
        await expectLater(poll(), throwsA(isA<FileSystemException>()));
        backup.renameSync(file.path);
        file.writeAsStringSync('tial\n', mode: FileMode.append);
        expect(await poll(), (size: 12, bytesRead: 5));
        expect(lines, ['old', 'partial']);
      },
    );

    test('small appends cross the sample boundary without replay', () async {
      final expected = <String>[];
      for (final n in [240, 10, 5, 1, 2, 256, 37, 7, 300000, 4]) {
        final line = 'ї${'x' * n}';
        file.writeAsStringSync('$line\n', mode: FileMode.append);
        final result = await poll();
        expect(result.bytesRead, n + 3);
        expected.add(line);
      }
      expect(lines, expected);
    });

    test(
      'truncation clears an early-delivered event even at zero size',
      () async {
        file.writeAsStringSync('event');
        await poll();
        file.writeAsStringSync('');
        expect(await poll(), (size: 0, bytesRead: 0));
        await poll();
        file.writeAsStringSync('new\n');
        await poll();
        expect(lines, ['event', 'rotation', 'new']);
      },
    );
  });

  test('delivers a self-terminating event once before its newline', () async {
    const event = "<00:14:09> [Geforce Experience] Saved video 'HUNTER_KILLED'";
    Future<void> read() => reader.readTo(
      file.lengthSync(),
      lines.add,
      isCompleteWithoutNewline: (line) => line.startsWith(event),
    );

    file.writeAsStringSync(event.substring(0, event.length - 1));
    await read();
    expect(lines, isEmpty);

    file.writeAsStringSync("'", mode: FileMode.append);
    await read();
    expect(lines, [event]);

    file.writeAsStringSync(' suffix', mode: FileMode.append);
    await read();
    expect(lines, [event]);

    file.writeAsStringSync('\r', mode: FileMode.append);
    await read();
    file.writeAsStringSync('\nordinary line\r\n$event', mode: FileMode.append);
    await read();
    expect(lines, [event, 'ordinary line', event]);

    file.writeAsStringSync('replacement\n');
    reader.reset();
    await read();
    expect(lines, [event, 'ordinary line', event, 'replacement']);
  });
}
