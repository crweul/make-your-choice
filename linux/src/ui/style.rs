// Look and theme. Plain GTK 4 + CSS (no libadwaita), written against currentColor so the same
// rules work in light and dark themes, Adwaita and Breeze alike.
use crate::settings::Theme;
use gtk4 as gtk;
use gtk4::prelude::*;

const CSS: &str = r#"
.sidebar {
  background-color: alpha(currentColor, 0.04);
  border-right: 1px solid alpha(currentColor, 0.10);
  padding: 12px 8px 10px 8px;
}
.nav-button {
  padding: 9px 4px; border-radius: 6px;
  background-color: alpha(currentColor, 0.06);
}
.nav-button:hover { background-color: alpha(currentColor, 0.10); }
.nav-button.active { background-color: @theme_selected_bg_color; color: @theme_selected_fg_color; }
.nav-button.active:hover { background-color: shade(@theme_selected_bg_color, 1.06); }
button.brand {
  color: white; border: none; box-shadow: none; text-shadow: none;
  border-radius: 6px; padding: 6px 8px; font-weight: 600;
}
button.brand label { color: white; }
button.kofi { background: #FF5E5B; }
button.kofi:hover { background: shade(#FF5E5B, 1.07); }
button.kofi:active { background: shade(#FF5E5B, 0.93); }
button.github { background: #6E5494; }
button.github:hover { background: shade(#6E5494, 1.10); }
button.github:active { background: shade(#6E5494, 0.92); }
button.about-area { padding: 5px 6px; border-radius: 4px; }
.app-name { font-weight: 600; }
.dim { opacity: 0.62; }
.caption { font-size: 0.9em; opacity: 0.72; }
.kofi-entry { padding: 6px 10px; }
.kofi-entry .title { font-weight: 600; }

.chip {
  border: 1px solid alpha(currentColor, 0.15);
  background-color: alpha(currentColor, 0.05);
  border-radius: 4px; padding: 4px 10px;
}
.chip .chip-title { font-weight: 600; }
.chip .chip-value { font-style: italic; }
.dot { font-size: 7pt; margin-right: 7px; }
.dot.grey { color: #778899; }
.dot.green { color: #3CB371; }
.dot.red { color: #DC143C; }
.dot.orange { color: #FFA500; }

.page { padding: 6px 16px 10px 16px; }
.freshness { font-size: 0.9em; opacity: 0.62; }
.freshness.warning { color: #FF8C00; opacity: 1; }
.card {
  border: 1px solid alpha(currentColor, 0.13);
  border-radius: 8px;
  background-color: alpha(currentColor, 0.03);
}
.list-header { padding: 8px 12px 6px 12px; border-bottom: 1px solid alpha(currentColor, 0.10); }
.list-header label { font-weight: 600; opacity: 0.68; }
list.server-list { background: none; }
list.server-list row { padding: 3px 12px 3px 9px; border-left: 3px solid transparent; }
list.server-list row.pending { border-left-color: @theme_selected_bg_color; }
list.server-list row.pending .region-name { font-weight: bold; }
list.server-list row.offline { opacity: 0.72; }
.group-header { font-weight: bold; color: #778899; padding: 10px 12px 3px 12px; }
.queue { font-feature-settings: "tnum"; }
.latency { font-style: italic; font-feature-settings: "tnum"; }
.lat-good { color: #3CB371; }
.lat-ok { color: #FFA500; }
.lat-bad { color: #DC143C; }
.lat-awful { color: #C71585; }
.lat-none { color: #778899; }
.blocked { opacity: 0.5; }
.pill { border-radius: 999px; padding: 1px 9px; font-size: 0.88em; font-weight: 600; }
.pill.online { color: #3CB371; background-color: alpha(#3CB371, 0.15); }
.pill.offline { color: #DC143C; background-color: alpha(#DC143C, 0.15); }
.pill.unknown { color: #778899; background-color: alpha(#778899, 0.17); }

.section-title { font-weight: bold; margin: 14px 0 6px 2px; }
.section-title.first { margin-top: 2px; }
.setting-card { padding: 12px 14px; }
.setting-row { min-height: 34px; }
.misc-button { padding: 10px 12px; }
.misc-button .title { font-weight: 600; }
"#;

pub fn install() {
    let Some(display) = gtk::gdk::Display::default() else { return };
    let provider = gtk::CssProvider::new();
    provider.load_from_data(CSS);
    gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
}

thread_local! {
    static THEME: std::cell::Cell<Theme> = const { std::cell::Cell::new(Theme::System) };
    /// The desktop's preference from the settings portal, once known.
    static PORTAL_DARK: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
    static PORTAL: std::cell::OnceCell<()> = const { std::cell::OnceCell::new() };
}

/// Apply the app theme. GTK 4.20+ follows the desktop's light/dark preference itself
/// (gtk-interface-color-scheme); older GTK is told through gtk-application-prefer-dark-theme, with
/// "Use system setting" reading the preference from the settings portal.
pub fn apply_theme(theme: Theme) {
    THEME.with(|t| t.set(theme));
    let Some(settings) = gtk::Settings::default() else { return };
    // GtkInterfaceColorScheme: DEFAULT = 1, DARK = 2, LIGHT = 3.
    let scheme = match theme {
        Theme::System => 1,
        Theme::Dark => 2,
        Theme::Light => 3,
    };
    if let Some(pspec) = settings.find_property("gtk-interface-color-scheme") {
        if pspec.flags().contains(glib::ParamFlags::WRITABLE) {
            if let Some(value) = glib::EnumClass::with_type(pspec.value_type()).and_then(|c| c.to_value(scheme)) {
                settings.set_property_from_value("gtk-interface-color-scheme", &value);
            }
        }
    }
    let dark = match theme {
        Theme::Dark => true,
        Theme::Light => false,
        Theme::System => {
            PORTAL.with(|p| {
                p.get_or_init(|| watch_portal_color_scheme(settings.clone()));
            });
            PORTAL_DARK.with(|d| d.get()).unwrap_or(false)
        }
    };
    settings.set_gtk_application_prefer_dark_theme(dark);
}

fn portal_changed(settings: &gtk::Settings, dark: bool) {
    PORTAL_DARK.with(|d| d.set(Some(dark)));
    if THEME.with(|t| t.get()) == Theme::System {
        settings.set_gtk_application_prefer_dark_theme(dark);
    }
}

/// org.freedesktop.appearance color-scheme: 1 = prefer dark, 2 = prefer light, 0 = no preference.
fn watch_portal_color_scheme(settings: gtk::Settings) {
    gio::DBusProxy::for_bus(
        gio::BusType::Session,
        gio::DBusProxyFlags::DO_NOT_AUTO_START_AT_CONSTRUCTION,
        None,
        "org.freedesktop.portal.Desktop",
        "/org/freedesktop/portal/desktop",
        "org.freedesktop.portal.Settings",
        gio::Cancellable::NONE,
        move |proxy| {
            let Ok(proxy) = proxy else { return };
            let s = settings.clone();
            proxy.call(
                "ReadOne",
                Some(&("org.freedesktop.appearance", "color-scheme").to_variant()),
                gio::DBusCallFlags::NONE,
                2000,
                gio::Cancellable::NONE,
                move |res| {
                    if let Some(scheme) = res.ok().and_then(|v| scheme_from_reply(&v)) {
                        portal_changed(&s, scheme == 1);
                    }
                },
            );
            proxy.connect_local("g-signal", false, move |args| {
                let signal: String = args.get(2)?.get().ok()?;
                let params: glib::Variant = args.get(3)?.get().ok()?;
                if signal == "SettingChanged" {
                    let (ns, key, value): (String, String, glib::Variant) = params.get()?;
                    if ns == "org.freedesktop.appearance" && key == "color-scheme" {
                        portal_changed(&settings, value.get::<u32>() == Some(1));
                    }
                }
                None
            });
        },
    );
}

fn scheme_from_reply(v: &glib::Variant) -> Option<u32> {
    // ReadOne returns (v) holding a u32; the older Read returned (v) holding v holding u32.
    let inner: glib::Variant = v.child_value(0).as_variant()?;
    inner.get::<u32>().or_else(|| inner.as_variant()?.get::<u32>())
}
