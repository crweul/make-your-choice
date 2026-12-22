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

/// How good a latency is, for its color: 0 good, 1 fair, 2 poor, 3 terrible.
pub fn latency_level(ms: u32) -> i32 {
    match ms {
        0..55 => 0,
        55..110 => 1,
        110..220 => 2,
        _ => 3,
    }
}

/// A calendar date in the language's short style, e.g. "Dec 17, 2026" or "17. Dez. 2026".
pub fn date(year: i32, month: u32, day: u32, tx: &Texts) -> String {
    let months: Vec<&str> = tx.get("months").split(',').collect();
    let m = months.get(month.saturating_sub(1) as usize).copied().unwrap_or("");
    tx.fill("date_fmt", &[("d", &day.to_string()), ("m", m), ("y", &year.to_string())])
}

/// A time of day in the language's style, e.g. "8:14 PM" or "20:14". The pattern (`clock_fmt`)
/// uses `H`/`HH` for the 24-hour clock, `h` for the 12-hour clock, `mm` for minutes and `a` for
/// AM or PM.
pub fn clock(hour: u32, minute: u32, tx: &Texts) -> String {
    let am_pm: Vec<&str> = tx.get("am_pm").split(',').collect();
    let mut out = String::new();
    let mut chars = tx.get("clock_fmt").chars().peekable();
    while let Some(c) = chars.next() {
        let twice = chars.next_if_eq(&c).is_some();
        match c {
            'H' if twice => out.push_str(&format!("{hour:02}")),
            'H' => out.push_str(&hour.to_string()),
            'h' => out.push_str(&(if hour.is_multiple_of(12) { 12 } else { hour % 12 }).to_string()),
            'm' => out.push_str(&format!("{minute:02}")),
            'a' => out.push_str(am_pm.get(usize::from(hour >= 12)).copied().unwrap_or("")),
            c => {
                out.push(c);
                if twice {
                    out.push(c);
                }
            }
        }
    }
    out
}

/// A day heading in the match history: "Today", "Yesterday", "Tue, Dec 16", or the full date
/// for another year. `weekday` counts from Monday (0).
pub fn day(date: (i32, u32, u32), weekday: u32, days_ago: i64, this_year: i32, tx: &Texts) -> String {
    match days_ago {
        0 => tx.get("today").to_owned(),
        1 => tx.get("yesterday").to_owned(),
        _ if date.0 != this_year => self::date(date.0, date.1, date.2, tx),
        _ => {
            let pick = |key, i: u32| tx.get(key).split(',').nth(i as usize).unwrap_or("").to_owned();
            let (w, m) = (pick("weekdays", weekday), pick("months", date.1.saturating_sub(1)));
            tx.fill("day_fmt", &[("w", &w), ("d", &date.2.to_string()), ("m", &m)])
        }
    }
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
        assert_eq!(date(2026, 12, 17, Texts::of(Lang::Pl)), "17 gru 2026");
        assert_eq!(date(2026, 12, 17, Texts::of(Lang::Zh)), "2026年12月17日");
        assert_eq!(date(2026, 12, 17, Texts::of(Lang::EnGb)), "17 Dec 2026");
        assert_eq!(date(2026, 12, 17, Texts::of(Lang::PtBr)), "17 de dez. de 2026");
        assert_eq!(date(2026, 12, 17, Texts::of(Lang::Uk)), "17 груд. 2026 р.");
        assert_eq!(date(2026, 12, 17, Texts::of(Lang::Ja)), "2026年12月17日");
        assert_eq!(parse_ymd("2026-12-17"), Some((2026, 12, 17)));
        assert_eq!(parse_ymd("2026-13-01"), None);
    }

    #[test]
    fn clock_times_per_language() {
        assert_eq!(clock(20, 14, Texts::of(Lang::En)), "8:14 PM");
        assert_eq!(clock(0, 5, Texts::of(Lang::En)), "12:05 AM");
        assert_eq!(clock(12, 0, Texts::of(Lang::En)), "12:00 PM");
        assert_eq!(clock(20, 14, Texts::of(Lang::De)), "20:14");
        assert_eq!(clock(8, 5, Texts::of(Lang::Ru)), "08:05");
        assert_eq!(clock(20, 14, Texts::of(Lang::Es)), "8:14 p.m.");
        assert_eq!(clock(8, 5, Texts::of(Lang::Pl)), "08:05");
        assert_eq!(clock(8, 5, Texts::of(Lang::Zh)), "08:05");
        assert_eq!(clock(20, 14, Texts::of(Lang::EnGb)), "20:14");
        assert_eq!(clock(8, 5, Texts::of(Lang::Ja)), "8:05");
    }

    #[test]
    fn day_headings_per_language() {
        let en = Texts::of(Lang::En);
        assert_eq!(day((2026, 12, 18), 4, 0, 2026, en), "Today");
        assert_eq!(day((2026, 12, 17), 3, 1, 2026, en), "Yesterday");
        assert_eq!(day((2026, 12, 16), 2, 2, 2026, en), "Wed, Dec 16");
        assert_eq!(day((2025, 12, 16), 1, 367, 2026, en), "Dec 16, 2025");
        assert_eq!(day((2026, 12, 15), 1, 3, 2026, Texts::of(Lang::De)), "Di., 15. Dez.");
        assert_eq!(day((2026, 12, 15), 1, 3, 2026, Texts::of(Lang::Fr)), "mar. 15 déc.");
        assert_eq!(day((2026, 12, 15), 1, 3, 2026, Texts::of(Lang::Ru)), "вт, 15 дек.");
        assert_eq!(day((2026, 12, 15), 1, 3, 2026, Texts::of(Lang::Pl)), "wt., 15 gru");
        assert_eq!(day((2026, 12, 15), 1, 3, 2026, Texts::of(Lang::Zh)), "12月15日 周二");
        assert_eq!(day((2026, 12, 15), 1, 3, 2026, Texts::of(Lang::EnGb)), "Tue, 15 Dec");
        assert_eq!(day((2026, 12, 15), 1, 3, 2026, Texts::of(Lang::Ja)), "12月15日(火)");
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
        assert_eq!(latency_level(54), 0);
        assert_eq!(latency_level(55), 1);
        assert_eq!(latency_level(97), 1);
        assert_eq!(latency_level(110), 2);
        assert_eq!(latency_level(196), 2);
        assert_eq!(latency_level(219), 2);
        assert_eq!(latency_level(220), 3);
        assert_eq!(latency_level(289), 3);
    }
}
