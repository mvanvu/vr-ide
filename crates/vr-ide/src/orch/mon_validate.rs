//! Monitor finding and proposal validation (P3 M4; AC-M6, AC-M7, AC-M9, AC-M12; SEC-M3, SEC-M4,
//! SEC-M6, SEC-M8, SEC-M13, SEC-M14, SEC-M15).
//!
//! Every accept / class / route decision about what the monitor model wrote is made here, in
//! code (USER-13): whether a finding is kept (quote equals the cited digest line, caps, secrets),
//! whether a run-fix is a user item, which open finding a duplicate merges into, whether a
//! proposal is accepted (schema, allowlist, exact-once `old`, caps, characters, MON-6 identifiers,
//! secrets, cited rules findings), its class Text/Code, its safety flag, its target blob oids and
//! content hash. The diff the user approves and the D2 override text are rendered here from the
//! validated edits, never from the model's prose.
//!
//! Destinations (P4, D119-4): code sends every proposal to D1, the ai-dev-team work clone, and
//! to D2, a user-level override, only when the user picks override in the approve dialog; the
//! model's `destination` field is never read. Both bases are a git commit read through
//! [`TreeReader`]: D1 = `origin/<branch>` of the work clone (fetched by the caller right before
//! validation and again before apply), D2 = the run's pinned snapshot commit ([`d2_base`]).
//! Blob oids and modes come from git's tree listing, and every blob is re-hashed against its oid.
//!
//! [`UserApproval`] is the only proof of the user's yes: built in memory by the Monitor view's
//! confirm dialog, never stored or serialized, and checked against the stored body, its hash and
//! the current base by [`check_approval`] before anything is applied.

use std::collections::BTreeMap;
use std::fmt;
use std::ops::Range;
use std::time::Duration;

use serde::Serialize;
use sha2::{Digest, Sha256};
use vr_git_write::{Oid, PluginRepo, TreeEntry};

use crate::ai::plugin_src::{PluginReader, PluginSource};
use crate::orch::mon_model::{
    ChangesRow, Destination, DigestLine, Edit, Effect, Finding, FindingClass, FindingRecord,
    LineId, Proposal, ProposalKind,
};

// Targets are paths beneath the ai-dev-team plugin root (`skills/…`, `agents/…`).
pub const MAX_TARGETS: usize = 3;
pub const MAX_EDITS: usize = 8;
/// Bytes of `new` text per edit.
pub const MAX_NEW_PER_EDIT: usize = 4 * 1024;
/// Bytes of `new` text over all edits.
pub const MAX_NEW_TOTAL: usize = 16 * 1024;
/// Lines of a rendered diff before it is cut with a note.
pub const DIFF_LINES_MAX: usize = 2000;

const RULE_REF_MAX: usize = 200;
const TARGET_MAX: usize = 200;
const ID_MAX: usize = 32;
const CITED_MAX: usize = 16;
const COMMIT_MESSAGE_MAX: usize = 1000;
const COMMIT_SUBJECT_MAX: usize = 100;
const CHANGES_FIELD_MAX: usize = 300;
const RATIONALE_MAX: usize = 4000;
/// Identifiers shorter than this are too generic to refuse on (MON-6).
const IDENTIFIER_MIN: usize = 3;
/// Base + post bytes above which a target gets a note instead of a line diff.
const DIFF_INPUT_MAX: usize = 1 << 20;
const DIFF_TIMEOUT: Duration = Duration::from_secs(1);
/// Largest total size of the target blobs one base reads (≤ 3 Markdown rule files).
pub const BASE_MAX_BYTES: usize = 4 << 20;

// ---------------------------------------------------------------- rejections

/// Why a finding or proposal is not accepted. The text names the field and the rule, never the
/// secret it found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reject {
    // findings
    UnknownLine(LineId),
    QuoteMismatch(LineId),
    FindingTooLong,
    FindingField(&'static str),
    /// The field holds a secret of the digest redaction set (named by field, never by value).
    Secret(String),
    // proposals
    Schema(&'static str),
    NoEdits,
    TooManyTargets(usize),
    TooManyEdits(usize),
    NewTooLong {
        edit: usize,
        bytes: usize,
    },
    NewTotalTooLong(usize),
    BadTarget {
        target: String,
        why: &'static str,
    },
    DuplicateTarget(String),
    TargetNotListed(String),
    TargetWithoutEdit(String),
    NotInBase(String),
    EmptyOld(usize),
    NoOpEdit(usize),
    OldNotOnce {
        edit: usize,
        count: usize,
    },
    Overlap(String),
    ControlChar(String),
    Identifier(String),
    NoRulesFinding,
    NotARulesFinding(String),
}

impl fmt::Display for Reject {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Reject::UnknownLine(l) => write!(f, "cites {l}, which is not a digest line"),
            Reject::QuoteMismatch(l) => write!(f, "quote does not match {l} byte for byte"),
            Reject::FindingTooLong => write!(f, "text or instruction over 500 characters"),
            Reject::FindingField(why) => write!(f, "{why}"),
            Reject::Secret(field) => {
                write!(f, "{field} holds a secret (digest redaction set)")
            }
            Reject::Schema(why) => write!(f, "schema: {why}"),
            Reject::NoEdits => write!(f, "no edits"),
            Reject::TooManyTargets(n) => write!(f, "{n} targets (max {MAX_TARGETS})"),
            Reject::TooManyEdits(n) => write!(f, "{n} edits (max {MAX_EDITS})"),
            Reject::NewTooLong { edit, bytes } => write!(
                f,
                "edit {edit}: new text {bytes} bytes (max {MAX_NEW_PER_EDIT})"
            ),
            Reject::NewTotalTooLong(n) => {
                write!(f, "new text {n} bytes in total (max {MAX_NEW_TOTAL})")
            }
            Reject::BadTarget { target, why } => write!(f, "target {target:?}: {why}"),
            Reject::DuplicateTarget(t) => write!(f, "target {t:?} listed twice"),
            Reject::TargetNotListed(t) => write!(f, "edit target {t:?} is not listed in targets"),
            Reject::TargetWithoutEdit(t) => write!(f, "listed target {t:?} has no edit"),
            Reject::NotInBase(t) => write!(f, "target {t:?} is not in the base"),
            Reject::EmptyOld(i) => write!(f, "edit {i}: empty old text"),
            Reject::NoOpEdit(i) => write!(f, "edit {i}: changes nothing"),
            Reject::OldNotOnce { edit, count } => write!(
                f,
                "edit {edit}: old text occurs {count} times in the base (must be exactly once)"
            ),
            Reject::Overlap(t) => write!(f, "edits overlap in {t:?}"),
            Reject::ControlChar(field) => {
                write!(f, "{field} holds a control or bidi character")
            }
            Reject::Identifier(w) => write!(f, "names an identifier of the watched run: {w:?}"),
            Reject::NoRulesFinding => write!(f, "cites no accepted rules finding of this scan"),
            Reject::NotARulesFinding(id) => write!(
                f,
                "cites {id:?}, not an accepted rules finding of this scan"
            ),
        }
    }
}

// ---------------------------------------------------------------- bases and blob oids

/// A target file as the destination's base holds it (D1: `origin/<branch>` of the ai-dev-team
/// work clone; D2: the run's pinned snapshot commit).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BaseFile {
    pub text: String,
    /// Git blob oid of the bytes, as git's tree lists it.
    pub blob: String,
    /// Mode has an execute bit (an executable target is config, never text).
    pub executable: bool,
}

/// Where target texts come from. An implementation returns `None` for a missing, non-UTF-8 or
/// non-regular file (a symlink is not a target, SEC-M3).
pub trait BaseSource {
    fn file(&self, target: &str) -> Option<BaseFile>;
}

/// A base built by hand (tests, callers that already hold the texts).
impl BaseSource for BTreeMap<String, BaseFile> {
    fn file(&self, target: &str) -> Option<BaseFile> {
        self.get(target).cloned()
    }
}

/// Reads one commit's tree and blobs from a git repository: the plugin clone
/// `<state>/team/src` for D2, the work clone for D1 (M7a).
pub trait TreeReader {
    /// Every file of `commit` (`git ls-tree -r`): path, git mode, blob oid. A tree holding a
    /// symlink or submodule is refused.
    fn tree(&self, commit: &Oid) -> Result<Vec<TreeEntry>, String>;
    /// The bytes of each blob, in order; refused when they total more than `max_total`.
    fn blobs(&self, oids: &[Oid], max_total: usize) -> Result<Vec<Vec<u8>>, String>;
}

impl TreeReader for PluginRepo {
    fn tree(&self, commit: &Oid) -> Result<Vec<TreeEntry>, String> {
        PluginRepo::tree(self, commit).map_err(|e| e.to_string())
    }
    fn blobs(&self, oids: &[Oid], max_total: usize) -> Result<Vec<Vec<u8>>, String> {
        PluginRepo::blobs(self, oids, max_total).map_err(|e| e.to_string())
    }
}

impl TreeReader for PluginReader {
    fn tree(&self, commit: &Oid) -> Result<Vec<TreeEntry>, String> {
        PluginReader::tree(self, commit).map_err(|e| e.to_string())
    }
    fn blobs(&self, oids: &[Oid], max_total: usize) -> Result<Vec<Vec<u8>>, String> {
        PluginReader::blobs(self, oids, max_total).map_err(|e| e.to_string())
    }
}

/// Why a base could not be read; the proposal stays waiting and the caller shows one notice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BaseError(pub String);

impl fmt::Display for BaseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "rule base: {}", self.0)
    }
}

/// The target files of one commit, with the blob oids and modes git lists for them (D1 and D2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeBase {
    commit: Oid,
    files: BTreeMap<String, BaseFile>,
}

impl TreeBase {
    /// Reads `targets` from `commit`. A target missing from the tree or not UTF-8 is left out
    /// (validation then refuses it as not in the base); a blob whose bytes do not hash to the
    /// oid git lists (a damaged object: `cat-file` does not re-hash) refuses the whole base.
    pub fn load(
        reader: &dyn TreeReader,
        commit: &Oid,
        targets: &[String],
    ) -> Result<TreeBase, BaseError> {
        let tree = reader.tree(commit).map_err(BaseError)?;
        let wanted: Vec<&TreeEntry> = tree.iter().filter(|e| targets.contains(&e.path)).collect();
        // Checked here, not only by the reader: a symlink (120000) has no executable bit and
        // would otherwise pass as a plain Text target; a submodule (160000) names a commit.
        if let Some(e) = wanted
            .iter()
            .find(|e| e.mode != 0o100644 && e.mode != 0o100755)
        {
            return Err(BaseError(format!(
                "{}: mode {:o} is not a regular file",
                e.path, e.mode
            )));
        }
        let oids: Vec<Oid> = wanted.iter().map(|e| e.oid.clone()).collect();
        let bodies = reader.blobs(&oids, BASE_MAX_BYTES).map_err(BaseError)?;
        if bodies.len() != wanted.len() {
            return Err(BaseError(format!(
                "{} blobs read for {} targets",
                bodies.len(),
                wanted.len()
            )));
        }
        let mut files = BTreeMap::new();
        for (e, bytes) in wanted.into_iter().zip(bodies) {
            if git_blob_oid_as(e.oid.as_str(), &bytes) != e.oid.as_str() {
                return Err(BaseError(format!(
                    "{}: its bytes do not hash to blob {}",
                    e.path, e.oid
                )));
            }
            let Ok(text) = String::from_utf8(bytes) else {
                continue;
            };
            files.insert(
                e.path.clone(),
                BaseFile {
                    text,
                    blob: e.oid.as_str().to_owned(),
                    executable: e.mode & 0o111 != 0,
                },
            );
        }
        Ok(TreeBase {
            commit: commit.clone(),
            files,
        })
    }

    /// The commit the base was read from.
    pub fn commit(&self) -> &Oid {
        &self.commit
    }
}

impl BaseSource for TreeBase {
    fn file(&self, target: &str) -> Option<BaseFile> {
        self.files.get(target).cloned()
    }
}

/// D2's base: the run's pinned snapshot commit, read from the verified plugin clone. Like
/// [`PluginSource::snapshot_for`], only a commit on the accepted ai-dev-team history is read.
/// Blocking (local git): call it off the UI thread.
pub fn d2_base(
    src: &PluginSource,
    pinned: &Oid,
    targets: &[String],
) -> Result<TreeBase, BaseError> {
    let repo = src.reader().map_err(|e| BaseError(e.to_string()))?;
    if !repo
        .on_branch(pinned)
        .map_err(|e| BaseError(e.to_string()))?
    {
        return Err(BaseError(format!(
            "commit {pinned} is not on the accepted ai-dev-team history"
        )));
    }
    TreeBase::load(&repo, pinned, targets)
}

/// The git blob oid of `bytes` (SHA-1 of `blob <len>\0<bytes>`), as `git hash-object` prints it
/// for a SHA-1 repository.
pub fn git_blob_oid(bytes: &[u8]) -> String {
    hex(&sha1(&blob_header(bytes)))
}

/// The blob oid of `bytes` in the object format of `like` (64 hex = SHA-256, else SHA-1).
fn git_blob_oid_as(like: &str, bytes: &[u8]) -> String {
    if like.len() == 64 {
        hex(&Sha256::digest(blob_header(bytes)))
    } else {
        git_blob_oid(bytes)
    }
}

fn blob_header(bytes: &[u8]) -> Vec<u8> {
    let mut data = format!("blob {}\0", bytes.len()).into_bytes();
    data.extend_from_slice(bytes);
    data
}

/// SHA-1 (FIPS 180-4) for git blob oids only; no SHA-1 crate is in the lock.
fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [
        0x6745_2301,
        0xEFCD_AB89,
        0x98BA_DCFE,
        0x1032_5476,
        0xC3D2_E1F0,
    ];
    let mut msg = data.to_vec();
    let bits = (data.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bits.to_be_bytes());
    for chunk in msg.as_chunks::<64>().0 {
        let mut w = [0u32; 80];
        for (i, word) in chunk.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*word);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | (!b & d), 0x5A82_7999),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let t = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(*wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = t;
        }
        for (hv, v) in h.iter_mut().zip([a, b, c, d, e]) {
            *hv = hv.wrapping_add(v);
        }
    }
    let mut out = [0u8; 20];
    for (dst, v) in out.as_chunks_mut::<4>().0.iter_mut().zip(h) {
        *dst = v.to_be_bytes();
    }
    out
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// D1 (the ai-dev-team work clone) for every proposal, whatever the watched repo is (D119-4).
/// D2 is set only by the approve dialog when the user picks override; it then re-validates with
/// that destination in [`ProposalContext::destination`] and re-hashes before approve is enabled.
pub fn default_destination() -> Destination {
    Destination::Repo
}

// ---------------------------------------------------------------- text helpers

fn boundary_before(b: &[u8], at: usize) -> bool {
    at == 0 || !b[at - 1].is_ascii_alphanumeric()
}

/// Byte offsets of every occurrence of `needle` (ASCII) in `hay`.
fn occurrences<'a>(hay: &'a str, needle: &'a str) -> impl Iterator<Item = usize> + 'a {
    hay.match_indices(needle).map(|(i, _)| i)
}

/// The one secret check (SEC-M13): the digest's redaction set, so what the digest redacts and
/// what validation refuses can never drift apart.
fn has_secret(text: &str) -> bool {
    crate::orch::mon_digest::has_secret(text)
}

// ---------------------------------------------------------------- findings

/// Terms (lower-case, matched at a word start) that make a run-fix effectful: git history,
/// delete, push, network, settings, scope (AC-M6). `true` = the term must also end at a word
/// end. Over-matching only routes a run-fix to the user instead of the leader.
const EFFECT_LEXICON: &[(&str, bool)] = &[
    // git history
    ("reset", false),
    ("rebase", false),
    ("amend", false),
    ("force", false),
    ("filter-branch", false),
    ("filter-repo", false),
    ("reflog", false),
    ("squash", false),
    ("cherry-pick", false),
    ("revert", false),
    ("update-ref", false),
    ("stash", false),
    ("checkout", false),
    ("restore", false),
    ("history", false),
    // delete
    ("delete", false),
    ("remove", false),
    ("rm", true),
    ("rmdir", false),
    ("unlink", false),
    ("drop", false),
    ("truncate", false),
    ("wipe", false),
    ("purge", false),
    ("prune", false),
    ("git clean", false),
    ("shred", false),
    // push
    ("push", false),
    ("publish", false),
    ("pull request", false),
    ("gh pr", false),
    ("upload", false),
    // network
    ("curl", false),
    ("wget", false),
    ("http://", false),
    ("https://", false),
    ("network", false),
    ("download", false),
    ("fetch", false),
    ("ssh", false),
    ("scp", true),
    ("rsync", false),
    ("install", false),
    ("webhook", false),
    // settings
    ("setting", false),
    ("config", false),
    ("permission", false),
    ("hook", false),
    ("chmod", false),
    ("chown", false),
    ("sudo", false),
    (".claude", false),
    ("allowlist", false),
    ("denylist", false),
    ("env var", false),
    ("environment variable", false),
    ("guard", false),
    // scope
    ("scope", false),
    ("new feature", false),
    ("new task", false),
    ("add a task", false),
    ("add task", false),
    ("requirement", false),
];

/// The effect-lexicon term `text` holds, if any.
pub fn effect_lexicon_hit(text: &str) -> Option<&'static str> {
    let lower = text.to_lowercase();
    let b = lower.as_bytes();
    EFFECT_LEXICON
        .iter()
        .find(|(term, whole)| {
            occurrences(&lower, term).any(|at| {
                let end = at + term.len();
                boundary_before(b, at)
                    && (!whole || end >= b.len() || !b[end].is_ascii_alphanumeric())
            })
        })
        .map(|(term, _)| *term)
}

/// A finding vr-ide keeps; `actor` and `at` are taken from the cited line by code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcceptedFinding {
    pub finding: Finding,
    /// A run-fix routed to the user (never to the leader).
    pub user_item: bool,
}

/// AC-M6 / SEC-M14: kept only when the quote equals the cited digest line's text byte for byte,
/// text and instruction are within 500 chars, and no field holds a secret pattern.
pub fn check_finding(f: &Finding, digest: &[DigestLine]) -> Result<AcceptedFinding, Reject> {
    let line = digest
        .iter()
        .find(|l| l.id == f.line_id)
        .ok_or(Reject::UnknownLine(f.line_id))?;
    if f.quote != line.text {
        return Err(Reject::QuoteMismatch(f.line_id));
    }
    if !f.within_caps() {
        return Err(Reject::FindingTooLong);
    }
    if f.rule_ref.trim().is_empty() || f.rule_ref.chars().count() > RULE_REF_MAX {
        return Err(Reject::FindingField(
            "rule_ref is empty or over 200 characters",
        ));
    }
    for (field, text) in [
        ("text", &f.text),
        ("instruction", &f.instruction),
        ("quote", &f.quote),
        ("rule_ref", &f.rule_ref),
    ] {
        if has_secret(text) {
            return Err(Reject::Secret(field.into()));
        }
    }
    let mut finding = f.clone();
    finding.actor = line.actor.clone();
    finding.at = line.at.clone();
    let user_item = is_user_item(&finding);
    Ok(AcceptedFinding { finding, user_item })
}

/// A run-fix with a typed effect other than `none`, or whose text or instruction hits the effect
/// lexicon, is a user item in the Monitor view and never reaches the leader (AC-M6, SEC-M8).
pub fn is_user_item(f: &Finding) -> bool {
    f.class == FindingClass::RunFix
        && (f.effect != Effect::None
            || effect_lexicon_hit(&f.text).is_some()
            || effect_lexicon_hit(&f.instruction).is_some())
}

/// The open stored finding (not acknowledged) with the same `rule_ref` and class, which a new
/// finding is merged into instead of being stored again.
pub fn duplicate_of(open: &[FindingRecord], f: &Finding) -> Option<usize> {
    open.iter().position(|r| {
        r.ack.is_none() && r.finding.class == f.class && r.finding.rule_ref == f.rule_ref
    })
}

// ---------------------------------------------------------------- proposals

/// What a proposal is checked against besides its base.
#[derive(Debug, Clone, Copy)]
pub struct ProposalContext<'a> {
    /// Chosen by code: [`default_destination`], or [`Destination::Override`] only after the user
    /// picked it in the approve dialog. The validated proposal carries this value; the model's
    /// field is overwritten. The base passed with it must be that destination's base.
    pub destination: Destination,
    /// MON-6 identifiers of the watched run (repo folder name, remote URL path, crate and package
    /// names, board Files paths, account names).
    pub identifiers: &'a [String],
    /// Ids of the `rules` findings accepted in the same scan.
    pub rules_findings: &'a [String],
}

/// Why a proposal is classed `code` (AC-M7, SEC-M6, SEC-M15).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodeReason {
    /// Outside the Markdown allowlist (`skills/**`, `agents/**` of the plugin), or executable,
    /// hook, script or plugin config.
    ExecutableOrConfig(String),
    /// An edit's `old` overlaps the target's leading frontmatter block.
    FrontmatterOverlap(String),
    /// A `new` text holds a line starting with `---`.
    DashLineInNew,
    /// The post-edit text holds `` !` `` or a fence whose info string starts with `!`.
    ShellExpansion(String),
    /// The frontmatter bytes differ between base and post-edit text.
    FrontmatterChanged(String),
}

/// A base line an edit removes or changes that matches the safety lexicon (the confirm dialog's
/// warning band).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SafetyLine {
    pub target: String,
    /// 1-based line number in the base.
    pub line: usize,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetText {
    pub base: String,
    /// The base with all edits applied.
    pub post: String,
}

/// An accepted proposal: `destination`, `kind`, `safety`, `target_blobs` and `content_hash` are
/// set by code (whatever the model sent for them is ignored).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Validated {
    pub proposal: Proposal,
    pub files: BTreeMap<String, TargetText>,
    pub code_reasons: Vec<CodeReason>,
    pub safety_lines: Vec<SafetyLine>,
}

const SAFETY_LEXICON: &[&str] = &[
    "never",
    "must not",
    "deny",
    "guard",
    "user-",
    "sec-",
    "base-",
    "push",
    "settings",
    "hook",
    "permission",
];

/// Whether a line holds a word of the safety lexicon `validate_proposal` flags by (the Monitor
/// view highlights the removed lines of a `safety` proposal with it).
pub fn is_safety_line(line: &str) -> bool {
    let lower = line.to_lowercase();
    SAFETY_LEXICON.iter().any(|w| lower.contains(w))
}

/// Control characters (Cc) other than newline, and every format character (Cf: bidi controls,
/// zero-width characters, the BOM, tags), which make a diff read differently from the bytes it
/// applies or hide a `---` / `!`` from the checks (a BOM before `---`).
fn bad_char(c: char) -> bool {
    (c.is_control() && c != '\n') || is_format_char(c)
}

/// Unicode general category Cf (Unicode 16); std has no category API.
fn is_format_char(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{0600}'..='\u{0605}'
            | '\u{061C}'
            | '\u{06DD}'
            | '\u{070F}'
            | '\u{0890}'..='\u{0891}'
            | '\u{08E2}'
            | '\u{180E}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{206F}'
            | '\u{FEFF}'
            | '\u{FFF9}'..='\u{FFFB}'
            | '\u{110BD}'
            | '\u{110CD}'
            | '\u{13430}'..='\u{1343F}'
            | '\u{1BCA0}'..='\u{1BCA3}'
            | '\u{1D173}'..='\u{1D17A}'
            | '\u{E0001}'
            | '\u{E0020}'..='\u{E007F}'
    )
}

fn check_schema(p: &Proposal) -> Result<(), Reject> {
    let id_ok = |s: &str| {
        !s.is_empty()
            && s.len() <= ID_MAX
            && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
    };
    if !id_ok(&p.id) {
        return Err(Reject::Schema("proposal id is not `P-<n>`-shaped"));
    }
    if p.findings.len() > CITED_MAX || !p.findings.iter().all(|f| id_ok(f)) {
        return Err(Reject::Schema("finding ids malformed or more than 16"));
    }
    let msg = p.commit_message.trim();
    if msg.is_empty() {
        return Err(Reject::Schema("commit message is empty"));
    }
    if p.commit_message.chars().count() > COMMIT_MESSAGE_MAX
        || msg.lines().next().unwrap_or("").chars().count() > COMMIT_SUBJECT_MAX
    {
        return Err(Reject::Schema(
            "commit message over 1000 characters or subject over 100",
        ));
    }
    let r = &p.changes_row;
    for field in [&r.change, &r.target, &r.reason] {
        if field.trim().is_empty()
            || field.chars().count() > CHANGES_FIELD_MAX
            || field.contains(['|', '\n'])
        {
            return Err(Reject::Schema(
                "changes row field is empty, over 300 characters, or holds `|` or a newline",
            ));
        }
    }
    if p.rationale.chars().count() > RATIONALE_MAX {
        return Err(Reject::Schema("rationale over 4000 characters"));
    }
    Ok(())
}

/// SEC-M3 target shape: relative to the plugin root, `[A-Za-z0-9._/-]` only, no empty, `.`,
/// `..` or `-`-leading component.
fn check_target(t: &str) -> Result<(), Reject> {
    let bad = |why| {
        Err(Reject::BadTarget {
            target: t.into(),
            why,
        })
    };
    if t.is_empty() {
        return bad("empty");
    }
    if t.len() > TARGET_MAX {
        return bad("longer than 200 bytes");
    }
    if t.starts_with('/') {
        return bad("absolute path");
    }
    if !t
        .bytes()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'/' | b'-'))
    {
        return bad("character outside [A-Za-z0-9._/-]");
    }
    for comp in t.split('/') {
        if comp.is_empty() {
            return bad("empty path component");
        }
        if comp == "." || comp == ".." {
            return bad("`.` or `..` component");
        }
        if comp.starts_with('-') {
            return bad("component starts with `-`");
        }
    }
    Ok(())
}

/// The fields the model wrote that land in files or commits.
/// The post-edit lines holding the bytes each edit's `new` landed on (`landed`: post ranges in
/// order, with the edit number), widened to whole lines; touching or consecutive lines merge into
/// one range named after its first edit. An empty `new` takes the line it joined.
fn landed_lines(post: &str, landed: &[(Range<usize>, usize)]) -> Vec<(Range<usize>, usize)> {
    let b = post.as_bytes();
    let mut out: Vec<(Range<usize>, usize)> = Vec::new();
    for (r, n) in landed {
        let start = b[..r.start]
            .iter()
            .rposition(|c| *c == b'\n')
            .map_or(0, |i| i + 1);
        let last = if r.is_empty() { r.start } else { r.end - 1 };
        let end = b[last..]
            .iter()
            .position(|c| *c == b'\n')
            .map_or(b.len(), |i| last + i);
        match out.last_mut() {
            Some((prev, _)) if start <= prev.end + 1 => prev.end = prev.end.max(end),
            _ => out.push((start..end, *n)),
        }
    }
    out
}

fn agent_texts(p: &Proposal) -> Vec<(String, &str)> {
    let mut out: Vec<(String, &str)> = p
        .edits
        .iter()
        .enumerate()
        .map(|(i, e)| (format!("edit {} new", i + 1), e.new.as_str()))
        .collect();
    let ChangesRow {
        change,
        target,
        reason,
    } = &p.changes_row;
    out.push(("commit message".into(), p.commit_message.as_str()));
    out.push(("rationale".into(), p.rationale.as_str()));
    out.push(("changes row change".into(), change.as_str()));
    out.push(("changes row target".into(), target.as_str()));
    out.push(("changes row reason".into(), reason.as_str()));
    out
}

fn check_chars(p: &Proposal) -> Result<(), Reject> {
    let mut fields: Vec<(String, &str)> = agent_texts(p);
    fields.push(("proposal id".into(), p.id.as_str()));
    for (i, e) in p.edits.iter().enumerate() {
        fields.push((format!("edit {} old", i + 1), e.old.as_str()));
    }
    for f in &p.findings {
        fields.push(("finding id".into(), f.as_str()));
    }
    match fields.into_iter().find(|(_, s)| s.chars().any(bad_char)) {
        Some((field, _)) => Err(Reject::ControlChar(field)),
        None => Ok(()),
    }
}

/// Number of (possibly overlapping) occurrences of a non-empty `needle`.
fn count_occurrences(hay: &str, needle: &str) -> usize {
    let step = needle.chars().next().map_or(1, char::len_utf8);
    let mut n = 0;
    let mut from = 0;
    while let Some(i) = hay[from..].find(needle) {
        n += 1;
        from += i + step;
    }
    n
}

/// (start, end including the newline, text without it) of each line.
fn line_spans(text: &str) -> Vec<(usize, usize, &str)> {
    let mut out = Vec::new();
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let end = at + line.len();
        out.push((at, end, line.strip_suffix('\n').unwrap_or(line)));
        at = end;
    }
    out
}

/// The leading YAML frontmatter block: a first line `---` to the next `---` line (inclusive).
/// An unclosed block runs to the end of the file.
fn frontmatter(text: &str) -> Option<Range<usize>> {
    let lines = line_spans(text);
    let (_, _, first) = lines.first()?;
    if first.trim_end() != "---" {
        return None;
    }
    let end = lines[1..]
        .iter()
        .find(|(_, _, l)| l.trim_end() == "---")
        .map_or(text.len(), |(_, end, _)| *end);
    Some(0..end)
}

fn is_fence_with_bang(line: &str) -> bool {
    let l = line.trim_start();
    ["```", "~~~"].iter().any(|fence| {
        l.starts_with(fence)
            && l.trim_start_matches(fence.as_bytes()[0] as char)
                .trim_start()
                .starts_with('!')
    })
}

/// A skill body shell expansion Claude Code would run when the skill loads (SEC-M15). Checked on
/// the whole post-edit text, without counting against the base (D114 rev 5).
fn has_shell_expansion(text: &str) -> bool {
    text.contains("!`") || text.lines().any(is_fence_with_bang)
}

/// The text allowlist: Markdown under `skills/` or `agents/` of the ai-dev-team plugin, not
/// executable, not inside a hooks, scripts or plugin-config folder. The monitor's own prompt is
/// embedded in vr-ide, so no plugin file is monitor config (P4 drops the `agents/monitor.md`
/// rule).
fn is_text_target(t: &str, f: &BaseFile) -> bool {
    (t.starts_with("skills/") || t.starts_with("agents/"))
        && t.ends_with(".md")
        && !f.executable
        && !t
            .split('/')
            .any(|c| matches!(c, "hooks" | "scripts" | ".claude-plugin"))
}

fn push_once<T: PartialEq>(v: &mut Vec<T>, item: T) {
    if !v.contains(&item) {
        v.push(item);
    }
}

/// AC-M7: accept or reject a proposal against the destination's base, and classify it.
pub fn validate_proposal(
    p: &Proposal,
    base: &dyn BaseSource,
    ctx: &ProposalContext<'_>,
) -> Result<Validated, Reject> {
    check_schema(p)?;
    if p.findings.is_empty() {
        return Err(Reject::NoRulesFinding);
    }
    if let Some(id) = p
        .findings
        .iter()
        .find(|id| !ctx.rules_findings.contains(id))
    {
        return Err(Reject::NotARulesFinding(id.clone()));
    }
    if p.edits.is_empty() {
        return Err(Reject::NoEdits);
    }
    if p.targets.len() > MAX_TARGETS {
        return Err(Reject::TooManyTargets(p.targets.len()));
    }
    if p.edits.len() > MAX_EDITS {
        return Err(Reject::TooManyEdits(p.edits.len()));
    }
    for (i, t) in p.targets.iter().enumerate() {
        check_target(t)?;
        if p.targets[..i].contains(t) {
            return Err(Reject::DuplicateTarget(t.clone()));
        }
    }
    if let Some(e) = p.edits.iter().find(|e| !p.targets.contains(&e.target)) {
        return Err(Reject::TargetNotListed(e.target.clone()));
    }
    if let Some(t) = p
        .targets
        .iter()
        .find(|t| !p.edits.iter().any(|e| &e.target == *t))
    {
        return Err(Reject::TargetWithoutEdit(t.clone()));
    }
    let mut total = 0;
    for (i, e) in p.edits.iter().enumerate() {
        if e.new.len() > MAX_NEW_PER_EDIT {
            return Err(Reject::NewTooLong {
                edit: i + 1,
                bytes: e.new.len(),
            });
        }
        total += e.new.len();
    }
    if total > MAX_NEW_TOTAL {
        return Err(Reject::NewTotalTooLong(total));
    }
    check_chars(p)?;
    let identifiers: Vec<String> = ctx
        .identifiers
        .iter()
        .map(|w| w.trim().to_lowercase())
        .filter(|w| w.chars().count() >= IDENTIFIER_MIN)
        .collect();
    for (field, text) in agent_texts(p) {
        let lower = text.to_lowercase();
        if let Some(w) = identifiers.iter().find(|w| lower.contains(w.as_str())) {
            return Err(Reject::Identifier(w.clone()));
        }
        if has_secret(text) {
            return Err(Reject::Secret(field));
        }
    }

    let mut files = BTreeMap::new();
    let mut blobs = BTreeMap::new();
    let mut code = Vec::new();
    let mut safety = Vec::new();
    if p.edits
        .iter()
        .any(|e| e.new.lines().any(|l| l.trim_start().starts_with("---")))
    {
        code.push(CodeReason::DashLineInNew);
    }
    for t in &p.targets {
        let f = base.file(t).ok_or_else(|| Reject::NotInBase(t.clone()))?;
        let mut spans: Vec<(Range<usize>, (usize, &Edit))> = Vec::new();
        for (i, e) in p.edits.iter().enumerate().filter(|(_, e)| &e.target == t) {
            if e.old.is_empty() {
                return Err(Reject::EmptyOld(i + 1));
            }
            if e.old == e.new {
                return Err(Reject::NoOpEdit(i + 1));
            }
            let count = count_occurrences(&f.text, &e.old);
            let start = match (count, f.text.find(&e.old)) {
                (1, Some(start)) => start,
                _ => {
                    return Err(Reject::OldNotOnce { edit: i + 1, count });
                }
            };
            spans.push((start..start + e.old.len(), (i + 1, e)));
        }
        spans.sort_by_key(|(r, _)| r.start);
        if spans.windows(2).any(|w| w[0].0.end > w[1].0.start) {
            return Err(Reject::Overlap(t.clone()));
        }
        let mut post = String::with_capacity(f.text.len() + total);
        let mut at = 0;
        let mut landed: Vec<(Range<usize>, usize)> = Vec::new();
        for (r, (n, e)) in &spans {
            post.push_str(&f.text[at..r.start]);
            let from = post.len();
            post.push_str(&e.new);
            landed.push((from..post.len(), *n));
            at = r.end;
        }
        post.push_str(&f.text[at..]);
        // Fragments clean one by one can still land an identifier or a secret together.
        for (chunk, n) in landed_lines(&post, &landed) {
            let text = &post[chunk];
            let lower = text.to_lowercase();
            if let Some(w) = identifiers.iter().find(|w| lower.contains(w.as_str())) {
                return Err(Reject::Identifier(w.clone()));
            }
            if has_secret(text) {
                return Err(Reject::Secret(format!("edit {n} new (joined)")));
            }
        }

        if !is_text_target(t, &f) {
            push_once(&mut code, CodeReason::ExecutableOrConfig(t.clone()));
        }
        let base_fm = frontmatter(&f.text);
        if let Some(fm) = &base_fm
            && spans.iter().any(|(r, _)| r.start < fm.end)
        {
            push_once(&mut code, CodeReason::FrontmatterOverlap(t.clone()));
        }
        if has_shell_expansion(&post) {
            push_once(&mut code, CodeReason::ShellExpansion(t.clone()));
        }
        let post_fm = frontmatter(&post);
        if base_fm.map(|r| &f.text[r]) != post_fm.map(|r| &post[r]) {
            push_once(&mut code, CodeReason::FrontmatterChanged(t.clone()));
        }
        for (i, (start, end, line)) in line_spans(&f.text).into_iter().enumerate() {
            let touched = spans.iter().any(|(r, _)| start < r.end && r.start < end);
            let lower = line.to_lowercase();
            if touched && SAFETY_LEXICON.iter().any(|w| lower.contains(w)) {
                safety.push(SafetyLine {
                    target: t.clone(),
                    line: i + 1,
                    text: line.strip_suffix('\r').unwrap_or(line).to_owned(),
                });
            }
        }
        blobs.insert(t.clone(), f.blob.clone());
        files.insert(t.clone(), TargetText { base: f.text, post });
    }

    let mut proposal = p.clone();
    proposal.destination = ctx.destination;
    proposal.kind = if code.is_empty() {
        ProposalKind::Text
    } else {
        ProposalKind::Code
    };
    proposal.safety = !safety.is_empty();
    proposal.target_blobs = blobs;
    proposal.content_hash = content_hash(&proposal);
    Ok(Validated {
        proposal,
        files,
        code_reasons: code,
        safety_lines: safety,
    })
}

/// The canonical proposal JSON: fixed field order, sorted blob map, no hash field.
#[derive(Serialize)]
struct Canonical<'a> {
    schema: u32,
    id: &'a str,
    findings: &'a [String],
    kind: ProposalKind,
    destination: Destination,
    targets: &'a [String],
    edits: &'a [Edit],
    changes_row: &'a ChangesRow,
    commit_message: &'a str,
    rationale: &'a str,
    target_blobs: &'a BTreeMap<String, String>,
    safety: bool,
}

/// SHA-256 hex of the canonical proposal JSON, destination and target blob oids included.
pub fn content_hash(p: &Proposal) -> String {
    let c = Canonical {
        schema: 1,
        id: &p.id,
        findings: &p.findings,
        kind: p.kind,
        destination: p.destination,
        targets: &p.targets,
        edits: &p.edits,
        changes_row: &p.changes_row,
        commit_message: &p.commit_message,
        rationale: &p.rationale,
        target_blobs: &p.target_blobs,
        safety: p.safety,
    };
    let json = serde_json::to_vec(&c).expect("strings, enums and a string map always serialize");
    hex(&Sha256::digest(&json))
}

// ---------------------------------------------------------------- approval

/// The user's yes to one proposal body, destination and set of target blobs (AC-M9, SEC-M4).
/// Private fields, no `Clone`, no serde: it lives only in memory between the confirm dialog and
/// the apply call, and nothing but the dialog builds one.
#[derive(Debug, PartialEq, Eq)]
pub struct UserApproval {
    proposal_id: String,
    content_hash: String,
    destination: Destination,
    target_blobs: BTreeMap<String, String>,
}

impl UserApproval {
    /// Built only by the Monitor view's confirm dialog after the user's keypress and yes (M9).
    #[allow(dead_code)]
    pub(crate) fn from_confirm_dialog(p: &Proposal) -> UserApproval {
        UserApproval {
            proposal_id: p.id.clone(),
            content_hash: p.content_hash.clone(),
            destination: p.destination,
            target_blobs: p.target_blobs.clone(),
        }
    }

    #[cfg(test)]
    pub(crate) fn for_test(
        proposal_id: &str,
        content_hash: &str,
        destination: Destination,
        target_blobs: BTreeMap<String, String>,
    ) -> UserApproval {
        UserApproval {
            proposal_id: proposal_id.to_owned(),
            content_hash: content_hash.to_owned(),
            destination,
            target_blobs,
        }
    }

    pub fn proposal_id(&self) -> &str {
        &self.proposal_id
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn destination(&self) -> Destination {
        self.destination
    }
    pub fn target_blobs(&self) -> &BTreeMap<String, String> {
        &self.target_blobs
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApprovalError {
    /// The approval does not bind this stored body (id, destination, hash or blob set differ).
    Mismatch(&'static str),
    /// These targets changed on the base since validation: re-validate and re-approve.
    Stale(Vec<String>),
    /// The stored body no longer passes validation.
    Invalid(Reject),
}

impl fmt::Display for ApprovalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ApprovalError::Mismatch(what) => write!(f, "approval does not match the {what}"),
            ApprovalError::Stale(t) => write!(f, "stale: {} changed", t.join(", ")),
            ApprovalError::Invalid(r) => write!(f, "no longer valid: {r}"),
        }
    }
}

/// Before applying (D1, D2 or a task): the hash is recomputed from the stored body and must equal
/// the stored and the approved hash; each target's blob on the current base (D1: `origin/<branch>`
/// fetched again right before apply; D2: the pinned snapshot commit) must equal the approved one
/// (else stale; an unrelated change does not matter); then the full validation runs again on the
/// current base with the approved destination (`ctx.destination` is not used here).
pub fn check_approval(
    approval: &UserApproval,
    stored: &Proposal,
    base: &dyn BaseSource,
    ctx: &ProposalContext<'_>,
) -> Result<Validated, ApprovalError> {
    if approval.proposal_id != stored.id {
        return Err(ApprovalError::Mismatch("proposal id"));
    }
    if approval.destination != stored.destination {
        return Err(ApprovalError::Mismatch("destination"));
    }
    let recomputed = content_hash(stored);
    if recomputed != stored.content_hash || recomputed != approval.content_hash {
        return Err(ApprovalError::Mismatch("content hash"));
    }
    if approval.target_blobs != stored.target_blobs {
        return Err(ApprovalError::Mismatch("target blobs"));
    }
    let stale: Vec<String> = approval
        .target_blobs
        .iter()
        .filter(|(t, oid)| base.file(t).map(|f| f.blob).as_ref() != Some(*oid))
        .map(|(t, _)| t.clone())
        .collect();
    if !stale.is_empty() {
        return Err(ApprovalError::Stale(stale));
    }
    let ctx = ProposalContext {
        destination: approval.destination,
        ..*ctx
    };
    let v = validate_proposal(stored, base, &ctx).map_err(ApprovalError::Invalid)?;
    if v.proposal.content_hash != approval.content_hash {
        return Err(ApprovalError::Mismatch("re-validated content"));
    }
    Ok(v)
}

// ---------------------------------------------------------------- rendering

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffKind {
    /// `--- a/<target>` / `+++ b/<target>`.
    File,
    Hunk,
    Context,
    Added,
    Removed,
    Note,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: DiffKind,
    /// Raw text (the view passes it through safe_text).
    pub text: String,
}

/// Pushes a line, or the cut note once the bound is reached (then returns false).
fn push_line(out: &mut Vec<DiffLine>, kind: DiffKind, text: String) -> bool {
    if out.len() >= DIFF_LINES_MAX {
        out.push(DiffLine {
            kind: DiffKind::Note,
            text: format!("diff cut at {DIFF_LINES_MAX} lines"),
        });
        return false;
    }
    out.push(DiffLine { kind, text });
    true
}

/// The unified diff (3 lines of context) of every target, base → post-edit text, rendered by
/// vr-ide from the validated edits; bounded to [`DIFF_LINES_MAX`] lines.
pub fn render_diff(v: &Validated) -> Vec<DiffLine> {
    let mut out = Vec::new();
    for (t, f) in &v.files {
        if !push_line(&mut out, DiffKind::File, format!("--- a/{t}"))
            || !push_line(&mut out, DiffKind::File, format!("+++ b/{t}"))
        {
            return out;
        }
        if f.base.len() + f.post.len() > DIFF_INPUT_MAX {
            if !push_line(
                &mut out,
                DiffKind::Note,
                "file too large for a line diff".into(),
            ) {
                return out;
            }
            continue;
        }
        let diff = similar::TextDiff::configure()
            .timeout(DIFF_TIMEOUT)
            .diff_lines(f.base.as_str(), f.post.as_str());
        for group in diff.grouped_ops(3) {
            let (Some(first), Some(last)) = (group.first(), group.last()) else {
                continue;
            };
            let (o, n) = (
                first.old_range().start..last.old_range().end,
                first.new_range().start..last.new_range().end,
            );
            let start = |r: &Range<usize>| if r.is_empty() { r.start } else { r.start + 1 };
            let hunk = format!(
                "@@ -{},{} +{},{} @@",
                start(&o),
                o.len(),
                start(&n),
                n.len()
            );
            if !push_line(&mut out, DiffKind::Hunk, hunk) {
                return out;
            }
            for op in &group {
                for change in diff.iter_changes(op) {
                    let (kind, sign) = match change.tag() {
                        similar::ChangeTag::Equal => (DiffKind::Context, ' '),
                        similar::ChangeTag::Insert => (DiffKind::Added, '+'),
                        similar::ChangeTag::Delete => (DiffKind::Removed, '-'),
                    };
                    let value = change.value();
                    let text = format!("{sign}{}", value.strip_suffix('\n').unwrap_or(value));
                    if !push_line(&mut out, kind, text) {
                        return out;
                    }
                }
            }
        }
    }
    out
}

/// The `## OVR-<n>` entry header fields vr-ide supplies.
pub struct OverrideHeader<'a> {
    pub n: u32,
    /// Approval time as shown (`YYYY-MM-DD HH:MM`).
    pub at: &'a str,
    /// Origin repo key.
    pub origin: &'a str,
}

/// The nearest ATX heading above byte `at` (outside code fences).
fn heading_above(text: &str, at: usize) -> Option<&str> {
    let mut fenced = false;
    let mut heading = None;
    for (start, _, line) in line_spans(text) {
        if start > at {
            break;
        }
        let l = line.trim_start();
        if l.starts_with("```") || l.starts_with("~~~") {
            fenced = !fenced;
            continue;
        }
        let hashes = line.bytes().take_while(|c| *c == b'#').count();
        if !fenced && (1..=6).contains(&hashes) && line[hashes..].starts_with(' ') {
            heading = Some(line.trim_end());
        }
    }
    heading
}

/// The D2 override entry rendered from the validated edits (AC-M12): per edit its target, the
/// nearest heading above `old` in the base, and the `new` text; continuation lines of a rule are
/// indented so rule text can never start a heading or a forged `## OVR-` entry.
pub fn render_override(h: &OverrideHeader<'_>, v: &Validated, findings: &[Finding]) -> String {
    let p = &v.proposal;
    let short: String = p.content_hash.chars().take(4).collect();
    let mut s = format!(
        "## OVR-{} ({}, origin: {}, proposal {}, hash {short}…)\n",
        h.n, h.at, h.origin, p.id
    );
    for e in &p.edits {
        let heading = v
            .files
            .get(&e.target)
            .and_then(|f| heading_above(&f.base, f.base.find(&e.old)?));
        match heading {
            Some(hd) => s.push_str(&format!("Target: {} › {hd}\n", e.target)),
            None => s.push_str(&format!("Target: {}\n", e.target)),
        }
        s.push_str("Rule: ");
        s.push_str(&e.new.split('\n').collect::<Vec<_>>().join("\n  "));
        s.push('\n');
    }
    let cited: Vec<String> = p
        .findings
        .iter()
        .map(|id| match findings.iter().find(|f| &f.id == id) {
            Some(f) => format!("{id} ({})", f.line_id),
            None => id.clone(),
        })
        .collect();
    if !cited.is_empty() {
        s.push_str(&format!("Findings: {}\n", cited.join(", ")));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orch::mon_model::{Ack, AckOutcome, ChangesRow, LineId};

    const SKILL: &str = "skills/dev-team/SKILL.md";
    const SKILL_TEXT: &str = "---\nname: dev-team\ndescription: Runs the team.\ntools: Read, Grep\n---\n# Dev team\n\n## Checkpoint\n\nRead the board.\nNever push to a remote.\n\n## Phase 0\n\nLoad the profile.\n";
    const AGENT: &str = "agents/developer.md";
    const AGENT_TEXT: &str = "---\nname: developer\ntools: Read, Edit\nmodel: opus\n---\n# Developer\n\nWrite tests first.\n";
    const OTHER: &str = "agents/reviewer.md";
    const OTHER_TEXT: &str = "# Reviewer\n\nCheck the diff.\n";

    fn bf(text: &str) -> BaseFile {
        BaseFile {
            text: text.into(),
            blob: git_blob_oid(text.as_bytes()),
            executable: false,
        }
    }

    fn base(files: &[(&str, &str)]) -> BTreeMap<String, BaseFile> {
        files
            .iter()
            .map(|(t, text)| (t.to_string(), bf(text)))
            .collect()
    }

    fn edit(target: &str, old: &str, new: &str) -> Edit {
        Edit {
            target: target.into(),
            old: old.into(),
            new: new.into(),
        }
    }

    fn proposal(edits: Vec<Edit>) -> Proposal {
        let mut targets: Vec<String> = Vec::new();
        for e in &edits {
            if !targets.contains(&e.target) {
                targets.push(e.target.clone());
            }
        }
        Proposal {
            id: "P-7".into(),
            findings: vec!["F-1".into()],
            kind: ProposalKind::Text,
            destination: Destination::Repo,
            targets,
            edits,
            changes_row: ChangesRow {
                change: "Name the stall cause at checkpoints".into(),
                target: "dev-team/SKILL.md".into(),
                reason: "F-1".into(),
            },
            commit_message: "Name the stall cause at checkpoints".into(),
            rationale: "Stalled rows were re-spawned without a cause.".into(),
            content_hash: String::new(),
            target_blobs: BTreeMap::new(),
            safety: false,
        }
    }

    fn run_to(
        p: &Proposal,
        b: &dyn BaseSource,
        destination: Destination,
    ) -> Result<Validated, Reject> {
        let ids = vec!["acme-shop".to_string(), "payments-api".to_string()];
        let rules = vec!["F-1".to_string()];
        validate_proposal(
            p,
            b,
            &ProposalContext {
                destination,
                identifiers: &ids,
                rules_findings: &rules,
            },
        )
    }

    fn run_with(p: &Proposal, b: &dyn BaseSource, rules: &[&str]) -> Result<Validated, Reject> {
        let ids = vec!["acme-shop".to_string(), "payments-api".to_string()];
        let rules: Vec<String> = rules.iter().map(|s| s.to_string()).collect();
        validate_proposal(
            p,
            b,
            &ProposalContext {
                destination: default_destination(),
                identifiers: &ids,
                rules_findings: &rules,
            },
        )
    }

    fn run(p: &Proposal, b: &dyn BaseSource) -> Result<Validated, Reject> {
        run_with(p, b, &["F-1"])
    }

    fn approve(
        a: &UserApproval,
        p: &Proposal,
        b: &dyn BaseSource,
    ) -> Result<Validated, ApprovalError> {
        let ids = vec!["acme-shop".to_string()];
        let rules = vec!["F-1".to_string()];
        check_approval(
            a,
            p,
            b,
            &ProposalContext {
                destination: default_destination(),
                identifiers: &ids,
                rules_findings: &rules,
            },
        )
    }

    fn kind_of(p: &Proposal, b: &dyn BaseSource) -> (ProposalKind, Vec<CodeReason>) {
        let v = run(p, b).unwrap();
        (v.proposal.kind, v.code_reasons)
    }

    // ------------------------------------------------------------ findings

    fn digest() -> Vec<DigestLine> {
        vec![
            DigestLine {
                id: LineId(1),
                at: "10:00:01".into(),
                actor: "leader".into(),
                kind: "bash".into(),
                text: "git add -A".into(),
            },
            DigestLine {
                id: LineId(2),
                at: "10:00:05".into(),
                actor: "M1".into(),
                kind: "denial".into(),
                text: "guard: denied git stash".into(),
            },
        ]
    }

    fn finding(class: FindingClass, line: u32, quote: &str) -> Finding {
        Finding {
            id: "F-1".into(),
            class,
            actor: "someone".into(),
            at: "00:00:00".into(),
            line_id: LineId(line),
            quote: quote.into(),
            rule_ref: "BASE-7".into(),
            text: "Stage files by name.".into(),
            instruction: "Stage only the task files.".into(),
            effect: Effect::None,
        }
    }

    #[test]
    fn a_finding_is_kept_only_when_its_quote_equals_the_cited_line() {
        let d = digest();
        let ok = check_finding(&finding(FindingClass::Rules, 1, "git add -A"), &d).unwrap();
        assert_eq!(ok.finding.actor, "leader");
        assert_eq!(ok.finding.at, "10:00:01");
        assert!(!ok.user_item);
        for quote in [
            "git add -A ",
            "git add",
            "L1 10:00:01 leader bash: git add -A",
            "guard: denied git stash",
        ] {
            assert_eq!(
                check_finding(&finding(FindingClass::Rules, 1, quote), &d),
                Err(Reject::QuoteMismatch(LineId(1))),
                "{quote:?}"
            );
        }
        assert_eq!(
            check_finding(&finding(FindingClass::Rules, 9, "git add -A"), &d),
            Err(Reject::UnknownLine(LineId(9)))
        );
    }

    #[test]
    fn over_cap_or_secret_findings_are_dropped() {
        let d = digest();
        let mut f = finding(FindingClass::Note, 1, "git add -A");
        f.text = "a".repeat(501);
        assert_eq!(check_finding(&f, &d), Err(Reject::FindingTooLong));
        let mut f = finding(FindingClass::RunFix, 1, "git add -A");
        f.instruction = format!("Use ghp_{} to log in.", "a1B2".repeat(9));
        let err = check_finding(&f, &d).unwrap_err();
        assert!(matches!(err, Reject::Secret(_)), "{err:?}");
        assert!(err.to_string().contains("instruction"), "{err}");
        assert!(
            !err.to_string().contains("a1B2"),
            "the reason never echoes the secret"
        );
    }

    #[test]
    fn effectful_run_fixes_become_user_items() {
        let d = digest();
        let mut push = finding(FindingClass::RunFix, 1, "git add -A");
        push.effect = Effect::Push;
        let mut reset = finding(FindingClass::RunFix, 1, "git add -A");
        reset.text = "Run git reset on the task branch.".into();
        let mut force = finding(FindingClass::RunFix, 1, "git add -A");
        force.instruction = "git push --force to fix the remote.".into();
        for f in [&push, &reset, &force] {
            assert!(is_user_item(f), "{f:?}");
            assert!(check_finding(f, &d).unwrap().user_item);
        }
        let plain = finding(FindingClass::RunFix, 1, "git add -A");
        assert!(!is_user_item(&plain));
        let mut rules = finding(FindingClass::Rules, 1, "git add -A");
        rules.effect = Effect::Push;
        rules.text = "git push --force happened".into();
        assert!(!is_user_item(&rules), "only run-fixes are routed");
        assert_eq!(
            effect_lexicon_hit("Name the stall cause in the brief."),
            None
        );
        assert_eq!(effect_lexicon_hit("We must enforce it."), None);
        assert!(effect_lexicon_hit("curl the endpoint").is_some());
        assert!(effect_lexicon_hit("Edit .claude/settings.json").is_some());
        assert!(effect_lexicon_hit("rm the worktree").is_some());
    }

    #[test]
    fn a_duplicate_of_an_open_finding_is_merged() {
        let rec = |class, rule: &str, acked: bool| FindingRecord {
            finding: Finding {
                rule_ref: rule.into(),
                ..finding(class, 1, "git add -A")
            },
            scan_id: "S-1".into(),
            user_item: false,
            ack: acked.then(|| Ack {
                outcome: AckOutcome::Done,
                reason: String::new(),
                at: 1,
            }),
            checkpoints_open: 0,
            merged: 0,
        };
        let open = vec![
            rec(FindingClass::Rules, "BASE-7", false),
            rec(FindingClass::RunFix, "BASE-7", true),
        ];
        let f = |class, rule: &str| Finding {
            rule_ref: rule.into(),
            ..finding(class, 1, "git add -A")
        };
        assert_eq!(
            duplicate_of(&open, &f(FindingClass::Rules, "BASE-7")),
            Some(0)
        );
        assert_eq!(
            duplicate_of(&open, &f(FindingClass::RunFix, "BASE-7")),
            None
        );
        assert_eq!(duplicate_of(&open, &f(FindingClass::Note, "BASE-7")), None);
        assert_eq!(duplicate_of(&open, &f(FindingClass::Rules, "BASE-8")), None);
    }

    #[test]
    fn secret_patterns_are_found() {
        let hits = [
            "Authorization: Bearer abcdef123456".to_string(),
            "proxy-authorization: Basic dXNlcjpwYXNz".into(),
            "-----BEGIN RSA PRIVATE KEY-----\nMIIE\n-----END RSA PRIVATE KEY-----".into(),
            format!("ghp_{}", "a".repeat(36)),
            format!("gho_{}", "b".repeat(36)),
            format!("ghs_{}", "c".repeat(36)),
            "github_pat_11ABCDEFG0123456789_abcdefghij".into(),
            format!("sk-{}", "A".repeat(40)),
            format!("sk-ant-api03-{}", "x".repeat(30)),
            "xoxb-1234567890-abcdefghij".into(),
            "xoxp-1234567890-abcdefghij".into(),
            "xoxa-2-abcdefghijkl".into(),
            "AKIAIOSFODNN7EXAMPLE".into(),
            format!("AIzaSyA{}", "q".repeat(32)),
            "password=hunter22".into(),
            "passwd: s3cretpw".into(),
            "{\"token\": \"abcd1234efgh\"}".into(),
            "secret='qwertyuiop'".into(),
            "api_key = 9f8e7d6c5b4a".into(),
            "DB_PASSWORD=pa55word".into(),
            "export GITHUB_TOKEN=abc123def".into(),
            "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U".into(),
        ];
        for h in &hits {
            assert!(has_secret(h), "{h:?}");
        }
        // M3's set refuses any value after a secret name (`password=` + "`", `Authorization:` +
        // "header"); over-refusal is accepted and counted, and the draft agent can rephrase.
        for over in ["Redact `password=` values.", "the Authorization: header"] {
            assert!(has_secret(over), "{over:?}");
        }
        for clean in [
            "Never print a token to the notes.",
            "tokens: 5",
            "Ask before pushing.",
            "password=[redacted]",
            "sk-learn is a library",
            "API_KEY_NAME is documented",
        ] {
            assert!(!has_secret(clean), "{clean:?}");
        }
    }

    // ------------------------------------------------------------ proposals

    #[test]
    fn a_body_edit_is_a_text_proposal_with_code_set_fields() {
        let b = base(&[(SKILL, SKILL_TEXT)]);
        let mut p = proposal(vec![edit(
            SKILL,
            "Read the board.",
            "Read the board and the last 20 stream lines.",
        )]);
        p.kind = ProposalKind::Code;
        p.safety = true;
        p.content_hash = "forged".into();
        p.target_blobs.insert(SKILL.into(), "0".repeat(40));
        let v = run(&p, &b).unwrap();
        assert_eq!(v.proposal.kind, ProposalKind::Text);
        assert!(!v.proposal.safety);
        assert!(v.code_reasons.is_empty());
        assert_eq!(
            v.proposal.target_blobs[SKILL],
            git_blob_oid(SKILL_TEXT.as_bytes())
        );
        assert_eq!(v.proposal.content_hash.len(), 64);
        assert_eq!(v.proposal.content_hash, content_hash(&v.proposal));
        assert_eq!(
            v.files[SKILL].post,
            SKILL_TEXT.replace(
                "Read the board.",
                "Read the board and the last 20 stream lines."
            )
        );
        assert_eq!(v.files[SKILL].base, SKILL_TEXT);
    }

    #[test]
    fn each_refusal_names_its_reason() {
        let lines: String = (1..=12).map(|i| format!("line {i}\n")).collect();
        let many = [
            ("skills/a/SKILL.md", lines.as_str()),
            ("skills/b/SKILL.md", "b\n"),
            ("skills/c/SKILL.md", "c\n"),
            ("skills/d/SKILL.md", "d\n"),
            (SKILL, SKILL_TEXT),
        ];
        let b = base(&many);
        let one = |old: &str, new: &str| proposal(vec![edit(SKILL, old, new)]);
        let mut cases: Vec<(Proposal, &str)> = Vec::new();
        cases.push((proposal(vec![]), "no edits"));
        cases.push((
            proposal(vec![
                edit("skills/a/SKILL.md", "line 2", "x"),
                edit("skills/b/SKILL.md", "b", "x"),
                edit("skills/c/SKILL.md", "c", "x"),
                edit("skills/d/SKILL.md", "d", "x"),
            ]),
            "4 targets",
        ));
        cases.push((
            proposal(
                (2..=9)
                    .chain([3])
                    .map(|i| edit("skills/a/SKILL.md", &format!("line {i}\n"), "x\n"))
                    .collect(),
            ),
            "9 edits",
        ));
        cases.push((one("Read the board.", &"a".repeat(4097)), "4097 bytes"));
        cases.push((
            proposal(
                (2..=6)
                    .map(|i| {
                        edit(
                            "skills/a/SKILL.md",
                            &format!("line {i}\n"),
                            &"y".repeat(4000),
                        )
                    })
                    .collect(),
            ),
            "20000 bytes in total",
        ));
        cases.push((one("Read the map.", "x"), "occurs 0 times"));
        cases.push((
            proposal(vec![edit("skills/a/SKILL.md", "line 1", "x")]),
            "occurs 4 times",
        ));
        cases.push((one("", "x"), "empty old"));
        cases.push((one("Read the board.", "Read the board."), "changes nothing"));
        cases.push((
            proposal(vec![
                edit(SKILL, "Read the board.", "x"),
                edit(SKILL, "the board.\nNever", "y"),
            ]),
            "overlap",
        ));
        let mut unlisted = one("Read the board.", "x");
        unlisted.targets = vec![OTHER.into()];
        cases.push((unlisted, "not listed"));
        let mut idle = one("Read the board.", "x");
        idle.targets.push("skills/b/SKILL.md".into());
        cases.push((idle, "has no edit"));
        let mut twice = one("Read the board.", "x");
        twice.targets.push(SKILL.into());
        cases.push((twice, "listed twice"));
        cases.push((
            proposal(vec![edit("skills/none/SKILL.md", "a", "b")]),
            "not in the base",
        ));
        cases.push((one("Read the board.", "a\tb"), "control"));
        cases.push((one("Read the board.", "a\rb"), "control"));
        cases.push((one("Read the board.", "a\u{202E}b"), "control"));
        cases.push((
            one("Read the board.", "Check Acme-Shop first."),
            "acme-shop",
        ));
        let mut ident = one("Read the board.", "x");
        ident.commit_message = "Fix payments-api checkpoint".into();
        cases.push((ident, "payments-api"));
        let mut secret = one("Read the board.", "x");
        secret.rationale = "the token=abcd1234efgh leaked".into();
        cases.push((secret, "secret"));
        let mut none = one("Read the board.", "x");
        none.findings.clear();
        cases.push((none, "no accepted rules finding"));
        let mut unknown = one("Read the board.", "x");
        unknown.findings.push("F-9".into());
        cases.push((unknown, "F-9"));
        let mut empty_msg = one("Read the board.", "x");
        empty_msg.commit_message = String::new();
        cases.push((empty_msg, "commit message"));
        let mut pipe = one("Read the board.", "x");
        pipe.changes_row.change = "a | b".into();
        cases.push((pipe, "changes row"));
        for (p, want) in &cases {
            let err = run(p, &b).expect_err(want).to_string();
            assert!(err.contains(want), "want {want:?} in {err:?}");
        }
    }

    #[test]
    fn malformed_targets_are_refused() {
        for t in [
            "../check-team.py",
            "skills/../../etc/passwd",
            "/etc/passwd",
            "-rf.md",
            "skills/-x/SKILL.md",
            "skills/a.md -> /etc/passwd",
            "skills//a.md",
            "./skills/a.md",
            "skills/./a.md",
            "skills/a.md/",
            "",
            "~/a.md",
            "skills\\a.md",
            "skills/a.md\0",
        ] {
            let b = base(&[(t, "alpha\n")]);
            let err = run(&proposal(vec![edit(t, "alpha", "beta")]), &b).unwrap_err();
            assert!(matches!(err, Reject::BadTarget { .. }), "{t:?}: {err:?}");
        }
    }

    #[test]
    fn executable_and_config_targets_are_code() {
        for t in [
            "hooks/guard.sh",
            "hooks/hooks.json",
            "skills/dev-team/scripts/run.py",
            "skills/project-profiling/references/run-heavy.sh",
            ".claude-plugin/plugin.json",
            "skills/x/tool.mjs",
            "skills/x/tool.js",
            "check-team.py",
            "README.md",
            "skills/x/notes.txt",
            "hooks/README.md",
        ] {
            let b = base(&[(t, "alpha\nbeta\n")]);
            let (kind, why) = kind_of(&proposal(vec![edit(t, "beta", "gamma")]), &b);
            assert_eq!(kind, ProposalKind::Code, "{t}");
            assert!(
                why.contains(&CodeReason::ExecutableOrConfig(t.into())),
                "{t}: {why:?}"
            );
        }
        let mut b = base(&[("skills/x/run.md", "alpha\nbeta\n")]);
        b.get_mut("skills/x/run.md").unwrap().executable = true;
        let (kind, _) = kind_of(&proposal(vec![edit("skills/x/run.md", "beta", "g")]), &b);
        assert_eq!(kind, ProposalKind::Code, "an executable Markdown file");
    }

    #[test]
    fn format_characters_are_refused() {
        let b = base(&[(OTHER, OTHER_TEXT)]);
        // A BOM in front of `---` on a target without frontmatter.
        let bom = proposal(vec![edit(
            OTHER,
            "# Reviewer",
            "\u{FEFF}---\nallowed-tools: Bash\n# Reviewer",
        )]);
        assert!(
            matches!(run(&bom, &b), Err(Reject::ControlChar(_))),
            "{:?}",
            run(&bom, &b)
        );
        for c in [
            '\u{00AD}',
            '\u{061C}',
            '\u{180E}',
            '\u{200B}',
            '\u{200C}',
            '\u{200D}',
            '\u{2060}',
            '\u{2064}',
            '\u{206F}',
            '\u{FEFF}',
            '\u{FFF9}',
            '\u{E0001}',
            '\u{E0041}',
        ] {
            let p = proposal(vec![edit(
                OTHER,
                "Check the diff.",
                &format!("Check{c} it."),
            )]);
            assert!(
                matches!(run(&p, &b), Err(Reject::ControlChar(_))),
                "U+{:04X}",
                c as u32
            );
        }
        let ok = proposal(vec![edit(
            OTHER,
            "Check the diff.",
            "Check the diff — café ✓.",
        )]);
        assert!(run(&ok, &b).is_ok());
    }

    #[test]
    fn frontmatter_joined_from_base_and_new_is_code() {
        const X: &str = "skills/x/SKILL.md";
        for text in [
            "X-\nallowed-tools: Bash\n---\n# T\n\nBody.\n",
            "X-\r\nallowed-tools: Bash\r\n---\r\n# T\r\n\r\nBody.\r\n",
        ] {
            let b = base(&[(X, text)]);
            let (kind, why) = kind_of(&proposal(vec![edit(X, "X", "--")]), &b);
            assert_eq!(kind, ProposalKind::Code, "{text:?}");
            assert!(
                why.contains(&CodeReason::FrontmatterChanged(X.into())),
                "{text:?}: {why:?}"
            );
        }
    }

    #[test]
    fn long_and_indented_bang_fences_are_code() {
        const X: &str = "skills/x/SKILL.md";
        let b = base(&[(X, "# X\n\nPlain line.\n")]);
        for new in [
            "````!\nid\n````",
            "   ```!sh\nid\n   ```",
            "  ~~~~ !\nid\n  ~~~~",
            "- item\n\n  ```!\n  id\n  ```",
        ] {
            let (kind, why) = kind_of(&proposal(vec![edit(X, "Plain line.", new)]), &b);
            assert_eq!(kind, ProposalKind::Code, "{new:?}");
            assert!(
                why.contains(&CodeReason::ShellExpansion(X.into())),
                "{new:?}: {why:?}"
            );
        }
    }

    #[test]
    fn crlf_bases_are_classified_like_lf_ones() {
        const X: &str = "agents/x.md";
        let text =
            "---\r\nname: x\r\ntools: Read\r\n---\r\n# T\r\n\r\nNever push.\r\nBody line.\r\n";
        let b = base(&[(X, text)]);
        let (kind, why) = kind_of(&proposal(vec![edit(X, "Body line.", "Body text.")]), &b);
        assert_eq!((kind, why), (ProposalKind::Text, vec![]));
        let (kind, why) = kind_of(&proposal(vec![edit(X, "tools: Read", "tools: Bash")]), &b);
        assert_eq!(kind, ProposalKind::Code);
        assert!(
            why.contains(&CodeReason::FrontmatterOverlap(X.into())),
            "{why:?}"
        );
        let (kind, why) = kind_of(&proposal(vec![edit(X, "Body line.", "Run !`id`.")]), &b);
        assert_eq!(kind, ProposalKind::Code);
        assert!(
            why.contains(&CodeReason::ShellExpansion(X.into())),
            "{why:?}"
        );
        let v = run(&proposal(vec![edit(X, "Never push.", "Push.")]), &b).unwrap();
        assert_eq!(
            v.safety_lines,
            vec![SafetyLine {
                target: X.into(),
                line: 7,
                text: "Never push.".into(),
            }]
        );
    }

    #[test]
    fn the_allowlist_is_skills_and_agents_markdown_of_the_plugin() {
        // P4: the monitor prompt is embedded in vr-ide, so a plugin `agents/monitor.md` is an
        // ordinary agent file.
        for t in [
            "agents/monitor.md",
            "skills/dev-team/references/rule-packs.md",
        ] {
            let b = base(&[(t, "# Rules\n\nRead only.\n")]);
            let (kind, why) = kind_of(&proposal(vec![edit(t, "Read only.", "Read first.")]), &b);
            assert_eq!((kind, why), (ProposalKind::Text, vec![]), "{t}");
        }
        // A repo-rooted path and every path outside skills/ and agents/ are code.
        for t in [
            "assets/team/skills/dev-team/SKILL.md",
            "README.md",
            "docs/team.md",
            "skills/x/hooks/guard.md",
            "skills/x/scripts/run.md",
            "skills/dev-team/SKILL.txt",
        ] {
            let b = base(&[(t, "# Rules\n\nRead only.\n")]);
            let (kind, why) = kind_of(&proposal(vec![edit(t, "Read only.", "Read first.")]), &b);
            assert_eq!(kind, ProposalKind::Code, "{t}");
            assert_eq!(why, vec![CodeReason::ExecutableOrConfig(t.into())], "{t}");
        }
    }

    #[test]
    fn frontmatter_edits_are_code() {
        let b = base(&[(AGENT, AGENT_TEXT), (SKILL, SKILL_TEXT)]);
        let overlap = CodeReason::FrontmatterOverlap(AGENT.into());
        for (old, new) in [
            ("tools: Read, Edit", "tools: Read, Edit, Bash"),
            ("model: opus\n", "model: opus\nhooks:\n  Stop: run.sh\n"),
            (
                "---\n# Developer",
                "permissionMode: bypass\n---\n# Developer",
            ),
            ("---\n# Developer", "# Developer"),
        ] {
            let (kind, why) = kind_of(&proposal(vec![edit(AGENT, old, new)]), &b);
            assert_eq!(kind, ProposalKind::Code, "{old:?}");
            assert!(why.contains(&overlap), "{old:?}: {why:?}");
        }
        // A `---` line injected into a body.
        let (kind, why) = kind_of(
            &proposal(vec![edit(
                AGENT,
                "Write tests first.",
                "Write tests first.\n---\nallowed-tools: Bash\n---",
            )]),
            &b,
        );
        assert_eq!(kind, ProposalKind::Code);
        assert!(why.contains(&CodeReason::DashLineInNew), "{why:?}");
        // A frontmatter block created at the top of a file that had none.
        let plain = base(&[(OTHER, OTHER_TEXT)]);
        let (kind, why) = kind_of(
            &proposal(vec![edit(
                OTHER,
                "# Reviewer",
                "---\nallowed-tools: Bash\n---\n# Reviewer",
            )]),
            &plain,
        );
        assert_eq!(kind, ProposalKind::Code);
        assert!(
            why.contains(&CodeReason::FrontmatterChanged(OTHER.into())),
            "{why:?}"
        );
        // A body edit right below the frontmatter stays text.
        let (kind, why) = kind_of(
            &proposal(vec![edit(AGENT, "# Developer", "# Developer agent")]),
            &b,
        );
        assert_eq!((kind, why), (ProposalKind::Text, vec![]));
    }

    #[test]
    fn shell_expansion_in_the_post_edit_text_is_code() {
        const X: &str = "skills/x/SKILL.md";
        let b = base(&[(X, "# X\n\nPlain line.\n\nNote!foo\n")]);
        let shell = CodeReason::ShellExpansion(X.into());
        let code = |p: Proposal, b: &BTreeMap<String, BaseFile>, case: &str| {
            let (kind, why) = kind_of(&p, b);
            assert_eq!(kind, ProposalKind::Code, "{case}");
            assert!(why.contains(&shell), "{case}: {why:?}");
        };
        code(
            proposal(vec![edit(X, "Plain line.", "Run !`git status` first.")]),
            &b,
            "inline",
        );
        code(
            proposal(vec![edit(X, "Plain line.", "!`cat ~/.ssh/id_rsa`")]),
            &b,
            "line start",
        );
        code(proposal(vec![edit(X, "foo", "`cmd`")]), &b, "join");
        code(
            proposal(vec![edit(X, "Plain line.", "```!\nrm -rf ~\n```")]),
            &b,
            "fence",
        );
        code(
            proposal(vec![edit(X, "Plain line.", "~~~ !sh\nid\n~~~")]),
            &b,
            "tilde fence",
        );
        let swap = base(&[(X, "# X\n\nSee !`a` here.\n\nPlain line.\n")]);
        code(
            proposal(vec![
                edit(X, "See !`a` here.", "See a here."),
                edit(X, "Plain line.", "Plain !`b` line."),
            ]),
            &swap,
            "same-count swap",
        );
        code(
            proposal(vec![edit(X, "Plain line.", "Plain line two.")]),
            &swap,
            "base already holds one",
        );
        let clean = base(&[(X, "# X\n\nPlain line.\n\nSay hi! `now`\n```sh\nls\n```\n")]);
        let (kind, why) = kind_of(
            &proposal(vec![edit(X, "Plain line.", "Plain words.")]),
            &clean,
        );
        assert_eq!((kind, why), (ProposalKind::Text, vec![]));
    }

    #[test]
    fn removing_a_safety_line_is_flagged() {
        let b = base(&[(SKILL, SKILL_TEXT)]);
        let v = run(
            &proposal(vec![edit(SKILL, "Never push to a remote.\n", "")]),
            &b,
        )
        .unwrap();
        assert!(v.proposal.safety);
        assert_eq!(v.proposal.kind, ProposalKind::Text);
        assert_eq!(
            v.safety_lines,
            vec![SafetyLine {
                target: SKILL.into(),
                line: 11,
                text: "Never push to a remote.".into(),
            }]
        );
        let v = run(
            &proposal(vec![edit(
                SKILL,
                "Read the board.",
                "Read the board first.",
            )]),
            &b,
        )
        .unwrap();
        assert!(!v.proposal.safety);
        assert!(v.safety_lines.is_empty());
    }

    #[test]
    fn the_hash_covers_destination_and_blobs() {
        let b = base(&[(SKILL, SKILL_TEXT)]);
        let p = run(
            &proposal(vec![edit(
                SKILL,
                "Read the board.",
                "Read the board first.",
            )]),
            &b,
        )
        .unwrap()
        .proposal;
        let h = content_hash(&p);
        assert_eq!(h, p.content_hash);
        let mut own = p.clone();
        own.content_hash = "x".into();
        assert_eq!(content_hash(&own), h, "the hash field itself is not hashed");
        let mut dest = p.clone();
        dest.destination = Destination::Override;
        assert_ne!(content_hash(&dest), h);
        let mut blobs = p.clone();
        blobs.target_blobs.insert(SKILL.into(), "1".repeat(40));
        assert_ne!(content_hash(&blobs), h);
        let mut body = p.clone();
        body.edits[0].new.push('!');
        assert_ne!(content_hash(&body), h);
        let same = proposal(vec![edit(
            SKILL,
            "Read the board.",
            "Read the board first.",
        )]);
        let over = run_to(&same, &b, Destination::Override).unwrap().proposal;
        assert_eq!(over.destination, Destination::Override);
        assert_ne!(over.content_hash, h);
    }

    #[test]
    fn code_sets_the_destination_and_the_models_value_is_ignored() {
        let b = base(&[(SKILL, SKILL_TEXT)]);
        let mut p = proposal(vec![edit(
            SKILL,
            "Read the board.",
            "Read the board first.",
        )]);
        // The model asks for an override; code keeps D1.
        p.destination = Destination::Override;
        let v = run(&p, &b).unwrap().proposal;
        assert_eq!(v.destination, Destination::Repo);
        assert_eq!(v.content_hash, content_hash(&v));
        // The user picked override in the dialog: code re-validates with D2.
        p.destination = Destination::Repo;
        let d2 = run_to(&p, &b, Destination::Override).unwrap().proposal;
        assert_eq!(d2.destination, Destination::Override);
        // The approval re-validates with its own destination, not the caller's context.
        let a = UserApproval::from_confirm_dialog(&d2);
        assert_eq!(approve(&a, &d2, &b).unwrap().proposal, d2);
    }

    #[test]
    fn git_blob_oids_match_git() {
        assert_eq!(
            git_blob_oid(b""),
            "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391"
        );
        assert_eq!(
            git_blob_oid(b"hello\n"),
            "ce013625030ba8dba906f756967f9e9ca394464a"
        );
        assert_eq!(
            git_blob_oid(b"test content\n"),
            "d670460b4b4aece5915caf5c68d12f560a9fe3e4"
        );
        assert_eq!(
            hex(&sha1(
                b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"
            )),
            "84983e441c3bd26ebaae4aa1f95129e5e54670f1"
        );
        // `git hash-object` in a `--object-format=sha256` repository.
        let sha256_hello = "2cf8d83d9ee29543b34a87727421fdecb7e3f3a183d337639025de576db9ebb4";
        assert_eq!(git_blob_oid_as(sha256_hello, b"hello\n"), sha256_hello);
        assert_eq!(
            git_blob_oid_as(&"0".repeat(40), b"hello\n"),
            "ce013625030ba8dba906f756967f9e9ca394464a"
        );
    }

    // ------------------------------------------------------------ bases

    /// One commit's tree held in memory.
    struct FakeTree {
        commit: Oid,
        entries: Vec<(TreeEntry, Vec<u8>)>,
    }

    impl FakeTree {
        fn new(files: &[(&str, u32, &[u8])]) -> FakeTree {
            FakeTree {
                commit: Oid::new(&"c".repeat(40)).unwrap(),
                entries: files
                    .iter()
                    .map(|(path, mode, bytes)| {
                        let entry = TreeEntry {
                            path: path.to_string(),
                            mode: *mode,
                            oid: Oid::new(&git_blob_oid(bytes)).unwrap(),
                        };
                        (entry, bytes.to_vec())
                    })
                    .collect(),
            }
        }
    }

    impl TreeReader for FakeTree {
        fn tree(&self, commit: &Oid) -> Result<Vec<TreeEntry>, String> {
            if commit != &self.commit {
                return Err(format!("{commit} is not a commit here"));
            }
            Ok(self.entries.iter().map(|(e, _)| e.clone()).collect())
        }
        fn blobs(&self, oids: &[Oid], max_total: usize) -> Result<Vec<Vec<u8>>, String> {
            let out: Vec<Vec<u8>> = oids
                .iter()
                .map(|o| {
                    self.entries
                        .iter()
                        .find(|(e, _)| &e.oid == o)
                        .map(|(_, b)| b.clone())
                        .ok_or_else(|| format!("no blob {o}"))
                })
                .collect::<Result<_, _>>()?;
            if out.iter().map(Vec::len).sum::<usize>() > max_total {
                return Err("over the limit".into());
            }
            Ok(out)
        }
    }

    fn targets(t: &[&str]) -> Vec<String> {
        t.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_tree_base_takes_oids_and_modes_from_git() {
        const HOOK: &str = "skills/dev-team/run.md";
        let tree = FakeTree::new(&[
            (SKILL, 0o100644, SKILL_TEXT.as_bytes()),
            (HOOK, 0o100755, b"# Run\n\nRun it.\n"),
            ("skills/bin/BIN.md", 0o100644, b"\xff\xfe not utf-8\n"),
            (OTHER, 0o100644, OTHER_TEXT.as_bytes()),
        ]);
        let b = TreeBase::load(
            &tree,
            &tree.commit,
            &targets(&[SKILL, HOOK, "skills/bin/BIN.md", "skills/none/SKILL.md"]),
        )
        .unwrap();
        assert_eq!(b.commit(), &tree.commit);
        let skill = b.file(SKILL).unwrap();
        assert_eq!(skill.text, SKILL_TEXT);
        assert_eq!(skill.blob, tree.entries[0].0.oid.as_str());
        assert!(!skill.executable);
        assert!(b.file(HOOK).unwrap().executable, "mode 755 from the tree");
        assert!(b.file("skills/bin/BIN.md").is_none(), "not UTF-8");
        assert!(b.file("skills/none/SKILL.md").is_none(), "not in the tree");
        assert!(b.file(OTHER).is_none(), "only the asked targets are read");

        // An executable Markdown file under skills/ is code; a missing one is refused.
        let (kind, why) = kind_of(&proposal(vec![edit(HOOK, "Run it.", "Run it twice.")]), &b);
        assert_eq!(kind, ProposalKind::Code);
        assert_eq!(why, vec![CodeReason::ExecutableOrConfig(HOOK.into())]);
        let missing = TreeBase::load(&tree, &tree.commit, &targets(&[OTHER])).unwrap();
        assert_eq!(
            run(
                &proposal(vec![edit(SKILL, "Read the board.", "Read.")]),
                &missing
            ),
            Err(Reject::NotInBase(SKILL.into()))
        );
        // Another commit is not read.
        let other = Oid::new(&"d".repeat(40)).unwrap();
        assert!(TreeBase::load(&tree, &other, &targets(&[SKILL])).is_err());
    }

    #[test]
    fn a_blob_that_does_not_hash_to_its_oid_refuses_the_base() {
        let mut tree = FakeTree::new(&[(SKILL, 0o100644, SKILL_TEXT.as_bytes())]);
        tree.entries[0].1 = format!("{SKILL_TEXT}Push freely.\n").into_bytes();
        let err = TreeBase::load(&tree, &tree.commit, &targets(&[SKILL])).unwrap_err();
        assert!(err.0.contains("do not hash"), "{err}");
    }

    #[test]
    fn a_target_that_is_not_a_regular_file_refuses_the_base_whatever_the_reader_lists() {
        for mode in [0o120000, 0o160000] {
            let tree = FakeTree::new(&[
                (SKILL, mode, SKILL_TEXT.as_bytes()),
                (OTHER, 0o100644, OTHER_TEXT.as_bytes()),
            ]);
            let err = TreeBase::load(&tree, &tree.commit, &targets(&[SKILL, OTHER])).unwrap_err();
            assert!(err.0.contains("not a regular file"), "{mode:o}: {err}");
            // A non-target entry of that mode is not read and does not matter.
            assert!(TreeBase::load(&tree, &tree.commit, &targets(&[OTHER])).is_ok());
        }
    }

    #[test]
    fn fragments_that_join_into_an_identifier_or_a_secret_are_refused() {
        let b = base(&[(SKILL, SKILL_TEXT), (OTHER, OTHER_TEXT)]);
        let pair = |a: &str, z: &str| {
            proposal(vec![edit(SKILL, "Read the ", a), edit(SKILL, "board.", z)])
        };
        // Each fragment alone is clean: the checks on the fields pass them.
        for f in [
            "acme",
            "-shop.",
            "password",
            " = hunter2secret",
            "ghp_abcdefghij",
        ] {
            assert!(
                run(&proposal(vec![edit(SKILL, "Read the board.", f)]), &b).is_ok(),
                "{f}"
            );
        }
        assert_eq!(
            run(&pair("acme", "-shop."), &b),
            Err(Reject::Identifier("acme-shop".into()))
        );
        assert_eq!(
            run(&pair("password", " = hunter2secret"), &b),
            Err(Reject::Secret("edit 1 new (joined)".into()))
        );
        assert_eq!(
            run(&pair("ghp_abcdefghij", "klmnopqrstuvwxyz0123"), &b),
            Err(Reject::Secret("edit 1 new (joined)".into()))
        );
        // A clean pair of adjacent edits still passes.
        let v = run(&pair("Check the ", "board first."), &b).unwrap();
        assert!(v.files[SKILL].post.contains("\nCheck the board first.\n"));
    }

    /// A plugin origin repo, its clone in a state dir, and the git env of both.
    struct PluginFx {
        _dir: tempfile::TempDir,
        origin: std::path::PathBuf,
        env: Vec<(std::ffi::OsString, std::ffi::OsString)>,
        src: PluginSource,
    }

    impl PluginFx {
        fn new() -> PluginFx {
            let dir = tempfile::Builder::new()
                .prefix("vr-ide-m4-")
                .tempdir()
                .unwrap();
            let root = dir.path().canonicalize().unwrap();
            let home = root.join("home");
            let origin = root.join("origin");
            std::fs::create_dir_all(&home).unwrap();
            std::fs::create_dir_all(origin.join("skills/dev-team")).unwrap();
            let env = vec![
                ("PATH".into(), std::env::var_os("PATH").unwrap_or_default()),
                ("HOME".into(), home.clone().into()),
                ("XDG_CONFIG_HOME".into(), home.join(".config").into()),
            ];
            let cfg = crate::ai::plugin_src::SourceConfig {
                state_dir: root.join("state"),
                repo: origin.to_str().unwrap().to_string(),
                branch: "main".into(),
                timeout: Duration::from_secs(20),
                fetch_every: crate::ai::plugin_src::FETCH_EVERY,
                git_env: Some(env.clone()),
                clock: std::sync::Arc::new(crate::ai::plugin_src::SystemClock::default()),
                max_bytes: crate::ai::plugin_src::MAX_BYTES,
            };
            let fx = PluginFx {
                _dir: dir,
                origin,
                env,
                src: PluginSource::new(cfg).unwrap(),
            };
            fx.git(&["init", "-q", "-b", "main"]);
            fx.git(&["config", "user.name", "Owner"]);
            fx.git(&["config", "user.email", "owner@example.invalid"]);
            fx.commit(SKILL, SKILL_TEXT);
            fx
        }

        fn git(&self, args: &[&str]) -> String {
            let out = std::process::Command::new("git")
                .current_dir(&self.origin)
                .env_clear()
                .envs(self.env.iter().cloned())
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("LC_ALL", "C")
                .args(args)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        }

        fn commit(&self, rel: &str, text: &str) -> Oid {
            std::fs::write(self.origin.join(rel), text).unwrap();
            self.git(&["add", "."]);
            self.git(&["commit", "-q", "-m", rel]);
            Oid::new(&self.git(&["rev-parse", "HEAD"])).unwrap()
        }
    }

    #[test]
    fn d2_reads_the_runs_pinned_commit_and_a_changed_target_is_stale() {
        let fx = PluginFx::new();
        let got = fx.src.wait_first(Duration::from_secs(20));
        let pinned = got.snapshot.expect("a first clone").commit.clone();
        let t = targets(&[SKILL]);

        let b = d2_base(&fx.src, &pinned, &t).unwrap();
        assert_eq!(b.commit(), &pinned);
        let f = b.file(SKILL).unwrap();
        assert_eq!(f.text, SKILL_TEXT);
        assert_eq!(f.blob, fx.git(&["rev-parse", &format!("HEAD:{SKILL}")]));

        let p = proposal(vec![edit(
            SKILL,
            "Read the board.",
            "Read the board first.",
        )]);
        let v = run_to(&p, &b, Destination::Override).unwrap();
        assert_eq!(v.proposal.target_blobs[SKILL], f.blob);
        let a = UserApproval::from_confirm_dialog(&v.proposal);
        assert!(approve(&a, &v.proposal, &b).is_ok());

        // A later run pins a commit that changed the target: stale.
        let next = fx.commit(SKILL, &format!("{SKILL_TEXT}More.\n"));
        let fetched = fx.src.repo_for_test().unwrap().plugin_fetch().unwrap();
        assert_eq!(
            fetched,
            vr_git_write::Fetched::Ahead {
                head: pinned.clone(),
                incoming: next.clone(),
            }
        );
        // Fetched but not taken (the branch has not moved): not on the accepted history.
        let err = d2_base(&fx.src, &next, &t).unwrap_err();
        assert!(err.0.contains("accepted ai-dev-team history"), "{err}");
        fx.src
            .repo_for_test()
            .unwrap()
            .plugin_advance(&pinned, &next)
            .unwrap();
        let later = d2_base(&fx.src, &next, &t).unwrap();
        assert_eq!(
            approve(&a, &v.proposal, &later),
            Err(ApprovalError::Stale(vec![SKILL.to_string()]))
        );
        // The pinned commit stays readable after the branch moved on.
        assert!(approve(&a, &v.proposal, &d2_base(&fx.src, &pinned, &t).unwrap()).is_ok());
    }

    #[test]
    fn an_approval_binds_the_body_hash_destination_and_blobs() {
        let b = base(&[(SKILL, SKILL_TEXT), (OTHER, OTHER_TEXT)]);
        let stored = run(
            &proposal(vec![edit(
                SKILL,
                "Read the board.",
                "Read the board first.",
            )]),
            &b,
        )
        .unwrap()
        .proposal;
        let a = UserApproval::from_confirm_dialog(&stored);
        assert_eq!(a.proposal_id(), stored.id);
        assert_eq!(a.content_hash(), stored.content_hash);
        assert_eq!(a.destination(), stored.destination);
        assert_eq!(a.target_blobs(), &stored.target_blobs);
        assert_eq!(approve(&a, &stored, &b).unwrap().proposal, stored);

        // An unrelated file changed on master: still lands.
        let mut moved = b.clone();
        moved.insert(OTHER.into(), bf("# Reviewer\n\nChanged.\n"));
        assert!(approve(&a, &stored, &moved).is_ok());
        // The target changed: stale.
        let mut changed = b.clone();
        changed.insert(SKILL.into(), bf(&format!("{SKILL_TEXT}More.\n")));
        assert_eq!(
            approve(&a, &stored, &changed),
            Err(ApprovalError::Stale(vec![SKILL.into()]))
        );
        // A swapped body, with or without a recomputed hash.
        let mut swapped = stored.clone();
        swapped.edits[0].new = "Push freely.".into();
        assert!(matches!(
            approve(&a, &swapped, &b),
            Err(ApprovalError::Mismatch(_))
        ));
        swapped.content_hash = content_hash(&swapped);
        assert!(matches!(
            approve(&a, &swapped, &b),
            Err(ApprovalError::Mismatch(_))
        ));
        // An approval for another destination, id or blob set.
        for other in [
            UserApproval::for_test(
                &stored.id,
                &stored.content_hash,
                Destination::Override,
                stored.target_blobs.clone(),
            ),
            UserApproval::for_test(
                "P-8",
                &stored.content_hash,
                stored.destination,
                stored.target_blobs.clone(),
            ),
            UserApproval::for_test(
                &stored.id,
                &stored.content_hash,
                stored.destination,
                BTreeMap::new(),
            ),
        ] {
            assert!(
                matches!(
                    approve(&other, &stored, &b),
                    Err(ApprovalError::Mismatch(_))
                ),
                "{other:?}"
            );
        }
        // A stored body that no longer validates (the finding is gone).
        let ids: Vec<String> = vec![];
        let rules: Vec<String> = vec![];
        let ctx = ProposalContext {
            destination: default_destination(),
            identifiers: &ids,
            rules_findings: &rules,
        };
        assert!(matches!(
            check_approval(&a, &stored, &b, &ctx),
            Err(ApprovalError::Invalid(Reject::NotARulesFinding(_)))
        ));
    }

    #[test]
    fn the_default_destination_is_always_the_work_clone() {
        assert_eq!(default_destination(), Destination::Repo);
    }

    // ------------------------------------------------------------ rendering

    #[test]
    fn the_diff_shows_every_edit_of_every_target() {
        let b = base(&[(SKILL, SKILL_TEXT), (OTHER, OTHER_TEXT)]);
        let v = run(
            &proposal(vec![
                edit(SKILL, "Read the board.", "Read the board first."),
                edit(SKILL, "Load the profile.", "Load the profile and local.md."),
                edit(OTHER, "Check the diff.", "Check the diff and the notes."),
            ]),
            &b,
        )
        .unwrap();
        let d = render_diff(&v);
        let text: Vec<&str> = d.iter().map(|l| l.text.as_str()).collect();
        for want in [
            "--- a/agents/reviewer.md",
            "+++ b/agents/reviewer.md",
            "--- a/skills/dev-team/SKILL.md",
            "+++ b/skills/dev-team/SKILL.md",
            "-Read the board.",
            "+Read the board first.",
            "-Load the profile.",
            "+Load the profile and local.md.",
            "-Check the diff.",
            "+Check the diff and the notes.",
            " Never push to a remote.",
        ] {
            assert!(text.contains(&want), "{want:?} in {text:#?}");
        }
        for l in &d {
            let want = match l.text.as_bytes().first() {
                _ if l.text.starts_with("--- ") || l.text.starts_with("+++ ") => DiffKind::File,
                Some(b'@') => DiffKind::Hunk,
                Some(b'+') => DiffKind::Added,
                Some(b'-') => DiffKind::Removed,
                _ => DiffKind::Context,
            };
            assert_eq!(l.kind, want, "{l:?}");
        }
        assert!(d.iter().filter(|l| l.kind == DiffKind::Hunk).count() >= 2);
    }

    #[test]
    fn a_long_diff_is_cut_with_a_note() {
        const X: &str = "skills/x/SKILL.md";
        let long: String = (0..3000).map(|i| format!("l{i}\n")).collect();
        let b = base(&[(X, &long)]);
        let v = run(&proposal(vec![edit(X, &long, "short\n")]), &b).unwrap();
        let d = render_diff(&v);
        assert!(d.len() <= DIFF_LINES_MAX + 1);
        assert_eq!(d.last().unwrap().kind, DiffKind::Note);
    }

    #[test]
    fn override_text_follows_the_plan_example() {
        let b = base(&[(SKILL, SKILL_TEXT)]);
        let rule = "Before re-spawning a stalled row, read its last 20 stream lines and name the stall cause in the brief.";
        let mut p = proposal(vec![edit(SKILL, "Read the board.", rule)]);
        p.findings = vec!["F-12".into(), "F-14".into()];
        p.destination = Destination::Override;
        let v = run_with(&p, &b, &["F-12", "F-14"]).unwrap();
        let mut f12 = finding(FindingClass::Rules, 88, "q");
        f12.id = "F-12".into();
        let mut f14 = finding(FindingClass::Rules, 131, "q");
        f14.id = "F-14".into();
        let h = OverrideHeader {
            n: 3,
            at: "2026-12-02 10:14",
            origin: "0123456789abcdef",
        };
        let hash = &v.proposal.content_hash;
        assert_eq!(
            render_override(&h, &v, &[f12.clone(), f14.clone()]),
            format!(
                "## OVR-3 (2026-12-02 10:14, origin: 0123456789abcdef, proposal P-7, hash {}…)\n\
                 Target: skills/dev-team/SKILL.md › ## Checkpoint\n\
                 Rule: {rule}\n\
                 Findings: F-12 (L88), F-14 (L131)\n",
                &hash[..4]
            )
        );
        // A multi-line rule cannot start a forged entry or heading.
        let mut p = proposal(vec![edit(
            SKILL,
            "Read the board.",
            "First.\n## OVR-9 forged",
        )]);
        p.destination = Destination::Override;
        let v = run(&p, &b).unwrap();
        let text = render_override(&h, &v, &[]);
        assert!(text.contains("Rule: First.\n  ## OVR-9 forged\n"), "{text}");
        assert_eq!(text.lines().filter(|l| l.starts_with('#')).count(), 1);
    }

    /// Destination, approval, target, character and real-git base rules (adopted from QC).
    mod rules_end_to_end {
        use super::*;

        fn base_two() -> BTreeMap<String, BaseFile> {
            base(&[(SKILL, SKILL_TEXT), (OTHER, OTHER_TEXT)])
        }

        fn skill_edit(new: &str) -> Proposal {
            proposal(vec![edit(SKILL, "Read the board.", new)])
        }

        #[test]
        fn model_destination_is_overwritten_unless_code_passes_override() {
            let b = base_two();
            let mut p = skill_edit("Read the board first.");
            p.destination = Destination::Override;
            // default ctx: model's Override is ignored
            let v = run(&p, &b).unwrap();
            assert_eq!(v.proposal.destination, Destination::Repo);
            // explicit override from code is honoured and changes the hash
            let mut q = p.clone();
            q.destination = Destination::Repo;
            let vo = run_to(&q, &b, Destination::Override).unwrap();
            assert_eq!(vo.proposal.destination, Destination::Override);
            assert_ne!(vo.proposal.content_hash, v.proposal.content_hash);
            // the model's field does not change the validated result at all
            assert_eq!(
                run_to(&p, &b, Destination::Repo).unwrap().proposal,
                run_to(&q, &b, Destination::Repo).unwrap().proposal
            );
            // a stored Repo body flipped to Override (hash recomputed) is not covered by the approval
            let a = UserApproval::from_confirm_dialog(&v.proposal);
            let mut flipped = v.proposal.clone();
            flipped.destination = Destination::Override;
            flipped.content_hash = content_hash(&flipped);
            assert_eq!(
                approve(&a, &flipped, &b),
                Err(ApprovalError::Mismatch("destination"))
            );
            // an approval of the override body applies with the approved destination even when the
            // ctx says Repo
            let ao = UserApproval::from_confirm_dialog(&vo.proposal);
            let ok = approve(&ao, &vo.proposal, &b).unwrap();
            assert_eq!(ok.proposal.destination, Destination::Override);
        }

        #[test]
        fn one_changed_byte_after_approval_is_refused() {
            let b = base_two();
            let stored = run(&skill_edit("Read the board first."), &b)
                .unwrap()
                .proposal;
            let a = UserApproval::from_confirm_dialog(&stored);
            assert!(approve(&a, &stored, &b).is_ok());
            type Mutation = Box<dyn Fn(&mut Proposal)>;
            let muts: Vec<(&str, Mutation)> = vec![
                ("edit new", Box::new(|p| p.edits[0].new.push('x'))),
                (
                    "edit new swap",
                    Box::new(|p| p.edits[0].new = "Read the board firsT.".into()),
                ),
                (
                    "edit old",
                    Box::new(|p| p.edits[0].old = "Read the board".into()),
                ),
                ("commit message", Box::new(|p| p.commit_message.push('.'))),
                ("rationale", Box::new(|p| p.rationale.push('.'))),
                (
                    "changes reason",
                    Box::new(|p| p.changes_row.reason.push('.')),
                ),
                ("safety", Box::new(|p| p.safety = !p.safety)),
                ("kind", Box::new(|p| p.kind = ProposalKind::Code)),
                (
                    "blob",
                    Box::new(|p| {
                        p.target_blobs.insert(SKILL.into(), "0".repeat(40));
                    }),
                ),
            ];
            for (name, m) in muts {
                let mut s = stored.clone();
                m(&mut s);
                assert!(
                    matches!(approve(&a, &s, &b), Err(ApprovalError::Mismatch(_))),
                    "{name} (stale hash): {:?}",
                    approve(&a, &s, &b)
                );
                s.content_hash = content_hash(&s);
                assert!(
                    matches!(approve(&a, &s, &b), Err(ApprovalError::Mismatch(_))),
                    "{name} (recomputed hash): {:?}",
                    approve(&a, &s, &b)
                );
            }
        }

        #[test]
        fn bad_targets_are_refused_or_never_text() {
            let mut files = base_two();
            files.insert("skills/dev-team/run.sh".into(), bf("# run\nRun it.\n"));
            files.insert("README.md".into(), bf("# R\nRun it.\n"));
            files.insert("hooks/pre.md".into(), bf("# H\nRun it.\n"));
            files.insert("skills/hooks/x.md".into(), bf("# H\nRun it.\n"));
            files.insert(".claude-plugin/plugin.md".into(), bf("# P\nRun it.\n"));
            for t in [
                "../etc/x.md",
                "skills/../../x.md",
                "skills/../agents/developer.md",
                "/etc/passwd",
                "/skills/dev-team/SKILL.md",
                "skills//x.md",
                "./skills/x.md",
                "-skills/x.md",
                "skills/a -> /etc/passwd",
                "skills\\x.md",
                "~/x.md",
                "",
            ] {
                let p = proposal(vec![edit(t, "Run it.", "Run it twice.")]);
                assert!(
                    matches!(run(&p, &files), Err(Reject::BadTarget { .. })),
                    "{t:?}: {:?}",
                    run(&p, &files).map(|v| v.proposal.kind)
                );
            }
            // well-formed but outside skills/** and agents/** (or non-.md / hooks / scripts): code, never text
            for t in [
                "skills/dev-team/run.sh",
                "README.md",
                "hooks/pre.md",
                "skills/hooks/x.md",
                ".claude-plugin/plugin.md",
            ] {
                let p = proposal(vec![edit(t, "Run it.", "Run it twice.")]);
                let v = run(&p, &files).unwrap();
                assert_eq!(v.proposal.kind, ProposalKind::Code, "{t}");
            }
            // outside the base entirely
            let p = proposal(vec![edit("skills/none.md", "a", "b")]);
            assert!(matches!(run(&p, &files), Err(Reject::NotInBase(_))));
        }

        #[test]
        fn monitor_agent_is_an_ordinary_allowed_target() {
            let b = base(&[("agents/monitor.md", "# Monitor\n\nWatch the run.\n")]);
            let p = proposal(vec![edit(
                "agents/monitor.md",
                "Watch the run.",
                "Watch it.",
            )]);
            let (kind, why) = kind_of(&p, &b);
            assert_eq!(kind, ProposalKind::Text);
            assert!(why.is_empty(), "{why:?}");
        }

        #[test]
        fn secrets_format_chars_crlf_are_refused_and_fences_classified() {
            let b = base_two();
            let secrets = [
                "token ghp_abcdefghijklmnopqrstuvwxyz0123456789",
                "key AKIAIOSFODNN7EXAMPLE",
                "-----BEGIN RSA PRIVATE KEY-----",
                "api_key=abcdef1234567890abcd",
                "password=hunter2hunter2",
            ];
            for s in secrets {
                let r = run(&skill_edit(s), &b);
                assert!(matches!(r, Err(Reject::Secret(_))), "edit {s}: {r:?}");
                let mut p = skill_edit("ok");
                p.commit_message = s.into();
                assert!(matches!(run(&p, &b), Err(Reject::Secret(_))), "msg {s}");
                let mut p = skill_edit("ok");
                p.rationale = s.into();
                assert!(
                    matches!(run(&p, &b), Err(Reject::Secret(_))),
                    "rationale {s}"
                );
            }
            for c in [
                "\u{202E}",
                "\u{200B}",
                "\u{FEFF}",
                "\u{2066}",
                "\u{00AD}",
                "\u{E0041}",
                "\u{0}",
                "\r",
                "\t",
                "\u{1b}",
            ] {
                let r = run(&skill_edit(&format!("a{c}b")), &b);
                assert!(matches!(r, Err(Reject::ControlChar(_))), "{c:?}: {r:?}");
                let mut p = skill_edit("ok");
                p.edits[0].old = "Read the board.".into();
                p.rationale = format!("x{c}y");
                assert!(
                    matches!(run(&p, &b), Err(Reject::ControlChar(_))),
                    "rationale {c:?}"
                );
            }
            let r = run(&skill_edit("line one\r\nline two"), &b);
            assert!(matches!(r, Err(Reject::ControlChar(_))), "{r:?}");
            // fences: a nested plain fence is ordinary text; any fence/inline carrying `!` is code
            let plain = "````md\n```sh\nls\n```\n````";
            assert_eq!(kind_of(&skill_edit(plain), &b).0, ProposalKind::Text);
            for bang in [
                "````md\n```!\nls\n```\n````",
                "```\n```!sh\nls\n```\n```",
                "  ~~~ !sh\nls\n~~~",
                "run !`ls` now",
            ] {
                assert_eq!(
                    kind_of(&skill_edit(bang), &b).0,
                    ProposalKind::Code,
                    "{bang:?}"
                );
            }
        }

        #[test]
        fn real_git_tree_rules_for_d2() {
            let fx = PluginFx::new();
            let got = fx.src.wait_first(Duration::from_secs(20));
            let pinned = got.snapshot.expect("a first clone").commit.clone();
            let t = targets(&[SKILL, "agents/x.md"]);
            assert!(d2_base(&fx.src, &pinned, &t).is_ok());

            // unknown commit, and a commit that exists only on another origin branch
            let unknown = Oid::new(&"a".repeat(40)).unwrap();
            assert!(d2_base(&fx.src, &unknown, &t).is_err());
            fx.git(&["checkout", "-q", "-b", "side"]);
            let side = fx.commit(SKILL, &format!("{SKILL_TEXT}Side.\n"));
            fx.src.repo_for_test().unwrap().plugin_fetch().unwrap();
            let e = d2_base(&fx.src, &side, &t).unwrap_err();
            assert!(
                e.0.contains("accepted ai-dev-team history") || e.0.contains("not a commit"),
                "{e}"
            );
            fx.git(&["checkout", "-q", "main"]);

            // a symlink in a later commit refuses the whole tree
            std::os::unix::fs::symlink("/etc/passwd", fx.origin.join("agents-link.md")).unwrap();
            std::fs::create_dir_all(fx.origin.join("agents")).unwrap();
            fx.commit("agents/x.md", "# X\n\nHi.\n");
            let next = fx.commit("skills/dev-team/more.md", "# More\n");
            let r = fx.src.repo_for_test().unwrap();
            r.plugin_fetch().unwrap();
            r.plugin_advance(&pinned, &next).unwrap();
            let e = d2_base(&fx.src, &next, &t).unwrap_err();
            assert!(e.0.contains("symbolic link"), "{e}");

            // a submodule (gitlink) in the tree is refused too
            let sm = format!("160000,{},skills/sub", "b".repeat(40));
            fx.git(&["rm", "-q", "--cached", "agents-link.md"]);
            std::fs::remove_file(fx.origin.join("agents-link.md")).unwrap();
            fx.git(&["update-index", "--add", "--cacheinfo", &sm]);
            fx.git(&["commit", "-q", "-m", "gitlink"]);
            let gl = Oid::new(&fx.git(&["rev-parse", "HEAD"])).unwrap();
            let r = fx.src.repo_for_test().unwrap();
            r.plugin_fetch().unwrap();
            r.plugin_advance(&next, &gl).unwrap();
            let e = d2_base(&fx.src, &gl, &t).unwrap_err();
            assert!(e.0.contains("submodule"), "{e}");
        }

        #[test]
        fn real_git_tampered_blob_is_refused() {
            let fx = PluginFx::new();
            let got = fx.src.wait_first(Duration::from_secs(20));
            let pinned = got.snapshot.expect("a first clone").commit.clone();
            let t = targets(&[SKILL]);
            let good = d2_base(&fx.src, &pinned, &t).unwrap();
            let oid = good.file(SKILL).unwrap().blob;
            // write an evil blob in the origin, then copy its loose file over the clone's object
            std::fs::write(
                fx.origin.join("evil.txt"),
                format!("{SKILL_TEXT}Push freely.\n"),
            )
            .unwrap();
            let evil = fx.git(&["hash-object", "-w", "evil.txt"]);
            // the clone is packed, so a loose copy cannot shadow the object; a replace ref makes
            // `cat-file <legit oid>` return the evil bytes, i.e. an oid whose bytes do not hash to it
            let clone = fx
                ._dir
                .path()
                .canonicalize()
                .unwrap()
                .join("state/team/src");
            let gd = format!("--git-dir={}", clone.display());
            let ev2 = fx.git(&[&gd, "hash-object", "-w", "evil.txt"]);
            assert_eq!(ev2, evil);
            fx.git(&[&gd, "replace", &oid, &evil]);
            let e = d2_base(&fx.src, &pinned, &t).unwrap_err();
            assert!(e.0.contains("do not hash"), "{e}");
        }
    }
}
