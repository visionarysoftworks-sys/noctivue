//! CLI tests for `noct lint` L-001 (stdlib/PROPOSALS.md P-002).
//!
//! L-001 (default-on): a non-final bare-`Ident` match arm naming a
//! visible enum variant is a binding that matches everything, not a
//! variant test. Warnings go to stderr; exit code stays 0 on
//! warnings. The two repo fixtures with genuine instances of the bug
//! pin the corpus audit (2 + 3 = the predicted 5 fires).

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
        .join("..")
        .canonicalize()
        .expect("workspace root")
}

const CASE_TIMEOUT_SECS: u64 = 10;

fn run_cli(args: &[&str]) -> Output {
    let child = Command::new(noct_bin())
        .args(args)
        .current_dir(workspace_root())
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
            "TIMEOUT (>{CASE_TIMEOUT_SECS}s): `noct {}` hung",
            args.join(" ")
        ),
    }
}

fn write_case(name: &str, source: &[u8]) -> PathBuf {
    let id = COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("noctivue-lint-{}-{id}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let path = dir.join(format!("{name}.nv"));
    let mut f = std::fs::File::create(&path).expect("create temp file");
    f.write_all(source).expect("write temp file");
    path
}

fn cleanup(path: &PathBuf) {
    let _ = std::fs::remove_file(path);
    if let Some(parent) = path.parent() {
        let _ = std::fs::remove_dir(parent);
    }
}

fn lint_ok(path: &PathBuf) -> Output {
    let s = path.to_string_lossy().to_string();
    let out = run_cli(&["lint", &s]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "lint must exit 0 on warnings. stderr:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    out
}

// ── Cases ───────────────────────────────────────────────────────────────────

const PROBE: &[u8] = b"enum Direction:\n    North\n    South\n\nfn direction_label(d: Direction) -> String:\n    match d:\n        North:\n            \"up\"\n        South:\n            \"down\"\n        _:\n            \"?\"\n";

#[test]
fn lint_l001_fires_on_nonfinal_variant_named_binding() {
    let path = write_case("probe", PROBE);
    let out = lint_ok(&path);
    let stderr = String::from_utf8_lossy(&out.stderr);
    for name in ["North", "South"] {
        assert!(
            stderr.contains("DOCKET L-001"),
            "must fire as L-001, got:\n{stderr}"
        );
        assert!(
            stderr.contains(&format!("`{name}` here is a binding")),
            "must fire on {name}, got:\n{stderr}"
        );
    }
    assert!(
        stderr.contains("arms below this one are unreachable"),
        "must carry the note, got:\n{stderr}"
    );
    assert!(
        stderr.contains("match the variant with `North():`"),
        "must carry the fix, got:\n{stderr}"
    );
    cleanup(&path);
}

#[test]
fn lint_l001_silent_on_correct_shapes() {
    // Variant() arms, trailing-None idiom, `_`, and ordinary
    // bindings are all silent — the rule fires only on the trap.
    let src = b"fn label_ok(d: Direction) -> String:\n    match d:\n        North():\n            \"up\"\n        _:\n            \"?\"\n\nfn get(o: Option<Int>) -> Int:\n    match o:\n        Some(v):\n            v\n        None:\n            0\n\nfn find(xs: List<Int>) -> Int:\n    match xs:\n        []:\n            0\n        x:\n            x\n";
    let path = write_case("silent", src);
    let with_enum = [
        b"enum Direction:\n    North\n    South\n\n".to_vec(),
        src.to_vec(),
    ]
    .concat();
    std::fs::write(&path, with_enum).expect("rewrite with enum");
    let out = lint_ok(&path);
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        "",
        "correct shapes must be silent, got:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    cleanup(&path);
}

#[test]
fn lint_l001_fires_on_known_fixture_bugs() {
    // Corpus audit (P-002): only the intentionally-buggy complex fixture
    // should fire (North/South/East bare-identifier catches).
    let root = workspace_root();
    let basic = root.join("tests/fixtures/enums_match/basic.nv");
    let complex = root.join("tests/fixtures/m1_complex_test.nv");

    // basic.nv is semantically-correct (uses explicit unit-variant patterns).
    let s = basic.to_string_lossy().to_string();
    let out = run_cli(&["lint", &s]);
    assert_eq!(out.status.code(), Some(0));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(
        stderr.matches("DOCKET L-001").count(),
        0,
        "expected no L001 fires in {}, got:\n{stderr}",
        basic.display()
    );

    let expected = vec!["North", "South", "East"];
    let s = complex.to_string_lossy().to_string();
    let out = run_cli(&["lint", &s]);
    assert_eq!(out.status.code(), Some(0));
    let stderr = String::from_utf8_lossy(&out.stderr);
    let fires = stderr.matches("DOCKET L-001").count();
    assert_eq!(
        fires,
        expected.len(),
        "expected {} fires in {}, got:\n{stderr}",
        expected.len(),
        complex.display()
    );
    for name in expected {
        assert!(
            stderr.contains(&format!("`{name}` here is a binding")),
            "missing {name} in:\n{stderr}"
        );
    }
}

#[test]
fn lint_fix_applies_l001_autofix() {
    let path = write_case("fix", PROBE);
    let s = path.to_string_lossy().to_string();
    let out = run_cli(&["lint", "--fix", &s]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "got:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let fixed = std::fs::read_to_string(&path).expect("re-read fixed file");
    // The bare `North:` and `South:` arms should now be `North():` and `South():`.
    assert!(fixed.contains("North():"), "expected North(): in:\n{fixed}");
    assert!(fixed.contains("South():"), "expected South(): in:\n{fixed}");
    cleanup(&path);
}

#[test]
fn lint_l002_fires_on_unused_import() {
    let src =
        b"import tank::engine\nimport tank::sprite as Sprite\n\nmain():\n    println(\"hi\")\n";
    let path = write_case("unused_import", src);
    let s = path.to_string_lossy().to_string();
    let out = run_cli(&["lint", &s]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "lint must exit 0 on warnings. stderr:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("DOCKET L-002"),
        "got:\n{stderr}"
    );
    assert!(stderr.contains("unused import `engine`"), "got:\n{stderr}");
    assert!(stderr.contains("unused import `Sprite`"), "got:\n{stderr}");
    cleanup(&path);
}

#[test]
fn lint_l002_silent_when_import_is_used() {
    // Expression use, type use, and struct-literal construction all count.
    let src = b"import tank::engine\nimport tank::Sprite\n\nfn draw(s: Sprite) -> Int:\n    engine(1)\n\nmain():\n    let s = Sprite { id: 1 }\n    println(draw(s))\n";
    let path = write_case("used_import", src);
    let s = path.to_string_lossy().to_string();
    let out = run_cli(&["lint", &s]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        "",
        "used imports must be silent, got:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    cleanup(&path);
}

#[test]
fn lint_l002_silent_on_used_builtin_package_import() {
    // `@ui` binds `ui`; both `ui.foo` and qualified `ui::...` uses count.
    let src = b"import @ui\n\nfn draw(bounds: ui::canvas::Rect) -> ui::widget::Widget:\n    ui::canvas.rgb(0, 0, 0)\n\nmain():\n    println(ui.text)\n";
    let path = write_case("used_builtin_import", src);
    let s = path.to_string_lossy().to_string();
    let out = run_cli(&["lint", &s]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        "",
        "used @ui import must be silent, got:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    cleanup(&path);
}

#[test]
fn lint_l002_reports_builtin_import_by_local_name() {
    let src = b"import @ui\n\nmain():\n    println(\"hi\")\n";
    let path = write_case("unused_builtin_import", src);
    let s = path.to_string_lossy().to_string();
    let out = run_cli(&["lint", &s]);
    assert_eq!(out.status.code(), Some(0));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("unused import `ui`"),
        "builtin import must report its local name `ui`, got:\n{stderr}"
    );
    assert!(
        !stderr.contains("unused import `@ui`"),
        "builtin marker must not leak into the warning, got:\n{stderr}"
    );
    cleanup(&path);
}

#[test]
fn lint_json_reports_machine_readable_warnings() {
    let path = write_case("json", PROBE);
    let s = path.to_string_lossy().to_string();
    let out = run_cli(&["lint", "--json", &s]);
    assert_eq!(out.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.starts_with('[') && stdout.trim_end().ends_with(']'),
        "got:\n{stdout}"
    );
    assert!(stdout.contains("\"rule\":\"L-001\""), "got:\n{stdout}");
    assert!(stdout.contains("\"line\":"), "got:\n{stdout}");
    assert!(stdout.contains("North"), "got:\n{stdout}");
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        "",
        "stderr must stay clean for piping, got:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    cleanup(&path);
}

// ── L-003: missing docs on public items (default-off style rule) ─────────────

const STYLE_PROBE: &[u8] = b"/// Documented helper.\nexport fn documented(x: Int) -> Int:\n    x\n\nexport fn bare(x: Int) -> Int:\n    x\n\nfn private_no_docs(x: Int) -> Int:\n    x\n";

#[test]
fn lint_l003_off_by_default() {
    // Without --style, undocumented public items are silent.
    let path = write_case("style_off", STYLE_PROBE);
    let s = path.to_string_lossy().to_string();
    let out = run_cli(&["lint", &s]);
    assert_eq!(out.status.code(), Some(0));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        !stderr.contains("L-003"),
        "L-003 must be default-off, got:\n{stderr}"
    );
    cleanup(&path);
}

#[test]
fn lint_l003_style_flags_undocumented_public_items() {
    let path = write_case("style_on", STYLE_PROBE);
    let s = path.to_string_lossy().to_string();
    let out = run_cli(&["lint", "--style", &s]);
    assert_eq!(out.status.code(), Some(0));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("DOCKET L-003"), "got:\n{stderr}");
    assert!(
        stderr.contains("public function `bare` is missing documentation"),
        "must fire on undocumented export, got:\n{stderr}"
    );
    assert!(
        stderr.contains("consecutive `///` doc"),
        "must carry the note, got:\n{stderr}"
    );
    assert!(
        stderr.contains("add `/// ...` lines directly above"),
        "must carry the help, got:\n{stderr}"
    );
    assert!(
        !stderr.contains("`documented`"),
        "documented items must be clean, got:\n{stderr}"
    );
    assert!(
        !stderr.contains("`private_no_docs`"),
        "private items must never be flagged, got:\n{stderr}"
    );
    cleanup(&path);
}

#[test]
fn lint_l003_style_covers_struct_enum_trait_members() {
    let src = b"/// Has docs.\nexport struct HasDocs:\n    /// Field docs.\n    id: Int\n    name: String\n\nexport enum Bare:\n    North\n    South\n\n/// Speaker docs.\nexport trait Speaker:\n    /// Speak docs.\n    fn speak(msg: String) -> String\n    fn silent_method(x: Int) -> Int\n";
    let path = write_case("style_members", src);
    let s = path.to_string_lossy().to_string();
    // `--include-style` is the long alias for `--style`.
    let out = run_cli(&["lint", "--include-style", &s]);
    assert_eq!(out.status.code(), Some(0));
    let stderr = String::from_utf8_lossy(&out.stderr);
    for needle in [
        "public struct field `name` is missing",
        "public enum `Bare` is missing documentation",
        "public enum variant `North` is missing",
        "public enum variant `South` is missing",
        "public trait method `silent_method` is missing",
    ] {
        assert!(
            stderr.contains(needle),
            "must flag {needle}, got:\n{stderr}"
        );
    }
    for clean in ["`HasDocs`", "`id`", "`Speaker`", "`speak`"] {
        let needle = format!("{clean} is missing documentation");
        assert!(
            !stderr.contains(&needle),
            "documented {clean} must be clean, got:\n{stderr}"
        );
    }
    cleanup(&path);
}

#[test]
fn lint_l003_json_shape_matches_existing_rules() {
    let path = write_case("style_json", STYLE_PROBE);
    let s = path.to_string_lossy().to_string();
    let out = run_cli(&["lint", "--style", "--json", &s]);
    assert_eq!(out.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("\"rule\":\"L-003\""), "got:\n{stdout}");
    assert!(stdout.contains("\"line\":"), "got:\n{stdout}");
    assert!(stdout.contains("\"details\":"), "got:\n{stdout}");
    assert!(
        stdout.contains("`bare` is missing documentation"),
        "got:\n{stdout}"
    );
    assert!(
        !stdout.contains("private_no_docs"),
        "private items must never be flagged, got:\n{stdout}"
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        "",
        "stderr must stay clean for piping, got:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    cleanup(&path);
}
