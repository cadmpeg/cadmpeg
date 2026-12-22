// SPDX-License-Identifier: Apache-2.0
//! Body entries of the `PartsLiteData` stream and the display state they
//! state (`docs/formats/solidedge.md` §12.2).

use std::collections::BTreeMap;

use cadmpeg_core::decode::View;

use crate::layout::{parts_lite_body_entry as entry, parts_lite_body_name as body_name};

/// The stream that holds the body entries.
pub(crate) const STREAM: &str = "PartsLiteData";

/// The flag-word bit that is set while a body is displayed.
const DISPLAYED: u32 = 0x0800;
/// The flag-word bit that is clear in the short entry of a body whose
/// features are all suppressed.
const FULL_ENTRY: u32 = 0x0010_0000;
/// The entry kind of the first design body.
const KIND_DESIGN: u32 = 1;
/// The entry kind of a construction body.
const KIND_CONSTRUCTION: u32 = 2;
/// The entry kind of a design body added after the first.
const KIND_ADDED_DESIGN: u32 = 15;

/// The display state and body name that a body entry states.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    pub(crate) displayed: bool,
    pub(crate) name: Option<String>,
}

/// The longest body name read, in UTF-16 code units.
const NAME_LIMIT: usize = 255;

/// The display state of each body that a body entry names, by body
/// identifier.
#[cfg(test)]
pub(crate) fn display_states(bytes: &[u8]) -> BTreeMap<u32, bool> {
    entries(bytes)
        .into_iter()
        .map(|(identifier, entry)| (identifier, entry.displayed))
        .collect()
}

/// The body entries by body identifier. A repeated identifier keeps its
/// first entry.
pub(crate) fn entries(bytes: &[u8]) -> BTreeMap<u32, Entry> {
    let mut marker = [0_u8; 8];
    marker[..4].copy_from_slice(&entry::MAGIC_VALUE);
    marker[4..].copy_from_slice(&entry::MARKER_WORD_VALUE.to_le_bytes());
    let mut states = BTreeMap::new();
    let mut from = 0;
    while let Some(start) = next_entry(bytes, from, marker) {
        if let Some((identifier, entry)) = body_entry(bytes, start) {
            states.entry(identifier).or_insert(entry);
        }
        let Some(next) = start.checked_add(1) else {
            break;
        };
        from = next;
    }
    states
}

/// What the body entries state about the design bodies of the document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DesignEntries {
    /// The stream holds no body entry.
    Absent,
    /// All body entries state one first design body, created by the feature
    /// of this name.
    Sole(String),
    /// The entries state another body, or one of them does not read.
    Unproved,
}

/// The design bodies that the marked body entries state.
pub(crate) fn design_entries(bytes: &[u8]) -> DesignEntries {
    let mut marker = [0_u8; 8];
    marker[..4].copy_from_slice(&entry::MAGIC_VALUE);
    marker[4..].copy_from_slice(&entry::MARKER_WORD_VALUE.to_le_bytes());
    let mut found = DesignEntries::Absent;
    let mut from = 0;
    while let Some(start) = next_entry(bytes, from, marker) {
        match View::u32_le_at(bytes, start + entry::KIND) {
            Some(KIND_DESIGN) if found == DesignEntries::Absent => {
                let Some(creator) = creator_name(bytes, start) else {
                    return DesignEntries::Unproved;
                };
                found = DesignEntries::Sole(creator);
            }
            Some(KIND_DESIGN | KIND_ADDED_DESIGN | KIND_CONSTRUCTION) | None => {
                return DesignEntries::Unproved;
            }
            Some(_) => {}
        }
        from = start + 1;
    }
    found
}

/// The feature name of the body entry at `start`, when the entry reads.
fn creator_name(bytes: &[u8], start: usize) -> Option<String> {
    body_entry(bytes, start)?;
    let count = View::u32_le_at(bytes, start.checked_add(entry::NAME_COUNT)?)?;
    let units = usize::try_from(count).ok()?.checked_sub(1)?;
    let at = start.checked_add(entry::LEN)?;
    let text = bytes.get(at..at.checked_add(units.checked_mul(2)?)?)?;
    let name = (0..units)
        .map(|index| View::u16_le_at(text, index * 2))
        .collect::<Option<Vec<_>>>()?;
    String::from_utf16(&name).ok()
}

/// The start of the first entry marker at or after `from`.
fn next_entry(bytes: &[u8], from: usize, marker: [u8; 8]) -> Option<usize> {
    let tail = bytes.get(from..)?;
    let at = tail
        .windows(marker.len())
        .position(|window| window == marker)?;
    from.checked_add(at)
}

/// The body identifier, display state and name of the entry at `start`, when
/// the entry has the body-entry layout.
fn body_entry(bytes: &[u8], start: usize) -> Option<(u32, Entry)> {
    let word =
        |offset: usize| -> Option<u32> { View::u32_le_at(bytes, start.checked_add(offset)?) };
    let kind = word(entry::KIND)?;
    matches!(kind, KIND_DESIGN | KIND_CONSTRUCTION | KIND_ADDED_DESIGN).then_some(())?;
    let flags = word(entry::FLAGS)?;
    (flags & FULL_ENTRY != 0).then_some(())?;
    let count = usize::try_from(word(entry::NAME_COUNT)?).ok()?;
    let name_at = start.checked_add(entry::LEN)?;
    let feature_name = bytes.get(name_at..name_at.checked_add(count.checked_mul(2)?)?)?;
    (count > 0 && feature_name.ends_with(&[0, 0])).then_some(())?;
    let tail = name_at.checked_add(feature_name.len())?;
    Some((
        word(entry::BODY_ID)?,
        Entry {
            displayed: flags & DISPLAYED != 0,
            name: body_name_at(bytes, tail),
        },
    ))
}

/// The body name that follows the feature name ending at `tail`.
fn body_name_at(bytes: &[u8], tail: usize) -> Option<String> {
    let count =
        usize::try_from(View::u32_le_at(bytes, tail.checked_add(body_name::COUNT)?)?).ok()?;
    (1..=NAME_LIMIT).contains(&count).then_some(())?;
    let at = tail.checked_add(body_name::LEN)?;
    let text = bytes.get(at..at.checked_add(count.checked_mul(2)?)?)?;
    let units = (0..count)
        .map(|unit| View::u16_le_at(text, unit * 2))
        .collect::<Option<Vec<u16>>>()?;
    String::from_utf16(&units).ok()
}

#[cfg(test)]
mod tests {
    use super::{design_entries, display_states, entries, DesignEntries};
    use crate::test_support::body_entry;

    #[test]
    fn flag_bit_states_the_display_of_a_design_and_a_construction_body() {
        let mut bytes = vec![0xAA; 5];
        bytes.extend(body_entry(0x0030_0803, 2, 7, "Body_A"));
        bytes.extend([0x11; 3]);
        bytes.extend(body_entry(0x0030_0003, 2, 9, "Body_B"));
        bytes.extend(body_entry(0x0030_0003, 1, 1, "Block_1"));
        bytes.extend(body_entry(0x0030_0803, 1, 2, "Block_2"));
        let states = display_states(&bytes);
        assert_eq!(
            states.into_iter().collect::<Vec<_>>(),
            [(1, false), (2, true), (7, true), (9, false)]
        );
    }

    #[test]
    fn entry_of_another_kind_or_with_a_name_outside_the_stream_is_ignored() {
        let mut bytes = body_entry(0x0030_0803, 3, 5, "Plane");
        bytes.extend(body_entry(0x0030_0803, 9, 6, "View"));
        let mut unterminated = body_entry(0x0030_0803, 1, 8, "Open");
        let nul = crate::layout::parts_lite_body_entry::LEN + 2 * "Feature_1".len();
        unterminated[nul] = b'x';
        bytes.extend(unterminated);
        let mut cut = body_entry(0x0030_0803, 1, 7, "Cut");
        cut.truncate(crate::layout::parts_lite_body_entry::LEN + 4);
        bytes.extend(cut);
        assert!(display_states(&bytes).is_empty());
        assert!(display_states(&[]).is_empty());
        assert!(display_states(b"QQQQ\x08\0\0\0").is_empty());
    }

    #[test]
    fn repeated_identifier_keeps_the_first_entry() {
        let mut bytes = body_entry(0x0030_0003, 1, 3, "A");
        bytes.extend(body_entry(0x0030_0803, 1, 3, "B"));
        assert_eq!(display_states(&bytes).get(&3), Some(&false));
    }

    #[test]
    fn entry_states_its_counted_name() {
        let named = entries(&body_entry(0x0010_0800, 1, 7, "Housing"));
        let entry = named.get(&7).expect("entry");
        assert!(entry.displayed);
        assert_eq!(entry.name.as_deref(), Some("Housing"));
        let mut cut = body_entry(0x0010_0800, 1, 8, "Housing");
        cut.truncate(cut.len() - 2);
        let unnamed = entries(&cut);
        let entry = unnamed.get(&8).expect("entry without a whole body name");
        assert!(entry.displayed);
        assert_eq!(entry.name, None);
    }

    #[test]
    fn added_design_body_states_its_display_and_a_short_entry_is_skipped() {
        let mut bytes = body_entry(0x0010_103b, 15, 4, "Body2");
        bytes.extend(body_entry(0x0010_183b, 15, 5, "Body3"));
        bytes.extend(body_entry(0x0000_182b, 15, 6, "Body4"));
        assert_eq!(
            display_states(&bytes).into_iter().collect::<Vec<_>>(),
            [(4, false), (5, true)]
        );
    }
    #[test]
    fn one_design_entry_states_its_creator() {
        let bytes = body_entry(0x0010_0800, 1, 1, "Body");
        assert_eq!(
            design_entries(&bytes),
            DesignEntries::Sole("Feature_1".to_owned())
        );
        assert_eq!(design_entries(b""), DesignEntries::Absent);
    }

    #[test]
    fn additional_design_and_construction_entries_prevent_proof() {
        for kind in [2, 15] {
            let mut bytes = body_entry(0x0010_0800, 1, 1, "Body");
            bytes.extend(body_entry(0x0010_0800, kind, 2, "Other"));
            assert_eq!(design_entries(&bytes), DesignEntries::Unproved);
        }
    }
}
