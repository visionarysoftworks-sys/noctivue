//! `noct audit` — show dependency trust rows from the lockfile.
//!
//! [Phase 4 / M3] Reads trust columns that exist from day one
//! (P-003 §7): `name version tier signed_by audit-status`, computed
//! from lock data alone — no network, no re-derivation (the
//! `cxx-shim` experimental flag rides in the lock for exactly this
//! reason). The vulnerability-database column arrives in M5; until
//! then every row reports `unknown (no vuln database)`.
//!
//! [Phase 8 / M7] The tier column now also shows Experimental and the
//! foreign-runtime opt-in trust boundary; `opt_in` and `provenance`
//! columns come straight from the lock (never re-derived), so a
//! hand-edited lock cannot hide a tier-5 bridge or a changed signer.
//!
//! Row statuses:
//! - `path` sources: `local` (your tree — nothing to verify, by design).
//! - `registry`/`git` sources: `signed` (presence of `content:` +
//!   `signed_by:`, enforced at parse; VALUES are verified at fetch,
//!   not here).
//!
//! [Phase 6 / M5] `--require-signed` turns the presence check into an
//! enforceable gate for CI: every non-path entry must carry a sha256
//! content hash and a publisher key, and with `--trusted-keys <file>`
//! that key must appear in the project's trusted set. Path entries stay
//! `local` and are exempt — they are your tree, not a fetched artifact.
//!
//! Usage:
//!   noct audit [--advisories <file>] [--require-signed] [--trusted-keys <file>]

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

pub fn run(args: &[String]) -> i32 {
    let mut advisories_path: Option<String> = None;
    let mut trusted_keys_path: Option<String> = None;
    let mut require_signed = false;
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--require-signed" => require_signed = true,
            "--advisories" => match it.next() {
                Some(value) => advisories_path = Some(value.clone()),
                None => {
                    eprintln!("noct audit: --advisories requires a file path");
                    return 1;
                }
            },
            "--trusted-keys" => match it.next() {
                Some(value) => trusted_keys_path = Some(value.clone()),
                None => {
                    eprintln!("noct audit: --trusted-keys requires a file path");
                    return 1;
                }
            },
            _ => {
                if let Some(value) = arg.strip_prefix("--advisories=") {
                    if value.is_empty() {
                        eprintln!("noct audit: --advisories requires a file path");
                        return 1;
                    }
                    advisories_path = Some(value.to_string());
                } else if let Some(value) = arg.strip_prefix("--trusted-keys=") {
                    if value.is_empty() {
                        eprintln!("noct audit: --trusted-keys requires a file path");
                        return 1;
                    }
                    trusted_keys_path = Some(value.to_string());
                } else {
                    eprintln!(
                        "noct audit: unknown flag `{arg}` (usage: noct audit [--advisories <file>] [--require-signed] [--trusted-keys <file>])"
                    );
                    return 1;
                }
            }
        }
    }

    let lock_path = match crate::workspace::shared_lock_path(Path::new(".")) {
        Ok(Some(path)) => path,
        Ok(None) => Path::new("nestpkg.lock").to_path_buf(),
        Err(error) => {
            eprintln!("noct audit: {error}");
            return 1;
        }
    };
    let lock_text = match fs::read_to_string(&lock_path) {
        Ok(t) => t,
        Err(_) => {
            eprintln!("noct audit: no nestpkg.lock in current directory (run `noct add` first)");
            return 1;
        }
    };
    let lock = match crate::manifest::parse_lockfile(&lock_text) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("noct audit: invalid lockfile: {e}");
            return 1;
        }
    };

    let db = match advisories_path {
        None => None,
        Some(path) => match crate::advisory::load_database(Path::new(&path)) {
            Ok(db) => Some(db),
            Err(e) => {
                eprintln!("noct audit: invalid advisory database: {e}");
                return 1;
            }
        },
    };

    // A trusted-key file is one key-id per line; blank lines and `#`
    // comments are ignored so a project can document why a key is there.
    let trusted: Option<BTreeSet<String>> = match trusted_keys_path {
        None => None,
        Some(path) => match fs::read_to_string(Path::new(&path)) {
            Ok(text) => Some(
                text.lines()
                    .map(str::trim)
                    .filter(|line| !line.is_empty() && !line.starts_with('#'))
                    .map(str::to_string)
                    .collect(),
            ),
            Err(e) => {
                eprintln!("noct audit: cannot read trusted keys `{path}`: {e}");
                return 1;
            }
        },
    };

    let mut violations = Vec::new();
    match &db {
        None => println!(
            "{:<20} {:<10} {:<26} {:<12} {:<7} {:<24} {}",
            "name", "version", "tier", "signed_by", "opt_in", "provenance", "audit"
        ),
        Some(_) => println!(
            "{:<20} {:<10} {:<26} {:<12} {:<7} {:<24} {} {}",
            "name", "version", "tier", "signed_by", "opt_in", "provenance", "audit", "vulns"
        ),
    }

    for pkg in &lock.packages {
        let base_tier = pkg.tier.as_str();
        let mut tier = if pkg.experimental {
            format!("{base_tier} (experimental)")
        } else {
            base_tier.to_string()
        };
        if pkg.tier == crate::manifest::Tier::ForeignRuntime {
            tier.push_str(" (opt-in, outside default trust)");
        }
        let opt_in = if pkg.opt_in { "yes" } else { "-" };
        let provenance = match &pkg.integration {
            Some(integration) => {
                let record = integration.provenance.as_ref().map(|provenance| {
                    provenance.origin.as_ref().map_or_else(
                        || provenance.record.clone(),
                        |origin| format!("{} ({origin})", provenance.record),
                    )
                });
                match (&integration.descriptor, record.as_deref()) {
                    (
                        Some(crate::manifest::Descriptor::ForeignRuntime {
                            runtime,
                            version,
                            bindings,
                            ..
                        }),
                        Some(record),
                    ) => format!("{record} ({runtime} {version}; bindings {bindings})"),
                    (
                        Some(crate::manifest::Descriptor::ForeignRuntime {
                            runtime,
                            version,
                            bindings,
                            ..
                        }),
                        None,
                    ) => format!("{runtime} {version}; bindings {bindings}"),
                    (_, Some(record)) => record.to_string(),
                    (_, None) => "-".to_string(),
                }
            }
            None => "-".to_string(),
        };
        let is_path = matches!(pkg.source, crate::manifest::Source::Path(_));
        let (signed_by, status) = if is_path {
            ("-".to_string(), "local")
        } else {
            (
                pkg.signed_by.clone().unwrap_or_else(|| "-".to_string()),
                "signed",
            )
        };

        let vulns = db.as_ref().map(|db| {
            let hits = db.matching(&pkg.name, pkg.version);
            if hits.is_empty() {
                "clean".to_string()
            } else {
                hits.iter()
                    .map(|a| format!("{}({})", a.id, a.severity.as_str()))
                    .collect::<Vec<_>>()
                    .join(", ")
            }
        });

        match &vulns {
            None => println!(
                "{:<20} {:<10} {:<26} {:<12} {:<7} {:<24} {} (no vuln database)",
                pkg.name, pkg.version, tier, signed_by, opt_in, provenance, status
            ),
            Some(vulns) => println!(
                "{:<20} {:<10} {:<26} {:<12} {:<7} {:<24} {} {}",
                pkg.name, pkg.version, tier, signed_by, opt_in, provenance, status, vulns
            ),
        }

        if require_signed && !is_path {
            match &pkg.signed_by {
                None => violations.push(format!("{}: fetched package has no signed_by", pkg.name)),
                Some(key) => {
                    if let Some(trusted) = &trusted {
                        if !trusted.contains(key) {
                            violations
                                .push(format!("{}: signed by untrusted key `{key}`", pkg.name));
                        }
                    }
                }
            }
            match &pkg.content {
                Some(hash) if hash.starts_with("sha256:") => {}
                _ => violations.push(format!(
                    "{}: fetched package has no sha256 content hash",
                    pkg.name
                )),
            }
        }
    }

    if lock
        .packages
        .iter()
        .any(|pkg| pkg.tier == crate::manifest::Tier::ForeignRuntime)
    {
        println!(
            "noct audit: tier foreign-runtime is outside the default trust class; \
             direct opt_in is required, and runtime packaging/startup requirements \
             must be reviewed separately"
        );
    }

    if violations.is_empty() {
        0
    } else {
        for v in &violations {
            eprintln!("noct audit: {v}");
        }
        eprintln!(
            "noct audit: {} unsigned/untrusted dependency row(s) — refusing",
            violations.len()
        );
        1
    }
}
