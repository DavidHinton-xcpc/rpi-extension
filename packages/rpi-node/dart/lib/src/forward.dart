part of '../rpi_node.dart';

final class EasyTierLink<T extends DeviceBinding> {
  EasyTierLink(this.profile);
  final T profile;
  _Forward? _active;
  bool _closed = false;

  ForwardRoute _route(int index, PeerRoute route) {
    return ForwardRoute(
      '${route.mode}-${index + 1}',
      () async {
        if (_closed || !profile.routes.contains(route)) {
          return null;
        }
        if (_active?.route != route) {
          _active?.close();
          _active = _Forward(profile, route);
        }
        return _active!.localPort();
      },
      identity: route,
      discard: () {
        if (_active?.route == route) {
          _active?.close();
          _active = null;
        }
      },
    );
  }

  List<ForwardRoute> routes() {
    if (_closed) return const [];
    return [
      for (final (index, route) in profile.discover().indexed)
        _route(index, route),
    ];
  }

  void close() {
    _closed = true;
    _active?.close();
  }
}

/// Owns one userspace EasyTier forward. Only the App's loopback port is bound.
final class _Forward {
  _Forward(this.profile, this.route);
  final DeviceBinding profile;
  final PeerRoute route;
  Future<int>? _starting;
  String? _instance;
  bool _closed = false;

  static final _instances = <String>{};
  static _EasyTierLibrary? _library;

  Future<int?> localPort() async {
    if (_closed || NodeNetwork.current == null) return null;
    final starting = _starting ??= _start();
    try {
      return await starting;
    } on Exception {
      if (identical(_starting, starting)) _starting = null;
      rethrow;
    }
  }

  Future<int> _start() async {
    final _EasyTierLibrary library;
    try {
      library = _library ??= _EasyTierLibrary();
    } on ArgumentError {
      throw const SocketException('EasyTier is unavailable in this build.');
    }
    final reservation = await ServerSocket.bind(
      InternetAddress.loopbackIPv4,
      0,
    );
    final local = reservation.port;
    await reservation.close();
    if (_closed || !profile.routes.contains(route)) {
      throw const SocketException('EasyTier connection closed.');
    }
    final random = Random.secure();
    final name = 'rpi-client-${random.nextInt(1 << 32).toRadixString(16)}';
    final config = NodeNetwork.current!._request({
      'op': 'forward',
      'profile': {
        'instance': name,
        'network': profile.network,
        'credential': profile.credential,
        'mode': route.mode,
        'url': route.url.toString(),
        'localPort': local,
        'port': profile.port,
      },
    });
    final encoded = config.toNativeUtf8();
    try {
      if (library.run(encoded) != 0) {
        throw const SocketException('Could not start the EasyTier connection.');
      }
    } finally {
      malloc.free(encoded);
    }
    _instances.add(name);
    _instance = name;
    return local;
  }

  void close() {
    _closed = true;
    final name = _instance;
    if (name == null || !_instances.contains(name)) return;
    final remaining = _instances.where((instance) => instance != name).toList();
    final names = remaining.isEmpty
        ? nullptr.cast<Pointer<Utf8>>()
        : calloc<Pointer<Utf8>>(remaining.length);
    try {
      for (var index = 0; index < remaining.length; index++) {
        names[index] = remaining[index].toNativeUtf8();
      }
      if (_library!.retain(names, remaining.length) == 0) {
        _instances.remove(name);
        _instance = null;
      }
    } finally {
      for (var index = 0; index < remaining.length; index++) {
        malloc.free(names[index]);
      }
      if (remaining.isNotEmpty) calloc.free(names);
    }
  }
}

final class _EasyTierLibrary {
  _EasyTierLibrary() {
    final library =
        NodeNetwork.current!._sdk ?? DynamicLibrary.open('libeasytier_ffi.so');
    run = library
        .lookupFunction<
          Int32 Function(Pointer<Utf8>),
          int Function(Pointer<Utf8>)
        >('run_network_instance');
    retain = library
        .lookupFunction<
          Int32 Function(Pointer<Pointer<Utf8>>, Size),
          int Function(Pointer<Pointer<Utf8>>, int)
        >('retain_network_instance');
  }

  late final int Function(Pointer<Utf8>) run;
  late final int Function(Pointer<Pointer<Utf8>>, int) retain;
}
