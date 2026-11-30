// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::{DecodeArena, DecodePolicy};
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::ops::{
    body as body_ops, dressup as dressup_ops,
    shared::{Limit, LinearLayout, PatternLayout, Spacing, Span},
    sheet_metal::{NormalSide, SheetMetalKind},
};
use cadmpeg_ir::design::options::{BodyForm, Boolean, SymmetricMeasure, Targets};
use cadmpeg_ir::design::selection::{Picks, Selection};
use cadmpeg_ir::features as old;
use cadmpeg_ir::features::evaluation::FeatureEvaluation;
use cadmpeg_ir::features::selections::DistinctMembers;
use cadmpeg_ir::features::{FeatureContent, FeatureId};
use cadmpeg_ir::scalar::{Length, PositiveLength};
use serde_json::Value;
use std::collections::BTreeMap;

use super::*;
use crate::feature::{maps, operation};

/// The production v11 validation of a projected part.
fn validate(ir: &CadIr) -> Result<Vec<cadmpeg_ir::report::check::Finding>, CodecError> {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
    crate::validate::design_v11_findings_from_arenas(&ctx, ir)
}

fn legacy(kind: &str, value: Value) -> LegacyOperation {
    let fields = serde_json::Map::from_iter([
        ("kind".to_owned(), Value::String(kind.to_owned())),
        ("value".to_owned(), value),
    ]);
    json::from_value(Value::Object(fields)).expect("synthetic operation")
}

fn project_value(kind: &str, value: Value) -> FeatureOperation {
    let operation = typed(&legacy(kind, value), selections::SketchData::default(), &[])
        .expect("typed projection");
    let wire = json::to_value(&operation).expect("v11 wire");
    let decoded: FeatureOperation = json::from_value(wire).expect("admitted v11 operation");
    assert_eq!(operation, decoded);
    operation
}

fn profile() -> Value {
    json!({"kind":"native","value":"inventor:pmdc:profile#synthetic"})
}
fn native_selection() -> Value {
    json!({"kind":"native","value":"inventor:pmdc:selection#synthetic"})
}
fn length(value: f64) -> Length {
    Length::new(value).expect("length")
}
fn positive(value: f64) -> PositiveLength {
    PositiveLength::new(value).expect("positive")
}

fn extrude() -> LegacyOperation {
    legacy(
        "extrude",
        json!({"profile":{"kind":"planar","value":profile()},"direction":{"kind":"explicit","vector":[0.0,0.0,-2.0],"source":{"kind":"custom"}},"start":{"kind":"profile_plane"},"extent":{"kind":"two_sided","first":{"termination":{"kind":"blind","length":8.0}},"second":{"termination":{"kind":"blind","length":3.0}}},"op":"cut","solid":true}),
    )
}

const SELECTION: &str = "inventor:pmdc:selection#synthetic";
const PROFILE_NAME: &str = "inventor:pmdc:profile#synthetic";

fn direction(x: f64, y: f64, z: f64) -> cadmpeg_ir::features::geometry::FeatureDirection3 {
    cadmpeg_ir::features::geometry::FeatureDirection3::new(cadmpeg_ir::math::Vector3::new(x, y, z))
        .expect("direction")
}

fn unit(x: f64, y: f64, z: f64) -> cadmpeg_ir::units::UnitVector3 {
    cadmpeg_ir::units::UnitVector3::normalized_nonzero(
        cadmpeg_ir::features::geometry::FiniteVector3::new(cadmpeg_ir::math::Vector3::new(x, y, z))
            .expect("vector"),
    )
    .expect("unit")
}

fn vector(x: f64, y: f64, z: f64) -> cadmpeg_ir::features::geometry::FiniteVector3 {
    cadmpeg_ir::features::geometry::FiniteVector3::new(cadmpeg_ir::math::Vector3::new(x, y, z))
        .expect("vector")
}

fn point(x: f64, y: f64, z: f64) -> cadmpeg_ir::features::geometry::FinitePoint3 {
    cadmpeg_ir::features::geometry::FinitePoint3::new(cadmpeg_ir::math::Point3::new(x, y, z))
        .expect("point")
}

fn feature_id(name: &str) -> FeatureId {
    FeatureId::mint(name).expect("id")
}

fn blind(value: f64) -> operation::Side {
    operation::Side {
        termination: operation::Termination::Blind(
            cadmpeg_ir::scalar::NonZeroLength::new(value).expect("length"),
        ),
        draft: None,
    }
}

fn native_profile(name: &str) -> maps::ProfileRead {
    maps::ProfileRead::Native(name.to_owned())
}

fn body_name(name: &str) -> maps::BodyOperand {
    maps::BodyOperand::one(name.to_owned())
}

fn extrude_record() -> operation::Operation {
    operation::Operation::Extrude {
        profile: native_profile(PROFILE_NAME),
        direction: unit(0.0, 0.0, -2.0),
        origin: operation::ExtrudeOrigin::ProfilePlane,
        extent: Box::new(operation::Extent::Two {
            first: blind(8.0),
            second: blind(3.0),
        }),
        op: operation::BodyBoolean::Cut,
        solid: true,
    }
}

fn admit(operation: &operation::Operation) -> FeatureOperation {
    let (stated, reason, partial) = recorded::stated(operation, selections::SketchData::default());
    assert!(reason.is_none(), "{}", reason.unwrap_or("reason"));
    assert!(!partial);
    let wire = json::to_value(&stated).expect("v11 wire");
    let decoded: FeatureOperation = json::from_value(wire).expect("admitted v11 operation");
    assert_eq!(stated, decoded);
    stated
}

fn project_with(
    ir: &mut CadIr,
    operations: &BTreeMap<String, operation::Operation>,
) -> Vec<LossNote> {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
    super::super::project_history(&ctx, ir, &BTreeMap::default(), false).expect("history");
    let original = ir.model.clone();
    let mut losses = Vec::new();
    let reads = super::super::Reads {
        operations,
        ..super::super::Reads::EMPTY
    };
    project(&ctx, ir, &[], &[], reads, &mut losses).expect("operations");
    assert_eq!(ir.model, original);
    losses
}

fn project_noted(ir: &mut CadIr, recorded: operation::Operation) -> Vec<LossNote> {
    let key = ir.model.features[0].native_ref.clone().expect("native ref");
    let mut operations = BTreeMap::new();
    operations.insert(key, recorded);
    project_with(ir, &operations)
}

#[test]
fn extrude_keeps_direction_sides_and_output() {
    let FeatureOperation::Extrude(value) = admit(&extrude_record()) else {
        panic!("extrude");
    };
    assert_eq!(value.output.body, Some(BodyForm::Solid));
    assert!(matches!(
        value.output.boolean,
        Some(Boolean::Apply {
            op: cadmpeg_ir::design::options::BooleanOp::Cut,
            targets: Some(Targets::Selected(Selection {
                picks: Picks::Unread,
                ..
            }))
        })
    ));
    let Some(Span::Between { start, end }) = value.span else {
        panic!("span");
    };
    assert_eq!(*start, Limit::Amount(Dimension::Literal(length(3.0))));
    assert_eq!(*end, Limit::Amount(Dimension::Literal(length(8.0))));
    assert!(value.draft.is_none());
    let Some(cadmpeg_ir::design::ops::swept::ExtrudeDirection::Along { direction, .. }) =
        value.direction
    else {
        panic!("direction");
    };
    assert_eq!(direction.resolved.expect("direction").as_raw().z, -1.0);
}

#[test]
fn symmetric_extrude_keeps_total_travel() {
    let mut recorded = extrude_record();
    let operation::Operation::Extrude { extent, .. } = &mut recorded else {
        panic!("extrude");
    };
    **extent = operation::Extent::Symmetric(blind(6.0));
    let FeatureOperation::Extrude(value) = admit(&recorded) else {
        panic!("extrude");
    };
    assert_eq!(
        value.span,
        Some(Span::Symmetric {
            amount: Some(Dimension::Literal(length(6.0))),
            measure: Some(SymmetricMeasure::Total)
        })
    );
}

#[test]
fn revolve_keeps_axis_angles_and_output() {
    let result = admit(&operation::Operation::Revolve {
        profile: native_profile(PROFILE_NAME),
        origin: point(1.0, 2.0, 3.0),
        direction: direction(0.0, -4.0, 0.0),
        angle: cadmpeg_ir::scalar::PositiveAngle::new(1.2).expect("angle"),
        op: operation::BodyBoolean::NewBody,
        unread_control: false,
    });
    let FeatureOperation::Revolve(value) = result else {
        panic!("revolve");
    };
    assert_eq!(
        value
            .axis
            .expect("axis")
            .resolved
            .expect("axis")
            .direction
            .as_raw()
            .y,
        -1.0
    );
    let Some(Span::Between { start, end }) = value.span else {
        panic!("span");
    };
    assert_eq!(*start, Limit::AtOrigin);
    assert_eq!(
        *end,
        Limit::Amount(Dimension::Literal(
            cadmpeg_ir::scalar::Angle::new(1.2).expect("angle")
        ))
    );
    assert_eq!(value.output.boolean, Some(Boolean::NewBody));
}

#[test]
fn fillet_keeps_every_group_and_size() {
    let result = project_value(
        "fillet",
        json!({"groups":[{"edges":native_selection(),"radius":{"kind":"constant","radius":2.0}},{"edges":{"kind":"native","value":"inventor:pmdc:selection#second"},"radius":{"kind":"chordal","chord_length":3.0},"tangency_weight":0.5}]}),
    );
    let FeatureOperation::Fillet(value) = result else {
        panic!("fillet");
    };
    assert_eq!(value.sets.len(), 2);
    let dressup_ops::FilletSet::Edges { section, .. } = &value.sets[0] else {
        panic!("edges");
    };
    assert_eq!(
        section.size,
        Some(dressup_ops::FilletSize::Radius(Dimension::Literal(
            positive(2.0)
        )))
    );
}

#[test]
fn chamfer_keeps_size_and_flip() {
    for spec in [
        json!({"kind":"distance","distance":2.0}),
        json!({"kind":"two_distances","first":2.0,"second":2.0}),
    ] {
        let FeatureOperation::Chamfer(value) = project_value(
            "chamfer",
            json!({"groups":[{"edges":native_selection(),"spec":spec}],"flip_direction":true}),
        ) else {
            panic!("chamfer");
        };
        assert_eq!(value.sets[0].flip, Some(Dimension::Literal(true)));
        assert!(value.sets[0].size.is_some());
    }
}

#[test]
fn unequal_two_distance_chamfer_with_a_support_state_names_its_reference_face() {
    use cadmpeg_ir::features::evaluation::FeatureInputTopology;
    use cadmpeg_ir::ids::{FeatureInputTopologyId, HistoricalEdgeId, HistoricalFaceId};
    let state =
        FeatureInputTopologyId::mint("inventor:design:feature-input#synthetic").expect("id");
    let edge = HistoricalEdgeId::mint("inventor:input-edge#synthetic-7").expect("id");
    let face = HistoricalFaceId::mint("inventor:input-face#synthetic-9").expect("id");
    let input = FeatureInputTopology {
        id: state.clone(),
        input_of: FeatureId::mint("inventor:design:feature#synthetic").expect("id"),
        bodies: DistinctMembers::default(),
        faces: std::iter::once(face).collect(),
        edges: std::iter::once(edge.clone()).collect(),
        vertices: DistinctMembers::default(),
        face_owners: Vec::new(),
        face_geometry: Vec::new(),
        body_writers: Vec::new(),
        edge_geometry: Vec::new(),
        native_ref: None,
    };
    let selection = old::selections::EdgeSelection::historical(
        state,
        vec![edge],
        "inventor:pmdc:selection#synthetic".into(),
    )
    .expect("selection");
    let operation = legacy(
        "chamfer",
        json!({"groups":[{"edges":json::to_value(&selection).expect("edges"),"spec":{"kind":"two_distances","first":2.0,"second":4.0}}],"flip_direction":true}),
    );
    let expected_reference =
        selections::support_face(&selection, std::slice::from_ref(&input)).expect("support face");
    let FeatureOperation::Chamfer(value) =
        typed(&operation, selections::SketchData::default(), &[input]).expect("typed")
    else {
        panic!("chamfer");
    };
    assert_eq!(
        value.sets[0].size,
        Some(dressup_ops::ChamferSize::Distances {
            first: Some(Dimension::Literal(positive(2.0))),
            second: Some(Dimension::Literal(positive(4.0))),
        })
    );
    // The first distance lies on the support face, which the reference names;
    // with a named reference no side swap is stated.
    assert_eq!(value.sets[0].reference, Some(expected_reference));
    assert_eq!(value.sets[0].flip, None);
    assert!(typed(&operation, selections::SketchData::default(), &[]).is_err());
}

#[test]
fn shell_keeps_empty_removed_faces_and_unknown_side() {
    let FeatureOperation::Shell(value) = project_value(
        "shell",
        json!({"removed_faces":{"kind":"faces","value":[]},"thickness":2.0}),
    ) else {
        panic!("shell");
    };
    assert!(
        matches!(value.removed.picks, cadmpeg_ir::design::selection::Picks::Named(members) if members.as_slice().is_empty())
    );
    assert_eq!(
        value.thickness,
        Some(cadmpeg_ir::design::options::Thickness::OneSide {
            value: Some(Dimension::Literal(positive(2.0))),
            side: None
        })
    );
}

#[test]
fn hole_keeps_drilling_positions_head_bottom_and_extent() {
    let FeatureOperation::Hole(value) = project_value(
        "hole",
        json!({"placements":[{"kind":"directed","position":[1.0,2.0,3.0],"direction":[0.0,0.0,-1.0]},{"kind":"directed","position":[4.0,2.0,3.0],"direction":[0.0,0.0,-1.0]}],"shape":{"construction":{"kind":"form","value":{"kind":{"kind":"counterbore_drilled","diameter":4.0,"depth":2.0,"drill_point_angle":1.7}}},"diameter":2.0},"extent":{"kind":"blind","length":8.0}}),
    ) else {
        panic!("hole");
    };
    assert!(
        matches!(value.positions, dressup_ops::HolePositions::Placed(ref points) if points.len()==2)
    );
    assert_eq!(
        value
            .direction
            .expect("direction")
            .resolved
            .expect("direction")
            .as_raw()
            .z,
        -1.0
    );
    let dressup_ops::HoleShape::Bore(bore) = value.shape else {
        panic!("bore");
    };
    assert_eq!(bore.diameter, Some(Dimension::Literal(positive(2.0))));
    assert!(matches!(
        bore.head,
        Some(dressup_ops::HoleHead::Counterbore { .. })
    ));
    assert!(matches!(
        bore.bottom,
        Some(dressup_ops::HoleBottom::DrillPoint { .. })
    ));
    assert_eq!(
        value.extent,
        Some(Limit::Amount(Dimension::Literal(length(8.0))))
    );
}

#[test]
fn thicken_keeps_side_thickness_and_boolean_targets() {
    let FeatureOperation::Thicken(value) = project_value(
        "thicken",
        json!({"faces":native_selection(),"thickness":2.0,"side":"both","result":{"kind":"new_body"}}),
    ) else {
        panic!("thicken");
    };
    assert_eq!(
        value.thickness,
        Some(cadmpeg_ir::design::options::Thickness::Symmetric(
            Dimension::Literal(positive(2.0))
        ))
    );
    assert_eq!(value.boolean, Some(Boolean::NewBody));
}

#[test]
fn sweep_and_loft_keep_profiles_paths_and_outputs() {
    let FeatureOperation::Sweep(sweep) = admit(&operation::Operation::Sweep {
        profile: native_profile(PROFILE_NAME),
        path: operation::PathRead::Native("inventor:pmdc:path#synthetic".to_owned()),
    }) else {
        panic!("sweep");
    };
    assert_eq!(sweep.output.boolean, Some(Boolean::NewBody));
    let FeatureOperation::Loft(loft) = admit(&operation::Operation::Loft {
        sections: vec![
            native_profile(PROFILE_NAME),
            native_profile("inventor:pmdc:profile#second"),
        ],
        op: operation::BodyBoolean::NewBody,
        solid: true,
    }) else {
        panic!("loft");
    };
    assert_eq!(loft.sections.len(), 2);
    assert_eq!(loft.output.boolean, Some(Boolean::NewBody));
}

#[test]
fn rectangular_pattern_keeps_grid_counts_spacing_and_omissions() {
    let FeatureOperation::Pattern(value) = admit(&operation::Operation::Pattern {
        seeds: vec![operation::Seed::Feature(feature_id(
            "inventor:design:feature#seed",
        ))],
        law: operation::PatternLaw::Linear {
            direction: Some(direction(-1.0, 0.0, 0.0)),
            spacing: positive(3.0),
            count: 4,
            symmetric: false,
            second: Some(operation::LinearAxis {
                direction: direction(0.0, 1.0, 0.0),
                spacing: positive(5.0),
                count: 2,
                symmetric: false,
            }),
            omitted: vec![[2, 1]],
        },
    }) else {
        panic!("pattern");
    };
    let PatternLayout::Linear(LinearLayout {
        first,
        second: Some(second),
        ..
    }) = &value.layout
    else {
        panic!("linear");
    };
    assert_eq!(
        first.direction.resolved.expect("direction").as_raw().x,
        -1.0
    );
    assert_eq!(
        first.run.spacing,
        Spacing::Pitch {
            count: Some(Dimension::Literal(4)),
            pitch: Some(Dimension::Literal(length(3.0)))
        }
    );
    assert_eq!(
        second.run.spacing,
        Spacing::Pitch {
            count: Some(Dimension::Literal(2)),
            pitch: Some(Dimension::Literal(length(5.0)))
        }
    );
    assert!(
        matches!(value.instances, body_ops::PatternInstances::Implicit(ref overrides) if overrides.len()==1 && overrides[0].index.0 == [2,1])
    );
}

#[test]
fn mirror_keeps_unresolved_disposition_native() {
    let operation = legacy(
        "mirror_shape",
        json!({"source":native_selection(),"plane_origin":[1.0,2.0,3.0],"plane_normal":[0.0,1.0,0.0]}),
    );
    let mut ir = part(operation.clone());
    let losses = project_part(&mut ir);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        InventorLossCode::FeatureDesignOperationNative.kind()
    );
    assert_eq!(
        ir.design.features[0].definition.operation,
        super::super::operation(&operation).expect("family")
    );
}

#[test]
fn body_operations_keep_tools_motion_and_healing() {
    assert!(matches!(
        admit(&operation::Operation::SplitBody {
            targets: body_name(SELECTION),
            tool: operation::SplitTool::Plane {
                plane: feature_id("inventor:design:feature#plane"),
            },
            extend: None,
        }),
        FeatureOperation::Split(_)
    ));
    let FeatureOperation::TransformBodies(value) = admit(&operation::Operation::MoveBody {
        bodies: body_name(SELECTION),
        translation: vector(2.0, -3.0, 4.0),
        rotation: None,
        copies: 2,
    }) else {
        panic!("move");
    };
    assert_eq!(
        value.mode,
        Some(body_ops::TransformMode::Copy {
            count: Some(Dimension::Literal(2)),
            divisions: None
        })
    );
    let FeatureOperation::DeleteFaces(value) = project_value(
        "delete_face",
        json!({"faces":native_selection(),"heal":true}),
    ) else {
        panic!("delete");
    };
    assert_eq!(value.heal, Some(body_ops::Heal::Extend));
    assert!(matches!(
        project_value(
            "move_face",
            json!({"faces":native_selection(),"motion":{"kind":"offset","distance":-2.0}})
        ),
        FeatureOperation::Offset(_)
    ));
}

#[test]
fn sheet_metal_face_keeps_profile_thickness_and_side() {
    let FeatureOperation::SheetMetal(value) = project_value(
        "sheet_metal_base_flange",
        json!({"profile":profile(),"thickness":2.0,"side":"reverse"}),
    ) else {
        panic!("sheet metal");
    };
    let SheetMetalKind::Wall {
        thickness, side, ..
    } = value.kind
    else {
        panic!("wall");
    };
    assert_eq!(thickness, Some(Dimension::Literal(positive(2.0))));
    assert_eq!(side, Some(NormalSide::Against));
}

fn part(operation: LegacyOperation) -> CadIr {
    let mut ir = crate::test_support::root_part_ir();
    ir.model.features.push(old::Feature {
        product_definition: None,
        id: FeatureId::mint("inventor:design:feature#synthetic").expect("id"),
        ordinal: 0,
        name: None,
        suppressed: None,
        dependencies: DistinctMembers::default(),
        source_properties: BTreeMap::default(),
        source_tag: None,
        source_text: None,
        source_content: FeatureContent::default(),
        evaluation: FeatureEvaluation::from_definition(old::FeatureDefinition::Operation(
            operation,
        )),
        native_ref: Some("inventor:pmdc:feature#synthetic".into()),
    });
    ir
}

fn project_part(ir: &mut CadIr) -> Vec<LossNote> {
    project_with(ir, &operation::NO_OPERATIONS)
}

#[test]
fn extrusion_sides_bind_their_source_parameter_slots() {
    use cadmpeg_ir::features::parameters::ParameterValue;
    let record = crate::feature::tests::test_feature(100, 28, &[(4, 70), (27, 71)]);
    let (first, first_value) =
        crate::feature::fillet::tests::parameter(70, ParameterValue::Length(length(8.0)));
    let (second, second_value) =
        crate::feature::fillet::tests::parameter(71, ParameterValue::Length(length(3.0)));
    let mut ir = part(extrude());
    ir.model.features[0].native_ref = Some(record.id());
    ir.model.parameters = vec![first_value.clone(), second_value.clone()];
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
    super::super::project_history(&ctx, &mut ir, &BTreeMap::default(), false).expect("history");
    let mut losses = Vec::new();
    let mut operations = BTreeMap::new();
    operations.insert(record.id(), extrude_record());
    let reads = super::super::Reads {
        operations: &operations,
        ..super::super::Reads::EMPTY
    };
    project(
        &ctx,
        &mut ir,
        &[record],
        &[first, second],
        reads,
        &mut losses,
    )
    .expect("operations");
    assert!(losses.is_empty());
    let FeatureOperation::Extrude(value) = &ir.design.features[0].definition.operation else {
        panic!("extrude")
    };
    let Some(Span::Between { start, end }) = &value.span else {
        panic!("span")
    };
    assert_eq!(
        **start,
        Limit::Amount(Dimension::Parameter(second_value.id))
    );
    assert_eq!(**end, Limit::Amount(Dimension::Parameter(first_value.id)));
}

#[test]
fn hole_binds_its_source_dimensions_and_keeps_ambiguous_references_literal() {
    use cadmpeg_ir::features::parameters::ParameterValue;
    let record =
        crate::feature::tests::test_feature(100, 7, &[(1, 70), (2, 71), (3, 72), (4, 73), (6, 74)]);
    let pairs: Vec<_> = (70..=74)
        .map(|n| {
            crate::feature::fillet::tests::parameter(
                n,
                if n == 74 {
                    ParameterValue::Angle(cadmpeg_ir::scalar::Angle::new(1.7).expect("angle"))
                } else {
                    ParameterValue::Length(length(2.0))
                },
            )
        })
        .collect();
    let mut ir = part(legacy(
        "hole",
        json!({"placements":[{"kind":"directed","position":[1.0,2.0,3.0],"direction":[0.0,0.0,-1.0]}],"shape":{"construction":{"kind":"form","value":{"kind":{"kind":"counterbore_drilled","diameter":4.0,"depth":2.0,"drill_point_angle":1.7}}},"diameter":2.0},"extent":{"kind":"blind","length":8.0}}),
    ));
    ir.model.features[0].native_ref = Some(record.id());
    ir.model.features[0].source_tag = Some("hole".into());
    ir.model.parameters = pairs.iter().map(|(_, p)| p.clone()).collect();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
    super::super::project_history(&ctx, &mut ir, &BTreeMap::default(), false).expect("history");
    let mut raw: Vec<_> = pairs.iter().map(|(p, _)| p.clone()).collect();
    raw.push(raw[3].clone());
    project(
        &ctx,
        &mut ir,
        &[record],
        &raw,
        super::super::Reads::EMPTY,
        &mut Vec::new(),
    )
    .expect("operations");
    let FeatureOperation::Hole(hole) = &ir.design.features[0].definition.operation else {
        panic!("hole")
    };
    assert_eq!(
        hole.extent,
        Some(Limit::Amount(Dimension::Parameter(pairs[1].1.id.clone())))
    );
    let dressup_ops::HoleShape::Bore(bore) = &hole.shape else {
        panic!("bore")
    };
    assert_eq!(
        bore.diameter,
        Some(Dimension::Parameter(pairs[0].1.id.clone()))
    );
    let Some(dressup_ops::HoleHead::Counterbore { diameter, depth }) = &bore.head else {
        panic!("head")
    };
    assert_eq!(*diameter, Some(Dimension::Parameter(pairs[2].1.id.clone())));
    assert_eq!(*depth, Some(Dimension::Literal(positive(2.0))));
    let Some(dressup_ops::HoleBottom::DrillPoint { angle, .. }) = &bore.bottom else {
        panic!("bottom")
    };
    assert_eq!(*angle, Some(Dimension::Parameter(pairs[4].1.id.clone())));
}

#[test]
fn shell_and_sheet_metal_wall_bind_their_thickness() {
    let id =
        cadmpeg_ir::features::ParameterId::mint("inventor:design:parameter#thickness").expect("id");
    let binding = |slot| (slot == 3).then(|| id.clone());
    let mut shell = typed(
        &legacy(
            "shell",
            json!({"removed_faces":{"kind":"faces","value":[]},"thickness":2.0}),
        ),
        selections::SketchData::default(),
        &[],
    )
    .expect("shell");
    bind_operands(&mut shell, Some("shell"), &binding);
    let FeatureOperation::Shell(shell) = shell else {
        panic!("shell")
    };
    assert!(
        matches!(shell.thickness, Some(cadmpeg_ir::design::options::Thickness::OneSide { value: Some(Dimension::Parameter(ref p)), .. }) if p == &id)
    );
    let mut wall = typed(
        &legacy(
            "sheet_metal_base_flange",
            json!({"profile":profile(),"thickness":2.0}),
        ),
        selections::SketchData::default(),
        &[],
    )
    .expect("wall");
    bind_operands(&mut wall, Some("sheet_metal_face"), &binding);
    let FeatureOperation::SheetMetal(wall) = wall else {
        panic!("wall")
    };
    assert!(
        matches!(wall.kind, SheetMetalKind::Wall { thickness: Some(Dimension::Parameter(ref p)), .. } if p == &id)
    );
    let binding = |slot| (slot == 6).then(|| id.clone());
    let mut thicken = typed(&legacy("thicken", json!({"faces":native_selection(),"thickness":2.0,"side":"both","result":{"kind":"new_body"}})), selections::SketchData::default(), &[]).expect("thicken");
    bind_operands(&mut thicken, Some("thicken"), &binding);
    let FeatureOperation::Thicken(thicken) = thicken else {
        panic!("thicken")
    };
    assert!(
        matches!(thicken.thickness, Some(cadmpeg_ir::design::options::Thickness::Symmetric(Dimension::Parameter(ref p))) if p == &id)
    );
}

#[test]
fn unsupported_operands_keep_the_family_and_pin_loss() {
    let cases = [
        legacy(
            "sheet_metal_contour_flange",
            json!({"construction":{"profile":profile(),"direction":[0.0,0.0,1.0],"thickness":2.0,"neutral_factor":0.4}}),
        ),
        legacy(
            "sheet_metal_corner",
            json!({"bend":"inventor:design:feature#bend","effect":"unchanged"}),
        ),
    ];
    for operation in cases {
        let mut ir = part(operation.clone());
        let losses = project_part(&mut ir);
        assert_eq!(losses.len(), 1);
        assert_eq!(
            InventorLossCode::FeatureDesignOperationNative.code(),
            "feature.design-operation-native"
        );
        assert_eq!(
            losses[0].code,
            InventorLossCode::FeatureDesignOperationNative.kind()
        );
        assert_eq!(
            ir.design.features[0].definition.operation,
            super::super::operation(&operation).expect("family")
        );
    }
}

#[test]
fn unfold_and_refold_keep_typed_operands_when_one_field_has_no_home() {
    for (operation, is_unfold) in [
        (
            legacy(
                "sheet_metal_unfold",
                json!({"construction":{"stationary":native_selection(),"all_bends":true,"neutral_factor":0.4}}),
            ),
            true,
        ),
        (
            legacy(
                "sheet_metal_refold",
                json!({"construction":{"unfold":"inventor:design:feature#unfold"}}),
            ),
            false,
        ),
    ] {
        let mut ir = part(operation);
        let losses = project_part(&mut ir);
        assert_eq!(losses.len(), 1);
        let FeatureOperation::SheetMetal(sheet) = &ir.design.features[0].definition.operation
        else {
            panic!("sheet metal")
        };
        if is_unfold {
            assert!(matches!(
                sheet.kind,
                SheetMetalKind::Unfold {
                    fixed: Some(_),
                    bends: Some(cadmpeg_ir::design::ops::sheet_metal::BendSet::All)
                }
            ));
            assert!(losses[0].message.contains("neutral factor"));
        } else {
            assert!(matches!(sheet.kind, SheetMetalKind::Refold { bends: None }));
            assert!(losses[0].message.contains("unfold feature"));
        }
    }
}

#[test]
fn typed_projection_keeps_v10_and_stored_outputs() {
    let mut ir = part(extrude());
    assert!(project_noted(&mut ir, extrude_record()).is_empty());
    assert!(matches!(
        ir.design.features[0].definition.operation,
        FeatureOperation::Extrude(_)
    ));
    let mut ir = part(LegacyOperation::StoredGeometry {});
    let body = cadmpeg_ir::ids::BodyId::mint("inventor:brep:body#synthetic").expect("body");
    ir.model.features[0].evaluation.edit(|_, outputs| {
        outputs.insert(body.clone());
    });
    assert!(project_part(&mut ir).is_empty());
    assert!(
        matches!(&ir.design.features[0].definition.operation, FeatureOperation::Stored { bodies: Some(bodies), .. } if bodies == &[body])
    );
}

#[test]
fn unfold_and_refold_keep_selected_and_unread_bends() {
    let FeatureOperation::SheetMetal(value) = project_value(
        "sheet_metal_unfold",
        json!({"construction":{"stationary":native_selection(),"bends":native_selection()}}),
    ) else {
        panic!("unfold");
    };
    assert!(matches!(
        value.kind,
        SheetMetalKind::Unfold {
            fixed: Some(_),
            bends: Some(cadmpeg_ir::design::ops::sheet_metal::BendSet::Selected(_))
        }
    ));
    let FeatureOperation::SheetMetal(value) =
        project_value("sheet_metal_refold", json!({"construction":{}}))
    else {
        panic!("refold");
    };
    assert!(matches!(value.kind, SheetMetalKind::Refold { bends: None }));
}

#[test]
fn attached_plate_and_bend_keep_native_attachment_and_controls() {
    let operations = [
        legacy(
            "sheet_metal_attached_plate",
            json!({"profile":profile(),"thickness":2.0,"side":"forward","attachment":native_selection()}),
        ),
        legacy(
            "sheet_metal_bend",
            json!({"plate":"inventor:design:feature#plate","attachment":native_selection(),"inside_radius":2.0,"relief":{"form":"style_default","width":1.0,"depth":3.0,"minimum_remnant":0.5,"seam_gap":0.25},"transition":{"form":"style_default","radius":1.0}}),
        ),
    ];
    for operation in operations {
        let mut ir = part(operation);
        let losses = project_part(&mut ir);
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code,
            InventorLossCode::FeatureDesignOperationNative.kind()
        );
        assert!(matches!(
            ir.design.features[0].definition.operation,
            FeatureOperation::Unresolved {
                family: cadmpeg_ir::design::feature::OperationFamily::SheetMetal,
                ..
            }
        ));
    }
}

#[test]
fn combine_keeps_target_tools_operation_and_retention() {
    let FeatureOperation::Combine(value) = admit(&operation::Operation::Combine {
        target: body_name(SELECTION),
        tools: body_name("inventor:pmdc:selection#tool"),
        op: operation::CombineOp::Cut,
        keep_tools: true,
    }) else {
        panic!("combine");
    };
    assert!(value.target.is_some());
    assert_eq!(value.op, Some(cadmpeg_ir::design::options::BooleanOp::Cut));
    assert_eq!(
        value.tools_after,
        Some(cadmpeg_ir::design::ops::shared::ToolDisposition::Kept)
    );
}

#[test]
fn stitch_keeps_operand_elements_tolerance_and_output() {
    let names = vec![
        "inventor:wrapper#a".to_owned(),
        "inventor:wrapper#b".to_owned(),
    ];
    let operation = admit(&operation::Operation::Stitch {
        bodies: maps::BodyOperand::set(names),
        gap: Some(positive(2.5)),
    });
    let wire = json::to_value(&operation).expect("v11 wire");
    let decoded: FeatureOperation = json::from_value(wire).expect("admitted v11 operation");
    assert_eq!(operation, decoded);
    let FeatureOperation::Knit(knit) = operation else {
        panic!("knit");
    };
    assert_eq!(
        knit.tolerance,
        Some(Dimension::Literal(
            cadmpeg_ir::scalar::NonNegativeLength::from(positive(2.5))
        ))
    );
    assert_eq!(knit.output.solid, None);
    assert_eq!(knit.output.boolean, None);
    assert!(matches!(
        &knit.elements.picks,
        cadmpeg_ir::design::selection::Picks::Named(members) if members.as_slice().len() == 2
    ));
}

#[test]
fn trim_keeps_unknown_and_reverse_sides() {
    for (side, expected) in [
        (operation::TrimSide::Unread, None),
        (operation::TrimSide::Forward, Some(false)),
        (operation::TrimSide::Reverse, Some(true)),
    ] {
        let FeatureOperation::Split(value) = admit(&operation::Operation::TrimAtPlane {
            targets: body_name(SELECTION),
            plane: feature_id("inventor:design:feature#plane"),
            keep: side,
        }) else {
            panic!("split");
        };
        let body_ops::SplitMode::ByTools { kept, .. } = value.mode else {
            panic!("tools");
        };
        assert_eq!(
            kept,
            expected.map(|value| body_ops::Kept::Side {
                side: Dimension::Literal(value)
            })
        );
    }
}

#[test]
fn cosmetic_thread_keeps_standard_size_pitch_and_model_state() {
    let FeatureOperation::Thread(value) = project_value(
        "cosmetic_thread",
        json!({"face":native_selection(),"standard":"Synthetic","designation":"M4","diameter":4.0,"pitch":0.75,"modeled":false,"extent":{"kind":"blind","length":6.0}}),
    ) else {
        panic!("thread");
    };
    assert_eq!(
        value.spec.major_diameter,
        Some(Dimension::Literal(positive(4.0)))
    );
    assert_eq!(value.spec.pitch, Some(Dimension::Literal(positive(0.75))));
    assert_eq!(value.spec.modeled, Some(Dimension::Literal(false)));
    assert!(matches!(
        value.spec.length,
        Some(dressup_ops::ThreadLength::Blind(_))
    ));
}

#[test]
fn unresolved_and_reversing_operands_take_the_native_gate() {
    let mut operation = extrude();
    let LegacyOperation::Extrude { profile, .. } = &mut operation else {
        panic!("extrude");
    };
    *profile = cadmpeg_ir::features::profiles::ProfileRef::Planar(
        cadmpeg_ir::features::profiles::PlanarProfileRef::Unresolved(
            "inventor:pmdc:profile#synthetic".into(),
        ),
    );
    let mut ir = part(operation);
    assert_eq!(project_part(&mut ir).len(), 1);
    let hole = legacy(
        "hole",
        json!({"placements":[{"kind":"axis","origin":[0.0,0.0,0.0],"axis":[0.0,0.0,1.0]}],"shape":{"construction":{"kind":"form","value":{"kind":{"kind":"simple"}}},"diameter":2.0}}),
    );
    let mut ir = part(hole);
    assert_eq!(project_part(&mut ir).len(), 1);
}

#[test]
fn split_face_and_surface_trim_keep_every_selection() {
    let FeatureOperation::Split(value) = admit(&operation::Operation::SplitFace {
        targets: SELECTION.to_owned(),
        plane: feature_id("inventor:design:feature#plane"),
    }) else {
        panic!("split face");
    };
    assert!(matches!(
        value.mode,
        body_ops::SplitMode::ByTools {
            tools: body_ops::SplitTool::Plane(_),
            kept: Some(body_ops::Kept::All {
                form: Some(body_ops::PieceForm::Faces)
            }),
            ..
        }
    ));
    let FeatureOperation::Split(value) = admit(&operation::Operation::Trim {
        targets: body_name(SELECTION),
        tools: body_name("inventor:pmdc:selection#tool"),
        keep: operation::TrimSide::Unread,
    }) else {
        panic!("trim bodies");
    };
    assert!(matches!(
        value.mode,
        body_ops::SplitMode::ByTools {
            tools: body_ops::SplitTool::Geometry { extend: None, .. },
            kept: None,
            ..
        }
    ));
}

/// §6.5: a split body's tool extension is `extend` on its `Geometry` tool,
/// `Extended` with no law where the source stores one Boolean.
#[test]
fn split_body_faces_keep_their_tool_extension() {
    for (stored, extend) in [
        (true, body_ops::ToolExtension::Extended { method: None }),
        (false, body_ops::ToolExtension::Off),
    ] {
        let FeatureOperation::Split(value) = admit(&operation::Operation::SplitBody {
            targets: body_name(SELECTION),
            tool: operation::SplitTool::Surface {
                native: SELECTION.to_owned(),
            },
            extend: Some(stored),
        }) else {
            panic!("split body");
        };
        let body_ops::SplitMode::ByTools {
            tools: body_ops::SplitTool::Geometry { extend: found, .. },
            ..
        } = value.mode
        else {
            panic!("geometry tool");
        };
        assert_eq!(found, Some(extend));
    }
}

#[test]
fn face_motions_keep_signed_translation_and_rotation() {
    let FeatureOperation::MoveFaces(value) = project_value(
        "move_face",
        json!({"faces":native_selection(),"motion":{"kind":"translate","direction":[0.0,1.0,0.0],"distance":-3.0}}),
    ) else {
        panic!("move faces");
    };
    let [body_ops::TransformStep::Translate { distance, .. }] =
        value.transformation.steps.as_slice()
    else {
        panic!("translate");
    };
    assert_eq!(*distance, Some(Dimension::Literal(length(-3.0))));
    let FeatureOperation::MoveFaces(value) = project_value(
        "move_face",
        json!({"faces":native_selection(),"motion":{"kind":"rotate","axis_origin":[1.0,2.0,3.0],"axis_dir":[0.0,0.0,-2.0],"angle":-0.4}}),
    ) else {
        panic!("move faces");
    };
    let [body_ops::TransformStep::Rotate { axis, angle }] = value.transformation.steps.as_slice()
    else {
        panic!("rotate");
    };
    assert_eq!(
        axis.resolved.as_ref().expect("axis").direction.as_raw().z,
        -1.0
    );
    assert_eq!(
        *angle,
        Some(Dimension::Literal(
            cadmpeg_ir::scalar::Angle::new(-0.4).expect("angle")
        ))
    );
}

#[test]
fn thicken_forward_and_reverse_sides_stay_distinct() {
    for (side, expected) in [
        ("forward", cadmpeg_ir::design::options::WallSide::Outside),
        ("reverse", cadmpeg_ir::design::options::WallSide::Inside),
    ] {
        let FeatureOperation::Thicken(value) = project_value(
            "thicken",
            json!({"faces":native_selection(),"thickness":2.0,"side":side}),
        ) else {
            panic!("thicken");
        };
        assert_eq!(
            value.thickness,
            Some(cadmpeg_ir::design::options::Thickness::OneSide {
                value: Some(Dimension::Literal(positive(2.0))),
                side: Some(expected)
            })
        );
    }
}

#[test]
fn stored_geometry_without_separate_bodies_keeps_absent_content() {
    let mut ir = part(LegacyOperation::StoredGeometry {});
    assert!(project_part(&mut ir).is_empty());
    assert!(matches!(
        ir.design.features[0].definition.operation,
        FeatureOperation::Stored { bodies: None, .. }
    ));
}

#[test]
fn cleanup_and_boolean_tolerance_survive_projection() {
    let mut ir = part(extrude());
    ir.model.features[0].evaluation =
        FeatureEvaluation::from_definition(old::FeatureDefinition::PostProcess {
            operation: extrude(),
            refine: false,
            fuzzy_tolerance: cadmpeg_ir::features::operation_settings::FuzzyTolerance::Explicit(
                positive(0.2),
            ),
        });
    assert!(project_noted(&mut ir, extrude_record()).is_empty());
    assert_eq!(ir.design.features[0].definition.refine, Some(false));
    assert_eq!(
        ir.design.features[0].definition.fuzzy_tolerance,
        Some(cadmpeg_ir::design::feature::FuzzyTolerance::Explicit(
            Dimension::Literal(positive(0.2))
        ))
    );
}

#[test]
fn unresolved_termination_keeps_typed_extrude_with_unread_limit() {
    let mut recorded = extrude_record();
    let operation::Operation::Extrude { extent, .. } = &mut recorded else {
        panic!("extrude");
    };
    **extent = operation::Extent::One(operation::Side {
        termination: operation::Termination::Unread,
        draft: None,
    });
    let FeatureOperation::Extrude(mut expected) = admit(&extrude_record()) else {
        panic!("extrude");
    };
    expected.span = Some(Span::Between {
        start: Box::new(Limit::AtOrigin),
        end: Box::new(Limit::Unread),
    });
    let mut ir = part(extrude());
    let losses = project_noted(&mut ir, recorded);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        InventorLossCode::FeatureDesignOperationNative.kind()
    );
    assert_eq!(
        ir.design.features[0].definition.operation,
        FeatureOperation::Extrude(expected)
    );
    assert_eq!(
        ir.design.features[0].unstated,
        Some(cadmpeg_ir::topology::Unstated::Members)
    );
}

#[test]
fn unread_second_termination_keeps_the_first_limit() {
    let mut recorded = extrude_record();
    let operation::Operation::Extrude { extent, .. } = &mut recorded else {
        panic!("extrude");
    };
    let operation::Extent::Two { second, .. } = extent.as_mut() else {
        panic!("two sides");
    };
    second.termination = operation::Termination::Unread;
    let FeatureOperation::Extrude(mut expected) = admit(&extrude_record()) else {
        panic!("extrude");
    };
    expected.span = Some(Span::Between {
        start: Box::new(Limit::Unread),
        end: Box::new(Limit::Amount(Dimension::Literal(length(8.0)))),
    });
    let mut ir = part(extrude());
    let losses = project_noted(&mut ir, recorded);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        InventorLossCode::FeatureDesignOperationNative.kind()
    );
    assert_eq!(
        ir.design.features[0].definition.operation,
        FeatureOperation::Extrude(expected)
    );
    assert_eq!(
        ir.design.features[0].unstated,
        Some(cadmpeg_ir::topology::Unstated::Members)
    );
}

#[test]
fn first_face_termination_projects_as_the_next_limit() {
    let mut recorded = extrude_record();
    let operation::Operation::Extrude { extent, .. } = &mut recorded else {
        panic!("extrude");
    };
    **extent = operation::Extent::One(operation::Side {
        termination: operation::Termination::ToFirst,
        draft: None,
    });
    let mut ir = part(extrude());
    assert!(project_noted(&mut ir, recorded).is_empty());
    let FeatureOperation::Extrude(value) = &ir.design.features[0].definition.operation else {
        panic!("the extrusion projects");
    };
    let Some(Span::Between { end, .. }) = &value.span else {
        panic!("span");
    };
    assert_eq!(**end, Limit::Next);
}

#[test]
fn next_material_exit_has_no_equivalent_first_face_limit() {
    let mut recorded = extrude_record();
    let operation::Operation::Extrude { extent, .. } = &mut recorded else {
        panic!("extrude");
    };
    **extent = operation::Extent::One(operation::Side {
        termination: operation::Termination::ThroughNext,
        draft: None,
    });
    let mut ir = part(extrude());
    assert_eq!(project_noted(&mut ir, recorded).len(), 1);
    assert!(matches!(
        ir.design.features[0].definition.operation,
        FeatureOperation::Unresolved {
            family: cadmpeg_ir::design::feature::OperationFamily::Extrude,
            ..
        }
    ));
}

#[test]
fn body_move_applies_rotation_before_translation() {
    let FeatureOperation::TransformBodies(value) = admit(&operation::Operation::MoveBody {
        bodies: body_name(SELECTION),
        translation: vector(1.0, 0.0, 0.0),
        rotation: Some(operation::Turn {
            origin: point(0.0, 0.0, 0.0),
            direction: direction(0.0, 0.0, 1.0),
            angle: cadmpeg_ir::scalar::Angle::new(0.5).expect("angle"),
        }),
        copies: 0,
    }) else {
        panic!("move");
    };
    assert!(matches!(
        value.transformation.steps.as_slice(),
        [
            body_ops::TransformStep::Rotate { .. },
            body_ops::TransformStep::Components { .. }
        ]
    ));
}

#[test]
fn body_move_without_translation_keeps_one_rotation() {
    let FeatureOperation::TransformBodies(value) = admit(&operation::Operation::MoveBody {
        bodies: body_name(SELECTION),
        translation: cadmpeg_ir::features::geometry::FiniteVector3::ZERO,
        rotation: Some(operation::Turn {
            origin: point(0.0, 0.0, 0.0),
            direction: direction(0.0, 0.0, 1.0),
            angle: cadmpeg_ir::scalar::Angle::new(0.5).expect("angle"),
        }),
        copies: 0,
    }) else {
        panic!("move");
    };
    assert!(matches!(
        value.transformation.steps.as_slice(),
        [
            body_ops::TransformStep::Components { .. },
            body_ops::TransformStep::Rotate { .. }
        ]
    ));
}

#[test]
fn unsupported_symmetric_indices_stay_native() {
    let recorded = operation::Operation::Pattern {
        seeds: vec![operation::Seed::Feature(feature_id(
            "inventor:design:feature#seed",
        ))],
        law: operation::PatternLaw::Linear {
            direction: Some(direction(1.0, 0.0, 0.0)),
            spacing: positive(3.0),
            count: 3,
            symmetric: true,
            second: None,
            omitted: Vec::new(),
        },
    };
    let mut ir = part(legacy(
        "pattern",
        json!({"seeds":[{"kind":"feature","value":"inventor:design:feature#seed"}],"pattern":{"kind":"linear","direction":[1.0,0.0,0.0],"spacing":3.0,"count":3,"omitted_instances":[],"symmetric":true}}),
    ));
    assert_eq!(project_noted(&mut ir, recorded).len(), 1);
    assert!(matches!(
        ir.design.features[0].definition.operation,
        FeatureOperation::Unresolved {
            family: cadmpeg_ir::design::feature::OperationFamily::Pattern,
            ..
        }
    ));
}

#[test]
fn whole_profile_regions_keep_outer_and_hole_members() {
    let sketch =
        cadmpeg_ir::sketches::SketchId::mint("inventor:design:sketch#synthetic").expect("sketch");
    let ids = ["outer", "hole"].map(|key| {
        cadmpeg_ir::sketches::SketchEntityId::mint(format!("inventor:design:entity#{key}"))
            .expect("entity")
    });
    let source = cadmpeg_ir::sketches::Sketch {
        id: sketch.clone(),
        name: None,
        configuration: None,
        visible: None,
        placement: cadmpeg_ir::sketches::SketchPlacement::Unresolved {},
        profiles: ids
            .iter()
            .map(|id| {
                vec![cadmpeg_ir::sketches::SketchEntityUse {
                    entity: id.clone(),
                    reversed: false,
                }]
            })
            .collect::<Vec<_>>()
            .try_into()
            .expect("profiles"),
        native_ref: None,
    };
    let mut recorded = extrude_record();
    let operation::Operation::Extrude { profile, .. } = &mut recorded else {
        panic!("extrude");
    };
    *profile = maps::ProfileRead::Regions {
        sketch: sketch.clone(),
        regions: vec![maps::RegionRead::Loops {
            outer: vec![ids[0].clone()],
            holes: vec![vec![ids[1].clone()]],
            table_outer: 0,
            table_holes: vec![1],
        }],
    };
    let (value, reason, partial) = recorded::stated(
        &recorded,
        selections::SketchData {
            sketches: &[source],
            entities: &[],
            arrangements: None,
        },
    );
    assert!(reason.is_none(), "{}", reason.unwrap_or("reason"));
    assert!(!partial);
    let FeatureOperation::Extrude(value) = value else {
        panic!("extrude");
    };
    let cadmpeg_ir::design::selection::Picks::Named(picks) = value.profile.picks else {
        panic!("picks");
    };
    let [cadmpeg_ir::design::selection::Picked {
        target:
            cadmpeg_ir::design::selection::PickTarget::SketchRegion {
                sketch: selected,
                region,
            },
        ..
    }] = picks.as_slice()
    else {
        panic!("region pick");
    };
    assert_eq!(selected, &sketch);
    assert_eq!(region.outer[0].entity, ids[0]);
    assert_eq!(region.holes[0][0].entity, ids[1]);
}

#[test]
fn trimmed_profile_intervals_keep_native_operation_and_loss() {
    let sketch =
        cadmpeg_ir::sketches::SketchId::mint("inventor:design:sketch#synthetic").expect("sketch");
    let boundary = cadmpeg_ir::features::profiles::SketchProfileBoundaryUse {
        entity: cadmpeg_ir::sketches::SketchEntityId::mint("inventor:design:entity#synthetic")
            .expect("entity"),
        parameter_range: cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange::new([
            0.25, 0.75,
        ])
        .expect("interval"),
        reversed: true,
    };
    let mut recorded = extrude_record();
    let operation::Operation::Extrude { profile, .. } = &mut recorded else {
        panic!("extrude");
    };
    *profile = maps::ProfileRead::Regions {
        sketch,
        regions: vec![maps::RegionRead::Trimmed {
            outer: vec![maps::BoundaryPiece {
                entity: boundary.entity,
                parameter_range: boundary.parameter_range,
                reversed: boundary.reversed,
            }],
            holes: Vec::new(),
        }],
    };
    let operation = extrude();
    let mut ir = part(operation.clone());
    assert_eq!(project_noted(&mut ir, recorded).len(), 1);
    assert_eq!(
        ir.design.features[0].definition.operation,
        super::super::operation(&operation).expect("family")
    );
}

fn contour_fixture(
    reversed: bool,
) -> (
    LegacyOperation,
    operation::Operation,
    cadmpeg_ir::sketches::Sketch,
) {
    let sketch =
        cadmpeg_ir::sketches::SketchId::mint("inventor:design:sketch#synthetic").expect("sketch");
    let entity = cadmpeg_ir::sketches::SketchEntityId::mint("inventor:design:entity#synthetic")
        .expect("entity");
    let profile = cadmpeg_ir::features::profiles::PlanarProfileRef::sketch_entities(
        sketch.clone(),
        vec![entity.clone()],
    )
    .expect("profile");
    let operation = LegacyOperation::SheetMetalContourFlange {
        construction: old::sheet_metal::SheetMetalContourFlangeConstruction {
            profile: Some(profile),
            direction: Some(
                cadmpeg_ir::features::geometry::FeatureDirection3::new(
                    cadmpeg_ir::math::Vector3::new(0.0, 0.0, if reversed { -1.0 } else { 1.0 }),
                )
                .expect("direction"),
            ),
            extent: Some(cadmpeg_ir::features::extents::ExtrudeExtent::OneSided {
                side: cadmpeg_ir::features::extents::ExtrudeSide {
                    termination: cadmpeg_ir::features::extents::LinearTermination::Blind {
                        length: cadmpeg_ir::scalar::NonZeroLength::new(6.0).expect("length"),
                    },
                    draft: None,
                },
            }),
            thickness: Some(positive(2.0)),
            inside_radius: Some(cadmpeg_ir::scalar::NonNegativeLength::new(1.5).expect("radius")),
            side: Some(old::sheet_metal::SheetMetalContourThicknessSide::Right),
            neutral_factor: None,
        },
    };
    let source = cadmpeg_ir::sketches::Sketch {
        id: sketch,
        name: None,
        configuration: None,
        visible: None,
        placement: cadmpeg_ir::sketches::SketchPlacement::try_resolved(
            cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
            cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
            cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("placement"),
        profiles: cadmpeg_ir::sketches::SketchProfiles::default(),
        native_ref: None,
    };
    let recorded = operation::Operation::Contour {
        profile: maps::ProfileRead::Entities {
            sketch: source.id.clone(),
            entities: vec![entity],
        },
        direction: unit(0.0, 0.0, if reversed { -1.0 } else { 1.0 }),
        distance: positive(6.0),
        thickness: positive(2.0),
        inside_radius: cadmpeg_ir::scalar::NonNegativeLength::new(1.5).expect("radius"),
        side: operation::ContourSide::Right,
        neutral: None,
    };
    (operation, recorded, source)
}

#[test]
fn contour_flange_direction_gates_signed_span_and_keeps_bend_operands() {
    for reversed in [false, true] {
        let (operation, recorded, sketch) = contour_fixture(reversed);
        let mut ir = part(operation);
        ir.model.sketches.push(sketch);
        assert!(project_noted(&mut ir, recorded).is_empty());
        let FeatureOperation::SheetMetal(value) = &ir.design.features[0].definition.operation
        else {
            panic!("sheet metal");
        };
        let SheetMetalKind::ContourFlange {
            extent: Some(Span::Between { start, end }),
            thickness,
            bend,
            ..
        } = &value.kind
        else {
            panic!("contour flange");
        };
        let (expected_start, expected_end) = if reversed {
            (
                Limit::Amount(Dimension::Literal(length(6.0))),
                Limit::AtOrigin,
            )
        } else {
            (
                Limit::AtOrigin,
                Limit::Amount(Dimension::Literal(length(6.0))),
            )
        };
        assert_eq!(**start, expected_start);
        assert_eq!(**end, expected_end);
        assert_eq!(
            *thickness,
            Some(cadmpeg_ir::design::options::Thickness::OneSide {
                value: Some(Dimension::Literal(positive(2.0))),
                side: Some(cadmpeg_ir::design::options::WallSide::Right)
            })
        );
        assert_eq!(bend.radius, Some(Dimension::Literal(positive(1.5))));
        assert_eq!(
            bend.radius_side,
            Some(cadmpeg_ir::design::ops::sheet_metal::RadiusSide::Inside)
        );
    }
}

#[test]
fn contour_flange_keeps_its_shape_when_neutral_factor_has_no_field() {
    let (operation, mut recorded, sketch) = contour_fixture(true);
    let operation::Operation::Contour { neutral, .. } = &mut recorded else {
        panic!("contour")
    };
    *neutral = Some(cadmpeg_ir::scalar::FiniteReal::new(0.4).expect("factor"));
    let mut ir = part(operation);
    ir.model.sketches.push(sketch);
    let losses = project_noted(&mut ir, recorded);
    assert_eq!(losses.len(), 1);
    assert!(losses[0].message.contains("neutral factor"));
    let FeatureOperation::SheetMetal(sheet) = &ir.design.features[0].definition.operation else {
        panic!("sheet metal")
    };
    assert!(
        matches!(&sheet.kind, SheetMetalKind::ContourFlange { extent: Some(Span::Between { start, .. }), .. } if **start == Limit::Amount(Dimension::Literal(length(6.0))))
    );
}

#[test]
fn contour_flange_oblique_direction_and_zero_radius_stay_native() {
    for oblique in [false, true] {
        let (operation, mut recorded, sketch) = contour_fixture(false);
        let operation::Operation::Contour {
            direction,
            inside_radius,
            ..
        } = &mut recorded
        else {
            panic!("contour");
        };
        if oblique {
            *direction = unit(1.0, 0.0, 0.0);
        } else {
            *inside_radius = cadmpeg_ir::scalar::NonNegativeLength::new(0.0).expect("radius");
        }
        let mut ir = part(operation);
        ir.model.sketches.push(sketch);
        let losses = project_noted(&mut ir, recorded);
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code,
            InventorLossCode::FeatureDesignOperationNative.kind()
        );
    }
}

#[test]
fn extrude_plane_targets_keep_frames_native_names_and_source_modes() {
    let plane = cadmpeg_ir::features::geometry::FeatureSupportPlaneFrame::new(
        cadmpeg_ir::math::Point3::new(1.0, 2.0, 3.0),
        cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
        cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
    )
    .expect("plane");
    let mut recorded = extrude_record();
    let operation::Operation::Extrude { origin, extent, .. } = &mut recorded else {
        panic!("extrude");
    };
    *origin = operation::ExtrudeOrigin::Plane(operation::PlaneTarget {
        plane,
        native: cadmpeg_core::nonblank_literal!("inventor:pmdc:plane#start"),
        source: operation::PlaneSource::WorkPlane,
    });
    **extent = operation::Extent::One(operation::Side {
        termination: operation::Termination::ToPlane(operation::PlaneTarget {
            plane,
            native: cadmpeg_core::nonblank_literal!("inventor:pmdc:plane#end"),
            source: operation::PlaneSource::FaceSurface,
        }),
        draft: None,
    });
    let FeatureOperation::Extrude(value) = admit(&recorded) else {
        panic!("extrude");
    };
    let Some(cadmpeg_ir::design::ops::swept::ExtrudeOrigin::Plane(start)) = value.origin else {
        panic!("origin");
    };
    assert_eq!(
        start.resolved.as_ref().expect("frame").origin,
        plane.origin()
    );
    assert_eq!(
        start.mode.expect("source").method,
        cadmpeg_ir::design::names::NativeNameValue::Text(cadmpeg_core::nonblank_literal!(
            "work_plane"
        ))
    );
    let Some(Span::Between { end, .. }) = value.span else {
        panic!("span");
    };
    let Limit::ToPlane(end) = *end else {
        panic!("plane limit");
    };
    assert_eq!(end.resolved.as_ref().expect("frame").origin, plane.origin());
    assert_eq!(
        end.mode.expect("source").method,
        cadmpeg_ir::design::names::NativeNameValue::Text(cadmpeg_core::nonblank_literal!(
            "face_surface"
        ))
    );
}

#[test]
fn split_face_path_keeps_native_projection_controls() {
    let operation = LegacyOperation::SplitFace {
        targets: cadmpeg_ir::features::selections::FaceSelection::Native(
            "inventor:pmdc:selection#synthetic".into(),
        ),
        tool: cadmpeg_ir::features::direct_edit::SplitFaceTool::Path(
            cadmpeg_ir::features::profiles::PathRef::Native("inventor:pmdc:path#synthetic".into()),
        ),
        method: cadmpeg_ir::features::surfaces::SplitFaceMethod::default(),
    };
    let mut ir = part(operation);
    let losses = project_part(&mut ir);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        InventorLossCode::FeatureDesignOperationNative.kind()
    );
}

#[test]
fn an_extrude_to_a_native_face_projects_a_geometry_limit_and_validates() {
    let mut recorded = extrude_record();
    let operation::Operation::Extrude { extent, .. } = &mut recorded else {
        panic!("extrude");
    };
    **extent = operation::Extent::One(operation::Side {
        termination: operation::Termination::ToFace {
            native: SELECTION.to_owned(),
        },
        draft: None,
    });
    let FeatureOperation::Extrude(value) = admit(&recorded) else {
        panic!("extrude");
    };
    let Some(Span::Between { end, .. }) = value.span else {
        panic!("span");
    };
    assert!(matches!(*end, Limit::ToGeometry { offset: None, .. }));
    let mut ir = part(extrude());
    project_noted(&mut ir, recorded);
    assert!(validate(&ir).expect("v11 validation").is_empty());
    let neutral =
        cadmpeg_ir::validate::validate_neutral(&ir, Vec::new()).expect("neutral validation");
    assert_eq!(neutral.error_count(), 0, "{:?}", neutral.findings);
}

mod review;
