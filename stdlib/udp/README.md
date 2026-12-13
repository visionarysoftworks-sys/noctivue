# udp

UDP addresses and sockets as capability-checked values.

Status: **0.1.0**. Pure `.nv` with no dependencies beyond the language core
and this package's own internal modules.

**This runtime has no socket builtin.** `bind` returns an explicit
capability error, and `send_to` / `recv_from` never pretend a datagram
moved. Address parsing, validation, lifecycle transitions and timeout
configuration are real and tested.

## Host capability

The builtin table of this runtime has no `udp_*` entry. `socket_available()`
is `false`, `socket_status()` is `unavailable`, and
`missing_socket_builtins()` lists all six required names (`udp_bind`,
`udp_send_to`, `udp_recv_from`, `udp_set_timeout`, `udp_local_addr`,
`udp_close`). This is a compile-time fact of the runtime, not a probe.

`bind` / `bind_host` return a `UdpError` with stage `capability`;
`send_to` and `recv_from` do the same after validating their inputs; and
`local_addr` simply returns `None`.

## Public API

Import the barrel (`lib/main.nv`). The namespaces `address`, `capability`,
`socket`, `error` and `api` are re-exported too.

| Item | Signature | Meaning |
| --- | --- | --- |
| `UdpAddress` | `{ host: String, port: Int }` | A validated endpoint. |
| `new_address` | `(String, Int) -> Result<UdpAddress, UdpError>` | Validate host and port. |
| `parse_address` | `(String) -> Result<UdpAddress, UdpError>` | Parse `host:port` / `[ipv6]:port`. |
| `render_address` | `(UdpAddress) -> String` | Canonical spelling, IPv6 bracketed. |
| `validate_address` | `(UdpAddress) -> Result<UdpAddress, UdpError>` | Re-check a hand-built value. |
| `address_host` / `address_port` | accessors | Read the fields. |
| `address_is_ephemeral` | `(UdpAddress) -> Bool` | Port is 0 (bind only). |
| `address_is_sendable` | `(UdpAddress) -> Bool` | Port is non-zero. |
| `address_equals` | `(UdpAddress, UdpAddress) -> Bool` | Field equality. |
| `SocketCapability` | `{ available: Bool, required: [String], missing: [String] }` | Capability snapshot. |
| `socket_capability` | `() -> SocketCapability` | The snapshot. |
| `socket_available` / `socket_status` | `() -> Bool` / `() -> String` | `false` / `unavailable`. |
| `required_socket_builtins` / `available_socket_builtins` / `missing_socket_builtins` | `() -> [String]` | Exact names. |
| `capability_error` | `(String) -> UdpError` | Stage `capability`, names the operation. |
| `describe_capability` | `(SocketCapability) -> String` | One-line rendering. |
| `UdpSocket` | `{ state: String, timeout_millis: Int }` | Socket value, no OS handle. |
| `ReceivedDatagram` | `{ bytes: [Int], sender: UdpAddress }` | The shape `recv_from` returns when a backend exists. |
| `bind` / `bind_host` | `(UdpAddress)` / `(String, Int)` | Validate, then capability error. |
| `send_to` | `(UdpSocket, [Int], UdpAddress) -> Result<Int, UdpError>` | Validate, never claims a send. |
| `recv_from` | `(UdpSocket, Int) -> Result<ReceivedDatagram, UdpError>` | Never returns a datagram here. |
| `set_timeout` | `(UdpSocket, Int) -> Result<UdpSocket, UdpError>` | Pure configuration. |
| `close` | `(UdpSocket) -> UdpSocket` | Idempotent, becomes `closed`. |
| `local_addr` | `(UdpSocket) -> Option<UdpAddress>` | Always `None` here. |
| `unavailable_socket` / `socket_state` / `socket_is_bound` / `socket_is_closed` / `describe_socket` | lifecycle API | Inspect a value. |
| `max_datagram_size` | `() -> Int` | 65507, the IPv4 UDP payload limit. |
| `UdpError` | `{ stage: String, message: String }` | Structured failure. |
| `udp_error` / `error_stage` / `error_message` / `error_describe` / `error_is_capability` | error API | Build and read it. |
| `stage_address` / `stage_capability` / `stage_state` / `stage_timeout` / `stage_datagram` | `() -> String` | Stage names. |
| `package_name` / `package_priority` / `capabilities` / `capability_count` | metadata | The contract surface as data. |

## Address rules

- Host: non-empty, no control characters, no spaces. DNS names, IPv4
  literals and IPv6 literals are accepted; IPv6 is rendered in brackets.
- Port: `0..=65535`. `0` is the ephemeral port a bind may request; it is
  not sendable.
- `parse_address("host:port")` splits on the last `:`.
- Out-of-range, non-decimal, empty, or whitespace-bearing parts are
  `address`-stage errors, never a silent default.

## Honesty rule

A `UdpSocket` exists but is only ever `unavailable` or `closed` on this
runtime: `bind` cannot produce a bound one. `send_to` validates the target,
then the payload (byte values, 65507-byte limit), then the lifecycle, and
only then reports the capability error. `recv_from` never returns bytes or
a sender, and `local_addr` never invents an address.

Because building a 65 KB list is not practical on this tree-walking
interpreter, the oversize branch is exercised by review rather than by a
test; `max_datagram_size()` itself is asserted.

## Usage

```noctivue
import udp

fn main():
    match udp::parse_address("127.0.0.1:53"):
        Ok(address):
            let shown = udp::render_address(address)
            println("target {shown}")
            match udp::bind(address):
                Ok(_): println("bound")
                Err(e): println("bind unavailable: {e.message}")
        Err(e):
            println("bad address: {e.message}")
```

See `examples/minimal.nv`:

    noct run examples/minimal.nv

## Tests

    noct test

Five suites cover addresses, the capability report, socket behavior and
the barrel surface.

## Limitations

- No socket builtin exists in this runtime, so no real UDP IO is possible;
  the API is shaped and tested so a backend can be added without changing
  the value types.
- `UdpSocket` carries no OS handle or address on this runtime.
- A received datagram is never constructed here; `ReceivedDatagram` exists
  so the future return shape is fixed.
- `String.length` counts UTF-8 bytes while indexing counts characters;
  the walks in this package account for multi-byte text.
