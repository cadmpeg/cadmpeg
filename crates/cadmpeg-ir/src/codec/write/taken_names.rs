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
            *next += 1;
            if self.take(&name) {
                return name;
            }
        }
    }
}
