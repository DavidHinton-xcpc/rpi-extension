part of '../rpi_node.dart';

/// Adapt a completed RawSecureSocket handshake to HttpClient's Socket API.
/// SecureSocket.secure detaches the TCP socket before it returns a TLS handle,
/// leaving no way to close the connection during a stalled handshake.
final class _TlsSocket extends Stream<Uint8List> implements SecureSocket {
  _TlsSocket(this._tls) : _writer = _TlsWriter(_tls) {
    _tls.readEventsEnabled = false;
    _tls.writeEventsEnabled = false;
    _input.onListen = () => _tls.readEventsEnabled = true;
    _input.onPause = () => _tls.readEventsEnabled = false;
    _input.onResume = () => _tls.readEventsEnabled = true;
    _input.onCancel = () {
      if (!_input.isClosed) _tls.shutdown(SocketDirection.receive);
    };
    _tls.listen(
      (event) {
        if (event == RawSocketEvent.write) {
          _writer.resume();
        } else if (event == RawSocketEvent.read && !_input.isClosed) {
          final data = _tls.read();
          if (data != null) _input.add(data);
        } else if (event == RawSocketEvent.readClosed) {
          _input.close();
        }
      },
      onError: (Object error, StackTrace trace) {
        if (!_input.isClosed) _input.addError(error, trace);
        destroy();
      },
      onDone: destroy,
    );
  }

  final RawSecureSocket _tls;
  final _input = StreamController<Uint8List>();
  final _TlsWriter _writer;
  late final _sink = IOSink(_writer);

  @override
  StreamSubscription<Uint8List> listen(
    void Function(Uint8List)? onData, {
    Function? onError,
    void Function()? onDone,
    bool? cancelOnError,
  }) => _input.stream.listen(
    onData,
    onError: onError,
    onDone: onDone,
    cancelOnError: cancelOnError,
  );

  @override
  void destroy() {
    if (_writer.destroyed) return;
    _writer.stop();
    _input.close();
    _tls.close();
  }

  @override
  X509Certificate? get peerCertificate => _tls.peerCertificate;
  @override
  String? get selectedProtocol => _tls.selectedProtocol;
  @override
  void renegotiate({
    bool useSessionCache = true,
    bool requestClientCertificate = false,
    bool requireClientCertificate = false,
  }) {}
  @override
  InternetAddress get address => _tls.address;
  @override
  InternetAddress get remoteAddress => _tls.remoteAddress;
  @override
  int get port => _tls.port;
  @override
  int get remotePort => _tls.remotePort;
  @override
  bool setOption(SocketOption option, bool enabled) =>
      _tls.setOption(option, enabled);
  @override
  Uint8List getRawOption(RawSocketOption option) => _tls.getRawOption(option);
  @override
  void setRawOption(RawSocketOption option) => _tls.setRawOption(option);
  @override
  Encoding get encoding => _sink.encoding;
  @override
  set encoding(Encoding value) => _sink.encoding = value;
  @override
  void write(Object? value) => _sink.write(value);
  @override
  void writeAll(Iterable objects, [String separator = '']) =>
      _sink.writeAll(objects, separator);
  @override
  void writeCharCode(int charCode) => _sink.writeCharCode(charCode);
  @override
  void writeln([Object? value = '']) => _sink.writeln(value);
  @override
  void add(List<int> data) => _sink.add(data);
  @override
  void addError(Object error, [StackTrace? stackTrace]) =>
      throw UnsupportedError('Cannot send errors on sockets');
  @override
  Future addStream(Stream<List<int>> stream) => _sink.addStream(stream);
  @override
  Future flush() => _sink.flush();
  @override
  Future close() => _sink.close();
  @override
  Future get done => _sink.done;
}

/// Raw TLS writes may accept only a prefix. Pause the source until the next
/// writable event and finish that chunk before accepting more data.
final class _TlsWriter implements StreamConsumer<List<int>> {
  _TlsWriter(this._tls);
  final RawSecureSocket _tls;
  Completer<void>? _writable;
  StreamIterator<List<int>>? _source;
  Future<void>? _cancelling;
  bool destroyed = false;

  void stop() {
    destroyed = true;
    // moveNext may be waiting for an upload that never produces another
    // chunk. Cancel it as well as waking a partially written chunk.
    _cancelling = _source?.cancel();
    resume();
  }

  void resume() {
    _writable?.complete();
    _writable = null;
  }

  @override
  Future<void> addStream(Stream<List<int>> stream) async {
    if (destroyed) {
      await stream.listen(null).cancel();
      return;
    }
    final source = _source = StreamIterator(stream);
    try {
      while (await source.moveNext()) {
        if (destroyed) return;
        final bytes = source.current;
        var offset = 0;
        while (offset < bytes.length) {
          if (destroyed) throw const SocketException('TLS socket closed.');
          offset += _tls.write(bytes, offset);
          if (offset < bytes.length) {
            final ready = _writable = Completer<void>();
            _tls.writeEventsEnabled = true;
            await ready.future;
          }
        }
      }
    } finally {
      _source = null;
      await (_cancelling ?? source.cancel());
    }
  }

  @override
  Future<void> close() async {
    if (!destroyed) _tls.shutdown(SocketDirection.send);
  }
}
