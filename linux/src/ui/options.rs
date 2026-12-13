// The Options page: every setting, applied with "Apply Changes".
use crate::region::{ApplyMode, BlockMode};
use crate::settings::{self, Theme, UserSettings};
use gtk4 as gtk;
use gtk4::prelude::*;

pub struct OptionsPage {
    pub root: gtk::ScrolledWindow,
    pub method: gtk::DropDown,
    pub gatekeep_card: gtk::Box,
    pub rb_both: gtk::CheckButton,
    pub rb_ping: gtk::CheckButton,
    pub rb_service: gtk::CheckButton,
    pub poll: gtk::DropDown,
    pub sniff_only: gtk::Switch,
    pub min_tray: gtk::Switch,
    pub notify: gtk::Switch,
    pub autostart: gtk::Switch,
    pub theme: gtk::DropDown,
    pub game_path: gtk::Entry,
    pub browse: gtk::Button,
    pub game_status: gtk::Label,
    pub defaults: gtk::Button,
    pub apply: gtk::Button,
}

fn section(parent: &gtk::Box, title: &str, first: bool) -> gtk::Box {
    let t = gtk::Label::new(Some(title));
    t.add_css_class("section-title");
    if first {
        t.add_css_class("first");
    }
    t.set_xalign(0.0);
    parent.append(&t);
    let card = gtk::Box::new(gtk::Orientation::Vertical, 6);
    card.add_css_class("card");
    card.add_css_class("setting-card");
    parent.append(&card);
    card
}

fn row(card: &gtk::Box, label: &str, tooltip: &str, control: &impl IsA<gtk::Widget>) {
    let r = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    r.add_css_class("setting-row");
    let l = gtk::Label::new(Some(label));
    l.set_xalign(0.0);
    l.set_hexpand(true);
    l.set_wrap(true);
    r.append(&l);
    control.set_valign(gtk::Align::Center);
    r.append(control);
    if !tooltip.is_empty() {
        r.set_tooltip_text(Some(tooltip));
    }
    card.append(&r);
}

fn caption(text: &str) -> gtk::Label {
    let l = gtk::Label::new(Some(text));
    l.add_css_class("caption");
    l.set_wrap(true);
    l.set_xalign(0.0);
    l
}

pub fn method_index(mode: ApplyMode) -> u32 {
    match mode {
        ApplyMode::Gatekeep => 0,
        ApplyMode::Enforced => 1,
        ApplyMode::UniversalRedirect => 2,
    }
}

fn method_from(index: u32) -> ApplyMode {
    match index {
        1 => ApplyMode::Enforced,
        2 => ApplyMode::UniversalRedirect,
        _ => ApplyMode::Gatekeep,
    }
}

fn poll_index(seconds: u64) -> u32 {
    let s = settings::snap_poll_interval(seconds);
    settings::POLL_CHOICES.iter().position(|c| *c == s).unwrap_or(0) as u32
}

impl OptionsPage {
    pub fn build() -> OptionsPage {
        let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
        body.add_css_class("page");

        let card = section(&body, "Method", true);
        let method = gtk::DropDown::from_strings(&[
            "Gatekeep (default)",
            "Enforced (firewall)",
            "Universal Redirect (deprecated)",
        ]);
        row(
            &card,
            "How selections are applied",
            "Gatekeep edits your hosts file to steer matchmaking away from unchosen regions.\n\
             Enforced (firewall) does the same and also adds an nftables rule that blocks unchosen regions' game servers — \
             but you can't connect elsewhere if your pick is offline. Needs nftables.\n\
             Universal Redirect is deprecated.",
            &method,
        );
        card.append(&caption("After changing this setting, reapply your selection to apply changes."));

        let gatekeep_card = section(&body, "Gatekeep options", false);
        let rb_both = gtk::CheckButton::with_label("Block both (default)");
        let rb_ping = gtk::CheckButton::with_label("Block UDP ping beacon endpoints");
        let rb_service = gtk::CheckButton::with_label("Block service endpoints");
        rb_ping.set_group(Some(&rb_both));
        rb_service.set_group(Some(&rb_both));
        gatekeep_card.append(&rb_both);
        gatekeep_card.append(&rb_ping);
        gatekeep_card.append(&rb_service);

        let card = section(&body, "Server status & connection", false);
        let poll = gtk::DropDown::from_strings(&settings::POLL_LABELS);
        row(
            &card,
            "Check server status",
            "How often to ask Dead by Queue for server status and queue times.\n\
             Dead by Queue itself measures queue times about every 20 minutes and server status once an hour,\n\
             so checking more often only notices its updates sooner.",
            &poll,
        );
        let sniff_only = gtk::Switch::new();
        row(
            &card,
            "Only watch connections while Dead by Daylight is running",
            "The \"Connected to\" chip reads the game's network traffic. With this on, that only runs while the game is open,\n\
             so nothing watches your traffic otherwise. Checking for the game costs one quick process scan every 5 seconds.",
            &sniff_only,
        );

        let card = section(&body, "App", false);
        let min_tray = gtk::Switch::new();
        row(
            &card,
            "Minimize to system tray",
            "Closing the window hides it to the system tray instead of quitting. The tray icon shows your preferred \
             server's online status. Needs a tray (KDE Plasma, or GNOME with the AppIndicator extension).",
            &min_tray,
        );
        let notify = gtk::Switch::new();
        row(
            &card,
            "Notify when preferred server comes online",
            "Show a notification when your preferred server goes from offline to online.",
            &notify,
        );
        let autostart = gtk::Switch::new();
        row(
            &card,
            "Start with PC",
            "Launch Make Your Choice automatically when you log in (an entry in ~/.config/autostart).",
            &autostart,
        );

        let card = section(&body, "Appearance", false);
        let theme = gtk::DropDown::from_strings(&["Use system setting", "Light", "Dark"]);
        row(&card, "App theme", "", &theme);

        let card = section(&body, "Game folder (optional)", false);
        let path_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let game_path = gtk::Entry::new();
        game_path.set_placeholder_text(Some("Found automatically for Steam and Heroic installs"));
        game_path.set_hexpand(true);
        let browse = gtk::Button::with_label("Browse…");
        path_row.append(&game_path);
        path_row.append(&browse);
        card.append(&path_row);
        let game_status = caption("");
        card.append(&game_status);
        card.append(&caption(
            "Only needed for custom splash art and skipping the trailer, and only when Dead by Daylight isn't found \
             automatically. In Steam: right-click Dead by Daylight → Manage → Browse local files.",
        ));

        let footer = caption(
            "The default options are recommended. You may not want to change these if you aren't sure of what you are \
             doing. Your experience may vary by using settings other than the default.",
        );
        footer.set_margin_top(14);
        body.append(&footer);
        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        buttons.set_halign(gtk::Align::End);
        buttons.set_margin_top(10);
        let defaults = gtk::Button::with_label("Default Options");
        let apply = gtk::Button::with_label("Apply Changes");
        apply.add_css_class("suggested-action");
        buttons.append(&defaults);
        buttons.append(&apply);
        body.append(&buttons);

        let root = gtk::ScrolledWindow::new();
        root.set_hscrollbar_policy(gtk::PolicyType::Never);
        root.set_child(Some(&body));

        let page = OptionsPage {
            root,
            method,
            gatekeep_card,
            rb_both,
            rb_ping,
            rb_service,
            poll,
            sniff_only,
            min_tray,
            notify,
            autostart,
            theme,
            game_path,
            browse,
            game_status,
            defaults,
            apply,
        };
        let card = page.gatekeep_card.clone();
        page.method.connect_selected_notify(move |d| card.set_sensitive(d.selected() != 2));
        page
    }

    /// Show these settings in the controls.
    pub fn load(&self, s: &UserSettings) {
        self.method.set_selected(method_index(s.apply_mode));
        self.gatekeep_card.set_sensitive(s.apply_mode != ApplyMode::UniversalRedirect);
        match s.block_mode {
            BlockMode::Both => self.rb_both.set_active(true),
            BlockMode::OnlyPing => self.rb_ping.set_active(true),
            BlockMode::OnlyService => self.rb_service.set_active(true),
        }
        self.poll.set_selected(poll_index(s.poll_interval_seconds));
        self.sniff_only.set_active(s.sniff_only_while_game_running);
        self.min_tray.set_active(s.minimize_to_tray);
        self.notify.set_active(s.notify_server_online);
        self.autostart.set_active(s.auto_start);
        self.theme.set_selected(match s.theme {
            Theme::System => 0,
            Theme::Light => 1,
            Theme::Dark => 2,
        });
        self.game_path.set_text(&s.game_path);
    }

    /// Copy the controls into `s`.
    pub fn read_into(&self, s: &mut UserSettings) {
        s.apply_mode = method_from(self.method.selected());
        // Block options apply to the gatekeep-based methods only.
        if s.apply_mode != ApplyMode::UniversalRedirect {
            s.block_mode = if self.rb_ping.is_active() {
                BlockMode::OnlyPing
            } else if self.rb_service.is_active() {
                BlockMode::OnlyService
            } else {
                BlockMode::Both
            };
        }
        s.poll_interval_seconds =
            settings::POLL_CHOICES.get(self.poll.selected() as usize).copied().unwrap_or(settings::DEFAULT_POLL_SECONDS);
        s.sniff_only_while_game_running = self.sniff_only.is_active();
        s.minimize_to_tray = self.min_tray.is_active();
        s.notify_server_online = self.notify.is_active();
        s.auto_start = self.autostart.is_active();
        s.theme = match self.theme.selected() {
            1 => Theme::Light,
            2 => Theme::Dark,
            _ => Theme::System,
        };
        s.game_path = self.game_path.text().trim().to_string();
    }
}
