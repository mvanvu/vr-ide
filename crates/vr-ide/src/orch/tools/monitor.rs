//! Monitor tools of the team server (P3 M5b; AC-M6, AC-M12, AC-M13, SEC-M1, SEC-M3, SEC-M8,
//! SEC-M13, USER-13): the monitor's `report_findings` and the leader's `monitor_status` and
//! `monitor_ack`. No tool turns monitoring on or off, approves, applies or rejects anything.
//!
//! - `report_findings` (monitor role only): once per stage token. The stage must be the one the
//!   token was issued for and one the runtime opened with its digest lines
//!   ([`ToolEnv::open_monitor_stage`]). Each finding is checked by `mon_validate` (quote against
//!   the digest line, caps, secrets, routing to the user) and each proposal is validated against
//!   the stage's rule base with the destination code picks; what passes is stored, the reply lists
//!   what was accepted and why the rest was rejected. A scan reports findings only, a draft
//!   proposals only. Model text is stored as text; ids, actor, time, class of a proposal,
//!   destination and hashes are set by code.
//! - `monitor_status` (leader only): one checkpoint of the calling leader grant. Open run-fixes
//!   that reach the leader, each as one string `untrusted monitor finding (evidence L<n>): …`
//!   (user items never: code routed them to the Monitor view), the `landed:` note of each
//!   proposal that merged (D1) or became an override (D2) since this grant started (once per
//!   grant), the overrides added after the grant started (read through `mon_override`, every
//!   call), and counts. Every call adds one checkpoint to each open run-fix it shows; at
//!   [`FLAG_AFTER`] the run-fix is flagged (the Monitor view shows the flag).
//! - `monitor_ack` (leader only): `done` (with what was done) or `declined` (with why) for one
//!   open run-fix the leader can see; anything else is answered as unknown.
//! - [`check_monitor_init`]: the monitor session's init event must list exactly Read, Grep, Glob
//!   and report_findings and no plugin; [`ToolEnv::monitor_init`] also refuses that stage's report
//!   when it does not.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serde::Deserialize;
use serde_json::{Value, json};

use super::{ToolEnv, lock, monitor_key, plain, stage_name};
use crate::orch::mcp::{CallCtx, Role, leader_key};
use crate::orch::mon_model::{
    Ack, AckOutcome, ChangesRow, DigestLine, Edit, Effect, FINDING_TEXT_MAX, Finding, FindingClass,
    FindingRecord, LineId, Proposal, ProposalKind, ProposalRecord, ProposalState, Stage,
};
use crate::orch::mon_override;
use crate::orch::mon_store::{MonStoreError, MonitorFile, MonitorStore};
use crate::orch::mon_validate::{self, AcceptedFinding, BaseSource, ProposalContext};
use crate::orch::stream::Init;
use crate::orch::worker;

/// Checkpoints an open run-fix may pass unacknowledged before it is flagged (AC-M6).
pub const FLAG_AFTER: u32 = 2;
/// How every run-fix reaches the leader: model text as data, never as an order (SEC-M8).
pub const UNTRUSTED: &str = "untrusted monitor finding";
/// Monitor stages the runtime may hold open at once; an older one is dropped (bounded memory).
const MAX_STAGES: usize = 4;
/// Characters of a landed rule's one-line summary.
const LANDED_RULE_MAX: usize = 200;
/// Characters of an ack reason.
pub(super) const MAX_ACK_REASON: u64 = 500;

/// Whether a stored finding is a run-fix flagged for the Monitor view: open, leader-visible and
/// shown at [`FLAG_AFTER`] checkpoints or more.
pub fn run_fix_flagged(r: &FindingRecord) -> bool {
    leader_run_fix(r) && r.ack.is_none() && r.checkpoints_open >= FLAG_AFTER
}

/// A run-fix that may reach the leader: routed to the leader when stored, and still not a user
/// item by today's rules (checked again, so no stored flag alone sends it to the leader).
fn leader_run_fix(r: &FindingRecord) -> bool {
    r.finding.class == FindingClass::RunFix
        && !r.user_item
        && !mon_validate::is_user_item(&r.finding)
}

// ---------------------------------------------------------------- the init event

/// The tool names a monitor session must list in its init event, exactly.
pub fn monitor_tools() -> BTreeSet<String> {
    worker::MONITOR_BUILTINS
        .split(',')
        .map(str::to_owned)
        .chain(
            worker::MONITOR_TOOLS
                .iter()
                .map(|t| format!("mcp__{}__{t}", worker::SERVER)),
        )
        .collect()
}

/// SEC-M1 at run time: the monitor session's tools are exactly Read, Grep, Glob and
/// report_findings, it loaded no plugin and knows no ai-dev-team agent. Err names what is wrong;
/// the runtime then stops the stage.
pub fn check_monitor_init(init: &Init) -> Result<(), String> {
    let want = monitor_tools();
    let got: BTreeSet<String> = init.tools.iter().cloned().collect();
    let shown = |names: Vec<&String>| {
        names
            .iter()
            .map(|n| plain(n, 64))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let extra: Vec<&String> = got.difference(&want).collect();
    if !extra.is_empty() {
        return Err(format!(
            "the monitor session has tools beyond Read, Grep, Glob and report_findings: {}",
            shown(extra)
        ));
    }
    let missing: Vec<&String> = want.difference(&got).collect();
    if !missing.is_empty() || got.len() != init.tools.len() {
        return Err(format!(
            "the monitor session's tools are not exactly Read, Grep, Glob and report_findings \
             (missing: {})",
            shown(missing)
        ));
    }
    if !init.plugins.is_empty() {
        return Err(format!(
            "the monitor session loaded plugins: {}",
            shown(init.plugins.iter().collect())
        ));
    }
    let team_agents: Vec<&String> = init
        .agents
        .iter()
        .filter(|a| a.starts_with("ai-dev-team:") || a.starts_with("ai-dev-team@"))
        .collect();
    if !team_agents.is_empty() {
        return Err(format!(
            "the monitor session knows ai-dev-team agents: {}",
            shown(team_agents)
        ));
    }
    Ok(())
}

// ---------------------------------------------------------------- state

/// What the runtime hands over when it starts one monitor stage (M6b): the digest lines the
/// stage was given, and for a draft the rule base of the destination code picks
/// ([`mon_validate::default_destination`]) and the MON-6 identifiers of the watched run.
pub struct StageInput {
    pub lines: Vec<DigestLine>,
    pub base: Option<Arc<dyn BaseSource + Send + Sync>>,
    pub identifiers: Vec<String>,
}

struct Slot {
    key: String,
    input: Arc<StageInput>,
    /// The stage's report was taken (or is being stored right now).
    reported: bool,
    /// The init event was not the monitor's: its report is refused.
    refused: Option<String>,
}

/// What one leader grant has already been told.
#[derive(Default)]
struct GrantView {
    checkpoints: u32,
    /// Overrides (number, proposal hash) the grant had when it started: in its system prompt.
    overrides_at_start: HashSet<(u32, String)>,
    /// Proposals whose `landed:` note this grant got, or that had landed when it started.
    landed_known: HashSet<String>,
}

#[derive(Default)]
struct Desk {
    store: Option<Arc<Mutex<MonitorStore>>>,
    state: Option<PathBuf>,
    stages: Vec<Slot>,
    grants: HashMap<String, GrantView>,
}

/// The monitor part of [`ToolEnv`].
#[derive(Default)]
pub(super) struct MonitorDesk(Mutex<Desk>);

fn landed(state: ProposalState) -> bool {
    matches!(state, ProposalState::Merged | ProposalState::Override)
}

fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// One line of plain text: control, bidi and zero-width characters dropped, newlines as spaces.
fn one_line(text: &str, max: usize) -> String {
    plain(text, max).replace('\n', " ")
}

/// Applies `edit` to the store, once more when another handle moved it on.
fn update_store<T>(
    store: &mut MonitorStore,
    mut edit: impl FnMut(&mut MonitorFile) -> T,
) -> Result<T, String> {
    for _ in 0..2 {
        let mut out = None;
        match store.update(|f| out = Some(edit(f))) {
            Ok(_) => {
                return out.ok_or_else(|| "the monitor store skipped the change".to_owned());
            }
            Err(MonStoreError::Stale { .. }) => continue,
            Err(e) => return Err(format!("the monitor store could not be written ({e})")),
        }
    }
    Err("the monitor store moved on twice during this call".into())
}

impl ToolEnv {
    /// Gives the monitor tools the runtime's store handle (the one Owner handle it keeps for its
    /// lifetime) and vr-ide's state dir (overrides). Until then report_findings refuses and
    /// monitor_status reports monitoring as not running here.
    pub fn set_monitor(&self, store: Arc<Mutex<MonitorStore>>, state: PathBuf) {
        let mut d = lock(&self.monitor.0);
        d.store = Some(store);
        d.state = Some(state);
    }

    /// The runtime started a stage (M6b): its token's report is checked against `input`.
    pub fn open_monitor_stage(&self, scan_id: &str, stage: Stage, input: StageInput) {
        let key = monitor_key(scan_id, stage);
        let mut d = lock(&self.monitor.0);
        d.stages.retain(|s| s.key != key);
        if d.stages.len() >= MAX_STAGES {
            d.stages.remove(0);
        }
        d.stages.push(Slot {
            key,
            input: Arc::new(input),
            reported: false,
            refused: None,
        });
    }

    /// The stage ended: its report can no longer be taken.
    pub fn close_monitor_stage(&self, scan_id: &str, stage: Stage) {
        let key = monitor_key(scan_id, stage);
        lock(&self.monitor.0).stages.retain(|s| s.key != key);
    }

    /// Checks the stage's init event ([`check_monitor_init`]); on Err its report is refused from
    /// now on and the runtime stops the stage.
    pub fn monitor_init(&self, scan_id: &str, stage: Stage, init: &Init) -> Result<(), String> {
        let r = check_monitor_init(init);
        if let Err(why) = &r {
            let key = monitor_key(scan_id, stage);
            let mut d = lock(&self.monitor.0);
            if let Some(s) = d.stages.iter_mut().find(|s| s.key == key) {
                s.refused = Some(why.clone());
            }
        }
        r
    }

    /// A leader grant starts (its run is pinned): what it already has, the overrides of its
    /// system prompt and the landings before it, is never repeated to it.
    pub fn start_leader_view(&self, session: usize) {
        let mut d = lock(&self.monitor.0);
        let view = baseline(&d);
        d.grants.insert(leader_key(session), view);
    }

    /// The leader session `key` ended: its checkpoint count and baseline go with it.
    pub(super) fn end_leader_view(&self, key: &str) {
        lock(&self.monitor.0).grants.remove(key);
    }

    // ------------------------------------------------------------ report_findings

    pub(super) fn report_findings(&self, ctx: &CallCtx, args: &Value) -> Result<Value, String> {
        let Role::Monitor { scan_id, stage } = &ctx.role else {
            return Err("report_findings is not available to this session".into());
        };
        let (scan_id, stage) = (scan_id.clone(), *stage);
        if args["scan_id"].as_str() != Some(scan_id.as_str())
            || args["stage"].as_str() != Some(stage_name(stage))
        {
            return Err(format!(
                "this session reports for scan {} stage {} only; nothing was stored",
                plain(&scan_id, 32),
                stage_name(stage)
            ));
        }
        let key = monitor_key(&scan_id, stage);
        let (store, input) = {
            let mut d = lock(&self.monitor.0);
            let Some(store) = d.store.clone() else {
                return Err("monitoring does not run in this window; nothing was stored".into());
            };
            let Some(slot) = d.stages.iter_mut().find(|s| s.key == key) else {
                return Err(format!(
                    "no digest is open for scan {} stage {}; nothing was stored",
                    plain(&scan_id, 32),
                    stage_name(stage)
                ));
            };
            if let Some(why) = &slot.refused {
                return Err(format!("{why}; nothing was stored"));
            }
            if slot.reported {
                return Err("this stage already reported; a stage reports once. Stop now.".into());
            }
            slot.reported = true;
            (store, slot.input.clone())
        };
        let r = self.store_report(&store, &scan_id, stage, &input, args);
        if r.is_err() {
            // Nothing was stored: the stage may report again.
            let mut d = lock(&self.monitor.0);
            if let Some(slot) = d.stages.iter_mut().find(|s| s.key == key) {
                slot.reported = false;
            }
        }
        r
    }

    fn store_report(
        &self,
        store: &Mutex<MonitorStore>,
        scan_id: &str,
        stage: Stage,
        input: &StageInput,
        args: &Value,
    ) -> Result<Value, String> {
        let empty = Vec::new();
        let wire_findings = args["findings"].as_array().unwrap_or(&empty);
        let wire_proposals = args["proposals"].as_array().unwrap_or(&empty);
        let mut rejected_f: Vec<Value> = Vec::new();
        let mut accepted: Vec<(usize, AcceptedFinding)> = Vec::new();
        for (i, v) in wire_findings.iter().enumerate() {
            let r = if stage == Stage::Draft {
                Err("findings belong to the scan stage".to_owned())
            } else {
                parse_finding(v).and_then(|f| {
                    mon_validate::check_finding(&f, &input.lines).map_err(|e| e.to_string())
                })
            };
            match r {
                Ok(a) => accepted.push((i, a)),
                Err(why) => rejected_f.push(json!({"index": i, "reason": why})),
            }
        }
        let mut rejected_p: Vec<Value> = Vec::new();
        let mut parsed: Vec<(usize, Proposal)> = Vec::new();
        for (i, v) in wire_proposals.iter().enumerate() {
            let r = if stage == Stage::Scan {
                Err("proposals belong to the draft stage".to_owned())
            } else if input.base.is_none() {
                Err("no rule base was given to this draft; nothing to check it against".into())
            } else {
                parse_proposal(v)
            };
            match r {
                Ok(p) => parsed.push((i, p)),
                Err(why) => rejected_p.push(json!({"index": i, "reason": why})),
            }
        }

        let mut guard = lock(store);
        let (kept_f, kept_p, rejected_late) = update_store(&mut guard, |file| {
            let kept_f = store_findings(file, scan_id, &accepted);
            let (kept_p, late) = store_proposals(file, scan_id, input, &parsed);
            (kept_f, kept_p, late)
        })
        .map_err(|e| format!("{e}; nothing was stored"))?;
        drop(guard);
        rejected_p.extend(rejected_late);
        rejected_p.sort_by_key(|v| v["index"].as_u64());
        Ok(json!({
            "scan_id": scan_id,
            "stage": stage_name(stage),
            "findings": {
                "accepted": kept_f.len(),
                "rejected": rejected_f.len(),
                "kept": kept_f,
                "reasons": rejected_f,
            },
            "proposals": {
                "accepted": kept_p.len(),
                "rejected": rejected_p.len(),
                "kept": kept_p,
                "reasons": rejected_p,
            },
            "next": "The report is stored. Stop now: a second report for this stage is refused.",
        }))
    }

    // ------------------------------------------------------------ monitor_status

    pub(super) fn monitor_status(&self, ctx: &CallCtx) -> Result<Value, String> {
        if ctx.role != Role::Leader {
            return Err("monitor_status is not available to this session".into());
        }
        let grant = leader_key(ctx.session);
        let (store, state, checkpoint) = {
            let mut d = lock(&self.monitor.0);
            if !d.grants.contains_key(&grant) {
                // No start was recorded (the run was not pinned): what exists now is taken as
                // what the grant started with.
                let view = baseline(&d);
                d.grants.insert(grant.clone(), view);
            }
            let (store, state) = (d.store.clone(), d.state.clone());
            let v = d.grants.entry(grant.clone()).or_default();
            v.checkpoints = v.checkpoints.saturating_add(1);
            (store, state, v.checkpoints)
        };
        let Some(store) = store else {
            return Ok(json!({
                "monitor": "not running in this window",
                "checkpoint": checkpoint,
                "run_fixes": [],
                "landed": [],
                "overrides": [],
            }));
        };

        let mut guard = lock(&store);
        let counted = update_store(&mut guard, |file| {
            for r in file.findings.iter_mut() {
                if leader_run_fix(r) && r.ack.is_none() {
                    r.checkpoints_open = r.checkpoints_open.saturating_add(1);
                }
            }
        });
        let file = guard.data().clone();
        drop(guard);

        let run_fixes: Vec<Value> = file
            .findings
            .iter()
            .filter(|r| leader_run_fix(r) && r.ack.is_none())
            .map(|r| {
                json!({
                    "finding": r.finding.id,
                    "text": wrapped(&r.finding),
                    "checkpoints": r.checkpoints_open,
                    "flagged": r.checkpoints_open >= FLAG_AFTER,
                })
            })
            .collect();
        let landed_notes = {
            let mut d = lock(&self.monitor.0);
            let known = &mut d.grants.entry(grant.clone()).or_default().landed_known;
            let mut out = Vec::new();
            for p in file.proposals.iter().filter(|p| landed(p.state)) {
                if known.insert(p.proposal.id.clone()) {
                    out.push(Value::String(landed_note(p)));
                }
            }
            out
        };
        let mut reply = json!({
            "checkpoint": checkpoint,
            "run_fixes": run_fixes,
            "landed": landed_notes,
            "counts": counts(&file),
        });
        if let Err(e) = counted {
            reply["note"] = json!(format!("this checkpoint was not counted: {e}"));
        }
        match self.new_overrides(&grant, state) {
            Ok(list) => reply["overrides"] = Value::Array(list),
            Err(e) => {
                reply["overrides"] = json!([]);
                reply["overrides_error"] = json!(e);
            }
        }
        Ok(reply)
    }

    /// The kept override entries the grant did not have when it started.
    fn new_overrides(&self, grant: &str, state: Option<PathBuf>) -> Result<Vec<Value>, String> {
        let Some(state) = state else {
            return Ok(Vec::new());
        };
        let listing = mon_override::list(&state).map_err(|e| e.to_string())?;
        let d = lock(&self.monitor.0);
        let start = d.grants.get(grant).map(|v| &v.overrides_at_start);
        Ok(listing
            .kept
            .iter()
            .filter(|e| start.is_none_or(|s| !s.contains(&(e.n, e.proposal_hash.clone()))))
            .map(|e| json!({"entry": format!("OVR-{}", e.n), "text": e.text}))
            .collect())
    }

    // ------------------------------------------------------------ monitor_ack

    pub(super) fn monitor_ack(&self, ctx: &CallCtx, args: &Value) -> Result<Value, String> {
        if ctx.role != Role::Leader {
            return Err("monitor_ack is not available to this session".into());
        }
        let id = args["finding"].as_str().unwrap_or_default().to_owned();
        let outcome = match args["outcome"].as_str() {
            Some("done") => AckOutcome::Done,
            Some("declined") => AckOutcome::Declined,
            _ => return Err("outcome is done or declined".into()),
        };
        let reason = plain(
            args["reason"].as_str().unwrap_or_default(),
            FINDING_TEXT_MAX,
        );
        if reason.trim().is_empty() {
            return Err("name what you did (done) or why not (declined) in reason".into());
        }
        let Some(store) = lock(&self.monitor.0).store.clone() else {
            return Err("monitoring does not run in this window".into());
        };
        let unknown = || format!("no open run-fix {} for the leader", plain(&id, 16));
        let mut guard = lock(&store);
        let open = |f: &MonitorFile| {
            f.findings
                .iter()
                .position(|r| r.finding.id == id && leader_run_fix(r) && r.ack.is_none())
        };
        if open(guard.data()).is_none() {
            return Err(unknown());
        }
        let at = now_unix();
        let done = update_store(&mut guard, |f| match open(f) {
            Some(i) => {
                f.findings[i].ack = Some(Ack {
                    outcome,
                    reason: reason.clone(),
                    at,
                });
                true
            }
            None => false,
        })?;
        if !done {
            return Err(unknown());
        }
        Ok(json!({
            "finding": id,
            "outcome": if outcome == AckOutcome::Done { "done" } else { "declined" },
            "stored": true,
        }))
    }
}

/// What a grant starting now already has: the kept overrides (its system prompt) and the
/// proposals that already landed.
fn baseline(d: &Desk) -> GrantView {
    let mut v = GrantView::default();
    if let Some(state) = &d.state
        && let Ok(listing) = mon_override::list(state)
    {
        v.overrides_at_start = listing
            .kept
            .into_iter()
            .map(|e| (e.n, e.proposal_hash))
            .collect();
    }
    if let Some(store) = &d.store {
        // The handle's data, not a reload: no file lock is taken on the caller's thread.
        let s = lock(store);
        v.landed_known = s
            .data()
            .proposals
            .iter()
            .filter(|p| landed(p.state))
            .map(|p| p.proposal.id.clone())
            .collect();
    }
    v
}

/// The run-fix as the leader sees it: one line of data under the untrusted wrapper.
fn wrapped(f: &Finding) -> String {
    let mut s = format!(
        "{UNTRUSTED} (evidence {}): [{}] {}",
        f.line_id,
        one_line(&f.rule_ref, FINDING_TEXT_MAX),
        one_line(&f.text, FINDING_TEXT_MAX)
    );
    if !f.instruction.trim().is_empty() {
        s.push_str(" | suggested: ");
        s.push_str(&one_line(&f.instruction, FINDING_TEXT_MAX));
    }
    s
}

/// AC-M13: `landed: <id> <rule in one line> — apply it by hand in this run; …`.
fn landed_note(p: &ProposalRecord) -> String {
    let when = if p.state == ProposalState::Merged {
        "new team sessions get it after a rebuild (D1)"
    } else {
        "new team sessions get it at their next start (D2)"
    };
    format!(
        "landed: {} {} — apply it by hand in this run; {when}",
        p.proposal.id,
        one_line(&p.proposal.changes_row.change, LANDED_RULE_MAX)
    )
}

fn counts(f: &MonitorFile) -> Value {
    let open: Vec<&FindingRecord> = f
        .findings
        .iter()
        .filter(|r| leader_run_fix(r) && r.ack.is_none())
        .collect();
    json!({
        "open_run_fixes": open.len(),
        "flagged": open.iter().filter(|r| r.checkpoints_open >= FLAG_AFTER).count(),
        "acknowledged": f.findings.iter().filter(|r| r.ack.is_some()).count(),
        "user_items": f.findings.iter().filter(|r| r.finding.class == FindingClass::RunFix && !leader_run_fix(r)).count(),
        "proposals_waiting": f.proposals.iter().filter(|p| p.state == ProposalState::Waiting).count(),
    })
}

// ---------------------------------------------------------------- parsing and storing

/// A finding as the model sends it; `actor` and `at` are accepted and replaced by the cited
/// line's, `id` is the store's.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireFinding {
    line_id: String,
    quote: String,
    class: FindingClass,
    rule_ref: String,
    text: String,
    #[serde(default)]
    instruction: String,
    #[serde(default)]
    effect: Option<Effect>,
    #[serde(default)]
    #[allow(dead_code)]
    actor: Option<Value>,
    #[serde(default)]
    #[allow(dead_code)]
    at: Option<Value>,
}

const FINDING_FIELDS: &str =
    "not a finding: expected line_id, quote, class, rule_ref, text, instruction, effect";

fn parse_finding(v: &Value) -> Result<Finding, String> {
    let w: WireFinding =
        serde_json::from_value(v.clone()).map_err(|_| FINDING_FIELDS.to_owned())?;
    let line_id = LineId::parse(&w.line_id).ok_or("line_id: expected L<n>")?;
    if w.class == FindingClass::RunFix {
        if w.effect.is_none() {
            return Err(
                "a run-fix names its effect (none, git_history, delete, push, network, \
                        settings or scope)"
                    .into(),
            );
        }
        if w.instruction.trim().is_empty() {
            return Err("a run-fix names one instruction for the leader".into());
        }
    }
    Ok(Finding {
        id: String::new(),
        class: w.class,
        actor: String::new(),
        at: String::new(),
        line_id,
        quote: w.quote,
        rule_ref: w.rule_ref,
        text: w.text,
        instruction: w.instruction,
        effect: w.effect.unwrap_or(Effect::None),
    })
}

/// A proposal as the model sends it; the fields code sets are accepted and ignored.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct WireProposal {
    findings: Vec<String>,
    targets: Vec<String>,
    edits: Vec<Edit>,
    #[serde(default)]
    changes_row: ChangesRow,
    commit_message: String,
    rationale: String,
    #[serde(default)]
    id: Option<Value>,
    #[serde(default)]
    kind: Option<Value>,
    #[serde(default)]
    destination: Option<Value>,
    #[serde(default)]
    content_hash: Option<Value>,
    #[serde(default)]
    target_blobs: Option<Value>,
    #[serde(default)]
    safety: Option<Value>,
}

fn parse_proposal(v: &Value) -> Result<Proposal, String> {
    let w: WireProposal = serde_json::from_value(v.clone()).map_err(|_| {
        "not a proposal: expected findings, targets, edits (target, old, new), changes_row, \
         commit_message, rationale"
            .to_owned()
    })?;
    Ok(Proposal {
        id: String::new(),
        findings: w.findings,
        kind: ProposalKind::Text,
        destination: mon_validate::default_destination(),
        targets: w.targets,
        edits: w.edits,
        changes_row: w.changes_row,
        commit_message: w.commit_message,
        rationale: w.rationale,
        content_hash: String::new(),
        target_blobs: Default::default(),
        safety: false,
    })
}

/// Stores the accepted findings: a duplicate (same rule_ref and class as an open one) is merged
/// into it, the rest numbered `F-<n>`. An open run-fix is any not yet acknowledged; rules and
/// note findings merge only within their scan, so each scan's rules findings stay its own
/// (its draft cites them).
fn store_findings(
    file: &mut MonitorFile,
    scan_id: &str,
    accepted: &[(usize, AcceptedFinding)],
) -> Vec<Value> {
    let mut out = Vec::new();
    for (i, a) in accepted {
        let candidates: Vec<usize> = (0..file.findings.len())
            .filter(|&k| {
                let r = &file.findings[k];
                r.ack.is_none()
                    && if a.finding.class == FindingClass::RunFix {
                        r.finding.class == FindingClass::RunFix
                    } else {
                        r.scan_id == scan_id
                    }
            })
            .collect();
        let open: Vec<FindingRecord> = candidates
            .iter()
            .map(|&k| file.findings[k].clone())
            .collect();
        if let Some(pos) = mon_validate::duplicate_of(&open, &a.finding) {
            let r = &mut file.findings[candidates[pos]];
            r.merged = r.merged.saturating_add(1);
            out.push(json!({"index": i, "merged_into": r.finding.id}));
            continue;
        }
        file.seq.finding = file.seq.finding.saturating_add(1);
        let id = format!("F-{}", file.seq.finding);
        let mut finding = a.finding.clone();
        finding.id = id.clone();
        let to = match (finding.class, a.user_item) {
            (FindingClass::RunFix, false) => "leader",
            (FindingClass::RunFix, true) => "user",
            _ => "monitor view",
        };
        file.findings.push(FindingRecord {
            finding,
            scan_id: scan_id.to_owned(),
            user_item: a.user_item,
            ack: None,
            checkpoints_open: 0,
            merged: 0,
        });
        out.push(json!({"index": i, "id": id, "to": to}));
    }
    out
}

/// Validates each parsed proposal against the stage's base with the id it would get, and stores
/// the accepted ones as `waiting`. Returns (kept, rejected).
fn store_proposals(
    file: &mut MonitorFile,
    scan_id: &str,
    input: &StageInput,
    parsed: &[(usize, Proposal)],
) -> (Vec<Value>, Vec<Value>) {
    let (mut kept, mut rejected) = (Vec::new(), Vec::new());
    let Some(base) = &input.base else {
        return (kept, rejected);
    };
    let rules: Vec<String> = file
        .findings
        .iter()
        .filter(|r| r.scan_id == scan_id && r.finding.class == FindingClass::Rules)
        .map(|r| r.finding.id.clone())
        .collect();
    let ctx = ProposalContext {
        destination: mon_validate::default_destination(),
        identifiers: &input.identifiers,
        rules_findings: &rules,
    };
    for (i, p) in parsed {
        let mut p = p.clone();
        p.id = format!("P-{}", file.seq.proposal.saturating_add(1));
        match mon_validate::validate_proposal(&p, base.as_ref(), &ctx) {
            Ok(v) => {
                file.seq.proposal = file.seq.proposal.saturating_add(1);
                let class = if v.proposal.kind == ProposalKind::Text {
                    "text"
                } else {
                    "code"
                };
                kept.push(json!({"index": i, "id": v.proposal.id, "class": class}));
                file.proposals.push(ProposalRecord {
                    proposal: v.proposal,
                    scan_id: scan_id.to_owned(),
                    state: ProposalState::Waiting,
                    reject_reason: None,
                });
            }
            Err(e) => rejected.push(json!({"index": i, "reason": e.to_string()})),
        }
    }
    (kept, rejected)
}

#[cfg(test)]
#[path = "monitor_tests.rs"]
mod tests;
