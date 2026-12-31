// SPDX-License-Identifier: Apache-2.0
//! Stable Design identities and library markers for body presentation records.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::bytes::{is_guid_prefix, lp_utf16_bounded};

pub const GUID_LEN: usize = 36;
const POST_2015_SUFFIX: &str = "_Post2015";

pub fn visual_token(value: &str) -> Option<usize> {
    if !is_guid_prefix(value) {
        return None;
    }
    let mut suffix = &value[GUID_LEN..];
    let mut post_2015_revisions: usize = 0;
    while let Some(rest) = suffix.strip_prefix(POST_2015_SUFFIX) {
        suffix = rest;
        post_2015_revisions = post_2015_revisions.checked_add(1)?;
    }
    suffix.is_empty().then_some(post_2015_revisions)
}

// resource-cap: MAX_VISUAL_TOKEN_UNITS = 2
const MAX_VISUAL_TOKEN_UNITS: usize = 4096;

pub fn lp_visual_token(bytes: &[u8], at: usize) -> Option<(String, usize)> {
    lp_utf16_bounded(bytes, at, GUID_LEN..=MAX_VISUAL_TOKEN_UNITS)
        .filter(|(value, _)| visual_token(value).is_some())
}

pub const BODY_PRESENTATION_TYPE_GUID: &str = "D3937028-C20C-4E65-B010-94AD418A5C20";
pub const BODY_PRESENTATION_BASE_TYPE_GUID: &str = "63D6AD42-466A-40B7-9CCD-EB21BC500EF6";
pub const BODY_PRESENTATION_TYPE_VERSION: u32 = 19;

pub const PROTEIN_ASSET_MANAGER_TYPE_GUID: &str = "2C54F6D6-5C2B-4C4A-89A2-2AB486EF152D";

pub const BREP_CONTAINER_TYPE_GUID: &str = "CD57BC48-50EC-47DC-975A-FB6DEA72F4DA";
pub const BREP_CONTAINER_TYPE_VERSION: u32 = 4;

pub const BODY_SCENE_NODE_TYPE_GUID: &str = "702b9cd2-537c-429e-8cc4-22beeeb98c37";
pub const BODY_SCENE_NODE_TYPE_VERSION: u32 = 1;

pub const BROWSER_NODE_TYPE_GUID: &str = "D26351F0-5940-4D23-AA20-2C35475A6D9E";
pub const BROWSER_NODE_BASE_TYPE_GUID: &str = "CB844AB6-240D-4fc9-9C9F-3679DC896D6F";
pub const BROWSER_NODE_TYPE_VERSION: u32 = 2;

pub const BODY_PRESENTATION_MATERIAL_ENVELOPE_ID: &str = "D87FBE62-3B12-4CA8-9014-BAD31ABDB101";
pub const PHYSICAL_MATERIAL_LIBRARY_ID: &str = "C1EEA57C-3F56-45FC-B8CB-A9EC46A9994C";
pub const APPEARANCE_LIBRARY_ID: &str = "BA5EE55E-9982-449B-9D66-9F036540E140";
pub const MODERN_APPEARANCE_LIBRARY_IDS: [&str; 2] = [
    "08861000-1D69-CF2A-C082-CBD98E7E5D7F",
    "005E1000-55CE-AFB6-81A1-36E3EF077C5F",
];

pub fn is_physical_material_token(value: &str) -> bool {
    value.starts_with("PrismMaterial") && !value.contains("_physmat_aspects")
}

pub fn physical_material_envelope_end(bytes: &[u8], at: usize) -> Option<usize> {
    use crate::bytes::{lp_utf16_bounded_view, Utf16Controls};
    let (asset, after_asset) = lp_utf16_bounded_view(bytes, at, 36..=36, Utf16Controls::Allow)?;
    if !asset.is_guid_hyphenated() {
        return None;
    }
    let (library, after_library) =
        lp_utf16_bounded_view(bytes, after_asset, 0..=36, Utf16Controls::Allow)?;
    if !(library.is_empty() || library.is_guid_hyphenated()) {
        return None;
    }
    let (_, after_label) =
        lp_utf16_bounded_view(bytes, after_library, 0..=256, Utf16Controls::Allow)?;
    let (_, end) = lp_utf16_bounded_view(bytes, after_label, 1..=256, Utf16Controls::Allow)?;
    Some(end)
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_visual_token_reads_to_its_largest_length() {
        let read = |value: &str| {
            let mut bytes = Vec::new();
            cadmpeg_test_support::bytes::push_lp_utf16(&mut bytes, value);
            super::lp_visual_token(&bytes, 0).map(|(value, end)| (value, end == bytes.len()))
        };
        let guid = "11111111-2222-3333-4444-555555555555";
        for (suffixes, expected) in [(0, true), (24, true), (25, true), (451, true), (452, false)] {
            let token = format!("{guid}{}", "_Post2015".repeat(suffixes));
            let stated = expected.then(|| (token.clone(), true));
            assert_eq!(read(&token), stated, "{suffixes} suffixes");
        }
        assert_eq!(read(&format!("{guid}{}", "_Pre2015".repeat(30))), None);
    }
}
