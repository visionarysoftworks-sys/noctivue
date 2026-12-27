//! Shared registry identity, pinned trust roots, and transport limits.
//!
//! These values are policy, not package data: URLs and credentials never go in
//! `nestpkg.nvpm`. The root fingerprint is provisioned out-of-band and pinned
//! here; a key served by the index cannot bootstrap trust.

pub const SCHEMA: &str = "noctivue-registry-index/v1";
pub const REGISTRY_ID: &str = "noctivue-external-libs";
pub const ROOT_KEY_ID: &str = "noctivue-production-root-2026";
pub const PUBLISHER_KEY_ID: &str = "noctivue-publisher-2026";
pub const PINNED_ROOT_FINGERPRINT: &str =
    "sha256:579443a1249d066377f7d66656bcde067acdf053dd4d15cf286df81fbc7f26fe";
pub const DEFAULT_REPO: &str = "noctivue-language/registry";

/// Default HTTPS root of the external-library index. Any `https://` base with
/// the same `index/v1/` + `keys/` layout works when explicitly configured.
pub const DEFAULT_REGISTRY_URL: &str =
    "https://raw.githubusercontent.com/noctivue-language/registry/main";

/// Index spec used by consumer commands when `--index` is omitted: the
/// `NOCT_REGISTRY_INDEX` override when set to a non-empty value, otherwise the
/// production signed HTTPS catalog.
pub fn default_index_spec() -> String {
    std::env::var("NOCT_REGISTRY_INDEX")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_REGISTRY_URL.to_string())
}

pub const MAX_CATALOG_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_MANIFEST_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_ARCHIVE_BYTES: usize = 256 * 1024 * 1024;
pub const MAX_KEY_BYTES: usize = 1024;
pub const TIMEOUT_SECS: u64 = 30;

/// Hosts an HTTPS registry may redirect to by default. Extend with a comma
/// separated env list (`NOCT_REGISTRY_HOSTS`) for a self-hosted registry.
pub const DEFAULT_HOSTS: &[&str] = &[
    "raw.githubusercontent.com",
    "github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
    "api.github.com",
];

/// Current UTC time as a fixed-width RFC 3339 string (`...Z`).
pub fn utc_now() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    format_rfc3339(secs)
}

/// `days` after the supplied timestamp (same fixed-width UTC format).
pub fn expires_from(_now: &str, days: i64) -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
        + days * 86_400;
    format_rfc3339(secs)
}

fn format_rfc3339(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let mut year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    if month <= 2 {
        year += 1;
    }
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

pub fn allowed_host(host: &str) -> bool {
    let host = host.to_ascii_lowercase();
    let configured = std::env::var("NOCT_REGISTRY_HOSTS").unwrap_or_default();
    configured
        .split(',')
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .any(|value| value.eq_ignore_ascii_case(&host))
        || DEFAULT_HOSTS.iter().any(|allowed| *allowed == host)
}
