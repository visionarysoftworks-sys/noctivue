//! Package, workspace, and lockfile support (`nestpkg.nvpm`,
//! `nestpkg.workspace`, `nestpkg.lock`).
//!
//! Implements stdlib/PROPOSALS.md P-003 §§1–5: the line-oriented,
//! indentation-significant grammar, the v1 schema, version requirements,
//! tier encoding with the foreign-runtime opt-in rules, and the
//! canonical lockfile form. Deliberately dependency-free (ADR-017: a
//! dedicated hand-written parser — the full compiler frontend is NOT
//! involved, so this works before/without a compilable project).
//!
//! Out of scope here: dependency RESOLUTION (Deferred, TOOLCHAIN.md
//! §3), registry I/O, and signature verification (P-003 §§6–8 —
//! shapes for hashes/key-ids are parsed and carried, not verified).

use std::collections::{BTreeMap, HashSet};
use std::path::{Component, PathBuf};

// ── Public schema types ─────────────────────────────────────────────────────

/// A parsed + validated package manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    pub package: Package,
    pub syntax: Option<SyntaxProvider>,
    pub dependencies: Vec<Dependency>,
    pub dev_dependencies: Vec<Dependency>,
}

/// One compiler-owned syntax provider and the forms it registers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyntaxProvider {
    pub provider: String,
    pub forms: Vec<String>,
    pub events: Vec<String>,
}

/// A parsed `nestpkg.workspace` manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceManifest {
    pub members: Vec<PathBuf>,
    pub dependencies: Vec<Dependency>,
}

/// The `[package]` section (P-003 §2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    pub name: String,
    pub version: SemVer,
    pub description: Option<String>,
    pub authors: Vec<String>,
    pub license: Option<String>,
    /// Opaque to v1 tools (recorded, echoed in errors).
    pub edition: Option<String>,
    /// Provider-owned artifacts and integration contract for tiers 2-5.
    pub integration: Option<Integration>,
}

/// Strict `MAJOR.MINOR.PATCH`, numeric only, no pre-release (P-003 §2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct SemVer {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}

/// Version requirement (P-003 §3). Bare versions are caret requirements;
/// compound ranges are v2 (loud error, never a misparse).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VersionReq {
    /// `1.2.3` means `>=1.2.3, <2.0.0` (full caret semantics).
    Caret(SemVer),
    /// `=1.2.3` pins exactly.
    Exact(SemVer),
}

/// Dependency trust tier (ADR-015, P-003 §4). Every entry declares one;
/// the scalar dependency form declares `Native`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tier {
    Native,
    CShim,
    CxxShim,
    WasmComponent,
    ForeignRuntime,
}

/// Dependency source (P-003 §4). Default is `Registry`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Registry,
    /// A sibling tree (`path: ../foo`). Version still checked;
    /// hash/signature skipped — it is your own tree.
    Path(String),
    /// A VCS checkout. The lock pins the commit.
    Git {
        url: String,
        rev: Option<String>,
    },
}

/// One dependency entry (P-003 §2, §4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dependency {
    pub name: String,
    pub req: VersionReq,
    pub tier: Tier,
    /// Per-entry foreign-runtime opt-in. `true` is REQUIRED with
    /// `ForeignRuntime` and an ERROR with any other tier (a stray
    /// opt-in that silently stops meaning something is how audit
    /// tiers rot).
    pub opt_in: bool,
    /// Manual override of the tier default (`cxx-shim` is Experimental).
    /// Absent means `tier == Tier::CxxShim`, so Tier 1 manifests are
    /// unchanged. Carried into the lock so audit never re-derives it.
    pub experimental: bool,
    /// Optional shared integration metadata for tiers 2-5.
    pub integration: Option<Integration>,
    pub source: Source,
}

/// A parsed lockfile (P-003 §5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lockfile {
    pub lock_version: u64,
    pub packages: Vec<LockedPackage>,
}

/// One locked package. Sorted by name in canonical form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockedPackage {
    pub name: String,
    pub version: SemVer,
    pub source: Source,
    /// `sha256:<hex>` over the canonical package bytes. `None` only
    /// for `Path` sources (your tree — nothing to verify).
    pub content: Option<String>,
    pub tier: Tier,
    /// Publisher key-id that signed this version. Absent only for
    /// `Path` sources. Recorded now, verified at fetch (P-003 §7).
    pub signed_by: Option<String>,
    /// Set for `cxx-shim` entries so `audit` never re-derives it.
    pub experimental: bool,
    /// Foreign-runtime opt-in, carried from the manifest so `audit`,
    /// `check`, and `doc` never re-derive it from source. Absent in old
    /// lockfiles: defaults to `false`; `foreign-runtime` requires `true`.
    pub opt_in: bool,
    /// Materialised integration metadata for tiers 2-5. Optional: Tier 1
    /// `native` entries carry none, so their serialized form is unchanged.
    pub integration: Option<Integration>,
}

// ── Shared package-integration schema (M7 / Phase 8, ADR-015) ────────────────

/// A target/platform artifact shipped by an integration package. `target`
/// is a target triple or `any`; `path` is package-relative.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetArtifact {
    pub target: String,
    pub path: String,
    /// Digest of this artifact (`sha256:<hex>`), when declared.
    pub content: Option<String>,
    /// Runtime files copied beside the produced executable. For shared
    /// libraries this includes the same file as `path` on Unix, and the
    /// paired DLL on Windows.
    pub runtime: Vec<RuntimeArtifact>,
}

/// A runtime-sidecar file shipped with an integration package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeArtifact {
    pub name: String,
    pub path: String,
    pub content: Option<String>,
}

/// Tier-specific integration descriptor. The variant must agree with the
/// declaring tier — a mismatch is a loud parse error, never a guess.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Descriptor {
    /// Tiers 2-3: C/C++ headers and the optional FFI.md §9 binding spec.
    CHeaders {
        headers: Vec<String>,
        bindings: Option<String>,
    },
    /// Tier 4: WIT file, world, and package reference.
    Wit {
        file: String,
        world: Option<String>,
        package: Option<String>,
    },
    /// Tier 5: runtime id, pinned exact version, and provider-owned bindings
    /// file, with an optional runtime entrypoint.
    ForeignRuntime {
        runtime: String,
        version: String,
        entrypoint: Option<String>,
        bindings: String,
    },
}

/// Structured link inputs. There is deliberately no command string: only
/// an explicit allowlist of library names, relative search paths, and
/// known flags can be expressed, so shell injection is unrepresentable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkInputs {
    pub libraries: Vec<String>,
    pub search_paths: Vec<String>,
    pub flags: Vec<String>,
}

/// Provenance record for an integration artifact. Publisher signing stays
/// in `LockedPackage::signed_by`; `key_id` here is the manifest's *expected*
/// signer, compared against it during lock-drift checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Provenance {
    pub record: String,
    pub origin: Option<String>,
    pub key_id: Option<String>,
}

/// The kind of a declarative build step. A script/command field is
/// intentionally absent: an unreviewed build step cannot be expressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuildKind {
    None,
    Prebuilt,
    CxxShim,
    WitBindgen,
    ForeignRuntime,
}

impl BuildKind {
    pub fn as_str(self) -> &'static str {
        match self {
            BuildKind::None => "none",
            BuildKind::Prebuilt => "prebuilt",
            BuildKind::CxxShim => "cxx-shim",
            BuildKind::WitBindgen => "wit-bindgen",
            BuildKind::ForeignRuntime => "foreign-runtime",
        }
    }

    pub fn parse(s: &str, line: usize) -> Result<BuildKind, ManifestError> {
        match s {
            "none" => Ok(BuildKind::None),
            "prebuilt" => Ok(BuildKind::Prebuilt),
            "cxx-shim" => Ok(BuildKind::CxxShim),
            "wit-bindgen" => Ok(BuildKind::WitBindgen),
            "foreign-runtime" => Ok(BuildKind::ForeignRuntime),
            other => Err(ManifestError {
                line,
                message: format!(
                    "unknown build kind `{other}` (expected none, prebuilt, cxx-shim, \
                     wit-bindgen, or foreign-runtime)"
                ),
            }),
        }
    }
}

/// A declarative, reviewable build policy: what kind of step is approved
/// and which package-relative inputs it consumes. Never executed
/// implicitly by resolution or build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildPolicy {
    pub kind: BuildKind,
    pub inputs: Vec<String>,
}

/// Shared optional metadata for tiers 2-5: target artifacts, a
/// tier-specific descriptor, link inputs, provenance, and a build policy.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Integration {
    pub artifacts: Vec<TargetArtifact>,
    pub descriptor: Option<Descriptor>,
    pub link: Option<LinkInputs>,
    pub provenance: Option<Provenance>,
    pub build: Option<BuildPolicy>,
}

/// A package/workspace/lockfile parse or validation failure. `line` is 1-based;
/// 0 means end-of-input (e.g. a block that never closed properly is
/// still attributable — every error names a line).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestError {
    pub line: usize,
    pub message: String,
}

impl std::fmt::Display for ManifestError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

impl std::error::Error for ManifestError {}

// ── Entry points ────────────────────────────────────────────────────────────

/// Parse + validate a `nestpkg.nvpm` manifest.
pub fn parse_manifest(text: &str) -> Result<Manifest, ManifestError> {
    let tree = parse_tree(text)?;
    manifest_of(&tree)
}

/// Parse + validate a `nestpkg.lock` lockfile.
pub fn parse_lockfile(text: &str) -> Result<Lockfile, ManifestError> {
    let tree = parse_tree(text)?;
    lockfile_of(&tree)
}

/// Parse + validate a `nestpkg.workspace` manifest.
pub fn parse_workspace_manifest(text: &str) -> Result<WorkspaceManifest, ManifestError> {
    let mut lines = text.lines().enumerate();
    let (line, header) = lines.next().ok_or_else(|| ManifestError {
        line: 1,
        message: "empty workspace manifest".to_string(),
    })?;
    if header.trim() != "workspace:" {
        return Err(ManifestError {
            line: line + 1,
            message: "expected `workspace:`".to_string(),
        });
    }

    let mut members = Vec::new();
    let mut dependency_lines = Vec::new();
    let mut sections = HashSet::new();
    let mut section: Option<&str> = None;
    for (line, raw) in lines {
        let content = raw.split('#').next().unwrap_or("").trim();
        if content.is_empty() {
            continue;
        }
        if raw.starts_with("    ") && !raw.starts_with("        ") {
            let key = raw.trim().strip_suffix(':').ok_or_else(|| ManifestError {
                line: line + 1,
                message: "expected a workspace section".to_string(),
            })?;
            if !matches!(key, "members" | "dependencies") {
                return Err(ManifestError {
                    line: line + 1,
                    message: format!("unknown workspace section `{key}`"),
                });
            }
            if !sections.insert(key.to_string()) {
                return Err(ManifestError {
                    line: line + 1,
                    message: format!("duplicate `{key}:` section"),
                });
            }
            section = Some(if key == "members" {
                "members"
            } else {
                "dependencies"
            });
            continue;
        }

        match section {
            Some("members") => {
                if !raw.starts_with("        - ") {
                    return Err(ManifestError {
                        line: line + 1,
                        message: "expected member entry `        - path`".to_string(),
                    });
                }
                let value = content.strip_prefix("- ").ok_or_else(|| ManifestError {
                    line: line + 1,
                    message: "invalid member entry".to_string(),
                })?;
                let path = PathBuf::from(value);
                if path.as_os_str().is_empty()
                    || path
                        .components()
                        .any(|component| !matches!(component, Component::Normal(_)))
                {
                    return Err(ManifestError {
                        line: line + 1,
                        message: "member path must be relative and cannot contain `.` or `..`"
                            .to_string(),
                    });
                }
                members.push(path);
            }
            Some("dependencies") => {
                let stripped = raw.strip_prefix("    ").ok_or_else(|| ManifestError {
                    line: line + 1,
                    message: "dependency declarations must be indented".to_string(),
                })?;
                dependency_lines.push((line + 1, stripped.to_string()));
            }
            _ => {
                return Err(ManifestError {
                    line: line + 1,
                    message: "expected `    members:` or `    dependencies:`".to_string(),
                })
            }
        }
    }
    if !sections.contains("members") {
        return Err(ManifestError {
            line: 1,
            message: "missing `members:`".to_string(),
        });
    }

    let dependencies = if dependency_lines.is_empty() {
        Vec::new()
    } else {
        let mut synthetic = String::from(
            "package:\n    name: workspace_config\n    version: 0.0.0\ndependencies:\n",
        );
        for (_, line) in &dependency_lines {
            synthetic.push_str(line);
            synthetic.push('\n');
        }
        parse_manifest(&synthetic)
            .map_err(|error| {
                let source_line = error
                    .line
                    .checked_sub(5)
                    .and_then(|index| dependency_lines.get(index))
                    .map(|(line, _)| *line)
                    .unwrap_or_else(|| {
                        dependency_lines.first().map(|(line, _)| *line).unwrap_or(1)
                    });
                ManifestError {
                    line: source_line,
                    message: error.message,
                }
            })?
            .dependencies
    };

    Ok(WorkspaceManifest {
        members,
        dependencies,
    })
}

/// Serialize a lockfile in canonical form: sections and keys sorted
/// byte-wise, exact versions, LF endings (P-003 §5). Byte-reproducible
/// from the same resolution — `serialize(parse(x)) == x` for canonical
/// `x` (covered by round-trip tests).
pub fn serialize_lockfile(lock: &Lockfile) -> String {
    let mut out = String::new();
    out.push_str("lock_version: ");
    out.push_str(&lock.lock_version.to_string());
    out.push('\n');
    out.push_str("packages:\n");
    let mut pkgs: Vec<&LockedPackage> = lock.packages.iter().collect();
    pkgs.sort_by(|a, b| a.name.cmp(&b.name));
    for p in pkgs {
        out.push_str("    ");
        out.push_str(&p.name);
        out.push_str(":\n");
        out.push_str("        version: ");
        out.push_str(&p.version.to_string());
        out.push('\n');
        match &p.source {
            Source::Registry => out.push_str("        source: registry\n"),
            Source::Path(path) => {
                out.push_str("        source:\n");
                out.push_str("            path: ");
                out.push_str(&quote_if_needed(path));
                out.push('\n');
            }
            Source::Git { url, rev } => {
                out.push_str("        source:\n");
                out.push_str("            git: ");
                out.push_str(&quote_if_needed(url));
                out.push('\n');
                if let Some(rev) = rev {
                    out.push_str("            rev: ");
                    out.push_str(&quote_if_needed(rev));
                    out.push('\n');
                }
            }
        }
        if let Some(content) = &p.content {
            out.push_str("        content: ");
            out.push_str(content);
            out.push('\n');
        }
        out.push_str("        tier: ");
        out.push_str(p.tier.as_str());
        out.push('\n');
        if p.opt_in {
            out.push_str("        opt_in: true\n");
        }
        if let Some(key) = &p.signed_by {
            out.push_str("        signed_by: ");
            out.push_str(&quote_if_needed(key));
            out.push('\n');
        }
        if p.experimental {
            out.push_str("        experimental: true\n");
        }
        if let Some(integration) = &p.integration {
            out.push_str(&render_integration(integration, 8));
        }
    }
    out
}

/// Render shared integration metadata as an indented `integration:` block.
/// Public so `noct add`/workspace rendering and `noct doc` use the exact
/// same canonical form as the lock serializer (one rule, all consumers).
pub fn render_integration(integration: &Integration, indent: usize) -> String {
    let p1 = " ".repeat(indent);
    let p2 = " ".repeat(indent + 4);
    let p3 = " ".repeat(indent + 8);
    let p4 = " ".repeat(indent + 12);
    let mut out = format!("{p1}integration:\n");
    if !integration.artifacts.is_empty() {
        out.push_str(&format!("{p2}artifacts:\n"));
        let mut artifacts: Vec<&TargetArtifact> = integration.artifacts.iter().collect();
        artifacts.sort_by(|a, b| a.target.cmp(&b.target));
        for artifact in artifacts {
            if artifact.content.is_none() && artifact.runtime.is_empty() {
                out.push_str(&format!(
                    "{p3}{}: {}\n",
                    quote_if_needed(&artifact.target),
                    quote_if_needed(&artifact.path)
                ));
            } else {
                out.push_str(&format!("{p3}{}:\n", quote_if_needed(&artifact.target)));
                out.push_str(&format!("{p4}path: {}\n", quote_if_needed(&artifact.path)));
                if let Some(hash) = &artifact.content {
                    out.push_str(&format!("{p4}content: {}\n", quote_if_needed(hash)));
                }
                if !artifact.runtime.is_empty() {
                    let p5 = " ".repeat(indent + 16);
                    let p6 = " ".repeat(indent + 20);
                    let mut runtime = artifact.runtime.iter().collect::<Vec<_>>();
                    runtime.sort_by(|left, right| left.name.cmp(&right.name));
                    out.push_str(&format!("{p4}runtime:\n"));
                    for sidecar in runtime {
                        out.push_str(&format!("{p5}{}:\n", quote_if_needed(&sidecar.name)));
                        out.push_str(&format!("{p6}path: {}\n", quote_if_needed(&sidecar.path)));
                        if let Some(hash) = &sidecar.content {
                            out.push_str(&format!("{p6}content: {}\n", quote_if_needed(hash)));
                        }
                    }
                }
            }
        }
    }
    if let Some(descriptor) = &integration.descriptor {
        out.push_str(&format!("{p2}descriptor:\n"));
        match descriptor {
            Descriptor::CHeaders { headers, bindings } => {
                out.push_str(&format!("{p3}kind: c-headers\n"));
                if !headers.is_empty() {
                    out.push_str(&format!("{p3}headers:\n"));
                    for header in headers {
                        out.push_str(&format!("{p4}- {}\n", quote_if_needed(header)));
                    }
                }
                if let Some(bindings) = bindings {
                    out.push_str(&format!("{p3}bindings: {}\n", quote_if_needed(bindings)));
                }
            }
            Descriptor::Wit {
                file,
                world,
                package,
            } => {
                out.push_str(&format!("{p3}kind: wit\n"));
                out.push_str(&format!("{p3}file: {}\n", quote_if_needed(file)));
                if let Some(world) = world {
                    out.push_str(&format!("{p3}world: {}\n", quote_if_needed(world)));
                }
                if let Some(package) = package {
                    out.push_str(&format!("{p3}package: {}\n", quote_if_needed(package)));
                }
            }
            Descriptor::ForeignRuntime {
                runtime,
                version,
                entrypoint,
                bindings,
            } => {
                out.push_str(&format!("{p3}kind: foreign-runtime\n"));
                out.push_str(&format!("{p3}runtime: {}\n", quote_if_needed(runtime)));
                out.push_str(&format!("{p3}version: {}\n", quote_if_needed(version)));
                if let Some(entrypoint) = entrypoint {
                    out.push_str(&format!(
                        "{p3}entrypoint: {}\n",
                        quote_if_needed(entrypoint)
                    ));
                }
                out.push_str(&format!("{p3}bindings: {}\n", quote_if_needed(bindings)));
            }
        }
    }
    if let Some(link) = &integration.link {
        out.push_str(&format!("{p2}link:\n"));
        render_link_seq(&mut out, &p3, "libraries", &link.libraries);
        render_link_seq(&mut out, &p3, "search_paths", &link.search_paths);
        render_link_seq(&mut out, &p3, "flags", &link.flags);
    }
    if let Some(provenance) = &integration.provenance {
        out.push_str(&format!("{p2}provenance:\n"));
        out.push_str(&format!(
            "{p3}record: {}\n",
            quote_if_needed(&provenance.record)
        ));
        if let Some(origin) = &provenance.origin {
            out.push_str(&format!("{p3}origin: {}\n", quote_if_needed(origin)));
        }
        if let Some(key_id) = &provenance.key_id {
            out.push_str(&format!("{p3}key_id: {}\n", quote_if_needed(key_id)));
        }
    }
    if let Some(build) = &integration.build {
        out.push_str(&format!("{p2}build:\n"));
        out.push_str(&format!("{p3}kind: {}\n", build.kind.as_str()));
        if !build.inputs.is_empty() {
            out.push_str(&format!("{p3}inputs:\n"));
            for input in &build.inputs {
                out.push_str(&format!("{p4}- {}\n", quote_if_needed(input)));
            }
        }
    }
    out
}

fn render_link_seq(out: &mut String, indent: &str, key: &str, values: &[String]) {
    if values.is_empty() {
        return;
    }
    out.push_str(&format!("{indent}{key}:\n"));
    for value in values {
        out.push_str(&format!("{}    - {}\n", indent, quote_if_needed(value)));
    }
}

/// Does `version` satisfy `req`? Full caret semantics (`^0.2.3` means
/// `>=0.2.3, <0.3.0`; `^0.0.3` means exactly `0.0.3`).
pub fn req_satisfied(req: VersionReq, version: SemVer) -> bool {
    match req {
        VersionReq::Exact(pinned) => version == pinned,
        VersionReq::Caret(base) => {
            if version < base {
                return false;
            }
            if base.major > 0 {
                version.major == base.major
            } else if base.minor > 0 {
                version.major == 0 && version.minor == base.minor
            } else {
                version == base
            }
        }
    }
}

// ── Tier helpers ────────────────────────────────────────────────────────────

impl Tier {
    pub fn as_str(self) -> &'static str {
        match self {
            Tier::Native => "native",
            Tier::CShim => "c-shim",
            Tier::CxxShim => "cxx-shim",
            Tier::WasmComponent => "wasm-component",
            Tier::ForeignRuntime => "foreign-runtime",
        }
    }

    pub fn parse(s: &str, line: usize) -> Result<Tier, ManifestError> {
        match s {
            "native" => Ok(Tier::Native),
            "c-shim" => Ok(Tier::CShim),
            "cxx-shim" => Ok(Tier::CxxShim),
            "wasm-component" => Ok(Tier::WasmComponent),
            "foreign-runtime" => Ok(Tier::ForeignRuntime),
            other => Err(ManifestError {
                line,
                message: format!(
                    "unknown tier `{other}` (expected native, c-shim, \
                     cxx-shim, wasm-component, or foreign-runtime)"
                ),
            }),
        }
    }
}

impl SemVer {
    pub fn parse(s: &str, line: usize) -> Result<SemVer, ManifestError> {
        let parts: Vec<&str> = s.split('.').collect();
        let bad = || ManifestError {
            line,
            message: format!("bad version `{s}` (expected strict MAJOR.MINOR.PATCH, digits only)"),
        };
        if parts.len() != 3 {
            return Err(bad());
        }
        let mut nums = [0u64; 3];
        for (i, part) in parts.iter().enumerate() {
            if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
                return Err(bad());
            }
            // Strict SemVer: no leading zeros.
            if part.len() > 1 && part.starts_with('0') {
                return Err(bad());
            }
            nums[i] = part.parse().map_err(|_| bad())?;
        }
        Ok(SemVer {
            major: nums[0],
            minor: nums[1],
            patch: nums[2],
        })
    }
}

impl std::fmt::Display for SemVer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

impl VersionReq {
    pub fn parse(s: &str, line: usize) -> Result<VersionReq, ManifestError> {
        if let Some(pinned) = s.strip_prefix('=') {
            return Ok(VersionReq::Exact(SemVer::parse(pinned, line)?));
        }
        // Anything that is not a bare version is either garbage or a
        // v2 range — both are loud errors, never misparses (P-003 §3).
        if s.contains([' ', ',', '<', '>', '*', '^', '~', '|', '&']) || s.is_empty() {
            return Err(ManifestError {
                line,
                message: format!(
                    "bad version requirement `{s}` (v1 supports `1.2.3` \
                     for caret and `=1.2.3` for exact; compound ranges \
                     are v2)"
                ),
            });
        }
        Ok(VersionReq::Caret(SemVer::parse(s, line)?))
    }
}

// ── Generic tree parser (shared by manifest + lockfile) ────────────────────

/// A parsed block structure, before schema validation.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Node {
    Scalar(String),
    Seq(Vec<(String, usize)>),
    Map(BTreeMap<String, (Node, usize)>),
}

/// One physical line with its indent level and 1-based number.
struct PhysLine<'a> {
    indent: usize,
    text: &'a str,
    line: usize,
}

/// Split text into physical lines. Tabs in leading whitespace are a
/// loud error (P-003 §1 — never a guess). Returns lines with `\r`
/// stripped (manifest files are LF-canonical, P-004 D2).
fn physical_lines(text: &str) -> Result<Vec<PhysLine<'_>>, ManifestError> {
    let mut out = Vec::new();
    for (idx, raw) in text.split('\n').enumerate() {
        let line_no = idx + 1;
        let stripped = raw.strip_suffix('\r').unwrap_or(raw);
        let indent = stripped.len() - stripped.trim_start_matches(' ').len();
        let rest = &stripped[indent..];
        if rest.starts_with('\t') || stripped[..indent].contains('\t') {
            return Err(ManifestError {
                line: line_no,
                message: "tabs are not allowed (use spaces)".to_string(),
            });
        }
        // Blank lines (and pure-whitespace lines) carry no structure.
        if rest.trim().is_empty() {
            continue;
        }
        out.push(PhysLine {
            indent,
            text: rest,
            line: line_no,
        });
    }
    Ok(out)
}

/// Parse physical lines into a top-level map. Duplicate keys are
/// errors; dedent must land exactly on an enclosing level (Python
/// rule — a dedent to a level that matches nothing is an error, the
/// same discipline as LANGUAGE_SPEC.md §2).
fn parse_tree(text: &str) -> Result<BTreeMap<String, (Node, usize)>, ManifestError> {
    let lines = physical_lines(text)?;
    let (map, next) = parse_block(&lines, 0, 0)?;
    if next != lines.len() {
        // Unreachable if parse_block is correct (it consumes to a
        // dedent or EOF, and top level has nothing to dedent to) —
        // kept as a loud invariant rather than an assumption.
        return Err(ManifestError {
            line: lines[next].line,
            message: "unexpected content after top-level block".to_string(),
        });
    }
    Ok(map)
}

/// Parse a block starting at `pos` whose entries sit at `indent`.
/// Returns the map plus the first unconsumed position.
fn parse_block(
    lines: &[PhysLine<'_>],
    mut pos: usize,
    indent: usize,
) -> Result<(BTreeMap<String, (Node, usize)>, usize), ManifestError> {
    let mut map: BTreeMap<String, (Node, usize)> = BTreeMap::new();
    while pos < lines.len() {
        let current = &lines[pos];
        if current.indent < indent {
            break;
        }
        if current.indent > indent {
            return Err(ManifestError {
                line: current.line,
                message: format!(
                    "unexpected indent (expected {indent} spaces, found {})",
                    current.indent
                ),
            });
        }
        // Sequence items never appear directly in a map block.
        if let Some(item) = current.text.strip_prefix("- ") {
            return Err(ManifestError {
                line: current.line,
                message: format!("unexpected sequence item `{item}` (expected `key:` entry)"),
            });
        }
        if current.text.starts_with('-') {
            return Err(ManifestError {
                line: current.line,
                message: "malformed sequence item (expected `- value`)".to_string(),
            });
        }
        let (key, value) = split_entry(current)?;
        if map.contains_key(key) {
            return Err(ManifestError {
                line: current.line,
                message: format!("duplicate key `{key}`"),
            });
        }
        pos += 1;
        if value.is_empty() {
            // Nested block or sequence: the next line decides (it must
            // be MORE indented — a missing body is an error, not an
            // empty map, so `deps:` followed by nothing fails loudly).
            let Some(child) = lines.get(pos) else {
                return Err(ManifestError {
                    line: current.line,
                    message: format!("`{key}:` has no body (expected indented block)"),
                });
            };
            if child.indent <= indent {
                return Err(ManifestError {
                    line: current.line,
                    message: format!("`{key}:` has no body (expected indented block)"),
                });
            }
            if child.text.starts_with("- ") || child.text == "-" {
                let (seq, next) = parse_sequence(lines, pos, child.indent)?;
                map.insert(key.to_string(), (Node::Seq(seq), current.line));
                pos = next;
            } else {
                let (child_map, next) = parse_block(lines, pos, child.indent)?;
                map.insert(key.to_string(), (Node::Map(child_map), current.line));
                pos = next;
            }
        } else {
            map.insert(
                key.to_string(),
                (
                    Node::Scalar(parse_scalar(value, current.line)?),
                    current.line,
                ),
            );
        }
    }
    Ok((map, pos))
}

/// Parse a `- ` sequence starting at `pos` (all items at `indent`).
fn parse_sequence(
    lines: &[PhysLine<'_>],
    mut pos: usize,
    indent: usize,
) -> Result<(Vec<(String, usize)>, usize), ManifestError> {
    let mut seq = Vec::new();
    while pos < lines.len() {
        let current = &lines[pos];
        if current.indent < indent {
            break;
        }
        if current.indent > indent {
            return Err(ManifestError {
                line: current.line,
                message: format!(
                    "unexpected indent in sequence (expected {indent} spaces, found {})",
                    current.indent
                ),
            });
        }
        let Some(item) = current.text.strip_prefix("- ") else {
            if current.text == "-" {
                return Err(ManifestError {
                    line: current.line,
                    message: "empty sequence item (expected `- value`)".to_string(),
                });
            }
            // A `key:` line ends the sequence (belongs to the parent).
            break;
        };
        seq.push((parse_scalar(item, current.line)?, current.line));
        pos += 1;
    }
    Ok((seq, pos))
}

/// Split `key: value` (value may be empty). A missing colon, an empty
/// key, or a `- ` line reaching here is a loud error.
fn split_entry<'a>(line: &PhysLine<'a>) -> Result<(&'a str, &'a str), ManifestError> {
    let Some(colon) = line.text.find(':') else {
        return Err(ManifestError {
            line: line.line,
            message: format!("expected `key: value`, found `{}`", line.text),
        });
    };
    let key = line.text[..colon].trim();
    let value = line.text[colon + 1..].trim();
    if key.is_empty() {
        return Err(ManifestError {
            line: line.line,
            message: "empty key (expected `key: value`)".to_string(),
        });
    }
    if key.contains([' ', '\t']) {
        return Err(ManifestError {
            line: line.line,
            message: format!("bad key `{key}` (keys are single words)"),
        });
    }
    Ok((key, value))
}

/// Parse one scalar: `"…"` quoted string (with `\"`, `\\`, `\n`
/// escapes), `true`/`false`, all-digit integer, or a bare word.
/// Returned uniformly as String — schema validation interprets types
/// (a mistyped value fails THERE with a named key, not here).
fn parse_scalar(s: &str, line: usize) -> Result<String, ManifestError> {
    if let Some(rest) = s.strip_prefix('"') {
        // Scan to the first UNESCAPED quote: that closes the string.
        // Anything non-blank after it is an error (`"a" "b"`), and no
        // closer at all is unterminated. Interior bare quotes can only
        // surface here — a closer followed by junk.
        let mut out = String::new();
        let mut chars = rest.chars();
        let mut closed = false;
        while let Some(c) = chars.next() {
            match c {
                '"' => {
                    closed = true;
                    break;
                }
                '\\' => match chars.next() {
                    Some('"') => out.push('"'),
                    Some('\\') => out.push('\\'),
                    Some('n') => out.push('\n'),
                    Some(other) => {
                        return Err(ManifestError {
                            line,
                            message: format!(
                                "bad escape `\\{other}` (expected \\\", \\\\, or \\n)"
                            ),
                        })
                    }
                    None => {
                        return Err(ManifestError {
                            line,
                            message: "dangling backslash in quoted string".to_string(),
                        })
                    }
                },
                c => out.push(c),
            }
        }
        if !closed {
            return Err(ManifestError {
                line,
                message: "unterminated quoted string".to_string(),
            });
        }
        let tail: String = chars.collect();
        if !tail.trim().is_empty() {
            return Err(ManifestError {
                line,
                message: "unexpected content after quoted string".to_string(),
            });
        }
        return Ok(out);
    }
    if s.contains('"') {
        return Err(ManifestError {
            line,
            message: "stray quote (quote the whole value to use quotes)".to_string(),
        });
    }
    Ok(s.to_string())
}

// ── Schema: manifest ────────────────────────────────────────────────────────

fn take_scalar(
    map: &BTreeMap<String, (Node, usize)>,
    key: &str,
    required: bool,
    context: &str,
) -> Result<Option<(String, usize)>, ManifestError> {
    match map.get(key) {
        None => {
            if required {
                Err(ManifestError {
                    line: 0,
                    message: format!("{context} is missing required key `{key}`"),
                })
            } else {
                Ok(None)
            }
        }
        Some((Node::Scalar(value), line)) => Ok(Some((value.clone(), *line))),
        Some((_, line)) => Err(ManifestError {
            line: *line,
            message: format!("{context} key `{key}` must be a scalar value"),
        }),
    }
}

fn take_map<'a>(
    map: &'a BTreeMap<String, (Node, usize)>,
    key: &str,
    required: bool,
    context: &str,
) -> Result<Option<(&'a BTreeMap<String, (Node, usize)>, usize)>, ManifestError> {
    match map.get(key) {
        None => {
            if required {
                Err(ManifestError {
                    line: 0,
                    message: format!("{context} is missing required key `{key}`"),
                })
            } else {
                Ok(None)
            }
        }
        Some((Node::Map(child), line)) => Ok(Some((child, *line))),
        Some((_, line)) => Err(ManifestError {
            line: *line,
            message: format!("{context} key `{key}` must be a block"),
        }),
    }
}

fn take_seq<'a>(
    map: &'a BTreeMap<String, (Node, usize)>,
    key: &str,
    required: bool,
    context: &str,
) -> Result<Option<&'a Vec<(String, usize)>>, ManifestError> {
    match map.get(key) {
        None => {
            if required {
                Err(ManifestError {
                    line: 0,
                    message: format!("{context} is missing required key `{key}`"),
                })
            } else {
                Ok(None)
            }
        }
        Some((Node::Seq(items), _)) => Ok(Some(items)),
        Some((_, line)) => Err(ManifestError {
            line: *line,
            message: format!("{context} key `{key}` must be a `- ` sequence"),
        }),
    }
}

fn parse_bool(value: &str, line: usize, label: &str) -> Result<bool, ManifestError> {
    match value {
        "true" => Ok(true),
        "false" => Ok(false),
        other => Err(ManifestError {
            line,
            message: format!("`{label}` must be true or false, found `{other}`"),
        }),
    }
}

/// Relative, shell-free path inside a package. No absolute paths, no `..`,
/// no backslashes, no whitespace or shell metacharacters.
fn validate_safe_path(value: &str, line: usize, field: &str) -> Result<(), ManifestError> {
    let bad = || ManifestError {
        line,
        message: format!("bad {field} `{value}` (expected a relative, shell-free package path)"),
    };
    if value.is_empty()
        || value.starts_with('/')
        || value.contains('\\')
        || value.contains(':')
        || value.split('/').any(|part| part == ".." || part.is_empty())
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'/' | b'-' | b'+'))
    {
        return Err(bad());
    }
    Ok(())
}

/// A reference token (WIT package/world, provenance origin/key). Allows
/// `:` and `/` for WIT package refs but no shell or quote characters.
fn validate_ref(value: &str, line: usize, field: &str) -> Result<(), ManifestError> {
    if value.is_empty()
        || !value.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'/' | b'-' | b'+' | b':')
        })
    {
        return Err(ManifestError {
            line,
            message: format!("bad {field} `{value}` (unsupported characters)"),
        });
    }
    Ok(())
}

fn seq_strings(
    map: &BTreeMap<String, (Node, usize)>,
    key: &str,
    context: &str,
    check: fn(&str, usize, &str) -> Result<(), ManifestError>,
) -> Result<Vec<String>, ManifestError> {
    let mut out = Vec::new();
    if let Some(items) = take_seq(map, key, false, context)? {
        for (value, line) in items {
            check(value, *line, &format!("{context} key `{key}`"))?;
            out.push(value.clone());
        }
    }
    Ok(out)
}

/// Link inputs are allowlisted: no command strings, shell syntax, absolute
/// paths, or arbitrary linker flags can be expressed.
fn validate_link_inputs(
    link: &LinkInputs,
    line: usize,
    context: &str,
) -> Result<(), ManifestError> {
    const ALLOWED_FLAGS: &[&str] = &["-pthread", "-lm", "-ldl", "-lc", "-lz", "-lstdc++"];
    for library in &link.libraries {
        if library.is_empty()
            || !library
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-' | b'+'))
        {
            return Err(ManifestError {
                line,
                message: format!(
                    "{context}: link library `{library}` rejected (plain library names only)"
                ),
            });
        }
    }
    for path in &link.search_paths {
        validate_safe_path(path, line, &format!("{context} link search path"))?;
    }
    for flag in &link.flags {
        if !ALLOWED_FLAGS.contains(&flag.as_str()) {
            return Err(ManifestError {
                line,
                message: format!(
                    "{context}: link flag `{flag}` rejected (allowlist: {})",
                    ALLOWED_FLAGS.join(", ")
                ),
            });
        }
    }
    Ok(())
}

/// A descriptor variant must agree with the declaring tier. Mismatches are
/// errors, never silently ignored — that is how audit tiers rot.
pub fn validate_integration_for_tier(
    integration: &Integration,
    tier: Tier,
    name: &str,
    line: usize,
) -> Result<(), ManifestError> {
    if tier == Tier::Native {
        if integration != &Integration::default() {
            return Err(ManifestError {
                line,
                message: format!(
                    "`{name}` is native and cannot carry integration metadata \
                     (tiers 2-5 only)"
                ),
            });
        }
        return Ok(());
    }
    match (&integration.descriptor, tier) {
        (Some(Descriptor::CHeaders { headers, .. }), Tier::CShim) if headers.is_empty() => {
            Err(ManifestError {
                line,
                message: format!("`{name}` (c-shim) needs at least one header"),
            })
        }
        (Some(Descriptor::CHeaders { bindings: None, .. }), Tier::CxxShim) => Err(ManifestError {
            line,
            message: format!("`{name}` (cxx-shim) needs `bindings:` in its c-headers descriptor"),
        }),
        (Some(Descriptor::CHeaders { .. }), Tier::CShim | Tier::CxxShim) => Ok(()),
        (Some(Descriptor::Wit { .. }), Tier::WasmComponent) => Ok(()),
        (Some(Descriptor::ForeignRuntime { .. }), Tier::ForeignRuntime) => Ok(()),
        (Some(descriptor), _) => Err(ManifestError {
            line,
            message: format!(
                "`{name}` has a descriptor for tier `{}` on tier `{}`",
                match descriptor {
                    Descriptor::CHeaders { .. } => "c-shim/cxx-shim",
                    Descriptor::Wit { .. } => "wasm-component",
                    Descriptor::ForeignRuntime { .. } => "foreign-runtime",
                },
                tier.as_str()
            ),
        }),
        (None, _) => Ok(()),
    }
}

/// Parse the shared `integration:` block (manifest or lockfile).
fn integration_of(
    node: &Node,
    line: usize,
    context: &str,
) -> Result<Option<Integration>, ManifestError> {
    let Node::Map(map) = node else {
        return Err(ManifestError {
            line,
            message: format!("{context} key `integration` must be a block"),
        });
    };
    reject_unknown(
        map,
        &["artifacts", "descriptor", "link", "provenance", "build"],
        context,
    )?;
    let mut integration = Integration::default();

    if let Some((artifacts, _)) = take_map(map, "artifacts", false, context)? {
        for (target, (artifact_node, artifact_line)) in artifacts {
            if target.is_empty()
                || !target
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
            {
                return Err(ManifestError {
                    line: *artifact_line,
                    message: format!(
                        "bad artifact target `{target}` (expected a target triple or `any`)"
                    ),
                });
            }
            let (path, content, runtime) = match artifact_node {
                Node::Scalar(path) => {
                    validate_safe_path(path, *artifact_line, "artifact path")?;
                    (path.clone(), None, Vec::new())
                }
                Node::Map(artifact_map) => {
                    reject_unknown(artifact_map, &["path", "content", "runtime"], context)?;
                    let (path, path_line) = take_scalar(artifact_map, "path", true, context)?
                        .ok_or(ManifestError {
                            line: *artifact_line,
                            message: format!("artifact `{target}` is missing `path:`"),
                        })?;
                    validate_safe_path(&path, path_line, "artifact path")?;
                    let content = match take_scalar(artifact_map, "content", false, context)? {
                        Some((hash, hash_line)) => {
                            if !valid_content_hash(&hash) {
                                return Err(ManifestError {
                                    line: hash_line,
                                    message: format!(
                                        "artifact `{target}` has bad content hash (expected `sha256:<64 hex chars>`)"
                                    ),
                                });
                            }
                            Some(hash)
                        }
                        None => None,
                    };
                    let mut runtime = Vec::new();
                    if let Some((runtime_map, _)) =
                        take_map(artifact_map, "runtime", false, context)?
                    {
                        for (name, (sidecar_node, sidecar_line)) in runtime_map {
                            if name.is_empty()
                                || !name.bytes().all(|byte| {
                                    byte.is_ascii_alphanumeric()
                                        || matches!(byte, b'_' | b'.' | b'-')
                                })
                            {
                                return Err(ManifestError {
                                    line: *sidecar_line,
                                    message: format!("bad runtime artifact name `{name}`"),
                                });
                            }
                            let (sidecar_path, sidecar_content) = match sidecar_node {
                                Node::Scalar(path) => {
                                    validate_safe_path(
                                        path,
                                        *sidecar_line,
                                        "runtime artifact path",
                                    )?;
                                    (path.clone(), None)
                                }
                                Node::Map(sidecar_map) => {
                                    reject_unknown(sidecar_map, &["path", "content"], context)?;
                                    let (path, path_line) =
                                        take_scalar(sidecar_map, "path", true, context)?.ok_or(
                                            ManifestError {
                                                line: *sidecar_line,
                                                message: format!(
                                                    "runtime artifact `{name}` is missing `path:`"
                                                ),
                                            },
                                        )?;
                                    validate_safe_path(&path, path_line, "runtime artifact path")?;
                                    let content = match take_scalar(
                                        sidecar_map,
                                        "content",
                                        false,
                                        context,
                                    )? {
                                        Some((hash, hash_line)) => {
                                            if !valid_content_hash(&hash) {
                                                return Err(ManifestError {
                                                        line: hash_line,
                                                        message: format!(
                                                            "runtime artifact `{name}` has bad content hash (expected `sha256:<64 hex chars>`)"
                                                        ),
                                                    });
                                            }
                                            Some(hash)
                                        }
                                        None => None,
                                    };
                                    (path, content)
                                }
                                _ => {
                                    return Err(ManifestError {
                                        line: *sidecar_line,
                                        message: format!(
                                            "runtime artifact `{name}` must be a path or a block"
                                        ),
                                    })
                                }
                            };
                            runtime.push(RuntimeArtifact {
                                name: name.clone(),
                                path: sidecar_path,
                                content: sidecar_content,
                            });
                        }
                    }
                    (path, content, runtime)
                }
                _ => {
                    return Err(ManifestError {
                        line: *artifact_line,
                        message: format!("artifact `{target}` must be a path or a block"),
                    })
                }
            };
            integration.artifacts.push(TargetArtifact {
                target: target.clone(),
                path,
                content,
                runtime,
            });
        }
    }

    match map.get("descriptor") {
        Some((Node::Map(descriptor_map), descriptor_line)) => {
            let (kind, kind_line) =
                take_scalar(descriptor_map, "kind", true, context)?.ok_or(ManifestError {
                    line: *descriptor_line,
                    message: "descriptor is missing `kind:`".to_string(),
                })?;
            let descriptor = match kind.as_str() {
                "c-headers" => {
                    reject_unknown(descriptor_map, &["kind", "headers", "bindings"], context)?;
                    let headers = seq_strings(
                        descriptor_map,
                        "headers",
                        context,
                        validate_safe_path,
                    )?;
                    if headers.is_empty() {
                        return Err(ManifestError {
                            line: kind_line,
                            message: "c-headers descriptor needs at least one `headers:` item"
                                .to_string(),
                        });
                    }
                    let bindings = match take_scalar(descriptor_map, "bindings", false, context)? {
                        Some((bindings, bindings_line)) => {
                            validate_safe_path(&bindings, bindings_line, "bindings")?;
                            Some(bindings)
                        }
                        None => None,
                    };
                    Descriptor::CHeaders { headers, bindings }
                }
                "wit" => {
                    reject_unknown(descriptor_map, &["kind", "file", "world", "package"], context)?;
                    let (file, file_line) = take_scalar(descriptor_map, "file", true, context)?
                        .ok_or(ManifestError {
                            line: kind_line,
                            message: "wit descriptor is missing `file:`".to_string(),
                        })?;
                    validate_safe_path(&file, file_line, "wit file")?;
                    let world = match take_scalar(descriptor_map, "world", false, context)? {
                        Some((world, world_line)) => {
                            validate_ref(&world, world_line, "wit world")?;
                            Some(world)
                        }
                        None => None,
                    };
                    let package = match take_scalar(descriptor_map, "package", false, context)? {
                        Some((package, package_line)) => {
                            validate_ref(&package, package_line, "wit package")?;
                            Some(package)
                        }
                        None => None,
                    };
                    Descriptor::Wit {
                        file,
                        world,
                        package,
                    }
                }
                "foreign-runtime" => {
                    reject_unknown(
                        descriptor_map,
                        &["kind", "runtime", "version", "entrypoint", "bindings"],
                        context,
                    )?;
                    let (runtime, runtime_line) =
                        take_scalar(descriptor_map, "runtime", true, context)?.ok_or(
                            ManifestError {
                                line: kind_line,
                                message: "foreign-runtime descriptor is missing `runtime:`"
                                    .to_string(),
                            },
                        )?;
                    validate_ref(&runtime, runtime_line, "runtime")?;
                    let (version, version_line) =
                        take_scalar(descriptor_map, "version", true, context)?.ok_or(
                            ManifestError {
                                line: kind_line,
                                message: "foreign-runtime descriptor is missing `version:`"
                                    .to_string(),
                            },
                        )?;
                    // Runtime versions are pinned exactly, not ranges.
                    SemVer::parse(&version, version_line)?;
                    let entrypoint = match take_scalar(descriptor_map, "entrypoint", false, context)?
                    {
                        Some((entrypoint, entrypoint_line)) => {
                            validate_safe_path(&entrypoint, entrypoint_line, "entrypoint")?;
                            Some(entrypoint)
                        }
                        None => None,
                    };
                    let (bindings, bindings_line) =
                        take_scalar(descriptor_map, "bindings", false, context)?.ok_or(
                            ManifestError {
                                line: kind_line,
                                message: "foreign-runtime descriptor is missing `bindings:`"
                                    .to_string(),
                            },
                        )?;
                    validate_safe_path(&bindings, bindings_line, "bindings")?;
                    Descriptor::ForeignRuntime {
                        runtime,
                        version,
                        entrypoint,
                        bindings,
                    }
                }
                other => {
                    return Err(ManifestError {
                        line: kind_line,
                        message: format!(
                            "unknown descriptor kind `{other}` (expected c-headers, wit, or foreign-runtime)"
                        ),
                    })
                }
            };
            integration.descriptor = Some(descriptor);
        }
        Some((_, descriptor_line)) => {
            return Err(ManifestError {
                line: *descriptor_line,
                message: format!("{context} key `descriptor` must be a block"),
            })
        }
        None => {}
    }

    match map.get("link") {
        Some((Node::Map(link_map), link_line)) => {
            reject_unknown(link_map, &["libraries", "search_paths", "flags"], context)?;
            let link = LinkInputs {
                libraries: seq_strings(link_map, "libraries", context, validate_ref)?,
                search_paths: seq_strings(link_map, "search_paths", context, validate_safe_path)?,
                flags: seq_strings(link_map, "flags", context, |value, line, field| {
                    if value.is_empty() {
                        return Err(ManifestError {
                            line,
                            message: format!("bad {field} (empty flag)"),
                        });
                    }
                    Ok(())
                })?,
            };
            validate_link_inputs(&link, *link_line, context)?;
            integration.link = Some(link);
        }
        Some((_, link_line)) => {
            return Err(ManifestError {
                line: *link_line,
                message: format!("{context} key `link` must be a block"),
            })
        }
        None => {}
    }

    match map.get("provenance") {
        Some((Node::Map(provenance_map), provenance_line)) => {
            reject_unknown(provenance_map, &["record", "origin", "key_id"], context)?;
            let (record, record_line) = take_scalar(provenance_map, "record", true, context)?
                .ok_or(ManifestError {
                    line: *provenance_line,
                    message: "provenance is missing `record:`".to_string(),
                })?;
            validate_safe_path(&record, record_line, "provenance record")?;
            let origin = match take_scalar(provenance_map, "origin", false, context)? {
                Some((origin, origin_line)) => {
                    validate_ref(&origin, origin_line, "provenance origin")?;
                    Some(origin)
                }
                None => None,
            };
            let key_id = match take_scalar(provenance_map, "key_id", false, context)? {
                Some((key_id, key_id_line)) => {
                    validate_ref(&key_id, key_id_line, "provenance key_id")?;
                    Some(key_id)
                }
                None => None,
            };
            integration.provenance = Some(Provenance {
                record,
                origin,
                key_id,
            });
        }
        Some((_, provenance_line)) => {
            return Err(ManifestError {
                line: *provenance_line,
                message: format!("{context} key `provenance` must be a block"),
            })
        }
        None => {}
    }

    match map.get("build") {
        Some((Node::Map(build_map), build_line)) => {
            reject_unknown(build_map, &["kind", "inputs"], context)?;
            let (kind, kind_line) =
                take_scalar(build_map, "kind", true, context)?.ok_or(ManifestError {
                    line: *build_line,
                    message: "build policy is missing `kind:`".to_string(),
                })?;
            let kind = BuildKind::parse(&kind, kind_line)?;
            let inputs = seq_strings(build_map, "inputs", context, validate_safe_path)?;
            integration.build = Some(BuildPolicy { kind, inputs });
        }
        Some((_, build_line)) => {
            return Err(ManifestError {
                line: *build_line,
                message: format!("{context} key `build` must be a block"),
            })
        }
        None => {}
    }

    Ok(Some(integration))
}

/// Unknown keys are loud errors (typo protection); `x-`-prefixed keys
/// are the forward-compat escape hatch and ignored (P-003 §1).
fn reject_unknown(
    map: &BTreeMap<String, (Node, usize)>,
    known: &[&str],
    context: &str,
) -> Result<(), ManifestError> {
    for (key, (_, line)) in map {
        if !known.contains(&key.as_str()) && !key.starts_with("x-") {
            return Err(ManifestError {
                line: *line,
                message: format!("unknown key `{key}` in {context}"),
            });
        }
    }
    Ok(())
}

fn valid_package_name(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(c) if c.is_ascii_lowercase() => {}
        _ => return false,
    }
    name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// Validate a project/package name against the authoritative rules
/// (create spec §4: `create` consumes these, never redefines them).
/// Covers both shape AND the reserved prefixes (`std*`, `noct*`,
/// `core`) so callers get one verdict.
pub fn validate_project_name(name: &str) -> Result<(), String> {
    if !valid_package_name(name) {
        return Err(format!(
            "bad project name `{name}` (lowercase snake_case, start with a letter, max 64 chars)"
        ));
    }
    if name.starts_with("std") || name.starts_with("noct") || name == "core" {
        return Err(format!(
            "project name `{name}` is reserved (`std*`, `noct*`, `core`)"
        ));
    }
    Ok(())
}

fn manifest_of(tree: &BTreeMap<String, (Node, usize)>) -> Result<Manifest, ManifestError> {
    reject_unknown(
        tree,
        &["package", "syntax", "dependencies", "dev_dependencies"],
        "manifest",
    )?;
    let (package_map, _) = take_map(tree, "package", true, "manifest")?.ok_or(ManifestError {
        line: 0,
        message: "manifest is missing required section `package:`".to_string(),
    })?;
    reject_unknown(
        package_map,
        &[
            "name",
            "version",
            "description",
            "authors",
            "license",
            "edition",
            "integration",
        ],
        "package:",
    )?;

    let (name, name_line) =
        take_scalar(package_map, "name", true, "package:")?.ok_or(ManifestError {
            line: 0,
            message: "package: is missing required key `name`".to_string(),
        })?;
    if let Err(message) = validate_project_name(&name) {
        return Err(ManifestError {
            line: name_line,
            message,
        });
    }
    let (version_s, version_line) =
        take_scalar(package_map, "version", true, "package:")?.ok_or(ManifestError {
            line: 0,
            message: "package: is missing required key `version`".to_string(),
        })?;
    let version = SemVer::parse(&version_s, version_line)?;
    let description = take_scalar(package_map, "description", false, "package:")?.map(|(v, _)| v);
    let license = take_scalar(package_map, "license", false, "package:")?.map(|(v, _)| v);
    let edition = take_scalar(package_map, "edition", false, "package:")?.map(|(v, _)| v);
    let integration = match package_map.get("integration") {
        Some((node, integration_line)) => {
            let integration =
                integration_of(node, *integration_line, "package:")?.ok_or(ManifestError {
                    line: *integration_line,
                    message: "empty `integration:` block".to_string(),
                })?;
            Some(integration)
        }
        None => None,
    };
    let mut authors = Vec::new();
    if let Some((Node::Seq(items), _)) = package_map.get("authors") {
        for (author, _) in items {
            authors.push(author.clone());
        }
    } else if package_map.contains_key("authors") {
        let line = package_map["authors"].1;
        return Err(ManifestError {
            line,
            message: "package: key `authors` must be a `- ` sequence".to_string(),
        });
    }

    let mut dependencies = Vec::new();
    let syntax = match take_map(tree, "syntax", false, "manifest")? {
        Some((syntax_map, syntax_line)) => {
            reject_unknown(syntax_map, &["provider", "forms", "events"], "syntax:")?;
            let (provider, provider_line) = take_scalar(syntax_map, "provider", true, "syntax:")?
                .ok_or(ManifestError {
                    line: syntax_line,
                    message: "syntax: is missing required key `provider`".to_string(),
                })?;
            if !valid_package_name(&provider) {
                return Err(ManifestError {
                    line: provider_line,
                    message: format!("bad syntax provider `{provider}` (lowercase snake_case)"),
                });
            }
            let forms = take_seq(syntax_map, "forms", true, "syntax:")?
                .ok_or(ManifestError {
                    line: syntax_line,
                    message: "syntax: is missing required key `forms`".to_string(),
                })?;
            if forms.is_empty() {
                return Err(ManifestError {
                    line: syntax_line,
                    message: "syntax: `forms` must not be empty".to_string(),
                });
            }
            let mut seen_forms = HashSet::new();
            let mut registered_forms = Vec::with_capacity(forms.len());
            for (form, form_line) in forms {
                if !valid_package_name(form) {
                    return Err(ManifestError {
                        line: *form_line,
                        message: format!("bad syntax form `{form}` (lowercase snake_case)"),
                    });
                }
                if !seen_forms.insert(form.as_str()) {
                    return Err(ManifestError {
                        line: *form_line,
                        message: format!("duplicate syntax form `{form}`"),
                    });
                }
                registered_forms.push(form.clone());
            }
            let events = take_seq(syntax_map, "events", false, "syntax:")?;
            let mut seen_events = HashSet::new();
            let mut registered_events = Vec::with_capacity(events.map_or(0, Vec::len));
            if let Some(events) = events {
                for (event, event_line) in events {
                    if !valid_package_name(event) {
                        return Err(ManifestError {
                            line: *event_line,
                            message: format!("bad syntax event `{event}` (lowercase snake_case)"),
                        });
                    }
                    if !seen_events.insert(event.as_str()) {
                        return Err(ManifestError {
                            line: *event_line,
                            message: format!("duplicate syntax event `{event}`"),
                        });
                    }
                    registered_events.push(event.clone());
                }
            }
            Some(SyntaxProvider {
                provider,
                forms: registered_forms,
                events: registered_events,
            })
        }
        None => None,
    };
    if let Some((deps_map, _)) = take_map(tree, "dependencies", false, "manifest")? {
        for (dep_name, (node, line)) in deps_map {
            dependencies.push(dependency_of(dep_name, node, *line, "dependencies:")?);
        }
    }
    let mut dev_dependencies = Vec::new();
    if let Some((deps_map, _)) = take_map(tree, "dev_dependencies", false, "manifest")? {
        for (dep_name, (node, line)) in deps_map {
            dev_dependencies.push(dependency_of(dep_name, node, *line, "dev_dependencies:")?);
        }
    }
    // A dependency in both tables is an error (which table wins would
    // be a silent guess — fail loudly instead).
    let main_names: HashSet<&str> = dependencies.iter().map(|d| d.name.as_str()).collect();
    for dev in &dev_dependencies {
        if main_names.contains(dev.name.as_str()) {
            return Err(ManifestError {
                line: 0,
                message: format!(
                    "`{}` is in both dependencies: and dev_dependencies: \
                     (pick one table)",
                    dev.name
                ),
            });
        }
    }

    Ok(Manifest {
        package: Package {
            name,
            version,
            description,
            authors,
            license,
            edition,
            integration,
        },
        syntax,
        dependencies,
        dev_dependencies,
    })
}

fn dependency_of(
    name: &str,
    node: &Node,
    line: usize,
    context: &str,
) -> Result<Dependency, ManifestError> {
    if !valid_package_name(name) {
        return Err(ManifestError {
            line,
            message: format!("bad dependency name `{name}` (lowercase snake_case)"),
        });
    }
    match node {
        // Scalar form: a version requirement, native tier, registry.
        Node::Scalar(req_s) => Ok(Dependency {
            name: name.to_string(),
            req: VersionReq::parse(req_s, line)?,
            tier: Tier::Native,
            opt_in: false,
            experimental: false,
            integration: None,
            source: Source::Registry,
        }),
        Node::Map(map) => {
            reject_unknown(
                map,
                &[
                    "version",
                    "tier",
                    "opt_in",
                    "experimental",
                    "integration",
                    "source",
                    "path",
                    "git",
                    "rev",
                ],
                context,
            )?;
            let (req_s, req_line) =
                take_scalar(map, "version", true, context)?.ok_or(ManifestError {
                    line,
                    message: format!("dependency `{name}` is missing required key `version`"),
                })?;
            let req = VersionReq::parse(&req_s, req_line)?;
            let tier = match take_scalar(map, "tier", false, context)? {
                Some((tier_s, tier_line)) => Tier::parse(&tier_s, tier_line)?,
                None => Tier::Native,
            };
            let opt_in = match take_scalar(map, "opt_in", false, context)? {
                Some((flag, flag_line)) => parse_bool(&flag, flag_line, "opt_in")?,
                None => false,
            };
            // The opt-in rule (P-003 §4): REQUIRED with foreign-runtime,
            // ERROR with anything else.
            if tier == Tier::ForeignRuntime && !opt_in {
                return Err(ManifestError {
                    line,
                    message: format!(
                        "dependency `{name}` has tier foreign-runtime \
                         without `opt_in: true` (explicit opt-in required)"
                    ),
                });
            }
            if tier != Tier::ForeignRuntime && opt_in {
                return Err(ManifestError {
                    line,
                    message: format!(
                        "dependency `{name}` sets `opt_in: true` without \
                         tier foreign-runtime (stray opt-ins are errors)"
                    ),
                });
            }
            let experimental = match take_scalar(map, "experimental", false, context)? {
                Some((flag, flag_line)) => parse_bool(&flag, flag_line, "experimental")?,
                None => tier == Tier::CxxShim,
            };
            let integration = match map.get("integration") {
                Some((node, integration_line)) => {
                    let integration =
                        integration_of(node, *integration_line, context)?.ok_or(ManifestError {
                            line: *integration_line,
                            message: "empty `integration:` block".to_string(),
                        })?;
                    validate_integration_for_tier(&integration, tier, name, *integration_line)?;
                    Some(integration)
                }
                None => None,
            };
            let source = source_of(map, name, line, context)?;
            Ok(Dependency {
                name: name.to_string(),
                req,
                tier,
                opt_in,
                experimental,
                integration,
                source,
            })
        }
        Node::Seq(_) => Err(ManifestError {
            line,
            message: format!("dependency `{name}` must be a version or a block"),
        }),
    }
}

fn source_of(
    map: &BTreeMap<String, (Node, usize)>,
    dep_name: &str,
    line: usize,
    context: &str,
) -> Result<Source, ManifestError> {
    // Long form: `source:` block with exactly one of path/git.
    if let Some((Node::Map(src_map), src_line)) = map.get("source") {
        reject_unknown(src_map, &["path", "git", "rev"], context)?;
        let has_path = src_map.contains_key("path");
        let has_git = src_map.contains_key("git");
        if has_path == has_git {
            return Err(ManifestError {
                line: *src_line,
                message: format!(
                    "dependency `{dep_name}` source: needs exactly one of \
                     `path:` or `git:`"
                ),
            });
        }
        if has_path {
            let (path, _) = take_scalar(src_map, "path", true, context)?.ok_or(ManifestError {
                line: *src_line,
                message: format!("dependency `{dep_name}` source: missing `path:`"),
            })?;
            if take_scalar(src_map, "rev", false, context)?.is_some() {
                return Err(ManifestError {
                    line: *src_line,
                    message: format!(
                        "dependency `{dep_name}` source: `rev:` needs `git:`, not `path:`"
                    ),
                });
            }
            return Ok(Source::Path(path));
        }
        let (url, _) = take_scalar(src_map, "git", true, context)?.ok_or(ManifestError {
            line: *src_line,
            message: format!("dependency `{dep_name}` source: missing `git:`"),
        })?;
        let rev = take_scalar(src_map, "rev", false, context)?.map(|(v, _)| v);
        return Ok(Source::Git { url, rev });
    } else if map.contains_key("source") {
        // Scalar form: only the default is spellable (`source:
        // registry` — this is what the lockfile serializer emits,
        // P-003 §5). Anything else must use the block form.
        let src_line = map["source"].1;
        match &map["source"].0 {
            Node::Scalar(value) if value == "registry" => return Ok(Source::Registry),
            _ => {
                return Err(ManifestError {
                    line: src_line,
                    message: format!(
                        "dependency `{dep_name}` key `source` must be a block \
                         (or exactly `source: registry`)"
                    ),
                })
            }
        }
    }
    // Short forms: top-level `path:` / `git:` inside the dep block.
    let has_path = map.contains_key("path");
    let has_git = map.contains_key("git");
    if has_path && has_git {
        return Err(ManifestError {
            line,
            message: format!("dependency `{dep_name}` has both `path:` and `git:` (pick one)"),
        });
    }
    if has_path {
        let (path, _) = take_scalar(map, "path", true, context)?.ok_or(ManifestError {
            line,
            message: format!("dependency `{dep_name}` is missing `path:` value"),
        })?;
        return Ok(Source::Path(path));
    }
    if has_git {
        let (url, _) = take_scalar(map, "git", true, context)?.ok_or(ManifestError {
            line,
            message: format!("dependency `{dep_name}` is missing `git:` value"),
        })?;
        let rev = take_scalar(map, "rev", false, context)?.map(|(v, _)| v);
        return Ok(Source::Git { url, rev });
    }
    if map.contains_key("rev") {
        return Err(ManifestError {
            line,
            message: format!("dependency `{dep_name}` key `rev:` needs `git:`"),
        });
    }
    Ok(Source::Registry)
}

// ── Schema: lockfile ────────────────────────────────────────────────────────

fn lockfile_of(tree: &BTreeMap<String, (Node, usize)>) -> Result<Lockfile, ManifestError> {
    reject_unknown(tree, &["lock_version", "packages"], "lockfile")?;
    let (version_s, _) =
        take_scalar(tree, "lock_version", true, "lockfile")?.ok_or(ManifestError {
            line: 0,
            message: "lockfile is missing required key `lock_version`".to_string(),
        })?;
    if version_s != "1" {
        return Err(ManifestError {
            line: 0,
            message: format!("unsupported lock_version `{version_s}` (this tool reads 1)"),
        });
    }
    let mut packages = Vec::new();
    // A stdlib-only project has an empty dependency closure, and M5's
    // `noct audit --require-signed` gate must still be runnable on it.
    // `packages: {}` spells that explicitly; a bare `packages:` with no
    // indented body stays a loud error (see parse_block).
    if let Some((Node::Scalar(marker), line)) = tree.get("packages") {
        if marker.trim() != "{}" {
            return Err(ManifestError {
                line: *line,
                message: "lockfile key `packages` must be a block or `{}`".to_string(),
            });
        }
    } else if let Some((pkgs_map, _)) = take_map(tree, "packages", false, "lockfile")? {
        for (name, (node, line)) in pkgs_map {
            let Node::Map(map) = node else {
                return Err(ManifestError {
                    line: *line,
                    message: format!("locked package `{name}` must be a block"),
                });
            };
            reject_unknown(
                map,
                &[
                    "version",
                    "source",
                    "path",
                    "git",
                    "rev",
                    "content",
                    "tier",
                    "opt_in",
                    "signed_by",
                    "experimental",
                    "integration",
                ],
                "lockfile packages:",
            )?;
            if !valid_package_name(name) {
                return Err(ManifestError {
                    line: *line,
                    message: format!("bad package name `{name}` in lockfile"),
                });
            }
            let (version_s, version_line) =
                take_scalar(map, "version", true, "lockfile packages:")?.ok_or(ManifestError {
                    line: *line,
                    message: format!("locked package `{name}` is missing `version`"),
                })?;
            let version = SemVer::parse(&version_s, version_line)?;
            let source = source_of(map, name, *line, "lockfile packages:")?;
            let content = take_scalar(map, "content", false, "lockfile packages:")?.map(|(v, _)| v);
            if let Some(hash) = &content {
                if !valid_content_hash(hash) {
                    return Err(ManifestError {
                        line: *line,
                        message: format!(
                            "locked package `{name}` has bad content hash \
                             (expected `sha256:<64 hex chars>`)"
                        ),
                    });
                }
            }
            if matches!(source, Source::Registry | Source::Git { .. }) && content.is_none() {
                return Err(ManifestError {
                    line: *line,
                    message: format!(
                        "locked package `{name}` needs `content:` \
                         (only path sources skip hashes)"
                    ),
                });
            }
            let tier = match take_scalar(map, "tier", false, "lockfile packages:")? {
                Some((tier_s, tier_line)) => Tier::parse(&tier_s, tier_line)?,
                None => Tier::Native,
            };
            let signed_by =
                take_scalar(map, "signed_by", false, "lockfile packages:")?.map(|(v, _)| v);
            if matches!(source, Source::Registry | Source::Git { .. }) && signed_by.is_none() {
                return Err(ManifestError {
                    line: *line,
                    message: format!(
                        "locked package `{name}` needs `signed_by:` \
                         (only path sources skip signatures)"
                    ),
                });
            }
            // Older lockfiles omit `opt_in`; they still parse (default
            // false). A tier-5 entry without it is invalid: that is the
            // load-bearing direct-opt-in rule, not a cosmetic field.
            let opt_in = match take_scalar(map, "opt_in", false, "lockfile packages:")? {
                Some((flag, flag_line)) => parse_bool(&flag, flag_line, "opt_in")?,
                None => false,
            };
            if tier == Tier::ForeignRuntime && !opt_in {
                return Err(ManifestError {
                    line: *line,
                    message: format!(
                        "locked package `{name}` has tier foreign-runtime \
                         without `opt_in: true` (explicit opt-in required)"
                    ),
                });
            }
            if tier != Tier::ForeignRuntime && opt_in {
                return Err(ManifestError {
                    line: *line,
                    message: format!(
                        "locked package `{name}` sets `opt_in: true` without \
                         tier foreign-runtime (stray opt-ins are errors)"
                    ),
                });
            }
            let experimental = match take_scalar(map, "experimental", false, "lockfile packages:")?
            {
                Some((flag, flag_line)) => parse_bool(&flag, flag_line, "experimental")?,
                None => tier == Tier::CxxShim,
            };
            let integration = match map.get("integration") {
                Some((node, integration_line)) => {
                    let integration =
                        integration_of(node, *integration_line, "lockfile packages:")?.ok_or(
                            ManifestError {
                                line: *integration_line,
                                message: "empty `integration:` block".to_string(),
                            },
                        )?;
                    validate_integration_for_tier(&integration, tier, name, *integration_line)?;
                    Some(integration)
                }
                None => None,
            };
            packages.push(LockedPackage {
                name: name.clone(),
                version,
                source,
                content,
                tier,
                signed_by,
                experimental,
                opt_in,
                integration,
            });
        }
    }
    packages.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(Lockfile {
        lock_version: 1,
        packages,
    })
}

/// `sha256:<64 lowercase hex>`. Unknown prefixes fail here (algorithm
/// agility without silent downgrade, P-003 §5).
fn valid_content_hash(hash: &str) -> bool {
    match hash.strip_prefix("sha256:") {
        Some(hex) => hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit()),
        None => false,
    }
}

/// Quote a scalar for lockfile output when it would not re-parse as
/// itself. Keys split on the FIRST colon and values are trimmed, so
/// mid-value spaces/colons (even `key:7ad1`) round-trip bare — quoting
/// is only needed for the empty string, leading/trailing whitespace
/// (trimmed on read), and `"` (the quote introducer).
fn quote_if_needed(s: &str) -> String {
    let needs = s.is_empty()
        || s.starts_with([' ', '\t'])
        || s.ends_with([' ', '\t'])
        || s.contains('"')
        || s.contains('\n');
    if !needs {
        return s.to_string();
    }
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

// ── Slice 2: canonical manifest output, textual edits, lock checks ──────────

/// Serialize a manifest in canonical form: fixed section/key order,
/// LF endings, exact quoting round-trip. Used for `create` templates
/// and tests — NOT for rewriting user manifests on `add` (that path
/// uses [`upsert_dependency_text`] to preserve the user's bytes).
pub fn serialize_manifest(manifest: &Manifest) -> String {
    let mut out = String::new();
    out.push_str("package:\n");
    out.push_str(&format!("    name: {}\n", manifest.package.name));
    out.push_str(&format!("    version: {}\n", manifest.package.version));
    if let Some(description) = &manifest.package.description {
        out.push_str(&format!(
            "    description: {}\n",
            quote_if_needed(description)
        ));
    }
    if !manifest.package.authors.is_empty() {
        out.push_str("    authors:\n");
        for author in &manifest.package.authors {
            out.push_str(&format!("        - {}\n", quote_if_needed(author)));
        }
    }
    if let Some(license) = &manifest.package.license {
        out.push_str(&format!("    license: {}\n", quote_if_needed(license)));
    }
    if let Some(edition) = &manifest.package.edition {
        out.push_str(&format!("    edition: {}\n", quote_if_needed(edition)));
    }
    if let Some(integration) = &manifest.package.integration {
        out.push_str(&render_integration(integration, 4));
    }
    if let Some(syntax) = &manifest.syntax {
        out.push_str("syntax:\n");
        out.push_str(&format!("    provider: {}\n", syntax.provider));
        out.push_str("    forms:\n");
        for form in &syntax.forms {
            out.push_str(&format!("        - {form}\n"));
        }
        if !syntax.events.is_empty() {
            out.push_str("    events:\n");
            for event in &syntax.events {
                out.push_str(&format!("        - {event}\n"));
            }
        }
    }
    write_dep_table(&mut out, "dependencies", &manifest.dependencies);
    write_dep_table(&mut out, "dev_dependencies", &manifest.dev_dependencies);
    out
}

/// Render one dependency table (sorted by name) into canonical text.
/// Entries that are exactly (caret req, native, registry) use the
/// scalar form; anything else uses the expanded block.
fn write_dep_table(out: &mut String, section: &str, deps: &[Dependency]) {
    if deps.is_empty() {
        return;
    }
    out.push_str(section);
    out.push_str(":\n");
    let mut sorted: Vec<&Dependency> = deps.iter().collect();
    sorted.sort_by(|a, b| a.name.cmp(&b.name));
    for dep in sorted {
        out.push_str(&render_dep_entry(dep));
    }
}

/// Render one dependency entry (with trailing newline), 4-space based.
fn render_dep_entry(dep: &Dependency) -> String {
    let simple = dep.tier == Tier::Native && !dep.opt_in && matches!(dep.source, Source::Registry);
    if simple {
        let req = match dep.req {
            VersionReq::Caret(v) => v.to_string(),
            VersionReq::Exact(v) => format!("={v}"),
        };
        return format!("    {}: {}\n", dep.name, req);
    }
    let mut out = format!("    {}:\n", dep.name);
    let req = match dep.req {
        VersionReq::Caret(v) => v.to_string(),
        VersionReq::Exact(v) => format!("={v}"),
    };
    out.push_str(&format!("        version: {req}\n"));
    if dep.tier != Tier::Native {
        out.push_str(&format!("        tier: {}\n", dep.tier.as_str()));
    }
    if dep.opt_in {
        out.push_str("        opt_in: true\n");
    }
    if dep.experimental {
        out.push_str("        experimental: true\n");
    }
    if let Some(integration) = &dep.integration {
        out.push_str(&render_integration(integration, 8));
    }
    match &dep.source {
        Source::Registry => {}
        Source::Path(path) => {
            out.push_str(&format!("        path: {}\n", quote_if_needed(path)));
        }
        Source::Git { url, rev } => {
            out.push_str(&format!("        git: {}\n", quote_if_needed(url)));
            if let Some(rev) = rev {
                out.push_str(&format!("        rev: {}\n", quote_if_needed(rev)));
            }
        }
    }
    out
}

/// Insert or replace one dependency entry in manifest TEXT, preserving
/// every other byte (ordering, comments — well, v1 HAS no comments —
/// blank lines, quoting style). Rules:
/// - `section` is `dependencies` or `dev_dependencies` (anything else
///   is a caller bug → Err).
/// - If the section exists and holds `dep.name:`, that entry (scalar
///   line or full indented block) is replaced by the rendered entry.
/// - If the section exists without the entry, the entry is appended
///   at the section end (same 4-space indent as siblings, falling
///   back to 4 spaces for an empty section).
/// - If the section is missing, it is appended at end of file with
///   its entry (file keeps its existing trailing-newline state plus
///   exactly one entry block — the result always ends with `\n`).
/// Replacement uses the canonical [`render_dep_entry`] form even when
/// the old entry was scalar: an updated entry is new information and
/// new information is canonical (the rest of the file is untouched).
pub fn upsert_dependency_text(
    text: &str,
    section: &str,
    dep: &Dependency,
) -> Result<String, ManifestError> {
    if section != "dependencies" && section != "dev_dependencies" {
        return Err(ManifestError {
            line: 0,
            message: format!("upsert into unknown section `{section}`"),
        });
    }
    // Validate the round-trip first: garbage in must fail here, not
    // produce a half-edited file.
    let _ = parse_manifest(text)?;
    let mut lines: Vec<String> = text.split('\n').map(str::to_string).collect();
    // Drop the artifact empty split when text already ends with \n.
    let ends_newline = text.ends_with('\n');
    if ends_newline {
        lines.pop();
    }

    let section_at = lines.iter().position(|l| l.trim() == format!("{section}:"));
    let Some(sec_idx) = section_at else {
        // Missing section: append `section:\n<entry>`, keeping one
        // blank line of air if the file ends with content.
        let mut out = lines.join("\n");
        if !out.trim_end().is_empty() {
            out.push('\n');
        }
        out.push_str(section);
        out.push_str(":\n");
        out.push_str(&render_dep_entry(dep));
        return Ok(out);
    };

    let sec_indent = indent_of(&lines[sec_idx]);
    // Section body: lines after sec_idx while MORE indented (blank
    // lines belong to the body conservatively — they survive).
    let mut body_end = sec_idx + 1;
    while body_end < lines.len() {
        let l = &lines[body_end];
        if l.trim().is_empty() || indent_of(l) > sec_indent {
            body_end += 1;
        } else {
            break;
        }
    }
    // Find an existing entry `name:` at the body's base indent (the
    // minimum indent over non-blank body lines — honors 2-space and
    // 4-space files alike). Deeper lines are continuations.
    let mut base: Option<usize> = None;
    let mut entry_at: Option<(usize, usize)> = None;
    let mut i = sec_idx + 1;
    while i < body_end {
        let l = &lines[i];
        if l.trim().is_empty() {
            i += 1;
            continue;
        }
        let ind = indent_of(l);
        if base.is_none() {
            base = Some(ind);
        }
        if Some(ind) != base {
            i += 1;
            continue;
        }
        if let Some(colon) = l.find(':') {
            let key = l[..colon].trim();
            if key == dep.name {
                // Entry spans this line plus deeper-indented lines
                // (a trailing blank belongs to the section, not it).
                let mut end = i + 1;
                while end < body_end
                    && !lines[end].trim().is_empty()
                    && indent_of(&lines[end]) > ind
                {
                    end += 1;
                }
                entry_at = Some((i, end));
                break;
            }
        }
        i += 1;
    }

    let rendered = render_dep_entry(dep);
    // Re-indent the canonical entry (4-space based) to the section's
    // actual indent: canonical body indent is 4, section indent + 4 is
    // the target for entry lines, +8 for entry-body lines.
    let mut rendered_lines: Vec<String> = rendered
        .trim_end_matches('\n')
        .split('\n')
        .map(str::to_string)
        .collect();
    for (idx, rline) in rendered_lines.iter_mut().enumerate() {
        let canon_indent = if idx == 0 { 4 } else { 8 };
        let body = rline.trim_start_matches(' ');
        *rline = format!("{}{}", " ".repeat(sec_indent + canon_indent), body);
    }

    if let Some((start, end)) = entry_at {
        lines.splice(start..end, rendered_lines);
    } else {
        // Append at section end (before trailing blanks of the body).
        let mut at = body_end;
        while at > sec_idx + 1 && lines[at - 1].trim().is_empty() {
            at -= 1;
        }
        let insert_at = at;
        let room: Vec<String> = rendered_lines;
        for (k, rline) in room.into_iter().enumerate() {
            lines.insert(insert_at + k, rline);
        }
    }
    let mut out = lines.join("\n");
    out.push('\n');
    // The edited file must still parse AND validate (self-check: an
    // upsert that corrupts structure fails here, not in the user's
    // tree).
    let _ = parse_manifest(&out).map_err(|e| ManifestError {
        line: e.line,
        message: format!("upsert produced invalid manifest: {}", e.message),
    })?;
    Ok(out)
}

fn indent_of(line: &str) -> usize {
    line.len() - line.trim_start_matches(' ').len()
}

/// Check a lockfile against its manifest (P-003 §6 consistency input).
/// Returns one human message per problem; empty means current. Rules:
/// - every manifest dependency (both tables) has a lock entry with a
///   SATISFYING version, the same tier, the same source shape, the same
///   `opt_in`/`experimental` flags, and any declared integration metadata;
/// - every lock entry is still required by the manifest (stale
///   entries are drift, not harmless leftovers).
/// Hash/signature VALUES are not re-verified here (that happens at
/// fetch); their PRESENCE shape was validated at parse, and digests the
/// manifest explicitly declares are compared against the lock. A lock may
/// carry *more* metadata than the manifest declares (fetched artifacts,
/// signer, provenance) without drift — that is materialisation, not a
/// disagreement.
pub fn check_lock_current(manifest: &Manifest, lock: &Lockfile) -> Vec<String> {
    let mut problems = Vec::new();
    let locked: BTreeMap<&str, &LockedPackage> =
        lock.packages.iter().map(|p| (p.name.as_str(), p)).collect();
    let mut required: HashSet<&str> = HashSet::new();
    for dep in manifest
        .dependencies
        .iter()
        .chain(manifest.dev_dependencies.iter())
    {
        required.insert(dep.name.as_str());
        match locked.get(dep.name.as_str()) {
            None => problems.push(format!(
                "`{}` is required by the manifest but missing from the lockfile",
                dep.name
            )),
            Some(entry) => {
                if !req_satisfied(dep.req, entry.version) {
                    problems.push(format!(
                        "`{}` lock version {} does not satisfy requirement `{}`",
                        dep.name,
                        entry.version,
                        req_string(dep.req)
                    ));
                }
                if entry.tier != dep.tier {
                    problems.push(format!(
                        "`{}` lock tier {} disagrees with manifest tier {}",
                        dep.name,
                        entry.tier.as_str(),
                        dep.tier.as_str()
                    ));
                }
                if !same_source_shape(&entry.source, &dep.source) {
                    problems.push(format!(
                        "`{}` lock source disagrees with the manifest source",
                        dep.name
                    ));
                }
                if entry.opt_in != dep.opt_in {
                    problems.push(format!(
                        "`{}` lock opt_in {} disagrees with manifest opt_in {}",
                        dep.name, entry.opt_in, dep.opt_in
                    ));
                }
                if entry.experimental != dep.experimental {
                    problems.push(format!(
                        "`{}` lock experimental {} disagrees with manifest experimental {}",
                        dep.name, entry.experimental, dep.experimental
                    ));
                }
                if let Some(integration) = &dep.integration {
                    match &entry.integration {
                        None => problems.push(format!(
                            "`{}` manifest declares integration metadata but the lock has none",
                            dep.name
                        )),
                        Some(locked_integration) => {
                            if !declared_integration_matches(integration, locked_integration) {
                                problems.push(format!(
                                    "`{}` lock integration metadata disagrees with the manifest",
                                    dep.name
                                ));
                            }
                        }
                    }
                    if let Some(expected_key) = integration
                        .provenance
                        .as_ref()
                        .and_then(|provenance| provenance.key_id.as_ref())
                    {
                        if entry.signed_by.as_deref() != Some(expected_key.as_str()) {
                            problems.push(format!(
                                "`{}` lock signed_by {:?} disagrees with provenance key_id `{}`",
                                dep.name, entry.signed_by, expected_key
                            ));
                        }
                    }
                }
            }
        }
    }
    // A registry lock legitimately carries the full transitive closure, and
    // the lock has no dependency edges to tell a transitive from a leftover.
    // Only non-registry entries (path/git are direct-only sources) can be
    // proven stale; an unused registry entry is harmless because nothing
    // resolves or fetches it.
    let mut stale: Vec<&&str> = locked
        .iter()
        .filter(|(name, entry)| {
            !required.contains(**name) && !matches!(entry.source, Source::Registry)
        })
        .map(|(name, _)| name)
        .collect();
    stale.sort();
    for name in stale {
        problems.push(format!(
            "`{name}` is locked but no longer required (stale lock entry)"
        ));
    }
    problems
}

/// True when everything the manifest *declared* about an integration is
/// still true in the lock. Fields the manifest left open (fetch-time
/// digests, the signer's key, a provenance record) may be materialised by
/// the lock and are only checked when declared, so Tier 1 entries do not
/// churn and a fetched package does not drift merely by being fetched.
fn declared_integration_matches(declared: &Integration, locked: &Integration) -> bool {
    for artifact in &declared.artifacts {
        let Some(found) = locked.artifacts.iter().find(|candidate| {
            candidate.target == artifact.target && candidate.path == artifact.path
        }) else {
            return false;
        };
        if let Some(content) = &artifact.content {
            if found.content.as_deref() != Some(content.as_str()) {
                return false;
            }
        }
        for sidecar in &artifact.runtime {
            let Some(found_sidecar) = found
                .runtime
                .iter()
                .find(|candidate| candidate.name == sidecar.name && candidate.path == sidecar.path)
            else {
                return false;
            };
            if let Some(content) = &sidecar.content {
                if found_sidecar.content.as_deref() != Some(content.as_str()) {
                    return false;
                }
            }
        }
    }
    if let Some(descriptor) = &declared.descriptor {
        if locked.descriptor.as_ref() != Some(descriptor) {
            return false;
        }
    }
    if let Some(link) = &declared.link {
        if locked.link.as_ref() != Some(link) {
            return false;
        }
    }
    if let Some(provenance) = &declared.provenance {
        let Some(locked_provenance) = locked.provenance.as_ref() else {
            return false;
        };
        if locked_provenance.record != provenance.record {
            return false;
        }
        if let Some(origin) = &provenance.origin {
            if locked_provenance.origin.as_deref() != Some(origin.as_str()) {
                return false;
            }
        }
        if let Some(key_id) = &provenance.key_id {
            if locked_provenance.key_id.as_deref() != Some(key_id.as_str()) {
                return false;
            }
        }
    }
    if let Some(build) = &declared.build {
        if locked.build.as_ref() != Some(build) {
            return false;
        }
    }
    true
}

/// Verify a lockfile satisfies `--frozen` build requirements.
///
/// Pure + unit-testable: returns `Ok(())` when the lock is current,
/// `Err(problems)` with one human message per problem (each naming the
/// offending package/requirement). Delegates to [`check_lock_current`]
/// so frozen messages match every other drift report.
///
/// Missing-lockfile handling lives in the caller (`cmd_build`): this
/// takes both sides as parsed values.
pub fn verify_frozen(manifest: &Manifest, lock: &Lockfile) -> Result<(), Vec<String>> {
    let problems = check_lock_current(manifest, lock);
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems)
    }
}

fn req_string(req: VersionReq) -> String {
    match req {
        VersionReq::Caret(v) => v.to_string(),
        VersionReq::Exact(v) => format!("={v}"),
    }
}

/// Same source KIND and, for path/git, same location (revs may differ
/// — a newer commit still satisfies the same `git:` requirement line;
/// the lock records what was actually fetched).
fn same_source_shape(a: &Source, b: &Source) -> bool {
    match (a, b) {
        (Source::Registry, Source::Registry) => true,
        (Source::Path(x), Source::Path(y)) => x == y,
        (Source::Git { url: x, .. }, Source::Git { url: y, .. }) => x == y,
        _ => false,
    }
}

// ── Tests (P-003 §9: goldens, negatives, round-trips — no network) ──────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_manifest_parses_members_and_shared_dependencies() {
        let text = "workspace:\n    members:\n        - apps/alpha\n        - libs/core\n    dependencies:\n        shared:\n            version: 1.2.0\n            path: libs/shared\n";
        let workspace = parse_workspace_manifest(text).expect("workspace manifest");
        assert_eq!(
            workspace.members,
            vec![PathBuf::from("apps/alpha"), PathBuf::from("libs/core")]
        );
        assert_eq!(workspace.dependencies.len(), 1);
        assert_eq!(workspace.dependencies[0].name, "shared");
        assert!(matches!(
            &workspace.dependencies[0].source,
            Source::Path(path) if path == "libs/shared"
        ));
    }

    #[test]
    fn workspace_manifest_rejects_escape_paths_and_maps_dependency_errors() {
        let escaping = "workspace:\n    members:\n        - ../outside\n";
        assert!(parse_workspace_manifest(escaping)
            .unwrap_err()
            .message
            .contains("cannot contain"));

        let invalid = "workspace:\n    members:\n        - apps/app\n    dependencies:\n        shared:\n            version: 1.2\n";
        let error = parse_workspace_manifest(invalid).unwrap_err();
        assert_eq!(error.line, 6);
    }

    const GOLDEN_MANIFEST: &str = "\
package:
    name: myapp
    version: 0.1.0
    description: Short sentence.
    authors:
        - A U Thor
        - B R Ave
    license: MIT
    edition: 0.1
dependencies:
    http: 1.2.0
    legacy_c: =0.9.1
    fast_png:
        version: 2.0.0
        tier: c-shim
    py_model:
        version: 1.0.0
        tier: foreign-runtime
        opt_in: true
    sibling:
        version: 0.3.0
        path: ../sibling
    pinned_git:
        version: =1.1.0
        git: https://example.com/repo
        rev: abc123
dev_dependencies:
    testkit: 0.4.0
x-notes:
    anything: goes here
";

    #[test]
    fn golden_manifest_parses_to_expected_schema() {
        let m = parse_manifest(GOLDEN_MANIFEST).expect("golden manifest must parse");
        assert_eq!(m.package.name, "myapp");
        assert!(m.syntax.is_none());
        assert_eq!(
            m.package.version,
            SemVer {
                major: 0,
                minor: 1,
                patch: 0
            }
        );
        assert_eq!(m.package.description.as_deref(), Some("Short sentence."));
        assert_eq!(m.package.authors, vec!["A U Thor", "B R Ave"]);
        assert_eq!(m.package.license.as_deref(), Some("MIT"));
        assert_eq!(m.package.edition.as_deref(), Some("0.1"));
        assert_eq!(m.dependencies.len(), 6);
        // NOTE: entries iterate in sorted-name order (backed by a
        // BTreeMap), not file order — look everything up by name.
        let dep = |name: &str| {
            m.dependencies
                .iter()
                .find(|d| d.name == name)
                .unwrap_or_else(|| panic!("missing dep `{name}`"))
        };

        assert_eq!(
            dep("http"),
            &Dependency {
                name: "http".to_string(),
                req: VersionReq::Caret(SemVer {
                    major: 1,
                    minor: 2,
                    patch: 0
                }),
                tier: Tier::Native,
                opt_in: false,
                experimental: false,
                integration: None,
                source: Source::Registry,
            }
        );
        assert_eq!(
            dep("legacy_c").req,
            VersionReq::Exact(SemVer {
                major: 0,
                minor: 9,
                patch: 1
            })
        );
        assert_eq!(dep("fast_png").tier, Tier::CShim);
        let py = dep("py_model");
        assert_eq!(py.tier, Tier::ForeignRuntime);
        assert!(py.opt_in);
        assert_eq!(
            dep("sibling").source,
            Source::Path("../sibling".to_string())
        );
        assert_eq!(
            dep("pinned_git").source,
            Source::Git {
                url: "https://example.com/repo".to_string(),
                rev: Some("abc123".to_string()),
            }
        );
        assert_eq!(m.dev_dependencies.len(), 1);
        assert_eq!(m.dev_dependencies[0].name, "testkit");
    }

    #[test]
    fn syntax_provider_manifest_round_trips_registered_forms() {
        let text = "package:\n    name: ui\n    version: 0.1.0\nsyntax:\n    provider: ui\n    forms:\n        - surface\n        - button\n    events:\n        - tap\n        - change\n";
        let manifest = parse_manifest(text).expect("syntax provider manifest");
        assert_eq!(
            manifest.syntax,
            Some(SyntaxProvider {
                provider: "ui".to_string(),
                forms: vec!["surface".to_string(), "button".to_string()],
                events: vec!["tap".to_string(), "change".to_string()],
            })
        );
        assert_eq!(serialize_manifest(&manifest), text);
        assert_eq!(
            parse_manifest(&serialize_manifest(&manifest)).expect("canonical manifest"),
            manifest
        );
    }

    #[test]
    fn stdlib_ui_manifest_registers_the_approved_provider_catalog() {
        let manifest = parse_manifest(include_str!("../../stdlib/packages/ui/nestpkg.nvpm"))
            .expect("stdlib UI manifest");
        assert_eq!(
            manifest.syntax,
            Some(SyntaxProvider {
                provider: "ui".to_string(),
                forms: [
                    "model",
                    "pulse",
                    "surface",
                    "bind",
                    "column",
                    "row",
                    "grid",
                    "stack",
                    "scroll",
                    "lazy_column",
                    "card",
                    "spacer",
                    "positioned",
                    "canvas",
                    "text",
                    "heading",
                    "paragraph",
                    "icon",
                    "image",
                    "divider",
                    "progress",
                    "button",
                    "text_field",
                    "text_area",
                    "check_box",
                    "radio_button",
                    "switch",
                    "slider",
                    "select",
                    "dialog",
                    "on",
                ]
                .into_iter()
                .map(str::to_string)
                .collect(),
                events: [
                    "tap",
                    "change",
                    "submit",
                    "focus_change",
                    "pointer_move",
                ]
                .into_iter()
                .map(str::to_string)
                .collect(),
            })
        );
    }

    #[test]
    fn syntax_provider_manifest_rejects_empty_or_duplicate_forms() {
        let empty = "package:\n    name: ui\n    version: 0.1.0\nsyntax:\n    provider: ui\n    forms:\n";
        parse_manifest(empty).expect_err("empty forms must fail");

        let duplicate = "package:\n    name: ui\n    version: 0.1.0\nsyntax:\n    provider: ui\n    forms:\n        - surface\n        - surface\n";
        assert!(parse_manifest(duplicate)
            .expect_err("duplicate forms must fail")
            .to_string()
            .contains("duplicate syntax form"));

        let duplicate_event = "package:\n    name: ui\n    version: 0.1.0\nsyntax:\n    provider: ui\n    forms:\n        - on\n    events:\n        - tap\n        - tap\n";
        assert!(parse_manifest(duplicate_event)
            .expect_err("duplicate events must fail")
            .to_string()
            .contains("duplicate syntax event"));
    }

    #[test]
    fn quoted_strings_and_escapes() {
        let m = parse_manifest(
            "package:\n    name: esc\n    version: 1.0.0\n    description: \"a \\\"q\\\" b\\\\c\"\n",
        )
        .expect("escapes must parse");
        assert_eq!(m.package.description.as_deref(), Some("a \"q\" b\\c"));
    }

    #[test]
    fn project_name_rule() {
        // The single rule `create` consumes (create spec §4).
        for good in ["hello_world", "a", "x9_y"] {
            assert!(validate_project_name(good).is_ok(), "{good} should pass");
        }
        for bad in ["Hello", "9lives", "has-dash", "has space", ""] {
            assert!(validate_project_name(bad).is_err(), "{bad} should fail");
        }
        for reserved in ["stdlib2", "noctide", "core"] {
            let err = validate_project_name(reserved).expect_err("reserved must fail");
            assert!(err.contains("reserved"), "unexpected message: {err}");
        }
    }

    #[test]
    fn caret_semantics() {
        let v = |a, b, c| SemVer {
            major: a,
            minor: b,
            patch: c,
        };
        let caret = |a, b, c| VersionReq::Caret(v(a, b, c));
        assert!(req_satisfied(caret(1, 2, 3), v(1, 9, 0)));
        assert!(!req_satisfied(caret(1, 2, 3), v(2, 0, 0)));
        assert!(!req_satisfied(caret(1, 2, 3), v(1, 2, 2)));
        // ^0.2.3 locks minor; ^0.0.3 is exact.
        assert!(req_satisfied(caret(0, 2, 3), v(0, 2, 9)));
        assert!(!req_satisfied(caret(0, 2, 3), v(0, 3, 0)));
        assert!(req_satisfied(caret(0, 0, 3), v(0, 0, 3)));
        assert!(!req_satisfied(caret(0, 0, 3), v(0, 0, 4)));
        assert!(req_satisfied(VersionReq::Exact(v(1, 0, 0)), v(1, 0, 0)));
        assert!(!req_satisfied(VersionReq::Exact(v(1, 0, 0)), v(1, 0, 1)));
    }

    #[test]
    fn empty_lockfile_marker_is_a_valid_closure() {
        let lock = parse_lockfile("lock_version: 1\npackages: {}\n").expect("empty closure");
        assert!(lock.packages.is_empty());
        // A bare `packages:` with no body must still fail loudly.
        assert!(parse_lockfile("lock_version: 1\npackages:\n").is_err());
    }

    #[test]
    fn lockfile_round_trip_is_identity() {
        let lock = Lockfile {
            lock_version: 1,
            packages: vec![
                LockedPackage {
                    name: "http".to_string(),
                    version: SemVer {
                        major: 1,
                        minor: 2,
                        patch: 4,
                    },
                    source: Source::Registry,
                    content: Some(format!("sha256:{}", "ab".repeat(32))),
                    tier: Tier::Native,
                    signed_by: Some("key:7ad1".to_string()),
                    experimental: false,
                    opt_in: false,
                    integration: None,
                },
                LockedPackage {
                    name: "local".to_string(),
                    version: SemVer {
                        major: 0,
                        minor: 1,
                        patch: 0,
                    },
                    source: Source::Path("../local".to_string()),
                    content: None,
                    tier: Tier::Native,
                    signed_by: None,
                    experimental: false,
                    opt_in: false,
                    integration: None,
                },
            ],
        };
        let text = serialize_lockfile(&lock);
        let back = parse_lockfile(&text).expect("serialized lock must re-parse");
        assert_eq!(back, lock);
        // Canonical bytes, exactly (sorted keys, LF, pinned forms).
        let expected = "lock_version: 1\npackages:\n    http:\n        version: 1.2.4\n        source: registry\n        content: sha256:abababababababababababababababababababababababababababababababab\n        tier: native\n        signed_by: key:7ad1\n    local:\n        version: 0.1.0\n        source:\n            path: ../local\n        tier: native\n";
        assert_eq!(text, expected);
    }

    #[test]
    fn serialize_manifest_is_canonical_and_reparseable() {
        let m = parse_manifest(GOLDEN_MANIFEST).expect("golden must parse");
        let text = serialize_manifest(&m);
        let expected = "package:\n    name: myapp\n    version: 0.1.0\n    description: Short sentence.\n    authors:\n        - A U Thor\n        - B R Ave\n    license: MIT\n    edition: 0.1\ndependencies:\n    fast_png:\n        version: 2.0.0\n        tier: c-shim\n    http: 1.2.0\n    legacy_c: =0.9.1\n    pinned_git:\n        version: =1.1.0\n        git: https://example.com/repo\n        rev: abc123\n    py_model:\n        version: 1.0.0\n        tier: foreign-runtime\n        opt_in: true\n    sibling:\n        version: 0.3.0\n        path: ../sibling\ndev_dependencies:\n    testkit: 0.4.0\n";
        assert_eq!(text, expected);
        // Canonical output re-parses to an equal manifest.
        assert_eq!(parse_manifest(&text).expect("canonical must parse"), m);
    }

    fn sample_dep() -> Dependency {
        Dependency {
            name: "newbie".to_string(),
            req: VersionReq::Caret(SemVer {
                major: 1,
                minor: 0,
                patch: 0,
            }),
            tier: Tier::Native,
            opt_in: false,
            experimental: false,
            integration: None,
            source: Source::Registry,
        }
    }

    #[test]
    fn upsert_appends_to_existing_section() {
        let before =
            "package:\n    name: app\n    version: 1.0.0\ndependencies:\n    http: 1.2.0\n";
        let after = upsert_dependency_text(before, "dependencies", &sample_dep())
            .expect("upsert must succeed");
        assert_eq!(
            after,
            "package:\n    name: app\n    version: 1.0.0\ndependencies:\n    http: 1.2.0\n    newbie: 1.0.0\n"
        );
    }

    #[test]
    fn upsert_creates_missing_section() {
        let before = "package:\n    name: app\n    version: 1.0.0\n";
        let after = upsert_dependency_text(before, "dev_dependencies", &sample_dep())
            .expect("upsert must succeed");
        assert_eq!(
            after,
            "package:\n    name: app\n    version: 1.0.0\ndev_dependencies:\n    newbie: 1.0.0\n"
        );
    }

    #[test]
    fn upsert_replaces_scalar_and_expanded_entries() {
        // Scalar entry replaced by an expanded one (tier added).
        let before = "package:\n    name: app\n    version: 1.0.0\ndependencies:\n    http: 1.2.0\n    tail: 2.0.0\n";
        let dep = Dependency {
            name: "http".to_string(),
            req: VersionReq::Caret(SemVer {
                major: 1,
                minor: 5,
                patch: 0,
            }),
            tier: Tier::CShim,
            opt_in: false,
            experimental: false,
            integration: None,
            source: Source::Registry,
        };
        let after =
            upsert_dependency_text(before, "dependencies", &dep).expect("upsert must succeed");
        assert_eq!(
            after,
            "package:\n    name: app\n    version: 1.0.0\ndependencies:\n    http:\n        version: 1.5.0\n        tier: c-shim\n    tail: 2.0.0\n"
        );
        // Expanded entry replaced by a scalar one; unrelated lines
        // (blank lines, other sections) survive byte-identical.
        let before2 = "package:\n    name: app\n    version: 1.0.0\n\ndependencies:\n    http:\n        version: 1.5.0\n        tier: c-shim\n\ndev_dependencies:\n    testkit: 0.4.0\n";
        let dep2 = Dependency {
            name: "http".to_string(),
            req: VersionReq::Exact(SemVer {
                major: 1,
                minor: 5,
                patch: 1,
            }),
            tier: Tier::Native,
            opt_in: false,
            experimental: false,
            integration: None,
            source: Source::Registry,
        };
        let after2 =
            upsert_dependency_text(before2, "dependencies", &dep2).expect("upsert must succeed");
        assert_eq!(
            after2,
            "package:\n    name: app\n    version: 1.0.0\n\ndependencies:\n    http: =1.5.1\n\ndev_dependencies:\n    testkit: 0.4.0\n"
        );
    }

    #[test]
    fn upsert_rejects_unknown_section_and_garbage() {
        let err = upsert_dependency_text("package:\n", "spells", &sample_dep())
            .expect_err("unknown section must fail");
        assert!(err.to_string().contains("unknown section"));
        let err = upsert_dependency_text("not a manifest\n", "dependencies", &sample_dep())
            .expect_err("garbage must fail before editing");
        assert!(err.to_string().contains("expected `key: value`"));
    }

    #[test]
    fn check_lock_current_reports_all_drift() {
        let m = parse_manifest(GOLDEN_MANIFEST).expect("golden must parse");
        // A lock matching the golden manifest exactly: versions chosen
        // to satisfy every requirement.
        let lock_text = "lock_version: 1\npackages:\n    fast_png:\n        version: 2.1.0\n        source: registry\n        content: sha256:abababababababababababababababababababababababababababababababab\n        tier: c-shim\n        signed_by: key:1\n    http:\n        version: 1.9.0\n        source: registry\n        content: sha256:abababababababababababababababababababababababababababababababab\n        tier: native\n        signed_by: key:1\n    legacy_c:\n        version: 0.9.1\n        source: registry\n        content: sha256:abababababababababababababababababababababababababababababababab\n        tier: native\n        signed_by: key:1\n    pinned_git:\n        version: 1.1.0\n        source:\n            git: https://example.com/repo\n            rev: abc123\n        content: sha256:abababababababababababababababababababababababababababababababab\n        tier: native\n        signed_by: key:1\n    py_model:\n        version: 1.2.0\n        source: registry\n        content: sha256:abababababababababababababababababababababababababababababababab\n        tier: foreign-runtime\n        opt_in: true\n        signed_by: key:2\n    sibling:\n        version: 0.3.5\n        source:\n            path: ../sibling\n        tier: native\n    testkit:\n        version: 0.4.2\n        source: registry\n        content: sha256:abababababababababababababababababababababababababababababababab\n        tier: native\n        signed_by: key:1\n";
        let lock = parse_lockfile(lock_text).expect("lock must parse");
        assert!(check_lock_current(&m, &lock).is_empty());

        // A registry entry that is not a direct dependency is the transitive
        // closure, not a stale entry: it must be accepted.
        let mut with_transitive = lock.clone();
        with_transitive.packages.push(LockedPackage {
            name: "transitive_dep".to_string(),
            version: SemVer {
                major: 1,
                minor: 0,
                patch: 0,
            },
            source: Source::Registry,
            content: Some(format!("sha256:{}", "cd".repeat(32))),
            tier: Tier::Native,
            signed_by: Some("key:1".to_string()),
            experimental: false,
            opt_in: false,
            integration: None,
        });
        assert!(check_lock_current(&m, &with_transitive).is_empty());

        // Drifted lock: wrong version, wrong tier, missing entry,
        // stale entry, changed path.
        let mut bad = lock.clone();
        bad.packages
            .iter_mut()
            .find(|p| p.name == "http")
            .expect("http locked")
            .version = SemVer {
            major: 2,
            minor: 0,
            patch: 0,
        };
        bad.packages
            .iter_mut()
            .find(|p| p.name == "fast_png")
            .expect("fast_png locked")
            .tier = Tier::Native;
        bad.packages.retain(|p| p.name != "testkit");
        bad.packages.push(LockedPackage {
            name: "ghost".to_string(),
            version: SemVer {
                major: 1,
                minor: 0,
                patch: 0,
            },
            source: Source::Path("../ghost".to_string()),
            content: None,
            tier: Tier::Native,
            signed_by: None,
            experimental: false,
            opt_in: false,
            integration: None,
        });
        bad.packages
            .iter_mut()
            .find(|p| p.name == "sibling")
            .expect("sibling locked")
            .source = Source::Path("../elsewhere".to_string());
        let problems = check_lock_current(&m, &bad);
        let joined = problems.join("\n");
        for fragment in [
            "`http` lock version 2.0.0 does not satisfy",
            "`fast_png` lock tier native disagrees",
            "`testkit` is required by the manifest but missing",
            "`ghost` is locked but no longer required",
            "`sibling` lock source disagrees",
        ] {
            assert!(
                joined.contains(fragment),
                "missing `{fragment}` in:\n{joined}"
            );
        }
        assert_eq!(problems.len(), 5);
    }

    /// Each case must fail with a message containing the fragment.
    #[test]
    fn negative_corpus() {
        let manifest_cases: &[(&str, &str)] = &[
            ("", "missing required"),
            ("package:\n", "`package:` has no body"),
            ("package:\n    name: MyApp\n    version: 1.0.0\n", "bad project name"),
            ("package:\n    name: 9lives\n    version: 1.0.0\n", "bad project name"),
            ("package:\n    name: stdlib2\n    version: 1.0.0\n", "reserved"),
            ("package:\n    name: ok\n    version: 1.0\n", "bad version"),
            ("package:\n    name: ok\n    version: 1.0.x\n", "bad version"),
            ("package:\n    name: ok\n    version: 01.0.0\n", "bad version"),
            ("package:\n    name: ok\n    version: 1.0.0\n    frobnicate: 1\n", "unknown key"),
            ("package:\n    name: ok\n    version: 1.0.0\nsorcery:\n    x: 1\n", "unknown key"),
            (
                "package:\n    name: ok\n    version: 1.0.0\n    name: ok\n",
                "duplicate key",
            ),
            ("package:\n\tname: ok\n    version: 1.0.0\n", "tabs are not allowed"),
            (
                "package:\n    name: ok\n      version: 1.0.0\n",
                "unexpected indent",
            ),
            (
                "package:\n    name: ok\n    version: 1.0.0\n  stray: 1\n",
                "unexpected indent",
            ),
            (
                "package:\n    name: ok\n    version: 1.0.0\ndependencies:\n    http: \">=1.0\"\n",
                "bad version requirement",
            ),
            (
                "package:\n    name: ok\n    version: 1.0.0\ndependencies:\n    py:\n        version: 1.0.0\n        tier: foreign-runtime\n",
                "without `opt_in: true`",
            ),
            (
                "package:\n    name: ok\n    version: 1.0.0\ndependencies:\n    py:\n        version: 1.0.0\n        tier: foreign-runtime\n        opt_in: false\n",
                "without `opt_in: true`",
            ),
            (
                "package:\n    name: ok\n    version: 1.0.0\ndependencies:\n    http:\n        version: 1.0.0\n        opt_in: true\n",
                "stray opt-in",
            ),
            (
                "package:\n    name: ok\n    version: 1.0.0\ndependencies:\n    http:\n        version: 1.0.0\n        tier: water\n",
                "unknown tier",
            ),
            (
                "package:\n    name: ok\n    version: 1.0.0\ndependencies:\n    http:\n        tier: native\n",
                "missing required key `version`",
            ),
            (
                "package:\n    name: ok\n    version: 1.0.0\ndependencies:\n    a:\n        version: 1.0.0\n        path: x\n        git: y\n",
                "both `path:` and `git:`",
            ),
            (
                "package:\n    name: ok\n    version: 1.0.0\ndependencies:\n    a:\n        version: 1.0.0\n        rev: abc\n",
                "needs `git:`",
            ),
            (
                "package:\n    name: ok\n    version: 1.0.0\ndependencies:\n    dup: 1.0.0\ndev_dependencies:\n    dup: 1.0.0\n",
                "both dependencies:",
            ),
            (
                "package:\n    name: ok\n    version: 1.0.0\n    description: \"abc\n",
                "unterminated quoted string",
            ),
            (
                "package:\n    name: ok\n    version: 1.0.0\n    description: \"a\" \"b\"\n",
                "unexpected content after quoted string",
            ),
            (
                "package:\n    name: ok\n    version: 1.0.0\n    description: \"a\\qb\"\n",
                "bad escape",
            ),
            ("- lonely: 1\npackage:\n    name: ok\n    version: 1.0.0\n", "sequence item"),
            ("no-colon-here\n", "expected `key: value`"),
        ];
        for (i, (input, fragment)) in manifest_cases.iter().enumerate() {
            match parse_manifest(input) {
                Ok(_) => panic!("negative manifest case {i} parsed cleanly: {input:?}"),
                Err(e) => assert!(
                    e.to_string().contains(fragment),
                    "negative manifest case {i}: error `{e}` lacks `{fragment}`"
                ),
            }
        }

        let lock_cases: &[(&str, &str)] = &[
            ("packages:\n    a:\n        version: 1.0.0\n", "missing required key `lock_version`"),
            ("lock_version: 2\n", "unsupported lock_version"),
            (
                "lock_version: 1\npackages:\n    a:\n        version: 1.0.0\n        source: registry\n        tier: native\n",
                "needs `content:`",
            ),
            (
                "lock_version: 1\npackages:\n    a:\n        version: 1.0.0\n        source: registry\n        content: sha256:abababababababababababababababababababababababababababababababab\n        tier: native\n",
                "needs `signed_by:`",
            ),
            (
                "lock_version: 1\npackages:\n    a:\n        version: 1.0.0\n        source: registry\n        content: md5:abc\n        tier: native\n        signed_by: k\n",
                "bad content hash",
            ),
            (
                "lock_version: 1\npackages:\n    a:\n        version: 1.0.0\n        source: registry\n        content: sha256:zz\n        tier: native\n        signed_by: k\n",
                "bad content hash",
            ),
        ];
        for (i, (input, fragment)) in lock_cases.iter().enumerate() {
            match parse_lockfile(input) {
                Ok(_) => panic!("negative lock case {i} parsed cleanly: {input:?}"),
                Err(e) => assert!(
                    e.to_string().contains(fragment),
                    "negative lock case {i}: error `{e}` lacks `{fragment}`"
                ),
            }
        }
    }
}

// ── M7 / Phase 8: shared integration metadata ────────────────────────────────

#[cfg(test)]
mod integration_tests {
    use super::*;

    const HASH: &str = "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    const TIER1_MANIFEST: &str =
        "package:\n    name: app\n    version: 1.0.0\ndependencies:\n    http: 1.2.0\n";

    fn lock_entry(name: &str, version: &str, tier: &str, extra: &str) -> String {
        format!(
            "    {name}:\n        version: {version}\n        source: registry\n        content: {HASH}\n        tier: {tier}\n{extra}        signed_by: key:1\n"
        )
    }

    #[test]
    fn tier1_manifests_and_lockfiles_are_byte_stable() {
        let manifest = parse_manifest(TIER1_MANIFEST).expect("Tier 1 manifest must parse");
        let dep = &manifest.dependencies[0];
        assert_eq!(dep.tier, Tier::Native);
        assert!(!dep.opt_in);
        assert!(!dep.experimental);
        assert!(dep.integration.is_none());
        assert_eq!(serialize_manifest(&manifest), TIER1_MANIFEST);

        let lock_text = format!(
            "lock_version: 1\npackages:\n{}",
            lock_entry("http", "1.2.4", "native", "")
        );
        let lock = parse_lockfile(&lock_text).expect("old-format lock must parse");
        assert!(!lock.packages[0].opt_in);
        assert!(!lock.packages[0].experimental);
        assert!(lock.packages[0].integration.is_none());
        assert_eq!(serialize_lockfile(&lock), lock_text);
        assert!(check_lock_current(&manifest, &lock).is_empty());
        assert!(verify_frozen(&manifest, &lock).is_ok());
    }

    #[test]
    fn provider_package_integration_is_serialized_and_tier_checked() {
        let manifest = format!(
            "package:\n    name: png_shim\n    version: 1.0.0\n    integration:\n        artifacts:\n            any:\n                path: lib/libpng.a\n                content: {HASH}\n        descriptor:\n            kind: c-headers\n            headers:\n                - include/png.h\n"
        );
        let parsed = parse_manifest(&manifest).expect("provider integration must parse");
        let integration = parsed
            .package
            .integration
            .as_ref()
            .expect("provider integration");
        validate_integration_for_tier(integration, Tier::CShim, "png_shim", 0)
            .expect("C-shim descriptor should match");
        assert_eq!(serialize_manifest(&parsed), manifest);
        assert!(
            validate_integration_for_tier(integration, Tier::WasmComponent, "png_shim", 0).is_err()
        );
    }

    #[test]
    fn c_shim_integration_round_trips_artifacts_headers_and_link_inputs() {
        let manifest = format!(
            "package:\n    name: app\n    version: 1.0.0\ndependencies:\n    fast_png:\n        version: 2.0.0\n        tier: c-shim\n        integration:\n            artifacts:\n                x86_64-unknown-linux-gnu:\n                    path: lib/libpng.a\n                    content: {HASH}\n                    runtime:\n                        libpng.so:\n                            path: lib/libpng.so\n                            content: {HASH}\n            descriptor:\n                kind: c-headers\n                headers:\n                    - png.h\n            link:\n                libraries:\n                    - png\n                search_paths:\n                    - lib\n                flags:\n                    - -pthread\n            provenance:\n                record: provenance.json\n                origin: registry\n                key_id: key:1\n            build:\n                kind: prebuilt\n                inputs:\n                    - lib/libpng.a\n"
        );
        let parsed = parse_manifest(&manifest).expect("c-shim integration must parse");
        let integration = parsed.dependencies[0]
            .integration
            .as_ref()
            .expect("integration");
        assert_eq!(integration.artifacts[0].target, "x86_64-unknown-linux-gnu");
        assert_eq!(integration.artifacts[0].content.as_deref(), Some(HASH));
        assert_eq!(
            integration.artifacts[0].runtime[0],
            RuntimeArtifact {
                name: "libpng.so".to_string(),
                path: "lib/libpng.so".to_string(),
                content: Some(HASH.to_string()),
            }
        );
        assert_eq!(
            integration.descriptor,
            Some(Descriptor::CHeaders {
                headers: vec!["png.h".to_string()],
                bindings: None,
            })
        );
        assert_eq!(
            integration.link.as_ref().unwrap().libraries,
            vec!["png".to_string()]
        );
        assert_eq!(
            integration.provenance.as_ref().unwrap().key_id.as_deref(),
            Some("key:1")
        );
        assert_eq!(
            integration.build.as_ref().unwrap().kind,
            BuildKind::Prebuilt
        );
        assert_eq!(serialize_manifest(&parsed), manifest);
        assert_eq!(
            parse_manifest(&serialize_manifest(&parsed)).unwrap(),
            parsed
        );
    }

    #[test]
    fn cxx_shim_defaults_experimental_and_requires_bindings_when_declared() {
        let manifest = "package:\n    name: app\n    version: 1.0.0\ndependencies:\n    record:\n        version: 1.0.0\n        tier: cxx-shim\n        integration:\n            descriptor:\n                kind: c-headers\n                headers:\n                    - record.hpp\n                bindings: bindings.json\n";
        let parsed = parse_manifest(manifest).expect("cxx-shim integration must parse");
        assert!(parsed.dependencies[0].experimental);
        assert!(serialize_manifest(&parsed).contains("experimental: true"));

        let missing_bindings = manifest.replace("                bindings: bindings.json\n", "");
        let error = parse_manifest(&missing_bindings).expect_err("bindings are required");
        assert!(
            error.to_string().contains("needs `bindings:`"),
            "got: {error}"
        );
    }

    #[test]
    fn wasm_component_wit_descriptor_round_trips() {
        let manifest = "package:\n    name: app\n    version: 1.0.0\ndependencies:\n    greeter:\n        version: 1.0.0\n        tier: wasm-component\n        integration:\n            artifacts:\n                any: greeter.wasm\n            descriptor:\n                kind: wit\n                file: interfaces.wit\n                world: example\n                package: foo:bar/1.0.0\n";
        let parsed = parse_manifest(manifest).expect("WIT descriptor must parse");
        assert_eq!(
            parsed.dependencies[0]
                .integration
                .as_ref()
                .unwrap()
                .descriptor,
            Some(Descriptor::Wit {
                file: "interfaces.wit".to_string(),
                world: Some("example".to_string()),
                package: Some("foo:bar/1.0.0".to_string()),
            })
        );
        assert_eq!(serialize_manifest(&parsed), manifest);
    }

    #[test]
    fn foreign_runtime_requires_opt_in_and_an_exactly_pinned_version() {
        let manifest = "package:\n    name: app\n    version: 1.0.0\ndependencies:\n    semver_js:\n        version: 7.7.2\n        tier: foreign-runtime\n        opt_in: true\n        integration:\n            descriptor:\n                kind: foreign-runtime\n                runtime: node\n                version: 20.19.0\n                entrypoint: dist/index.js\n                bindings: bindings.json\n";
        let parsed = parse_manifest(manifest).expect("tier-5 descriptor must parse");
        let integration = parsed.dependencies[0]
            .integration
            .as_ref()
            .expect("integration");
        assert_eq!(
            integration.descriptor,
            Some(Descriptor::ForeignRuntime {
                runtime: "node".to_string(),
                version: "20.19.0".to_string(),
                entrypoint: Some("dist/index.js".to_string()),
                bindings: "bindings.json".to_string(),
            })
        );
        assert_eq!(serialize_manifest(&parsed), manifest);

        let unpinned = manifest.replace("version: 20.19.0", "version: 20");
        let error = parse_manifest(&unpinned).expect_err("runtime versions must be exact");
        assert!(error.to_string().contains("bad version"), "got: {error}");

        let no_bindings = manifest.replace("                bindings: bindings.json\n", "");
        let error = parse_manifest(&no_bindings).expect_err("bindings path is required");
        assert!(
            error.to_string().contains("missing `bindings:`"),
            "got: {error}"
        );

        let unsafe_bindings =
            manifest.replace("bindings: bindings.json", "bindings: ../bindings.json");
        let error =
            parse_manifest(&unsafe_bindings).expect_err("bindings path must be package-relative");
        assert!(
            error.to_string().contains("shell-free package path"),
            "got: {error}"
        );

        let no_opt_in = manifest.replace("        opt_in: true\n", "");
        let error = parse_manifest(&no_opt_in).expect_err("opt-in is required");
        assert!(
            error.to_string().contains("without `opt_in: true`"),
            "got: {error}"
        );
    }

    #[test]
    fn lockfile_carries_opt_in_and_rejects_strays() {
        let missing = format!(
            "lock_version: 1\npackages:\n{}",
            lock_entry("semver_js", "7.7.2", "foreign-runtime", "")
        );
        let error = parse_lockfile(&missing).expect_err("tier-5 lock needs opt_in");
        assert!(
            error
                .to_string()
                .contains("foreign-runtime\n        without `opt_in: true`")
                || error.to_string().contains("without `opt_in: true`"),
            "got: {error}"
        );

        let stray = format!(
            "lock_version: 1\npackages:\n{}",
            lock_entry("http", "1.2.4", "native", "        opt_in: true\n")
        );
        let error = parse_lockfile(&stray).expect_err("stray opt-in is an error");
        assert!(error.to_string().contains("stray opt-ins"), "got: {error}");

        let good = format!(
            "lock_version: 1\npackages:\n{}",
            lock_entry(
                "semver_js",
                "7.7.2",
                "foreign-runtime",
                "        opt_in: true\n"
            )
        );
        let parsed = parse_lockfile(&good).expect("explicit tier-5 opt-in must parse");
        assert!(parsed.packages[0].opt_in);
        assert_eq!(serialize_lockfile(&parsed), good);
    }

    #[test]
    fn malformed_link_inputs_and_mismatched_descriptors_fail_loudly() {
        let shell = "package:\n    name: app\n    version: 1.0.0\ndependencies:\n    fast_png:\n        version: 1.0.0\n        tier: c-shim\n        integration:\n            link:\n                flags:\n                    - -lfoo; rm -rf /\n";
        let error = parse_manifest(shell).expect_err("shell syntax must be rejected");
        assert!(error.to_string().contains("link flag"), "got: {error}");

        let absolute = shell.replace(
            "                flags:\n                    - -lfoo; rm -rf /\n",
            "                search_paths:\n                    - /etc/passwd\n",
        );
        let error = parse_manifest(&absolute).expect_err("absolute paths must be rejected");
        assert!(
            error.to_string().contains("shell-free package path"),
            "got: {error}"
        );

        let mismatch = "package:\n    name: app\n    version: 1.0.0\ndependencies:\n    fast_png:\n        version: 1.0.0\n        tier: c-shim\n        integration:\n            descriptor:\n                kind: foreign-runtime\n                runtime: node\n                version: 20.19.0\n                bindings: bindings.json\n";
        let error = parse_manifest(mismatch).expect_err("descriptor must agree with tier");
        assert!(
            error.to_string().contains("descriptor for tier"),
            "got: {error}"
        );

        let native = "package:\n    name: app\n    version: 1.0.0\ndependencies:\n    http:\n        version: 1.0.0\n        integration:\n            artifacts:\n                any: lib.so\n";
        let error = parse_manifest(native).expect_err("native has no integration metadata");
        assert!(error.to_string().contains("native"), "got: {error}");
    }

    #[test]
    fn lock_drift_detects_flags_provenance_and_artifact_digests() {
        let manifest = "package:\n    name: app\n    version: 1.0.0\ndependencies:\n    semver_js:\n        version: 7.7.2\n        tier: foreign-runtime\n        opt_in: true\n        integration:\n            artifacts:\n                any:\n                    path: dist/semver.js\n                    content: sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\n                    runtime:\n                        semver.js:\n                            path: dist/semver-runtime.js\n                            content: sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\n            descriptor:\n                kind: foreign-runtime\n                runtime: node\n                version: 20.19.0\n                bindings: bindings.json\n            provenance:\n                record: provenance.json\n                key_id: key:1\n";
        let parsed = parse_manifest(manifest).expect("manifest with integration must parse");
        let lock = format!(
            "lock_version: 1\npackages:\n    semver_js:\n        version: 7.7.2\n        source: registry\n        content: {HASH}\n        tier: foreign-runtime\n        opt_in: true\n        signed_by: key:1\n        integration:\n            artifacts:\n                any:\n                    path: dist/semver.js\n                    content: {HASH}\n                    runtime:\n                        semver.js:\n                            path: dist/semver-runtime.js\n                            content: {HASH}\n            descriptor:\n                kind: foreign-runtime\n                runtime: node\n                version: 20.19.0\n                bindings: bindings.json\n            provenance:\n                record: provenance.json\n                key_id: key:1\n"
        );
        let lock = parse_lockfile(&lock).expect("matching lock must parse");
        assert!(check_lock_current(&parsed, &lock).is_empty());
        assert!(verify_frozen(&parsed, &lock).is_ok());

        let mut drifted = lock.clone();
        drifted.packages[0].opt_in = false;
        drifted.packages[0].experimental = true;
        drifted.packages[0].signed_by = Some("key:other".to_string());
        drifted.packages[0].integration.as_mut().unwrap().artifacts[0].content = Some(
            "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_string(),
        );
        drifted.packages[0].integration.as_mut().unwrap().artifacts[0].runtime[0].content = Some(
            "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_string(),
        );
        drifted.packages[0].integration.as_mut().unwrap().descriptor =
            Some(Descriptor::ForeignRuntime {
                runtime: "node".to_string(),
                version: "22.0.0".to_string(),
                entrypoint: None,
                bindings: "bindings.json".to_string(),
            });
        let problems = check_lock_current(&parsed, &drifted);
        let joined = problems.join("\n");
        for fragment in [
            "opt_in false disagrees",
            "experimental true disagrees",
            "signed_by",
            "integration metadata disagrees",
        ] {
            assert!(
                joined.contains(fragment),
                "missing `{fragment}` in:\n{joined}"
            );
        }
        assert!(verify_frozen(&parsed, &drifted).is_err());

        // The lock may carry metadata the manifest did not declare — that
        // is materialisation, not drift (and Tier 1 never churns).
        let mut materialised = lock;
        materialised.packages[0]
            .integration
            .as_mut()
            .unwrap()
            .provenance = Some(Provenance {
            record: "provenance.json".to_string(),
            origin: Some("registry".to_string()),
            key_id: None,
        });
        let declared_only = parse_manifest(
            "package:\n    name: app\n    version: 1.0.0\ndependencies:\n    semver_js:\n        version: 7.7.2\n        tier: foreign-runtime\n        opt_in: true\n",
        )
        .expect("manifest without integration must parse");
        assert!(check_lock_current(&declared_only, &materialised).is_empty());
    }
}
