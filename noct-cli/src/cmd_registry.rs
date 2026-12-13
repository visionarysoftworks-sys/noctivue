//! Registry operations for publishers: `noct registry keys|verify|publish`.
//!
//! This is the real publication path for external libraries. It deliberately
//! leaves `noct publish` (dry-run only) untouched so existing dry-run tests keep
//! their meaning. Publishing is a separate, signed release operation: it never
//! happens from a project-repository commit or push.
//!
//! Transport uses the authenticated `gh` CLI (already trusted for GitHub auth,
//! TLS, redirects and uploads) rather than adding an HTTP/TLS dependency. The
//! registry is GitHub-hosted by policy, so this is an authenticated HTTPS
//! adapter behind this module, not a generic network client.
//!
//! Private seeds are read from `%APPDATA%/noctivue/registry-keys/` (or the
//! equivalent per-OS config dir) and are never written into a project or index.
//! The registry root fingerprint is pinned here, out-of-band; a key served by
//! the index cannot bootstrap trust.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use ed25519_dalek::{Signer, SigningKey};
use serde_json::{json, Value};

use crate::registry_catalog::{
    canonical_json, catalog_payload, fingerprint, hex, parse_catalog, sha256_string, unhex,
    verify_catalog_signature,
};
use crate::registry_config::{
    expires_from, utc_now, DEFAULT_REGISTRY_URL, DEFAULT_REPO, PINNED_ROOT_FINGERPRINT,
    PUBLISHER_KEY_ID as DEFAULT_PUBLISHER_KEY, REGISTRY_ID, ROOT_KEY_ID as DEFAULT_ROOT_KEY,
    SCHEMA,
};

pub fn run(args: &[String]) -> i32 {
    match args.first().map(String::as_str) {
        Some("keys") => cmd_keys(),
        Some("verify") => cmd_verify(&args[1..]),
        Some("publish") => cmd_publish(&args[1..]),
        Some("--help") | Some("-h") | None => {
            print_help();
            0
        }
        Some(other) => {
            eprintln!("error: unknown registry command `{other}`");
            print_help();
            1
        }
    }
}

fn print_help() {
    println!(
        "noct registry — signed external-library registry operations

USAGE:
    noct registry keys
    noct registry verify [--index <dir>] [--root-key <id>]
    noct registry publish <project> --index <dir> [--repo <owner/repo>] [--dry-run] [--yes]

COMMANDS:
    keys     Show pinned trust roots and the private-key directory (never secrets)
    verify   Verify a local signed catalog against the pinned production root
    publish  Publish one package as a signed Release plus a new signed snapshot

OPTIONS:
    --index <dir>        Local clone of the registry repository (or NOCT_REGISTRY_INDEX)
    --repo <owner/repo>  Registry repository (default: {DEFAULT_REPO})
    --root-key <id>      Catalog signer (default: {DEFAULT_ROOT_KEY})
    --publisher-key <id> Archive signer (default: {DEFAULT_PUBLISHER_KEY})
    --dry-run            Build and sign locally; do not upload or push
    --yes                Required to perform a real publish

Private seeds live at <config-dir>/noctivue/registry-keys/ and are never committed.
"
    );
}

// ── key storage and time ─────────────────────────────────────────────────────

fn registry_key_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("NOCT_REGISTRY_KEYS") {
        return PathBuf::from(dir);
    }
    #[cfg(windows)]
    {
        if let Ok(appdata) = std::env::var("APPDATA") {
            return PathBuf::from(appdata).join("noctivue").join("registry-keys");
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home)
                .join("Library/Application Support/noctivue/registry-keys");
        }
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    PathBuf::from(home).join(".config/noctivue/registry-keys")
}

/// Read a 32-byte Ed25519 seed from the protected config dir. An env override
/// (`NOCT_REGISTRY_ROOT_SEED` / `NOCT_REGISTRY_PUBLISHER_SEED`) is supported for
/// CI, but the value is still a secret and must never enter a manifest or lock.
fn private_seed(key_id: &str, env_name: &str) -> Result<[u8; 32], String> {
    let raw = if let Ok(value) = std::env::var(env_name) {
        value
    } else {
        let path = registry_key_dir().join(format!("{key_id}.seed"));
        fs::read_to_string(&path)
            .map_err(|e| format!("cannot read private key {}: {e} (expected at {})", key_id, path.display()))?
    };
    let bytes = unhex(&raw)?;
    let seed: [u8; 32] = bytes
        .try_into()
        .map_err(|_| format!("private key {key_id} is not 32 bytes"))?;
    Ok(seed)
}

fn public_key(seed: &[u8; 32]) -> [u8; 32] {
    SigningKey::from_bytes(seed).verifying_key().to_bytes()
}

// ── commands ─────────────────────────────────────────────────────────────────

fn cmd_keys() -> i32 {
    println!("registry: https://github.com/{DEFAULT_REPO}");
    println!("default HTTPS index: {DEFAULT_REGISTRY_URL}");
    println!("private key directory: {}", registry_key_dir().display());
    println!("pinned registry root: {PINNED_ROOT_FINGERPRINT}");
    println!("catalog signer key id: {DEFAULT_ROOT_KEY}");
    println!("publisher key id: {DEFAULT_PUBLISHER_KEY}");
    println!("private seeds are never printed or committed");
    0
}

fn cmd_verify(args: &[String]) -> i32 {
    let mut index: Option<PathBuf> = None;
    let mut root_key = DEFAULT_ROOT_KEY.to_string();
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if arg == "--index" && i + 1 < args.len() {
            index = Some(PathBuf::from(&args[i + 1]));
            i += 2;
        } else if let Some(value) = arg.strip_prefix("--index=") {
            index = Some(PathBuf::from(value));
            i += 1;
        } else if arg == "--root-key" && i + 1 < args.len() {
            root_key = args[i + 1].clone();
            i += 2;
        } else if let Some(value) = arg.strip_prefix("--root-key=") {
            root_key = value.to_string();
            i += 1;
        } else {
            eprintln!("error: unknown registry verify flag `{arg}`");
            return 1;
        }
    }
    let index = match index.or_else(|| std::env::var_os("NOCT_REGISTRY_INDEX").map(PathBuf::from)) {
        Some(path) => path,
        None => {
            eprintln!("error: --index <dir> (or NOCT_REGISTRY_INDEX) is required");
            return 1;
        }
    };
    match verify_index(&index, &root_key) {
        Ok(snapshot) => {
            println!("catalog ok: schema {SCHEMA}, snapshot {snapshot}, registry {REGISTRY_ID}");
            println!("signature verified against pinned root {PINNED_ROOT_FINGERPRINT}");
            0
        }
        Err(error) => {
            eprintln!("error: registry verification failed: {error}");
            1
        }
    }
}

fn verify_index(index: &Path, root_key: &str) -> Result<u64, String> {
    let catalog_path = index.join("index/v1/catalog.json");
    let signature_path = index.join("index/v1/catalog.sig");
    let canonical = fs::read(&catalog_path)
        .map_err(|e| format!("cannot read {}: {e}", catalog_path.display()))?;
    let catalog = parse_catalog(&canonical)?;
    let snapshot = catalog.snapshot;
    if catalog.expires <= utc_now() {
        return Err(format!("catalog snapshot {snapshot} has expired ({})", catalog.expires));
    }
    let public_path = index.join("keys").join(format!("{root_key}.pub"));
    let public_hex = fs::read_to_string(&public_path)
        .map_err(|e| format!("cannot read {}: {e}", public_path.display()))?;
    if fingerprint(&unhex(&public_hex)?) != PINNED_ROOT_FINGERPRINT {
        return Err("index root key does not match the pinned production fingerprint".to_string());
    }
    let signature_hex = fs::read_to_string(&signature_path)
        .map_err(|e| format!("cannot read {}: {e}", signature_path.display()))?;
    verify_catalog_signature(&canonical, snapshot, signature_hex.trim(), public_hex.trim())?;
    Ok(snapshot)
}

fn gh(args: &[&str]) -> Result<Vec<u8>, String> {
    let output = Command::new("gh")
        .args(args)
        .output()
        .map_err(|e| format!("cannot run gh: {e} (is the GitHub CLI installed?)"))?;
    if !output.status.success() {
        return Err(format!(
            "gh {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(output.stdout)
}

fn git(index: &Path, args: &[&str]) -> Result<(), String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(index)
        .args(args)
        .output()
        .map_err(|e| format!("cannot run git: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(())
}

fn cmd_publish(args: &[String]) -> i32 {
    let mut index: Option<PathBuf> = None;
    let mut repo = DEFAULT_REPO.to_string();
    let mut root_key = DEFAULT_ROOT_KEY.to_string();
    let mut publisher_key = DEFAULT_PUBLISHER_KEY.to_string();
    let mut project = PathBuf::from(".");
    let mut dry_run = false;
    let mut yes = false;
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if arg == "--index" && i + 1 < args.len() {
            index = Some(PathBuf::from(&args[i + 1]));
            i += 2;
        } else if let Some(value) = arg.strip_prefix("--index=") {
            index = Some(PathBuf::from(value));
            i += 1;
        } else if arg == "--repo" && i + 1 < args.len() {
            repo = args[i + 1].clone();
            i += 2;
        } else if let Some(value) = arg.strip_prefix("--repo=") {
            repo = value.to_string();
            i += 1;
        } else if arg == "--root-key" && i + 1 < args.len() {
            root_key = args[i + 1].clone();
            i += 2;
        } else if let Some(value) = arg.strip_prefix("--root-key=") {
            root_key = value.to_string();
            i += 1;
        } else if arg == "--publisher-key" && i + 1 < args.len() {
            publisher_key = args[i + 1].clone();
            i += 2;
        } else if let Some(value) = arg.strip_prefix("--publisher-key=") {
            publisher_key = value.to_string();
            i += 1;
        } else if arg == "--dry-run" {
            dry_run = true;
            i += 1;
        } else if arg == "--yes" {
            yes = true;
            i += 1;
        } else if arg.starts_with('-') {
            eprintln!("error: unknown registry publish flag `{arg}`");
            return 1;
        } else {
            project = PathBuf::from(arg);
            i += 1;
        }
    }
    let index = match index.or_else(|| std::env::var_os("NOCT_REGISTRY_INDEX").map(PathBuf::from)) {
        Some(path) => path,
        None => {
            eprintln!("error: --index <dir> (or NOCT_REGISTRY_INDEX) is required");
            return 1;
        }
    };
    match publish(&project, &index, &repo, &root_key, &publisher_key, dry_run, yes) {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("error: publish failed: {error}");
            1
        }
    }
}

fn publish(
    project: &Path,
    index: &Path,
    repo: &str,
    root_key: &str,
    publisher_key: &str,
    dry_run: bool,
    yes: bool,
) -> Result<(), String> {
    // 1. Validate the source package.
    let manifest_path = project.join("nestpkg.nvpm");
    let manifest_text = fs::read_to_string(&manifest_path)
        .map_err(|e| format!("cannot read {}: {e}", manifest_path.display()))?;
    let manifest = crate::manifest::parse_manifest(&manifest_text)
        .map_err(|e| format!("invalid manifest: {e}"))?;
    for dep in manifest
        .dependencies
        .iter()
        .chain(manifest.dev_dependencies.iter())
    {
        match &dep.source {
            crate::manifest::Source::Registry => {}
            crate::manifest::Source::Path(path) => {
                return Err(format!(
                    "published manifest `{}` has an unpublishable path dependency `{path}`",
                    dep.name
                ));
            }
            crate::manifest::Source::Git { url, .. } => {
                return Err(format!(
                    "published manifest `{}` has an unpublishable git dependency `{url}`",
                    dep.name
                ));
            }
        }
    }
    let name = manifest.package.name.clone();
    let version = manifest.package.version.to_string();

    // 2. Refuse to overwrite an existing name/version (immutable releases).
    let catalog_path = index.join("index/v1/catalog.json");
    let signature_path = index.join("index/v1/catalog.sig");
    let canonical = fs::read(&catalog_path)
        .map_err(|e| format!("cannot read {}: {e}", catalog_path.display()))?;
    let mut catalog: Value =
        serde_json::from_slice(&canonical).map_err(|e| format!("bad catalog JSON: {e}"))?;
    let parsed = parse_catalog(&canonical)?;
    let snapshot = parsed.snapshot;
    if parsed
        .records
        .iter()
        .any(|record| record.name == name && record.version == version)
    {
        return Err(format!(
            "{name}@{version} is already published; corrections require a new version"
        ));
    }

    // 3. Build the deterministic archive.
    let entries = crate::cmd_publish::collect_publish_entries(project, &manifest, &manifest_text, None)?;
    let entry_refs: Vec<(&str, &[u8])> = entries
        .iter()
        .map(|(path, bytes)| (path.as_str(), bytes.as_slice()))
        .collect();
    let tarball = crate::registry::pack(&entry_refs)?;
    let archive_hash = crate::registry::sha256_hex(&tarball);
    let manifest_hash = sha256_string(manifest_text.as_bytes());

    // 4. Sign with the publisher key (separate from the registry root).
    let publisher_seed = private_seed(publisher_key, "NOCT_REGISTRY_PUBLISHER_SEED")?;
    let publisher_public = public_key(&publisher_seed);
    let publisher_fingerprint = fingerprint(&publisher_public);
    let signing = SigningKey::from_bytes(&publisher_seed);
    let package_payload = crate::registry::sign_payload(
        &name,
        manifest.package.version,
        &archive_hash,
    );
    let signature = hex(&signing.sign(package_payload.as_bytes()).to_bytes());

    // 5. Build the immutable release record.
    let tag = format!("{name}-{version}");
    let base = format!("https://github.com/{repo}/releases/download/{tag}");
    let record = json!({
        "name": name,
        "version": version,
        "manifest_url": format!("{base}/manifest.nvpm"),
        "manifest_hash": manifest_hash,
        "archive_url": format!("{base}/pkg.bin"),
        "archive_hash": archive_hash,
        "archive_size": tarball.len(),
        "publisher_key_id": publisher_key,
        "publisher_key_fingerprint": publisher_fingerprint,
        "signature_url": format!("{base}/pkg.sig"),
        "status": "active"
    });

    println!("package: {name}@{version}");
    println!("archive: {archive_hash} ({} bytes)", tarball.len());
    println!("publisher: {publisher_key} ({publisher_fingerprint})");
    println!("release tag: {tag}");
    if dry_run {
        println!("dry run: nothing uploaded, catalog unchanged");
        return Ok(());
    }
    if !yes {
        return Err("real publication requires --yes (this uploads a Release and pushes a signed snapshot)".to_string());
    }

    // 6. Stage assets and create the immutable GitHub Release.
    let stage = std::env::temp_dir().join(format!("noct-registry-publish-{name}-{version}"));
    fs::create_dir_all(&stage).map_err(|e| format!("cannot create stage dir: {e}"))?;
    fs::write(stage.join("manifest.nvpm"), manifest_text.as_bytes())
        .map_err(|e| format!("cannot stage manifest: {e}"))?;
    fs::write(stage.join("pkg.bin"), &tarball).map_err(|e| format!("cannot stage archive: {e}"))?;
    fs::write(stage.join("pkg.sig"), format!("{signature}\n"))
        .map_err(|e| format!("cannot stage signature: {e}"))?;

    let stage_str = stage.to_string_lossy().to_string();
    let notes = format!("Noctivue package {name}@{version}, published by noct registry publish.");
    gh(&[
        "release",
        "create",
        &tag,
        "--repo",
        repo,
        "--title",
        &format!("{name} {version}"),
        "--notes",
        &notes,
        &format!("{stage_str}/manifest.nvpm"),
        &format!("{stage_str}/pkg.bin"),
        &format!("{stage_str}/pkg.sig"),
    ])?;

    // 7. Fetch the uploaded manifest back and bind its exact bytes.
    // `gh release view --json assets` exposes a GraphQL node id as `id`; the
    // REST asset endpoint needs the numeric id, available in `apiUrl`.
    let api_url = String::from_utf8_lossy(&gh(&[
        "release",
        "view",
        &tag,
        "--repo",
        repo,
        "--json",
        "assets",
        "--jq",
        ".assets[] | select(.name==\"manifest.nvpm\") | .apiUrl",
    ])?)
    .trim()
    .to_string();
    let asset_id = api_url.rsplit('/').next().unwrap_or("").to_string();
    if asset_id.is_empty() || !asset_id.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err("release created but manifest.nvpm asset id was not found".to_string());
    }
    let asset_path = format!("repos/{repo}/releases/assets/{asset_id}");
    let fetched = gh(&["api", "-H", "Accept: application/octet-stream", &asset_path])?;
    if sha256_string(&fetched) != manifest_hash {
        return Err("uploaded manifest hash does not match the local manifest".to_string());
    }

    // 8. Update, re-sign and install the catalog snapshot.
    let catalog_object = catalog
        .as_object_mut()
        .ok_or_else(|| "catalog root is not an object".to_string())?;
    let mut records: Vec<Value> = catalog_object
        .remove("packages")
        .and_then(|value| value.as_array().cloned())
        .ok_or_else(|| "catalog packages is not an array".to_string())?;
    records.push(record);
    records.sort_by(|a, b| {
        let key = |record: &Value| {
            (
                record["name"].as_str().unwrap_or("").to_string(),
                record["version"].as_str().unwrap_or("").to_string(),
            )
        };
        key(a).cmp(&key(b))
    });
    let next_snapshot = snapshot + 1;
    let created = utc_now();
    let expires = expires_from(&created, 180);
    let mut catalog_object = catalog_object.clone();
    catalog_object.insert("packages".to_string(), json!(records));
    catalog_object.insert("snapshot_version".to_string(), json!(next_snapshot));
    catalog_object.insert("created".to_string(), json!(created));
    catalog_object.insert("expires".to_string(), json!(expires));

    let new_catalog: Value = Value::Object(catalog_object);
    let new_canonical = canonical_json(&new_catalog)?;
    let root_seed = private_seed(root_key, "NOCT_REGISTRY_ROOT_SEED")?;
    let root_public = public_key(&root_seed);
    if fingerprint(&root_public) != PINNED_ROOT_FINGERPRINT {
        return Err("local root key does not match the pinned production fingerprint".to_string());
    }
    let root_signature = hex(
        &SigningKey::from_bytes(&root_seed)
            .sign(catalog_payload(&new_canonical, next_snapshot).as_bytes())
            .to_bytes(),
    );
    verify_catalog_signature(
        &new_canonical,
        next_snapshot,
        &root_signature,
        &hex(&root_public),
    )?;

    // Archive the previous snapshot before overwriting it.
    let history = index
        .join("index/v1/history")
        .join(format!("snapshot-{snapshot}"));
    fs::create_dir_all(&history).map_err(|e| format!("cannot create history dir: {e}"))?;
    fs::copy(&catalog_path, history.join("catalog.json"))
        .map_err(|e| format!("cannot archive catalog: {e}"))?;
    fs::copy(&signature_path, history.join("catalog.sig"))
        .map_err(|e| format!("cannot archive signature: {e}"))?;
    fs::write(&catalog_path, &new_canonical).map_err(|e| format!("cannot write catalog: {e}"))?;
    fs::write(&signature_path, format!("{root_signature}\n"))
        .map_err(|e| format!("cannot write catalog signature: {e}"))?;
    verify_index(index, root_key)?;

    // 9. Commit and push the signed snapshot.
    git(index, &["add", "-A"])?;
    let message = format!("Publish {name}@{version} (catalog snapshot {next_snapshot})");
    git(index, &["commit", "-m", &message])?;
    git(index, &["push", "origin", "main"])?;
    let _ = fs::remove_dir_all(&stage);

    println!("published {name}@{version} as release {tag}");
    println!("catalog snapshot {next_snapshot} signed by {root_key} and pushed");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_bytes_match_the_documented_rules() {
        let value = json!({ "z": 1, "a": { "b": 2 } });
        assert_eq!(
            String::from_utf8(canonical_json(&value).unwrap()).unwrap(),
            "{\"a\":{\"b\":2},\"z\":1}"
        );
        assert!(canonical_json(&json!({ "n": 1.5 })).is_err());
    }

    #[test]
    fn freshness_timestamps_are_fixed_width_utc() {
        let now = utc_now();
        assert_eq!(now.len(), 20);
        assert!(now.ends_with('Z'));
        let expires = expires_from(&now, 180);
        assert_eq!(expires.len(), 20);
        assert!(expires > now);
    }
}
