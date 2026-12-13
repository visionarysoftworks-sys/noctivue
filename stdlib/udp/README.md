# udp

UDP - Implement udp client/server or protocol primitives with timeouts, cancellation, bounded buffers and conformance tests.

Priority: **P1 - Launch differentiator**. Domain: Networking & Internet Protocols.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- UdpSocket
- bind(address)
- send_to(bytes, target)
- recv_from() -> (bytes, sender)
- set_timeout
- close
- local_addr

## Dependencies

Build after: process-status.

## Tests

    noct test
