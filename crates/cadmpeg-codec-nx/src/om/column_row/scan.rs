// SPDX-License-Identifier: Apache-2.0
//! Complete source-frame admission for compact-index column rows.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::{IndexRow, LinkedRow, TargetRow};
use crate::om::compact::LocatedCompactIndex;
use crate::om::{color::PaletteIndex, discriminators};

fn framed_rows<T, const N: usize>(
    bytes: &[u8],
    prefix: [u8; N],
    frame: impl Fn(usize) -> Option<(Option<T>, usize)>,
) -> Vec<T> {
    crate::om::scan::frames(bytes, |start| {
        (bytes.get(start..start.checked_add(N)?) == Some(&prefix))
            .then(|| frame(start))
            .flatten()
    })
}

pub(crate) fn index_rows(bytes: &[u8]) -> Vec<IndexRow> {
    use super::{INDEX_MIDDLE as MIDDLE, INDEX_PREFIX as PREFIX, INDEX_SUFFIX as SUFFIX};
    framed_rows(bytes, PREFIX, |start| {
        let first_index_offset = start.checked_add(PREFIX.len())?;
        let first_token = LocatedCompactIndex::read(bytes, first_index_offset)?;
        let marker = first_token
            .offset
            .checked_add(first_token.atom.raw().len())?;
        if bytes.get(marker..marker.checked_add(2_usize)?) != Some(&MIDDLE[..2]) {
            return None;
        }
        let flag = bytes
            .get(marker.checked_add(2_usize)?)
            .copied()
            .and_then(|value| discriminators::LinkedIndexFlag::try_from(value).ok())?;
        let mut at = marker.checked_add(3_usize)?;
        let index_tokens = LocatedCompactIndex::read_array(bytes, &mut at)?;
        let end = at.checked_add(SUFFIX.len())?;
        if bytes.get(at..end) != Some(&SUFFIX) {
            return None;
        }
        Some((
            IndexRow::<(), usize>::new(
                first_token.atom,
                flag,
                index_tokens.map(|token| token.atom.into()),
                start,
            ),
            end,
        ))
    })
}

pub(crate) fn linked_rows(bytes: &[u8]) -> Vec<LinkedRow> {
    use super::{ROW_SUFFIX as SUFFIX, TARGET_MIDDLE as MIDDLE};
    framed_rows(bytes, super::LINKED_PREFIX, |start| {
        let first_offset = start.checked_add(2_usize)?;
        let first_token = LocatedCompactIndex::read(bytes, first_offset)?;
        let marker = first_token
            .offset
            .checked_add(first_token.atom.raw().len())?;
        if bytes.get(marker..marker.checked_add(2_usize)?) != Some(&super::LINKED_MIDDLE) {
            return None;
        }
        let discriminator = bytes
            .get(marker.checked_add(2_usize)?)
            .copied()
            .and_then(|value| discriminators::LinkedIndexDiscriminator::try_from(value).ok())?;
        let target_offset = marker.checked_add(3_usize)?;
        let target_token = LocatedCompactIndex::read(bytes, target_offset)?;
        let mut at = target_token
            .offset
            .checked_add(target_token.atom.raw().len())?;
        let mid_end = at.checked_add(MIDDLE.len())?;
        if bytes.get(at..mid_end) != Some(&MIDDLE) {
            return None;
        }
        at = mid_end;
        let index_tokens = LocatedCompactIndex::read_array(bytes, &mut at)?;
        if bytes.get(at..at.checked_add(2_usize)?) != Some(&[0x00, 0x47]) {
            return None;
        }
        let flag = bytes
            .get(at.checked_add(2_usize)?)
            .copied()
            .and_then(|value| discriminators::LinkedIndexFlag::try_from(value).ok())?;
        let mode = bytes
            .get(at.checked_add(3_usize)?)
            .copied()
            .and_then(|value| discriminators::IndexRowMode::try_from(value).ok())?;
        let suffix_start = at.checked_add(4_usize)?;
        let end = suffix_start.checked_add(SUFFIX.len())?;
        if bytes.get(suffix_start..end) != Some(&SUFFIX) {
            return None;
        }
        Some((
            LinkedRow::<(), usize>::new(
                first_token.atom,
                discriminator,
                target_token.atom.into(),
                index_tokens.map(|token| token.atom.into()),
                flag,
                mode,
                start,
            ),
            end,
        ))
    })
}

pub(crate) fn target_rows(bytes: &[u8]) -> Vec<TargetRow> {
    use super::TARGET_PREFIX as PREFIX;
    use super::{ROW_SUFFIX as SUFFIX, TARGET_MIDDLE as MIDDLE};
    framed_rows(bytes, PREFIX, |start| {
        let target_offset = start.checked_add(PREFIX.len())?;
        let target_token = LocatedCompactIndex::read(bytes, target_offset)?;
        let mut at = target_token
            .offset
            .checked_add(target_token.atom.raw().len())?;
        let mid_end = at.checked_add(MIDDLE.len())?;
        if bytes.get(at..mid_end) != Some(&MIDDLE) {
            return None;
        }
        at = mid_end;
        let index_tokens = LocatedCompactIndex::read_array(bytes, &mut at)?;
        if bytes.get(at..at.checked_add(3_usize)?) != Some(&[0x00, 0x47, 0x03]) {
            return None;
        }
        let mode = bytes
            .get(at.checked_add(3_usize)?)
            .copied()
            .and_then(|value| discriminators::IndexRowMode::try_from(value).ok())?;
        let suffix_start = at.checked_add(4_usize)?;
        let end = suffix_start.checked_add(SUFFIX.len())?;
        if bytes.get(suffix_start..end) != Some(&SUFFIX) {
            return None;
        }
        Some((
            TargetRow::<(), usize>::new(
                target_token.atom.into(),
                index_tokens.map(|token| token.atom.into()),
                mode,
                start,
            ),
            end,
        ))
    })
}

pub(crate) fn preceding_color(bytes: &[u8], row_offset: usize) -> Option<PaletteIndex> {
    use super::ROW_SUFFIX as PRECEDING_SUFFIX;
    for width in [1, 2] {
        let Some(offset) = row_offset.checked_sub(width) else {
            continue;
        };
        let Some(prefix_offset) = offset.checked_sub(PRECEDING_SUFFIX.len()) else {
            continue;
        };
        if bytes.get(prefix_offset..offset) != Some(&PRECEDING_SUFFIX) {
            continue;
        }
        if let Some(color_index) = PaletteIndex::read_display(bytes.get(offset..row_offset)?) {
            return Some(color_index);
        }
    }
    None
}

#[cfg(test)]
mod linked_row_color_index_tests {
    use crate::om::column_row::scan::{linked_rows, preceding_color, target_rows};

    #[test]
    fn requires_the_complete_preceding_suffix() {
        let row_bytes = [
            0x02, 0x0b, 7, 0x93, 0x8c, 0x16, 2, 0xff, 0xff, 0x90, 0xfe, 3, 4, 5, 0, 0x47, 3, 4, 1,
            0xc0, 0x44, 4, 0,
        ];
        let mut bytes = [1, 0xc0, 0x44, 4, 0, 0x80, 201].to_vec();
        bytes.extend(row_bytes);
        let rows = linked_rows(&bytes);
        let color = preceding_color(&bytes, rows[0].offset()).expect("complete prefix");
        assert_eq!(color.value(), 201);
        assert_eq!(color.display_raw(), [0x80, 201]);

        bytes[1] = 0;
        assert_eq!(preceding_color(&bytes, rows[0].offset()), None);
    }

    #[test]
    fn accepts_the_same_prefix_for_a_target_index_row() {
        let row_bytes = [
            0x02, 0x01, 0x01, 0x01, 0x16, 2, 0xff, 0xff, 0x90, 0xfe, 3, 4, 5, 0, 0x47, 3, 4, 1,
            0xc0, 0x44, 4, 0,
        ];
        let mut bytes = [1, 0xc0, 0x44, 4, 0, 0x80, 201].to_vec();
        bytes.extend(row_bytes);
        let rows = target_rows(&bytes);
        let color = preceding_color(&bytes, rows[0].offset()).expect("complete prefix");
        assert_eq!(color.value(), 201);
        assert_eq!(color.display_raw(), [0x80, 201]);
    }
}
