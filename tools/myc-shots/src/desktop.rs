//! The README's tray menu picture: the corner of a Windows 11 desktop, with Make Your Choice's icon
//! in the taskbar and the flyout above it, where the app opens it.
//!
//! The flyout is the real one, rendered by this tool. The desktop and the taskbar are drawn here.

use std::path::Path;

use slint::ComponentHandle;

use crate::promo::{filled, open, scaled, to_slint};

slint::slint! {
    #[edition = "1.19"]

    // An icon of the taskbar's corner.
    component TaskbarIcon inherits Rectangle {
        in property <image> icon;
        width: 24px;
        Image {
            width: 16px;
            height: 16px;
            source: root.icon;
            colorize: #ffffff;
        }
    }

    // Sizes match the images the code scales for them (half their pixels), so nothing is
    // resampled here. The picture has the shape of the README's other screenshots.
    export component Desktop inherits Window {
        in property <image> wallpaper;
        in property <bool> has-wallpaper;
        in property <image> flyout;
        in property <length> flyout-height;
        in property <image> logo;
        in property <string> time;
        in property <string> date;
        width: 559px;
        height: 416px;
        background: #151b22;
        default-font-family: "Segoe UI";

        if !root.has-wallpaper: Rectangle {
            background: @radial-gradient(circle, #41566a 0%, #263340 55%, #151b22 100%);
        }
        if root.has-wallpaper: Image {
            width: parent.width;
            height: parent.height;
            source: root.wallpaper;
            image-fit: fill;
        }

        taskbar := Rectangle {
            y: parent.height - self.height;
            height: 48px;
            background: #1c1c1cf2;
            Rectangle {
                y: 0;
                height: 1px;
                background: #ffffff1a;
            }
            HorizontalLayout {
                alignment: end;
                padding-right: 12px;
                TaskbarIcon { icon: @image-url("../art/chevron-up.svg"); }
                Rectangle { width: 4px; }
                // Make Your Choice, just clicked.
                tray-icon := Rectangle {
                    width: 32px;
                    Rectangle {
                        width: 32px;
                        height: 40px;
                        border-radius: 4px;
                        background: #ffffff17;
                        border-width: 1px;
                        border-color: #ffffff12;
                    }
                    Image {
                        width: 16px;
                        height: 16px;
                        source: root.logo;
                    }
                }
                Rectangle { width: 6px; }
                TaskbarIcon { icon: @image-url("../art/wifi.svg"); }
                TaskbarIcon { icon: @image-url("../art/speaker.svg"); }
                Rectangle { width: 10px; }
                VerticalLayout {
                    alignment: center;
                    Text {
                        text: root.time;
                        font-size: 12px;
                        color: #ffffff;
                        horizontal-alignment: right;
                    }
                    Text {
                        text: root.date;
                        font-size: 12px;
                        color: #ffffff;
                        horizontal-alignment: right;
                    }
                }
                Rectangle { width: 6px; }
                TaskbarIcon { icon: @image-url("../../assets/icons/fluent/ic_fluent_alert_20_regular.svg"); }
            }
        }

        // The app centers the flyout on the pointer, 12px above the taskbar. Windows rounds its
        // corners, and gives it an edge and a shadow.
        Rectangle {
            width: 296px;
            height: root.flyout-height;
            x: tray-icon.absolute-position.x + tray-icon.width / 2 - self.width / 2;
            y: taskbar.y - self.height - 12px;
            border-radius: 8px;
            background: #2c2c2c;
            drop-shadow-blur: 24px;
            drop-shadow-offset-y: 8px;
            drop-shadow-color: #00000080;
            Rectangle {
                border-radius: parent.border-radius;
                clip: true;
                Image {
                    width: parent.width;
                    height: parent.height;
                    source: root.flyout;
                    image-fit: fill;
                }
            }
            Rectangle {
                border-radius: parent.border-radius;
                border-width: 1px;
                border-color: #ffffff24;
            }
        }
    }
}

/// The flyout this picture shows, in the output folder.
pub const FLYOUT: &str = "tray-flyout.png";

/// The flyout's height in WinUI.
pub const FLYOUT_HEIGHT: f32 = 194.0;

/// Draws the picture into `file` from [`FLYOUT`] in `out`, with `wallpaper` if given, else a plain
/// dark gradient.
pub fn render(out: &Path, wallpaper: Option<&Path>, file: &Path) {
    let px = |logical: f32| (logical * crate::SCALE).round() as u32;
    let desktop = Desktop::new().expect("desktop");
    let window = crate::platform().windows.borrow().last().cloned().expect("adapter");
    window.set_size(slint::PhysicalSize::new(px(559.0), px(416.0)));
    desktop.set_flyout(scaled(&open(&out.join(FLYOUT)), px(296.0), px(FLYOUT_HEIGHT)));
    desktop.set_flyout_height(FLYOUT_HEIGHT);
    let logo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/logo.png");
    desktop.set_logo(scaled(&open(&logo), px(16.0), px(16.0)));
    let now = crate::shot_now();
    desktop.set_time(now.format("%-I:%M %p").to_string().into());
    desktop.set_date(now.format("%-m/%-d/%Y").to_string().into());
    if let Some(path) = wallpaper {
        // It fills the whole screen (Full HD at 150%), and the picture shows that screen's corner.
        let (screen_w, screen_h) = (px(1280.0), px(720.0));
        let (w, h) = (px(559.0), px(416.0));
        let screen = filled(&open(path), screen_w, screen_h);
        let corner = image::imageops::crop_imm(&screen, screen_w - w, screen_h - h, w, h).to_image();
        desktop.set_wallpaper(to_slint(&corner));
        desktop.set_has_wallpaper(true);
    }
    desktop.show().expect("show");
    crate::snapshot(&window, file);
    let _ = desktop.hide();
}
