//! One app at a time. Starting it again brings the running window forward instead.

/// Held by the running app for its whole life.
pub struct Primary {
    #[cfg(windows)]
    _event: isize,
    #[cfg(unix)]
    _socket: std::path::PathBuf,
}

pub enum Instance {
    Primary(Primary),
    /// Another copy is running and has been asked to show itself.
    Secondary,
}

#[cfg(windows)]
pub fn acquire(on_show: impl Fn() + Send + 'static) -> Instance {
    use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
    use windows::Win32::System::Threading::{CreateEventW, INFINITE, SetEvent, WaitForSingleObject};
    use windows::core::w;

    // SAFETY: a named auto-reset event; the handle stays open for the life of the process.
    unsafe {
        let Ok(event) = CreateEventW(None, false, false, w!("Local\\MakeYourChoice.v3.Show")) else {
            return Instance::Primary(Primary { _event: 0 });
        };
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = SetEvent(event);
            return Instance::Secondary;
        }
        let raw = event.0 as isize;
        std::thread::Builder::new()
            .name("instance".into())
            .spawn(move || {
                let event = windows::Win32::Foundation::HANDLE(raw as *mut _);
                loop {
                    if WaitForSingleObject(event, INFINITE).0 != 0 {
                        break;
                    }
                    on_show();
                }
            })
            .ok();
        Instance::Primary(Primary { _event: raw })
    }
}

#[cfg(unix)]
pub fn acquire(on_show: impl Fn() + Send + 'static) -> Instance {
    use std::io::{Read, Write};
    use std::os::unix::net::{UnixListener, UnixStream};

    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir);
    // SAFETY: getuid has no preconditions.
    let path = dir.join(format!("make-your-choice-{}.sock", unsafe { libc::getuid() }));
    if let Ok(mut s) = UnixStream::connect(&path) {
        let _ = s.write_all(b"show\n");
        return Instance::Secondary;
    }
    let _ = std::fs::remove_file(&path); // left over from a crash
    match UnixListener::bind(&path) {
        Ok(listener) => {
            std::thread::Builder::new()
                .name("instance".into())
                .spawn(move || {
                    for mut conn in listener.incoming().flatten() {
                        let mut buf = [0u8; 16];
                        if conn.read(&mut buf).is_ok_and(|n| buf[..n].starts_with(b"show")) {
                            on_show();
                        }
                    }
                })
                .ok();
            Instance::Primary(Primary { _socket: path })
        }
        Err(_) => Instance::Primary(Primary { _socket: path }),
    }
}

#[cfg(unix)]
impl Drop for Primary {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self._socket);
    }
}
