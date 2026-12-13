part of '../rpi_node.dart';

/// Android loads the packaged libraries by name. Other embedders can install
/// trusted process-local handles before creating their first connection.
final class NodeNetwork {
  NodeNetwork._(DynamicLibrary core, this._sdk) {
    _call = core
        .lookupFunction<
          Size Function(Pointer<Uint8>, Size, Pointer<Uint8>, Size),
          int Function(Pointer<Uint8>, int, Pointer<Uint8>, int)
        >('rpi_node_mobile_v1');
    final defaults = jsonDecode(_request({'op': 'defaults'}));
    directTimeout = Duration(milliseconds: defaults['directMs'] as int);
    roamTimeout = Duration(milliseconds: defaults['roamMs'] as int);
  }

  static NodeNetwork? _instance;

  static NodeNetwork initialize(DynamicLibrary core, {DynamicLibrary? sdk}) =>
      _instance ??= NodeNetwork._(core, sdk);

  static NodeNetwork? get current {
    if (_instance == null && Platform.isAndroid) {
      try {
        initialize(DynamicLibrary.open('librpi_node.so'));
      } on ArgumentError {
        // Local development builds without the optional runtime stay direct.
        return null;
      }
    }
    return _instance;
  }

  late final int Function(Pointer<Uint8>, int, Pointer<Uint8>, int) _call;
  final DynamicLibrary? _sdk;
  late final Duration directTimeout;
  late final Duration roamTimeout;

  // Both buffers are owned by Dart and released before returning. Never
  // include config, credential or peer details in exceptions.
  String _request(Map<String, Object?> message) {
    final bytes = utf8.encode(jsonEncode(message));
    const capacity = 16384;
    final input = malloc<Uint8>(bytes.length);
    final output = malloc<Uint8>(capacity);
    try {
      input.asTypedList(bytes.length).setAll(0, bytes);
      final length = _call(input, bytes.length, output, capacity);
      if (length <= 0 || length > capacity) {
        throw const SocketException('Invalid node network request.');
      }
      return utf8.decode(output.asTypedList(length));
    } finally {
      input.asTypedList(bytes.length).fillRange(0, bytes.length, 0);
      output.asTypedList(capacity).fillRange(0, capacity, 0);
      malloc.free(input);
      malloc.free(output);
    }
  }

  /// Credential-free policy for diagnostics and interoperability checks.
  String localForward(int localPort, int port) =>
      _request({'op': 'localForward', 'localPort': localPort, 'port': port});
}
