//! Small formatting helpers shared by the window, the tray and notifications.

use crate::dbq::Queue;
use crate::i18n::Texts;

/// A queue time the way the design shows it: seconds under a minute, else whole minutes.
pub fn duration(secs: u32, tx: &Texts) -> String {
    if secs < 60 { format!("{secs} {}", tx.get("sec")) } else { format!("{} {}", (secs + 30) / 60, tx.get("min")) }
}

/// "Killer 10 min · Survivor 12 s", translated.
pub fn queue(q: Queue, tx: &Texts) -> String {
    tx.fill("queue_fmt", &[("k", &duration(q.killer_secs, tx)), ("s", &duration(q.survivor_secs, tx))])
}

/// "31 ms".
pub fn latency(ms: u32, tx: &Texts) -> String {
    format!("{ms} {}", tx.get("ms"))
}

/// How good a latency is, for its color: 0 good, 1 fair, 2 poor.
pub fn latency_level(ms: u32) -> i32 {
    match ms {
        0..80 => 0,
        80..160 => 1,
        _ => 2,
    }
}

/// A calendar date in the language's short style, e.g. "Dec 17, 2026" or "17. Dez. 2026".
pub fn date(year: i32, month: u32, day: u32, tx: &Texts) -> String {
    let months: Vec<&str> = tx.get("months").split(',').collect();
    let m = months.get(month.saturating_sub(1) as usize).copied().unwrap_or("");
    tx.fill("date_fmt", &[("d", &day.to_string()), ("m", m), ("y", &year.to_string())])
}

/// Parses `YYYY-MM-DD`.
pub fn parse_ymd(s: &str) -> Option<(i32, u32, u32)> {
    let mut it = s.trim().splitn(3, '-');
    let y = it.next()?.parse().ok()?;
    let m = it.next()?.parse().ok()?;
    let d = it.next()?.get(..2)?.parse().ok()?;
    ((1..=12).contains(&m) && (1..=31).contains(&d)).then_some((y, m, d))
}

/// A city list for the status panel: "London and Frankfurt am Main", or "London, Ireland +2".
pub fn city_list(cities: &[String], tx: &Texts) -> String {
    match cities.len() {
        0 => String::new(),
        1 | 2 => cities.join(tx.get("and")),
        n => format!("{}, {} +{}", cities[0], cities[1], n - 2),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::Lang;

    #[test]
    fn durations_match_the_design() {
        let en = Texts::of(Lang::En);
        assert_eq!(duration(12, en), "12 s");
        assert_eq!(duration(624, en), "10 min");
        assert_eq!(queue(Queue { killer_secs: 624, survivor_secs: 12 }, en), "Killer 10 min · Survivor 12 s");
    }

    #[test]
    fn dates_per_language() {
        assert_eq!(date(2026, 12, 17, Texts::of(Lang::En)), "Dec 17, 2026");
        assert_eq!(date(2026, 12, 17, Texts::of(Lang::De)), "17. Dez. 2026");
        assert_eq!(date(2026, 12, 17, Texts::of(Lang::Ru)), "17 дек. 2026 г.");
        assert_eq!(parse_ymd("2026-12-17"), Some((2026, 12, 17)));
        assert_eq!(parse_ymd("2026-13-01"), None);
    }

    #[test]
    fn city_lists() {
        let en = Texts::of(Lang::En);
        let c = |v: &[&str]| v.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert_eq!(city_list(&c(&["London", "Frankfurt am Main"]), en), "London and Frankfurt am Main");
        assert_eq!(city_list(&c(&["A", "B", "C", "D"]), en), "A, B +2");
    }

    #[test]
    fn latency_levels() {
        assert_eq!(latency_level(31), 0);
        assert_eq!(latency_level(97), 1);
        assert_eq!(latency_level(196), 2);
    }
}
