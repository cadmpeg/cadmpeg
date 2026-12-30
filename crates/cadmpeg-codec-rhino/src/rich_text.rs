// SPDX-License-Identifier: Apache-2.0
//! The characters that a Rhino text shows.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

/// The Windows-1252 characters of the bytes 0x80 to 0x9f. The code page gives
/// five of the bytes no character.
const HIGH: [Option<char>; 32] = [
    Some('€'),
    None,
    Some('‚'),
    Some('ƒ'),
    Some('„'),
    Some('…'),
    Some('†'),
    Some('‡'),
    Some('ˆ'),
    Some('‰'),
    Some('Š'),
    Some('‹'),
    Some('Œ'),
    None,
    Some('Ž'),
    None,
    None,
    Some('‘'),
    Some('’'),
    Some('“'),
    Some('”'),
    Some('•'),
    Some('–'),
    Some('—'),
    Some('˜'),
    Some('™'),
    Some('š'),
    Some('›'),
    Some('œ'),
    None,
    Some('ž'),
    Some('Ÿ'),
];

const HIDDEN: [&str; 5] = ["fonttbl", "colortbl", "stylesheet", "info", "pict"];

pub(crate) fn plain(text: &str) -> Option<String> {
    let text = match text.find("{\\rtf") {
        Some(start) => Reader::new(&text[start..]).read()?,
        None => line_feeds(text),
    };
    Some(stacked_fractions(&text))
}

pub(crate) fn line_feeds(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

pub(crate) fn has_field(text: &str) -> bool {
    text.find("%<")
        .is_some_and(|start| text[start..].contains(">%"))
}

fn stacked_fractions(text: &str) -> String {
    let mut plain = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("[[") {
        let Some(len) = rest.get(start..).and_then(|tail| tail.find("]]")) else {
            break;
        };
        let (Some(body_start), Some(body_end)) = (start.checked_add(2), start.checked_add(len))
        else {
            break;
        };
        let Some(after_end) = body_end.checked_add(2) else {
            break;
        };
        let (Some(prefix), Some(body), Some(raw), Some(tail)) = (
            rest.get(..start),
            rest.get(body_start..body_end),
            rest.get(start..after_end),
            rest.get(after_end..),
        ) else {
            break;
        };
        let named = |delimiter| {
            body.strip_prefix(delimiter)
                .filter(|fraction| fraction.contains(delimiter))
                .map(|fraction| (fraction, delimiter))
        };
        let (body, delimiter) = named('/').or_else(|| named('|')).unwrap_or((body, '/'));
        plain.push_str(prefix);
        if body.contains(delimiter) {
            if plain.ends_with(|character: char| character.is_ascii_digit()) {
                plain.push(' ');
            }
            plain.push_str(&body.replacen(delimiter, "/", 1));
        } else {
            plain.push_str(raw);
        }
        rest = tail;
    }
    plain.push_str(rest);
    plain
}

#[derive(Clone, Copy)]
struct Group {
    hidden: bool,
    skip: usize,
}

struct Reader<'a> {
    rest: std::iter::Peekable<std::str::Chars<'a>>,
    plain: String,
    groups: Vec<Group>,
    fallback: usize,
    high_surrogate: Option<u16>,
    western: bool,
}

impl<'a> Reader<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            rest: text.chars().peekable(),
            plain: String::new(),
            groups: Vec::new(),
            fallback: 0,
            high_surrogate: None,
            western: true,
        }
    }

    fn read(mut self) -> Option<String> {
        while let Some(character) = self.rest.next() {
            match character {
                '{' => {
                    self.fallback = 0;
                    let group = self.group();
                    self.groups.push(group);
                }
                '}' => {
                    self.fallback = 0;
                    self.groups.pop()?;
                    if self.groups.is_empty() {
                        break;
                    }
                }
                '\r' | '\n' => {}
                '\\' => self.control()?,
                character => self.show(character),
            }
        }
        if !self.groups.is_empty() || self.high_surrogate.is_some() {
            return None;
        }
        if self.plain.ends_with('\n') {
            self.plain.pop();
        }
        Some(self.plain)
    }

    fn group(&self) -> Group {
        self.groups.last().copied().unwrap_or(Group {
            hidden: false,
            skip: 1,
        })
    }

    fn show(&mut self, character: char) {
        if let Some(next) = self.fallback.checked_sub(1) {
            self.fallback = next;
        } else if !self.group().hidden {
            self.plain.push(character);
        }
    }

    fn hide(&mut self) {
        if let Some(group) = self.groups.last_mut() {
            group.hidden = true;
        }
    }

    fn control(&mut self) -> Option<()> {
        let first = self.rest.next()?;
        if !first.is_ascii_alphabetic() {
            match first {
                '\'' => {
                    let high = self.rest.next()?.to_digit(16)?;
                    let low = self.rest.next()?.to_digit(16)?;
                    let byte = u8::try_from(high.checked_mul(16)?.checked_add(low)?).ok()?;
                    if self.fallback > 0 || self.group().hidden {
                        self.show(' ');
                    } else {
                        let character = self.character(byte)?;
                        self.show(character);
                    }
                }
                '~' => self.show('\u{a0}'),
                '_' => self.show('\u{2011}'),
                '*' => self.hide(),
                '-' | ':' | '|' => {}
                '\r' | '\n' => self.show('\n'),
                character => self.show(character),
            }
            return Some(());
        }
        let mut word = String::from(first);
        while let Some(letter) = self.rest.next_if(char::is_ascii_alphabetic) {
            word.push(letter);
        }
        let mut number = String::new();
        if let Some(sign) = self.rest.next_if_eq(&'-') {
            number.push(sign);
        }
        while let Some(digit) = self.rest.next_if(char::is_ascii_digit) {
            number.push(digit);
        }
        self.rest.next_if_eq(&' ');
        let number = number.parse::<i32>().ok();
        self.word(&word, number)
    }

    fn word(&mut self, word: &str, number: Option<i32>) -> Option<()> {
        match word {
            "par" | "line" | "sect" => self.show('\n'),
            "tab" => self.show('\t'),
            "lquote" => self.show('‘'),
            "rquote" => self.show('’'),
            "ldblquote" => self.show('“'),
            "rdblquote" => self.show('”'),
            "bullet" => self.show('•'),
            "endash" => self.show('–'),
            "emdash" => self.show('—'),
            "uc" => {
                let skip = usize::try_from(number?).ok()?;
                self.groups.last_mut()?.skip = skip;
            }
            "u" => self.unicode(number?)?,
            "ansicpg" => self.western &= number == Some(1252),
            "fcharset" => self.western &= matches!(number, Some(0 | 1)),
            word if HIDDEN.contains(&word) => self.hide(),
            _ => {}
        }
        Some(())
    }

    fn unicode(&mut self, number: i32) -> Option<()> {
        let unit = u16::try_from(number)
            .or_else(|_| i16::try_from(number).map(i16::cast_unsigned))
            .ok()?;
        self.fallback = 0;
        let units = match self.high_surrogate.take() {
            Some(high) => vec![high, unit],
            None => vec![unit],
        };
        if units.len() == 1 && (0xd800..0xdc00).contains(&unit) {
            self.high_surrogate = Some(unit);
        } else {
            for character in String::from_utf16(&units).ok()?.chars() {
                self.show(character);
            }
        }
        self.fallback = self.group().skip;
        Some(())
    }

    fn character(&self, byte: u8) -> Option<char> {
        match byte {
            0..=0x7f => Some(char::from(byte)),
            _ if !self.western => None,
            0x80..=0x9f => HIGH[usize::from(byte.checked_sub(0x80)?)],
            _ => Some(char::from(byte)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{has_field, plain};

    #[test]
    fn a_plain_text_keeps_its_lines() {
        assert_eq!(plain("one\r\ntwo\rthree"), Some("one\ntwo\nthree".into()));
        assert_eq!(plain("C:\\dir {x}"), Some("C:\\dir {x}".into()));
    }

    #[test]
    fn an_rtf_text_shows_its_characters_and_not_its_tables() {
        let text = "{\\rtf1\\ansi\\ansicpg1252\\deff0{\\fonttbl{\\f0 Arial;}}\
                    {\\colortbl ;\\red0\\green0\\blue0;}\r\n\
                    {\\*\\generator x;}\\f0\\fs20 Top\\tab \\{1\\}\\par\r\n\
                    {\\b low}\\~er\\par}";
        assert_eq!(plain(text), Some("Top\t{1}\nlow\u{a0}er".into()));
    }

    #[test]
    fn an_rtf_text_reads_unicode_and_code_page_characters() {
        assert_eq!(
            plain("{\\rtf1 a\\u8986?b\\uc2\\u-3913?\\'3fc\\u-10179??\\u-8704??}"),
            Some("a\u{231a}b\u{f0b7}c\u{1f600}".into())
        );
        assert_eq!(
            plain("{\\rtf1 45\\'b0 \\'93x\\'94}"),
            Some("45° “x”".into())
        );
        assert_eq!(plain("{\\rtf1\\ansicpg932 \\'83\\'65}"), None);
        assert_eq!(plain("{\\rtf1 \\'81}"), None);
    }

    #[test]
    fn a_broken_rtf_text_has_no_plain_form() {
        assert_eq!(plain("{\\rtf1 open"), None);
        assert_eq!(plain("{\\rtf1 \\u-10179?}"), None);
    }

    #[test]
    fn a_stacked_fraction_reads_on_one_line() {
        assert_eq!(plain("3[[1/2]] in"), Some("3 1/2 in".into()));
        assert_eq!(plain("[[/1/2]]"), Some("1/2".into()));
        assert_eq!(plain("[[|1|2]]"), Some("1/2".into()));
        assert_eq!(plain("[[1|2]]"), Some("[[1|2]]".into()));
        assert_eq!(plain("a[[b]] [[c"), Some("a[[b]] [[c".into()));
    }

    #[test]
    fn a_field_is_between_its_marks() {
        assert!(has_field("%<Area(\"x\")>%"));
        assert!(!has_field("50%<60"));
        assert!(!has_field(">%<"));
    }
}
