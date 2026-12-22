//! Windows toast notifications for an unpackaged app.
//!
//! Toasts need an AppUserModelID. The installer puts it on the Start-menu shortcut; for a copy run
//! without installing, the ID is also registered under HKCU (name and icon), which Windows 10 1903+
//! accepts.

use std::path::Path;

use windows::Data::Xml::Dom::XmlDocument;
use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
use windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;
use windows::core::{HSTRING, PCWSTR};

pub const AUMID: &str = "crweul.MakeYourChoice";

/// Registers the app's ID, name and icon. Call once at startup.
pub fn register(display_name: &str, icon_png: &Path) {
    let path = format!(r"Software\Classes\AppUserModelId\{AUMID}");
    if let Ok(key) = windows_registry::CURRENT_USER.create(&path) {
        let _ = key.set_string("DisplayName", display_name);
        let _ = key.set_string("IconUri", icon_png.to_string_lossy());
        let _ = key.set_string("IconBackgroundColor", "FF5D6E79");
    }
    let id = HSTRING::from(AUMID);
    // SAFETY: the string outlives the call.
    unsafe {
        let _ = SetCurrentProcessExplicitAppUserModelID(PCWSTR(id.as_ptr()));
    }
}

/// Removes what [`register`] wrote (for the uninstaller).
pub fn unregister() {
    let _ = windows_registry::CURRENT_USER.remove_tree(format!(r"Software\Classes\AppUserModelId\{AUMID}"));
}

pub(crate) fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

pub fn show(title: &str, body: &str) -> windows::core::Result<()> {
    let xml = format!(
        "<toast><visual><binding template=\"ToastGeneric\"><text>{}</text><text>{}</text></binding></visual></toast>",
        escape(title),
        escape(body)
    );
    let doc = XmlDocument::new()?;
    doc.LoadXml(&HSTRING::from(xml))?;
    let toast = ToastNotification::CreateToastNotification(&doc)?;
    ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(AUMID))?.Show(&toast)
}
