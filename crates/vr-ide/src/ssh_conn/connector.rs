//! The reconnect side of a saved connection that is up: the vr-remote connector its supervisor
//! runs after a drop, and the [`Restarter`] that starts the connection's headless master again
//! when it is gone. Each restart is built afresh: a new askpass server with a new token, the new
//! master's pid admitted before its login is awaited (SEC-S2-15), and its prompts answered by
//! the grant policy of an automatic connect: the stored or held secret once, never a question to
//! the user, a host key question refused (SEC-S2-19). A restart that needs the user stops the
//! reconnect cycle with the matching [`LoginStop`].

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::thread;
use std::time::Duration;

use vr_remote::error::ConnectError;
use vr_remote::remote::{FailReason, LoginStop};
use vr_remote::ssh::install::ConnectOptions;
use vr_remote::ssh::master::{Master, MasterSpec};
use vr_remote::supervisor::{Connector, RestartFn, SshConnector, Stop};

use super::askpass::{Decision, GHost, Grants, PromptClass, Refusal};
use super::attempt::{self, Backend, MasterHandle, OwnLinesNow, Question, Questions};
use super::model::{SavedConnection, Secret, SecretKind, SecretStore, StoreError};
use super::secret_store::{self, GrantError};
use crate::remote::connect::Link;

/// How often a restart's askpass server is read for questions.
const POLL: Duration = Duration::from_millis(50);

/// The masters of one live connection, oldest first; the last one is the current master. The
/// registry and the connection's restarter share it; the connection's end ends every one.
pub type Masters = Arc<Mutex<Vec<Box<dyn MasterHandle>>>>;

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// Where a live connection's reconnect connector and master starts come from; tests set their
/// own on the registry.
pub trait Connectors: Send + Sync {
    /// The connector of the connection on `link` with `opts`; `restart` starts its master again.
    fn connector(
        &self,
        link: &Link,
        opts: ConnectOptions,
        restart: Box<RestartFn>,
    ) -> Box<dyn Connector>;
    /// Starts a headless master with `spec` on `link` and waits for its login; `spawned` sees it
    /// as soon as it runs, before the wait.
    fn start_master(
        &self,
        link: &Link,
        spec: &MasterSpec,
        stop: &Stop,
        spawned: &mut dyn FnMut(&dyn MasterHandle),
    ) -> Result<Box<dyn MasterHandle>, FailReason>;
}

/// The real ones: vr-remote's [`SshConnector`] and `start_master`.
#[derive(Debug, Default, Clone, Copy)]
pub struct SshConnectors;

impl Connectors for SshConnectors {
    fn connector(
        &self,
        link: &Link,
        opts: ConnectOptions,
        restart: Box<RestartFn>,
    ) -> Box<dyn Connector> {
        let c = SshConnector::new(link.ep.clone(), link.cm.clone(), opts);
        Box::new(c.with_master(restart))
    }

    fn start_master(
        &self,
        link: &Link,
        spec: &MasterSpec,
        stop: &Stop,
        spawned: &mut dyn FnMut(&dyn MasterHandle),
    ) -> Result<Box<dyn MasterHandle>, FailReason> {
        let mut seen = |m: &Master| spawned(m);
        let m = vr_remote::supervisor::start_master(&link.ep, &link.cm, spec, stop, &mut seen)?;
        Ok(Box::new(m))
    }
}

/// A secret the keyring did not take, copied for the restarts of this connection.
pub struct HeldCopy {
    pub kind: SecretKind,
    pub binding: [u8; 32],
    pub secret: Secret,
}

/// The held secret of one live connection, shared by the registry (which drops it on an auth
/// failure, a binding Edit or a removal) and the connection's restarts (which read it at each
/// prompt).
pub type SharedHeld = Arc<Mutex<Option<HeldCopy>>>;

/// Why a restart that stopped with [`LoginStop::NeedsInput`] sent nothing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Unanswered {
    /// The server or a jump host asked for something vr-ide never answers.
    #[default]
    Other,
    NoSecret,
    /// The prompt is not the one of the connection's own sign-in.
    WrongKind,
}

/// What [`LoginStop`] cannot say of the last refused restart; written whole at each one, before
/// the stop shows, so nothing of an earlier stop is left in it.
#[derive(Debug, Clone, Default)]
pub struct LastStop {
    pub why: Unanswered,
    /// ssh's names for the host, unless its refused key is one `ssh-keygen -R` does not remove
    /// ([`attempt::in_plain_known_hosts`]).
    pub names: Option<GHost>,
}

pub type SharedStop = Arc<Mutex<LastStop>>;

/// The IDE side of one live connection's master restarts, run on its supervisor's thread.
pub struct Restarter {
    pub link: Link,
    pub entry: SavedConnection,
    pub backend: Arc<dyn Backend>,
    pub connectors: Arc<dyn Connectors>,
    pub masters: Masters,
    pub secrets: Arc<OnceLock<Arc<dyn SecretStore>>>,
    pub held: SharedHeld,
    /// The state folder of the saved-connection store: a binding mismatch is checked against the
    /// entry saved there now before a secret is deleted (SEC-S2-9).
    pub state_dir: Option<std::path::PathBuf>,
    pub last: SharedStop,
    /// Restarts so far; each one's questions carry its number.
    pub n: u64,
}

/// What a restart's answers decided, shared with its answer thread.
#[derive(Default)]
struct Answers {
    /// The first stop decided wins, except a jump host's, which a later prompt of the master
    /// itself replaces ([`answer`]).
    verdict: Mutex<Option<(LoginStop, Unanswered)>>,
    granted: AtomicBool,
}

impl Answers {
    fn set(&self, stop: LoginStop) {
        lock(&self.verdict).get_or_insert((stop, Unanswered::Other));
    }

    fn set_unanswered(&self, why: Unanswered) {
        lock(&self.verdict).get_or_insert((LoginStop::NeedsInput { jump: false }, why));
    }
}

impl Restarter {
    /// One restart (see the module text). Masters that are gone are let go first; the new one
    /// joins [`Masters`] once its login succeeded. A refusal decided by the answers wins over
    /// how the master ended, except an end read as an SSHFP mismatch.
    pub fn restart(&mut self, stop: &Stop) -> Result<(), FailReason> {
        lock(&self.masters).retain(|m| !m.exited());
        if stop.is_set() {
            return Err(FailReason::Connect(ConnectError::Cancelled));
        }
        let other = || FailReason::Login(LoginStop::Other);
        let cm_dir = (self.link.cm.socket())
            .and_then(std::path::Path::parent)
            .map(std::path::Path::to_path_buf)
            .ok_or_else(other)?;
        let exe = self.backend.askpass_exe().map_err(|_| other())?;
        let questions = self.backend.questions(&cm_dir).map_err(|_| other())?;
        self.n += 1;
        let n = self.n;
        let spec = MasterSpec {
            auth: super::registry::master_auth(&self.entry.auth),
            connect_timeout: attempt::CONNECT_TIMEOUT,
            env: questions.master_env(&exe),
        };
        let questions: Arc<Mutex<Box<dyn Questions>>> = Arc::new(Mutex::new(questions));
        let answers = Arc::new(Answers::default());
        let done = Arc::new(AtomicBool::new(false));
        self.answer_on_thread(n, &questions, &answers, &done);
        let entry = &self.entry;
        let mut target: Option<(GHost, OwnLinesNow)> = None;
        let mut spawned = |m: &dyn MasterHandle| match m.names() {
            Ok(names) => {
                lock(&questions).register(m.pid(), n, entry, &names);
                target = Some((names, m.own_lines_now()));
            }
            // Without ssh's names no prompt can be matched: nothing is admitted.
            Err(_) => answers.set(LoginStop::Other),
        };
        let started = self
            .connectors
            .start_master(&self.link, &spec, stop, &mut spawned);
        done.store(true, Ordering::SeqCst);
        match started {
            Ok(m) => {
                // Looked at under the lock the connection's end takes after the stop: a master
                // that came up while the connection ends is ended here, never left behind.
                let mut masters = lock(&self.masters);
                if stop.is_set() {
                    drop(masters);
                    m.end(&self.link);
                    return Err(FailReason::Connect(ConnectError::Cancelled));
                }
                masters.push(m);
                Ok(())
            }
            Err(e @ FailReason::Connect(ConnectError::Cancelled)) => Err(e),
            Err(e) => {
                // ssh's own SSHFP line before its refusal is the reason; the answers only refused
                // the host key question, as every restart does.
                let decided = match e {
                    FailReason::Login(LoginStop::HostKeyDnsMismatch) => None,
                    _ => lock(&answers.verdict).take(),
                };
                let (e, why) = match decided {
                    Some((stop, why)) => (FailReason::Login(stop), why),
                    None => (e, Unanswered::Other),
                };
                let names = target
                    .filter(|(_, own)| attempt::in_plain_known_hosts(&own()))
                    .map(|(names, _)| names);
                *lock(&self.last) = LastStop { why, names };
                Err(e)
            }
        }
    }

    /// Answers the questions of restart `n` on a thread of its own until `done` (a keyring
    /// lookup may take its unlock wait). The thread holds the askpass server, which stops
    /// listening when the thread ends.
    fn answer_on_thread(
        &self,
        n: u64,
        questions: &Arc<Mutex<Box<dyn Questions>>>,
        answers: &Arc<Answers>,
        done: &Arc<AtomicBool>,
    ) {
        let (questions, answers, done) = (questions.clone(), answers.clone(), done.clone());
        let entry = self.entry.clone();
        let held = self.held.clone();
        let state_dir = self.state_dir.clone();
        let secrets = self.secrets.clone();
        let _ = thread::Builder::new()
            .name("vr-ide-ssh-restart-askpass".into())
            .spawn(move || {
                let mut grants = Grants::new(&entry.auth, false);
                loop {
                    let finished = done.load(Ordering::SeqCst);
                    let asked = lock(&questions).poll();
                    for q in asked {
                        let ctx = AnswerCtx {
                            n,
                            entry: &entry,
                            held: &held,
                            state_dir: state_dir.as_deref(),
                            secrets: &secrets,
                            answers: &answers,
                        };
                        answer(&ctx, &mut grants, q);
                    }
                    if finished {
                        return;
                    }
                    thread::sleep(POLL);
                }
            });
    }
}

struct AnswerCtx<'a> {
    n: u64,
    entry: &'a SavedConnection,
    held: &'a SharedHeld,
    state_dir: Option<&'a std::path::Path>,
    secrets: &'a Arc<OnceLock<Arc<dyn SecretStore>>>,
    answers: &'a Answers,
}

/// One question of a restarted master. The verdict is recorded before the refusal is sent, so
/// the master's end never comes before it.
fn answer(ctx: &AnswerCtx<'_>, grants: &mut Grants, q: Question) {
    if q.attempt != ctx.n {
        let _ = q.reply.refuse();
        return;
    }
    // A prompt of the master itself shows that the jump connection is up: a jump host's refused
    // prompt is then not why the restart ends, and the master's own failure is the one shown.
    if q.class != PromptClass::JumpHost {
        let mut verdict = lock(&ctx.answers.verdict);
        if matches!(*verdict, Some((LoginStop::NeedsInput { jump: true }, _))) {
            *verdict = None;
        }
    }
    let why = match grants.decide(&q.class) {
        Decision::Secret(kind) => return give_secret(ctx, kind, q),
        Decision::AskHostKey { .. } => Refusal::HostKeyNotUserStarted,
        Decision::Refuse(why) => why,
    };
    let granted = ctx.answers.granted.load(Ordering::SeqCst);
    match why {
        Refusal::OtherBuild => ctx.answers.set(LoginStop::Other),
        Refusal::NotAsked => ctx.answers.set(LoginStop::NeedsInput { jump: false }),
        // A jump host's prompt: only the saved host's own prompts are answered (SEC-S2-19).
        Refusal::JumpHost => ctx.answers.set(LoginStop::NeedsInput { jump: true }),
        Refusal::DefaultAuth | Refusal::WrongSecret if !granted => {
            ctx.answers.set_unanswered(Unanswered::WrongKind);
        }
        Refusal::DefaultAuth | Refusal::WrongSecret | Refusal::SecondSecret => {}
        Refusal::HostKeyNotUserStarted | Refusal::HostKeyAfterSecret | Refusal::SecondHostKey => {
            ctx.answers.set(LoginStop::HostKeyUnknown)
        }
    }
    let _ = q.reply.refuse();
}

/// The secret for a password or passphrase prompt: the held copy (as the registry has it now)
/// when its binding matches the entry, else the keyring's ([`secret_store::grant_current`]: a
/// secret bound to a newer saved entry is neither given nor deleted); without one the restart
/// needs the user.
fn give_secret(ctx: &AnswerCtx<'_>, kind: SecretKind, q: Question) {
    if super::registry::expected_kind(&ctx.entry.auth) != Some(kind) {
        ctx.answers.set_unanswered(Unanswered::WrongKind);
        let _ = q.reply.refuse();
        return;
    }
    let binding = secret_store::binding(ctx.entry, kind);
    let held = (lock(ctx.held).as_ref())
        .filter(|h| h.kind == kind && h.binding == binding)
        .map(|h| Secret::new(h.secret.expose().to_vec()));
    let secret = match held {
        Some(s) => Ok(Some(s)),
        None => {
            let store = ctx.secrets.get_or_init(secret_store::open).clone();
            secret_store::grant_current(&*store, ctx.entry, kind, ctx.state_dir)
        }
    };
    match secret {
        Ok(Some(s)) => {
            ctx.answers.granted.store(true, Ordering::SeqCst);
            let _ = q.reply.secret(s);
        }
        Ok(None)
        | Err(
            GrantError::Mismatch { .. }
            | GrantError::Newer { .. }
            | GrantError::Store(StoreError::Absent),
        ) => {
            ctx.answers.set_unanswered(Unanswered::NoSecret);
            let _ = q.reply.refuse();
        }
        Err(GrantError::Store(_)) => {
            ctx.answers.set(LoginStop::KeyringLocked);
            let _ = q.reply.refuse();
        }
    }
}
