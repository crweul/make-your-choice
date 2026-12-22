//! The latest announcements for Dead by Daylight on Steam, for the sidebar's news carousel.
//!
//! Steam's public news API (`ISteamNews/GetNewsForApp`, no key needed) lists the game's
//! announcements with their title, date, link and text, in Steam's markup. A post is shown with
//! the first picture in its text; posts without one are left out. The newest few are kept on disk
//! with their pictures, so the carousel shows them at once on the next start, offline too. In
//! quiet stretches the carousel shows the posts from the last three months, and always at least
//! the two newest.

use std::fs;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Months, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::{Error, Result, net};

/// The game's announcements (app 381210, the `steam_community_announcements` feed), as on
/// <https://store.steampowered.com/news/app/381210>. More than [`COUNT`], as some have no picture.
const LIST_URL: &str = concat!(
    "https://api.steampowered.com/ISteamNews/GetNewsForApp/v2/",
    "?appid=381210&count=30&feeds=steam_community_announcements"
);

/// How many of the newest posts are kept, at most.
pub const COUNT: usize = 12;

/// Steam writes the address of a picture uploaded to the announcement with this placeholder for
/// its image server.
const CLAN_IMAGE: (&str, &str) = ("{STEAM_CLAN_IMAGE}", "https://clan.akamai.steamstatic.com/images");

/// The carousel shows the posts from the last [`MONTHS`] months, and the [`MIN_SHOWN`] newest
/// ones however old they are.
const MONTHS: u32 = 3;
const MIN_SHOWN: usize = 2;

/// The list carries each post's whole text: about 300 KB.
const MAX_LIST: u64 = 8 * 1024 * 1024;
const MAX_IMAGE: u64 = 8 * 1024 * 1024;
const INDEX: &str = "index.json";
const IMAGE_EXT: &str = ".img";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Article {
    /// Steam's id for the post.
    pub id: String,
    pub title: String,
    /// When it was posted (Unix time).
    pub published: i64,
    /// The post on Steam.
    pub url: String,
    /// The first picture in the post.
    pub image: String,
}

impl Article {
    /// The day it was posted (UTC).
    fn day(&self) -> Option<NaiveDate> {
        DateTime::from_timestamp(self.published, 0).map(|t| t.date_naive())
    }

    /// The file its picture is kept in, named after the picture's address (a new picture gets a
    /// new address).
    fn image_file(&self) -> String {
        let hash: String = Sha256::digest(self.image.as_bytes()).iter().take(8).map(|b| format!("{b:02x}")).collect();
        format!("{hash}{IMAGE_EXT}")
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Index {
    /// The list's ETag, so an unchanged list isn't downloaded again.
    etag: Option<String>,
    articles: Vec<Article>,
}

/// The newest posts and their pictures, kept in a folder of their own.
#[derive(Debug)]
pub struct News {
    dir: PathBuf,
    etag: Option<String>,
    /// Newest first.
    pub articles: Vec<Article>,
}

impl News {
    /// The posts kept last time; none when the folder is empty or unreadable.
    pub fn load(dir: &Path) -> News {
        let index: Index =
            fs::read_to_string(dir.join(INDEX)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        News { dir: dir.to_owned(), etag: index.etag, articles: index.articles }
    }

    pub fn image_path(&self, article: &Article) -> PathBuf {
        self.dir.join(article.image_file())
    }

    /// The posts the carousel shows whose picture is here, newest first, with the picture's bytes.
    pub fn with_images(&self) -> Vec<(Article, Vec<u8>)> {
        self.shown(today()).iter().filter_map(|a| Some((a.clone(), fs::read(self.image_path(a)).ok()?))).collect()
    }

    /// The posts the carousel shows on `today`, newest first: the ones from the last [`MONTHS`]
    /// months, and at least the [`MIN_SHOWN`] newest.
    fn shown(&self, today: NaiveDate) -> &[Article] {
        let since = today.checked_sub_months(Months::new(MONTHS)).unwrap_or(NaiveDate::MIN);
        let recent = self.articles.iter().take_while(|a| a.day().is_some_and(|day| day >= since)).count();
        &self.articles[..recent.max(MIN_SHOWN).min(self.articles.len())]
    }

    /// Downloads the list when the website changed it, and any picture not here yet. Returns
    /// whether anything changed.
    pub fn refresh(&mut self) -> Result<bool> {
        let fetched = net::get_if_changed(LIST_URL, self.etag.as_deref(), MAX_LIST)?;
        let articles = fetched.body.as_deref().map(parse).transpose()?;
        self.update(articles, fetched.etag, today(), |url| net::download(url, MAX_IMAGE, &mut |_, _| {}))
    }

    /// Takes a new list (`None`: unchanged), downloads the missing pictures of the posts shown on
    /// `today` and deletes the ones no post shows any more.
    fn update(
        &mut self,
        articles: Option<Vec<Article>>,
        etag: Option<String>,
        today: NaiveDate,
        fetch: impl Fn(&str) -> Result<Vec<u8>>,
    ) -> Result<bool> {
        fs::create_dir_all(&self.dir)?;
        let mut changed = false;
        if let Some(list) = articles {
            changed = list != self.articles;
            self.articles = list;
        }
        if changed || etag != self.etag {
            self.etag = etag;
            self.save()?;
        }
        // A picture that failed to download before is tried again.
        for article in self.shown(today) {
            let path = self.image_path(article);
            if path.exists() {
                continue;
            }
            match fetch(&article.image) {
                Ok(bytes) => {
                    let tmp = path.with_extension("tmp");
                    fs::write(&tmp, &bytes)?;
                    fs::rename(&tmp, &path)?;
                    changed = true;
                }
                Err(e) => log::info!("news picture {}: {e}", article.image),
            }
        }
        self.remove_unused(today);
        Ok(changed)
    }

    /// Deletes the pictures of posts the carousel no longer shows, and unfinished downloads.
    fn remove_unused(&self, today: NaiveDate) {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return;
        };
        let keep: Vec<String> = self.shown(today).iter().map(Article::image_file).collect();
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let ours = name.ends_with(IMAGE_EXT) || name.ends_with(".tmp");
            if ours && !keep.contains(&name) {
                let _ = fs::remove_file(entry.path());
            }
        }
    }

    fn save(&self) -> Result<()> {
        let index = Index { etag: self.etag.clone(), articles: self.articles.clone() };
        let json = serde_json::to_string_pretty(&index).map_err(|e| Error::parse("news list", e))?;
        let tmp = self.dir.join("index.json.tmp");
        fs::write(&tmp, json)?;
        fs::rename(tmp, self.dir.join(INDEX))?;
        Ok(())
    }
}

/// Today in UTC, the day the posts' dates are compared with.
fn today() -> NaiveDate {
    Utc::now().date_naive()
}

/// The newest [`COUNT`] posts in the list that have a picture, newest first.
pub fn parse(json: &str) -> Result<Vec<Article>> {
    let v: Value = serde_json::from_str(json).map_err(|e| Error::parse("news list", e))?;
    let items = v
        .pointer("/appnews/newsitems")
        .and_then(Value::as_array)
        .ok_or_else(|| Error::parse("news list", "no posts"))?;
    let mut list: Vec<Article> = items.iter().filter_map(article).collect();
    if list.is_empty() {
        return Err(Error::parse("news list", "no posts with a picture"));
    }
    list.sort_by_key(|a| std::cmp::Reverse(a.published));
    list.truncate(COUNT);
    Ok(list)
}

fn article(item: &Value) -> Option<Article> {
    let text = |key: &str| item.get(key).and_then(Value::as_str).map(str::trim);
    let id = text("gid").filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))?;
    let title = text("title").filter(|t| !t.is_empty())?;
    let published = item.get("date").and_then(Value::as_i64)?;
    let url = text("url").filter(|u| u.starts_with("https://"))?;
    let image = first_image(text("contents")?)?;
    Some(Article { id: id.to_owned(), title: title.to_owned(), published, url: url.to_owned(), image })
}

/// The first picture in a post's text: `[img src="…"][/img]` in Steam's markup, or `[img]…[/img]`
/// in older posts. A post whose first picture isn't on Steam's own servers has none.
fn first_image(contents: &str) -> Option<String> {
    let rest = &contents[contents.find("[img")? + 4..];
    let end = rest.find(']')?;
    let (attributes, after) = (&rest[..end], &rest[end + 1..]);
    let address = match attributes.find("src=\"") {
        Some(at) => {
            let value = &attributes[at + 5..];
            &value[..value.find('"')?]
        }
        None if attributes.is_empty() => &after[..after.find("[/img]")?],
        None => return None,
    };
    let address = address.trim().replacen(CLAN_IMAGE.0, CLAN_IMAGE.1, 1);
    on_steam(&address).then_some(address)
}

/// Whether an address is on Steam's image servers (`*.steamstatic.com`), over HTTPS.
fn on_steam(address: &str) -> bool {
    let Some(rest) = address.strip_prefix("https://") else { return false };
    let host = rest.split('/').next().unwrap_or_default();
    host.ends_with(".steamstatic.com") && rest.len() > host.len() + 1
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    const POST_URL: &str = "https://steamstore-a.akamaihd.net/news/externalpost/steam_community_announcements/";

    /// A post as Steam's list has it, posted at `published` (Unix time), its text `contents`.
    fn item(id: &str, published: i64, contents: &str) -> String {
        let contents = serde_json::to_string(contents).expect("json");
        format!(
            r#"{{"gid":"{id}","title":"Title of {id}","url":"{POST_URL}{id}","is_external_url":true,"author":"",
            "contents":{contents},"feedlabel":"Community Announcements","date":{published},
            "feedname":"steam_community_announcements","feed_type":1,"appid":381210}}"#
        )
    }

    fn list_of(items: &[String]) -> String {
        format!(r#"{{"appnews":{{"appid":381210,"newsitems":[{}],"count":955}}}}"#, items.join(","))
    }

    #[test]
    fn reads_the_newest_posts_with_their_first_picture() {
        let mut items = vec![
            item(
                "100",
                1_790_000_000,
                r#"[p][img src="{STEAM_CLAN_IMAGE}/11814497/first.png"][/img][/p][p]Text[/p][img src="{STEAM_CLAN_IMAGE}/11814497/second.png"][/img]"#,
            ),
            item(
                "300",
                1_797_519_766,
                r#"[p]Intro[/p][img src="https://clan.fastly.steamstatic.com/images/1/newest.jpg"][/img]"#,
            ),
            // Older posts write the address between the tags.
            item("200", 1_795_000_000, "[img]{STEAM_CLAN_IMAGE}/11814497/plain.jpg[/img]"),
        ];
        for i in 0..12i64 {
            items.push(item(&i.to_string(), 1_500_000_000 + i, "[img]{STEAM_CLAN_IMAGE}/1/old.png[/img]"));
        }
        let list = parse(&list_of(&items)).expect("parse");
        assert_eq!(list.len(), COUNT);
        let first: Vec<&str> = list.iter().take(3).map(|a| a.id.as_str()).collect();
        assert_eq!(first, ["300", "200", "100"]);
        assert_eq!(list[0].image, "https://clan.fastly.steamstatic.com/images/1/newest.jpg");
        assert_eq!(list[1].image, "https://clan.akamai.steamstatic.com/images/11814497/plain.jpg");
        assert_eq!(list[2].image, "https://clan.akamai.steamstatic.com/images/11814497/first.png");
        assert_eq!(list[0].title, "Title of 300");
        assert_eq!(list[0].url, format!("{POST_URL}300"));
        assert_eq!(list[0].day(), NaiveDate::from_ymd_opt(2026, 12, 17));
    }

    #[test]
    fn skips_posts_it_cant_show_or_link_to() {
        let clan = "[img]{STEAM_CLAN_IMAGE}/1/a.png[/img]";
        let posts = [
            item("1", 1_797_000_001, "[p]No picture here.[/p]"),
            // The first picture is elsewhere: the post has none, though a later one is on Steam.
            item("2", 1_797_000_002, &format!(r#"[img src="https://us.v-cdn.net/6030815/bar.png"][/img]{clan}"#)),
            item("3", 1_797_000_003, "[img]https://steamstatic.com.example.org/1/c.png[/img]"),
            item("4", 1_797_000_004, "[img]http://clan.akamai.steamstatic.com/images/1/d.png[/img]"),
            item("../5", 1_797_000_005, clan),
            item("6", 1_797_000_006, clan).replace(r#""url":"https://"#, r#""url":"http://"#),
            item("7", 1_700_000_000, clan),
        ];
        let list = parse(&list_of(&posts)).expect("parse");
        assert_eq!(list.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(), ["7"]);
        assert!(parse(&list_of(&[])).is_err());
        assert!(parse(r#"{"appnews":{}}"#).is_err());
        assert!(parse("<html>").is_err());
    }

    fn sample(id: &str) -> Article {
        Article {
            id: id.into(),
            title: id.into(),
            // 1 January 2026.
            published: 1_767_225_600,
            url: format!("{POST_URL}{id}"),
            image: format!("https://clan.akamai.steamstatic.com/images/1/{id}.png"),
        }
    }

    #[test]
    fn pictures_download_once_and_go_with_their_post() {
        let dir = std::env::temp_dir().join(format!("myc-news-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let count = Cell::new(0);
        let fails = Cell::new(false);
        let fetch = |url: &str| {
            count.set(count.get() + 1);
            if fails.get() { Err(Error::Http("offline".into())) } else { Ok(url.as_bytes().to_vec()) }
        };

        let day = NaiveDate::from_ymd_opt(2026, 12, 22).expect("date");
        let mut news = News::load(&dir);
        assert!(news.articles.is_empty());
        fails.set(true);
        let list = vec![sample("a"), sample("b")];
        assert!(news.update(Some(list.clone()), Some("e1".into()), day, fetch).expect("list"));
        assert!(news.with_images().is_empty(), "no picture yet");

        // The list is unchanged (HTTP 304), and the pictures that failed are tried again.
        fails.set(false);
        assert!(news.update(None, Some("e1".into()), day, fetch).expect("pictures"));
        assert_eq!(count.get(), 4);
        assert!(!news.update(None, Some("e1".into()), day, fetch).expect("nothing new"));
        assert_eq!(count.get(), 4, "nothing downloaded again");

        let kept = News::load(&dir);
        assert_eq!(kept.etag.as_deref(), Some("e1"));
        let shown = kept.with_images();
        assert_eq!(shown.len(), 2);
        assert_eq!(shown[0].1, b"https://clan.akamai.steamstatic.com/images/1/a.png");

        // "a" made way for "c": its picture is deleted, b's stays.
        let mut news = kept;
        assert!(news.update(Some(vec![sample("c"), sample("b")]), Some("e2".into()), day, fetch).expect("new list"));
        assert_eq!(count.get(), 5);
        assert!(!news.image_path(&sample("a")).exists());
        assert!(news.image_path(&sample("b")).exists());
        let names: Vec<String> = news.with_images().into_iter().map(|(a, _)| a.id).collect();
        assert_eq!(names, ["c", "b"]);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn shows_the_last_three_months_and_at_least_the_two_newest() {
        let dated = |id: &str, m: u32, d: u32| {
            let at = NaiveDate::from_ymd_opt(2026, m, d).and_then(|day| day.and_hms_opt(15, 0, 0)).expect("date");
            Article { published: at.and_utc().timestamp(), ..sample(id) }
        };
        let list = vec![dated("nov", 11, 17), dated("oct", 10, 6), dated("sep", 9, 22), dated("jul", 7, 30)];
        let shown = |news: &News, y: i32, m: u32, d: u32| -> Vec<String> {
            let day = NaiveDate::from_ymd_opt(y, m, d).expect("date");
            news.shown(day).iter().map(|a| a.id.clone()).collect()
        };
        let news = News { dir: PathBuf::new(), etag: None, articles: list.clone() };
        // Three months before 22 December is 22 September, which still counts.
        assert_eq!(shown(&news, 2026, 12, 22), ["nov", "oct", "sep"]);
        assert_eq!(shown(&news, 2026, 12, 23), ["nov", "oct"]);
        // Months without a post: the two newest, however old.
        assert_eq!(shown(&news, 2027, 6, 1), ["nov", "oct"]);
        let one = News { dir: PathBuf::new(), etag: None, articles: list[3..].to_vec() };
        assert_eq!(shown(&one, 2027, 6, 1), ["jul"]);

        // Only the pictures of the posts shown are downloaded.
        let dir = std::env::temp_dir().join(format!("myc-news-shown-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let count = Cell::new(0);
        let fetch = |url: &str| {
            count.set(count.get() + 1);
            Ok::<Vec<u8>, Error>(url.as_bytes().to_vec())
        };
        let mut news = News::load(&dir);
        let day = NaiveDate::from_ymd_opt(2026, 12, 23).expect("date");
        assert!(news.update(Some(list), Some("e1".into()), day, fetch).expect("list"));
        assert_eq!(count.get(), 2);
        assert_eq!(news.articles.len(), 4, "the list is kept whole");
        let _ = fs::remove_dir_all(dir);
    }
}
