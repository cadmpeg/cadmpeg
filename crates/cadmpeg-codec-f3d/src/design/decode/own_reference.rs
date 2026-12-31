// SPDX-License-Identifier: Apache-2.0
//! The own Design reference of a construction recipe ([spec "§3.1"](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md)).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::ops::RangeInclusive;

use cadmpeg_core::decode::View;
use cadmpeg_f3d_native::bytes::lp_ascii_filtered_view;
use cadmpeg_f3d_native::records::recipes::{ConstructionRecipe, ConstructionRecipeKind};

/// Six zero bytes and the u32 values `1` and `3` before the operand count. The
/// zero bytes end the ten that open a prefix, or the last reference to the
/// recipe of an adjacent face.
const PROLOGUE: [u8; 14] = [0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 3, 0, 0, 0];
/// An operand with one name of one digit and no reference.
const MINIMUM_OPERAND_SIZE: usize = 21;
const TOKEN_LENGTHS: RangeInclusive<usize> = 1..=2000;
/// A name of the closing table can have an empty token.
const TABLE_TOKEN_LENGTHS: RangeInclusive<usize> = 0..=2000;
/// The last reference of a name, and the discriminator after it.
const FROM_LAST_REFERENCE: usize = 8;
/// The own reference, the discriminator, the zero entry count and the length
/// of the family name.
const FROM_OWN_REFERENCE_TO_NAME: usize = 16;
/// The same fields of a grouped prefix, whose names have no discriminator.
const FROM_GROUPED_OWN_REFERENCE_TO_NAME: usize = 12;

/// The end of the operands of a recipe prefix.
struct ClosingTable {
    at: usize,
    entries: u32,
}

/// Offset of the own Design reference of the recipe whose family name starts
/// at `name_at`. The recipe record starts at or after `floor`.
pub(super) fn offset(
    bytes: &[u8],
    floor: usize,
    name_at: usize,
    kind: ConstructionRecipeKind,
) -> Option<usize> {
    let prefix = || bytes.get(floor..name_at.checked_sub(size_of::<u32>())?);
    let before_table = || {
        closing_table(prefix()?)?
            .at
            .checked_sub(FROM_LAST_REFERENCE)?
            .checked_add(floor)
    };
    let grouped = || {
        kind == ConstructionRecipeKind::Face
            && prefix().is_some_and(super::dimension_frames::ends_with_plain_grouped_prefix)
    };
    before_table().or_else(|| {
        name_at.checked_sub(if grouped() {
            FROM_GROUPED_OWN_REFERENCE_TO_NAME
        } else {
            FROM_OWN_REFERENCE_TO_NAME
        })
    })
}

/// Whether a closing table with entries follows the operands of the recipe
/// prefix `prefix`.
pub(crate) fn precedes_closing_table(prefix: &[u8]) -> bool {
    closing_table(prefix).is_some_and(|table| table.entries != 0)
        || super::dimension_frames::is_grouped_prefix_with_table(prefix)
}

/// The Design reference by which a face pick with the recipe `recipe` and the
/// prefix `prefix` joins faces. A recipe with a closing table selects by its
/// persistent names alone: its last operand can name a neighbour of the picked
/// face.
pub(crate) fn joining_faces(recipe: &ConstructionRecipe, prefix: &[u8]) -> Option<i32> {
    recipe
        .record_index
        .filter(|_| !precedes_closing_table(prefix))
        .map(|own| own.value)
}

fn closing_table(prefix: &[u8]) -> Option<ClosingTable> {
    let operands_at = memchr::memmem::rfind_iter(prefix, &PROLOGUE)
        .filter_map(|at| at.checked_add(PROLOGUE.len()))
        .find(|at| {
            let operands =
                View::u32_le_at(prefix, *at).and_then(|count| usize::try_from(count).ok());
            operands.is_some_and(|count| {
                prefix
                    .len()
                    .checked_sub(*at)
                    .and_then(|remaining| remaining.checked_div(MINIMUM_OPERAND_SIZE))
                    .is_some_and(|limit| (1..=limit).contains(&count))
            })
        })?;
    let mut view = View::over_retained(prefix);
    view.seek(operands_at)?;
    skip_operands(prefix, &mut view, TOKEN_LENGTHS)?;
    let at = view.position();
    let entries = View::u32_le_at(prefix, at)?;
    let names = skip_operands(prefix, &mut view, TABLE_TOKEN_LENGTHS)?;
    match prefix.get(view.position()..)? {
        [] => {}
        [0, 0] if names == 1 => {}
        _ => return None,
    }
    Some(ClosingTable { at, entries })
}

/// Skip a counted list of operands, and return the number of their names.
fn skip_operands(
    prefix: &[u8],
    view: &mut View<'_>,
    token_lengths: RangeInclusive<usize>,
) -> Option<usize> {
    let mut total = 0usize;
    for _ in 0..view.u32_le()? {
        let names = view.u32_le()?;
        if names == 0 {
            return None;
        }
        for _ in 0..names {
            let (_, integer_at) =
                lp_ascii_filtered_view(prefix, view.position(), token_lengths.clone(), |byte| {
                    byte.is_ascii_digit() || *byte == b'-'
                })?;
            view.seek(integer_at.checked_add(size_of::<u32>())?)?;
            let references = usize::try_from(view.u32_le()?).ok()?;
            view.skip(references.checked_mul(size_of::<u32>())?)?;
            view.skip(size_of::<u32>())?;
            total = total.checked_add(1)?;
        }
    }
    Some(total)
}

#[cfg(test)]
mod tests;
