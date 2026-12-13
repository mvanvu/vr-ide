use super::*;

#[test]
fn a_secret_prints_redacted_everywhere() {
    let s = Secret::new(b"hunter2-canary".to_vec());
    assert_eq!(format!("{s:?}"), "Secret(***)");
    assert_eq!(format!("{s:#?}"), "Secret(***)");
    let stored = StoredSecret {
        binding: [7; 32],
        secret: s,
    };
    assert!(!format!("{stored:?}").contains("canary"));
    assert!(format!("{stored:?}").contains("Secret(***)"));
}

#[test]
fn a_secret_exposes_its_bytes_and_length() {
    let s = Secret::new(b"abc".to_vec());
    assert_eq!(s.expose(), b"abc");
    assert_eq!(s.len(), 3);
    assert!(!s.is_empty());
    assert!(Secret::new(Vec::new()).is_empty());
}

#[test]
fn a_secret_is_wiped_when_dropped() {
    // The buffer is the zeroizing wrapper's: dropping it overwrites the bytes in place.
    let mut buf = Zeroizing::new(vec![0xAAu8; 16]);
    let ptr = buf.as_ptr();
    zeroize::Zeroize::zeroize(&mut *buf);
    // SAFETY: the vector is alive and `zeroize` keeps its length and allocation.
    let after = unsafe { std::slice::from_raw_parts(ptr, 16) };
    assert!(after.iter().all(|b| *b == 0));
    // The same wrapper is what `Secret` holds.
    fn holds_zeroizing(_: &Zeroizing<Vec<u8>>) {}
    let s = Secret::new(vec![1, 2, 3]);
    holds_zeroizing(&s.0);
}

#[test]
fn a_conn_id_round_trips_through_32_lowercase_hex_digits() {
    let id = ConnId::random().unwrap();
    let text = id.to_string();
    assert_eq!(text.len(), 32);
    assert!(
        text.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    );
    assert_eq!(text.parse::<ConnId>().unwrap(), id);
    assert_ne!(ConnId::random().unwrap(), ConnId::random().unwrap());
    assert_eq!(
        ConnId([0xab; 16]).to_string(),
        "abababababababababababababababab"
    );
}

#[test]
fn a_conn_id_parse_is_strict() {
    let good = "0123456789abcdef0123456789abcdef";
    assert!(good.parse::<ConnId>().is_ok());
    for bad in [
        "",
        "0123456789abcdef0123456789abcde",
        "0123456789abcdef0123456789abcdef0",
        "0123456789ABCDEF0123456789abcdef",
        "0123456789abcdef0123456789abcdeg",
        "+123456789abcdef0123456789abcdef",
        " 123456789abcdef0123456789abcdef",
        "0123456789abcdef0123456789abcde\u{e9}",
    ] {
        assert_eq!(bad.parse::<ConnId>(), Err(BadConnId), "{bad:?}");
    }
}

#[test]
fn all_actions_lists_each_action_once() {
    assert_eq!(ALL_ACTIONS.len(), 9);
    for (i, a) in ALL_ACTIONS.iter().enumerate() {
        assert!(!ALL_ACTIONS[i + 1..].contains(a), "{a:?} twice");
    }
    // A new variant makes this match fail to compile until it is listed above.
    for a in ALL_ACTIONS {
        match a {
            SshAction::Add
            | SshAction::Connect
            | SshAction::Retry
            | SshAction::Stop
            | SshAction::Disconnect
            | SshAction::NewTerminal
            | SshAction::Edit
            | SshAction::Details
            | SshAction::Remove => {}
        }
    }
}

#[test]
fn a_saved_connection_has_no_secret_field_only_flags() {
    let e = SavedConnection {
        id: ConnId([1; 16]),
        name: "web".into(),
        host: "h.example".into(),
        port: 22,
        user: None,
        auth: AuthKind::Key {
            identity: "/k".into(),
        },
        start_folder: None,
        has_password: false,
        has_passphrase: true,
    };
    assert!(e.has_passphrase && !e.has_password);
    assert_eq!(e.clone(), e);
}

#[test]
fn the_secret_store_trait_is_object_safe_and_thread_safe() {
    fn takes(_: &dyn SecretStore) {}
    fn is_send_sync<T: Send + Sync + ?Sized>() {}
    is_send_sync::<dyn SecretStore>();
    let _ = takes;
}
