//! Folders of this machine that vr-ide never lists, reads or opens (SEC-16): the AI account
//! folders, which hold OAuth credentials. One process-wide list, consulted by every local walk
//! (go-to-file index, project search), every folder listing (explorer, path completion) and
//! every file open, so no caller can leave the check out. A process that never adds a folder
//! (the remote helper on a server) walks as if the list did not exist.

use std::path::{Component, Path, PathBuf};
use std::sync::RwLock;

static PROTECTED: RwLock<Vec<PathBuf>> = RwLock::new(Vec::new());

/// Adds `dir` to the list for the rest of the process; adding it again changes nothing. The
/// folder need not exist yet: each check resolves it again.
pub fn protect(dir: &Path) {
    let known = |list: &Vec<PathBuf>| list.iter().any(|d| d == dir);
    if known(&PROTECTED.read().unwrap_or_else(|e| e.into_inner())) {
        return;
    }
    let mut list = PROTECTED.write().unwrap_or_else(|e| e.into_inner());
    if !known(&list) {
        list.push(dir.to_path_buf());
    }
}

/// The protected folders in canonical form (those that resolve).
fn protected() -> Vec<PathBuf> {
    let list = PROTECTED.read().unwrap_or_else(|e| e.into_inner());
    list.iter().filter_map(|d| real(d.as_path())).collect()
}

/// `path` is a protected folder or lies inside one, compared in canonical form: links are
/// resolved, and the part of `path` that does not exist yet is taken as written, so a new
/// file in a protected folder is caught as well.
pub fn is_private(path: &Path) -> bool {
    let list = protected();
    if list.is_empty() {
        return false;
    }
    real(path).is_some_and(|p| list.iter().any(|d| p.starts_with(d)))
}

/// What a walk or listing of `root` leaves out. A walk that does not follow links spells
/// every entry as `root` joined with the names it read, so a protected folder below `root` is
/// found by one comparison per entry, and nothing inside it is ever read.
#[derive(Debug, Clone, Default)]
pub struct Skip {
    /// The protected folders below `root`, spelled from `root`.
    dirs: Vec<PathBuf>,
    /// `root` itself is protected or inside a protected folder.
    whole: bool,
}

impl Skip {
    /// The skip for a walk of `root`: resolves `root` and the protected folders once.
    pub fn under(root: &Path) -> Skip {
        let list = protected();
        if list.is_empty() {
            return Skip::default();
        }
        let Some(real_root) = real(root) else {
            return Skip::default();
        };
        let mut skip = Skip::default();
        for d in list {
            if real_root.starts_with(&d) {
                skip.whole = true;
            } else if let Ok(rel) = d.strip_prefix(&real_root) {
                skip.dirs.push(root.join(rel));
            }
        }
        skip
    }

    /// Nothing under `root` may be read, not even its names.
    pub fn whole(&self) -> bool {
        self.whole
    }

    /// `path`, an entry the walk of `root` reached, is a protected folder: not entered.
    pub fn hides(&self, path: &Path) -> bool {
        self.whole || self.dirs.iter().any(|d| d == path)
    }
}

/// `path` in canonical form: the longest part that exists is resolved, the rest is added as
/// written (`.` dropped, `..` taking one name off). `None` when no part resolves.
fn real(path: &Path) -> Option<PathBuf> {
    let mut rest = Vec::new();
    let mut cur = path;
    loop {
        if let Ok(mut out) = cur.canonicalize() {
            for c in rest.iter().rev() {
                match c {
                    Component::ParentDir => {
                        out.pop();
                    }
                    Component::Normal(n) => out.push(n),
                    _ => {}
                }
            }
            return Some(out);
        }
        rest.push(cur.components().next_back()?);
        cur = cur.parent()?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// A temp folder holding `state/accounts/work/.credentials.json`, the accounts folder
    /// protected.
    fn store() -> (tempfile::TempDir, PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let accounts = d.path().join("state/accounts");
        fs::create_dir_all(accounts.join("work")).unwrap();
        fs::write(accounts.join("work/.credentials.json"), "{}").unwrap();
        protect(&accounts);
        (d, accounts)
    }

    #[test]
    fn private_covers_the_folder_what_is_in_it_and_a_file_not_made_yet() {
        let (d, accounts) = store();
        assert!(is_private(&accounts));
        assert!(is_private(&accounts.join("work/.credentials.json")));
        assert!(
            is_private(&accounts.join("work/new/file.txt")),
            "missing tail"
        );
        assert!(is_private(&d.path().join("state/x/../accounts/work")));
        assert!(!is_private(&d.path().join("state")));
        assert!(!is_private(&d.path().join("state/accounts-old")));
        assert!(!is_private(&d.path().join("state/accounts/../other.txt")));
    }

    #[cfg(unix)]
    #[test]
    fn private_follows_a_link_into_the_folder() {
        let (d, accounts) = store();
        let link = d.path().join("creds");
        std::os::unix::fs::symlink(accounts.join("work/.credentials.json"), &link).unwrap();
        assert!(is_private(&link));
        let dir_link = d.path().join("acc");
        std::os::unix::fs::symlink(&accounts, &dir_link).unwrap();
        assert!(is_private(&dir_link.join("work")));
    }

    #[test]
    fn protect_keeps_one_entry_per_folder() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("accounts");
        protect(&dir);
        protect(&dir);
        let n = PROTECTED
            .read()
            .unwrap()
            .iter()
            .filter(|p| **p == dir)
            .count();
        assert_eq!(n, 1);
    }

    #[test]
    fn skip_names_the_folder_in_the_spelling_of_the_root() {
        let (d, accounts) = store();
        let skip = Skip::under(d.path());
        assert!(!skip.whole());
        assert!(skip.hides(&d.path().join("state/accounts")));
        assert!(!skip.hides(&d.path().join("state")));
        assert!(
            !skip.hides(&d.path().join("state/accounts/work")),
            "never reached"
        );
        let inside = Skip::under(&accounts.join("work"));
        assert!(inside.whole());
        assert!(inside.hides(&accounts.join("work/.credentials.json")));
        let other = tempfile::tempdir().unwrap();
        let none = Skip::under(other.path());
        assert!(!none.whole());
        assert!(!none.hides(&other.path().join("state/accounts")));
    }

    #[cfg(unix)]
    #[test]
    fn skip_of_a_root_reached_through_a_link_uses_the_link_spelling() {
        let (d, _) = store();
        let other = tempfile::tempdir().unwrap();
        let root = other.path().join("home");
        std::os::unix::fs::symlink(d.path(), &root).unwrap();
        let skip = Skip::under(&root);
        assert!(skip.hides(&root.join("state/accounts")));
    }
}
