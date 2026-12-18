use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Mutex, mpsc};
use std::thread::ThreadId;

use linux_keyutils::KeyType;

use super::*;

// ---------------------------------------------------------------------------------------------
// Helpers

fn entry() -> SavedConnection {
    SavedConnection {
        id: ConnId([7; 16]),
        name: "work".into(),
        host: "example-host".into(),
        port: 22,
        user: Some("someone".into()),
        auth: AuthKind::Password,
        start_folder: None,
        has_password: true,
        has_passphrase: false,
    }
}

fn key_entry() -> SavedConnection {
    SavedConnection {
        auth: AuthKind::Key {
            identity: PathBuf::from("/home/someone/.ssh/id_example"),
        },
        ..entry()
    }
}

fn stored(entry: &SavedConnection, kind: SecretKind, secret: &[u8]) -> StoredSecret {
    StoredSecret {
        binding: binding(entry, kind),
        secret: Secret::new(secret.to_vec()),
    }
}

fn fresh_id() -> ConnId {
    ConnId::random().unwrap()
}

/// A scripted Secret Service: one shared world, every call recorded with the thread it ran on.
#[derive(Default)]
struct World {
    connect: VecDeque<Result<(), SsError>>,
    /// Per `connect`, in order: a gate it blocks on until its sender drops (at most HOLD_CAP).
    connect_hold: VecDeque<mpsc::Receiver<()>>,
    unlock_delay: Duration,
    /// What `unlock` fails with; `None`: it unlocks.
    unlock_error: Option<SsError>,
    locked: bool,
    items: HashMap<String, (String, Vec<u8>)>,
    calls: Vec<(&'static str, ThreadId)>,
}

type Shared = Arc<Mutex<World>>;

struct Fake(Shared);

impl Fake {
    fn note(&self, call: &'static str) -> std::sync::MutexGuard<'_, World> {
        let mut w = self.0.lock().unwrap();
        w.calls.push((call, thread::current().id()));
        w
    }
}

impl Service for Fake {
    fn connect(&mut self) -> Result<(), SsError> {
        let (hold, result) = {
            let mut w = self.note("connect");
            (
                w.connect_hold.pop_front(),
                w.connect.pop_front().unwrap_or(Ok(())),
            )
        };
        if let Some(gate) = hold {
            let _ = gate.recv_timeout(HOLD_CAP);
        }
        result
    }

    fn read(&mut self, account: &str) -> Result<Lookup, SsError> {
        let w = self.note("read");
        Ok(match w.items.get(account) {
            None => Lookup::Missing,
            Some(_) if w.locked => Lookup::Locked,
            Some((_, value)) => Lookup::Found(Zeroizing::new(value.clone())),
        })
    }

    fn unlock(&mut self, _: Option<&str>) -> Result<(), SsError> {
        let delay = self.note("unlock").unlock_delay;
        thread::sleep(delay);
        let mut w = self.0.lock().unwrap();
        match w.unlock_error.clone() {
            Some(e) => Err(e),
            None => {
                w.locked = false;
                Ok(())
            }
        }
    }

    fn write(&mut self, account: &str, label: &str, value: &[u8]) -> Result<(), SsError> {
        let mut w = self.note("write");
        if w.locked {
            return Err(SsError::Locked);
        }
        w.items
            .insert(account.to_string(), (label.to_string(), value.to_vec()));
        Ok(())
    }

    fn remove(&mut self, account: &str) -> Result<(), SsError> {
        let mut w = self.note("remove");
        if w.locked && w.items.contains_key(account) {
            return Err(SsError::Dbus(IS_LOCKED.into()));
        }
        w.items.remove(account);
        Ok(())
    }

    fn close(&mut self) {
        drop(self.note("close"));
    }
}

const FAST: Limits = Limits {
    quick: Duration::from_secs(5),
    prompt: Duration::from_secs(5),
};

fn world() -> Shared {
    Arc::new(Mutex::new(World::default()))
}

fn ss_store(world: &Shared, limits: Limits) -> SecretServiceStore {
    let w = world.clone();
    SecretServiceStore::start(move || Fake(w), limits)
}

fn calls(world: &Shared) -> Vec<&'static str> {
    world.lock().unwrap().calls.iter().map(|c| c.0).collect()
}

/// The longest a held `connect` hangs: far above every bound here, so a store call that waits
/// for it fails its assertion instead of hanging the test.
const HOLD_CAP: Duration = Duration::from_secs(120);

/// Makes the next `connect` hang until the returned sender is dropped.
fn hold_connect(world: &Shared) -> mpsc::Sender<()> {
    let (tx, rx) = mpsc::channel();
    world.lock().unwrap().connect_hold.push_back(rx);
    tx
}

/// Waits (capped at 30 s) until the recorded calls satisfy `ok`.
fn wait_calls(world: &Shared, what: &str, ok: impl Fn(&[&'static str]) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let seen = calls(world);
        if ok(&seen) {
            return;
        }
        assert!(Instant::now() < deadline, "{what}: {seen:?}");
        thread::sleep(Duration::from_millis(5));
    }
}

/// Bounds for a store whose hung call is held by a gate: the timeouts are certain whatever the
/// load, and the calls after the release have room to finish.
const HELD: Limits = Limits {
    quick: Duration::from_secs(1),
    prompt: Duration::from_secs(1),
};

fn never_keyutils() -> RingChoice {
    panic!("keyutils must not be consulted while the Secret Service is there");
}

fn process_ring() -> KeyRing {
    KeyRing::from_special_id(KeyRingIdentifier::Process, true).expect("process keyring")
}

// ---------------------------------------------------------------------------------------------
// Binding digest

#[test]
fn binding_changes_with_every_bound_field() {
    let base = entry();
    let b = binding(&base, SecretKind::Password);
    let changed = [
        SavedConnection {
            id: ConnId([8; 16]),
            ..entry()
        },
        SavedConnection {
            host: "example-host2".into(),
            ..entry()
        },
        SavedConnection {
            port: 2222,
            ..entry()
        },
        SavedConnection {
            user: None,
            ..entry()
        },
        SavedConnection {
            user: Some("other".into()),
            ..entry()
        },
        SavedConnection {
            auth: AuthKind::Default,
            ..entry()
        },
        key_entry(),
    ];
    for (n, c) in changed.iter().enumerate() {
        assert_ne!(binding(c, SecretKind::Password), b, "change {n}");
    }
    // Fields outside the binding leave it alone.
    let same = SavedConnection {
        name: "renamed".into(),
        start_folder: Some(PathBuf::from("/srv")),
        has_passphrase: true,
        ..entry()
    };
    assert_eq!(binding(&same, SecretKind::Password), b);
}

#[test]
fn a_passphrase_binding_covers_the_key_file_and_a_password_binding_does_not() {
    let a = key_entry();
    let b = SavedConnection {
        auth: AuthKind::Key {
            identity: PathBuf::from("/home/someone/.ssh/id_other"),
        },
        ..entry()
    };
    assert_ne!(
        binding(&a, SecretKind::Passphrase),
        binding(&b, SecretKind::Passphrase)
    );
    assert_eq!(
        binding(&a, SecretKind::Password),
        binding(&b, SecretKind::Password)
    );
}

#[test]
fn binding_fields_are_length_prefixed() {
    let a = SavedConnection {
        host: "ab".into(),
        user: Some("c".into()),
        ..entry()
    };
    let b = SavedConnection {
        host: "a".into(),
        user: Some("bc".into()),
        ..entry()
    };
    assert_ne!(
        binding(&a, SecretKind::Password),
        binding(&b, SecretKind::Password)
    );
}

// ---------------------------------------------------------------------------------------------
// Values and names

#[test]
fn values_round_trip_and_short_values_never_match() {
    let s = stored(&entry(), SecretKind::Password, b"hunter2-canary");
    let value = encode(&s).unwrap();
    assert_eq!(&value[..32], &s.binding);
    assert_eq!(&value[32..], b"hunter2-canary");
    let back = decode(&value);
    assert_eq!(back.binding, s.binding);
    assert_eq!(back.secret.expose(), b"hunter2-canary");

    for short in [&b""[..], &[1u8; 31][..]] {
        let d = decode(short);
        assert_eq!(d.binding, [0; 32]);
        assert!(d.secret.is_empty());
    }
    // An empty secret after a full binding is a value like any other.
    let empty = decode(&s.binding);
    assert_eq!(empty.binding, s.binding);
    assert!(empty.secret.is_empty());
}

#[test]
fn oversized_values_are_refused() {
    let long = StoredSecret {
        binding: [1; 32],
        secret: Secret::new(vec![b'x'; MAX_SECRET_LEN + 1]),
    };
    assert!(matches!(encode(&long), Err(StoreError::Other(_))));
    let at_max = StoredSecret {
        binding: [1; 32],
        secret: Secret::new(vec![b'x'; MAX_SECRET_LEN]),
    };
    assert_eq!(encode(&at_max).unwrap().len(), 32 + MAX_SECRET_LEN);
    let d = decode(&vec![2u8; 32 + MAX_SECRET_LEN + 1]);
    assert_eq!(d.binding, [0; 32]);
    assert!(d.secret.is_empty());
}

#[test]
fn names_carry_no_host_user_or_connection_name() {
    let e = entry();
    let id = e.id.to_string();
    assert_eq!(
        account(&e.id, SecretKind::Password),
        format!("{id}:password")
    );
    assert_eq!(
        account(&e.id, SecretKind::Passphrase),
        format!("{id}:passphrase")
    );
    assert_eq!(
        key_name(&e.id, SecretKind::Password),
        format!("vr-ide:{id}:password")
    );
    assert_eq!(
        key_name(&e.id, SecretKind::Passphrase),
        format!("vr-ide:{id}:passphrase")
    );
    for kind in [SecretKind::Password, SecretKind::Passphrase] {
        for text in [
            account(&e.id, kind),
            label(&e.id, kind),
            key_name(&e.id, kind),
        ] {
            for private in ["example-host", "someone", "work"] {
                assert!(!text.contains(private), "{text} holds {private}");
            }
        }
    }
    assert_eq!(SERVICE, "vr-ide");
}

// ---------------------------------------------------------------------------------------------
// Error mapping

#[test]
fn error_names_map_to_store_errors() {
    let cases = [
        (SsError::Prompt, StoreError::Locked),
        (SsError::Locked, StoreError::Locked),
        (SsError::Dbus(IS_LOCKED.into()), StoreError::Locked),
        (SsError::Unavailable, StoreError::Absent),
        (
            SsError::Dbus("org.freedesktop.DBus.Error.ServiceUnknown".into()),
            StoreError::Absent,
        ),
        (
            SsError::Dbus("org.freedesktop.DBus.Error.NameHasNoOwner".into()),
            StoreError::Absent,
        ),
        (
            SsError::Dbus("org.freedesktop.DBus.Error.FileNotFound".into()),
            StoreError::Absent,
        ),
        (
            SsError::Dbus("org.freedesktop.DBus.Error.NoServer".into()),
            StoreError::Absent,
        ),
        (
            SsError::Dbus("org.freedesktop.DBus.Error.Disconnected".into()),
            StoreError::Absent,
        ),
        (
            SsError::Dbus("org.freedesktop.DBus.Error.Timeout".into()),
            StoreError::Absent,
        ),
        (
            SsError::Dbus("org.freedesktop.DBus.Error.Spawn.ChildExited".into()),
            StoreError::Absent,
        ),
        (
            SsError::Dbus("org.freedesktop.DBus.Error.AccessDenied".into()),
            StoreError::Denied,
        ),
        (SsError::Dbus(NO_REPLY.into()), StoreError::Timeout),
    ];
    for (e, want) in cases {
        assert_eq!(map_ss_error(&e), want, "{e:?}");
    }
    // A locked keyring is never reported as a missing one.
    for e in [
        SsError::Prompt,
        SsError::Locked,
        SsError::Dbus(IS_LOCKED.into()),
    ] {
        assert_ne!(map_ss_error(&e), StoreError::Absent);
    }
    let StoreError::Other(text) = map_ss_error(&SsError::Dbus(
        "org.example.Weird\nError hunter2 <b>".into(),
    )) else {
        panic!("an unknown name is Other");
    };
    assert_eq!(text, "keyring error org.example.WeirdErrorhunter2b");
    assert!(matches!(
        map_ss_error(&SsError::Dbus(String::new())),
        StoreError::Other(t) if t == "keyring error (unnamed)"
    ));
    assert!(matches!(
        map_ss_error(&SsError::Dbus("x".repeat(500))),
        StoreError::Other(t) if t.len() == "keyring error ".len() + 96
    ));
}

#[test]
fn not_supported_from_the_service_is_never_absent() {
    // A Secret Service answers NotSupported for an unknown session algorithm: that service is
    // there, so it must never become a downgrade to keyutils.
    assert!(matches!(
        map_ss_error(&SsError::Dbus(
            "org.freedesktop.DBus.Error.NotSupported".into()
        )),
        StoreError::Other(_)
    ));
}

#[test]
fn an_unusable_bus_address_is_absent() {
    // libdbus raises BadAddress while it parses or opens the address, before any bus answers.
    assert_eq!(
        map_ss_error(&SsError::Dbus(
            "org.freedesktop.DBus.Error.BadAddress".into()
        )),
        StoreError::Absent
    );
}

// ---------------------------------------------------------------------------------------------
// Session bus pre-check (libdbus must never autolaunch a bus)

/// An environment holding only `vars`.
fn env_of(vars: &[(&str, &std::ffi::OsStr)]) -> impl Fn(&str) -> Option<OsString> + use<> {
    let vars: Vec<(String, OsString)> = vars
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_os_string()))
        .collect();
    move |name| vars.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone())
}

fn uid() -> u32 {
    rustix::process::getuid().as_raw()
}

#[test]
fn no_session_bus_is_absent() {
    let empty_run = tempfile::tempdir().unwrap();
    let file_run = tempfile::tempdir().unwrap();
    std::fs::write(file_run.path().join("bus"), b"").unwrap();
    let dir_run = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir_run.path().join("bus")).unwrap();
    let addr = "DBUS_SESSION_BUS_ADDRESS";
    let run = "XDG_RUNTIME_DIR";
    let empty = std::ffi::OsStr::new("");
    let cases: [(&str, Vec<(&str, &std::ffi::OsStr)>); 6] = [
        ("nothing set", vec![]),
        ("empty address, no runtime dir", vec![(addr, empty)]),
        ("empty runtime dir", vec![(run, empty)]),
        (
            "runtime dir without bus",
            vec![(addr, empty), (run, empty_run.path().as_os_str())],
        ),
        (
            "regular file at bus",
            vec![(run, file_run.path().as_os_str())],
        ),
        ("directory at bus", vec![(run, dir_run.path().as_os_str())]),
    ];
    for (name, vars) in cases {
        let got = session_bus_check(env_of(&vars), uid(), false);
        assert_eq!(got, Err(SsError::Unavailable), "{name}");
        assert_eq!(
            map_ss_error(&got.unwrap_err()),
            StoreError::Absent,
            "{name}"
        );
    }
}

#[test]
fn a_bus_socket_of_another_user_is_no_session_bus() {
    let run = crate::tmp_tests::short_dir(".tmp");
    let _listener = std::os::unix::net::UnixListener::bind(run.path().join("bus")).unwrap();
    let vars = [("XDG_RUNTIME_DIR", run.path().as_os_str())];
    assert_eq!(
        session_bus_check(env_of(&vars), uid().wrapping_add(1), false),
        Err(SsError::Unavailable)
    );
}

#[test]
fn a_bus_address_or_the_users_bus_socket_lets_the_client_connect() {
    let run = crate::tmp_tests::short_dir(".tmp");
    let _listener = std::os::unix::net::UnixListener::bind(run.path().join("bus")).unwrap();
    let addr = "DBUS_SESSION_BUS_ADDRESS";
    let set = std::ffi::OsStr::new("unix:path=/nonexistent/bus");
    let empty = std::ffi::OsStr::new("");
    let cases: [(&str, Vec<(&str, &std::ffi::OsStr)>); 3] = [
        ("address set", vec![(addr, set)]),
        (
            "user's bus socket",
            vec![("XDG_RUNTIME_DIR", run.path().as_os_str())],
        ),
        (
            "empty address, user's bus socket",
            vec![(addr, empty), ("XDG_RUNTIME_DIR", run.path().as_os_str())],
        ),
    ];
    for (name, vars) in cases {
        assert_eq!(
            session_bus_check(env_of(&vars), uid(), false),
            Ok(()),
            "{name}"
        );
    }
}

#[test]
fn a_setuid_process_never_reaches_the_client() {
    // libdbus would ignore the address and autolaunch, so even a set address is no bus here.
    let run = crate::tmp_tests::short_dir(".tmp");
    let _listener = std::os::unix::net::UnixListener::bind(run.path().join("bus")).unwrap();
    let vars = [
        (
            "DBUS_SESSION_BUS_ADDRESS",
            std::ffi::OsStr::new("unix:path=/nonexistent/bus"),
        ),
        ("XDG_RUNTIME_DIR", run.path().as_os_str()),
    ];
    assert_eq!(
        session_bus_check(env_of(&vars), uid(), true),
        Err(SsError::Unavailable)
    );
}

#[test]
fn an_autolaunch_only_address_without_display_is_no_session_bus() {
    let addr = "DBUS_SESSION_BUS_ADDRESS";
    let os = std::ffi::OsStr::new;
    let cases: [(&str, Vec<(&str, &std::ffi::OsStr)>); 4] = [
        ("autolaunch, no DISPLAY", vec![(addr, os("autolaunch:"))]),
        (
            "autolaunch, empty DISPLAY",
            vec![(addr, os("autolaunch:")), ("DISPLAY", os(""))],
        ),
        (
            "two autolaunch entries",
            vec![(addr, os("autolaunch:scope=*user;autolaunch:;"))],
        ),
        ("only separators", vec![(addr, os(";;"))]),
    ];
    for (name, vars) in cases {
        assert_eq!(
            session_bus_check(env_of(&vars), uid(), false),
            Err(SsError::Unavailable),
            "{name}"
        );
    }
}

#[test]
fn other_set_addresses_go_to_the_client() {
    // These are left to the client: `/dev/null` and `disabled:` come back at once as BadAddress
    // (Absent); an autolaunch entry with DISPLAY, or after another entry, is libdbus's to try,
    // bounded by the worker deadline.
    let addr = "DBUS_SESSION_BUS_ADDRESS";
    let os = std::ffi::OsStr::new;
    let cases: [(&str, Vec<(&str, &std::ffi::OsStr)>); 4] = [
        ("/dev/null", vec![(addr, os("/dev/null"))]),
        ("disabled:", vec![(addr, os("disabled:"))]),
        (
            "autolaunch with DISPLAY",
            vec![(addr, os("autolaunch:")), ("DISPLAY", os(":0"))],
        ),
        (
            "autolaunch after a socket",
            vec![(addr, os("unix:path=/nonexistent/bus;autolaunch:"))],
        ),
    ];
    for (name, vars) in cases {
        assert_eq!(
            session_bus_check(env_of(&vars), uid(), false),
            Ok(()),
            "{name}"
        );
    }
}

#[test]
fn a_secure_exec_counts_as_setuid() {
    assert!(!secure_exec(0, (1000, 1000), (1000, 1000)));
    assert!(secure_exec(1, (1000, 1000), (1000, 1000)), "AT_SECURE");
    assert!(secure_exec(0, (1000, 0), (1000, 1000)), "uid");
    assert!(secure_exec(0, (1000, 1000), (1000, 0)), "gid");
    // The test process is a plain exec.
    assert!(!is_setuid());
}

const NO_BUS_CHILD: &str = "VR_IDE_SECRET_STORE_NO_BUS";

/// Runs `test` again in a child process whose environment has no session bus: only `PATH`, an
/// empty `HOME` and `XDG_RUNTIME_DIR`, no `DISPLAY`, plus `extra`. Tests share one environment
/// and never call `set_var`, and the child never sees the user's session bus. True in the
/// parent, after the child passed within the time limit; false in the child.
fn in_no_bus_env(test: &str, extra: &[(&str, &std::ffi::OsStr)]) -> bool {
    if std::env::var_os(NO_BUS_CHILD).is_some() {
        return false;
    }
    let home = tempfile::tempdir().unwrap();
    let run = tempfile::tempdir().unwrap();
    let log = tempfile::NamedTempFile::new().unwrap();
    // One open file for both streams, so they share one offset and never overwrite each other.
    let out = log.reopen().unwrap();
    let err = out.try_clone().unwrap();
    let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
    cmd.args([
        "--exact",
        &format!("ssh_conn::secret_store::tests::{test}"),
        "--nocapture",
        "--test-threads=1",
    ])
    .env_clear()
    .env("PATH", "/usr/bin:/bin")
    .env("HOME", home.path())
    .env("XDG_RUNTIME_DIR", run.path())
    .env(NO_BUS_CHILD, "1")
    .stdin(std::process::Stdio::null())
    .stdout(out)
    .stderr(err);
    for (name, value) in extra {
        cmd.env(name, value);
    }
    let mut child = cmd.spawn().unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break Some(status);
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        thread::sleep(Duration::from_millis(20));
    };
    let text = std::fs::read_to_string(log.path()).unwrap();
    assert!(
        status.is_some(),
        "the child did not end within 60 s: {text}"
    );
    assert!(status.unwrap().success(), "{text}");
    assert!(text.contains("1 passed"), "{text}");
    true
}

/// The probe in an environment with no session bus: the keyutils store, at once.
fn assert_no_bus_opens_keyutils_at_once() {
    let start = Instant::now();
    let store = open();
    let took = start.elapsed();
    assert!(
        matches!(
            store.kind(),
            StoreKind::SessionKeyring | StoreKind::RunKeyring
        ),
        "{:?}",
        store.kind()
    );
    // "At once": well before the activation wait a bus lookup would cost.
    assert!(took < ACTIVATION_TIMEOUT, "{took:?}");
}

#[test]
fn no_session_bus_opens_keyutils_at_once() {
    if in_no_bus_env("no_session_bus_opens_keyutils_at_once", &[]) {
        return;
    }
    assert_no_bus_opens_keyutils_at_once();
}

#[test]
fn a_dead_bus_address_opens_keyutils_at_once() {
    let gone = tempfile::tempdir().unwrap();
    let address = format!("unix:path={}/bus", gone.path().display());
    if in_no_bus_env(
        "a_dead_bus_address_opens_keyutils_at_once",
        &[("DBUS_SESSION_BUS_ADDRESS", std::ffi::OsStr::new(&address))],
    ) {
        return;
    }
    assert_no_bus_opens_keyutils_at_once();
}

#[test]
fn a_disabled_bus_address_opens_keyutils_at_once() {
    // Containers set it to silence D-Bus clients; libdbus answers BadAddress.
    if in_no_bus_env(
        "a_disabled_bus_address_opens_keyutils_at_once",
        &[(
            "DBUS_SESSION_BUS_ADDRESS",
            std::ffi::OsStr::new("/dev/null"),
        )],
    ) {
        return;
    }
    assert_no_bus_opens_keyutils_at_once();
}

// ---------------------------------------------------------------------------------------------
// Secret Service worker (scripted service)

#[test]
fn set_get_delete_round_trip_through_the_worker() {
    let w = world();
    let store = ss_store(&w, FAST);
    let e = entry();
    store
        .set(
            &e.id,
            SecretKind::Password,
            &stored(&e, SecretKind::Password, b"pw"),
        )
        .unwrap();
    {
        let world = w.lock().unwrap();
        let (label_seen, value) = &world.items[&account(&e.id, SecretKind::Password)];
        assert_eq!(label_seen, &label(&e.id, SecretKind::Password));
        assert_eq!(&value[32..], b"pw");
    }
    let got = store.get(&e.id, SecretKind::Password).unwrap().unwrap();
    assert_eq!(got.binding, binding(&e, SecretKind::Password));
    assert_eq!(got.secret.expose(), b"pw");
    assert!(store.get(&e.id, SecretKind::Passphrase).unwrap().is_none());
    store.delete(&e.id, SecretKind::Password).unwrap();
    assert!(store.get(&e.id, SecretKind::Password).unwrap().is_none());
    // Deleting what is not there is not an error.
    store.delete(&e.id, SecretKind::Password).unwrap();
    assert_eq!(store.kind(), StoreKind::SecretService);
}

#[test]
fn every_service_call_runs_on_the_worker_thread_and_ends_with_close() {
    let w = world();
    let store = ss_store(&w, FAST);
    let e = entry();
    store
        .set(
            &e.id,
            SecretKind::Password,
            &stored(&e, SecretKind::Password, b"pw"),
        )
        .unwrap();
    store.get(&e.id, SecretKind::Password).unwrap();
    store.delete(&e.id, SecretKind::Password).unwrap();
    let world = w.lock().unwrap();
    let me = thread::current().id();
    let worker = world.calls[0].1;
    assert_ne!(worker, me);
    assert!(world.calls.iter().all(|c| c.1 == worker));
    let names: Vec<_> = world.calls.iter().map(|c| c.0).collect();
    assert_eq!(
        names,
        [
            "connect", "write", "close", "connect", "read", "close", "connect", "remove", "close"
        ]
    );
}

#[test]
fn a_locked_item_that_stays_locked_is_locked_not_absent() {
    let w = world();
    let e = entry();
    {
        let mut world = w.lock().unwrap();
        let value = encode(&stored(&e, SecretKind::Password, b"pw")).unwrap();
        world.items.insert(
            account(&e.id, SecretKind::Password),
            ("l".into(), value.to_vec()),
        );
        world.locked = true;
        world.unlock_error = Some(SsError::Prompt);
    }
    let store = ss_store(&w, FAST);
    assert_eq!(
        store.get(&e.id, SecretKind::Password).unwrap_err(),
        StoreError::Locked
    );
    assert_eq!(calls(&w), ["connect", "read", "unlock", "close"]);
}

#[test]
fn a_locked_item_unlocked_by_the_prompt_is_read() {
    let w = world();
    let e = entry();
    {
        let mut world = w.lock().unwrap();
        let value = encode(&stored(&e, SecretKind::Password, b"pw")).unwrap();
        world.items.insert(
            account(&e.id, SecretKind::Password),
            ("l".into(), value.to_vec()),
        );
        world.locked = true;
    }
    let store = ss_store(&w, FAST);
    let got = store.get(&e.id, SecretKind::Password).unwrap().unwrap();
    assert_eq!(got.secret.expose(), b"pw");
    assert_eq!(calls(&w), ["connect", "read", "unlock", "read", "close"]);
}

#[test]
fn a_dismissed_write_unlock_is_locked_and_writes_nothing() {
    let w = world();
    {
        let mut world = w.lock().unwrap();
        world.locked = true;
        world.unlock_error = Some(SsError::Prompt);
    }
    let store = ss_store(&w, FAST);
    let e = entry();
    assert_eq!(
        store
            .set(
                &e.id,
                SecretKind::Password,
                &stored(&e, SecretKind::Password, b"pw")
            )
            .unwrap_err(),
        StoreError::Locked
    );
    assert!(w.lock().unwrap().items.is_empty());
    assert_eq!(calls(&w), ["connect", "write", "unlock", "close"]);
}

#[test]
fn a_locked_collection_is_unlocked_once_for_a_write() {
    let w = world();
    w.lock().unwrap().locked = true;
    let store = ss_store(&w, FAST);
    let e = entry();
    store
        .set(
            &e.id,
            SecretKind::Password,
            &stored(&e, SecretKind::Password, b"pw"),
        )
        .unwrap();
    assert_eq!(calls(&w), ["connect", "write", "unlock", "write", "close"]);
}

#[test]
fn a_locked_delete_unlocks_then_deletes() {
    let w = world();
    let e = entry();
    {
        let mut world = w.lock().unwrap();
        world.items.insert(
            account(&e.id, SecretKind::Password),
            ("l".into(), vec![0; 40]),
        );
        world.locked = true;
    }
    let store = ss_store(&w, FAST);
    store.delete(&e.id, SecretKind::Password).unwrap();
    assert!(w.lock().unwrap().items.is_empty());
    assert_eq!(
        calls(&w),
        ["connect", "remove", "unlock", "remove", "close"]
    );

    // Dismissed: the item stays and the answer is Locked.
    {
        let mut world = w.lock().unwrap();
        world.items.insert(
            account(&e.id, SecretKind::Password),
            ("l".into(), vec![0; 40]),
        );
        world.locked = true;
        world.unlock_error = Some(SsError::Prompt);
    }
    assert_eq!(
        store.delete(&e.id, SecretKind::Password).unwrap_err(),
        StoreError::Locked
    );
    assert_eq!(w.lock().unwrap().items.len(), 1);
}

#[test]
fn the_unlock_prompt_gets_the_longer_bound() {
    let w = world();
    let e = entry();
    {
        let mut world = w.lock().unwrap();
        let value = encode(&stored(&e, SecretKind::Password, b"pw")).unwrap();
        world.items.insert(
            account(&e.id, SecretKind::Password),
            ("l".into(), value.to_vec()),
        );
        world.locked = true;
        world.unlock_delay = Duration::from_secs(2);
    }
    let store = ss_store(
        &w,
        Limits {
            quick: Duration::from_secs(1),
            prompt: Duration::from_secs(30),
        },
    );
    let got = store.get(&e.id, SecretKind::Password).unwrap().unwrap();
    assert_eq!(got.secret.expose(), b"pw");
}

#[test]
fn a_hung_service_call_times_out_and_later_calls_queue_behind_it() {
    let w = world();
    let hung = hold_connect(&w);
    let store = ss_store(&w, HELD);
    let e = entry();
    // The connect stays hung until `hung` is dropped, so an answer before that never waited
    // for the service.
    let t0 = Instant::now();
    assert_eq!(
        store.get(&e.id, SecretKind::Password).unwrap_err(),
        StoreError::Timeout
    );
    let waited = t0.elapsed();
    assert!(waited >= HELD.quick, "{waited:?}");
    // The worker hangs on: the next call waits for its own bound only.
    let t1 = Instant::now();
    assert_eq!(
        store.get(&e.id, SecretKind::Password).unwrap_err(),
        StoreError::Timeout
    );
    assert!(t1.elapsed() >= HELD.quick, "{:?}", t1.elapsed());
    drop(hung);
    wait_calls(&w, "the hung request ends", |c| c.contains(&"close"));
    assert!(store.get(&e.id, SecretKind::Password).unwrap().is_none());
    // The abandoned second request is skipped, never run late.
    assert_eq!(
        calls(&w),
        ["connect", "read", "close", "connect", "read", "close"]
    );
}

#[test]
fn a_write_whose_caller_gave_up_is_not_done() {
    let w = world();
    let hung = hold_connect(&w);
    let store = ss_store(&w, HELD);
    let e = entry();
    // Sent while the worker hangs on another request.
    let (first, set) = thread::scope(|s| {
        let first = s.spawn(|| store.get(&e.id, SecretKind::Password));
        wait_calls(&w, "the first request hangs", |c| c == ["connect"]);
        let set = store.set(
            &e.id,
            SecretKind::Password,
            &stored(&e, SecretKind::Password, b"pw"),
        );
        (first.join().unwrap(), set)
    });
    assert_eq!(first.unwrap_err(), StoreError::Timeout);
    assert_eq!(set.unwrap_err(), StoreError::Timeout);
    drop(hung);
    wait_calls(&w, "the hung request ends", |c| c.contains(&"close"));
    assert!(store.get(&e.id, SecretKind::Password).unwrap().is_none());
    assert!(!calls(&w).contains(&"write"));
}

#[test]
fn a_write_abandoned_during_its_connect_is_not_done() {
    let w = world();
    let hung = hold_connect(&w);
    let store = ss_store(&w, HELD);
    let e = entry();
    assert_eq!(
        store
            .set(
                &e.id,
                SecretKind::Password,
                &stored(&e, SecretKind::Password, b"pw")
            )
            .unwrap_err(),
        StoreError::Timeout
    );
    drop(hung);
    wait_calls(&w, "the abandoned write ends", |c| c.contains(&"close"));
    assert!(store.get(&e.id, SecretKind::Password).unwrap().is_none());
    assert_eq!(calls(&w), ["connect", "close", "connect", "read", "close"]);
}

// ---------------------------------------------------------------------------------------------
// Probe

#[test]
fn a_locked_keyring_never_falls_back_to_keyutils() {
    let w = world();
    let e = entry();
    {
        let mut world = w.lock().unwrap();
        world.items.insert(
            account(&e.id, SecretKind::Password),
            ("l".into(), vec![0; 40]),
        );
        world.locked = true;
        world.unlock_error = Some(SsError::Prompt);
    }
    let shared = w.clone();
    let store = open_with(move || Fake(shared), FAST, never_keyutils);
    assert_eq!(store.kind(), StoreKind::SecretService);
    // The probe reads no item, so it shows no prompt.
    assert_eq!(calls(&w), ["connect", "close"]);
    assert_eq!(
        store.get(&e.id, SecretKind::Password).unwrap_err(),
        StoreError::Locked
    );
    assert_eq!(
        store
            .set(
                &e.id,
                SecretKind::Password,
                &stored(&e, SecretKind::Password, b"pw")
            )
            .unwrap_err(),
        StoreError::Locked
    );
}

#[test]
fn errors_other_than_absent_keep_the_secret_service() {
    for e in [
        SsError::Dbus(NO_REPLY.into()),
        SsError::Dbus("org.freedesktop.DBus.Error.AccessDenied".into()),
        SsError::Other("the keyring session encryption failed"),
        SsError::Prompt,
    ] {
        let w = world();
        w.lock().unwrap().connect.push_back(Err(e.clone()));
        let shared = w.clone();
        let store = open_with(move || Fake(shared), FAST, never_keyutils);
        assert_eq!(store.kind(), StoreKind::SecretService, "{e:?}");
    }
}

#[test]
fn a_hung_probe_keeps_the_secret_service_and_never_downgrades() {
    let w = world();
    // Released only after the probe answered: the answer never waited for the hung connect.
    let hung = hold_connect(&w);
    let shared = w.clone();
    let store = open_with(
        move || Fake(shared),
        Limits {
            quick: Duration::from_millis(150),
            prompt: Duration::from_millis(150),
        },
        never_keyutils,
    );
    assert_eq!(store.kind(), StoreKind::SecretService);
    drop(hung);
}

#[test]
fn an_absent_service_falls_back_to_the_keyring_keyutils_chooses() {
    let w = world();
    w.lock().unwrap().connect.push_back(Err(SsError::Dbus(
        "org.freedesktop.DBus.Error.ServiceUnknown".into(),
    )));
    let shared = w.clone();
    let store = open_with(
        move || Fake(shared),
        FAST,
        || RingChoice::Process(process_ring()),
    );
    assert_eq!(store.kind(), StoreKind::RunKeyring);
    let e = SavedConnection {
        id: fresh_id(),
        ..entry()
    };
    store
        .set(
            &e.id,
            SecretKind::Password,
            &stored(&e, SecretKind::Password, b"pw"),
        )
        .unwrap();
    assert_eq!(
        grant(&*store, &e, SecretKind::Password)
            .unwrap()
            .unwrap()
            .expose(),
        b"pw"
    );
    store.delete(&e.id, SecretKind::Password).unwrap();
    assert!(store.get(&e.id, SecretKind::Password).unwrap().is_none());

    let w = world();
    w.lock()
        .unwrap()
        .connect
        .push_back(Err(SsError::Unavailable));
    let shared = w.clone();
    let store = open_with(
        move || Fake(shared),
        FAST,
        || RingChoice::Session(process_ring()),
    );
    assert_eq!(store.kind(), StoreKind::SessionKeyring);
}

#[test]
fn no_keyring_at_all_is_the_store_that_keeps_nothing() {
    let w = world();
    w.lock().unwrap().connect.push_back(Err(SsError::Dbus(
        "org.freedesktop.DBus.Error.FileNotFound".into(),
    )));
    let shared = w.clone();
    let store = open_with(move || Fake(shared), FAST, || RingChoice::None);
    assert_eq!(store.kind(), StoreKind::None);
    let e = entry();
    assert_eq!(
        store
            .set(
                &e.id,
                SecretKind::Password,
                &stored(&e, SecretKind::Password, b"pw")
            )
            .unwrap_err(),
        StoreError::Absent
    );
    assert_eq!(
        store.get(&e.id, SecretKind::Password).unwrap_err(),
        StoreError::Absent
    );
    assert_eq!(
        store.delete(&e.id, SecretKind::Password).unwrap_err(),
        StoreError::Absent
    );
}

// ---------------------------------------------------------------------------------------------
// keyutils (the process keyring of the test process)

#[test]
fn keyutils_key_is_possessor_only_and_delete_removes_it() {
    let ring = process_ring();
    let store = KeyringStore::new(ring, StoreKind::RunKeyring);
    let e = SavedConnection {
        id: fresh_id(),
        ..entry()
    };
    let name = key_name(&e.id, SecretKind::Password);
    store
        .set(
            &e.id,
            SecretKind::Password,
            &stored(&e, SecretKind::Password, b"one"),
        )
        .unwrap();
    let key = ring.search(&name).unwrap();
    let meta = key.metadata().unwrap();
    assert_eq!(meta.get_perms().bits(), 0x3f00_0000);
    assert_eq!(meta.get_type(), KeyType::User);
    assert_eq!(meta.get_description(), name);
    assert_eq!(
        store
            .get(&e.id, SecretKind::Password)
            .unwrap()
            .unwrap()
            .secret
            .expose(),
        b"one"
    );

    // A second write replaces the value and keeps the mask.
    store
        .set(
            &e.id,
            SecretKind::Password,
            &stored(&e, SecretKind::Password, b"two"),
        )
        .unwrap();
    let key = ring.search(&name).unwrap();
    assert_eq!(key.metadata().unwrap().get_perms().bits(), 0x3f00_0000);
    assert_eq!(
        store
            .get(&e.id, SecretKind::Password)
            .unwrap()
            .unwrap()
            .secret
            .expose(),
        b"two"
    );

    store.delete(&e.id, SecretKind::Password).unwrap();
    assert!(store.get(&e.id, SecretKind::Password).unwrap().is_none());
    assert_eq!(ring.search(&name).unwrap_err(), KeyError::KeyDoesNotExist);
    store.delete(&e.id, SecretKind::Password).unwrap();
}

#[test]
fn an_oversized_keyutils_value_matches_no_entry_and_is_deleted_by_grant() {
    let ring = process_ring();
    let store = KeyringStore::new(ring, StoreKind::RunKeyring);
    let e = SavedConnection {
        id: fresh_id(),
        ..entry()
    };
    let mut raw = binding(&e, SecretKind::Password).to_vec();
    raw.extend(vec![b'x'; MAX_SECRET_LEN + 10]);
    ring.add_key(&key_name(&e.id, SecretKind::Password), &raw[..])
        .unwrap();
    let got = store.get(&e.id, SecretKind::Password).unwrap().unwrap();
    assert_eq!(got.binding, [0; 32]);
    assert!(got.secret.is_empty());
    assert_eq!(
        grant(&store, &e, SecretKind::Password).unwrap_err(),
        GrantError::Mismatch {
            kind: SecretKind::Password,
            delete_error: None
        }
    );
    assert!(store.get(&e.id, SecretKind::Password).unwrap().is_none());
}

#[test]
fn the_shared_user_session_keyring_is_recognised() {
    assert!(is_user_session_ring("_uid_ses.1000", 1000));
    assert!(!is_user_session_ring("_ses", 1000));
    assert!(!is_user_session_ring("_uid_ses.1001", 1000));
    assert!(!is_user_session_ring("_uid.1000", 1000));
    // Whatever this machine gives, the choice never panics.
    let _ = choose_ring();
}

// ---------------------------------------------------------------------------------------------
// Grant

#[test]
fn grant_gives_a_matching_secret_and_nothing_when_none_is_stored() {
    let store = MemoryStore::new(StoreKind::SecretService);
    let e = entry();
    assert!(grant(&store, &e, SecretKind::Password).unwrap().is_none());
    store
        .set(
            &e.id,
            SecretKind::Password,
            &stored(&e, SecretKind::Password, b"pw"),
        )
        .unwrap();
    assert_eq!(
        grant(&store, &e, SecretKind::Password)
            .unwrap()
            .unwrap()
            .expose(),
        b"pw"
    );
    let k = key_entry();
    store
        .set(
            &k.id,
            SecretKind::Passphrase,
            &stored(&k, SecretKind::Passphrase, b"pp"),
        )
        .unwrap();
    assert_eq!(
        grant(&store, &k, SecretKind::Passphrase)
            .unwrap()
            .unwrap()
            .expose(),
        b"pp"
    );
}

#[test]
fn grant_refuses_and_deletes_after_any_binding_change() {
    let changes: Vec<(SavedConnection, SecretKind)> = vec![
        (
            SavedConnection {
                host: "tampered".into(),
                ..entry()
            },
            SecretKind::Password,
        ),
        (
            SavedConnection {
                port: 2200,
                ..entry()
            },
            SecretKind::Password,
        ),
        (
            SavedConnection {
                user: Some("root".into()),
                ..entry()
            },
            SecretKind::Password,
        ),
        (
            SavedConnection {
                auth: AuthKind::Default,
                ..entry()
            },
            SecretKind::Password,
        ),
        (
            SavedConnection {
                auth: AuthKind::Key {
                    identity: PathBuf::from("/home/someone/.ssh/id_other"),
                },
                ..entry()
            },
            SecretKind::Passphrase,
        ),
    ];
    for (n, (now, kind)) in changes.into_iter().enumerate() {
        let store = MemoryStore::new(StoreKind::SecretService);
        let before = if kind == SecretKind::Passphrase {
            key_entry()
        } else {
            entry()
        };
        store
            .set(&before.id, kind, &stored(&before, kind, b"pw"))
            .unwrap();
        assert_eq!(
            grant(&store, &now, kind).unwrap_err(),
            GrantError::Mismatch {
                kind,
                delete_error: None
            },
            "change {n}"
        );
        assert!(!store.holds(&now.id, kind), "change {n}");
        assert_eq!(
            store.calls().last(),
            Some(&(MemOp::Delete, now.id, kind)),
            "change {n}"
        );
    }
}

#[test]
fn a_value_without_a_binding_is_refused_and_deleted() {
    let store = MemoryStore::new(StoreKind::SessionKeyring);
    let e = entry();
    store.put_raw(&e.id, SecretKind::Password, b"short");
    assert!(matches!(
        grant(&store, &e, SecretKind::Password),
        Err(GrantError::Mismatch { .. })
    ));
    assert!(!store.holds(&e.id, SecretKind::Password));
}

#[test]
fn a_mismatch_whose_delete_fails_still_refuses() {
    let store = MemoryStore::new(StoreKind::SecretService);
    let e = entry();
    store
        .set(
            &e.id,
            SecretKind::Password,
            &stored(&e, SecretKind::Password, b"pw"),
        )
        .unwrap();
    store.fail(MemOp::Delete, Some(StoreError::Locked));
    let now = SavedConnection {
        host: "tampered".into(),
        ..entry()
    };
    assert_eq!(
        grant(&store, &now, SecretKind::Password).unwrap_err(),
        GrantError::Mismatch {
            kind: SecretKind::Password,
            delete_error: Some(StoreError::Locked)
        }
    );
    assert!(store.holds(&e.id, SecretKind::Password));
}

#[test]
fn a_locked_store_grants_nothing_and_deletes_nothing() {
    let store = MemoryStore::new(StoreKind::SecretService);
    let e = entry();
    store
        .set(
            &e.id,
            SecretKind::Password,
            &stored(&e, SecretKind::Password, b"pw"),
        )
        .unwrap();
    store.fail(MemOp::Get, Some(StoreError::Locked));
    assert_eq!(
        grant(&store, &e, SecretKind::Password).unwrap_err(),
        GrantError::Store(StoreError::Locked)
    );
    assert!(store.holds(&e.id, SecretKind::Password));
    assert!(!store.calls().iter().any(|c| c.0 == MemOp::Delete));
}

// ---------------------------------------------------------------------------------------------
// pending_delete

#[test]
fn pending_deletes_clear_every_id_a_working_store_deletes() {
    let store = MemoryStore::new(StoreKind::SecretService);
    let a = SavedConnection {
        id: ConnId([1; 16]),
        ..entry()
    };
    let b = SavedConnection {
        id: ConnId([2; 16]),
        ..key_entry()
    };
    store
        .set(
            &a.id,
            SecretKind::Password,
            &stored(&a, SecretKind::Password, b"pw"),
        )
        .unwrap();
    store
        .set(
            &b.id,
            SecretKind::Passphrase,
            &stored(&b, SecretKind::Passphrase, b"pp"),
        )
        .unwrap();
    assert!(retry_pending_deletes(&store, &[a.id, b.id]).is_empty());
    assert!(!store.holds(&a.id, SecretKind::Password));
    assert!(!store.holds(&b.id, SecretKind::Passphrase));
    let deletes: Vec<_> = store
        .calls()
        .into_iter()
        .filter(|c| c.0 == MemOp::Delete)
        .map(|c| (c.1, c.2))
        .collect();
    assert_eq!(
        deletes,
        [
            (a.id, SecretKind::Password),
            (a.id, SecretKind::Passphrase),
            (b.id, SecretKind::Password),
            (b.id, SecretKind::Passphrase)
        ]
    );
}

#[test]
fn a_locked_or_silent_store_keeps_the_whole_pending_list() {
    let ids = [ConnId([1; 16]), ConnId([2; 16]), ConnId([3; 16])];
    for err in [StoreError::Locked, StoreError::Timeout, StoreError::Absent] {
        let store = MemoryStore::new(StoreKind::SecretService);
        store.fail(MemOp::Delete, Some(err.clone()));
        assert_eq!(retry_pending_deletes(&store, &ids), ids, "{err:?}");
        assert_eq!(store.calls().len(), 1, "{err:?}: stops at the first");
    }
}

#[test]
fn a_refused_delete_keeps_only_that_id() {
    let ids = [ConnId([1; 16]), ConnId([2; 16])];
    let store = MemoryStore::new(StoreKind::SecretService);
    store.fail(MemOp::Delete, Some(StoreError::Denied));
    assert_eq!(retry_pending_deletes(&store, &ids), ids);
    assert_eq!(store.calls().len(), 2, "one try per id, then the next id");
    store.fail(MemOp::Delete, None);
    assert!(retry_pending_deletes(&store, &ids).is_empty());
}

#[test]
fn a_keyring_store_deletes_its_copies_but_keeps_every_pending_id() {
    let a = SavedConnection {
        id: ConnId([1; 16]),
        ..entry()
    };
    let b = SavedConnection {
        id: ConnId([2; 16]),
        ..key_entry()
    };
    let ids = [a.id, b.id];
    for kind in [StoreKind::SessionKeyring, StoreKind::RunKeyring] {
        let store = MemoryStore::new(kind);
        store
            .set(
                &a.id,
                SecretKind::Password,
                &stored(&a, SecretKind::Password, b"pw"),
            )
            .unwrap();
        store
            .set(
                &b.id,
                SecretKind::Passphrase,
                &stored(&b, SecretKind::Passphrase, b"pp"),
            )
            .unwrap();
        assert_eq!(
            retry_pending_deletes(&store, &ids),
            ids,
            "{kind:?}: only a Secret Service run clears an id"
        );
        assert!(!store.holds(&a.id, SecretKind::Password), "{kind:?}");
        assert!(!store.holds(&b.id, SecretKind::Passphrase), "{kind:?}");
    }
}

#[test]
fn a_failing_keyring_delete_still_tries_every_id_and_keeps_them_all() {
    let ids = [ConnId([1; 16]), ConnId([2; 16])];
    for err in [StoreError::Denied, StoreError::Timeout, StoreError::Absent] {
        let store = MemoryStore::new(StoreKind::SessionKeyring);
        store.fail(MemOp::Delete, Some(err.clone()));
        assert_eq!(retry_pending_deletes(&store, &ids), ids, "{err:?}");
        assert_eq!(
            store.calls().len(),
            4,
            "{err:?}: best effort, both kinds of every id"
        );
    }
}

#[test]
fn no_store_keeps_the_pending_list_untouched() {
    let ids = [ConnId([1; 16])];
    assert_eq!(retry_pending_deletes(&NoStore, &ids), ids);
}

#[test]
fn the_memory_store_prints_no_secret() {
    let store = MemoryStore::new(StoreKind::SecretService);
    let e = entry();
    store
        .set(
            &e.id,
            SecretKind::Password,
            &stored(&e, SecretKind::Password, b"hunter2-canary"),
        )
        .unwrap();
    let shown = format!("{store:?}");
    assert!(!shown.contains("hunter2"), "{shown}");
    assert!(shown.contains("values: 1"), "{shown}");
}

// ---------------------------------------------------------------------------------------------
// Live Secret Service (a real session bus; never run by default)

#[test]
#[ignore = "needs a session bus with a Secret Service; run it on a private bus and keyring"]
fn live_secret_service_round_trip() {
    let store = open();
    assert_eq!(store.kind(), StoreKind::SecretService);
    let e = SavedConnection {
        id: fresh_id(),
        ..entry()
    };
    store
        .set(
            &e.id,
            SecretKind::Password,
            &stored(&e, SecretKind::Password, b"live-canary"),
        )
        .unwrap();

    let mut service = DbusService::default();
    service.connect().unwrap();
    let (item_label, attrs) = service
        .details(&account(&e.id, SecretKind::Password))
        .unwrap()
        .expect("the item is there");
    service.close();
    assert_eq!(item_label, label(&e.id, SecretKind::Password));
    assert_eq!(
        attrs,
        HashMap::from([
            ("service".to_string(), "vr-ide".to_string()),
            ("account".to_string(), account(&e.id, SecretKind::Password)),
        ])
    );
    for text in std::iter::once(&item_label).chain(attrs.values()) {
        for private in ["example-host", "someone", "work", "live-canary"] {
            assert!(!text.contains(private), "{text} holds {private}");
        }
    }

    assert_eq!(
        grant(&*store, &e, SecretKind::Password)
            .unwrap()
            .unwrap()
            .expose(),
        b"live-canary"
    );
    // A second write replaces the item instead of adding one.
    store
        .set(
            &e.id,
            SecretKind::Password,
            &stored(&e, SecretKind::Password, b"live-canary-2"),
        )
        .unwrap();
    assert_eq!(
        grant(&*store, &e, SecretKind::Password)
            .unwrap()
            .unwrap()
            .expose(),
        b"live-canary-2"
    );
    let moved = SavedConnection {
        host: "example-host2".into(),
        ..e.clone()
    };
    assert!(matches!(
        grant(&*store, &moved, SecretKind::Password),
        Err(GrantError::Mismatch {
            delete_error: None,
            ..
        })
    ));
    assert!(store.get(&e.id, SecretKind::Password).unwrap().is_none());
    store.delete(&e.id, SecretKind::Password).unwrap();
}

#[test]
#[ignore = "locks the default collection: a private keyring only (VR_IDE_LIVE_PRIVATE_KEYRING=1)"]
fn live_locked_collection_reads_as_locked() {
    assert_eq!(
        std::env::var("VR_IDE_LIVE_PRIVATE_KEYRING").as_deref(),
        Ok("1"),
        "refusing to lock a keyring that is not a private test keyring"
    );
    let store = open();
    assert_eq!(store.kind(), StoreKind::SecretService);
    let e = SavedConnection {
        id: fresh_id(),
        ..entry()
    };
    store
        .set(
            &e.id,
            SecretKind::Password,
            &stored(&e, SecretKind::Password, b"live-canary"),
        )
        .unwrap();
    let mut service = DbusService::default();
    service.connect().unwrap();
    service.lock_default().unwrap();
    service.close();
    // No prompter on the private bus: the unlock prompt fails at once.
    assert_eq!(
        store.get(&e.id, SecretKind::Password).unwrap_err(),
        StoreError::Locked
    );
    assert_eq!(
        store
            .set(
                &e.id,
                SecretKind::Password,
                &stored(&e, SecretKind::Password, b"x")
            )
            .unwrap_err(),
        StoreError::Locked
    );
    assert_eq!(
        store.delete(&e.id, SecretKind::Password).unwrap_err(),
        StoreError::Locked
    );
    // A probe of the locked keyring keeps the Secret Service.
    assert_eq!(open().kind(), StoreKind::SecretService);
}
