//! Move to the home Trash of Linux desktops (freedesktop.org Trash 1.0): the item
//! goes to `Trash/files` and `Trash/info` says where it came from, so a file
//! manager can restore it.

use super::*;

/// `Trash` in the user's data folder. The path has no symbolic links, so it
/// compares with the canonical path of an item.
pub(super) fn trash_dir(home: &Path) -> PathBuf {
    let own_home = std::env::var_os("HOME")
        .and_then(|own| Path::new(&own).canonicalize().ok())
        .is_some_and(|own| own == home);
    let data = if own_home {
        crate::history::data_dir()
    } else {
        home.join(".local/share")
    };
    data.canonicalize().unwrap_or(data).join("Trash")
}

fn open_dir(parent: &OwnedFd, name: &std::ffi::CStr) -> io::Result<OwnedFd> {
    if unsafe { libc::mkdirat(parent.as_raw_fd(), name.as_ptr(), 0o700) } != 0 {
        let error = io::Error::last_os_error();
        if error.raw_os_error() != Some(libc::EEXIST) {
            return Err(error);
        }
    }
    let fd = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            name.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

/// The `.trashinfo` record. The path is percent-encoded byte by byte.
fn info_record(path: &Path, deleted: chrono::NaiveDateTime) -> String {
    use std::fmt::Write as _;
    let mut record = String::from("[Trash Info]\nPath=");
    for byte in path.as_os_str().as_bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => {
                record.push(*byte as char)
            }
            _ => {
                let _ = write!(record, "%{byte:02X}");
            }
        }
    }
    let _ = writeln!(
        record,
        "\nDeletionDate={}",
        deleted.format("%Y-%m-%dT%H:%M:%S")
    );
    record
}

/// Writes a new record, or fails with `AlreadyExists` when the name is taken.
fn create_info(info: &OwnedFd, name: &std::ffi::CStr, record: &str) -> io::Result<()> {
    let fd = unsafe {
        libc::openat(
            info.as_raw_fd(),
            name.as_ptr(),
            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            0o600,
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    let mut file = fs::File::from(unsafe { OwnedFd::from_raw_fd(fd) });
    io::Write::write_all(&mut file, record.as_bytes()).inspect_err(|_| remove_info(info, name))
}

fn remove_info(info: &OwnedFd, name: &std::ffi::CStr) {
    unsafe { libc::unlinkat(info.as_raw_fd(), name.as_ptr(), 0) };
}

impl Confirmation {
    pub(super) fn trash_with_hook(
        self,
        home: &Path,
        before_move: impl FnOnce(),
        after_move: impl FnOnce(),
    ) -> io::Result<PathBuf> {
        let trash_path = trash_dir(&self.home);
        let data = trash_path.parent().unwrap_or(&self.home);
        fs::create_dir_all(data)?;
        let trash = open_dir(&OwnedFd::from(fs::File::open(data)?), c"Trash")?;
        let files = open_dir(&trash, c"files")?;
        let info = open_dir(&trash, c"info")?;
        for dir in [&trash, &files, &info] {
            let metadata = fs::File::from(dir.try_clone()?).metadata()?;
            if metadata.uid() != unsafe { libc::getuid() } {
                return Err(io::Error::other(
                    "Your Trash belongs to another user. Move refused.",
                ));
            }
            if metadata.dev() != self.expected.device {
                return Err(io::Error::other(
                    "The item and your Trash are on different volumes. Move refused.",
                ));
            }
        }
        const SUFFIX: &str = ".trashinfo";
        let name_max = unsafe { libc::fpathconf(files.as_raw_fd(), libc::_PC_NAME_MAX) };
        let Some(name_max) = usize::try_from(name_max)
            .ok()
            .and_then(|max| max.checked_sub(SUFFIX.len()))
        else {
            return Err(io::Error::other(
                "Cannot determine the Trash filename limit. Move refused.",
            ));
        };
        let record = info_record(&self.path, chrono::Local::now().naive_local());
        let mut before_move = Some(before_move);
        let original = Path::new(std::ffi::OsStr::from_bytes(self.name.as_bytes()));
        for number in 0..10_000 {
            let name = trash_name(original, number, name_max)?;
            let mut info_name = name.clone();
            info_name.push(SUFFIX);
            let name = std::ffi::CString::new(name.as_bytes())?;
            let info_name = std::ffi::CString::new(info_name.as_bytes())?;
            // The record takes the name first, as the specification asks.
            match create_info(&info, &info_name, &record) {
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                created => created?,
            }
            let checked = self.validate(home);
            if let Some(hook) = before_move.take() {
                hook();
            }
            let moved = checked.and_then(|()| {
                let result = unsafe {
                    libc::renameat2(
                        self.parent.as_raw_fd(),
                        self.name.as_ptr(),
                        files.as_raw_fd(),
                        name.as_ptr(),
                        libc::RENAME_NOREPLACE,
                    )
                };
                if result == 0 {
                    Ok(())
                } else {
                    Err(io::Error::last_os_error())
                }
            });
            if let Err(error) = moved {
                remove_info(&info, &info_name);
                if error.raw_os_error() == Some(libc::EEXIST) {
                    continue;
                }
                return Err(error);
            }
            after_move();
            let destination = trash_path
                .join("files")
                .join(std::ffi::OsStr::from_bytes(name.as_bytes()));
            let moved = entry_identity(&files, &name).map_err(|error| {
                io::Error::other(format!(
                    "Move result unconfirmed. Cannot check the item in Trash at {}: {error}. Rescan before any retry.",
                    destination.display()
                ))
            })?;
            if moved != self.expected {
                return Err(io::Error::other(format!(
                    "The item now at {} is not the one you selected. Something changed these files during the move. Check Trash.",
                    destination.display()
                )));
            }
            return Ok(destination);
        }
        Err(io::Error::other(
            "Cannot find an unused Trash filename after 10000 attempts. Move refused.",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn confirm(path: &Path, home: &Path) -> Confirmation {
        let metadata = fs::symlink_metadata(path).unwrap();
        let observed = FileId {
            device: metadata.dev(),
            inode: metadata.ino(),
        };
        Confirmation::new(path, 0, observed, home).unwrap()
    }

    #[test]
    fn a_file_moves_to_the_trash_with_a_record_of_its_place() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().canonicalize().unwrap();
        let trash = home.join(".local/share/Trash");
        for (round, name) in ["my file č.txt", "my file č 1.txt"].iter().enumerate() {
            let path = home.join("my file č.txt");
            fs::write(&path, round.to_string()).unwrap();
            let moved = confirm(&path, &home).trash(&home).unwrap();
            assert_eq!(moved, trash.join("files").join(name));
            assert_eq!(fs::read_to_string(&moved).unwrap(), round.to_string());
            assert!(!path.exists());
            let record =
                fs::read_to_string(trash.join("info").join(format!("{name}.trashinfo"))).unwrap();
            let lines: Vec<_> = record.lines().collect();
            assert_eq!(lines[0], "[Trash Info]");
            assert_eq!(
                lines[1],
                format!("Path={}/my%20file%20%C4%8D.txt", home.display())
            );
            let date = lines[2].strip_prefix("DeletionDate=").unwrap();
            assert!(chrono::NaiveDateTime::parse_from_str(date, "%Y-%m-%dT%H:%M:%S").is_ok());
        }
    }

    #[test]
    fn a_changed_file_stays_and_leaves_no_record() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().canonicalize().unwrap();
        let path = home.join("file");
        fs::write(&path, "seen").unwrap();
        let confirmation = confirm(&path, &home);
        fs::write(home.join("other"), "new").unwrap();
        fs::rename(home.join("other"), &path).unwrap();
        assert!(confirmation.trash(&home).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "new");
        let info = home.join(".local/share/Trash/info");
        assert_eq!(fs::read_dir(info).unwrap().count(), 0);
    }

    #[test]
    fn the_trash_its_items_and_its_parents_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().canonicalize().unwrap();
        // The data folder of some users is a link into another folder.
        fs::create_dir_all(home.join("dotfiles/share/Trash/files")).unwrap();
        fs::create_dir(home.join(".local")).unwrap();
        std::os::unix::fs::symlink(home.join("dotfiles/share"), home.join(".local/share")).unwrap();
        fs::write(home.join("dotfiles/share/Trash/files/old"), "").unwrap();
        for path in [
            "dotfiles/share/Trash/files/old",
            ".local/share/Trash/files/old",
            "dotfiles/share/Trash",
            "dotfiles/share",
            "dotfiles",
        ] {
            assert!(guarded_path(&home.join(path), &home).is_err(), "{path}");
        }
        fs::write(home.join("dotfiles/free"), "").unwrap();
        assert!(guarded_path(&home.join("dotfiles/free"), &home).is_ok());
    }
}
