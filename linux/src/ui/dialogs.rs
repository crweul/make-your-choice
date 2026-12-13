// Dialogs and popovers. GTK 4.0 API only (MessageDialog, FileChooserNative), so the app runs on
// every GTK 4 distribution.
use gtk4 as gtk;
use gtk4::prelude::*;
use std::path::PathBuf;

/// The Ko-fi menu, in this order. Contributors without a Ko-fi page link to their GitHub profile.
pub const SUPPORT: [(&str, &str, &str); 4] = [
    ("Kaii", "creator", "https://ko-fi.com/kaii"),
    ("snoggles", "contributor", "https://github.com/snoggles"),
    ("amazedturnip", "contributor", "https://ko-fi.com/amazedturnip"),
    ("Owzzzz", "contributor", "https://github.com/Owzzzz"),
];

pub const DISCORD_URL: &str = "https://discord.gg/xEMyAA8gn8";

pub const NO_IDENTITY: &str = "The application was unable to fetch the git identity and therefore couldn't determine the repository URL.\n\nThis may be due to network issues or GitHub API issues.\nAn update to fix this issue has most likely been released, please check manually by joining the Discord server or doing a web search.";

fn dialog(
    parent: &gtk::Window,
    kind: gtk::MessageType,
    buttons: gtk::ButtonsType,
    title: &str,
    body: &str,
) -> gtk::MessageDialog {
    let d = gtk::MessageDialog::new(
        Some(parent),
        gtk::DialogFlags::MODAL | gtk::DialogFlags::DESTROY_WITH_PARENT,
        kind,
        buttons,
        title,
    );
    if !body.is_empty() {
        d.set_secondary_text(Some(body));
    }
    d
}

pub fn info(parent: &gtk::Window, title: &str, body: &str) {
    let d = dialog(parent, gtk::MessageType::Info, gtk::ButtonsType::Ok, title, body);
    d.connect_response(|d, _| d.destroy());
    d.present();
}

pub fn warning(parent: &gtk::Window, title: &str, body: &str) {
    let d = dialog(parent, gtk::MessageType::Warning, gtk::ButtonsType::Ok, title, body);
    d.connect_response(|d, _| d.destroy());
    d.present();
}

pub fn error(parent: &gtk::Window, title: &str, body: &str) {
    let d = dialog(parent, gtk::MessageType::Error, gtk::ButtonsType::Ok, title, body);
    d.connect_response(|d, _| d.destroy());
    d.present();
}

/// OK/Cancel question; `on_ok` runs only for OK.
pub fn confirm(parent: &gtk::Window, title: &str, body: &str, ok_label: &str, on_ok: impl FnOnce() + 'static) {
    let d = dialog(parent, gtk::MessageType::Question, gtk::ButtonsType::None, title, body);
    d.add_button("Cancel", gtk::ResponseType::Cancel);
    d.add_button(ok_label, gtk::ResponseType::Ok);
    d.set_default_response(gtk::ResponseType::Ok);
    let on_ok = std::cell::Cell::new(Some(on_ok));
    d.connect_response(move |d, r| {
        d.destroy();
        if r == gtk::ResponseType::Ok {
            if let Some(f) = on_ok.take() {
                f();
            }
        }
    });
    d.present();
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    Primary,
    Secondary,
}

/// Two actions plus Cancel (custom splash, trailer skip).
pub fn choose(
    parent: &gtk::Window,
    title: &str,
    body: &str,
    primary: &str,
    secondary: &str,
    on_choice: impl FnOnce(Choice) + 'static,
) {
    let d = dialog(parent, gtk::MessageType::Question, gtk::ButtonsType::None, title, body);
    d.add_button("Cancel", gtk::ResponseType::Cancel);
    d.add_button(secondary, gtk::ResponseType::Reject);
    d.add_button(primary, gtk::ResponseType::Accept);
    d.set_default_response(gtk::ResponseType::Accept);
    let f = std::cell::Cell::new(Some(on_choice));
    d.connect_response(move |d, r| {
        d.destroy();
        let choice = match r {
            gtk::ResponseType::Accept => Choice::Primary,
            gtk::ResponseType::Reject => Choice::Secondary,
            _ => return,
        };
        if let Some(f) = f.take() {
            f(choice);
        }
    });
    d.present();
}

/// Conflicting hosts entries: `on_continue(clear_conflicts)` unless cancelled.
pub fn conflicts(parent: &gtk::Window, on_continue: impl FnOnce(bool) + 'static) {
    let d = dialog(
        parent,
        gtk::MessageType::Warning,
        gtk::ButtonsType::None,
        "Conflicting Hosts Entries Detected",
        "It seems like there are conflicting entries in your hosts file.\n\n\
         This is usually caused by another program, or by manual changes.\n\n\
         It's best to resolve these issues first before applying a new configuration.\n\
         Would you like to clear out all conflicting entries?",
    );
    let clear = gtk::CheckButton::with_label("Clear out conflicts, and apply selection (recommended)");
    let keep = gtk::CheckButton::with_label("Apply selection without clearing out conflicts");
    keep.set_group(Some(&clear));
    clear.set_active(true);
    let area = d.message_area();
    if let Ok(area) = area.downcast::<gtk::Box>() {
        area.append(&clear);
        area.append(&keep);
    }
    d.add_button("Cancel", gtk::ResponseType::Cancel);
    d.add_button("Continue", gtk::ResponseType::Ok);
    d.set_default_response(gtk::ResponseType::Ok);
    let parent = parent.clone();
    let f = std::cell::Cell::new(Some(on_continue));
    d.connect_response(move |d, r| {
        let clear_them = clear.is_active();
        d.destroy();
        if r != gtk::ResponseType::Ok {
            return;
        }
        let Some(f) = f.take() else { return };
        if clear_them {
            f(true);
        } else {
            confirm(
                &parent,
                "Confirm",
                "Not clearing out conflicting entries will cause unexpected behavior.\n\nAre you sure you want to continue?",
                "Continue",
                move || f(false),
            );
        }
    });
    d.present();
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateChoice {
    Now,
    PauseDays(i64),
}

pub fn update_prompt(parent: &gtk::Window, latest: &str, current: &str, on: impl FnOnce(UpdateChoice) + 'static) {
    let d = dialog(
        parent,
        gtk::MessageType::Question,
        gtk::ButtonsType::None,
        "Update Available",
        &format!(
            "A new version is available: {latest}.\nWould you like to update?\n\nYour version: {current}.\n\n\
             If you installed it with a package manager (e.g. from the AUR), update it there."
        ),
    );
    let choice = gtk::DropDown::from_strings(&[
        "Update now",
        "Ask again in 3 days",
        "Ask again in 14 days",
        "Ask again in 21 days",
    ]);
    choice.set_margin_top(6);
    if let Ok(area) = d.message_area().downcast::<gtk::Box>() {
        area.append(&choice);
    }
    d.add_button("Not now", gtk::ResponseType::Close);
    d.add_button("Continue", gtk::ResponseType::Ok);
    d.set_default_response(gtk::ResponseType::Ok);
    let f = std::cell::Cell::new(Some(on));
    d.connect_response(move |d, r| {
        let selected = choice.selected();
        d.destroy();
        if r != gtk::ResponseType::Ok {
            return;
        }
        let c = match selected {
            1 => UpdateChoice::PauseDays(3),
            2 => UpdateChoice::PauseDays(14),
            3 => UpdateChoice::PauseDays(21),
            _ => UpdateChoice::Now,
        };
        if let Some(f) = f.take() {
            f(c);
        }
    });
    d.present();
}

pub fn about(parent: &gtk::Window, version: &str, developer: Option<&str>) {
    let d = dialog(parent, gtk::MessageType::Other, gtk::ButtonsType::None, "Make Your Choice (DbD Server Selector)", "");
    d.set_title(Some("About Make Your Choice"));
    let body = gtk::Box::new(gtk::Orientation::Vertical, 8);
    // Developer label. This must always refer to the original developer. Changing this breaks license compliance.
    let dev = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    dev.append(&gtk::Label::new(Some("Developer: ")));
    match developer {
        Some(login) => {
            let link = gtk::LinkButton::with_label(&format!("https://github.com/{login}"), login);
            link.set_has_frame(false);
            link.set_margin_start(0);
            dev.append(&link);
        }
        None => dev.append(&gtk::Label::new(Some("(unknown)"))),
    }
    body.append(&dev);
    let ver = gtk::Label::new(Some(&format!("Version {version}\nLinux (GTK 4)")));
    ver.set_xalign(0.0);
    ver.add_css_class("dim");
    body.append(&ver);
    body.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    let copyright = gtk::Label::new(Some("Copyright © 2026"));
    copyright.set_xalign(0.0);
    body.append(&copyright);
    let license = gtk::Label::new(Some(
        "This program is free software licensed under the terms of the GNU General Public License. \
         This program is distributed in the hope that it will be useful, but without any warranty. \
         See the GNU General Public License for more details.",
    ));
    license.set_wrap(true);
    license.set_max_width_chars(56);
    license.set_xalign(0.0);
    body.append(&license);
    if let Ok(area) = d.message_area().downcast::<gtk::Box>() {
        area.append(&body);
    }
    d.add_button("Awesome!", gtk::ResponseType::Ok);
    d.connect_response(|d, _| d.destroy());
    d.present();
}

/// The Ko-fi button's menu: one entry per person in SUPPORT.
pub fn attach_support_menu(button: &gtk::Button, open: impl Fn(&str) + 'static) {
    let popover = gtk::Popover::new();
    popover.set_position(gtk::PositionType::Right);
    let list = gtk::Box::new(gtk::Orientation::Vertical, 2);
    let heading = gtk::Label::new(Some("Support the people who made Make Your Choice"));
    heading.add_css_class("caption");
    heading.set_margin_start(10);
    heading.set_margin_end(10);
    heading.set_margin_top(4);
    heading.set_margin_bottom(4);
    heading.set_xalign(0.0);
    list.append(&heading);
    let open = std::rc::Rc::new(open);
    for (name, role, url) in SUPPORT {
        let entry = gtk::Button::new();
        entry.set_has_frame(false);
        entry.add_css_class("kofi-entry");
        let col = gtk::Box::new(gtk::Orientation::Vertical, 1);
        let title = gtk::Label::new(Some(&format!("{name} — {role}")));
        title.add_css_class("title");
        title.set_xalign(0.0);
        let sub_text = match url.strip_prefix("https://") {
            Some(rest) if rest.starts_with("ko-fi.com/") => rest.to_string(),
            Some(rest) => format!("No Ko-fi page · opens {rest}"),
            None => url.to_string(),
        };
        let sub = gtk::Label::new(Some(&sub_text));
        sub.add_css_class("caption");
        sub.set_xalign(0.0);
        col.append(&title);
        col.append(&sub);
        entry.set_child(Some(&col));
        entry.set_tooltip_text(Some(url));
        let (open, popover) = (open.clone(), popover.clone());
        entry.connect_clicked(move |_| {
            popover.popdown();
            open(url);
        });
        list.append(&entry);
    }
    popover.set_child(Some(&list));
    popover.set_parent(button);
    let p = popover.clone();
    button.connect_clicked(move |_| p.popup());
    let p = popover.clone();
    button.connect_destroy(move |_| p.unparent());
}

fn pick(
    parent: &gtk::Window,
    title: &str,
    action: gtk::FileChooserAction,
    accept: &str,
    filter: Option<gtk::FileFilter>,
    on: impl FnOnce(PathBuf) + 'static,
) {
    let d = gtk::FileChooserNative::new(Some(title), Some(parent), action, Some(accept), Some("Cancel"));
    if let Some(f) = filter {
        d.add_filter(&f);
    }
    let mut on = Some(on);
    d.run_async(move |d, r| {
        if r == gtk::ResponseType::Accept {
            if let Some(path) = d.file().and_then(|f| f.path()) {
                if let Some(f) = on.take() {
                    f(path);
                }
            }
        }
        d.destroy();
    });
}

pub fn pick_folder(parent: &gtk::Window, title: &str, on: impl FnOnce(PathBuf) + 'static) {
    pick(parent, title, gtk::FileChooserAction::SelectFolder, "Select", None, on);
}

pub fn pick_image(parent: &gtk::Window, on: impl FnOnce(PathBuf) + 'static) {
    let filter = gtk::FileFilter::new();
    filter.set_name(Some("Images"));
    for mime in ["image/png", "image/jpeg", "image/bmp"] {
        filter.add_mime_type(mime);
    }
    for pat in ["*.png", "*.jpg", "*.jpeg", "*.bmp"] {
        filter.add_pattern(pat);
    }
    pick(parent, "Select splash image (800x450)", gtk::FileChooserAction::Open, "Open", Some(filter), on);
}
