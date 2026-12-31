// SPDX-License-Identifier: Apache-2.0
//! Shell direction assumptions and unread extensions.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::operation::Operation;
use crate::loss::InventorLossCode;
use cadmpeg_ir::report::loss::LossNote;

pub(crate) fn direction_losses<'a>(
    operations: impl IntoIterator<Item = &'a Operation>,
) -> Vec<LossNote> {
    let mut one_sided = Some(0_usize);
    let mut both_sides = Some(0_usize);
    for operation in operations {
        if let Operation::Shell { direction, .. } = operation {
            match direction {
                Some(0 | 1) => one_sided = one_sided.and_then(|count| count.checked_add(1)),
                Some(2) => both_sides = both_sides.and_then(|count| count.checked_add(1)),
                _ => {}
            }
        }
    }
    if one_sided == Some(0) && both_sides == Some(0) {
        return Vec::new();
    }
    let format_count =
        |count: Option<usize>| count.map_or_else(|| "overflowing".to_owned(), |n| n.to_string());
    vec![InventorLossCode::FeatureShellDirectionAssumed.note(format!(
        "Read {} one-sided Inventor shell direction(s) with value 0 as inside and value 1 as outside, and {} both-sides direction(s) with value 2 as a total wall thickness that each side shares in equal halves; saved outside and both-direction shells have not established either reading.",
        format_count(one_sided),
        format_count(both_sides),
    ))]
}

pub(crate) fn extension_losses(
    features: &[super::PmDcFeature],
    operations: &super::operation::Operations,
) -> Vec<LossNote> {
    features
        .iter()
        .filter_map(|source| {
            let extension = source.properties.references().get(10)?;
            let id = source.id();
            if extension.index() == 0
                || !matches!(operations.get(&id), Some(Operation::Shell { .. }))
            {
                return None;
            }
            Some(InventorLossCode::FeatureShellExtensionNative.note(format!(
                "Projected the shell of {id} without the meaning of its slot-10 extension; the extension stays in its native record."
            )))
        })
        .collect()
}
