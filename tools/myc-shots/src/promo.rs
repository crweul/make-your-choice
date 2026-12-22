//! The README's art: the promo image (the app's name, what it does, a "Get it on GitHub" badge,
//! and the Servers view, on a background image, in a card with rounded corners) and a download
//! button for each package.
//!
//! The promo is drawn from a screenshot this tool just made, so it shows the app as it is now.

use std::path::Path;

use slint::{ComponentHandle, Image, Rgba8Pixel, SharedPixelBuffer};

slint::slint! {
    #[edition = "1.19"]
    import "../../assets/fonts/ZurichSans-Variable.ttf";

    // A download button in the platform's own color, with its logo: 0 Windows, 1 AppImage, 2 Debian,
    // 3 Arch Linux.
    export component DownloadButton inherits Window {
        in property <int> platform;
        in property <string> overline;
        in property <string> label;
        property <color> top: platform == 0 ? #1f8ae0 : platform == 1 ? #ffd43b : platform == 2 ? #e01e63 : #1a96d4;
        property <color> bottom: platform == 0 ? #0067b8 : platform == 1 ? #f5b800 : platform == 2 ? #c2084b : #0e72a6;
        property <color> edge: platform == 0 ? #005a9e : platform == 1 ? #cf9a00 : platform == 2 ? #a0063d : #0c5e8b;
        property <color> ink: platform == 1 ? #1d1803 : #ffffff;
        width: 232px;
        height: 60px;
        background: transparent;
        default-font-family: "Zürich Sans";
        Rectangle {
            x: 1px;
            y: 1px;
            width: parent.width - 2px;
            height: parent.height - 4px;
            border-radius: 10px;
            background: @linear-gradient(180deg, root.top 0%, root.bottom 100%);
            border-width: 1px;
            border-color: root.edge;
            drop-shadow-offset-y: 1.5px;
            drop-shadow-blur: 2px;
            drop-shadow-color: #00000040;
            Rectangle {
                x: 1px;
                y: 1px;
                width: parent.width - 2px;
                height: parent.height - 2px;
                border-radius: 9px;
                border-width: 1px;
                border-color: @linear-gradient(180deg, #ffffff4d 0%, transparent 30%);
            }
            HorizontalLayout {
                padding-left: 16px;
                padding-right: 16px;
                spacing: 12px;
                alignment: start;
                VerticalLayout {
                    alignment: center;
                    Image {
                        width: 26px;
                        height: 26px;
                        source: root.platform == 0 ? @image-url("../art/windows.svg")
                            : root.platform == 1 ? @image-url("../art/appimage.svg")
                            : root.platform == 2 ? @image-url("../art/debian.svg")
                            : @image-url("../art/archlinux.svg");
                        colorize: root.ink;
                    }
                }
                VerticalLayout {
                    alignment: center;
                    spacing: -1px;
                    Text {
                        text: root.overline;
                        font-size: 10.5px;
                        font-weight: 600;
                        letter-spacing: 0.6px;
                        color: root.ink.transparentize(20%);
                    }
                    Text {
                        text: root.label;
                        font-size: 22px;
                        font-weight: 750;
                        color: root.ink;
                    }
                }
            }
        }
    }

    // A feature in a few words, with its icon.
    component Chip inherits Rectangle {
        in property <image> icon;
        in property <string> text;
        height: 34px;
        border-radius: 8px;
        background: #ffffff14;
        border-width: 1px;
        border-color: #ffffff2b;
        HorizontalLayout {
            padding-left: 11px;
            padding-right: 13px;
            spacing: 8px;
            VerticalLayout {
                alignment: center;
                Image {
                    width: 16px;
                    height: 16px;
                    source: root.icon;
                    colorize: #ffffffe0;
                }
            }
            Text {
                text: root.text;
                font-size: 15px;
                font-weight: 550;
                color: #ffffffe0;
                vertical-alignment: center;
            }
        }
    }

    // Sizes match the images the code scales for them (half their pixels), so nothing is
    // resampled here.
    export component Promo inherits Window {
        in property <image> backdrop;
        in property <bool> has-backdrop;
        in property <image> app;
        width: 1000px;
        height: 562.5px;
        background: transparent;
        default-font-family: "Zürich Sans";

        Rectangle {
            border-radius: 20px;
            clip: true;
            background: #0d1116;

            if !root.has-backdrop: Rectangle {
                background: @radial-gradient(circle, #2b3642 0%, #151b22 55%, #0c0e12 100%);
            }
            if root.has-backdrop: Image {
                width: parent.width;
                height: parent.height;
                source: root.backdrop;
                image-fit: fill;
            }
            // The forest, darkened as much as the old promo art did.
            Rectangle {
                background: #000000a7;
            }
            // A little darker still behind the text, and a purple glow behind the window.
            Rectangle {
                background: @linear-gradient(90deg, #00000059 0%, #00000000 55%);
            }
            Rectangle {
                x: 400px;
                y: -40px;
                width: 680px;
                height: 640px;
                background: @radial-gradient(circle, #7a60a140 0%, #7a60a117 40%, #7a60a100 70%);
            }

            // The name, what it does and what it has at the top, and where to get it at the bottom,
            // as far from those edges as from the left one. The title moves up by its line's space
            // above the capitals.
            VerticalLayout {
                x: 52px;
                y: 34px;
                width: app-card.x - self.x - 20px;
                height: parent.height - self.y - 52px;
                alignment: space-between;
                VerticalLayout {
                    spacing: 28px;
                    VerticalLayout {
                        spacing: -5px;
                        VerticalLayout {
                            spacing: -14px;
                            Text {
                                text: "Make Your";
                                font-size: 70px;
                                font-weight: 800;
                                letter-spacing: -1.6px;
                                color: #ffffff;
                            }
                            Text {
                                text: "Choice";
                                font-size: 70px;
                                font-weight: 800;
                                letter-spacing: -1.6px;
                                color: #ffffff;
                            }
                        }
                        Text {
                            text: "Pick the Dead by Daylight server regions you want to play on.";
                            font-size: 21px;
                            font-weight: 450;
                            color: #ffffffbd;
                            wrap: word-wrap;
                        }
                    }
                    VerticalLayout {
                        spacing: 10px;
                        HorizontalLayout {
                            alignment: start;
                            spacing: 10px;
                            Chip { icon: @image-url("../../assets/icons/fluent/ic_fluent_server_multiple_20_regular.svg"); text: "Region selection"; }
                            Chip { icon: @image-url("../art/clock.svg"); text: "Queue times"; }
                        }
                        HorizontalLayout {
                            alignment: start;
                            spacing: 10px;
                            Chip { icon: @image-url("../../assets/icons/fluent/ic_fluent_history_16_regular.svg"); text: "Match history"; }
                            Chip { icon: @image-url("../../assets/icons/fluent/ic_fluent_image_16_regular.svg"); text: "Splash art"; }
                        }
                    }
                }
                HorizontalLayout {
                    alignment: start;
                    // Get it on GitHub
                    Rectangle {
                        width: 186px;
                        height: 56px;
                        border-radius: 10px;
                        background: #000000e0;
                        border-width: 1.5px;
                        border-color: #ffffffd6;
                        HorizontalLayout {
                            padding-left: 14px;
                            padding-right: 14px;
                            spacing: 11px;
                            alignment: start;
                            VerticalLayout {
                                alignment: center;
                                Image {
                                    width: 32px;
                                    height: 32px;
                                    source: @image-url("../../assets/icons/github.svg");
                                    colorize: #ffffff;
                                }
                            }
                            VerticalLayout {
                                alignment: center;
                                spacing: -2px;
                                Text {
                                    text: "GET IT ON";
                                    font-size: 11px;
                                    font-weight: 550;
                                    letter-spacing: 0.6px;
                                    color: #ffffff;
                                }
                                Text {
                                    text: "GitHub";
                                    font-size: 29px;
                                    font-weight: 750;
                                    color: #ffffff;
                                }
                            }
                        }
                    }
                }
            }

            // The Servers view, in the window's own shape (860 × 640).
            app-card := Rectangle {
                x: 422.5px;
                y: 81.25px;
                width: 537.5px;
                height: 400px;
                border-radius: 8px;
                drop-shadow-blur: 44px;
                drop-shadow-color: #000000c4;
                drop-shadow-offset-y: 14px;
                background: #121214;
                Rectangle {
                    border-radius: parent.border-radius;
                    clip: true;
                    Image {
                        width: parent.width;
                        height: parent.height;
                        source: root.app;
                        image-fit: fill;
                    }
                }
                Rectangle {
                    border-radius: parent.border-radius;
                    border-width: 1px;
                    border-color: #ffffff2e;
                }
            }
        }
    }
}

pub fn open(path: &Path) -> image::RgbaImage {
    image::open(path).unwrap_or_else(|e| panic!("open {}: {e}", path.display())).into_rgba8()
}

/// `img` scaled to fill exactly `w` × `h` pixels (cropped evenly where the shapes differ), with a
/// high-quality filter: Slint's own scaling is rough.
pub fn scaled(img: &image::RgbaImage, w: u32, h: u32) -> Image {
    to_slint(&filled(img, w, h))
}

/// [`scaled`], before it becomes an image for Slint.
pub fn filled(img: &image::RgbaImage, w: u32, h: u32) -> image::RgbaImage {
    use image::imageops::{self, FilterType};
    let k = (f64::from(w) / f64::from(img.width())).max(f64::from(h) / f64::from(img.height()));
    let (sw, sh) = ((f64::from(img.width()) * k).round() as u32, (f64::from(img.height()) * k).round() as u32);
    let big = imageops::resize(img, sw.max(w), sh.max(h), FilterType::Lanczos3);
    imageops::crop_imm(&big, (big.width() - w) / 2, (big.height() - h) / 2, w, h).to_image()
}

pub fn to_slint(img: &image::RgbaImage) -> Image {
    Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(img.as_raw(), img.width(), img.height()))
}

/// Draws a download button for each package into `out/download-*.png`.
pub fn buttons(out: &Path) {
    let button = DownloadButton::new().expect("button");
    let window = crate::platform().windows.borrow().last().cloned().expect("adapter");
    window.set_size(slint::PhysicalSize::new((232.0 * crate::SCALE) as u32, (60.0 * crate::SCALE) as u32));
    button.show().expect("show");
    for (platform, (file, overline, label)) in (0..).zip([
        ("download-windows", "DOWNLOAD FOR WINDOWS", "Installer"),
        ("download-appimage", "DOWNLOAD FOR LINUX", "AppImage"),
        ("download-deb", "DOWNLOAD FOR LINUX", ".deb package"),
        ("download-aur", "DOWNLOAD FOR ARCH LINUX", "AUR package"),
    ]) {
        button.set_platform(platform);
        button.set_overline(overline.into());
        button.set_label(label.into());
        crate::snapshot(&window, &out.join(format!("{file}.png")));
    }
    let _ = button.hide();
}

/// The Servers view the promo shows, in the output folder.
pub const APP: &str = "promo-app.png";

/// Draws the promo art into `out/promo.png` from [`APP`], on `backdrop` if given, else on a plain
/// dark gradient.
pub fn render(out: &Path, backdrop: Option<&Path>) {
    let px = |logical: f32| (logical * crate::SCALE).round() as u32;
    let promo = Promo::new().expect("promo");
    let window = crate::platform().windows.borrow().last().cloned().expect("adapter");
    window.set_size(slint::PhysicalSize::new(px(1000.0), px(562.5)));
    promo.set_app(scaled(&open(&out.join(APP)), px(537.5), px(400.0)));
    if let Some(path) = backdrop {
        promo.set_backdrop(scaled(&open(path), px(1000.0), px(562.5)));
        promo.set_has_backdrop(true);
    }
    promo.show().expect("show");
    crate::snapshot(&window, &out.join("promo.png"));
    let _ = promo.hide();
}
