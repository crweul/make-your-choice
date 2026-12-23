<p align="center">
  <a href="https://github.com/crweul/make-your-choice/releases"><img src="https://img.shields.io/github/downloads/crweul/make-your-choice/total?style=for-the-badge&color=7a60a1&logo=github&logoColor=f5f5f5&label=downloads" alt="Downloads"></a>
  <a href="https://github.com/crweul/make-your-choice/releases/latest"><img src="https://img.shields.io/github/v/release/crweul/make-your-choice?style=for-the-badge&color=7a60a1&label=latest" alt="Latest release"></a>
  <a href="https://github.com/crweul/make-your-choice/stargazers"><img src="https://img.shields.io/github/stars/crweul/make-your-choice?style=for-the-badge&color=e3b341&label=stars" alt="Stars"></a>
  <a href="https://github.com/crweul/make-your-choice/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/crweul/make-your-choice/ci.yml?style=for-the-badge&logo=githubactions&logoColor=f5f5f5&label=build" alt="Build status"></a>
  <a href="LICENSE"><img src="https://img.shields.io/github/license/crweul/make-your-choice?style=for-the-badge&color=4c5563" alt="License: GPL-3.0"></a>
  <a href="https://discord.gg/mH7vgCEFWq"><img src="https://img.shields.io/discord/1173896039401521245?style=for-the-badge&color=5865f2&logo=discord&logoColor=f5f5f5&label=discord" alt="Discord"></a>
  <a href="https://ko-fi.com/kaii"><img src="https://img.shields.io/badge/support_me_on_ko--fi-F16061?style=for-the-badge&logo=kofi&logoColor=f5f5f5" alt="Support me on Ko-fi"></a>
</p>

<p align="center">
  <img src="assets/readme/promo.png" alt="Make Your Choice: the Servers view, with London and Frankfurt am Main picked" width="880">
</p>

Make Your Choice lets you pick the Dead by Daylight server regions you want to play on. Tick the regions you want, click **Apply & Enable**, and matchmaking only puts you on those. It also shows each region's ping and status, the queue times on the server you're connected to, and a history of the matches you played.

<p align="center">
  <a href="https://github.com/crweul/make-your-choice/releases/latest/download/MakeYourChoice-Windows-x64-Setup.exe"><img src="assets/readme/download-windows.png" alt="Download for Windows: Installer" width="200"></a>
  <a href="https://github.com/crweul/make-your-choice/releases/latest/download/MakeYourChoice-Linux-x86_64.AppImage"><img src="assets/readme/download-appimage.png" alt="Download for Linux: AppImage" width="200"></a>
  <a href="https://github.com/crweul/make-your-choice/releases/latest/download/MakeYourChoice-Linux-amd64.deb"><img src="assets/readme/download-deb.png" alt="Download for Linux: .deb package" width="200"></a>
  <a href="https://aur.archlinux.org/packages/make-your-choice"><img src="assets/readme/download-aur.png" alt="Download for Arch Linux: AUR package" width="200"></a>
</p>

<p align="center">
  Windows 10 and 11 (64-bit) · Linux (x86-64) · <a href="https://github.com/crweul/make-your-choice/releases">All releases</a>
</p>

> [!IMPORTANT]
> Make Your Choice doesn't work reliably with a VPN, or with other tools or services that change your network.

## Contents

- [Features](#features)
- [Screenshots](#screenshots)
- [Installation](#installation)
  - [Windows](#windows)
  - [Linux](#linux)
- [Updating](#updating)
- [Uninstalling](#uninstalling)
- [FAQ](#faq)
- [Building from source](#building-from-source)
- [Star history](#star-history)
- [Contributing](#contributing)
- [License and credits](#license-and-credits)

## Features

- **Region selection.** Pick one or more regions in Europe, the Americas, Asia and Oceania. The game uses the one with the lowest latency.
- **Enforced mode.** Also adds firewall rules so the game can't fall back to a region you didn't pick. It's on by default.
- **Ping and status.** Every region shows its ping and whether it's online. You can get a notification when a region you picked comes back online.
- **Queue times.** The region you're connected to shows the current killer and survivor queue times.
- **Match history.** Your current match and your last 65 matches, each with its region, its duration and whether it was in your regions. It's kept on your PC only.
- **Splash art.** Choose the splash art Easy Anti-Cheat shows while the game starts, from official art of past chapters or your own images.
- **Skip the launch trailer.** Skips the chapter trailer when the game starts.
- **Persists through game updates.** When a game update resets your splash art or brings the launch trailer back, Make Your Choice puts your choice back.
- **News.** The sidebar shows Dead by Daylight's latest announcements from Steam. You can turn it off.
- **Tray menu.** Check your status, open the app or disable the region lock from the tray.
- **Updates itself.** New versions download in the background and install the next time the app starts.
- **Two designs.** WinUI, the look of Windows 11, or Adwaita, the look of GNOME. The app picks the one that fits your system, and you can switch.
- **Light and dark theme**, your system's accent color, and 18 languages: American and British English, German, French, Spanish (Latin America and Spain), Italian, Portuguese (Portugal and Brazil), Dutch, Flemish, Luxembourgish, Polish, Russian, Ukrainian, Bulgarian, Japanese and Simplified Chinese.

## Screenshots

<table>
  <tr>
    <td width="50%"><img src="assets/readme/screenshots/servers.png" alt="The Servers view"><br><b>Servers.</b> Pick your regions and see each one's ping and status.</td>
    <td width="50%"><img src="assets/readme/screenshots/status.png" alt="The status menu"><br><b>Status.</b> Which regions are allowed, and the match you're in.</td>
  </tr>
  <tr>
    <td width="50%"><img src="assets/readme/screenshots/matches.png" alt="The Matches view"><br><b>Matches.</b> Your current match and your match history.</td>
    <td width="50%"><img src="assets/readme/screenshots/splash-art.png" alt="The Splash art view"><br><b>Splash art.</b> Official splash art from past chapters, or your own images.</td>
  </tr>
  <tr>
    <td width="50%"><img src="assets/readme/screenshots/misc.png" alt="The Misc view"><br><b>Misc.</b> Skip the launch trailer, and open or reset the hosts file.</td>
    <td width="50%"><img src="assets/readme/screenshots/options.png" alt="The Settings view"><br><b>Settings.</b> Enforced mode, theme, design language, accent color, language and startup.</td>
  </tr>
  <tr>
    <td width="50%"><img src="assets/readme/screenshots/tray.png" alt="The tray menu"><br><b>Tray menu.</b> Your status and the region you're on, one click away.</td>
    <td width="50%"><img src="assets/readme/screenshots/servers-light.png" alt="The Servers view in the light theme"><br><b>Light theme.</b> Follows your system, or pick one yourself.</td>
  </tr>
</table>

## Installation

### Windows

Download the [installer](https://github.com/crweul/make-your-choice/releases/latest/download/MakeYourChoice-Windows-x64-Setup.exe) and run it. It installs Make Your Choice for all users and adds it to the Start menu.

Make Your Choice changes the hosts file and firewall rules, so Windows asks for administrator rights when it starts. The app isn't code-signed (signing costs money every year, and the app is free), so SmartScreen may warn about an unknown publisher. Click **More info**, then **Run anyway**.

### Linux

There are three packages. All of them run as your normal user. When you apply or disable your regions, your system asks for your password (through polkit), and only that step runs as root.

**Debian, Ubuntu, Linux Mint, Pop!_OS and other apt-based systems:** download the [.deb package](https://github.com/crweul/make-your-choice/releases/latest/download/MakeYourChoice-Linux-amd64.deb) and install it. It adds Make Your Choice to your app menu.

```sh
sudo apt install ./MakeYourChoice-Linux-amd64.deb
```

**Arch Linux, Manjaro, CachyOS and other Arch-based systems:** install the [make-your-choice](https://aur.archlinux.org/packages/make-your-choice) package from the AUR. It builds Make Your Choice from source and adds it to your app menu. With an AUR helper such as yay:

```sh
yay -S make-your-choice
```

Or without one:

```sh
git clone https://aur.archlinux.org/make-your-choice.git
cd make-your-choice
makepkg -si
```

For Enforced mode, install `nftables` as well.

**Any other distribution:** download the [AppImage](https://github.com/crweul/make-your-choice/releases/latest/download/MakeYourChoice-Linux-x86_64.AppImage), make it executable and run it.

```sh
chmod +x MakeYourChoice-Linux-x86_64.AppImage
./MakeYourChoice-Linux-x86_64.AppImage
```

On Linux, Enforced mode uses nftables. Its rules cover every app, but only the game's ports (UDP 7770–7820), and they're cleared when you restart your computer, so open Make Your Choice and apply again after a restart. Showing the server of your current match needs the `CAP_NET_RAW` capability. Everything else works without it.

Every download has a `.sha256` file next to it on the [releases page](https://github.com/crweul/make-your-choice/releases/latest), if you want to check it.

## Updating

You only download Make Your Choice once. It checks for new versions, downloads them in the background and installs them the next time it starts. A banner tells you when one is ready, and **Restart now** installs it right away. The installer, the .deb package and the AppImage all update themselves. The AUR package updates with the rest of your system, through your AUR helper or `makepkg`.

Coming from version 2? Version 3 takes over from it and keeps your regions and settings.

## Uninstalling

- **Windows:** uninstall Make Your Choice in Settings → Apps. It turns the region lock off first, so the game is never left blocked.
- **.deb package:** run `sudo apt remove make-your-choice`. It turns the region lock off first, so the game is never left blocked.
- **AUR package:** run `sudo pacman -R make-your-choice`. It turns the region lock off first, so the game is never left blocked.
- **AppImage:** click **Disable** in the app, then delete the file.

## FAQ

<details>
  <summary><b>What does Make Your Choice change on my computer?</b></summary>
  <br>
  It adds entries to your hosts file that block the game's servers in the regions you didn't pick. With Enforced mode on, it also adds firewall rules for those regions. It doesn't read or change the game's memory or its network traffic. The splash art and launch trailer options only replace the splash art image and the trailer video in the game folder.
  <br><br>
</details>

<details>
  <summary><b>Does Make Your Choice need to stay open?</b></summary>
  <br>
  No. Your regions stay in effect after you close it. Queue times, match history, notifications and putting back your splash art after game updates only work while it's running, so you can keep it in the tray.
  <br><br>
</details>

<details>
  <summary><b>Does it work with a VPN?</b></summary>
  <br>
  Mostly not. A VPN changes how your connection reaches the game's servers, so the region you pick may not be the one you get. If you live in a country where you need a VPN to get online, Make Your Choice may not work for you.
  <br><br>
</details>

<details>
  <summary><b>Why does it need administrator rights, or my password?</b></summary>
  <br>
  The hosts file and the firewall are system settings, so only an administrator (on Linux, root) can change them. On Linux, only the step that changes them asks for your password. The rest of the app runs as your normal user.
  <br><br>
</details>

<details>
  <summary><b>How do I go back to normal?</b></summary>
  <br>
  Click <b>Disable</b> on the Servers view, or in the tray menu. The game can then choose any region again. If your hosts file is broken for some other reason, <b>Misc → Reset hosts file</b> restores the system default.
  <br><br>
</details>

<details>
  <summary><b>What is Enforced mode?</b></summary>
  <br>
  The hosts file alone steers matchmaking, but the game can sometimes still fall back to another region. Enforced mode also adds firewall rules so the game can't fall back to a region you didn't pick. It's on by default, and you can turn it off in Settings, or in Preferences if you use the Adwaita design.
  <br><br>
</details>

<details>
  <summary><b>How does it know which server I'm on?</b></summary>
  <br>
  It looks at which game server your PC is exchanging packets with, and finds that server's region. It only reads packet headers. It sends nothing, and the game's traffic isn't touched. Region status and queue times come from <a href="https://deadbyqueue.com">Dead by Queue</a>.
  <br><br>
</details>

<details>
  <summary><b>Does it work on Steam Deck?</b></summary>
  <br>
  The AppImage should work in desktop mode, but it hasn't been tested on a Steam Deck yet. If you try it, let me know on <a href="https://discord.gg/mH7vgCEFWq">Discord</a> or in an <a href="https://github.com/crweul/make-your-choice/issues">issue</a>.
  <br><br>
</details>

<details>
  <summary><b>Where are my settings and match history stored?</b></summary>
  <br>
  On Windows, settings are in <code>%APPDATA%\MakeYourChoice</code>, and match history, splash art and logs are in <code>%LOCALAPPDATA%\MakeYourChoice</code>. On Linux, they're in the <code>make-your-choice</code> folders inside <code>~/.config</code>, <code>~/.local/share</code>, <code>~/.cache</code> and <code>~/.local/state</code>. Nothing is uploaded.
  <br><br>
</details>

<details>
  <summary><b>Where does the official splash art come from?</b></summary>
  <br>
  From <a href="https://github.com/crweul/dbd-splash">crweul/dbd-splash</a>, which collects the splash art of Dead by Daylight's chapters. New art downloads by itself. You can also add your own images in the Custom tab.
  <br><br>
</details>

## Building from source

You need [Rust](https://rustup.rs) 1.88 or newer. On Windows, also the Visual Studio C++ build tools. On Linux, the development packages for fontconfig, freetype, xkbcommon, Wayland, X11 and D-Bus (see [`ci.yml`](.github/workflows/ci.yml) for the exact list).

```sh
cargo build --release
cargo test --workspace
```

The app is `target/release/make-your-choice`. To build the Windows installer, install [Inno Setup 7](https://jrsoftware.org/isinfo.php) and run `iscc packaging\windows\make-your-choice.iss` after the release build. It lands in `dist\`. The version comes from `Cargo.toml`, the only place it's set.

The code is split into three crates:

| Crate | What it does |
| --- | --- |
| `crates/myc-core` | Regions, the hosts block, firewall plans, latency, the Dead by Queue and GitHub APIs, settings and translations. No system changes, fully tested. |
| `crates/myc-platform` | Everything that touches the system: the hosts file, Windows Firewall or nftables, autostart, notifications, match detection. |
| `crates/myc-app` | The window and tray (built with [Slint](https://slint.dev)) and the logic that connects them. |

Translations live in `lang/`, the region list in `data/regions.toml`. `cargo run -p myc-shots -- <folder>` draws every view into PNG files without opening a window. The screenshots here are made that way.

## Star history

If Make Your Choice helps you, give it a star. It helps other players find it.

<a href="https://github.com/crweul/make-your-choice/stargazers">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://crweul.github.io/make-your-choice/stars-dark.svg">
    <img src="https://crweul.github.io/make-your-choice/stars-light.svg" alt="Make Your Choice's stars over time" width="800">
  </picture>
</a>

## Contributing

Bug reports and ideas are welcome in the [issues](https://github.com/crweul/make-your-choice/issues). Before you open a pull request, read [CONTRIBUTING.md](CONTRIBUTING.md) and name your branch `{type}/{name}`, for example `fix/scroll-view-twitching` ([list of types](CONTRIBUTING.md#branch-names)). To report a security problem privately, see [SECURITY.md](SECURITY.md).

## License and credits

Make Your Choice is free software under the [GNU GPL 3.0](LICENSE). It's made by [Kaii](https://github.com/crweul) and [its contributors](https://github.com/crweul/make-your-choice/graphs/contributors), and built with:

- [Slint](https://slint.dev) for the interface
- [Zürich Sans](https://github.com/crweul/zurich-sans), the font
- [Noto Sans SC and Noto Sans JP](https://github.com/notofonts/noto-cjk), the fonts for Chinese and Japanese
- [Adwaita](https://gitlab.gnome.org/GNOME/adwaita-icon-theme) icons, by the GNOME Project
- [Fluent UI System Icons](https://github.com/microsoft/fluentui-system-icons), by Microsoft
- [Twemoji](https://github.com/jdecked/twemoji) flags, by Twitter and the Twemoji contributors
- [Dead by Queue](https://deadbyqueue.com) for region status and queue times

The full list, with licenses, is in [THIRD-PARTY.md](THIRD-PARTY.md).

Not affiliated with or endorsed by Behaviour Interactive. Dead by Daylight is a trademark of Behaviour Interactive.
