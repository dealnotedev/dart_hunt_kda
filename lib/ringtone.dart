import 'dart:io';

import 'package:ffi/ffi.dart';
import 'package:hunt_stats/app_logger.dart';
import 'package:win32/win32.dart';

class RingtonePlayer {
  static Future<void> play(String asset, {String? fallback}) async {
    final log = AppLogger.instance;
    final directory = File(Platform.resolvedExecutable).parent.path;
    final root = '$directory\\data\\flutter_assets';
    var file = File('$root\\$asset');

    try {
      if (fallback != null && !await file.exists()) {
        file = File('$root\\$fallback');
      }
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
}
