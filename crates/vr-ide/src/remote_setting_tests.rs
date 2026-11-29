//! `vr_config::valid_install_dir` (the setting check) and `vr_remote::ssh::InstallDir::parse`
//! (the check before any spawn) are two copies of one rule (D98); they must not drift.

use vr_config::valid_install_dir;
use vr_remote::ssh::InstallDir;

fn values() -> Vec<String> {
    let mut v: Vec<String> = [
        "~/.vr-ide-server",
        "~/tools/vr",
        "~/tools/vr/",
        "/opt/vr-ide",
        "/srv/u_1/vr.d",
        "/tmpx/vr",
        "/run/users/vr",
        "/tmp/x",
        "/tmp",
        "/tmp/",
        "/var/tmp/v",
        "/dev/shm/v",
        "/run/user",
        "/run/user/",
        "/run/user/1/x",
        "//tmp/x",
        "/opt/../tmp/x",
        "~/a/../b",
        "~/a;b",
        "~/a b",
        "~/",
        "~",
        "/",
        "relative/dir",
        "~/./x",
        "~/a//b",
        "~/$HOME",
        "~/$(id)",
        "~/`id`",
        "~/a\nb",
        "~/a\0b",
        "~root/x",
        "~/\u{ff0f}x",
        "\u{ff0f}tmp/x",
        "~/ä",
        "",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    // Lengths around the setting's 200-byte cap and the script argument's 256-byte cap.
    for n in [197, 198, 199, 200, 201, 250, 252, 253, 254, 255, 256, 257] {
        v.push(format!("~/{}", "a".repeat(n - 2)));
        v.push(format!("/{}", "a".repeat(n - 1)));
    }
    v
}

#[test]
fn install_dir_setting_and_remote_parse_agree() {
    for v in values() {
        let setting = valid_install_dir(&v);
        let parse = InstallDir::parse(&v).is_ok();
        if v.len() <= 200 {
            assert_eq!(setting, parse, "{v:?} (len {})", v.len());
        } else {
            // The setting's cap is lower than the script argument's: it only ever fails closed.
            assert!(
                !setting,
                "{v:?} must be refused by the setting (len {})",
                v.len()
            );
        }
    }
}

#[test]
fn install_dir_setting_cap_is_stricter_than_remote_parse() {
    // Intended difference: the setting stops at 200 bytes, the remote argument at 256.
    let v = format!("~/{}", "a".repeat(220));
    assert!(!valid_install_dir(&v));
    assert!(
        InstallDir::parse(&v).is_ok(),
        "if this fails the 256 cap moved: revisit D98"
    );
    assert!(valid_install_dir(&format!("~/{}", "a".repeat(198))));
}
