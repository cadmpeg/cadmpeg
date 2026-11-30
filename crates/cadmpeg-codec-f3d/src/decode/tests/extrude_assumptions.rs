// SPDX-License-Identifier: Apache-2.0

use super::super::report_design_projection_gaps;
use crate::loss::F3dLossCode;
use crate::native::F3dNative;
use crate::records::feature::extrude::{
    DesignExtrudeExtent, DesignExtrudeOperation, DesignExtrudePrologue, DesignExtrudeStart,
};
use crate::records::feature::fixed_parameters::DesignFixedExtrudeParameters;
use crate::records::feature::scope::{
    DesignExtrudeScope, DesignParameterScope, DesignParameterScopeDraft, DesignScopePayload,
};
use crate::records::references::DesignClassTag;
use crate::records::topology::sketch_profile::{
    DesignSketchProfileOperand, DesignSketchProfileOperandDraft,
};
use cadmpeg_core::serde_erase::json;

const STREAM: &str = "f3d:Design/BulkStream.dat";
const SCOPE_ID: &str = "f3d:Design/BulkStream.dat:scope#12";
const FEATURE_ID: &str = "test:model:feature#extrude";

fn class_tag(tag: &str) -> DesignClassTag {
    DesignClassTag::try_from(tag.to_owned()).unwrap()
}

fn scope(extent: DesignExtrudeExtent, start: DesignExtrudeStart) -> DesignParameterScope {
    scope_with(extent, start, None, None)
}

fn scope_with(
    extent: DesignExtrudeExtent,
    start: DesignExtrudeStart,
    extrude_profile: Option<DesignSketchProfileOperand>,
    fixed_extrude_parameters: Option<DesignFixedExtrudeParameters>,
) -> DesignParameterScope {
    let (direction, sides) = match extent {
        DesignExtrudeExtent::OneSidedDistance => (1, [1, 0]),
        DesignExtrudeExtent::OneSidedToFace => (1, [2, 0]),
        DesignExtrudeExtent::TwoSidedToFaces => (2, [2, 0]),
        DesignExtrudeExtent::TwoSidedDistance => (2, [1, 1]),
        DesignExtrudeExtent::TwoSidedDistanceToFace
        | DesignExtrudeExtent::TwoSidedDistanceToFaceControlOne => (2, [1, 2]),
        DesignExtrudeExtent::TwoSidedDistanceThroughAll => (2, [1, 4]),
        DesignExtrudeExtent::TwoSidedTargetToDistanceOptionZero => (2, [2, 1]),
        DesignExtrudeExtent::TwoSidedToTargetsOptionZero
        | DesignExtrudeExtent::TwoSidedToTargetsOptionTwo => (2, [2, 2]),
        DesignExtrudeExtent::SymmetricDistance => (3, [1, 0]),
        _ => panic!("extent outside these tests"),
    };
    DesignParameterScope::try_new(
        DesignParameterScopeDraft {
            id: SCOPE_ID.into(),
            byte_offset: 100,
            class_tag: class_tag("301"),
            record_index: 12,
            frame_length: 200,
            kind_offset: 210,
            payload: DesignScopePayload::Extrude(Some(DesignExtrudeScope {
                extrude_prologue: Some(DesignExtrudePrologue::ReferenceAware {
                    reference: None,
                    operation: DesignExtrudeOperation::NewBody,
                    operation_offset: 128,
                    direction_face_extend_values: [direction, 2],
                    side_extent_discriminators: sides,
                    side_extent_discriminator_offsets: [177, 190],
                    first_side_target_ordinal: None,
                    distance_tail: None,
                    opaque_distance_word: None,
                    extent,
                    direction_face_extend_offsets: [132, 136],
                    direction_reversed: false,
                    direction_reversed_offset: 140,
                    solid_operation: true,
                    solid_operation_offset: 141,
                    start,
                    start_offset: 142,
                }),
                fixed_extrude_parameters,
                extrude_profile,
                ..Default::default()
            })),
            feature_ordinal: std::num::NonZeroU32::MIN,
            feature_ordinal_offset: 0,
            label: None,
            history_state_id: None,
            previous_history_state_id: None,
            previous_history_state_id_offset: None,
            reference_count_offset: 180,
            reference_members: crate::records::identity::ReferenceRun::from_columns(
                vec![100, 101],
                vec![185, 196],
                "reference_members",
            )
            .unwrap(),
            unclosed_construction_operand_groups: Vec::new(),
            deleted_members: None,
            paired_class_tag: class_tag("261"),
            paired_byte_offset: 300,
        }
        .with_fixture_layout(),
    )
    .unwrap()
}

fn sketch_profile() -> DesignSketchProfileOperand {
    DesignSketchProfileOperand::try_new(DesignSketchProfileOperandDraft {
        sketch_absent: false,
        scope_reference_ordinal: 0,
        record_index: 100,
        byte_offset: 300,
        class_tag: class_tag("308"),
        asset_id: crate::records::mesh::DesignRelaxedGuidText::try_from(
            "e72ed0d8-58b4-4b8e-800d-5eaeea9c0c4b".to_owned(),
        )
        .unwrap(),
        asset_id_offset: 330,
        entity_id: crate::records::identity::DesignEntityId::try_from("0_172".to_owned()).unwrap(),
        entity_reference_offset: 420,
        compact_tail_flags: None,
        region_selection: None,
        paired_class_tag: class_tag("259"),
        paired_byte_offset: 520,
    })
    .unwrap()
}

fn definition(
    profile: &str,
    start: serde_json::Value,
    extent: serde_json::Value,
) -> cadmpeg_ir::features::FeatureDefinition {
    let mut value = cadmpeg_core::json!({"kind": "operation", "value": {"kind": "extrude", "value": {"profile": {"kind": "planar", "value": {"kind": "native", "value": profile}},
        "direction": {"kind": "profile_normal"},
        "op": "new_body",
        "solid": true}}});
    value["value"]["value"]["start"] = start;
    value["value"]["value"]["extent"] = extent;
    json::from_value(value).unwrap()
}

fn blind(length: f64) -> serde_json::Value {
    cadmpeg_core::json!({"termination": {"kind": "blind", "length": length}})
}

fn one_sided() -> serde_json::Value {
    cadmpeg_core::json!({"kind": "one_sided", "side": blind(2.0)})
}

fn profile_plane() -> serde_json::Value {
    cadmpeg_core::json!({"kind": "profile_plane"})
}

fn notes(
    native: &F3dNative,
    definition: cadmpeg_ir::features::FeatureDefinition,
    code: F3dLossCode,
) -> Vec<String> {
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    ir.model.features.push(cadmpeg_ir::features::Feature {
        product_definition: None,
        id: cadmpeg_ir::features::FeatureId::mint(FEATURE_ID).unwrap(),
        ordinal: 0,
        name: None,
        suppressed: None,
        dependencies: Default::default(),
        source_properties: Default::default(),
        source_tag: Some("Extrude".into()),
        source_text: None,
        source_content: Default::default(),
        evaluation: cadmpeg_ir::features::evaluation::FeatureEvaluation::from_definition(
            definition,
        ),
        native_ref: Some(SCOPE_ID.into()),
    });
    let mut report = cadmpeg_ir::codec::DecodeBody {
        transfer: cadmpeg_ir::report::decode::DecodeTransfer::at(
            cadmpeg_core::decode::DecodeDepth::Design,
            true,
        ),
        coverage: cadmpeg_ir::report::decode::Coverage::default(),
        losses: Vec::new(),
        notes: Vec::new(),
        transfer_ledger: Default::default(),
    };
    report_design_projection_gaps(
        &mut report,
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &ir,
        native,
        &crate::design::sketches::Sketches::default(),
    )
    .unwrap();
    report
        .losses
        .into_iter()
        .filter(|loss| loss.code == code.kind())
        .map(|loss| loss.message)
        .collect()
}

fn native_with(scope: DesignParameterScope) -> F3dNative {
    let mut native = F3dNative::default();
    native.design_parameter_scopes.push(scope);
    native
}

#[test]
fn native_scope_profile_reports_its_unresolved_sketch_placement() {
    let code = F3dLossCode::FeatureExtrudeSketchPlacementNative;
    let native = native_with(scope_with(
        DesignExtrudeExtent::OneSidedDistance,
        DesignExtrudeStart::ProfilePlane,
        Some(sketch_profile()),
        None,
    ));
    assert_eq!(
        notes(&native, definition(SCOPE_ID, profile_plane(), one_sided()), code),
        [format!("Extrude {FEATURE_ID} retains its sketch profile in the native scope because its placement is unresolved.")]
    );

    let group_profile = format!("{STREAM}:operand-group#13");
    assert!(notes(
        &native,
        definition(&group_profile, profile_plane(), one_sided()),
        code
    )
    .is_empty());
}

#[test]
fn group_free_extrude_start_reports_the_unresolved_face() {
    let code = F3dLossCode::FeatureExtrudeStartFaceUnresolved;
    let native_code = F3dLossCode::FeatureFaceSelectionNative;
    let native = native_with(scope(
        DesignExtrudeExtent::OneSidedDistance,
        DesignExtrudeStart::FromFace,
    ));
    let start = |face| cadmpeg_core::json!({"kind": "from_face", "face": face, "offset": -5.0});
    let unresolved = definition(
        SCOPE_ID,
        start(cadmpeg_core::json!({"kind": "unresolved"})),
        one_sided(),
    );
    assert_eq!(notes(&native, unresolved.clone(), code).len(), 1);
    assert!(notes(&native, unresolved, native_code).is_empty());

    let native_face = definition(
        SCOPE_ID,
        start(cadmpeg_core::json!({
            "kind": "native",
            "value": format!("{STREAM}:operand-group#13")
        })),
        one_sided(),
    );
    assert!(notes(&native, native_face.clone(), code).is_empty());
    assert_eq!(notes(&native, native_face, native_code).len(), 1);
}
