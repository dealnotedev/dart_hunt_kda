import 'dart:convert';
import 'dart:io';

/// Reads a growing log in byte ranges while retaining incomplete UTF-8 and lines.
class GameLogReader {
  GameLogReader(this.file) {
    reset();
  }

  final File file;
  final _lines = _LineSink();
  late _PendingTextSink _text;
  late Sink<List<int>> _decoder;
  int _offset = 0;

  int get offset => _offset;

  void reset() {
    _offset = 0;
    // Do not close the previous decoder: that would emit its unfinished line.
    _lines.deliveredPendingLine = false;
    _text = _PendingTextSink(
      const LineSplitter().startChunkedConversion(_lines),
    );
    _decoder = const Utf8Decoder(allowMalformed: true)
        .startChunkedConversion(_text);
  }

  /// [isCompleteWithoutNewline] can accept specific records whose own syntax
  /// marks their end. A later line terminator does not deliver them again.
  Future<void> readTo(
    int end,
    void Function(String) onLine, {
    bool Function(String)? isCompleteWithoutNewline,
  }) async {
    if (end == _offset) return;
    _lines.onLine = onLine;
    try {
      await for (final bytes in file.openRead(_offset, end)) {
        _decoder.add(bytes);
        _offset += bytes.length;
      }
      if (isCompleteWithoutNewline != null &&
          !_lines.deliveredPendingLine &&
          _text.pending.isNotEmpty) {
        final line = _text.pending.toString();
        if (isCompleteWithoutNewline(line)) {
          _lines.deliveredPendingLine = true;
          onLine(line);
        }
      }
    } finally {
      _lines.onLine = null;
    }
  }
}

class _PendingTextSink implements Sink<String> {
  _PendingTextSink(this.splitter);

  final Sink<String> splitter;
  final pending = StringBuffer();

  @override
  void add(String text) {
    final cr = text.lastIndexOf('\r');
    final lf = text.lastIndexOf('\n');
    final lastBreak = cr > lf ? cr : lf;
    if (lastBreak >= 0) pending.clear();
    pending.write(text.substring(lastBreak + 1));
    splitter.add(text);
  }

  @override
  void close() => splitter.close();
}

class _LineSink implements Sink<String> {
  void Function(String)? onLine;
  bool deliveredPendingLine = false;

  @override
  void add(String line) {
    if (deliveredPendingLine) {
      deliveredPendingLine = false;
    } else {
      onLine?.call(line);
    }
  }

  @override
  void close() {}
}
