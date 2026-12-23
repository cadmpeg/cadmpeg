// SPDX-License-Identifier: Apache-2.0

use crate::records::feature::patterns::{
    DesignPathPatternSettings, PATH_PATTERN_SETTINGS_TYPE, PATH_PATTERN_START_TYPE,
};
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::identity::Located;

fn settings() -> DesignPathPatternSettings {
    DesignPathPatternSettings {
        reordered_owners: false,
        assumed_frame: false,
        settings_record_index: Some(322),
        settings_byte_offset: Some(1_000),
        total_extent: Some(Located {
            value: false,
            offset: 1_156,
        }),
        flipped: Some(Located {
            value: false,
            offset: 1_080,
        }),
        path_oriented: Some(Located {
            value: false,
            offset: 1_081,
        }),
        symmetric: Some(Located {
            value: false,
            offset: 1_082,
        }),
        compute_option: Some(Located {
            value: 2,
            offset: 1_144,
        }),
        first_distance: Some(Located {
            value: cadmpeg_ir::scalar::FiniteReal::ZERO,
            offset: 1_094,
        }),
        start_fraction: Some(Located {
            value: cadmpeg_ir::scalar::FiniteReal::ZERO,
            offset: 1_124,
        }),
        path_group_record_index: Some(333),
        start_record_index: Some(319),
        start_frame_end: Some(2_197),
        start_parameter: Some(Located {
            value: cadmpeg_ir::scalar::FiniteReal::ZERO,
            offset: 2_025,
        }),
    }
}

fn native(
    settings: DesignPathPatternSettings,
    members: Vec<u32>,
    start_version: u32,
) -> crate::native::F3dNative {
    use crate::records::entity_header::{BaseTypeGuid, SegmentType, SegmentTypeData};
    let types = [
        (PATH_PATTERN_SETTINGS_TYPE.0, PATH_PATTERN_SETTINGS_TYPE.1),
        (PATH_PATTERN_START_TYPE.0, start_version),
    ];
    let mut scope = DesignParameterScope::empty(
        "f3d:Design1/BulkStream.dat:design-parameter-scope#10",
        DesignFeatureKind::PathPattern,
        315,
    );
    scope
        .try_edit(|draft| {
            draft.reference_members = crate::records::identity::ReferenceRun::unlocated(members);
            draft.layout_fixture_frame();
        })
        .unwrap();
    if let crate::records::feature::scope::DesignScopePayloadMut::PathPattern(slot) =
        scope.payload_mut()
    {
        *slot = Some(settings);
    }
    crate::native::F3dNative {
        design_types: types
            .into_iter()
            .enumerate()
            .map(|(offset, (guid, version))| {
                SegmentType::try_new(
                    format!("f3d:Design1/MetaStream.dat:design-type#{offset}"),
                    SegmentTypeData {
                        byte_offset: cadmpeg_core::decode::u64_from_index(offset),
                        type_guid: guid.to_owned().try_into().unwrap(),
                        type_guid_offset: 4,
                        base_type_guid: BaseTypeGuid::Absent,
                        version,
                        version_offset: 44,
                        module: "Fusion".into(),
                        entities: crate::records::identity::ReferenceRun::unlocated(vec![
                            if offset == 0 { 322 } else { 319 },
                        ]),
                    },
                )
                .unwrap()
            })
            .collect(),
        design_record_headers: [
            (322, "256", 1_000),
            (319, "257", 2_000),
            (320, "258", 2_300),
        ]
        .into_iter()
        .map(
            |(record_index, class_tag, byte_offset)| crate::records::decal::DesignRecordHeader {
                id: format!("f3d:Design1/BulkStream.dat:design-record-header#{byte_offset}"),
                record_index,
                class_tag: class_tag.to_owned().try_into().unwrap(),
                byte_offset,
            },
        )
        .collect(),
        design_parameter_scopes: vec![scope],
        ..Default::default()
    }
}

fn finding_count(native: &crate::native::F3dNative) -> usize {
    crate::test_support::with_decode_context(|decode| {
        let ir = cadmpeg_ir::CadIr::empty();
        let ctx = crate::validate::Ctx::new(
            &ir,
            native,
            decode,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        );
        let mut findings = Vec::new();
        super::validate(&ctx, &mut findings);
        findings.len()
    })
}

#[test]
fn path_pattern_settings_link_their_typed_records_and_offsets() {
    assert_eq!(finding_count(&native(settings(), vec![319, 333], 3)), 0);
    let mut missing_value = settings();
    missing_value.start_parameter = None;
    assert_eq!(finding_count(&native(missing_value, vec![319, 333], 3)), 0);
    let mut partial = settings();
    partial.flipped = None;
    partial.start_parameter = None;
    partial.start_record_index = None;
    partial.start_frame_end = None;
    assert_eq!(finding_count(&native(partial, vec![333], 3)), 0);
    let mut moved_flag = settings();
    moved_flag.flipped.as_mut().unwrap().offset = 1_079;
    assert_eq!(finding_count(&native(moved_flag, vec![319, 333], 3)), 1);
    // Two references before the controls move the distance type, and an offset
    // between two references is no distance type.
    for (offset, findings) in [(1_178, 0), (1_177, 1), (1_145, 1)] {
        let mut listed = settings();
        listed.total_extent.as_mut().unwrap().offset = offset;
        assert_eq!(
            finding_count(&native(listed, vec![319, 333], 3)),
            findings,
            "{offset}"
        );
    }
    let mut moved_compute = settings();
    moved_compute.compute_option.as_mut().unwrap().offset = 1_143;
    assert_eq!(finding_count(&native(moved_compute, vec![319, 333], 3)), 1);
    let mut moved_fraction = settings();
    moved_fraction.start_fraction.as_mut().unwrap().offset = 1_125;
    assert_eq!(finding_count(&native(moved_fraction, vec![319, 333], 3)), 1);
    let mut moved_distance = settings();
    moved_distance.first_distance.as_mut().unwrap().offset = 1_095;
    assert_eq!(finding_count(&native(moved_distance, vec![319, 333], 3)), 1);
    let mut moved_side = settings();
    moved_side.symmetric.as_mut().unwrap().offset = 1_083;
    assert_eq!(finding_count(&native(moved_side, vec![319, 333], 3)), 1);
    let mut moved_start = settings();
    moved_start.start_parameter.as_mut().unwrap().offset = 2_026;
    assert_eq!(finding_count(&native(moved_start, vec![319, 333], 3)), 1);
    assert_eq!(finding_count(&native(settings(), vec![333], 3)), 1);
    assert_eq!(finding_count(&native(settings(), vec![319], 3)), 1);
    assert_eq!(finding_count(&native(settings(), vec![319, 333], 4)), 1);
    let mut moved_settings = settings();
    moved_settings.settings_byte_offset = Some(1_001);
    assert_eq!(finding_count(&native(moved_settings, vec![319, 333], 3)), 1);
    let mut unknown_settings = settings();
    unknown_settings.settings_record_index = Some(321);
    assert_eq!(
        finding_count(&native(unknown_settings, vec![319, 333], 3)),
        1
    );
    let mut wrong_start = settings();
    wrong_start.start_parameter = None;
    wrong_start.start_frame_end = None;
    wrong_start.start_record_index = Some(333);
    assert_eq!(finding_count(&native(wrong_start, vec![319, 333], 3)), 1);
    let start_only = DesignPathPatternSettings {
        start_record_index: Some(319),
        start_frame_end: Some(2_197),
        start_parameter: settings().start_parameter,
        ..Default::default()
    };
    assert_eq!(finding_count(&native(start_only, vec![319], 3)), 0);
    let mut missing_end = settings();
    missing_end.start_frame_end = None;
    assert_eq!(finding_count(&native(missing_end, vec![319, 333], 3)), 0);
    let mut wrong_end = settings();
    wrong_end.start_frame_end = Some(2_198);
    assert_eq!(finding_count(&native(wrong_end, vec![319, 333], 3)), 1);
    let mut inner = native(settings(), vec![319, 333], 3);
    inner
        .design_record_headers
        .push(crate::records::decal::DesignRecordHeader {
            id: "f3d:Design1/BulkStream.dat:design-record-header#2100".into(),
            record_index: 321,
            class_tag: "258".to_owned().try_into().unwrap(),
            byte_offset: 2_100,
        });
    assert_eq!(finding_count(&inner), 1);
    if let crate::records::feature::scope::DesignScopePayloadMut::PathPattern(Some(settings)) =
        inner.design_parameter_scopes[0].payload_mut()
    {
        settings.start_frame_end = None;
    }
    assert_eq!(finding_count(&inner), 1);
    let mut overflowing = settings();
    overflowing.start_frame_end = None;
    overflowing.start_parameter = None;
    let mut overflowing = native(overflowing, vec![319, 333], 3);
    overflowing.design_record_headers[1].byte_offset = u64::MAX - 100;
    assert_eq!(finding_count(&overflowing), 1);
}
