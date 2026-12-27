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
