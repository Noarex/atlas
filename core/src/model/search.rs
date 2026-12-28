//! Search in the text of the notes: every word on one line, case and accents ignored.

use super::*;

/// One plain character per character, so places in the folded line are places in the line itself.
fn fold(c: char) -> char {
    match c.to_lowercase().next().unwrap_or(c) {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => 'a',
        'ç' | 'ć' | 'č' => 'c',
        'ď' | 'đ' => 'd',
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ę' | 'ě' => 'e',
        'ğ' => 'g',
        'ì' | 'í' | 'î' | 'ï' | 'ī' | 'ı' => 'i',
        'ł' | 'ľ' => 'l',
        'ñ' | 'ń' | 'ň' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ő' => 'o',
        'ř' => 'r',
        'ś' | 'ş' | 'š' | 'ș' => 's',
        'ť' | 'ţ' | 'ț' => 't',
        'ù' | 'ú' | 'û' | 'ü' | 'ū' | 'ů' | 'ű' => 'u',
        'ý' | 'ÿ' => 'y',
        'ź' | 'ż' | 'ž' => 'z',
        l => l,
    }
}

const NOTES: usize = 30;
const LINES: usize = 3;
/// Characters shown before the match, and in all.
const SHOWN: (usize, usize) = (50, 170);

/// Notes whose name has every word first, then the others, both newest first.
pub fn search_notes(vault: &Vault, q: &str) -> Vec<Value> {
    let words: Vec<String> = q.split_whitespace().take(8).map(|w| w.chars().map(fold).collect()).collect();
    if words.iter().map(|w| w.chars().count()).sum::<usize>() < 2 {
        return vec![];
    }
    let all_in = |t: &str| words.iter().all(|w| t.contains(w.as_str()));
    let mut out = vec![];
    for rel in vault.notes("", usize::MAX) {
        let name: String = rel.strip_suffix(".md").unwrap_or(&rel).rsplit('/').next().unwrap_or("").chars().map(fold).collect();
        let named = all_in(&name);
        let Some(text) = vault.read_fresh(&rel) else { continue };
        let folded: String = text.chars().map(fold).collect();
        if !named && !all_in(&folded) {
            continue;
        }
        let mut lines = vec![];
        for (line, plain) in text.lines().zip(folded.lines()) {
            if all_in(plain) {
                let at = words.iter().filter_map(|w| plain.find(w.as_str())).min().unwrap_or(0);
                let at = plain[..at].chars().count();
                let from = if at > SHOWN.0 + 10 { at - SHOWN.0 } else { 0 };
                let part: String = line.chars().skip(from).take(SHOWN.1).collect();
                lines.push(format!("{}{}", if from > 0 { "… " } else { "" }, md::plain(part.trim())));
                if lines.len() == LINES {
                    break;
                }
            }
        }
        if named || !lines.is_empty() {
            let time = vault.stamp(&rel).and_then(|s| s.1);
            out.push((named, time, json!({ "path": rel, "lines": lines })));
        }
    }
    out.sort_by_key(|x| std::cmp::Reverse((x.0, x.1)));
    out.into_iter().take(NOTES).map(|x| x.2).collect()
}
