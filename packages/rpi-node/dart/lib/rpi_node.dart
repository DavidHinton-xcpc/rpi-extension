/// The embedding app supplies endpoints, verified binding material and TLS pin.
/// This package owns transport scheduling, SDK lifecycle and socket cleanup.
library;

import 'dart:async';
import 'dart:convert';
import 'dart:ffi';
import 'dart:io';
import 'dart:math';
import 'dart:typed_data';

import 'package:crypto/crypto.dart';
import 'package:ffi/ffi.dart';

part 'src/native.dart';
part 'src/binding.dart';
part 'src/forward.dart';
part 'src/tls_socket.dart';
part 'src/transport.dart';
