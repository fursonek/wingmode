//! Finding the words the rules know in the names of controls and windows, in any language.

use crate::lists::*;

/// Lowercase, without hidden characters, with plain apostrophes.
pub(crate) fn norm(s: &str) -> String {
    wingmode_core::strip_format_chars(s)
        .trim()
        .to_lowercase()
        .replace(['\u{2019}', '\u{2018}'], "'")
}

/// Scripts written without spaces: a word's end cannot be told from the next character.
fn unspaced(w: &str) -> bool {
    w.chars().any(|c| {
        matches!(c, '\u{3040}'..='\u{30FF}' | '\u{3400}'..='\u{9FFF}' | '\u{AC00}'..='\u{D7AF}')
    })
}

fn ends_word(rest: &str) -> bool {
    rest.chars().next().is_none_or(|c| !c.is_alphanumeric())
}

/// Whether `name` starts with one of `words` as a whole word or phrase, past any icon or
/// symbol in front of it.
pub(crate) fn names(name: &str, words: &[&'static str]) -> Option<&'static str> {
    let n = norm(name);
    let n = n.trim_start_matches(|c: char| !c.is_alphanumeric());
    words.iter().copied().find(|w| {
        n.strip_prefix(w)
            .is_some_and(|rest| unspaced(w) || ends_word(rest))
    })
}

/// Whether the whole of `name` is one of `words`.
pub(crate) fn is_exactly(name: &str, words: &[&'static str]) -> Option<&'static str> {
    let n = norm(name);
    let n = n.trim_matches(|c: char| !c.is_alphanumeric());
    words.iter().copied().find(|w| *w == n)
}

/// Whether `text` has one of `words` anywhere, as whole words; `delet*` matches the start of
/// a word.
pub(crate) fn mentions(text: &str, words: &[&'static str]) -> Option<&'static str> {
    let t = norm(text);
    words.iter().copied().find(|w| {
        let (stem, open) = match w.strip_suffix('*') {
            Some(s) => (s, true),
            None => (*w, false),
        };
        t.match_indices(stem).any(|(i, _)| {
            unspaced(stem)
                || (t[..i]
                    .chars()
                    .next_back()
                    .is_none_or(|c| !c.is_alphanumeric())
                    && (open || ends_word(&t[i + stem.len()..])))
        })
    })
}

pub(crate) fn denied_word(s: &str) -> Option<&'static str> {
    let s = norm(s);
    DENY_WORDS.iter().copied().find(|w| s.contains(w))
}

/// Whether a button called `name` ("OK", "Yes", "Next") says nothing about what it does, so
/// the words around it have to.
pub fn is_plain_answer(name: &str) -> bool {
    names(name, CONFIRM_WORDS).is_some()
}
