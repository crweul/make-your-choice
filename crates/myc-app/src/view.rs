//! Pushes the app state into the Slint components. Used by the app and by the screenshot tool.

use chrono::{DateTime, TimeZone};
use myc_core::game::Trailer;
use myc_core::i18n::Texts;
use myc_core::settings::{Accent, Theme as ThemeMode};
use slint::{Model, ModelRc, VecModel};

use crate::model::{BuildInfo, State, UpdatePhase};
use crate::{
    AppTray, AppWindow, Design, KeyValue, MatchDay, RegionGroup, T, Theme, TrayFlyout, accent, fonts, languages,
    letterforms, licenses, tx_from,
};

/// Whether a list model already shows exactly these rows (so it isn't rebuilt for nothing).
fn same<T: Clone + PartialEq + 'static>(current: &ModelRc<T>, rows: &[T]) -> bool {
    current.row_count() == rows.len() && rows.iter().enumerate().all(|(i, r)| current.row_data(i).as_ref() == Some(r))
}

pub fn rgb(c: [u8; 3]) -> slint::Color {
    slint::Color::from_rgb_u8(c[0], c[1], c[2])
}

/// The design language, light or dark, and the accent colors of both designs.
pub fn theme(theme: Theme<'_>, state: &State) {
    let tokens = accent::tokens(state.accent_base());
    let win = state.win_accent();
    theme.set_design(if state.winui() { Design::Winui } else { Design::Adwaita });
    theme.set_dark(state.dark());
    theme.set_window_border(cfg!(not(windows)));
    theme.set_adw_ac(rgb(tokens.ac));
    theme.set_adw_acs_light(rgb(tokens.acs_light));
    theme.set_adw_acx_light(rgb(tokens.acx_light));
    theme.set_adw_acs_dark(rgb(tokens.acs_dark));
    theme.set_adw_acx_dark(rgb(tokens.acx_dark));
    theme.set_win_ac_light(rgb(win.ac_light));
    theme.set_win_acx_light(rgb(win.acx_light));
    theme.set_win_ac_dark(rgb(win.ac_dark));
    theme.set_win_acx_dark(rgb(win.acx_dark));
}

/// Every string of the current language.
pub fn texts(t: T<'_>, state: &State) {
    t.set_tx(tx_from(Texts::of(state.lang())));
}

/// The fonts: Zürich Sans, or its copy with the alternative letterforms, and the ones for what
/// it has no glyphs for. Call once the window exists.
pub fn font(theme: Theme<'_>, state: &State) {
    fonts::use_for(state.lang());
    theme.set_font(letterforms::family(state.alt_letterforms()).into());
}

/// Lists that only change with the language.
pub fn window_lists(ui: &AppWindow, state: &State) {
    ui.set_lang_options(ModelRc::new(VecModel::from(languages::choices(state))));
    let licenses: Vec<KeyValue> =
        licenses::COMPONENTS.iter().map(|(k, v)| KeyValue { k: (*k).into(), v: (*v).into() }).collect();
    ui.set_licenses(ModelRc::new(VecModel::from(licenses)));
}

/// The Servers list as a fresh model (the app updates its own in place instead).
pub fn groups(state: &State) -> ModelRc<RegionGroup> {
    let groups: Vec<RegionGroup> = state
        .groups()
        .into_iter()
        .map(|(name, count, rows)| RegionGroup { name, count, regions: ModelRc::new(VecModel::from(rows)) })
        .collect();
    ModelRc::new(VecModel::from(groups))
}

/// Every other property of the main window.
pub fn window(ui: &AppWindow, s: &State, build: &BuildInfo) {
    let tx = s.tx();
    ui.set_status(s.status_info());
    ui.set_version(myc_core::version_shown().into());
    ui.set_upd(s.update_info());
    ui.set_system_accent(s.appearance.accent.map(rgb).unwrap_or(slint::Color::from_rgb_u8(0x8a, 0x8a, 0x93)));

    ui.set_dirty(s.dirty());
    ui.set_servers_note(s.servers_note());
    ui.set_can_apply(s.can_apply());
    ui.set_can_disable(s.can_disable());
    ui.set_busy(s.busy);

    ui.set_has_folder(s.install.is_some());
    splash(ui, s);
    ui.set_trailer_skipped(s.trailer == Trailer::Skipped);
    ui.set_game_note(s.game_note());
    ui.set_hosts_note(s.hosts_note());

    ui.set_strict(s.settings.strict);
    ui.set_strict_pending(s.strict_pending());
    ui.set_strict_desc(tx.get(if s.linux { "strict_d_linux" } else { "strict_d" }).into());
    ui.set_theme_mode(match s.settings.theme {
        ThemeMode::System => 0,
        ThemeMode::Light => 1,
        ThemeMode::Dark => 2,
    });
    ui.set_design_mode(s.design_index());
    ui.set_design_hint(s.design_hint().into());
    ui.set_accent_mode(if s.settings.accent == Accent::Slate { 1 } else { 0 });
    ui.set_accent_hint(s.accent_hint().into());
    ui.set_lang_index(languages::index(s.settings.language));
    ui.set_lang_hint(s.lang_hint().into());
    ui.set_letterforms_shown(s.lang().cyrillic());
    ui.set_alt_letterforms(s.alt_letterforms());
    ui.set_start_login(s.settings.start_with_system);
    ui.set_to_tray(s.settings.minimize_to_tray);
    ui.set_notify(s.settings.notify_online);
    ui.set_show_news(s.settings.show_news);
    let news = s.news_posts();
    if !same(&ui.get_news(), &news) {
        ui.set_news(ModelRc::new(VecModel::from(news)));
    }
    ui.set_folder_path(s.folder_path().into());
    ui.set_folder_note(s.folder_note());

    ui.set_checking(s.checking);
    ui.set_up_to_date(s.up_to_date);
    ui.set_update_note(s.update_note());
    ui.set_creator(s.creator());
    let thanks = s.thanks();
    if !same(&ui.get_thanks(), &thanks) {
        ui.set_thanks(ModelRc::new(VecModel::from(thanks)));
    }
    let rows = s.build_rows(build);
    if !same(&ui.get_build_rows(), &rows) {
        ui.set_build_rows(ModelRc::new(VecModel::from(rows)));
    }
    matches(ui, s, &chrono::Local::now());
}

/// The Splash screens view.
pub fn splash(ui: &AppWindow, s: &State) {
    let v = s.splash_view();
    if !same(&ui.get_splash_tiles(), &v.tiles) {
        ui.set_splash_tiles(ModelRc::new(VecModel::from(v.tiles)));
    }
    if !same(&ui.get_splash_counts(), &v.counts) {
        ui.set_splash_counts(ModelRc::new(VecModel::from(v.counts.to_vec())));
    }
    ui.set_splash_tab(v.tab);
    ui.set_presets_busy(v.fetch.is_some());
    // The last text stays while the progress fades out.
    if let Some((text, progress)) = v.fetch {
        ui.set_presets_status(text.into());
        ui.set_presets_progress(progress);
    }
}

/// The Matches view, with times shown in `now`'s time zone.
pub fn matches<Tz: TimeZone>(ui: &AppWindow, s: &State, now: &DateTime<Tz>) {
    ui.set_match_now(s.match_now(now));
    ui.set_match_summary(s.match_summary().into());
    let days = s.match_days(now);
    if !same_days(&ui.get_match_days(), &days) {
        ui.set_match_days(ModelRc::new(VecModel::from(days)));
    }
}

/// Whether the history already shows these days (rows compared one by one).
fn same_days(current: &ModelRc<MatchDay>, days: &[MatchDay]) -> bool {
    current.row_count() == days.len()
        && days.iter().enumerate().all(|(i, d)| {
            current.row_data(i).is_some_and(|c| {
                c.title == d.title && c.rows.row_count() == d.rows.row_count() && c.rows.iter().eq(d.rows.iter())
            })
        })
}

pub fn flyout(f: &TrayFlyout, s: &State) {
    f.set_status(s.status_info());
    f.set_update_label(s.tray_update_label().into());
    f.set_update_ready(s.update_phase == UpdatePhase::Ready);
}

pub fn tray(t: &AppTray, s: &State) {
    let tx = s.tx();
    t.set_status_line(s.tray_status_line().into());
    t.set_can_disable(s.can_disable());
    t.set_update_label(s.tray_update_label().into());
    t.set_open_label(tx.get("tray_open").into());
    t.set_disable_label(tx.get("disable").into());
    t.set_quit_label(tx.get("quit").into());
}
