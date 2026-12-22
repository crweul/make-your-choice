//! Start with Windows / start on login.
//!
//! Windows: a scheduled task at logon with the highest run level, so the elevated app starts
//! without a UAC prompt (same task as v2). Linux: an XDG autostart entry.

use std::io;
use std::path::PathBuf;

/// The executable to start: the AppImage itself when running from one.
pub fn launch_path() -> Option<PathBuf> {
    #[cfg(target_os = "linux")]
    if let Some(appimage) = std::env::var_os("APPIMAGE") {
        return Some(PathBuf::from(appimage));
    }
    std::env::current_exe().ok()
}

#[cfg(windows)]
mod imp {
    use std::path::Path;

    use windows::Win32::Foundation::{VARIANT_BOOL, VARIANT_FALSE};
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
    use windows::Win32::System::TaskScheduler::{
        IExecAction, ITaskDefinition, ITaskFolder, ITaskService, TASK_CREATE_OR_UPDATE, TASK_LOGON_INTERACTIVE_TOKEN,
        TASK_UPDATE, TaskScheduler,
    };
    use windows::Win32::System::Variant::VARIANT;
    use windows::core::{BSTR, Interface, Result};

    use super::*;
    use crate::windows::ComGuard;
    use crate::windows::toast::escape;

    const TASK: &str = "MakeYourChoice AutoStart";
    /// How Task Scheduler writes "no time limit".
    const NO_LIMIT: &str = "PT0S";

    /// The program as the task holds it: in quotes, since folder names can have spaces.
    fn command(exe: &Path) -> String {
        format!("\"{}\"", exe.display())
    }

    /// The task. Settings left out keep Task Scheduler's defaults; the three given would otherwise
    /// not start the app on battery, stop it when the PC switches to battery, and end it after
    /// 72 hours.
    fn definition(exe: &Path) -> String {
        format!(
            r#"<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <Triggers>
    <LogonTrigger />
  </Triggers>
  <Principals>
    <Principal id="Author">
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>HighestAvailable</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <ExecutionTimeLimit>{NO_LIMIT}</ExecutionTimeLimit>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{}</Command>
      <Arguments>--autostart</Arguments>
    </Exec>
  </Actions>
</Task>"#,
            escape(&command(exe))
        )
    }

    fn service() -> Result<ITaskService> {
        let none = VARIANT::default();
        // SAFETY: creating an in-process COM object on a thread with COM initialized. Connecting
        // with empty values means this PC, as the current user.
        unsafe {
            let service: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
            service.Connect(&none, &none, &none, &none)?;
            Ok(service)
        }
    }

    /// The top folder, which holds the task.
    fn folder() -> Result<ITaskFolder> {
        // SAFETY: a COM call on a valid interface pointer.
        unsafe { service()?.GetFolder(&BSTR::from("\\")) }
    }

    pub fn set(enabled: bool) -> io::Result<()> {
        if !enabled && !is_enabled() {
            return Ok(());
        }
        let _com = ComGuard::new();
        let folder = folder().map_err(io::Error::other)?;
        let name = BSTR::from(TASK);
        if enabled {
            let exe = launch_path().ok_or_else(|| io::Error::other("no executable path"))?;
            let xml = BSTR::from(definition(&exe));
            let none = VARIANT::default();
            // SAFETY: a COM call on a valid interface pointer. No user given means the current one.
            unsafe {
                folder.RegisterTask(
                    &name,
                    &xml,
                    TASK_CREATE_OR_UPDATE.0,
                    &none,
                    &none,
                    TASK_LOGON_INTERACTIVE_TOKEN,
                    &none,
                )
            }
            .map(drop)
            .map_err(io::Error::other)
        } else {
            // SAFETY: a COM call on a valid interface pointer.
            unsafe { folder.DeleteTask(&name, 0) }.map_err(io::Error::other)
        }
    }

    pub fn is_enabled() -> bool {
        let _com = ComGuard::new();
        // SAFETY: a COM call on a valid interface pointer.
        folder().is_ok_and(|f| unsafe { f.GetTask(&BSTR::from(TASK)) }.is_ok())
    }

    /// Updates the task when the app was moved (or updated to a new file name), or when it still
    /// has the limits older versions left on it.
    pub fn refresh_if_stale() {
        let _com = ComGuard::new();
        let (Ok(folder), Some(exe)) = (folder(), launch_path()) else { return };
        if let Err(e) = refresh(&folder, &exe) {
            log::warn!("autostart: couldn't update the task: {e}");
        }
    }

    /// Changes the task that is there instead of replacing it: it can belong to another Windows
    /// account, be turned off, or have been adjusted by hand.
    fn refresh(folder: &ITaskFolder, exe: &Path) -> Result<()> {
        let name = BSTR::from(TASK);
        let none = VARIANT::default();
        // SAFETY: COM calls on valid interface pointers. No user given means the task's own.
        unsafe {
            let Ok(task) = folder.GetTask(&name) else { return Ok(()) };
            let definition = task.Definition()?;
            if fix(&definition, exe)? {
                folder.RegisterTaskDefinition(
                    &name,
                    &definition,
                    TASK_UPDATE.0,
                    &none,
                    &none,
                    TASK_LOGON_INTERACTIVE_TOKEN,
                    &none,
                )?;
            }
        }
        Ok(())
    }

    /// Points a definition at `exe` and lifts the limits. Returns false when it was fine already.
    fn fix(definition: &ITaskDefinition, exe: &Path) -> Result<bool> {
        let (mut not_on_battery, mut stop_on_battery) = (VARIANT_BOOL::default(), VARIANT_BOOL::default());
        let (mut limit, mut path) = (BSTR::new(), BSTR::new());
        // SAFETY: COM calls on valid interface pointers, reading into locals.
        unsafe {
            let settings = definition.Settings()?;
            let action: IExecAction = definition.Actions()?.get_Item(1)?.cast()?;
            settings.DisallowStartIfOnBatteries(&mut not_on_battery)?;
            settings.StopIfGoingOnBatteries(&mut stop_on_battery)?;
            settings.ExecutionTimeLimit(&mut limit)?;
            action.Path(&mut path)?;
            let same_exe = path.display().to_string().to_lowercase() == command(exe).to_lowercase();
            if same_exe && !not_on_battery.as_bool() && !stop_on_battery.as_bool() && limit == NO_LIMIT {
                return Ok(false);
            }
            settings.SetDisallowStartIfOnBatteries(VARIANT_FALSE)?;
            settings.SetStopIfGoingOnBatteries(VARIANT_FALSE)?;
            settings.SetExecutionTimeLimit(&BSTR::from(NO_LIMIT))?;
            action.SetPath(&BSTR::from(command(exe)))?;
        }
        Ok(true)
    }

    /// None of these register anything: they work on definitions in memory, or only ask Windows to
    /// check one.
    #[cfg(test)]
    mod tests {
        use windows::Win32::System::TaskScheduler::{
            TASK_INSTANCES_IGNORE_NEW, TASK_INSTANCES_POLICY, TASK_LOGON_TYPE, TASK_RUNLEVEL_HIGHEST,
            TASK_RUNLEVEL_TYPE, TASK_TRIGGER_LOGON, TASK_TRIGGER_TYPE2, TASK_VALIDATE_ONLY,
        };

        use super::*;

        const EXE: &str = r"C:\Spiele & Mehr\Zürich 東京\Make Your Choice.exe";

        /// A task like the ones schtasks made for v2 and v3, here turned off by hand.
        const OLD: &str = r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <Triggers>
    <LogonTrigger>
      <StartBoundary>2026-01-01T12:00:00</StartBoundary>
      <Enabled>true</Enabled>
    </LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">
      <UserId>S-1-5-21-1-2-3-1001</UserId>
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>HighestAvailable</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <Enabled>false</Enabled>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>"C:\Apps\MakeYourChoice.exe"</Command>
      <Arguments>--autostart</Arguments>
    </Exec>
  </Actions>
</Task>"#;

        fn in_memory(xml: &str) -> ITaskDefinition {
            // SAFETY: COM calls on valid interface pointers, on a thread with COM initialized.
            unsafe {
                let definition = service().and_then(|s| s.NewTask(0)).expect("an empty definition");
                definition.SetXmlText(&BSTR::from(xml)).expect("a definition Windows accepts");
                definition
            }
        }

        /// On battery: not started, stopped. Then the time limit, the program and its arguments.
        fn read(definition: &ITaskDefinition) -> (bool, bool, String, String, String) {
            let (mut start, mut stop) = (VARIANT_BOOL::default(), VARIANT_BOOL::default());
            let (mut limit, mut path, mut arguments) = (BSTR::new(), BSTR::new(), BSTR::new());
            // SAFETY: COM calls on valid interface pointers, reading into locals.
            unsafe {
                let settings = definition.Settings().expect("settings");
                settings.DisallowStartIfOnBatteries(&mut start).expect("start on battery");
                settings.StopIfGoingOnBatteries(&mut stop).expect("stop on battery");
                settings.ExecutionTimeLimit(&mut limit).expect("time limit");
                let action = definition.Actions().and_then(|a| a.get_Item(1)).expect("action");
                let action: IExecAction = action.cast().expect("program");
                action.Path(&mut path).expect("path");
                action.Arguments(&mut arguments).expect("arguments");
            }
            (
                start.as_bool(),
                stop.as_bool(),
                limit.display().to_string(),
                path.display().to_string(),
                arguments.display().to_string(),
            )
        }

        fn user_and_enabled(definition: &ITaskDefinition) -> (String, bool) {
            let (mut user, mut enabled) = (BSTR::new(), VARIANT_BOOL::default());
            // SAFETY: COM calls on valid interface pointers, reading into locals.
            unsafe {
                definition.Principal().and_then(|p| p.UserId(&mut user)).expect("user");
                definition.Settings().and_then(|s| s.Enabled(&mut enabled)).expect("enabled");
            }
            (user.display().to_string(), enabled.as_bool())
        }

        #[test]
        fn paths_are_escaped() {
            assert!(definition(Path::new(EXE)).contains(r"\Spiele &amp; Mehr\Zürich 東京\"));
        }

        #[test]
        fn windows_reads_the_task_as_meant() {
            let _com = ComGuard::new();
            let task = in_memory(&definition(Path::new(EXE)));
            assert_eq!(read(&task), (false, false, "PT0S".into(), format!("\"{EXE}\""), "--autostart".into()));
            let mut level = TASK_RUNLEVEL_TYPE::default();
            let mut logon = TASK_LOGON_TYPE::default();
            let mut trigger = TASK_TRIGGER_TYPE2::default();
            let mut instances = TASK_INSTANCES_POLICY::default();
            // SAFETY: COM calls on valid interface pointers, reading into locals.
            unsafe {
                let principal = task.Principal().expect("principal");
                principal.RunLevel(&mut level).expect("run level");
                principal.LogonType(&mut logon).expect("logon type");
                task.Triggers().and_then(|t| t.get_Item(1)).and_then(|t| t.Type(&mut trigger)).expect("trigger");
                task.Settings().and_then(|s| s.MultipleInstances(&mut instances)).expect("instances");
            }
            assert_eq!(level, TASK_RUNLEVEL_HIGHEST);
            assert_eq!(logon, TASK_LOGON_INTERACTIVE_TOKEN);
            assert_eq!(trigger, TASK_TRIGGER_LOGON);
            assert_eq!(instances, TASK_INSTANCES_IGNORE_NEW);
            assert!(!fix(&task, Path::new(EXE)).expect("fix"), "a new task needs no update");
        }

        #[test]
        fn task_scheduler_accepts_the_task() {
            let _com = ComGuard::new();
            let xml = BSTR::from(definition(Path::new(EXE)));
            let none = VARIANT::default();
            // SAFETY: a COM call on a valid interface pointer. This flag only checks the XML.
            let checked = unsafe {
                folder().expect("folder").RegisterTask(
                    &BSTR::from(TASK),
                    &xml,
                    TASK_VALIDATE_ONLY.0,
                    &none,
                    &none,
                    TASK_LOGON_INTERACTIVE_TOKEN,
                    &none,
                )
            };
            // Nothing is registered, so there is no task to return: an "error" with a success code.
            let code = checked.map(drop).map_or_else(|e| e.code(), |()| windows::core::HRESULT(0));
            assert!(code.is_ok(), "{code}");
        }

        #[test]
        fn old_tasks_lose_their_limits_and_keep_the_rest() {
            let _com = ComGuard::new();
            let exe = Path::new(r"c:\apps\makeyourchoice.exe");
            let task = in_memory(OLD);
            let before = user_and_enabled(&task);
            assert_eq!(read(&task).2, "PT72H");
            assert!(fix(&task, exe).expect("fix"));
            assert_eq!(read(&task), (false, false, "PT0S".into(), command(exe), "--autostart".into()));
            assert_eq!(user_and_enabled(&task), before);
            assert!(!before.1);
            assert!(!fix(&task, Path::new(r"C:\Apps\MakeYourChoice.exe")).expect("fix"), "case doesn't matter");
            assert!(fix(&task, Path::new(EXE)).expect("fix"), "moved");
            assert_eq!(read(&task).3, command(Path::new(EXE)));
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;
    use std::fs;

    fn entry() -> PathBuf {
        let config = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config"));
        config.join("autostart").join("make-your-choice.desktop")
    }

    fn quote(path: &std::path::Path) -> String {
        let s = path.to_string_lossy();
        format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"").replace('`', "\\`").replace('$', "\\$"))
    }

    pub fn set(enabled: bool) -> io::Result<()> {
        let path = entry();
        if !enabled {
            return match fs::remove_file(&path) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            };
        }
        let exe = launch_path().ok_or_else(|| io::Error::other("no executable path"))?;
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        fs::write(
            &path,
            format!(
                "[Desktop Entry]\nType=Application\nName=Make Your Choice\nExec={} --autostart\nIcon=make-your-choice\nTerminal=false\nX-GNOME-Autostart-enabled=true\n",
                quote(&exe)
            ),
        )
    }

    pub fn is_enabled() -> bool {
        entry().is_file()
    }

    pub fn refresh_if_stale() {
        let (Ok(text), Some(exe)) = (fs::read_to_string(entry()), launch_path()) else { return };
        if !text.contains(&quote(&exe)) {
            let _ = set(true);
        }
    }
}

pub use imp::{is_enabled, refresh_if_stale, set};
