// SPDX-License-Identifier: Apache-2.0
//! The records that one count note names.

use std::fmt;

/// The most records that one note names. The note counts the others.
const NAMED: usize = 8;

/// The records of one finding: their count and the ids of the first of them,
/// in the order in which the finding meets them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct NamedRecords {
    count: usize,
    first: Vec<String>,
}

impl NamedRecords {
    pub(crate) fn count(&self) -> usize {
        self.count
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.count == 0
    }

    pub(crate) fn push(&mut self, id: &str) {
        if self.count < NAMED {
            self.first.push(id.to_owned());
        }
        self.count += 1;
    }

    /// Add the records of `other` after these.
    pub(crate) fn append(&mut self, other: &Self) {
        let room = NAMED - self.first.len();
        self.first.extend(other.first.iter().take(room).cloned());
        self.count += other.count;
    }
}

impl<S: AsRef<str>> FromIterator<S> for NamedRecords {
    fn from_iter<I: IntoIterator<Item = S>>(ids: I) -> Self {
        let mut records = Self::default();
        for id in ids {
            records.push(id.as_ref());
        }
        records
    }
}

impl fmt::Display for NamedRecords {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        cadmpeg_core::text::write_separated(f, &self.first, ", ", |f, id| f.write_str(id))?;
        match self.count - self.first.len() {
            0 => Ok(()),
            rest => write!(f, " and {rest} more"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{NamedRecords, NAMED};

    #[test]
    fn a_note_names_its_first_records_and_counts_the_others() {
        assert_eq!(NamedRecords::from_iter(["a", "b"]).to_string(), "a, b");
        let ids = (0..NAMED + 2).map(|id| id.to_string()).collect::<Vec<_>>();
        let records = ids.iter().map(String::as_str).collect::<NamedRecords>();
        assert_eq!(records.count(), NAMED + 2);
        assert_eq!(records.to_string(), "0, 1, 2, 3, 4, 5, 6, 7 and 2 more");
    }

    #[test]
    fn appended_records_follow_and_count() {
        let mut records = NamedRecords::from_iter(["a", "b"]);
        records.append(&NamedRecords::from_iter(["c"]));
        assert_eq!(records, NamedRecords::from_iter(["a", "b", "c"]));
        let ids = (0..NAMED).map(|id| id.to_string()).collect::<Vec<_>>();
        records.append(&ids.iter().map(String::as_str).collect());
        assert_eq!(records.count(), NAMED + 3);
        assert_eq!(records.to_string(), "a, b, c, 0, 1, 2, 3, 4 and 3 more");
    }
}
