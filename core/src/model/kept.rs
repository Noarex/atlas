//! What was worked out from a note is kept with the note's text, so a rebuild repeats only what
//! belongs to the notes that changed. Nothing here has to be thrown away by hand: a changed file
//! gets a new `Text`, and with the old one everything made from it is gone. The day and the
//! locale are the only other things a result may depend on; the settings are part of its key.

use super::*;
use std::any::Any;

/// The text of a note (or of one section), and what was made from it.
#[derive(Default)]
pub struct Text {
    pub text: Rc<String>,
    memo: RefCell<Memo>,
}

#[derive(Default)]
struct Memo {
    /// the day and the locale everything in `made` belongs to
    under: Option<(NaiveDate, Rc<Locale>)>,
    made: HashMap<String, Made>,
}

/// A result, with the warnings that came up while making it: they are repeated every time.
#[derive(Clone)]
struct Made {
    value: Rc<dyn Any>,
    warned: Rc<Vec<String>>,
    lost: usize,
}

/// More results than this for one text: the config was edited many times, start over.
const MAX_KEPT: usize = 1000;

impl Text {
    pub fn new(text: Rc<String>) -> Rc<Text> {
        Rc::new(Text { text, memo: RefCell::default() })
    }
}

impl std::ops::Deref for Text {
    type Target = str;
    fn deref(&self) -> &str {
        &self.text
    }
}

impl Ctx<'_> {
    /// `make()`, or what it gave last time for the same text, day and locale. `what` names the
    /// kind of result (one type each); `key` has to hold every setting that `make` looks at.
    pub(super) fn kept<T: 'static>(&self, text: &Text, what: &'static str, key: &str, make: impl FnOnce() -> T) -> Rc<T> {
        let key = format!("{what}\0{key}");
        let hit = {
            let mut memo = text.memo.borrow_mut();
            if !memo.under.as_ref().is_some_and(|(day, l)| *day == self.today && Rc::ptr_eq(l, &self.locale)) {
                *memo = Memo { under: Some((self.today, self.locale.clone())), made: HashMap::new() };
            }
            memo.made.get(&key).cloned()
        };
        let made = hit.unwrap_or_else(|| {
            let (drift, lost) = (self.drift.take(), self.lost.replace(0));
            let value = Rc::new(make());
            let made = Made { value, warned: Rc::new(self.drift.replace(drift)), lost: self.lost.replace(lost) };
            let mut memo = text.memo.borrow_mut();
            if memo.made.len() >= MAX_KEPT {
                memo.made.clear();
            }
            memo.made.insert(key, made.clone());
            made
        });
        for w in made.warned.iter() {
            self.warn(w.clone());
        }
        self.lost.set(self.lost.get() + made.lost);
        made.value.downcast().expect("one type per kind of result")
    }

    /// `kept` for one entry of the config that names a `file`: made again when that note changes.
    /// Without a readable note there is nothing to keep it with. `more`: what `make` looks at
    /// besides the entry itself.
    pub(super) fn kept_for<T: 'static>(&self, what: &'static str, spec: &Value, more: &str, make: impl FnOnce() -> T) -> Rc<T> {
        match s(spec, "file").and_then(|f| self.vault.text(f)) {
            Some(text) => self.kept(&text, what, &format!("{spec}{more}"), make),
            None => Rc::new(make()),
        }
    }
}

/// One log line of a daily note.
#[derive(Debug, Clone)]
pub struct Line {
    pub time: String,
    pub text: String,
}

/// The lines a pattern was found in, by place in the log.
type Hits = Vec<(usize, Hit)>;

/// The log of one daily note, and which of its lines each pattern of the config finds.
pub struct Log {
    pub lines: Vec<Line>,
    found: RefCell<HashMap<String, Rc<Hits>>>,
}

impl Log {
    pub fn new(lines: Vec<Line>) -> Log {
        Log { lines, found: RefCell::default() }
    }

    /// The lines (by index) that `pattern` matches, in order. `rx` is that pattern, compiled.
    pub(super) fn find(&self, pattern: &str, rx: &Regex) -> Rc<Hits> {
        let mut found = self.found.borrow_mut();
        if let Some(hits) = found.get(pattern) {
            return hits.clone();
        }
        if found.len() >= MAX_KEPT {
            found.clear();
        }
        let hits: Vec<_> = self.lines.iter().enumerate().filter_map(|(i, l)| Some((i, search(rx, &l.text)?))).collect();
        let hits = Rc::new(hits);
        found.insert(pattern.to_string(), hits.clone());
        hits
    }
}
