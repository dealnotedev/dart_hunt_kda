import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:hunt_stats/app_logger.dart';

/// A single loopback publisher for any number of OBS source clients.
class HuntEventsServer {
  final int requestedPort;
  final _clients = <WebSocket>{};
  HttpServer? _server;
  Future<void>? _starting;
  Future<void>? _closing;
  bool _closed = false;
  final AppLogger _log;

  HuntEventsServer({this.requestedPort = 4080, AppLogger? logger})
    : _log = logger ?? AppLogger.instance;

  int? get port => _server?.port;

  Future<void> start() => _starting ??= _start();

  Future<void> _start() async {
    _log.info(
      'WebSocket',
      'Starting event listener on 127.0.0.1:$requestedPort',
    );
    final server = await HttpServer.bind(
      InternetAddress.loopbackIPv4,
      requestedPort,
    );
    if (_closed) {
      await server.close(force: true);
      return;
    }
    _server = server;
    _log.info(
      'WebSocket',
      'Event listener ready: ws://127.0.0.1:${server.port}/v1/events',
    );
    server.listen((request) => unawaited(_handle(request)));
  }

  Future<void> _handle(HttpRequest request) async {
    if (request.uri.path != '/v1/events' ||
        !WebSocketTransformer.isUpgradeRequest(request)) {
      request.response.statusCode = HttpStatus.notFound;
      await request.response.close();
      return;
    }
    try {
      final socket = await WebSocketTransformer.upgrade(request);
      if (_closed) {
        await socket.close(WebSocketStatus.goingAway);
        return;
      }
      _clients.add(socket);
      _log.info(
        'WebSocket',
        'OBS client connected; clients=${_clients.length}',
      );
      socket.listen(
        (_) {},
        onDone: () {
          _clients.remove(socket);
          _log.info(
            'WebSocket',
            'OBS client disconnected; clients=${_clients.length}',
          );
        },
        onError: (Object error, StackTrace stackTrace) {
          _clients.remove(socket);
          _log.error('WebSocket', 'OBS client stream error', error, stackTrace);
          unawaited(socket.close());
        },
        cancelOnError: true,
      );
      socket.add(jsonEncode({'version': 1, 'type': 'ready'}));
    } on WebSocketException catch (error, stackTrace) {
      _log.error(
        'WebSocket',
        'Client disconnected during upgrade',
        error,
        stackTrace,
      );
      // A client may disconnect during the upgrade.
    } on SocketException catch (error, stackTrace) {
      _log.error('WebSocket', 'Client connection failed', error, stackTrace);
      // Client lifetimes never interrupt game tracking.
    }
  }

  void publishKill({
    required String text,
    required int inMatch,
    required int inMatchStreak,
    required int totalStreak,
  }) {
    if (_closed || _clients.isEmpty) {
      _log.info(
        'WebSocket',
        'Kill broadcast skipped; closed=$_closed; clients=${_clients.length}',
      );
      return;
    }
    final payload = jsonEncode({
      'version': 1,
      'type': 'kill',
      'text': text,
      'in_match': inMatch,
      'in_match_streak': inMatchStreak,
      'total_streak': totalStreak,
    });
    _log.info(
      'WebSocket',
      'Publishing kill; in_match=$inMatch; clients=${_clients.length}',
    );
    for (final socket in _clients.toList()) {
      try {
        socket.add(payload);
      } on StateError catch (error, stackTrace) {
        _log.error(
          'WebSocket',
          'Cannot publish kill to client',
          error,
          stackTrace,
        );
        _clients.remove(socket);
      } on WebSocketException catch (error, stackTrace) {
        _log.error(
          'WebSocket',
          'Cannot publish kill to client',
          error,
          stackTrace,
        );
        _clients.remove(socket);
      }
    }
  }

  Future<void> close() => _closing ??= () async {
    _log.info(
      'WebSocket',
      'Closing event listener; clients=${_clients.length}',
    );
    _closed = true;
    try {
      await _starting;
    } on SocketException {
      // No listener was created if the configured port was occupied.
    }
    await _server?.close(force: true);
    _server = null;
    await Future.wait([
      for (final socket in _clients.toList())
        socket.close(WebSocketStatus.goingAway),
    ]);
    _clients.clear();
    _log.info('WebSocket', 'Event listener closed');
  }();
}
