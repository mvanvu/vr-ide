//! SEC-S1 at the unit level: the target validator. Nothing here connects anywhere.

use super::*;

fn t(s: &str) -> Target {
    Target::parse(s).unwrap_or_else(|| panic!("{s:?} should be a target"))
}

// ---- SEC-S1 ---------------------------------------------------------------------------------

#[test]
fn sec_s1_refused_targets() {
    let long_host = "a".repeat(254);
    let long_user = format!("{}@h", "u".repeat(65));
    let refused = [
        "",
        " ",
        "-oProxyCommand=x",
        "-F/tmp/c",
        "a -p 1",
        "a\tb",
        "a\x1b[2Jb",
        "a\nb",
        "a\u{7f}",
        "a\u{85}b",
        "%h",
        "a%d",
        "a$HOME",
        "${HOME}",
        "u@-x",
        "-u@h",
        "u@h@h",
        "@h",
        "u@",
        "h:0",
        "h:65536",
        "h:+22",
        "h:-1",
        "h:",
        "h:22x",
        "h:000022",
        "\u{202e}h",
        "hé",
        "h/x",
        "h\\x",
        "h'x",
        "h\"x",
        "h`x`",
        "h;x",
        "h x",
        ".h",
        "_h",
        "::1",
        "[::1",
        "[]",
        "[h]",
        "[::1]x",
        "[::1%eth0]:22",
        "[::1]:0",
        "u@[::1]:99999",
        "h:22:22",
        long_host.as_str(),
        long_user.as_str(),
    ];
    for s in refused {
        assert!(Target::parse(s).is_none(), "{s:?} must be refused");
    }
}

#[test]
fn sec_s1_accepted_targets_and_their_text() {
    for s in [
        "h",
        "bob@h:2222",
        "[::1]:22",
        "u@[fe80::1]:2200",
        "[::1]",
        "web-1.example.com",
        "my_host",
        "10.0.0.5:22",
        "_svc.x@h",
        "h:65535",
        "h:1",
    ] {
        assert_eq!(t(s).as_str(), s);
    }
}

#[test]
fn the_words_ssh_gets_for_a_target() {
    let words = |s: &str| t(s).words();
    assert_eq!(words("web1"), ["web1"]);
    assert_eq!(words("bob@h"), ["bob@h"]);
    assert_eq!(words("bob@h:2222"), ["-p", "2222", "bob@h"]);
    assert_eq!(words("u@[fe80::1]:2200"), ["-p", "2200", "u@fe80::1"]);
    assert_eq!(words("ssh://bob@h:2222"), ["-p", "2222", "bob@h"]);
    assert_eq!(words("[::1]"), ["::1"]);
    assert_eq!(words("u@[::1]"), ["u@::1"]);
}
