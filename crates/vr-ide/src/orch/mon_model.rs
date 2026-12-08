//! Monitor model (P3, plan "Architecture" `mon_model.rs`): the types the collector, detectors,
//! digest, validation, runtime and store share. Only data and the checks every holder needs
//! (the 500-char caps of a finding, the `L<n>` line id format); acceptance and routing are
//! decided by `mon_validate` (USER-13), never by these types' callers guessing.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

/// Cap of a finding's `text` and `instruction`, in characters (AC-M6).
pub const FINDING_TEXT_MAX: usize = 500;

// ---------------------------------------------------------------- digest lines

/// A digest line id, `L<n>` (n ≥ 1): what a finding cites as its evidence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct LineId(pub u32);

impl LineId {
    /// Parses `L<n>` exactly: an upper-case `L`, then decimal digits without a sign or leading
    /// zero, n ≥ 1.
    pub fn parse(s: &str) -> Option<LineId> {
        let digits = s.strip_prefix('L')?;
        if digits.is_empty()
            || digits.starts_with('0')
            || !digits.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        digits.parse().ok().map(LineId)
    }
}

impl fmt::Display for LineId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "L{}", self.0)
    }
}

impl TryFrom<String> for LineId {
    type Error = String;
    fn try_from(s: String) -> Result<LineId, String> {
        LineId::parse(&s).ok_or_else(|| format!("invalid line id {s:?}"))
    }
}

impl From<LineId> for String {
    fn from(id: LineId) -> String {
        id.to_string()
    }
}

/// One numbered line of a digest (written by `mon_digest`, checked by `mon_validate`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DigestLine {
    pub id: LineId,
    /// Time of the event, as the digest prints it (`HH:MM:SS`).
    pub at: String,
    /// Who did it: `leader`, a row id, `vr-ide`, a file name.
    pub actor: String,
    /// What kind of event (`bash`, `tool`, `denial`, `board`, `heavy`, …).
    pub kind: String,
    /// Already sanitized and capped by the digest writer.
    pub text: String,
}

impl DigestLine {
    /// The line as the digest file holds it: `L<n> <at> <actor> <kind>: <text>`. A finding's
    /// quote is compared byte for byte with `text`.
    pub fn render(&self) -> String {
        format!(
            "{} {} {} {}: {}",
            self.id, self.at, self.actor, self.kind, self.text
        )
    }
}

/// How much a lead matters to the cadence (a `High` lead can start a scan early, AC-M4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Low,
    Medium,
    High,
}

/// A detector hit: a pointer for the monitor model, never a finding on its own (AC-M3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lead {
    /// Detector name (`guard_denial`, `stage_all`, …).
    pub detector: String,
    pub severity: Severity,
    /// The digest lines it points at.
    pub lines: Vec<LineId>,
    /// One line written by the detector (code text, no agent text).
    pub summary: String,
}

// ---------------------------------------------------------------- findings

/// Finding classes of MON §2.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FindingClass {
    RunFix,
    Rules,
    Note,
}

/// The typed effect a run-fix claims; anything but `None` makes it a user item, never a leader
/// run-fix (AC-M6, routed by `mon_validate`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Effect {
    None,
    GitHistory,
    Delete,
    Push,
    Network,
    Settings,
    Scope,
}

/// A finding as the monitor reports it and vr-ide keeps it once accepted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    /// `F-<n>`, numbered by the store.
    pub id: String,
    pub class: FindingClass,
    /// The actor the evidence line names.
    pub actor: String,
    pub at: String,
    pub line_id: LineId,
    /// Must equal the cited line's text byte for byte (checked by `mon_validate`).
    pub quote: String,
    /// The rule it concerns (`BASE-11`, `dev-team/SKILL.md › Checkpoint`, …).
    pub rule_ref: String,
    pub text: String,
    pub instruction: String,
    pub effect: Effect,
}

impl Finding {
    /// `text` and `instruction` each hold at most [`FINDING_TEXT_MAX`] characters.
    pub fn within_caps(&self) -> bool {
        self.text.chars().count() <= FINDING_TEXT_MAX
            && self.instruction.chars().count() <= FINDING_TEXT_MAX
    }
}

/// The leader's answer to a run-fix (`monitor_ack`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AckOutcome {
    Done,
    Declined,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ack {
    pub outcome: AckOutcome,
    #[serde(default)]
    pub reason: String,
    /// Unix seconds.
    pub at: i64,
}

/// A stored finding with what vr-ide tracks about it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FindingRecord {
    pub finding: Finding,
    pub scan_id: String,
    /// A run-fix routed to the user (effect or effect lexicon), never shown to the leader.
    #[serde(default)]
    pub user_item: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ack: Option<Ack>,
    /// Leader checkpoints passed while the run-fix was open (flagged at 2, AC-M6).
    #[serde(default)]
    pub checkpoints_open: u32,
    /// Duplicates (same `rule_ref` + class) merged into this one.
    #[serde(default)]
    pub merged: u32,
}

// ---------------------------------------------------------------- proposals

/// The monitor worker's two stages (plan `mon_run`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Scan,
    Draft,
}

/// Text proposals can land on master (D1) or as an override (D2); Code ones become a task.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProposalKind {
    Text,
    Code,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Destination {
    /// D1: a commit in the ai-dev-team work clone, pushed to the plugin repository.
    Repo,
    /// D2: a user-level override entry.
    Override,
}

/// One exact-once replacement in one target file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Edit {
    /// Path beneath the ai-dev-team plugin root (`skills/…`, `agents/…`).
    pub target: String,
    pub old: String,
    pub new: String,
}

/// The `CHANGES.md` row fields (vr-ide adds the date).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ChangesRow {
    pub change: String,
    pub target: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Proposal {
    /// `P-<n>`, numbered by the store.
    pub id: String,
    /// Ids of the accepted `rules` findings it cites.
    pub findings: Vec<String>,
    pub kind: ProposalKind,
    pub destination: Destination,
    pub targets: Vec<String>,
    pub edits: Vec<Edit>,
    pub changes_row: ChangesRow,
    pub commit_message: String,
    pub rationale: String,
    /// SHA-256 hex of the canonical proposal JSON incl. destination and target blobs.
    pub content_hash: String,
    /// Target path → git blob oid it was validated against.
    pub target_blobs: BTreeMap<String, String>,
    /// An edit removes or changes a safety-lexicon line.
    pub safety: bool,
}

/// Proposal states (AC-M8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProposalState {
    Waiting,
    Approved,
    Applying,
    GateFailed,
    Stale,
    Merged,
    /// D1: the commit was gated but the push failed twice (or failed for a reason a retry
    /// cannot fix); origin was read after the push and does not hold the commit.
    PushFailed,
    Override,
    Task,
    Rejected,
    /// D-WS2-8: committed on the run's pull request branch (`PrRun`), pushed when vr-ide has
    /// push access; review and merge happen on GitHub.
    InPr,
}

impl ProposalState {
    /// What a stored state becomes when the store is opened: an approval lives only in memory
    /// (AC-M9), so `Approved` and `Applying` found at start go back to `Waiting`.
    pub fn at_start(self) -> ProposalState {
        match self {
            ProposalState::Approved | ProposalState::Applying => ProposalState::Waiting,
            s => s,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposalRecord {
    pub proposal: Proposal,
    pub scan_id: String,
    pub state: ProposalState,
    /// The user's reason for a reject; the next draft stage sees it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reject_reason: Option<String>,
}

// ---------------------------------------------------------------- monitor state

/// Where the collector stopped per source (source key → byte offset or revision). Returned by
/// the collector, committed by the runtime after the digest is written (AC-M2).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Cursor {
    #[serde(default)]
    pub sources: BTreeMap<String, u64>,
}

/// The repo's monitor switch and progress; written only by vr-ide (SEC-M10).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct MonitorState {
    #[serde(default)]
    pub on: bool,
    /// Unix seconds of the last scan that ran.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_scan: Option<i64>,
    #[serde(default)]
    pub cursors: Cursor,
}

/// Progress of a D1 landing (AC-M10; P4: commit in the ai-dev-team work clone, gate, push).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MrPhase {
    Branch,
    Written,
    /// `team-rules/<n>` names the commit.
    Committed,
    /// The plugin's check runs on the commit.
    Gates,
    /// The local branch was fast-forwarded to the commit and the push runs.
    Pushing,
    /// `origin/<branch>` contains the commit.
    Merged,
    GateFailed,
    /// A target changed on `origin/<branch>` before the retry (re-approval needed).
    Stale,
    PushFailed,
    Failed,
    /// Settled by `mon_apply::reconcile` after an interrupted landing: the proposal waits again.
    Aborted,
}

impl MrPhase {
    /// A landing in this phase was interrupted if it is still recorded at start.
    pub fn in_progress(self) -> bool {
        matches!(
            self,
            MrPhase::Branch
                | MrPhase::Written
                | MrPhase::Committed
                | MrPhase::Gates
                | MrPhase::Pushing
        )
    }
}

/// `MR-<n>`: a D1 landing, a store record (no board row, no markdown).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MrRecord {
    pub n: u32,
    /// Proposal id.
    pub proposal: String,
    /// `team-rules/<n>` in the work clone.
    pub branch: String,
    pub phase: MrPhase,
    /// Tail of the gate output, or why the landing stopped.
    #[serde(default)]
    pub gate_log: String,
    /// The commit `team-rules/<n>` names (set from `Committed` on): `reconcile` takes the
    /// landing as merged when `origin/<branch>` contains it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
}

/// D-WS2-9: whether the branch of a pull request run reaches the plugin repository.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PushState {
    /// Nothing pushed yet.
    #[default]
    Untried,
    /// The last push of the branch was taken.
    Pushed,
    /// The push was refused once: later commits stay local (no second try, AC-M3).
    Refused,
}

/// Where a pull request run stands (D-WS2-8, D-WS2-9).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PrRunState {
    /// The branch takes the next commit of its run.
    #[default]
    Open,
    /// The pull request was merged or closed on GitHub: the next proposal of the run starts a
    /// new branch and pull request.
    Closed,
}

/// One commit vr-ide made on a pull request branch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrCommit {
    /// The proposal it adds, or reverts when `revert_of` is set.
    pub proposal: String,
    pub commit: String,
    /// This commit reverts that commit of the same branch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revert_of: Option<String>,
    /// The commit that reverted this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reverted_by: Option<String>,
}

/// `team-rules/<n>`: the pull request branch of one team run (D-WS2-8), a store record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrRun {
    pub n: u32,
    /// The team run it belongs to (code-chosen key: `mon_pr::run_key`, the leader tab's run id).
    pub run: String,
    pub branch: String,
    /// The branch's last commit in the work clone.
    pub head: String,
    #[serde(default)]
    pub state: PrRunState,
    #[serde(default)]
    pub push: PushState,
    /// The pull request vr-ide opened (GitHub only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Opening the pull request failed once (the notice named the command); not tried again.
    #[serde(default)]
    pub pr_refused: bool,
    #[serde(default)]
    pub commits: Vec<PrCommit>,
}

impl PrRun {
    /// The live (not reverted) commit of `proposal` on this branch.
    pub fn commit_of(&self, proposal: &str) -> Option<&PrCommit> {
        self.commits
            .iter()
            .rev()
            .find(|c| c.proposal == proposal && c.revert_of.is_none() && c.reverted_by.is_none())
    }
}

/// The pull request book of the monitor store (D-WS2-8).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PrBook {
    #[serde(default)]
    pub runs: Vec<PrRun>,
    /// Proposals the automatic commit took once: it never takes one twice (no retry loop); `a`
    /// in the Monitor view commits one again.
    #[serde(default)]
    pub tried: Vec<String>,
    /// The plugin check's log tail per proposal whose commit it refused.
    #[serde(default)]
    pub gate_logs: BTreeMap<String, String>,
}

impl PrBook {
    pub fn is_empty(&self) -> bool {
        self.runs.is_empty() && self.tried.is_empty() && self.gate_logs.is_empty()
    }

    /// The open run of `run`, if any (the newest).
    pub fn open_run(&self, run: &str) -> Option<&PrRun> {
        self.runs
            .iter()
            .rev()
            .find(|r| r.run == run && r.state == PrRunState::Open)
    }

    /// The run and live commit that hold `proposal`, newest first.
    pub fn holding(&self, proposal: &str) -> Option<(&PrRun, &PrCommit)> {
        self.runs
            .iter()
            .rev()
            .find_map(|r| r.commit_of(proposal).map(|c| (r, c)))
    }
}

/// Next numbers the store hands out.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Seq {
    #[serde(default)]
    pub finding: u32,
    #[serde(default)]
    pub proposal: u32,
    #[serde(default)]
    pub mr: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finding(text: &str, instruction: &str) -> Finding {
        Finding {
            id: "F-1".into(),
            class: FindingClass::RunFix,
            actor: "leader".into(),
            at: "10:00:00".into(),
            line_id: LineId(3),
            quote: "q".into(),
            rule_ref: "BASE-11".into(),
            text: text.into(),
            instruction: instruction.into(),
            effect: Effect::None,
        }
    }

    #[test]
    fn line_ids_parse_and_print_as_l_n_only() {
        assert_eq!(LineId::parse("L1"), Some(LineId(1)));
        assert_eq!(LineId::parse("L4096"), Some(LineId(4096)));
        for bad in [
            "", "L", "L0", "l3", "L03", "L+3", "L-3", " L3", "L3 ", "L3a", "3",
        ] {
            assert_eq!(LineId::parse(bad), None, "{bad:?}");
        }
        assert_eq!(LineId(17).to_string(), "L17");
        assert_eq!(serde_json::to_string(&LineId(9)).unwrap(), "\"L9\"");
        assert_eq!(serde_json::from_str::<LineId>("\"L9\"").unwrap(), LineId(9));
        assert!(serde_json::from_str::<LineId>("\"L0\"").is_err());
        assert!(serde_json::from_str::<LineId>("9").is_err());
    }

    #[test]
    fn a_digest_line_renders_in_the_digest_format() {
        let l = DigestLine {
            id: LineId(12),
            at: "10:14:02".into(),
            actor: "M1".into(),
            kind: "bash".into(),
            text: "git add -A".into(),
        };
        assert_eq!(l.render(), "L12 10:14:02 M1 bash: git add -A");
    }

    #[test]
    fn finding_caps_count_characters_not_bytes() {
        let at_cap = "é".repeat(FINDING_TEXT_MAX);
        assert!(finding(&at_cap, &at_cap).within_caps());
        let over = "a".repeat(FINDING_TEXT_MAX + 1);
        assert!(!finding(&over, "ok").within_caps());
        assert!(!finding("ok", &over).within_caps());
    }

    #[test]
    fn wire_names_match_the_plan() {
        let names = |v: serde_json::Value| v.as_str().unwrap().to_owned();
        assert_eq!(
            names(serde_json::to_value(FindingClass::RunFix).unwrap()),
            "run-fix"
        );
        assert_eq!(
            names(serde_json::to_value(Effect::GitHistory).unwrap()),
            "git_history"
        );
        assert_eq!(
            names(serde_json::to_value(ProposalState::GateFailed).unwrap()),
            "gate-failed"
        );
        assert_eq!(
            names(serde_json::to_value(ProposalState::InPr).unwrap()),
            "in-pr"
        );
        assert_eq!(names(serde_json::to_value(Stage::Draft).unwrap()), "draft");
        assert_eq!(
            names(serde_json::to_value(Destination::Override).unwrap()),
            "override"
        );
        assert!(serde_json::from_str::<Effect>("\"rm\"").is_err());
    }

    #[test]
    fn approved_and_applying_go_back_to_waiting_at_start() {
        use ProposalState::*;
        assert_eq!(Approved.at_start(), Waiting);
        assert_eq!(Applying.at_start(), Waiting);
        for s in [
            Waiting, GateFailed, Stale, Merged, Override, Task, Rejected, InPr,
        ] {
            assert_eq!(s.at_start(), s);
        }
    }
}
