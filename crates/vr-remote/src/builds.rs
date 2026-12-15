//! Helper build lookup and hash/size checks (SEC-R2, local side).
//!
//! The sha256 and size of each helper are compiled in by `build.rs` and are the only trust anchor:
//! a helper file is accepted only when its bytes match them, wherever it was found. Nothing here
//! reads a hash from a file beside the app, from the server or from the network.

use std::fs::{self, OpenOptions};
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use sha2::{Digest, Sha256};

/// The helper triples a build can carry (`scripts/build-server.sh` builds both).
pub const TRIPLES: [&str; 2] = ["x86_64-unknown-linux-musl", "aarch64-unknown-linux-musl"];

const HELPER: &str = "vr-server";

/// Where the compiled hashes came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ManifestKind {
    /// No manifest at build time: every connect fails with `NoHelperBuild`.
    Missing,
    /// `dist/server/manifest.toml` or `$VR_SERVER_MANIFEST`: local files only, never a download.
    Dev,
    /// The committed `server-release.toml` of this crate version: a download is allowed (D34).
    Release,
}

/// One helper build as compiled into the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompiledBuild {
    pub triple: &'static str,
    pub sha256: [u8; 32],
    pub size: u64,
}

// Defines MANIFEST_KIND, MANIFEST_ORIGIN and COMPILED.
include!(concat!(env!("OUT_DIR"), "/helper_builds.rs"));

/// Why a connection could not start; defined in `error.rs` with the session errors.
pub use crate::error::ConnectError;

pub struct HelperOptions {
    /// Folder of the running vr-ide binary.
    pub exe_dir: PathBuf,
    /// The user's cache folder (`$XDG_CACHE_HOME` or `~/.cache`); downloads go beneath it.
    pub cache_dir: PathBuf,
    /// `remote.helper_download`.
    pub download: bool,
}

/// A local helper file whose bytes matched the compiled sha256 and size when it was found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelperFile {
    pub path: PathBuf,
    pub sha256: [u8; 32],
    pub size: u64,
}

impl HelperFile {
    /// Reads the file again and checks it against the compiled values. Upload these bytes, never
    /// the path: the file could have changed since the lookup.
    pub fn read_verified(&self) -> Result<Vec<u8>, ConnectError> {
        load(&self.path, &self.sha256, self.size).map_err(|_| ConnectError::HelperFileChanged {
            path: self.path.clone(),
        })
    }
}

pub fn compiled_builds() -> &'static [CompiledBuild] {
    COMPILED
}

pub fn manifest_kind() -> ManifestKind {
    MANIFEST_KIND
}

/// `"VR_SERVER_MANIFEST"`, `"dist/server/manifest.toml"`, `"server-release.toml"` or `"none"`.
pub fn manifest_origin() -> &'static str {
    MANIFEST_ORIGIN
}

/// `<crate version>-<first 12 hex of the helper's sha256>`: two helper builds never share a
/// folder, even while the crate version stays the same.
pub fn version_id(sha256: &[u8; 32]) -> String {
    let short: String = sha256[..6].iter().map(|b| format!("{b:02x}")).collect();
    format!("{}-{short}", env!("CARGO_PKG_VERSION"))
}

/// `<cache dir>/vr-ide/server/<version id>/<triple>/vr-server`.
pub fn cache_path(cache_dir: &Path, build: &CompiledBuild) -> PathBuf {
    cache_dir
        .join("vr-ide/server")
        .join(version_id(&build.sha256))
        .join(build.triple)
        .join(HELPER)
}

/// Finds a verified helper for `triple`, in order: `<exe dir>/../share/vr-ide/server/<triple>/`,
/// `<exe dir>/server/<triple>/`, in debug builds the workspace `dist/server/<triple>/`, then the
/// download cache, then a download (release hashes only). A packaged file (the first two) that
/// does not match refuses (see [`packaged_mismatch`]); a dev `dist/` or cached copy that does not
/// match is skipped. A path that is not there (or runs through a non-folder) is no candidate.
pub fn helper_for(
    triple: &str,
    opts: &HelperOptions,
    progress: &dyn Fn(u64, u64),
    cancel: &AtomicBool,
) -> Result<HelperFile, ConnectError> {
    let dev_dist = cfg!(debug_assertions)
        .then(|| Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../dist/server")));
    let table = Table {
        kind: MANIFEST_KIND,
        builds: COMPILED,
        dev_dist,
        system_prefix: Path::new(SYSTEM_PREFIX),
        exe_replaced: &exe_replaced,
    };
    lookup(
        &table,
        triple,
        opts,
        &crate::fetch::fetch_helper,
        progress,
        cancel,
    )
}

/// Fetches `build` to the given path; the caller verifies the result before using it.
type Downloader<'a> =
    &'a dyn Fn(&CompiledBuild, &Path, &dyn Fn(u64, u64), &AtomicBool) -> Result<(), ConnectError>;

struct Table<'a> {
    kind: ManifestKind,
    builds: &'a [CompiledBuild],
    dev_dist: Option<&'a Path>,
    /// [`SYSTEM_PREFIX`]; a test root in tests.
    system_prefix: &'a Path,
    /// [`exe_replaced`]; asked only when a packaged helper does not match.
    exe_replaced: &'a dyn Fn() -> bool,
}

/// Where the vr-ide package installs: `/usr/bin/vr-ide`, helpers in `/usr/share/vr-ide/server`.
const SYSTEM_PREFIX: &str = "/usr";

/// The refusal for a packaged helper that does not match the compiled hashes. When the running
/// binary was replaced since start (an upgrade under an open window) the file is most likely the
/// new build's helper, so the answer is a restart; otherwise the install is broken and the advice
/// names the way it was installed (system package or scripts/install.sh).
fn packaged_mismatch(table: &Table<'_>, opts: &HelperOptions) -> ConnectError {
    if (table.exe_replaced)() {
        ConnectError::ExeReplaced
    } else if opts.exe_dir == table.system_prefix.join("bin") {
        ConnectError::PackageHelperMismatch
    } else {
        ConnectError::HelperFileMismatch
    }
}

/// What identifies the running binary's file: a replaced file (a package upgrade renames a new
/// file over it) differs in inode or in size and modification time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ExeStamp {
    dev: u64,
    ino: u64,
    size: u64,
    mtime: i64,
    mtime_nsec: i64,
}

static EXE_AT_START: OnceLock<Option<ExeStamp>> = OnceLock::new();

/// Records the running binary's file as it is now, for [`exe_replaced`]. `main` calls it once at
/// start; later calls change nothing.
pub fn note_exe_at_start() {
    EXE_AT_START.get_or_init(|| own_exe().and_then(|p| exe_stamp(&p)));
}

/// Whether the running binary's file was replaced or removed since start: the kernel names it
/// `<path> (deleted)`, or the file at its path is no longer the one [`note_exe_at_start`] saw.
pub fn exe_replaced() -> bool {
    let link = std::env::current_exe().ok();
    let now = own_exe().and_then(|p| exe_stamp(&p));
    replaced(link.as_deref(), EXE_AT_START.get().copied().flatten(), now)
}

const DELETED: &str = " (deleted)";

fn replaced(link: Option<&Path>, start: Option<ExeStamp>, now: Option<ExeStamp>) -> bool {
    if link
        .and_then(Path::to_str)
        .is_some_and(|s| s.ends_with(DELETED))
    {
        return true;
    }
    // Nothing captured or nothing to compare with: no evidence, so the usual refusal stands.
    matches!((start, now), (Some(a), Some(b)) if a != b)
}

/// The running binary's path without the kernel's ` (deleted)` mark.
fn own_exe() -> Option<PathBuf> {
    let p = std::env::current_exe().ok()?;
    Some(match p.to_str().and_then(|s| s.strip_suffix(DELETED)) {
        Some(s) => PathBuf::from(s),
        None => p,
    })
}

fn exe_stamp(p: &Path) -> Option<ExeStamp> {
    use std::os::unix::fs::MetadataExt;
    let m = fs::metadata(p).ok()?;
    Some(ExeStamp {
        dev: m.dev(),
        ino: m.ino(),
        size: m.size(),
        mtime: m.mtime(),
        mtime_nsec: m.mtime_nsec(),
    })
}

fn lookup(
    table: &Table<'_>,
    triple: &str,
    opts: &HelperOptions,
    download: Downloader<'_>,
    progress: &dyn Fn(u64, u64),
    cancel: &AtomicBool,
) -> Result<HelperFile, ConnectError> {
    let stop = || cancel.load(Ordering::SeqCst);
    if stop() {
        return Err(ConnectError::Cancelled);
    }
    let build = table
        .builds
        .iter()
        .find(|b| b.triple == triple)
        .ok_or(ConnectError::NoHelperBuild)?;
    let found = |path: PathBuf| HelperFile {
        path,
        sha256: build.sha256,
        size: build.size,
    };

    // (path, packaged): a packaged file that does not match is a broken install and refuses; any
    // other copy (dev dist/, cache) may simply be stale and is skipped.
    let mut candidates = Vec::with_capacity(4);
    if let Some(prefix) = opts.exe_dir.parent() {
        candidates.push((
            prefix.join("share/vr-ide/server").join(triple).join(HELPER),
            true,
        ));
    }
    candidates.push((opts.exe_dir.join("server").join(triple).join(HELPER), true));
    if let Some(dist) = table.dev_dist {
        candidates.push((dist.join(triple).join(HELPER), false));
    }
    let cached = cache_path(&opts.cache_dir, build);
    candidates.push((cached.clone(), false));
    for (path, packaged) in candidates {
        if stop() {
            return Err(ConnectError::Cancelled);
        }
        match load(&path, &build.sha256, build.size) {
            Ok(_) => return Ok(found(path)),
            Err(Bad::Mismatch) if packaged => return Err(packaged_mismatch(table, opts)),
            Err(_) => {}
        }
    }
    if table.kind != ManifestKind::Release {
        return Err(ConnectError::NoHelperBuild);
    }
    if !opts.download {
        return Err(ConnectError::DownloadOff);
    }
    if stop() {
        return Err(ConnectError::Cancelled);
    }
    download(build, &cached, progress, cancel)?;
    match load(&cached, &build.sha256, build.size) {
        Ok(_) => Ok(found(cached)),
        Err(_) => {
            let _ = fs::remove_file(&cached);
            Err(ConnectError::DownloadMismatch)
        }
    }
}

enum Bad {
    Absent,
    Mismatch,
}

/// Reads a candidate and returns its bytes only when it is a regular file of exactly `size` bytes
/// whose sha256 is `sha256`. Symlinks are followed (packagers use them); the content decides.
fn load(path: &Path, sha256: &[u8; 32], size: u64) -> Result<Vec<u8>, Bad> {
    if let Err(e) = fs::symlink_metadata(path) {
        // ENOTDIR: a plain file sits where a folder of the path would be (`<bin>/server` being
        // some other program), so this candidate simply does not exist.
        return Err(match e.kind() {
            std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory => Bad::Absent,
            _ => Bad::Mismatch,
        });
    }
    // O_NONBLOCK: a FIFO planted at the path must not hang the connect.
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(rustix::fs::OFlags::NONBLOCK.bits() as i32)
        .open(path)
        .map_err(|_| Bad::Mismatch)?;
    let meta = file.metadata().map_err(|_| Bad::Mismatch)?;
    if !meta.is_file() || meta.len() != size {
        return Err(Bad::Mismatch);
    }
    let mut bytes = Vec::with_capacity(usize::try_from(size.min(64 << 20)).unwrap_or(0));
    file.take(size.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|_| Bad::Mismatch)?;
    if bytes.len() as u64 != size || <[u8; 32]>::from(Sha256::digest(&bytes)) != *sha256 {
        return Err(Bad::Mismatch);
    }
    Ok(bytes)
}

// The build script's selection logic, compiled again here so its rules are unit tested.
#[cfg(test)]
#[allow(dead_code)]
#[path = "../build.rs"]
mod build_script;

#[cfg(test)]
mod tests {
    use super::build_script as bs;
    use super::*;
    use std::cell::Cell;
    use std::process::Command;

    const X86: &str = "x86_64-unknown-linux-musl";
    const ARM: &str = "aarch64-unknown-linux-musl";

    fn sha(bytes: &[u8]) -> [u8; 32] {
        Sha256::digest(bytes).into()
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    // ---- build script rules ----

    fn raw(triple: &str, sha256: &str, size: i64) -> bs::RawBuild {
        bs::RawBuild {
            triple: triple.into(),
            sha256: sha256.into(),
            size,
        }
    }

    fn manifest(version: Option<&str>, builds: Vec<bs::RawBuild>) -> bs::RawManifest {
        bs::RawManifest {
            version: version.map(Into::into),
            builds,
        }
    }

    fn good(version: Option<&str>, fill: char) -> bs::RawManifest {
        let h: String = std::iter::repeat_n(fill, 64).collect();
        manifest(version, vec![raw(X86, &h, 10), raw(ARM, &h, 20)])
    }

    fn ok_files(_: &bs::Build) -> Result<(), String> {
        Ok(())
    }

    fn inputs<'a>(
        env: Option<Result<bs::RawManifest, String>>,
        dist: Option<Result<bs::RawManifest, String>>,
        dist_file_ok: &'a dyn Fn(&bs::Build) -> Result<(), String>,
        release: Option<Result<bs::RawManifest, String>>,
    ) -> bs::Inputs<'a> {
        bs::Inputs {
            env,
            dist,
            dist_file_ok,
            release,
            pkg_version: "0.1.0",
        }
    }

    #[test]
    fn validate_accepts_both_triples_and_decodes_hex() {
        let h = format!("ab{}", "0".repeat(62));
        let builds = bs::validate(&manifest(None, vec![raw(X86, &h, 7), raw(ARM, &h, 8)])).unwrap();
        assert_eq!(builds.len(), 2);
        assert_eq!(builds[0].triple, X86);
        assert_eq!(builds[0].sha256[0], 0xab);
        assert_eq!(builds[1].size, 8);
    }

    #[test]
    fn validate_rejects_bad_entries() {
        let h = "a".repeat(64);
        let cases = [
            manifest(None, vec![raw("x86_64-unknown-linux-gnu", &h, 1)]),
            manifest(None, vec![raw(X86, &"A".repeat(64), 1)]),
            manifest(None, vec![raw(X86, &"a".repeat(63), 1)]),
            manifest(None, vec![raw(X86, &"g".repeat(64), 1)]),
            manifest(None, vec![raw(X86, &h, 0)]),
            manifest(None, vec![raw(X86, &h, -5)]),
            manifest(None, vec![raw(X86, &h, 1), raw(X86, &h, 1)]),
        ];
        for m in cases {
            assert!(bs::validate(&m).is_err(), "accepted {m:?}");
        }
    }

    #[test]
    fn env_manifest_wins_and_never_allows_download() {
        let c = bs::decide(inputs(
            Some(Ok(good(None, 'e'))),
            Some(Ok(good(None, 'd'))),
            &ok_files,
            Some(Ok(good(Some("0.1.0"), 'r'))),
        ))
        .unwrap();
        assert_eq!(c.kind, bs::Kind::Dev);
        assert_eq!(c.origin, "VR_SERVER_MANIFEST");
        assert_eq!(c.builds[0].sha256, [0xee; 32]);
    }

    #[test]
    fn broken_env_or_dist_manifest_fails_the_build() {
        assert!(bs::decide(inputs(Some(Err("bad".into())), None, &ok_files, None)).is_err());
        let bad_hash = manifest(None, vec![raw(X86, "zz", 1)]);
        assert!(bs::decide(inputs(Some(Ok(bad_hash.clone())), None, &ok_files, None)).is_err());
        assert!(bs::decide(inputs(None, Some(Err("bad".into())), &ok_files, None)).is_err());
        assert!(bs::decide(inputs(None, Some(Ok(bad_hash)), &ok_files, None)).is_err());
    }

    #[test]
    fn dist_manifest_comes_before_the_release_manifest() {
        let c = bs::decide(inputs(
            None,
            Some(Ok(good(None, 'd'))),
            &ok_files,
            Some(Ok(good(Some("0.1.0"), 'r'))),
        ))
        .unwrap();
        assert_eq!(c.kind, bs::Kind::Dev);
        assert_eq!(c.origin, "dist/server/manifest.toml");
        assert_eq!(c.builds[1].sha256, [0xdd; 32]);
    }

    #[test]
    fn stale_dist_files_fall_through_to_the_release_manifest_with_a_warning() {
        let stale = |_: &bs::Build| Err("size differs".to_string());
        let c = bs::decide(inputs(
            None,
            Some(Ok(good(None, 'd'))),
            &stale,
            Some(Ok(good(Some("0.1.0"), 'c'))),
        ))
        .unwrap();
        assert_eq!(c.kind, bs::Kind::Release);
        assert_eq!(c.builds[0].sha256, [0xcc; 32]);
        assert!(
            c.warnings.iter().any(|w| w.contains("size differs")),
            "{:?}",
            c.warnings
        );
    }

    #[test]
    fn release_manifest_counts_only_for_the_same_version() {
        let c = bs::decide(inputs(
            None,
            None,
            &ok_files,
            Some(Ok(good(Some("0.1.0"), 'a'))),
        ))
        .unwrap();
        assert_eq!(c.kind, bs::Kind::Release);
        assert_eq!(c.origin, "server-release.toml");

        let other = bs::decide(inputs(
            None,
            None,
            &ok_files,
            Some(Ok(good(Some("0.0.9"), 'a'))),
        ))
        .unwrap();
        assert_eq!(other.kind, bs::Kind::Missing);
        assert!(other.builds.is_empty());
        assert!(
            other.warnings.iter().any(|w| w.contains("0.0.9")),
            "{:?}",
            other.warnings
        );

        let unversioned =
            bs::decide(inputs(None, None, &ok_files, Some(Ok(good(None, 'a'))))).unwrap();
        assert_eq!(unversioned.kind, bs::Kind::Missing);
        assert!(unversioned.builds.is_empty());
    }

    #[test]
    fn broken_release_manifest_of_this_version_fails_the_build() {
        let bad = manifest(Some("0.1.0"), vec![raw(X86, "00", 1)]);
        assert!(bs::decide(inputs(None, None, &ok_files, Some(Ok(bad)))).is_err());
        assert!(bs::decide(inputs(None, None, &ok_files, Some(Err("syntax".into())))).is_err());
    }

    #[test]
    fn no_manifest_gives_an_empty_table() {
        let c = bs::decide(inputs(None, None, &ok_files, None)).unwrap();
        assert_eq!(c.kind, bs::Kind::Missing);
        assert!(c.builds.is_empty());
    }

    #[test]
    fn dist_equal_to_this_versions_release_counts_as_release() {
        // An app built in the checkout right after `--release` must be able to download.
        let c = bs::decide(inputs(
            None,
            Some(Ok(good(None, 'b'))),
            &ok_files,
            Some(Ok(good(Some("0.1.0"), 'b'))),
        ))
        .unwrap();
        assert_eq!(c.kind, bs::Kind::Release);
        assert_eq!(c.origin, "server-release.toml");
        // Same hashes but listed for another version: still a dev build.
        let c = bs::decide(inputs(
            None,
            Some(Ok(good(None, 'b'))),
            &ok_files,
            Some(Ok(good(Some("0.0.9"), 'b'))),
        ))
        .unwrap();
        assert_eq!(c.kind, bs::Kind::Dev);
        // Only one of the two triples released: not equal, still a dev build.
        let mut partial = good(Some("0.1.0"), 'b');
        partial.builds.pop();
        let c = bs::decide(inputs(
            None,
            Some(Ok(good(None, 'b'))),
            &ok_files,
            Some(Ok(partial)),
        ))
        .unwrap();
        assert_eq!(c.kind, bs::Kind::Dev);
    }

    #[test]
    fn dist_can_be_switched_off_for_an_install_without_zig() {
        use std::ffi::OsStr;
        assert!(bs::use_dist(true, None));
        assert!(bs::use_dist(true, Some(OsStr::new(""))));
        assert!(!bs::use_dist(true, Some(OsStr::new("1"))));
        assert!(!bs::use_dist(false, None));
    }

    #[test]
    fn dist_counts_only_inside_the_git_checkout() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join("Cargo.toml"), "[workspace]\nmembers = []\n").unwrap();
        assert!(!bs::in_checkout(root), "no .git yet");
        fs::write(root.join(".git"), "gitdir: /elsewhere\n").unwrap();
        assert!(bs::in_checkout(root), ".git file of a worktree");
        fs::remove_file(root.join(".git")).unwrap();
        fs::create_dir(root.join(".git")).unwrap();
        assert!(bs::in_checkout(root));
        fs::write(root.join("Cargo.toml"), "[package]\nname = \"x\"\n").unwrap();
        assert!(!bs::in_checkout(root), "not a workspace manifest");
    }

    #[test]
    fn render_writes_kind_origin_and_every_byte() {
        let mut h = [0u8; 32];
        h[0] = 0xab;
        h[31] = 0x01;
        let c = bs::Chosen {
            kind: bs::Kind::Release,
            origin: "server-release.toml",
            builds: vec![bs::Build {
                triple: X86.into(),
                sha256: h,
                size: 42,
            }],
            warnings: vec![],
        };
        let code = bs::render(&c);
        assert!(code.contains("ManifestKind::Release"), "{code}");
        assert!(code.contains("\"server-release.toml\""), "{code}");
        assert!(code.contains(X86), "{code}");
        assert!(code.contains("size: 42"), "{code}");
        assert!(code.contains("0xab, 0x00"), "{code}");
        assert!(code.contains("0x01]"), "{code}");
    }

    // ---- compiled table ----

    #[test]
    fn compiled_table_is_well_formed() {
        let builds = compiled_builds();
        for b in builds {
            assert!(TRIPLES.contains(&b.triple), "{}", b.triple);
            assert!(b.size > 0);
        }
        if manifest_kind() == ManifestKind::Missing {
            assert!(builds.is_empty());
        }
    }

    #[test]
    fn compiled_dev_hashes_match_the_dist_files() {
        if manifest_origin() != "dist/server/manifest.toml" {
            eprintln!("skip: compiled from {}", manifest_origin());
            return;
        }
        let dist = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../dist/server");
        for b in compiled_builds() {
            let bytes = fs::read(dist.join(b.triple).join("vr-server")).unwrap();
            assert_eq!(bytes.len() as u64, b.size, "{}", b.triple);
            assert_eq!(sha(&bytes), b.sha256, "{}", b.triple);
        }
    }

    // ---- lookup ----

    struct Fixture {
        _dir: tempfile::TempDir,
        root: PathBuf,
        opts: HelperOptions,
        build: CompiledBuild,
        bytes: Vec<u8>,
        /// What the injected "running binary was replaced" probe answers.
        replaced: Cell<bool>,
        /// How often the lookup asked that probe.
        asked: Cell<u32>,
        /// The fixture root is the system prefix (`<root>/bin` is then the package's bin).
        system: Cell<bool>,
    }

    impl Fixture {
        fn new(download: bool) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().to_path_buf();
            let bytes = b"\x7fELF pretend helper".to_vec();
            let build = CompiledBuild {
                triple: X86,
                sha256: sha(&bytes),
                size: bytes.len() as u64,
            };
            fs::create_dir_all(root.join("bin")).unwrap();
            let opts = HelperOptions {
                exe_dir: root.join("bin"),
                cache_dir: root.join("cache"),
                download,
            };
            Fixture {
                _dir: dir,
                root,
                opts,
                build,
                bytes,
                replaced: Cell::new(false),
                asked: Cell::new(0),
                system: Cell::new(false),
            }
        }

        fn share(&self) -> PathBuf {
            self.root
                .join("share/vr-ide/server")
                .join(X86)
                .join("vr-server")
        }

        fn beside(&self) -> PathBuf {
            self.root.join("bin/server").join(X86).join("vr-server")
        }

        fn cache(&self) -> PathBuf {
            cache_path(&self.opts.cache_dir, &self.build)
        }

        fn put(&self, path: &Path, bytes: &[u8]) {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }

        fn run(
            &self,
            kind: ManifestKind,
            dev_dist: Option<&Path>,
        ) -> Result<HelperFile, ConnectError> {
            self.run_with(kind, dev_dist, &|_, _, _, _| {
                panic!("download not expected")
            })
        }

        fn run_with(
            &self,
            kind: ManifestKind,
            dev_dist: Option<&Path>,
            download: Downloader<'_>,
        ) -> Result<HelperFile, ConnectError> {
            let builds = [self.build];
            let other_prefix = self.root.join("other-prefix");
            let probe = || {
                self.asked.set(self.asked.get() + 1);
                self.replaced.get()
            };
            let table = Table {
                kind,
                builds: &builds,
                dev_dist,
                system_prefix: if self.system.get() {
                    &self.root
                } else {
                    &other_prefix
                },
                exe_replaced: &probe,
            };
            lookup(
                &table,
                X86,
                &self.opts,
                download,
                &|_, _| {},
                &AtomicBool::new(false),
            )
        }
    }

    #[test]
    fn version_id_is_crate_version_and_twelve_hex() {
        let mut h = [0u8; 32];
        h[0] = 0xde;
        h[5] = 0xff;
        assert_eq!(
            version_id(&h),
            format!("{}-de00000000ff", env!("CARGO_PKG_VERSION"))
        );
    }

    #[test]
    fn cache_path_follows_the_data_model() {
        let b = CompiledBuild {
            triple: ARM,
            sha256: [0x11; 32],
            size: 3,
        };
        let p = cache_path(Path::new("/c"), &b);
        let want = format!("/c/vr-ide/server/{}/{ARM}/vr-server", version_id(&b.sha256));
        assert_eq!(p, PathBuf::from(want));
    }

    #[test]
    fn share_dir_beside_the_bin_dir_comes_first() {
        let f = Fixture::new(false);
        f.put(&f.share(), &f.bytes);
        f.put(&f.beside(), &f.bytes);
        let got = f.run(ManifestKind::Dev, None).unwrap();
        assert_eq!(got.path, f.share());
        assert_eq!(got.sha256, f.build.sha256);
        assert_eq!(got.size, f.build.size);
    }

    #[test]
    fn server_dir_beside_the_exe_is_second() {
        let f = Fixture::new(false);
        f.put(&f.beside(), &f.bytes);
        assert_eq!(f.run(ManifestKind::Dev, None).unwrap().path, f.beside());
    }

    #[test]
    fn dev_dist_is_third() {
        let f = Fixture::new(false);
        let dist = f.root.join("dist/server");
        f.put(&dist.join(X86).join("vr-server"), &f.bytes);
        let got = f.run(ManifestKind::Dev, Some(&dist)).unwrap();
        assert_eq!(got.path, dist.join(X86).join("vr-server"));
    }

    #[test]
    fn a_plain_file_named_server_beside_the_exe_is_no_candidate() {
        let f = Fixture::new(false);
        // e.g. ~/.local/bin holds vr-ide and an unrelated program called `server`.
        fs::write(f.root.join("bin/server"), b"#!/bin/sh\n").unwrap();
        fs::write(f.root.join("share"), b"not a folder").unwrap();
        assert_eq!(
            f.run(ManifestKind::Release, None),
            Err(ConnectError::DownloadOff)
        );
        f.put(&f.cache(), &f.bytes);
        assert_eq!(f.run(ManifestKind::Release, None).unwrap().path, f.cache());
    }

    #[test]
    fn a_stale_dev_dist_is_skipped_like_the_cache() {
        let f = Fixture::new(false);
        let dist = f.root.join("dist/server");
        f.put(&dist.join(X86).join("vr-server"), b"an older helper build");
        assert_eq!(
            f.run(ManifestKind::Release, Some(&dist)),
            Err(ConnectError::DownloadOff)
        );
        f.put(&f.cache(), &f.bytes);
        assert_eq!(
            f.run(ManifestKind::Release, Some(&dist)).unwrap().path,
            f.cache()
        );
        let file_dist = f.root.join("dist-file");
        fs::write(&file_dist, b"x").unwrap();
        assert_eq!(
            f.run(ManifestKind::Release, Some(&file_dist)).unwrap().path,
            f.cache()
        );
    }

    #[test]
    fn tampered_or_truncated_file_beside_the_app_refuses() {
        let f = Fixture::new(true);
        // A good copy further down the list must not rescue a bad packaged file.
        f.put(&f.beside(), &f.bytes);
        let mut tampered = f.bytes.clone();
        tampered[5] ^= 1;
        f.put(&f.share(), &tampered);
        assert_eq!(
            f.run(ManifestKind::Release, None),
            Err(ConnectError::HelperFileMismatch)
        );
        f.put(&f.share(), &f.bytes[..f.bytes.len() - 1]);
        assert_eq!(
            f.run(ManifestKind::Release, None),
            Err(ConnectError::HelperFileMismatch)
        );
        let mut longer = f.bytes.clone();
        longer.push(0);
        f.put(&f.share(), &longer);
        assert_eq!(
            f.run(ManifestKind::Release, None),
            Err(ConnectError::HelperFileMismatch)
        );
    }

    // ---- a packaged mismatch: restart after an upgrade, reinstall advice by install kind ----

    /// An upgrade under an open window: the packaged helper is the new build's.
    fn newer_helper(f: &Fixture) -> Vec<u8> {
        let mut newer = f.bytes.clone();
        newer[5] ^= 1;
        newer
    }

    #[test]
    fn a_replaced_app_binary_turns_a_packaged_mismatch_into_restart() {
        let f = Fixture::new(true);
        let newer = newer_helper(&f);
        f.put(&f.share(), &newer);
        f.replaced.set(true);
        assert_eq!(
            f.run(ManifestKind::Release, None),
            Err(ConnectError::ExeReplaced)
        );
        fs::remove_file(f.share()).unwrap();
        f.put(&f.beside(), &newer);
        assert_eq!(
            f.run(ManifestKind::Release, None),
            Err(ConnectError::ExeReplaced)
        );
        // The package path too: a restart, never "reinstall the package".
        f.system.set(true);
        assert_eq!(
            f.run(ManifestKind::Release, None),
            Err(ConnectError::ExeReplaced)
        );
        let text = ConnectError::ExeReplaced.to_string();
        assert!(text.contains("restart vr-ide"), "{text}");
        assert!(!text.contains("install"), "{text}");
    }

    #[test]
    fn a_packaged_mismatch_without_a_replaced_binary_keeps_its_refusal() {
        let f = Fixture::new(true);
        f.put(&f.share(), &newer_helper(&f));
        assert_eq!(
            f.run(ManifestKind::Release, None),
            Err(ConnectError::HelperFileMismatch)
        );
        assert_eq!(f.asked.get(), 1);
        assert!(
            ConnectError::HelperFileMismatch
                .to_string()
                .contains("scripts/install.sh")
        );
        // Installed as the system package (<prefix>/bin is the exe folder): apt advice.
        f.system.set(true);
        assert_eq!(
            f.run(ManifestKind::Release, None),
            Err(ConnectError::PackageHelperMismatch)
        );
        let text = ConnectError::PackageHelperMismatch.to_string();
        assert!(
            text.contains("sudo apt install --reinstall vr-ide"),
            "{text}"
        );
        assert!(!text.contains("scripts/install.sh"), "{text}");
    }

    #[test]
    fn the_replaced_probe_is_asked_only_for_a_packaged_mismatch() {
        let f = Fixture::new(false);
        f.replaced.set(true);
        f.put(&f.share(), &f.bytes);
        assert_eq!(f.run(ManifestKind::Dev, None).unwrap().path, f.share());
        fs::remove_file(f.share()).unwrap();
        let dist = f.root.join("dist/server");
        f.put(&dist.join(X86).join("vr-server"), b"an older helper build");
        f.put(&f.cache(), b"corrupt");
        assert_eq!(
            f.run(ManifestKind::Release, Some(&dist)),
            Err(ConnectError::DownloadOff)
        );
        assert_eq!(
            f.run(ManifestKind::Dev, Some(&dist)),
            Err(ConnectError::NoHelperBuild)
        );
        assert_eq!(f.asked.get(), 0);
    }

    #[test]
    fn replaced_reads_the_deleted_mark_and_the_file_identity() {
        let a = ExeStamp {
            dev: 1,
            ino: 2,
            size: 3,
            mtime: 4,
            mtime_nsec: 5,
        };
        let link = Path::new("/usr/bin/vr-ide");
        assert!(!replaced(Some(link), Some(a), Some(a)));
        let deleted = Path::new("/usr/bin/vr-ide (deleted)");
        assert!(replaced(Some(deleted), Some(a), Some(a)));
        assert!(replaced(Some(deleted), None, None));
        for other in [
            ExeStamp { ino: 9, ..a },
            ExeStamp { dev: 9, ..a },
            ExeStamp { size: 9, ..a },
            ExeStamp { mtime: 9, ..a },
            ExeStamp { mtime_nsec: 9, ..a },
        ] {
            assert!(replaced(Some(link), Some(a), Some(other)), "{other:?}");
        }
        // No capture at start, or the path cannot be read now: no evidence, no change.
        assert!(!replaced(Some(link), None, Some(a)));
        assert!(!replaced(Some(link), Some(a), None));
        assert!(!replaced(None, None, None));
    }

    #[test]
    fn a_file_renamed_over_the_path_has_another_stamp() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("vr-ide");
        fs::write(&p, b"old build").unwrap();
        let before = exe_stamp(&p).unwrap();
        assert_eq!(exe_stamp(&p), Some(before));
        // How dpkg replaces a file: a new one written beside it, renamed over it.
        let new = d.path().join("vr-ide.dpkg-new");
        fs::write(&new, b"old build").unwrap();
        fs::rename(&new, &p).unwrap();
        let after = exe_stamp(&p).unwrap();
        assert_ne!(after, before);
        assert!(replaced(Some(&p), Some(before), Some(after)));
        assert_eq!(exe_stamp(&d.path().join("gone")), None);
    }

    #[test]
    fn the_running_test_binary_is_not_reported_replaced() {
        note_exe_at_start();
        assert!(EXE_AT_START.get().copied().flatten().is_some());
        assert!(!exe_replaced());
    }

    #[test]
    fn non_regular_candidate_refuses_without_blocking() {
        let f = Fixture::new(false);
        fs::create_dir_all(f.share().parent().unwrap()).unwrap();
        rustix::fs::mknodat(
            rustix::fs::CWD,
            f.share(),
            rustix::fs::FileType::Fifo,
            rustix::fs::Mode::from_raw_mode(0o600),
            0,
        )
        .unwrap();
        assert_eq!(
            f.run(ManifestKind::Dev, None),
            Err(ConnectError::HelperFileMismatch)
        );
        fs::remove_file(f.share()).unwrap();
        fs::create_dir_all(f.share()).unwrap();
        assert_eq!(
            f.run(ManifestKind::Dev, None),
            Err(ConnectError::HelperFileMismatch)
        );
    }

    #[test]
    fn symlinked_candidate_is_judged_by_its_content() {
        let f = Fixture::new(false);
        let real = f.root.join("real-helper");
        fs::write(&real, &f.bytes).unwrap();
        fs::create_dir_all(f.share().parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&real, f.share()).unwrap();
        assert_eq!(f.run(ManifestKind::Dev, None).unwrap().path, f.share());
        fs::write(&real, b"other bytes!!!!!!!!!!").unwrap();
        assert_eq!(
            f.run(ManifestKind::Dev, None),
            Err(ConnectError::HelperFileMismatch)
        );
    }

    #[test]
    fn verified_cache_copy_is_used_and_a_bad_one_is_skipped() {
        let f = Fixture::new(false);
        f.put(&f.cache(), &f.bytes);
        assert_eq!(f.run(ManifestKind::Release, None).unwrap().path, f.cache());
        f.put(&f.cache(), b"corrupt");
        assert_eq!(
            f.run(ManifestKind::Release, None),
            Err(ConnectError::DownloadOff)
        );
    }

    #[test]
    fn dev_hashes_never_download() {
        let f = Fixture::new(true);
        assert_eq!(
            f.run(ManifestKind::Dev, None),
            Err(ConnectError::NoHelperBuild)
        );
        assert_eq!(
            f.run(ManifestKind::Missing, None),
            Err(ConnectError::NoHelperBuild)
        );
    }

    #[test]
    fn release_hash_without_a_file_and_download_off_says_so() {
        let f = Fixture::new(false);
        assert_eq!(
            f.run(ManifestKind::Release, None),
            Err(ConnectError::DownloadOff)
        );
    }

    #[test]
    fn release_download_lands_in_the_cache_and_is_verified_again() {
        let f = Fixture::new(true);
        let calls = Cell::new(0);
        let good = |b: &CompiledBuild, dest: &Path, _: &dyn Fn(u64, u64), _: &AtomicBool| {
            calls.set(calls.get() + 1);
            assert_eq!(b.sha256, f.build.sha256);
            assert_eq!(dest, f.cache());
            f.put(dest, &f.bytes);
            Ok(())
        };
        let got = f.run_with(ManifestKind::Release, None, &good).unwrap();
        assert_eq!((got.path, calls.get()), (f.cache(), 1));

        let f = Fixture::new(true);
        let liar = |_: &CompiledBuild, dest: &Path, _: &dyn Fn(u64, u64), _: &AtomicBool| {
            f.put(dest, b"not the helper");
            Ok(())
        };
        assert_eq!(
            f.run_with(ManifestKind::Release, None, &liar),
            Err(ConnectError::DownloadMismatch)
        );
        assert!(!f.cache().exists(), "an unverified download is never kept");

        let failing = |_: &CompiledBuild, _: &Path, _: &dyn Fn(u64, u64), _: &AtomicBool| {
            Err(ConnectError::DownloadFailed {
                why: "offline".into(),
            })
        };
        assert_eq!(
            f.run_with(ManifestKind::Release, None, &failing),
            Err(ConnectError::DownloadFailed {
                why: "offline".into()
            })
        );
    }

    #[test]
    fn unknown_triple_or_empty_table_has_no_build() {
        let f = Fixture::new(true);
        let builds = [f.build];
        let table = Table {
            kind: ManifestKind::Release,
            builds: &builds,
            dev_dist: None,
            system_prefix: Path::new(SYSTEM_PREFIX),
            exe_replaced: &|| false,
        };
        let no_dl: Downloader<'_> = &|_, _, _, _| panic!("download not expected");
        let r = lookup(
            &table,
            ARM,
            &f.opts,
            no_dl,
            &|_, _| {},
            &AtomicBool::new(false),
        );
        assert_eq!(r, Err(ConnectError::NoHelperBuild));
        let empty = Table {
            kind: ManifestKind::Missing,
            builds: &[],
            dev_dist: None,
            system_prefix: Path::new(SYSTEM_PREFIX),
            exe_replaced: &|| false,
        };
        let r = lookup(
            &empty,
            X86,
            &f.opts,
            no_dl,
            &|_, _| {},
            &AtomicBool::new(false),
        );
        assert_eq!(r, Err(ConnectError::NoHelperBuild));
    }

    #[test]
    fn cancel_stops_the_lookup() {
        let f = Fixture::new(true);
        f.put(&f.share(), &f.bytes);
        let builds = [f.build];
        let table = Table {
            kind: ManifestKind::Release,
            builds: &builds,
            dev_dist: None,
            system_prefix: Path::new(SYSTEM_PREFIX),
            exe_replaced: &|| false,
        };
        let cancel = AtomicBool::new(false);
        cancel.store(true, Ordering::SeqCst);
        let r = lookup(
            &table,
            X86,
            &f.opts,
            &|_, _, _, _| unreachable!(),
            &|_, _| {},
            &cancel,
        );
        assert_eq!(r, Err(ConnectError::Cancelled));
    }

    #[test]
    fn read_verified_returns_the_checked_bytes_and_refuses_a_swap() {
        let f = Fixture::new(false);
        f.put(&f.share(), &f.bytes);
        let file = f.run(ManifestKind::Dev, None).unwrap();
        assert_eq!(file.read_verified().unwrap(), f.bytes);
        let mut swapped = f.bytes.clone();
        swapped[0] = b'#';
        f.put(&f.share(), &swapped);
        assert_eq!(
            file.read_verified(),
            Err(ConnectError::HelperFileChanged { path: f.share() })
        );
        let text = file.read_verified().unwrap_err().to_string();
        assert!(text.contains(&*f.share().to_string_lossy()), "{text}");
        assert!(!text.contains("reinstall"), "{text}");
    }

    #[test]
    fn messages_say_how_to_get_the_helper() {
        let no_build = ConnectError::NoHelperBuild.to_string();
        assert!(no_build.contains("scripts/build-server.sh"), "{no_build}");
        let off = ConnectError::DownloadOff.to_string();
        assert!(off.contains("remote.helper_download"), "{off}");
        assert!(off.contains("scripts/build-server.sh"), "{off}");
        let failed = ConnectError::DownloadFailed {
            why: "timeout".into(),
        }
        .to_string();
        assert!(
            failed.contains("timeout") && failed.contains("scripts/build-server.sh"),
            "{failed}"
        );
    }

    // ---- scripts/build-server.sh --check ----

    fn script() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/build-server.sh")
    }

    struct Dist {
        _dir: tempfile::TempDir,
        dist: PathBuf,
        release_manifest: PathBuf,
    }

    fn dist_with_both() -> Dist {
        let dir = tempfile::tempdir().unwrap();
        let dist = dir.path().join("dist");
        let mut manifest = String::from("# test\n");
        let mut release = format!("version = \"{}\"\n", env!("CARGO_PKG_VERSION"));
        let mut sums = String::new();
        fs::create_dir_all(dist.join("release")).unwrap();
        for (t, body) in [(X86, &b"x86 helper"[..]), (ARM, &b"arm helper!"[..])] {
            fs::create_dir_all(dist.join("server").join(t)).unwrap();
            fs::write(dist.join("server").join(t).join("vr-server"), body).unwrap();
            fs::write(dist.join("release").join(format!("vr-server-{t}")), body).unwrap();
            let entry = format!(
                "\n[[build]]\ntriple = \"{t}\"\nsha256 = \"{}\"\nsize = {}\n",
                hex(&sha(body)),
                body.len()
            );
            manifest.push_str(&entry);
            release.push_str(&entry);
            sums.push_str(&format!("{}  vr-server-{t}\n", hex(&sha(body))));
        }
        fs::write(dist.join("server/manifest.toml"), manifest).unwrap();
        fs::write(dist.join("release/SHA256SUMS"), sums).unwrap();
        let release_manifest = dir.path().join("server-release.toml");
        fs::write(&release_manifest, release).unwrap();
        Dist {
            _dir: dir,
            dist,
            release_manifest,
        }
    }

    fn check(d: &Dist) -> (bool, String) {
        let out = Command::new("bash")
            .arg(script())
            .arg("--check")
            .env("VR_SERVER_DIST", &d.dist)
            .env("VR_SERVER_RELEASE_MANIFEST", &d.release_manifest)
            .output()
            .unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        (out.status.success(), text)
    }

    #[test]
    fn build_server_check_passes_on_a_matching_dist() {
        let d = dist_with_both();
        let (ok, text) = check(&d);
        assert!(ok, "{text}");
    }

    #[test]
    fn build_server_check_fails_on_a_tampered_dev_helper() {
        let d = dist_with_both();
        fs::write(
            d.dist.join("server").join(ARM).join("vr-server"),
            b"arm helpeR!",
        )
        .unwrap();
        let (ok, text) = check(&d);
        assert!(!ok, "{text}");
        assert!(text.contains(ARM), "{text}");
    }

    #[test]
    fn build_server_check_fails_on_a_missing_triple() {
        let d = dist_with_both();
        let m = fs::read_to_string(d.dist.join("server/manifest.toml")).unwrap();
        let cut = m.find("\n[[build]]\ntriple = \"aarch64").unwrap();
        fs::write(d.dist.join("server/manifest.toml"), &m[..cut]).unwrap();
        let (ok, text) = check(&d);
        assert!(!ok, "{text}");
    }

    #[test]
    fn build_server_check_fails_when_release_files_drift() {
        let d = dist_with_both();
        fs::write(
            d.dist.join("release").join(format!("vr-server-{X86}")),
            b"x86 helpeR",
        )
        .unwrap();
        let (ok, text) = check(&d);
        assert!(!ok, "{text}");

        let d = dist_with_both();
        let r = fs::read_to_string(&d.release_manifest).unwrap();
        fs::write(&d.release_manifest, r.replace("size = 10", "size = 11")).unwrap();
        let (ok, text) = check(&d);
        assert!(!ok, "{text}");
    }

    #[test]
    fn build_server_rejects_an_unknown_option() {
        let out = Command::new("bash")
            .arg(script())
            .arg("--bogus")
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2));
    }

    // ---- scripts/build-server.sh --check-binary ----

    /// A PATH folder holding only the named system tools.
    fn tools(names: &[&str]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for n in names {
            let real = ["/usr/bin", "/bin"]
                .iter()
                .map(|d| Path::new(d).join(n))
                .find(|p| p.exists())
                .unwrap_or_else(|| panic!("{n} not installed"));
            std::os::unix::fs::symlink(real, dir.path().join(n)).unwrap();
        }
        dir
    }

    fn check_binary(bin: &Path, path_env: Option<&Path>) -> (bool, String) {
        let mut cmd = Command::new("/bin/bash");
        cmd.arg(script()).arg("--check-binary").arg(bin);
        if let Some(p) = path_env {
            cmd.env("PATH", p);
        }
        let out = cmd.output().unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        (out.status.success(), text)
    }

    fn static_helper() -> Option<PathBuf> {
        let p = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../dist/server")
            .join(X86)
            .join("vr-server");
        p.exists().then_some(p)
    }

    #[test]
    fn check_binary_refuses_a_dynamic_or_unstripped_binary() {
        let own = std::env::current_exe().unwrap();
        for bin in [Path::new("/bin/sh"), own.as_path()] {
            // Both are dynamic executables (a symlink is judged by its target).
            let (ok, text) = check_binary(bin, None);
            assert!(!ok, "{}: {text}", bin.display());
            assert!(text.contains("not statically linked"), "{text}");
            let only_readelf = tools(&["dirname", "grep", "readelf"]);
            let (ok, text) = check_binary(bin, Some(only_readelf.path()));
            assert!(!ok, "readelf fallback, {}: {text}", bin.display());
            assert!(text.contains("not statically linked"), "{text}");
        }
    }

    #[test]
    fn check_binary_accepts_the_static_helper_with_file_or_readelf() {
        let Some(helper) = static_helper() else {
            eprintln!("skip: no dist/ helper built");
            return;
        };
        let (ok, text) = check_binary(&helper, None);
        assert!(ok, "{text}");
        let only_readelf = tools(&["dirname", "grep", "readelf"]);
        let (ok, text) = check_binary(&helper, Some(only_readelf.path()));
        assert!(ok, "readelf fallback: {text}");
    }

    #[test]
    fn check_binary_never_skips_when_no_inspection_tool_exists() {
        let bin = static_helper().unwrap_or_else(|| PathBuf::from("/bin/sh"));
        let bare = tools(&["dirname", "grep"]);
        let (ok, text) = check_binary(&bin, Some(bare.path()));
        assert!(!ok, "{text}");
        assert!(text.contains("file") && text.contains("readelf"), "{text}");
    }

    // ---- scripts/install.sh without zig, in a throwaway copy of the repo layout ----

    const X86_BODY: &[u8] = b"x86 helper";
    const ARM_BODY: &[u8] = b"arm helper!";

    /// The `[[build]]` pins of [`X86_BODY`] and [`ARM_BODY`] for `version`.
    fn pins(version: &str) -> String {
        let mut text = format!("version = \"{version}\"\n");
        for (t, body) in [(X86, X86_BODY), (ARM, ARM_BODY)] {
            text.push_str(&format!(
                "\n[[build]]\ntriple = \"{t}\"\nsha256 = \"{}\"\nsize = {}\n",
                hex(&sha(body)),
                body.len()
            ));
        }
        text
    }

    struct FakeRepo {
        dir: tempfile::TempDir,
    }

    impl FakeRepo {
        /// `dist`: None = no dist/, Some(true) = matching dist/, Some(false) = tampered dist/.
        /// `release`: the version server-release.toml pins the test helpers for (None = no pins).
        fn new(dist: Option<bool>, release: Option<&str>) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            let scripts = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts");
            fs::create_dir_all(root.join("scripts")).unwrap();
            for s in ["install.sh", "build-server.sh"] {
                fs::copy(scripts.join(s), root.join("scripts").join(s)).unwrap();
            }
            fs::write(
                root.join("Cargo.toml"),
                "[workspace]\n\n[workspace.package]\nversion = \"0.1.0\"\n",
            )
            .unwrap();
            fs::create_dir_all(root.join("crates/vr-remote")).unwrap();
            fs::write(
                root.join("crates/vr-remote/server-release.toml"),
                release.map_or(String::new(), pins),
            )
            .unwrap();
            if let Some(matching) = dist {
                let d = dist_with_both();
                copy_tree(&d.dist.join("server"), &root.join("dist/server"));
                if !matching {
                    fs::write(
                        root.join("dist/server").join(X86).join("vr-server"),
                        b"x86 helpeR",
                    )
                    .unwrap();
                }
            }
            let bin = root.join("fakebin");
            fs::create_dir_all(&bin).unwrap();
            let cargo = "#!/bin/sh\nprintf 'args:%s\\nignore:%s\\nmanifest:%s\\n' \"$*\" \
                         \"${VR_SERVER_IGNORE_DIST:-}\" \"${VR_SERVER_MANIFEST:-}\" >>\"$LOG\"\n\
                         [ -f \"$APP\" ] || exit 0\nr=\nwhile [ $# -gt 0 ]; do\n  \
                         [ \"$1\" != --root ] || r=$2\n  shift\ndone\nmkdir -p \"$r/bin\"\n\
                         cp \"$APP\" \"$r/bin/vr-ide\"\nchmod 755 \"$r/bin/vr-ide\"\n";
            // Serves $SERVE/<asset> for the v0.1.0 release URL only; anything else is a 404.
            let curl = "#!/bin/sh\nout=; url=\nwhile [ $# -gt 0 ]; do\n  case \"$1\" in\n    \
                        --output) out=$2; shift ;;\n    --url) url=$2; shift ;;\n  esac\n  \
                        shift\ndone\nprintf 'curl:%s\\n' \"$url\" >>\"$LOG\"\ncase \"$url\" in\n  \
                        https://github.com/mvanvu/vr-ide/releases/download/v0.1.0/*) ;;\n  \
                        *) exit 22 ;;\nesac\nf=\"$SERVE/${url##*/}\"\n[ -f \"$f\" ] || exit 22\n\
                        cat \"$f\" >\"$out\"\n";
            // The fake .deb is the data tar itself (FakeRepo::serve_deb).
            let dpkg_deb = "#!/bin/sh\n[ \"$1\" = --fsys-tarfile ] || exit 2\nexec cat -- \"$2\"\n";
            for (name, body) in [
                ("cargo", cargo),
                ("curl", curl),
                ("dpkg-deb", dpkg_deb),
                ("pkg-config", "#!/bin/sh\nexit 0\n"),
            ] {
                fs::write(bin.join(name), body).unwrap();
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(bin.join(name), fs::Permissions::from_mode(0o755)).unwrap();
            }
            fs::create_dir_all(root.join("serve")).unwrap();
            // An earlier install's helper that the new app may not match.
            let share = root.join("prefix/share/vr-ide/server").join(X86);
            fs::create_dir_all(&share).unwrap();
            fs::write(share.join("vr-server"), b"old helper").unwrap();
            FakeRepo { dir }
        }

        fn root(&self) -> &Path {
            self.dir.path()
        }

        /// Publishes `body` as the release asset vr-server-<t> the fake curl serves.
        fn serve(&self, t: &str, body: &[u8]) {
            fs::write(
                self.root().join("serve").join(format!("vr-server-{t}")),
                body,
            )
            .unwrap();
        }

        fn serve_both(&self) {
            self.serve(X86, X86_BODY);
            self.serve(ARM, ARM_BODY);
        }

        /// Publishes SHA256SUMS and, when `helpers` is Some, a .deb carrying those helpers at
        /// ./usr/share/vr-ide/server/<triple>/vr-server (a plain tar the fake dpkg-deb passes
        /// through). `sums_ok: false` lists another sha256 for the .deb.
        fn serve_deb(&self, helpers: Option<&[(&str, &[u8])]>, sums_ok: bool) {
            let serve = self.root().join("serve");
            let mut sums = format!("{}  vr-ide-install.sh\n", "1".repeat(64));
            if let Some(helpers) = helpers {
                let stage = self.root().join("deb-stage");
                fs::create_dir_all(stage.join("usr/share/doc")).unwrap();
                for (t, body) in helpers {
                    let dir = stage.join("usr/share/vr-ide/server").join(t);
                    fs::create_dir_all(&dir).unwrap();
                    fs::write(dir.join("vr-server"), body).unwrap();
                }
                let deb = serve.join(DEB);
                let st = Command::new("tar")
                    .arg("-cf")
                    .arg(&deb)
                    .arg("-C")
                    .arg(&stage)
                    .arg("./usr")
                    .status()
                    .unwrap();
                assert!(st.success());
                let hash = if sums_ok {
                    hex(&sha(&fs::read(&deb).unwrap()))
                } else {
                    "0".repeat(64)
                };
                sums.push_str(&format!("{hash}  {DEB}\n"));
            }
            fs::write(serve.join("SHA256SUMS"), sums).unwrap();
        }

        fn serve_deb_both(&self) {
            self.serve_deb(Some(&[(X86, X86_BODY), (ARM, ARM_BODY)]), true);
        }

        fn install(&self) -> (bool, String, String) {
            self.install_with(&[])
        }

        fn put_exec(&self, path: &Path, body: &str) {
            use std::os::unix::fs::PermissionsExt;
            fs::write(path, body).unwrap();
            fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
        }

        /// A workspace whose vr-server uses vr-proto and vr-fs (workspace deps, `.workspace` and
        /// table forms), vr-fs uses vr-core, vr-core reaches vr-proto by a relative path, and
        /// vr-ide is not used by the helper. A git that answers for the helper sources against
        /// tag v0.1.0: `same`, `changed`, `notag`, `testsonly` (only the crates' tests/ differ:
        /// clean when both tests/ folders are excluded), `fsonly` (only crates/vr-fs/src
        /// differs: dirty when crates/vr-fs is in the pathspec), `lockonly` (only Cargo.lock
        /// differs). With `zig`, fake zig and cargo-zigbuild, and a build-server.sh that logs and
        /// writes "built <triple>" helpers into dist/server.
        fn maintainer(&self, git: &str, zig: bool) {
            let root = self.root();
            let mut ws = fs::read_to_string(root.join("Cargo.toml")).unwrap();
            ws.push_str(
                "\n[workspace.dependencies]\nvr-core = { path = \"crates/vr-core\" }\n\
                 vr-fs = { path = \"crates/vr-fs\" }\nvr-proto = { path = \"crates/vr-proto\" }\n\
                 vr-ide = { path = \"crates/vr-ide\" }\ntoml = \"0.8\"\n",
            );
            fs::write(root.join("Cargo.toml"), ws).unwrap();
            for (krate, manifest) in [
                (
                    "vr-server",
                    "[package]\nname = \"vr-server\"\n\n[[bin]]\npath = \"src/main.rs\"\n\n\
                     [dependencies]\nvr-proto.workspace = true\nvr-fs = { workspace = true }\n\
                     toml.workspace = true\n\n[dev-dependencies]\n\
                     vr-core = { workspace = true, features = [\"test-util\"] }\n",
                ),
                ("vr-fs", "[dependencies]\nvr-core.workspace = true\n"),
                (
                    "vr-core",
                    "[dependencies]\nproto = { path = \"../vr-proto\" }\n",
                ),
                ("vr-proto", "[package]\nname = \"vr-proto\"\n"),
                ("vr-ide", "[dependencies]\nvr-server.workspace = true\n"),
            ] {
                fs::create_dir_all(root.join("crates").join(krate)).unwrap();
                fs::write(root.join("crates").join(krate).join("Cargo.toml"), manifest).unwrap();
            }
            let bin = root.join("fakebin");
            let body = r#"#!/bin/sh
mode=MODE
case "$*" in
  *"rev-parse --git-dir"*) exit 0 ;;
  *"rev-parse -q --verify refs/tags/v0.1.0"*) [ "$mode" != notag ]; exit $? ;;
  *"diff --quiet v0.1.0 -- "*)
    printf 'diff:%s\n' "$*" >>"$LOG"
    case "$mode" in
      same) exit 0 ;;
      changed) exit 1 ;;
      testsonly)
        case "$*" in *":(exclude)crates/vr-server/tests"*":(exclude)crates/vr-proto/tests"*) exit 0 ;; esac
        exit 1 ;;
      fsonly) case "$*" in *" crates/vr-fs "*) exit 1 ;; esac; exit 0 ;;
      lockonly) case "$*" in *" Cargo.lock "*) exit 1 ;; esac; exit 0 ;;
    esac ;;
esac
exit 2
"#
            .replace("MODE", git);
            self.put_exec(&bin.join("git"), &body);
            if zig {
                self.put_exec(&bin.join("zig"), "#!/bin/sh\nexit 0\n");
                self.put_exec(&bin.join("cargo-zigbuild"), "#!/bin/sh\nexit 0\n");
                self.put_exec(
                    &self.root().join("scripts/build-server.sh"),
                    "#!/bin/sh\nprintf 'build-server:%s\\n' \"$*\" >>\"$LOG\"\n\
                     d=\"$(dirname \"$0\")/../dist/server\"\n\
                     for t in x86_64-unknown-linux-musl aarch64-unknown-linux-musl; do\n  \
                     mkdir -p \"$d/$t\"\n  printf 'built %s' \"$t\" >\"$d/$t/vr-server\"\ndone\n",
                );
            }
        }

        fn install_with(&self, args: &[&str]) -> (bool, String, String) {
            let root = self.root();
            let out = Command::new("/bin/bash")
                .arg(root.join("scripts/install.sh"))
                .arg("--root")
                .arg(root.join("prefix"))
                .args(args)
                .env_clear()
                .env("HOME", root)
                .env(
                    "PATH",
                    format!("{}:/usr/bin:/bin", root.join("fakebin").display()),
                )
                .env("LOG", root.join("cargo.log"))
                .env("SERVE", root.join("serve"))
                .env("TMPDIR", root)
                .env("APP", root.join("fakeapp"))
                .env("XDG_DATA_DIRS", root.join("sysdata"))
                .env("VR_INSTALL_PROC", root.join("proc"))
                .env("VR_SERVER_MANIFEST", "/elsewhere/manifest.toml")
                .env("VR_SERVER_DIST", "/elsewhere/dist")
                .output()
                .unwrap();
            let text = format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            let log = fs::read_to_string(root.join("cargo.log")).unwrap_or_default();
            (out.status.success(), text, log)
        }

        /// Makes the fake cargo install a vr-ide whose `--install-desktop` logs and writes the
        /// user entry with `Exec="<its own path>" --session`, as desktop.rs does.
        fn with_app(&self) {
            self.put_exec(
                &self.root().join("fakeapp"),
                "#!/bin/sh\n[ \"$1\" = --install-desktop ] || exit 2\n\
                 printf 'install-desktop:%s\\n' \"$0\" >>\"$LOG\"\n\
                 d=\"${XDG_DATA_HOME:-$HOME/.local/share}/applications\"\nmkdir -p \"$d\"\n\
                 printf '[Desktop Entry]\\nExec=\"%s\" --session\\nX-VrIde-Generated=true\\n' \
                 \"$0\" >\"$d/vr-ide.desktop\"\necho \"wrote $d/vr-ide.desktop\"\n",
            );
        }

        /// A packaged vr-ide and its system menu entry, as the .deb installs them.
        fn packaged(&self) -> PathBuf {
            let bin = self.root().join("sys/bin");
            fs::create_dir_all(&bin).unwrap();
            self.put_exec(&bin.join("vr-ide"), "#!/bin/sh\nexit 0\n");
            let apps = self.root().join("sysdata/applications");
            fs::create_dir_all(&apps).unwrap();
            fs::write(
                apps.join("vr-ide.desktop"),
                format!(
                    "[Desktop Entry]\nExec=\"{}\" --session\nTryExec={0}\n",
                    bin.join("vr-ide").display()
                ),
            )
            .unwrap();
            bin.join("vr-ide")
        }

        /// A process `pid` named `comm` whose /proc exe link reads `exe`.
        fn running(&self, pid: u32, comm: &str, exe: &str) {
            let d = self.root().join("proc").join(pid.to_string());
            fs::create_dir_all(&d).unwrap();
            fs::write(d.join("comm"), format!("{comm}\n")).unwrap();
            std::os::unix::fs::symlink(exe, d.join("exe")).unwrap();
        }

        fn new_bin(&self) -> PathBuf {
            self.root().join("prefix/bin/vr-ide")
        }

        fn user_entry(&self) -> PathBuf {
            self.root().join(".local/share/applications/vr-ide.desktop")
        }

        fn share(&self, t: &str) -> PathBuf {
            self.root()
                .join("prefix/share/vr-ide/server")
                .join(t)
                .join("vr-server")
        }

        /// Nothing installed: no cargo run, the earlier helper untouched, no temp folder left.
        fn assert_untouched(&self, log: &str) {
            assert!(!log.contains("args:"), "cargo must not run: {log}");
            assert_eq!(fs::read(self.share(X86)).unwrap(), b"old helper");
            assert!(!self.share(ARM).exists());
            let left: Vec<_> = fs::read_dir(self.root())
                .unwrap()
                .filter_map(|e| e.ok())
                .filter(|e| {
                    e.file_name()
                        .to_string_lossy()
                        .starts_with("vr-ide-helpers.")
                })
                .collect();
            assert!(left.is_empty(), "temp folder left behind");
        }
    }

    fn copy_tree(from: &Path, to: &Path) {
        fs::create_dir_all(to).unwrap();
        for e in fs::read_dir(from).unwrap() {
            let e = e.unwrap();
            if e.file_type().unwrap().is_dir() {
                copy_tree(&e.path(), &to.join(e.file_name()));
            } else {
                fs::copy(e.path(), to.join(e.file_name())).unwrap();
            }
        }
    }

    const DEB: &str = "vr-ide_0.1.0-1_amd64.deb";
    const REL: &str = "curl:https://github.com/mvanvu/vr-ide/releases/download/v0.1.0/";

    fn url(asset: &str) -> String {
        format!("{REL}{asset}")
    }

    fn asset_url(t: &str) -> String {
        url(&format!("vr-server-{t}"))
    }

    #[test]
    fn install_without_zig_uses_a_matching_dist() {
        let r = FakeRepo::new(Some(true), None);
        let (ok, text, log) = r.install();
        assert!(ok, "{text}");
        assert!(log.contains("args:install --locked --path"), "{log}");
        assert!(log.contains("ignore:\n"), "dist must stay in use: {log}");
        assert!(
            log.contains("manifest:\n"),
            "VR_SERVER_MANIFEST must be unset: {log}"
        );
        assert!(!log.contains("curl:"), "{log}");
        for t in [X86, ARM] {
            let want = fs::read(r.root().join("dist/server").join(t).join("vr-server")).unwrap();
            assert_eq!(fs::read(r.share(t)).unwrap(), want, "{t}");
        }
        assert!(text.contains("dist/"), "{text}");
    }

    #[test]
    fn install_without_zig_takes_the_pinned_helpers_out_of_the_release_deb() {
        // The published v0.1.0 release has the helpers only inside its .deb.
        let r = FakeRepo::new(None, Some("0.1.0"));
        r.serve_deb_both();
        let (ok, text, log) = r.install();
        assert!(ok, "{text}");
        assert!(log.contains(&url("SHA256SUMS")), "{log}");
        assert!(log.contains(&url(DEB)), "{log}");
        assert!(!log.contains(&asset_url(X86)), "{log}");
        assert!(!log.contains(&asset_url(ARM)), "{log}");
        // Fetched before the app build, which compiles the release hashes (dist/ ignored).
        assert!(log.find(&url(DEB)) < log.find("args:install"), "{log}");
        assert!(log.contains("ignore:1\n"), "{log}");
        assert!(log.contains("manifest:\n"), "{log}");
        assert_eq!(fs::read(r.share(X86)).unwrap(), X86_BODY);
        assert_eq!(fs::read(r.share(ARM)).unwrap(), ARM_BODY);
        assert!(
            text.contains("read from vr-ide_0.1.0-1_amd64.deb"),
            "{text}"
        );
        assert!(text.contains("verified"), "{text}");
        assert!(!r.root().join("dist").exists(), "nothing was built");
    }

    #[test]
    fn install_falls_back_to_separate_helper_assets_without_a_deb() {
        let r = FakeRepo::new(None, Some("0.1.0"));
        r.serve_deb(None, true);
        r.serve_both();
        let (ok, text, log) = r.install();
        assert!(ok, "{text}");
        assert!(!log.contains(&url(DEB)), "{log}");
        assert!(
            log.contains(&asset_url(X86)) && log.contains(&asset_url(ARM)),
            "{log}"
        );
        assert_eq!(fs::read(r.share(X86)).unwrap(), X86_BODY);
        assert_eq!(fs::read(r.share(ARM)).unwrap(), ARM_BODY);
    }

    #[test]
    fn install_takes_a_helper_the_deb_lacks_from_its_asset() {
        let r = FakeRepo::new(None, Some("0.1.0"));
        r.serve_deb(Some(&[(X86, X86_BODY)]), true);
        r.serve(ARM, ARM_BODY);
        let (ok, text, log) = r.install();
        assert!(ok, "{text}");
        assert!(!log.contains(&asset_url(X86)), "{log}");
        assert!(log.contains(&asset_url(ARM)), "{log}");
        assert_eq!(fs::read(r.share(X86)).unwrap(), X86_BODY);
        assert_eq!(fs::read(r.share(ARM)).unwrap(), ARM_BODY);
    }

    #[test]
    fn install_skips_with_a_warning_a_triple_the_release_carries_nowhere() {
        // Never blocks the x86_64 helper because aarch64 is missing.
        let r = FakeRepo::new(None, Some("0.1.0"));
        r.serve_deb(Some(&[(X86, X86_BODY)]), true);
        let (ok, text, log) = r.install();
        assert!(ok, "{text}");
        assert!(
            text.contains("warning") && text.contains("no helper for aarch64-unknown-linux-musl"),
            "{text}"
        );
        assert!(log.contains("args:install"), "{log}");
        assert_eq!(fs::read(r.share(X86)).unwrap(), X86_BODY);
        assert!(!r.share(ARM).exists());
    }

    #[test]
    fn install_stops_when_the_release_carries_no_helper_at_all() {
        let r = FakeRepo::new(None, Some("0.1.0"));
        r.serve_deb(Some(&[]), true);
        let (ok, text, log) = r.install();
        assert!(!ok, "{text}");
        assert!(text.contains("carries no remote helper at all"), "{text}");
        r.assert_untouched(&log);
    }

    #[test]
    fn install_reuses_dist_helpers_that_match_the_pins_and_fetches_the_rest() {
        let r = FakeRepo::new(Some(false), Some("0.1.0"));
        r.serve_deb_both();
        let (ok, text, log) = r.install();
        assert!(ok, "{text}");
        // The tampered x86 copy in dist/ is not used; the matching arm copy is.
        assert!(log.contains(&url(DEB)), "{log}");
        assert!(
            text.contains("dist/server/aarch64-unknown-linux-musl/vr-server matches"),
            "{text}"
        );
        assert!(log.contains("ignore:1\n"), "{log}");
        assert_eq!(fs::read(r.share(X86)).unwrap(), X86_BODY);
        assert_eq!(fs::read(r.share(ARM)).unwrap(), ARM_BODY);
    }

    #[test]
    fn install_refuses_a_helper_whose_checksum_differs() {
        // Same size, other bytes: only the sha256 catches it. Inside the .deb and as an asset.
        let r = FakeRepo::new(None, Some("0.1.0"));
        r.serve_deb(Some(&[(X86, b"x86 helpeR"), (ARM, ARM_BODY)]), true);
        let (ok, text, log) = r.install();
        assert!(!ok, "{text}");
        assert!(
            text.contains("does not match") && text.contains("sha256"),
            "{text}"
        );
        r.assert_untouched(&log);

        let r = FakeRepo::new(None, Some("0.1.0"));
        r.serve_deb(None, true);
        r.serve_both();
        r.serve(X86, b"x86 helpeR");
        let (ok, text, log) = r.install();
        assert!(!ok, "{text}");
        assert!(
            text.contains("does not match") && text.contains("sha256"),
            "{text}"
        );
        r.assert_untouched(&log);
    }

    #[test]
    fn install_refuses_a_helper_of_another_size() {
        let r = FakeRepo::new(None, Some("0.1.0"));
        r.serve_deb(Some(&[(X86, X86_BODY), (ARM, b"arm helper!!")]), true);
        let (ok, text, log) = r.install();
        assert!(!ok, "{text}");
        assert!(
            text.contains("does not match") && text.contains("size"),
            "{text}"
        );
        r.assert_untouched(&log);
    }

    #[test]
    fn install_refuses_a_deb_that_does_not_match_sha256sums() {
        let r = FakeRepo::new(None, Some("0.1.0"));
        r.serve_deb(Some(&[(X86, X86_BODY), (ARM, ARM_BODY)]), false);
        let (ok, text, log) = r.install();
        assert!(!ok, "{text}");
        assert!(
            text.contains("does not match the release's SHA256SUMS"),
            "{text}"
        );
        r.assert_untouched(&log);
    }

    #[test]
    fn install_stops_when_a_download_fails() {
        let r = FakeRepo::new(None, Some("0.1.0"));
        let (ok, text, log) = r.install();
        assert!(!ok, "{text}");
        assert!(text.contains("download of"), "{text}");
        assert!(text.contains("nothing was installed"), "{text}");
        r.assert_untouched(&log);
    }

    #[test]
    fn install_refuses_incomplete_pins() {
        let r = FakeRepo::new(None, Some("0.1.0"));
        r.serve_both();
        // The version matches but the aarch64 pin is gone.
        let full = pins("0.1.0");
        let cut = &full[..full.rfind("[[build]]").unwrap()];
        fs::write(r.root().join("crates/vr-remote/server-release.toml"), cut).unwrap();
        let (ok, text, log) = r.install();
        assert!(!ok, "{text}");
        assert!(
            text.contains("aarch64-unknown-linux-musl 0 times"),
            "{text}"
        );
        assert!(!log.contains("curl:"), "{log}");
        r.assert_untouched(&log);
    }

    #[test]
    fn install_without_published_helpers_stops_and_names_the_choices() {
        // Pins of an older version never stand in for this one.
        let r = FakeRepo::new(None, Some("0.0.9"));
        r.serve_both();
        let (ok, text, log) = r.install();
        assert!(!ok, "{text}");
        assert!(text.contains("no published remote helpers"), "{text}");
        assert!(
            text.contains("--build-helpers") && text.contains("--without-helpers"),
            "{text}"
        );
        assert!(!log.contains("curl:"), "{log}");
        r.assert_untouched(&log);
    }

    #[test]
    fn install_without_helpers_installs_the_app_alone() {
        let r = FakeRepo::new(None, None);
        let (ok, text, log) = r.install_with(&["--without-helpers"]);
        assert!(ok, "{text}");
        assert!(log.contains("ignore:1\n"), "{log}");
        assert!(!log.contains("curl:"), "{log}");
        assert!(!r.share(X86).exists(), "stale helper must go");
        assert!(text.contains("no published one"), "{text}");
    }

    #[test]
    fn install_build_helpers_needs_zig_and_says_so() {
        let r = FakeRepo::new(None, Some("0.1.0"));
        let (ok, text, log) = r.install_with(&["--build-helpers"]);
        assert!(!ok, "{text}");
        assert!(text.contains("needs zig and cargo-zigbuild"), "{text}");
        r.assert_untouched(&log);
        let (ok, text, _) = r.install_with(&["--build-helpers", "--without-helpers"]);
        assert!(!ok, "{text}");
        assert!(text.contains("usage:"), "{text}");
    }

    #[test]
    fn install_builds_the_helpers_when_their_sources_changed_since_the_tag() {
        // `nomanifest`: a used crate's Cargo.toml is missing, so the crate set cannot be derived.
        for (git, says) in [
            ("changed", "changed since v0.1.0"),
            ("fsonly", "changed since v0.1.0"),
            ("lockonly", "changed since v0.1.0"),
            ("notag", "may have changed since"),
            ("nomanifest", "may have changed since"),
        ] {
            let r = FakeRepo::new(None, Some("0.1.0"));
            r.serve_deb_both();
            if git == "nomanifest" {
                r.maintainer("same", true);
                fs::remove_file(r.root().join("crates/vr-fs/Cargo.toml")).unwrap();
            } else {
                r.maintainer(git, true);
            }
            let (ok, text, log) = r.install();
            assert!(ok, "{git}: {text}");
            assert!(text.contains(says), "{git}: {text}");
            assert!(log.contains("build-server:\n"), "{git}: {log}");
            assert!(
                !log.contains("curl:"),
                "{git}: release helpers not used: {log}"
            );
            // Dev hashes of the local build, not the release ones.
            assert!(log.contains("ignore:\n"), "{git}: {log}");
            assert_eq!(
                fs::read(r.share(X86)).unwrap(),
                b"built x86_64-unknown-linux-musl"
            );
        }
    }

    #[test]
    fn install_uses_the_release_helpers_when_their_sources_match_the_tag() {
        // Changes only under the crates' tests/ folders do not count (D-WS2-22).
        for git in ["same", "testsonly"] {
            let r = FakeRepo::new(None, Some("0.1.0"));
            // cargo installs a binary, as a real one does: without it the menu step warns.
            r.with_app();
            r.serve_deb_both();
            r.maintainer(git, true);
            let (ok, text, log) = r.install();
            assert!(ok, "{git}: {text}");
            assert!(!log.contains("build-server:"), "{git}: {log}");
            assert!(log.contains(&url(DEB)), "{git}: {log}");
            assert!(!text.contains("warning"), "{git}: {text}");
            assert_eq!(fs::read(r.share(X86)).unwrap(), X86_BODY);
        }
    }

    #[test]
    fn helper_drift_diffs_the_crates_derived_from_the_manifests() {
        let r = FakeRepo::new(None, Some("0.1.0"));
        r.serve_deb_both();
        r.maintainer("same", true);
        let (ok, text, log) = r.install();
        assert!(ok, "{text}");
        let diff = log
            .lines()
            .find(|l| l.starts_with("diff:"))
            .unwrap_or_else(|| panic!("no git diff ran: {log}"));
        // vr-server, then what it uses (transitively, any dependency kind), in walk order.
        assert!(
            diff.contains(
                "-- Cargo.lock Cargo.toml rust-toolchain.toml crates/vr-server crates/vr-proto \
                 crates/vr-fs crates/vr-core :(exclude)crates/vr-server/tests"
            ),
            "{diff}"
        );
        assert!(
            !diff.contains("crates/vr-ide"),
            "not used by the helper: {diff}"
        );
        for c in ["vr-server", "vr-proto", "vr-fs", "vr-core"] {
            for d in ["tests", "benches", "examples"] {
                assert!(
                    diff.contains(&format!(":(exclude)crates/{c}/{d}")),
                    "{diff}"
                );
            }
        }
    }

    #[test]
    fn install_without_zig_warns_when_the_helper_sources_changed() {
        let r = FakeRepo::new(None, Some("0.1.0"));
        r.serve_deb_both();
        r.maintainer("changed", false);
        let (ok, text, log) = r.install();
        assert!(ok, "{text}");
        assert!(
            text.contains("warning")
                && text.contains("may be older than this app")
                && text.contains("--build-helpers"),
            "{text}"
        );
        assert!(log.contains(&url(DEB)), "{log}");
        assert!(log.contains("ignore:1\n"), "{log}");
        assert_eq!(fs::read(r.share(X86)).unwrap(), X86_BODY);
        assert_eq!(fs::read(r.share(ARM)).unwrap(), ARM_BODY);
    }

    // ---- step 4: the app menu follows the new binary ----

    #[test]
    fn install_points_a_packaged_menu_entry_at_the_new_binary() {
        let r = FakeRepo::new(None, None);
        r.with_app();
        let pkg = r.packaged();
        let (ok, text, log) = r.install_with(&["--without-helpers"]);
        assert!(ok, "{text}");
        let new = r.new_bin();
        assert!(
            log.contains(&format!("install-desktop:{}\n", new.display())),
            "the new binary writes its own entry: {log}"
        );
        let entry = fs::read_to_string(r.user_entry()).unwrap();
        assert!(
            entry.contains(&format!("Exec=\"{}\" --session", new.display())),
            "{entry}"
        );
        assert!(
            text.contains(&format!("starts {}, not {}", pkg.display(), new.display())),
            "{text}"
        );
        assert!(
            text.contains("wrote "),
            "the app's own output is shown: {text}"
        );
        // The system entry is only read.
        assert!(
            fs::read_to_string(r.root().join("sysdata/applications/vr-ide.desktop"))
                .unwrap()
                .contains(&pkg.display().to_string())
        );

        // A second install finds the user entry already right and writes nothing.
        let (ok, text, log) = r.install_with(&["--without-helpers"]);
        assert!(ok, "{text}");
        assert_eq!(log.matches("install-desktop:").count(), 1, "{log}");
        assert!(text.contains("already starts"), "{text}");
    }

    #[test]
    fn install_rewrites_a_user_entry_in_the_gnome_terminal_form_of_another_binary() {
        let r = FakeRepo::new(None, None);
        r.with_app();
        let pkg = r.packaged();
        let apps = r.root().join(".local/share/applications");
        fs::create_dir_all(&apps).unwrap();
        fs::write(
            apps.join("vr-ide.desktop"),
            format!(
                "[Desktop Entry]\nExec=gnome-terminal --title=vr-ide -- \"{}\" --session\n",
                pkg.display()
            ),
        )
        .unwrap();
        let (ok, text, log) = r.install_with(&["--without-helpers"]);
        assert!(ok, "{text}");
        assert!(log.contains("install-desktop:"), "{log}");
        assert!(
            text.contains(&format!("starts {}", pkg.display())),
            "{text}"
        );
    }

    #[test]
    fn install_without_a_menu_entry_adds_none() {
        let r = FakeRepo::new(None, None);
        r.with_app();
        let (ok, text, log) = r.install_with(&["--without-helpers"]);
        assert!(ok, "{text}");
        assert!(!log.contains("install-desktop:"), "{log}");
        assert!(!r.user_entry().exists());
        assert!(text.contains("no app menu entry"), "{text}");
    }

    #[test]
    fn install_no_desktop_leaves_the_menu_alone() {
        let r = FakeRepo::new(None, None);
        r.with_app();
        r.packaged();
        let (ok, text, log) = r.install_with(&["--without-helpers", "--no-desktop"]);
        assert!(ok, "{text}");
        assert!(!log.contains("install-desktop:"), "{log}");
        assert!(!r.user_entry().exists());
        assert!(text.contains("--no-desktop"), "{text}");
    }

    #[test]
    fn install_names_running_instances_of_another_binary() {
        let r = FakeRepo::new(None, None);
        r.with_app();
        let pkg = r.packaged();
        let new = r.new_bin();
        r.running(100, "vr-ide", &pkg.display().to_string());
        r.running(101, "vr-ide", &format!("{} (deleted)", new.display()));
        r.running(102, "vr-ide", &new.display().to_string());
        r.running(103, "bash", &pkg.display().to_string());
        let (ok, text, _) = r.install_with(&["--without-helpers"]);
        assert!(ok, "{text}");
        assert!(
            text.contains(&format!("running from {} (pid 100)", pkg.display())),
            "{text}"
        );
        assert!(
            text.contains("(pid 101) still runs the build this install replaced: run IDE: Reload"),
            "a reload of the replaced build starts the new file: {text}"
        );
        assert!(!text.contains("(pid 102)"), "already the new build: {text}");
        assert!(!text.contains("(pid 103)"), "not vr-ide: {text}");
        assert!(text.contains("start it again from the app menu"), "{text}");
        assert!(
            text.contains(&format!(
                "in an older vr-ide, IDE: Reload restarts {} itself",
                pkg.display()
            )),
            "{text}"
        );

        // With the menu left alone the message names the new binary instead.
        let (ok, text, _) = r.install_with(&["--without-helpers", "--no-desktop"]);
        assert!(ok, "{text}");
        assert!(text.contains(&format!("start {}", new.display())), "{text}");
    }
}
