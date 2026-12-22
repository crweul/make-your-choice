//! The sidebar's news carousel: the newest announcements on Steam with their pictures
//! decoded off the UI thread.

use myc_core::news::{Article, News};

use crate::avatars::Pixels;
use crate::model::NewsItem;
use crate::splash;

/// A post whose picture is decoded: a 16:9 preview.
pub struct Post {
    pub article: Article,
    pub picture: Pixels,
}

impl Post {
    /// The post for the window. Images only exist on the UI thread.
    pub fn to_item(&self) -> NewsItem {
        NewsItem { article: self.article.clone(), picture: self.picture.to_image() }
    }
}

/// The pictures' size: 16:9, sharp at twice the scale on the wider card's picture (WinUI's,
/// 228 px wide).
const PICTURE_PX: (u32, u32) = (512, 288);

/// The posts whose picture is here and readable, newest first.
pub fn posts(news: &News) -> Vec<Post> {
    news.with_images()
        .into_iter()
        .filter_map(|(article, bytes)| {
            let picture = splash::preview(&bytes, PICTURE_PX.0, PICTURE_PX.1);
            if picture.is_none() {
                log::info!("news picture {} couldn't be read", article.image);
            }
            Some(Post { article, picture: picture? })
        })
        .collect()
}
