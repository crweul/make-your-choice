//! Reading and writing the system hosts file.
//!
//! The file is rewritten in place, never replaced, so its permissions, owner and (on Fedora) its
//! SELinux label stay as they were. A read-only flag on Windows is lifted for the write and put back.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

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

/// Writes `bytes` over the file at `path`, keeping the file itself (and its metadata).
pub fn write_in_place(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let readonly = fs::metadata(path).map(|m| m.permissions().readonly()).unwrap_or(false);
    if readonly {
        set_readonly(path, false)?;
    }
    let result = fs::OpenOptions::new().write(true).truncate(true).create(true).open(path).and_then(|mut f| {
        use io::Write;
        f.write_all(bytes)?;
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

/// Sets our block in the hosts file at `path` (or removes it with `None`). Returns whether the file
/// changed.
pub fn set_block_at(path: &Path, block: Option<&str>) -> io::Result<bool> {
    let current = read_from(path)?;
    let default_newline = if cfg!(windows) { "\r\n" } else { "\n" };
    let updated = hosts::write_block(&current.text, block, &Catalog::get().managed_hosts(), default_newline);
    if updated == current.text {
        return Ok(false);
    }
    write_in_place(path, &current.encode(&updated))?;
    Ok(true)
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
    write_in_place(&path(), text.as_bytes())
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

    #[test]
    fn latin1_files_survive() {
        let h = HostsText::decode(vec![b'#', 0xe9, b'\n']);
        assert_eq!(h.encode(&h.text), vec![b'#', 0xe9, b'\n']);
    }
}
