//! Catalog-backed `Registry`: authenticated discovery via the signed v1
//! catalog, then hash-checked artifacts. No URL or credentials live in
//! `nestpkg.nvpm`.
//!
//! The catalog and root key may be read from an HTTPS base or from a local
//! registry clone (`<dir>/index/v1/catalog.json` + `<dir>/keys/`). Package
//! artifacts always come from the exact HTTPS URLs the signed catalog records,
//! so a local clone removes discovery network traffic without weakening the
//! artifact checks.
//!
//! Fail-closed policy: HTTPS only, allow-listed hosts (including redirects),
//! bounded response sizes, global timeout, pinned registry root fingerprint,
//! schema/expiry/rollback checks, manifest hash binding, publisher key binding,
//! archive hash and size checks. Everything is verified before bytes reach the
//! content store.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use ureq::{Agent, ResponseExt};

use crate::manifest::{self, SemVer};
use crate::registry::{IndexEntry, Registry};
use crate::registry_catalog::{
    fingerprint, parse_catalog, sha256_string, unhex, verify_catalog_signature, Catalog,
};
use crate::registry_config::{
    allowed_host, utc_now, MAX_ARCHIVE_BYTES, MAX_CATALOG_BYTES, MAX_KEY_BYTES,
    MAX_MANIFEST_BYTES, PINNED_ROOT_FINGERPRINT, REGISTRY_ID, ROOT_KEY_ID, TIMEOUT_SECS,
};

pub struct HttpIndex {
    /// HTTPS base for keys and catalog, or `None` for a local registry clone.
    base: Option<String>,
    /// Local registry clone root (contains `index/v1/` and `keys/`).
    dir: Option<PathBuf>,
    agent: Agent,
    catalog: Catalog,
}

fn normalize_base(base: &str) -> Result<String, String> {
    if !base.starts_with("https://") {
        return Err("registry base URL must be HTTPS".to_string());
    }
    let trimmed = base.trim_end_matches('/');
    if trimmed.len() <= "https://".len() {
        return Err("registry base URL has no host".to_string());
    }
    Ok(trimmed.to_string())
}

fn host_of(url: &str) -> Result<String, String> {
    if !url.starts_with("https://") {
        return Err(format!("registry URL must be HTTPS: {url}"));
    }
    let rest = &url["https://".len()..];
    let authority = rest
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("")
        .rsplit('@')
        .next()
        .unwrap_or("");
    let host = authority.split(':').next().unwrap_or("");
    if host.is_empty() {
        return Err(format!("registry URL has no host: {url}"));
    }
    Ok(host.to_string())
}

fn fetch_limited(
    agent: &Agent,
    url: &str,
    max_bytes: usize,
    label: &str,
) -> Result<Vec<u8>, String> {
    let host = host_of(url)?;
    if !allowed_host(&host) {
        return Err(format!("{label}: host `{host}` is not allowed"));
    }
    let mut response = agent
        .get(url)
        .call()
        .map_err(|error| format!("{label}: GET failed: {error}"))?;
    let final_host = response.get_uri().host().unwrap_or("").to_string();
    if !allowed_host(&final_host) {
        return Err(format!("{label}: redirect to disallowed host `{final_host}`"));
    }
    let bytes = response
        .body_mut()
        .read_to_vec()
        .map_err(|error| format!("{label}: body read failed: {error}"))?;
    if bytes.len() > max_bytes {
        return Err(format!(
            "{label}: response too large ({} bytes, limit {max_bytes})",
            bytes.len()
        ));
    }
    Ok(bytes)
}

fn read_file_limited(path: &Path, max_bytes: usize, label: &str) -> Result<Vec<u8>, String> {
    let bytes = fs::read(path).map_err(|e| format!("{label}: cannot read {}: {e}", path.display()))?;
    if bytes.len() > max_bytes {
        return Err(format!(
            "{label}: file too large ({} bytes, limit {max_bytes})",
            bytes.len()
        ));
    }
    Ok(bytes)
}

fn snapshot_state_path(store_root: &Path) -> PathBuf {
    store_root
        .join("registry-snapshots")
        .join(REGISTRY_ID)
}

fn check_and_record_snapshot(snapshot: u64, store_root: &Path) -> Result<(), String> {
    let path = snapshot_state_path(store_root);
    let known = fs::read_to_string(&path)
        .ok()
        .and_then(|text| text.trim().parse::<u64>().ok())
        .unwrap_or(0);
    if snapshot < known {
        return Err(format!(
            "catalog snapshot rollback rejected: index says {snapshot}, client has seen {known}"
        ));
    }
    if snapshot > known {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("cannot create snapshot dir: {e}"))?;
        }
        fs::write(&path, format!("{snapshot}\n"))
            .map_err(|e| format!("cannot record snapshot: {e}"))?;
    }
    Ok(())
}

impl HttpIndex {
    /// Load and authenticate the catalog from an HTTPS base URL.
    pub fn open(base: &str) -> Result<Self, String> {
        Self::open_remote_at(base, &crate::store::store_root())
    }

    /// Load and authenticate the catalog from a local registry clone.
    pub fn open_dir(dir: &Path) -> Result<Self, String> {
        Self::open_dir_at(dir, &crate::store::store_root())
    }

    fn open_remote_at(base: &str, store_root: &Path) -> Result<Self, String> {
        let base = normalize_base(base)?;
        let agent = agent();
        let catalog_bytes = fetch_limited(
            &agent,
            &format!("{base}/index/v1/catalog.json"),
            MAX_CATALOG_BYTES,
            "catalog",
        )?;
        let signature_hex = String::from_utf8(fetch_limited(
            &agent,
            &format!("{base}/index/v1/catalog.sig"),
            4096,
            "catalog signature",
        )?)
        .map_err(|e| format!("catalog signature is not UTF-8: {e}"))?;
        let public_hex = String::from_utf8(fetch_limited(
            &agent,
            &format!("{base}/keys/{ROOT_KEY_ID}.pub"),
            MAX_KEY_BYTES,
            "registry root key",
        )?)
        .map_err(|e| format!("registry root key is not UTF-8: {e}"))?;
        let catalog = authenticate(&catalog_bytes, &signature_hex, &public_hex, store_root)?;
        Ok(Self {
            base: Some(base),
            dir: None,
            agent,
            catalog,
        })
    }

    fn open_dir_at(dir: &Path, store_root: &Path) -> Result<Self, String> {
        let catalog_bytes = read_file_limited(
            &dir.join("index/v1/catalog.json"),
            MAX_CATALOG_BYTES,
            "catalog",
        )?;
        let signature_hex = String::from_utf8(read_file_limited(
            &dir.join("index/v1/catalog.sig"),
            4096,
            "catalog signature",
        )?)
        .map_err(|e| format!("catalog signature is not UTF-8: {e}"))?;
        let public_hex = String::from_utf8(read_file_limited(
            &dir.join("keys").join(format!("{ROOT_KEY_ID}.pub")),
            MAX_KEY_BYTES,
            "registry root key",
        )?)
        .map_err(|e| format!("registry root key is not UTF-8: {e}"))?;
        let catalog = authenticate(&catalog_bytes, &signature_hex, &public_hex, store_root)?;
        Ok(Self {
            base: None,
            dir: Some(dir.to_path_buf()),
            agent: agent(),
            catalog,
        })
    }

    /// Read a key from the active catalog location (URL or local clone).
    fn read_key(&self, key_id: &str) -> Result<String, String> {
        let label = "publisher key";
        let bytes = match (&self.base, &self.dir) {
            (Some(base), _) => fetch_limited(
                &self.agent,
                &format!("{base}/keys/{key_id}.pub"),
                MAX_KEY_BYTES,
                label,
            )?,
            (_, Some(dir)) => read_file_limited(
                &dir.join("keys").join(format!("{key_id}.pub")),
                MAX_KEY_BYTES,
                label,
            )?,
            _ => return Err("registry has no catalog location".to_string()),
        };
        String::from_utf8(bytes)
            .map(|text| text.trim().to_string())
            .map_err(|e| format!("{label} is not UTF-8: {e}"))
    }
}

fn agent() -> Agent {
    Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(TIMEOUT_SECS)))
        .build()
        .into()
}

fn authenticate(
    catalog_bytes: &[u8],
    signature_hex: &str,
    public_hex: &str,
    store_root: &Path,
) -> Result<Catalog, String> {
    let catalog = parse_catalog(catalog_bytes)?;
    if catalog.expires <= utc_now() {
        return Err(format!(
            "catalog snapshot {} has expired ({})",
            catalog.snapshot, catalog.expires
        ));
    }
    // The root is pinned out-of-band; a key served by the index cannot
    // bootstrap trust.
    if fingerprint(&unhex(public_hex)?) != PINNED_ROOT_FINGERPRINT {
        return Err("registry root key does not match the pinned fingerprint".to_string());
    }
    verify_catalog_signature(
        catalog_bytes,
        catalog.snapshot,
        signature_hex.trim(),
        public_hex.trim(),
    )?;
    check_and_record_snapshot(catalog.snapshot, store_root)?;
    Ok(catalog)
}

impl Registry for HttpIndex {
    fn versions(&self, name: &str) -> Result<Vec<SemVer>, String> {
        let mut versions: Vec<SemVer> = self
            .catalog
            .records
            .iter()
            .filter(|record| record.name == name && record.status == "active")
            .filter_map(|record| SemVer::parse(&record.version, 0).ok())
            .collect();
        versions.sort();
        versions.dedup();
        if versions.is_empty() {
            return Err(format!("index: unknown package `{name}`"));
        }
        Ok(versions)
    }

    fn entry(&self, name: &str, version: SemVer) -> Result<IndexEntry, String> {
        let wanted = version.to_string();
        let record = self
            .catalog
            .records
            .iter()
            .find(|record| record.name == name && record.version == wanted)
            .ok_or_else(|| format!("index: unknown version `{name}@{wanted}`"))?;

        // Manifest first: transitive dependencies are resolved from the exact
        // bytes the catalog binds, before any archive is downloaded.
        let manifest_bytes = fetch_limited(
            &self.agent,
            &record.manifest_url,
            MAX_MANIFEST_BYTES,
            "manifest",
        )?;
        if sha256_string(&manifest_bytes) != record.manifest_hash {
            return Err(format!("index: `{name}@{wanted}` manifest hash mismatch"));
        }
        let manifest_text = String::from_utf8(manifest_bytes)
            .map_err(|e| format!("index: `{name}@{wanted}` manifest is not UTF-8: {e}"))?;
        let manifest = manifest::parse_manifest(&manifest_text)
            .map_err(|e| format!("index: `{name}@{wanted}` bad manifest: {e}"))?;
        if manifest.package.name != name || manifest.package.version != version {
            return Err(format!(
                "index: `{name}@{wanted}` manifest names `{}({})`",
                manifest.package.name, manifest.package.version
            ));
        }

        let tarball = fetch_limited(
            &self.agent,
            &record.archive_url,
            MAX_ARCHIVE_BYTES,
            "archive",
        )?;
        if tarball.len() as u64 != record.archive_size {
            return Err(format!("index: `{name}@{wanted}` archive size mismatch"));
        }
        let content_hash = crate::registry::sha256_hex(&tarball);
        if content_hash != record.archive_hash {
            return Err(format!("index: `{name}@{wanted}` archive hash mismatch"));
        }

        let signature_hex = String::from_utf8(fetch_limited(
            &self.agent,
            &record.signature_url,
            4096,
            "package signature",
        )?)
        .map_err(|e| format!("index: `{name}@{wanted}` signature is not UTF-8: {e}"))?
        .trim()
        .to_string();
        let public_hex = self.read_key(&record.publisher_key_id)?;
        if fingerprint(&unhex(&public_hex)?) != record.publisher_key_fingerprint {
            return Err(format!(
                "index: `{name}@{wanted}` publisher key fingerprint mismatch"
            ));
        }

        Ok(IndexEntry {
            manifest,
            tarball,
            content_hash,
            signature_hex,
            key_id: record.publisher_key_id.clone(),
            pubkey_hex: public_hex,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_and_host_validation_is_strict() {
        assert_eq!(
            normalize_base("https://example.test/registry/").unwrap(),
            "https://example.test/registry"
        );
        assert!(normalize_base("http://example.test").is_err());
        assert_eq!(host_of("https://user@example.test:8443/a?b").unwrap(), "example.test");
        assert!(host_of("http://example.test").is_err());
        assert!(host_of("https:///missing").is_err());
    }

    #[test]
    fn default_allow_list_is_fail_closed() {
        assert!(allowed_host("raw.githubusercontent.com"));
        assert!(allowed_host("objects.githubusercontent.com"));
        assert!(!allowed_host("evil.example.test"));
    }

    #[test]
    fn a_local_registry_clone_authenticates_and_records_its_snapshot() {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/registry-production");
        let store = std::env::temp_dir().join(format!(
            "noct-local-catalog-test-{}",
            std::process::id()
        ));
        let index = HttpIndex::open_dir_at(&fixture, &store).unwrap();
        let snapshot = index.catalog.snapshot;
        assert!(snapshot > 0);
        assert!(!index.catalog.records.is_empty());
        // Re-opening is idempotent (same snapshot) and a rollback fails closed.
        let reopened = HttpIndex::open_dir_at(&fixture, &store).unwrap();
        assert_eq!(reopened.catalog.snapshot, snapshot);
        fs::write(
            snapshot_state_path(&store),
            format!("{}\n", snapshot.saturating_add(1)),
        )
        .unwrap();
        assert!(HttpIndex::open_dir_at(&fixture, &store).is_err());
        let _ = fs::remove_dir_all(&store);
    }
}
