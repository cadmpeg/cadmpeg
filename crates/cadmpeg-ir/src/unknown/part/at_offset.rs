// SPDX-License-Identifier: Apache-2.0
//! Failures that name one part.

use std::collections::hash_map::{Entry, HashMap};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

use super::{Cause, DecodeParts, GivenUpPart, Part};
use crate::ids::UnknownId;

/// The parts a decoder gives up, where several of its passes can fail on one
/// part. Failures whose parts have one id, which codec, kind, stream and
/// start offset mint, are one part: it spans the longest of their bytes, its
/// loss states each distinct text in the order the failures came, and it is
/// unreadable where one of them is.
#[derive(Debug, Default)]
pub struct PartsAtOffset<'a> {
    parts: Vec<FailedPart<'a>>,
    at: HashMap<UnknownId, usize>,
}

/// One part of [`PartsAtOffset`], not yet given up.
#[derive(Debug)]
pub struct FailedPart<'a> {
    /// The longest bytes and all statements of the failures.
    pub part: Part<'a>,
    /// Unreadable where one of the failures is.
    pub cause: Cause,
    whys: Vec<String>,
}

impl FailedPart<'_> {
    /// The text of the give-up.
    #[must_use]
    pub fn why(&self) -> String {
        self.whys.join("; ")
    }
}

impl<'a> PartsAtOffset<'a> {
    /// Adds the failure of `part` for `cause` with the text `why`.
    ///
    /// # Errors
    ///
    /// [`CodecError::Malformed`] when the codec name of `part` cannot open an
    /// id.
    pub fn push(&mut self, part: Part<'a>, cause: Cause, why: String) -> Result<(), CodecError> {
        match self.at.entry(part.id()?) {
            Entry::Occupied(slot) => {
                let failed = &mut self.parts[*slot.get()];
                failed.part.join(part);
                if cause == Cause::Unreadable {
                    failed.cause = cause;
                }
                if !failed.whys.contains(&why) {
                    failed.whys.push(why);
                }
            }
            Entry::Vacant(slot) => {
                slot.insert(self.parts.len());
                self.parts.push(FailedPart {
                    part,
                    cause,
                    whys: vec![why],
                });
            }
        }
        Ok(())
    }

    /// The parts in the order of their first failure.
    #[must_use]
    pub fn into_parts(self) -> Vec<FailedPart<'a>> {
        self.parts
    }

    /// Gives each part up.
    ///
    /// # Errors
    ///
    /// Those of [`DecodeParts::give_up_part`].
    pub fn give_up(self, ctx: &DecodeContext<'_>) -> Result<Vec<GivenUpPart>, CodecError> {
        self.parts
            .into_iter()
            .map(|failed| {
                let error = failed.cause.error(failed.why());
                ctx.give_up_part(failed.part, failed.cause, error)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::test_support::service_decode_context;
    use cadmpeg_core::decode::ArenaClass;

    use super::super::{record_undecoded_kind, record_unreadable_kind, Cause, Part};
    use super::PartsAtOffset;

    const BYTES: &[u8] = b"0123456789";

    fn part(kind: &'static str, length: usize) -> Part<'static> {
        Part::at("test", kind, 0, &BYTES[..length], [ArenaClass::Model])
    }

    #[test]
    fn failures_at_one_start_are_one_part_over_the_longest_bytes() {
        let mut failed = PartsAtOffset::default();
        for (part, cause, why) in [
            (part("row", 3).costing("no face"), Cause::Undecoded, "short"),
            (part("row", 8), Cause::Unreadable, "long"),
            (part("row", 5).costing("no edge"), Cause::Undecoded, "short"),
            (part("table", 2), Cause::Undecoded, "other"),
        ] {
            failed.push(part, cause, why.to_owned()).expect("part id");
        }
        let parts = failed
            .give_up(&service_decode_context())
            .expect("parts are given up");
        let [row, table] = parts.as_slice() else {
            panic!("two parts: {parts:?}");
        };
        assert_eq!(row.retained().data(), Some(&BYTES[..8]));
        assert_eq!(row.loss().code, record_unreadable_kind());
        let message = row.loss().message;
        assert!(
            message.contains(": short; long; no face; no edge; dropped="),
            "{message}"
        );
        assert_eq!(table.retained().data(), Some(&BYTES[..2]));
        assert_eq!(table.loss().code, record_undecoded_kind());
    }
}
