//! English text to the sounds Kokoro speaks. Kokoro's own word list leaves out what it does not
//! know, without a word: names, numbers, "Spotify". A question such as "Pay $51.25 to Marta?"
//! must not lose the part that matters, so here every word gets some sound.

use std::collections::HashMap;
use std::path::Path;

use crate::{Result, err};

/// Words the list has wrong or misses, and the rules below would not find.
const OWN: [(&str, &str); 5] = [
    ("a", "ɐ"),
    ("gmail", "ʤˈiːmˌAl"),
    ("json", "ʤˈAsən"),
    ("wifi", "wˈIfˌI"),
    ("iphone", "ˈIfˌQn"),
];

pub struct English {
    words: HashMap<String, String>,
}

impl English {
    /// Reads Kokoro's word list: a word, then its sounds with spaces between them.
    pub fn load(file: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(file)
            .map_err(|e| err(format!("{} cannot be read: {e}", file.display())))?;
        Ok(Self::parse(&text))
    }

    fn parse(text: &str) -> Self {
        let mut words: HashMap<String, String> = text
            .lines()
            .filter_map(|l| l.split_once(' '))
            .map(|(w, s)| (w.to_string(), s.split(' ').collect()))
            .collect();
        words.extend(OWN.map(|(w, s)| (w.to_string(), s.to_string())));
        Self { words }
    }

    /// How `text` sounds, with the punctuation that makes the pauses.
    pub fn sounds(&self, text: &str) -> String {
        let mut out = String::new();
        for part in parts(text) {
            match part {
                Part::Pause(c) => out.push(c),
                Part::Word(w) => {
                    if !out.is_empty() {
                        out.push(' ');
                    }
                    out.push_str(&self.word(&w));
                }
            }
        }
        out
    }

    fn word(&self, word: &str) -> String {
        let low = word.to_lowercase();
        if let Some(s) = self.words.get(&low) {
            return s.clone();
        }
        if let Some(s) = self.ending(&low) {
            return s;
        }
        let letters = low.chars().filter(|c| c.is_alphabetic()).count();
        let shouted = letters > 1 && !word.chars().any(char::is_lowercase);
        if letters <= 3 || (shouted && letters <= 5) || !low.contains(is_vowel) {
            return self.spelled(&low);
        }
        self.two_words(&low).unwrap_or_else(|| by_letters(&low))
    }

    /// `renamed`, `downloads`, `Marta's`: a known word and an ending.
    fn ending(&self, w: &str) -> Option<String> {
        let get = |stem: &str| self.words.get(stem).filter(|_| stem.len() > 2);
        if let Some(stem) = w.strip_suffix("'s").or_else(|| w.strip_suffix('s')) {
            let s = get(stem)
                .cloned()
                .or_else(|| w.ends_with("'s").then(|| self.word(stem)))?;
            let hiss = s.ends_with(['s', 'z', 'ʃ', 'ʒ', 'ʧ', 'ʤ']);
            let hard = s.ends_with(['p', 't', 'k', 'f', 'θ']);
            return Some(
                s + if hiss {
                    "ɪz"
                } else if hard {
                    "s"
                } else {
                    "z"
                },
            );
        }
        if let Some(stem) = w.strip_suffix("ed") {
            let s = get(stem).or_else(|| get(&w[..w.len() - 1]))?;
            let td = s.ends_with(['t', 'd']);
            let hard = s.ends_with(['p', 'k', 'f', 's', 'ʃ', 'ʧ', 'θ']);
            return Some(
                s.clone()
                    + if td {
                        "ɪd"
                    } else if hard {
                        "t"
                    } else {
                        "d"
                    },
            );
        }
        let stem = w.strip_suffix("ing")?;
        let s = get(stem).or_else(|| get(&format!("{stem}e")))?;
        Some(s.clone() + "ɪŋ")
    }

    /// `wingmode`: two known words written as one. The most even cut wins.
    fn two_words(&self, w: &str) -> Option<String> {
        let mut cuts: Vec<usize> = w
            .char_indices()
            .map(|(i, _)| i)
            .filter(|i| *i >= 3 && w.len() - i >= 3)
            .collect();
        cuts.sort_by_key(|i| (w.len() / 2).abs_diff(*i));
        cuts.into_iter().find_map(|i| {
            let (a, b) = (self.words.get(&w[..i])?, self.words.get(&w[i..])?);
            Some(format!("{a}{}", b.replace('ˈ', "ˌ")))
        })
    }

    fn spelled(&self, w: &str) -> String {
        w.chars()
            .filter(|c| c.is_alphanumeric())
            .map(|c| match c {
                // The list has the article, not the letter.
                'a' => "ˈA".to_string(),
                _ => self
                    .words
                    .get(c.encode_utf8(&mut [0; 4]) as &str)
                    .cloned()
                    .unwrap_or_default(),
            })
            .collect::<Vec<_>>()
            .join(" ")
    }
}

enum Part {
    Word(String),
    Pause(char),
}

/// The words of `text` as they are said, and its pauses.
fn parts(text: &str) -> Vec<Part> {
    let c: Vec<char> = text.chars().map(plain).collect();
    let mut out = Vec::new();
    let say = |out: &mut Vec<Part>, words: &str| {
        out.extend(words.split(' ').map(|w| Part::Word(w.into())));
    };
    let mut i = 0;
    while i < c.len() {
        let next = c.get(i + 1).copied().unwrap_or(' ');
        let inside = i > 0 && c[i - 1].is_alphanumeric() && next.is_alphanumeric();
        match c[i] {
            '0'..='9' => i = number(&c, i, "", &mut out),
            '$' | '£' | '€' | '₹' if next.is_ascii_digit() => {
                let unit = match c[i] {
                    '$' => "dollar",
                    '£' => "pound",
                    '€' => "euro",
                    _ => "rupee",
                };
                i = number(&c, i + 1, unit, &mut out);
            }
            x if x.is_alphabetic() => {
                let from = i;
                i += 1;
                while i < c.len()
                    && (c[i].is_alphabetic()
                        || c[i] == '\'' && c.get(i + 1).is_some_and(|n| n.is_alphabetic()))
                    // `WhatsApp`, `GitHub`: a word begins at the capital.
                    && !(c[i].is_uppercase() && c[i - 1].is_lowercase())
                {
                    i += 1;
                }
                out.push(Part::Word(c[from..i].iter().collect()));
            }
            x => {
                match x {
                    '.' if inside => say(&mut out, "dot"),
                    '.' | ',' | '!' | '?' | ';' | ':' | '…' | '—' => out.push(Part::Pause(x)),
                    '\n' | '(' | ')' => out.push(Part::Pause(',')),
                    '–' | '-' if !inside && next == ' ' => out.push(Part::Pause('—')),
                    '@' => say(&mut out, "at"),
                    '&' => say(&mut out, "and"),
                    '+' => say(&mut out, "plus"),
                    '=' => say(&mut out, "equals"),
                    '%' => say(&mut out, "percent"),
                    '#' => say(&mut out, "number"),
                    '/' | '\\' if inside => say(&mut out, "slash"),
                    _ => {}
                }
                i += 1;
            }
        }
    }
    out
}

/// Says the number at `c[i]`, an amount of `unit` if there is one. Returns where it ends.
fn number(c: &[char], mut i: usize, unit: &str, out: &mut Vec<Part>) -> usize {
    let digits = |mut i: usize| {
        let from = i;
        while c.get(i).is_some_and(char::is_ascii_digit) {
            i += 1;
        }
        (c[from..i].iter().collect::<String>(), i)
    };
    let digit_at = |i: usize| c.get(i).is_some_and(char::is_ascii_digit);
    let start = i;
    let (mut whole, end) = digits(i);
    i = end;
    let mut grouped = false;
    while c.get(i) == Some(&',') && (1..=3).all(|k| digit_at(i + k)) && !digit_at(i + 4) {
        whole.extend(&c[i + 1..i + 4]);
        i += 4;
        grouped = true;
    }
    let mut words = Vec::new();
    let alone = start == 0 || !matches!(c[start - 1], '.' | ':' | '-' | '/');
    if unit.is_empty() && c.get(i) == Some(&':') && digit_at(i + 1) && digit_at(i + 2) {
        let (minutes, end) = digits(i + 1);
        i = end;
        words.push(spoken(&whole));
        match minutes.as_str() {
            "00" => words.push("o'clock".into()),
            m if m.starts_with('0') => words.push(format!("oh {}", spoken(&m[1..]))),
            m => words.push(spoken(m)),
        }
        // "3:00 PM" is not "three o'clock PM".
        let rest: String = c[i..].iter().take(3).collect::<String>().to_lowercase();
        if minutes == "00" && matches!(rest.trim_start().get(..1), Some("a" | "p")) {
            words.pop();
        }
    } else if c.get(i) == Some(&'.') && digit_at(i + 1) {
        let (after, end) = digits(i + 1);
        i = end;
        if !unit.is_empty() && after.len() == 2 {
            words.push(amount(&whole, unit));
            words.push(format!("and {}", spoken(after.trim_start_matches('0'))));
        } else {
            words.push(format!("{} point {}", spoken(&whole), one_by_one(&after)));
            if !unit.is_empty() {
                words.push(format!("{unit}s"));
            }
        }
    } else if !unit.is_empty() {
        words.push(amount(&whole, unit));
    } else {
        let ending: String = c[i..].iter().take(2).collect::<String>().to_lowercase();
        let ends_there = !c.get(i + 2).is_some_and(|x| x.is_alphanumeric());
        if ends_there && matches!(ending.as_str(), "st" | "nd" | "rd" | "th") {
            i += 2;
            words.push(ordinal(&whole));
        } else if alone && !grouped && matches!(whole.as_bytes(), [b'1' | b'2', _, _, _]) {
            words.push(year(&whole));
        } else {
            words.push(spoken(&whole));
        }
    }
    out.extend(
        words
            .join(" ")
            .split_whitespace()
            .map(|w| Part::Word(w.into())),
    );
    i
}

fn amount(n: &str, unit: &str) -> String {
    let s = if n == "1" { "" } else { "s" };
    format!("{} {unit}{s}", spoken(n))
}

const ONES: [&str; 20] = [
    "zero",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "ten",
    "eleven",
    "twelve",
    "thirteen",
    "fourteen",
    "fifteen",
    "sixteen",
    "seventeen",
    "eighteen",
    "nineteen",
];
const TENS: [&str; 10] = [
    "", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
];

/// A number in words. Very long ones, and those that begin with a zero, digit by digit.
fn spoken(n: &str) -> String {
    match n.parse::<u64>() {
        Ok(v) if n.len() <= 12 && (n == "0" || !n.starts_with('0')) => in_words(v),
        _ => one_by_one(n),
    }
}

fn one_by_one(n: &str) -> String {
    let digit = |b: u8| ONES[usize::from(b - b'0')];
    n.bytes().map(digit).collect::<Vec<_>>().join(" ")
}

fn in_words(n: u64) -> String {
    let and = |head: String, rest: u64, link: &str| match rest {
        0 => head,
        r => format!("{head}{link}{}", in_words(r)),
    };
    match n {
        0..20 => ONES[n as usize].into(),
        20..100 => and(TENS[n as usize / 10].into(), n % 10, " "),
        100..1000 => and(format!("{} hundred", in_words(n / 100)), n % 100, " and "),
        _ => {
            let (size, name) = match n {
                1_000..1_000_000 => (1_000, "thousand"),
                1_000_000..1_000_000_000 => (1_000_000, "million"),
                _ => (1_000_000_000, "billion"),
            };
            let link = if n % size < 100 { " and " } else { " " };
            and(format!("{} {name}", in_words(n / size)), n % size, link)
        }
    }
}

fn year(n: &str) -> String {
    let (a, b) = n.split_at(2);
    match (a, b) {
        (_, "00") if a.ends_with('0') => spoken(n),
        ("20", b) if b.starts_with('0') => spoken(n),
        (a, "00") => format!("{} hundred", spoken(a)),
        (a, b) if b.starts_with('0') => format!("{} oh {}", spoken(a), spoken(&b[1..])),
        (a, b) => format!("{} {}", spoken(a), spoken(b)),
    }
}

fn ordinal(n: &str) -> String {
    let words = spoken(n);
    let (head, last) = words
        .rsplit_once(' ')
        .map_or(("", &*words), |(h, l)| (h, l));
    let last = match last {
        "one" => "first".into(),
        "two" => "second".into(),
        "three" => "third".into(),
        "five" => "fifth".into(),
        "eight" => "eighth".into(),
        "nine" => "ninth".into(),
        "twelve" => "twelfth".into(),
        l => match l.strip_suffix('y') {
            Some(l) => format!("{l}ieth"),
            None => format!("{l}th"),
        },
    };
    format!("{head} {last}").trim_start().into()
}

fn is_vowel(c: char) -> bool {
    matches!(c, 'a' | 'e' | 'i' | 'o' | 'u' | 'y')
}

/// The letter without its accent, and typographic quotes as plain ones.
fn plain(c: char) -> char {
    const FROM: &str =
        "áàâäãåāéèêëēėíìîïīóòôöõøōúùûüūñńçćčšśžźżýÿłďťřğşßÁÀÂÄÃÅÉÈÊËÍÎÓÒÔÖÕØÚÙÛÜÑÇČŠŚŽŹŻŁ’";
    const TO: &str =
        "aaaaaaaeeeeeeiiiiiooooooouuuuunncccsszzzyyldtrgssAAAAAAEEEEIIOOOOOOUUUUNCCSSZZZL'";
    FROM.chars()
        .position(|f| f == c)
        .and_then(|i| TO.chars().nth(i))
        .unwrap_or(c)
}

/// A name nobody listed, by the usual sound of its letters.
fn by_letters(w: &str) -> String {
    /// Longer spellings first. The sounds of vowels begin with one.
    const RULES: [(&str, &str); 56] = [
        ("tion", "ʃən"),
        ("igh", "I"),
        ("sch", "ʃ"),
        ("sh", "ʃ"),
        ("ch", "ʧ"),
        ("th", "θ"),
        ("ph", "f"),
        ("ck", "k"),
        ("ng", "ŋ"),
        ("qu", "kw"),
        ("wh", "w"),
        ("gh", "ɡ"),
        ("kh", "k"),
        ("dh", "d"),
        ("bh", "b"),
        ("ee", "iː"),
        ("ea", "iː"),
        ("ie", "iː"),
        ("oo", "uː"),
        ("ou", "uː"),
        ("ow", "Q"),
        ("ai", "A"),
        ("ay", "A"),
        ("ei", "A"),
        ("ey", "A"),
        ("oi", "Y"),
        ("oy", "Y"),
        ("au", "ɔː"),
        ("aw", "ɔː"),
        ("ar", "ɑː"),
        ("or", "ɔː"),
        ("er", "ə"),
        ("ir", "ɜː"),
        ("ur", "ɜː"),
        ("aa", "ɑː"),
        ("a", "a"),
        ("b", "b"),
        ("d", "d"),
        ("e", "ɛ"),
        ("f", "f"),
        ("g", "ɡ"),
        ("h", "h"),
        ("i", "ɪ"),
        ("j", "ʤ"),
        ("k", "k"),
        ("l", "l"),
        ("m", "m"),
        ("n", "n"),
        ("o", "ɒ"),
        ("p", "p"),
        ("q", "k"),
        ("r", "ɹ"),
        ("s", "s"),
        ("t", "t"),
        ("u", "ʊ"),
        ("v", "v"),
    ];
    let mut sounds: Vec<(&str, bool)> = Vec::new();
    let mut rest = w;
    let mut before = ' ';
    while let Some(c) = rest.chars().next() {
        let after = rest.chars().nth(1);
        let (len, sound) = match (c, after) {
            // `ll`, `tt`: once.
            (c, Some(n)) if c == n && !is_vowel(c) => (c.len_utf8(), ""),
            ('e', None) if sounds.iter().any(|s| s.1) && !is_vowel(before) => (1, ""),
            ('a', None) => (1, "ə"),
            ('i', None) => (1, "i"),
            ('o', None) => (1, "Q"),
            ('u', None) => (1, "uː"),
            ('y', Some(n)) if is_vowel(n) => (1, "j"),
            ('y', _) => (1, "i"),
            ('c', Some('e' | 'i' | 'y')) => (1, "s"),
            ('c', Some('h')) => (2, "ʧ"),
            ('c', Some('k')) => (2, "k"),
            ('c', _) => (1, "k"),
            ('w', _) => (1, "w"),
            ('x', _) => (1, "ks"),
            ('z', _) => (1, "z"),
            _ => RULES
                .iter()
                .find(|(l, _)| rest.starts_with(l))
                .map_or((c.len_utf8(), ""), |(l, s)| (l.len(), *s)),
        };
        if !sound.is_empty() {
            let vowel = sound.starts_with([
                'a', 'A', 'e', 'ɛ', 'i', 'ɪ', 'I', 'ɒ', 'ɔ', 'Q', 'ɑ', 'u', 'ʊ', 'ə', 'ɜ', 'Y',
            ]);
            sounds.push((sound, vowel));
        }
        before = c;
        rest = &rest[len..];
    }
    let vowels: Vec<usize> = (0..sounds.len()).filter(|i| sounds[*i].1).collect();
    let back = if w.ends_with('y') { 3 } else { 2 };
    let stressed = vowels
        .len()
        .checked_sub(back)
        .or(Some(0))
        .and_then(|i| vowels.get(i));
    let mut out = String::new();
    for (i, (s, _)) in sounds.iter().enumerate() {
        if Some(&i) == stressed {
            out.push('ˈ');
        }
        out.push_str(s);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(text: &str) -> String {
        parts(text)
            .into_iter()
            .map(|p| match p {
                Part::Word(w) => w,
                Part::Pause(c) => c.to_string(),
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn numbers_times_and_money_become_words() {
        for (text, words) in [
            (
                "It costs $51.25.",
                "It costs fifty one dollars and twenty five .",
            ),
            ("$1", "one dollar"),
            ("£1.05", "one pound and five"),
            ("at 3:45 PM", "at three forty five PM"),
            ("at 9:05", "at nine oh five"),
            ("at 3:00 pm", "at three pm"),
            ("at 7:00", "at seven o'clock"),
            ("12 January 2027", "twelve January twenty twenty seven"),
            ("in 1905", "in nineteen oh five"),
            ("in 2000", "in two thousand"),
            (
                "1,234 files",
                "one thousand two hundred and thirty four files",
            ),
            ("version 0.2.1", "version zero point two dot one"),
            ("the 21st", "the twenty first"),
            ("30th", "thirtieth"),
            ("50%", "fifty percent"),
            ("007", "zero zero seven"),
            ("99999999999999999999999", &["nine"; 23].join(" ")),
        ] {
            assert_eq!(said(text), words, "{text}");
        }
    }

    #[test]
    fn files_and_apps_come_apart_as_they_are_said() {
        assert_eq!(said("zakupy.txt"), "zakupy dot txt");
        assert_eq!(said("Open WhatsApp, GitHub"), "Open Whats App , Git Hub");
        assert_eq!(said("me@site.com"), "me at site dot com");
        assert_eq!(said("Done - it’s saved"), "Done — it's saved");
    }

    #[test]
    fn no_word_is_silent() {
        let e = English::parse(
            "wing w ˈ ɪ ŋ\nmode m ˈ Q d\nrename ɹ i ː n ˈ A m\nwhat w ˈ ɒ t\nt t ˈ i ː\nx ˈ ɛ k s\n",
        );
        assert_eq!(e.sounds("Wingmode"), "wˈɪŋmˌQd");
        assert_eq!(e.sounds("renamed"), "ɹiːnˈAmd");
        assert_eq!(e.sounds("whats"), "wˈɒts");
        assert_eq!(e.sounds("txt!"), "tˈiː ˈɛks tˈiː!");
        assert_eq!(e.sounds("Spotify"), "spˈɒtɪfi");
        assert_eq!(e.sounds("Marta"), "mˈɑːtə");
        assert_eq!(e.sounds("Rithish"), "ɹˈɪθɪʃ");
        for w in [
            "Zażółć",
            "Xiomara",
            "Kubernetes",
            "naïve",
            "Oyelaran",
            "Marta's",
        ] {
            assert!(e.sounds(w).chars().count() > 2, "{w}");
        }
    }
}
