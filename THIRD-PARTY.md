# Third-party software

Make Your Choice is licensed under the GNU GPL v3 (see [LICENSE](LICENSE)). It is built with the
projects below. Each keeps its own license; the full texts come with their sources.

## Bundled assets

| Asset | License | Source |
| --- | --- | --- |
| Zürich Sans font | SIL Open Font License 1.1 ([text](assets/fonts/OFL.txt)) | https://github.com/crweul/zurich-sans |
| Noto Sans SC font, for Chinese (reduced to the common characters) | SIL Open Font License 1.1 ([text](assets/fonts/NotoSansSC-OFL.txt)) | https://github.com/notofonts/noto-cjk |
| Noto Sans JP font, for Japanese (reduced to the common characters) | SIL Open Font License 1.1 ([text](assets/fonts/NotoSansJP-OFL.txt)) | https://github.com/notofonts/noto-cjk |
| Twemoji flags, by Twitter and the Twemoji contributors (recolored, corners rounded) | CC BY 4.0 ([text](assets/flags/LICENSE)) | https://github.com/jdecked/twemoji |
| Adwaita icons, by the GNOME Project | GNU LGPL v3 or CC BY-SA 3.0 ([text](assets/icons/LICENSE)) | https://gitlab.gnome.org/GNOME/adwaita-icon-theme |
| Fluent UI System Icons, by Microsoft | MIT ([text](assets/icons/fluent/LICENSE)) | https://github.com/microsoft/fluentui-system-icons |
| GitHub and Ko-fi marks | Trademarks of their owners, used only to link to those sites | |

## Libraries

| Library | License |
| --- | --- |
| [Slint](https://slint.dev) | GPL-3.0 (used under the GPL) |
| [Skia](https://skia.org) via skia-safe | BSD-3-Clause / MIT |
| [winit](https://github.com/rust-windowing/winit) | Apache-2.0 |
| [rustls](https://github.com/rustls/rustls) | Apache-2.0 / MIT / ISC |
| [ring](https://github.com/briansmith/ring) | Apache-2.0 / ISC |
| [webpki-roots](https://github.com/rustls/webpki-roots) | CDLA-Permissive-2.0 |
| [ureq](https://github.com/algesten/ureq) | MIT / Apache-2.0 |
| [serde](https://serde.rs), serde_json, [toml](https://github.com/toml-rs/toml) | MIT / Apache-2.0 |
| [image](https://github.com/image-rs/image) | MIT / Apache-2.0 |
| [rfd](https://github.com/PolyMeilex/rfd) | MIT |
| [socket2](https://github.com/rust-lang/socket2) | MIT / Apache-2.0 |
| [windows-rs](https://github.com/microsoft/windows-rs) | MIT / Apache-2.0 |
| [notify-rust](https://github.com/hoodie/notify-rust) (Linux) | MIT / Apache-2.0 |
| semver, sha2, thiserror, log, sys-locale, open | MIT / Apache-2.0 |

The complete list of crates, including indirect ones, is in `Cargo.lock`; tools such as
`cargo-license` print the license of each.
