//! The splash screens to pick from on Misc, besides the game's own: the images you added
//! ([`Library`]), and the official ones from earlier game versions, downloaded from the creator's
//! dbd-splash repository on GitHub ([`Presets`]). Kept on this PC, in the app's data folder.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::game::image_id;
use crate::{Error, Result, credits, net};

/// Where an image came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    /// A copy of the game's art, kept by an earlier build. The official ones are on GitHub, so
    /// these are deleted when the library loads.
    Game,
    /// You added it.
    Yours,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// [`image_id`] of the file.
    pub id: String,
    pub source: Source,
    /// Unix seconds when it was added.
    pub added: u64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Index {
    #[serde(default)]
    images: Vec<Entry>,
}

/// Your images, oldest first.
#[derive(Debug, Clone)]
pub struct Library {
    dir: PathBuf,
    pub entries: Vec<Entry>,
}

impl Library {
    /// Reads the library in `dir`. Entries whose file is gone are dropped, and copies of the
    /// game's art an earlier build kept are deleted.
    pub fn load(dir: &Path) -> Library {
        let index: Index = fs::read_to_string(dir.join("index.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        let mut lib = Library { dir: dir.to_path_buf(), entries: Vec::new() };
        let (yours, copies): (Vec<Entry>, Vec<Entry>) =
            index.images.into_iter().partition(|e| e.source == Source::Yours);
        lib.entries = yours.into_iter().filter(|e| lib.path(&e.id).is_file()).collect();
        if !copies.is_empty() {
            for e in &copies {
                let _ = fs::remove_file(lib.path(&e.id));
            }
            if let Err(e) = lib.save() {
                log::warn!("splash library: {e}");
            }
        }
        lib
    }

    pub fn path(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.png"))
    }

    pub fn get(&self, id: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.id == id)
    }

    pub fn bytes(&self, id: &str) -> io::Result<Vec<u8>> {
        fs::read(self.path(id))
    }

    /// Adds an image unless it's already there. Returns its id and whether it was new.
    pub fn add(&mut self, png: &[u8], added: u64) -> io::Result<(String, bool)> {
        let id = image_id(png);
        if self.get(&id).is_some() {
            return Ok((id, false));
        }
        fs::create_dir_all(&self.dir)?;
        fs::write(self.path(&id), png)?;
        self.entries.push(Entry { id: id.clone(), source: Source::Yours, added });
        self.save()?;
        Ok((id, true))
    }

    pub fn remove(&mut self, id: &str) -> io::Result<()> {
        let Some(i) = self.entries.iter().position(|e| e.id == id) else {
            return Ok(());
        };
        self.entries.remove(i);
        self.save()?;
        match fs::remove_file(self.path(id)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    fn save(&self) -> io::Result<()> {
        let json = serde_json::to_string_pretty(&Index { images: self.entries.clone() }).map_err(io::Error::other)?;
        let tmp = self.dir.join("index.json.tmp");
        fs::write(&tmp, json)?;
        fs::rename(tmp, self.dir.join("index.json"))
    }
}

// ── Official splash screens from GitHub ──────────────────────

/// The repository of the app's creator (found by GitHub account ID, so a new username doesn't
/// break it) with the official splash screens. Each file is named after the game version's
/// manifest ID.
pub const PRESETS_REPO: &str = "dbd-splash";

/// Largest image downloaded.
const MAX_IMAGE: u64 = 20 * 1024 * 1024;
const MAX_FILES: usize = 500;
const IMAGE_TYPES: [&str; 5] = ["png", "jpg", "jpeg", "webp", "bmp"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Preset {
    /// The file name without its extension: the game version's manifest ID.
    pub name: String,
    /// [`image_id`] of the file.
    pub id: String,
    /// Git's hash of the file, to download it again only when it changed.
    pub sha: String,
    /// The file in the presets folder.
    pub file: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct PresetIndex {
    #[serde(default)]
    presets: Vec<Preset>,
}

/// The official splash screens downloaded so far, in the repository's order.
#[derive(Debug, Clone)]
pub struct Presets {
    dir: PathBuf,
    pub list: Vec<Preset>,
}

/// An image in the repository.
#[derive(Debug, Clone, PartialEq, Eq)]
struct RemoteFile {
    name: String,
    ext: String,
    sha: String,
    url: String,
}

/// The images in a GitHub contents listing.
fn parse_listing(json: &str) -> Result<Vec<RemoteFile>> {
    let v: Value = serde_json::from_str(json).map_err(|e| Error::parse("splash screen list", e))?;
    let items = v.as_array().ok_or_else(|| Error::parse("splash screen list", "not a list"))?;
    let text = |item: &Value, key: &str| item.get(key).and_then(Value::as_str).map(str::to_owned);
    Ok(items
        .iter()
        .filter(|item| text(item, "type").as_deref() == Some("file"))
        .filter(|item| item.get("size").and_then(Value::as_u64).is_some_and(|n| n > 0 && n <= MAX_IMAGE))
        .filter_map(|item| {
            let file = text(item, "name")?;
            let (name, ext) = file.rsplit_once('.')?;
            let ext = ext.to_ascii_lowercase();
            let url = text(item, "download_url")?;
            let sha = text(item, "sha")?;
            let safe = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric());
            (IMAGE_TYPES.contains(&ext.as_str())
                && !name.is_empty()
                && safe(&sha)
                && url.starts_with("https://raw.githubusercontent.com/"))
            .then(|| RemoteFile { name: name.to_owned(), ext, sha, url })
        })
        .take(MAX_FILES)
        .collect())
}

impl Presets {
    /// The presets downloaded before. Entries whose file is gone are dropped.
    pub fn load(dir: &Path) -> Presets {
        let index: PresetIndex = fs::read_to_string(dir.join("index.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        let mut presets = Presets { dir: dir.to_path_buf(), list: Vec::new() };
        presets.list = index.presets.into_iter().filter(|p| presets.path(p).is_file()).collect();
        presets
    }

    pub fn dir(&self) -> PathBuf {
        self.dir.clone()
    }

    pub fn path(&self, p: &Preset) -> PathBuf {
        self.dir.join(&p.file)
    }

    pub fn get(&self, id: &str) -> Option<&Preset> {
        self.list.iter().find(|p| p.id == id)
    }

    pub fn bytes(&self, id: &str) -> Option<Vec<u8>> {
        fs::read(self.path(self.get(id)?)).ok()
    }

    /// Brings the presets in line with the repository: downloads new and changed images and
    /// drops the ones taken out. Returns whether anything changed.
    pub fn refresh(&mut self) -> Result<bool> {
        let owner = credits::fetch(credits::CREATOR_ID)?.login;
        let listing = net::get_text_with(
            &format!("https://api.github.com/repos/{owner}/{PRESETS_REPO}/contents/"),
            &[("Accept", "application/vnd.github+json")],
            2 * 1024 * 1024,
        )?;
        let remote = parse_listing(&listing)?;
        self.update(&remote, |url| net::download(url, MAX_IMAGE, &mut |_, _| {}))
    }

    fn update(&mut self, remote: &[RemoteFile], fetch: impl Fn(&str) -> Result<Vec<u8>>) -> Result<bool> {
        fs::create_dir_all(&self.dir)?;
        let mut list = Vec::new();
        let mut changed = false;
        for r in remote {
            if let Some(p) = self.list.iter().find(|p| p.sha == r.sha && p.name == r.name) {
                list.push(p.clone());
                continue;
            }
            let bytes = match fetch(&r.url) {
                Ok(b) => b,
                Err(e) => {
                    log::info!("splash preset {}: {e}", r.name);
                    // Keep an older copy of the same image, if any.
                    list.extend(self.list.iter().find(|p| p.name == r.name).cloned());
                    continue;
                }
            };
            let file = format!("{}.{}", r.sha, r.ext);
            fs::write(self.dir.join(&file), &bytes)?;
            list.push(Preset { name: r.name.clone(), id: image_id(&bytes), sha: r.sha.clone(), file });
            changed = true;
        }
        for old in &self.list {
            if !list.iter().any(|p| p.file == old.file) {
                let _ = fs::remove_file(self.path(old));
                changed = true;
            }
        }
        changed |= list.iter().map(|p| &p.file).ne(self.list.iter().map(|p| &p.file));
        self.list = list;
        if changed {
            let json = serde_json::to_string_pretty(&PresetIndex { presets: self.list.clone() })
                .map_err(|e| Error::parse("splash screen list", e))?;
            let tmp = self.dir.join("index.json.tmp");
            fs::write(&tmp, json)?;
            fs::rename(tmp, self.dir.join("index.json"))?;
        }
        Ok(changed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_images_from_a_github_listing() {
        let json = r#"[
            {"name": "README.md", "type": "file", "size": 10, "sha": "aa11",
             "download_url": "https://raw.githubusercontent.com/o/dbd-splash/main/README.md"},
            {"name": "3141592653589793238.PNG", "type": "file", "size": 1000, "sha": "bb22",
             "download_url": "https://raw.githubusercontent.com/o/dbd-splash/main/3141592653589793238.PNG"},
            {"name": "old", "type": "dir", "size": 0, "sha": "cc33", "download_url": null},
            {"name": "huge.png", "type": "file", "size": 999999999, "sha": "dd44",
             "download_url": "https://raw.githubusercontent.com/o/dbd-splash/main/huge.png"},
            {"name": "elsewhere.png", "type": "file", "size": 1000, "sha": "ee55",
             "download_url": "https://example.com/elsewhere.png"},
            {"name": "x.png", "type": "file", "size": 1000, "sha": "../etc",
             "download_url": "https://raw.githubusercontent.com/o/dbd-splash/main/x.png"}
        ]"#;
        let files = parse_listing(json).expect("parse");
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].name, "3141592653589793238");
        assert_eq!(files[0].ext, "png");
        assert!(parse_listing(r#"{"message": "Not Found"}"#).is_err());
    }

    #[test]
    fn presets_download_once_follow_changes_and_survive_a_reload() {
        let dir = std::env::temp_dir().join(format!("myc-presets-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let file = |name: &str, sha: &str| RemoteFile {
            name: name.into(),
            ext: "png".into(),
            sha: sha.into(),
            url: format!("https://raw.githubusercontent.com/o/r/main/{name}.png"),
        };
        let fetched = std::cell::Cell::new(0);
        let fetch = |url: &str| {
            fetched.set(fetched.get() + 1);
            Ok(url.as_bytes().to_vec())
        };
        let mut p = Presets::load(&dir);
        assert!(p.update(&[file("111", "a1"), file("222", "b1")], fetch).expect("first"));
        assert_eq!(fetched.get(), 2);
        assert!(!p.update(&[file("111", "a1"), file("222", "b1")], fetch).expect("same"));
        assert_eq!(fetched.get(), 2, "nothing downloaded again");

        // 222 changed, 111 was taken out.
        assert!(p.update(&[file("222", "b2")], fetch).expect("changed"));
        assert_eq!(p.list.iter().map(|x| x.sha.as_str()).collect::<Vec<_>>(), ["b2"]);
        assert!(!dir.join("a1.png").exists() && !dir.join("b1.png").exists());

        let p = Presets::load(&dir);
        assert_eq!(p.list.len(), 1);
        let id = p.list[0].id.clone();
        assert_eq!(p.bytes(&id).as_deref(), Some(&b"https://raw.githubusercontent.com/o/r/main/222.png"[..]));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn adds_once_removes_and_survives_a_reload() {
        let dir = std::env::temp_dir().join(format!("myc-splashes-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut lib = Library::load(&dir);
        assert!(lib.entries.is_empty());
        let (first, new) = lib.add(b"first", 100).expect("add");
        assert!(new);
        assert_eq!(lib.add(b"first", 200).expect("again"), (first.clone(), false));
        let (second, _) = lib.add(b"second", 300).expect("add");

        let mut lib = Library::load(&dir);
        assert_eq!(lib.entries.len(), 2);
        assert_eq!(lib.bytes(&second).expect("bytes"), b"second");
        lib.remove(&second).expect("remove");
        assert_eq!(lib.entries.len(), 1);
        assert!(!lib.path(&second).exists());

        // A file deleted by hand drops out of the list.
        fs::remove_file(lib.path(&first)).expect("delete");
        assert!(Library::load(&dir).entries.is_empty());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn copies_of_the_games_art_from_an_earlier_build_are_deleted() {
        let dir = std::env::temp_dir().join(format!("myc-splashes-copies-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("dir");
        fs::write(dir.join("aaaa.png"), b"game art").expect("copy");
        fs::write(dir.join("bbbb.png"), b"my art").expect("mine");
        fs::write(
            dir.join("index.json"),
            r#"{"images": [{"id": "aaaa", "source": "game", "added": 1}, {"id": "bbbb", "source": "yours", "added": 2}]}"#,
        )
        .expect("index");
        let lib = Library::load(&dir);
        assert_eq!(lib.entries.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["bbbb"]);
        assert!(!dir.join("aaaa.png").exists());
        assert_eq!(Library::load(&dir).entries.len(), 1, "the index was saved without the copy");
        let _ = fs::remove_dir_all(dir);
    }
}
