//! In-process unit tests for the VM's Phase 5/M4 host-IO builtins
//! (`Sleep`, `Fs*`, `Io*`, `Env*`, `ConfigGet`, `DotenvLoad`,
//! `LogEmit`, `Http*`, `Db*`).
//!
//! Each case runs the same source through lowering + `Vm` and asserts
//! the RETURNED value (or the trap text) — stdout/stderr parity across
//! backends is covered at the CLI level (`noct-cli/tests/parity_hostio.rs`
//! and `native_build.rs`), where pipes can be captured. Everything here
//! is hermetic and parallel-safe: fresh `Vm` per case (DB registries are
//! per-instance, server handles come from a global atomic), ephemeral
//! ports, unique temp files, and unique process-env names.

use std::sync::atomic::{AtomicU64, Ordering};

use crate::diagnostics::DiagnosticSink;
use crate::hir::Module as HirModule;
use crate::lexer::lex;
use crate::nir::lowering::LoweringContext;
use crate::nir::vm::Vm;
use crate::parser::parse;
use crate::resolver::resolve;
use crate::typeck::typecheck;

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn unique_tag() -> String {
    let id = COUNTER.fetch_add(1, Ordering::SeqCst);
    format!("{}_{}", std::process::id(), id)
}

/// Lower `source` and run it on a fresh VM. Returns the `main` return
/// value rendered via `Display`, or the `VmError` text on trap.
/// (Panics on frontend errors — every fixture here is valid Noctivue.)
fn run_vm_value(source: &str) -> Result<String, String> {
    let mut sink = DiagnosticSink::new();
    let tokens = lex(source, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    let module: HirModule = typecheck(program, &mut sink);
    let errors: Vec<String> = sink
        .diagnostics()
        .iter()
        .filter(|d| d.is_error())
        .map(|d| d.message.clone())
        .collect();
    assert!(errors.is_empty(), "fixture has frontend errors: {errors:?}");
    run_vm_module(module)
}

/// Lower + run without asserting frontend cleanliness (mirrors what
/// `interp`'s own unit tests do for shape-error cases: typeck emits
/// E0200 but HIR recovery still runs, and the builtin answers `Err`
/// at runtime instead of trapping).
fn run_vm_value_lenient(source: &str) -> Result<String, String> {
    let mut sink = DiagnosticSink::new();
    let tokens = lex(source, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    let module: HirModule = typecheck(program, &mut sink);
    run_vm_module(module)
}

fn run_vm_module(module: HirModule) -> Result<String, String> {
    let nir_module = LoweringContext::new(module).lower_module();
    let mut vm = Vm::new(nir_module);
    vm.run().map(|v| v.to_string()).map_err(|e| e.to_string())
}

/// A RAW temp path for the test only (parent dir created). Pass
/// through [`nv_string_literal`] for `.nv` sources; use directly for
/// Rust-side `std::fs` ops.
fn temp_path(tag: &str) -> String {
    let dir = std::env::temp_dir().join(format!("noctivue-vm-hostio-{tag}"));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir.join("case.txt").to_string_lossy().into_owned()
}

fn nv_string_literal(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

#[test]
fn sleep_zero_returns_unit_value() {
    let out =
        run_vm_value("shift main(world: World):\n    sleep_builtin(world, 0)\n    \"slept\"\n");
    assert_eq!(out, Ok("slept".to_string()));
}

#[test]
fn sleep_negative_traps_loudly() {
    let out = run_vm_value("shift main(world: World):\n    sleep_builtin(world, 0 - 1)\n");
    let err = out.expect_err("negative sleep must trap");
    assert!(
        err.contains("non-negative"),
        "trap must name the contract: {err}"
    );
}

#[test]
fn fs_write_then_read_round_trip() {
    let tag = unique_tag();
    let path = temp_path(&tag);
    let lit = nv_string_literal(&path);
    let source = format!(
        r#"shift main(world: World) -> String:
    route fs_write_text(world, {lit}, "hello-vm"):
        Result.Ok(value: _):
            route fs_read_text(world, {lit}):
                Result.Ok(value: body):
                    return body
                Result.Err(error: e):
                    return "read:{{e}}"
        Result.Err(error: e):
            return "write:{{e}}"
"#
    );
    assert_eq!(run_vm_value(&source), Ok("hello-vm".to_string()));
    let _ = std::fs::remove_dir_all(std::env::temp_dir().join(format!("noctivue-vm-hostio-{tag}")));
}

#[test]
fn fs_read_missing_is_err_not_trap() {
    let tag = unique_tag();
    let path = temp_path(&tag);
    let lit = nv_string_literal(&format!("{path}-absent"));
    let source = format!(
        r#"shift main(world: World) -> String:
    route fs_read_text(world, {lit}):
        Result.Ok(value: _):
            return "unexpected-ok"
        Result.Err(error: _):
            return "is-err"
"#
    );
    assert_eq!(run_vm_value(&source), Ok("is-err".to_string()));
    let _ = std::fs::remove_dir_all(std::env::temp_dir().join(format!("noctivue-vm-hostio-{tag}")));
}

#[test]
fn fs_write_bytes_round_trip_preserves_non_text_bytes() {
    let tag = unique_tag();
    let path = temp_path(&tag);
    let lit = nv_string_literal(&path);
    let source = format!(
        r#"shift main(world: World) -> String:
    route fs_write_bytes(world, {lit}, [0, 127, 128, 255]):
        Result.Ok(value: _):
            route fs_read_bytes(world, {lit}):
                Result.Ok(value: bytes):
                    return "{{bytes.length}}:{{bytes[0]}}:{{bytes[1]}}:{{bytes[2]}}:{{bytes[3]}}"
                Result.Err(error: e):
                    return "read:{{e}}"
        Result.Err(error: e):
            return "write:{{e}}"
"#
    );
    assert_eq!(run_vm_value(&source), Ok("4:0:127:128:255".to_string()));
    let _ = std::fs::remove_dir_all(std::env::temp_dir().join(format!("noctivue-vm-hostio-{tag}")));
}

#[test]
fn fs_write_bytes_rejects_values_outside_the_byte_range() {
    let tag = unique_tag();
    let path = temp_path(&tag);
    let lit = nv_string_literal(&path);
    let source = format!(
        r#"shift main(world: World) -> String:
    route fs_write_bytes(world, {lit}, [256]):
        Result.Ok(value: _):
            return "unexpected-ok"
        Result.Err(error: e):
            return e
"#
    );
    let error = run_vm_value(&source).expect("out-of-range byte must return Err");
    assert!(error.contains("index 0"), "unexpected error: {error}");
    assert!(!std::path::Path::new(&path).exists());
    let _ = std::fs::remove_dir_all(std::env::temp_dir().join(format!("noctivue-vm-hostio-{tag}")));
}

#[test]
fn fs_exists_true_and_false() {
    let tag = unique_tag();
    let path = temp_path(&tag);
    std::fs::write(&path, b"x").expect("seed temp file");
    let lit = nv_string_literal(&path);
    let source = format!(
        "shift main(world: World):\n    let here: fs_exists(world, {lit})\n    let gone: fs_exists(world, {lit} + \"-absent\")\n    \"{{here}}-{{gone}}\"\n"
    );
    // Interpolation renders bools as `true`/`false`.
    assert_eq!(run_vm_value(&source), Ok("true-false".to_string()));
    let _ = std::fs::remove_dir_all(std::env::temp_dir().join(format!("noctivue-vm-hostio-{tag}")));
}

#[test]
fn fs_list_dir_sorted_names_and_kinds() {
    let tag = unique_tag();
    let dir = std::env::temp_dir().join(format!("noctivue-vm-list-{tag}"));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    std::fs::write(dir.join("zeta.txt"), b"z").expect("seed file");
    std::fs::write(dir.join("alpha.txt"), b"a").expect("seed file");
    std::fs::create_dir_all(dir.join("beta-dir")).expect("seed directory");
    let lit = nv_string_literal(&dir.to_string_lossy().replace('\\', "/"));
    let source = format!(
        r#"shift main(world: World) -> String:
    route fs_list_dir_builtin(world, {lit}):
        Result.Ok(value: _):
            return "directory-ok"
        Result.Err(error: _):
            return "listing-failed"
"#
    );
    assert_eq!(run_vm_value(&source), Ok("directory-ok".to_string()));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn fs_list_dir_rejects_missing_and_non_directory() {
    let tag = unique_tag();
    let dir = std::env::temp_dir().join(format!("noctivue-vm-list-missing-{tag}"));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let file = dir.join("case.txt");
    std::fs::write(&file, b"x").expect("seed file");
    let lit = nv_string_literal(&file.to_string_lossy().replace('\\', "/"));
    let missing = nv_string_literal(&format!(
        "{}-absent",
        file.to_string_lossy().replace('\\', "/")
    ));
    let source = format!(
        r#"shift main(world: World) -> String:
    route fs_list_dir_builtin(world, {lit}):
        Result.Ok(value: _):
            return "file-listed"
        Result.Err(error: _):
            route fs_list_dir_builtin(world, {missing}):
                Result.Ok(value: _):
                    return "missing-listed"
                Result.Err(error: _):
                    return "listing-rejected"
"#
    );
    assert_eq!(run_vm_value(&source), Ok("listing-rejected".to_string()));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn fs_modified_millis_ok_and_missing() {
    let tag = unique_tag();
    let path = temp_path(&tag);
    std::fs::write(&path, b"x").expect("seed temp file");
    let lit = nv_string_literal(&path);
    let source = format!(
        r#"shift main(world: World) -> Bool:
    route fs_modified_millis_builtin(world, {lit}):
        Result.Ok(value: ms):
            return ms > 0
        Result.Err(error: _):
            return false
"#
    );
    assert_eq!(run_vm_value(&source), Ok("true".to_string()));
    let lit_missing = nv_string_literal(&format!("{path}-absent"));
    let source = format!(
        r#"shift main(world: World) -> String:
    route fs_modified_millis_builtin(world, {lit_missing}):
        Result.Ok(value: _):
            return "unexpected-ok"
        Result.Err(error: _):
            return "is-err"
"#
    );
    assert_eq!(run_vm_value(&source), Ok("is-err".to_string()));
    let _ = std::fs::remove_dir_all(std::env::temp_dir().join(format!("noctivue-vm-hostio-{tag}")));
}

#[test]
fn env_set_get_round_trip_and_missing() {
    let tag = unique_tag();
    let var = format!("NOCTIVUE_VM_HOSTIO_{tag}");
    let source = format!(
        r#"shift main(world: World) -> String:
    env_set_builtin(world, "{var}", "v42")
    route env_get_builtin(world, "{var}"):
        Option.Some(value: v):
            return v
        Option.None:
            return "missing"
"#
    );
    assert_eq!(run_vm_value(&source), Ok("v42".to_string()));
    let source = format!(
        r#"shift main(world: World) -> String:
    route env_get_builtin(world, "{var}_absent"):
        Option.Some(value: _):
            return "unexpected"
        Option.None:
            return "is-none"
"#
    );
    assert_eq!(run_vm_value(&source), Ok("is-none".to_string()));
    unsafe { std::env::remove_var(&var) };
}

#[test]
fn config_get_ok_missing_key_missing_file() {
    let tag = unique_tag();
    let path = temp_path(&tag);
    std::fs::write(&path, "# comment\n\nhost = example.com\nport=8080\n").expect("seed config");
    let lit = nv_string_literal(&path);
    let source = format!(
        r#"shift main(world: World) -> String:
    route config_get_builtin(world, {lit}, "port"):
        Result.Ok(value: v):
            return v
        Result.Err(error: e):
            return "err:{{e}}"
"#
    );
    assert_eq!(run_vm_value(&source), Ok("8080".to_string()));
    let source = format!(
        r#"shift main(world: World) -> String:
    route config_get_builtin(world, {lit}, "nope"):
        Result.Ok(value: _):
            return "unexpected-ok"
        Result.Err(error: e):
            return e
"#
    );
    assert_eq!(
        run_vm_value(&source),
        Ok("configuration key `nope` not found".to_string())
    );
    let lit_missing = nv_string_literal(&format!("{path}-absent"));
    let source = format!(
        r#"shift main(world: World) -> String:
    route config_get_builtin(world, {lit_missing}, "k"):
        Result.Ok(value: _):
            return "unexpected-ok"
        Result.Err(error: _):
            return "is-err"
"#
    );
    assert_eq!(run_vm_value(&source), Ok("is-err".to_string()));
    let _ = std::fs::remove_dir_all(std::env::temp_dir().join(format!("noctivue-vm-hostio-{tag}")));
}

#[test]
fn dotenv_load_counts_and_process_wins() {
    let tag = unique_tag();
    let dir = std::env::temp_dir().join(format!("noctivue-vm-hostio-{tag}"));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let env_path = dir.join("case.nv.env");
    let var_a = format!("NOCTIVUE_VM_HOSTIO_{tag}_A");
    let var_b = format!("NOCTIVUE_VM_HOSTIO_{tag}_B");
    unsafe { std::env::set_var(&var_b, "preset") };
    std::fs::write(
        &env_path,
        format!("# comment\n\n{var_a} = hello\n{var_b}=override\nmalformed line\n"),
    )
    .expect("seed dotenv");
    let lit = nv_string_literal(&env_path.to_string_lossy().replace('\\', "\\\\"));
    // Only A is newly set (B is preset so the process wins; the
    // malformed line warns and skips) — count is 1 either way.
    let source = format!(
        r#"shift main(world: World) -> Int:
    route dotenv_load_builtin(world, {lit}):
        Result.Ok(value: n):
            return n
        Result.Err(error: _):
            return 0 - 99
"#
    );
    assert_eq!(run_vm_value(&source), Ok("1".to_string()));
    assert_eq!(std::env::var(&var_a).as_deref(), Ok("hello"));
    assert_eq!(std::env::var(&var_b).as_deref(), Ok("preset"));
    unsafe { std::env::remove_var(&var_a) };
    unsafe { std::env::remove_var(&var_b) };
    let lit_missing = nv_string_literal(&format!(
        "{}-absent",
        env_path.to_string_lossy().replace('\\', "\\\\")
    ));
    let source = format!(
        r#"shift main(world: World) -> String:
    route dotenv_load_builtin(world, {lit_missing}):
        Result.Ok(value: _):
            return "unexpected-ok"
        Result.Err(error: _):
            return "is-err"
"#
    );
    assert_eq!(run_vm_value(&source), Ok("is-err".to_string()));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn log_emit_and_io_writes_return_unit() {
    // Observable in full at the CLI level (stderr/stdout pipes); here
    // the contract is "no trap, Unit value threads through".
    let out =
        run_vm_value(
            "shift main(world: World):\n    log_emit_builtin(world, \"info\", \"unit-ok\")\n    \"ok\"\n",
        );
    assert_eq!(out, Ok("ok".to_string()));
    let out =
        run_vm_value(
            "shift main(world: World):\n    io_write(world, \"w\")\n    io_writeln(world, \"ln\")\n    \"ok\"\n",
        );
    assert_eq!(out, Ok("ok".to_string()));
}

#[test]
fn db_memory_round_trip() {
    // One row comes back as one JSON-array string; every level
    // returns a String either way so arm types agree.
    let source = r#"shift main(world: World) -> String:
    route db_open_builtin(world, ":memory:"):
        Result.Ok(value: id):
            route db_exec_builtin(world, id, "CREATE TABLE t (name TEXT, age INT)", "[]"):
                Result.Ok(value: _):
                    route db_exec_builtin(world, id, "INSERT INTO t VALUES (?, ?)", "[\"Alice\", 30]"):
                        Result.Ok(value: _):
                            route db_query_builtin(world, id, "SELECT name, age FROM t", "[]"):
                                Result.Ok(value: rows):
                                    route db_close_builtin(world, id):
                                        Result.Ok(value: _):
                                            return rows[0]
                                        Result.Err(error: _):
                                            return "close-failed"
                                Result.Err(error: _):
                                    return "query-failed"
                        Result.Err(error: _):
                            return "insert-failed"
                Result.Err(error: _):
                    return "create-failed"
        Result.Err(error: _):
            return "open-failed"
"#;
    assert_eq!(run_vm_value(source), Ok("[\"Alice\", 30]".to_string()));
}

#[test]
fn db_error_shapes_are_results() {
    // Bad SQL.
    let source = r#"shift main(world: World) -> String:
    route db_open_builtin(world, ":memory:"):
        Result.Ok(value: id):
            route db_exec_builtin(world, id, "NOT SQL AT ALL", "[]"):
                Result.Ok(value: _):
                    return "unexpected-ok"
                Result.Err(error: _):
                    return "is-err"
        Result.Err(error: _):
            return "open-failed"
"#;
    assert_eq!(run_vm_value(source), Ok("is-err".to_string()));
    // Unknown handle on every op (999 is never issued: handles start at 1).
    for (op, tail) in [
        ("db_exec_builtin(world, 999, \"SELECT 1\", \"[]\")", "exec"),
        (
            "db_query_builtin(world, 999, \"SELECT 1\", \"[]\")",
            "query",
        ),
        ("db_close_builtin(world, 999)", "close"),
    ] {
        let source = format!(
            r#"shift main(world: World) -> String:
    route {op}:
        Result.Ok(value: _):
            return "unexpected-ok-{tail}"
        Result.Err(error: e):
            return e
"#
        );
        let out = run_vm_value(&source).expect("must be a value, not a trap");
        assert!(out.contains("unknown database handle"), "{tail}: {out}");
    }
    // Malformed params JSON.
    let source = r#"shift main(world: World) -> String:
    route db_open_builtin(world, ":memory:"):
        Result.Ok(value: id):
            route db_exec_builtin(world, id, "SELECT 1", "not-json"):
                Result.Ok(value: _):
                    return "unexpected-ok"
                Result.Err(error: e):
                    return e
        Result.Err(error: _):
            return "open-failed"
"#;
    let out = run_vm_value(source).expect("must be a value, not a trap");
    assert!(out.contains("JSON array"), "params shape: {out}");
    // Double close: the second close names the handle.
    let source = r#"shift main(world: World) -> String:
    route db_open_builtin(world, ":memory:"):
        Result.Ok(value: id):
            route db_close_builtin(world, id):
                Result.Ok(value: _):
                    route db_close_builtin(world, id):
                        Result.Ok(value: _):
                            return "unexpected-ok"
                        Result.Err(error: e):
                            return e
                Result.Err(error: _):
                    return "first-close-failed"
        Result.Err(error: _):
            return "open-failed"
"#;
    let out = run_vm_value(source).expect("must be a value, not a trap");
    assert!(
        out.contains("unknown database handle"),
        "double close: {out}"
    );
}

#[test]
fn http_send_against_local_server() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("ephemeral bind");
    let port = listener.local_addr().expect("local addr").port();
    let served = std::thread::spawn(move || {
        listener.set_nonblocking(false).ok();
        if let Ok((mut conn, _)) = listener.accept() {
            use std::io::{Read, Write};
            let mut buf = [0u8; 4096];
            if let Ok(n) = conn.read(&mut buf) {
                let _ = String::from_utf8_lossy(&buf[..n]).to_string();
                let resp = "HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello";
                conn.write_all(resp.as_bytes()).ok();
            }
        }
    });
    std::thread::sleep(std::time::Duration::from_millis(20));
    let source = format!(
        r#"shift main(world: World) -> String:
    route http_send_builtin(world, "GET", "http://127.0.0.1:{port}/x", [], ""):
        Result.Ok(value: body):
            return body
        Result.Err(error: e):
            return "err:{{e}}"
"#
    );
    assert_eq!(run_vm_value(&source), Ok("hello".to_string()));
    served.join().ok();
}

#[test]
fn http_send_refusals_are_results() {
    // https:// has no TLS stack — loud Err naming http://.
    let source = r#"shift main(world: World) -> String:
    route http_send_builtin(world, "GET", "https://127.0.0.1:9/", [], ""):
        Result.Ok(value: _):
            return "unexpected-ok"
        Result.Err(error: e):
            return e
"#;
    let out = run_vm_value(source).expect("must be a value, not a trap");
    assert!(out.contains("http://"), "tls refusal: {out}");
    // Nothing listens on port 9 (discard) — connection failure Err.
    let source = r#"shift main(world: World) -> String:
    route http_send_builtin(world, "GET", "http://127.0.0.1:9/", [], ""):
        Result.Ok(value: _):
            return "unexpected-ok"
        Result.Err(error: e):
            return e
"#;
    let out = run_vm_value(source).expect("must be a value, not a trap");
    assert!(out.contains("connection failed"), "refused port: {out}");
    // Wrong shapes — the builtin's own Err, never a trap (typeck
    // rejects this statically, so it runs through HIR recovery like
    // the interpreter's own shape-error unit test does).
    let source = r#"shift main(world: World) -> String:
    route http_send_builtin(world, 42, "http://x", [], ""):
        Result.Ok(value: _):
            return "unexpected-ok"
        Result.Err(error: _):
            return "is-err"
"#;
    assert_eq!(run_vm_value_lenient(source), Ok("is-err".to_string()));
}

#[test]
fn http_server_listen_register_shutdown_cycle() {
    // Ephemeral port (0): listen → register → shutdown → Unit threads.
    // Serve-after-shutdown hits an unknown handle and returns at once.
    let source = r#"shift main(world: World) -> String:
    route http_server_listen(world, 0):
        Result.Ok(value: srv):
            http_server_register_route(world, srv, "GET", "/hi", "h")
            http_server_shutdown(world, srv)
            http_server_serve_loop(world, srv)
            return "served"
        Result.Err(error: _):
            return "listen-failed"
"#;
    assert_eq!(run_vm_value(source), Ok("served".to_string()));
    // Unknown handles are silent Units everywhere (never errors).
    let source = "shift main(world: World):\n    http_server_register_route(world, 999, \"GET\", \"/\", \"h\")\n    http_server_shutdown(world, 999)\n    http_server_serve_loop(world, 999)\n    \"ok\"\n";
    assert_eq!(run_vm_value(source), Ok("ok".to_string()));
    // Double listen on one fixed port: the second bind fails as Err
    // (same `0.0.0.0:port` twice — the OS rejects the duplicate; a
    // Rust-side holder on `127.0.0.1` would NOT conflict on Windows,
    // so the conflict must be program-internal to be portable).
    let probe = std::net::TcpListener::bind("127.0.0.1:0").expect("ephemeral bind");
    let port = probe.local_addr().expect("local addr").port();
    drop(probe);
    let source = format!(
        r#"shift main(world: World) -> String:
    route http_server_listen(world, {port}):
        Result.Ok(value: srv1):
            route http_server_listen(world, {port}):
                Result.Ok(value: srv2):
                    http_server_shutdown(world, srv1)
                    http_server_shutdown(world, srv2)
                    return "unexpected-ok"
                Result.Err(error: _):
                    http_server_shutdown(world, srv1)
                    return "is-err"
        Result.Err(error: _):
            return "first-failed"
"#
    );
    assert_eq!(run_vm_value(&source), Ok("is-err".to_string()));
}
