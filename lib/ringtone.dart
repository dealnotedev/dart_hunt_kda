import 'dart:io';

import 'package:ffi/ffi.dart';
import 'package:hunt_stats/app_logger.dart';
import 'package:win32/win32.dart';

class RingtonePlayer {
  void playAudio() {}

  static Future<void> play(String asset) async {
    final log = AppLogger.instance;
    final directory = File(Platform.resolvedExecutable).parent.path;
    final file = File('$directory\\data\\flutter_assets\\$asset');

    try {
      if (await file.exists()) {
        final result = using((arena) {
          return PlaySound(
            PCWSTR(file.path.toNativeUtf16(allocator: arena)),
            null,
            SND_FILENAME | SND_ASYNC,
          );
        });
        log.info('Audio', 'PlaySound: ${file.path}; result=$result');
      } else {
        log.warning('Audio', 'Sound file missing: ${file.path}');
      }
    } catch (error, stackTrace) {
      log.error('Audio', 'Cannot play ${file.path}', error, stackTrace);
    }
  }

  static Future<bool> isAssetExists(String asset) async {
    final directory = File(Platform.resolvedExecutable).parent.path;
    final file = File('$directory\\data\\flutter_assets\\$asset');

    return file.exists();
  }
}
