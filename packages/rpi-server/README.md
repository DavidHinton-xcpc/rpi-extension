# rpi-server

[简体中文](README.zh-CN.md)

Run native rpi RPC sessions through a JSON-RPC 2.0 listener. The same methods run over TCP with newline-delimited JSON, WebSocket with one JSON message per text frame, or WebSocket over TLS. Start listeners with `--server`. The extension registers no model tools.

## Installation

```sh
rpi install rpi-server --github pi-rust/rpi-extension
```

## Start a listener

```sh
rpi --server
rpi --server --server-ws --port 9800
```

The default TCP address is `127.0.0.1:9800`. For WSS, add `--server-tls-cert` and `--server-tls-key` to the WebSocket invocation. Use `--server-tls-client-ca` to require a client certificate at every handshake. Configure your client to verify the server certificate. The WSS listener can reload replaced certificates for new connections while retaining the last valid configuration on reload failure.

Connect with a JSON-RPC client and send `authenticate` with the listener token before issuing other commands. Listener tokens grant session control. Keep tokens and status output private. TCP and plain WebSocket carry traffic without TLS.

## Start and control a child session

| JSON-RPC method | Behavior |
| --- | --- |
| `start_session` | Starts the current executable with `--mode rpc` and returns a live `sessionId`. |
| `send` | Uses `sessionId` and `command` to write one native RPC command to that child. |
| `subscribe` | Uses `sessionId` to receive future events. |
| `unsubscribe` | Releases the subscription identified by `subscriptionId`. |
| `list_sessions` | Returns the listener's current child handles. |
| `stop_session` | Stops and reaps the selected child. |
| `server_status` | Returns listener state, including its token. |
| `ping` | Checks the connection's JSON-RPC handler. |

Check each JSON-RPC response for errors. A `send` acknowledgement confirms forwarding, while native events describe command progress and settlement. Subscription delivers future events, so subscribe before issuing a command when the live stream is needed. Stop owned sessions and the listener when finished. See the full reference for compact native deltas, reconnect behavior, and TLS configuration.

```sh
cargo test --locked -p rpi-server
```

[Methods in Chinese](README.zh-CN.md#可用方法)
