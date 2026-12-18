> [!NOTE]
> This repository was previously hosted on Codeberg and has been moved to GitHub on December 17, 2025.  
> You are currently on the new repository, no action is required.  
> ↳ [Visit the old repository](https://codeberg.org/ky/make-your-choice).

> [!IMPORTANT]
> Make Your Choice does <u>**NOT**</u> work reliably with an active VPN connection, or any other tools / services that may be altering the network.

[![GitHub Downloads](https://img.shields.io/github/downloads/crweul/make-your-choice/total?style=for-the-badge&color=6e5494&logo=github&logoColor=f5f5f5&label=downloads+(precompiled))](https://github.com/crweul/make-your-choice/releases)
[![Codeberg Downloads](https://img.shields.io/badge/dynamic/json?style=for-the-badge&logo=codeberg&logoColor=f5f5f5&label=downloads+(1.0.0+RC)&query=$.assets[0].download_count&url=https://codeberg.org/api/v1/repos/ky/make-your-choice/releases/tags/1.0.0-RC)](https://codeberg.org/ky/make-your-choice/releases/tag/1.0.0-RC)
[![Build Status](https://img.shields.io/github/actions/workflow/status/crweul/make-your-choice/build.yml?style=for-the-badge&logo=data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAACAAAAAgCAYAAABzenr0AAAD20lEQVRYR7WXaYiOURTHvfliGJNCmpAlNdb4YAljkiyNpUHJ+oFIItuIL8QYDI1dGSkU2Uuyjd1EBllTCmMb0hAzaYw1H16//3TvdOf1vu/zPK+ZU6fnLv9zzv+5z3PPPTfUwKeEw+FGQMeg49HOaAuj8lBu9CnPE+i5UCj0y4/rkBeIwK3ArEWnokleeDP/g+cBdCVEPseziUuA4LkYL0X19omIiKyHhF4gqkQlQODmoM+g/SOsntA/hV5F36MfzHwqzzboMDQL7RphV0R/HEQqI1n8Q4DgXQCdR9s54Ae0F+Dglp9lwMdgcDvQHg7+Be2h+Hjn+qhFAEO9xR20tQOah1GBn8CRGPwtZmxLBIl++Ptix2oIAE5h8KbDWss7BrDePmHB7yCMT6L6rJLb6BC7S1wCO5mYa0C/eQ4A9DDhyI4hJDLoXkMbmuHV+M5Ru5oAgI48Xjk20wHsr4vg1gcxltDeZPrfeHYgRrklcJiByWaymIn0ugzukFCiUhKTbCVOdghmTel8dQKmM1EciwD4bOaOgikLShJbZVFlSkkFPlqIwCQ6R8zgYwZ7xXMMPsz8dzQP3Qj+j18imGrFP6FK45IMEThEY4oZyMXhKh8ELOQ1DeWHcwFI7AE70+DzReAend5mYKBXsjErEBnvAgPKFyIUV7CfAOC4ARWKQCkdm/Xa4+RtgBVwofoU21BtMX2iqEI8feJHZvKJCAjc2AwkeR2jMVbADabTb2yslcS+GfM2E1aKgHaAdoIkOR57AXwS0METdSdhn4ybKhOvSgR0SHQyA2kYlvzHJ9iObY7HJ1AeUD6QlIjADRrK15LhGF9OgMBFbOZjq5eJK8TLBFBoQEUisJvObDOgfb0sAAEdrQp82iuwnSeejun5pl8gAqrzrIMSnKX5IGAT0WbwOrh8C/GUQVXASDJFQOVWBWp3go5KVTBRBbzO+GMJpuJR2J41jqvwkWIPo30MzjAT95no4/uVAgAhr5KumzHZRZy5loASUanjaxaTewP49oQSfBGgrQ4wlRgf3YJEWWyhAdR3QZJH8OWK5RJQglBJ1tOQqK+S7C7+B0PgZy0C6rBM+jsFUHFqZQ5gbdXAgj/dKfIdwze0++JPN6lqiVaWK1NdQts6hvdp69hVQekpBNb9QNVwdwf8nHYmPkSiRmJdTFqC0BkfuRt0imkbXUHLcPaSYDpHtHIiPAIdido/3Qa6TiMLvPfFxGWH8zX0V3i+cmyAis91BN4QC+LncqpLihxMC0BEmfKgyLvfO5q9JwFrxGo0oT0anYiqjNdFQ7WdakR7PX9GWwWr77PhL8wGiLa1JMgJAAAAEGRlQkdDNzZFNENGNTAxMTcwQTFCfZSh2AAAAABJRU5ErkJggg==)](https://github.com/crweul/make-your-choice/actions)
[![Discord](https://img.shields.io/discord/1173896039401521245?style=for-the-badge&color=5865f2&logo=discord&logoColor=f5f5f5&label=discord)](https://discord.gg/mH7vgCEFWq)
[![Ko-fi](https://img.shields.io/badge/support_me_through_ko--fi-F16061?style=for-the-badge&logo=kofi&logoColor=f5f5f5)](https://ko-fi.com/kylo)

# Make Your Choice
Make Your Choice is a server region changer for Dead by Daylight. It allows you to play on any server of choice.

<img src="https://i.imgur.com/oJetRV7.png" alt="Main">

# Table of Contents
- [Make Your Choice](#make-your-choice)
- [Installation](#installation)
  - [Windows](#windows)
  - [Linux](#linux)
  - [UAC Popup & SmartScreen Alert](#uac-popup--smartscreen-alert)
- [Screenshots](#screenshots)
- [Building from source](#building-from-source)
- [Frequently Asked Questions](#faq)

# Installation

## Windows
Download the latest `Setup.exe` from the [Releases](https://github.com/crweul/make-your-choice/releases/latest) page and run it. It installs Make Your Choice for all users and adds it to the Start menu. Windows 10 and 11 (64-bit) are supported.

After that you never have to download it again: Make Your Choice checks for updates and installs them for you from **About → Update**. Uninstalling it (Settings → Apps) turns the region lock off first, so the game is never left blocked.

## Linux
There are two downloads on the [Releases](https://github.com/crweul/make-your-choice/releases/latest) page. Both update themselves from **About → Update**, and both run as your normal user: when you apply or disable your regions, your system asks for your password (through polkit), and only that step runs as root.

**Debian, Ubuntu, Linux Mint, Pop!_OS and other apt-based systems:** install the `.deb`. It adds Make Your Choice to your app menu. Removing the package turns the region lock off first.

```sh
sudo apt install ./MakeYourChoice-*.deb
```

**Any other distribution (and Steam Deck):** use the `.AppImage`. Make it executable and run it.

```sh
chmod +x MakeYourChoice-*.AppImage
./MakeYourChoice-*.AppImage
```

On Linux, Strict mode uses nftables. Its rules cover UDP ports 7770–7820 for every app (not only the game) and are cleared when you restart your computer, so open Make Your Choice and apply again after a restart. Showing the server of your current match needs the `CAP_NET_RAW` capability; everything else works without it.

## UAC Popup & SmartScreen Alert
The application needs to be run with [administrator permissions](https://learn.microsoft.com/en-us/windows/security/application-security/application-control/user-account-control/) to ensure the hosts file can be edited. Since I don't want to pay Microsoft a fee for getting this free application signed, you will be met with a prompt to trust the unknown developer.  
<img src="https://i.imgur.com/zpMPDzM.png" alt="Main" height="350"> <img src="https://i.imgur.com/bu62CXd.png" alt="Main" height="350">

# Screenshots
<img src="https://i.imgur.com/36jV4su.png" alt="Main" height="450"> <img src="https://i.imgur.com/45Gesfc.png" alt="Main" height="450">  
*Screenshots taken on Windows 11 Pro 25H2*

# Building from source
You need [Rust](https://rustup.rs) 1.88 or newer. On Windows, also the Visual Studio C++ build tools. On Linux, the development packages for fontconfig, freetype, xkbcommon, Wayland, X11 and D-Bus (see `.github/workflows/ci.yml` for the exact list).

```sh
cargo build --release
cargo test --workspace
```

The app is `target/release/make-your-choice`. To build the Windows installer, install [Inno Setup 7](https://jrsoftware.org/isinfo.php) and run `iscc packaging\windows\make-your-choice.iss` after the release build; it lands in `dist\`. The version comes from `Cargo.toml`, the only place it is set.

The code is split into three crates:

| Crate | What it does |
| --- | --- |
| `crates/myc-core` | Regions, the hosts block, firewall plans, latency, the Dead by Queue and GitHub APIs, settings and translations. No system changes, fully tested. |
| `crates/myc-platform` | Everything that touches the system: the hosts file, Windows Firewall or nftables, autostart, notifications, match detection. |
| `crates/myc-app` | The window and tray (built with [Slint](https://slint.dev)) and the logic that connects them. |

Translations live in `lang/`, the region list in `data/regions.toml`.

# FAQ
<details>
  <summary><b>Does Make Your Choice work on Steam Deck?</b></summary>
  Make Your Choice 3.0 runs on Linux again, as an AppImage. Support for the Steam Deck (in desktop mode) is still being tested.
  <br>
</details>
<details>
  <summary><b>Does Make Your Choice need to remain open in the background for it to work?</b></summary>
  No. Once your selections are applied, MYC will remain functional even if you close the application.
  <br>
</details>
<details>
  <summary><b>Does Make Your Choice work in my region?</b></summary>
  MYC is mostly incompatible with VPNs. If you live in a country with restricted internet access and rely on a VPN to get online, the program may not function correctly.
  <br>
</details>
