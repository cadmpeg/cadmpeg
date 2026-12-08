// SPDX-License-Identifier: Apache-2.0
//! Body entries of the `PartsLiteData` stream and the display state they
//! state (`docs/formats/solidedge.md` §7.2).

use std::collections::BTreeMap;

use cadmpeg_core::decode::View;

use crate::loss::SolidEdgeLossCode;
use cadmpeg_ir::report::loss::LossNote;

use crate::layout::parts_lite_body_entry as entry;

/// The stream that holds the body entries.
pub(crate) const STREAM: &str = "PartsLiteData";

/// The flag-word bit that is set while a body is displayed.
const DISPLAYED: u32 = 0x0800;
/// The entry kind of a design body.
const KIND_DESIGN: u32 = 1;
/// The entry kind of a construction body.
const KIND_CONSTRUCTION: u32 = 2;

/// The display state of each body that a body entry names, by body
/// identifier. A repeated identifier keeps its first entry.
#[cfg(test)]
pub(crate) fn display_states(bytes: &[u8]) -> BTreeMap<u32, bool> {
    read_entries(bytes, &mut Vec::new())
}

pub(crate) fn read_entries(bytes: &[u8], losses: &mut Vec<LossNote>) -> BTreeMap<u32, bool> {
    let mut marker = [0_u8; 8];
    marker[..4].copy_from_slice(&entry::MAGIC_VALUE);
    marker[4..].copy_from_slice(&entry::MARKER_WORD_VALUE.to_le_bytes());
    let mut states = BTreeMap::new();
    let mut from = 0;
    while let Some(start) = next_entry(bytes, from, marker) {
        if let Some((identifier, displayed, name)) = body_entry(bytes, start) {
            losses.push(SolidEdgeLossCode::BodyNameUnassigned.note(format!(
                "PartsLiteData body {identifier} name {name:?} has no settled feature or body owner"
            )));
            states.entry(identifier).or_insert(displayed);
        }
        let Some(next) = start.checked_add(1) else {
            break;
        };
        from = next;
    }
    states
}

/// The start of the first entry marker at or after `from`.
fn next_entry(bytes: &[u8], from: usize, marker: [u8; 8]) -> Option<usize> {
    let tail = bytes.get(from..)?;
    let at = tail
        .windows(marker.len())
        .position(|window| window == marker)?;
    from.checked_add(at)
}

/// The body identifier and display state of the entry at `start`, when the
/// entry has the body-entry layout.
fn body_entry(bytes: &[u8], start: usize) -> Option<(u32, bool, String)> {
    let word =
        |offset: usize| -> Option<u32> { View::u32_le_at(bytes, start.checked_add(offset)?) };
    let kind = word(entry::KIND)?;
    (kind == KIND_DESIGN || kind == KIND_CONSTRUCTION).then_some(())?;
    let count = usize::try_from(word(entry::NAME_COUNT)?).ok()?;
    let name_at = start.checked_add(entry::LEN)?;
    let name = bytes.get(name_at..name_at.checked_add(count.checked_mul(2)?)?)?;
    (count > 0 && name.ends_with(&[0, 0])).then_some(())?;
    let units: Vec<u16> = name[..name.len() - 2]
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    let name = String::from_utf16(&units).ok()?;
    Some((
        word(entry::BODY_ID)?,
        word(entry::FLAGS)? & DISPLAYED != 0,
        name,
    ))
}

#[cfg(test)]
mod tests {
    use super::display_states;
    use crate::test_support::body_entry;

    #[test]
    fn flag_bit_states_the_display_of_a_design_and_a_construction_body() {
        let mut bytes = vec![0xAA; 5];
        bytes.extend(body_entry(0x0020_0803, 2, 7, "Body_A"));
        bytes.extend([0x11; 3]);
        bytes.extend(body_entry(0x0020_0003, 2, 9, "Body_B"));
        bytes.extend(body_entry(0x0020_0003, 1, 1, "Block_1"));
        bytes.extend(body_entry(0x0020_0803, 1, 2, "Block_2"));
        let states = display_states(&bytes);
        assert_eq!(
            states.into_iter().collect::<Vec<_>>(),
            [(1, false), (2, true), (7, true), (9, false)]
        );
    }

    #[test]
    fn entry_of_another_kind_or_with_a_name_outside_the_stream_is_ignored() {
        let mut bytes = body_entry(0x0020_0803, 3, 5, "Plane");
        bytes.extend(body_entry(0x0020_0803, 9, 6, "View"));
        let mut cut = body_entry(0x0020_0803, 1, 7, "Cut");
        cut.truncate(cut.len() - 4);
        bytes.extend(cut);
        let mut unterminated = body_entry(0x0020_0803, 1, 8, "Open");
        let last = unterminated.len() - 2;
        unterminated[last] = b'x';
        bytes.extend(unterminated);
        assert!(display_states(&bytes).is_empty());
        assert!(display_states(&[]).is_empty());
        assert!(display_states(b"QQQQ\x08\0\0\0").is_empty());
    }

    #[test]
    fn repeated_identifier_keeps_the_first_entry() {
        let mut bytes = body_entry(0x0020_0003, 1, 3, "A");
        bytes.extend(body_entry(0x0020_0803, 1, 3, "B"));
        assert_eq!(display_states(&bytes).get(&3), Some(&false));
    }
}

#[cfg(test)]
mod name_tests {
    #[test]
    fn entry_name_loss_retains_the_decoded_value() {
        let mut losses = Vec::new();
        let states = super::read_entries(
            &crate::test_support::body_entry(0x0800, 1, 7, "Housing"),
            &mut losses,
        );
        assert_eq!(states.get(&7), Some(&true));
        assert_eq!(losses.len(), 1);
        assert!(losses[0].message.contains("Housing"));
        assert_eq!(losses[0].code.local_code(), "body.name-unassigned");
    }
}
