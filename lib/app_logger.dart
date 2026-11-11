import 'dart:convert';
import 'dart:io';

import 'package:path/path.dart' as path;

/// A synchronous append keeps the last diagnostic available even after a crash.
class AppLogger {
  static final instance = AppLogger();
  static const fileName = 'hunt_stats.log';

  final File file;
  String? _lastWriteError;

  AppLogger({File? file})
    : file =
          file ??
          File(
            path.join(File(Platform.resolvedExecutable).parent.path, fileName),
          );

  void startSession(List<String> args) {
    _write(
      'INFO',
      'Application',
      'Session started; pid=$pid; arguments=$args',
      mode: FileMode.write,
    );
    info('Application', 'Diagnostic file: ${file.absolute.path}');
    info('Application', 'Executable: ${Platform.resolvedExecutable}');
    info(
      'Application',
      'Build: ${const String.fromEnvironment('FLUTTER_BUILD_NAME', defaultValue: 'unknown')}+${const String.fromEnvironment('FLUTTER_BUILD_NUMBER', defaultValue: 'unknown')}',
    );
    info('Application', 'Working directory: ${Directory.current.path}');
    info(
      'Application',
      'OS: ${Platform.operatingSystemVersion}; Dart: ${Platform.version}',
    );
  }

  void info(String stage, String message) => _write('INFO', stage, message);

  void warning(String stage, String message) => _write('WARN', stage, message);

  void error(
    String stage,
    String message,
    Object error,
    StackTrace stackTrace,
  ) {
    _write('ERROR', stage, '$message; error=$error\n$stackTrace');
  }

  void _write(
    String level,
    String stage,
    String message, {
    FileMode mode = FileMode.append,
  }) {
    final prefix =
        '${DateTime.now().toUtc().toIso8601String()} [$pid] [$level] [$stage]';
    final entry =
        '${const LineSplitter().convert(message).map((line) => '$prefix $line').join('\n')}\n';

    try {
      file.writeAsStringSync(entry, mode: mode, flush: true);
      _lastWriteError = null;
    } catch (error) {
      // Diagnostics must never stop tracking, including in read-only folders.
      final description = error.toString();
      if (_lastWriteError != description) {
        _lastWriteError = description;
        try {
          stderr.writeln('Cannot write diagnostic file ${file.path}: $error');
        } catch (_) {
          // A Windows release build may have no console either.
        }
      }
    }
  }
}
