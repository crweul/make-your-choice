//! The system's light/dark preference and accent color.

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Appearance {
    pub dark: bool,
    /// The system accent color, when the system has one.
    pub accent: Option<[u8; 3]>,
    /// Windows: the shades of the accent that WinUI's controls use, from the system.
    pub shades: Option<AccentShades>,
}

/// The shades of the system accent that WinUI uses: Dark1 fills accent buttons and Dark2 colors
/// accent text on the light theme, Light2 and Light3 do so on the dark theme.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AccentShades {
    pub dark1: [u8; 3],
    pub dark2: [u8; 3],
    pub light2: [u8; 3],
    pub light3: [u8; 3],
}

pub fn read() -> Appearance {
    #[cfg(windows)]
    {
        read_windows()
    }
    #[cfg(target_os = "linux")]
    {
        read_linux()
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        Appearance::default()
    }
}

#[cfg(windows)]
fn read_windows() -> Appearance {
    use windows::UI::ViewManagement::{UIColorType, UISettings};
    let dark = windows_registry::CURRENT_USER
        .open(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")
        .and_then(|k| k.get_u32("AppsUseLightTheme"))
        .map(|v| v == 0)
        .unwrap_or(false);
    let settings = UISettings::new().ok();
    let color = |kind: UIColorType| settings.as_ref()?.GetColorValue(kind).ok().map(|c| [c.R, c.G, c.B]);
    let accent = color(UIColorType::Accent);
    let shades = (|| {
        Some(AccentShades {
            dark1: color(UIColorType::AccentDark1)?,
            dark2: color(UIColorType::AccentDark2)?,
            light2: color(UIColorType::AccentLight2)?,
            light3: color(UIColorType::AccentLight3)?,
        })
    })();
    Appearance { dark, accent, shades }
}

#[cfg(target_os = "linux")]
fn read_linux() -> Appearance {
    use crate::linux::run_with_timeout;
    use std::time::Duration;

    let portal = |key: &str| {
        run_with_timeout(
            "gdbus",
            &[
                "call",
                "--session",
                "--dest",
                "org.freedesktop.portal.Desktop",
                "--object-path",
                "/org/freedesktop/portal/desktop",
                "--method",
                "org.freedesktop.portal.Settings.Read",
                "org.freedesktop.appearance",
                key,
            ],
            Duration::from_secs(2),
        )
    };
    let dark = match portal("color-scheme").as_deref().and_then(parse_uint32) {
        Some(1) => true,
        Some(2) => false,
        _ => run_with_timeout(
            "gsettings",
            &["get", "org.gnome.desktop.interface", "color-scheme"],
            Duration::from_secs(2),
        )
        .is_some_and(|s| s.contains("dark")),
    };
    let accent = portal("accent-color").as_deref().and_then(parse_rgb_tuple);
    Appearance { dark, accent, shades: None }
}

/// Reads `(<<uint32 1>>,)` or `(<uint32 1>,)`.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn parse_uint32(s: &str) -> Option<u32> {
    let rest = &s[s.find("uint32 ")? + 7..];
    rest.chars().take_while(char::is_ascii_digit).collect::<String>().parse().ok()
}

/// Reads `(<<(0.21, 0.52, 0.89)>>,)`. Values outside 0..1 mean "no accent set".
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn parse_rgb_tuple(s: &str) -> Option<[u8; 3]> {
    let start = s.rfind('(')? + 1;
    let end = start + s[start..].find(')')?;
    let parts: Vec<f64> = s[start..end].split(',').filter_map(|p| p.trim().parse().ok()).collect();
    if parts.len() != 3 || parts.iter().any(|v| !(0.0..=1.0).contains(v)) {
        return None;
    }
    Some([0, 1, 2].map(|i| (parts[i] * 255.0).round() as u8))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_portal_replies() {
        assert_eq!(parse_uint32("(<<uint32 1>>,)"), Some(1));
        assert_eq!(parse_uint32("(<uint32 2>,)"), Some(2));
        assert_eq!(parse_rgb_tuple("(<<(0.2, 0.4, 1.0)>>,)"), Some([51, 102, 255]));
        assert_eq!(parse_rgb_tuple("(<<(-1.0, -1.0, -1.0)>>,)"), None);
    }
}
