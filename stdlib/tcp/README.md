# tcp

TCP - Implement tcp client/server or protocol primitives with timeouts, cancellation, bounded buffers and conformance tests.

Priority: **P0 - Launch critical**. Domain: Networking & Internet Protocols.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- TcpListener
- bind(address) / accept()
- TcpStream
- connect(address)
- read / write / read_exact
- set_timeout
- local_addr / peer_addr
- close

## Dependencies

Build after: process-status.

## Tests

    noct test
