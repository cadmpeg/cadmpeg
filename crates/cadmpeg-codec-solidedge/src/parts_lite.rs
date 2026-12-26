// SPDX-License-Identifier: Apache-2.0
//! Body entries of the `PartsLiteData` stream and the display state they
//! state (`docs/formats/solidedge.md` §12.2).

use cadmpeg_core::bytes::find_from;
use std::collections::BTreeMap;

use cadmpeg_core::decode::View;

use crate::body_records::OwnedBody;
use crate::layout::{
    parts_lite_body_entry as entry, parts_lite_body_name as body_name,
    parts_lite_older_body_entry as older,
};

pub(crate) const STREAM: &str = "PartsLiteData";

const DISPLAYED: u32 = 0x0800;
const FULL_ENTRY: u32 = 0x0010_0000;
const KIND_DESIGN: u32 = 1;
const KIND_CONSTRUCTION: u32 = 2;
const KIND_ADDED_DESIGN: u32 = 15;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    pub(crate) displayed: bool,
    pub(crate) name: Option<String>,
    /// Whether the owner record of the body states `name` too.
    pub(crate) owner_states_name: bool,
    pub(crate) older_role: Option<OlderRole>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OlderRole {
    Design,
    Construction,
}

const NAME_LIMIT: usize = 255;

pub(crate) fn entries(bytes: &[u8]) -> BTreeMap<u32, Entry> {
    let mut states: BTreeMap<u32, Option<Entry>> = BTreeMap::new();
    let mut from = 0;
    while let Some((start, form)) = next_entry(bytes, from) {
        if let Some((identifier, entry)) = body_entry(bytes, start, form) {
            states
                .entry(identifier)
                .and_modify(|slot| {
                    if slot.as_ref() != Some(&entry) {
                        *slot = None;
                    }
                })
                .or_insert(Some(entry));
        }
        let Some(next) = start.checked_add(1) else {
            break;
        };
        from = next;
    }
    states
        .into_iter()
        .filter_map(|(id, entry)| Some((id, entry?)))
        .collect()
}

/// Marks the names of `entries` that the owner record of their body states too.
pub(crate) fn confirm_names(entries: &mut BTreeMap<u32, Entry>, owned: &BTreeMap<u32, OwnedBody>) {
    for (identifier, entry) in entries {
        entry.owner_states_name = match (&entry.name, owned.get(identifier)) {
            (Some(name), Some(body)) => body.states_name(name),
            _ => false,
        };
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DesignEntries {
    Absent,
    Sole,
    Unproved,
}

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

#[derive(Debug, Clone, Copy)]
enum Form {
    Current,
    Older,
}

fn next_entry(bytes: &[u8], mut from: usize) -> Option<(usize, Form)> {
    loop {
        let start = find_from(bytes, &entry::MAGIC_VALUE, from)?;
        match View::u32_le_at(bytes, start.checked_add(entry::MAGIC_VALUE.len())?) {
            Some(entry::MARKER_WORD_VALUE) => return Some((start, Form::Current)),
            Some(older::MARKER_WORD_VALUE) => return Some((start, Form::Older)),
            _ => from = start.checked_add(1)?,
        }
    }
}

fn body_entry(bytes: &[u8], start: usize, form: Form) -> Option<(u32, Entry)> {
    let word =
        |offset: usize| -> Option<u32> { View::u32_le_at(bytes, start.checked_add(offset)?) };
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
                    owner_states_name: false,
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
                    owner_states_name: false,
                    older_role: Some(older_role),
                },
            ))
        }
    }
}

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
    use super::{entries, DISPLAYED, FULL_ENTRY, KIND_DESIGN};
    use crate::test_support::body_entry;

    #[test]
    fn conflicting_duplicate_body_entries_are_poisoned() {
        let mut bytes = body_entry(FULL_ENTRY | DISPLAYED, KIND_DESIGN, 42, "BodyA");
        bytes.extend_from_slice(&body_entry(FULL_ENTRY, KIND_DESIGN, 42, "BodyB"));
        assert!(
            !entries(&bytes).contains_key(&42),
            "conflicting duplicate PartsLiteData body id must not silently keep the first entry"
        );
    }
}
