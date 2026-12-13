part of '../rpi_node.dart';

/// Includes a small allowance for aborting the final socket.
Duration? get pairedConnectionTimeout {
  final core = NodeNetwork.current;
  return core == null
      ? null
      : core.directTimeout + core.roamTimeout + const Duration(seconds: 1);
}

class ForwardRoute {
  const ForwardRoute(this.name, this.open, {this.discard, this.identity});
  final String name;
  // Never use a display label as the identity of a replaced endpoint.
  final Object? identity;
  Object get _key => identity ?? name;
  final Future<int?> Function() open;
  final void Function()? discard;
}

/// Dials a paired node over LAN or an optional local TCP forward. The HTTP
/// authority, TLS identity and cookie origin are the same on either route.
HttpClient pinnedNodeClient(
  Uri origin,
  String pin, {
  Future<int?> Function()? relayPort,
  List<ForwardRoute> Function()? routes,
  void Function(String route)? onConnected,
  Duration? directTimeout,
  Duration? relayTimeout,
}) {
  // Share route selection across concurrent HTTP and WebSocket handshakes.
  Future<void> selecting = Future.value();
  Object? lastSuccess;
  final context = SecurityContext(withTrustedRoots: false);
  bool matchesPin(X509Certificate certificate) =>
      sha256.convert(certificate.der).toString() == pin;

  return HttpClient(context: context)
    ..connectionFactory = (uri, proxyHost, proxyPort) async {
      if (uri.origin != origin.origin ||
          proxyHost != null ||
          proxyPort != null) {
        throw const HandshakeException('Unexpected pairing endpoint.');
      }

      var cancelled = false;
      void Function()? cancelAttempt;
      void checkCancelled() {
        if (cancelled) throw const SocketException('Connection cancelled.');
      }

      Future<SecureSocket> dial(
        Object host,
        int port,
        Duration? timeout,
        String route,
      ) async {
        checkCancelled();
        // Closing a raw socket can leave the TLS future pending. Also wake the
        // caller directly so cancellation never has to wait for the deadline.
        final aborted = Completer<Never>();
        void Function()? close;
        var sawCertificate = false;
        void abort() {
          if (aborted.isCompleted) return;
          aborted.completeError(const SocketException('Connection cancelled.'));
          close?.call();
        }

        Future<SecureSocket> handshake() async {
          final task = await RawSocket.startConnect(host, port);
          close = task.cancel;
          if (aborted.isCompleted) task.cancel();
          final raw = await task.socket;
          close = () => raw.close();
          if (aborted.isCompleted) {
            raw.close();
            throw const SocketException('Connection cancelled.');
          }
          final RawSecureSocket tls;
          try {
            tls = await RawSecureSocket.secure(
              raw,
              host: uri.host,
              context: context,
              onBadCertificate: (certificate) {
                sawCertificate = true;
                return matchesPin(certificate);
              },
            );
          } on HandshakeException {
            // A direct connection or a forward may close before presenting a
            // certificate. Identity failures always terminate selection.
            if (sawCertificate) rethrow;
            throw const SocketException('Connection lost before certificate.');
          }
          close = () => tls.close();
          if (aborted.isCompleted) {
            tls.close();
            throw const SocketException('Connection cancelled.');
          }
          final leaf = tls.peerCertificate;
          if (leaf == null || !matchesPin(leaf)) {
            throw const HandshakeException('Unexpected pairing certificate.');
          }
          return _TlsSocket(tls);
        }

        cancelAttempt = abort;
        try {
          final pending = Future.any<SecureSocket>([
            handshake(),
            aborted.future,
          ]);
          final tls = timeout == null
              ? await pending
              : await pending.timeout(
                  timeout,
                  onTimeout: () {
                    abort();
                    throw TimeoutException(
                      'Node connection timed out.',
                      timeout,
                    );
                  },
                );
          checkCancelled();
          onConnected?.call(route);
          cancelAttempt = tls.destroy;
          return tls;
        } on Object {
          if (!aborted.isCompleted) close?.call();
          cancelAttempt = null;
          rethrow;
        }
      }

      // Cancel the wait without changing the previous selector's ownership.
      // The selector's finally block discards its own forward exactly once.
      Future<T> waitForRoute<T>(Future<T> work, [Duration? timeout]) async {
        final stop = Completer<Never>();
        void cancel() {
          if (!stop.isCompleted) {
            stop.completeError(const SocketException('Connection cancelled.'));
          }
        }

        cancelAttempt = cancel;
        try {
          final pending = Future.any<T>([work, stop.future]);
          if (cancelled) cancel();
          return timeout == null
              ? await pending
              : await pending.timeout(timeout);
        } finally {
          cancelAttempt = null;
        }
      }

      Future<SecureSocket> connect() async {
        final getRelay = relayPort;
        final core = routes == null && getRelay == null
            ? null
            : NodeNetwork.current;
        if (core == null) {
          return dial(uri.host, uri.port, directTimeout, 'direct');
        }
        try {
          return await dial(
            uri.host,
            uri.port,
            directTimeout ?? core.directTimeout,
            'direct',
          );
        } on SocketException {
          checkCancelled();
        } on TimeoutException {
          checkCancelled();
        }
        final clock = Stopwatch()..start();
        final budget = relayTimeout ?? core.roamTimeout;
        final previous = selecting;
        final gate = Completer<void>();
        // A waiter timing out must not let its successor bypass the old owner.
        selecting = previous.then((_) => gate.future);
        ForwardRoute? active;
        void discard() {
          final old = active;
          active = null;
          if (old == null) return;
          if (old._key == lastSuccess) lastSuccess = null;
          old.discard?.call();
        }

        try {
          await waitForRoute(previous, budget);
          checkCancelled();
          final candidates =
              routes?.call() ?? [ForwardRoute('easytier', getRelay!)];
          final best = candidates.indexWhere(
            (route) => route._key == lastSuccess,
          );
          Map<String, dynamic> schedule = {
            'routes': candidates.length,
            'preferred': best < 0 ? null : best,
            'budgetMs': budget.inMilliseconds,
          };
          var event = 'begin';
          int? port;
          while (true) {
            checkCancelled();
            final now = clock.elapsedMilliseconds;
            final response = core._request({
              'op': 'next',
              'schedule': schedule,
              'elapsedMs': now,
              'event': event,
            });
            final step = jsonDecode(response) as Map<String, dynamic>;
            schedule = step['schedule'] as Map<String, dynamic>;
            final action = step['action'] as Map<String, dynamic>;
            if (action['kind'] == 'stop') break;
            final end =
                now +
                (action['timeoutMs'] as int) +
                (action['delayMs'] as int? ?? 0);
            Duration remaining() {
              final left = end - clock.elapsedMilliseconds;
              if (left <= 0) throw TimeoutException('Route deadline elapsed.');
              return Duration(milliseconds: left);
            }

            if (action['kind'] == 'open') {
              discard();
              active = candidates[action['index'] as int];
              try {
                final timeout = remaining();
                port = await waitForRoute(active!.open(), timeout);
                event = port != null && port > 0 && port <= 65535
                    ? 'opened'
                    : 'unavailable';
              } on TimeoutException {
                event = 'unavailable';
              } on SocketException {
                event = 'unavailable';
              }
              continue;
            }
            final delay = action['delayMs'] as int;
            if (delay > 0) {
              await waitForRoute(
                Future<void>.delayed(Duration(milliseconds: delay)),
              );
            }
            checkCancelled();
            try {
              final connected = await dial(
                InternetAddress.loopbackIPv4,
                port!,
                remaining(),
                active!.name,
              );
              lastSuccess = active!._key;
              // Keep the verified forward for HTTP and WebSocket.
              active = null;
              return connected;
            } on TimeoutException {
              event = 'timeout';
            } on SocketException {
              event = 'notReady';
            }
            // HandshakeException is terminal. No request has been sent yet.
          }
          throw const SocketException('All configured routes are unavailable.');
        } finally {
          try {
            discard();
          } finally {
            gate.complete();
          }
        }
      }

      // HttpClient reserves TimeoutException for its own connection timer.
      final socket = connect().onError<TimeoutException>((_, _) {
        throw const SocketException('Node connection timed out.');
      });
      return ConnectionTask.fromSocket(socket, () {
        cancelled = true;
        cancelAttempt?.call();
      });
    };
}
