// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::test_support::manifest_fixture::{
    api_indirect_reference_extension, api_reference_extension,
};

#[test]
fn manifest_reference_count_is_bounded_before_allocation() {
    let mut bytes = vec![0, 0, 0, 0, 1];
    bytes.extend_from_slice(&u32::MAX.to_le_bytes());
    crate::test_support::with_decode_context(|ctx| {
        let error = parse(ctx, View::over_retained(&bytes)).unwrap_err();
        assert!(matches!(error.0, CodecError::Malformed(_)));
    });
}

#[test]
fn manifest_reference_truncation_keeps_source_location() {
    let bytes = [0; 16];
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::default();
    let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let view = ctx.concat_views(&[root]).unwrap().child(13, 16).unwrap();
    assert_ne!(view.location().space, root.location().space);
    assert_eq!(view.location().offset, 13);
    let error = parse(&ctx, view).unwrap_err();
    assert!(
        matches!(error.0, CodecError::Truncated { location, .. } if location == view.location())
    );
}

fn replace_property(bytes: &mut Vec<u8>, field: &str, value: &str) {
    let mut key = Vec::new();
    crate::test_support::lp_utf16(&mut key, field);
    let at = bytes
        .windows(key.len())
        .position(|window| window == key)
        .unwrap()
        + key.len();
    let count = View::u32_le_at(bytes, at).unwrap();
    let mut replacement = Vec::new();
    crate::test_support::lp_utf16(&mut replacement, value);
    bytes.splice(
        at..at + 4 + usize::try_from(count).unwrap() * 2,
        replacement,
    );
}

#[test]
fn manifest_reference_lineage_disagreement_keeps_lineage_urn() {
    let mut bytes = api_reference_extension(&[(
        "11111111-2222-4333-8444-555555555555",
        "Target",
        "target.f3d",
    )]);
    replace_property(&mut bytes, "LineageId", "urn:adsk.wipprod:dm.lineage:Other");
    crate::test_support::with_decode_context(|ctx| {
        let table = parse(ctx, View::over_retained(&bytes)).unwrap();
        assert_eq!(
            table.documents["target.f3d"]
                .document_id
                .as_ref()
                .unwrap()
                .as_str(),
            "urn:adsk.wipprod:dm.lineage:Target"
        );
        assert_eq!(table.identity_losses.len(), 1);
        assert_eq!(
            table.identity_losses[0].code.local_code(),
            "xref.lineage-disagrees"
        );
        assert!(table.identity_losses[0].message.contains("LineageId"));
        assert!(table.identity_losses[0].message.contains("LineageUrn"));
    });
}

#[test]
fn manifest_reference_blank_identity_preserves_table() {
    for field in ["LineageUrn", "URL"] {
        let mut bytes = api_reference_extension(&[
            ("11111111-2222-4333-8444-555555555555", "First", "first.f3d"),
            (
                "66666666-7777-4888-8999-aaaaaaaaaaaa",
                "Second",
                "second.f3d",
            ),
        ]);
        replace_property(&mut bytes, field, "  ");
        crate::test_support::with_decode_context(|ctx| {
            let table = parse(ctx, View::over_retained(&bytes)).unwrap();
            assert_eq!(table.references.len(), 2);
            let first = &table.documents["first.f3d"];
            assert_eq!(first.document_id.is_none(), field == "LineageUrn");
            assert_eq!(first.version.is_none(), field == "URL");
            assert!(table.documents["second.f3d"].document_id.is_some());
            assert!(table.documents["second.f3d"].version.is_some());
            assert!(table
                .identity_losses
                .iter()
                .any(|loss| loss.code.local_code() == "xref.identity-blank"
                    && loss.message.contains(field)));
        });
    }
}

fn without_classification(bytes: &mut Vec<u8>, count: u32) {
    let mut pair = Vec::new();
    crate::test_support::lp_utf16(&mut pair, "linkClassification");
    crate::test_support::lp_utf16(&mut pair, "OriginalDesign");
    let at = bytes
        .windows(pair.len())
        .position(|window| window == pair)
        .unwrap();
    bytes.drain(at..at + pair.len());
    let prefix: Vec<u8> = [2u32, 4, 1, 0, 6]
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect();
    let at = bytes
        .windows(prefix.len())
        .position(|window| window == prefix)
        .unwrap()
        + 16;
    bytes[at..at + 4].copy_from_slice(&count.to_le_bytes());
}

#[test]
fn cross_form_properties_keep_reference_and_charge_loss() {
    for (form, key, value) in [
        (
            1u32,
            "linkedAssetGUID",
            "11111111-2222-4333-8444-555555555555",
        ),
        (1, "linkedAssetGUID", "invalid-guid"),
        (2, "Internal_IndirectLinkType", "true"),
        (2, "Internal_IndirectLinkType", "invalid-flag"),
        (2, "CreateCloudLink", "false"),
        (2, "CreateCloudLink", "invalid-flag"),
    ] {
        let rows = [(
            "11111111-2222-4333-8444-555555555555",
            "Target",
            "target.f3d",
        )];
        let mut bytes = if form == 1 {
            api_indirect_reference_extension(&rows, false)
        } else {
            let mut bytes = api_reference_extension(&rows);
            without_classification(&mut bytes, 5);
            bytes
        };
        let count = if form == 1 { 6u32 } else { 5u32 };
        let prefix: Vec<u8> = [form, 4, 1, 0, count]
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect();
        let at = bytes
            .windows(prefix.len())
            .position(|w| w == prefix)
            .unwrap()
            + 16;
        bytes[at..at + 4].copy_from_slice(&(count + 1).to_le_bytes());
        crate::test_support::lp_utf16(&mut bytes, key);
        crate::test_support::lp_utf16(&mut bytes, value);
        crate::test_support::with_decode_context(|ctx| {
            let table = parse(ctx, View::over_retained(&bytes)).unwrap();
            assert_eq!(table.references.len(), 1);
            assert_eq!(table.references[0].relative_path.as_str(), "target.f3d");
            assert_eq!(table.references[0].neutron_role.as_str(), rows[0].0);
            let identity = &table.documents["target.f3d"];
            assert_eq!(
                identity.document_id.as_ref().unwrap().as_str(),
                "urn:adsk.wipprod:dm.lineage:Target"
            );
            assert_eq!(
                identity.version.as_ref().unwrap().as_str(),
                "urn:adsk.wipprod:fs.file:vf.Target?version=7"
            );
            assert_eq!(table.identity_losses.len(), 1, "{form}: {key}={value}");
            assert_eq!(
                table.identity_losses[0].code.local_code(),
                "xref.property-uninterpreted"
            );
            assert!(table.identity_losses[0].message.contains(key));
        });
    }
}

#[test]
fn manifest_reference_loss_states_the_file_name_of_a_stored_path() {
    let mut bytes = api_reference_extension(&[(
        "11111111-2222-4333-8444-555555555555",
        "Target",
        "D:/invented-account/Cache/target.f3d",
    )]);
    replace_property(&mut bytes, "LineageId", "urn:adsk.wipprod:dm.lineage:Other");
    crate::test_support::with_decode_context(|ctx| {
        let table = parse(ctx, View::over_retained(&bytes)).unwrap();
        assert_eq!(table.identity_losses.len(), 1);
        let message = &table.identity_losses[0].message;
        assert!(
            message.starts_with("reference 0 (\"target.f3d\"): LineageId"),
            "{message}"
        );
        assert!(!message.contains("invented-account"), "{message}");
    });
}
