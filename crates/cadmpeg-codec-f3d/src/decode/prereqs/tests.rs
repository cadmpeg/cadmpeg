// SPDX-License-Identifier: Apache-2.0

use std::io::{Cursor, Write};

use crate::design::decode::scopes::parameter_scope::{
    decode_parameter_scopes_with_mode, ParameterScopeSources, PrereqMode,
};
use crate::records::entity_header::{BaseTypeGuid, SegmentType, SegmentTypeData};
use crate::records::identity::ReferenceRun;
use crate::records::parameters::{DesignParameterOwner, DesignParameterOwnerWire};
use crate::test_support::manifest_fixture::write_synthetic_manifests;
use crate::test_support::zip_fixture::with_scan;
use crate::test_support::{indexed_header, lp_utf16, push_reference_u64};

fn append_named_scope_frame(
    bytes: &mut Vec<u8>,
    class_tag: [u8; 3],
    record_index: u32,
    kind: &str,
    label: &str,
) {
    let start = bytes.len();
    indexed_header(bytes, class_tag, record_index);
    bytes.resize(start + 100, 0);
    bytes.extend_from_slice(&4u32.to_le_bytes());
    for member in [110, 111, 120, 121] {
        push_reference_u64(bytes, member);
    }
    bytes.extend_from_slice(&u32::MAX.to_le_bytes());
    lp_utf16(bytes, kind);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    lp_utf16(bytes, label);
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 3]);
    push_reference_u64(bytes, 602);
    bytes.push(0);
    bytes.extend_from_slice(&4u32.to_le_bytes());
    bytes.extend_from_slice(&257u32.to_le_bytes());
    bytes.extend_from_slice(&1.25f64.to_le_bytes());
    bytes.extend_from_slice(&257u32.to_le_bytes());
    push_reference_u64(bytes, 601);
    bytes.extend_from_slice(&[1, 0, 0]);
    push_reference_u64(bytes, 600);
    bytes.push(0);
    bytes.push(0);
    indexed_header(bytes, *b"260", record_index);
}

fn build_type_row(ordinal: usize, guid: &str, entity_id: u64) -> SegmentType {
    let offset = u64::try_from(ordinal).unwrap();
    SegmentType::try_new(
        crate::ids::native_design_type_id("FusionAssetName[Active]/Design1/MetaStream.dat", offset),
        SegmentTypeData {
            byte_offset: offset,
            type_guid: guid.to_owned().try_into().unwrap(),
            type_guid_offset: 0,
            base_type_guid: BaseTypeGuid::Absent,
            version: 1,
            version_offset: 0,
            module: "Fusion".into(),
            entities: ReferenceRun::unlocated(vec![entity_id]),
        },
    )
    .unwrap()
}

#[test]
fn prereq_mode_prefilter_keeps_placements_joints_and_parameter_owners() {
    let mut bytes = Vec::new();
    let specs: &[([u8; 3], u32, &str, &str, &str)] = &[
        (
            *b"256",
            100,
            "8DFDD543-F823-43AA-BDAF-C638E023F0A0",
            "Assemble",
            "Assemble1",
        ),
        (
            *b"257",
            101,
            "0EE4A83E-464B-4235-A62F-984F15834C27",
            "Canvas",
            "Canvas1",
        ),
        (
            *b"258",
            102,
            "02E8AA49-08B8-439C-A8C7-221BE20143D8",
            "JointOrigin",
            "JointOrigin1",
        ),
        (
            *b"259",
            103,
            "DD405BC2-D673-44F0-8833-5CB2A1C186C7",
            "Extrude",
            "OwnedExtrude",
        ),
        (
            *b"261",
            104,
            "A07D5F17-68CB-464D-9935-BF68E98A865F",
            "Fillet",
            "SkippedFillet",
        ),
    ];
    for &(tag, rec, _, kind, label) in specs {
        append_named_scope_frame(&mut bytes, tag, rec, kind, label);
    }

    let stored = crate::zip_write::file_options(zip::CompressionMethod::Stored);
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    write_synthetic_manifests(&mut zip, stored);
    zip.start_file("FusionAssetName[Active]/Design1/BulkStream.dat", stored)
        .unwrap();
    zip.write_all(&bytes).unwrap();
    let archive = zip.finish().unwrap().into_inner();

    let types = vec![
        build_type_row(0, specs[0].2, u64::from(specs[0].1)),
        build_type_row(1, specs[1].2, u64::from(specs[1].1)),
        build_type_row(2, specs[2].2, u64::from(specs[2].1)),
        build_type_row(3, specs[3].2, u64::from(specs[3].1)),
        build_type_row(4, "00000000-0000-0000-0000-000000000000", 0),
        build_type_row(5, specs[4].2, u64::from(specs[4].1)),
    ];
    let owners = [DesignParameterOwner::try_from(DesignParameterOwnerWire {
        id: crate::ids::native_design_parameter_owner_id(
            "FusionAssetName[Active]/Design1/BulkStream.dat",
            900,
        ),
        byte_offset: 0,
        frame_length: 99,
        class_tag: "262".to_owned().try_into().unwrap(),
        record_index: 900,
        scope_record_index: 103,
        local_ordinal: 0,
        evaluated_value: 2.0,
        evaluated_value_offset: 40,
        parameter_record_index: 901,
        owned_ordinal: 0,
        variant: None,
        companion_record_index: 902,
    })
    .unwrap()];

    with_scan(&archive, |scan| {
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let sources = ParameterScopeSources {
            types: &types,
            parameter_owners: &owners,
            ..Default::default()
        };
        let full = decode_parameter_scopes_with_mode(&ctx, scan, &sources, PrereqMode::FullDesign)
            .unwrap();
        assert_eq!(full.scopes.len(), 5);

        let geom =
            decode_parameter_scopes_with_mode(&ctx, scan, &sources, PrereqMode::GeometryOnly)
                .unwrap();
        let geom_labels = geom
            .scopes
            .iter()
            .filter_map(|scope| scope.label.as_ref().map(|label| label.value.as_str()))
            .collect::<Vec<_>>();
        assert_eq!(geom_labels, vec!["Assemble1", "Canvas1"]);

        let non_history =
            decode_parameter_scopes_with_mode(&ctx, scan, &sources, PrereqMode::NonHistoryDesign)
                .unwrap();
        let nh_labels = non_history
            .scopes
            .iter()
            .filter_map(|scope| scope.label.as_ref().map(|label| label.value.as_str()))
            .collect::<Vec<_>>();
        assert_eq!(
            nh_labels,
            vec!["Assemble1", "Canvas1", "JointOrigin1", "OwnedExtrude"]
        );
    });
}

#[test]
fn non_history_design_deduplicates_duplicate_scope_envelopes() {
    let mut bytes = Vec::new();
    append_named_scope_frame(&mut bytes, *b"256", 100, "Assemble", "Assemble1");
    append_named_scope_frame(&mut bytes, *b"256", 100, "Assemble", "Assemble1");

    let stored = crate::zip_write::file_options(zip::CompressionMethod::Stored);
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    write_synthetic_manifests(&mut zip, stored);
    zip.start_file("FusionAssetName[Active]/Design1/BulkStream.dat", stored)
        .unwrap();
    zip.write_all(&bytes).unwrap();
    let archive = zip.finish().unwrap().into_inner();

    with_scan(&archive, |scan| {
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let full = super::decode(&ctx, scan).unwrap();
        let non_history =
            super::decode_with_mode(&ctx, scan, PrereqMode::NonHistoryDesign).unwrap();
        assert_eq!(full.design_parameter_scopes.len(), 1);
        assert_eq!(non_history.design_parameter_scopes.len(), 1);
    });
}

#[test]
fn a_timeline_keeps_the_history_states_of_the_items_without_a_scope() {
    use crate::records::entity_header::{
        DesignFeatureTimeline, DesignTimelineFrame, DesignTimelineItemHistory,
    };
    use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
    use crate::records::identity::Located;
    use std::num::NonZeroU64;

    let stream = "f3d:Design/BulkStream.dat";
    let history = |record_index| DesignTimelineItemHistory {
        record_index,
        state: None,
        associated_scopes: Vec::new(),
        previous_state: None,
    };
    let timeline = DesignFeatureTimeline::try_new(
        crate::ids::native_design_feature_timeline_id_in_stream(stream, 100),
        DesignTimelineFrame::test_items(
            100,
            [10, 11, 12]
                .map(|value| Located { value, offset: 0 })
                .to_vec(),
        ),
        "256".to_owned().try_into().unwrap(),
        NonZeroU64::new(1).unwrap(),
        1,
        NonZeroU64::new(1).unwrap(),
    )
    .unwrap()
    .with_item_histories([10, 11, 12].map(history).to_vec())
    .unwrap();
    let scope = |stream: &str, record| {
        DesignParameterScope::empty(
            &format!("{stream}:design-parameter-scope#{record}"),
            DesignFeatureKind::BaseFeature,
            record,
        )
    };
    let mut timelines = [timeline];
    super::drop_scope_histories(
        &mut timelines,
        &[scope(stream, 11), scope("f3d:Other/BulkStream.dat", 12)],
    );
    assert_eq!(timelines[0].item_histories(), [10, 12].map(history));
}
