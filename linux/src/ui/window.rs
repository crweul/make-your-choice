// The window frame: sidebar (pages, Ko-fi, GitHub, about, update) and the header with the
// "Connected to" chip and the rules pill, matching the Windows v3 layout.
use gtk4 as gtk;
use gtk4::prelude::*;

const KOFI_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="#fff" d="M11.351 2.715c-2.7 0-4.986.025-6.83.26C2.078 3.285 0 5.154 0 8.61c0 3.506.182 6.13 1.585 8.493 1.584 2.701 4.233 4.182 7.662 4.182h.83c4.209 0 6.494-2.234 7.637-4a9.5 9.5 0 0 0 1.091-2.338C21.792 14.688 24 12.22 24 9.208v-.415c0-3.247-2.13-5.507-5.792-5.87-1.558-.156-2.65-.208-6.857-.208m0 1.947c4.208 0 5.09.052 6.571.182 2.624.311 4.13 1.584 4.13 4v.39c0 2.156-1.792 3.844-3.87 3.844h-.935l-.156.649c-.208 1.013-.597 1.818-1.039 2.546-.909 1.428-2.545 3.064-5.922 3.064h-.805c-2.571 0-4.831-.883-6.078-3.195-1.09-2-1.298-4.155-1.298-7.506 0-2.181.857-3.402 3.012-3.714 1.533-.233 3.559-.26 6.39-.26m6.547 2.287c-.416 0-.65.234-.65.546v2.935c0 .311.234.545.65.545 1.324 0 2.051-.754 2.051-2s-.727-2.026-2.052-2.026m-10.39.182c-1.818 0-3.013 1.48-3.013 3.142 0 1.533.858 2.857 1.949 3.897.727.701 1.87 1.429 2.649 1.896a1.47 1.47 0 0 0 1.507 0c.78-.467 1.922-1.195 2.623-1.896 1.117-1.039 1.974-2.364 1.974-3.897 0-1.662-1.247-3.142-3.039-3.142-1.065 0-1.792.545-2.338 1.298-.493-.753-1.246-1.298-2.312-1.298"/></svg>"##;
const GITHUB_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path fill="#fff" d="M8 0C3.58 0 0 3.58 0 8c0 3.54 2.29 6.53 5.47 7.59.4.07.55-.17.55-.38 0-.19-.01-.82-.01-1.49-2.01.37-2.53-.49-2.69-.94-.09-.23-.48-.94-.82-1.13-.28-.15-.68-.52-.01-.53.63-.01 1.08.58 1.23.82.72 1.21 1.87.87 2.33.66.07-.52.28-.87.51-1.07-1.78-.2-3.64-.89-3.64-3.95 0-.87.31-1.59.82-2.15-.08-.2-.36-1.02.08-2.12 0 0 .67-.21 2.2.82.64-.18 1.32-.27 2-.27.68 0 1.36.09 2 .27 1.53-1.04 2.2-.82 2.2-.82.44 1.1.16 1.92.08 2.12.51.56.82 1.27.82 2.15 0 3.07-1.87 3.75-3.65 3.95.29.25.54.73.54 1.48 0 1.07-.01 1.93-.01 2.2 0 .21.15.46.55.38A8.013 8.013 0 0 0 16 8c0-4.42-3.58-8-8-8z"/></svg>"##;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dot {
    Grey,
    Green,
    Red,
    Orange,
}

pub fn set_dot(label: &gtk::Label, dot: Dot) {
    for c in ["grey", "green", "red", "orange"] {
        label.remove_css_class(c);
    }
    label.add_css_class(match dot {
        Dot::Grey => "grey",
        Dot::Green => "green",
        Dot::Red => "red",
        Dot::Orange => "orange",
    });
}

fn dot_label() -> gtk::Label {
    let l = gtk::Label::new(Some("⬤"));
    l.add_css_class("dot");
    set_dot(&l, Dot::Grey);
    l
}

/// A white brand glyph, rendered at twice its size so it stays sharp on HiDPI screens.
fn svg_icon(svg: &'static str, size: i32) -> Option<gtk::Image> {
    let stream = gio::MemoryInputStream::from_bytes(&glib::Bytes::from_static(svg.as_bytes()));
    let pixbuf =
        gtk::gdk_pixbuf::Pixbuf::from_stream_at_scale(&stream, size * 2, size * 2, true, gio::Cancellable::NONE).ok()?;
    let image = gtk::Image::from_paintable(Some(&gtk::gdk::Texture::for_pixbuf(&pixbuf)));
    image.set_pixel_size(size);
    Some(image)
}

fn brand_button(label: &str, css: &str, svg: &'static str, tooltip: &str) -> gtk::Button {
    let b = gtk::Button::new();
    b.add_css_class("brand");
    b.add_css_class(css);
    let content = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    content.set_halign(gtk::Align::Center);
    if let Some(icon) = svg_icon(svg, 15) {
        content.append(&icon);
    }
    content.append(&gtk::Label::new(Some(label)));
    b.set_child(Some(&content));
    b.set_tooltip_text(Some(tooltip));
    b
}

pub struct Shell {
    pub window: gtk::ApplicationWindow,
    pub stack: gtk::Stack,
    pub nav: Vec<(gtk::Button, &'static str)>,
    pub kofi: gtk::Button,
    pub github: gtk::Button,
    pub about: gtk::Button,
    pub update: gtk::Button,
    pub chip: gtk::Box,
    pub chip_dot: gtk::Label,
    pub chip_value: gtk::Label,
    pub rules: gtk::Box,
    pub rules_dot: gtk::Label,
    pub rules_text: gtk::Label,
}

pub struct Page {
    pub name: &'static str,
    pub title: &'static str,
    pub icon: &'static str,
    pub widget: gtk::Widget,
}

impl Shell {
    pub fn build(app: &gtk::Application, version: &str, pages: Vec<Page>) -> Shell {
        let window = gtk::ApplicationWindow::builder()
            .application(app)
            .title("Make Your Choice")
            .default_width(860)
            .default_height(730)
            .icon_name("make-your-choice")
            .build();

        // ── Sidebar ──
        let sidebar = gtk::Box::new(gtk::Orientation::Vertical, 6);
        sidebar.add_css_class("sidebar");
        sidebar.set_size_request(148, -1);
        let mut nav = Vec::new();
        for p in &pages {
            let b = gtk::Button::new();
            b.set_has_frame(false);
            b.add_css_class("nav-button");
            let col = gtk::Box::new(gtk::Orientation::Vertical, 4);
            let icon = gtk::Image::from_icon_name(p.icon);
            icon.set_pixel_size(20);
            col.append(&icon);
            col.append(&gtk::Label::new(Some(p.title)));
            b.set_child(Some(&col));
            sidebar.append(&b);
            nav.push((b, p.name));
        }
        let spacer = gtk::Box::new(gtk::Orientation::Vertical, 0);
        spacer.set_vexpand(true);
        sidebar.append(&spacer);

        let kofi = brand_button("Ko-fi", "kofi", KOFI_SVG, "Support the people who made Make Your Choice");
        let github = brand_button("GitHub", "github", GITHUB_SVG, "Open the public repository");
        github.set_margin_bottom(8);
        sidebar.append(&kofi);
        sidebar.append(&github);

        let about = gtk::Button::new();
        about.set_has_frame(false);
        about.add_css_class("about-area");
        about.set_tooltip_text(Some("About Make Your Choice"));
        let about_col = gtk::Box::new(gtk::Orientation::Vertical, 1);
        let name = gtk::Label::new(Some("Make Your Choice"));
        name.add_css_class("app-name");
        let version_label = gtk::Label::new(Some(version));
        version_label.add_css_class("dim");
        about_col.append(&name);
        about_col.append(&version_label);
        about.set_child(Some(&about_col));
        sidebar.append(&about);

        let update = gtk::Button::new();
        let up = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        up.set_halign(gtk::Align::Center);
        up.append(&gtk::Image::from_icon_name("software-update-available-symbolic"));
        up.append(&gtk::Label::new(Some("Update")));
        update.set_child(Some(&up));
        update.set_tooltip_text(Some("A new version is available!"));
        update.set_margin_top(8);
        update.set_visible(false);
        sidebar.append(&update);

        // ── Header: connection chip + rules pill, no title ──
        let chip = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        chip.add_css_class("chip");
        let chip_dot = dot_label();
        let chip_title = gtk::Label::new(Some("Connected to: "));
        chip_title.add_css_class("chip-title");
        let chip_value = gtk::Label::new(Some("Waiting for match…"));
        chip_value.add_css_class("chip-value");
        chip_value.set_ellipsize(gtk::pango::EllipsizeMode::End);
        chip_value.set_max_width_chars(34);
        chip.append(&chip_dot);
        chip.append(&chip_title);
        chip.append(&chip_value);
        chip.set_has_tooltip(true);
        chip.set_valign(gtk::Align::Center);

        let rules = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        rules.add_css_class("chip");
        let rules_dot = dot_label();
        let rules_text = gtk::Label::new(Some("Rules: Default"));
        rules_text.add_css_class("chip-title");
        rules.append(&rules_dot);
        rules.append(&rules_text);
        rules.set_valign(gtk::Align::Center);

        let header = gtk::HeaderBar::new();
        header.set_title_widget(Some(&gtk::Box::new(gtk::Orientation::Horizontal, 0)));
        let chips = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        chips.set_margin_start(6);
        chips.append(&chip);
        chips.append(&rules);
        header.pack_start(&chips);

        let stack = gtk::Stack::new();
        stack.set_transition_type(gtk::StackTransitionType::Crossfade);
        stack.set_transition_duration(120);
        stack.set_vexpand(true);
        stack.set_hexpand(true);
        for p in pages {
            stack.add_named(&p.widget, Some(p.name));
        }

        let main = gtk::Box::new(gtk::Orientation::Vertical, 0);
        main.append(&header);
        main.append(&stack);

        let root = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        root.append(&sidebar);
        root.append(&main);
        window.set_child(Some(&root));
        // The header lives in the main column so the sidebar reaches the top edge; hiding the
        // window's own empty title bar keeps CSD active without leaving a blank strip on top.
        let empty_titlebar = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        empty_titlebar.set_visible(false);
        window.set_titlebar(Some(&empty_titlebar));

        let shell = Shell {
            window,
            stack,
            nav,
            kofi,
            github,
            about,
            update,
            chip,
            chip_dot,
            chip_value,
            rules,
            rules_dot,
            rules_text,
        };
        for (b, name) in &shell.nav {
            let (stack, nav) = (shell.stack.clone(), shell.nav.clone());
            let name = *name;
            b.connect_clicked(move |_| show_page(&stack, &nav, name));
        }
        if let Some((_, first)) = shell.nav.first() {
            show_page(&shell.stack, &shell.nav, first);
        }
        shell
    }
}

pub fn show_page(stack: &gtk::Stack, nav: &[(gtk::Button, &'static str)], name: &str) {
    stack.set_visible_child_name(name);
    for (b, n) in nav {
        if *n == name {
            b.add_css_class("active");
        } else {
            b.remove_css_class("active");
        }
    }
}
