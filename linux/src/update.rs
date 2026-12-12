use anyhow::{Context, Result};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
struct Release {
    tag_name: String,
}

#[derive(Clone)]
pub struct UpdateChecker {
    developer: String,
    repo: String,
    current_version: String,
}

impl UpdateChecker {
    pub fn new(developer: String, repo: String, current_version: String) -> Self {
        Self {
            developer,
            repo,
            current_version,
        }
    }

    pub async fn check_for_updates(&self) -> Result<Option<String>> {
        let url = format!(
            "https://api.github.com/repos/{}/{}/releases",
            self.developer, self.repo
        );

        let client = reqwest::Client::new();
        let releases: Vec<Release> = client
            .get(&url)
            .header("User-Agent", "make-your-choice")
            .send()
            .await
            .context("Failed to fetch releases")?
            .json()
            .await
            .context("Failed to parse release JSON")?;

        if let Some(latest) = releases.first() {
            if is_newer(&latest.tag_name, &self.current_version) {
                return Ok(Some(latest.tag_name.clone()));
            }
        }

        Ok(None)
    }

    pub fn get_releases_url(&self) -> String {
        format!("https://github.com/{}/{}/releases/latest", self.developer, self.repo)
    }
}

/// True when release tag `latest` (e.g. "v3.0") is newer than `current` (e.g. "v2.9-b"). Any
/// difference used to count, so a build newer than the latest release offered a "downgrade".
/// Equal numbers with a different suffix, and unparseable tags, still count as an update.
fn is_newer(latest: &str, current: &str) -> bool {
    // "v2.9-b" -> ([2, 9], "b")
    fn parse(tag: &str) -> Option<(Vec<u32>, String)> {
        let s = tag.trim().trim_start_matches(['v', 'V']);
        let (nums, suffix) = s.split_once('-').unwrap_or((s, ""));
        let parts = nums.split('.').map(|p| p.parse::<u32>().ok()).collect::<Option<Vec<u32>>>()?;
        Some((parts, suffix.to_ascii_lowercase()))
    }
    let (l, c) = (latest.trim(), current.trim());
    if l.is_empty() || l.eq_ignore_ascii_case(c) {
        return false;
    }
    match (parse(l), parse(c)) {
        (Some((a, sa)), Some((b, sb))) => {
            for i in 0..a.len().max(b.len()) {
                let (x, y) = (a.get(i).copied().unwrap_or(0), b.get(i).copied().unwrap_or(0));
                if x != y {
                    return x > y;
                }
            }
            sa != sb // same numbers: only a different suffix counts
        }
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::is_newer;

    #[test]
    fn compares_release_tags() {
        assert!(is_newer("v3.0", "v2.9-b"));
        assert!(is_newer("v3.0.1", "v3.0"));
        assert!(is_newer("v10.0", "v9.9"));
        assert!(!is_newer("v2.9-b", "v3.0"));
        assert!(!is_newer("v3.0", "v3.0"));
        assert!(!is_newer("v3.0", "v3.0.0"));
        assert!(is_newer("v2.9-b", "v2.9"));
        assert!(is_newer("nightly", "v3.0"));
        assert!(!is_newer("", "v3.0"));
    }
}
