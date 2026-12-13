// SPDX-License-Identifier: Apache-2.0
//! Shell direction assumptions.

use super::operation::Operation;
use crate::loss::InventorLossCode;
use cadmpeg_ir::report::loss::LossNote;

/// The loss for Shell operations whose direction enumeration is read.
///
/// Values 0 and 1 read as inside and outside. Value 2 reads as both sides with
/// a total wall thickness that each side shares in equal halves.
pub(crate) fn direction_losses<'a>(
    operations: impl IntoIterator<Item = &'a Operation>,
) -> Vec<LossNote> {
    let (mut one_sided, mut both_sides) = (0usize, 0usize);
    for operation in operations {
        if let Operation::Shell { direction, .. } = operation {
            match direction {
                Some(0 | 1) => one_sided += 1,
                Some(2) => both_sides += 1,
                _ => {}
            }
        }
    }
    if one_sided + both_sides == 0 {
        return Vec::new();
    }
    vec![InventorLossCode::FeatureShellDirectionAssumed.note(format!(
        "Read {one_sided} one-sided Inventor shell direction(s) with value 0 as inside and value 1 as outside, and {both_sides} both-sides direction(s) with value 2 as a total wall thickness that each side shares in equal halves; saved outside and both-direction shells have not established either reading."
    ))]
}

#[cfg(test)]
mod tests;
