//! Draws the README's star history: how many people have starred the repository over time, in a
//! card in the app's look, as `stars-light.svg` and `stars-dark.svg` for GitHub's two themes.
//!
//! Usage: `star-graph <created> <stars file> <out dir>`, with the time the repository was created
//! and a file with the time of each star, one per line, as GitHub's API gives them:
//!
//! ```text
//! gh api repos/crweul/make-your-choice --jq .created_at
//! gh api repos/crweul/make-your-choice/stargazers --paginate \
//!     -H "Accept: application/vnd.github.star+json" --jq '.[].starred_at' > stars.txt
//! ```

use std::error::Error;
use std::fmt::Write as _;
use std::path::Path;

use chrono::{DateTime, Datelike, NaiveDate, Utc};

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args().skip(1);
    let (Some(created), Some(stars), Some(out)) = (args.next(), args.next(), args.next()) else {
        return Err("usage: star-graph <created> <stars file> <out dir>".into());
    };
    let created = time(&created)?;
    let mut stars = std::fs::read_to_string(stars)?
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(time)
        .collect::<Result<Vec<_>, _>>()?;
    stars.sort();
    let now = Utc::now();
    std::fs::create_dir_all(&out)?;
    std::fs::write(Path::new(&out).join("stars-light.svg"), render(created, &stars, now, false))?;
    std::fs::write(Path::new(&out).join("stars-dark.svg"), render(created, &stars, now, true))?;
    println!("{} stars since {}", stars.len(), created.format("%Y-%m-%d"));
    Ok(())
}

/// A time as GitHub's API writes it, like `2025-12-17T19:20:38Z`.
fn time(text: &str) -> Result<DateTime<Utc>, Box<dyn Error>> {
    let text = text.trim();
    Ok(DateTime::parse_from_rfc3339(text).map_err(|e| format!("{text}: {e}"))?.with_timezone(&Utc))
}

/// The app's colors for one theme (crates/myc-app/ui/theme.slint), with its default slate accent.
struct Palette {
    card: &'static str,
    border: &'static str,
    text: &'static str,
    muted: &'static str,
    line: &'static str,
}

const LIGHT: Palette =
    Palette { card: "#ffffff", border: "#e3e3e7", text: "#18181b", muted: "#6b6b74", line: "#5d6e79" };
const DARK: Palette =
    Palette { card: "#1a1a1d", border: "#2f2f34", text: "#f4f4f5", muted: "#8e8e98", line: "#9fb0bb" };

/// The font GitHub's own pages use, so the card matches the page around it.
const FONT: &str = "-apple-system, BlinkMacSystemFont, 'Segoe UI', 'Noto Sans', Helvetica, Arial, sans-serif";
const WIDTH: f64 = 800.0;
const HEIGHT: f64 = 340.0;

/// A step that gives about five gridlines up to `total`, and the top of the scale.
fn y_scale(total: usize) -> (usize, usize) {
    let raw = (total as f64 / 5.0).max(1.0);
    let magnitude = 10f64.powf(raw.log10().floor());
    let step = match raw / magnitude {
        r if r <= 1.0 => 1.0,
        r if r <= 2.0 => 2.0,
        r if r <= 5.0 => 5.0,
        _ => 10.0,
    } * magnitude;
    let step = step as usize;
    (step, total.div_ceil(step).max(1) * step)
}

/// The first of each month to label between `from` and `to`: every month, or every 2, 3, 6 or 12,
/// so at most seven fit.
fn month_ticks(from: DateTime<Utc>, to: DateTime<Utc>) -> Vec<NaiveDate> {
    let index = |d: NaiveDate| d.year() * 12 + d.month0() as i32;
    let (first, last) = (index(from.date_naive()) + 1, index(to.date_naive()));
    let span = (last - first + 1).max(1);
    let every = [1, 2, 3, 6, 12, 24].into_iter().find(|n| span / n < 7).unwrap_or(48);
    (first..=last)
        .filter(|i| i % every == 0)
        .filter_map(|i| NaiveDate::from_ymd_opt(i.div_euclid(12), i.rem_euclid(12) as u32 + 1, 1))
        .collect()
}

/// A count with thousands separated: 1,234.
fn count(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn render(created: DateTime<Utc>, stars: &[DateTime<Utc>], now: DateTime<Utc>, dark: bool) -> String {
    let p = if dark { DARK } else { LIGHT };
    let total = stars.len();
    let (left, right, top, bottom) = (68.0, WIDTH - 40.0, 92.0, HEIGHT - 36.0);

    let span = (now - created).num_seconds().max(1);
    let x = |t: DateTime<Utc>| left + (t - created).num_seconds().clamp(0, span) as f64 / span as f64 * (right - left);
    let (step, max) = y_scale(total);
    let y = |n: usize| bottom - n as f64 / max as f64 * (bottom - top);
    let noun = if total == 1 { "star" } else { "stars" };

    let mut s = String::new();
    let _ = write!(
        s,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{WIDTH}" height="{HEIGHT}" viewBox="0 0 {WIDTH} {HEIGHT}" font-family="{FONT}">"#
    );
    let _ = write!(s, "<title>{} {noun} since {}</title>", count(total), created.format("%B %Y"));
    let _ = write!(
        s,
        r#"<defs><linearGradient id="fill" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="{0}" stop-opacity="0.28"/><stop offset="1" stop-color="{0}" stop-opacity="0"/></linearGradient></defs>"#,
        p.line
    );
    let _ = write!(
        s,
        r#"<rect x="0.5" y="0.5" width="{}" height="{}" rx="12" fill="{}" stroke="{}"/>"#,
        WIDTH - 1.0,
        HEIGHT - 1.0,
        p.card,
        p.border
    );

    // The total, and since when.
    let _ = write!(
        s,
        r#"<text x="32" y="52"><tspan font-size="30" font-weight="650" fill="{}">{}</tspan><tspan dx="8" font-size="15" fill="{}">{noun}</tspan></text>"#,
        p.text,
        count(total),
        p.muted
    );
    let _ = write!(
        s,
        r#"<text x="{}" y="52" font-size="13" text-anchor="end" fill="{}">since {}</text>"#,
        WIDTH - 32.0,
        p.muted,
        created.format("%B %Y")
    );

    // Gridlines with their counts, and the months.
    for n in (0..=max).step_by(step) {
        let _ = write!(
            s,
            r#"<line x1="{left}" y1="{0:.1}" x2="{right}" y2="{0:.1}" stroke="{1}"/><text x="{2}" y="{3:.1}" font-size="12" text-anchor="end" fill="{4}">{5}</text>"#,
            y(n),
            p.border,
            left - 10.0,
            y(n) + 4.0,
            p.muted,
            count(n)
        );
    }
    for month in month_ticks(created, now) {
        let Some(t) = month.and_hms_opt(0, 0, 0).map(|d| d.and_utc()) else { continue };
        let _ = write!(
            s,
            r#"<text x="{:.1}" y="{}" font-size="12" text-anchor="middle" fill="{}">{}</text>"#,
            x(t),
            bottom + 22.0,
            p.muted,
            month.format("%b %Y")
        );
    }

    // The count after each star, from zero when the repository was created to the total now.
    let mut line = format!("M{:.1},{:.1}", x(created), y(0));
    for (i, t) in stars.iter().enumerate() {
        let _ = write!(line, " L{:.1},{:.1}", x(*t), y(i + 1));
    }
    let _ = write!(line, " L{:.1},{:.1}", x(now), y(total));
    let _ = write!(
        s,
        r#"<path d="{line} L{:.1},{:.1} L{:.1},{:.1} Z" fill="url(#fill)"/>"#,
        x(now),
        y(0),
        x(created),
        y(0)
    );
    let _ = write!(
        s,
        r#"<path d="{line}" fill="none" stroke="{}" stroke-width="2.5" stroke-linejoin="round" stroke-linecap="round"/>"#,
        p.line
    );
    let _ = write!(s, r#"<circle cx="{:.1}" cy="{:.1}" r="4" fill="{}"/>"#, x(now), y(total), p.line);
    s.push_str("</svg>\n");
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> DateTime<Utc> {
        time(s).expect("time")
    }

    #[test]
    fn the_scale_ends_on_a_round_number_above_the_total() {
        assert_eq!(y_scale(0), (1, 1));
        assert_eq!(y_scale(3), (1, 3));
        assert_eq!(y_scale(42), (10, 50));
        assert_eq!(y_scale(50), (10, 50));
        assert_eq!(y_scale(51), (20, 60));
        assert_eq!(y_scale(1234), (500, 1500));
    }

    #[test]
    fn months_are_labelled_at_most_seven_times() {
        let ticks = month_ticks(at("2025-12-16T16:29:47Z"), at("2026-12-19T00:00:00Z"));
        assert!(ticks.len() <= 7, "{ticks:?}");
        assert_eq!(ticks.first().map(|d| d.to_string()), Some("2026-01-01".into()));
        let short = month_ticks(at("2026-11-02T00:00:00Z"), at("2026-12-19T00:00:00Z"));
        assert_eq!(short.iter().map(|d| d.to_string()).collect::<Vec<_>>(), ["2026-12-01"]);
    }

    #[test]
    fn counts_have_thousands_separators() {
        assert_eq!(count(0), "0");
        assert_eq!(count(999), "999");
        assert_eq!(count(1000), "1,000");
        assert_eq!(count(1234567), "1,234,567");
    }

    #[test]
    fn the_card_shows_the_total_and_the_start() {
        let stars = [at("2026-01-10T00:00:00Z"), at("2026-03-01T00:00:00Z")];
        let svg = render(at("2026-01-01T00:00:00Z"), &stars, at("2026-04-01T00:00:00Z"), false);
        assert!(svg.starts_with("<svg") && svg.ends_with("</svg>\n"));
        assert!(svg.contains(">2</tspan>") && svg.contains(">stars</tspan>"));
        assert!(svg.contains("since January 2026"));
        let one = render(at("2026-01-01T00:00:00Z"), &stars[..1], at("2026-04-01T00:00:00Z"), true);
        assert!(one.contains(">star</tspan>"));
    }
}
