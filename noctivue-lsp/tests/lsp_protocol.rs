//! Protocol smoke for `noctivue-lsp`: initialize → didOpen →
//! hover over stdio, asserting the §6.1 hover card (signature +
//! documentation + Declared-in) comes back. Catches server-wiring
//! regressions that unit tests on `analysis` cannot (framing,
//! dispatch, document tracking).

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{ChildStdin, ChildStdout, Command, Stdio};
use std::time::Duration;

fn lsp_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_noctivue-lsp"))
}

struct Conn {
    stdin: ChildStdin,
    reader: BufReader<ChildStdout>,
}

impl Conn {
    fn send(&mut self, body: &str) {
        write!(self.stdin, "Content-Length: {}\r\n\r\n{}", body.len(), body)
            .expect("write to lsp stdin");
        self.stdin.flush().expect("flush lsp stdin");
    }

    fn recv(&mut self) -> serde_json::Value {
        let mut len = 0usize;
        loop {
            let mut line = String::new();
            self.reader.read_line(&mut line).expect("read header");
            let line = line.trim();
            if line.is_empty() {
                break;
            }
            if let Some(v) = line.strip_prefix("Content-Length:") {
                len = v.trim().parse().expect("parse length");
            }
        }
        let mut buf = vec![0u8; len];
        self.reader.read_exact(&mut buf).expect("read body");
        serde_json::from_slice(&buf).expect("parse message")
    }

    /// Skip server→client notifications until the response with `id`.
    fn recv_response(&mut self, id: u64) -> serde_json::Value {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        loop {
            assert!(
                std::time::Instant::now() < deadline,
                "timed out waiting for response {id}"
            );
            let msg = self.recv();
            if msg.get("id") == Some(&serde_json::json!(id)) {
                return msg;
            }
        }
    }
}

const SRC: &str = "## Adds two numbers.\nderive add(a: Int, b: Int) -> Int:\n    a + b\n\nshift main():\n    println(add(1, 2))\n";
const URI: &str = "file:///c%3A/tmp/smoke.nv";

#[test]
fn hover_over_stdio_returns_section_ordered_card() {
    let mut child = Command::new(lsp_bin())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn noctivue-lsp");
    let mut conn = Conn {
        stdin: child.stdin.take().expect("stdin"),
        reader: BufReader::new(child.stdout.take().expect("stdout")),
    };

    conn.send(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"processId":null,"capabilities":{}}}"#);
    let init = conn.recv_response(1);
    assert!(init.get("error").is_none(), "initialize failed: {init}");
    // Pull diagnostics are advertised only to clients that declare
    // `textDocument.diagnostic`; this client declares nothing.
    let caps = init
        .pointer("/result/capabilities")
        .cloned()
        .unwrap_or_default();
    assert!(
        caps.get("diagnosticProvider").is_none(),
        "pull diagnostics advertised without client support: {caps}"
    );

    conn.send(r#"{"jsonrpc":"2.0","method":"initialized","params":{}}"#);
    conn.send(
        &serde_json::json!({"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":URI,"languageId":"noctivue","version":1,"text":SRC}}})
            .to_string(),
    );
    // Hover over `add` at the call site (0-based line 5, char 12).
    conn.send(
        &serde_json::json!({"jsonrpc":"2.0","id":2,"method":"textDocument/hover","params":{"textDocument":{"uri":URI},"position":{"line":5,"character":12}}})
            .to_string(),
    );
    let hover = conn.recv_response(2);
    let text = serde_json::to_string(hover.get("result").unwrap_or(&serde_json::Value::Null))
        .expect("serialize result");
    for needle in [
        "derive add(a: Int, b: Int) -> Int",
        "Adds two numbers.",
        "Declared in",
    ] {
        assert!(
            text.contains(needle),
            "hover card missing {needle:?}: {text}"
        );
    }
    let _ = child.kill();
}

#[test]
fn ui_component_hover_over_stdio_shows_provider_properties_and_events() {
    let (mut child, mut conn) = spawn_server();
    conn.send(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"processId":null,"capabilities":{}}}"#);
    let init = conn.recv_response(1);
    assert!(init.get("error").is_none(), "initialize failed: {init}");
    conn.send(r#"{"jsonrpc":"2.0","method":"initialized","params":{}}"#);
    let source = "import @ui\nsurface View:\n    button(label: \"Open\"):\n        on tap [](_event):\n            ()\n";
    let uri = "file:///c%3A/tmp/ui-hover.nv";
    open_document(&mut conn, uri, source, 1);
    conn.send(
        &serde_json::json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/hover",
            "params": {
                "textDocument": { "uri": uri },
                "position": { "line": 2, "character": 5 }
            }
        })
        .to_string(),
    );
    let hover = conn.recv_response(2);
    let text = serde_json::to_string(hover.get("result").unwrap_or(&serde_json::Value::Null))
        .expect("serialize result");
    for needle in [
        "button(label: String, enabled?: Bool, projection?: Projection)",
        "Supported events: tap, focus_change",
        "Declared in `@ui` provider.",
    ] {
        assert!(text.contains(needle), "hover missing {needle:?}: {text}");
    }
    let _ = child.kill();
}

/// Diagnostics carry the document version, and later requests observe the
/// latest change (the cached-analysis path), not a stale pipeline result.
#[test]
fn diagnostics_carry_versions_and_hover_sees_latest_change() {
    let (mut child, mut conn) = spawn_server();
    conn.send(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"processId":null,"capabilities":{}}}"#);
    let init = conn.recv_response(1);
    assert!(init.get("error").is_none(), "initialize failed: {init}");

    fn next_diagnostics(conn: &mut Conn) -> serde_json::Value {
        for _ in 0..20 {
            let msg = conn.recv();
            if msg.get("method") == Some(&serde_json::json!("textDocument/publishDiagnostics")) {
                return msg
                    .get("params")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null);
            }
        }
        panic!("no publishDiagnostics received");
    }

    conn.send(r#"{"jsonrpc":"2.0","method":"initialized","params":{}}"#);
    conn.send(
        &serde_json::json!({"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":URI,"languageId":"noctivue","version":1,"text":SRC}}})
            .to_string(),
    );
    let diag1 = next_diagnostics(&mut conn);
    assert_eq!(
        diag1.get("version"),
        Some(&serde_json::json!(1)),
        "open version: {diag1}"
    );

    // Rename `add` → `add2` everywhere (version 2); hover must follow.
    let src2 = SRC.replace("add", "add2");
    conn.send(
        &serde_json::json!({"jsonrpc":"2.0","method":"textDocument/didChange","params":{"textDocument":{"uri":URI,"version":2},"contentChanges":[{"text":src2}]}})
            .to_string(),
    );
    let diag2 = next_diagnostics(&mut conn);
    assert_eq!(
        diag2.get("version"),
        Some(&serde_json::json!(2)),
        "change version: {diag2}"
    );

    conn.send(
        &serde_json::json!({"jsonrpc":"2.0","id":2,"method":"textDocument/hover","params":{"textDocument":{"uri":URI},"position":{"line":5,"character":12}}})
            .to_string(),
    );
    let hover = conn.recv_response(2);
    let text = serde_json::to_string(hover.get("result").unwrap_or(&serde_json::Value::Null))
        .expect("serialize result");
    assert!(
        text.contains("derive add2(a: Int, b: Int) -> Int"),
        "stale hover: {text}"
    );
    let _ = child.kill();
}

const NESTPKG_SRC: &str = "package:\n    name: myapp\n    version: 0.1.0\ndependencies:\n    py_model:\n        version: 1.0.0\n        tier: foreign-runtime\n        opt_in: true\n";
const NESTPKG_URI: &str = "file:///c%3A/tmp/nestpkg.nvpm";

fn spawn_server() -> (std::process::Child, Conn) {
    let mut child = Command::new(lsp_bin())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn noctivue-lsp");
    let conn = Conn {
        stdin: child.stdin.take().expect("stdin"),
        reader: BufReader::new(child.stdout.take().expect("stdout")),
    };
    (child, conn)
}

/// Cross-file goto (noctivue-analyzer): a flat `helper()` use from a
/// `path:` dep jumps to the dep's `lib/main.nv`, not to null.
#[test]
fn definition_over_stdio_jumps_to_path_dep() {
    let base = std::env::temp_dir().join(format!("noct-lsp-xfile-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let dep_lib = base.join("libs").join("dep").join("lib");
    std::fs::create_dir_all(&dep_lib).expect("dep lib");
    let app_lib = base.join("app").join("lib");
    std::fs::create_dir_all(&app_lib).expect("app lib");
    std::fs::write(dep_lib.join("main.nv"), "derive helper() -> Int:\n    7\n").expect("dep");
    std::fs::write(
        base.join("app").join("nestpkg.nvpm"),
        "package:\n    name: app\n    version: 0.1.0\n\ndependencies:\n    dep:\n        version: =0.1.0\n        path: ../libs/dep\n",
    )
    .expect("manifest");
    let main_path = app_lib.join("main.nv");
    let src = "import dep\n\nshift main():\n    let n: Int <- helper()\n    print(\"{n}\")\n";
    std::fs::write(&main_path, src).expect("main");
    let uri = format!("file:///{}", main_path.to_string_lossy().replace('\\', "/"));

    let (mut child, mut conn) = spawn_server();
    conn.send(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"processId":null,"capabilities":{}}}"#);
    let init = conn.recv_response(1);
    assert!(init.get("error").is_none(), "initialize failed: {init}");
    // New capabilities must be advertised (TS parity).
    let caps = init
        .get("result")
        .and_then(|r| r.get("capabilities"))
        .cloned()
        .unwrap_or_default();
    let caps = serde_json::to_string(&caps).unwrap_or_default();
    assert!(
        caps.contains("typeDefinitionProvider"),
        "missing typeDefinition: {caps}"
    );
    assert!(
        caps.contains("implementationProvider"),
        "missing implementation: {caps}"
    );

    conn.send(r#"{"jsonrpc":"2.0","method":"initialized","params":{}}"#);
    conn.send(
        &serde_json::json!({"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":uri,"languageId":"noctivue","version":1,"text":src}}})
            .to_string(),
    );
    // `helper` use on line 3 (0-based), inside the call.
    conn.send(
        &serde_json::json!({"jsonrpc":"2.0","id":2,"method":"textDocument/definition","params":{"textDocument":{"uri":uri},"position":{"line":3,"character":19}}})
            .to_string(),
    );
    let def = conn.recv_response(2);
    let result = def
        .get("result")
        .cloned()
        .unwrap_or(serde_json::Value::Null);
    let text = serde_json::to_string(&result).unwrap_or_default();
    assert!(
        text.contains("dep") && text.contains("main.nv"),
        "cross-file goto missed dep main: {text}"
    );
    let _ = child.kill();
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn nestpkg_hover_over_stdio_explains_tier() {
    let (mut child, mut conn) = spawn_server();
    conn.send(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"processId":null,"capabilities":{}}}"#);
    let init = conn.recv_response(1);
    assert!(init.get("error").is_none(), "initialize failed: {init}");

    conn.send(r#"{"jsonrpc":"2.0","method":"initialized","params":{}}"#);
    conn.send(
        &serde_json::json!({"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":NESTPKG_URI,"languageId":"nestpkg","version":1,"text":NESTPKG_SRC}}})
            .to_string(),
    );
    // Hover over `foreign-runtime` (line 6, inside the tier value).
    conn.send(
        &serde_json::json!({"jsonrpc":"2.0","id":2,"method":"textDocument/hover","params":{"textDocument":{"uri":NESTPKG_URI},"position":{"line":6,"character":16}}})
            .to_string(),
    );
    let hover = conn.recv_response(2);
    let text = serde_json::to_string(hover.get("result").unwrap_or(&serde_json::Value::Null))
        .expect("serialize result");
    assert!(
        text.contains("foreign-runtime"),
        "nestpkg hover missing tier explanation: {text}"
    );
    let _ = child.kill();
}

#[test]
fn nestpkg_completion_over_stdio_suggests_tiers() {
    let (mut child, mut conn) = spawn_server();
    conn.send(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"processId":null,"capabilities":{}}}"#);
    let init = conn.recv_response(1);
    assert!(init.get("error").is_none(), "initialize failed: {init}");

    conn.send(r#"{"jsonrpc":"2.0","method":"initialized","params":{}}"#);
    let src = "package:\n    name: myapp\n    version: 0.1.0\ndependencies:\n    a:\n        version: 1.0.0\n        tier: \n";
    conn.send(
        &serde_json::json!({"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":NESTPKG_URI,"languageId":"nestpkg","version":1,"text":src}}})
            .to_string(),
    );
    conn.send(
        &serde_json::json!({"jsonrpc":"2.0","id":2,"method":"textDocument/completion","params":{"textDocument":{"uri":NESTPKG_URI},"position":{"line":6,"character":14}}})
            .to_string(),
    );
    let completion = conn.recv_response(2);
    let text = serde_json::to_string(completion.get("result").unwrap_or(&serde_json::Value::Null))
        .expect("serialize result");
    assert!(
        text.contains("foreign-runtime"),
        "nestpkg completion missing tier values: {text}"
    );
    let _ = child.kill();
}

#[test]
fn current_language_symbols_and_keyword_completions_are_exposed() {
    let (mut child, mut conn) = spawn_server();
    conn.send(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"processId":null,"capabilities":{}}}"#);
    let init = conn.recv_response(1);
    assert!(init.get("error").is_none(), "initialize failed: {init}");

    let uri = "file:///c%3A/tmp/current-language.nv";
    let src = "archetype User:\n    name: String\n\nstatic counter: Int <- 0\n\nshift refresh():\n    print(\"ready\")\n\nshift main():\n    \n";
    conn.send(r#"{"jsonrpc":"2.0","method":"initialized","params":{}}"#);
    conn.send(
        &serde_json::json!({"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":uri,"languageId":"noctivue","version":1,"text":src}}})
            .to_string(),
    );
    conn.send(
        &serde_json::json!({"jsonrpc":"2.0","id":2,"method":"textDocument/documentSymbol","params":{"textDocument":{"uri":uri}}})
            .to_string(),
    );
    let symbols = conn.recv_response(2);
    let symbols = serde_json::to_string(symbols.get("result").unwrap_or(&serde_json::Value::Null))
        .expect("serialize symbols");
    for needle in ["User", "name", "counter", "static Int", "refresh"] {
        assert!(
            symbols.contains(needle),
            "document symbols missing {needle:?}: {symbols}"
        );
    }

    conn.send(
        &serde_json::json!({"jsonrpc":"2.0","id":3,"method":"textDocument/completion","params":{"textDocument":{"uri":uri},"position":{"line":7,"character":4}}})
            .to_string(),
    );
    let completion = conn.recv_response(3);
    let completion =
        serde_json::to_string(completion.get("result").unwrap_or(&serde_json::Value::Null))
            .expect("serialize completions");
    for keyword in [
        "managed",
        "spawn",
        "yield",
        "archetype",
        "state",
        "shift",
        "route",
        "otherwise",
        "contract",
        "extend",
        "alias",
        "private",
    ] {
        assert!(
            completion.contains(keyword),
            "completion missing {keyword:?}: {completion}"
        );
    }
    for removed in [
        "fn", "struct", "enum", "match", "trait", "impl", "type", "use", "where",
    ] {
        assert!(
            !completion.contains(&format!("\"label\":\"{removed}\"")),
            "completion still suggests removed syntax {removed:?}: {completion}"
        );
    }
    let _ = child.kill();
}

#[test]
fn workspace_manifest_features_are_available_over_stdio() {
    let (mut child, mut conn) = spawn_server();
    conn.send(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"processId":null,"capabilities":{}}}"#);
    let init = conn.recv_response(1);
    assert!(init.get("error").is_none(), "initialize failed: {init}");

    let uri = "file:///c%3A/tmp/nestpkg.workspace";
    let src = "workspace:\n    members:\n        - apps/app\n";
    conn.send(r#"{"jsonrpc":"2.0","method":"initialized","params":{}}"#);
    conn.send(
        &serde_json::json!({"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":uri,"languageId":"nestpkg","version":1,"text":src}}})
            .to_string(),
    );
    conn.send(
        &serde_json::json!({"jsonrpc":"2.0","id":2,"method":"textDocument/documentSymbol","params":{"textDocument":{"uri":uri}}})
            .to_string(),
    );
    let symbols = conn.recv_response(2);
    let symbols = serde_json::to_string(symbols.get("result").unwrap_or(&serde_json::Value::Null))
        .expect("serialize workspace symbols");
    assert!(
        symbols.contains("apps/app"),
        "missing workspace member: {symbols}"
    );

    conn.send(
        &serde_json::json!({"jsonrpc":"2.0","id":3,"method":"textDocument/completion","params":{"textDocument":{"uri":uri},"position":{"line":2,"character":8}}})
            .to_string(),
    );
    let completion = conn.recv_response(3);
    let completion =
        serde_json::to_string(completion.get("result").unwrap_or(&serde_json::Value::Null))
            .expect("serialize workspace completions");
    assert!(
        completion.contains("member path"),
        "missing workspace member completion: {completion}"
    );
    let _ = child.kill();
}

/// Every capability advertised by `initialize` must have a working request
/// handler over stdio: no advertised method may answer MethodNotFound
/// (-32601). This is a parity scaffold, not a semantics test - null results
/// and InvalidParams-style errors are acceptable; silence or "method not
/// found" is not.
///
/// The request list is tied to `server_capabilities` in src/server.rs: when a
/// new provider is advertised there, add its method + minimal params below.
/// The test also fails when a capability is advertised but not listed here,
/// and when a listed capability is no longer advertised, so the two cannot
/// drift apart silently. `textDocumentSync` is excluded: it advertises
/// notifications (didOpen/didChange/didClose/didSave), not a request method.
/// `positionEncoding` is excluded too: it negotiates a protocol value, it is
/// not a request method.
#[test]
fn every_advertised_capability_answers_over_stdio() {
    let base = std::env::temp_dir().join(format!("noct-lsp-parity-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let lib = base.join("lib");
    std::fs::create_dir_all(&lib).expect("workspace lib dir");
    let src = "derive add(a: Int, b: Int) -> Int:\n    a + b\n\nshift main():\n    let n: Int <- add(1, 2)\n    println(\"{n}\")\n";
    let main_path = lib.join("main.nv");
    std::fs::write(&main_path, src).expect("write main.nv");
    let file_uri = format!("file:///{}", main_path.to_string_lossy().replace('\\', "/"));
    let folder_uri = format!("file:///{}", base.to_string_lossy().replace('\\', "/"));

    let (mut child, mut conn) = spawn_server();
    conn.send(
        &serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "processId": null,
                "capabilities": {},
                "workspaceFolders": [{"uri": folder_uri, "name": "parity"}],
            }
        })
        .to_string(),
    );
    let init = conn.recv_response(1);
    assert!(init.get("error").is_none(), "initialize failed: {init}");
    let caps = init
        .get("result")
        .and_then(|r| r.get("capabilities"))
        .cloned()
        .unwrap_or_default();

    conn.send(r#"{"jsonrpc":"2.0","method":"initialized","params":{}}"#);
    conn.send(
        &serde_json::json!({"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":file_uri,"languageId":"noctivue","version":1,"text":src}}})
            .to_string(),
    );

    let td = serde_json::json!({ "uri": file_uri });
    // On the `add` call in `let n: Int <- add(1, 2)` (0-based line 4, col 17).
    let pos = serde_json::json!({ "line": 4, "character": 17 });
    let range = serde_json::json!({
        "start": { "line": 0, "character": 0 },
        "end": { "line": 6, "character": 0 }
    });

    // (advertised capability key, method, minimal well-formed params).
    let requests: Vec<(&str, &str, serde_json::Value)> = vec![
        (
            "hoverProvider",
            "textDocument/hover",
            serde_json::json!({ "textDocument": td, "position": pos }),
        ),
        (
            "definitionProvider",
            "textDocument/definition",
            serde_json::json!({ "textDocument": td, "position": pos }),
        ),
        (
            "typeDefinitionProvider",
            "textDocument/typeDefinition",
            serde_json::json!({ "textDocument": td, "position": pos }),
        ),
        (
            "implementationProvider",
            "textDocument/implementation",
            serde_json::json!({ "textDocument": td, "position": pos }),
        ),
        (
            "completionProvider",
            "textDocument/completion",
            serde_json::json!({ "textDocument": td, "position": pos }),
        ),
        (
            "referencesProvider",
            "textDocument/references",
            serde_json::json!({
                "textDocument": td,
                "position": pos,
                "context": { "includeDeclaration": true }
            }),
        ),
        (
            "renameProvider",
            "textDocument/rename",
            serde_json::json!({ "textDocument": td, "position": pos, "newName": "add2" }),
        ),
        (
            "renameProvider",
            "textDocument/prepareRename",
            serde_json::json!({ "textDocument": td, "position": pos }),
        ),
        (
            "documentSymbolProvider",
            "textDocument/documentSymbol",
            serde_json::json!({ "textDocument": td }),
        ),
        (
            "workspaceSymbolProvider",
            "workspace/symbol",
            serde_json::json!({ "query": "add" }),
        ),
        (
            "documentFormattingProvider",
            "textDocument/formatting",
            serde_json::json!({
                "textDocument": td,
                "options": { "tabSize": 4, "insertSpaces": true }
            }),
        ),
        (
            "documentRangeFormattingProvider",
            "textDocument/rangeFormatting",
            serde_json::json!({
                "textDocument": td,
                "range": range,
                "options": { "tabSize": 4, "insertSpaces": true }
            }),
        ),
        (
            "documentOnTypeFormattingProvider",
            "textDocument/onTypeFormatting",
            serde_json::json!({
                "textDocument": td,
                "position": pos,
                "ch": "\n",
                "options": { "tabSize": 4, "insertSpaces": true }
            }),
        ),
        (
            "foldingRangeProvider",
            "textDocument/foldingRange",
            serde_json::json!({ "textDocument": td }),
        ),
        (
            "selectionRangeProvider",
            "textDocument/selectionRange",
            serde_json::json!({ "textDocument": td, "positions": [pos] }),
        ),
        (
            "documentHighlightProvider",
            "textDocument/documentHighlight",
            serde_json::json!({ "textDocument": td, "position": pos }),
        ),
        (
            "semanticTokensProvider",
            "textDocument/semanticTokens/full",
            serde_json::json!({ "textDocument": td }),
        ),
        (
            "semanticTokensProvider",
            "textDocument/semanticTokens/full/delta",
            serde_json::json!({ "textDocument": td, "previousResultId": "none" }),
        ),
        (
            "semanticTokensProvider",
            "textDocument/semanticTokens/range",
            serde_json::json!({ "textDocument": td, "range": range }),
        ),
        (
            "signatureHelpProvider",
            "textDocument/signatureHelp",
            serde_json::json!({ "textDocument": td, "position": { "line": 5, "character": 12 } }),
        ),
        (
            "codeActionProvider",
            "textDocument/codeAction",
            serde_json::json!({
                "textDocument": td,
                "range": range,
                "context": { "diagnostics": [] }
            }),
        ),
    ];

    // Every advertised request capability must be covered...
    if let Some(advertised) = caps.as_object() {
        for key in advertised.keys() {
            // Notification-only capability groups: `textDocumentSync`
            // (didOpen/didChange/didClose/didSave) and `workspace` (workspace
            // folders / watched files), plus `positionEncoding` (a negotiated
            // protocol value), are not request methods.
            if key == "textDocumentSync" || key == "workspace" || key == "positionEncoding" {
                continue;
            }
            assert!(
                requests.iter().any(|(cap, _, _)| cap == key),
                "capability {key} is advertised by ServerState::new but has no parity request"
            );
        }
    }
    // ...and every listed capability must still be advertised.
    for (cap, method, _) in &requests {
        assert!(
            caps.get(*cap).is_some_and(|v| !v.is_null()),
            "parity request {method} targets {cap}, which is not advertised: {caps}"
        );
    }

    for (i, (_cap, method, params)) in requests.iter().enumerate() {
        let id = 100 + i as u64;
        conn.send(
            &serde_json::json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": method,
                "params": params
            })
            .to_string(),
        );
        let response = conn.recv_response(id);
        if let Some(error) = response.get("error") {
            assert_ne!(
                error.get("code").and_then(|c| c.as_i64()),
                Some(-32601),
                "advertised method {method} answered MethodNotFound: {response}"
            );
        }
    }
    let _ = child.kill();
    let _ = std::fs::remove_dir_all(&base);
}

// ── Workspace index ─────────────────────────────────────────────────────────

/// Temp workspace: a root manifest declares both packages by path, plus
/// `mathkit` and `app` packages. `app` imports `mathkit` while its OWN
/// manifest declares no dependency, so the module graph (which reads the
/// nearest manifest) cannot resolve the import - only the workspace index
/// (built from the root folder) can.
fn indexed_workspace(label: &str) -> PathBuf {
    let base = std::env::temp_dir().join(format!("noct-lsp-index-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("libs").join("mathkit").join("lib")).expect("mathkit dir");
    std::fs::create_dir_all(base.join("apps").join("app").join("lib")).expect("app dir");
    std::fs::write(
        base.join("nestpkg.nvpm"),
        "package:\n    name: ws_root\n    version: 0.0.1\n\ndependencies:\n    mathkit:\n        version: =0.0.1\n        path: libs/mathkit\n    app:\n        version: =0.0.1\n        path: apps/app\n",
    )
    .expect("root manifest");
    std::fs::write(
        base.join("libs").join("mathkit").join("nestpkg.nvpm"),
        "package:\n    name: mathkit\n    version: 0.0.1\n",
    )
    .expect("mathkit manifest");
    std::fs::write(
        base.join("apps").join("app").join("nestpkg.nvpm"),
        "package:\n    name: app\n    version: 0.0.1\n",
    )
    .expect("app manifest");
    std::fs::write(
        base.join("libs")
            .join("mathkit")
            .join("lib")
            .join("main.nv"),
        "derive double(value: Int) -> Int:\n    value * 2\n",
    )
    .expect("mathkit main");
    std::fs::write(
        base.join("apps").join("app").join("lib").join("main.nv"),
        "import mathkit\n\nshift main():\n    let n: Int <- double(2)\n    print(\"{n}\")\n",
    )
    .expect("app main");
    base
}

fn file_uri(path: &Path) -> String {
    format!("file:///{}", path.to_string_lossy().replace('\\', "/"))
}

/// `initialize` with one workspace folder, then `initialized`.
fn initialize_workspace(conn: &mut Conn, folder: &Path) {
    conn.send(
        &serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "processId": null,
                "capabilities": {},
                "workspaceFolders": [{ "uri": file_uri(folder), "name": "workspace" }],
            }
        })
        .to_string(),
    );
    let init = conn.recv_response(1);
    assert!(init.get("error").is_none(), "initialize failed: {init}");
    conn.send(r#"{"jsonrpc":"2.0","method":"initialized","params":{}}"#);
}

fn workspace_symbol(conn: &mut Conn, id: u64, query: &str) -> serde_json::Value {
    conn.send(
        &serde_json::json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "workspace/symbol",
            "params": { "query": query }
        })
        .to_string(),
    );
    conn.recv_response(id)
        .get("result")
        .cloned()
        .unwrap_or(serde_json::Value::Null)
}

/// The index is built on a background thread, so poll instead of sleeping
/// blindly: every 25 ms, bounded at 5 s.
fn poll_workspace_symbol(
    conn: &mut Conn,
    query: &str,
    mut predicate: impl FnMut(&serde_json::Value) -> bool,
) -> serde_json::Value {
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let mut id = 1000u64;
    loop {
        let result = workspace_symbol(conn, id, query);
        if predicate(&result) {
            return result;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "workspace/symbol never reflected the index for {query:?}: {result}"
        );
        id += 1;
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn result_mentions(result: &serde_json::Value, needle: &str) -> bool {
    serde_json::to_string(result).is_ok_and(|text| text.contains(needle))
}

#[test]
fn workspace_symbol_returns_unopened_file_symbol_from_index() {
    let base = indexed_workspace("symbols");
    let (mut child, mut conn) = spawn_server();
    initialize_workspace(&mut conn, &base);
    // mathkit's file is never opened: only the index can answer.
    let result = poll_workspace_symbol(&mut conn, "doub", |result| {
        result_mentions(result, "double") && result_mentions(result, "mathkit")
    });
    assert!(
        result_mentions(&result, "main.nv"),
        "symbol lost its file location: {result}"
    );
    let _ = child.kill();
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn definition_falls_back_to_index_across_packages() {
    let base = indexed_workspace("definition");
    let app_main = base.join("apps").join("app").join("lib").join("main.nv");
    let src = std::fs::read_to_string(&app_main).expect("read app main");
    let (mut child, mut conn) = spawn_server();
    initialize_workspace(&mut conn, &base);
    // The fallback can only resolve once the index is ready.
    poll_workspace_symbol(&mut conn, "doub", |result| {
        result_mentions(result, "double")
    });

    conn.send(
        &serde_json::json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": file_uri(&app_main),
                    "languageId": "noctivue",
                    "version": 1,
                    "text": src
                }
            }
        })
        .to_string(),
    );
    // `double` in `let n: Int <- double(2)` (0-based line 3, char 19).
    conn.send(
        &serde_json::json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/definition",
            "params": {
                "textDocument": { "uri": file_uri(&app_main) },
                "position": { "line": 3, "character": 19 }
            }
        })
        .to_string(),
    );
    let response = conn.recv_response(2);
    let result = response
        .get("result")
        .cloned()
        .unwrap_or(serde_json::Value::Null);
    let text = serde_json::to_string(&result).unwrap_or_default();
    assert!(
        text.contains("mathkit") && text.contains("main.nv"),
        "index fallback missed mathkit's main.nv: {text}"
    );
    let _ = child.kill();
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn watched_file_change_updates_index() {
    let base = indexed_workspace("watched");
    let mathkit_main = base
        .join("libs")
        .join("mathkit")
        .join("lib")
        .join("main.nv");
    let (mut child, mut conn) = spawn_server();
    initialize_workspace(&mut conn, &base);
    poll_workspace_symbol(&mut conn, "doub", |result| {
        result_mentions(result, "double")
    });

    let mut source = std::fs::read_to_string(&mathkit_main).expect("read mathkit main");
    source.push_str("\nderive triple(value: Int) -> Int:\n    value * 3\n");
    std::fs::write(&mathkit_main, source).expect("write mathkit main");

    conn.send(
        &serde_json::json!({
            "jsonrpc": "2.0",
            "method": "workspace/didChangeWatchedFiles",
            "params": {
                "changes": [{ "uri": file_uri(&mathkit_main), "type": 2 }]
            }
        })
        .to_string(),
    );
    // The notification is handled in order, but the index update takes a
    // brief lock: poll instead of assuming one request is enough.
    let result = poll_workspace_symbol(&mut conn, "triple", |result| {
        result_mentions(result, "triple")
    });
    assert!(
        result_mentions(&result, "mathkit"),
        "triple not attributed to mathkit: {result}"
    );
    let _ = child.kill();
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn watched_file_delete_removes_symbols_from_index() {
    let base = indexed_workspace("watched-delete");
    let mathkit_main = base
        .join("libs")
        .join("mathkit")
        .join("lib")
        .join("main.nv");
    let (mut child, mut conn) = spawn_server();
    initialize_workspace(&mut conn, &base);
    poll_workspace_symbol(&mut conn, "doub", |result| {
        result_mentions(result, "double")
    });
    // The index is saved for the next start-up once it is readable.
    assert!(
        base.join(".noct").join("index-v1.json").is_file(),
        "index cache was not written"
    );

    std::fs::remove_file(&mathkit_main).expect("delete mathkit main");

    // The notification may race the tail of the build (`try_lock` gives up);
    // resend it until the index reflects the deletion.
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let mut id = 2000u64;
    loop {
        conn.send(
            &serde_json::json!({
                "jsonrpc": "2.0",
                "method": "workspace/didChangeWatchedFiles",
                "params": {
                    "changes": [{ "uri": file_uri(&mathkit_main), "type": 3 }]
                }
            })
            .to_string(),
        );
        let result = workspace_symbol(&mut conn, id, "doub");
        if !result_mentions(&result, "double") {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "deleted file still indexed: {result}"
        );
        id += 1;
        std::thread::sleep(Duration::from_millis(25));
    }
    let _ = child.kill();
    let _ = std::fs::remove_dir_all(&base);
}

// ── Context-sensitive features over the index ──────────────────────────────

/// Two-package workspace for the context-sensitive tests: `mathkit` declares
/// an archetype, a state, a contract and functions; `app` imports it while its OWN
/// manifest declares nothing, so only the workspace index can see across the
/// package boundary (same shape as `indexed_workspace`).
fn feature_workspace(label: &str, app_source: &str) -> PathBuf {
    let base =
        std::env::temp_dir().join(format!("noct-lsp-feature-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("libs").join("mathkit").join("lib")).expect("mathkit dir");
    std::fs::create_dir_all(base.join("apps").join("app").join("lib")).expect("app dir");
    std::fs::write(
        base.join("nestpkg.nvpm"),
        "package:\n    name: ws_root\n    version: 0.0.1\n\ndependencies:\n    mathkit:\n        version: =0.0.1\n        path: libs/mathkit\n    app:\n        version: =0.0.1\n        path: apps/app\n",
    )
    .expect("root manifest");
    std::fs::write(
        base.join("libs").join("mathkit").join("nestpkg.nvpm"),
        "package:\n    name: mathkit\n    version: 0.0.1\n",
    )
    .expect("mathkit manifest");
    std::fs::write(
        base.join("apps").join("app").join("nestpkg.nvpm"),
        "package:\n    name: app\n    version: 0.0.1\n",
    )
    .expect("app manifest");
    std::fs::write(
        base.join("libs")
            .join("mathkit")
            .join("lib")
            .join("main.nv"),
        concat!(
            "archetype Point:\n",
            "    x: Int\n",
            "    y: Int\n",
            "\n",
            "state Shape:\n",
            "    Circle(radius: Int)\n",
            "    Square(width: Int, height: Int)\n",
            "\n",
            "contract Area:\n",
            "    area(self) -> Int\n",
            "\n",
            "extend Point with Area:\n",
            "    area(self) -> Int: self.x + self.y\n",
            "\n",
            "derive combine(first: Int, second: Int) -> Int:\n",
            "    first + second\n",
            "\n",
            "derive double(value: Int) -> Int:\n",
            "    value * 2\n",
        ),
    )
    .expect("mathkit main");
    std::fs::write(app_main_path(&base), app_source).expect("app main");
    base
}

fn app_main_path(base: &Path) -> PathBuf {
    base.join("apps").join("app").join("lib").join("main.nv")
}

/// (line, UTF-16 character) of the start of `needle` in `text`.
fn position_of(text: &str, needle: &str) -> (u32, u32) {
    let offset = text.find(needle).expect("needle in text");
    let before = &text[..offset];
    let line = before.matches('\n').count() as u32;
    let line_start = before.rfind('\n').map(|i| i + 1).unwrap_or(0);
    let character = before[line_start..].encode_utf16().count() as u32;
    (line, character)
}

/// One request/response round trip, returning the result.
fn request_result(
    conn: &mut Conn,
    id: u64,
    method: &str,
    params: serde_json::Value,
) -> serde_json::Value {
    conn.send(
        &serde_json::json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params
        })
        .to_string(),
    );
    conn.recv_response(id)
        .get("result")
        .cloned()
        .unwrap_or(serde_json::Value::Null)
}

#[test]
fn completion_after_member_access_lists_struct_fields() {
    let app = "import mathkit\n\nshift main():\n    let p: Point <- Point { x: 1, y: 2 }\n    p.\n";
    let base = feature_workspace("completion", app);
    let (mut child, mut conn) = spawn_server();
    initialize_workspace(&mut conn, &base);
    // The struct lives in another package: wait until the index holds it.
    poll_workspace_symbol(&mut conn, "Poin", |result| result_mentions(result, "Point"));
    let uri = file_uri(&app_main_path(&base));
    open_document(&mut conn, &uri, app, 1);
    let (line, character) = position_of(app, "p.\n");
    let result = request_result(
        &mut conn,
        2,
        "textDocument/completion",
        serde_json::json!({
            "textDocument": { "uri": uri },
            "position": { "line": line, "character": character + 2 }
        }),
    );
    let text = serde_json::to_string(&result).unwrap_or_default();
    for field in ["\"label\":\"x\"", "\"label\":\"y\"", "\"label\":\"area\""] {
        assert!(
            text.contains(field),
            "member completion missing {field}: {text}"
        );
    }
    let _ = child.kill();
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn ui_component_property_and_event_completions_are_exposed_over_stdio() {
    let app = "import @ui\n\nsurface View:\n    col()\n    button(label: \"Open\", en)\n    button(label: \"Tap\"):\n        on tap [](_event):\n            1\n";
    let base = feature_workspace("ui-completion", app);
    let (mut child, mut conn) = spawn_server();
    initialize_workspace(&mut conn, &base);
    let uri = file_uri(&app_main_path(&base));
    open_document(&mut conn, &uri, app, 1);

    let cases = [
        ("col()", 3, "column"),
        (" en)", 3, "enabled"),
        ("on tap", 5, "tap"),
    ];
    for (id, (needle, offset, expected)) in cases.iter().enumerate() {
        let (line, character) = position_of(app, needle);
        let result = request_result(
            &mut conn,
            id as u64 + 2,
            "textDocument/completion",
            serde_json::json!({
                "textDocument": { "uri": uri },
                "position": { "line": line, "character": character + offset }
            }),
        );
        let text = serde_json::to_string(&result).unwrap_or_default();
        assert!(
            text.contains(&format!("\"label\":\"{expected}\"")),
            "UI completion missing {expected:?}: {text}"
        );
    }

    let _ = child.kill();
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn route_arm_completion_uses_qualified_state_variants() {
    let app = "state Direction:\n    North\n    South\n\nderive number(direction: Direction) -> Int:\n    route direction:\n        Direction.North: 1\n        Direction.South: 2\n";
    let base = feature_workspace("route-completion", app);
    let (mut child, mut conn) = spawn_server();
    initialize_workspace(&mut conn, &base);
    let uri = file_uri(&app_main_path(&base));
    open_document(&mut conn, &uri, app, 1);
    let (line, character) = position_of(app, "Direction.South: 2");
    let result = request_result(
        &mut conn,
        2,
        "textDocument/completion",
        serde_json::json!({
            "textDocument": { "uri": uri },
            "position": { "line": line, "character": character }
        }),
    );
    let text = serde_json::to_string(&result).unwrap_or_default();
    for label in ["Direction.North", "Direction.South", "otherwise"] {
        assert!(
            text.contains(&format!("\"label\":\"{label}\"")),
            "route completion missing {label:?}: {text}"
        );
    }
    let _ = child.kill();
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn import_path_completion_lists_indexed_packages() {
    let app = "import \n\nshift main():\n    print(\"hi\")\n";
    let base = feature_workspace("imports", app);
    let (mut child, mut conn) = spawn_server();
    initialize_workspace(&mut conn, &base);
    poll_workspace_symbol(&mut conn, "doub", |result| {
        result_mentions(result, "double")
    });
    let uri = file_uri(&app_main_path(&base));
    open_document(&mut conn, &uri, app, 1);
    let result = request_result(
        &mut conn,
        8,
        "textDocument/completion",
        serde_json::json!({
            "textDocument": { "uri": uri },
            // Right after `import `.
            "position": { "line": 0, "character": 7 }
        }),
    );
    let text = serde_json::to_string(&result).unwrap_or_default();
    assert!(
        text.contains("mathkit"),
        "import completion missing the indexed package: {text}"
    );
    let _ = child.kill();
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn signature_help_resolves_a_cross_file_call_and_active_parameter() {
    let app =
        "import mathkit\n\nshift main():\n    let n: Int <- combine(1, 2)\n    print(\"{n}\")\n";
    let base = feature_workspace("signature", app);
    let (mut child, mut conn) = spawn_server();
    initialize_workspace(&mut conn, &base);
    poll_workspace_symbol(&mut conn, "comb", |result| {
        result_mentions(result, "combine")
    });
    let uri = file_uri(&app_main_path(&base));
    open_document(&mut conn, &uri, app, 1);
    let (line, character) = position_of(app, "combine(1,");
    let result = request_result(
        &mut conn,
        3,
        "textDocument/signatureHelp",
        serde_json::json!({
            "textDocument": { "uri": uri },
            // Right after the comma: the second parameter is active.
            "position": { "line": line, "character": character + "combine(1,".len() as u32 }
        }),
    );
    assert_eq!(
        result.pointer("/signatures/0/label"),
        Some(&serde_json::json!(
            "combine(first: Int, second: Int) -> Int"
        )),
        "signature label: {result}"
    );
    assert_eq!(
        result.get("activeParameter"),
        Some(&serde_json::json!(1)),
        "active parameter: {result}"
    );
    let _ = child.kill();
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn references_on_imported_symbol_span_both_files() {
    let app = "import mathkit\n\nshift main():\n    let n: Int <- double(2)\n    print(\"{n}\")\n";
    let base = feature_workspace("references", app);
    let (mut child, mut conn) = spawn_server();
    initialize_workspace(&mut conn, &base);
    poll_workspace_symbol(&mut conn, "doub", |result| {
        result_mentions(result, "double")
    });
    let uri = file_uri(&app_main_path(&base));
    open_document(&mut conn, &uri, app, 1);
    let (line, character) = position_of(app, "double");
    let references = |conn: &mut Conn, id: u64, include_declaration: bool| {
        request_result(
            conn,
            id,
            "textDocument/references",
            serde_json::json!({
                "textDocument": { "uri": uri },
                "position": { "line": line, "character": character },
                "context": { "includeDeclaration": include_declaration }
            }),
        )
    };
    let result = references(&mut conn, 4, true);
    let locations = result.as_array().cloned().unwrap_or_default();
    assert_eq!(
        locations.len(),
        2,
        "expected declaration + use, got: {result}"
    );
    let uris: Vec<String> = locations
        .iter()
        .filter_map(|location| {
            location
                .get("uri")
                .and_then(|u| u.as_str())
                .map(str::to_string)
        })
        .collect();
    assert!(
        uris.iter().any(|u| u.contains("mathkit")),
        "declaration file missing: {result}"
    );
    assert!(
        uris.iter().any(|u| u.contains("apps")),
        "importing file missing: {result}"
    );
    // Without the declaration only the importing file remains.
    let result = references(&mut conn, 5, false);
    let text = serde_json::to_string(&result).unwrap_or_default();
    assert!(
        !text.contains("mathkit"),
        "declaration reported despite includeDeclaration=false: {text}"
    );
    assert!(text.contains("apps"), "use lost: {text}");
    let _ = child.kill();
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn rename_of_imported_symbol_touches_both_files() {
    let app = "import mathkit\n\nshift main():\n    let n: Int <- double(2)\n    print(\"{n}\")\n";
    let base = feature_workspace("rename", app);
    let (mut child, mut conn) = spawn_server();
    initialize_workspace(&mut conn, &base);
    poll_workspace_symbol(&mut conn, "doub", |result| {
        result_mentions(result, "double")
    });
    let uri = file_uri(&app_main_path(&base));
    open_document(&mut conn, &uri, app, 1);
    let (line, character) = position_of(app, "double");
    let position = serde_json::json!({ "line": line, "character": character });
    let prepared = request_result(
        &mut conn,
        6,
        "textDocument/prepareRename",
        serde_json::json!({ "textDocument": { "uri": uri }, "position": position }),
    );
    assert!(
        prepared.get("start").is_some() && prepared.get("end").is_some(),
        "prepareRename did not validate the word: {prepared}"
    );
    let result = request_result(
        &mut conn,
        7,
        "textDocument/rename",
        serde_json::json!({
            "textDocument": { "uri": uri },
            "position": position,
            "newName": "twice"
        }),
    );
    let changes = result
        .get("changes")
        .cloned()
        .unwrap_or(serde_json::Value::Null);
    let text = serde_json::to_string(&changes).unwrap_or_default();
    assert!(
        text.contains("mathkit") && text.contains("apps"),
        "rename did not touch both files: {text}"
    );
    assert!(
        text.matches("\"newText\":\"twice\"").count() >= 2,
        "rename edits missing: {text}"
    );
    let _ = child.kill();
    let _ = std::fs::remove_dir_all(&base);
}

// ── Shell infrastructure: incremental sync, save, lifecycle ────────────────

fn initialize(conn: &mut Conn) {
    conn.send(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"processId":null,"capabilities":{}}}"#);
    let init = conn.recv_response(1);
    assert!(init.get("error").is_none(), "initialize failed: {init}");
    conn.send(r#"{"jsonrpc":"2.0","method":"initialized","params":{}}"#);
}

fn next_publish_diagnostics(conn: &mut Conn) -> serde_json::Value {
    for _ in 0..50 {
        let msg = conn.recv();
        if msg.get("method") == Some(&serde_json::json!("textDocument/publishDiagnostics")) {
            return msg
                .get("params")
                .cloned()
                .unwrap_or(serde_json::Value::Null);
        }
    }
    panic!("no publishDiagnostics received");
}

fn wait_for_exit(child: &mut std::process::Child) -> std::process::ExitStatus {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(status) = child.try_wait().expect("try_wait") {
            return status;
        }
        assert!(std::time::Instant::now() < deadline, "server did not exit");
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// Two ranged changes in ONE `didChange` are applied in order: after them the
/// call site hovers the renamed `add2` signature.
#[test]
fn incremental_did_change_applies_ranged_edits() {
    let (mut child, mut conn) = spawn_server();
    initialize(&mut conn);
    let src =
        "derive add(a: Int, b: Int) -> Int:\n    a + b\n\nshift main():\n    println(add(1, 2))\n";
    conn.send(
        &serde_json::json!({"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":URI,"languageId":"noctivue","version":1,"text":src}}})
            .to_string(),
    );
    conn.send(
        &serde_json::json!({"jsonrpc":"2.0","method":"textDocument/didChange","params":{
            "textDocument":{"uri":URI,"version":2},
            "contentChanges":[
                {"range":{"start":{"line":0,"character":7},"end":{"line":0,"character":10}},"text":"add2"},
                {"range":{"start":{"line":4,"character":12},"end":{"line":4,"character":15}},"text":"add2"}
            ]
        }})
        .to_string(),
    );
    conn.send(
        &serde_json::json!({"jsonrpc":"2.0","id":2,"method":"textDocument/hover","params":{"textDocument":{"uri":URI},"position":{"line":4,"character":13}}})
            .to_string(),
    );
    let hover = conn.recv_response(2);
    let text = serde_json::to_string(hover.get("result").unwrap_or(&serde_json::Value::Null))
        .expect("serialize result");
    assert!(
        text.contains("derive add2(a: Int, b: Int) -> Int"),
        "ranged edits were not applied in order: {text}"
    );
    let _ = child.kill();
}

/// `didSave` re-runs analysis against the world on disk: breaking a `path:`
/// dependency without touching the open document still refreshes its
/// diagnostics (the cached result is not trusted across saves).
#[test]
fn did_save_reanalyzes_after_on_disk_dependency_change() {
    let base = std::env::temp_dir().join(format!("noct-lsp-save-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let dep_lib = base.join("libs").join("dep").join("lib");
    std::fs::create_dir_all(&dep_lib).expect("dep lib");
    let app_lib = base.join("app").join("lib");
    std::fs::create_dir_all(&app_lib).expect("app lib");
    let dep_main = dep_lib.join("main.nv");
    std::fs::write(&dep_main, "derive helper() -> Int:\n    7\n").expect("dep");
    std::fs::write(
        base.join("app").join("nestpkg.nvpm"),
        "package:\n    name: app\n    version: 0.1.0\n\ndependencies:\n    dep:\n        version: =0.1.0\n        path: ../libs/dep\n",
    )
    .expect("manifest");
    let main_path = app_lib.join("main.nv");
    let src = "import dep\n\nshift main():\n    let n: Int <- helper()\n    print(\"{n}\")\n";
    std::fs::write(&main_path, src).expect("main");
    let uri = file_uri(&main_path);

    let (mut child, mut conn) = spawn_server();
    initialize(&mut conn);
    conn.send(
        &serde_json::json!({"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":uri,"languageId":"noctivue","version":1,"text":src}}})
            .to_string(),
    );
    let before = next_publish_diagnostics(&mut conn);
    assert_eq!(before.get("version"), Some(&serde_json::json!(1)));
    let before_count = before
        .get("diagnostics")
        .and_then(|diagnostics| diagnostics.as_array())
        .map_or(0, Vec::len);

    // `helper` disappears from the dependency on disk; the open document is
    // untouched, so only a save-triggered re-analysis can notice.
    std::fs::write(&dep_main, "derive other() -> Int:\n    7\n").expect("rewrite dep");
    conn.send(
        &serde_json::json!({"jsonrpc":"2.0","method":"textDocument/didSave","params":{"textDocument":{"uri":uri}}})
            .to_string(),
    );
    let after = next_publish_diagnostics(&mut conn);
    assert_eq!(after.get("version"), Some(&serde_json::json!(1)));
    let after_diagnostics = after
        .get("diagnostics")
        .and_then(|diagnostics| diagnostics.as_array())
        .cloned()
        .unwrap_or_default();
    assert!(
        after_diagnostics.len() > before_count,
        "didSave did not refresh diagnostics: before={before} after={after}"
    );
    assert!(
        serde_json::to_string(&after_diagnostics).is_ok_and(|text| text.contains("helper")),
        "didSave diagnostics do not mention the vanished symbol: {after}"
    );
    let _ = child.kill();
    let _ = std::fs::remove_dir_all(&base);
}

/// After `shutdown` a request is answered with InvalidRequest (-32600) and
/// `exit` terminates the process with code 0.
#[test]
fn shutdown_then_request_is_invalid_and_exit_terminates() {
    let (mut child, mut conn) = spawn_server();
    initialize(&mut conn);
    conn.send(r#"{"jsonrpc":"2.0","id":2,"method":"shutdown","params":null}"#);
    let shutdown = conn.recv_response(2);
    assert!(
        shutdown.get("error").is_none(),
        "shutdown failed: {shutdown}"
    );
    assert_eq!(shutdown.get("result"), Some(&serde_json::Value::Null));

    conn.send(
        &serde_json::json!({"jsonrpc":"2.0","id":3,"method":"textDocument/hover","params":{"textDocument":{"uri":URI},"position":{"line":0,"character":0}}})
            .to_string(),
    );
    let after = conn.recv_response(3);
    assert_eq!(
        after.pointer("/error/code"),
        Some(&serde_json::json!(-32600)),
        "expected InvalidRequest after shutdown: {after}"
    );

    conn.send(r#"{"jsonrpc":"2.0","method":"exit","params":null}"#);
    let status = wait_for_exit(&mut child);
    assert_eq!(status.code(), Some(0), "exit after shutdown must be 0");
}

/// `exit` without a preceding `shutdown` terminates with a non-zero code.
#[test]
fn exit_without_shutdown_is_nonzero() {
    let (mut child, mut conn) = spawn_server();
    initialize(&mut conn);
    conn.send(r#"{"jsonrpc":"2.0","method":"exit","params":null}"#);
    let status = wait_for_exit(&mut child);
    assert_ne!(
        status.code(),
        Some(0),
        "exit without shutdown must be non-zero"
    );
}

// ── Configuration, dynamic registration and pull diagnostics ───────────────

const BROKEN_SRC: &str =
    "derive add(a: Int, b: Int) -> Int:\n    a + missing\n\nshift main():\n    println(add(1, 2))\n";

/// `initialize` with explicit client capabilities, then `initialized`.
/// Returns what the server advertised.
fn initialize_with_capabilities(
    conn: &mut Conn,
    capabilities: serde_json::Value,
) -> serde_json::Value {
    conn.send(
        &serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "processId": null, "capabilities": capabilities }
        })
        .to_string(),
    );
    let init = conn.recv_response(1);
    assert!(init.get("error").is_none(), "initialize failed: {init}");
    conn.send(r#"{"jsonrpc":"2.0","method":"initialized","params":{}}"#);
    init.pointer("/result/capabilities")
        .cloned()
        .unwrap_or_default()
}

fn open_document(conn: &mut Conn, uri: &str, text: &str, version: i64) {
    conn.send(
        &serde_json::json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": uri,
                    "languageId": "noctivue",
                    "version": version,
                    "text": text
                }
            }
        })
        .to_string(),
    );
}

fn change_document(conn: &mut Conn, uri: &str, text: &str, version: i64) {
    conn.send(
        &serde_json::json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didChange",
            "params": {
                "textDocument": { "uri": uri, "version": version },
                "contentChanges": [{ "text": text }]
            }
        })
        .to_string(),
    );
}

/// Read messages until the server's request for `method` arrives, answer it
/// with `result`, and return the request's params.
fn answer_server_request(
    conn: &mut Conn,
    method: &str,
    result: serde_json::Value,
) -> serde_json::Value {
    for _ in 0..100 {
        let msg = conn.recv();
        let is_request = msg.get("id").is_some() && msg.get("method").is_some();
        if is_request && msg.get("method") == Some(&serde_json::json!(method)) {
            let id = msg.get("id").cloned().unwrap_or(serde_json::Value::Null);
            conn.send(
                &serde_json::json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string(),
            );
            return msg
                .get("params")
                .cloned()
                .unwrap_or(serde_json::Value::Null);
        }
    }
    panic!("server never sent a {method} request");
}

/// Read until the response to `id`, returning it plus every message seen
/// before it (notifications and server-initiated requests).
fn recv_until_response(conn: &mut Conn, id: u64) -> (serde_json::Value, Vec<serde_json::Value>) {
    let mut seen = Vec::new();
    for _ in 0..200 {
        let msg = conn.recv();
        if msg.get("method").is_none() && msg.get("id") == Some(&serde_json::json!(id)) {
            return (msg, seen);
        }
        seen.push(msg);
    }
    panic!("no response {id} after 200 messages");
}

#[test]
fn pull_diagnostics_match_the_compiler_for_a_broken_document() {
    let (mut child, mut conn) = spawn_server();
    let capabilities = initialize_with_capabilities(
        &mut conn,
        serde_json::json!({
            "workspace": { "configuration": true },
            "textDocument": { "diagnostic": {} }
        }),
    );
    assert!(
        capabilities.get("diagnosticProvider").is_some(),
        "pull-capable client did not get diagnosticProvider: {capabilities}"
    );
    // `initialized` triggers the settings pull for the "noctivue" section.
    let configuration = answer_server_request(
        &mut conn,
        "workspace/configuration",
        serde_json::json!([{}]),
    );
    assert_eq!(
        configuration.pointer("/items/0/section"),
        Some(&serde_json::json!("noctivue")),
        "configuration request did not ask for the noctivue section: {configuration}"
    );

    let uri = "file:///c%3A/tmp/pull.nv";
    open_document(&mut conn, uri, BROKEN_SRC, 1);
    conn.send(
        &serde_json::json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/diagnostic",
            "params": { "textDocument": { "uri": uri } }
        })
        .to_string(),
    );
    let response = conn.recv_response(2);
    let report = response.get("result").cloned().unwrap_or_default();
    assert_eq!(
        report.get("kind"),
        Some(&serde_json::json!("full")),
        "not a full report: {report}"
    );
    assert_eq!(
        report.get("resultId"),
        Some(&serde_json::json!("1")),
        "resultId must be the document version: {report}"
    );

    // The items must be exactly what the compiler reports for the same text
    // at the same path (the URI the server was given).
    let expected = compiler::analysis::analyze_file_with_roots("c:/tmp/pull.nv", BROKEN_SRC, &[]);
    let mut expected: Vec<String> = expected
        .diagnostics
        .iter()
        .map(|diagnostic| diagnostic.message.clone())
        .collect();
    let mut actual: Vec<String> = report
        .get("items")
        .and_then(|items| items.as_array())
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    item.get("message")
                        .and_then(|message| message.as_str())
                        .map(str::to_string)
                })
                .collect()
        })
        .unwrap_or_default();
    assert!(
        !expected.is_empty(),
        "the broken source produced no compiler diagnostics"
    );
    expected.sort();
    actual.sort();
    assert_eq!(
        actual, expected,
        "pull report does not match the compiler: {report}"
    );
    let _ = child.kill();
}

#[test]
fn workspace_diagnostic_reports_open_documents_and_honors_partial_result_token() {
    let (mut child, mut conn) = spawn_server();
    initialize_with_capabilities(
        &mut conn,
        serde_json::json!({ "textDocument": { "diagnostic": {} } }),
    );
    let broken_uri = "file:///c%3A/tmp/ws-broken.nv";
    let clean_uri = "file:///c%3A/tmp/ws-clean.nv";
    open_document(&mut conn, broken_uri, BROKEN_SRC, 3);
    open_document(
        &mut conn,
        clean_uri,
        "derive ok() -> Int:\n    1\n\nshift main():\n    let n: Int <- ok()\n    print(\"{n}\")\n",
        1,
    );

    conn.send(
        &serde_json::json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "workspace/diagnostic",
            "params": { "previousResultIds": [] }
        })
        .to_string(),
    );
    let response = conn.recv_response(2);
    let items = response
        .pointer("/result/items")
        .and_then(|items| items.as_array())
        .cloned()
        .unwrap_or_default();
    assert_eq!(items.len(), 2, "one report per open document: {response}");
    let uris: Vec<&str> = items
        .iter()
        .filter_map(|item| item.get("uri").and_then(|uri| uri.as_str()))
        .collect();
    assert!(
        uris.contains(&broken_uri) && uris.contains(&clean_uri),
        "missing documents: {response}"
    );
    assert!(
        items
            .iter()
            .all(|item| item.get("kind") == Some(&serde_json::json!("full"))),
        "workspace reports must be full: {response}"
    );
    let broken = items
        .iter()
        .find(|item| item.get("uri") == Some(&serde_json::json!(broken_uri)))
        .expect("broken document report");
    assert_eq!(broken.get("version"), Some(&serde_json::json!(3)));
    assert_eq!(broken.get("resultId"), Some(&serde_json::json!("3")));
    assert!(
        broken
            .get("items")
            .and_then(|items| items.as_array())
            .is_some_and(|items| !items.is_empty()),
        "broken document reported no diagnostics: {broken}"
    );
    let clean = items
        .iter()
        .find(|item| item.get("uri") == Some(&serde_json::json!(clean_uri)))
        .expect("clean document report");
    assert_eq!(
        clean
            .get("items")
            .and_then(|items| items.as_array())
            .map(Vec::len),
        Some(0),
        "clean document has diagnostics: {clean}"
    );

    // With a partialResultToken the reports stream as $/progress and the
    // final response carries only the remainder (nothing here).
    conn.send(
        &serde_json::json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "workspace/diagnostic",
            "params": { "previousResultIds": [], "partialResultToken": "partial-1" }
        })
        .to_string(),
    );
    let (response, seen) = recv_until_response(&mut conn, 3);
    assert_eq!(
        response
            .pointer("/result/items")
            .and_then(|items| items.as_array())
            .map(Vec::len),
        Some(0),
        "final report must only carry the remaining items: {response}"
    );
    let batch = seen
        .iter()
        .find(|msg| {
            msg.get("method") == Some(&serde_json::json!("$/progress"))
                && msg.pointer("/params/token") == Some(&serde_json::json!("partial-1"))
        })
        .unwrap_or_else(|| panic!("no $/progress batch for the partial token: {seen:?}"));
    assert_eq!(
        batch
            .pointer("/params/value/items")
            .and_then(|items| items.as_array())
            .map(Vec::len),
        Some(2),
        "partial batch should carry every report: {batch}"
    );
    let _ = child.kill();
}

#[test]
fn watched_files_are_dynamically_registered_only_when_supported() {
    let (mut child, mut conn) = spawn_server();
    initialize_with_capabilities(
        &mut conn,
        serde_json::json!({
            "workspace": { "didChangeWatchedFiles": { "dynamicRegistration": true } }
        }),
    );
    let params = answer_server_request(
        &mut conn,
        "client/registerCapability",
        serde_json::Value::Null,
    );
    let registrations = params
        .get("registrations")
        .and_then(|registrations| registrations.as_array())
        .cloned()
        .unwrap_or_default();
    assert_eq!(
        registrations.len(),
        1,
        "one registration expected: {params}"
    );
    let registration = &registrations[0];
    assert_eq!(
        registration.get("method"),
        Some(&serde_json::json!("workspace/didChangeWatchedFiles"))
    );
    let patterns: Vec<&str> = registration
        .pointer("/registerOptions/watchers")
        .and_then(|watchers| watchers.as_array())
        .map(|watchers| {
            watchers
                .iter()
                .filter_map(|watcher| watcher.get("globPattern").and_then(|glob| glob.as_str()))
                .collect()
        })
        .unwrap_or_default();
    assert_eq!(
        patterns,
        vec![
            "**/*.nv",
            "**/*.nvpm",
            "**/nestpkg.lock",
            "**/nestpkg.workspace"
        ],
        "registered watchers drifted: {params}"
    );

    // The loop stays responsive after the registration response.
    conn.send(r#"{"jsonrpc":"2.0","id":2,"method":"workspace/symbol","params":{"query":"x"}}"#);
    let response = conn.recv_response(2);
    assert!(
        response.get("error").is_none(),
        "server did not stay responsive: {response}"
    );

    // A client without the capability gets no registration request.
    let (mut child2, mut conn2) = spawn_server();
    initialize_with_capabilities(&mut conn2, serde_json::json!({}));
    conn2.send(r#"{"jsonrpc":"2.0","id":9,"method":"workspace/symbol","params":{"query":"x"}}"#);
    let (response, seen) = recv_until_response(&mut conn2, 9);
    assert!(response.get("error").is_none());
    assert!(
        seen.iter()
            .all(|msg| msg.get("method") != Some(&serde_json::json!("client/registerCapability"))),
        "registered watched files without client support: {seen:?}"
    );
    let _ = child.kill();
    let _ = child2.kill();
}

#[test]
fn configuration_is_pulled_and_applied_from_the_client() {
    let (mut child, mut conn) = spawn_server();
    initialize_with_capabilities(
        &mut conn,
        serde_json::json!({
            "workspace": { "configuration": true },
            "textDocument": { "diagnostic": {} }
        }),
    );
    answer_server_request(
        &mut conn,
        "workspace/configuration",
        serde_json::json!([{}]),
    );

    let uri = "file:///c%3A/tmp/configured.nv";
    open_document(&mut conn, uri, BROKEN_SRC, 1);

    // Baseline: workspace diagnostics are on by default.
    conn.send(
        &serde_json::json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "workspace/diagnostic",
            "params": { "previousResultIds": [] }
        })
        .to_string(),
    );
    let response = conn.recv_response(2);
    assert_eq!(
        response
            .pointer("/result/items")
            .and_then(|items| items.as_array())
            .map(Vec::len),
        Some(1),
        "baseline workspace report missing: {response}"
    );

    // A configuration change makes the server pull the section again.
    conn.send(
        &serde_json::json!({
            "jsonrpc": "2.0",
            "method": "workspace/didChangeConfiguration",
            "params": { "settings": {} }
        })
        .to_string(),
    );
    answer_server_request(
        &mut conn,
        "workspace/configuration",
        serde_json::json!([{ "workspaceDiagnostics": false, "workspaceMaxFiles": 7 }]),
    );

    conn.send(
        &serde_json::json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "workspace/diagnostic",
            "params": { "previousResultIds": [] }
        })
        .to_string(),
    );
    let response = conn.recv_response(3);
    assert_eq!(
        response
            .pointer("/result/items")
            .and_then(|items| items.as_array())
            .map(Vec::len),
        Some(0),
        "workspaceDiagnostics=false was not applied: {response}"
    );
    let _ = child.kill();
}

// ── Concurrency, cancellation and superseded analysis ─────────────────────

fn hover(conn: &mut Conn, id: u64, uri: &str, line: u32, character: u32) {
    conn.send(
        &serde_json::json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "textDocument/hover",
            "params": {
                "textDocument": { "uri": uri },
                "position": { "line": line, "character": character }
            }
        })
        .to_string(),
    );
}

fn cancel(conn: &mut Conn, id: serde_json::Value) {
    conn.send(
        &serde_json::json!({
            "jsonrpc": "2.0",
            "method": "$/cancelRequest",
            "params": { "id": id }
        })
        .to_string(),
    );
}

/// (a) A burst of analysis requests interleaved with a `didChange` is
/// answered exactly once per id, with a result or an error - never silence,
/// never a duplicate. The last hover sees the newest text.
#[test]
fn concurrent_requests_interleaved_with_change_answer_each_id_once() {
    let (mut child, mut conn) = spawn_server();
    initialize(&mut conn);
    open_document(&mut conn, URI, SRC, 1);

    let td = serde_json::json!({ "uri": URI });
    let pos = serde_json::json!({ "line": 5, "character": 12 });
    let range = serde_json::json!({
        "start": { "line": 0, "character": 0 },
        "end": { "line": 6, "character": 0 }
    });
    let requests: Vec<(&str, serde_json::Value)> = vec![
        (
            "textDocument/hover",
            serde_json::json!({ "textDocument": td, "position": pos }),
        ),
        (
            "textDocument/documentSymbol",
            serde_json::json!({ "textDocument": td }),
        ),
        (
            "textDocument/completion",
            serde_json::json!({ "textDocument": td, "position": pos }),
        ),
        (
            "textDocument/semanticTokens/full",
            serde_json::json!({ "textDocument": td }),
        ),
        (
            "textDocument/formatting",
            serde_json::json!({
                "textDocument": td,
                "options": { "tabSize": 4, "insertSpaces": true }
            }),
        ),
        (
            "textDocument/references",
            serde_json::json!({
                "textDocument": td,
                "position": pos,
                "context": { "includeDeclaration": true }
            }),
        ),
        (
            "textDocument/definition",
            serde_json::json!({ "textDocument": td, "position": pos }),
        ),
        (
            "textDocument/codeAction",
            serde_json::json!({
                "textDocument": td,
                "range": range,
                "context": { "diagnostics": [] }
            }),
        ),
    ];

    let mut ids: Vec<u64> = Vec::new();
    for (i, (method, params)) in requests.iter().enumerate() {
        let id = 100 + i as u64;
        ids.push(id);
        conn.send(
            &serde_json::json!({
                "jsonrpc": "2.0", "id": id, "method": method, "params": params
            })
            .to_string(),
        );
    }
    // Interleaved change: the loop applies it while the workers above run.
    change_document(&mut conn, URI, &SRC.replace("add", "add2"), 2);
    for (i, (method, params)) in requests.iter().enumerate() {
        let id = 200 + i as u64;
        ids.push(id);
        conn.send(
            &serde_json::json!({
                "jsonrpc": "2.0", "id": id, "method": method, "params": params
            })
            .to_string(),
        );
    }

    let mut seen: std::collections::HashMap<u64, usize> = std::collections::HashMap::new();
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while seen.len() < ids.len() {
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for responses: {seen:?}"
        );
        let msg = conn.recv();
        let Some(id) = msg.get("id").and_then(|id| id.as_u64()) else {
            continue;
        };
        if !ids.contains(&id) {
            continue;
        }
        assert!(
            msg.get("result").is_some() || msg.get("error").is_some(),
            "response without result or error: {msg}"
        );
        *seen.entry(id).or_default() += 1;
    }
    for id in &ids {
        assert_eq!(
            seen.get(id),
            Some(&1),
            "id {id} was not answered exactly once: {seen:?}"
        );
    }

    // Nothing may arrive twice afterwards either (checked while waiting for
    // the final hover).
    hover(&mut conn, 300, URI, 5, 12);
    let (response, trailing) = recv_until_response(&mut conn, 300);
    assert!(
        trailing.iter().all(|msg| {
            msg.get("id")
                .and_then(|id| id.as_u64())
                .is_none_or(|id| !ids.contains(&id))
        }),
        "duplicate response after all ids were answered: {trailing:?}"
    );
    let result = serde_json::to_string(response.get("result").unwrap_or(&serde_json::Value::Null))
        .unwrap_or_default();
    assert!(
        result.contains("derive add2(a: Int, b: Int) -> Int"),
        "hover after the change is stale: {result}"
    );
    let _ = child.kill();
}

/// (b) A request cancelled while it runs answers exactly once: either
/// `RequestCanceled` (-32800) or a valid result if it raced to completion.
/// A later request proves the loop kept serving.
#[test]
fn cancelled_request_answers_exactly_once() {
    let (mut child, mut conn) = spawn_server();
    initialize(&mut conn);
    // Big enough that the analysis is still running when the cancel lands.
    let mut big = String::new();
    for i in 0..800 {
        big.push_str(&format!("derive f{i}(a: Int) -> Int:\n    a + {i}\n\n"));
    }
    big.push_str("shift main():\n    let n: Int <- f0(1)\n    print(\"{n}\")\n");
    open_document(&mut conn, URI, &big, 1);

    hover(&mut conn, 50, URI, 1600, 12);
    cancel(&mut conn, serde_json::json!(50));
    hover(&mut conn, 51, URI, 1600, 12);

    let mut responses: std::collections::HashMap<u64, Vec<serde_json::Value>> =
        std::collections::HashMap::new();
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !(responses.contains_key(&50) && responses.contains_key(&51)) {
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for responses: {responses:?}"
        );
        let msg = conn.recv();
        let Some(id) = msg.get("id").and_then(|id| id.as_u64()) else {
            continue;
        };
        if id == 50 || id == 51 {
            responses.entry(id).or_default().push(msg);
        }
    }
    let cancelled = &responses[&50];
    assert_eq!(
        cancelled.len(),
        1,
        "cancelled request answered {cancelled:?}"
    );
    if let Some(error) = cancelled[0].get("error") {
        assert_eq!(
            error.get("code"),
            Some(&serde_json::json!(-32800)),
            "unexpected cancellation error: {}",
            cancelled[0]
        );
    } else {
        assert!(
            cancelled[0].get("result").is_some(),
            "cancelled request answered neither result nor error: {}",
            cancelled[0]
        );
    }
    let follow_up = &responses[&51];
    assert_eq!(follow_up.len(), 1, "follow-up answered {follow_up:?}");
    assert!(
        follow_up[0].get("error").is_none(),
        "follow-up failed: {}",
        follow_up[0]
    );
    let _ = child.kill();
}

/// (c) Rapid changes supersede in-flight analyses: publishes are ordered and
/// the last one is the newest version (the generation guard drops stale
/// results before they can be sent).
#[test]
fn rapid_changes_publish_only_the_newest_version() {
    let (mut child, mut conn) = spawn_server();
    initialize(&mut conn);
    open_document(&mut conn, URI, SRC, 1);
    change_document(&mut conn, URI, &SRC.replace("add", "add2"), 2);
    change_document(&mut conn, URI, &SRC.replace("add", "add3"), 3);

    let mut versions: Vec<i64> = Vec::new();
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        assert!(
            std::time::Instant::now() < deadline,
            "no diagnostics for the newest version: {versions:?}"
        );
        let msg = conn.recv();
        if msg.get("method") != Some(&serde_json::json!("textDocument/publishDiagnostics")) {
            continue;
        }
        let version = msg
            .pointer("/params/version")
            .and_then(|version| version.as_i64())
            .expect("publishDiagnostics without a version");
        versions.push(version);
        if version == 3 {
            break;
        }
    }
    assert!(
        versions.windows(2).all(|pair| pair[0] < pair[1]),
        "diagnostics published out of order: {versions:?}"
    );
    assert_eq!(versions.last(), Some(&3));
    let _ = child.kill();
}

/// (d) `$/cancelRequest` for an id the server does not know is ignored.
#[test]
fn cancel_for_unknown_id_is_ignored() {
    let (mut child, mut conn) = spawn_server();
    initialize(&mut conn);
    cancel(&mut conn, serde_json::json!(424242));
    cancel(&mut conn, serde_json::json!("never-sent"));
    hover(&mut conn, 60, URI, 0, 0);
    let response = conn.recv_response(60);
    assert!(
        response.get("error").is_none(),
        "unknown cancel broke the next request: {response}"
    );
    let _ = child.kill();
}

// -- Structural editor features (formatting, folds, selection, highlight,
//    semantic-token delta) -------------------------------------------------

fn request(conn: &mut Conn, id: u64, method: &str, params: serde_json::Value) {
    conn.send(
        &serde_json::json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params
        })
        .to_string(),
    );
}

fn result_of(response: &serde_json::Value) -> serde_json::Value {
    response
        .get("result")
        .cloned()
        .unwrap_or(serde_json::Value::Null)
}

fn format_options() -> serde_json::Value {
    serde_json::json!({ "tabSize": 4, "insertSpaces": true })
}

#[test]
fn formatting_returns_edits_for_unformatted_input_and_null_when_refused() {
    let (mut child, mut conn) = spawn_server();
    initialize(&mut conn);
    let uri = "file:///c%3A/tmp/formatting.nv";
    // Parseable but unformatted: dense spacing and extra blank lines.
    open_document(
        &mut conn,
        uri,
        "derive add(a: Int, b: Int) -> Int:\n    a+b\n\n\n",
        1,
    );
    request(
        &mut conn,
        2,
        "textDocument/formatting",
        serde_json::json!({ "textDocument": { "uri": uri }, "options": format_options() }),
    );
    let response = conn.recv_response(2);
    let edits = result_of(&response).as_array().cloned().unwrap_or_default();
    assert_eq!(
        edits.len(),
        1,
        "expected one full-document edit: {response}"
    );
    assert_eq!(
        edits[0].pointer("/range/start"),
        Some(&serde_json::json!({ "line": 0, "character": 0 })),
        "edit is not full-document: {response}"
    );
    let new_text = edits[0]
        .get("newText")
        .and_then(|text| text.as_str())
        .unwrap_or("");
    assert!(
        new_text.contains("    a + b"),
        "formatter output missing the padded statement: {new_text:?}"
    );

    // Refused input (tab indentation is a loud `noct fmt` refusal): null,
    // never a partial edit.
    change_document(&mut conn, uri, "derive f():\n\ta\n", 2);
    request(
        &mut conn,
        3,
        "textDocument/formatting",
        serde_json::json!({ "textDocument": { "uri": uri }, "options": format_options() }),
    );
    let response = conn.recv_response(3);
    assert_eq!(
        response.get("result"),
        Some(&serde_json::Value::Null),
        "a refused document must answer null: {response}"
    );
    let _ = child.kill();
}

#[test]
fn on_type_formatting_indents_after_a_colon_block_and_dedents_braces() {
    let (mut child, mut conn) = spawn_server();
    initialize(&mut conn);
    let uri = "file:///c%3A/tmp/on-type.nv";
    open_document(&mut conn, uri, "shift outer():\n    if ready:\n\n", 1);
    // Fresh empty line after `if ready:`: one level deeper than the `if`.
    request(
        &mut conn,
        2,
        "textDocument/onTypeFormatting",
        serde_json::json!({
            "textDocument": { "uri": uri },
            "position": { "line": 2, "character": 0 },
            "ch": "\n",
            "options": format_options()
        }),
    );
    let response = conn.recv_response(2);
    let edits = result_of(&response).as_array().cloned().unwrap_or_default();
    assert_eq!(edits.len(), 1, "expected one indent edit: {response}");
    assert_eq!(
        edits[0].get("newText"),
        Some(&serde_json::json!("        "))
    );
    assert_eq!(
        edits[0].pointer("/range/start"),
        Some(&serde_json::json!({ "line": 2, "character": 0 }))
    );
    assert_eq!(
        edits[0].pointer("/range/end"),
        Some(&serde_json::json!({ "line": 2, "character": 0 }))
    );

    // `}` on an over-indented line dedents to the matching opener (`if`, 4).
    change_document(
        &mut conn,
        uri,
        "shift outer():\n    if ready:\n        run()\n        }\n",
        2,
    );
    request(
        &mut conn,
        3,
        "textDocument/onTypeFormatting",
        serde_json::json!({
            "textDocument": { "uri": uri },
            "position": { "line": 3, "character": 9 },
            "ch": "}",
            "options": format_options()
        }),
    );
    let response = conn.recv_response(3);
    let edits = result_of(&response).as_array().cloned().unwrap_or_default();
    assert_eq!(edits.len(), 1, "expected one dedent edit: {response}");
    assert_eq!(edits[0].get("newText"), Some(&serde_json::json!("    ")));
    assert_eq!(
        edits[0].pointer("/range/start"),
        Some(&serde_json::json!({ "line": 3, "character": 0 }))
    );
    assert_eq!(
        edits[0].pointer("/range/end"),
        Some(&serde_json::json!({ "line": 3, "character": 8 }))
    );
    let _ = child.kill();
}

#[test]
fn folding_ranges_cover_a_function_with_a_nested_if() {
    let (mut child, mut conn) = spawn_server();
    initialize(&mut conn);
    let uri = "file:///c%3A/tmp/folding.nv";
    open_document(
        &mut conn,
        uri,
        "derive outer(x: Int) -> Int:\n    if x > 0:\n        return x\n    return 0\n",
        1,
    );
    request(
        &mut conn,
        2,
        "textDocument/foldingRange",
        serde_json::json!({ "textDocument": { "uri": uri } }),
    );
    let response = conn.recv_response(2);
    let ranges = result_of(&response).as_array().cloned().unwrap_or_default();
    let deepest_end = |start: u64| {
        ranges
            .iter()
            .filter(|range| range.get("startLine") == Some(&serde_json::json!(start)))
            .filter_map(|range| range.get("endLine").and_then(|end| end.as_u64()))
            .max()
    };
    assert!(
        deepest_end(0).is_some_and(|end| end >= 3),
        "no fold for the function body: {ranges:?}"
    );
    assert!(
        deepest_end(1).is_some_and(|end| end >= 2),
        "no fold for the nested if body: {ranges:?}"
    );
    assert!(
        ranges
            .iter()
            .any(|range| range.get("kind") == Some(&serde_json::json!("region"))),
        "AST folds must be regions: {ranges:?}"
    );
    // Deterministic order: sorted by (startLine, endLine).
    let mut sorted = ranges.clone();
    sorted.sort_by_key(|range| {
        (
            range.get("startLine").and_then(|v| v.as_u64()),
            range.get("endLine").and_then(|v| v.as_u64()),
        )
    });
    assert_eq!(ranges, sorted, "folding ranges are not ordered");
    let _ = child.kill();
}

fn position_less_than(a: &serde_json::Value, b: &serde_json::Value) -> bool {
    let key = |p: &serde_json::Value| {
        (
            p.get("line").and_then(|v| v.as_u64()),
            p.get("character").and_then(|v| v.as_u64()),
        )
    };
    key(a) <= key(b)
}

fn range_contains(outer: &serde_json::Value, inner: &serde_json::Value) -> bool {
    position_less_than(&outer["start"], &inner["start"])
        && position_less_than(&inner["end"], &outer["end"])
}

#[test]
fn selection_range_chains_from_a_call_out_to_the_file() {
    let (mut child, mut conn) = spawn_server();
    initialize(&mut conn);
    let uri = "file:///c%3A/tmp/selection.nv";
    let src =
        "derive add(a: Int, b: Int) -> Int:\n    a + b\n\nshift main():\n    println(add(1, 2))\n";
    open_document(&mut conn, uri, src, 1);
    // Inside `add(1, 2)` on the last code line.
    let position = serde_json::json!({ "line": 4, "character": 16 });
    request(
        &mut conn,
        2,
        "textDocument/selectionRange",
        serde_json::json!({ "textDocument": { "uri": uri }, "positions": [position] }),
    );
    let response = conn.recv_response(2);
    let chains = result_of(&response).as_array().cloned().unwrap_or_default();
    assert_eq!(chains.len(), 1, "one chain per position: {response}");
    let mut node = chains[0].clone();
    let innermost = node
        .get("range")
        .cloned()
        .unwrap_or(serde_json::Value::Null);
    assert!(
        range_contains(
            &innermost,
            &serde_json::json!({ "start": position, "end": position })
        ),
        "innermost range does not contain the position: {innermost}"
    );
    let mut depth = 0;
    while let Some(parent) = node.get("parent").cloned() {
        let child = node
            .get("range")
            .cloned()
            .unwrap_or(serde_json::Value::Null);
        let parent_range = parent.get("range").cloned().unwrap_or_default();
        assert!(
            range_contains(&parent_range, &child),
            "parent {parent_range} does not contain child {child}"
        );
        node = parent;
        depth += 1;
    }
    assert!(depth >= 3, "chain too shallow: {depth}");
    assert_eq!(
        node.get("range").and_then(|r| r.get("end")),
        Some(&serde_json::json!({ "line": 5, "character": 0 })),
        "chain must end at the whole file"
    );
    let _ = child.kill();
}

#[test]
fn document_highlight_returns_every_whole_word_occurrence() {
    let (mut child, mut conn) = spawn_server();
    initialize(&mut conn);
    let uri = "file:///c%3A/tmp/highlight.nv";
    open_document(
        &mut conn,
        uri,
        "derive clamp(value: Int) -> Int:\n    let copy: Int <- value\n    value + copy\n",
        1,
    );
    // `value` in `let copy: Int <- value` (line 1, column 22).
    request(
        &mut conn,
        2,
        "textDocument/documentHighlight",
        serde_json::json!({
            "textDocument": { "uri": uri },
            "position": { "line": 1, "character": 22 }
        }),
    );
    let response = conn.recv_response(2);
    let highlights = result_of(&response).as_array().cloned().unwrap_or_default();
    let starts: Vec<(u64, u64)> = highlights
        .iter()
        .filter_map(|highlight| {
            Some((
                highlight.pointer("/range/start/line")?.as_u64()?,
                highlight.pointer("/range/start/character")?.as_u64()?,
            ))
        })
        .collect();
    assert_eq!(
        starts,
        vec![(0, 13), (1, 21), (2, 4)],
        "occurrences drifted: {highlights:?}"
    );
    assert!(
        highlights
            .iter()
            .all(|highlight| highlight.get("kind") == Some(&serde_json::json!(1))),
        "highlights must be kind Text (1): {highlights:?}"
    );
    let _ = child.kill();
}

fn flat_token_data(value: &serde_json::Value) -> Vec<u64> {
    value
        .as_array()
        .map(|items| items.iter().filter_map(|item| item.as_u64()).collect())
        .unwrap_or_default()
}

/// Apply `SemanticTokensEdit`s (offsets in the flattened 5-u32-per-token
/// stream) to a previous token array.
fn apply_semantic_edits(mut data: Vec<u64>, edits: &serde_json::Value) -> Vec<u64> {
    for edit in edits.as_array().cloned().unwrap_or_default() {
        let start = edit.get("start").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        let delete = edit
            .get("deleteCount")
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as usize;
        let inserted = edit.get("data").map(flat_token_data).unwrap_or_default();
        data.splice(start..start + delete, inserted);
    }
    data
}

#[test]
fn semantic_tokens_delta_decodes_to_the_same_array_as_a_full_request() {
    let (mut child, mut conn) = spawn_server();
    initialize(&mut conn);
    let uri = "file:///c%3A/tmp/delta.nv";
    let src =
        "derive add(a: Int, b: Int) -> Int:\n    a + b\n\nshift main():\n    println(add(1, 2))\n";
    open_document(&mut conn, uri, src, 1);
    let text_document = serde_json::json!({ "uri": uri });

    request(
        &mut conn,
        2,
        "textDocument/semanticTokens/full",
        serde_json::json!({ "textDocument": text_document }),
    );
    let full = conn.recv_response(2);
    let result_id = full
        .pointer("/result/resultId")
        .and_then(|id| id.as_str())
        .unwrap_or_else(|| panic!("full result without a result id: {full}"))
        .to_string();
    let before = flat_token_data(
        full.pointer("/result/data")
            .unwrap_or(&serde_json::Value::Null),
    );
    assert!(!before.is_empty(), "no semantic tokens: {full}");

    // A small rename: the token array shifts by one token length.
    change_document(&mut conn, uri, &src.replace("add", "add2"), 2);
    request(
        &mut conn,
        3,
        "textDocument/semanticTokens/full/delta",
        serde_json::json!({ "textDocument": text_document, "previousResultId": result_id }),
    );
    let delta = conn.recv_response(3);
    let edits = delta
        .pointer("/result/edits")
        .unwrap_or_else(|| panic!("expected delta edits for a known base: {delta}"));
    let applied = apply_semantic_edits(before, edits);

    request(
        &mut conn,
        4,
        "textDocument/semanticTokens/full",
        serde_json::json!({ "textDocument": text_document }),
    );
    let full_after = conn.recv_response(4);
    let after = flat_token_data(
        full_after
            .pointer("/result/data")
            .unwrap_or(&serde_json::Value::Null),
    );
    assert_eq!(
        applied, after,
        "delta edits do not decode to the full array"
    );
    let _ = child.kill();
}

// -- Code actions and workspace-wide pull diagnostics -----------------------

/// A compiler error carrying a `suggested_fix` becomes a quickfix whose
/// workspace edit replaces exactly the suggested span.
#[test]
fn code_action_offers_the_compiler_suggested_fix() {
    let (mut child, mut conn) = spawn_server();
    initialize(&mut conn);
    let uri = "file:///c%3A/tmp/quickfix.nv";
    // `countt` is one edit apart from the in-scope `count`: the type checker
    // attaches a suggested fix to the unknown-identifier error.
    let src = "shift main():\n    let count: Int <- 1\n    print(countt)\n";
    open_document(&mut conn, uri, src, 1);
    let (line, character) = position_of(src, "countt");
    let range = serde_json::json!({
        "start": { "line": line, "character": character },
        "end": { "line": line, "character": character + "countt".len() as u32 }
    });
    let result = request_result(
        &mut conn,
        2,
        "textDocument/codeAction",
        serde_json::json!({
            "textDocument": { "uri": uri },
            "range": range,
            "context": { "diagnostics": [] }
        }),
    );
    let actions = result.as_array().cloned().unwrap_or_default();
    let quickfix = actions
        .iter()
        .find(|action| action.get("kind") == Some(&serde_json::json!("quickfix")))
        .unwrap_or_else(|| panic!("no quickfix action: {result}"));
    let changes = quickfix
        .pointer("/edit/changes")
        .and_then(|changes| changes.as_object())
        .unwrap_or_else(|| panic!("quickfix without workspace edit: {quickfix}"));
    let (target, edits) = changes.iter().next().expect("one edited document");
    assert!(target.contains("quickfix.nv"), "edit targets {target}");
    let edits = edits.as_array().cloned().unwrap_or_default();
    assert_eq!(edits.len(), 1, "one replacement edit: {quickfix}");
    assert_eq!(edits[0].get("newText"), Some(&serde_json::json!("count")));
    assert_eq!(
        edits[0].get("range"),
        Some(&range),
        "the edit must replace exactly the misspelled identifier: {quickfix}"
    );
    let _ = child.kill();
}

const LINT_SRC: &str = concat!(
    "state Color:\n",
    "    Red\n",
    "    Green\n",
    "\n",
    "derive describe(c: Color) -> String:\n",
    "    route c:\n",
    "        Red:\n",
    "            \"red\"\n",
    "        otherwise:\n",
    "            \"other\"\n",
);

/// L-001 (a bare route row naming a visible variant) surfaces as a pulled
/// lint warning and as a quickfix replacing the binding with `Color.Red`; the
/// document-wide fix-all is offered too and `context.only` filters it.
#[test]
fn lint_warnings_appear_in_pull_diagnostics_and_code_actions() {
    let (mut child, mut conn) = spawn_server();
    initialize_with_capabilities(
        &mut conn,
        serde_json::json!({ "textDocument": { "diagnostic": {} } }),
    );
    let uri = "file:///c%3A/tmp/lint.nv";
    open_document(&mut conn, uri, LINT_SRC, 1);

    // Pull diagnostics merge the linter's warnings after the compiler's.
    let report = request_result(
        &mut conn,
        2,
        "textDocument/diagnostic",
        serde_json::json!({ "textDocument": { "uri": uri } }),
    );
    let items = report
        .get("items")
        .and_then(|items| items.as_array())
        .cloned()
        .unwrap_or_default();
    let lint = items
        .iter()
        .find(|item| item.get("source") == Some(&serde_json::json!("noctivue-lint")))
        .unwrap_or_else(|| panic!("pull report has no lint warning: {report}"));
    assert_eq!(lint.get("code"), Some(&serde_json::json!("L-001")));
    assert_eq!(
        lint.get("severity"),
        Some(&serde_json::json!(2)),
        "lint findings are warnings: {lint}"
    );

    let (line, character) = position_of(LINT_SRC, "Red:");
    let range = serde_json::json!({
        "start": { "line": line, "character": character },
        "end": { "line": line, "character": character + 3 }
    });
    let params = |only: serde_json::Value| {
        serde_json::json!({
            "textDocument": { "uri": uri },
            "range": range,
            "context": { "diagnostics": [], "only": only }
        })
    };
    let result = request_result(
        &mut conn,
        3,
        "textDocument/codeAction",
        params(serde_json::Value::Null),
    );
    let actions = result.as_array().cloned().unwrap_or_default();
    let lint_quickfix = actions
        .iter()
        .find(|action| {
            action.get("kind") == Some(&serde_json::json!("quickfix"))
                && serde_json::to_string(action).is_ok_and(|text| text.contains("L-001"))
        })
        .unwrap_or_else(|| panic!("no L-001 quickfix: {result}"));
    let changes = lint_quickfix
        .pointer("/edit/changes")
        .and_then(|changes| changes.as_object())
        .unwrap_or_else(|| panic!("lint quickfix without workspace edit: {lint_quickfix}"));
    let (_, edits) = changes.iter().next().expect("one edited document");
    let edits = edits.as_array().cloned().unwrap_or_default();
    assert_eq!(edits.len(), 1, "one replacement edit: {lint_quickfix}");
    assert_eq!(
        edits[0].get("newText"),
        Some(&serde_json::json!("Color.Red"))
    );
    assert_eq!(edits[0].get("range"), Some(&range));

    // The fix-all source action applies every lint autofix of the document.
    let fix_all = actions
        .iter()
        .find(|action| {
            action.get("kind") == Some(&serde_json::json!("source.fixAll.noctivue-lint"))
        })
        .unwrap_or_else(|| panic!("no fix-all action: {result}"));
    assert!(
        fix_all.pointer("/edit/changes").is_some(),
        "fix-all without edits: {fix_all}"
    );

    // `only` filters: asking for the fix-all kind drops the quickfixes.
    let result = request_result(
        &mut conn,
        4,
        "textDocument/codeAction",
        params(serde_json::json!(["source.fixAll.noctivue-lint"])),
    );
    let kinds: Vec<&str> = result
        .as_array()
        .map(|actions| {
            actions
                .iter()
                .filter_map(|action| action.get("kind").and_then(|kind| kind.as_str()))
                .collect()
        })
        .unwrap_or_default();
    assert_eq!(
        kinds,
        vec!["source.fixAll.noctivue-lint"],
        "context.only was not honored: {result}"
    );
    let _ = child.kill();
}

/// `workspace/diagnostic` reaches unopened files through the index: an error
/// in an indexed file that was never opened is streamed as a `$/progress`
/// batch when the client supplies a partial result token.
#[test]
fn workspace_diagnostic_analyzes_unopened_indexed_files_with_progress() {
    let base = indexed_workspace("workspace-diagnostics");
    let mathkit_main = base
        .join("libs")
        .join("mathkit")
        .join("lib")
        .join("main.nv");
    std::fs::write(
        &mathkit_main,
        "derive double(value: Int) -> Int:\n    value + missing\n",
    )
    .expect("write broken mathkit main");
    let (mut child, mut conn) = spawn_server();
    initialize_workspace(&mut conn, &base);
    // The sweep reads the index: wait until it holds the (unopened) file.
    poll_workspace_symbol(&mut conn, "doub", |result| {
        result_mentions(result, "double")
    });

    conn.send(
        &serde_json::json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "workspace/diagnostic",
            "params": { "previousResultIds": [], "partialResultToken": "ws-partial" }
        })
        .to_string(),
    );
    let (response, seen) = recv_until_response(&mut conn, 2);
    assert_eq!(
        response
            .pointer("/result/items")
            .and_then(|items| items.as_array())
            .map(Vec::len),
        Some(0),
        "the final report only carries what was not streamed: {response}"
    );
    let batches: Vec<serde_json::Value> = seen
        .iter()
        .filter(|msg| {
            msg.get("method") == Some(&serde_json::json!("$/progress"))
                && msg.pointer("/params/token") == Some(&serde_json::json!("ws-partial"))
        })
        .cloned()
        .collect();
    assert!(!batches.is_empty(), "no progress batches: {seen:?}");
    let mut found = false;
    for batch in &batches {
        let reports = batch
            .pointer("/params/value/items")
            .and_then(|items| items.as_array())
            .cloned()
            .unwrap_or_default();
        for report in reports {
            let uri = report.get("uri").and_then(|uri| uri.as_str()).unwrap_or("");
            assert!(
                !uri.starts_with("file:////"),
                "workspace diagnostic URI has an empty authority and a double-slash path: {uri}"
            );
            if !(uri.contains("mathkit") && uri.contains("main.nv")) {
                continue;
            }
            let items = report
                .get("items")
                .and_then(|items| items.as_array())
                .cloned()
                .unwrap_or_default();
            assert!(
                items.iter().any(|item| {
                    item.get("severity") == Some(&serde_json::json!(1))
                        && serde_json::to_string(item).is_ok_and(|text| text.contains("missing"))
                }),
                "unopened file reported without its error: {report}"
            );
            found = true;
        }
    }
    assert!(
        found,
        "unopened indexed file missing from the workspace report: {batches:?}"
    );
    let _ = child.kill();
    let _ = std::fs::remove_dir_all(&base);
}
