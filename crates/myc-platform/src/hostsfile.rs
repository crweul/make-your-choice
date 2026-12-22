//! Reading and writing the system hosts file.
//!
//! The file is rewritten in place, never replaced, so its permissions, owner and (on Fedora) its
//! SELinux label stay as they were. A read-only flag on Windows is lifted for the write and put back.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use myc_core::hosts;
use myc_core::regions::Catalog;

pub fn path() -> PathBuf {
    #[cfg(windows)]
    {
        let root = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        root.join(r"System32\drivers\etc\hosts")
    }
    #[cfg(not(windows))]
    {
        PathBuf::from("/etc/hosts")
    }
}

/// The hosts file as text. Bytes that aren't UTF-8 are read as Latin-1 and written back the same way.
#[derive(Debug, Clone)]
pub struct HostsText {
    pub text: String,
    latin1: bool,
}

impl HostsText {
    pub fn decode(bytes: Vec<u8>) -> HostsText {
        match String::from_utf8(bytes) {
            Ok(text) => HostsText { text, latin1: false },
            Err(e) => HostsText { text: e.into_bytes().iter().map(|&b| char::from(b)).collect(), latin1: true },
        }
    }

    pub fn encode(&self, text: &str) -> Vec<u8> {
        if self.latin1 {
            text.chars().map(|c| u8::try_from(u32::from(c)).unwrap_or(b'?')).collect()
        } else {
            text.as_bytes().to_vec()
        }
    }
}

pub fn read_from(path: &Path) -> io::Result<HostsText> {
    match fs::read(path) {
        Ok(bytes) => Ok(HostsText::decode(bytes)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(HostsText { text: String::new(), latin1: false }),
        Err(e) => Err(e),
    }
}

pub fn read() -> io::Result<HostsText> {
    read_from(&path())
}

/// Writes `bytes` over the file at `path`, keeping the file itself (and its metadata). The file is
/// only cut to its new length after the write, so it is never empty, even if the write fails.
pub fn write_in_place(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let readonly = fs::metadata(path).map(|m| m.permissions().readonly()).unwrap_or(false);
    if readonly {
        set_readonly(path, false)?;
    }
    let result = fs::OpenOptions::new().write(true).truncate(false).create(true).open(path).and_then(|mut f| {
        use io::Write;
        f.write_all(bytes)?;
        f.set_len(bytes.len() as u64)?;
        f.sync_all()
    });
    if readonly {
        let _ = set_readonly(path, true);
    }
    result
}

fn set_readonly(path: &Path, on: bool) -> io::Result<()> {
    let mut perms = fs::metadata(path)?.permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    perms.set_readonly(on);
    fs::set_permissions(path, perms)
}

/// Runs `change`, and again for about a second while another program (an antivirus, a hosts editor)
/// has the file open and Windows refuses the access because of it.
fn retry_while_in_use<T>(mut change: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    for _ in 0..5 {
        match change() {
            Err(e) if in_use(&e) => std::thread::sleep(Duration::from_millis(200)),
            done => return done,
        }
    }
    change()
}

fn in_use(e: &io::Error) -> bool {
    // ERROR_SHARING_VIOLATION, and ERROR_LOCK_VIOLATION for a locked part of the file.
    cfg!(windows) && matches!(e.raw_os_error(), Some(32 | 33))
}

/// Sets our block in the hosts file at `path` (or removes it with `None`). Returns whether the file
/// changed.
pub fn set_block_at(path: &Path, block: Option<&str>) -> io::Result<bool> {
    // Read again on every try: the program that had the file open may have changed it.
    retry_while_in_use(|| {
        let current = read_from(path)?;
        let default_newline = if cfg!(windows) { "\r\n" } else { "\n" };
        let updated = hosts::write_block(&current.text, block, &Catalog::get().managed_hosts(), default_newline);
        if updated == current.text {
            return Ok(false);
        }
        write_in_place(path, &current.encode(&updated))?;
        Ok(true)
    })
}

pub fn set_block(block: Option<&str>) -> io::Result<bool> {
    set_block_at(&path(), block)
}

/// Replaces the whole file with the system default.
pub fn reset_to_default() -> io::Result<()> {
    #[cfg(windows)]
    let text = hosts::default_windows();
    #[cfg(not(windows))]
    let text = hosts::default_linux(fs::read_to_string("/etc/hostname").ok().as_deref());
    retry_while_in_use(|| write_in_place(&path(), text.as_bytes()))
}

/// Clears the system DNS cache so a change takes effect right away.
pub fn flush_dns() {
    #[cfg(windows)]
    crate::windows::flush_dns();
    #[cfg(target_os = "linux")]
    crate::linux::flush_dns();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_in_place_and_round_trips_on_a_temp_file() {
        let path = std::env::temp_dir().join(format!("myc-hosts-{}", std::process::id()));
        let original = "# test\r\n127.0.0.1 localhost\r\n";
        fs::write(&path, original).expect("write");
        let c = Catalog::get();
        let block = myc_core::plan::Plan::new(&["eu-west-2".to_owned()], true, c).expect("plan").hosts_block(c);
        assert!(set_block_at(&path, Some(&block)).expect("apply"));
        assert!(!set_block_at(&path, Some(&block)).expect("apply again"), "second apply changes nothing");
        let applied = fs::read_to_string(&path).expect("read");
        assert!(hosts::read_block(&applied).is_some());
        assert!(set_block_at(&path, None).expect("disable"));
        assert_eq!(fs::read_to_string(&path).expect("read"), original);
        let _ = fs::remove_file(&path);
    }

    fn temp_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("myc-hosts-{name}-{}", std::process::id()))
    }

    #[test]
    fn writes_new_longer_and_shorter_content() {
        let path = temp_path("length");
        let _ = fs::remove_file(&path);
        for content in ["127.0.0.1 localhost\n", "127.0.0.1 localhost\n::1 localhost\n", "# short\n", ""] {
            write_in_place(&path, content.as_bytes()).expect("write");
            assert_eq!(fs::read_to_string(&path).expect("read"), content);
        }
        let _ = fs::remove_file(&path);
    }

    #[cfg(windows)]
    #[test]
    fn hidden_system_and_read_only_files_are_written_and_stay_so() {
        use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
        // FILE_ATTRIBUTE_READONLY, FILE_ATTRIBUTE_HIDDEN and FILE_ATTRIBUTE_SYSTEM.
        const ATTRIBUTES: u32 = 0x1 | 0x2 | 0x4;
        let path = temp_path("attributes");
        fs::OpenOptions::new().write(true).create_new(true).attributes(ATTRIBUTES).open(&path).expect("create");
        let attributes = || fs::metadata(&path).expect("metadata").file_attributes() & ATTRIBUTES;
        assert_eq!(attributes(), ATTRIBUTES);
        for content in ["127.0.0.1 localhost\r\n", "# short\r\n"] {
            write_in_place(&path, content.as_bytes()).expect("write");
            assert_eq!(fs::read_to_string(&path).expect("read"), content);
            assert_eq!(attributes(), ATTRIBUTES);
        }
        let _ = set_readonly(&path, false);
        let _ = fs::remove_file(&path);
    }

    #[cfg(windows)]
    #[test]
    fn a_file_in_use_is_changed_once_it_is_let_go() {
        use std::io::Write;
        use std::os::windows::fs::OpenOptionsExt;
        let path = temp_path("in-use");
        // The other program lets nobody else open the file, or only to read (FILE_SHARE_READ).
        for share in [0, 1] {
            fs::write(&path, "127.0.0.1 localhost\r\n").expect("write");
            let mut other = fs::OpenOptions::new().append(true).share_mode(share).open(&path).expect("open");
            assert_eq!(write_in_place(&path, b"").expect_err("in use").raw_os_error(), Some(32));
            let editor = std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(100));
                other.write_all(b"# added meanwhile\r\n").expect("append");
            });
            assert!(set_block_at(&path, Some("# ours")).expect("apply"));
            editor.join().expect("editor");
            let applied = fs::read_to_string(&path).expect("read");
            assert!(applied.starts_with("127.0.0.1 localhost\r\n# added meanwhile\r\n"), "{applied}");
            assert!(hosts::read_block(&applied).is_some(), "{applied}");
        }
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn latin1_files_survive() {
        let h = HostsText::decode(vec![b'#', 0xe9, b'\n']);
        assert_eq!(h.encode(&h.text), vec![b'#', 0xe9, b'\n']);
    }
}
