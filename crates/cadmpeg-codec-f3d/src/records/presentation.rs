// SPDX-License-Identifier: Apache-2.0
//! Stable Design identities and library markers for body presentation records.

use crate::bytes::{is_guid_prefix, lp_utf16_bounded};

/// Width of the GUID prefix in a serialized visual token.
pub(crate) const GUID_LEN: usize = 36;
const POST_2015_SUFFIX: &str = "_Post2015";

/// Parse a visual token as a GUID followed by zero or more `_Post2015`
/// revision markers.
pub(crate) fn visual_token(value: &str) -> Option<usize> {
    if !is_guid_prefix(value) {
        return None;
    }
    let mut suffix = &value[GUID_LEN..];
    let mut post_2015_revisions = 0;
    while let Some(rest) = suffix.strip_prefix(POST_2015_SUFFIX) {
        suffix = rest;
        post_2015_revisions += 1;
    }
    suffix.is_empty().then_some(post_2015_revisions)
}

/// The most code units of a visual token that the decoder reads.
// resource-cap: MAX_VISUAL_TOKEN_UNITS = 2
const MAX_VISUAL_TOKEN_UNITS: usize = 4096;

/// Read the LP-UTF16 visual token at `at`, and return the offset after it.
pub(crate) fn lp_visual_token(bytes: &[u8], at: usize) -> Option<(String, usize)> {
    lp_utf16_bounded(bytes, at, GUID_LEN..=MAX_VISUAL_TOKEN_UNITS)
        .filter(|(value, _)| visual_token(value).is_some())
}

/// Stable Design type of a body record that owns its presentation envelope.
pub(crate) const BODY_PRESENTATION_TYPE_GUID: &str = "D3937028-C20C-4E65-B010-94AD418A5C20";
pub(crate) const BODY_PRESENTATION_BASE_TYPE_GUID: &str = "63D6AD42-466A-40B7-9CCD-EB21BC500EF6";
pub(crate) const BODY_PRESENTATION_TYPE_VERSION: u32 = 19;

/// Type GUID of the Protein asset manager.
pub(crate) const PROTEIN_ASSET_MANAGER_TYPE_GUID: &str = "2C54F6D6-5C2B-4C4A-89A2-2AB486EF152D";

/// Stable Design type of the B-rep container referenced by a body
/// presentation.
pub(crate) const BREP_CONTAINER_TYPE_GUID: &str = "CD57BC48-50EC-47DC-975A-FB6DEA72F4DA";
pub(crate) const BREP_CONTAINER_TYPE_VERSION: u32 = 4;

/// Stable Design type of the scene entity referenced by a body presentation.
pub(crate) const BODY_SCENE_NODE_TYPE_GUID: &str = "702b9cd2-537c-429e-8cc4-22beeeb98c37";
pub(crate) const BODY_SCENE_NODE_TYPE_VERSION: u32 = 1;

/// Stable Design type family containing the body-visibility browser-node
/// member form.
pub(crate) const BROWSER_NODE_TYPE_GUID: &str = "D26351F0-5940-4D23-AA20-2C35475A6D9E";
pub(crate) const BROWSER_NODE_BASE_TYPE_GUID: &str = "CB844AB6-240D-4fc9-9C9F-3679DC896D6F";
pub(crate) const BROWSER_NODE_TYPE_VERSION: u32 = 2;

/// Marker that opens a bare-owner body presentation envelope.
pub(crate) const BODY_PRESENTATION_MATERIAL_ENVELOPE_ID: &str =
    "D87FBE62-3B12-4CA8-9014-BAD31ABDB101";
/// Physical-material library identifier in a body presentation envelope.
pub(crate) const PHYSICAL_MATERIAL_LIBRARY_ID: &str = "C1EEA57C-3F56-45FC-B8CB-A9EC46A9994C";
/// Appearance library identifier in a legacy body presentation envelope.
pub(crate) const APPEARANCE_LIBRARY_ID: &str = "BA5EE55E-9982-449B-9D66-9F036540E140";
/// Appearance-library identifier pair in a current body presentation envelope.
pub(crate) const MODERN_APPEARANCE_LIBRARY_IDS: [&str; 2] = [
    "08861000-1D69-CF2A-C082-CBD98E7E5D7F",
    "005E1000-55CE-AFB6-81A1-36E3EF077C5F",
];

/// Whether a token names a physical material rather than one of its aspects.
pub(crate) fn is_physical_material_token(value: &str) -> bool {
    value.starts_with("PrismMaterial") && !value.contains("_physmat_aspects")
}

pub(crate) fn physical_material_envelope_end(bytes: &[u8], at: usize) -> Option<usize> {
    use crate::bytes::lp_utf16_bounded_view;
    let (asset, after_asset) = lp_utf16_bounded_view(bytes, at, 36..=36)?;
    if !asset.is_guid_hyphenated() {
        return None;
    }
    let (library, after_library) = lp_utf16_bounded_view(bytes, after_asset, 0..=36)?;
    if !(library.is_empty() || library.is_guid_hyphenated()) {
        return None;
    }
    let (_, after_label) = lp_utf16_bounded_view(bytes, after_library, 0..=256)?;
    let (_, end) = lp_utf16_bounded_view(bytes, after_label, 1..=256)?;
    Some(end)
}

#[cfg(test)]
mod tests {
    #[test]
    fn visual_token_retains_revision_depth_as_record_identity() {
        let base =
            super::visual_token("11111111-2222-3333-4444-555555555555").expect("base visual token");
        let revised = super::visual_token("11111111-2222-3333-4444-555555555555_Post2015_Post2015")
            .expect("revision-suffixed visual token");
        let revised_case_variant =
            super::visual_token("11111111-2222-3333-4444-555555555555_post2015_post2015");

        assert_ne!(base, revised);
        assert_eq!(revised, 2);
        assert!(revised_case_variant.is_none());
        assert!(super::visual_token("11111111-2222-3333-4444-555555555555_unrecognized").is_none());
    }

    #[test]
    fn a_visual_token_reads_to_its_largest_length() {
        let read = |value: &str| {
            let mut bytes = Vec::new();
            crate::test_support::lp_utf16(&mut bytes, value);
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
