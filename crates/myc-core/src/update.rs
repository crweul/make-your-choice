//! Update check against GitHub releases.
//!
//! Releases are read by the repository's numeric ID, so a renamed owner or repo can't break the
//! check. Only newer versions are offered, never a "downgrade".

pub use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::{Error, Result, net};

/// github.com/crweul/make-your-choice
pub const REPO_ID: u64 = 1_117_665_768;

#[derive(Debug, Clone)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: u64,
}

#[derive(Debug, Clone)]
pub struct Release {
    pub version: Version,
    pub tag: String,
    pub page_url: String,
    pub prerelease: bool,
    pub assets: Vec<Asset>,
}

/// Which download fits the running build.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Package {
    /// The installer (`…-Setup.exe`), which also updates an installed copy.
    WindowsSetup,
    LinuxAppImage,
    /// For installs from the .deb, updated through the privileged helper.
    LinuxDeb,
}

#[derive(Deserialize)]
struct RawRelease {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    assets: Vec<RawAsset>,
}

#[derive(Deserialize)]
struct RawAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
}

/// Parses a version from a release tag: `v3.1`, `v3.0.1` or `v3.1-beta.2`. Two numbers mean the
/// third is 0. v2 tags (`v2.9-b`) parse as older versions, so they are never offered.
pub fn parse_tag(tag: &str) -> Option<Version> {
    let tag = tag.trim().trim_start_matches(['v', 'V']);
    let (numbers, rest) = tag.split_at(tag.find(['-', '+']).unwrap_or(tag.len()));
    let full = if numbers.matches('.').count() == 1 { format!("{numbers}.0{rest}") } else { tag.to_owned() };
    Version::parse(&full).ok()
}

/// A version as people see it: two numbers (`3.0`, `3.1`), a third only when it isn't 0
/// (`3.0.1`), and any pre-release part (`3.1-beta.2`).
pub fn short(v: &Version) -> String {
    let numbers =
        if v.patch == 0 { format!("{}.{}", v.major, v.minor) } else { format!("{}.{}.{}", v.major, v.minor, v.patch) };
    if v.pre.is_empty() { numbers } else { format!("{numbers}-{}", v.pre) }
}

pub fn parse_releases(json: &str) -> Result<Vec<Release>> {
    let raw: Vec<RawRelease> = serde_json::from_str(json).map_err(|e| Error::parse("GitHub releases", e))?;
    Ok(raw
        .into_iter()
        .filter(|r| !r.draft)
        .filter_map(|r| {
            Some(Release {
                version: parse_tag(&r.tag_name)?,
                tag: r.tag_name,
                page_url: r.html_url,
                prerelease: r.prerelease,
                assets: r
                    .assets
                    .into_iter()
                    .map(|a| Asset { name: a.name, url: a.browser_download_url, size: a.size })
                    .collect(),
            })
        })
        .collect())
}

/// The newest release above `current`. Pre-releases count only for pre-release builds (Beta).
pub fn newest_update<'a>(releases: &'a [Release], current: &Version) -> Option<&'a Release> {
    let beta = !current.pre.is_empty();
    releases.iter().filter(|r| (beta || !r.prerelease) && r.version > *current).max_by(|a, b| a.version.cmp(&b.version))
}

impl Release {
    /// The download for this platform.
    pub fn asset(&self, package: Package) -> Option<&Asset> {
        let fits = |a: &&Asset| {
            let n = a.name.to_ascii_lowercase();
            match package {
                Package::WindowsSetup => n.ends_with(".exe") && n.contains("setup"),
                Package::LinuxAppImage => n.ends_with(".appimage"),
                Package::LinuxDeb => n.ends_with(".deb"),
            }
        };
        self.assets
            .iter()
            .filter(fits)
            .find(|a| {
                let n = a.name.to_ascii_lowercase();
                n.contains("x64") || n.contains("x86_64") || n.contains("amd64")
            })
            .or_else(|| self.assets.iter().find(fits))
    }

    /// The `<asset>.sha256` file published next to a download.
    pub fn checksum_for(&self, asset: &Asset) -> Option<&Asset> {
        let want = format!("{}.sha256", asset.name).to_ascii_lowercase();
        self.assets.iter().find(|a| a.name.to_ascii_lowercase() == want)
    }
}

pub fn fetch_releases() -> Result<Vec<Release>> {
    let url = format!("https://api.github.com/repositories/{REPO_ID}/releases?per_page=30");
    let text = net::get_text_with(
        &url,
        &[("Accept", "application/vnd.github+json"), ("X-GitHub-Api-Version", "2022-11-28")],
        8 * 1024 * 1024,
    )?;
    parse_releases(&text)
}

/// The SHA-256 of `bytes` as lowercase hex.
pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// True when `bytes` match a checksum file's first hex word.
pub fn checksum_matches(bytes: &[u8], checksum_file: &str) -> bool {
    let expected = checksum_file.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
    expected.len() == 64 && expected == sha256_hex(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    const JSON: &str = r#"[
      {"tag_name":"v3.2.0-beta.1","html_url":"https://x/3.2b","prerelease":true,"draft":false,"assets":[]},
      {"tag_name":"v3.1.0","html_url":"https://x/3.1","prerelease":false,"draft":false,"assets":[
        {"name":"MakeYourChoice-3.1.0-Windows-x64.exe","browser_download_url":"https://x/portable.exe","size":10},
        {"name":"MakeYourChoice-3.1.0-Windows-x64-Setup.exe","browser_download_url":"https://x/a.exe","size":10},
        {"name":"MakeYourChoice-3.1.0-Windows-x64-Setup.exe.sha256","browser_download_url":"https://x/a.sha","size":1},
        {"name":"MakeYourChoice-3.1.0-x86_64.AppImage","browser_download_url":"https://x/a.AppImage","size":10},
        {"name":"MakeYourChoice-3.1.0-Linux-amd64.deb","browser_download_url":"https://x/a.deb","size":10},
        {"name":"MakeYourChoice-3.1.0-Linux-amd64.deb.sha256","browser_download_url":"https://x/deb.sha","size":1}]},
      {"tag_name":"v3.0.0","html_url":"https://x/3.0","prerelease":false,"draft":false,"assets":[]},
      {"tag_name":"v2.9-b","html_url":"https://x/2.9","prerelease":false,"draft":false,"assets":[]},
      {"tag_name":"v9.0.0","html_url":"https://x/9","prerelease":false,"draft":true,"assets":[]}
    ]"#;

    #[test]
    fn offers_only_newer_stable_releases_to_stable_builds() {
        let rs = parse_releases(JSON).expect("parse");
        assert_eq!(rs.len(), 4, "the draft is left out; v2.9-b is an old version");
        let cur = Version::parse("3.0.0").expect("v");
        assert_eq!(newest_update(&rs, &cur).map(|r| r.tag.as_str()), Some("v3.1.0"));
        let newest = Version::parse("3.1.0").expect("v");
        assert!(newest_update(&rs, &newest).is_none());
        let ahead = Version::parse("3.5.0").expect("v");
        assert!(newest_update(&rs, &ahead).is_none(), "never a downgrade");
    }

    #[test]
    fn tags_and_shown_versions_use_two_numbers_unless_there_is_a_third() {
        let v = |t: &str| parse_tag(t).expect(t);
        assert_eq!(v("v3.1"), Version::new(3, 1, 0));
        assert_eq!(v("v3.0.1"), Version::new(3, 0, 1));
        assert_eq!(v("3.1-beta.2"), Version::parse("3.1.0-beta.2").expect("v"));
        assert_eq!(short(&v("v3.0.0")), "3.0");
        assert_eq!(short(&v("v3.1")), "3.1");
        assert_eq!(short(&v("v3.0.1")), "3.0.1");
        assert_eq!(short(&v("v3.1.0-beta.2")), "3.1-beta.2");
        assert_eq!(short(&v("v10.0.10")), "10.0.10");
        assert!(parse_tag("latest").is_none());
    }

    #[test]
    fn beta_builds_see_prereleases() {
        let rs = parse_releases(JSON).expect("parse");
        let cur = Version::parse("3.1.0-beta.3").expect("v");
        assert_eq!(newest_update(&rs, &cur).map(|r| r.tag.as_str()), Some("v3.2.0-beta.1"));
    }

    #[test]
    fn picks_the_right_download_and_checksum() {
        let rs = parse_releases(JSON).expect("parse");
        let r = &rs[1];
        let exe = r.asset(Package::WindowsSetup).expect("setup");
        assert!(exe.name.ends_with("-Setup.exe"), "the installer, not a bare exe");
        assert!(r.checksum_for(exe).is_some());
        assert!(r.asset(Package::LinuxAppImage).expect("appimage").name.ends_with(".AppImage"));
        let deb = r.asset(Package::LinuxDeb).expect("deb");
        assert!(deb.name.ends_with(".deb") && r.checksum_for(deb).is_some());
    }

    #[test]
    fn checksums() {
        let sum = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824  hello.txt";
        assert!(checksum_matches(b"hello", sum));
        assert!(!checksum_matches(b"hellp", sum));
    }
}
