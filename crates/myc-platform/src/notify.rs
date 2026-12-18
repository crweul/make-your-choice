//! Desktop notifications ("Your server is back online").

use std::path::Path;

/// Prepares notifications. `icon_png` is written to the cache folder for the system to show.
pub fn init(app_name: &str, icon_png: &[u8], cache_dir: &Path) {
    let icon = cache_dir.join("icon.png");
    if std::fs::read(&icon).ok().as_deref() != Some(icon_png) {
        let _ = std::fs::create_dir_all(cache_dir);
        let _ = std::fs::write(&icon, icon_png);
    }
    #[cfg(windows)]
    crate::windows::toast::register(app_name, &icon);
    #[cfg(not(windows))]
    {
        let _ = app_name;
        let _ = ICON.set(icon);
    }
}

#[cfg(not(windows))]
static ICON: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

/// Shows a notification without blocking the caller.
pub fn show(title: &str, body: &str) {
    let (title, body) = (title.to_owned(), body.to_owned());
    let _ = std::thread::Builder::new().name("notify".into()).spawn(move || {
        #[cfg(windows)]
        if let Err(e) = crate::windows::toast::show(&title, &body) {
            log::warn!("toast failed: {e}");
        }
        #[cfg(target_os = "linux")]
        {
            let mut n = notify_rust::Notification::new();
            n.appname("Make Your Choice").summary(&title).body(&body);
            if let Some(icon) = ICON.get() {
                n.icon(&icon.to_string_lossy());
            }
            if let Err(e) = n.show() {
                log::warn!("notification failed: {e}");
            }
        }
    });
}
