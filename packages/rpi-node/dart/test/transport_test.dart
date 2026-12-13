import 'dart:async';
import 'dart:convert';
import 'dart:ffi';
import 'dart:io';

import 'package:crypto/crypto.dart';
import 'package:rpi_node/rpi_node.dart';
import 'package:test/test.dart';

// Consume the ClientHello but never answer it. Closing the client must produce
// EOF here even though the TLS handshake has not completed.
Future<({Uri uri, Future<void> hello, Future<void> closed})> stalledPeer({
  bool hangUp = false,
}) async {
  final server = await ServerSocket.bind(InternetAddress.loopbackIPv4, 0);
  addTearDown(server.close);
  final hello = Completer<void>();
  final closed = Completer<void>();
  server.listen((socket) {
    addTearDown(socket.destroy);
    socket.listen((_) {
      if (!hello.isCompleted) hello.complete();
      if (hangUp) socket.destroy();
    }, onDone: () => closed.complete());
  });
  return (
    uri: Uri.parse('https://127.0.0.1:${server.port}'),
    hello: hello.future,
    closed: closed.future,
  );
}

void main() {
  late SecurityContext context;
  late String pin;
  late HttpServer server;
  late int opens;
  late int requests;
  late Completer<void> firstChunk;
  setUpAll(() async {
    NodeNetwork.initialize(
      DynamicLibrary.open(Platform.environment['RPI_NODE_MOBILE_LIBRARY']!),
    );
    final temp = await Directory.systemTemp.createTemp('node-tls-');
    addTearDown(() => temp.delete(recursive: true));
    final cert = '${temp.path}/cert.pem';
    final key = '${temp.path}/key.pem';
    final result = await Process.run('openssl', [
      'req',
      '-x509',
      '-newkey',
      'rsa:2048',
      '-nodes',
      '-days',
      '1',
      '-subj',
      '/CN=localhost',
      '-keyout',
      key,
      '-out',
      cert,
    ]);
    expect(result.exitCode, 0, reason: result.stderr.toString());
    context = SecurityContext()
      ..useCertificateChain(cert)
      ..usePrivateKey(key);
    final pem = await File(cert).readAsLines();
    pin = sha256
        .convert(
          base64Decode(pem.where((line) => !line.startsWith('---')).join()),
        )
        .toString();
  });
  setUp(() async {
    opens = requests = 0;
    firstChunk = Completer<void>();
    server = await HttpServer.bindSecure(
      InternetAddress.loopbackIPv4,
      0,
      context,
    );
    addTearDown(() => server.close(force: true));
    server.listen((req) async {
      requests++;
      if (req.uri.path == '/upload') {
        req.listen((_) => firstChunk.complete(), onError: (Object _) {});
        return;
      }
      if (WebSocketTransformer.isUpgradeRequest(req)) {
        final ws = await WebSocketTransformer.upgrade(req);
        ws.listen(ws.add, onDone: ws.close);
        return;
      }
      final size = await req.fold<int>(0, (n, part) => n + part.length);
      req.response.write('${req.headers.value(HttpHeaders.hostHeader)} $size');
      await req.response.close();
    });
  });

  HttpClient clientFor(
    Uri uri, {
    String? fingerprint,
    Duration? timeout,
    int? forwardPort,
  }) {
    final client = pinnedNodeClient(
      uri,
      fingerprint ?? pin,
      directTimeout: timeout,
      routes: () => [
        ForwardRoute('relay', () async {
          opens++;
          return forwardPort ?? server.port;
        }),
      ],
    )..findProxy = (_) => 'DIRECT';
    addTearDown(() => client.close(force: true));
    return client;
  }

  test(
    'direct EOF before a certificate tries the pinned forward exactly once',
    () async {
      final peer = await stalledPeer(hangUp: true);
      final client = clientFor(peer.uri);
      final req = await client.postUrl(peer.uri);
      req.add(List.filled(512 * 1024, 42));
      final response = await req.close();
      expect(
        await utf8.decoder.bind(response).join(),
        '${peer.uri.authority} 524288',
      );
      expect(opens, 1);
      expect(requests, 1);
    },
  );

  test(
    'direct timeout closes the stalled connection before retry completes',
    () async {
      final peer = await stalledPeer();
      final client = clientFor(
        peer.uri,
        timeout: const Duration(milliseconds: 400),
      );
      final response = await (await client.getUrl(peer.uri)).close();
      await response.drain<void>();
      await peer.closed.timeout(const Duration(seconds: 2));
      expect(opens, 1);
      expect(requests, 1);
    },
  );

  for (final forwarded in [false, true]) {
    test(
      'close cancels a stalled ${forwarded ? 'forward' : 'direct'} handshake',
      () async {
        final peer = await stalledPeer();
        final uri = forwarded
            ? (await stalledPeer(hangUp: true)).uri
            : peer.uri;
        final client = clientFor(
          uri,
          timeout: const Duration(seconds: 15),
          forwardPort: peer.uri.port,
        );
        final result = expectLater(
          client.getUrl(uri),
          throwsA(isA<SocketException>()),
        );
        await peer.hello.timeout(const Duration(seconds: 2));
        client.close(force: true);
        await result.timeout(const Duration(seconds: 2));
        await peer.closed.timeout(const Duration(seconds: 2));
        expect(opens, forwarded ? 1 : 0);
        expect(requests, 0);
      },
    );
  }

  test('directTimeout applies even without a route provider', () async {
    final peer = await stalledPeer();
    final client = pinnedNodeClient(
      peer.uri,
      pin,
      directTimeout: const Duration(milliseconds: 300),
    )..findProxy = (_) => 'DIRECT';
    addTearDown(() => client.close(force: true));
    final request = client.getUrl(peer.uri).timeout(const Duration(seconds: 2));
    await expectLater(request, throwsA(isA<SocketException>()));
    await peer.closed.timeout(const Duration(seconds: 2));
    expect(opens, 0);
  });

  test(
    'force close cancels an opening forward and its queued waiter',
    () async {
      final direct = await ServerSocket.bind(InternetAddress.loopbackIPv4, 0);
      addTearDown(direct.close);
      final uri = Uri.parse('https://127.0.0.1:${direct.port}');
      final secondDial = Completer<void>();
      var attempts = 0;
      direct.listen((socket) {
        socket.listen((_) {
          socket.destroy();
          if (++attempts == 2) secondDial.complete();
        });
      });
      final opening = Completer<void>();
      final port = Completer<int?>();
      var discarded = 0;
      final client = pinnedNodeClient(
        uri,
        pin,
        routes: () => [
          ForwardRoute('relay', () {
            opens++;
            opening.complete();
            return port.future;
          }, discard: () => discarded++),
        ],
      )..findProxy = (_) => 'DIRECT';
      addTearDown(() {
        client.close(force: true);
        if (!port.isCompleted) port.complete(null);
      });
      Future<void> start() =>
          expectLater(client.getUrl(uri), throwsA(isA<SocketException>()));
      final owner = start();
      await opening.future.timeout(const Duration(seconds: 2));
      final waiter = start();
      await secondDial.future.timeout(const Duration(seconds: 2));
      client.close(force: true);
      await Future.wait([owner, waiter]).timeout(const Duration(seconds: 2));
      expect(opens, 1);
      expect(discarded, 1);
      port.complete(server.port);
      await Future<void>.delayed(Duration.zero);
      expect(requests, 0);
      expect(discarded, 1);
    },
  );

  test('a cancelled waiter cannot release the active forward', () async {
    final direct = await ServerSocket.bind(InternetAddress.loopbackIPv4, 0);
    final uri = Uri.parse('https://127.0.0.1:${direct.port}');
    await direct.close();
    final opening = Completer<void>();
    final port = Completer<int?>();
    var discarded = 0;
    final client = pinnedNodeClient(
      uri,
      pin,
      routes: () => [
        ForwardRoute('relay', () {
          if (++opens == 1) opening.complete();
          return port.future;
        }, discard: () => discarded++),
      ],
    )..findProxy = (_) => 'DIRECT';
    addTearDown(() {
      client.close(force: true);
      if (!port.isCompleted) port.complete(null);
    });
    Future<void> read() async {
      final request = await client.getUrl(uri);
      await (await request.close()).drain<void>();
    }

    final owner = read();
    await opening.future.timeout(const Duration(seconds: 2));
    // Only the second dial has a short HTTP deadline.
    client.connectionTimeout = const Duration(milliseconds: 250);
    await expectLater(read(), throwsA(isA<SocketException>()));
    client.connectionTimeout = null;
    final last = read();
    await Future<void>.delayed(const Duration(milliseconds: 100));
    expect(opens, 1);
    expect(discarded, 0);
    port.complete(server.port);
    await Future.wait([owner, last]).timeout(const Duration(seconds: 3));
    expect(opens, 2);
    expect(discarded, 0);
    expect(requests, 2);
  });

  test('force close cancels an upload waiting for its next chunk', () async {
    final uri = Uri.parse('https://127.0.0.1:${server.port}/upload');
    final client = clientFor(uri);
    final request = await client.postUrl(uri);
    request.bufferOutput = false;
    final cancelled = Completer<void>();
    final source = StreamController<List<int>>(onCancel: cancelled.complete);
    addTearDown(source.close);
    final sending = request.addStream(source.stream);
    source.add([42]);
    await firstChunk.future.timeout(const Duration(seconds: 2));
    client.close(force: true);
    await cancelled.future.timeout(const Duration(seconds: 2));
    await sending.timeout(const Duration(seconds: 2));
  });

  test('a direct pin mismatch never opens a forward', () async {
    final uri = Uri.parse('https://127.0.0.1:${server.port}');
    final client = clientFor(uri, fingerprint: '0' * 64);
    await expectLater(client.getUrl(uri), throwsA(isA<HandshakeException>()));
    expect(opens, 0);
    expect(requests, 0);
  });

  test('a forwarded pin mismatch stops before the next route', () async {
    final peer = await stalledPeer(hangUp: true);
    final client = pinnedNodeClient(
      peer.uri,
      '0' * 64,
      routes: () => [
        for (final label in ['first', 'second'])
          ForwardRoute(label, () async {
            opens++;
            return server.port;
          }),
      ],
    )..findProxy = (_) => 'DIRECT';
    addTearDown(() => client.close(force: true));
    await expectLater(
      client.getUrl(peer.uri),
      throwsA(isA<HandshakeException>()),
    );
    expect(opens, 1);
    expect(requests, 0);
  });

  test('WebSocket upgrades still work over the pinned connection', () async {
    final uri = Uri.parse('https://127.0.0.1:${server.port}');
    final ws = await WebSocket.connect(
      uri.replace(scheme: 'wss').toString(),
      customClient: clientFor(uri),
    );
    addTearDown(ws.close);
    ws.add('ping');
    expect(await ws.first, 'ping');
    expect(requests, 1);
  });
}
