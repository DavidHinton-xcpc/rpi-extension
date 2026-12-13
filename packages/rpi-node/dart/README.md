# rpi-node mobile bindings

The rpi-node connection module generates isolated EasyTier configurations
and schedules bounded route attempts. It has no desktop plugin, UI, hardcoded
service addresses, login or persistent credential storage. The supervisor calls the Rust API.
The Dart companion package uses the same library built with the mobile feature.

An app supplies a DeviceBinding, passes its enabled endpoints to EasyTierLink,
and uses pinnedNodeClient with the link's routes. Close the HTTP client before
closing the link. The application validates enrollment, authenticates the node,
persists bindings and decides when a credential is no longer valid.

Only transport failures can advance the schedule. The same origin and TLS
fingerprint are required on every attempt. One selector serializes forwards per
client, retains the last successful endpoint by identity and discards a failed
instance before opening the next. HTTP requests are never replayed here.
Diagnostics describe the selected mode and position, not measured transit.

On Android bundle librpi_node.so and libeasytier_ffi.so for the same ABI.
Other hosts may initialize NodeNetwork with trusted dynamic library handles.
The SDK must be the sole owner of the EasyTier instance registry in its isolate.
The native v1 call is synchronous and retains no pointers. Never log its input
or output, which can include the device credential.

Build the existing node library with the mobile ABI from the extension workspace.

    cargo build --locked -p rpi-node --no-default-features --features mobile
    cargo test --locked -p rpi-node --no-default-features --features mobile

Run the loopback TLS tests with Dart and OpenSSL after building the mobile
library. Set `RPI_NODE_MOBILE_LIBRARY` to the absolute path of the library
for your host. For example, on Linux from the workspace root, run

    export RPI_NODE_MOBILE_LIBRARY="$PWD/target/debug/librpi_node.so"
    cd packages/rpi-node/dart
    dart pub get
    dart analyze
    dart test

The mobile source snapshot needs only rpi-node/src/connection, the Dart
bindings here and the remote module of rpi-node-discovery. No desktop
plugin or mDNS daemon is needed to resolve a bound directory.
