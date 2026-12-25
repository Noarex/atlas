//! Find dates written the way people write them in notes: ISO dates
//! (2027-01-15) and day-month(-year) text in the configured language
//! ("15 Jan 2027", "Fri 25 Dec"). When the year is missing, the date closest
//! to the reference day is chosen.

use chrono::{Datelike, NaiveDate};
use fancy_regex::Regex;

pub const ENGLISH_MONTHS: [&str; 12] =
    ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
pub const ENGLISH_WEEKDAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

pub struct Locale {
    months: Vec<String>,
    weekdays: Vec<String>,
    dmy: Regex,
    my: Regex,
    iso: Regex,
}

impl Locale {
    pub fn new(months: Option<Vec<String>>, weekdays: Option<Vec<String>>) -> Self {
        let months = months
            .filter(|m| m.len() == 12)
            .unwrap_or_else(|| ENGLISH_MONTHS.iter().map(|s| s.to_string()).collect());
        let weekdays = weekdays
            .filter(|w| w.len() == 7)
            .unwrap_or_else(|| ENGLISH_WEEKDAYS.iter().map(|s| s.to_string()).collect());
        let names = months.iter().map(|m| fancy_regex::escape(m)).collect::<Vec<_>>().join("|");
        Locale {
            dmy: Regex::new(&format!(r"(?i)(?<!\d)(\d{{1,2}})\s+({names})\w*\.?(?:\s+(\d{{4}}))?")).unwrap(),
            my: Regex::new(&format!(r"(?i)(?<!\d\s)\b({names})\w*\s+(\d{{4}})\b")).unwrap(),
            iso: Regex::new(r"(?<!\d)(\d{4})-(\d{2})-(\d{2})(?!\d)").unwrap(),
            months: months.iter().map(|m| m.to_lowercase()).collect(),
            weekdays,
        }
    }

    fn month(&self, word: &str) -> Option<u32> {
        let w = word.to_lowercase();
        self.months.iter().position(|m| w.starts_with(m.as_str())).map(|i| i as u32 + 1)
    }

    /// (byte position, date) for every date found in `text`, in text order.
    pub fn find_all(&self, text: &str, reference: NaiveDate) -> Vec<(usize, NaiveDate)> {
        let mut found = vec![];
        let mut taken: Vec<std::ops::Range<usize>> = vec![];
        for c in self.iso.captures_iter(text).flatten() {
            let m = c.get(0).unwrap();
            let p = |i: usize| c[i].parse::<i64>().unwrap_or(0);
            if let Some(d) = NaiveDate::from_ymd_opt(p(1) as i32, p(2) as u32, p(3) as u32) {
                found.push((m.start(), d));
                taken.push(m.range());
            }
        }
        for c in self.dmy.captures_iter(text).flatten() {
            let m = c.get(0).unwrap();
            if taken.iter().any(|r| r.contains(&m.start())) {
                continue;
            }
            let Some(month) = self.month(&c[2]) else { continue };
            let day: u32 = c[1].parse().unwrap_or(0);
            let d = match c.get(3) {
                Some(y) => NaiveDate::from_ymd_opt(y.as_str().parse().unwrap_or(0), month, day),
                None => closest_year(day, month, reference),
            };
            if let Some(d) = d {
                found.push((m.start(), d));
                taken.push(m.range());
            }
        }
        for c in self.my.captures_iter(text).flatten() {
            let m = c.get(0).unwrap();
            if taken.iter().any(|r| r.contains(&m.start())) {
                continue;
            }
            if let Some(month) = self.month(&c[1]) {
                if let Some(d) = NaiveDate::from_ymd_opt(c[2].parse().unwrap_or(0), month, 1) {
                    found.push((m.start(), d));
                }
            }
        }
        found.sort();
        found
    }

    pub fn first(&self, text: &str, reference: NaiveDate) -> Option<NaiveDate> {
        self.find_all(text, reference).into_iter().next().map(|(_, d)| d)
    }

    pub fn label(&self, d: NaiveDate) -> String {
        let m = &self.months[d.month0() as usize];
        let mut cs = m.chars();
        let title = cs.next().map(|f| f.to_uppercase().collect::<String>() + cs.as_str()).unwrap_or_default();
        format!("{} {} {}", self.weekdays[d.weekday().num_days_from_monday() as usize], d.day(), title)
    }
}

fn closest_year(day: u32, month: u32, reference: NaiveDate) -> Option<NaiveDate> {
    (reference.year() - 1..=reference.year() + 1)
        .filter_map(|y| NaiveDate::from_ymd_opt(y, month, day))
        .min_by_key(|d| (*d - reference).num_days().abs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_dates() {
        let l = Locale::new(None, None);
        let r = NaiveDate::from_ymd_opt(2026, 12, 25).unwrap();
        assert_eq!(l.first("Fri 2 Jan", r), NaiveDate::from_ymd_opt(2027, 1, 2));
        assert_eq!(l.first("~3 Feb 2027", r), NaiveDate::from_ymd_opt(2027, 2, 3));
        assert_eq!(l.first("by Jun 2030", r), NaiveDate::from_ymd_opt(2030, 6, 1));
        assert_eq!(l.first("x 2027-01-15 y", r), NaiveDate::from_ymd_opt(2027, 1, 15));
        assert_eq!(l.label(r), "Fri 25 Dec");
    }
}
