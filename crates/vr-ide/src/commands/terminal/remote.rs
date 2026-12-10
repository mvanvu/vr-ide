//! Terminals of an SSH workspace (R24, AC-R9, AC-R15): the program runs in a PTY on the server
//! (`Remote::spawn_pty`) and vr-term's emulator runs here over its two pipes.
//!
//! Starting may take up to `vr_remote::pty::START_DEADLINE`, so the tab never waits for it on
//! the UI thread: the [`Terminal`] is attached at once to a pair of local pipes and a
//! [`Deferred`] control, and a start thread asks the server. Once the program runs, the thread
//! hands the control over to the link's and copies bytes between the link's pipes and the
//! tab's (`std::io::copy`, spliced by the kernel). The thread keeps no hold on the control while
//! it copies, so the tab is its last owner: closing the tab drops the link's control, which
//! cancels the stream, and the server ends the program (AC-R9) even when the tab's signals were
//! lost. Typing during the start waits in the pipe; a close during the start ends the program
//! as soon as it exists. A start the server refuses is written into the tab (sanitized) and
//! ends it.

use std::ffi::OsString;
use std::io::{PipeReader, PipeWriter, Write};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

use vr_remote::error::RemoteError;
use vr_remote::pty::{END_UNKNOWN, Program, PtyRequest};
use vr_remote::remote::{LinkState, Remote};
use vr_term::{
    AttachOptions, Foreground, Notify, PtyControl, PtyLink, PtySignal, SpawnExtras, TermError,
    TermStatus, Terminal,
};

use crate::i18n::Lang;

/// Longest reason of a refused start shown in the tab.
const REASON_MAX: usize = 200;

/// What to start on the server and how the tab shows it.
pub(crate) struct Start {
    pub program: Program,
    /// The server folder to start in; `None` is the user's home there.
    pub dir: Option<PathBuf>,
    /// Candidate variables; vr-remote sends only its allow-list (SEC-R19).
    pub env: Vec<(OsString, OsString)>,
    pub cols: u16,
    pub rows: u16,
    pub scrollback: usize,
    pub extras: SpawnExtras,
    pub notify: Notify,
    /// The interface language for a refusal written into the tab.
    pub lang: Lang,
}

/// Why no tab was started.
#[derive(Debug)]
pub(crate) enum StartError {
    /// The link is down (D32): nothing is sent, the caller says "not connected".
    NotConnected,
    Term(TermError),
}

/// Starts `s` on the server behind `remote`; returns at once with the attached terminal.
pub(crate) fn start(remote: &Remote, s: Start) -> Result<Terminal, StartError> {
    if remote.state() != LinkState::Connected {
        return Err(StartError::NotConnected);
    }
    let (term, tab) = attach(
        AttachOptions {
            cols: s.cols,
            rows: s.rows,
            scrollback: s.scrollback,
        },
        s.extras,
        s.notify,
    )?;
    let req = PtyRequest {
        dir: s.dir,
        program: s.program,
        env: s.env,
        cols: s.cols,
        rows: s.rows,
        px_w: 0,
        px_h: 0,
    };
    let remote = remote.clone();
    let lang = s.lang;
    let host = crate::ui::safe_text::sanitize(&remote.info().host);
    let started = std::thread::Builder::new()
        .name("vr-ide-remote-pty".into())
        .spawn(move || run(&remote, req, tab, lang, &host));
    // Without the thread the terminal is dropped here, which ends nothing on the server.
    started.map_err(pipe_error)?;
    Ok(term)
}

fn pipe_error(e: std::io::Error) -> StartError {
    StartError::Term(TermError::Pty(e.to_string()))
}

/// What the start thread keeps of a tab: the far ends of its two pipes and its control.
struct Tab {
    control: Arc<Deferred>,
    /// The program's output, read by the tab.
    out_w: PipeWriter,
    /// What is typed in the tab.
    in_r: PipeReader,
}

/// Attaches a terminal to two fresh pipes and a [`Deferred`] control; the start thread gets
/// the other ends.
fn attach(
    opts: AttachOptions,
    extras: SpawnExtras,
    notify: Notify,
) -> Result<(Terminal, Tab), StartError> {
    let (out_r, out_w) = std::io::pipe().map_err(pipe_error)?;
    let (in_r, in_w) = std::io::pipe().map_err(pipe_error)?;
    let control = Arc::new(Deferred::default());
    let term = Terminal::attach(
        opts,
        extras,
        PtyLink {
            output: out_r.into(),
            input: in_w.into(),
            control: control.clone(),
        },
        notify,
    )
    .map_err(StartError::Term)?;
    let tab = Tab {
        control,
        out_w,
        in_r,
    };
    Ok((term, tab))
}

/// The start thread: asks the server, then carries the program's output to the tab.
fn run(remote: &Remote, req: PtyRequest, mut tab: Tab, lang: Lang, host: &str) {
    let started = (req.cols, req.rows);
    match remote.spawn_pty(req) {
        Ok(link) => carry(link, tab, started),
        Err(e) => {
            let status = match e {
                RemoteError::Disconnected => TermStatus::ConnectionLost,
                _ => TermStatus::Exited(END_UNKNOWN),
            };
            let mut reason = crate::ui::safe_text::sanitize(&e.to_string());
            if let Some((cut, _)) = reason.char_indices().nth(REASON_MAX) {
                reason.truncate(cut);
            }
            let args: [(&str, &dyn std::fmt::Display); 2] = [("host", &host), ("reason", &reason)];
            let text = crate::i18n::tf(lang, "remote_term.start_failed", &args);
            let _ = write!(tab.out_w, "\r\n{text}\r\n");
            tab.control.end(status);
        }
    }
}

/// The program runs: hands the tab's control over to `link`'s, then copies bytes between the
/// link's pipes and the tab's until the program's output ends or the tab stops reading.
fn carry(link: PtyLink, tab: Tab, started: (u16, u16)) {
    let PtyLink {
        output,
        input,
        control: inner,
    } = link;
    let Tab {
        control,
        mut out_w,
        in_r,
    } = tab;
    if !control.hand_over(inner, started) {
        // Closed while starting: the link's control is dropped, which ends the program on the
        // server.
        return;
    }
    let mut to_server = PipeWriter::from(input);
    let mut from_tab = in_r;
    let fed = std::thread::Builder::new()
        .name("vr-ide-remote-pty-in".into())
        .spawn(move || {
            let _ = std::io::copy(&mut from_tab, &mut to_server);
        });
    if fed.is_err() {
        control.signal(PtySignal::Hup);
        return;
    }
    // From here the tab owns the link's control alone: its close drops it at once (stream
    // cancelled, the server's kill ladder), not at the program's next output or end.
    drop(control);
    let mut from_server = PipeReader::from(output);
    let _ = std::io::copy(&mut from_server, &mut out_w);
}

#[derive(Default)]
struct State {
    /// The link's control once the program runs.
    inner: Option<Arc<dyn PtyControl>>,
    /// How it ended before it ran (refused, closed while starting).
    end: Option<TermStatus>,
    /// The last size asked for while starting.
    size: Option<(u16, u16, u16, u16)>,
}

/// The tab's [`PtyControl`]: holds what is asked while the program starts, then passes
/// everything to the link's control.
#[derive(Default)]
pub(crate) struct Deferred {
    st: Mutex<State>,
    cv: Condvar,
}

fn lock(m: &Mutex<State>) -> MutexGuard<'_, State> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl Deferred {
    /// The program runs: from now on `inner` answers. False when the tab was closed while
    /// starting (`inner` is dropped here, which ends the program).
    fn hand_over(&self, inner: Arc<dyn PtyControl>, started: (u16, u16)) -> bool {
        let mut st = lock(&self.st);
        if st.end.is_some() {
            return false;
        }
        // Replayed under the lock: a resize asked meanwhile waits and reaches the link after
        // it, so the last size asked wins. The link's resize only queues a message.
        if let Some((c, r, w, h)) = st.size.take()
            && (c, r) != started
        {
            let _ = inner.resize(c, r, w, h);
        }
        st.inner = Some(inner);
        drop(st);
        self.cv.notify_all();
        true
    }

    /// The start failed: the tab ends with `status`.
    fn end(&self, status: TermStatus) {
        let mut st = lock(&self.st);
        if st.end.is_none() {
            st.end = Some(status);
        }
        drop(st);
        self.cv.notify_all();
    }

    fn inner(&self) -> Option<Arc<dyn PtyControl>> {
        lock(&self.st).inner.clone()
    }
}

impl PtyControl for Deferred {
    fn resize(&self, cols: u16, rows: u16, px_w: u16, px_h: u16) -> Result<(), TermError> {
        let mut st = lock(&self.st);
        match st.inner.clone() {
            Some(inner) => {
                drop(st);
                inner.resize(cols, rows, px_w, px_h)
            }
            None => {
                st.size = Some((cols, rows, px_w, px_h));
                Ok(())
            }
        }
    }

    fn signal(&self, sig: PtySignal) -> bool {
        let mut st = lock(&self.st);
        if let Some(inner) = st.inner.clone() {
            drop(st);
            return inner.signal(sig);
        }
        if st.end.is_some() {
            return false;
        }
        // Nothing runs yet: the tab ends now and the start thread drops what it gets.
        st.end = Some(TermStatus::Exited(match sig {
            PtySignal::Hup => 129,
            PtySignal::Kill => 137,
        }));
        drop(st);
        self.cv.notify_all();
        true
    }

    fn foreground(&self) -> Option<Foreground> {
        let st = lock(&self.st);
        match (&st.inner, st.end) {
            (Some(inner), _) => {
                let inner = inner.clone();
                drop(st);
                inner.foreground()
            }
            // Still starting: only the shell will read what is typed, nothing else holds it.
            (None, None) => Some(Foreground {
                shell: true,
                pgid: 0,
            }),
            (None, Some(_)) => None,
        }
    }

    fn pid(&self) -> Option<u32> {
        self.inner()?.pid()
    }

    fn wait(&self, timeout: Duration) -> Option<TermStatus> {
        let st = lock(&self.st);
        if let Some(inner) = st.inner.clone() {
            drop(st);
            return inner.wait(timeout);
        }
        if st.end.is_some() {
            return st.end;
        }
        let (st, _) = self
            .cv
            .wait_timeout(st, timeout)
            .unwrap_or_else(|p| p.into_inner());
        // Handed over meanwhile: the next call asks the link.
        if st.inner.is_some() { None } else { st.end }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake {
        sizes: Mutex<Vec<(u16, u16)>>,
        sigs: Mutex<Vec<PtySignal>>,
    }

    impl PtyControl for Fake {
        fn resize(&self, c: u16, r: u16, _: u16, _: u16) -> Result<(), TermError> {
            self.sizes.lock().unwrap().push((c, r));
            Ok(())
        }
        fn signal(&self, sig: PtySignal) -> bool {
            self.sigs.lock().unwrap().push(sig);
            true
        }
        fn foreground(&self) -> Option<Foreground> {
            Some(Foreground {
                shell: false,
                pgid: 42,
            })
        }
        fn pid(&self) -> Option<u32> {
            Some(42)
        }
        fn wait(&self, _: Duration) -> Option<TermStatus> {
            Some(TermStatus::Exited(3))
        }
    }

    fn fake() -> Arc<Fake> {
        Arc::new(Fake {
            sizes: Mutex::default(),
            sigs: Mutex::default(),
        })
    }

    #[test]
    fn remote_terminal_deferred_keeps_the_last_size_and_passes_on_after_the_start() {
        let d = Deferred::default();
        assert_eq!(d.foreground().map(|f| f.shell), Some(true));
        assert_eq!(d.pid(), None);
        assert_eq!(d.wait(Duration::from_millis(1)), None);
        d.resize(90, 20, 0, 0).unwrap();
        d.resize(100, 30, 0, 0).unwrap();
        let f = fake();
        assert!(d.hand_over(f.clone(), (80, 24)));
        assert_eq!(*f.sizes.lock().unwrap(), vec![(100, 30)]);
        assert_eq!(d.pid(), Some(42));
        assert!(d.signal(PtySignal::Hup));
        assert_eq!(*f.sigs.lock().unwrap(), vec![PtySignal::Hup]);
        assert_eq!(
            d.wait(Duration::from_millis(1)),
            Some(TermStatus::Exited(3))
        );
    }

    /// Logs when each resize enters and leaves; the replayed size (100x30) takes a while.
    struct Slow {
        log: Mutex<Vec<String>>,
        entered: Mutex<Option<std::sync::mpsc::Sender<()>>>,
    }

    impl PtyControl for Slow {
        fn resize(&self, c: u16, r: u16, _: u16, _: u16) -> Result<(), TermError> {
            self.log.lock().unwrap().push(format!("in {c}x{r}"));
            if (c, r) == (100, 30) {
                if let Some(tx) = self.entered.lock().unwrap().take() {
                    let _ = tx.send(());
                }
                std::thread::sleep(Duration::from_millis(300));
            }
            self.log.lock().unwrap().push(format!("out {c}x{r}"));
            Ok(())
        }
        fn signal(&self, _: PtySignal) -> bool {
            true
        }
        fn foreground(&self) -> Option<Foreground> {
            None
        }
        fn pid(&self) -> Option<u32> {
            None
        }
        fn wait(&self, _: Duration) -> Option<TermStatus> {
            None
        }
    }

    #[test]
    fn remote_terminal_deferred_a_resize_during_the_hand_over_lands_after_the_replay() {
        let d = Arc::new(Deferred::default());
        d.resize(100, 30, 0, 0).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let slow = Arc::new(Slow {
            log: Mutex::default(),
            entered: Mutex::new(Some(tx)),
        });
        let handing = {
            let (d, slow) = (d.clone(), slow.clone());
            std::thread::spawn(move || d.hand_over(slow, (80, 24)))
        };
        rx.recv().unwrap();
        // The window resizes while the size asked during the start is being replayed: the
        // newer size must reach the server last, never in between.
        let resizing = {
            let d = d.clone();
            std::thread::spawn(move || d.resize(120, 40, 0, 0).unwrap())
        };
        assert!(handing.join().unwrap());
        resizing.join().unwrap();
        assert_eq!(
            *slow.log.lock().unwrap(),
            vec!["in 100x30", "out 100x30", "in 120x40", "out 120x40"]
        );
    }

    #[test]
    fn remote_terminal_deferred_closed_while_starting_refuses_the_link() {
        let d = Deferred::default();
        assert!(d.signal(PtySignal::Hup));
        assert_eq!(d.wait(Duration::ZERO), Some(TermStatus::Exited(129)));
        assert!(!d.signal(PtySignal::Kill), "already ended");
        let f = fake();
        assert!(!d.hand_over(f.clone(), (80, 24)), "the link is dropped");
        assert!(f.sigs.lock().unwrap().is_empty());
    }

    /// The control of a server PTY whose program never ends on its own and never answers a
    /// signal (both are lost on the way). Its drop is the stream's cancel, after which the
    /// server's kill ladder ends the program; the test hears of it once.
    struct Silent {
        sigs: Arc<Mutex<Vec<PtySignal>>>,
        dropped: Mutex<std::sync::mpsc::Sender<()>>,
    }

    impl PtyControl for Silent {
        fn resize(&self, _: u16, _: u16, _: u16, _: u16) -> Result<(), TermError> {
            Ok(())
        }
        fn signal(&self, sig: PtySignal) -> bool {
            self.sigs.lock().unwrap().push(sig);
            true
        }
        fn foreground(&self) -> Option<Foreground> {
            Some(Foreground {
                shell: true,
                pgid: 7,
            })
        }
        fn pid(&self) -> Option<u32> {
            Some(7)
        }
        fn wait(&self, timeout: Duration) -> Option<TermStatus> {
            std::thread::sleep(timeout);
            None
        }
    }

    impl Drop for Silent {
        fn drop(&mut self) {
            let _ = self.dropped.lock().unwrap().send(());
        }
    }

    /// The server's side of a started PTY: the link a start returns, the program's output end
    /// (kept open: the program prints nothing) and its input end.
    struct Server {
        link: PtyLink,
        out: PipeWriter,
        _input: PipeReader,
        sigs: Arc<Mutex<Vec<PtySignal>>>,
        dropped: std::sync::mpsc::Receiver<()>,
    }

    fn server() -> Server {
        let (out_r, out) = std::io::pipe().unwrap();
        let (input, in_w) = std::io::pipe().unwrap();
        let sigs = Arc::new(Mutex::new(Vec::new()));
        let (tx, dropped) = std::sync::mpsc::channel();
        let control = Arc::new(Silent {
            sigs: sigs.clone(),
            dropped: Mutex::new(tx),
        });
        Server {
            link: PtyLink {
                output: out_r.into(),
                input: in_w.into(),
                control,
            },
            out,
            _input: input,
            sigs,
            dropped,
        }
    }

    fn tab() -> (Terminal, Tab) {
        let opts = AttachOptions {
            cols: 80,
            rows: 24,
            scrollback: 100,
        };
        attach(opts, SpawnExtras::default(), Arc::new(|| {})).unwrap()
    }

    /// Waits up to five seconds for `done`.
    fn within(mut done: impl FnMut() -> bool) -> bool {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while std::time::Instant::now() < deadline {
            if done() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        done()
    }

    #[test]
    fn remote_terminal_closing_the_tab_drops_the_link_control_when_its_signals_are_lost() {
        let (term, tab) = tab();
        let Server {
            link,
            mut out,
            _input,
            sigs,
            dropped,
        } = server();
        let carrying = std::thread::spawn(move || carry(link, tab, (80, 24)));
        assert!(within(|| term.pid() == Some(7)), "the program never ran");
        assert!(
            dropped.recv_timeout(Duration::from_millis(200)).is_err(),
            "an open tab keeps its program"
        );
        // The tab closes; its hang-up and kill never reach the program.
        drop(term);
        assert_eq!(*sigs.lock().unwrap(), vec![PtySignal::Hup, PtySignal::Kill]);
        assert!(
            dropped.recv_timeout(Duration::from_secs(5)).is_ok(),
            "closing the tab must drop the link's control (stream cancelled) while the program \
             is silent"
        );
        // Output after the close ends the copy; nothing panics.
        let _ = out.write_all(b"late output\r\n");
        assert!(
            within(|| carrying.is_finished()),
            "the copy outlived its tab"
        );
        carrying.join().unwrap();
        assert!(
            matches!(
                dropped.try_recv(),
                Err(std::sync::mpsc::TryRecvError::Disconnected)
            ),
            "dropped once"
        );
    }

    #[test]
    fn remote_terminal_closed_while_starting_drops_the_link_without_signals() {
        let (term, tab) = tab();
        let Server {
            link,
            out: _out,
            _input,
            sigs,
            dropped,
        } = server();
        // The tab closes while the server is still starting the program.
        drop(term);
        carry(link, tab, (80, 24));
        assert!(dropped.try_recv().is_ok(), "the link's control is dropped");
        assert!(sigs.lock().unwrap().is_empty());
        assert!(matches!(
            dropped.try_recv(),
            Err(std::sync::mpsc::TryRecvError::Disconnected)
        ));
    }

    #[test]
    fn remote_terminal_deferred_a_refused_start_ends_the_wait() {
        let d = Deferred::default();
        d.end(TermStatus::ConnectionLost);
        assert_eq!(d.wait(Duration::ZERO), Some(TermStatus::ConnectionLost));
        assert_eq!(d.foreground(), None);
    }
}
