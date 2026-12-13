//! Verifies the installed production-signed catalog fixture.
//!
//! This fixture is a copy of the public files installed at
//! `https://github.com/noctivue-language/registry` (snapshot 2, commit
//! `fdd6f8d`). Private seeds are never in this repository. The pinned root
//! fingerprint below is the out-of-band trust root a client must provision;
//! a key served by the index alone cannot bootstrap trust.

use std::fs;
use std::path::{Path, PathBuf};

use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

const SCHEMA: &str = "noctivue-registry-index/v1";
const REGISTRY_ID: &str = "noctivue-external-libs";
const ROOT_KEY_ID: &str = "noctivue-production-root-2026";
const PUBLISHER_KEY_ID: &str = "noctivue-publisher-2026";
const ROOT_FINGERPRINT: &str =
    "sha256:579443a1249d066377f7d66656bcde067acdf053dd4d15cf286df81fbc7f26fe";
const PUBLISHER_FINGERPRINT: &str =
    "sha256:314f4f61da196b4aa288373ddbefe04a58a63b9d67f500ad5aa1d2130f2f55fe";
const SNAPSHOT: u64 = 2;

fn fixture_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/registry-production")
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).expect("bad hex"))
        .collect()
}

fn digest_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    hex(&digest[..])
}

fn canonical_json(value: &Value) -> Result<Vec<u8>, String> {
    fn walk(value: &Value) -> Result<Value, String> {
        match value {
            Value::Null => Ok(Value::Null),
            Value::Bool(b) => Ok(Value::Bool(*b)),
            Value::Number(n) if n.is_i64() || n.is_u64() => Ok(Value::Number(n.clone())),
            Value::Number(_) => Err("non-integer number in catalog".to_string()),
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

fn read(relative: &str) -> String {
    let path = fixture_root().join(relative);
    fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()))
}

#[test]
fn installed_catalog_verifies_against_pinned_production_root() {
    let bytes = fs::read(fixture_root().join("index/v1/catalog.json")).unwrap();
    let catalog: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(canonical_json(&catalog).unwrap(), bytes, "catalog must be canonical");
    assert_eq!(catalog["schema"], SCHEMA);
    assert_eq!(catalog["registry_id"], REGISTRY_ID);
    assert_eq!(catalog["snapshot_version"], SNAPSHOT);
    assert!(catalog["packages"].as_array().unwrap().is_empty(), "no package records before first release");

    let root_public = read(&format!("keys/{ROOT_KEY_ID}.pub"));
    let root_fingerprint = read(&format!("keys/{ROOT_KEY_ID}.fingerprint"));
    let root_bytes = unhex(root_public.trim());
    assert_eq!(
        format!("sha256:{}", digest_hex(&root_bytes)),
        root_fingerprint.trim()
    );
    assert_eq!(root_fingerprint.trim(), ROOT_FINGERPRINT, "root must be the pinned production key");

    let publisher_fingerprint = read(&format!("keys/{PUBLISHER_KEY_ID}.fingerprint"));
    let publisher_bytes = unhex(read(&format!("keys/{PUBLISHER_KEY_ID}.pub")).trim());
    assert_eq!(
        format!("sha256:{}", digest_hex(&publisher_bytes)),
        publisher_fingerprint.trim()
    );
    assert_eq!(publisher_fingerprint.trim(), PUBLISHER_FINGERPRINT);
    assert_ne!(root_bytes, publisher_bytes, "root and publisher roles must be separate");

    let payload = format!(
        "noctivue-registry-catalog-v1:{REGISTRY_ID}:{SNAPSHOT}:sha256:{}",
        digest_hex(&bytes)
    );
    let signature = unhex(read("index/v1/catalog.sig").trim());
    let public: [u8; 32] = root_bytes.try_into().unwrap();
    let signature: [u8; 64] = signature.try_into().unwrap();
    VerifyingKey::from_bytes(&public)
        .unwrap()
        .verify(payload.as_bytes(), &Signature::from_bytes(&signature))
        .expect("installed catalog must verify against the pinned production root");
}

#[test]
fn staging_key_is_not_a_production_trust_root() {
    let staging = unhex(read("keys/noctivue-staging-root-2026.pub").trim());
    let production = unhex(read(&format!("keys/{ROOT_KEY_ID}.pub")).trim());
    assert_ne!(staging, production);
    let bytes = fs::read(fixture_root().join("index/v1/catalog.json")).unwrap();
    let signature = unhex(read("index/v1/catalog.sig").trim());
    let payload = format!(
        "noctivue-registry-catalog-v1:{REGISTRY_ID}:{SNAPSHOT}:sha256:{}",
        digest_hex(&bytes)
    );
    let staging_key: [u8; 32] = staging.try_into().unwrap();
    let signature: [u8; 64] = signature.try_into().unwrap();
    assert!(
        VerifyingKey::from_bytes(&staging_key)
            .unwrap()
            .verify(payload.as_bytes(), &Signature::from_bytes(&signature))
            .is_err(),
        "the archived staging key must not authenticate the production catalog"
    );
}
