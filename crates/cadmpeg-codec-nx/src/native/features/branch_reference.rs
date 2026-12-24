// SPDX-License-Identifier: Apache-2.0
//! The references of a counted construction branch in its stored native record.

use crate::om::reference_index::PayloadIndexToken;
use serde::{Deserialize, Serialize};

/// A reference token and the data block that it resolves to.
pub(super) type Target = (PayloadIndexToken, Option<String>);

/// One numbered and located reference of a branch.
#[derive(Serialize, Deserialize)]
pub(super) struct BranchReference {
    pub(super) ordinal: u32,
    #[serde(flatten)]
    pub(super) token: PayloadIndexToken,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_data_block"
    )]
    pub(super) data_block: Option<String>,
    pub(super) source_offset: u64,
}

impl BranchReference {
    /// Move the target out. The number and the location stay for
    /// [`check_references`].
    pub(super) fn take_target(&mut self) -> Target {
        (self.token, self.data_block.take())
    }
}

/// Check the count, the numbers and the locations of the stored references of
/// a branch against the locations that its frame derives. `declared_count` is
/// the number of members plus one. The members are numbered from zero, and the
/// reference after them, which the record calls `last.0`, takes the next
/// number.
pub(super) fn check_references(
    declared_count: u8,
    members: &[BranchReference],
    last: (&str, &BranchReference),
    member_offsets: impl Iterator<Item = u64>,
    last_offset: u64,
) -> Result<(), String> {
    if usize::from(declared_count) != members.len() + 1 {
        return Err("declared_count must equal members length plus one".to_owned());
    }
    for ((member, ordinal), offset) in members.iter().zip(0_u32..).zip(member_offsets) {
        if member.ordinal != ordinal {
            return Err("members.ordinal must follow serialized order".to_owned());
        }
        if member.source_offset != offset {
            return Err("members.source_offset must follow the branch frame".to_owned());
        }
    }
    let (name, last) = last;
    if last.ordinal != u32::from(declared_count) - 1 {
        return Err(format!("{name}.ordinal must equal members length"));
    }
    if last.source_offset != last_offset {
        return Err(format!("{name}.source_offset must follow the branch frame"));
    }
    Ok(())
}

// The optional key below names itself in whatever it refuses.
cadmpeg_core::named_optional_field!(deserialize_data_block, String, "data_block");

#[cfg(test)]
mod tests {
    use super::{check_references, BranchReference};
    use crate::om::reference_index::PayloadIndexToken;

    fn reference(ordinal: u32, source_offset: u64) -> BranchReference {
        BranchReference {
            ordinal,
            token: PayloadIndexToken::from_wire(1, &[0xf0, 1]).unwrap(),
            data_block: None,
            source_offset,
        }
    }

    #[test]
    fn a_branch_numbers_its_references_without_a_gap_at_the_offsets_of_its_frame() {
        let check = |count, [first, second, last]: [(u32, u64); 3]| {
            let member = |(ordinal, offset)| reference(ordinal, offset);
            check_references(
                count,
                &[member(first), member(second)],
                ("terminal", &member(last)),
                [10, 12].into_iter(),
                20,
            )
        };
        assert_eq!(check(3, [(0, 10), (1, 12), (2, 20)]), Ok(()));
        for (count, references, field) in [
            (2, [(0, 10), (1, 12), (2, 20)], "declared_count"),
            (4, [(0, 10), (1, 12), (2, 20)], "declared_count"),
            (3, [(1, 10), (1, 12), (2, 20)], "members.ordinal"),
            (3, [(0, 10), (2, 12), (2, 20)], "members.ordinal"),
            (3, [(0, 10), (1, 13), (2, 20)], "members.source_offset"),
            (3, [(0, 10), (1, 12), (3, 20)], "terminal.ordinal"),
            (3, [(0, 10), (1, 12), (2, 21)], "terminal.source_offset"),
        ] {
            let error = check(count, references).unwrap_err();
            assert!(error.contains(field), "{field}: {error}");
        }
    }
}
