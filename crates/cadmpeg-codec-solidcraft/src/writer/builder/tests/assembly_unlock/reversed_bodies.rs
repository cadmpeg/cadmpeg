// SPDX-License-Identifier: Apache-2.0
//! Reversed bodies in an independent component.

use super::*;

#[test]
fn a_reversed_independent_body_is_imported_and_named_in_the_report() {
    let mut ir = independent_component();
    design::feature(&mut ir, "Unsupported").definition.operation =
        FeatureOperation::ReverseBodies(Box::new(cadmpeg_ir::design::ops::body::ReverseBodies {
            bodies: Selection {
                at: Anchor::Current,
                picks: Picks::Unread,
                native: None,
            },
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
        }));
    let built = built_document(&ir, Encoding::Json, Some(test_step_exporter)).unwrap();
    assert_eq!(names_of(&built.document), ["Sketch", "Extrude", "Import1"]);
    assert_eq!(
        built.lowering.features[2].source_operation,
        FeatureOperationKind::Typed(cadmpeg_ir::design::feature::OperationFamily::ReverseBodies)
    );
    assert_eq!(built.lowering.features[2].outcome, LoweringOutcome::Frozen);
    assert!(built.losses.iter().any(|loss| {
        loss.code == SolidcraftLossCode::WriterHistoryStepFallback.kind()
            && loss.message.contains("ReverseBodies")
    }));
}
