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
use crate::bytes::{lp_utf16_bounded, take_reference};
use crate::records::presentation::{APPEARANCE_LIBRARY_ID, GUID_LEN};
use crate::records::references::DesignVisualToken;

/// The Protein asset manager record, which each face entry references.
const PROTEIN_ASSET_MANAGER: u64 = 1;
const PROTEIN_ASSET_MANAGER_TYPE_GUID: &str = "2C54F6D6-5C2B-4C4A-89A2-2AB486EF152D";

/// The type versions of a body-presentation record in which a face entry can
/// have an inline type GUID.
const TYPED_VERSIONS: [u32; 3] = [15, 16, 17];

/// The preset of the appearance library that a face entry names.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Selector {
    /// Form `0` with a numbered preset.
    Numbered,
    /// Form `1` with a shader family.
    Family,
    /// Form `0` with a shader family.
    FamilyWithoutColor,
}

/// The face entries of one Design primary-index frame.
#[derive(Default)]
pub(super) struct FaceEntries {
    pub(super) settled: Vec<FaceAppearanceAssignment>,
    /// The assignments of entries whose reading is assumed.
    pub(super) assumed: Vec<FaceAppearanceAssignment>,
    /// The face GUIDs of the entries that are not read.
    pub(super) unread: Vec<String>,
}

/// One face entry as it is stored.
struct FaceEntry {
    face_guid: String,
    color: Option<Color>,
    has_type_guid: bool,
    /// `None` when a member after the reference has no known form.
    named: Option<NamedAppearance>,
}

/// The members of a face entry after its reference.
struct NamedAppearance {
    visual: String,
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
        if target != PROTEIN_ASSET_MANAGER
            || type_guid
                .is_some_and(|guid| !guid.eq_ignore_ascii_case(PROTEIN_ASSET_MANAGER_TYPE_GUID))
        {
            return None;
        }
        Some(Self {
            face_guid,
            color,
            has_type_guid: type_guid.is_some(),
            named: NamedAppearance::at(bytes, cursor),
        })
    }

    /// Add what the entry states in a body-presentation record of type version
    /// `version`. `None` stands for a record of another type.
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
        let settled = if self.has_type_guid {
            shown_with_type_guid(version, selector) && color.is_none()
        } else {
            selector != Selector::FamilyWithoutColor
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
            selector: (library == APPEARANCE_LIBRARY_ID)
                .then(|| Selector::of(selector_form, &selector))
                .flatten(),
            end: cursor + 2 * size_of::<f32>(),
        })
    }
}

/// Whether Fusion shows the appearance of an entry with an inline type GUID and
/// the default colour on its face.
fn shown_with_type_guid(version: Option<u32>, selector: Selector) -> bool {
    matches!(
        (version, selector),
        (Some(15 | 16), Selector::Numbered) | (Some(16), Selector::FamilyWithoutColor)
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

/// Decode the face entries of one Design primary-index frame. `version` is the
/// type version of a body-presentation record.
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

/// The RGBA components of a face entry when they are normalized and opaque.
fn normalized_color(bytes: &[u8], offset: usize) -> Option<Color> {
    let component =
        |ordinal: usize| View::f32_le_at(bytes, offset + ordinal * size_of::<f32>()).map(f64::from);
    let color = Color::new(component(0)?, component(1)?, component(2)?, component(3)?)?;
    (color.a() == 1.0).then_some(color)
}

#[cfg(test)]
mod tests;
