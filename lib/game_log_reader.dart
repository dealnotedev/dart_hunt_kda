import 'dart:convert';
import 'dart:io';

/// Reads a growing log in byte ranges while retaining incomplete UTF-8 and lines.
class GameLogReader {
  GameLogReader(this.file) {
    reset();
  }

  final File file;
  final _lines = _LineSink();
  late Sink<List<int>> _decoder;
  int _offset = 0;

  int get offset => _offset;

  void reset() {
    _offset = 0;
    // Do not close the previous decoder: that would emit its unfinished line.
    _decoder = const Utf8Decoder(allowMalformed: true).startChunkedConversion(
      const LineSplitter().startChunkedConversion(_lines),
    );
  }

  Future<void> readTo(int end, void Function(String) onLine) async {
    if (end == _offset) return;
    _lines.onLine = onLine;
    try {
      await for (final bytes in file.openRead(_offset, end)) {
        _decoder.add(bytes);
        _offset += bytes.length;
      }
    } finally {
      _lines.onLine = null;
    }
  }
}

class _LineSink implements Sink<String> {
  void Function(String)? onLine;

  @override
  void add(String line) => onLine?.call(line);

  @override
  void close() {}
}
