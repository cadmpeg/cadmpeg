// SPDX-License-Identifier: Apache-2.0

use crate::test_support::standalone_profiles::{
    standalone_base_tab, standalone_profile_document, standalone_profile_with_consumer,
    standalone_profile_with_function,
};
use crate::SolidEdgeCodec;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use std::io::Cursor;

#[test]
fn navigator_profile_is_a_single_owned_sketch_and_checks() {
    use cadmpeg_ir::design::feature::FeatureOperation;
    let result = SolidEdgeCodec
        .decode(
            &mut Cursor::new(standalone_profile_document(7, 8)),
            &DecodeOptions::default(),
        )
        .unwrap();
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
    let result = SolidEdgeCodec
        .decode(
            &mut Cursor::new(standalone_profile_document(8, 8)),
            &DecodeOptions::default(),
        )
        .unwrap();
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
    let result = SolidEdgeCodec
        .decode(
            &mut Cursor::new(standalone_profile_document(7, 13)),
            &DecodeOptions::default(),
        )
        .unwrap();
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
    let result = SolidEdgeCodec
        .decode(
            &mut Cursor::new(standalone_profile_with_consumer(7, 8, true)),
            &DecodeOptions::default(),
        )
        .unwrap();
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
    let result = SolidEdgeCodec
        .decode(
            &mut Cursor::new(standalone_profile_document(8, 8)),
            &DecodeOptions::default(),
        )
        .unwrap();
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
    let result = SolidEdgeCodec
        .decode(
            &mut Cursor::new(standalone_profile_with_function(
                7,
                8,
                Some(("JMHoleFunction", 68)),
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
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
    let result = SolidEdgeCodec
        .decode(
            &mut Cursor::new(standalone_profile_with_function(
                7,
                8,
                Some(("JMBaseTabFunction", 72)),
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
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
    let result = SolidEdgeCodec
        .decode(
            &mut Cursor::new(standalone_base_tab(7, 8, 0.002, 2.0)),
            &DecodeOptions::default(),
        )
        .unwrap();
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
