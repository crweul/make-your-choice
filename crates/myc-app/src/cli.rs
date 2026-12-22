//! Command line: `apply`, `disable`, `status`, and on Linux the privileged `helper`.

use myc_core::plan::Plan;
use myc_core::regions::Catalog;
use myc_platform::{engine, gamefind, paths};

pub enum Command {
    Gui {
        autostart: bool,
    },
    Apply {
        allow: Vec<String>,
        strict: bool,
    },
    Disable,
    /// Run by the Windows uninstaller: turns the lock off and removes autostart.
    UninstallCleanup,
    Status,
    #[cfg(target_os = "linux")]
    Helper(Vec<String>),
    Help,
}

pub fn parse(args: &[String]) -> Command {
    match args.first().map(String::as_str) {
        None => Command::Gui { autostart: false },
        Some("--autostart") | Some("--updated") => Command::Gui { autostart: args[0] == "--autostart" },
        Some("apply") => {
            let mut allow = Vec::new();
            let mut strict = true;
            let mut it = args[1..].iter();
            while let Some(a) = it.next() {
                match a.as_str() {
                    "--allow" => {
                        allow = it.next().map(|v| v.split(',').map(str::to_owned).collect()).unwrap_or_default()
                    }
                    "--no-strict" => strict = false,
                    "--strict" => strict = true,
                    _ => return Command::Help,
                }
            }
            Command::Apply { allow, strict }
        }
        Some("disable") | Some("revert") => Command::Disable,
        Some("status") => Command::Status,
        Some("uninstall-cleanup") => Command::UninstallCleanup,
        #[cfg(target_os = "linux")]
        Some("helper") => Command::Helper(args[1..].to_vec()),
        _ => Command::Help,
    }
}

pub const HELP: &str = "Make Your Choice\n\n\
    make-your-choice                     open the window\n\
    make-your-choice apply --allow eu-west-2,eu-central-1 [--no-strict]\n\
    make-your-choice disable             remove the hosts entries and firewall rules\n\
    make-your-choice status              show what is in effect\n";

/// Runs a command-line action. Returns the exit code.
pub fn run(cmd: Command) -> i32 {
    match cmd {
        Command::Apply { allow, strict } => {
            let catalog = Catalog::get();
            if allow.iter().any(|c| catalog.find(c).is_none()) {
                eprintln!("Unknown region code. Known: {}", catalog.codes().into_iter().collect::<Vec<_>>().join(", "));
                return 2;
            }
            let Some(plan) = Plan::new(&allow, strict, catalog) else {
                eprintln!("Name at least one region with --allow.");
                return 2;
            };
            let exes = gamefind::discover().map(|root| myc_core::game::find_exes(&root)).unwrap_or_default();
            let result = engine::apply(&plan, &exes, &paths::paths().ranges_cache());
            if let Some(last) = engine::last_apply(&plan, &result) {
                let mut settings = myc_core::settings::Settings::load(&paths::paths().settings_file());
                settings.selected = plan.allowed.iter().cloned().collect();
                settings.strict = strict;
                settings.last_apply = Some(last);
                let _ = settings.save(&paths::paths().settings_file());
            }
            match result {
                Ok(_) => {
                    println!("Applied: {}", plan.allowed.into_iter().collect::<Vec<_>>().join(", "));
                    0
                }
                Err(e) => {
                    eprintln!("{e}");
                    1
                }
            }
        }
        Command::Disable => match engine::disable() {
            Ok(()) => {
                let mut settings = myc_core::settings::Settings::load(&paths::paths().settings_file());
                settings.last_apply = None;
                let _ = settings.save(&paths::paths().settings_file());
                println!("Disabled.");
                0
            }
            Err(e) => {
                eprintln!("{e}");
                1
            }
        },
        Command::UninstallCleanup => {
            let lock = engine::disable();
            if lock.is_ok() {
                let mut settings = myc_core::settings::Settings::load(&paths::paths().settings_file());
                settings.last_apply = None;
                let _ = settings.save(&paths::paths().settings_file());
            }
            let start =
                if myc_platform::autostart::is_enabled() { myc_platform::autostart::set(false) } else { Ok(()) };
            #[cfg(windows)]
            myc_platform::windows::toast::unregister();
            if let Err(e) = &lock {
                eprintln!("{e}");
            }
            if let Err(e) = &start {
                eprintln!("autostart: {e}");
            }
            i32::from(lock.is_err() || start.is_err())
        }
        Command::Status => {
            let settings = myc_core::settings::Settings::load(&paths::paths().settings_file());
            let status = myc_core::plan::evaluate(&engine::observe(), settings.last_apply, Catalog::get());
            println!("{:?}", status.health);
            if let Some(allowed) = status.allowed {
                println!("Allowed: {}", allowed.into_iter().collect::<Vec<_>>().join(", "));
            }
            0
        }
        #[cfg(target_os = "linux")]
        Command::Helper(args) => myc_platform::linux::helper::main(&args),
        Command::Help => {
            print!("{HELP}");
            2
        }
        Command::Gui { .. } => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &str) -> Vec<String> {
        s.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn parses_commands() {
        assert!(matches!(parse(&[]), Command::Gui { autostart: false }));
        assert!(matches!(parse(&args("--autostart")), Command::Gui { autostart: true }));
        assert!(matches!(parse(&args("apply --allow eu-west-2 --no-strict")), Command::Apply { strict: false, .. }));
        assert!(matches!(parse(&args("bogus")), Command::Help));
    }
}
