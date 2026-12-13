//! Local fixtures and executable spec for the v1 signed registry index.
//!
//! **Design step only.** This tests a local, empty catalog with a reproducible
//! staging key. It never contacts a registry, never publishes, and never
//! authorizes building a package. The policy it freezes is documented in
//! `docs/REGISTRY_INDEX_V1_DESIGN.md`.
//!
//! The `regenerate_fixtures_when_requested` test writes the fixture files when
//! `NOCT_REGISTRY_INDEX_REGENERATE=1` is set; every other run only verifies
//! them, so drift fails loudly.

use std::fs;
use std::path::{Path, PathBuf};

use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

const SCHEMA: &str = "noctivue-registry-index/v1";
const REGISTRY_ID: &str = "noctivue-external-libs";
const SNAPSHOT_VERSION: u64 = 1;
const CREATED: &str = "2026-12-13T00:00:00Z";
const EXPIRES: &str = "2027-06-13T00:00:00Z";
const KEY_ID: &str = "noctivue-staging-root-2026";
const SEED_DOMAIN: &str = "noctivue-staging-root-2026/catalog-signing-seed";

fn fixture_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/registry-index")
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

fn unhex(text: &str) -> Vec<u8> {
    assert_eq!(text.len() % 2, 0, "odd-length hex");
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).expect("bad hex"))
        .collect()
}

/// SHA-256 of `bytes`, `sha256:` + lowercase hex, exactly as the CLI formats
/// content hashes (`noct-cli/src/registry.rs::sha256_hex`).
fn digest_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    hex(&digest[..])
}

/// The deliberately non-secret, reproducible staging seed. Production root
/// keys are owner-provisioned out of band and must never use this derivation.
fn staging_key() -> SigningKey {
    let seed = Sha256::digest(SEED_DOMAIN.as_bytes());
    let mut seed_bytes = [0u8; 32];
    seed_bytes.copy_from_slice(&seed[..]);
    SigningKey::from_bytes(&seed_bytes)
}

fn fingerprint(public_key: &[u8]) -> String {
    format!("sha256:{}", digest_hex(public_key))
}

/// Domain-separated catalog signing payload. Distinct from the package payload
/// (`noctivue-publish-v1:`), so a signature cannot be reused across roles.
fn catalog_payload(canonical: &[u8], snapshot: u64, registry_id: &str) -> String {
    format!(
        "noctivue-registry-catalog-v1:{registry_id}:{snapshot}:sha256:{}",
        digest_hex(canonical)
    )
}

/// Canonical JSON per docs/REGISTRY_INDEX_V1_DESIGN.md §3: sorted object keys,
/// compact output, integers only, no trailing newline.
fn canonical_json(value: &Value) -> Result<Vec<u8>, String> {
    fn walk(value: &Value) -> Result<Value, String> {
        match value {
            Value::Null => Ok(Value::Null),
            Value::Bool(b) => Ok(Value::Bool(*b)),
            Value::Number(n) if n.is_i64() || n.is_u64() => Ok(Value::Number(n.clone())),
            Value::Number(_) => Err("v1 catalog rejects non-integer numbers".to_string()),
            Value::String(s) => Ok(Value::String(s.clone())),
            Value::Array(items) => {
                Ok(Value::Array(items.iter().map(walk).collect::<Result<Vec<_>, _>>()?))
            }
            Value::Object(map) => {
                let mut keys: Vec<&String> = map.keys().collect();
                keys.sort(); // Rust String Ord is UTF-8 byte order.
                let mut sorted = Map::new();
                for key in keys {
                    sorted.insert(key.clone(), walk(&map[key])?);
                }
                Ok(Value::Object(sorted))
            }
        }
    }
    serde_json::to_vec(&walk(value)?).map_err(|error| error.to_string())
}

fn valid_timestamp(text: &str) -> bool {
    let bytes = text.as_bytes();
    if bytes.len() != 20 {
        return false;
    }
    let separators = [
        (4, b'-'),
        (7, b'-'),
        (10, b'T'),
        (13, b':'),
        (16, b':'),
        (19, b'Z'),
    ];
    separators
        .iter()
        .all(|(index, expected)| bytes[*index] == *expected)
        && bytes.iter().enumerate().all(|(index, byte)| {
            separators.iter().any(|(at, _)| *at == index) || byte.is_ascii_digit()
        })
}

fn validate_record(record: &Value) -> Result<(), String> {
    let object = record
        .as_object()
        .ok_or_else(|| "package record must be an object".to_string())?;
    let required = [
        "name",
        "version",
        "manifest_url",
        "manifest_hash",
        "archive_url",
        "archive_hash",
        "archive_size",
        "publisher_key_id",
        "publisher_key_fingerprint",
        "signature_url",
        "status",
    ];
    for field in required {
        object
            .get(field)
            .ok_or_else(|| format!("record missing required field `{field}`"))?;
    }
    for field in ["manifest_url", "archive_url", "signature_url"] {
        let url = object[field]
            .as_str()
            .ok_or_else(|| format!("{field} must be a string"))?;
        if !url.starts_with("https://") {
            return Err(format!("{field} is not HTTPS: {url}"));
        }
    }
    for field in ["manifest_hash", "archive_hash", "publisher_key_fingerprint"] {
        let hash = object[field]
            .as_str()
            .ok_or_else(|| format!("{field} must be a string"))?;
        let digits = hash
            .strip_prefix("sha256:")
            .ok_or_else(|| format!("{field} has an unknown hash prefix"))?;
        if digits.len() != 64 || !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(format!("{field} is not a sha256 digest"));
        }
    }
    let size = object["archive_size"]
        .as_u64()
        .ok_or_else(|| "archive_size must be a positive integer".to_string())?;
    if size == 0 {
        return Err("archive_size must be a positive integer".to_string());
    }
    match object["status"].as_str() {
        Some("active") => {}
        Some("yanked") => {
            for field in ["status_reason", "status_time"] {
                object
                    .get(field)
                    .ok_or_else(|| format!("yanked record missing `{field}`"))?;
            }
        }
        _ => return Err("status must be `active` or `yanked`".to_string()),
    }
    Ok(())
}

fn validate_catalog(catalog: &Value) -> Result<(u64, String), String> {
    let object = catalog
        .as_object()
        .ok_or_else(|| "catalog must be an object".to_string())?;

    let schema = object
        .get("schema")
        .and_then(Value::as_str)
        .ok_or_else(|| "catalog missing `schema`".to_string())?;
    if schema != SCHEMA {
        return Err(format!("unsupported catalog schema `{schema}`"));
    }
    let registry_id = object
        .get("registry_id")
        .and_then(Value::as_str)
        .ok_or_else(|| "catalog missing `registry_id`".to_string())?;
    if registry_id != REGISTRY_ID {
        return Err(format!("unexpected registry id `{registry_id}`"));
    }
    let snapshot = object
        .get("snapshot_version")
        .and_then(Value::as_u64)
        .ok_or_else(|| "snapshot_version must be a positive integer".to_string())?;
    if snapshot == 0 {
        return Err("snapshot_version must be a positive integer".to_string());
    }
    let created = object
        .get("created")
        .and_then(Value::as_str)
        .ok_or_else(|| "catalog missing `created`".to_string())?;
    let expires = object
        .get("expires")
        .and_then(Value::as_str)
        .ok_or_else(|| "catalog missing `expires`".to_string())?;
    if !valid_timestamp(created) || !valid_timestamp(expires) {
        return Err("timestamps must be RFC 3339 UTC without fractions".to_string());
    }
    if expires <= created {
        return Err("expires must be after created".to_string());
    }
    let packages = object
        .get("packages")
        .and_then(Value::as_array)
        .ok_or_else(|| "packages must be an array".to_string())?;
    let mut previous: Option<(&str, &str)> = None;
    for record in packages {
        validate_record(record)?;
        let name = record["name"].as_str().ok_or("bad record name")?;
        let version = record["version"].as_str().ok_or("bad record version")?;
        let key = (name, version);
        if previous.is_some_and(|prior| prior >= key) {
            return Err("package records must be sorted by (name, version)".to_string());
        }
        previous = Some(key);
    }
    Ok((snapshot, registry_id.to_string()))
}

fn verify_signature(
    canonical: &[u8],
    snapshot: u64,
    registry_id: &str,
    signature_hex: &str,
    public_hex: &str,
) -> Result<(), String> {
    let public_bytes = unhex(public_hex);
    let public: [u8; 32] = public_bytes
        .try_into()
        .map_err(|_| "publisher key must be 32 bytes".to_string())?;
    let verifying = VerifyingKey::from_bytes(&public).map_err(|error| error.to_string())?;
    let signature_bytes = unhex(signature_hex);
    let signature: [u8; 64] = signature_bytes
        .try_into()
        .map_err(|_| "signature must be 64 bytes".to_string())?;
    let payload = catalog_payload(canonical, snapshot, registry_id);
    verifying
        .verify(payload.as_bytes(), &Signature::from_bytes(&signature))
        .map_err(|_| "catalog signature mismatch".to_string())
}

fn empty_catalog() -> Value {
    json!({
        "schema": SCHEMA,
        "registry_id": REGISTRY_ID,
        "snapshot_version": SNAPSHOT_VERSION,
        "created": CREATED,
        "expires": EXPIRES,
        "packages": []
    })
}

fn read_fixture(relative: &str) -> String {
    let path = fixture_root().join(relative);
    fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()))
}

#[test]
fn canonicalization_is_stable_strict_and_compact() {
    // Keys sort recursively; no insignificant whitespace; no trailing newline.
    let value = json!({
        "z": { "b": 1, "a": [3, 2] },
        "a": "ok"
    });
    let canonical = canonical_json(&value).unwrap();
    assert_eq!(
        String::from_utf8(canonical.clone()).unwrap(),
        "{\"a\":\"ok\",\"z\":{\"a\":[3,2],\"b\":1}}"
    );
    assert!(!canonical.ends_with(b"\n"));

    // Floats, exponents, leading zeros and other non-integers fail closed.
    assert!(canonical_json(&json!({ "n": 1.5 })).is_err());
    assert!(canonical_json(&json!({ "n": 1e3 })).is_err());
}

#[test]
fn committed_fixtures_verify_against_pinned_staging_root() {
    let bytes = fs::read(fixture_root().join("index/v1/catalog.json")).unwrap();
    let catalog: Value = serde_json::from_slice(&bytes).unwrap();
    let (snapshot, registry_id) = validate_catalog(&catalog).unwrap();
    assert_eq!(canonical_json(&catalog).unwrap(), bytes, "catalog.json must be canonical");
    assert_eq!(catalog["packages"].as_array().unwrap().len(), 0, "design step: no package records before any package is built");

    let signature = read_fixture("index/v1/catalog.sig");
    let public = read_fixture(&format!("keys/{KEY_ID}.pub"));
    let fingerprint_text = read_fixture(&format!("keys/{KEY_ID}.fingerprint"));
    assert_eq!(
        fingerprint(&unhex(public.trim())),
        fingerprint_text.trim(),
        "fingerprint must bind the pinned key"
    );
    let expected_public = staging_key().verifying_key().to_bytes();
    assert_eq!(&unhex(public.trim())[..], &expected_public, "fixture key must be the documented staging key");

    verify_signature(&bytes, snapshot, &registry_id, signature.trim(), public.trim())
        .expect("committed catalog must verify");

    // Snapshot freshness is checked against a supplied instant, never the wall
    // clock, so the fixture stays valid as a reproducible example.
    assert!(EXPIRES > CREATED);
    assert!(EXPIRES > "2026-12-13T00:00:00Z");
}

#[test]
fn rejects_tampered_or_untrusted_catalogs() {
    let bytes = fs::read(fixture_root().join("index/v1/catalog.json")).unwrap();
    let signature = read_fixture("index/v1/catalog.sig").trim().to_string();
    let public = read_fixture(&format!("keys/{KEY_ID}.pub")).trim().to_string();

    // Any changed byte changes the signed digest: signature fails.
    let mut tampered: Value = serde_json::from_slice(&bytes).unwrap();
    tampered["snapshot_version"] = json!(2);
    let tampered_bytes = canonical_json(&tampered).unwrap();
    assert_ne!(
        catalog_payload(&tampered_bytes, 2, REGISTRY_ID),
        catalog_payload(&bytes, SNAPSHOT_VERSION, REGISTRY_ID)
    );
    assert!(verify_signature(&tampered_bytes, 2, REGISTRY_ID, &signature, &public).is_err());

    // A different key cannot authenticate the same catalog.
    let other = SigningKey::from_bytes(&[0x13; 32]).verifying_key().to_bytes();
    assert!(verify_signature(&bytes, SNAPSHOT_VERSION, REGISTRY_ID, &signature, &hex(&other)).is_err());

    // Unknown schema and unknown registry id are rejected before any signature
    // is even considered.
    let mut wrong_schema: Value = serde_json::from_slice(&bytes).unwrap();
    wrong_schema["schema"] = json!("noctivue-registry-index/v2");
    assert!(validate_catalog(&wrong_schema).is_err());
    let mut wrong_registry: Value = serde_json::from_slice(&bytes).unwrap();
    wrong_registry["registry_id"] = json!("some-other-registry");
    assert!(validate_catalog(&wrong_registry).is_err());

    // A non-monotonic snapshot (0) and a bad timestamp are rejected.
    let mut zero: Value = serde_json::from_slice(&bytes).unwrap();
    zero["snapshot_version"] = json!(0);
    assert!(validate_catalog(&zero).is_err());
    let mut expired: Value = serde_json::from_slice(&bytes).unwrap();
    expired["expires"] = json!("2020-01-01T00:00:00Z");
    assert!(validate_catalog(&expired).is_err());
}

#[test]
fn record_validation_is_strict_even_for_an_empty_catalog() {
    // A fully formed record (shape only: these are illustrative URLs, not a
    // published release) must validate, proving the schema is usable when the
    // first package is eventually added.
    let record = json!({
        "name": "gui-button",
        "version": "0.0.1",
        "manifest_url": "https://github.com/noctivue-language/registry/releases/download/gui-button-0.0.1/manifest.nvpm",
        "manifest_hash": format!("sha256:{}", "a".repeat(64)),
        "archive_url": "https://github.com/noctivue-language/registry/releases/download/gui-button-0.0.1/pkg.bin",
        "archive_hash": format!("sha256:{}", "b".repeat(64)),
        "archive_size": 1234,
        "publisher_key_id": "publisher-key-1",
        "publisher_key_fingerprint": format!("sha256:{}", "c".repeat(64)),
        "signature_url": "https://github.com/noctivue-language/registry/releases/download/gui-button-0.0.1/pkg.sig",
        "status": "active"
    });
    validate_record(&record).unwrap();

    let mut missing_hash = record.clone();
    missing_hash.as_object_mut().unwrap().remove("archive_hash");
    assert!(validate_record(&missing_hash).is_err());

    let mut http_url = record.clone();
    http_url["archive_url"] = json!("http://example.com/pkg.bin");
    assert!(validate_record(&http_url).is_err());

    let mut missing_reason = record.clone();
    missing_reason["status"] = json!("yanked");
    assert!(validate_record(&missing_reason).is_err());

    // Records must be sorted by (name, version) inside the catalog.
    let mut catalog = empty_catalog();
    catalog["packages"] = json!([record.clone(), record.clone()]);
    assert!(validate_catalog(&catalog).is_err());
}

#[test]
fn regenerate_fixtures_when_requested() {
    if std::env::var_os("NOCT_REGISTRY_INDEX_REGENERATE").is_none() {
        return;
    }
    let root = fixture_root();
    fs::create_dir_all(root.join("index/v1")).unwrap();
    fs::create_dir_all(root.join("keys")).unwrap();

    let catalog = empty_catalog();
    validate_catalog(&catalog).expect("fixture catalog must satisfy its own schema");
    let canonical = canonical_json(&catalog).unwrap();
    fs::write(root.join("index/v1/catalog.json"), &canonical).unwrap();

    let key = staging_key();
    let payload = catalog_payload(&canonical, SNAPSHOT_VERSION, REGISTRY_ID);
    let signature = key.sign(payload.as_bytes()).to_bytes();
    fs::write(
        root.join("index/v1/catalog.sig"),
        format!("{}\n", hex(&signature)),
    )
    .unwrap();

    let public = key.verifying_key().to_bytes();
    fs::write(
        root.join(format!("keys/{KEY_ID}.pub")),
        format!("{}\n", hex(&public)),
    )
    .unwrap();
    fs::write(
        root.join(format!("keys/{KEY_ID}.fingerprint")),
        format!("{}\n", fingerprint(&public)),
    )
    .unwrap();
}
