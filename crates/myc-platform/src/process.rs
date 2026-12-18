//! Whether the game is running, from the system's list of process names. No process is opened:
//! nothing touches the game or Easy Anti-Cheat.

use myc_core::game::EXE_NAMES;

/// Easy Anti-Cheat's launcher, which shows the splash screen before the game starts.
const EAC_LAUNCHER: &str = "start_protected_game.exe";

fn is_game(name: &str) -> bool {
    name.eq_ignore_ascii_case(EAC_LAUNCHER) || EXE_NAMES.iter().any(|e| e.eq_ignore_ascii_case(name))
}

/// True while the game or its Easy Anti-Cheat launcher runs.
#[cfg(windows)]
pub fn game_running() -> bool {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
    };

    // SAFETY: a snapshot of process names; the handle is closed below.
    let Ok(snapshot) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else { return false };
    let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
    let mut found = false;
    // SAFETY: `entry` is a valid, sized PROCESSENTRY32W for the snapshot just taken.
    let mut more = unsafe { Process32FirstW(snapshot, &mut entry) }.is_ok();
    while more {
        let len = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(entry.szExeFile.len());
        if is_game(&String::from_utf16_lossy(&entry.szExeFile[..len])) {
            found = true;
            break;
        }
        // SAFETY: as above.
        more = unsafe { Process32NextW(snapshot, &mut entry) }.is_ok();
    }
    // SAFETY: the snapshot handle from above, closed once.
    let _ = unsafe { CloseHandle(snapshot) };
    found
}

/// True while the game or its Easy Anti-Cheat launcher runs (natively or under Proton, where the
/// Windows path is in the command line).
#[cfg(not(windows))]
pub fn game_running() -> bool {
    let Ok(entries) = std::fs::read_dir("/proc") else { return false };
    entries.flatten().any(|e| {
        std::fs::read(e.path().join("cmdline")).is_ok_and(|cmd| {
            cmd.split(|&b| b == 0).any(|arg| {
                let arg = String::from_utf8_lossy(arg);
                arg.rsplit(['/', '\\']).next().is_some_and(is_game)
            })
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_the_game_and_its_launcher() {
        assert!(is_game("DeadByDaylight-Win64-Shipping.exe"));
        assert!(is_game("deadbydaylight-egs-shipping.exe"));
        assert!(is_game("start_protected_game.exe"));
        assert!(!is_game("explorer.exe"));
        // This test runs outside the game.
        let _ = game_running();
    }
}
