// SPDX-License-Identifier: Apache-2.0
//! Design parameter frames through the full decode.

use std::io::{Cursor, Write};

use super::decode;
use crate::test_support::manifest_fixture::write_synthetic_manifests;
use crate::test_support::native_fixture::f3d_native;

/// A compact null-owner parameter frame decodes through the full decode as a
/// parameter without an owner binding, and its set trailer byte 3 reports the
/// uninterpreted-flag loss.
#[test]
fn compact_null_owner_parameter_reports_its_owner_and_trailer_flag() {
    const TAIL_TYPE_GUID: &str = "B0556F58-EE09-46A7-B18F-E296F48E5B13";
    let target = 19u32;
    let mut frame = Vec::new();
    frame.extend_from_slice(&3u32.to_le_bytes());
    frame.extend_from_slice(b"372");
    frame.extend_from_slice(&901u32.to_le_bytes());
    frame.extend_from_slice(&[0; 15]);
    frame.extend_from_slice(&87u32.to_le_bytes());
    frame.push(0);
    crate::test_support::lp_utf16(&mut frame, "6.35 mm");
    frame.extend_from_slice(&[0, 0, 0, 1, 0]);
    crate::test_support::lp_utf16(&mut frame, "Linear Dimension-2");
    crate::test_support::lp_utf16(&mut frame, "mm");
    crate::test_support::lp_utf16(&mut frame, "d87");
    frame.extend_from_slice(&0.635f64.to_le_bytes());
    frame.extend_from_slice(&[0, 1]);
    frame.extend_from_slice(&target.to_le_bytes());
    frame.extend_from_slice(&[0; 6]);
    let metadata = crate::test_support::streams_fixture::design_metastream_with_records(
        &[(
            TAIL_TYPE_GUID,
            "A7AEA631-985B-4DD1-8CE2-DE2C-14B54081",
            3,
            "CommonData",
            &[u64::from(target)],
        )],
        &[],
    );
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let stored = crate::zip_write::file_options(zip::CompressionMethod::Stored);
    write_synthetic_manifests(&mut zip, stored);
    for (name, payload) in [("BulkStream.dat", frame), ("MetaStream.dat", metadata)] {
        zip.start_file(format!("FusionAssetName[Active]/Design1/{name}"), stored)
            .unwrap();
        zip.write_all(&payload).unwrap();
    }
    let decoded = decode(zip.finish().unwrap().into_inner());
    let native = f3d_native(decoded.ir());
    let [parameter] = native.design_parameters.as_slice() else {
        panic!("expected the one null-owner parameter");
    };
    assert_eq!(parameter.name(), "d87");
    assert_eq!(parameter.owner_record_index(), None);
    let losses = &decoded.report().losses;
    assert!(losses.iter().any(|loss| {
        loss.code == crate::loss::F3dLossCode::ParameterTrailerFlagUninterpreted.kind()
    }));
    assert!(losses
        .iter()
        .any(|loss| loss.code == crate::loss::F3dLossCode::ParameterOwnerUnstored.kind()));
    assert!(!losses
        .iter()
        .any(crate::test_support::parameter_frame_given_up));
}

/// A discriminated parameter frame that sets the header flag decodes through
/// the full decode and reports the uninterpreted header flag.
#[test]
fn a_parameter_with_the_header_flag_decodes_and_reports_the_flag() {
    const TAIL_TYPE_GUID: &str = "B0556F58-EE09-46A7-B18F-E296F48E5B13";
    let mut frame = crate::design::test_support::parameter_record(
        None,
        "2.50 mm",
        "Thickness",
        Some("mm"),
        "d1",
        0.25,
    );
    frame[21] = 1;
    frame[22..26].copy_from_slice(&6u32.to_le_bytes());
    let expression_end = 36 + 4 + 2 * "2.50 mm".len();
    frame.splice(expression_end..expression_end + 9, [0; 10]);
    let metadata = crate::test_support::streams_fixture::design_metastream_with_records(
        &[(
            TAIL_TYPE_GUID,
            "A7AEA631-985B-4DD1-8CE2-DE2C-14B54081",
            3,
            "CommonData",
            &[19],
        )],
        &[],
    );
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let stored = crate::zip_write::file_options(zip::CompressionMethod::Stored);
    write_synthetic_manifests(&mut zip, stored);
    for (name, payload) in [("BulkStream.dat", frame), ("MetaStream.dat", metadata)] {
        zip.start_file(format!("FusionAssetName[Active]/Design1/{name}"), stored)
            .unwrap();
        zip.write_all(&payload).unwrap();
    }
    let decoded = decode(zip.finish().unwrap().into_inner());
    let native = f3d_native(decoded.ir());
    let [parameter] = native.design_parameters.as_slice() else {
        panic!("expected the one Thickness parameter");
    };
    assert_eq!(parameter.name(), "d1");
    assert_eq!(parameter.owner_record_index(), None);
    let losses = &decoded.report().losses;
    assert!(losses.iter().any(|loss| {
        loss.code == crate::loss::F3dLossCode::ParameterHeaderFlagUninterpreted.kind()
    }));
    assert!(!losses
        .iter()
        .any(crate::test_support::parameter_frame_given_up));
}

/// A wide parameter frame that sets the header flag, or the first or the
/// fourth flag byte of its trailer, decodes through the full decode and reports
/// the flag.
#[test]
fn a_wide_parameter_with_an_uninterpreted_flag_decodes_and_reports_it() {
    use crate::loss::F3dLossCode::{
        ParameterHeaderFlagUninterpreted as Header, ParameterTrailerFlagUninterpreted as Trailer,
    };
    const TAIL_TYPE_GUID: &str = "B0556F58-EE09-46A7-B18F-E296F48E5B13";
    let first = [0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0];
    let fourth = [0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0];
    for (kind, owner, header_flag, trailer, code) in [
        ("Thickness", None, 1, [0; 11], Header),
        ("TangencyWeight", Some(0x5d), 0, first, Trailer),
        ("Linear Dimension-2", None, 0, fourth, Trailer),
    ] {
        let mut frame =
            crate::design::test_support::parameter_record(owner, "1", kind, None, "d4", 1.0);
        frame[21] = header_flag;
        frame[22..26].copy_from_slice(&6u32.to_le_bytes());
        frame.splice(22..22, [0; 4]);
        let expression_end = if owner.is_some() { 50 } else { 40 } + 4 + 2;
        frame.splice(expression_end..expression_end + 9, trailer);
        let metadata = crate::test_support::streams_fixture::design_metastream_with_records(
            &[(
                TAIL_TYPE_GUID,
                "A7AEA631-985B-4DD1-8CE2-DE2C-14B54081",
                3,
                "CommonData",
                &[19],
            )],
            &[],
        );
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let stored = crate::zip_write::file_options(zip::CompressionMethod::Stored);
        write_synthetic_manifests(&mut zip, stored);
        for (name, payload) in [("BulkStream.dat", frame), ("MetaStream.dat", metadata)] {
            zip.start_file(format!("FusionAssetName[Active]/Design1/{name}"), stored)
                .unwrap();
            zip.write_all(&payload).unwrap();
        }
        let decoded = decode(zip.finish().unwrap().into_inner());
        let native = f3d_native(decoded.ir());
        let [parameter] = native.design_parameters.as_slice() else {
            panic!("expected the one {kind} parameter");
        };
        assert_eq!(parameter.name(), "d4", "{kind}");
        assert_eq!(parameter.source_kind(), kind);
        assert_eq!(parameter.owner_record_index(), owner, "{kind}");
        assert_eq!(parameter.driving(), None, "{kind}");
        let losses = &decoded.report().losses;
        assert!(
            losses.iter().any(|loss| loss.code == code.kind()),
            "{kind}: {losses:#?}"
        );
        assert!(
            !losses
                .iter()
                .any(crate::test_support::parameter_frame_given_up),
            "{kind}"
        );
    }
}

/// A discriminated parameter frame whose ten-byte trailer sets the second
/// flag byte decodes through the full decode as driven and reports the
/// driven-flag reading.
#[test]
fn ten_byte_trailer_driven_flag_reports_its_reading() {
    const TAIL_TYPE_GUID: &str = "B0556F58-EE09-46A7-B18F-E296F48E5B13";
    let mut frame = crate::design::test_support::parameter_record(
        Some(0x5d),
        "1",
        "Linear Dimension-2",
        None,
        "d4",
        1.0,
    );
    let expression_end = 46 + 4 + 2;
    frame.splice(
        expression_end..expression_end + 9,
        [0, 0, 0, 0, 0, 0, 1, 0, 0, 0],
    );
    let metadata = crate::test_support::streams_fixture::design_metastream_with_records(
        &[(
            TAIL_TYPE_GUID,
            "A7AEA631-985B-4DD1-8CE2-DE2C-14B54081",
            3,
            "CommonData",
            &[19],
        )],
        &[],
    );
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let stored = crate::zip_write::file_options(zip::CompressionMethod::Stored);
    write_synthetic_manifests(&mut zip, stored);
    for (name, payload) in [("BulkStream.dat", frame), ("MetaStream.dat", metadata)] {
        zip.start_file(format!("FusionAssetName[Active]/Design1/{name}"), stored)
            .unwrap();
        zip.write_all(&payload).unwrap();
    }
    let decoded = decode(zip.finish().unwrap().into_inner());
    let native = f3d_native(decoded.ir());
    let [parameter] = native.design_parameters.as_slice() else {
        panic!("expected the one driven parameter");
    };
    assert_eq!(parameter.driving(), Some(false));
    let reported = |code: crate::loss::F3dLossCode| {
        decoded
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == code.kind())
    };
    assert!(reported(
        crate::loss::F3dLossCode::ParameterDrivenFlagAssumed
    ));
    assert!(!reported(
        crate::loss::F3dLossCode::ParameterTrailerFlagUninterpreted
    ));
}

#[test]
fn base_feature_without_result_body_binding_keeps_its_reference() {
    for source_kind in [
        "Base Feature",
        "Elemento base",
        "Temel Özellik",
        "Basiselement",
    ] {
        use crate::layout::base_feature_wide_zero_body as prefix;
        let (mut bulk, mut records) =
            crate::test_support::streams_fixture::generated_design_base_feature_bulkstream();
        let start = usize::try_from(records.last().unwrap().1).unwrap();
        let mut kind = Vec::new();
        crate::test_support::lp_utf16(&mut kind, "Base Feature");
        let kind_at = start
            + bulk[start..]
                .windows(kind.len())
                .position(|bytes| bytes == kind)
                .unwrap();
        let mut source_kind_bytes = Vec::new();
        crate::test_support::lp_utf16(&mut source_kind_bytes, source_kind);
        bulk.splice(
            kind_at..kind_at + kind.len(),
            source_kind_bytes.iter().copied(),
        );
        let label_at = kind_at + source_kind_bytes.len() + 8;
        let mut label = Vec::new();
        crate::test_support::lp_utf16(&mut label, "Unbound result");
        bulk.splice(label_at..label_at + 4, label);
        bulk[start + prefix::ZERO_BODY_MARKER] = 1;
        bulk[start + 29] = 1;
        bulk[start + prefix::SHARED_METADATA_MARKER] = 1;
        bulk[start + prefix::SHARED_METADATA_RECORD..start + prefix::SHARED_METADATA_RECORD + 8]
            .copy_from_slice(&985u64.to_le_bytes());
        let mut types = crate::test_support::streams_fixture::generated_design_types(
            crate::test_support::streams_fixture::GeneratedDesignMetastreamVariant::BaseFeature,
        );
        let scope_type = types
            .iter_mut()
            .find(|entry| entry.0 == "00000000-0000-0000-0000-000000001400")
            .unwrap();
        scope_type.0 = "D7015B81-AB4D-4C89-BED7-AA4411E1964A";
        let timeline_class = format!("{}", 256 + types.len());
        types.push((
            "2F4C1849-1A5A-4F6C-A086-8DD445CBF94B",
            "98542EB9-A4F2-4137-A808-DBB5B3CD6159",
            2,
            "Fusion",
            &[35],
        ));
        records.push((35, u64::try_from(bulk.len()).unwrap()));
        crate::test_support::lp_ascii(&mut bulk, &timeline_class);
        bulk.extend_from_slice(&35_u64.to_le_bytes());
        crate::test_support::lp_ascii(&mut bulk, "Timeline");
        bulk.extend_from_slice(&[0, 0]);
        crate::test_support::push_reference_u64(&mut bulk, 1400);
        bulk.extend_from_slice(&1_u32.to_le_bytes());
        crate::test_support::push_reference_u64(&mut bulk, 1400);
        let metadata =
            crate::test_support::streams_fixture::design_metastream_with_records(&types, &records);
        let archive = crate::test_support::zip_fixture::f3d_with_smbh_and_instance_properties_and_design_with_metastream(
            &crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh(),
            &[], &bulk, &metadata,
        );
        let decoded = decode(archive);
        let native = f3d_native(decoded.ir());
        let scope = native
            .design_parameter_scopes
            .iter()
            .find(|scope| scope.source_kind_name() == source_kind)
            .unwrap();
        assert_eq!(scope.kind_name(), "Base Feature");
        assert!(scope
            .reference_members()
            .values()
            .any(|reference| *reference == 985));
        let feature = decoded
            .ir()
            .design
            .features
            .iter()
            .find(|feature| {
                feature
                    .native_ref
                    .as_ref()
                    .map(cadmpeg_ir::ids::Identity::as_str)
                    == Some(scope.id.as_str())
            })
            .expect("decoded design base feature");
        assert!(
            matches!(&feature.definition.operation, cadmpeg_ir::design::feature::FeatureOperation::Native { kind, .. } if kind.as_str() == "f3d:Base Feature")
        );
    }
}

#[test]
fn derived_instance_with_unresolved_sources_keeps_a_neutral_component_selection() {
    for source_kind in ["DerivedInstance", "LocalizedScope!"] {
        let (mut bulk, records) =
            crate::test_support::streams_fixture::generated_design_copy_paste_bodies_bulkstream();
        let mut previous_kind = Vec::new();
        let mut next_kind = Vec::new();
        crate::test_support::lp_utf16(&mut previous_kind, "CopyPasteBodies");
        crate::test_support::lp_utf16(&mut next_kind, source_kind);
        assert_eq!(previous_kind.len(), next_kind.len());
        let at = bulk
            .windows(previous_kind.len())
            .position(|bytes| bytes == previous_kind)
            .unwrap();
        bulk[at..at + previous_kind.len()].copy_from_slice(&next_kind);
        let mut metadata =
            crate::test_support::streams_fixture::generated_design_copy_paste_bodies_metastream(
                &records,
            );
        let previous_type = b"00000000-0000-0000-0000-000000001400";
        let type_at = metadata
            .windows(previous_type.len())
            .position(|bytes| bytes == previous_type)
            .unwrap();
        metadata[type_at..type_at + previous_type.len()]
            .copy_from_slice(b"66E375EA-40F1-4115-8D83-0F23DD30593E");
        let archive = crate::test_support::zip_fixture::f3d_with_smbh_and_instance_properties_and_design_with_metastream(
            &crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh(), &[], &bulk, &metadata,
        );
        let decoded = decode(archive);
        let native = f3d_native(decoded.ir());
        let scope = native
            .design_parameter_scopes
            .iter()
            .find(|scope| scope.source_kind_name() == source_kind)
            .unwrap();
        let placed = scope
            .placed_occurrences
            .as_ref()
            .expect("unresolved insertion");
        assert!(placed.occurrences.is_empty());
        assert!(!placed.complete());
        assert_eq!(
            scope
                .reference_members()
                .values()
                .copied()
                .collect::<Vec<_>>(),
            [1500, 1600]
        );
        assert!(decoded.report().losses.iter().any(|loss| loss.code
            == crate::loss::F3dLossCode::FeatureDerivedInstanceComponentInsertAssumed.kind()));
        let mut scope = scope.clone();
        scope.id = format!("f3d:fixture@{}", scope.id.trim_start_matches("f3d:"));
        let ids = std::collections::HashSet::from([scope.id.clone()]);
        let paths = crate::design::components::paths::LocalOccurrencePaths::default();
        let losses = crate::design::components::placed::read(
            std::slice::from_mut(&mut scope),
            &ids,
            &crate::design::components::placed::Sources {
                references: &[],
                paths: &paths,
                carriers: &[],
                occurrences: &[],
            },
        );
        assert_eq!(losses.len(), 1);
        let placed = scope.placed_occurrences.as_ref().unwrap();
        assert!(placed.occurrences.is_empty());
        assert!(!placed.complete());
    }
}

/// A commented document parameter keeps its comment through a source-less
/// write in the comment discriminated form, a decode, a second write and a
/// second decode.
#[test]
fn commented_document_parameter_keeps_its_comment_through_a_rewrite() {
    use cadmpeg_ir::codec::write::{EncodeInput, Encoder};

    const COMMENT: &str = "bolt spacing Ø";
    fn write(ir: &cadmpeg_ir::document::CadIr) -> Vec<u8> {
        let mut bytes = Vec::new();
        crate::F3dCodec
            .plan(EncodeInput::new(ir, None))
            .and_then(|plan| plan.write_to(&mut bytes))
            .expect("source-less document parameter encode");
        bytes
    }
    fn comment(ir: &cadmpeg_ir::document::CadIr) -> Option<String> {
        let native = f3d_native(ir);
        let [parameter] = native.design_parameters.as_slice() else {
            panic!("expected the one document parameter");
        };
        assert_eq!(parameter.name(), "Spacing");
        parameter.comment().map(str::to_owned)
    }

    let mut source = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture is admitted");
    let parameter = crate::records::parameters::DesignParameter::try_from(
        crate::records::parameters::DesignParameterDraft {
            id: "f3d:FusionAssetName[Active]/Design1/BulkStream.dat:design-parameter#0".into(),
            byte_offset: 0,
            class_tag: crate::records::references::DesignClassTag::try_from("305".to_owned())
                .unwrap(),
            record_index: 700,
            source_ordinal: 0,
            source: crate::records::parameters::DesignParameterSource::User {
                source_kind: cadmpeg_core::nonblank_literal!("User Parameter"),
                family_discriminator: Some(crate::records::identity::Located {
                    value: crate::records::parameters::DesignParameterDiscriminator::Code0,
                    offset: 22,
                }),
            },
            expression: "12 mm".into(),
            expression_offset: 36,
            source_kind_offset: 70,
            unit: Some(crate::records::identity::RecordedValue {
                value: "mm".into(),
                offset: 110,
            }),
            name: "Spacing".into(),
            name_offset: 120,
            evaluated_value: 1.2,
            evaluated_value_offset: 150,
        },
    )
    .unwrap()
    .with_comment(Some(crate::records::identity::RecordedValue {
        value: COMMENT.into(),
        offset: 30,
    }))
    .unwrap();
    crate::test_support::native_fixture::f3d_native_mut(&mut source)
        .design_parameters
        .push(parameter);

    let decoded = decode(write(&source));
    assert_eq!(comment(decoded.ir()).as_deref(), Some(COMMENT));
    let (mut rewritten, _, _) = decoded.into_parts();
    rewritten.source = None;
    rewritten
        .set_native_unknowns(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            "f3d",
            &[],
        )
        .unwrap();
    let round_trip = decode(write(&rewritten));
    assert_eq!(comment(round_trip.ir()).as_deref(), Some(COMMENT));
}
