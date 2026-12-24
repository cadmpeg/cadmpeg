// SPDX-License-Identifier: Apache-2.0
//! Names that no two records of one scope of a written file share.

use std::collections::HashSet;

/// The names that records of one scope hold.
#[derive(Debug, Default)]
pub struct TakenNames(HashSet<String>);

impl TakenNames {
    /// Takes `name`, or returns `false` where a record holds it.
    pub fn take(&mut self, name: &str) -> bool {
        !self.0.contains(name) && self.0.insert(name.to_owned())
    }

    /// Takes the first name that no record holds of those that `numbered`
    /// gives for `next` and the numbers after it, and leaves in `next` the
    /// number after the one it used.
    pub fn take_numbered(&mut self, next: &mut u64, numbered: impl Fn(u64) -> String) -> String {
        loop {
            let name = numbered(*next);
            *next = next.wrapping_add(1);
            if self.take(&name) {
                return name;
            }
        }
    }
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
}
