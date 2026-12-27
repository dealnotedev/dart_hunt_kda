import 'dart:convert';
import 'dart:io';
import 'dart:math';
import 'dart:typed_data';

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
  FileStat? _lastStat;
  int _idlePolls = 0;

  // Sample the log header and the bytes immediately before the cursor. These
  // small, fixed buffers never retain a decoded line or an entire read chunk.
  static const _sampleSize = 256;
  final _head = Uint8List(_sampleSize);
  final _tail = Uint8List(_sampleSize);

  int get offset => _offset;

  /// Consumes one snapshot. `bytesRead` counts newly decoded bytes only.
  ///
  /// On truncation or replacement, [onReplaced] runs before any new lines.
  /// A missing or inaccessible file leaves the cursor and decoder intact so
  /// that the same file can reappear without replaying previous events.
  Future<({int size, int bytesRead})> poll(
    void Function(String) onLine, {
    bool Function(String)? isCompleteWithoutNewline,
    void Function()? onReplaced,
  }) async {
    final stat = await file.stat();
    if (stat.type == FileSystemEntityType.notFound) {
      _lastStat = null;
      throw FileSystemException('Cannot stat Game.log', file.path);
    }
    // Windows may defer last-write timestamps while the writer is open.
    // Always verify growth, and recheck even identical metadata periodically.
    if (stat.size == _offset &&
        stat.modified == _lastStat?.modified &&
        stat.changed == _lastStat?.changed &&
        ++_idlePolls < 10) {
      return (size: stat.size, bytesRead: 0);
    }
    _idlePolls = 0;
    _lastStat = null;
    final bytesRead = await readTo(
      stat.size,
      onLine,
      isCompleteWithoutNewline: isCompleteWithoutNewline,
      onReplaced: onReplaced,
    );
    _lastStat = stat;
    return (size: stat.size, bytesRead: bytesRead);
  }

  void reset() {
    _offset = 0;
    _lastStat = null;
    _idlePolls = 0;
    // Do not close the previous decoder: that would emit its unfinished line.
    _lines.deliveredPendingLine = false;
    _text = _PendingTextSink(
      const LineSplitter().startChunkedConversion(_lines),
    );
    _decoder = const Utf8Decoder(allowMalformed: true)
        .startChunkedConversion(_text);
  }

  /// Reads up to byte [end] (exclusive) and returns the newly decoded length.
  /// [isCompleteWithoutNewline] can accept specific records whose own syntax
  /// marks their end. A later line terminator does not deliver them again.
  Future<int> readTo(
    int end,
    void Function(String) onLine, {
    bool Function(String)? isCompleteWithoutNewline,
    void Function()? onReplaced,
  }) async {
    if (end == 0) {
      if (_offset != 0) {
        reset();
        onReplaced?.call();
      }
      return 0;
    }

    // Verify and consume through one handle, even if the path is renamed.
    final input = await file.open();
    try {
      if (end < _offset || !await _matchesCursor(input)) {
        reset();
        onReplaced?.call();
        await input.setPosition(0);
      }
      _lines.onLine = onLine;
      final start = _offset;
      while (_offset < end) {
        final bytes = await input.read(min(end - _offset, 256 * 1024));
        if (bytes.isEmpty) break;
        _decoder.add(bytes);
        _remember(bytes);
        _offset += bytes.length;
      }
      if (_offset > start &&
          isCompleteWithoutNewline != null &&
          !_lines.deliveredPendingLine &&
          _text.pending.isNotEmpty) {
        final line = _text.pending.toString();
        if (isCompleteWithoutNewline(line)) {
          _lines.deliveredPendingLine = true;
          onLine(line);
        }
      }
      return _offset - start;
    } finally {
      _lines.onLine = null;
      await input.close();
    }
  }

  // A successful check leaves the handle at the first unread byte.
  Future<bool> _matchesCursor(RandomAccessFile input) async {
    if (_offset == 0) return true;
    final count = min(_sampleSize, _offset);
    if (!await _matches(input, _head, count)) return false;
    if (_offset == count) return true;
    await input.setPosition(_offset - count);
    return _matches(input, _tail, count);
  }

  static Future<bool> _matches(
    RandomAccessFile input,
    Uint8List sample,
    int count,
  ) async {
    final bytes = await input.read(count);
    if (bytes.length != count) return false;
    for (var i = 0; i < count; i++) {
      if (bytes[i] != sample[i]) return false;
    }
    return true;
  }

  void _remember(Uint8List bytes) {
    if (_offset < _sampleSize) {
      _head.setRange(_offset, min(_sampleSize, _offset + bytes.length), bytes);
    }
    final count = min(bytes.length, _sampleSize);
    final keep = min(_offset, _sampleSize - count);
    if (keep > 0) {
      _tail.setRange(0, keep, _tail, min(_offset, _sampleSize) - keep);
    }
    _tail.setRange(keep, keep + count, bytes, bytes.length - count);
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
