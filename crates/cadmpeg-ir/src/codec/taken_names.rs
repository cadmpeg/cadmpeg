// SPDX-License-Identifier: Apache-2.0
//! Names that no two records of one scope share.

use std::collections::{HashMap, HashSet};

/// The names that records of one scope hold.
#[derive(Clone, Debug, Default)]
pub struct TakenNames {
    held: HashSet<String>,
    kept: HashSet<String>,
    next: HashMap<String, u64>,
}

impl TakenNames {
    /// Keeps `name` for a record that is still to take it: no numbered name
    /// is equal to it.
    pub fn keep(&mut self, name: &str) {
        self.kept.insert(name.to_owned());
    }

    /// Takes `name`, or returns `false` where a record holds it.
    pub fn take(&mut self, name: &str) -> bool {
        !self.held.contains(name) && self.held.insert(name.to_owned())
    }

    /// Takes the first free name of those that `numbered` gives for `next`
    /// and the numbers after it, and leaves in `next` the number after the
    /// one it used.
    pub fn take_numbered(&mut self, next: &mut u64, numbered: impl Fn(u64) -> String) -> String {
        loop {
            let name = numbered(*next);
            *next += 1;
            if !self.kept.contains(&name) && self.take(&name) {
                return name;
            }
        }
    }

    /// Takes `base`, or, where a record holds it, a name of [`Self::number`].
    pub fn unique(&mut self, base: &str, mark: &str, first: u64) -> String {
        if self.take(base) {
            base.to_owned()
        } else {
            self.number(base, mark, first)
        }
    }

    /// Takes the first free name of `base`, `mark` and a number from `first`.
    pub fn number(&mut self, base: &str, mark: &str, first: u64) -> String {
        let mut next = self.next.get(base).copied().unwrap_or(first);
        let name = self.take_numbered(&mut next, |number| format!("{base}{mark}{number}"));
        self.next.insert(base.to_owned(), next);
        name
    }
}

/// Replaces every character outside ASCII alphanumeric and `_` with `_`, and
/// prepends `_` when the result is empty, starts with an ASCII digit, or
/// satisfies `is_reserved`.
#[must_use]
pub fn legal_identifier(name: &str, is_reserved: impl Fn(&str) -> bool) -> String {
    let mut legal = name
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || character == '_' {
                character
            } else {
                '_'
            }
        })
        .collect::<String>();
    if legal.is_empty()
        || legal.starts_with(|character: char| character.is_ascii_digit())
        || is_reserved(&legal)
    {
        legal.insert(0, '_');
    }
    legal
}

#[cfg(test)]
mod tests {
    use super::TakenNames;

    #[test]
    fn a_numbered_name_steps_over_the_names_that_records_hold() {
        let mut names = TakenNames::default();
        assert!(names.take("Boss"));
        assert!(names.take("Boss-2"));
        assert!(!names.take("Boss"));
        let mut next = 2;
        let numbered = |number| format!("Boss-{number}");
        assert_eq!(names.take_numbered(&mut next, numbered), "Boss-3");
        assert_eq!(next, 4);
        assert!(!names.take("Boss-3"));
        assert_eq!(names.take_numbered(&mut 2, numbered), "Boss-4");
    }

    #[test]
    fn a_repeated_name_gets_the_first_free_number() {
        let mut names = TakenNames::default();
        let unique = ["Boss", "Boss", "Cut", "Boss", "Cut"].map(|name| names.unique(name, "_", 2));
        assert_eq!(unique, ["Boss", "Boss_2", "Cut", "Boss_3", "Cut_2"]);
        assert_eq!(names.number("Rib", "#", 1), "Rib#1");
    }

    #[test]
    fn a_numbered_name_leaves_a_kept_name_to_its_record() {
        let mut names = TakenNames::default();
        let source = ["Angle", "Angle", "Angle#1"];
        for name in source {
            names.keep(name);
        }
        let unique = source.map(|name| names.unique(name, "#", 1));
        assert_eq!(unique, ["Angle", "Angle#2", "Angle#1"]);
    }

    #[test]
    fn legal_identifier_replaces_punctuation_and_prefixes_invalid_starts() {
        let reserved = |name: &str| name == "pi";
        assert_eq!(super::legal_identifier("a-b c", reserved), "a_b_c");
        assert_eq!(super::legal_identifier("1x", reserved), "_1x");
        assert_eq!(super::legal_identifier("pi", reserved), "_pi");
        assert_eq!(super::legal_identifier("", reserved), "_");
    }
}
