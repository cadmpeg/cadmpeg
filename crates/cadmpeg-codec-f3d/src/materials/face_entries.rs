// SPDX-License-Identifier: Apache-2.0
//! The per-face appearance entries of a body-presentation record
//! ([spec §3.2](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#32-materials)).

use cadmpeg_core::bytes::find_from;
use cadmpeg_core::decode::View;
use cadmpeg_ir::topology::Color;

use super::{
    is_common_visual_token, is_lowercase_guid, lp_utf16_string_at, stated_face_color, EntryOwner,
    FaceAppearanceAssignment,
};
use crate::bytes::{lp_utf16_bounded, take_reference, Reference, TYPED_LOCAL_REFERENCE_LEN};
use crate::records::feature::assembly_features::PLAIN_LOCAL_REFERENCE_LEN;
use crate::records::presentation::{
    APPEARANCE_LIBRARY_ID, GUID_LEN, PROTEIN_ASSET_MANAGER_TYPE_GUID,
};
use crate::records::references::DesignVisualToken;

const TYPED_VERSIONS: [u32; 3] = [15, 16, 17];

const SETTLED_DEFAULT_COLOR_VERSIONS: [u32; 4] = [15, 16, 18, 19];

const LAST_VERSION_WITH_REFERENCE: u32 = 12;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Selector {
    /// Form `0` with a numbered preset.
    Numbered,
    /// Form `1` with a shader family.
    Family,
    /// Form `0` with a shader family.
    FamilyWithoutColor,
    /// Form `0` with a preset of another library.
    OtherLibrary,
}

#[derive(Default)]
pub(super) struct FaceEntries {
    pub(super) settled: Vec<FaceAppearanceAssignment>,
    pub(super) assumed: Vec<FaceAppearanceAssignment>,
    pub(super) assumed_default_colors: usize,
    pub(super) unread: Vec<String>,
}

struct FaceEntry {
    face_guid: String,
    color: Option<Color>,
    has_type_guid: bool,
    /// `None` when a member after the reference has no known form.
    named: Option<NamedAppearance>,
}

pub(super) struct NamedAppearance {
    visual: String,
    pub(super) preset: String,
    selector: Option<Selector>,
    end: usize,
}

impl FaceEntry {
    fn at(bytes: &[u8], start: usize) -> Option<Self> {
        let (face_guid, len) = lp_utf16_string_at(bytes, start)?;
        if !is_lowercase_guid(&face_guid) {
            return None;
        }
        let color_at = start + len;
        let color = normalized_color(bytes, color_at);
        let mut cursor = color_at + 4 * size_of::<f32>();
        let (target, type_guid) = take_reference(bytes, &mut cursor)?.into_local()?;
        if !u32::try_from(target).is_ok_and(|target| target != 0)
            || type_guid
                .is_some_and(|guid| !guid.eq_ignore_ascii_case(PROTEIN_ASSET_MANAGER_TYPE_GUID))
        {
            return None;
        }
        let has_type_guid = type_guid.is_some();
        let named = NamedAppearance::at(bytes, cursor);
        (has_type_guid || color.is_some() || named.is_some()).then_some(Self {
            face_guid,
            color,
            has_type_guid,
            named,
        })
    }

    fn read_into(self, version: Option<u32>, out: &mut FaceEntries) {
        let has_version =
            !self.has_type_guid || version.is_some_and(|version| TYPED_VERSIONS.contains(&version));
        let named = self.named.and_then(|named| {
            let visual_guid = DesignVisualToken::try_from(named.visual).ok()?;
            Some((named.selector?, visual_guid))
        });
        let (Some((selector, visual_guid)), Some(color), true) = (named, self.color, has_version)
        else {
            out.unread.push(self.face_guid);
            return;
        };
        let color = stated_face_color(color);
        if selector == Selector::OtherLibrary && color.is_some() {
            out.unread.push(self.face_guid);
            return;
        }
        let settled = if self.has_type_guid {
            shown_with_type_guid(version, selector) && color.is_none()
        } else {
            selector != Selector::FamilyWithoutColor || color.is_none()
        };
        let assignment = FaceAppearanceAssignment {
            face_guid: self.face_guid,
            common_form: !self.has_type_guid
                && selector != Selector::FamilyWithoutColor
                && is_common_visual_token(&visual_guid),
            visual_guid,
            color,
            owner: EntryOwner::Unknown,
        };
        if settled {
            let assumed_default = selector == Selector::Family
                && assignment.color.is_none()
                && version
                    .is_some_and(|version| !SETTLED_DEFAULT_COLOR_VERSIONS.contains(&version));
            out.assumed_default_colors += usize::from(assumed_default);
            out.settled.push(assignment);
        } else {
            out.assumed.push(assignment);
        }
    }
}

impl NamedAppearance {
    fn at(bytes: &[u8], mut cursor: usize) -> Option<Self> {
        let selector_form = *bytes.get(cursor)?;
        cursor += 1;
        let (visual, len) = lp_utf16_string_at(bytes, cursor)?;
        cursor += len;
        let (library, len) = lp_utf16_string_at(bytes, cursor)?;
        cursor += len;
        let (display_name, end) = lp_utf16_bounded(bytes, cursor, 0..=256)?;
        if display_name.chars().any(char::is_control) {
            return None;
        }
        let (selector, len) = lp_utf16_string_at(bytes, end)?;
        cursor = end + len;
        if View::f32_le_at(bytes, cursor) != Some(0.0)
            || View::f32_le_at(bytes, cursor + size_of::<f32>()) != Some(1.0)
        {
            return None;
        }
        Some(Self {
            visual,
            selector: if library == APPEARANCE_LIBRARY_ID {
                Selector::of(selector_form, &selector)
            } else {
                (selector_form == 0).then_some(Selector::OtherLibrary)
            },
            preset: selector,
            end: cursor + 2 * size_of::<f32>(),
        })
    }
}

fn shown_with_type_guid(version: Option<u32>, selector: Selector) -> bool {
    matches!(
        (version, selector),
        (Some(15 | 16), Selector::Numbered | Selector::OtherLibrary)
            | (Some(16), Selector::FamilyWithoutColor)
    )
}

impl Selector {
    fn of(form: u8, selector: &str) -> Option<Self> {
        let suffix = selector.strip_prefix("Prism")?;
        let numbered = suffix.strip_prefix('-').is_some_and(|number| {
            !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
        });
        let family = !suffix.is_empty() && suffix.bytes().all(|byte| byte.is_ascii_alphanumeric());
        match form {
            0 if numbered => Some(Self::Numbered),
            0 if family => Some(Self::FamilyWithoutColor),
            1 if family => Some(Self::Family),
            _ => None,
        }
    }
}

/// The appearance entry of the body whose visual token is at `visual_at`: an
/// entry with the members of a face entry after its face GUID, from which the
/// members of type version `version` lead exactly to the end of the record,
/// with a reference to a Body container as the last one.
pub(super) fn body_entry(
    record: &[u8],
    visual_at: usize,
    version: u32,
    is_container: impl Fn(u64) -> bool,
) -> Option<NamedAppearance> {
    let form_at = visual_at.checked_sub(1)?;
    let has_head = [PLAIN_LOCAL_REFERENCE_LEN, TYPED_LOCAL_REFERENCE_LEN]
        .into_iter()
        .filter_map(|len| form_at.checked_sub(len))
        .any(|reference_at| {
            let mut cursor = reference_at;
            let target = take_reference(record, &mut cursor).and_then(Reference::into_local);
            let color = reference_at
                .checked_sub(4 * size_of::<f32>())
                .and_then(|color_at| normalized_color(record, color_at));
            cursor == form_at
                && color.is_some()
                && target.is_some_and(|(target, guid)| {
                    target != 0
                        && guid.is_none_or(|guid| {
                            guid.eq_ignore_ascii_case(PROTEIN_ASSET_MANAGER_TYPE_GUID)
                        })
                })
        });
    let named = NamedAppearance::at(record, form_at)?;
    let mut cursor = named.end;
    if version <= LAST_VERSION_WITH_REFERENCE {
        take_reference(record, &mut cursor)?;
    } else {
        let zero_at = cursor + 1;
        if *record.get(cursor)? > 1 || View::u32_le_at(record, zero_at)? != 0 {
            return None;
        }
        cursor = zero_at + size_of::<u32>();
    }
    let (container, _) = take_reference(record, &mut cursor)?.into_local()?;
    (has_head && cursor == record.len() && is_container(container)).then_some(named)
}

pub(super) fn face_entries(bytes: &[u8], version: Option<u32>) -> FaceEntries {
    let mut out = FaceEntries::default();
    let Ok(guid_units) = u32::try_from(GUID_LEN) else {
        return out;
    };
    let mut from = 0;
    while let Some(at) = find_from(bytes, &guid_units.to_le_bytes(), from) {
        let Some(entry) = FaceEntry::at(bytes, at) else {
            from = at + 1;
            continue;
        };
        from = entry.named.as_ref().map_or(at + 1, |named| named.end);
        entry.read_into(version, &mut out);
    }
    out
}

fn normalized_color(bytes: &[u8], offset: usize) -> Option<Color> {
    let component =
        |ordinal: usize| View::f32_le_at(bytes, offset + ordinal * size_of::<f32>()).map(f64::from);
    let color = Color::new(component(0)?, component(1)?, component(2)?, component(3)?)?;
    (color.a() == 1.0).then_some(color)
}

#[cfg(test)]
mod tests;
