import 'dart:convert';
import 'dart:io';

import 'package:path/path.dart' as path;
import 'package:win32/win32.dart' show WindowsException;
import 'package:win32_registry/win32_registry.dart';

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
    info('Application', 'OS: ${_osDescription()}; Dart: ${Platform.version}');
  }

  static String _osDescription() {
    if (!Platform.isWindows) return Platform.operatingSystemVersion;

    try {
      final key = LOCAL_MACHINE.open(
        r'SOFTWARE\Microsoft\Windows NT\CurrentVersion',
      );
      try {
        final build = int.tryParse(key.getString('CurrentBuildNumber') ?? '');
        if (build == null) return 'Windows';

        // Windows 11 clients can retain the Windows 10 ProductName.
        final isWindows11 =
            key.getString('InstallationType') == 'Client' && build >= 22000;
        final productName =
            key.getString('ProductName') ??
            (isWindows11 ? 'Windows 11' : 'Windows');
        final name = isWindows11
            ? productName.replaceFirst(RegExp(r'^Windows 10\b'), 'Windows 11')
            : productName;
        final release = key.getString('DisplayVersion');
        final revision = key.getInt('UBR');
        final fullBuild = revision == null ? '$build' : '$build.$revision';
        return [
          name,
          if (release != null && release.isNotEmpty) release,
          '(Build $fullBuild)',
        ].join(' ');
      } finally {
        key.close();
      }
    } on WindowsException {
      return 'Windows';
    }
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
