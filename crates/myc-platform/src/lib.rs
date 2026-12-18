//! Windows and Linux backends for Make Your Choice.
//!
//! Applying, disabling and reading the state are the same steps on both systems (see [`engine`]).
//! Only the process boundary differs: on Windows the whole app runs elevated; on Linux the window
//! runs as the user and a small helper does the privileged part under `pkexec`.

pub mod appearance;
pub mod autostart;
pub mod engine;
pub mod gamefind;
pub mod hostsfile;
pub mod instance;
pub mod netinfo;
pub mod notify;
pub mod paths;
pub mod process;
pub mod sniffer;

#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(windows)]
pub mod windows;

/// "Windows 11 (x64)" or "Linux (x86_64)" for the About page.
pub fn platform_label() -> String {
    let arch = std::env::consts::ARCH;
    #[cfg(windows)]
    {
        let build = windows::os_build().unwrap_or(0);
        let name = if build >= 22000 { "Windows 11" } else { "Windows 10" };
        let arch = if arch == "x86_64" { "x64" } else { arch };
        format!("{name} ({arch})")
    }
    #[cfg(not(windows))]
    {
        format!("Linux ({arch})")
    }
}
