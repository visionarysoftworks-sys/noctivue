use std::fs;
use std::path::Path;

pub fn run(args: &[String]) -> i32 {
    for arg in args {
        match arg.as_str() {
            "--locked" | "--frozen" => {}
            "-h" | "--help" => {
                println!("usage: noct check [--locked]");
                println!("Validate manifests and lockfile metadata without fetching or reading the package store.");
                return 0;
            }
            other => {
                eprintln!("noct check: unknown option `{other}` (usage: noct check [--locked])");
                return 1;
            }
        }
    }

    let workspace_manifest = match crate::workspace::workspace_manifest(Path::new(".")) {
        Ok(manifest) => manifest,
        Err(error) => {
            eprintln!("noct check: {error}");
            return 1;
        }
    };
    let manifest = match workspace_manifest {
        Some(manifest) => manifest,
        None => {
            let text = match fs::read_to_string("nestpkg.nvpm") {
                Ok(text) => text,
                Err(error) => {
                    eprintln!("noct check: no package or workspace manifest in the current directory: {error}");
                    return 1;
                }
            };
            match crate::workspace::parse_member_manifest(Path::new("."), &text) {
                Ok(manifest) => manifest,
                Err(error) => {
                    eprintln!("noct check: invalid manifest: {error}");
                    return 1;
                }
            }
        }
    };

    for dependency in manifest
        .dependencies
        .iter()
        .chain(&manifest.dev_dependencies)
    {
        let crate::manifest::Source::Path(source) = &dependency.source else {
            continue;
        };
        let path = match crate::workspace::resolve_path_dependency(
            Path::new("."),
            &dependency.name,
            source,
        ) {
            Ok(path) => path,
            Err(error) => {
                eprintln!("noct check: {error}");
                return 1;
            }
        };
        let package_path = path.join("nestpkg.nvpm");
        let package_text = match fs::read_to_string(&package_path) {
            Ok(text) => text,
            Err(error) => {
                eprintln!(
                    "noct check: path dependency `{}` has no readable manifest at {}: {error}",
                    dependency.name,
                    package_path.display()
                );
                return 1;
            }
        };
        let package = match crate::workspace::parse_member_manifest(&path, &package_text) {
            Ok(package) => package,
            Err(error) => {
                eprintln!(
                    "noct check: path dependency `{}` has an invalid manifest: {error}",
                    dependency.name
                );
                return 1;
            }
        };
        if package.package.name != dependency.name {
            eprintln!(
                "noct check: path dependency `{}` resolves to package `{}` at {}",
                dependency.name,
                package.package.name,
                path.display()
            );
            return 1;
        }
        if !crate::manifest::req_satisfied(dependency.req, package.package.version) {
            eprintln!(
                "noct check: path dependency `{}` version {} does not satisfy its manifest requirement",
                dependency.name, package.package.version
            );
            return 1;
        }
    }

    let lock_path = match crate::workspace::shared_lock_path(Path::new(".")) {
        Ok(Some(path)) => path,
        Ok(None) => Path::new("nestpkg.lock").to_path_buf(),
        Err(error) => {
            eprintln!("noct check: {error}");
            return 1;
        }
    };
    let needs_lock = manifest
        .dependencies
        .iter()
        .chain(&manifest.dev_dependencies)
        .any(|dependency| !matches!(dependency.source, crate::manifest::Source::Path(_)));
    let lock_text = match fs::read_to_string(&lock_path) {
        Ok(text) => text,
        Err(_) if !needs_lock => {
            println!("check: manifests are valid; no lockfile required");
            return 0;
        }
        Err(_) => {
            eprintln!(
                "noct check: lockfile missing at {} (run `noct add` to resolve dependencies)",
                lock_path.display()
            );
            return 1;
        }
    };
    let lock = match crate::manifest::parse_lockfile(&lock_text) {
        Ok(lock) => lock,
        Err(error) => {
            eprintln!(
                "noct check: invalid lockfile {}: {error}",
                lock_path.display()
            );
            return 1;
        }
    };
    let problems = crate::manifest::check_lock_current(&manifest, &lock);
    if !problems.is_empty() {
        eprintln!("noct check: lockfile is out of date:");
        for problem in problems {
            eprintln!("  - {problem}");
        }
        eprintln!("(run `noct add` to refresh it)");
        return 1;
    }
    println!(
        "check: manifests and {} are current (metadata-only)",
        lock_path.display()
    );
    0
}
