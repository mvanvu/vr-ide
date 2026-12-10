//! The `[cleanup]` table: one mode per cleanup category and the age limits (02_plan-cleanup.md
//! §3, D128, D129). Only the user's own settings file sets these; no project file does
//! (SEC-C6). `auto` items are preselected in the Disk Cleanup view, `ask` items are listed
//! unchecked, `off` categories are never shown. Only `team` (the AI team's own build output,
//! USER-14) ever runs without the user's confirm, and it takes `auto` or `off`.

use serde::{Deserialize, Serialize};

/// What vr-ide does with one cleanup category.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CleanupMode {
    /// Preselected in the view; for `team`, cleaned unattended by the janitor.
    Auto,
    /// Listed unchecked: removed only when the user checks it and confirms.
    Ask,
    /// Never listed, never touched.
    Off,
}

/// Every category id, in the order the view lists them.
pub const CLEANUP_CATEGORIES: [&str; 14] = [
    "team",
    "docker_dangling",
    "docker_build_cache",
    "docker_stopped",
    "docker_tagged",
    "cargo_targets",
    "node_modules",
    "cargo_registry",
    "gradle",
    "go_cache",
    "pip_cache",
    "npm_cache",
    "pnpm_store",
    "yarn_cache",
];

/// Longest age limit accepted, in days (ten years).
pub const MAX_AGE_DAYS: u32 = 3650;
/// Largest `cleanup.disk_floor_gb` accepted.
pub const MAX_DISK_FLOOR_GB: u64 = 100_000;

/// The `[cleanup]` table. Missing keys take their defaults (the D128 table, confirmed by the user).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct CleanupSettings {
    pub team: CleanupMode,
    pub docker_dangling: CleanupMode,
    pub docker_build_cache: CleanupMode,
    pub docker_stopped: CleanupMode,
    pub docker_tagged: CleanupMode,
    pub cargo_targets: CleanupMode,
    pub node_modules: CleanupMode,
    pub cargo_registry: CleanupMode,
    pub gradle: CleanupMode,
    pub go_cache: CleanupMode,
    pub pip_cache: CleanupMode,
    pub npm_cache: CleanupMode,
    pub pnpm_store: CleanupMode,
    pub yarn_cache: CleanupMode,
    /// Folders the project walk starts from; empty = the recent workspace folders and their
    /// parents. Absolute paths; `/` is refused here, the home folder where it is walked.
    pub code_roots: Vec<String>,
    /// Dangling images and build cache older than this are offered.
    pub docker_age_days: u32,
    /// A cargo `target/` not built for this long is stale.
    pub target_age_days: u32,
    /// A `node_modules` untouched for this long is stale.
    pub node_modules_age_days: u32,
    /// Free GiB below which the janitor cleans the AI team's build output even when the machine
    /// is busy or on battery (USER-14).
    pub disk_floor_gb: u64,
}

impl Default for CleanupSettings {
    fn default() -> Self {
        use CleanupMode::{Ask, Auto};
        CleanupSettings {
            team: Auto,
            docker_dangling: Auto,
            docker_build_cache: Auto,
            docker_stopped: Ask,
            docker_tagged: Ask,
            cargo_targets: Auto,
            node_modules: Ask,
            cargo_registry: Ask,
            gradle: Ask,
            go_cache: Ask,
            pip_cache: Ask,
            npm_cache: Auto,
            pnpm_store: Auto,
            yarn_cache: Ask,
            code_roots: Vec::new(),
            docker_age_days: 7,
            target_age_days: 14,
            node_modules_age_days: 30,
            disk_floor_gb: 20,
        }
    }
}

impl CleanupSettings {
    /// The mode of category `id`; None for an id that is not in [`CLEANUP_CATEGORIES`].
    pub fn mode(&self, id: &str) -> Option<CleanupMode> {
        Some(match id {
            "team" => self.team,
            "docker_dangling" => self.docker_dangling,
            "docker_build_cache" => self.docker_build_cache,
            "docker_stopped" => self.docker_stopped,
            "docker_tagged" => self.docker_tagged,
            "cargo_targets" => self.cargo_targets,
            "node_modules" => self.node_modules,
            "cargo_registry" => self.cargo_registry,
            "gradle" => self.gradle,
            "go_cache" => self.go_cache,
            "pip_cache" => self.pip_cache,
            "npm_cache" => self.npm_cache,
            "pnpm_store" => self.pnpm_store,
            "yarn_cache" => self.yarn_cache,
            _ => return None,
        })
    }
}

/// The checks `Settings` runs on its `[cleanup]` table when a file is read; the message names
/// the key.
pub fn check(c: &CleanupSettings) -> Result<(), String> {
    if c.team == CleanupMode::Ask {
        return Err("cleanup.team must be \"auto\" or \"off\"".into());
    }
    for (key, days) in [
        ("cleanup.docker_age_days", c.docker_age_days),
        ("cleanup.target_age_days", c.target_age_days),
        ("cleanup.node_modules_age_days", c.node_modules_age_days),
    ] {
        if !(1..=MAX_AGE_DAYS).contains(&days) {
            return Err(format!("{key} must be between 1 and {MAX_AGE_DAYS}"));
        }
    }
    if c.code_roots.iter().any(|r| !code_root_ok(r)) {
        return Err(
            "cleanup.code_roots takes absolute folders other than / (no empty, . or .. part)"
                .into(),
        );
    }
    if !(1..=MAX_DISK_FLOOR_GB).contains(&c.disk_floor_gb) {
        return Err(format!(
            "cleanup.disk_floor_gb must be between 1 and {MAX_DISK_FLOOR_GB}"
        ));
    }
    Ok(())
}

fn code_root_ok(p: &str) -> bool {
    let rest = p.strip_prefix('/').unwrap_or("").trim_end_matches('/');
    p.starts_with('/')
        && p.len() <= 4096
        && !rest.is_empty()
        && !p.chars().any(char::is_control)
        && rest
            .split('/')
            .all(|c| !c.is_empty() && c != "." && c != "..")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ConfigWarning, Settings};

    fn load(text: &str) -> (Settings, Vec<ConfigWarning>) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        std::fs::write(&path, text).unwrap();
        Settings::load(Some(&path))
    }

    #[test]
    fn defaults_follow_the_d128_table() {
        let s = Settings::default();
        let c = &s.cleanup;
        let auto: Vec<&str> = CLEANUP_CATEGORIES
            .into_iter()
            .filter(|id| c.mode(id) == Some(CleanupMode::Auto))
            .collect();
        assert_eq!(
            auto,
            [
                "team",
                "docker_dangling",
                "docker_build_cache",
                "cargo_targets",
                "npm_cache",
                "pnpm_store"
            ]
        );
        assert!(
            CLEANUP_CATEGORIES
                .iter()
                .all(|id| c.mode(id) != Some(CleanupMode::Off)),
            "nothing is off by default"
        );
        assert_eq!(c.mode("volumes"), None);
        assert_eq!(
            (
                c.docker_age_days,
                c.target_age_days,
                c.node_modules_age_days
            ),
            (7, 14, 30)
        );
        assert!(c.code_roots.is_empty());
        assert_eq!(c.disk_floor_gb, 20);
        // The built-in file spells out exactly the struct's defaults.
        assert_eq!(c, &CleanupSettings::default());
    }

    #[test]
    fn a_user_table_is_applied_key_by_key() {
        let (s, w) = load(
            "[cleanup]\nnode_modules = \"auto\"\ndocker_tagged = \"off\"\n\
             target_age_days = 21\ncode_roots = [\"/home/u/code\"]\n\
             disk_floor_gb = 35\n",
        );
        assert!(w.is_empty(), "{w:?}");
        assert_eq!(s.cleanup.node_modules, CleanupMode::Auto);
        assert_eq!(s.cleanup.docker_tagged, CleanupMode::Off);
        assert_eq!(s.cleanup.target_age_days, 21);
        assert_eq!(s.cleanup.code_roots, ["/home/u/code"]);
        assert_eq!(s.cleanup.disk_floor_gb, 35);
        // Untouched keys keep their defaults.
        assert_eq!(s.cleanup.cargo_targets, CleanupMode::Auto);
    }

    #[test]
    fn a_bad_key_warns_and_only_that_key_keeps_its_default() {
        let (s, w) = load(
            "[cleanup]\nteam = \"ask\"\nnode_modules = \"auto\"\nyarn_cache = \"sometimes\"\n\
             target_age_days = 0\ncode_roots = [\"/\"]\nvolumes = \"auto\"\n\
             disk_floor_gb = 0\n",
        );
        let keys: Vec<String> = w
            .iter()
            .map(|w| match w {
                ConfigWarning::InvalidValue { key, .. } => format!("bad {key}"),
                ConfigWarning::UnknownSetting { key, .. } => format!("unknown {key}"),
                other => format!("{other:?}"),
            })
            .collect();
        for k in [
            "bad cleanup.team",
            "bad cleanup.yarn_cache",
            "bad cleanup.target_age_days",
            "bad cleanup.code_roots",
            "unknown cleanup.volumes",
            "bad cleanup.disk_floor_gb",
        ] {
            assert!(keys.iter().any(|x| x == k), "{k} in {keys:?}");
        }
        assert_eq!(
            s.cleanup.team,
            CleanupMode::Auto,
            "team takes auto or off only"
        );
        assert_eq!(
            s.cleanup.node_modules,
            CleanupMode::Auto,
            "a good key applies"
        );
        assert_eq!(s.cleanup.yarn_cache, CleanupMode::Ask);
        assert_eq!(s.cleanup.target_age_days, 14);
        assert!(s.cleanup.code_roots.is_empty());
        assert_eq!(s.cleanup.disk_floor_gb, 20);
    }

    #[test]
    fn team_may_be_turned_off() {
        let (s, w) = load("[cleanup]\nteam = \"off\"\n");
        assert!(w.is_empty(), "{w:?}");
        assert_eq!(s.cleanup.team, CleanupMode::Off);
    }

    /// D-WS2-47: a settings file of before the `[team]` table was dropped loads without a
    /// warning; its disk floor goes on as `cleanup.disk_floor_gb` unless that is set too, and is
    /// checked as one.
    #[test]
    fn an_old_team_table_is_dropped_and_its_disk_floor_carried() {
        let (s, w) = load(
            "[team]\nplugin_repo = \"https://example.org/x\"\nplugin_branch = \"dev\"\n\
             plugin_work = \"\"\ndisk_floor_gb = 35\n",
        );
        assert!(w.is_empty(), "{w:?}");
        assert_eq!(s.cleanup.disk_floor_gb, 35);
        let (s, w) = load("[team]\ndisk_floor_gb = 35\n[cleanup]\ndisk_floor_gb = 40\n");
        assert!(w.is_empty(), "{w:?}");
        assert_eq!(s.cleanup.disk_floor_gb, 40, "the new key wins");
        let (s, w) = load("[team]\nplugin_repo = \"x\"\n");
        assert!(w.is_empty(), "{w:?}");
        assert_eq!(s.cleanup.disk_floor_gb, 20);
        let (s, w) = load("[team]\ndisk_floor_gb = 0\n");
        assert!(
            matches!(&w[..], [ConfigWarning::InvalidValue { key, .. }] if key == "cleanup.disk_floor_gb"),
            "{w:?}"
        );
        assert_eq!(s.cleanup.disk_floor_gb, 20);
    }

    #[test]
    fn code_roots_must_be_absolute_plain_folders() {
        for ok in ["/home/u/code", "/srv/x/", "/a"] {
            assert!(code_root_ok(ok), "{ok}");
        }
        for bad in [
            "", "/", "//", "rel/x", "~/code", "/a/../b", "/a/./b", "/a//b", "/a\nb",
        ] {
            assert!(!code_root_ok(bad), "{bad:?}");
        }
    }

    #[test]
    fn the_cleanup_keys_are_not_single_value_settings() {
        // `/set` lists only the top-level keys; the tables are edited in the file.
        let names = Settings::names();
        assert!(!names.iter().any(|n| n.contains("cleanup") || n == "team"));
    }
}
