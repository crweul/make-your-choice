// The Misc page: game tweaks, hosts file tools, app links.
use gtk4 as gtk;
use gtk4::prelude::*;

pub struct MiscPage {
    pub root: gtk::ScrolledWindow,
    pub splash: gtk::Button,
    pub trailer: gtk::Button,
    pub open_hosts: gtk::Button,
    pub reset_hosts: gtk::Button,
    pub updates: gtk::Button,
    pub discord: gtk::Button,
}

fn item(card: &gtk::Box, title: &str, subtitle: &str) -> gtk::Button {
    let b = gtk::Button::new();
    b.set_has_frame(false);
    b.add_css_class("misc-button");
    let col = gtk::Box::new(gtk::Orientation::Vertical, 2);
    let t = gtk::Label::new(Some(title));
    t.add_css_class("title");
    t.set_xalign(0.0);
    let s = gtk::Label::new(Some(subtitle));
    s.add_css_class("caption");
    s.set_xalign(0.0);
    s.set_wrap(true);
    col.append(&t);
    col.append(&s);
    b.set_child(Some(&col));
    card.append(&b);
    b
}

fn section(parent: &gtk::Box, title: &str, first: bool) -> gtk::Box {
    let t = gtk::Label::new(Some(title));
    t.add_css_class("section-title");
    if first {
        t.add_css_class("first");
    }
    t.set_xalign(0.0);
    parent.append(&t);
    let card = gtk::Box::new(gtk::Orientation::Vertical, 0);
    card.add_css_class("card");
    parent.append(&card);
    card
}

impl MiscPage {
    pub fn build() -> MiscPage {
        let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
        body.add_css_class("page");
        let game = section(&body, "Game", true);
        let splash = item(&game, "Custom splash art", "Use custom artwork for the EAC splash screen.");
        let trailer = item(&game, "Auto-skip loading screen trailer", "Skip the chapter trailer that plays on launch.");
        let hosts = section(&body, "Hosts file", false);
        let open_hosts = item(&hosts, "Open hosts file location", "Open the /etc folder in your file manager.");
        let reset_hosts = item(
            &hosts,
            "Reset hosts file",
            "Remove Make Your Choice's entries and any other entries for the game's servers.",
        );
        let app = section(&body, "App", false);
        let updates = item(&app, "Check for updates", "See if a newer release is available.");
        let discord = item(&app, "Discord", "Get support on the Discord server.");
        let root = gtk::ScrolledWindow::new();
        root.set_hscrollbar_policy(gtk::PolicyType::Never);
        root.set_child(Some(&body));
        MiscPage { root, splash, trailer, open_hosts, reset_hosts, updates, discord }
    }
}
