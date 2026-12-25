// SPDX-License-Identifier: Apache-2.0

use crate::test_support::standalone_profiles::{
    standalone_base_tab, standalone_profile_document, standalone_profile_with_consumer,
    standalone_profile_with_function,
};

#[test]
fn navigator_profile_is_a_single_owned_sketch_and_checks() {
    use cadmpeg_ir::design::feature::FeatureOperation;
    let result = crate::test_support::decode(standalone_profile_document(7, 8));
    let design = &result.ir().design;
    assert_eq!(design.features.len(), 1);
    assert_eq!(design.sketches.len(), 1);
    assert_eq!(design.sketch_entities.len(), 1);
    assert_eq!(design.sketches[0].owner, design.features[0].id);
    assert_eq!(
        design.features[0].definition.operation,
        FeatureOperation::Sketch(design.sketches[0].id.clone())
    );
    let report = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
    let errors: Vec<_> = report
        .findings
        .iter()
        .filter(|finding| finding.severity >= cadmpeg_ir::report::Severity::Error)
        .collect();
    assert!(errors.is_empty(), "{errors:?}");
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "sketch.standalone-assumed"));
}

#[test]
fn navigator_profile_rejects_wrong_member_list_class() {
    use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily};
    let result = crate::test_support::decode(standalone_profile_document(8, 8));
    assert!(result.ir().design.sketches.is_empty());
    assert!(matches!(
        result.ir().design.features[0].definition.operation,
        FeatureOperation::Unresolved {
            family: OperationFamily::Sketch,
            ..
        }
    ));
    assert!(result.report().losses.iter().any(|loss| loss
        .message
        .contains("its member list is not a profile-2d object")));
}

#[test]
fn navigator_profile_with_an_unread_member_states_the_rest_with_a_loss() {
    use cadmpeg_ir::design::feature::FeatureOperation;
    let result = crate::test_support::decode(standalone_profile_document(7, 13));
    let design = &result.ir().design;
    assert_eq!(design.sketches.len(), 1);
    assert!(design.sketch_entities.is_empty());
    assert_eq!(
        design.features[0].definition.operation,
        FeatureOperation::Sketch(design.sketches[0].id.clone())
    );
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "sketch.relations-unread"));
}

#[test]
fn navigator_profile_has_one_owner_when_a_function_also_names_it() {
    let result = crate::test_support::decode(standalone_profile_with_consumer(7, 8, true));
    assert_eq!(result.ir().design.sketches.len(), 1);
    assert_eq!(result.ir().design.sketch_entities.len(), 1);
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "sketch.unread"));
    assert_eq!(
        result.ir().design.sketches[0].owner,
        crate::features::feature_id(101)
    );
    assert_eq!(
        crate::sketches::stated_sketch(
            result.ir(),
            &crate::features::feature_id(10),
            101,
            "extrusion"
        )
        .unwrap(),
        result.ir().design.sketches[0].id
    );
    let report = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
    assert!(
        !report
            .findings
            .iter()
            .any(|finding| finding.severity >= cadmpeg_ir::report::Severity::Error),
        "{:?}",
        report.findings
    );
}

#[test]
fn a_navigator_profile_whose_member_list_does_not_read_is_incomplete() {
    let result = crate::test_support::decode(standalone_profile_document(8, 8));
    let design = &result.ir().design;
    assert!(design.sketches.is_empty());
    assert_eq!(
        design.features[0].unstated,
        Some(cadmpeg_ir::topology::Unstated::Members)
    );
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "sketch.unread"));
}

#[test]
fn a_hole_on_a_navigator_profile_reads_the_profile_frame() {
    let result = crate::test_support::decode(standalone_profile_with_function(
        7,
        8,
        Some(("JMHoleFunction", 68)),
    ));
    assert_eq!(result.ir().design.sketches.len(), 1);
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.message.contains("its profile is not a stated sketch")));
}

#[test]
fn a_base_tab_on_a_navigator_profile_names_the_profile() {
    use cadmpeg_ir::design::feature::FeatureOperation;
    let result = crate::test_support::decode(standalone_profile_with_function(
        7,
        8,
        Some(("JMBaseTabFunction", 72)),
    ));
    let design = &result.ir().design;
    assert_eq!(design.sketches.len(), 1);
    let tab = design
        .features
        .iter()
        .find(|feature| feature.id == crate::features::feature_id(10))
        .unwrap();
    let options = match &tab.definition.operation {
        FeatureOperation::Unresolved { native_options, .. }
        | FeatureOperation::Native { native_options, .. } => native_options,
        other => panic!("expected an untyped base tab, found {other:?}"),
    };
    assert!(options.keys().any(|key| key.as_str().ends_with(":profile")));
}

#[test]
fn a_base_tab_with_its_slots_on_a_navigator_profile_reads_as_a_wall() {
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::ops::sheet_metal::{NormalSide, SheetMetalKind};
    let result = crate::test_support::decode(standalone_base_tab(7, 8, 0.002, 2.0));
    let design = &result.ir().design;
    assert_eq!(design.sketches.len(), 1);
    let tab = design
        .features
        .iter()
        .find(|feature| feature.id == crate::features::feature_id(10))
        .unwrap();
    let FeatureOperation::SheetMetal(sheet) = &tab.definition.operation else {
        panic!(
            "expected a sheet-metal wall, found {:?}",
            tab.definition.operation
        );
    };
    let SheetMetalKind::Wall {
        thickness, side, ..
    } = &sheet.kind
    else {
        panic!("expected a wall, found {:?}", sheet.kind);
    };
    assert!(thickness.is_some());
    assert_eq!(*side, Some(NormalSide::Along));
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "sheet-metal.base-tab-unread"));
}

#[test]
fn navigator_profile_header_settles_standalone_sketch_without_loss() {
    use crate::test_support::{
        cluster_and_map, cluster_table, document, navigator_body, profile_group, type_table,
        Member2d, Object, ProfileFrame, SKETCH_CLASSES,
    };
    let build = |kind: u8, marker: u8, count: u16| {
        let frame = ProfileFrame {
            origin: [0.0, 0.0, 0.0],
            normal: [0.0, 0.0, 1.0],
            x_axis: [1.0, 0.0, 0.0],
        };
        let mut objects = profile_group(
            100,
            &frame,
            1,
            200,
            &[Member2d::Line([0.0, 0.0, 0.01, 0.0])],
        );
        let profile = objects.iter_mut().find(|object| object.id == 101).unwrap();
        profile.body[crate::layout::profile::KIND - 8] = kind;
        profile.body[crate::layout::profile::KIND_MARKER - 8] = marker;
        profile.body
            [crate::layout::profile::CURVE_COUNT - 8..crate::layout::profile::CURVE_COUNT - 6]
            .copy_from_slice(&count.to_le_bytes());
        objects.push(Object {
            id: 1,
            form: 0,
            flags: 0,
            body: vec![0; 8],
        });
        objects.push(Object {
            id: 5000,
            form: 4,
            flags: 0,
            body: navigator_body([1, 2, 3], &[101]),
        });
        objects.sort_by_key(|object| object.id);
        let (cluster, map) = cluster_and_map(&objects);
        document(&[
            ("PSMcluster0", cluster),
            ("PSMspacemap/0x00000000", map),
            ("PSMclustertable", cluster_table(&[0])),
            ("PSMtypetable", type_table(&SKETCH_CLASSES, &[])),
        ])
    };
    let has_assumed = |bytes: Vec<u8>| {
        crate::test_support::decode(bytes)
            .report()
            .losses
            .iter()
            .any(|loss| loss.code.local_code() == "sketch.standalone-assumed")
    };
    assert!(!has_assumed(build(0, 1, 1)));
    assert!(has_assumed(build(2, 1, 1)));
    assert!(has_assumed(build(1, 1, 1)));
    assert!(has_assumed(build(0, 1, 0)));
    assert!(has_assumed(build(0, 0, 1)));
}
