// SPDX-License-Identifier: Apache-2.0
//! Complete source-frame admission for compact-index column rows.

use super::{IndexRow, LinkedRow, TargetRow};
use crate::om::compact::LocatedCompactIndex;
use crate::om::{color::PaletteIndex, discriminators};

/// Collect the rows that `frame` accepts where `prefix` occurs. `frame` returns
/// the row, if it is admissible, and the end of its source frame.
fn framed_rows<T, const N: usize>(
    bytes: &[u8],
    prefix: [u8; N],
    frame: impl Fn(usize) -> Option<(Option<T>, usize)>,
) -> Vec<T> {
    let mut rows = Vec::new();
    let mut start = 0;
    while start + N <= bytes.len() {
        let framed = (bytes.get(start..start + N) == Some(&prefix))
            .then(|| frame(start))
            .flatten();
        let Some((row, end)) = framed else {
            start += 1;
            continue;
        };
        rows.extend(row);
        start = end;
    }
    rows
}

/// Decode complete self-framed index rows from contiguous column storage.
pub(crate) fn index_rows(bytes: &[u8]) -> Vec<IndexRow> {
    use super::{INDEX_MIDDLE as MIDDLE, INDEX_PREFIX as PREFIX, INDEX_SUFFIX as SUFFIX};
    framed_rows(bytes, PREFIX, |start| {
        let first_index_offset = start + PREFIX.len();
        let first_token = LocatedCompactIndex::read(bytes, first_index_offset)?;
        let marker = first_token.offset + first_token.atom.raw().len();
        if bytes.get(marker..marker + 2) != Some(&MIDDLE[..2]) {
            return None;
        }
        let flag = bytes
            .get(marker + 2)
            .copied()
            .and_then(|value| discriminators::LinkedIndexFlag::try_from(value).ok())?;
        let mut at = marker + 3;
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

/// Decode complete linked index rows from contiguous column storage.
pub(crate) fn linked_rows(bytes: &[u8]) -> Vec<LinkedRow> {
    use super::{ROW_SUFFIX as SUFFIX, TARGET_MIDDLE as MIDDLE};
    framed_rows(bytes, super::LINKED_PREFIX, |start| {
        let first_offset = start + 2;
        let first_token = LocatedCompactIndex::read(bytes, first_offset)?;
        let marker = first_token.offset + first_token.atom.raw().len();
        if bytes.get(marker..marker + 2) != Some(&super::LINKED_MIDDLE) {
            return None;
        }
        let discriminator = bytes
            .get(marker + 2)
            .copied()
            .and_then(|value| discriminators::LinkedIndexDiscriminator::try_from(value).ok())?;
        let target_offset = marker + 3;
        let target_token = LocatedCompactIndex::read(bytes, target_offset)?;
        let mut at = target_token.offset + target_token.atom.raw().len();
        if bytes.get(at..at + MIDDLE.len()) != Some(&MIDDLE) {
            return None;
        }
        at += MIDDLE.len();
        let index_tokens = LocatedCompactIndex::read_array(bytes, &mut at)?;
        if bytes.get(at..at + 2) != Some(&[0x00, 0x47]) {
            return None;
        }
        let flag = bytes
            .get(at + 2)
            .copied()
            .and_then(|value| discriminators::LinkedIndexFlag::try_from(value).ok())?;
        let mode = bytes
            .get(at + 3)
            .copied()
            .and_then(|value| discriminators::IndexRowMode::try_from(value).ok())?;
        let end = at.checked_add(4 + SUFFIX.len())?;
        if bytes.get(at + 4..end) != Some(&SUFFIX) {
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

/// Decode complete target-index rows from contiguous column storage.
pub(crate) fn target_rows(bytes: &[u8]) -> Vec<TargetRow> {
    use super::TARGET_PREFIX as PREFIX;
    use super::{ROW_SUFFIX as SUFFIX, TARGET_MIDDLE as MIDDLE};
    framed_rows(bytes, PREFIX, |start| {
        let target_offset = start + PREFIX.len();
        let target_token = LocatedCompactIndex::read(bytes, target_offset)?;
        let mut at = target_token.offset + target_token.atom.raw().len();
        if bytes.get(at..at + MIDDLE.len()) != Some(&MIDDLE) {
            return None;
        }
        at += MIDDLE.len();
        let index_tokens = LocatedCompactIndex::read_array(bytes, &mut at)?;
        if bytes.get(at..at + 3) != Some(&[0x00, 0x47, 0x03]) {
            return None;
        }
        let mode = bytes
            .get(at + 3)
            .copied()
            .and_then(|value| discriminators::IndexRowMode::try_from(value).ok())?;
        let end = at.checked_add(4 + SUFFIX.len())?;
        if bytes.get(at + 4..end) != Some(&SUFFIX) {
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
