//! Looking up a program of this machine by name.

use std::ffi::OsStr;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

/// The first executable regular file `name` in the absolute entries of `path_var`, a `PATH`
/// value. Relative and empty entries are skipped: they would let the current folder, such as an
/// opened project, supply the program.
pub fn find_program(name: &str, path_var: &OsStr) -> Option<PathBuf> {
    std::env::split_paths(path_var)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(name))
        .find(|file| {
            file.metadata()
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::Path;

    fn put(dir: &Path, mode: u32) -> PathBuf {
        fs::create_dir_all(dir).unwrap();
        let file = dir.join("tool");
        fs::write(&file, "").unwrap();
        fs::set_permissions(&file, PermissionsExt::from_mode(mode)).unwrap();
        file
    }

    fn find(entries: &[&Path]) -> Option<PathBuf> {
        find_program("tool", &std::env::join_paths(entries).unwrap())
    }

    #[test]
    fn only_executable_regular_files_count_and_the_first_wins() {
        let root = tempfile::tempdir().unwrap();
        let dir = |name: &str| root.path().join(name);
        put(&dir("plain"), 0o644);
        fs::create_dir_all(dir("folder").join("tool")).unwrap();
        let first = put(&dir("first"), 0o755);
        put(&dir("second"), 0o755);

        assert_eq!(find(&[&dir("plain"), &dir("folder"), &dir("none")]), None);
        assert_eq!(
            find(&[&dir("plain"), &dir("folder"), &dir("first"), &dir("second")]),
            Some(first)
        );
    }

    #[test]
    fn relative_and_empty_entries_never_supply_a_program() {
        let root = tempfile::tempdir().unwrap();
        let program = put(root.path(), 0o755);
        // The same folder, named from the current one.
        let up = "../".repeat(std::env::current_dir().unwrap().components().count());
        let relative = PathBuf::from(up).join(root.path().strip_prefix("/").unwrap());
        assert!(relative.join("tool").is_file());

        assert_eq!(find_program("tool", OsStr::new("")), None);
        assert_eq!(find(&[Path::new("."), Path::new(""), &relative]), None);
        assert_eq!(find(&[&relative, root.path()]), Some(program));
    }
}
