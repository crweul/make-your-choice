// The Servers page: one row per region with queue times, latency and a status pill, grouped by
// area and sortable inside each group.
use crate::region::{self, Region};
use crate::settings::SortMode;
use gtk4 as gtk;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

pub struct RegionRow {
    pub region: &'static Region,
    pub row: gtk::ListBoxRow,
    pub check: gtk::CheckButton,
    pub killer: gtk::Label,
    pub survivor: gtk::Label,
    pub latency: gtk::Label,
    pub status: gtk::Label,
}

pub struct ServersPage {
    pub root: gtk::Box,
    pub refresh: gtk::Button,
    pub freshness: gtk::Label,
    pub sort: gtk::DropDown,
    pub list: gtk::ListBox,
    pub rows: Vec<RegionRow>,
    /// Sort key per row (same index as `rows`), set by the app for the current sort mode.
    pub sort_keys: Rc<RefCell<Vec<u64>>>,
    pub progress: gtk::Box,
    pub spinner: gtk::Spinner,
    pub revert: gtk::Button,
    pub apply: gtk::Button,
}

pub const SORT_LABELS: [&str; 4] = ["Default", "Killer Queue", "Survivor Queue", "Ping"];

pub fn sort_index(mode: SortMode) -> u32 {
    match mode {
        SortMode::Default => 0,
        SortMode::Killer => 1,
        SortMode::Survivor => 2,
        SortMode::Ping => 3,
    }
}

pub fn sort_mode(index: u32) -> SortMode {
    match index {
        1 => SortMode::Killer,
        2 => SortMode::Survivor,
        3 => SortMode::Ping,
        _ => SortMode::Default,
    }
}

/// Text that only changes when needed (keeps GTK from re-laying out unchanged labels).
pub fn set_text(label: &gtk::Label, text: &str) {
    if label.text() != text {
        label.set_text(text);
    }
}

pub fn set_class(w: &impl IsA<gtk::Widget>, class: &str, on: bool) {
    if on {
        w.add_css_class(class);
    } else {
        w.remove_css_class(class);
    }
}

/// Replace one class out of a set.
pub fn swap_class(w: &impl IsA<gtk::Widget>, all: &[&str], class: &str) {
    for c in all {
        if *c != class {
            w.remove_css_class(c);
        }
    }
    w.add_css_class(class);
}

fn row_index(row: &gtk::ListBoxRow) -> usize {
    row.widget_name().parse().unwrap_or(0)
}

fn group_of(i: usize) -> usize {
    region::selectable().nth(i).and_then(|r| r.group).map(|g| g.index()).unwrap_or(0)
}

fn column(text: &str, width: i32, xalign: f32, group: &gtk::SizeGroup) -> gtk::Label {
    let l = gtk::Label::new(Some(text));
    l.set_xalign(xalign);
    l.set_size_request(width, -1);
    group.add_widget(&l);
    l
}

impl ServersPage {
    pub fn build() -> ServersPage {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 6);
        root.add_css_class("page");

        // Toolbar: refresh + freshness on the left, sorting on the right.
        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let refresh = gtk::Button::from_icon_name("view-refresh-symbolic");
        refresh.set_has_frame(false);
        refresh.set_tooltip_text(Some("Refresh server status, latency and queue times now"));
        let freshness = gtk::Label::new(Some("Updating…"));
        freshness.add_css_class("freshness");
        freshness.set_ellipsize(gtk::pango::EllipsizeMode::End);
        freshness.set_xalign(0.0);
        freshness.set_hexpand(true);
        freshness.set_tooltip_text(Some("Waiting for the first update."));
        let sort_label = gtk::Label::new(Some("Sort by"));
        sort_label.add_css_class("dim");
        let sort = gtk::DropDown::from_strings(&SORT_LABELS);
        sort.set_tooltip_text(Some("Sort servers within each region group. Default keeps the original order."));
        bar.append(&refresh);
        bar.append(&freshness);
        bar.append(&sort_label);
        bar.append(&sort);
        root.append(&bar);

        // Card with column headers and the list.
        let card = gtk::Box::new(gtk::Orientation::Vertical, 0);
        card.add_css_class("card");
        card.set_vexpand(true);
        let g_killer = gtk::SizeGroup::new(gtk::SizeGroupMode::Horizontal);
        let g_survivor = gtk::SizeGroup::new(gtk::SizeGroupMode::Horizontal);
        let g_latency = gtk::SizeGroup::new(gtk::SizeGroupMode::Horizontal);
        let g_status = gtk::SizeGroup::new(gtk::SizeGroupMode::Horizontal);

        let header = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        header.add_css_class("list-header");
        let h_server = gtk::Label::new(Some("Server"));
        h_server.set_xalign(0.0);
        h_server.set_hexpand(true);
        h_server.set_margin_start(30); // past the check boxes
        header.append(&h_server);
        header.append(&column("Killer", 70, 1.0, &g_killer));
        header.append(&column("Survivor", 70, 1.0, &g_survivor));
        header.append(&column("Latency", 88, 1.0, &g_latency));
        header.append(&column("Status", 76, 0.0, &g_status));
        card.append(&header);

        let list = gtk::ListBox::new();
        list.add_css_class("server-list");
        list.set_selection_mode(gtk::SelectionMode::None);
        let mut rows = Vec::new();
        for (i, region) in region::selectable().enumerate() {
            let row = gtk::ListBoxRow::new();
            row.set_widget_name(&i.to_string());
            row.set_activatable(true);
            let line = gtk::Box::new(gtk::Orientation::Horizontal, 12);
            let check = gtk::CheckButton::new();
            check.set_valign(gtk::Align::Center);
            let name = gtk::Label::new(Some(region.name));
            name.add_css_class("region-name");
            name.set_xalign(0.0);
            name.set_hexpand(true);
            name.set_ellipsize(gtk::pango::EllipsizeMode::End);
            let killer = column("—", 70, 1.0, &g_killer);
            killer.add_css_class("queue");
            let survivor = column("—", 70, 1.0, &g_survivor);
            survivor.add_css_class("queue");
            let latency = column("…", 88, 1.0, &g_latency);
            latency.add_css_class("latency");
            latency.add_css_class("lat-none");
            let status_box = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            status_box.set_size_request(76, -1);
            g_status.add_widget(&status_box);
            let status = gtk::Label::new(Some("Unknown"));
            status.add_css_class("pill");
            status.add_css_class("unknown");
            status.set_valign(gtk::Align::Center);
            status_box.append(&status);
            line.append(&check);
            line.append(&name);
            line.append(&killer);
            line.append(&survivor);
            line.append(&latency);
            line.append(&status_box);
            row.set_child(Some(&line));
            list.append(&row);
            rows.push(RegionRow { region, row, check, killer, survivor, latency, status });
        }

        let sort_keys = Rc::new(RefCell::new((0..rows.len() as u64).collect::<Vec<_>>()));
        let keys = sort_keys.clone();
        list.set_sort_func(move |a, b| {
            let (ia, ib) = (row_index(a), row_index(b));
            let keys = keys.borrow();
            let key = |i: usize| keys.get(i).copied().unwrap_or(u64::MAX);
            group_of(ia).cmp(&group_of(ib)).then(key(ia).cmp(&key(ib))).then(ia.cmp(&ib)).into()
        });
        list.set_header_func(|row, before| {
            let g = group_of(row_index(row));
            let first = before.map(|b| group_of(row_index(b)) != g).unwrap_or(true);
            if !first {
                row.set_header(None::<&gtk::Widget>);
                return;
            }
            let label = region::Group::ORDER[g].label();
            let current = row.header().and_then(|h| h.downcast::<gtk::Label>().ok());
            if current.map(|l| l.text() != label).unwrap_or(true) {
                let h = gtk::Label::new(Some(label));
                h.add_css_class("group-header");
                h.set_xalign(0.0);
                row.set_header(Some(&h));
            }
        });
        list.connect_row_activated(|_, row| {
            if let Some(check) = row
                .child()
                .and_then(|c| c.first_child())
                .and_then(|w| w.downcast::<gtk::CheckButton>().ok())
            {
                check.set_active(!check.is_active());
            }
        });

        let scroll = gtk::ScrolledWindow::new();
        scroll.set_hscrollbar_policy(gtk::PolicyType::Never);
        scroll.set_vexpand(true);
        scroll.set_child(Some(&list));
        card.append(&scroll);
        root.append(&card);

        let tip = gtk::Label::new(Some(
            "Tip: You can select multiple servers. The game will decide which one to use based on latency.",
        ));
        tip.add_css_class("caption");
        tip.set_wrap(true);
        tip.set_xalign(0.0);
        tip.set_margin_start(2);
        root.append(&tip);

        let bottom = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        bottom.set_margin_top(4);
        let progress = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let spinner = gtk::Spinner::new();
        progress.append(&spinner);
        let pl = gtk::Label::new(Some("Writing firewall rules…"));
        pl.add_css_class("dim");
        progress.append(&pl);
        progress.set_visible(false);
        progress.set_hexpand(true);
        let fill = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        fill.set_hexpand(true);
        let revert = gtk::Button::with_label("Revert to Default");
        let apply = gtk::Button::with_label("Apply Selection");
        apply.add_css_class("suggested-action");
        bottom.append(&progress);
        bottom.append(&fill);
        bottom.append(&revert);
        bottom.append(&apply);
        root.append(&bottom);

        ServersPage { root, refresh, freshness, sort, list, rows, sort_keys, progress, spinner, revert, apply }
    }

    pub fn set_progress(&self, on: bool) {
        self.progress.set_visible(on);
        if on {
            self.spinner.start();
        } else {
            self.spinner.stop();
        }
    }

    pub fn checked_names(&self) -> Vec<&'static str> {
        self.rows.iter().filter(|r| r.check.is_active()).map(|r| r.region.name).collect()
    }
}
