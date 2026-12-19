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

const SRC: &str = "/// Adds two numbers.\nfn add(a: Int, b: Int) -> Int:\n    a + b\n\nmain():\n    println(add(1, 2))\n";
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
        "fn add(a: Int, b: Int) -> Int",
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
        text.contains("fn add2(a: Int, b: Int) -> Int"),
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
    std::fs::write(
        dep_lib.join("main.nv"),
        "export fn helper() -> Int:\n    7\n",
    )
    .expect("dep");
    std::fs::write(
        base.join("app").join("nestpkg.nvpm"),
        "package:\n    name: app\n    version: 0.1.0\n\ndependencies:\n    dep:\n        version: =0.1.0\n        path: ../libs/dep\n",
    )
    .expect("manifest");
    let main_path = app_lib.join("main.nv");
    let src = "import dep\n\nmain():\n    let n: Int = helper()\n    print(\"{n}\")\n";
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
    let src = "struct User:\n    name: String\n\nstatic mut counter: Int = 0\n\ntask refresh():\n    print(\"ready\")\n\nmain():\n    \n";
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
    for needle in ["User", "name", "counter", "static mut Int", "refresh"] {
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
    for keyword in ["managed", "spawn", "yield"] {
        assert!(
            completion.contains(keyword),
            "completion missing {keyword:?}: {completion}"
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
    let src = "fn add(a: Int, b: Int) -> Int:\n    a + b\n\nmain():\n    let n: Int = add(1, 2)\n    println(\"{n}\")\n";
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
    // On the `add` call in `let n: Int = add(1, 2)` (0-based line 4, col 17).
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
            "semanticTokensProvider",
            "textDocument/semanticTokens/full",
            serde_json::json!({ "textDocument": td }),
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
        "export fn double(value: Int) -> Int:\n    value * 2\n",
    )
    .expect("mathkit main");
    std::fs::write(
        base.join("apps").join("app").join("lib").join("main.nv"),
        "import mathkit\n\nmain():\n    let n: Int = double(2)\n    print(\"{n}\")\n",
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
    // `double` in `let n: Int = double(2)` (0-based line 3, char 19).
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
    source.push_str("\nexport fn triple(value: Int) -> Int:\n    value * 3\n");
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
    let src = "fn add(a: Int, b: Int) -> Int:\n    a + b\n\nmain():\n    println(add(1, 2))\n";
    conn.send(
        &serde_json::json!({"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":URI,"languageId":"noctivue","version":1,"text":src}}})
            .to_string(),
    );
    conn.send(
        &serde_json::json!({"jsonrpc":"2.0","method":"textDocument/didChange","params":{
            "textDocument":{"uri":URI,"version":2},
            "contentChanges":[
                {"range":{"start":{"line":0,"character":3},"end":{"line":0,"character":6}},"text":"add2"},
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
        text.contains("fn add2(a: Int, b: Int) -> Int"),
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
    std::fs::write(&dep_main, "export fn helper() -> Int:\n    7\n").expect("dep");
    std::fs::write(
        base.join("app").join("nestpkg.nvpm"),
        "package:\n    name: app\n    version: 0.1.0\n\ndependencies:\n    dep:\n        version: =0.1.0\n        path: ../libs/dep\n",
    )
    .expect("manifest");
    let main_path = app_lib.join("main.nv");
    let src = "import dep\n\nmain():\n    let n: Int = helper()\n    print(\"{n}\")\n";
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
    std::fs::write(&dep_main, "export fn other() -> Int:\n    7\n").expect("rewrite dep");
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
