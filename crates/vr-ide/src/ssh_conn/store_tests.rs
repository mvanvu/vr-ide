use std::collections::HashSet;
use std::os::unix::fs::PermissionsExt;

use super::*;

/// A temp folder with `state/` (the store's folder, created by the store) and `home/` holding
/// `.ssh/id_example`.
struct Env {
    _dir: tempfile::TempDir,
    state: PathBuf,
    home: PathBuf,
}

impl Env {
    fn new() -> Env {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("state");
        let home = dir.path().join("home");
        std::fs::create_dir_all(home.join(".ssh")).unwrap();
        std::fs::write(home.join(".ssh/id_example"), b"key").unwrap();
        Env {
            _dir: dir,
            state,
            home,
        }
    }

    fn store(&self) -> Store {
        Store::new(&self.state)
    }

    fn file(&self) -> PathBuf {
        self.state.join(FILE_NAME)
    }

    fn save(&self, d: &Draft) -> Result<Saved, SaveError> {
        self.store().save(None, d, &self.home)
    }

    /// Writes `text` as the store file with `mode`.
    fn write_raw(&self, text: &[u8], mode: u32) {
        std::fs::create_dir_all(&self.state).unwrap();
        std::fs::write(self.file(), text).unwrap();
        std::fs::set_permissions(self.file(), std::fs::Permissions::from_mode(mode)).unwrap();
    }

    fn write_entries(&self, entries: Vec<FileEntry>) {
        let data = FileData {
            connections: entries,
            ..FileData::default()
        };
        self.write_raw(toml::to_string(&data).unwrap().as_bytes(), 0o600);
    }

    fn bytes(&self) -> Vec<u8> {
        std::fs::read(self.file()).unwrap()
    }
}

fn draft(host: &str) -> Draft {
    Draft {
        host: host.to_string(),
        ..Draft::default()
    }
}

fn full_draft() -> Draft {
    Draft {
        name: "web-prod".into(),
        host: "host.example".into(),
        port: "2222".into(),
        user: "deploy".into(),
        auth: AuthChoice::Key,
        identity_file: "~/.ssh/id_example".into(),
        start_folder: "/srv/project-a".into(),
        has_password: true,
        has_passphrase: true,
    }
}

/// A table that passes the load checks.
fn valid_table() -> FileEntry {
    FileEntry {
        id: ConnId::random().unwrap().to_string(),
        name: "web-prod".into(),
        host: "host.example".into(),
        port: 22,
        user: Some("deploy".into()),
        auth: "key".into(),
        identity_file: Some("/home/user/.ssh/id_example".into()),
        start_folder: Some("/srv/project-a".into()),
        has_password: false,
        has_passphrase: true,
    }
}

fn invalid(r: Result<Saved, SaveError>) -> Vec<Problem> {
    match r {
        Err(SaveError::Invalid(p)) => p,
        other => panic!("expected Invalid, got {other:?}"),
    }
}

/// Resets the test uid when the test ends, also on a failed assert.
struct UidGuard;

impl UidGuard {
    fn set(uid: u32) -> UidGuard {
        TEST_UID.with(|c| c.set(Some(uid)));
        UidGuard
    }
}

impl Drop for UidGuard {
    fn drop(&mut self) {
        TEST_UID.with(|c| c.set(None));
    }
}

struct FailGuard;

impl FailGuard {
    fn set() -> FailGuard {
        FAIL_BEFORE_RENAME.with(|c| c.set(true));
        FailGuard
    }
}

impl Drop for FailGuard {
    fn drop(&mut self) {
        FAIL_BEFORE_RENAME.with(|c| c.set(false));
    }
}

#[test]
fn a_saved_connection_survives_a_restart_with_every_field() {
    let env = Env::new();
    let saved = env.save(&full_draft()).unwrap();
    let c = &saved.conn;
    assert_eq!(c.name, "web-prod");
    assert_eq!(c.host, "host.example");
    assert_eq!(c.port, 2222);
    assert_eq!(c.user.as_deref(), Some("deploy"));
    assert_eq!(
        c.auth,
        AuthKind::Key {
            identity: env.home.join(".ssh/id_example")
        }
    );
    assert_eq!(c.start_folder.as_deref(), Some(Path::new("/srv/project-a")));
    // A password flag means nothing for key sign-in.
    assert!(!c.has_password);
    assert!(c.has_passphrase);

    let list = Store::new(&env.state).load().unwrap();
    assert_eq!(list.entries.len(), 1);
    assert_eq!(list.entries[0].conn.as_ref().unwrap(), c);
    assert_eq!(list.entries[0].id, c.id);
    assert_eq!(list.entries[0].draft, Draft::of(c));
    assert_eq!(saved.list, list);
}

#[test]
fn empty_port_and_user_take_their_defaults() {
    let env = Env::new();
    let c = env.save(&draft("192.0.2.10")).unwrap().conn;
    assert_eq!(c.port, DEFAULT_PORT);
    assert_eq!(c.user, None);
    assert_eq!(c.auth, AuthKind::Default);
    assert_eq!(c.start_folder, None);
}

#[test]
fn resolve_reads_a_draft_as_save_writes_it() {
    let env = Env::new();
    let password = Draft {
        port: String::new(),
        auth: AuthChoice::Password,
        has_password: true,
        has_passphrase: true,
        ..draft("192.0.2.10")
    };
    let mut key = full_draft();
    key.name.clear();
    for d in [full_draft(), key, password, draft("h2.example")] {
        let saved = env.store().save(None, &d, &env.home).unwrap().conn;
        let resolved = resolve(&d, saved.id, &env.home).unwrap();
        assert_eq!(resolved, saved, "{d:?}");
    }
    // An invalid draft gives the problems `check` gives.
    let mut bad = full_draft();
    bad.name = "web-other".into();
    bad.host = "-oProxyCommand=x".into();
    bad.port = "0".into();
    bad.identity_file = "~/.ssh/missing".into();
    let id = ConnId::random().unwrap();
    let list = env.store().load().unwrap();
    assert_eq!(
        resolve(&bad, id, &env.home).unwrap_err(),
        check(&bad, None, &list, &env.home).unwrap_err()
    );
}

#[test]
fn a_missing_file_is_an_empty_list() {
    let env = Env::new();
    assert_eq!(env.store().load().unwrap(), List::default());
    assert!(!env.file().exists());
}

#[test]
fn the_file_is_private_whatever_the_umask() {
    let env = Env::new();
    let old = rustix::process::umask(rustix::fs::Mode::from_raw_mode(0o022));
    let saved = env.save(&draft("host.example"));
    rustix::process::umask(old);
    saved.unwrap();
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&env.file()), 0o600);
    assert_eq!(mode(&env.state.join(LOCK_NAME)), 0o600);
    assert_eq!(mode(&env.state), 0o700);
}

#[test]
fn the_file_holds_only_the_listed_keys() {
    let env = Env::new();
    env.save(&full_draft()).unwrap();
    let mut p = draft("192.0.2.10");
    p.auth = AuthChoice::Password;
    p.has_password = true;
    let id = env.save(&p).unwrap().conn.id;
    env.store().remove(id, true).unwrap();
    env.save(&p).unwrap();

    let text = String::from_utf8(env.bytes()).unwrap();
    let table: toml::Table = toml::from_str(&text).unwrap();
    let top: HashSet<&str> = table.keys().map(String::as_str).collect();
    assert_eq!(
        top,
        HashSet::from(["version", "pending_delete", "connection"])
    );
    let allowed = HashSet::from([
        "id",
        "name",
        "host",
        "port",
        "user",
        "auth",
        "identity_file",
        "start_folder",
        "has_password",
        "has_passphrase",
    ]);
    let conns = table["connection"].as_array().unwrap();
    assert_eq!(conns.len(), 2);
    for c in conns {
        for k in c.as_table().unwrap().keys() {
            assert!(allowed.contains(k.as_str()), "unexpected key {k}");
        }
    }
    assert_eq!(table["version"].as_integer(), Some(1));
    assert_eq!(table["pending_delete"].as_array().unwrap().len(), 1);
}

#[test]
fn ids_are_unique_and_hex() {
    let list = List::default();
    let ids: HashSet<String> = (0..10_000)
        .map(|_| new_id(&list).unwrap().to_string())
        .collect();
    assert_eq!(ids.len(), 10_000);
    for id in &ids {
        assert_eq!(id.len(), 32);
        assert!(
            id.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        );
    }
}

#[test]
fn remove_then_add_gives_a_new_id() {
    let env = Env::new();
    let d = draft("host.example");
    let first = env.save(&d).unwrap().conn.id;
    let list = env.store().remove(first, true).unwrap();
    assert!(list.entries.is_empty());
    assert_eq!(list.pending_delete, vec![first]);
    let second = env.save(&d).unwrap().conn.id;
    assert_ne!(first, second);
}

#[test]
fn pending_delete_survives_a_reload() {
    let env = Env::new();
    let a = env.save(&draft("host.example")).unwrap().conn.id;
    let b = env.save(&draft("192.0.2.10")).unwrap().conn.id;
    env.store().remove(a, true).unwrap();
    // Removing again lists the id once.
    env.store().remove(a, true).unwrap();
    env.store().remove(b, false).unwrap();
    let list = Store::new(&env.state).load().unwrap();
    assert!(list.entries.is_empty());
    assert_eq!(list.pending_delete, vec![a]);
    let list = env.store().pending_done(a).unwrap();
    assert!(list.pending_delete.is_empty());
    assert!(
        Store::new(&env.state)
            .load()
            .unwrap()
            .pending_delete
            .is_empty()
    );
}

#[test]
fn an_empty_name_takes_the_host_with_the_smallest_free_suffix() {
    let env = Env::new();
    let names: Vec<String> = (0..3)
        .map(|_| env.save(&draft("host.example")).unwrap().conn.name)
        .collect();
    assert_eq!(
        names,
        ["host.example", "host.example (2)", "host.example (3)"]
    );
    let list = env.store().load().unwrap();
    let second = list.entries[1].id;
    env.store().remove(second, false).unwrap();
    assert_eq!(
        env.save(&draft("host.example")).unwrap().conn.name,
        "host.example (2)"
    );
    // Letter case is ignored when a name is taken.
    assert_eq!(
        env.save(&draft("HOST.example")).unwrap().conn.name,
        "HOST.example (4)"
    );
}

#[test]
fn an_edited_entry_with_an_empty_name_may_keep_its_own() {
    let env = Env::new();
    let c = env.save(&draft("host.example")).unwrap().conn;
    let again = env
        .store()
        .save(Some(c.id), &draft("host.example"), &env.home)
        .unwrap();
    assert_eq!(again.conn.name, "host.example");
    assert_eq!(again.conn.id, c.id);
    assert_eq!(again.list.entries.len(), 1);
}

#[test]
fn a_long_host_is_cut_to_fit_the_suffix() {
    let env = Env::new();
    let host = "h".repeat(100);
    let first = env.save(&draft(&host)).unwrap().conn.name;
    let second = env.save(&draft(&host)).unwrap().conn.name;
    assert_eq!(first, "h".repeat(64));
    assert_eq!(second, format!("{} (2)", "h".repeat(60)));
    assert_eq!(second.chars().count(), NAME_MAX);
}

#[test]
fn the_name_search_is_bounded() {
    // A full list of one host still leaves a free suffix.
    let taken: Vec<String> = (1..=MAX_ENTRIES)
        .map(|n| match n {
            1 => "host.example".to_string(),
            n => format!("host.example ({n})"),
        })
        .collect();
    let name = unique_name("host.example", |n| taken.iter().any(|t| t == n));
    assert_eq!(name, format!("host.example ({})", MAX_ENTRIES + 1));
    // A rule that takes every name ends the search instead of looping.
    let name = unique_name("host.example", |_| true);
    assert_eq!(name, format!("host.example ({})", MAX_ENTRIES + 2));
}

#[test]
fn a_typed_duplicate_name_is_an_error() {
    let env = Env::new();
    let c = env.save(&full_draft()).unwrap().conn;
    let mut d = draft("192.0.2.10");
    d.name = "WEB-prod".into();
    assert_eq!(invalid(env.save(&d)), vec![Problem::NameTaken]);
    let list = env.store().load().unwrap();
    assert_eq!(
        check(&d, None, &list, &env.home),
        Err(vec![Problem::NameTaken])
    );
    // The entry itself keeps its name on Edit.
    assert_eq!(check(&d, Some(c.id), &list, &env.home), Ok(()));
}

#[test]
fn edit_keeps_the_id_and_the_place_in_the_list() {
    let env = Env::new();
    let a = env.save(&draft("host.example")).unwrap().conn;
    let b = env.save(&draft("192.0.2.10")).unwrap().conn;
    let mut d = Draft::of(&a);
    d.port = "2200".into();
    let saved = env.store().save(Some(a.id), &d, &env.home).unwrap();
    assert_eq!(saved.conn.id, a.id);
    assert_eq!(saved.conn.port, 2200);
    let ids: Vec<ConnId> = saved.list.entries.iter().map(|e| e.id).collect();
    assert_eq!(ids, vec![a.id, b.id]);
}

#[test]
fn saving_a_removed_entry_is_gone() {
    let env = Env::new();
    let a = env.save(&draft("host.example")).unwrap().conn;
    env.store().remove(a.id, false).unwrap();
    let before = env.bytes();
    let r = env.store().save(Some(a.id), &Draft::of(&a), &env.home);
    assert!(matches!(r, Err(SaveError::Gone)), "{r:?}");
    let r = env
        .store()
        .set_secret_flag(a.id, SecretKind::Password, true);
    assert!(matches!(r, Err(SaveError::Gone)), "{r:?}");
    assert_eq!(env.bytes(), before);
}

#[test]
fn secret_flags_are_recorded() {
    let env = Env::new();
    let a = env.save(&draft("host.example")).unwrap().conn;
    let list = env
        .store()
        .set_secret_flag(a.id, SecretKind::Passphrase, true)
        .unwrap();
    // A flag that does not fit the sign-in kind reads as false.
    assert!(!list.entries[0].conn.as_ref().unwrap().has_passphrase);
    let mut d = Draft::of(&a);
    d.auth = AuthChoice::Password;
    env.store().save(Some(a.id), &d, &env.home).unwrap();
    let list = env
        .store()
        .set_secret_flag(a.id, SecretKind::Password, true)
        .unwrap();
    assert!(list.entries[0].conn.as_ref().unwrap().has_password);
    let list = env
        .store()
        .set_secret_flag(a.id, SecretKind::Password, false)
        .unwrap();
    assert!(!list.entries[0].conn.as_ref().unwrap().has_password);
}

/// What each bad value is refused as, at Save and at load (SEC-S2-3).
const BAD: &[(Field, &str, Problem)] = &[
    (Field::Host, "-oProxyCommand=x", Problem::HostBad),
    (Field::Host, "a b", Problem::HostBad),
    (Field::Host, "h%r", Problem::HostBad),
    (Field::Host, "$(id)", Problem::HostBad),
    (Field::Host, "x\nHost *", Problem::HostBad),
    (Field::Host, "ssh://h", Problem::HostBad),
    (Field::Host, "host.example;id", Problem::HostBad),
    (Field::Host, "u@host.example", Problem::HostBad),
    (Field::Host, "host.example:22", Problem::HostBad),
    (Field::Host, "h\u{e9}st", Problem::HostBad),
    (Field::Host, "~", Problem::HostBad),
    (Field::Host, "::ffff:192.0.2.10", Problem::HostV6),
    (Field::Host, "[::ffff:192.0.2.10%eth0]", Problem::HostV6),
    (Field::Host, "[::ffff:192.0.2.10", Problem::HostV6),
    (Field::Host, "[zz]", Problem::HostV6),
    (Field::Host, "[-1]", Problem::HostV6),
    (Field::User, "-oProxyCommand=x", Problem::UserBad),
    (Field::User, "u;id", Problem::UserBad),
    (Field::User, "a b", Problem::UserBad),
    (Field::User, "$(id)", Problem::UserBad),
    (Field::User, "u@h", Problem::UserBad),
    (Field::User, "u:p", Problem::UserBad),
    (Field::User, "~", Problem::UserBad),
    (Field::Name, "\u{202e}name", Problem::NameBad),
    (Field::Name, "a\u{1b}[2Jb", Problem::NameBad),
    (Field::Name, "-name", Problem::NameBad),
    (Field::Name, "a\u{200b}b", Problem::NameBad),
    (Field::Name, "a\u{feff}b", Problem::NameBad),
    (Field::Name, "   ", Problem::NameBad),
    (Field::Port, "0", Problem::PortBad),
    (Field::Port, "65536", Problem::PortBad),
    (Field::Port, "99999", Problem::PortBad),
    (Field::Port, "-1", Problem::PortBad),
    (Field::KeyFile, "relative/id_example", Problem::KeyFileBad),
    (Field::KeyFile, "~user/id_example", Problem::KeyFileBad),
    (
        Field::KeyFile,
        "/home/user/.ssh/id\nexample",
        Problem::KeyFileBad,
    ),
    (
        Field::KeyFile,
        "-i/home/user/id_example",
        Problem::KeyFileBad,
    ),
    (
        Field::KeyFile,
        "/home/user/.ssh/id_example.pub",
        Problem::KeyFilePublic,
    ),
    (Field::StartFolder, "~/project-a", Problem::StartFolderBad),
    (Field::StartFolder, "project-a", Problem::StartFolderBad),
    (
        Field::StartFolder,
        "-oProxyCommand=x",
        Problem::StartFolderBad,
    ),
    (Field::StartFolder, "/srv/\u{0}x", Problem::StartFolderBad),
    (
        Field::StartFolder,
        "/srv/\u{202e}x",
        Problem::StartFolderBad,
    ),
];

fn set_draft(d: &mut Draft, field: Field, value: &str) {
    match field {
        Field::Name => d.name = value.into(),
        Field::Host => d.host = value.into(),
        Field::Port => d.port = value.into(),
        Field::User => d.user = value.into(),
        Field::Auth => unreachable!(),
        Field::KeyFile => {
            d.auth = AuthChoice::Key;
            d.identity_file = value.into();
        }
        Field::StartFolder => d.start_folder = value.into(),
    }
}

fn set_table(t: &mut FileEntry, field: Field, value: &str) {
    match field {
        Field::Name => t.name = value.into(),
        Field::Host => t.host = value.into(),
        Field::Port => t.port = value.parse().unwrap(),
        Field::User => t.user = Some(value.into()),
        Field::Auth => t.auth = value.into(),
        Field::KeyFile => t.identity_file = Some(value.into()),
        Field::StartFolder => t.start_folder = Some(value.into()),
    }
}

#[test]
fn injection_table_is_refused_at_save_and_at_load() {
    for &(field, value, problem) in BAD {
        let env = Env::new();
        let mut d = full_draft();
        set_draft(&mut d, field, value);
        assert_eq!(
            invalid(env.save(&d)),
            vec![problem],
            "save {field:?} {value:?}"
        );
        assert!(!env.file().exists(), "save {field:?} {value:?} wrote");

        let mut t = valid_table();
        set_table(&mut t, field, value);
        env.write_entries(vec![t]);
        let before = env.bytes();
        let list = env.store().load().unwrap();
        assert_eq!(
            list.entries[0].conn,
            Err(vec![problem]),
            "load {field:?} {value:?}"
        );
        let shown = match field {
            Field::Port => list.entries[0].draft.port.clone(),
            Field::KeyFile => list.entries[0].draft.identity_file.clone(),
            Field::StartFolder => list.entries[0].draft.start_folder.clone(),
            Field::Name => list.entries[0].draft.name.clone(),
            Field::Host => list.entries[0].draft.host.clone(),
            Field::User => list.entries[0].draft.user.clone(),
            Field::Auth => unreachable!(),
        };
        assert_eq!(shown, value, "the form shows the loaded value");
        assert_eq!(env.bytes(), before);
    }
}

#[test]
fn a_leading_dash_is_refused_in_every_word_field() {
    let env = Env::new();
    for field in [Field::Name, Field::Host, Field::User, Field::StartFolder] {
        let mut d = full_draft();
        set_draft(&mut d, field, "-x");
        assert_eq!(invalid(env.save(&d)).len(), 1, "{field:?}");
    }
    let mut d = full_draft();
    set_draft(&mut d, Field::KeyFile, "-x");
    assert_eq!(invalid(env.save(&d)), vec![Problem::KeyFileBad]);
    assert!(!env.file().exists());
}

#[test]
fn every_problem_is_listed_in_field_order() {
    let env = Env::new();
    let d = Draft {
        name: "-".into(),
        host: String::new(),
        port: "x".into(),
        user: "-u".into(),
        auth: AuthChoice::Key,
        identity_file: String::new(),
        start_folder: "x".into(),
        ..Draft::default()
    };
    assert_eq!(
        invalid(env.save(&d)),
        vec![
            Problem::NameBad,
            Problem::HostMissing,
            Problem::PortBad,
            Problem::UserBad,
            Problem::KeyFileBad,
            Problem::StartFolderBad,
        ]
    );
}

#[test]
fn a_name_of_64_characters_is_kept_and_65_refused() {
    let env = Env::new();
    let mut d = draft("host.example");
    d.name = "\u{e9}".repeat(64);
    assert_eq!(env.save(&d).unwrap().conn.name, d.name);
    d.name.push('x');
    assert_eq!(invalid(env.save(&d)), vec![Problem::NameBad]);
}

#[test]
fn the_longest_paths_and_host_pass_and_one_more_byte_fails() {
    let env = Env::new();
    let mut d = draft(&"h".repeat(253));
    d.start_folder = format!("/{}", "a".repeat(PATH_MAX - 1));
    env.save(&d).unwrap();
    d.start_folder.push('a');
    assert_eq!(invalid(env.save(&d)), vec![Problem::StartFolderBad]);
    let d = draft(&"h".repeat(254));
    assert_eq!(invalid(env.save(&d)), vec![Problem::HostBad]);
}

#[test]
fn tilde_is_expanded_for_the_key_file_only() {
    let env = Env::new();
    let mut d = draft("host.example");
    d.name = "~".into();
    d.auth = AuthChoice::Key;
    d.identity_file = "~/.ssh/id_example".into();
    let c = env.save(&d).unwrap().conn;
    assert_eq!(c.name, "~");
    assert_eq!(
        c.auth,
        AuthKind::Key {
            identity: env.home.join(".ssh/id_example")
        }
    );
    d.name.clear();
    d.start_folder = "~/project-a".into();
    assert_eq!(invalid(env.save(&d)), vec![Problem::StartFolderBad]);

    // The file holds what Save wrote: a `~/` read back is not expanded.
    let mut t = valid_table();
    t.identity_file = Some("~/.ssh/id_example".into());
    env.write_entries(vec![t]);
    assert_eq!(
        env.store().load().unwrap().entries[0].conn,
        Err(vec![Problem::KeyFileBad])
    );
}

#[test]
fn a_key_file_must_be_a_readable_regular_file_here() {
    let env = Env::new();
    let mut d = draft("host.example");
    d.auth = AuthChoice::Key;
    for missing in [
        "/home/user/.ssh/id_example".to_string(),
        env.home.join(".ssh").display().to_string(),
    ] {
        d.identity_file = missing;
        assert_eq!(invalid(env.save(&d)), vec![Problem::KeyFileMissing]);
    }
    let link = env.home.join(".ssh/id_link");
    std::os::unix::fs::symlink(env.home.join(".ssh/id_example"), &link).unwrap();
    d.identity_file = link.display().to_string();
    env.save(&d).unwrap();
}

#[test]
fn a_fifo_key_file_is_refused_without_opening() {
    let env = Env::new();
    let fifo = env.home.join(".ssh/id_fifo");
    rustix::fs::mknodat(
        rustix::fs::CWD,
        &fifo,
        rustix::fs::FileType::Fifo,
        rustix::fs::Mode::from_raw_mode(0o600),
        0,
    )
    .unwrap();
    let mut d = draft("host.example");
    d.auth = AuthChoice::Key;
    d.identity_file = fifo.display().to_string();
    assert_eq!(invalid(env.save(&d)), vec![Problem::KeyFileMissing]);
}

#[test]
fn argv_words_of_a_valid_entry() {
    let env = Env::new();
    let c = env.save(&full_draft()).unwrap().conn;
    assert_eq!(
        target(&c).unwrap().words(),
        ["-p", "2222", "deploy@host.example"]
    );
    let c = env.save(&draft("192.0.2.10")).unwrap().conn;
    assert_eq!(target(&c).unwrap().words(), ["-p", "22", "192.0.2.10"]);
    let mut d = draft("[::ffff:192.0.2.10]");
    d.user = "deploy".into();
    let c = env.save(&d).unwrap().conn;
    assert_eq!(
        target(&c).unwrap().words(),
        ["-p", "22", "deploy@::ffff:192.0.2.10"]
    );
    // Every loaded valid entry has a target.
    for e in env.store().load().unwrap().entries {
        assert!(target(e.conn.as_ref().unwrap()).is_some());
    }
}

#[test]
fn group_or_other_writable_file_is_refused_and_kept() {
    let env = Env::new();
    env.save(&draft("host.example")).unwrap();
    let body = env.bytes();
    for (mode, refused) in [
        (0o664, Some(Refused::WritableByOthers)),
        (0o646, Some(Refused::WritableByOthers)),
        (0o622, Some(Refused::WritableByOthers)),
        (0o644, None),
        (0o400, None),
    ] {
        env.write_raw(&body, mode);
        match refused {
            Some(r) => assert_eq!(env.store().load(), Err(r), "{mode:o}"),
            None => assert_eq!(env.store().load().unwrap().entries.len(), 1, "{mode:o}"),
        }
        assert_eq!(env.bytes(), body);
        let now = std::fs::metadata(env.file()).unwrap().permissions().mode() & 0o777;
        assert_eq!(now, mode);
    }
}

/// Every change refuses a refused file and leaves its bytes and mode alone.
fn assert_never_rewritten(env: &Env, r: Refused) {
    let before = std::fs::symlink_metadata(env.file()).unwrap();
    let bytes = std::fs::read(env.file()).ok();
    let id = ConnId::random().unwrap();
    let s = env.store();
    let results = [
        s.save(None, &draft("host.example"), &env.home).map(drop),
        s.save(Some(id), &draft("host.example"), &env.home)
            .map(drop),
        s.remove(id, true).map(drop),
        s.pending_done(id).map(drop),
        s.set_secret_flag(id, SecretKind::Password, true).map(drop),
    ];
    for res in results {
        assert!(
            matches!(res, Err(SaveError::Refused(got)) if got == r),
            "{res:?}"
        );
    }
    let after = std::fs::symlink_metadata(env.file()).unwrap();
    assert_eq!(after.ino(), before.ino());
    assert_eq!(after.mode(), before.mode());
    assert_eq!(std::fs::read(env.file()).ok(), bytes);
    assert!(!env.state.join(TEMP_NAME).exists());
}

#[test]
fn a_refused_file_is_never_rewritten() {
    let env = Env::new();
    env.save(&draft("host.example")).unwrap();
    let body = env.bytes();
    env.write_raw(&body, 0o664);
    assert_never_rewritten(&env, Refused::WritableByOthers);
}

#[test]
fn a_link_is_refused_and_kept() {
    let env = Env::new();
    env.save(&draft("host.example")).unwrap();
    let body = env.bytes();
    let real = env.state.join("elsewhere");
    std::fs::rename(env.file(), &real).unwrap();
    std::os::unix::fs::symlink(&real, env.file()).unwrap();
    assert_eq!(env.store().load(), Err(Refused::Link));
    assert_never_rewritten(&env, Refused::Link);
    assert!(
        std::fs::symlink_metadata(env.file())
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(std::fs::read(&real).unwrap(), body);
}

#[test]
fn a_folder_or_a_fifo_is_refused() {
    let env = Env::new();
    std::fs::create_dir_all(env.file()).unwrap();
    assert_eq!(env.store().load(), Err(Refused::NotRegular));
    assert_never_rewritten(&env, Refused::NotRegular);
    std::fs::remove_dir(env.file()).unwrap();
    rustix::fs::mknodat(
        rustix::fs::CWD,
        env.file(),
        rustix::fs::FileType::Fifo,
        rustix::fs::Mode::from_raw_mode(0o600),
        0,
    )
    .unwrap();
    assert_eq!(env.store().load(), Err(Refused::NotRegular));
}

#[test]
fn a_foreign_owner_is_refused_and_kept() {
    let env = Env::new();
    env.save(&draft("host.example")).unwrap();
    let body = env.bytes();
    let _uid = UidGuard::set(rustix::process::getuid().as_raw() + 1);
    assert_eq!(env.store().load(), Err(Refused::OtherOwner));
    let r = env.save(&draft("host.example"));
    assert!(r.is_err(), "{r:?}");
    assert_eq!(env.bytes(), body);
}

#[test]
fn a_large_file_is_refused_and_kept() {
    let env = Env::new();
    let mut body = b"version = 1\n".to_vec();
    body.resize(300 * 1024, b'\n');
    env.write_raw(&body, 0o600);
    assert_eq!(env.store().load(), Err(Refused::TooLarge));
    assert_never_rewritten(&env, Refused::TooLarge);
    // Exactly the limit is read.
    body.truncate(MAX_BYTES as usize);
    env.write_raw(&body, 0o600);
    assert_eq!(env.store().load().unwrap(), List::default());
}

#[test]
fn too_many_entries_are_refused_and_kept() {
    let env = Env::new();
    let table = |i: usize| FileEntry {
        name: format!("n{i}"),
        ..valid_table()
    };
    env.write_entries((0..=MAX_ENTRIES).map(table).collect());
    assert_eq!(env.store().load(), Err(Refused::TooMany));
    assert_never_rewritten(&env, Refused::TooMany);

    env.write_entries((0..MAX_ENTRIES).map(table).collect());
    assert_eq!(env.store().load().unwrap().entries.len(), MAX_ENTRIES);
    let before = env.bytes();
    let r = env.save(&draft("host.example"));
    assert!(matches!(r, Err(SaveError::Full)), "{r:?}");
    assert_eq!(env.bytes(), before);
}

#[test]
fn a_file_that_would_pass_the_size_limit_is_not_written() {
    let env = Env::new();
    let long = format!("/{}", "a".repeat(PATH_MAX - 1));
    let mut d = draft("host.example");
    d.start_folder = long;
    let mut last = Vec::new();
    let mut too_large = false;
    for _ in 0..MAX_ENTRIES {
        match env.save(&d) {
            Ok(_) => last = env.bytes(),
            Err(SaveError::TooLarge) => {
                too_large = true;
                break;
            }
            Err(e) => panic!("{e:?}"),
        }
    }
    assert!(too_large);
    assert_eq!(env.bytes(), last);
    assert!(env.store().load().is_ok());
}

#[test]
fn a_file_that_is_not_a_valid_list_is_refused_and_kept() {
    let id = ConnId::random().unwrap().to_string();
    let table = FileEntry {
        id: id.clone(),
        ..valid_table()
    };
    let cases: Vec<Vec<u8>> = vec![
        b"not toml [[".to_vec(),
        vec![0xff, 0xfe],
        b"".to_vec(),
        b"version = 2\n".to_vec(),
        b"version = \"1\"\n".to_vec(),
        b"version = 1\npending_delete = [\"xyz\"]\n".to_vec(),
        b"version = 1\n[[connection]]\nid = \"ABC\"\nhost = \"host.example\"\n".to_vec(),
        toml::to_string(&FileData {
            connections: vec![table.clone(), table],
            ..FileData::default()
        })
        .unwrap()
        .into_bytes(),
    ];
    for body in cases {
        let env = Env::new();
        env.write_raw(&body, 0o600);
        assert_eq!(
            env.store().load(),
            Err(Refused::NotValid),
            "{}",
            String::from_utf8_lossy(&body)
        );
        assert_never_rewritten(&env, Refused::NotValid);
    }
}

#[test]
fn an_invalid_entry_is_kept_and_written_back_unchanged() {
    let env = Env::new();
    let mut bad = valid_table();
    bad.host = "-oProxyCommand=x".into();
    bad.auth = "telnet".into();
    bad.identity_file = None;
    let mut missing = FileEntry {
        id: ConnId::random().unwrap().to_string(),
        ..FileEntry::default()
    };
    missing.host = "host.example".into();
    env.write_entries(vec![bad.clone(), missing]);
    let list = env.store().load().unwrap();
    assert_eq!(
        list.entries[0].conn,
        Err(vec![Problem::HostBad, Problem::AuthBad])
    );
    assert_eq!(list.entries[0].draft.host, "-oProxyCommand=x");
    assert_eq!(
        list.entries[1].conn,
        Err(vec![Problem::NameBad, Problem::PortBad, Problem::AuthBad])
    );

    env.save(&draft("192.0.2.10")).unwrap();
    let again = env.store().load().unwrap();
    assert_eq!(again.entries.len(), 3);
    assert_eq!(again.entries[0], list.entries[0]);
    assert_eq!(again.entries[1], list.entries[1]);
    let text = String::from_utf8(env.bytes()).unwrap();
    assert!(text.contains("auth = \"telnet\""));

    // Edit with the fields fixed makes it a valid entry under the same id.
    let id: ConnId = bad.id.parse().unwrap();
    let mut d = again.entries[0].draft.clone();
    d.host = "host.example".into();
    d.auth = AuthChoice::Default;
    let saved = env.store().save(Some(id), &d, &env.home).unwrap();
    assert_eq!(saved.conn.id, id);
    assert!(saved.list.entries[0].conn.is_ok());
}

#[test]
fn a_failed_write_leaves_the_old_file() {
    let env = Env::new();
    env.save(&draft("host.example")).unwrap();
    let before = env.bytes();
    {
        let _fail = FailGuard::set();
        let r = env.save(&draft("192.0.2.10"));
        assert!(matches!(r, Err(SaveError::Io(_))), "{r:?}");
    }
    assert_eq!(env.bytes(), before);
    assert!(!env.state.join(TEMP_NAME).exists());
    assert_eq!(env.store().load().unwrap().entries.len(), 1);
    env.save(&draft("192.0.2.10")).unwrap();
    assert_eq!(env.store().load().unwrap().entries.len(), 2);
}

#[test]
fn a_stale_temp_does_not_block_or_leak() {
    let env = Env::new();
    std::fs::create_dir_all(&env.state).unwrap();
    // A temp left as a link to another file: removed, never written through.
    let outside = env.state.join("outside");
    std::fs::write(&outside, b"keep").unwrap();
    std::os::unix::fs::symlink(&outside, env.state.join(TEMP_NAME)).unwrap();
    env.save(&draft("host.example")).unwrap();
    assert_eq!(std::fs::read(&outside).unwrap(), b"keep");
    assert!(std::fs::symlink_metadata(env.state.join(TEMP_NAME)).is_err());
    // A half-written temp of a run that died before its rename.
    std::fs::write(env.state.join(TEMP_NAME), b"version = 1\n[[conn").unwrap();
    assert_eq!(env.store().load().unwrap().entries.len(), 1);
    env.save(&draft("192.0.2.10")).unwrap();
    assert_eq!(env.store().load().unwrap().entries.len(), 2);
    assert!(!env.state.join(TEMP_NAME).exists());
}

#[test]
fn concurrent_saves_lose_nothing() {
    let env = Env::new();
    let threads: Vec<_> = (0..4)
        .map(|_| {
            let state = env.state.clone();
            let home = env.home.clone();
            std::thread::spawn(move || {
                let store = Store::new(&state);
                for _ in 0..10 {
                    store.save(None, &draft("host.example"), &home).unwrap();
                }
            })
        })
        .collect();
    for t in threads {
        t.join().unwrap();
    }
    let list = env.store().load().unwrap();
    assert_eq!(list.entries.len(), 40);
    let names: HashSet<&str> = list.entries.iter().map(Entry::name).collect();
    assert_eq!(names.len(), 40, "every save saw the ones before it");
}

#[test]
fn a_held_lock_ends_in_busy() {
    let env = Env::new();
    std::fs::create_dir_all(&env.state).unwrap();
    let held = File::create(env.state.join(LOCK_NAME)).unwrap();
    rustix::fs::flock(&held, FlockOperation::LockExclusive).unwrap();
    let store = env.store().with_wait(Duration::from_millis(50));
    let started = Instant::now();
    let r = store.save(None, &draft("host.example"), &env.home);
    assert!(matches!(r, Err(SaveError::Busy)), "{r:?}");
    assert!(
        started.elapsed() < LOCK_WAIT,
        "waited {:?}: the 50 ms wait was not used",
        started.elapsed()
    );
    assert!(!env.file().exists());
    drop(held);
    store.save(None, &draft("host.example"), &env.home).unwrap();
}

#[test]
fn a_link_in_place_of_the_lock_file_is_refused() {
    let env = Env::new();
    std::fs::create_dir_all(&env.state).unwrap();
    let outside = env.state.join("outside");
    std::fs::write(&outside, b"keep").unwrap();
    std::os::unix::fs::symlink(&outside, env.state.join(LOCK_NAME)).unwrap();
    let r = env.save(&draft("host.example"));
    assert!(matches!(r, Err(SaveError::Io(_))), "{r:?}");
    assert!(!env.file().exists());
    assert_eq!(std::fs::read(&outside).unwrap(), b"keep");
}

#[test]
fn a_save_between_the_check_and_the_open_does_not_make_a_valid_file_unreadable() {
    let env = Env::new();
    env.save(&draft("host.example")).unwrap();
    let other = env.state.join("next");
    let store = env.store();
    let got = store.read_with(&|| {
        std::fs::copy(env.file(), &other).unwrap();
        std::fs::rename(&other, env.file()).unwrap();
    });
    assert!(matches!(got, Ok(Some(_))), "{:?}", got.err());
}

#[test]
fn an_open_state_folder_is_made_private() {
    let env = Env::new();
    std::fs::create_dir_all(&env.state).unwrap();
    std::fs::set_permissions(&env.state, std::fs::Permissions::from_mode(0o755)).unwrap();
    env.save(&draft("host.example")).unwrap();
    let mode = std::fs::metadata(&env.state).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o700);
}

#[test]
fn a_linked_state_folder_is_refused() {
    let env = Env::new();
    let real = env._dir.path().join("real");
    std::fs::create_dir_all(&real).unwrap();
    std::os::unix::fs::symlink(&real, &env.state).unwrap();
    assert!(env.save(&draft("host.example")).is_err());
    assert!(!real.join(FILE_NAME).exists());
}

#[test]
fn default_ignorable_characters_are_refused_in_a_name() {
    for c in [
        '\u{034f}',
        '\u{061c}',
        '\u{115f}',
        '\u{1160}',
        '\u{17b4}',
        '\u{180b}',
        '\u{180f}',
        '\u{2065}',
        '\u{3164}',
        '\u{fe00}',
        '\u{fe0f}',
        '\u{ffa0}',
        '\u{fff0}',
        '\u{1d173}',
        '\u{e0001}',
        '\u{e0020}',
        '\u{e0100}',
    ] {
        assert!(!name_ok(&format!("a{c}b")), "U+{:04X}", c as u32);
    }
    assert!(name_ok("plain name"));
}
