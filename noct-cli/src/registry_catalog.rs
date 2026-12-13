//! Version-1 signed catalog: canonical bytes, schema validation, records,
//! signature verification. Shared by the publisher and the HTTPS client so both
//! authenticate exactly the same bytes.

use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use serde_json::{Map, Value};
use sha2::Digest;

use crate::registry_config::{REGISTRY_ID, SCHEMA};

pub fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

pub fn unhex(text: &str) -> Result<Vec<u8>, String> {
    let text = text.trim();
    if text.len() % 2 != 0 {
        return Err("odd-length hex".to_string());
    }
    (0..text.len())
        .step_by(2)
        .map(|i| {
            u8::from_str_radix(&text[i..i + 2], 16).map_err(|_| format!("bad hex at byte {i}"))
        })
        .collect()
}

pub fn digest_hex(bytes: &[u8]) -> String {
    let digest = sha2::Sha256::digest(bytes);
    hex(&digest[..])
}

pub fn sha256_string(bytes: &[u8]) -> String {
    format!("sha256:{}", digest_hex(bytes))
}

pub fn fingerprint(public: &[u8]) -> String {
    sha256_string(public)
}

/// Canonical JSON: sorted keys, compact, integers only, no trailing newline.
pub fn canonical_json(value: &Value) -> Result<Vec<u8>, String> {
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
                keys.sort();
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

pub fn catalog_payload(canonical: &[u8], snapshot: u64) -> String {
    format!(
        "noctivue-registry-catalog-v1:{REGISTRY_ID}:{snapshot}:{}",
        sha256_string(canonical)
    )
}

pub fn verify_catalog_signature(
    canonical: &[u8],
    snapshot: u64,
    signature_hex: &str,
    public_hex: &str,
) -> Result<(), String> {
    let public_bytes = unhex(public_hex)?;
    let public: [u8; 32] = public_bytes
        .try_into()
        .map_err(|_| "root key must be 32 bytes".to_string())?;
    let verifying = VerifyingKey::from_bytes(&public).map_err(|e| e.to_string())?;
    let signature_bytes = unhex(signature_hex)?;
    let signature: [u8; 64] = signature_bytes
        .try_into()
        .map_err(|_| "signature must be 64 bytes".to_string())?;
    verifying
        .verify(
            catalog_payload(canonical, snapshot).as_bytes(),
            &Signature::from_bytes(&signature),
        )
        .map_err(|_| "catalog signature mismatch".to_string())
}

#[derive(Clone, Debug)]
pub struct CatalogRecord {
    pub name: String,
    pub version: String,
    pub manifest_url: String,
    pub manifest_hash: String,
    pub archive_url: String,
    pub archive_hash: String,
    pub archive_size: u64,
    pub publisher_key_id: String,
    pub publisher_key_fingerprint: String,
    pub signature_url: String,
    pub status: String,
    pub signature_hex: Option<String>,
    pub public_hex: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Catalog {
    pub snapshot: u64,
    pub created: String,
    pub expires: String,
    pub records: Vec<CatalogRecord>,
}

fn check_hash(field: &str, value: &str) -> Result<(), String> {
    let digits = value
        .strip_prefix("sha256:")
        .ok_or_else(|| format!("{field} has an unknown hash prefix"))?;
    if digits.len() != 64 || !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(format!("{field} is not a sha256 digest"));
    }
    Ok(())
}

fn record_from(value: &Value) -> Result<CatalogRecord, String> {
    let object = value
        .as_object()
        .ok_or_else(|| "package record must be an object".to_string())?;
    let get = |field: &str| -> Result<&str, String> {
        object
            .get(field)
            .and_then(Value::as_str)
            .ok_or_else(|| format!("record missing `{field}`"))
    };
    let name = get("name")?.to_string();
    let version = get("version")?.to_string();
    for field in ["manifest_url", "archive_url", "signature_url"] {
        let url = get(field)?;
        if !url.starts_with("https://") {
            return Err(format!("{field} is not HTTPS: {url}"));
        }
    }
    for field in ["manifest_hash", "archive_hash", "publisher_key_fingerprint"] {
        check_hash(field, get(field)?)?;
    }
    let archive_size = object
        .get("archive_size")
        .and_then(Value::as_u64)
        .ok_or_else(|| "archive_size must be a positive integer".to_string())?;
    if archive_size == 0 {
        return Err("archive_size must be a positive integer".to_string());
    }
    let status = get("status")?.to_string();
    match status.as_str() {
        "active" => {}
        "yanked" => {
            get("status_reason")?;
            get("status_time")?;
        }
        other => return Err(format!("unknown record status `{other}`")),
    }
    Ok(CatalogRecord {
        name,
        version,
        manifest_url: get("manifest_url")?.to_string(),
        manifest_hash: get("manifest_hash")?.to_string(),
        archive_url: get("archive_url")?.to_string(),
        archive_hash: get("archive_hash")?.to_string(),
        archive_size,
        publisher_key_id: get("publisher_key_id")?.to_string(),
        publisher_key_fingerprint: get("publisher_key_fingerprint")?.to_string(),
        signature_url: get("signature_url")?.to_string(),
        status,
        signature_hex: object
            .get("signature_hex")
            .and_then(Value::as_str)
            .map(str::to_string),
        public_hex: object
            .get("public_hex")
            .and_then(Value::as_str)
            .map(str::to_string),
    })
}

/// Parse, canonicalize and validate a catalog. `bytes` must already be the
/// exact canonical bytes the signature covers (no trailing newline).
pub fn parse_catalog(bytes: &[u8]) -> Result<Catalog, String> {
    let value: Value =
        serde_json::from_slice(bytes).map_err(|error| format!("bad catalog JSON: {error}"))?;
    if canonical_json(&value)? != bytes {
        return Err("catalog.json is not canonical bytes".to_string());
    }
    let object = value
        .as_object()
        .ok_or_else(|| "catalog must be a JSON object".to_string())?;
    if object.get("schema").and_then(Value::as_str) != Some(SCHEMA) {
        return Err(format!("unsupported catalog schema (expected {SCHEMA})"));
    }
    if object.get("registry_id").and_then(Value::as_str) != Some(REGISTRY_ID) {
        return Err(format!("unexpected registry id (expected {REGISTRY_ID})"));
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
        .ok_or_else(|| "catalog missing created".to_string())?
        .to_string();
    let expires = object
        .get("expires")
        .and_then(Value::as_str)
        .ok_or_else(|| "catalog missing expires".to_string())?
        .to_string();
    if created.len() != 20 || expires.len() != 20 || expires <= created {
        return Err("invalid catalog freshness window".to_string());
    }
    let packages = object
        .get("packages")
        .and_then(Value::as_array)
        .ok_or_else(|| "packages must be an array".to_string())?;
    let mut records = Vec::new();
    let mut previous: Option<(String, String)> = None;
    for value in packages {
        let record = record_from(value)?;
        let key = (record.name.clone(), record.version.clone());
        if previous.as_ref().is_some_and(|prior| prior >= &key) {
            return Err("package records must be sorted by (name, version)".to_string());
        }
        previous = Some(key);
        records.push(record);
    }
    Ok(Catalog {
        snapshot,
        created,
        expires,
        records,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_rules_are_stable_and_strict() {
        let value = serde_json::json!({ "z": 1, "a": { "b": 2 } });
        assert_eq!(
            String::from_utf8(canonical_json(&value).unwrap()).unwrap(),
            "{\"a\":{\"b\":2},\"z\":1}"
        );
        assert!(canonical_json(&serde_json::json!({ "n": 1.5 })).is_err());
    }

    #[test]
    fn a_signed_catalog_fixture_parses() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/registry-production/index/v1/catalog.json");
        let bytes = std::fs::read(path).unwrap();
        let catalog = parse_catalog(&bytes).unwrap();
        assert_eq!(catalog.snapshot, 2);
        assert!(catalog.records.is_empty());
    }
}
