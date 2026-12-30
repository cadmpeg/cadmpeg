// SPDX-License-Identifier: Apache-2.0
//! The per-face appearance entries of a body-presentation record
//! ([spec §3.2](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#32-materials)).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::View;
use cadmpeg_ir::topology::Color;

use super::{
    is_common_visual_token, is_lowercase_guid, lp_utf16_string_at, stated_face_color, EntryOwner,
    FaceAppearanceAssignment,
};
use cadmpeg_f3d_native::bytes::{
    lp_utf16_bounded, take_reference, Reference, PLAIN_LOCAL_REFERENCE_LEN,
    TYPED_LOCAL_REFERENCE_LEN,
};
use cadmpeg_f3d_native::records::presentation::{
    APPEARANCE_LIBRARY_ID, GUID_LEN, PROTEIN_ASSET_MANAGER_TYPE_GUID,
};
use cadmpeg_f3d_native::records::references::DesignVisualToken;

const TYPED_VERSIONS: [u32; 3] = [15, 16, 17];

const SETTLED_DEFAULT_COLOR_VERSIONS: [u32; 4] = [15, 16, 18, 19];

const LAST_VERSION_WITH_REFERENCE: u32 = 12;
const RGBA_F32_BYTES: usize = 4 * size_of::<f32>();
const F32_PAIR_BYTES: usize = 2 * size_of::<f32>();

#[derive(Clone, Copy, PartialEq, Eq)]
enum Selector {
    Numbered,
    Family,
    FamilyWithoutColor,
    OtherLibrary,
}

#[derive(Default)]
pub(super) struct FaceEntries {
    pub(super) settled: Vec<FaceAppearanceAssignment>,
    pub(super) assumed: Vec<FaceAppearanceAssignment>,
    pub(super) assumed_default_colors: Vec<String>,
    pub(super) unread: Vec<String>,
}

struct FaceEntry {
    face_guid: String,
    color: Option<Color>,
    has_type_guid: bool,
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
        if !has_lp_lowercase_guid(bytes, start) {
            return None;
        }
        let (face_guid, len) = lp_utf16_string_at(bytes, start)?;
        if !is_lowercase_guid(&face_guid) {
            return None;
        }
        let color_at = start.checked_add(len)?;
        let color = normalized_color(bytes, color_at);
        let mut cursor = color_at.checked_add(RGBA_F32_BYTES)?;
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
            if assumed_default {
                out.assumed_default_colors
                    .push(assignment.face_guid.clone());
            }
            out.settled.push(assignment);
        } else {
            out.assumed.push(assignment);
        }
    }
}

impl NamedAppearance {
    fn at(bytes: &[u8], mut cursor: usize) -> Option<Self> {
        let selector_form = *bytes.get(cursor)?;
        cursor = cursor.checked_add(1)?;
        let (visual, len) = lp_utf16_string_at(bytes, cursor)?;
        cursor = cursor.checked_add(len)?;
        let (library, len) = lp_utf16_string_at(bytes, cursor)?;
        cursor = cursor.checked_add(len)?;
        let (display_name, end) = lp_utf16_bounded(bytes, cursor, 0..=256)?;
        if display_name.chars().any(char::is_control) {
            return None;
        }
        let (selector, len) = lp_utf16_string_at(bytes, end)?;
        cursor = end.checked_add(len)?;
        if View::f32_le_at(bytes, cursor) != Some(0.0)
            || View::f32_le_at(bytes, cursor.checked_add(size_of::<f32>())?) != Some(1.0)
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
            end: cursor.checked_add(F32_PAIR_BYTES)?,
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
                .checked_sub(RGBA_F32_BYTES)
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
        let zero_at = cursor.checked_add(1)?;
        if *record.get(cursor)? > 1 || View::u32_le_at(record, zero_at)? != 0 {
            return None;
        }
        cursor = zero_at.checked_add(size_of::<u32>())?;
    }
    let (container, _) = take_reference(record, &mut cursor)?.into_local()?;
    (has_head && cursor == record.len() && is_container(container)).then_some(named)
}

const _: () = assert!(GUID_LEN == 36);
const GUID_LEN_NEEDLE: [u8; 4] = [36, 0, 0, 0];
static GUID_LEN_FINDER: std::sync::LazyLock<memchr::memmem::Finder<'static>> =
    std::sync::LazyLock::new(|| memchr::memmem::Finder::new(&GUID_LEN_NEEDLE));

fn has_lp_lowercase_guid(bytes: &[u8], start: usize) -> bool {
    let Some(payload) = start.checked_add(4).and_then(|s| {
        s.checked_add(const { GUID_LEN * 2 })
            .and_then(|e| bytes.get(s..e))
    }) else {
        return false;
    };
    for (i, pair) in payload.chunks_exact(2).enumerate() {
        if pair[1] != 0 {
            return false;
        }
        let b = pair[0];
        let ok = if matches!(i, 8 | 13 | 18 | 23) {
            b == b'-'
        } else {
            b.is_ascii_digit() || matches!(b, b'a'..=b'f')
        };
        if !ok {
            return false;
        }
    }
    true
}

pub(super) fn face_entries(bytes: &[u8], version: Option<u32>) -> FaceEntries {
    let mut out = FaceEntries::default();
    let finder = &*GUID_LEN_FINDER;
    let mut from = 0;
    while let Some(rel) = bytes.get(from..).and_then(|rest| finder.find(rest)) {
        let Some(at) = from.checked_add(rel) else {
            break;
        };
        let Some(next_at) = at.checked_add(1) else {
            break;
        };
        let Some(entry) = FaceEntry::at(bytes, at) else {
            from = next_at;
            continue;
        };
        from = entry.named.as_ref().map_or(next_at, |named| named.end);
        entry.read_into(version, &mut out);
    }
    out
}

fn normalized_color(bytes: &[u8], offset: usize) -> Option<Color> {
    let component = |ordinal: usize| {
        let at = offset.checked_add(ordinal.checked_mul(size_of::<f32>())?)?;
        View::f32_le_at(bytes, at).map(f64::from)
    };
    let color = Color::new(component(0)?, component(1)?, component(2)?, component(3)?)?;
    (color.a() == 1.0).then_some(color)
}
