//! Compiles the helper hashes into vr-remote.
//!
//! First match wins: `$VR_SERVER_MANIFEST`; `dist/server/manifest.toml` (only inside the vr-ide git
//! checkout, and only while its files still match it); the committed `server-release.toml` when its
//! `version` equals `CARGO_PKG_VERSION` (the only source that allows a download). No manifest gives
//! an empty table. This script never touches the network: the values it writes are the app's only
//! trust anchor for the helper binary (SEC-R2).
//!
//! `src/builds.rs` compiles this file again as a test module, so everything that needs `toml` or
//! the build environment sits behind `cfg(not(test))`.

use std::io::Read;
use std::path::Path;

/// The triples a manifest may name; anything else fails the build.
pub(crate) const TRIPLES: [&str; 2] = ["x86_64-unknown-linux-musl", "aarch64-unknown-linux-musl"];

pub(crate) const ENV_VAR: &str = "VR_SERVER_MANIFEST";
pub(crate) const DIST_ORIGIN: &str = "dist/server/manifest.toml";
pub(crate) const RELEASE_ORIGIN: &str = "server-release.toml";
pub(crate) const IGNORE_DIST_VAR: &str = "VR_SERVER_IGNORE_DIST";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Missing,
    Dev,
    Release,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct RawManifest {
    pub(crate) version: Option<String>,
    pub(crate) builds: Vec<RawBuild>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RawBuild {
    pub(crate) triple: String,
    pub(crate) sha256: String,
    pub(crate) size: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Build {
    pub(crate) triple: String,
    pub(crate) sha256: [u8; 32],
    pub(crate) size: u64,
}

/// What the script found on disk, already read and parsed (`None` = absent).
pub(crate) struct Inputs<'a> {
    pub(crate) env: Option<Result<RawManifest, String>>,
    pub(crate) dist: Option<Result<RawManifest, String>>,
    pub(crate) dist_file_ok: &'a dyn Fn(&Build) -> Result<(), String>,
    pub(crate) release: Option<Result<RawManifest, String>>,
    pub(crate) pkg_version: &'a str,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Chosen {
    pub(crate) kind: Kind,
    pub(crate) origin: &'static str,
    pub(crate) builds: Vec<Build>,
    pub(crate) warnings: Vec<String>,
}

/// Checks every entry strictly: a known triple once, 64 lowercase hex digits, a positive size.
pub(crate) fn validate(raw: &RawManifest) -> Result<Vec<Build>, String> {
    let mut out: Vec<Build> = Vec::with_capacity(raw.builds.len());
    for b in &raw.builds {
        if !TRIPLES.contains(&b.triple.as_str()) {
            return Err(format!(
                "unknown triple {:?} (allowed: {})",
                b.triple,
                TRIPLES.join(", ")
            ));
        }
        if out.iter().any(|o| o.triple == b.triple) {
            return Err(format!("triple {} listed twice", b.triple));
        }
        let sha256 = decode_sha256(&b.sha256)
            .ok_or_else(|| format!("{}: sha256 must be 64 lowercase hex digits", b.triple))?;
        let size = u64::try_from(b.size)
            .ok()
            .filter(|s| *s > 0)
            .ok_or_else(|| format!("{}: size must be positive", b.triple))?;
        out.push(Build {
            triple: b.triple.clone(),
            sha256,
            size,
        });
    }
    Ok(out)
}

fn decode_sha256(text: &str) -> Option<[u8; 32]> {
    let digits = text.as_bytes();
    if digits.len() != 64 {
        return None;
    }
    let nibble = |c: u8| match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    };
    let mut out = [0u8; 32];
    for (i, [hi, lo]) in digits.as_chunks::<2>().0.iter().enumerate() {
        out[i] = (nibble(*hi)? << 4) | nibble(*lo)?;
    }
    Some(out)
}

/// Applies the precedence. An explicit source that is broken fails the build instead of silently
/// falling back; a dev `dist` whose files no longer match is skipped with a warning.
pub(crate) fn decide(inputs: Inputs<'_>) -> Result<Chosen, String> {
    let mut warnings = Vec::new();
    if let Some(env) = inputs.env {
        let builds = env
            .and_then(|raw| validate(&raw))
            .map_err(|e| format!("{ENV_VAR}: {e}"))?;
        return Ok(Chosen {
            kind: Kind::Dev,
            origin: ENV_VAR,
            builds,
            warnings,
        });
    }
    if let Some(dist) = inputs.dist {
        let builds = dist
            .and_then(|raw| validate(&raw))
            .map_err(|e| format!("{DIST_ORIGIN}: {e}; run scripts/build-server.sh again"))?;
        match builds.iter().try_for_each(inputs.dist_file_ok) {
            Ok(()) => {
                // Right after `build-server.sh --release` dist/ holds exactly this version's
                // release builds; compile them as such so the app may download them elsewhere.
                let released = match &inputs.release {
                    Some(Ok(raw)) if raw.version.as_deref() == Some(inputs.pkg_version) => {
                        validate(raw).is_ok_and(|r| same_builds(&r, &builds))
                    }
                    _ => false,
                };
                let (kind, origin) = if released {
                    (Kind::Release, RELEASE_ORIGIN)
                } else {
                    (Kind::Dev, DIST_ORIGIN)
                };
                return Ok(Chosen {
                    kind,
                    origin,
                    builds,
                    warnings,
                });
            }
            Err(e) => warnings.push(format!(
                "{DIST_ORIGIN} ignored: {e}; run scripts/build-server.sh again"
            )),
        }
    }
    if let Some(release) = inputs.release {
        let raw = release.map_err(|e| format!("{RELEASE_ORIGIN}: {e}"))?;
        match raw.version.as_deref() {
            Some(v) if v == inputs.pkg_version => {
                let builds = validate(&raw).map_err(|e| format!("{RELEASE_ORIGIN}: {e}"))?;
                return Ok(Chosen { kind: Kind::Release, origin: RELEASE_ORIGIN, builds, warnings });
            }
            Some(v) => warnings.push(format!(
                "{RELEASE_ORIGIN} is for version {v}, this crate is {}: no helper hashes compiled in",
                inputs.pkg_version
            )),
            None if !raw.builds.is_empty() => {
                warnings.push(format!("{RELEASE_ORIGIN} has builds but no version: ignored"));
            }
            None => {}
        }
    }
    Ok(Chosen {
        kind: Kind::Missing,
        origin: "none",
        builds: Vec::new(),
        warnings,
    })
}

/// The vr-ide source checkout: a workspace manifest with `.git` beside it (a directory, or the
/// file a git worktree uses). A crate unpacked from a registry has neither.
pub(crate) fn in_checkout(workspace: &Path) -> bool {
    let is_workspace = std::fs::read_to_string(workspace.join("Cargo.toml"))
        .map(|text| text.lines().any(|l| l.trim() == "[workspace]"))
        .unwrap_or(false);
    is_workspace && std::fs::symlink_metadata(workspace.join(".git")).is_ok()
}

/// `dist/` counts inside the checkout unless `$VR_SERVER_IGNORE_DIST` is set (non-empty):
/// scripts/install.sh sets it when the local `dist/` is stale and zig is missing, so the
/// installed app gets the release hashes instead of dev hashes that can never download.
pub(crate) fn use_dist(checkout: bool, ignore: Option<&std::ffi::OsStr>) -> bool {
    checkout && ignore.is_none_or(|v| v.is_empty())
}

/// The same builds, in any order.
fn same_builds(a: &[Build], b: &[Build]) -> bool {
    a.len() == b.len() && a.iter().all(|x| b.contains(x))
}

/// Size, then sha256, of one dev helper file against its manifest entry.
pub(crate) fn file_matches(path: &Path, build: &Build) -> Result<(), String> {
    use sha2::{Digest, Sha256};
    let mut file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let meta = file
        .metadata()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if !meta.is_file() || meta.len() != build.size {
        return Err(format!(
            "{}: size differs from the manifest",
            path.display()
        ));
    }
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    if <[u8; 32]>::from(hasher.finalize()) != build.sha256 {
        return Err(format!(
            "{}: sha256 differs from the manifest",
            path.display()
        ));
    }
    Ok(())
}

/// The Rust source `src/builds.rs` includes.
pub(crate) fn render(chosen: &Chosen) -> String {
    let mut out = format!(
        "// Generated by build.rs from {origin}.\n\
         const MANIFEST_KIND: ManifestKind = ManifestKind::{kind:?};\n\
         const MANIFEST_ORIGIN: &str = {origin:?};\n\
         const COMPILED: &[CompiledBuild] = &[\n",
        origin = chosen.origin,
        kind = chosen.kind,
    );
    for b in &chosen.builds {
        let bytes: Vec<String> = b.sha256.iter().map(|x| format!("0x{x:02x}")).collect();
        out.push_str(&format!(
            "    CompiledBuild {{ triple: {:?}, sha256: [{}], size: {} }},\n",
            b.triple,
            bytes.join(", "),
            b.size
        ));
    }
    out.push_str("];\n");
    out
}

#[cfg(not(test))]
fn parse(text: &str) -> Result<RawManifest, String> {
    use toml::Value;
    let table: toml::Table = text.parse().map_err(|e: toml::de::Error| e.to_string())?;
    if let Some(key) = table.keys().find(|k| *k != "version" && *k != "build") {
        return Err(format!("unknown key {key:?}"));
    }
    let version = match table.get("version") {
        None => None,
        Some(Value::String(v)) => Some(v.clone()),
        Some(_) => return Err("version must be a string".into()),
    };
    let entries = match table.get("build") {
        None => &Vec::new(),
        Some(Value::Array(a)) => a,
        Some(_) => return Err("build must be an array of tables ([[build]])".into()),
    };
    let mut builds = Vec::with_capacity(entries.len());
    for entry in entries {
        let Value::Table(t) = entry else {
            return Err("build must be an array of tables ([[build]])".into());
        };
        if let Some(key) = t
            .keys()
            .find(|k| !["triple", "sha256", "size"].contains(&k.as_str()))
        {
            return Err(format!("unknown key {key:?} in [[build]]"));
        }
        let text_field = |name: &str| match t.get(name) {
            Some(Value::String(s)) => Ok(s.clone()),
            _ => Err(format!("[[build]] needs a string {name}")),
        };
        let size = match t.get("size") {
            Some(Value::Integer(n)) => *n,
            _ => return Err("[[build]] needs an integer size".into()),
        };
        builds.push(RawBuild {
            triple: text_field("triple")?,
            sha256: text_field("sha256")?,
            size,
        });
    }
    Ok(RawManifest { version, builds })
}

#[cfg(not(test))]
fn read_manifest(path: &Path) -> Option<Result<RawManifest, String>> {
    match std::fs::read_to_string(path) {
        Ok(text) => Some(parse(&text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => Some(Err(format!("{}: {e}", path.display()))),
    }
}

#[cfg(not(test))]
fn main() {
    use std::path::PathBuf;

    let crate_dir =
        PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let out_dir = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));
    let pkg_version = std::env::var("CARGO_PKG_VERSION").expect("CARGO_PKG_VERSION");
    let workspace = crate_dir.join("../..");
    let dist = workspace.join("dist");
    let dist_server = dist.join("server");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={RELEASE_ORIGIN}");
    println!("cargo:rerun-if-env-changed={ENV_VAR}");
    println!("cargo:rerun-if-env-changed={IGNORE_DIST_VAR}");

    let env = std::env::var_os(ENV_VAR)
        .filter(|v| !v.is_empty())
        .map(|v| {
            let path = PathBuf::from(v);
            if !path.is_absolute() {
                return Err("must be an absolute path".to_string());
            }
            println!("cargo:rerun-if-changed={}", path.display());
            read_manifest(&path).unwrap_or_else(|| Err(format!("{}: not found", path.display())))
        });

    let with_dist = use_dist(
        in_checkout(&workspace),
        std::env::var_os(IGNORE_DIST_VAR).as_deref(),
    );
    let dist_manifest = if with_dist {
        // Watch the deepest part of `dist` that exists: a missing path would make cargo rerun
        // this script on every build. scripts/build-server.sh touches server-release.toml so a
        // first `dist` is still noticed.
        let manifest = dist_server.join("manifest.toml");
        if let Some(watch) = [&manifest, &dist_server, &dist]
            .into_iter()
            .find(|p| p.exists())
        {
            println!("cargo:rerun-if-changed={}", watch.display());
        }
        read_manifest(&manifest)
    } else {
        None
    };
    let dist_file_ok = |b: &Build| {
        let path = dist_server.join(&b.triple).join("vr-server");
        if path.exists() {
            println!("cargo:rerun-if-changed={}", path.display());
        }
        file_matches(&path, b)
    };

    let release = read_manifest(&crate_dir.join(RELEASE_ORIGIN));
    let chosen = decide(Inputs {
        env,
        dist: dist_manifest,
        dist_file_ok: &dist_file_ok,
        release,
        pkg_version: &pkg_version,
    })
    .unwrap_or_else(|e| panic!("helper manifest: {e}"));
    for w in &chosen.warnings {
        println!("cargo:warning={w}");
    }
    std::fs::write(out_dir.join("helper_builds.rs"), render(&chosen))
        .expect("write helper_builds.rs");
}
