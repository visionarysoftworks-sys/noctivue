# language-server-protocol

The LSP wire pieces a server needs, without a socket: JSON-RPC message
values, base-protocol framing, server capabilities, the initialize /
shutdown handshake, text-document sync notifications and diagnostics
publishing.

Status: **0.1.0**. Pure `.nv` with no dependencies beyond the language core
and this package's own internal modules. It does not open connections or
files: messages are values and framing is a pure string transformation.

## Public API

Import the barrel (`lib/main.nv`); items are also available under the
`jsonrpc`, `framing`, `server` and `api` namespaces.

| Item | Signature | Meaning |
| --- | --- | --- |
| `JsonRpcError` | `{ code: Int, message: String }` | Code `0` is the "no error" sentinel. |
| `JsonRpcRequest` | `{ id: String, method: String, params: String }` | `params` is raw JSON text or `""`. |
| `JsonRpcResponse` | `{ id: String, result: String, error: JsonRpcError }` | `has_error` decides which side is meaningful. |
| `request` | `(id, method, params) -> Result<JsonRpcRequest, String>` | Validates id, method and params shape. |
| `response_ok` / `response_error` | builders | A response with the no-error sentinel / with an error. |
| `has_error` | `(JsonRpcResponse) -> Bool` | `error.code != 0`. |
| `json_shape_ok` | `(String) -> Bool` | Balanced `{}`/`[]`, terminated strings, nothing after the container. |
| `json_escape` / `json_quote` | string escaping | For embedding text in JSON. |
| `render_request` / `render_response` / `render_error` | `-> String` | Wire JSON text. |
| `frame` | `(String) -> String` | `Content-Length: <bytes>\r\n\r\n<message>`. |
| `parse_frame` | `(String) -> Result<Frame, String>` | One message plus the unconsumed tail. |
| `Frame` | `{ message: String, rest: String }` | The parse result. |
| `content_length` | `(String) -> Result<Int, String>` | Header value extraction. |
| `capabilities` | `() -> String` | The server capabilities JSON. |
| `text_document_sync` | `() -> String` | Just the sync fragment. |
| `initialize` | `(String) -> JsonRpcResponse` | Documented handshake answer; see below. |
| `shutdown` | `() -> JsonRpcResponse` | `null` result, no error. |
| `publish_diagnostics` | `(uri, diagnostics JSON) -> JsonRpcRequest` | The diagnostics notification. |
| `did_open` / `did_change` / `did_close` / `did_save` | notification builders | Full-sync document lifecycle. |
| `is_document_uri` | `(String) -> Bool` | Has a `scheme:` prefix. |
| metadata | `package_name`, `package_priority`, `package_capabilities`, `capability_count` | The contract surface as data. |

The metadata list is `package_capabilities`, not `capabilities`: the server
module already exports `capabilities() -> String`, and this language has one
flat namespace per compilation.

## Initialize handshake

`initialize(client_capabilities)` validates the client's capabilities text
and answers with `capabilities()` as the result. The response id is the fixed
`"initialize"` because the helper takes no request id; a real transport
should echo the client's id with
`jsonrpc::response_ok(id, server::capabilities())`. A bad handshake gets a
`-32602` (invalid params) error response. `shutdown()` answers with `null`,
ready for the final `exit` notification.

Advertised capabilities:

```json
{"textDocumentSync":{"openClose":true,"change":1},"diagnosticProvider":true}
```

`change: 1` is full sync: whole documents, which suits a compiler-backed
server that re-analyzes anyway.

## Framing

`Content-Length` is the **byte** length of the message. `frame` uses
`String.length` directly (it counts UTF-8 bytes); `parse_frame` walks the
body by byte budget, spending each character's encoded width, so a
multi-byte payload is never split or over-read. Both `\r\n\r\n` and `\n\n`
header terminators are accepted on input; `frame` always writes `\r\n`.
Errors distinguish a missing terminator, a missing/invalid/empty
`Content-Length`, an incomplete body (with available bytes) and a length
that cuts a character.

## Example

Run from the package root:

    noct run examples/minimal.nv

Output:

    request: {"jsonrpc":"2.0","id":"1","method":"initialize","params":{"capabilities":{}}}
    parsed:  {"jsonrpc":"2.0","id":"1","method":"initialize","params":{"capabilities":{}}}
    rest:    ``
    reply:   {"jsonrpc":"2.0","id":"initialize","result":{"textDocumentSync":{"openClose":true,"change":1},"diagnosticProvider":true}}
    notify:  {"jsonrpc":"2.0","id":"","method":"textDocument/publishDiagnostics","params":{"uri":"file:///src/main.nv","diagnostics":[{"message":"unused variable","severity":2}]}}
    rejected: request method must not contain whitespace: `bad method`

## Tests

    noct test

The suite covers request validation (empty id/method, whitespace, malformed
params), the error sentinel, JSON shape checking, escaping/quoting, exact
rendering, byte-exact framing, multi-frame streams, multi-byte bodies,
`\n\n` input, every framing rejection message, capabilities, handshake and
shutdown, all document notifications and the barrel surface.

## Language notes

- `protocol` is a reserved keyword, so the server module is `server`.
- A literal brace in a string is `\{` / `\}` (a bare `{` starts
  interpolation), which is why JSON templates look dense.
- `list_append_builtin` is the language's list-growth primitive
  (interpreter and type checker; see `docs/LANGUAGE_DISCOVERED_LIMITATIONS.md`).
