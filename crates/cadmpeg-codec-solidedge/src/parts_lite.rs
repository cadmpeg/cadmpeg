// SPDX-License-Identifier: Apache-2.0
//! Body entries of the `PartsLiteData` stream and the display state they
//! state (`docs/formats/solidedge.md` §12.2).

use std::collections::BTreeMap;

use cadmpeg_core::decode::View;

use crate::layout::{
    parts_lite_body_entry as entry, parts_lite_body_name as body_name,
    parts_lite_older_body_entry as older,
};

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

/// The display state and body name that a body entry states, and the body
/// role that an older body entry states by its kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    pub(crate) displayed: bool,
    pub(crate) name: Option<String>,
    pub(crate) older_role: Option<OlderRole>,
}

/// The body role that the kind of an older body entry states.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OlderRole {
    Design,
    Construction,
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
    let mut states = BTreeMap::new();
    let mut from = 0;
    while let Some((start, form)) = next_entry(bytes, from) {
        if let Some((identifier, entry)) = body_entry(bytes, start, form) {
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
    /// The one body entry states the first design body.
    Sole,
    /// The entries state another body, or one of them does not read.
    Unproved,
}

/// The design bodies that the marked body entries state.
pub(crate) fn design_entries(bytes: &[u8]) -> DesignEntries {
    let mut found = DesignEntries::Absent;
    let mut from = 0;
    while let Some((start, form)) = next_entry(bytes, from) {
        let kind_at = match form {
            Form::Current => entry::KIND,
            Form::Older => older::KIND,
        };
        match View::u32_le_at(bytes, start + kind_at) {
            Some(KIND_DESIGN)
                if found == DesignEntries::Absent && body_entry(bytes, start, form).is_some() =>
            {
                found = DesignEntries::Sole;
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

/// The two layouts of a body entry, told apart by the word after `QQQQ`.
#[derive(Debug, Clone, Copy)]
enum Form {
    Current,
    Older,
}

/// The start and layout of the first entry marker at or after `from`.
fn next_entry(bytes: &[u8], mut from: usize) -> Option<(usize, Form)> {
    loop {
        let at = bytes
            .get(from..)?
            .windows(entry::MAGIC_VALUE.len())
            .position(|window| window == entry::MAGIC_VALUE)?;
        let start = from.checked_add(at)?;
        match View::u32_le_at(bytes, start.checked_add(entry::MAGIC_VALUE.len())?) {
            Some(entry::MARKER_WORD_VALUE) => return Some((start, Form::Current)),
            Some(older::MARKER_WORD_VALUE) => return Some((start, Form::Older)),
            _ => from = start.checked_add(1)?,
        }
    }
}

/// The body identifier and content of the entry at `start`, when the entry
/// has the layout of `form`.
fn body_entry(bytes: &[u8], start: usize, form: Form) -> Option<(u32, Entry)> {
    let word =
        |offset: usize| -> Option<u32> { View::u32_le_at(bytes, start.checked_add(offset)?) };
    // The feature name, with its NUL code unit, that starts at `len`.
    let feature_name_end = |count_at: usize, len: usize| -> Option<usize> {
        let count = usize::try_from(word(count_at)?).ok()?;
        let name_at = start.checked_add(len)?;
        let name = bytes.get(name_at..name_at.checked_add(count.checked_mul(2)?)?)?;
        (count > 0 && name.ends_with(&[0, 0])).then_some(())?;
        name_at.checked_add(name.len())
    };
    match form {
        Form::Current => {
            let kind = word(entry::KIND)?;
            matches!(kind, KIND_DESIGN | KIND_CONSTRUCTION | KIND_ADDED_DESIGN).then_some(())?;
            let flags = word(entry::FLAGS)?;
            (flags & FULL_ENTRY != 0).then_some(())?;
            let tail = feature_name_end(entry::NAME_COUNT, entry::LEN)?;
            Some((
                word(entry::BODY_ID)?,
                Entry {
                    displayed: flags & DISPLAYED != 0,
                    name: body_name_at(bytes, tail),
                    older_role: None,
                },
            ))
        }
        Form::Older => {
            let older_role = match word(older::KIND)? {
                KIND_DESIGN => OlderRole::Design,
                KIND_CONSTRUCTION => OlderRole::Construction,
                _ => return None,
            };
            let flags = word(older::FLAGS)?;
            feature_name_end(older::NAME_COUNT, older::LEN)?;
            Some((
                word(older::BODY_ID)?,
                Entry {
                    displayed: flags & DISPLAYED != 0,
                    name: None,
                    older_role: Some(older_role),
                },
            ))
        }
    }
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
    use super::{design_entries, display_states, entries, DesignEntries, OlderRole};
    use crate::test_support::{body_entry, older_body_entry};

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
    fn one_design_entry_states_one_design_body() {
        let bytes = body_entry(0x0010_0800, 1, 1, "Body");
        assert_eq!(design_entries(&bytes), DesignEntries::Sole);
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

    #[test]
    fn an_older_entry_states_its_role_and_display() {
        let mut bytes = older_body_entry(0x0000_0800, 1, 3);
        bytes.extend(older_body_entry(0, 2, 4));
        let read = entries(&bytes);
        assert_eq!(read.len(), 2);
        let design = read.get(&3).expect("design entry");
        assert!(design.displayed);
        assert_eq!(design.older_role, Some(OlderRole::Design));
        assert_eq!(design.name, None);
        let construction = read.get(&4).expect("construction entry");
        assert!(!construction.displayed);
        assert_eq!(construction.older_role, Some(OlderRole::Construction));
        assert_eq!(design_entries(&bytes), DesignEntries::Unproved);
        assert_eq!(
            design_entries(&older_body_entry(0, 1, 3)),
            DesignEntries::Sole
        );
    }

    #[test]
    fn a_truncated_or_unterminated_older_entry_is_not_read() {
        let whole = older_body_entry(0x0000_0800, 1, 3);
        for length in [
            8,
            12,
            crate::layout::parts_lite_older_body_entry::LEN,
            whole.len() - 1,
        ] {
            assert!(entries(&whole[..length]).is_empty(), "{length}");
            assert_eq!(design_entries(&whole[..length]), DesignEntries::Unproved);
        }
        let mut open = whole.clone();
        let last = open.len() - 2;
        open[last] = b'x';
        assert!(entries(&open).is_empty());
        assert_eq!(design_entries(&open), DesignEntries::Unproved);
    }

    #[test]
    fn a_second_older_design_entry_and_an_older_added_design_entry_prevent_proof() {
        for kind in [1, 15] {
            let mut bytes = older_body_entry(0x0000_0800, 1, 1);
            bytes.extend(older_body_entry(0x0000_0800, kind, 2));
            assert_eq!(design_entries(&bytes), DesignEntries::Unproved);
        }
    }
}
