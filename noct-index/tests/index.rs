//! Integration tests for `noct-index` against the fixture workspace.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use noct_index::{BuildReport, Index, IndexOptions, Symbol, SymbolKind};

fn ws_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("ws")
}

fn canonical(path: &Path) -> PathBuf {
    fs::canonicalize(path).expect("canonicalize fixture path")
}

fn options_for(root: &Path) -> IndexOptions {
    IndexOptions {
        roots: vec![root.to_path_buf()],
        package_roots: vec![root.join("packages")],
        ..IndexOptions::default()
    }
}

fn options() -> IndexOptions {
    options_for(&ws_root())
}

fn build() -> (Index, BuildReport) {
    Index::build(&options()).expect("build fixture index")
}

fn package_file(package: &str, file: &str) -> PathBuf {
    canonical(
        &ws_root()
            .join("packages")
            .join(package)
            .join("lib")
            .join(file),
    )
}

fn find_kind<'a>(symbols: &'a [&'a Symbol], name: &str, kind: SymbolKind) -> &'a Symbol {
    symbols
        .iter()
        .copied()
        .find(|symbol| symbol.name == name && symbol.kind == kind)
        .unwrap_or_else(|| panic!("missing {kind:?} symbol `{name}`"))
}

#[test]
fn extracts_symbols_per_file() {
    let (index, report) = build();
    assert_eq!(report.files_indexed, 4);
    assert!(!report.truncated);

    let shapes = package_file("mathkit", "shapes.nv");
    let symbols = index.document_symbols(&shapes);

    let point = find_kind(&symbols, "Point", SymbolKind::Struct);
    assert!(point.exported);
    assert_eq!(point.doc.as_deref(), Some("A point in two dimensions."));
    let x = find_kind(&symbols, "x", SymbolKind::Field);
    assert_eq!(x.container.as_deref(), Some("Point"));
    assert_eq!(x.signature, "Int");
    find_kind(&symbols, "Circle", SymbolKind::Variant);
    find_kind(&symbols, "Empty", SymbolKind::Variant);
    find_kind(&symbols, "length", SymbolKind::Method);
    find_kind(&symbols, "impl Point", SymbolKind::Impl);
    find_kind(&symbols, "helpers", SymbolKind::Mod);
    find_kind(&symbols, "bump", SymbolKind::Function);

    let area = find_kind(&symbols, "area", SymbolKind::Function);
    assert!(area.exported);
    assert_eq!(area.doc.as_deref(), Some("Area of a square."));
    let hidden = find_kind(&symbols, "hidden", SymbolKind::Function);
    assert!(!hidden.exported);

    let app = package_file("app", "main.nv");
    let app_symbols = index.document_symbols(&app);
    find_kind(&app_symbols, "mathkit", SymbolKind::Import);
    find_kind(&app_symbols, "format", SymbolKind::Import);
    find_kind(&app_symbols, "main", SymbolKind::Function);

    let entry = index.file(&shapes).expect("shapes indexed");
    let package_root = canonical(&ws_root().join("packages").join("mathkit"));
    assert_eq!(entry.package_root.as_deref(), Some(package_root.as_path()));
    assert_eq!(entry.imports.len(), 0);
}

#[test]
fn definition_resolves_through_imports() {
    let (index, _) = build();
    let app = package_file("app", "main.nv");

    let greet = index.definition("greet", &app);
    assert_eq!(greet.len(), 1);
    assert_eq!(greet[0].path, package_file("textkit", "format.nv"));
    assert_eq!(greet[0].kind, SymbolKind::Function);

    let double = index.definition("double", &app);
    assert_eq!(double.len(), 1);
    assert_eq!(double[0].path, package_file("mathkit", "main.nv"));

    // Reachable transitively: app -> mathkit::main -> mathkit::shapes.
    let point = index.definition("Point", &app);
    assert_eq!(point.len(), 1);
    assert_eq!(point[0].path, package_file("mathkit", "shapes.nv"));
    assert_eq!(point[0].kind, SymbolKind::Struct);

    // File-local declarations shadow imports.
    let main = index.definition("main", &app);
    assert_eq!(main.len(), 1);
    assert_eq!(main[0].path, app);

    assert!(index.definition("does-not-exist", &app).is_empty());
}

#[test]
fn workspace_prefix_search_is_ordered() {
    let (index, _) = build();
    let points = index.symbols("Poi");
    assert_eq!(points.len(), 1);
    assert_eq!(points[0].name, "Point");
    assert_eq!(points[0].path, package_file("mathkit", "shapes.nv"));

    let all = index.symbols("");
    assert!(all.len() > 10);
    for pair in all.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        assert!(
            (a.path.as_path(), a.span.start, a.span.end, a.name.as_str())
                <= (b.path.as_path(), b.span.start, b.span.end, b.name.as_str()),
            "symbols must be ordered by path then span"
        );
    }
}

#[test]
fn members_lists_children() {
    let (index, _) = build();
    let names = |container: &str| -> Vec<String> {
        index
            .members(container)
            .iter()
            .map(|symbol| symbol.name.clone())
            .collect()
    };
    assert_eq!(names("Point"), vec!["x", "y", "length"]);
    assert_eq!(names("Shape"), vec!["Circle", "Square", "Empty"]);
    assert_eq!(names("helpers"), vec!["bump"]);
}

#[test]
fn importers_are_reverse_dependencies() {
    let (index, _) = build();
    let shapes = package_file("mathkit", "shapes.nv");
    let math_main = package_file("mathkit", "main.nv");
    let app_main = package_file("app", "main.nv");

    assert_eq!(
        index.importers(&shapes),
        vec![math_main.as_path()],
        "only the package entry imports shapes directly"
    );
    assert_eq!(index.importers(&math_main), vec![app_main.as_path()]);
}

#[test]
fn excludes_and_max_files_bound_the_scan() {
    let target = ws_root().join("target").join("generated.nv");
    let (index, report) = build();
    assert!(index.file(&target).is_none());
    assert!(index.document_symbols(&target).is_empty());
    assert!(index.symbols("generated").is_empty());
    assert_eq!(report.files_indexed, 4);

    let mut excluded = options();
    excluded.excludes.push(String::from("textkit"));
    let (index, report) = Index::build(&excluded).expect("build with extra exclude");
    assert_eq!(report.files_indexed, 3);
    assert!(index
        .document_symbols(&package_file("textkit", "format.nv"))
        .is_empty());

    let mut capped = options();
    capped.max_files = 2;
    let (index, report) = Index::build(&capped).expect("build with cap");
    assert_eq!(index.files().len(), 2);
    assert_eq!(report.files_indexed, 2);
    assert_eq!(report.files_skipped, 2);
    assert!(report.truncated);

    let mut capped = options();
    capped.max_files = 0;
    let (index, report) = Index::build(&capped).expect("build with zero cap");
    assert!(index.files().is_empty());
    assert_eq!(report.files_skipped, 4);
    assert!(report.truncated);
}

#[test]
fn update_file_returns_changed_file_and_importers() {
    let workspace = temp_workspace("update");
    copy_dir(&ws_root(), &workspace);
    let (mut index, _) = Index::build(&options_for(&workspace)).expect("build copied workspace");

    let shapes = canonical(&workspace.join("packages/mathkit/lib/shapes.nv"));
    let math_main = canonical(&workspace.join("packages/mathkit/lib/main.nv"));
    let app_main = canonical(&workspace.join("packages/app/lib/main.nv"));
    let app_before = index.file(&app_main).expect("app entry").clone();
    let math_before = index.file(&math_main).expect("math entry").clone();

    assert!(
        index.update_file(&shapes).is_empty(),
        "unchanged content must not invalidate anything"
    );

    let mut source = fs::read_to_string(&shapes).expect("read shapes");
    source.push_str("\n/// Extra helper.\nexport fn extra() -> Int:\n    1\n");
    fs::write(&shapes, source).expect("write shapes");

    let changed = index.update_file(&shapes);
    assert_eq!(
        changed,
        vec![shapes.clone(), math_main.clone(), app_main.clone()]
    );

    let extra = index.definition("extra", &math_main);
    assert_eq!(extra.len(), 1);
    assert_eq!(extra[0].path, shapes);

    assert!(
        index.update_file(&shapes).is_empty(),
        "a second update without a content change is a no-op"
    );

    // Other entries are untouched by an incremental update.
    assert_eq!(index.file(&app_main), Some(&app_before));
    assert_eq!(index.file(&math_main), Some(&math_before));

    fs::remove_dir_all(&workspace).ok();
}

#[test]
fn builds_and_queries_are_deterministic() {
    let (first, _) = build();
    let (second, _) = build();
    let key = |symbol: &Symbol| {
        (
            symbol.path.clone(),
            symbol.span.start,
            symbol.span.end,
            symbol.name.clone(),
        )
    };
    let left: Vec<_> = first.symbols("").iter().map(|symbol| key(symbol)).collect();
    let right: Vec<_> = second
        .symbols("")
        .iter()
        .map(|symbol| key(symbol))
        .collect();
    assert_eq!(left, right);
}

// ── Temp workspace helpers ──────────────────────────────────────────────────

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn temp_workspace(label: &str) -> PathBuf {
    let id = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "noct-index-test-{label}-{}-{id}",
        std::process::id()
    ));
    if dir.exists() {
        fs::remove_dir_all(&dir).expect("clean temp workspace");
    }
    dir
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("create temp directory");
    for entry in fs::read_dir(from).expect("read fixture directory") {
        let entry = entry.expect("fixture entry");
        let target = to.join(entry.file_name());
        if entry.file_type().expect("fixture file type").is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), &target).expect("copy fixture file");
        }
    }
}
