# tcp

TCP addresses, streams and listeners as capability-checked values, plus a
pure byte-buffer model for read/write/read-exact semantics.

Status: **0.1.0**. Pure `.nv` with no dependencies beyond the language core
and this package's own internal modules.

**This runtime has no socket builtin.** `bind` and `connect` return
explicit capability errors, and no connection is ever pretended. The
package still delivers real, tested value types, address parsing and
validation, lifecycle transitions, and the buffer half of stream IO.

## Host capability

The builtin table of this runtime has no `tcp_*` entry. `socket_available()`
is `false`, `socket_status()` is `unavailable`, and
`missing_socket_builtins()` lists all ten required names (`tcp_bind`,
`tcp_accept`, `tcp_connect`, `tcp_read`, `tcp_write`, `tcp_read_exact`,
`tcp_set_timeout`, `tcp_local_addr`, `tcp_peer_addr`, `tcp_close`). This is
a compile-time fact of the runtime, not a probe.

Every operation that would need a socket returns a `TcpError` with stage
`capability`:

- `bind` / `bind_host`
- `connect` / `connect_host`
- `accept`
- `read` / `write` / `read_exact`
- `listener_local_addr` / `local_addr` / `peer_addr` simply return `None`

## Public API

Import the barrel (`lib/main.nv`). The namespaces `address`, `capability`,
`buffer`, `stream`, `listener`, `error` and `api` are re-exported too.

| Item | Signature | Meaning |
| --- | --- | --- |
| `TcpAddress` | `{ host: String, port: Int }` | A validated endpoint. |
| `new_address` | `(String, Int) -> Result<TcpAddress, TcpError>` | Validate host and port. |
| `parse_address` | `(String) -> Result<TcpAddress, TcpError>` | Parse `host:port` / `[ipv6]:port`. |
| `render_address` | `(TcpAddress) -> String` | Canonical spelling, IPv6 bracketed. |
| `validate_address` | `(TcpAddress) -> Result<TcpAddress, TcpError>` | Re-check a hand-built value. |
| `address_host` / `address_port` | accessors | Read the fields. |
| `address_is_ephemeral` | `(TcpAddress) -> Bool` | Port is 0 (bind only). |
| `address_is_connectable` | `(TcpAddress) -> Bool` | Port is non-zero. |
| `address_equals` | `(TcpAddress, TcpAddress) -> Bool` | Field equality. |
| `SocketCapability` | `{ available: Bool, required: [String], missing: [String] }` | Capability snapshot. |
| `socket_capability` | `() -> SocketCapability` | The snapshot. |
| `socket_available` / `socket_status` | `() -> Bool` / `() -> String` | `false` / `unavailable`. |
| `required_socket_builtins` / `available_socket_builtins` / `missing_socket_builtins` | `() -> [String]` | Exact names. |
| `capability_error` | `(String) -> TcpError` | Stage `capability`, names the operation. |
| `describe_capability` | `(SocketCapability) -> String` | One-line rendering. |
| `TcpStream` | `{ state: String, timeout_millis: Int }` | Stream value, no OS handle. |
| `connect` / `connect_host` | `(TcpAddress)` / `(String, Int)` | Validate, then capability error. |
| `read` / `write` / `read_exact` | `(TcpStream, Int)` / `(TcpStream, [Int])` / `(TcpStream, Int)` | Never return data here. |
| `set_timeout` | `(TcpStream, Int) -> Result<TcpStream, TcpError>` | Pure configuration. |
| `local_addr` / `peer_addr` | `(TcpStream) -> Option<TcpAddress>` | Always `None` here. |
| `close` | `(TcpStream) -> TcpStream` | Idempotent, becomes `closed`. |
| `unavailable_stream` / `stream_state` / `stream_is_connected` / `stream_is_closed` / `describe_stream` | lifecycle API | Inspect a value. |
| `TcpListener` | `{ state: String }` | Listener value. |
| `bind` / `bind_host` | `(TcpAddress)` / `(String, Int)` | Validate, then capability error. |
| `accept` | `(TcpListener) -> Result<TcpStream, TcpError>` | Never returns a stream here. |
| `listener_state` / `listener_is_bound` / `listener_local_addr` / `listener_close` / `describe_listener` | listener API | Inspect and close. |
| `ByteBuffer` | `{ bytes: [Int], position: Int }` | Pure byte-buffer model. |
| `BufferRead` | `{ chunk: [Int], rest: ByteBuffer }` | Read result and advanced buffer. |
| `buffer_new` / `buffer_empty` / `buffer_read` / `buffer_read_exact` / `buffer_write` | buffer API | Real read/write semantics without a peer. |
| `buffer_position` / `buffer_length` / `buffer_remaining` / `buffer_is_empty` / `buffer_bytes` / `buffer_describe` | buffer API | Inspect. |
| `TcpError` | `{ stage: String, message: String }` | Structured failure. |
| `tcp_error` / `error_stage` / `error_message` / `error_describe` / `error_is_capability` | error API | Build and read it. |
| `stage_address` / `stage_capability` / `stage_state` / `stage_timeout` / `stage_buffer` | `() -> String` | Stage names. |
| `package_name` / `package_priority` / `capabilities` / `capability_count` | metadata | The contract surface as data. |

## Address rules

- Host: non-empty, no control characters, no spaces. DNS names, IPv4
  literals and IPv6 literals are all accepted; IPv6 is rendered in
  brackets.
- Port: `0..=65535`. `0` is the ephemeral port a bind may request; it is
  not connectable.
- `parse_address("host:port")` splits on the last `:`, so
  `[::1]:443` works and an unbracketed IPv6 literal also parses.
- Out-of-range, non-decimal, empty, or whitespace-bearing parts are
  `address`-stage errors, never a silent default.

## Honesty rule

A `TcpStream` value exists, but it is only ever `unavailable` or `closed`
on this runtime: `connect` cannot produce a connected one. `read`,
`write` and `read_exact` never invent bytes, `local_addr`/`peer_addr`
never invent addresses, and a closed stream is a `state` error. `write`
also validates its byte values before reporting the capability.

The pure `buffer` module implements the local half - cursor, partial read,
exact read with a short-read error, append - so that semantics is tested
independently of any socket.

## Usage

```noctivue
import tcp

fn main():
    match tcp::parse_address("example.com:80"):
        Ok(address):
            let shown = tcp::render_address(address)
            println("target {shown}")
            match tcp::connect(address):
                Ok(_): println("connected")
                Err(e): println("connect unavailable: {e.message}")
        Err(e):
            println("bad address: {e.message}")
```

See `examples/minimal.nv`:

    noct run examples/minimal.nv

## Tests

    noct test

Seven suites cover addresses, the capability report, the byte buffer,
stream behavior, listener behavior, and the barrel surface.

## Limitations

- No socket builtin exists in this runtime, so no real TCP IO is possible;
  the API is shaped and tested so a backend can be added without changing
  the value types.
- `TcpStream`/`TcpListener` carry no OS handle or address on this runtime.
- `ByteBuffer` carries a list and is therefore move-only: each operation
  consumes its input and returns the advanced buffer.
- `String.length` counts UTF-8 bytes while indexing counts characters;
  the walks in this package account for multi-byte text.
