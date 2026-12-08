//! Folders of this machine that vr-ide never lists, reads or opens (SEC-16): the AI account
//! folders, which hold OAuth credentials. One process-wide list, consulted by every local walk
//! (go-to-file index, project search), every folder listing (explorer, path completion) and
//! every file open, so no caller can leave the check out. A process that never adds a folder
//! (the remote helper on a server) walks as if the list did not exist.

use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, RwLock};

/// A folder's identity on this machine, `(st_dev, st_ino)`: the same for every path that
/// reaches it, a bind mount or a second mount of its file system included, which no spelling
/// or `realpath` unifies.
type Id = (u64, u64);

/// A protected folder as it was given (lexically cleaned), in canonical form and by identity.
/// The forms are fixed when the folder is added and the identity once the folder exists, so no
/// check stats the folder again: a walk this process makes for another place (the in-process
/// test server) never touches this machine's state.
struct Folder {
    written: PathBuf,
    real: Option<PathBuf>,
    id: Mutex<Option<Id>>,
}

impl Folder {
    fn new(written: PathBuf, real: Option<PathBuf>) -> Folder {
        Folder {
            written,
            real,
            id: Mutex::new(None),
        }
    }

    fn id(&self) -> Option<Id> {
        *self.id.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn path(&self) -> &Path {
        self.real.as_deref().unwrap_or(&self.written)
    }

    /// Takes the identity once the folder exists; nothing once it is known.
    fn fill(&self) {
        let mut id = self.id.lock().unwrap_or_else(|e| e.into_inner());
        if id.is_none() {
            *id = id_of(self.path());
        }
    }

    /// `id`, met on another path, is still this folder's: a folder removed since leaves its
    /// inode number to the next one made. Stats the folder, so it runs on a match only.
    fn still(&self, id: Id) -> bool {
        let now = id_of(self.path());
        *self.id.lock().unwrap_or_else(|e| e.into_inner()) = now;
        now == Some(id)
    }
}

static PROTECTED: RwLock<Vec<Folder>> = RwLock::new(Vec::new());

/// Adds `dir` to the list for the rest of the process; adding it again changes nothing and
/// asks the file system nothing. The folder need not exist yet: its missing tail is taken as
/// written, which is the canonical form it has once it is made as a plain folder, and its
/// identity is taken when it is made ([`made`]) or first met by name.
pub fn protect(dir: &Path) {
    let written = clean(dir);
    let known = |list: &Vec<Folder>, w: &Path| list.iter().any(|d| d.written == w);
    if known(
        &PROTECTED.read().unwrap_or_else(|e| e.into_inner()),
        &written,
    ) {
        return;
    }
    let real = real(&written);
    let folder = Folder::new(written, real);
    folder.fill();
    let mut list = PROTECTED.write().unwrap_or_else(|e| e.into_inner());
    if !known(&list, &folder.written) {
        list.push(folder);
    }
}

/// The code that makes the protected folder `dir` says so: its identity is taken now, so a
/// second mount of it is recognised from then on. Nothing for a folder that is not protected.
pub fn made(dir: &Path) {
    let written = clean(dir);
    let list = PROTECTED.read().unwrap_or_else(|e| e.into_inner());
    for d in list.iter().filter(|d| d.written == written) {
        d.fill();
    }
}

/// The identities known so far, with each folder's place in the list.
fn ids(list: &[Folder]) -> Vec<(Id, usize)> {
    list.iter()
        .enumerate()
        .filter_map(|(i, d)| d.id().map(|id| (id, i)))
        .collect()
}

/// `id` is one of `ids` and still that folder's (checked on a match only).
fn matches(ids: &[(Id, usize)], id: Id) -> bool {
    if !ids.iter().any(|(k, _)| *k == id) {
        return false;
    }
    let list = PROTECTED.read().unwrap_or_else(|e| e.into_inner());
    ids.iter()
        .filter(|(k, _)| *k == id)
        .any(|(_, i)| list.get(*i).is_some_and(|d| d.still(id)))
}

/// `path` is a protected folder or lies inside one, compared in canonical form: links are
/// resolved, and the part of `path` that does not exist yet is taken as written, so a new
/// file in a protected folder is caught as well. A path that reaches a protected folder
/// through another mount is caught by the identity of its own existing folders; the protected
/// folder itself is not stat'ed.
pub fn is_private(path: &Path) -> bool {
    let list = PROTECTED.read().unwrap_or_else(|e| e.into_inner());
    if list.is_empty() {
        return false;
    }
    let hit = |p: &Path| {
        list.iter().find(|d| {
            p.starts_with(&d.written) || d.real.as_ref().is_some_and(|r| p.starts_with(r))
        })
    };
    // A path spelled inside a folder is refused without a stat inside it.
    let lexical = clean(path);
    if lexical.is_absolute()
        && let Some(d) = hit(&lexical)
    {
        d.fill();
        return true;
    }
    let Some(p) = real(path) else {
        return false;
    };
    if let Some(d) = hit(&p) {
        d.fill();
        return true;
    }
    let ids = ids(&list);
    drop(list);
    !ids.is_empty() && under_id(&p, &ids)
}

/// One of `path`'s existing folders, from the top down, has one of `ids`. Stops at the first
/// hit, so nothing below a protected folder is stat'ed, and at the first part that does not
/// exist.
fn under_id(path: &Path, ids: &[(Id, usize)]) -> bool {
    let mut cur = PathBuf::new();
    for c in path.components() {
        cur.push(c);
        match id_of(&cur) {
            Some(id) if matches(ids, id) => return true,
            Some(_) => {}
            None => return false,
        }
    }
    false
}

/// What a walk or listing of `root` leaves out. A walk that does not follow links spells
/// every entry as `root` joined with the names it read, so a protected folder below `root` is
/// found by one comparison per entry, and nothing inside it is ever read. A second mount of a
/// protected folder below `root` is found by the inode the walk read with the entry's name.
#[derive(Debug, Clone, Default)]
pub struct Skip {
    /// The protected folders below `root`, spelled from `root`, with their place in the list.
    dirs: Vec<(PathBuf, usize)>,
    /// The identities of the protected folders known when the walk started.
    ids: Vec<(Id, usize)>,
    /// `root` itself is protected or inside a protected folder.
    whole: bool,
}

impl Skip {
    /// The skip for a walk of `root`: resolves `root` once; the protected folders are not
    /// stat'ed. Each folder is mapped in the form it was given and in canonical form, from
    /// `root` as written and from `root` resolved.
    pub fn under(root: &Path) -> Skip {
        let list = PROTECTED.read().unwrap_or_else(|e| e.into_inner());
        if list.is_empty() {
            return Skip::default();
        }
        let Some(real_root) = real(root) else {
            return Skip::default();
        };
        let written_root = clean(root);
        let mut skip = Skip {
            ids: ids(&list),
            ..Skip::default()
        };
        for (i, d) in list.iter().enumerate() {
            let forms = [d.real.as_deref(), Some(d.written.as_path())];
            for f in forms.into_iter().flatten() {
                for r in [&real_root, &written_root] {
                    if r.starts_with(f) {
                        skip.whole = true;
                    } else if let Ok(rel) = f.strip_prefix(r) {
                        let at = root.join(rel);
                        if !skip.dirs.iter().any(|(p, _)| *p == at) {
                            skip.dirs.push((at, i));
                        }
                    }
                }
            }
        }
        drop(list);
        if !skip.whole && !skip.ids.is_empty() {
            skip.whole = under_id(&real_root, &skip.ids);
        }
        skip
    }

    /// Nothing under `root` may be read, not even its names.
    pub fn whole(&self) -> bool {
        self.whole
    }

    /// `path`, an entry the walk of `root` reached, is a protected folder by its spelling.
    pub fn hides(&self, path: &Path) -> bool {
        self.whole || self.dirs.iter().any(|(d, _)| d == path)
    }

    /// `path`, an entry the walk of `root` reached with inode `ino` (as read with its name, no
    /// stat), is a protected folder: by its spelling, or by its identity when it is another
    /// mount of one. Only an entry whose inode matches is stat'ed, to confirm the device.
    pub fn hides_entry(&self, path: &Path, ino: Option<u64>) -> bool {
        if self.whole {
            return true;
        }
        if let Some((_, i)) = self.dirs.iter().find(|(d, _)| d == path) {
            let list = PROTECTED.read().unwrap_or_else(|e| e.into_inner());
            if let Some(d) = list.get(*i) {
                d.fill();
            }
            return true;
        }
        ino.is_some_and(|n| self.ids.iter().any(|((_, i), _)| *i == n))
            && id_of(path).is_some_and(|id| matches(&self.ids, id))
    }
}

/// The identity of `path` itself (a link is not followed).
#[cfg(unix)]
fn id_of(path: &Path) -> Option<Id> {
    use std::os::unix::fs::MetadataExt;
    #[cfg(test)]
    let mapped = tests::through_alias(path);
    #[cfg(test)]
    let path = mapped.as_deref().unwrap_or(path);
    std::fs::symlink_metadata(path)
        .ok()
        .map(|m| (m.dev(), m.ino()))
}

#[cfg(not(unix))]
fn id_of(_: &Path) -> Option<Id> {
    None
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

/// `path` with `.` dropped and `..` taking one name off, without asking the file system.
fn clean(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push(c);
                }
            }
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::fs;

    thread_local! {
        /// Test seam for a bind mount, which an unprivileged test cannot make: a path under an
        /// alias stats as the same path under its target, on this thread only.
        static ALIASES: RefCell<Vec<(PathBuf, PathBuf)>> = const { RefCell::new(Vec::new()) };
    }

    pub(super) fn through_alias(path: &Path) -> Option<PathBuf> {
        ALIASES.with(|a| {
            a.borrow().iter().find_map(|(alias, target)| {
                path.strip_prefix(alias).ok().map(|rest| target.join(rest))
            })
        })
    }

    /// `alias` (an existing folder) becomes a second mount of `target` for `id_of`.
    fn mount_alias(alias: &Path, target: &Path) {
        ALIASES.with(|a| {
            a.borrow_mut()
                .push((alias.to_path_buf(), target.to_path_buf()))
        });
    }

    fn id_known(dir: &Path) -> bool {
        let written = clean(dir);
        PROTECTED
            .read()
            .unwrap()
            .iter()
            .any(|d| d.written == written && d.id().is_some())
    }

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
    fn private_covers_a_folder_made_after_it_was_protected() {
        let d = tempfile::tempdir().unwrap();
        let accounts = d.path().join("later/state/./accounts");
        protect(&accounts);
        fs::create_dir_all(accounts.join("work")).unwrap();
        fs::write(accounts.join("work/.credentials.json"), "{}").unwrap();
        assert!(is_private(&accounts.join("work/.credentials.json")));
        assert!(is_private(&d.path().join("later/state/accounts")));
        assert!(Skip::under(d.path()).hides(&d.path().join("later/state/accounts")));
        assert!(!is_private(&d.path().join("later/state")));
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
            .filter(|p| p.written == dir)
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

    /// The state folder was reached through a link when it was protected; the link was then
    /// replaced by a real folder holding the accounts. Only the written form names it now.
    #[cfg(unix)]
    #[test]
    fn skip_maps_the_folder_as_written_as_well_as_resolved() {
        let d = tempfile::tempdir().unwrap();
        let base = d.path().canonicalize().unwrap();
        fs::create_dir_all(base.join("data/accounts")).unwrap();
        std::os::unix::fs::symlink(base.join("data"), base.join("link")).unwrap();
        let accounts = base.join("link/accounts");
        protect(&accounts);
        fs::remove_file(base.join("link")).unwrap();
        fs::create_dir_all(accounts.join("work")).unwrap();
        let skip = Skip::under(&base);
        assert!(!skip.whole());
        assert!(skip.hides(&base.join("link/accounts")), "written form");
        assert!(skip.hides(&base.join("data/accounts")), "canonical form");
        assert!(!skip.hides(&base.join("link")));
        assert!(Skip::under(&accounts.join("work")).whole());
        let spelled = base.join("./link/x/..");
        assert!(Skip::under(&spelled).hides(&spelled.join("accounts")));
    }

    /// A bind mount of the home folder at another path (toolbox `/run/host/home/u`, a `/mnt`
    /// bind): the same folders by identity, under names that do not resolve to the protected
    /// one. Simulated with the `id_of` seam, as an unprivileged test cannot mount.
    #[cfg(unix)]
    #[test]
    fn a_second_mount_of_the_folder_is_known_by_its_identity() {
        use std::os::unix::fs::MetadataExt;
        let (d, accounts) = store();
        let mnt = tempfile::tempdir().unwrap();
        let alias = mnt.path().canonicalize().unwrap().join("home");
        fs::create_dir(&alias).unwrap();
        mount_alias(&alias, &d.path().canonicalize().unwrap());

        assert!(is_private(&alias.join("state/accounts")));
        assert!(is_private(
            &alias.join("state/accounts/work/.credentials.json")
        ));
        assert!(
            is_private(&alias.join("state/accounts/work/new.txt")),
            "missing tail"
        );
        assert!(!is_private(&alias.join("state")));
        assert!(!is_private(&alias.join("state/other.txt")));

        let skip = Skip::under(&alias);
        assert!(!skip.whole());
        assert!(
            !skip.hides(&alias.join("state/accounts")),
            "not by spelling"
        );
        let ino = fs::metadata(&accounts).unwrap().ino();
        assert!(skip.hides_entry(&alias.join("state/accounts"), Some(ino)));
        let state_ino = fs::metadata(d.path().join("state")).unwrap().ino();
        assert!(!skip.hides_entry(&alias.join("state"), Some(state_ino)));
        assert!(!skip.hides_entry(&alias.join("state/accounts"), None));
        // The same inode on another folder is not the protected folder: the device and inode
        // of the entry itself decide.
        let elsewhere = tempfile::tempdir().unwrap();
        assert!(!skip.hides_entry(elsewhere.path(), Some(ino)));

        assert!(Skip::under(&alias.join("state/accounts/work")).whole());
        assert!(Skip::under(&alias.join("state/accounts")).whole());
    }

    /// A folder protected before it exists gets its identity when it is made, not from a
    /// check elsewhere: a walk or check of another place never stats it.
    #[cfg(unix)]
    #[test]
    fn the_identity_of_a_folder_made_later_is_taken_when_it_is_made() {
        let d = tempfile::tempdir().unwrap();
        let base = d.path().canonicalize().unwrap();
        let accounts = base.join("late/accounts");
        protect(&accounts);
        assert!(!id_known(&accounts));
        fs::create_dir_all(accounts.join("work")).unwrap();
        let other = tempfile::tempdir().unwrap();
        let _ = Skip::under(other.path());
        let _ = is_private(&other.path().join("file.txt"));
        assert!(!id_known(&accounts), "a check elsewhere does not stat it");
        made(&accounts);
        assert!(id_known(&accounts));

        let mnt = tempfile::tempdir().unwrap();
        let alias = mnt.path().canonicalize().unwrap().join("b");
        fs::create_dir(&alias).unwrap();
        mount_alias(&alias, &base);
        assert!(is_private(&alias.join("late/accounts/work")));
    }

    /// An inode number is only the folder's while the folder has it: once the folder is gone,
    /// the same number on another path (here the folder moved away; in general a new folder
    /// that reuses the number) is not private.
    #[cfg(unix)]
    #[test]
    fn an_identity_counts_only_while_the_folder_still_has_it() {
        use std::os::unix::fs::MetadataExt;
        let d = tempfile::tempdir().unwrap();
        let base = d.path().canonicalize().unwrap();
        let accounts = base.join("gone/accounts");
        fs::create_dir_all(&accounts).unwrap();
        protect(&accounts);
        assert!(id_known(&accounts));
        let moved = base.join("moved");
        fs::rename(&accounts, &moved).unwrap();
        let ino = fs::metadata(&moved).unwrap().ino();
        assert!(!is_private(&moved.join("file.txt")));
        assert!(!Skip::under(&moved).whole());
        assert!(!Skip::under(&base).hides_entry(&moved, Some(ino)));
        assert!(is_private(&accounts), "still private by its path");
    }

    #[cfg(unix)]
    #[test]
    fn a_walk_that_meets_the_folder_by_name_takes_its_identity() {
        let d = tempfile::tempdir().unwrap();
        let base = d.path().canonicalize().unwrap();
        let accounts = base.join("met/accounts");
        protect(&accounts);
        fs::create_dir_all(&accounts).unwrap();
        let skip = Skip::under(&base);
        assert!(skip.hides_entry(&accounts, None));
        assert!(id_known(&accounts));
    }
}
