// No console window behind the app on Windows.
#![windows_subsystem = "windows"]

use myc_app::cli::{self, Command};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match cli::parse(&args) {
        Command::Gui { autostart } => match myc_app::run_gui(autostart) {
            Ok(()) => 0,
            Err(e) => {
                log::error!("the window couldn't start: {e}");
                1
            }
        },
        other => {
            // Print into the terminal the command was run from.
            #[cfg(windows)]
            myc_platform::windows::attach_parent_console();
            cli::run(other)
        }
    };
    std::process::exit(code);
}
