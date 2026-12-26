//! Find dates written the way people write them in notes: ISO dates
//! (2027-01-15) and day-month(-year) text in the configured language
//! ("15 Jan 2027", "Fri 25 Dec"). When the year is missing, the date closest
//! to the reference day is chosen. All-number dates (04/05/2027) are read only when the
//! config says which comes first, the day or the month.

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
    /// "Jan 4, 2027": only with English month names
    mdy: Option<Regex>,
    /// 04/05/2027, 4.5.27
    num: Regex,
    /// what comes first in an all-number date (None: such dates are not read)
    day_first: Option<bool>,
}

impl Locale {
    pub fn new(months: Option<Vec<String>>, weekdays: Option<Vec<String>>) -> Self {
        let months = months.filter(|m| m.len() == 12);
        let english = months.is_none();
        let months = months
            .unwrap_or_else(|| ENGLISH_MONTHS.iter().map(|s| s.to_string()).collect());
        let weekdays = weekdays
            .filter(|w| w.len() == 7)
            .unwrap_or_else(|| ENGLISH_WEEKDAYS.iter().map(|s| s.to_string()).collect());
        // English names are matched whole ("2 marathons" is not 2 March). Names from the config
        // may have an ending ("4 Ocak'ta").
        let names = if english {
            r"jan(?:uary)?|feb(?:ruary)?|mar(?:ch)?|apr(?:il)?|may|june?|july?|aug(?:ust)?|sept?(?:ember)?|oct(?:ober)?|nov(?:ember)?|dec(?:ember)?".to_string()
        } else {
            months.iter().map(|m| fancy_regex::escape(m)).collect::<Vec<_>>().join("|")
        };
        let end = if english { r"\b" } else { r"\w*" };
        Locale {
            dmy: Regex::new(&format!(r"(?i)(?<!\d)(\d{{1,2}})(?:st|nd|rd|th)?\s+({names}){end}\.?(?:,?\s+(\d{{4}}))?")).unwrap(),
            my: Regex::new(&format!(r"(?i)(?<!\d\s)\b({names}){end}\.?\s+(\d{{4}})\b")).unwrap(),
            mdy: english.then(|| Regex::new(&format!(r"(?i)\b({names})\.?\s+(\d{{1,2}})(?:st|nd|rd|th)?(?![\d:])(?:,?\s+(\d{{4}})\b)?")).unwrap()),
            num: Regex::new(r"(?<![\d./-])(\d{1,2})([./-])(\d{1,2})\2(\d{4}|\d{2})(?![\d./-]*\d)").unwrap(),
            day_first: None,
            iso: Regex::new(r"(?<!\d)(\d{4})-(\d{2})-(\d{2})(?!\d)").unwrap(),
            months: months.iter().map(|m| m.to_lowercase()).collect(),
            weekdays,
        }
    }

    /// `date_order`: "dmy" or "mdy" makes 04/05/2027 readable.
    pub fn with_order(mut self, order: Option<&str>) -> Self {
        self.day_first = order.and_then(|o| match o { "dmy" => Some(true), "mdy" => Some(false), _ => None });
        self
    }

    /// Does this text hold an all-number date, readable or not?
    pub fn has_numeric(&self, text: &str) -> bool {
        self.num.is_match(text).unwrap_or(false)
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
        for c in self.mdy.iter().flat_map(|r| r.captures_iter(text)).flatten() {
            let m = c.get(0).unwrap();
            if taken.iter().any(|r| r.contains(&m.start())) {
                continue;
            }
            let Some(month) = self.month(&c[1]) else { continue };
            let day: u32 = c[2].parse().unwrap_or(0);
            let d = match c.get(3) {
                Some(y) => NaiveDate::from_ymd_opt(y.as_str().parse().unwrap_or(0), month, day),
                None => closest_year(day, month, reference),
            };
            if let Some(d) = d {
                found.push((m.start(), d));
                taken.push(m.range());
            }
        }
        for c in self.num.captures_iter(text).flatten() {
            let Some(day_first) = self.day_first else { break };
            let p = |i: usize| c[i].parse::<u32>().unwrap_or(0);
            let (day, month) = if day_first { (p(1), p(3)) } else { (p(3), p(1)) };
            let year = if c[4].len() == 2 { 2000 + p(4) } else { p(4) };
            if let Some(d) = NaiveDate::from_ymd_opt(year as i32, month, day) {
                found.push((c.get(0).unwrap().start(), d));
            }
        }
        for c in self.my.captures_iter(text).flatten() {
            let m = c.get(0).unwrap();
            if taken.iter().any(|r| r.contains(&m.start())) {
                continue;
            }
            if let Some(month) = self.month(&c[1])
                && let Some(d) = NaiveDate::from_ymd_opt(c[2].parse().unwrap_or(0), month, 1) {
                    found.push((m.start(), d));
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

    #[test]
    fn month_first_and_words_that_only_look_like_months() {
        let l = Locale::new(None, None);
        let r = NaiveDate::from_ymd_opt(2027, 1, 4).unwrap();
        let day = |y, m, d| NaiveDate::from_ymd_opt(y, m, d);
        for (text, want) in [
            ("Jan 14", day(2027, 1, 14)), ("January 20, 2027", day(2027, 1, 20)), ("Sept 3rd", day(2026, 9, 3)),
            ("14 January", day(2027, 1, 14)), ("4 Jan 15:00", day(2027, 1, 4)), ("Jan 15:00", None),
            ("2 marathons", None), ("3 decks", None), ("5 separate", None), ("31 Feb", None), ("Jun 2030", day(2030, 6, 1)),
        ] {
            assert_eq!(l.first(text, r), want, "{text}");
        }
        let tr = "Oca Şub Mar Nis May Haz Tem Ağu Eyl Eki Kas Ara".split(' ').map(String::from).collect();
        let l = Locale::new(Some(tr), None);
        assert_eq!((l.first("4 Ocak'ta", r), l.first("ara 2 blok", r)), (day(2027, 1, 4), None));
    }

    #[test]
    fn number_dates_need_an_order() {
        let r = NaiveDate::from_ymd_opt(2027, 1, 4).unwrap();
        let read = |o: Option<&str>, t: &str| Locale::new(None, None).with_order(o).first(t, r);
        assert_eq!(read(None, "04/05/2027"), None);
        assert_eq!(read(Some("dmy"), "04/05/2027"), NaiveDate::from_ymd_opt(2027, 5, 4));
        assert_eq!(read(Some("mdy"), "4-5-27"), NaiveDate::from_ymd_opt(2027, 4, 5));
        assert_eq!(read(Some("dmy"), "2027-01-15"), NaiveDate::from_ymd_opt(2027, 1, 15));
        assert_eq!(read(Some("dmy"), "v 1.2.3.4 or 12/13/2027"), None);
        assert!(Locale::new(None, None).has_numeric("4.5.2027"));
    }
}
