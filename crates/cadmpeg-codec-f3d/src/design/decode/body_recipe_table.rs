// SPDX-License-Identifier: Apache-2.0
//! The entry table of a body recipe ([spec "Body recipe"](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md)).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::ops::RangeInclusive;

use cadmpeg_core::decode::View;

use crate::layout::body_recipe_single_entry as recipe_record;
use cadmpeg_f3d_native::bytes::lp_ascii_filtered_view;
use cadmpeg_f3d_native::records::topology::body_recipe::DesignBodyLink;

/// Ten zero bytes and the u32 values `1`, `3` and `1` before the entry count.
const PROLOGUE: [u8; 22] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 3, 0, 0, 0, 1, 0, 0, 0,
];
const FAMILY_NAME_LENGTH: u32 = 16;
const ENTRY_DIGITS: RangeInclusive<usize> = 1..=20;
/// An entry of a further item can have no identity text.
const ITEM_DIGITS: RangeInclusive<usize> = 0..=20;

pub(super) struct BodyRecipeTable<'a> {
    /// The identity text of each entry, with its offset. The key follows the
    /// text.
    pub(super) entries: Vec<(&'a str, usize)>,
    /// Offset of the recipe-family name.
    pub(super) name_at: usize,
}

/// The table of the recipe record whose indexed header starts at `record`.
pub(super) fn read(bytes: &[u8], record: usize) -> Option<BodyRecipeTable<'_>> {
    let mut view = View::over_retained(bytes);
    view.seek(record.checked_add(recipe_record::ENTRY_COUNT)?)?;
    let listed = entries(bytes, &mut view, ENTRY_DIGITS)?;
    for _ in 0..view.u32_le()? {
        entries(bytes, &mut view, ITEM_DIGITS)?;
    }
    (view.u32_le()? == FAMILY_NAME_LENGTH).then(|| BodyRecipeTable {
        entries: listed,
        name_at: view.position(),
    })
}

/// The entries of the recipe whose family name starts at `name_at`. The recipe
/// record starts at or after `floor`.
fn entries_before(bytes: &[u8], floor: usize, name_at: usize) -> Option<Vec<(&str, usize)>> {
    let prologue = memchr::memmem::rfind(bytes.get(floor..name_at)?, &PROLOGUE)?;
    let record = floor
        .checked_add(prologue)?
        .checked_sub(recipe_record::ZERO_RUN_10)?;
    let table = read(bytes, record)?;
    (table.name_at == name_at).then_some(table.entries)
}

/// The last entry of the recipe whose family name starts at `name_at`. The
/// recipe record starts at or after `floor`.
pub(super) fn last_entry(bytes: &[u8], floor: usize, name_at: usize) -> Option<(&str, usize)> {
    entries_before(bytes, floor, name_at)?.pop()
}

/// The Design links of the entries before the last one of the recipe whose
/// family name starts at `name_at`. The recipe record starts at or after
/// `floor`.
pub(super) fn earlier_links(bytes: &[u8], floor: usize, name_at: usize) -> Vec<DesignBodyLink> {
    let links = entries_before(bytes, floor, name_at).and_then(|mut entries| {
        entries.pop()?;
        entries
            .into_iter()
            .map(|(identity, at)| {
                let key = View::u32_le_at(bytes, at.checked_add(identity.len())?)?;
                Some(DesignBodyLink {
                    design_id: identity.to_owned(),
                    design_reference: i64::from(key),
                })
            })
            .collect()
    });
    links.unwrap_or_default()
}

/// Read a counted entry list.
fn entries<'a>(
    bytes: &'a [u8],
    view: &mut View<'_>,
    digits: RangeInclusive<usize>,
) -> Option<Vec<(&'a str, usize)>> {
    let mut listed = Vec::new();
    for _ in 0..view.u32_le()? {
        let (identity, key) =
            lp_ascii_filtered_view(bytes, view.position(), digits.clone(), u8::is_ascii_digit)?;
        listed.push((identity, key.checked_sub(identity.len())?));
        view.seek(key.checked_add(size_of::<u32>())?)?;
        let identities = usize::try_from(view.u32_le()?).ok()?;
        view.skip(identities.checked_mul(size_of::<u32>())?)?;
        if view.u32_le()? != 0 {
            return None;
        }
    }
    Some(listed)
}

#[cfg(test)]
mod tests;
