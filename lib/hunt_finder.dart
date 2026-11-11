import 'dart:convert';
import 'dart:io';

import 'package:hunt_stats/app_logger.dart';
import 'package:hunt_stats/vdf.dart';
import 'package:path/path.dart' as path;
import 'package:win32_registry/win32_registry.dart';

class HuntFinder {
  static const _vdfCodec = VdfCodec();
  final _log = AppLogger.instance;

  Future<File> findHuntGameLogFile() async {
    _log.info('Discovery', 'Starting Game.log search');
    final found = <File>[];

    try {
      final steamDirectory = await _findSteamPath();
      if (steamDirectory != null) {
        final libraryFoldersFile = File(
          path.join(steamDirectory.path, 'config', 'libraryfolders.vdf'),
        );
        _log.info(
          'Discovery',
          'Steam libraries file: ${libraryFoldersFile.path}',
        );

        if (await libraryFoldersFile.exists()) {
          final vdf = await libraryFoldersFile.readAsString();
          final json = _vdfCodec.decode(vdf);

          for (int i = 0; ; i++) {
            final lib = json['libraryfolders'][i.toString()];
            if (lib == null) {
              break;
            }
            final libPath = lib['path'] as String;
            _log.info('Discovery', 'Steam library $i: $libPath');
            for (final game in ['Hunt Showdown', 'Hunt Showdown 1896']) {
              final file = File(
                path.join(
                  libPath,
                  'steamapps',
                  'common',
                  game,
                  'user',
                  'Game.log',
                ),
              );
              if (await file.exists()) {
                final stat = await file.stat();
                _log.info(
                  'Discovery',
                  'Candidate: ${file.path}; bytes=${stat.size}; modified=${stat.modified.toUtc().toIso8601String()}',
                );
                found.add(file);
              } else {
                _log.info('Discovery', 'Candidate missing: ${file.path}');
              }
            }
          }
        } else {
          _log.warning('Discovery', 'Steam libraries file does not exist');
        }
      }

      final newest = _getNewest(found);
      if (newest != null) {
        _log.info(
          'Discovery',
          'Selected Game.log: ${newest.absolute.path}; source=Steam; newest of ${found.length} candidates',
        );
        return newest;
      }
    } catch (error, stackTrace) {
      _log.error(
        'Discovery',
        'Automatic Steam search failed',
        error,
        stackTrace,
      );
    }

    _log.warning(
      'Discovery',
      'Game.log was not selected automatically; checking settings.json every 5 seconds',
    );
    return _awaitManualHuntDirectory();
  }

  static File? _getNewest(Iterable<File> files) {
    final sorted = List<File>.from(files)
      ..sort((l, r) => r.statSync().modified.compareTo(l.statSync().modified));
    return sorted.isEmpty ? null : sorted.first;
  }

  Future<File> _awaitManualHuntDirectory() async {
    final settingsPaths = {
      path.join(File(Platform.resolvedExecutable).parent.path, 'settings.json'),
      path.absolute('settings.json'),
    };
    _log.info('Settings', 'Settings search paths: ${settingsPaths.join('; ')}');

    while (true) {
      for (final settingsPath in settingsPaths) {
        try {
          final settings = File(settingsPath);
          if (!await settings.exists()) {
            _log.warning('Settings', 'Settings file missing: $settingsPath');
            continue;
          }
          final data = json.decode(await settings.readAsString());
          final huntPath = data['hunt_path'] as String;
          if (huntPath.trim().isEmpty) {
            throw const FormatException('hunt_path is empty');
          }
          final file = File(path.join(huntPath, 'user', 'Game.log'));
          _log.info(
            'Settings',
            'Settings: $settingsPath; hunt_path=$huntPath; Game.log=${file.absolute.path}',
          );

          if (await file.exists()) {
            final stat = await file.stat();
            _log.info(
              'Discovery',
              'Selected Game.log: ${file.absolute.path}; source=$settingsPath; bytes=${stat.size}; modified=${stat.modified.toUtc().toIso8601String()}',
            );
            return file;
          }
          _log.warning(
            'Settings',
            'Game.log does not exist: ${file.absolute.path}',
          );
        } catch (error, stackTrace) {
          _log.error('Settings', 'Cannot use $settingsPath', error, stackTrace);
        }
      }
      await Future.delayed(const Duration(seconds: 5));
    }
  }

  Future<Directory?> _findSteamPath() async {
    const registryPath = r'SOFTWARE\Wow6432Node\Valve\Steam';
    _log.info('Discovery', 'Reading HKLM\\$registryPath\\InstallPath');
    final key = LOCAL_MACHINE.open(registryPath);
    final String? registryInstallPath;
    try {
      registryInstallPath = key.getString('InstallPath');
    } finally {
      key.close();
    }
    _log.info('Discovery', 'Steam InstallPath: $registryInstallPath');
    if (registryInstallPath != null && registryInstallPath.isNotEmpty) {
      final directory = Directory(registryInstallPath);
      if (await directory.exists()) return directory;
      _log.warning('Discovery', 'Steam directory missing: ${directory.path}');
    } else {
      _log.warning('Discovery', 'Steam InstallPath is empty');
    }
    return null;
  }
}
