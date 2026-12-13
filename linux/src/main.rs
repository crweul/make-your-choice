// Make Your Choice (DbD Server Selector), Linux edition.
mod app;
mod aws_ranges;
mod dns;
mod firewall;
mod game_installs;
mod game_watch;
mod hosts;
mod latency;
mod lookup;
mod model;
mod region;
mod settings;
mod sniff;
mod status;
mod system;
#[cfg(test)]
mod testutil;
mod tray;
mod ui;
mod update;

use gtk4 as gtk;
use gtk4::prelude::*;

const APP_ID: &str = "dev.lawliet.makeyourchoice";

const USAGE: &str = "Usage: make-your-choice [--autostart] [--version]

  --autostart   start hidden in the system tray (used by \"Start with PC\")
  --version     print the version and exit

Do not run it with sudo: it asks for the permissions it needs on first launch.";

fn main() -> glib::ExitCode {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("{USAGE}");
        return glib::ExitCode::SUCCESS;
    }
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("{}", app::version());
        return glib::ExitCode::SUCCESS;
    }
    if system::is_root() {
        eprintln!("Make Your Choice should not be run as root or with sudo.");
        eprintln!("Run it as your normal user; it asks for the permissions it needs.");
        return glib::ExitCode::FAILURE;
    }
    let autostart = args.iter().any(|a| a == "--autostart" || a == "--minimized");
    let caps_problem = match system::ensure_capabilities() {
        system::CapsOutcome::Ready => None,
        system::CapsOutcome::Relaunched => return glib::ExitCode::SUCCESS,
        system::CapsOutcome::Missing(reason) => {
            eprintln!("Running without the permissions to apply selections or see connections: {reason}");
            Some(reason)
        }
    };

    let app = gtk::Application::builder().application_id(APP_ID).build();
    app.connect_activate(move |a| app::activate(a, autostart, caps_problem.clone()));
    // Our own flags are handled above; GApplication would reject them as unknown options.
    let argv0 = args.first().cloned().unwrap_or_else(|| "make-your-choice".to_string());
    app.run_with_args(&[argv0])
}
