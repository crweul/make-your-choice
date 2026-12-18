//! The splash screens to pick from in the library, besides the game's own: the images you added
//! ([`Library`]), and the official ones from earlier game versions, downloaded from the creator's
//! dbd-splash repository on GitHub ([`Presets`]). Kept on this PC, in the app's data folder.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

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
/// manifest ID; [`CHAPTERS`] names them and puts them in order.
pub const PRESETS_REPO: &str = "dbd-splash";

/// The file in [`PRESETS_REPO`] that names each image after its chapter. See [`parse_chapters`].
const CHAPTERS: &str = "chapters.yml";

/// How a [`Presets::refresh`] is going, once it found images to download.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    /// Images in (or failed) so far, of `total`.
    pub done: usize,
    pub total: usize,
    /// The list on disk now has the images downloaded so far.
    pub saved: bool,
}

/// How many images download at once.
const PARALLEL: usize = 6;
/// How often the list is saved while images download.
const SAVE_EVERY: Duration = Duration::from_secs(1);

/// Largest image downloaded.
const MAX_IMAGE: u64 = 20 * 1024 * 1024;
const MAX_CHAPTERS: u64 = 256 * 1024;
const MAX_FILES: usize = 500;
const IMAGE_TYPES: [&str; 5] = ["png", "jpg", "jpeg", "webp", "bmp"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Preset {
    /// The file name without its extension: the game version's manifest ID.
    pub name: String,
    /// The chapter it's from, as [`CHAPTERS`] names it. Empty when it isn't listed there.
    #[serde(default)]
    pub chapter: String,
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
    /// See [`Preset::chapter`].
    chapter: String,
}

/// What the repository holds.
#[derive(Debug)]
struct Listing {
    images: Vec<RemoteFile>,
    /// Where to download [`CHAPTERS`], when the repository has it.
    chapters: Option<String>,
}

/// The images and [`CHAPTERS`] in a GitHub contents listing.
fn parse_listing(json: &str) -> Result<Listing> {
    let v: Value = serde_json::from_str(json).map_err(|e| Error::parse("splash screen list", e))?;
    let items = v.as_array().ok_or_else(|| Error::parse("splash screen list", "not a list"))?;
    let text = |item: &Value, key: &str| item.get(key).and_then(Value::as_str).map(str::to_owned);
    let files = || items.iter().filter(|item| text(item, "type").as_deref() == Some("file"));
    let chapters = files()
        .find(|item| text(item, "name").as_deref() == Some(CHAPTERS))
        .and_then(|item| text(item, "download_url"))
        .filter(|url| url.starts_with("https://raw.githubusercontent.com/"));
    let images = files()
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
            .then(|| RemoteFile { name: name.to_owned(), ext, sha, url, chapter: String::new() })
        })
        .take(MAX_FILES)
        .collect();
    Ok(Listing { images, chapters })
}

/// A chapter in [`CHAPTERS`]: its name and the manifest IDs of its splash art.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Chapter {
    name: String,
    images: Vec<String>,
}

/// Reads [`CHAPTERS`]: the chapters in the order the library shows them, newest first, each with
/// its splash art. A chapter with more than one lists them all, and they share its name.
///
/// ```yaml
/// - name: "All-Kill: Comeback"
///   images: [5071786799861372686]
/// - name: Commitment
///   images:
///     - 1676582329123126011
///     - 1169817974050373683
/// ```
///
/// Only this much YAML is understood. Lines that don't fit are skipped.
fn parse_chapters(text: &str) -> Vec<Chapter> {
    let mut chapters: Vec<Chapter> = Vec::new();
    // After an `images:` with nothing behind it, the `- ID` lines that follow belong to it.
    let mut in_images = false;
    for line in text.lines() {
        let line = strip_comment(line).trim();
        if line.is_empty() {
            continue;
        }
        let (item, rest) = match line.strip_prefix('-') {
            Some(rest) if rest.is_empty() || rest.starts_with([' ', '\t']) => (true, rest.trim()),
            _ => (false, line),
        };
        match key_value(rest) {
            Some((key, value)) => {
                if item {
                    chapters.push(Chapter::default());
                }
                let Some(chapter) = chapters.last_mut() else { continue };
                in_images = false;
                match key {
                    "name" => chapter.name = scalar(value),
                    "images" if value.is_empty() => in_images = true,
                    "images" => chapter.images.extend(list(value)),
                    _ => {}
                }
            }
            None if item && in_images => {
                if let Some(chapter) = chapters.last_mut() {
                    chapter.images.extend(list(rest));
                }
            }
            None => {}
        }
    }
    chapters
}

/// The line without its comment: from a `#` at the start or after a space, outside quotes.
fn strip_comment(line: &str) -> &str {
    let mut quote = None;
    let mut escaped = false;
    let mut prev = ' ';
    for (i, c) in line.char_indices() {
        match quote {
            Some('"') if escaped => escaped = false,
            Some('"') if c == '\\' => escaped = true,
            Some(q) if c == q => quote = None,
            Some(_) => {}
            // A quote opens a value only at its start (not the one in "Freddy's").
            None if (c == '"' || c == '\'') && (prev.is_whitespace() || prev == '[' || prev == ',') => quote = Some(c),
            None if c == '#' && prev.is_whitespace() => return &line[..i],
            None => {}
        }
        prev = c;
    }
    line
}

/// `key: value`. The key is a plain word, so the colon in "All-Kill: Comeback" starts no key.
fn key_value(s: &str) -> Option<(&str, &str)> {
    let (key, value) = s.split_once(':')?;
    let word = !key.is_empty() && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    (word && (value.is_empty() || value.starts_with([' ', '\t']))).then(|| (key, value.trim()))
}

/// A value, without its quotes.
fn scalar(s: &str) -> String {
    let s = s.trim();
    let quoted = |q: char| s.len() >= 2 && s.starts_with(q) && s.ends_with(q);
    if quoted('"') {
        let mut out = String::new();
        let mut chars = s[1..s.len() - 1].chars();
        while let Some(c) = chars.next() {
            out.push(if c == '\\' { chars.next().unwrap_or('\\') } else { c });
        }
        out
    } else if quoted('\'') {
        s[1..s.len() - 1].replace("''", "'")
    } else {
        s.to_owned()
    }
}

/// `[a, b]`, or one value.
fn list(value: &str) -> Vec<String> {
    let items: Vec<&str> = match value.strip_prefix('[').and_then(|v| v.strip_suffix(']')) {
        Some(inner) => inner.split(',').collect(),
        None => vec![value],
    };
    items.into_iter().map(scalar).filter(|s| !s.is_empty()).collect()
}

/// The images in the chapters' order, each with its chapter's name. Images no chapter lists come
/// after them, without a name.
fn in_chapter_order(images: Vec<RemoteFile>, chapters: &[Chapter]) -> Vec<RemoteFile> {
    let mut left: Vec<Option<RemoteFile>> = images.into_iter().map(Some).collect();
    let mut ordered = Vec::new();
    for chapter in chapters {
        for id in &chapter.images {
            let found = left.iter_mut().find(|f| f.as_ref().is_some_and(|f| &f.name == id));
            if let Some(file) = found.and_then(Option::take) {
                ordered.push(RemoteFile { chapter: chapter.name.clone(), ..file });
            }
        }
    }
    ordered.extend(left.into_iter().flatten());
    ordered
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

    /// Brings the presets in line with the repository: downloads only the images that are new or
    /// changed, and deletes the ones taken out. Returns whether anything changed. `progress` is
    /// called as images arrive; see [`Progress`].
    pub fn refresh(&mut self, progress: impl FnMut(Progress)) -> Result<bool> {
        let owner = credits::fetch(credits::CREATOR_ID)?.login;
        let listing = net::get_text_with(
            &format!("https://api.github.com/repos/{owner}/{PRESETS_REPO}/contents/"),
            &[("Accept", "application/vnd.github+json")],
            2 * 1024 * 1024,
        )?;
        let Listing { images, chapters } = parse_listing(&listing)?;
        let chapters = match chapters {
            Some(url) => parse_chapters(&net::get_text(&url, MAX_CHAPTERS)?),
            None => Vec::new(),
        };
        let remote = in_chapter_order(images, &chapters);
        self.update(&remote, |url| net::download(url, MAX_IMAGE, &mut |_, _| {}), progress)
    }

    fn update(
        &mut self,
        remote: &[RemoteFile],
        fetch: impl Fn(&str) -> Result<Vec<u8>> + Sync,
        mut progress: impl FnMut(Progress),
    ) -> Result<bool> {
        fs::create_dir_all(&self.dir)?;
        let renamed = |p: &Preset, r: &RemoteFile| Preset { chapter: r.chapter.clone(), ..p.clone() };
        // Each image in the repository's order: the copy here when it's current, else none
        // until it's downloaded.
        let mut slots: Vec<Option<Preset>> = remote
            .iter()
            .map(|r| self.list.iter().find(|p| p.sha == r.sha && p.name == r.name).map(|p| renamed(p, r)))
            .collect();
        // An older copy of a changed image stays until the new one is here, and when it fails.
        let older: Vec<Option<Preset>> =
            remote.iter().map(|r| self.list.iter().find(|p| p.name == r.name).map(|p| renamed(p, r))).collect();
        let current = |slots: &[Option<Preset>]| -> Vec<Preset> {
            slots.iter().zip(&older).filter_map(|(s, o)| s.clone().or_else(|| o.clone())).collect()
        };
        let missing: Vec<usize> = (0..remote.len()).filter(|&i| slots[i].is_none()).collect();
        let total = missing.len();
        if total > 0 {
            progress(Progress { done: 0, total, saved: false });
        }

        let next = AtomicUsize::new(0);
        let (tx, rx) = mpsc::channel();
        std::thread::scope(|scope| -> Result<()> {
            for _ in 0..PARALLEL.min(missing.len()) {
                let (tx, next, missing, fetch) = (tx.clone(), &next, &missing, &fetch);
                scope.spawn(move || {
                    while let Some(&i) = missing.get(next.fetch_add(1, Ordering::Relaxed)) {
                        if tx.send((i, fetch(&remote[i].url))).is_err() {
                            break; // stopped below
                        }
                    }
                });
            }
            drop(tx);
            let mut saved: Option<Instant> = None;
            for (done, (i, fetched)) in (1..).zip(rx) {
                let r = &remote[i];
                match fetched {
                    Ok(bytes) => {
                        let file = format!("{}.{}", r.sha, r.ext);
                        fs::write(self.dir.join(&file), &bytes)?;
                        let id = image_id(&bytes);
                        slots[i] = Some(Preset {
                            name: r.name.clone(),
                            chapter: r.chapter.clone(),
                            id,
                            sha: r.sha.clone(),
                            file,
                        });
                    }
                    Err(e) => log::info!("splash preset {}: {e}", r.name),
                }
                // Saved now and then, so the library shows images as they arrive.
                let mut now_saved = false;
                if saved.is_none_or(|t| t.elapsed() >= SAVE_EVERY) {
                    match self.save(&current(&slots)) {
                        Ok(()) => now_saved = true,
                        Err(e) => log::warn!("splash presets: {e}"),
                    }
                    saved = Some(Instant::now());
                }
                progress(Progress { done, total, saved: now_saved });
            }
            Ok(())
        })?;

        let list = current(&slots);
        for old in &self.list {
            if !list.iter().any(|p| p.file == old.file) {
                let _ = fs::remove_file(self.path(old));
            }
        }
        let changed = list != self.list;
        self.list = list;
        if changed {
            self.save(&self.list)?;
        }
        self.remove_unlisted();
        Ok(changed)
    }

    /// Deletes images that aren't in the list: taken out of the repository, replaced by a newer
    /// copy, or left behind when the app closed during a download.
    fn remove_unlisted(&self) {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let ours = name
                .split_once('.')
                .is_some_and(|(sha, _)| sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit()));
            if ours && !self.list.iter().any(|p| p.file == name) {
                let _ = fs::remove_file(entry.path());
            }
        }
    }

    fn save(&self, list: &[Preset]) -> Result<()> {
        let json = serde_json::to_string_pretty(&PresetIndex { presets: list.to_vec() })
            .map_err(|e| Error::parse("splash screen list", e))?;
        let tmp = self.dir.join("index.json.tmp");
        fs::write(&tmp, json)?;
        fs::rename(tmp, self.dir.join("index.json"))?;
        Ok(())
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
             "download_url": "https://raw.githubusercontent.com/o/dbd-splash/main/x.png"},
            {"name": "chapters.yml", "type": "file", "size": 300, "sha": "ff66",
             "download_url": "https://raw.githubusercontent.com/o/dbd-splash/main/chapters.yml"}
        ]"#;
        let listing = parse_listing(json).expect("parse");
        assert_eq!(listing.images.len(), 1);
        assert_eq!(listing.images[0].name, "3141592653589793238");
        assert_eq!(listing.images[0].ext, "png");
        assert_eq!(
            listing.chapters.as_deref(),
            Some("https://raw.githubusercontent.com/o/dbd-splash/main/chapters.yml")
        );
        assert!(parse_listing("[]").expect("empty").chapters.is_none());
        assert!(parse_listing(r#"{"message": "Not Found"}"#).is_err());
    }

    #[test]
    fn reads_chapters_yml() {
        let yml = "# Newest first.\n\
                   \n\
                   - name: \"All-Kill: Comeback\"  # quoted for the colon\n\
                   \x20 images: [111, 222]\n\
                   - name: Five Nights at Freddy's # a comment\n\
                   \x20 artist: someone\n\
                   \x20 images:\n\
                   \x20   - 333\n\
                   \x20   - '444'\n\
                   ???\n\
                   - name: 'It''s \"#1\"'\n\
                   \x20 images: 555\n\
                   - images: [666]\n";
        let chapter = |name: &str, images: &[&str]| Chapter {
            name: name.into(),
            images: images.iter().map(|s| s.to_string()).collect(),
        };
        assert_eq!(
            parse_chapters(yml),
            [
                chapter("All-Kill: Comeback", &["111", "222"]),
                chapter("Five Nights at Freddy's", &["333", "444"]),
                chapter("It's \"#1\"", &["555"]),
                chapter("", &["666"]),
            ]
        );
        assert!(parse_chapters("not yaml at all").is_empty());
    }

    #[test]
    fn images_follow_the_chapters_and_share_their_name() {
        let file = |name: &str| RemoteFile {
            name: name.into(),
            ext: "png".into(),
            sha: format!("sha{name}"),
            url: String::new(),
            chapter: String::new(),
        };
        let chapters = [
            Chapter { name: "Commitment".into(), images: vec!["333".into(), "111".into()] },
            Chapter { name: "Alien".into(), images: vec!["222".into(), "777".into()] },
        ];
        let ordered = in_chapter_order(vec![file("111"), file("222"), file("333"), file("999")], &chapters);
        let got: Vec<_> = ordered.iter().map(|f| (f.name.as_str(), f.chapter.as_str())).collect();
        assert_eq!(got, [("333", "Commitment"), ("111", "Commitment"), ("222", "Alien"), ("999", "")]);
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
            chapter: String::new(),
        };
        let count = AtomicUsize::new(0);
        let fetch = |url: &str| {
            count.fetch_add(1, Ordering::Relaxed);
            Ok(url.as_bytes().to_vec())
        };
        let fetched = || count.load(Ordering::Relaxed);
        let mut p = Presets::load(&dir);
        assert!(p.update(&[file("111", "a1"), file("222", "b1")], fetch, |_| {}).expect("first"));
        assert_eq!(fetched(), 2);
        assert!(!p.update(&[file("111", "a1"), file("222", "b1")], fetch, |_| {}).expect("same"));
        assert_eq!(fetched(), 2, "nothing downloaded again");

        // A new name in chapters.yml is taken without downloading the image again.
        let named = RemoteFile { chapter: "Alien".into(), ..file("222", "b1") };
        assert!(p.update(&[file("111", "a1"), named], fetch, |_| {}).expect("named"));
        assert_eq!(fetched(), 2);
        assert_eq!(p.list[1].chapter, "Alien");
        assert_eq!(Presets::load(&dir).list[1].chapter, "Alien", "the name was saved");

        // 222 changed, 111 was taken out.
        assert!(p.update(&[file("222", "b2")], fetch, |_| {}).expect("changed"));
        assert_eq!(p.list.iter().map(|x| x.sha.as_str()).collect::<Vec<_>>(), ["b2"]);
        assert!(!dir.join("a1.png").exists() && !dir.join("b1.png").exists());

        let p = Presets::load(&dir);
        assert_eq!(p.list.len(), 1);
        let id = p.list[0].id.clone();
        assert_eq!(p.bytes(&id).as_deref(), Some(&b"https://raw.githubusercontent.com/o/r/main/222.png"[..]));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn only_new_images_download_several_at_once_and_show_as_they_arrive() {
        let dir = std::env::temp_dir().join(format!("myc-presets-many-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let sha = |n: usize, v: usize| format!("{n:02}{v:038x}");
        let file = |n: usize, v: usize| RemoteFile {
            name: format!("{n}"),
            ext: "png".into(),
            sha: sha(n, v),
            url: format!("{n}"),
            chapter: format!("Chapter {n}"),
        };
        let count = AtomicUsize::new(0);
        // Later images arrive first.
        let fetch = |url: &str| {
            count.fetch_add(1, Ordering::Relaxed);
            let n: u64 = url.parse().expect("n");
            std::thread::sleep(Duration::from_millis(70u64.saturating_sub(3 * n)));
            Ok(format!("image {n}").into_bytes())
        };
        let fetched = || count.load(Ordering::Relaxed);
        let mut remote: Vec<_> = (0..20).map(|n| file(n, 1)).collect();
        let mut steps = Vec::new();
        let mut shown = Vec::new();
        let mut p = Presets::load(&dir);
        let changed = p.update(&remote, fetch, |s| {
            steps.push((s.done, s.total));
            if s.saved {
                shown.push(Presets::load(&dir).list.len());
            }
        });
        assert!(changed.expect("update"));
        assert_eq!(steps, (0..=20).map(|d| (d, 20)).collect::<Vec<_>>());
        assert!(!shown.is_empty() && shown[0] < 20, "the list was saved before the last image: {shown:?}");
        let names: Vec<_> = p.list.iter().map(|x| x.name.clone()).collect();
        assert_eq!(names, (0..20).map(|n| n.to_string()).collect::<Vec<_>>(), "in the repository's order");
        assert_eq!(Presets::load(&dir).list, p.list);
        assert_eq!(fetched(), 20);

        // Two added and one taken out: only the two download, and the one is deleted.
        remote.remove(5);
        remote.extend([file(20, 1), file(21, 1)]);
        let mut steps = Vec::new();
        assert!(p.update(&remote, fetch, |s| steps.push((s.done, s.total))).expect("update"));
        assert_eq!(fetched(), 22);
        assert_eq!(steps, [(0, 2), (1, 2), (2, 2)]);
        assert_eq!(p.list.len(), 21);
        assert!(!dir.join(format!("{}.png", sha(5, 1))).exists());

        // Nothing new: nothing downloads and progress isn't called.
        let mut steps = 0;
        assert!(!p.update(&remote, fetch, |_| steps += 1).expect("update"));
        assert_eq!((fetched(), steps), (22, 0));

        // 3 changed but doesn't download: the older copy stays, with its new name.
        remote[3] = RemoteFile { chapter: "Renamed".into(), ..file(3, 2) };
        let fail = |url: &str| if url == "3" { Err(Error::parse("test", "offline")) } else { fetch(url) };
        assert!(p.update(&remote, fail, |_| {}).expect("update"));
        assert_eq!((p.list[3].sha.clone(), p.list[3].chapter.as_str()), (sha(3, 1), "Renamed"));
        assert!(dir.join(format!("{}.png", sha(3, 1))).is_file());

        // An image left behind when the app closed during a download is deleted.
        let stray = dir.join(format!("{}.png", sha(99, 1)));
        fs::write(&stray, b"stray").expect("stray");
        p.update(&remote, fetch, |_| {}).expect("update");
        assert!(!stray.exists());
        assert!(dir.join("index.json").is_file());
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
