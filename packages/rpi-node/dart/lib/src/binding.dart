part of '../rpi_node.dart';

typedef PeerRoute = ({Uri url, String mode});

/// One privately enrolled device. Callers own secure storage and must
/// authenticate the node before passing a directory update to this object.
class DeviceBinding {
  DeviceBinding({
    required this.id,
    required this.network,
    required this.credential,
    required this.port,
    required List<PeerRoute> routes,
    this.expiresAt,
    String? problem,
    this.routeLimit = 16,
  }) : _routes = List.unmodifiable(routes),
       _problem = problem {
    if (id.isEmpty ||
        id.length > 128 ||
        network.isEmpty ||
        network.length > 256 ||
        !RegExp(r'^[A-Za-z0-9+/]{43}=$').hasMatch(credential) ||
        port < 1 ||
        port > 65535 ||
        routeLimit < 1 ||
        routeLimit > 16 ||
        (problem != null && problem != 'revoked' && problem != 'expired')) {
      throw const FormatException('Invalid device binding.');
    }
    // Check typed callers too, including when the optional ABI is absent.
    parseRoutes(routeData, limit: routeLimit);
  }

  final String id;
  final String network;
  final String credential;
  final int port;
  final int? expiresAt;
  final int routeLimit;
  List<PeerRoute> _routes;
  List<PeerRoute> get storedRoutes => _routes;
  List<PeerRoute> get routes => bindingProblem == null ? _routes : const [];
  List<Map<String, String>> get routeData => [
    for (final r in _routes) {'url': r.url.toString(), 'mode': r.mode},
  ];

  String? _problem;
  String? get reportedProblem => _problem;
  String? get bindingProblem =>
      _problem ??
      (expiresAt != null &&
              DateTime.now().millisecondsSinceEpoch ~/ 1000 >= expiresAt!
          ? 'expired'
          : null);
  void report(Object? status) {
    if (status == 'expired' || status == 'revoked') _problem = status as String;
  }

  bool sameRoutes(DeviceBinding other) => _sameRoutes(other._routes);
  bool _sameRoutes(List<PeerRoute> next) =>
      next.length == _routes.length &&
      next.indexed.every((pair) => _routes[pair.$1] == pair.$2);

  // Do not put credential, network identity or login material in discovery.
  List<PeerRoute> _resolve(String directoryId, Object? entries) {
    if (bindingProblem != null || directoryId != id) return const [];
    final parsed = parseRoutes(entries, limit: routeLimit);
    final core = NodeNetwork.current;
    if (core == null) return parsed; // Offline metadata only.
    final data = core._request({
      'op': 'discover',
      'binding': {
        'id': id,
        'expiresAt': expiresAt,
        'revoked': _problem == 'revoked',
      },
      'directoryId': directoryId,
      'routes': entries,
    });
    return parseRoutes(jsonDecode(data), limit: routeLimit);
  }

  /// Discover on each new connection. Do not retry through an expired,
  /// revoked, malformed or substituted directory.
  List<PeerRoute> discover() {
    try {
      return _resolve(id, routeData);
    } on SocketException {
      return const [];
    } on FormatException {
      return const [];
    }
  }

  /// Only replace the contact list. The binding and service port stay fixed.
  bool refreshRoutes(Object? update, {bool migrate = false}) {
    if (update is! Map || update['id'] is! String) return false;
    try {
      final next = _resolve(update['id'] as String, update['routes']);
      if (next.isEmpty || (!migrate && _sameRoutes(next))) return false;
      _routes = List.unmodifiable(next);
      return true;
    } on FormatException {
      return false;
    } on SocketException {
      return false;
    }
  }

  static Uri? parseContact(Object? value) {
    if (value is! String || value.length > 512) return null;
    final scheme = value.split('://').first;
    if (!['tcp', 'udp', 'wss'].contains(scheme) ||
        !value.startsWith('$scheme://') ||
        value.contains(RegExp(r'[\s\\\x00-\x1f\x7f]'))) {
      return null;
    }
    final authority = value.substring(scheme.length + 3).split('/').first;
    final relay = Uri.tryParse(value);
    if (relay == null ||
        relay.host.isEmpty ||
        value.contains('@') ||
        value.contains('"') ||
        authority.isEmpty ||
        relay.hasQuery ||
        relay.hasFragment ||
        (scheme != 'wss' && relay.path.isNotEmpty)) {
      return null;
    }
    // Dart treats WSS port 0 as its default. Parse the same authority as HTTPS
    // to distinguish an explicit zero from the implicit port 443.
    final port = scheme == 'wss'
        ? Uri.tryParse('https://$authority')?.port
        : relay.port;
    return port != null && port > 0 && port <= 65535 ? relay : null;
  }

  static List<PeerRoute> parseRoutes(Object? value, {int limit = 16}) {
    if (value is! List || value.isEmpty || value.length > limit) {
      throw const FormatException('Invalid EasyTier routes.');
    }
    final seen = <Uri>{};
    return value
        .map((entry) {
          if (entry is! Map || entry.length != 2) {
            throw const FormatException('Invalid EasyTier route.');
          }
          final url = parseContact(entry['url']);
          final mode = entry['mode'];
          if (url == null ||
              !seen.add(url) ||
              mode is! String ||
              !const {'auto', 'p2p', 'relay'}.contains(mode)) {
            throw const FormatException('Invalid EasyTier endpoint or mode.');
          }
          return (url: url, mode: mode);
        })
        .toList(growable: false);
  }
}
