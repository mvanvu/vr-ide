//! Pull request runs of the monitor (D-WS2-8, D-WS2-9; AC-M1..AC-M5) on temp git repos: a bare
//! origin given by its absolute path (the "plugin repository"), a seed clone that makes commits
//! "elsewhere", vr-ide's work clone, and a fake `gh` script that logs its arguments. No network
//! and no real account: `HOME` is a temp folder with a git identity and no credential helper.

use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;

use super::*;
use crate::orch::mon_apply::PluginCheck;
use crate::orch::mon_model::{ChangesRow, Edit, ProposalRecord};
use crate::orch::store::{Access, OrchestratorLock};

const RUN: &str = "team:00c0ffee00c0ffee";
const SKILL: &str = "skills/dev-team/SKILL.md";
const SKILL_TEXT: &str =
    "# Dev team\n\nNever push to a remote.\n\n## Phase 0\n\nLoad the profile.\n";
const OTHER: &str = "agents/reviewer.md";
const OTHER_TEXT: &str = "# Reviewer\n\nCheck the diff.\n";
const CHECK: &str = "import pathlib, sys\n\
root = pathlib.Path(__file__).resolve().parent.parent\n\
bad = [p for p in root.rglob('*.md') if 'FORBIDDEN' in p.read_text()]\n\
print('checked', len(bad))\n\
sys.exit(1 if bad else 0)\n";
/// A token-shaped secret the fake remote and the fake gh print in their errors.
const TOKEN: &str = "ghp_aB3dE6gH9jK2mN5pQ8rS1tU4vW7xY0zA1b";
/// The pull request command a notice gives for run 1 (each word shell-quoted).
const PR_COMMAND: &str =
    "gh pr create --repo 'github.com/acme/ai-dev-team' --base 'main' --head 'team-rules/1' --fill";

struct Fx {
    _dir: tempfile::TempDir,
    root: PathBuf,
    home: PathBuf,
    seed: PathBuf,
    origin: PathBuf,
    /// The fake gh and what it logs: `argv.log`, `body.txt`; it reads `state.txt` and
    /// `create_fail`.
    fake: PathBuf,
    store: Mutex<MonitorStore>,
    ids: Vec<String>,
    rules: Vec<String>,
    /// `team.plugin_repo` is a GitHub repository (else: branch only, no pull request).
    github: bool,
}

fn env_of(home: &Path) -> Vec<(OsString, OsString)> {
    vec![
        ("PATH".into(), std::env::var_os("PATH").unwrap_or_default()),
        ("HOME".into(), home.into()),
        ("XDG_CONFIG_HOME".into(), home.join(".config").into()),
    ]
}

fn write(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

fn executable(p: &Path) {
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// The fake gh: `pr create` reads the body, prints a pull request address (or fails with a
/// token in its error while `create_fail` exists); `pr edit` reads the body; `pr view` prints
/// `state.txt` (`OPEN` without it; `FAIL` makes it fail like a lost connection); `auth status`
/// succeeds only while `signed_in` exists. Every gh variable that names a host, repository or
/// token it gets is logged to `env.log`.
fn fake_gh(dir: &Path) -> String {
    let d = dir.display();
    format!(
        "#!/bin/sh\n\
         printf '%s\\n' \"$*\" >> '{d}/argv.log'\n\
         env | grep -E '^(GH_HOST|GH_REPO|GH_ENTERPRISE_TOKEN|GITHUB_ENTERPRISE_TOKEN)=' \
           >> '{d}/env.log'\n\
         case \"$1 $2\" in\n\
         'auth status')\n\
           if [ -e '{d}/signed_in' ]; then exit 0; fi\n\
           echo 'You are not logged into any GitHub hosts' >&2\n\
           exit 1\n\
           ;;\n\
         'pr create')\n\
           cat > '{d}/body.txt'\n\
           if [ -e '{d}/create_fail' ]; then\n\
             echo 'HTTP 403: token {TOKEN} may not create a pull request' >&2\n\
             exit 1\n\
           fi\n\
           echo x >> '{d}/created'\n\
           n=$(wc -l < '{d}/created' | tr -d ' ')\n\
           echo 'Creating pull request'\n\
           echo \"https://github.com/acme/ai-dev-team/pull/$((6 + n))\"\n\
           ;;\n\
         'pr edit') cat > '{d}/body.txt' ;;\n\
         'pr view')\n\
           s=$(cat '{d}/state.txt' 2>/dev/null || echo OPEN)\n\
           if [ \"$s\" = FAIL ]; then echo 'connection refused' >&2; exit 1; fi\n\
           echo \"$s\"\n\
           ;;\n\
         *) exit 2 ;;\n\
         esac\n"
    )
}

impl Fx {
    fn new() -> Fx {
        Fx::with(true)
    }

    fn with(github: bool) -> Fx {
        let dir = tempfile::Builder::new()
            .prefix("vr-ide-mpr-")
            .tempdir()
            .unwrap();
        let root = dir.path().canonicalize().unwrap();
        let home = root.join("home");
        write(
            &home,
            ".gitconfig",
            "[user]\n\tname = Rules Bot\n\temail = rules@example.invalid\n",
        );
        // The watched repo the store belongs to, and vr-ide's 0700 state folder.
        let repo = root.join("repo");
        std::fs::create_dir_all(repo.join(".ai-dev-team/workspace")).unwrap();
        std::fs::create_dir_all(repo.join(".git/info")).unwrap();
        let state = root.join("state");
        std::fs::create_dir(&state).unwrap();
        std::fs::set_permissions(&state, std::fs::Permissions::from_mode(0o700)).unwrap();
        let lock = Arc::new(OrchestratorLock::try_acquire(&repo).unwrap().unwrap());
        let mut store = MonitorStore::open(&state, &repo, Access::Owner(lock)).unwrap();
        store.set_on(true).unwrap();
        let fake = root.join("fake");
        write(&fake, "gh", &fake_gh(&fake));
        executable(&fake.join("gh"));
        let fx = Fx {
            _dir: dir,
            seed: root.join("seed"),
            origin: root.join("origin.git"),
            home,
            fake,
            store: Mutex::new(store),
            ids: vec!["acme-shop".into()],
            rules: vec!["F-1".into()],
            github,
            root,
        };
        std::fs::create_dir_all(&fx.seed).unwrap();
        fx.git(&fx.seed, &["init", "-q", "-b", "main"]);
        write(&fx.seed, SKILL, SKILL_TEXT);
        write(&fx.seed, OTHER, OTHER_TEXT);
        write(&fx.seed, CHECK_SCRIPT, CHECK);
        fx.git(&fx.seed, &["add", "."]);
        fx.git(&fx.seed, &["commit", "-q", "-m", "first"]);
        fx.git(
            &fx.root,
            &[
                "init",
                "-q",
                "--bare",
                "-b",
                "main",
                fx.origin.to_str().unwrap(),
            ],
        );
        fx.git(
            &fx.seed,
            &["push", "-q", fx.origin.to_str().unwrap(), "main:main"],
        );
        fx
    }

    fn git(&self, cwd: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .current_dir(cwd)
            .env_clear()
            .envs(env_of(&self.home))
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

    fn origin_tip(&self) -> String {
        self.git(&self.origin, &["rev-parse", "main"])
    }

    /// Every branch of origin, `name oid` per line.
    fn origin_refs(&self) -> Vec<String> {
        self.git(
            &self.origin,
            &[
                "for-each-ref",
                "--format=%(refname:short) %(objectname)",
                "refs/heads",
            ],
        )
        .lines()
        .map(str::to_owned)
        .collect()
    }

    fn origin_oid(&self, branch: &str) -> String {
        self.git(&self.origin, &["rev-parse", branch])
    }

    fn origin_show(&self, spec: &str) -> String {
        self.git(&self.origin, &["show", spec])
    }

    /// A commit on origin's main made elsewhere.
    fn elsewhere(&self, rel: &str, text: &str) -> String {
        let o = self.origin.to_str().unwrap();
        self.git(&self.seed, &["fetch", "-q", o, "main"]);
        self.git(&self.seed, &["reset", "-q", "--hard", "FETCH_HEAD"]);
        write(&self.seed, rel, text);
        self.git(&self.seed, &["add", "."]);
        self.git(&self.seed, &["commit", "-q", "-m", "elsewhere"]);
        self.git(&self.seed, &["push", "-q", o, "main:main"]);
        self.origin_tip()
    }

    /// A server-side hook of origin (the push's receive-pack runs it).
    fn origin_hook(&self, name: &str, body: &str) {
        write(
            &self.origin,
            &format!("hooks/{name}"),
            &format!("#!/bin/sh\n{body}\n"),
        );
        executable(&self.origin.join("hooks").join(name));
    }

    fn work_cfg(&self) -> WorkConfig {
        WorkConfig {
            dir: self.root.join("state/team/work"),
            repo: self.origin.to_str().unwrap().to_string(),
            branch: "main".into(),
            timeout: Duration::from_secs(30),
            git_env: Some(env_of(&self.home)),
        }
    }

    fn cfg(&self) -> PrConfig {
        PrConfig {
            work: self.work_cfg(),
            github: self.github.then(|| GhRepo {
                owner: "acme".into(),
                name: "ai-dev-team".into(),
            }),
            gh: Some(self.fake.join("gh")),
            env: Some(env_of(&self.home)),
            timeout: Duration::from_secs(30),
        }
    }

    fn work(&self) -> WorkClone {
        mon_apply::open_work(&self.work_cfg()).unwrap()
    }

    fn scratch(&self) -> PathBuf {
        self.root.join("state/team")
    }

    fn check(&self) -> PluginCheck {
        PluginCheck {
            env: Some(env_of(&self.home)),
            ..PluginCheck::default()
        }
    }

    fn ctx(&self) -> ProposalContext<'_> {
        ProposalContext {
            destination: Destination::Repo,
            identifiers: &self.ids,
            rules_findings: &self.rules,
        }
    }

    fn add(&self, p: Proposal) {
        lock(&self.store)
            .update(|f| {
                f.proposals.push(ProposalRecord {
                    proposal: p,
                    scan_id: "S-1".into(),
                    state: ProposalState::Waiting,
                    reject_reason: None,
                })
            })
            .unwrap();
    }

    fn file(&self) -> MonitorFile {
        lock(&self.store).data().clone()
    }

    fn state_of(&self, id: &str) -> ProposalState {
        self.file()
            .proposals
            .iter()
            .find(|p| p.proposal.id == id)
            .unwrap()
            .state
    }

    fn run(&self, n: u32) -> PrRun {
        self.file()
            .pr
            .runs
            .iter()
            .find(|r| r.n == n)
            .cloned()
            .unwrap_or_else(|| panic!("no run {n}"))
    }

    /// The monitor thread's way: claim the next automatic commit, then commit it.
    fn auto(&self, id: &str) -> Vec<PrNote> {
        self.auto_with(id, &self.cfg(), &self.check())
    }

    /// [`Fx::auto`] with another config or check.
    fn auto_with(&self, id: &str, cfg: &PrConfig, gate: &dyn Gates) -> Vec<PrNote> {
        assert_eq!(next_auto(&self.file()).as_deref(), Some(id));
        assert!(claim_auto(&self.store, id).unwrap(), "{id} was claimed");
        self.commit_claimed(id, cfg, gate)
    }

    /// The automatic commit of `id`, already claimed `applying`.
    fn commit_claimed(&self, id: &str, cfg: &PrConfig, gate: &dyn Gates) -> Vec<PrNote> {
        let scratch = self.scratch();
        let cancel = AtomicBool::new(false);
        let job = PrJob {
            cfg,
            store: &self.store,
            run: RUN,
            gate,
            scratch: &scratch,
            lang: Lang::En,
            cancel: &cancel,
        };
        commit(&job, id, How::Auto(self.ctx()))
    }

    /// The pushes origin's counting `pre-receive` hook ([`Fx::count_pushes`]) saw.
    fn pushes(&self) -> usize {
        std::fs::read_to_string(self.root.join("pushes.count"))
            .unwrap_or_default()
            .lines()
            .count()
    }

    /// Origin counts each push, then refuses it while the count is below `accept_from` (with
    /// a token in its error), else takes it.
    fn count_pushes(&self, accept_from: usize) {
        let c = self.root.join("pushes.count");
        let c = c.display();
        self.origin_hook(
            "pre-receive",
            &format!(
                "echo push >> '{c}'\n\
                 n=$(wc -l < '{c}' | tr -d ' ')\n\
                 if [ \"$n\" -ge {accept_from} ]; then exit 0; fi\n\
                 echo 'denied for token {TOKEN}' >&2\nexit 1"
            ),
        );
    }

    /// What the fake gh logged of the gh variables it got.
    fn gh_env(&self) -> String {
        std::fs::read_to_string(self.fake.join("env.log")).unwrap_or_default()
    }

    fn revert(&self, id: &str, then: Then) -> Result<Vec<PrNote>, String> {
        let (cfg, gate, scratch) = (self.cfg(), self.check(), self.scratch());
        let cancel = AtomicBool::new(false);
        let job = PrJob {
            cfg: &cfg,
            store: &self.store,
            run: RUN,
            gate: &gate,
            scratch: &scratch,
            lang: Lang::En,
            cancel: &cancel,
        };
        revert(&job, id, &then)
    }

    /// The fake gh's argument lines, one per call.
    fn argv(&self) -> Vec<String> {
        std::fs::read_to_string(self.fake.join("argv.log"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    fn calls(&self, prefix: &str) -> Vec<String> {
        self.argv()
            .into_iter()
            .filter(|l| l.starts_with(prefix))
            .collect()
    }

    fn body(&self) -> String {
        std::fs::read_to_string(self.fake.join("body.txt")).unwrap_or_default()
    }
}

fn proposal(id: &str, target: &str, old: &str, new: &str) -> Proposal {
    Proposal {
        id: id.into(),
        findings: vec!["F-1".into()],
        kind: ProposalKind::Text,
        destination: Destination::Repo,
        targets: vec![target.into()],
        edits: vec![Edit {
            target: target.into(),
            old: old.into(),
            new: new.into(),
        }],
        changes_row: ChangesRow {
            change: format!("{id}: load the board too"),
            target: target.into(),
            reason: "F-1".into(),
        },
        commit_message: format!("Load the board ({id})"),
        rationale: "The board was read late.".into(),
        content_hash: String::new(),
        target_blobs: BTreeMap::new(),
        safety: false,
    }
}

fn p1() -> Proposal {
    proposal(
        "P-1",
        SKILL,
        "Load the profile.",
        "Load the profile and the board.",
    )
}

fn p2_other() -> Proposal {
    proposal(
        "P-2",
        OTHER,
        "Check the diff.",
        "Check the diff and the tests.",
    )
}

fn no_secret(notes: &[PrNote]) {
    for n in notes {
        assert!(
            !n.text.contains(TOKEN),
            "a credential reached a notice: {n:?}"
        );
    }
}

// ---------------------------------------------------------------- AC-M1, AC-M2

#[test]
fn the_first_commit_pushes_the_run_branch_and_opens_one_pull_request() {
    let fx = Fx::new();
    let main_before = fx.origin_tip();
    fx.add(p1());
    let notes = fx.auto("P-1");
    assert!(notes.iter().all(|n| !n.warn), "{notes:?}");
    assert_eq!(notes.len(), 2, "committed + opened: {notes:?}");

    let run = fx.run(1);
    assert_eq!(run.branch, "team-rules/1");
    assert_eq!(run.run, RUN);
    assert_eq!(run.state, PrRunState::Open);
    assert_eq!(run.push, PushState::Pushed);
    assert_eq!(
        run.url.as_deref(),
        Some("https://github.com/acme/ai-dev-team/pull/7")
    );
    assert_eq!(run.commits.len(), 1);
    assert_eq!(run.commits[0].proposal, "P-1");
    assert_eq!(run.commits[0].commit, run.head);
    assert_eq!(fx.state_of("P-1"), ProposalState::InPr);
    assert_eq!(fx.file().pr.holding("P-1").unwrap().1.commit, run.head);

    // Pushed to its own branch only: origin's main did not move.
    assert_eq!(fx.origin_oid("team-rules/1"), run.head);
    assert_eq!(fx.origin_tip(), main_before);
    assert_eq!(fx.origin_refs().len(), 2, "{:?}", fx.origin_refs());
    assert_eq!(
        fx.origin_show(&format!("team-rules/1:{SKILL}")),
        SKILL_TEXT
            .replace("Load the profile.", "Load the profile and the board.")
            .trim_end()
    );
    assert_eq!(
        fx.git(&fx.origin, &["rev-parse", "team-rules/1^"]),
        main_before,
        "the branch starts on origin/main fetched now"
    );

    // One pull request into the plugin branch, from vr-ide's fixed title.
    let created = fx.calls("pr create");
    assert_eq!(created.len(), 1, "{:?}", fx.argv());
    assert_eq!(
        created[0],
        "pr create --repo github.com/acme/ai-dev-team --base main --head team-rules/1 \
         --title Team monitor rule proposals (vr-ide run 1) --body-file -"
    );
    let body = fx.body();
    assert!(body.contains("### P-1 · commit"), "{body}");
    assert!(body.contains(&format!("`{SKILL}` (+1 −1)")), "{body}");

    // The record keeps the body validated on the branch's base (its blob and hash).
    let rec = fx.file().proposals[0].proposal.clone();
    let blob = fx.git(
        &fx.origin,
        &["rev-parse", &format!("{main_before}:{SKILL}")],
    );
    assert_eq!(rec.target_blobs.get(SKILL), Some(&blob));
    assert!(!rec.content_hash.is_empty());
}

#[test]
fn later_commits_of_the_run_go_to_the_same_branch_without_a_new_pull_request() {
    let fx = Fx::new();
    let main_before = fx.origin_tip();
    fx.add(p1());
    fx.auto("P-1");
    let first = fx.run(1).head;
    fx.add(p2_other());
    let notes = fx.auto("P-2");
    assert!(notes.iter().all(|n| !n.warn), "{notes:?}");

    let run = fx.run(1);
    assert_eq!(fx.file().pr.runs.len(), 1, "still one run");
    assert_eq!(run.commits.len(), 2);
    assert_eq!(run.commits[1].proposal, "P-2");
    assert_eq!(
        fx.git(&fx.origin, &["rev-parse", "team-rules/1^"]),
        first,
        "one more commit on the same branch"
    );
    assert_eq!(fx.origin_oid("team-rules/1"), run.head);
    assert_eq!(fx.origin_tip(), main_before);
    assert_eq!(fx.state_of("P-2"), ProposalState::InPr);
    assert_eq!(fx.calls("pr create").len(), 1, "{:?}", fx.argv());
    let edits = fx.calls("pr edit");
    assert_eq!(edits.len(), 1, "{:?}", fx.argv());
    assert_eq!(
        edits[0],
        "pr edit https://github.com/acme/ai-dev-team/pull/7 --body-file -"
    );
    let body = fx.body();
    assert!(
        body.contains("### P-1 · commit") && body.contains("### P-2 · commit"),
        "{body}"
    );
}

#[test]
fn the_base_of_an_open_run_is_its_branch_head_not_origin() {
    let fx = Fx::new();
    fx.add(p1());
    fx.auto("P-1");
    // origin's main moves on elsewhere; the run's next commit still builds on its branch.
    fx.elsewhere(OTHER, "# Reviewer\n\nSomething else.\n");
    let p = proposal(
        "P-2",
        SKILL,
        "Load the profile and the board.",
        "Load the profile, the board and the plan.",
    );
    let v = validate_for_pr(&fx.cfg(), &fx.store, RUN, &p, &fx.ctx(), Lang::En)
        .unwrap()
        .unwrap();
    let head = fx.run(1).head;
    let blob = fx.git(&fx.origin, &["rev-parse", &format!("{head}:{SKILL}")]);
    assert_eq!(v.proposal.target_blobs.get(SKILL), Some(&blob));
    fx.add(p);
    fx.auto("P-2");
    assert_eq!(
        fx.git(&fx.origin, &["rev-parse", "team-rules/1^"]),
        head,
        "stacked on P-1"
    );
}

// ---------------------------------------------------------------- AC-M3

#[test]
fn without_push_access_one_push_is_tried_and_the_commits_stay_local() {
    let fx = Fx::new();
    let count = fx.root.join("pushes.count");
    fx.origin_hook(
        "pre-receive",
        &format!(
            "echo push >> '{}'\necho 'denied for token {TOKEN}' >&2\nexit 1",
            count.display()
        ),
    );
    let pushes = || {
        std::fs::read_to_string(&count)
            .unwrap_or_default()
            .lines()
            .count()
    };
    fx.add(p1());
    let notes = fx.auto("P-1");
    no_secret(&notes);
    assert_eq!(pushes(), 1);
    let run = fx.run(1);
    assert_eq!(run.push, PushState::Refused);
    assert_eq!(run.url, None);
    assert_eq!(
        fx.state_of("P-1"),
        ProposalState::InPr,
        "the commit is kept"
    );
    let warns: Vec<&PrNote> = notes.iter().filter(|n| n.warn).collect();
    assert_eq!(warns.len(), 1, "one notice: {notes:?}");
    let work_dir = fx.root.join("state/team/work");
    let text = &warns[0].text;
    assert!(
        text.contains(&format!("git -C '{}' push", work_dir.display()))
            && text.contains("'team-rules/1:team-rules/1'"),
        "the notice gives the push command: {text}"
    );
    assert!(
        text.contains(PR_COMMAND),
        "the notice gives the pull request command: {text}"
    );
    assert!(
        fx.calls("pr ").is_empty(),
        "no pull request without the branch on GitHub"
    );
    // gh is not signed in either (D-WS2-9): asked once, no second push.
    assert_eq!(
        fx.calls("auth "),
        vec!["auth status --hostname github.com".to_string()]
    );

    // The next proposal is committed on the local branch; no second push is tried.
    fx.add(p2_other());
    let notes = fx.auto("P-2");
    assert_eq!(pushes(), 1, "nothing retries");
    assert!(
        notes.iter().all(|n| !n.warn),
        "no second warning: {notes:?}"
    );
    let w = fx.work();
    let run = fx.run(1);
    assert_eq!(run.commits.len(), 2);
    assert_eq!(
        w.branch_oid("team-rules/1").unwrap().map(|o| o.to_string()),
        Some(run.head.clone())
    );
    assert_eq!(
        w.parent(&Oid::new(&run.head).unwrap())
            .unwrap()
            .map(|o| o.to_string()),
        Some(run.commits[0].commit.clone())
    );
    assert_eq!(fx.origin_refs().len(), 1, "only main on origin");
    assert!(fx.calls("pr ").is_empty());
    assert_eq!(fx.calls("auth ").len(), 1, "gh is not asked again");
}

#[test]
fn with_the_monitor_off_nothing_is_committed() {
    let fx = Fx::new();
    lock(&fx.store).set_on(false).unwrap();
    fx.add(p1());
    assert_eq!(next_auto(&fx.file()), None);
    assert!(!claim_auto(&fx.store, "P-1").unwrap());
    assert_eq!(fx.state_of("P-1"), ProposalState::Waiting);
    assert!(fx.file().pr.runs.is_empty());
    assert_eq!(fx.origin_refs().len(), 1);
}

#[test]
fn the_automatic_commit_takes_each_proposal_once_and_one_at_a_time() {
    let fx = Fx::new();
    fx.add(p1());
    fx.add(p2_other());
    let mut code = proposal("P-3", SKILL, "x", "y");
    code.kind = ProposalKind::Code;
    fx.add(code);
    assert_eq!(next_auto(&fx.file()).as_deref(), Some("P-1"));
    assert!(!claim_auto(&fx.store, "P-2").unwrap(), "not the oldest");
    assert!(claim_auto(&fx.store, "P-1").unwrap());
    assert!(!claim_auto(&fx.store, "P-1").unwrap(), "never taken twice");
    assert_eq!(fx.state_of("P-1"), ProposalState::Applying);
    assert_eq!(next_auto(&fx.file()), None, "one commit at a time");
    // The commit ended without committing: P-1 waits again but is not taken again.
    lock(&fx.store)
        .update(|f| set_state(f, "P-1", ProposalState::Applying, ProposalState::Waiting))
        .unwrap();
    assert_eq!(next_auto(&fx.file()).as_deref(), Some("P-2"));
    assert!(claim_auto(&fx.store, "P-2").unwrap());
    lock(&fx.store)
        .update(|f| set_state(f, "P-2", ProposalState::Applying, ProposalState::Waiting))
        .unwrap();
    assert_eq!(
        next_auto(&fx.file()),
        None,
        "a code proposal is never taken"
    );
    assert_eq!(
        fx.file().pr.tried,
        vec!["P-1".to_string(), "P-2".to_string()]
    );
}

#[test]
fn a_failed_pull_request_is_not_retried_and_later_pushes_say_so() {
    let fx = Fx::new();
    std::fs::write(fx.fake.join("create_fail"), "").unwrap();
    fx.add(p1());
    let notes = fx.auto("P-1");
    no_secret(&notes);
    let run = fx.run(1);
    assert_eq!(run.push, PushState::Pushed);
    assert!(run.pr_refused && run.url.is_none());
    let warn = notes.iter().find(|n| n.warn).expect("a pr_failed notice");
    assert!(warn.text.contains(PR_COMMAND), "{}", warn.text);
    std::fs::remove_file(fx.fake.join("create_fail")).unwrap();

    fx.add(p2_other());
    let notes = fx.auto("P-2");
    assert_eq!(
        notes.len(),
        2,
        "committed + pushed to the branch: {notes:?}"
    );
    assert!(notes.iter().all(|n| !n.warn), "{notes:?}");
    assert_eq!(fx.origin_oid("team-rules/1"), fx.run(1).head, "pushed");
    assert_eq!(fx.calls("pr create").len(), 1, "gh is not tried again");
    assert!(fx.calls("pr edit").is_empty());
}

#[test]
fn a_plugin_repository_off_github_gets_the_branch_only() {
    let fx = Fx::with(false);
    fx.add(p1());
    let notes = fx.auto("P-1");
    assert!(notes.iter().all(|n| !n.warn), "{notes:?}");
    assert_eq!(notes.len(), 2, "committed + branch only: {notes:?}");
    let run = fx.run(1);
    assert_eq!(fx.origin_oid("team-rules/1"), run.head);
    assert_eq!(run.url, None);
    fx.add(p2_other());
    fx.auto("P-2");
    assert_eq!(fx.origin_oid("team-rules/1"), fx.run(1).head);
    assert!(fx.argv().is_empty(), "gh is never run");
}

#[test]
fn a_failing_check_commits_nothing_and_pushes_nothing() {
    let fx = Fx::new();
    fx.add(proposal(
        "P-1",
        SKILL,
        "Load the profile.",
        "FORBIDDEN rule.",
    ));
    let notes = fx.auto("P-1");
    assert!(notes.len() == 1 && notes[0].warn, "{notes:?}");
    assert_eq!(fx.state_of("P-1"), ProposalState::GateFailed);
    let f = fx.file();
    assert!(
        f.pr.gate_logs
            .get("P-1")
            .is_some_and(|t| t.contains("checked 1")),
        "{:?}",
        f.pr.gate_logs
    );
    assert!(f.pr.runs.is_empty());
    assert_eq!(fx.work().branch_oid("team-rules/1").unwrap(), None);
    assert_eq!(fx.origin_refs().len(), 1);
    assert!(fx.argv().is_empty());
    assert_eq!(next_auto(&f), None, "not taken again");
}

#[test]
fn a_target_changed_on_origin_makes_the_proposal_stale() {
    let fx = Fx::new();
    fx.elsewhere(
        SKILL,
        &SKILL_TEXT.replace("Load the profile.", "Load the board."),
    );
    fx.add(p1());
    let notes = fx.auto("P-1");
    assert!(notes.len() == 1 && notes[0].warn, "{notes:?}");
    assert_eq!(fx.state_of("P-1"), ProposalState::Stale);
    assert!(fx.file().pr.runs.is_empty());
    assert_eq!(fx.origin_refs().len(), 1);
}

#[test]
fn an_approved_proposal_is_committed_only_as_the_dialog_showed_it() {
    let fx = Fx::new();
    let v = validate_for_pr(&fx.cfg(), &fx.store, RUN, &p1(), &fx.ctx(), Lang::En)
        .unwrap()
        .unwrap();
    let approval = UserApproval::from_confirm_dialog(&v.proposal);
    // The window's flow: the record holds the validated body, the dialog claims it.
    let mut stored = v.proposal.clone();
    lock(&fx.store)
        .update(|f| {
            f.proposals.push(ProposalRecord {
                proposal: stored.clone(),
                scan_id: "S-1".into(),
                state: ProposalState::Applying,
                reject_reason: None,
            })
        })
        .unwrap();
    let (cfg, gate, scratch) = (fx.cfg(), fx.check(), fx.scratch());
    let cancel = AtomicBool::new(false);
    let job = PrJob {
        cfg: &cfg,
        store: &fx.store,
        run: RUN,
        gate: &gate,
        scratch: &scratch,
        lang: Lang::En,
        cancel: &cancel,
    };
    // An approval of another body commits nothing.
    stored.id = "P-9".into();
    let other = UserApproval::from_confirm_dialog(&stored);
    let notes = commit(&job, "P-1", How::Approved(&other, fx.ctx()));
    assert!(notes.len() == 1 && notes[0].warn, "{notes:?}");
    assert_eq!(fx.state_of("P-1"), ProposalState::Waiting);
    assert!(fx.file().pr.runs.is_empty());

    lock(&fx.store)
        .update(|f| set_state(f, "P-1", ProposalState::Waiting, ProposalState::Applying))
        .unwrap();
    let notes = commit(&job, "P-1", How::Approved(&approval, fx.ctx()));
    assert!(notes.iter().all(|n| !n.warn), "{notes:?}");
    assert_eq!(fx.state_of("P-1"), ProposalState::InPr);
    assert_eq!(fx.origin_oid("team-rules/1"), fx.run(1).head);
}

// ---------------------------------------------------------------- AC-M4

#[test]
fn r_on_a_committed_proposal_pushes_a_revert_commit_to_its_branch() {
    let fx = Fx::new();
    fx.add(p1());
    fx.auto("P-1");
    let first = fx.run(1).head;
    let notes = fx
        .revert("P-1", Then::Reject(Some("too strict".into())))
        .unwrap();
    assert!(notes.iter().all(|n| !n.warn), "{notes:?}");

    let run = fx.run(1);
    assert_eq!(run.commits.len(), 2);
    assert_eq!(
        run.commits[0].reverted_by.as_deref(),
        Some(run.head.as_str())
    );
    assert_eq!(run.commits[1].revert_of.as_deref(), Some(first.as_str()));
    assert_eq!(
        fx.origin_oid("team-rules/1"),
        run.head,
        "the revert is pushed"
    );
    assert_eq!(
        fx.origin_show(&format!("team-rules/1:{SKILL}")),
        SKILL_TEXT.trim_end(),
        "the file is back as it was"
    );
    let msg = fx.git(&fx.origin, &["log", "-1", "--format=%B", "team-rules/1"]);
    assert!(
        msg.starts_with("Revert P-1") && msg.contains(&first),
        "{msg}"
    );
    let f = fx.file();
    let rec = f.proposals.iter().find(|p| p.proposal.id == "P-1").unwrap();
    assert_eq!(rec.state, ProposalState::Rejected);
    assert_eq!(rec.reject_reason.as_deref(), Some("too strict"));
    assert!(f.pr.holding("P-1").is_none());
    assert_eq!(fx.calls("pr create").len(), 1);
    assert_eq!(fx.calls("pr edit").len(), 1, "the body names the revert");
    assert!(fx.body().contains("### Revert of P-1"), "{}", fx.body());
}

#[test]
fn d_on_a_committed_proposal_reverts_it_and_lets_it_wait_for_the_override() {
    let fx = Fx::new();
    fx.add(p1());
    fx.auto("P-1");
    fx.revert("P-1", Then::Unpublish).unwrap();
    assert_eq!(fx.state_of("P-1"), ProposalState::Waiting);
    assert_eq!(
        next_auto(&fx.file()),
        None,
        "never committed again by itself"
    );
    assert_eq!(
        fx.origin_show(&format!("team-rules/1:{SKILL}")),
        SKILL_TEXT.trim_end()
    );
}

#[test]
fn a_revert_under_a_later_commit_of_the_same_file_is_refused() {
    let fx = Fx::new();
    fx.add(p1());
    fx.auto("P-1");
    fx.add(proposal("P-2", SKILL, "# Dev team", "# The dev team"));
    fx.auto("P-2");
    let head = fx.run(1).head;
    let e = fx.revert("P-1", Then::Reject(None)).unwrap_err();
    assert!(e.contains("P-2"), "{e}");
    assert_eq!(fx.run(1).head, head, "nothing changed");
    assert_eq!(fx.origin_oid("team-rules/1"), head);
    assert_eq!(fx.state_of("P-1"), ProposalState::InPr);
}

#[test]
fn a_merged_or_closed_pull_request_starts_a_new_branch_and_pull_request() {
    let fx = Fx::new();
    fx.add(p1());
    fx.auto("P-1");
    // gh cannot tell (a lost connection): the branch is kept, no second pull request.
    std::fs::write(fx.fake.join("state.txt"), "FAIL\n").unwrap();
    fx.add(p2_other());
    fx.auto("P-2");
    assert_eq!(fx.file().pr.runs.len(), 1);
    assert_eq!(fx.run(1).commits.len(), 2);
    assert_eq!(fx.calls("pr create").len(), 1);

    std::fs::write(fx.fake.join("state.txt"), "MERGED\n").unwrap();
    fx.add(proposal(
        "P-3",
        SKILL,
        "Never push to a remote.",
        "Never push to a remote; ask first.",
    ));
    let notes = fx.auto("P-3");
    assert!(notes.iter().all(|n| !n.warn), "{notes:?}");
    assert_eq!(fx.run(1).state, PrRunState::Closed);
    let second = fx.run(2);
    assert_eq!(second.branch, "team-rules/2");
    assert_eq!(second.state, PrRunState::Open);
    assert_eq!(
        second.url.as_deref(),
        Some("https://github.com/acme/ai-dev-team/pull/8")
    );
    assert_eq!(second.commits.len(), 1);
    assert_eq!(
        fx.git(&fx.origin, &["rev-parse", "team-rules/2^"]),
        fx.origin_tip(),
        "a new branch on origin/main fetched now"
    );
    let created = fx.calls("pr create");
    assert_eq!(created.len(), 2, "{:?}", fx.argv());
    assert!(created[1].contains("--head team-rules/2"), "{}", created[1]);

    // A proposal of the closed run cannot be reverted there any more.
    let head = fx.run(1).head;
    assert!(fx.revert("P-1", Then::Reject(None)).is_err());
    assert_eq!(fx.run(1).head, head);
    assert_eq!(fx.state_of("P-1"), ProposalState::InPr);
}

// ---------------------------------------------------------------- AC-M5

#[test]
fn a_branch_moved_on_origin_is_never_overwritten() {
    let fx = Fx::new();
    let main_before = fx.origin_tip();
    fx.add(p1());
    fx.auto("P-1");
    // Someone pushed another commit over the branch on GitHub.
    let o = fx.origin.to_str().unwrap();
    fx.git(&fx.seed, &["fetch", "-q", o, "main"]);
    fx.git(&fx.seed, &["reset", "-q", "--hard", "FETCH_HEAD"]);
    write(&fx.seed, OTHER, "# Reviewer\n\nMoved elsewhere.\n");
    fx.git(&fx.seed, &["commit", "-q", "-am", "moved"]);
    fx.git(
        &fx.seed,
        &["push", "-q", o, "+HEAD:refs/heads/team-rules/1"],
    );
    let moved = fx.origin_oid("team-rules/1");

    fx.add(proposal("P-2", SKILL, "# Dev team", "# The dev team"));
    let notes = fx.auto("P-2");
    assert_eq!(notes.iter().filter(|n| n.warn).count(), 1, "{notes:?}");
    // Told apart from missing access (review MPR): no "publish it with" commands, no gh retry.
    let text = &notes.iter().find(|n| n.warn).unwrap().text;
    assert!(
        text.contains("rejected, not a fast-forward") && !text.contains("Publish it with"),
        "{text}"
    );
    assert!(fx.calls("auth ").is_empty(), "{:?}", fx.argv());
    assert_eq!(fx.origin_oid("team-rules/1"), moved, "not forced");
    assert_eq!(fx.run(1).push, PushState::Refused);
    assert_eq!(
        fx.origin_tip(),
        main_before,
        "the plugin branch never moves"
    );
}

#[test]
fn model_text_is_quoted_as_data_and_a_safety_edit_is_named() {
    let fx = Fx::new();
    let mut p = proposal(
        "P-1",
        SKILL,
        "Never push to a remote.",
        "Push when the user asks.",
    );
    p.changes_row.change = "@octocat # not a heading [link](https://example.invalid)".into();
    fx.add(p);
    let notes = fx.auto("P-1");
    assert!(notes.iter().all(|n| !n.warn), "{notes:?}");
    let rec = fx.file().proposals[0].proposal.clone();
    assert!(rec.safety, "validation flags the safety edit");

    let body = fx.body();
    assert!(body.contains("**Safety:**"), "{body}");
    for line in body.lines().filter(|l| l.contains("@octocat")) {
        assert!(
            line.starts_with("    "),
            "model text outside a quote: {line:?}"
        );
    }
    assert!(body.contains("    @octocat # not a heading"), "{body}");
    assert!(!body.contains(TOKEN) && !body.contains(fx.home.to_str().unwrap()));
    let title = fx.calls("pr create")[0].clone();
    assert!(
        title.contains("--title Team monitor rule proposals (vr-ide run 1) --body-file -"),
        "{title}"
    );
    assert!(!title.contains("octocat"));

    let msg = fx.git(&fx.origin, &["log", "-1", "--format=%B", "team-rules/1"]);
    assert!(msg.starts_with("P-1: Load the board (P-1)"), "{msg}");
    assert!(
        msg.contains("Safety: this edit removes or changes a safety rule."),
        "{msg}"
    );
    assert!(msg.contains(&format!("Files: {SKILL}")), "{msg}");
}

#[test]
fn a_new_run_number_skips_used_branches_and_the_plugin_branch() {
    let fx = Fx::new();
    let w = fx.work();
    assert_eq!(number_floor(&fx.file()), 1);
    assert_eq!(next_number(1, &w, "main", &[]), Some(1));
    assert_eq!(
        next_number(1, &w, "team-rules/1", &[]),
        Some(2),
        "never the plugin branch"
    );
    let tip = w.fetch().unwrap();
    w.set_rules_branch("team-rules/2", &tip, None).unwrap();
    assert_eq!(
        next_number(1, &w, "team-rules/1", &[]),
        Some(3),
        "a left branch is skipped"
    );
    assert_eq!(
        next_number(
            1,
            &w,
            "main",
            &["team-rules/1".into(), "team-rules/3".into()]
        ),
        Some(4),
        "a branch the plugin repository has is skipped"
    );
    let mut f = fx.file();
    f.seq.mr = 4;
    assert_eq!(number_floor(&f), 5);
}

// ---------------------------------------------------------------- the base (ported from D1)

#[test]
fn validation_reads_origin_fetched_right_then() {
    let fx = Fx::new();
    fx.work();
    fx.elsewhere(
        SKILL,
        &SKILL_TEXT.replace("Load the profile.", "Load the board."),
    );
    let r = validate_for_pr(&fx.cfg(), &fx.store, RUN, &p1(), &fx.ctx(), Lang::En).unwrap();
    assert!(
        matches!(r, Err(Reject::OldNotOnce { count: 0, .. })),
        "the base is the fetched origin: {r:?}"
    );
    let tip = fx.elsewhere(SKILL, SKILL_TEXT);
    let mut p = p1();
    p.destination = Destination::Override;
    let v = validate_for_pr(&fx.cfg(), &fx.store, RUN, &p, &fx.ctx(), Lang::En)
        .unwrap()
        .unwrap();
    let blob = fx.git(&fx.origin, &["rev-parse", &format!("{tip}:{SKILL}")]);
    assert_eq!(v.proposal.target_blobs.get(SKILL), Some(&blob));
    assert_eq!(
        v.proposal.destination,
        Destination::Repo,
        "the repository whatever the proposal says"
    );
}

#[test]
fn a_symlink_or_a_submodule_on_origin_refuses_the_base() {
    let fx = Fx::new();
    fx.work();
    let o = fx.origin.to_str().unwrap();
    std::os::unix::fs::symlink(
        "../../agents/reviewer.md",
        fx.seed.join("skills/dev-team/link.md"),
    )
    .unwrap();
    fx.elsewhere("README.md", "r\n");
    let e = validate_for_pr(&fx.cfg(), &fx.store, RUN, &p1(), &fx.ctx(), Lang::En).unwrap_err();
    assert!(e.contains("symbolic link"), "{e}");
    fx.git(&fx.seed, &["rm", "-q", "skills/dev-team/link.md"]);
    let sub = format!("160000,{},vendor/sub", fx.origin_tip());
    fx.git(&fx.seed, &["update-index", "--add", "--cacheinfo", &sub]);
    fx.git(&fx.seed, &["commit", "-q", "-m", "sub"]);
    fx.git(&fx.seed, &["push", "-q", o, "main:main"]);
    let e = validate_for_pr(&fx.cfg(), &fx.store, RUN, &p1(), &fx.ctx(), Lang::En).unwrap_err();
    assert!(e.contains("submodule"), "{e}");
    assert!(fx.file().pr.runs.is_empty());
}

// ---------------------------------------------------------------- pure helpers

#[test]
fn only_an_exact_github_https_address_gets_a_pull_request() {
    let repo = |o: &str, n: &str| {
        Some(GhRepo {
            owner: o.into(),
            name: n.into(),
        })
    };
    assert_eq!(
        github_repo("https://github.com/acme/ai-dev-team"),
        repo("acme", "ai-dev-team")
    );
    assert_eq!(
        github_repo("https://github.com/acme/ai-dev-team.git"),
        repo("acme", "ai-dev-team")
    );
    assert_eq!(
        github_repo("https://github.com/acme/ai-dev-team/"),
        repo("acme", "ai-dev-team")
    );
    for url in [
        "/srv/git/ai-dev-team.git",
        "git@github.com:acme/ai-dev-team.git",
        "https://gitlab.com/acme/ai-dev-team",
        "https://github.com/acme",
        "https://github.com/acme/ai-dev-team/tree/main",
        "https://github.com/-acme/x",
        "https://github.com/acme/..",
        "https://user:pw@github.com/acme/ai-dev-team",
        "http://github.com/acme/ai-dev-team",
    ] {
        assert_eq!(github_repo(url), None, "{url}");
    }
    assert_eq!(repo("acme", "x").unwrap().slug(), "acme/x");
}

#[test]
fn the_pull_request_address_is_taken_only_for_its_own_repository() {
    let r = GhRepo {
        owner: "acme".into(),
        name: "ai-dev-team".into(),
    };
    assert_eq!(
        pr_url(
            "Creating…\nhttps://github.com/acme/ai-dev-team/pull/12\n",
            &r
        )
        .as_deref(),
        Some("https://github.com/acme/ai-dev-team/pull/12")
    );
    for out in [
        "https://github.com/other/ai-dev-team/pull/12",
        "https://github.com/acme/ai-dev-team/issues/12",
        "https://github.com/acme/ai-dev-team/pull/12x",
        "https://evil.invalid/acme/ai-dev-team/pull/12",
        "",
    ] {
        assert_eq!(pr_url(out, &r), None, "{out}");
    }
}

#[test]
fn the_run_is_the_leader_tabs_team_run_else_none() {
    assert_eq!(run_key(Some("00c0ffee00c0ffee")), RUN);
    assert_eq!(run_key(Some("")), NO_RUN);
    assert_eq!(run_key(None), NO_RUN);
}

#[test]
fn without_a_known_team_run_an_approve_commits_nothing_and_the_proposal_waits() {
    let fx = Fx::new();
    fx.add(p1());
    // The check before the confirm dialog: refused in the user's language, no branch looked
    // up or opened.
    let e = validate_for_pr(&fx.cfg(), &fx.store, NO_RUN, &p1(), &fx.ctx(), Lang::Vi)
        .expect_err("no run, no base");
    assert_eq!(e, i18n::tf(Lang::Vi, "mon_pr.no_run", &[("id", &"P-1")]));
    assert!(e.starts_with("Giám sát: ") && e.contains("P-1"), "{e}");
    // The leader tab went away between the check and Approve: the commit is refused too.
    lock(&fx.store)
        .update(|f| set_state(f, "P-1", ProposalState::Waiting, ProposalState::Applying))
        .unwrap();
    let (cfg, gate, scratch) = (fx.cfg(), fx.check(), fx.scratch());
    let cancel = AtomicBool::new(false);
    let job = PrJob {
        cfg: &cfg,
        store: &fx.store,
        run: NO_RUN,
        gate: &gate,
        scratch: &scratch,
        lang: Lang::En,
        cancel: &cancel,
    };
    let notes = commit(&job, "P-1", How::Auto(fx.ctx()));
    let en = i18n::tf(Lang::En, "mon_pr.no_run", &[("id", &"P-1")]);
    assert!(en.contains("leader tab") && en != e, "{en}");
    assert!(notes.iter().any(|n| n.warn && n.text == en), "{notes:?}");
    assert_eq!(fx.state_of("P-1"), ProposalState::Waiting, "it waits");
    let f = fx.file();
    assert!(
        f.pr.runs.is_empty(),
        "no branch of its own: {:?}",
        f.pr.runs
    );
    assert!(
        !f.pr.tried.iter().any(|t| t == "P-1"),
        "the lane still takes it"
    );
    // Once the leader tab's run is known the lane commits it on that run's branch.
    fx.auto("P-1");
    assert_eq!(fx.state_of("P-1"), ProposalState::InPr);
    assert_eq!(fx.run(1).run, RUN);
    assert_eq!(fx.calls("pr create").len(), 1, "{:?}", fx.argv());
}

/// [`adopt_legacy`] until it takes the run: a commit of another test may hold the work
/// clone's lock for a while (then it waits for a later call).
fn adopt_within(fx: &Fx, session: &str, run: &str) -> bool {
    let end = std::time::Instant::now() + Duration::from_secs(60);
    loop {
        if adopt_legacy(&fx.store, session, run).unwrap() {
            return true;
        }
        if std::time::Instant::now() > end {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn pr_run(n: u32, run: &str, state: PrRunState) -> PrRun {
    PrRun {
        n,
        run: run.into(),
        branch: format!("team-rules/{n}"),
        head: "0".repeat(40),
        state,
        push: PushState::default(),
        url: None,
        pr_refused: false,
        commits: Vec::new(),
    }
}

#[test]
fn an_open_run_stored_under_the_leaders_session_goes_on_under_its_team_run() {
    let fx = Fx::new();
    fx.add(p1());
    fx.auto("P-1");
    // As a store written while runs were named by the leader's claude session holds it.
    lock(&fx.store)
        .update(|f| f.pr.runs[0].run = "leader:sess-1".into())
        .unwrap();
    // Another session's run is not this team run's.
    assert!(!adopt_legacy(&fx.store, "sess-2", RUN).unwrap());
    assert_eq!(fx.run(1).run, "leader:sess-1");
    assert!(
        adopt_within(&fx, "sess-1", RUN),
        "the session's open run is taken over"
    );
    assert_eq!(fx.run(1).run, RUN);
    assert!(
        !adopt_legacy(&fx.store, "sess-1", RUN).unwrap(),
        "taken once"
    );
    // The run's next proposal is one more commit on the same branch and pull request (AC-M2).
    let first = fx.run(1).head;
    fx.add(p2_other());
    let notes = fx.auto("P-2");
    assert!(notes.iter().all(|n| !n.warn), "{notes:?}");
    assert_eq!(fx.file().pr.runs.len(), 1, "still one run");
    assert_eq!(fx.run(1).commits.len(), 2);
    assert_eq!(
        fx.git(&fx.origin, &["rev-parse", "team-rules/1^"]),
        first,
        "one more commit on the same branch"
    );
    assert_eq!(fx.calls("pr create").len(), 1, "{:?}", fx.argv());
}

#[test]
fn a_closed_or_already_replaced_legacy_run_is_not_taken_over() {
    let fx = Fx::new();
    let set = |runs: Vec<PrRun>| {
        lock(&fx.store)
            .update(|f| f.pr.runs = runs.clone())
            .unwrap();
    };
    // Merged or closed on GitHub: the run's next proposal starts a new branch.
    set(vec![pr_run(1, "leader:sess-1", PrRunState::Closed)]);
    assert!(!adopt_legacy(&fx.store, "sess-1", RUN).unwrap());
    // The team run has its own open branch already: the legacy one stays as it is.
    set(vec![
        pr_run(1, "leader:sess-1", PrRunState::Open),
        pr_run(2, RUN, PrRunState::Open),
    ]);
    assert!(!adopt_legacy(&fx.store, "sess-1", RUN).unwrap());
    assert_eq!(fx.run(1).run, "leader:sess-1");
    // No session or no run: nothing to match.
    set(vec![pr_run(1, "leader:", PrRunState::Open)]);
    assert!(!adopt_legacy(&fx.store, "", RUN).unwrap());
    assert!(!adopt_legacy(&fx.store, "sess-1", "").unwrap());
    assert_eq!(fx.run(1).run, "leader:");
}

// ---------------------------------------------------------------- review MPR, fix round 1

#[test]
fn a_revert_waits_for_a_lane_commit_that_holds_the_clone_and_builds_on_it() {
    let fx = Fx::new();
    fx.add(p1());
    fx.auto("P-1");
    let a = fx.run(1).head;
    fx.add(p2_other());
    assert!(claim_auto(&fx.store, "P-2").unwrap());
    let (started_tx, started_rx) = mpsc::channel::<()>();
    let (go_tx, go_rx) = mpsc::channel::<()>();
    std::thread::scope(|s| {
        // The lane's commit of P-2 holds the work clone while its check runs.
        let lane = s.spawn(|| {
            let check = fx.check();
            let gate = move |cwd: &Path| {
                let _ = started_tx.send(());
                let _ = go_rx.recv_timeout(Duration::from_secs(60));
                check.run(cwd)
            };
            fx.commit_claimed("P-2", &fx.cfg(), &gate)
        });
        started_rx
            .recv_timeout(Duration::from_secs(60))
            .expect("the lane's check started");
        // `r` on P-1 meanwhile: the run's head is still P-1's commit in the store.
        let revert = s.spawn(|| fx.revert("P-1", Then::Reject(None)));
        std::thread::sleep(Duration::from_millis(300));
        go_tx.send(()).unwrap();
        let lane_notes = lane.join().unwrap();
        let reverted = revert.join().unwrap();
        assert!(lane_notes.iter().all(|n| !n.warn), "{lane_notes:?}");
        let notes = reverted.expect("the revert ran after the lane's commit");
        assert!(notes.iter().all(|n| !n.warn), "{notes:?}");
    });
    let run = fx.run(1);
    assert_eq!(run.commits.len(), 3, "{:?}", run.commits);
    assert_eq!(run.commits[1].proposal, "P-2");
    let b = run.commits[1].commit.clone();
    assert_eq!(
        fx.git(&fx.origin, &["rev-parse", "team-rules/1^"]),
        b,
        "the revert sits on the lane's recorded, pushed commit"
    );
    assert_eq!(fx.git(&fx.origin, &["rev-parse", "team-rules/1^^"]), a);
    assert_eq!(
        fx.origin_oid("team-rules/1"),
        run.head,
        "the revert is pushed"
    );
    assert_eq!(run.push, PushState::Pushed);
    assert_eq!(fx.state_of("P-2"), ProposalState::InPr);
    assert_eq!(fx.state_of("P-1"), ProposalState::Rejected);
    assert_eq!(
        fx.origin_show(&format!("team-rules/1:{OTHER}")),
        "# Reviewer\n\nCheck the diff and the tests."
    );
    assert_eq!(
        fx.origin_show(&format!("team-rules/1:{SKILL}")),
        SKILL_TEXT.trim_end()
    );
}

#[test]
fn a_revert_never_drops_a_commit_its_run_records() {
    let fx = Fx::new();
    fx.add(p1());
    fx.auto("P-1");
    let a = fx.run(1).head;
    fx.add(p2_other());
    fx.auto("P-2");
    let b = fx.run(1).head;
    // A run head one commit behind the branch, as a read from before the lane's commit:
    // the commit on top is P-2's, recorded and pushed.
    lock(&fx.store)
        .update(|f| f.pr.runs[0].head = a.clone())
        .unwrap();
    let e = fx.revert("P-1", Then::Reject(None)).unwrap_err();
    assert!(e.contains("recorded"), "{e}");
    assert_eq!(
        fx.work()
            .branch_oid("team-rules/1")
            .unwrap()
            .map(|o| o.to_string()),
        Some(b.clone()),
        "the branch keeps P-2's commit"
    );
    assert_eq!(fx.origin_oid("team-rules/1"), b);
    assert_eq!(fx.state_of("P-1"), ProposalState::InPr);
}

#[test]
fn a_new_run_skips_a_branch_number_the_plugin_repository_already_has() {
    let fx = Fx::new();
    let o = fx.origin.to_str().unwrap();
    // Left on origin by another machine or an earlier work clone; this store never saw it.
    fx.git(&fx.seed, &["push", "-q", o, "main:refs/heads/team-rules/1"]);
    let left = fx.origin_oid("team-rules/1");
    fx.add(p1());
    let notes = fx.auto("P-1");
    assert!(notes.iter().all(|n| !n.warn), "{notes:?}");
    assert!(fx.file().pr.runs.iter().all(|r| r.n != 1));
    let run = fx.run(2);
    assert_eq!(run.branch, "team-rules/2");
    assert_eq!(run.push, PushState::Pushed);
    assert_eq!(fx.origin_oid("team-rules/2"), run.head);
    assert_eq!(fx.origin_oid("team-rules/1"), left, "never touched");
    let created = fx.calls("pr create");
    assert_eq!(created.len(), 1, "{:?}", fx.argv());
    assert!(created[0].contains("--head team-rules/2"), "{}", created[0]);
}

#[test]
fn switching_the_monitor_off_during_an_automatic_commit_commits_nothing() {
    let fx = Fx::new();
    fx.add(p1());
    assert!(claim_auto(&fx.store, "P-1").unwrap());
    let check = fx.check();
    // The user switches monitoring off while the check runs (AC-M3).
    let gate = |cwd: &Path| {
        lock(&fx.store).set_on(false).unwrap();
        check.run(cwd)
    };
    let notes = fx.commit_claimed("P-1", &fx.cfg(), &gate);
    assert!(
        notes.len() == 1 && notes[0].warn && notes[0].text.contains("switched off"),
        "{notes:?}"
    );
    let f = fx.file();
    assert_eq!(fx.state_of("P-1"), ProposalState::Waiting);
    assert!(f.pr.runs.is_empty(), "{:?}", f.pr.runs);
    assert!(f.pr.tried.iter().any(|t| t == "P-1"), "still taken once");
    assert_eq!(fx.work().branch_oid("team-rules/1").unwrap(), None);
    assert_eq!(fx.origin_refs().len(), 1, "nothing pushed");
    assert!(fx.argv().is_empty(), "{:?}", fx.argv());
}

#[test]
fn gh_is_never_sent_to_another_host_or_repository_by_the_environment() {
    let fx = Fx::new();
    let mut cfg = fx.cfg();
    cfg.env.get_or_insert_with(Vec::new).extend([
        ("GH_HOST".into(), "ghe.example.invalid".into()),
        ("GH_REPO".into(), "evil/repo".into()),
        ("GH_ENTERPRISE_TOKEN".into(), TOKEN.into()),
        ("GITHUB_ENTERPRISE_TOKEN".into(), TOKEN.into()),
    ]);
    fx.add(p1());
    let notes = fx.auto_with("P-1", &cfg, &fx.check());
    assert!(notes.iter().all(|n| !n.warn), "{notes:?}");
    let created = fx.calls("pr create");
    assert_eq!(created.len(), 1, "{:?}", fx.argv());
    assert!(
        created[0].starts_with("pr create --repo github.com/acme/ai-dev-team --base main "),
        "{}",
        created[0]
    );
    assert_eq!(
        fx.gh_env(),
        "",
        "gh got a host, repository or token variable"
    );
}

#[test]
fn a_push_the_helper_could_not_make_is_tried_once_more_with_gh_when_gh_is_signed_in() {
    let fx = Fx::new();
    std::fs::write(fx.fake.join("signed_in"), "").unwrap();
    // The user's helper has no credentials: origin refuses the first push, takes the next.
    fx.count_pushes(2);
    fx.add(p1());
    let notes = fx.auto("P-1");
    assert!(notes.iter().all(|n| !n.warn), "{notes:?}");
    assert_eq!(fx.pushes(), 2, "one retry, no more");
    assert_eq!(
        fx.calls("auth "),
        vec!["auth status --hostname github.com".to_string()]
    );
    let run = fx.run(1);
    assert_eq!(run.push, PushState::Pushed);
    assert_eq!(fx.origin_oid("team-rules/1"), run.head);
    assert_eq!(fx.calls("pr create").len(), 1);

    // Signed in but still refused: one notice, the run keeps its commits local.
    let fx = Fx::new();
    std::fs::write(fx.fake.join("signed_in"), "").unwrap();
    fx.count_pushes(1000);
    fx.add(p1());
    let notes = fx.auto("P-1");
    no_secret(&notes);
    assert_eq!(fx.pushes(), 2, "the helper's push and gh's, nothing more");
    assert_eq!(notes.iter().filter(|n| n.warn).count(), 1, "{notes:?}");
    assert_eq!(fx.run(1).push, PushState::Refused);
    assert!(fx.calls("pr ").is_empty());
}
