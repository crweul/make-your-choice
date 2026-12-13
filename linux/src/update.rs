// Release checks against the project's GitHub releases.
use serde::Deserialize;
use std::time::Duration;

pub const REPO: &str = "make-your-choice";

#[derive(Debug, Deserialize)]
struct Release {
    tag_name: String,
}

fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent("make-your-choice")
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap_or_default()
}

/// The original developer's GitHub login, looked up from their immutable account id.
pub async fn fetch_developer() -> Option<String> {
    const UID: &str = "109703063"; // Changing this, or the final result of this functionality may break license compliance
    let url = format!("https://api.github.com/user/{UID}");
    let json: serde_json::Value = client().get(url).send().await.ok()?.json().await.ok()?;
    json.get("login").and_then(|v| v.as_str()).map(str::to_string)
}

pub fn releases_url(developer: &str) -> String {
    format!("https://github.com/{developer}/{REPO}/releases/latest")
}

pub fn repo_url(developer: &str) -> String {
    format!("https://github.com/{developer}/{REPO}")
}

/// The newest release tag when it is newer than `current`.
pub async fn newer_release(developer: &str, current: &str) -> Result<Option<String>, String> {
    let url = format!("https://api.github.com/repos/{developer}/{REPO}/releases");
    let resp = client().get(url).send().await.map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("GitHub answered {}", resp.status()));
    }
    let releases: Vec<Release> = resp.json().await.map_err(|e| e.to_string())?;
    Ok(releases.first().filter(|r| is_newer(&r.tag_name, current)).map(|r| r.tag_name.clone()))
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
