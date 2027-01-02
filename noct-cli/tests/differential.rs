//! CLI-level differential tests: `noct run` (tree-walking interpreter)
//! vs `noct run-vm` (NIR bytecode VM).
//!
//! This is the Phase 2 exit-criteria harness
//! (IMPLEMENTATION_PLAN.md §4): the same program must produce
//! byte-identical stdout, the same exit code, and identical stderr on
//! both paths. Stdout equality covers statement ordering (post-branch
//! code must not run before the branch), short-circuit evaluation, and
//! value rendering; stderr equality covers compile-error reporting
//! (both CLIs share the diagnostic printer).
//!
//! Known boundary (documented, not asserted): *runtime*-failure stderr
//! text may differ (`VM error: ...` vs interpreter diagnostics) because
//! HIR carries no spans for the VM to cite. Exit codes and stdout must
//! still match. See TOOLCHAIN.md §6 / NIR.md §7.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn noct_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_noct"))
}

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("workspace root")
        .to_path_buf()
}

/// Seconds before a hung program fails the test instead of hanging CI.
/// Infinite loops are the characteristic VM-lowering failure mode, so the
/// harness must convert them into failures.
const CASE_TIMEOUT_SECS: u64 = 10;

fn run_cli(args: &[&str]) -> Output {
    let child = Command::new(noct_bin())
        .args(args)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("failed to spawn noct binary");
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(child.wait_with_output());
    });
    match rx.recv_timeout(std::time::Duration::from_secs(CASE_TIMEOUT_SECS)) {
        Ok(Ok(out)) => out,
        Ok(Err(e)) => panic!("failed waiting on noct binary: {e}"),
        Err(_) => panic!(
            "TIMEOUT (>{CASE_TIMEOUT_SECS}s): `noct {}` hung — likely an infinite loop in lowering/VM",
            args.join(" ")
        ),
    }
}

/// Write `source` to a unique temp file and return its path.
fn write_case(name: &str, source: &str) -> PathBuf {
    let id = COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "noctivue-differential-{}-{}",
        std::process::id(),
        id
    ));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let path = dir.join(format!("{name}.nv"));
    let mut f = std::fs::File::create(&path).expect("create temp file");
    f.write_all(source.as_bytes()).expect("write temp file");
    path
}

fn check_paths(name: &str, path: &std::path::Path, owned: bool) {
    let path_str = path.to_string_lossy().to_string();
    let run = run_cli(&["run", &path_str]);
    let run_vm = run_cli(&["run-vm", &path_str]);

    assert_eq!(
        run.status.code(),
        run_vm.status.code(),
        "[{name}] exit code differs:\n  run:    {:?}\n  run-vm: {:?}\n  run stderr:\n{}\n  run-vm stderr:\n{}",
        run.status.code(),
        run_vm.status.code(),
        String::from_utf8_lossy(&run.stderr),
        String::from_utf8_lossy(&run_vm.stderr),
    );
    assert_eq!(
        run.stdout,
        run_vm.stdout,
        "[{name}] stdout differs:\n  run:\n{}\n  run-vm:\n{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run_vm.stdout),
    );
    assert_eq!(
        run.stderr,
        run_vm.stderr,
        "[{name}] stderr differs:\n  run:\n{}\n  run-vm:\n{}",
        String::from_utf8_lossy(&run.stderr),
        String::from_utf8_lossy(&run_vm.stderr),
    );

    // Best-effort cleanup — ONLY for temp files this harness created.
    // Never delete repo fixtures (an earlier revision did, and ate two).
    if owned {
        let _ = std::fs::remove_file(path);
        if let Some(parent) = path.parent() {
            let _ = std::fs::remove_dir(parent);
        }
    }
}

fn check_source(name: &str, source: &str) {
    let path = write_case(name, source);
    check_paths(name, &path, true);
}

#[test]
fn statically_resolved_trait_method_runs_on_both_backends() {
    let path = workspace_root().join("tests/fixtures/traits/static_dispatch.nv");
    check_paths("static_trait_dispatch", &path, false);

    let path = path.to_string_lossy().to_string();
    let output = run_cli(&["run", &path]);
    assert!(
        output.status.success(),
        "trait method execution failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout), "7");
}

#[test]
fn migrated_order_desk_example_preserves_interpreter_vm_behavior() {
    let path = workspace_root()
        .join("examples/showcase/order_desk/lib/main.nv")
        .to_string_lossy()
        .to_string();
    let run = run_cli(&["run", &path]);
    let run_vm = run_cli(&["run-vm", &path]);
    let expected = concat!(
        "#1 shipped, total 5000\n",
        "#2 REJECTED: short by 6000\n",
        "#3 shipped, total 45000\n",
        "#4 REJECTED: unknown item 'lamp'\n",
        "#5 REJECTED: quantity must be positive\n",
        "shipped 2, rejected 3, revenue 50000\n",
        "{\"shipped\":2,\"rejected\":3}\n",
        "not found\n",
    );

    assert!(
        run.status.success(),
        "interpreter failed:\n{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert!(
        run_vm.status.success(),
        "VM failed:\n{}",
        String::from_utf8_lossy(&run_vm.stderr)
    );
    assert_eq!(run.stdout, expected.as_bytes());
    assert_eq!(run_vm.stdout, expected.as_bytes());
    assert_eq!(run.stderr, run_vm.stderr);
}

#[test]
fn list_append_builtin_matches_interpreter_and_nir_vm() {
    check_source(
        "list_append_builtin",
        "main():\n    let source = [10, 20]\n    let extended = list_append_builtin(source, 30)\n    print(\"{source.length}:{extended.length}:{extended[2]}\")\n",
    );
}

#[test]
fn binary_file_io_matches_interpreter_and_nir_vm() {
    let path = write_case(
        "binary_file_io",
        "main(world: World):\n    match fs_write_bytes(world, \"__BINARY_PATH__\", [0, 127, 128, 255]):\n        Ok(_):\n            match fs_read_bytes(world, \"__BINARY_PATH__\"):\n                Ok(bytes):\n                    print(\"{bytes.length}:{bytes[0]}:{bytes[1]}:{bytes[2]}:{bytes[3]}\")\n                Err(e):\n                    print(\"read:{e}\")\n        Err(e):\n            print(\"write:{e}\")\n",
    );
    let data_path = path.with_extension("bin");
    let data_file = path.with_extension("bin");
    let data_literal = data_file.to_string_lossy().replace('\\', "/");
    let source = std::fs::read_to_string(&path)
        .expect("read source fixture")
        .replace("__BINARY_PATH__", &data_literal);
    std::fs::write(&path, source).expect("update source fixture");
    check_paths("binary_file_io", &path, false);
    let run = run_cli(&["run", &path.to_string_lossy()]);
    assert!(run.status.success());
    assert_eq!(String::from_utf8_lossy(&run.stdout), "4:0:127:128:255");
    let _ = std::fs::remove_file(&data_file);
    let _ = std::fs::remove_file(&path);
    if let Some(parent) = path.parent() {
        let _ = std::fs::remove_dir(parent);
    }
}

#[test]
fn process_arguments_are_forwarded_without_the_executable_path() {
    let path = write_case(
        "process_arguments",
        "main(world: World):\n    let args = args_builtin(world)\n    print(\"{args.length}:{args[0]}:{args[1]}\")\n",
    );
    let path_arg = path.to_string_lossy().to_string();
    let run = run_cli(&["run", &path_arg, "--", "alpha", "beta"]);
    let run_vm = run_cli(&["run-vm", &path_arg, "--", "alpha", "beta"]);

    assert_eq!(run.status.code(), Some(0));
    assert_eq!(run_vm.status.code(), Some(0));
    assert_eq!(run.stdout, b"2:alpha:beta");
    assert_eq!(run.stdout, run_vm.stdout);
    assert_eq!(run.stderr, run_vm.stderr);
    if let Some(parent) = path.parent() {
        let _ = std::fs::remove_dir_all(parent);
    }
}

#[test]
fn main_int_exit_code_range_is_checked_identically() {
    for (name, value) in [("main_exit_too_high", "256"), ("main_exit_negative", "-1")] {
        let path = write_case(name, &format!("fn main() -> Int:\n    {value}\n"));
        let path_arg = path.to_string_lossy().to_string();
        let run = run_cli(&["run", &path_arg]);
        let run_vm = run_cli(&["run-vm", &path_arg]);

        assert_eq!(run.status.code(), Some(1), "[{name}] interpreter exit");
        assert_eq!(run_vm.status.code(), Some(1), "[{name}] VM exit");
        assert_eq!(run.stderr, run_vm.stderr, "[{name}] diagnostics differ");
        assert!(
            String::from_utf8_lossy(&run.stderr).contains("0..=255"),
            "[{name}] missing exit-range diagnostic: {}",
            String::from_utf8_lossy(&run.stderr)
        );
        if let Some(parent) = path.parent() {
            let _ = std::fs::remove_dir_all(parent);
        }
    }
}

#[test]
fn explicit_exit_flushes_and_terminates_interpreter_and_vm() {
    let path = write_case(
        "explicit_exit",
        "main(world: World):\n    print(\"before\")\n    exit_builtin(world, 23)\n    print(\"after\")\n",
    );
    let path_arg = path.to_string_lossy().to_string();
    let run = run_cli(&["run", &path_arg]);
    let run_vm = run_cli(&["run-vm", &path_arg]);

    for (label, output) in [("interpreter", &run), ("VM", &run_vm)] {
        assert_eq!(output.status.code(), Some(23), "[{label}] exit status");
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            "before",
            "[{label}] explicit exit must flush and stop execution"
        );
    }
    assert_eq!(run.stderr, run_vm.stderr);
    if let Some(parent) = path.parent() {
        let _ = std::fs::remove_dir_all(parent);
    }
}

#[test]
fn explicit_exit_rejects_out_of_range_codes_and_flushes() {
    let path = write_case(
        "explicit_exit_out_of_range",
        "main(world: World):\n    print(\"before\")\n    exit_builtin(world, 256)\n",
    );
    let path_arg = path.to_string_lossy().to_string();
    let run = run_cli(&["run", &path_arg]);
    let run_vm = run_cli(&["run-vm", &path_arg]);

    for (label, output) in [("interpreter", &run), ("VM", &run_vm)] {
        assert_eq!(
            output.status.code(),
            Some(1),
            "[{label}] invalid exit status"
        );
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            "before",
            "[{label}] output must flush before status validation"
        );
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("outside 0..=255"),
            "[{label}] missing exit-range error"
        );
    }
    assert_eq!(run.stderr, run_vm.stderr);
    if let Some(parent) = path.parent() {
        let _ = std::fs::remove_dir_all(parent);
    }
}

#[test]
fn immutable_binding_mutations_fail_in_interpreter_and_vm() {
    let path = write_case(
        "immutable_binding_mutations",
        "struct Point:\n    x: Int\n\nmain():\n    let direct = 1\n    direct += 1\n    let point = Point { x: 1 }\n    point.x = 2\n    let values = [1, 2]\n    values[0] = 3\n    values.push(4)\n",
    );
    let path_arg = path.to_string_lossy().to_string();
    let run = run_cli(&["run", &path_arg]);
    let run_vm = run_cli(&["run-vm", &path_arg]);

    for (backend, output) in [("interpreter", &run), ("NIR VM", &run_vm)] {
        assert!(
            !output.status.success(),
            "{backend} accepted mutation through an immutable binding"
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("cannot assign to immutable binding `direct`"),
            "{backend} did not diagnose direct rebinding:\n{stderr}"
        );
        assert!(
            stderr.contains("cannot assign to immutable binding `point`"),
            "{backend} did not diagnose immutable field mutation:\n{stderr}"
        );
        assert!(
            stderr.contains("cannot assign to immutable binding `values`")
                && stderr.contains("list.push requires a mutable local binding"),
            "{backend} did not diagnose immutable list mutation:\n{stderr}"
        );
    }
    assert_eq!(
        run.stderr, run_vm.stderr,
        "compile diagnostics differ between interpreter and VM"
    );
    let _ = std::fs::remove_file(&path);
    if let Some(parent) = path.parent() {
        let _ = std::fs::remove_dir(parent);
    }
}

#[test]
fn fixed_array_length_and_index_match_interpreter_and_vm() {
    let path = write_case(
        "fixed_array_length",
        "main():\n    let values: [Int; 3] = [10, 20, 30]\n    print(\"{values.length}:{values[1]}\")\n",
    );
    let path_arg = path.to_string_lossy().to_string();
    let run = run_cli(&["run", &path_arg]);
    let run_vm = run_cli(&["run-vm", &path_arg]);

    for (backend, output) in [("interpreter", &run), ("NIR VM", &run_vm)] {
        assert!(
            output.status.success(),
            "{backend} failed on fixed-array length/index:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            output.stdout, b"3:20",
            "{backend} returned unexpected fixed-array output"
        );
    }
    let _ = std::fs::remove_file(&path);
    if let Some(parent) = path.parent() {
        let _ = std::fs::remove_dir(parent);
    }
}

#[test]
fn defer_runs_in_reverse_order_on_return_and_loop_continue() {
    check_source(
        "defer_scope_exits",
        "fn ordered():\n    defer print(\"a\")\n    defer print(\"b\")\n    print(\"body\")\n    return\n\nfn fallthrough():\n    defer print(\"c\")\n    print(\"tail\")\n\nfn repeated():\n    var index = 0\n    while index < 2:\n        defer print(\"x\")\n        index += 1\n        continue\n\nfn broken():\n    while true:\n        defer print(\"z\")\n        break\n\nmain():\n    ordered()\n    fallthrough()\n    repeated()\n    broken()\n",
    );
}

#[test]
fn mutable_statics_keep_state_across_calls() {
    let path = write_case(
        "mutable_statics",
        "static mut counter: Int = 0\n\nfn increment() -> Int:\n    counter += 1\n    counter\n\nmain():\n    print(\"{increment()}:{increment()}\")\n",
    );
    let path_str = path.to_string_lossy().to_string();
    let run = run_cli(&["run", &path_str]);
    let run_vm = run_cli(&["run-vm", &path_str]);
    assert!(run.status.success(), "interpreter failed: {:?}", run.status);
    assert!(
        run_vm.status.success(),
        "NIR VM failed: {:?}",
        run_vm.status
    );
    assert_eq!(run.stdout, b"1:2");
    assert_eq!(run_vm.stdout, b"1:2");
    check_paths("mutable_statics", &path, true);
}

#[test]
fn scalar_casts_match_interpreter_and_nir_vm() {
    check_source(
        "scalar_casts",
        "main():\n    let scalar = 'é' as Int\n    let character = scalar as Char\n    let narrowed = 257 as UInt8\n    let widened = narrowed as Float\n    let integer = 12.75 as Int\n    print(\"{scalar}:{character}:{narrowed}:{widened}:{integer}\")\n",
    );
}

#[test]
fn invalid_unicode_scalar_cast_fails_in_both_runtimes() {
    let path = write_case(
        "invalid_unicode_scalar_cast",
        "main():\n    let invalid = 0xD800 as Char\n    print(\"{invalid}\")\n",
    );
    let path_str = path.to_string_lossy().to_string();
    let run = run_cli(&["run", &path_str]);
    let run_vm = run_cli(&["run-vm", &path_str]);
    for (backend, output) in [("interpreter", &run), ("NIR VM", &run_vm)] {
        assert_eq!(
            output.status.code(),
            Some(1),
            "{backend} must reject surrogate code points"
        );
        assert!(
            output.stdout.is_empty(),
            "{backend} continued after the invalid cast: {}",
            String::from_utf8_lossy(&output.stdout)
        );
    }
    let _ = std::fs::remove_file(&path);
    if let Some(parent) = path.parent() {
        let _ = std::fs::remove_dir(parent);
    }
}

#[test]
fn else_if_and_elif_chains_match_interpreter_and_nir_vm() {
    let path = write_case(
        "else_if_elif_chains",
        "struct Counter:\n    value: Int\n\nmain():\n    var first = 0\n    if false:\n        first = 1\n    else if true:\n        first = 2\n    else:\n        first = 3\n    if first != 2:\n        panic(\"else-if chain fell through\")\n    var second = 0\n    if false:\n        second = 1\n    elif false:\n        second = 2\n    elif true:\n        second = 3\n    else:\n        second = 4\n    if second != 3:\n        panic(\"elif chain fell through\")\n    var counter = Counter { value: 3 }\n    counter.value += 4\n    if counter.value != 7:\n        panic(\"compound field assignment failed\")\n    print(\"chains-ok:7\")\n",
    );
    let path_str = path.to_string_lossy().to_string();
    let run = run_cli(&["run", &path_str]);
    let run_vm = run_cli(&["run-vm", &path_str]);
    for (backend, output) in [("interpreter", &run), ("NIR VM", &run_vm)] {
        assert_eq!(
            output.status.code(),
            Some(0),
            "{backend} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            output.stdout,
            b"chains-ok:7",
            "{backend} output: {}",
            String::from_utf8_lossy(&output.stdout)
        );
    }
    let _ = std::fs::remove_file(&path);
    if let Some(parent) = path.parent() {
        let _ = std::fs::remove_dir(parent);
    }
}

#[test]
fn misspelled_enum_variant_is_rejected_by_interpreter_and_vm() {
    let path = write_case(
        "misspelled_enum_variant",
        "enum Direction:\n    North\n    South\n\nmain():\n    let direction: Direction = North\n    match direction:\n        Nroth: print(\"wrong\")\n        _: print(\"other\")\n",
    );
    let path_arg = path.to_string_lossy().to_string();
    let run = run_cli(&["run", &path_arg]);
    let run_vm = run_cli(&["run-vm", &path_arg]);

    for (backend, output) in [("interpreter", &run), ("NIR VM", &run_vm)] {
        assert_eq!(
            output.status.code(),
            Some(1),
            "{backend} accepted a misspelled enum variant"
        );
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("unknown variant `Nroth`"),
            "{backend} did not report the unknown variant:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    let _ = std::fs::remove_file(&path);
    if let Some(parent) = path.parent() {
        let _ = std::fs::remove_dir(parent);
    }
}
#[test]
fn out_of_bounds_index_fails_instead_of_returning_unit() {
    let path = write_case(
        "index_out_of_bounds",
        "main():\n    let values = [10]\n    print(\"{values[1]}\")\n    print(\"continued\")\n",
    );
    let path_str = path.to_string_lossy().to_string();
    let run = run_cli(&["run", &path_str]);
    let run_vm = run_cli(&["run-vm", &path_str]);
    for (backend, output) in [("interpreter", &run), ("NIR VM", &run_vm)] {
        assert_eq!(
            output.status.code(),
            Some(1),
            "{backend} should fail on an out-of-bounds read"
        );
        assert!(
            output.stdout.is_empty(),
            "{backend} continued after the invalid read: {}",
            String::from_utf8_lossy(&output.stdout)
        );
    }
    let _ = std::fs::remove_file(&path);
    if let Some(parent) = path.parent() {
        let _ = std::fs::remove_dir(parent);
    }
}

#[test]
fn missing_parameter_type_reports_one_recoverable_diagnostic() {
    let path = write_case(
        "missing_parameter_type",
        "fn add(value: ) -> Int:\n    1\n\nmain():\n    add(1)\n",
    );
    let path_str = path.to_string_lossy().to_string();
    for subcommand in ["run", "run-vm"] {
        let output = run_cli(&[subcommand, &path_str]);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(
            output.status.code(),
            Some(1),
            "{subcommand} should reject malformed type"
        );
        assert_eq!(
            stderr.matches("FAULT").count(),
            1,
            "{subcommand} should report the parse root cause once: {stderr}"
        );
        assert!(
            !stderr.contains("expected 0 argument(s)"),
            "{subcommand} reported a false zero-argument signature: {stderr}"
        );
    }

    let diagnostics = run_cli(&["diagnostics", &path_str]);
    let json = String::from_utf8_lossy(&diagnostics.stdout);
    assert_eq!(json.matches("\"code\": \"E0107\"").count(), 1, "{json}");
    assert!(
        !json.contains("\"suggested_fix\": null"),
        "expected the missing type diagnostic to suggest a fix: {json}"
    );

    let _ = std::fs::remove_file(&path);
    if let Some(parent) = path.parent() {
        let _ = std::fs::remove_dir(parent);
    }
}

#[test]
fn missing_closing_delimiter_suggests_a_repair_without_cascades() {
    let path = write_case(
        "missing_closing_delimiter",
        "fn main():\n    let value = (1 + 2\n",
    );
    let path_str = path.to_string_lossy().to_string();

    for subcommand in ["run", "run-vm"] {
        let output = run_cli(&[subcommand, &path_str]);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(
            output.status.code(),
            Some(1),
            "{subcommand} should reject malformed syntax"
        );
        assert_eq!(
            stderr.matches("FAULT").count(),
            1,
            "{subcommand} should report the missing delimiter once: {stderr}"
        );
        assert!(
            !stderr.contains("unknown identifier"),
            "{subcommand} reported a cascade after the parse error: {stderr}"
        );
    }

    let diagnostics = run_cli(&["diagnostics", &path_str]);
    let json = String::from_utf8_lossy(&diagnostics.stdout);
    assert_eq!(json.matches("\"code\": \"E0100\"").count(), 1, "{json}");
    assert!(
        json.contains("\"replacement\": \")\""),
        "expected the missing delimiter diagnostic to suggest a repair: {json}"
    );

    let _ = std::fs::remove_file(&path);
    if let Some(parent) = path.parent() {
        let _ = std::fs::remove_dir(parent);
    }
}

#[test]
fn unknown_local_identifier_suggests_a_unique_typo_fix() {
    let path = write_case(
        "unknown_local_identifier",
        "fn main():\n    let value = 1\n    print(valu)\n",
    );
    let path_str = path.to_string_lossy().to_string();

    for subcommand in ["run", "run-vm"] {
        let output = run_cli(&[subcommand, &path_str]);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(
            output.status.code(),
            Some(1),
            "{subcommand} should reject an unknown name"
        );
        assert_eq!(
            stderr.matches("FAULT").count(),
            1,
            "{subcommand} should report the unknown name without cascades: {stderr}"
        );
    }

    let diagnostics = run_cli(&["diagnostics", &path_str]);
    let json = String::from_utf8_lossy(&diagnostics.stdout);
    assert_eq!(json.matches("\"code\": \"E0201\"").count(), 1, "{json}");
    assert!(
        json.contains("\"replacement\": \"value\""),
        "expected the unknown-name diagnostic to suggest the unique local spelling: {json}"
    );

    let _ = std::fs::remove_file(&path);
    if let Some(parent) = path.parent() {
        let _ = std::fs::remove_dir(parent);
    }
}

/// Multi-file variant: write `lib_source` + `main_source` as two temp
/// files and run both CLIs with both paths (libraries first, entry last
/// — the pre-module concatenation convention). Covers the multi-file
/// intake AND the per-label owning-file diagnostics (`owner_file`): an
/// error in the second file must name the second file on BOTH backends,
/// byte-identically.
fn check_sources_multi(
    name: &str,
    lib_source: &str,
    main_source: &str,
) -> (std::process::Output, std::process::Output) {
    let lib_path = write_case(&format!("{name}_lib"), lib_source);
    let main_path = write_case(name, main_source);
    let lib_str = lib_path.to_string_lossy().to_string();
    let main_str = main_path.to_string_lossy().to_string();
    let run = run_cli(&["run", &lib_str, &main_str]);
    let run_vm = run_cli(&["run-vm", &lib_str, &main_str]);

    assert_eq!(
        run.status.code(),
        run_vm.status.code(),
        "[{name}] exit code differs:\n  run:    {:?}\n  run-vm: {:?}\n  run stderr:\n{}\n  run-vm stderr:\n{}",
        run.status.code(),
        run_vm.status.code(),
        String::from_utf8_lossy(&run.stderr),
        String::from_utf8_lossy(&run_vm.stderr),
    );
    assert_eq!(
        run.stdout,
        run_vm.stdout,
        "[{name}] stdout differs:\n  run:\n{}\n  run-vm:\n{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run_vm.stdout),
    );
    assert_eq!(
        run.stderr,
        run_vm.stderr,
        "[{name}] stderr differs:\n  run:\n{}\n  run-vm:\n{}",
        String::from_utf8_lossy(&run.stderr),
        String::from_utf8_lossy(&run_vm.stderr),
    );

    let _ = std::fs::remove_file(&lib_path);
    let _ = std::fs::remove_file(&main_path);
    for p in [&lib_path, &main_path] {
        if let Some(parent) = p.parent() {
            let _ = std::fs::remove_dir(parent);
        }
    }

    (run, run_vm)
}

fn check_fixture(rel: &str) {
    let path = workspace_root().join(rel);
    assert!(path.exists(), "fixture missing: {}", path.display());
    check_paths(rel, &path, false);
}

// ── Pure semantics ────────────────────────────────────────────────────

#[test]
fn managed_heap_round_trip() {
    // Phase 6.5 / UI-S0: every managed builtin, end to end, on BOTH
    // backends. This is the test the feature never had — the lowering
    // used to fabricate a `Const Unit` typed as `Weak`/`Unowned` and an
    // `ArcRetain` for `weak_create`, so a program could "pass" while
    // doing none of the work. Byte-identical stdout plus a zero exit is
    // what proves the VM now performs the same operations the
    // interpreter does.
    check_source(
        "managed_round_trip",
        r#"managed fn roundtrip() -> String:
    let a = heap_alloc_builtin(7)
    let w = weak_create_builtin(a)
    let opt = weak_load_builtin(w)
    let u = unowned_create_builtin(a)
    let back = unowned_load_builtin(u)
    let b = arc_retain_builtin(a)
    arc_release_builtin(b)
    "managed-ok"

main():
    println(roundtrip())
"#,
    );
}

#[test]
fn managed_weak_upgrade_reports_live_and_dead() {
    // `weak_load` must answer `Some` while the object is alive and
    // `None` once every strong reference is gone. The "dead" half is
    // the interesting one: it is the behaviour a fabricated `Weak`
    // could never produce, because there was no heap behind it.
    check_source(
        "managed_weak_upgrade",
        r#"managed fn live() -> String:
    let a = heap_alloc_builtin(1)
    let w = weak_create_builtin(a)
    let opt = weak_load_builtin(w)
    if opt.is_some():
        "live-some"
    else:
        "live-none"

managed fn dead() -> String:
    let a = heap_alloc_builtin(1)
    let w = weak_create_builtin(a)
    arc_release_builtin(a)
    let opt = weak_load_builtin(w)
    if opt.is_some():
        "dead-some"
    else:
        "dead-none"

main():
    println(live())
    println(dead())
"#,
    );
}

#[test]
fn managed_operations_refuse_wrong_shapes_loudly() {
    // The wrong-shape cases must FAIL, identically, on both backends —
    // and they must not merely agree on a silent success. `arc_retain`
    // on a non-Arc used to do nothing at all in the VM, and `weak_load`
    // on a non-Weak used to answer `None`, which reads exactly like
    // "freed". Runtime-failure stderr text is a documented boundary
    // (see the module comment), so this asserts the exit code and the
    // absence of the bogus success on stdout.
    let path = write_case(
        "managed_wrong_shape",
        r#"managed fn bad() -> String:
    let n = 5
    arc_retain_builtin(n)
    "should-not-reach"

main():
    println(bad())
"#,
    );
    let run = run_cli(&["run", &path.to_string_lossy()]);
    let run_vm = run_cli(&["run-vm", &path.to_string_lossy()]);
    assert_eq!(
        run.status.code(),
        run_vm.status.code(),
        "[managed_wrong_shape] exit codes differ: run={:?} run-vm={:?}\nrun stderr:\n{}\nrun-vm stderr:\n{}",
        run.status.code(),
        run_vm.status.code(),
        String::from_utf8_lossy(&run.stderr),
        String::from_utf8_lossy(&run_vm.stderr),
    );
    assert_ne!(
        run.status.code(),
        Some(0),
        "arc_retain on a non-Arc must fail loudly, not silently succeed.\nstdout:\n{}",
        String::from_utf8_lossy(&run.stdout),
    );
    assert!(
        !String::from_utf8_lossy(&run.stdout).contains("should-not-reach"),
        "a failing managed op must not let the program continue.\nstdout:\n{}",
        String::from_utf8_lossy(&run.stdout),
    );
}

#[test]
fn dangling_unowned_reference_traps_in_parity() {
    let path = write_case(
        "managed_dangling_unowned",
        r#"managed fn bad() -> String:
    let a = heap_alloc_builtin(5)
    let u = unowned_create_builtin(a)
    arc_release_builtin(a)
    unowned_load_builtin(u)
    "should-not-reach"

main():
    println(bad())
"#,
    );
    let native = run_cli(&["run", &path.to_string_lossy()]);
    let vm = run_cli(&["run-vm", &path.to_string_lossy()]);
    assert_eq!(native.status.code(), vm.status.code());
    assert_ne!(native.status.code(), Some(0));
    assert!(!String::from_utf8_lossy(&native.stdout).contains("should-not-reach"));
}

#[test]
fn weak_and_unowned_operations_refuse_wrong_shapes_loudly() {
    let weak_path = write_case(
        "managed_wrong_weak_shape",
        r#"managed fn bad() -> String:
    let a = heap_alloc_builtin(5)
    weak_load_builtin(a)
    "should-not-reach"

main():
    println(bad())
"#,
    );
    let weak_native = run_cli(&["run", &weak_path.to_string_lossy()]);
    let weak_vm = run_cli(&["run-vm", &weak_path.to_string_lossy()]);
    assert_eq!(weak_native.status.code(), weak_vm.status.code());
    assert_ne!(weak_native.status.code(), Some(0));
    assert!(!String::from_utf8_lossy(&weak_native.stdout).contains("should-not-reach"));

    let unowned_path = write_case(
        "managed_wrong_unowned_shape",
        r#"managed fn bad() -> String:
    let a = heap_alloc_builtin(5)
    unowned_load_builtin(a)
    "should-not-reach"

main():
    println(bad())
"#,
    );
    let unowned_native = run_cli(&["run", &unowned_path.to_string_lossy()]);
    let unowned_vm = run_cli(&["run-vm", &unowned_path.to_string_lossy()]);
    assert_eq!(unowned_native.status.code(), unowned_vm.status.code());
    assert_ne!(unowned_native.status.code(), Some(0));
    assert!(!String::from_utf8_lossy(&unowned_native.stdout).contains("should-not-reach"));
}

#[test]
fn arithmetic_and_bindings() {
    // NOTE: `print` takes String only; interpolating keeps the test on the
    // execution path instead of vacuously agreeing on a type error.
    check_source(
        "arithmetic",
        "fn add(a: Int, b: Int) -> Int:\n    a + b\n\nmain():\n    let x = add(20, 22)\n    print(\"{x}\")\n",
    );
}

#[test]
fn named_function_values_can_be_passed_and_called() {
    let path = write_case(
        "function_values",
        "fn add_one(value: Int) -> Int:\n    value + 1\n\nfn apply(callback: (Int) -> Int, value: Int) -> Int:\n    callback(value)\n\nmain():\n    let answer = apply(add_one, 41)\n    println(\"{answer}\")\n",
    );
    let path_text = path.to_string_lossy().to_string();
    let vm = run_cli(&["run-vm", &path_text]);
    check_paths("function_values", &path, true);

    assert_eq!(
        vm.status.code(),
        Some(0),
        "function-value VM fixture failed:\n{}",
        String::from_utf8_lossy(&vm.stderr)
    );
    assert_eq!(vm.stdout, b"42\n");
}

#[test]
fn branch_ordering() {
    // Post-branch code must run AFTER the branch on both paths.
    check_source(
        "branch_order",
        "main():\n    let x = 5\n    if x > 3:\n        print(\"big\")\n    else:\n        print(\"small\")\n    print(\"done\")\n",
    );
}

#[test]
fn while_loop() {
    check_source(
        "while_loop",
        "main():\n    let i = 0\n    while i < 3:\n        print(\"{i}\")\n        i = i + 1\n    print(\"done\")\n",
    );
}

#[test]
fn for_loop() {
    check_source(
        "for_loop",
        "main():\n    for n in [10, 20, 30]:\n        print(\"{n}\")\n",
    );
}

#[test]
fn match_statement() {
    check_source(
        "match_stmt",
        "main():\n    let x = 2\n    match x:\n        1: print(\"one\")\n        2: print(\"two\")\n        _: print(\"other\")\n    print(\"after\")\n",
    );
}

// ── ? and ?? observability ────────────────────────────────────────────

#[test]
fn coalesce_short_circuits() {
    // RHS must NOT evaluate when LHS is Some (no "rhs" on stdout).
    check_source(
        "coalesce_some",
        "fn eff() -> Int:\n    print(\"rhs\")\n    99\n\nmain():\n    let x: Option<Int> = Some(1)\n    print(\"{x ?? eff()}\")\n",
    );
}

#[test]
fn coalesce_none_evaluates_rhs() {
    check_source(
        "coalesce_none",
        "fn eff() -> Int:\n    print(\"rhs\")\n    99\n\nmain():\n    let x: Option<Int> = None\n    print(\"{x ?? eff()}\")\n",
    );
}

#[test]
fn logical_and_false_false() {
    // The specific corner where the old `icmp eq` catch-all diverged from
    // correct `&&` semantics: eq(false,false) = true, but false&&false = false.
    check_source(
        "and_false_false",
        "main():\n    let a = false\n    let b = false\n    print(\"{a && b}\")\n",
    );
}

#[test]
fn logical_or_false_false() {
    // Same corner for `||`: eq(false,false) = true, but false||false = false.
    check_source(
        "or_false_false",
        "main():\n    let a = false\n    let b = false\n    print(\"{a || b}\")\n",
    );
}

#[test]
fn logical_and_short_circuits() {
    // RHS must NOT evaluate when LHS is false (no "rhs" on stdout).
    check_source(
        "and_short_circuit",
        "fn eff() -> Bool:\n    print(\"rhs\")\n    true\n\nmain():\n    let a = false\n    print(\"{a && eff()}\")\n",
    );
}

#[test]
fn logical_or_short_circuits() {
    // RHS must NOT evaluate when LHS is true (no "rhs" on stdout).
    check_source(
        "or_short_circuit",
        "fn eff() -> Bool:\n    print(\"rhs\")\n    false\n\nmain():\n    let a = true\n    print(\"{a || eff()}\")\n",
    );
}

#[test]
fn break_exits_loop_early() {
    // Without a working `break`, this loop never terminates (harness
    // timeout); with it, output is exactly one line.
    check_source(
        "break_while",
        "main():\n    let i = 0\n    while true:\n        print(\"once\")\n        break\n        print(\"unreached\")\n",
    );
}

#[test]
fn break_exits_for_early() {
    check_source(
        "break_for",
        "main():\n    for n in [1, 2, 3, 4, 5]:\n        print(\"{n}\")\n        break\n    print(\"done\")\n",
    );
}

#[test]
fn continue_skips_iteration() {
    check_source(
        "continue_for",
        "main():\n    for n in [1, 2, 3]:\n        if n == 2:\n            continue\n        print(\"{n}\")\n    print(\"done\")\n",
    );
}

#[test]
fn try_propagates_and_prints() {
    check_source(
        "try_print",
        "find_user(id: Int) -> Option<Int>:\n    if id == 1:\n        Some(id)\n    else:\n        None\n\nget(id: Int) -> Option<Int>:\n    let x = find_user(id)?\n    Some(x + 1)\n\nmain():\n    print(\"{get(1)}\")\n    print(\"{get(99)}\")\n",
    );
}

#[test]
fn try_result_err() {
    check_source(
        "try_err",
        "fail() -> Result<Int, String>:\n    Err(\"boom\")\n\nget2() -> Result<Int, String>:\n    let x = fail()?\n    Ok(x + 1)\n\nmain():\n    print(\"{get2()}\")\n",
    );
}

// ── Aggregates, interpolation, const ──────────────────────────────────

#[test]
fn structs_and_interpolation() {
    check_source(
        "structs",
        "User:\n    name: String\n    age: Int\n\nmain():\n    let u = User { name: \"Bob\", age: 30 }\n    print(\"User: {u.name}, age {u.age}\")\n",
    );
}

#[test]
fn enums_and_match_expr() {
    check_source(
        "enums",
        "enum Dir:\n    North\n    South\n\ndescribe(d: Dir) -> String:\n    match d:\n        North: \"north\"\n        South: \"south\"\n\nmain():\n    print(describe(North))\n    print(describe(South))\n",
    );
}

#[test]
fn consts_and_lists() {
    check_source(
        "consts_lists",
        "const MAX: Int = 3\n\nmain():\n    let ns = [1, 2, 3, 4, 5]\n    print(\"{ns}\")\n    print(\"{MAX}\")\n",
    );
}

#[test]
fn constants_resolve_forward_and_across_imported_modules() {
    let main_path = write_case(
        "const_import_main",
        "import const_import_lib as config\n\nconst TOTAL: Int = config.SCALE + 1\n\nfn total() -> Int:\n    TOTAL\n\nmain():\n    let value = total()\n    println(\"{value}\")\n",
    );
    let lib_path = main_path
        .parent()
        .expect("temp main file has a parent")
        .join("const_import_lib.nv");
    std::fs::write(&lib_path, "export const SCALE: Int = 12\n").expect("write const module");
    let main_arg = main_path.to_string_lossy().to_string();
    let run = run_cli(&["run", &main_arg]);
    let run_vm = run_cli(&["run-vm", &main_arg]);
    assert!(
        run.status.success(),
        "run failed:\n{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&run.stdout), "13\n");
    assert!(
        run_vm.status.success(),
        "run-vm failed:\n{}",
        String::from_utf8_lossy(&run_vm.stderr)
    );
    assert_eq!(run.stdout, run_vm.stdout);
    assert_eq!(String::from_utf8_lossy(&run.stdout), "13\n");
    let _ = std::fs::remove_file(&main_path);
    let _ = std::fs::remove_file(&lib_path);
    if let Some(parent) = main_path.parent() {
        let _ = std::fs::remove_dir(parent);
    }
}

// ── Compile-error parity (shared diagnostic printer) ──────────────────

#[test]
fn compile_error_parity() {
    check_source(
        "type_error",
        "fn main():\n    let x: String = 42\n    print(x)\n",
    );
}

// ── Repo fixtures ─────────────────────────────────────────────────────

#[test]
fn fixture_m0_demo() {
    check_fixture("examples/m0_demo.nv");
}

/// enums_match fixture (payload enums, literals, guards, wildcards) driven
/// through a synthesized main — the fixture itself is a library file.
#[test]
fn fixture_enums_match() {
    let mut source =
        std::fs::read_to_string(workspace_root().join("tests/fixtures/enums_match/basic.nv"))
            .expect("read enums fixture");
    source.push_str(
        "\nmain():\n    print(\"{area(Circle(2.0))}\")\n    print(\"{area(Rectangle(3.0, 4.0))}\")\n    print(\"{direction_label(North)}\")\n    print(\"{direction_label(East)}\")\n    print(\"{classify_number(0)}\")\n    print(\"{classify_number(-5)}\")\n    print(\"{classify_number(7)}\")\n    print(\"{unwrap_or(Just(9), 0)}\")\n    print(\"{unwrap_or(Nothing, 0)}\")\n",
    );
    check_source("enums_match", &source);
}

/// result_option fixture (Option/Result/?/??) driven through main.
#[test]
fn fixture_result_option() {
    let mut source =
        std::fs::read_to_string(workspace_root().join("tests/fixtures/result_option/basic.nv"))
            .expect("read result_option fixture");
    source.push_str(
        "\nmain():\n    print(\"{greet_user(1)}\")\n    print(\"{greet_user(2)}\")\n    print(\"{double_parsed(\"x\")}\")\n    print(\"{process(\"x\")}\")\n    print(\"{name_or_default(1)}\")\n    print(\"{name_or_default(2)}\")\n",
    );
    check_source("result_option", &source);
}

#[test]
fn fixture_dashboard_nonui() {
    check_fixture("tests/fixtures/dashboard_nonui.nv");
}

#[test]
fn fixture_simple_vm_test() {
    check_fixture("tests/fixtures/simple_vm_test.nv");
}

// ── Multi-file concatenation (pre-module stopgap) ───────────────────────

#[test]
fn multi_file_lib_then_main() {
    // Library function defined in the FIRST file, used in the SECOND.
    // Both backends must agree exactly (exit, stdout, stderr).
    check_sources_multi(
        "multifile_ok",
        "fn add(a: Int, b: Int) -> Int:\n    a + b\n",
        "main():\n    print(\"{add(20, 22)}\")\n",
    );
}

#[test]
fn multi_file_error_names_owning_file() {
    // A type error in the SECOND file must name the second file — on
    // BOTH backends, byte-identically. This is the `owner_file` proof:
    // whole-unit spans mapped back to per-file labels.
    let (run, _) = check_sources_multi(
        "multifile_err",
        "fn add(a: Int, b: Int) -> Int:\n    a + b\n",
        "main():\n    let x: Int = \"not an int\"\n    print(\"{x}\")\n",
    );
    assert_eq!(run.status.code(), Some(1), "type error must exit 1");
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(
        stderr.contains("multifile_err.nv"),
        "diagnostic must name the owning file (multifile_err.nv), got:\n{stderr}"
    );
    assert!(
        !stderr.contains("multifile_err_lib.nv"),
        "diagnostic must NOT blame the clean library file, got:\n{stderr}"
    );
}
