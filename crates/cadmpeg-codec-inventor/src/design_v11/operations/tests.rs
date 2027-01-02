// SPDX-License-Identifier: Apache-2.0

use cadmpeg_test_support::ids::mint;

mod sheet_metal;
mod variable_fillet;

use crate::feature::node::{Node, NodeKind, Nodes};
use cadmpeg_core::decode::{DecodeArena, DecodePolicy};
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::{
    body as body_ops, dressup as dressup_ops,
    shared::{Limit, LinearLayout, PatternLayout, Spacing, Span},
    sheet_metal::{NormalSide, SheetMetalKind},
};
use cadmpeg_ir::design::options::{BodyForm, Boolean, NativeOption, Targets};
use cadmpeg_ir::design::selection::{Picks, Selection};
use cadmpeg_ir::scalar::{Length, PositiveLength};
use std::collections::BTreeMap;

use super::*;
use crate::feature::operation::operands;
use crate::feature::{maps, operation};
fn length(value: f64) -> Length {
    Length::new(value).expect("length")
}
fn positive(value: f64) -> PositiveLength {
    PositiveLength::new(value).expect("positive")
}

const SELECTION: &str = "inventor:pmdc:selection#synthetic";
const PROFILE_NAME: &str = "inventor:pmdc:profile#synthetic";

fn direction(x: f64, y: f64, z: f64) -> cadmpeg_ir::scalar::NonzeroVector3 {
    cadmpeg_ir::scalar::NonzeroVector3::new(cadmpeg_ir::math::Vector3::new(x, y, z))
        .expect("direction")
}
fn unit(x: f64, y: f64, z: f64) -> cadmpeg_ir::scalar::UnitVector3 {
    cadmpeg_ir::scalar::UnitVector3::normalized_nonzero(
        cadmpeg_ir::scalar::FiniteVector3::new(cadmpeg_ir::math::Vector3::new(x, y, z))
            .expect("vector"),
    )
    .expect("unit")
}
fn vector(x: f64, y: f64, z: f64) -> cadmpeg_ir::scalar::FiniteVector3 {
    cadmpeg_ir::scalar::FiniteVector3::new(cadmpeg_ir::math::Vector3::new(x, y, z)).expect("vector")
}
fn point(x: f64, y: f64, z: f64) -> cadmpeg_ir::scalar::FinitePoint3 {
    cadmpeg_ir::scalar::FinitePoint3::new(cadmpeg_ir::math::Point3::new(x, y, z)).expect("point")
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
        profile_normal: None,
        profile: native_profile(PROFILE_NAME),
        direction: unit(0.0, 0.0, -2.0),
        origin: operation::ExtrudeOrigin::ProfilePlane,
        extent: Box::new(operation::Extent::Two {
            first: blind(8.0),
            second: blind(3.0),
        }),
        op: operation::BodyBoolean::Cut,
        solid: true,
        bodies: maps::BodyOperand::set(Vec::new()),
    }
}

fn admit(operation: &operation::Operation) -> FeatureOperation {
    let (stated, reason, partial) = recorded::stated(operation, selections::SketchData::default());
    assert!(
        reason.is_none(),
        "{}",
        reason.as_deref().unwrap_or("reason")
    );
    assert!(!partial);
    let wire = json::to_value(&stated).expect("v11 wire");
    let decoded: FeatureOperation = json::from_value(wire).expect("admitted v11 operation");
    assert_eq!(stated, decoded);
    stated
}

fn project_over(
    ir: &mut Fixture,
    records: &[crate::feature::PmDcFeature],
    properties: &[crate::feature::PmDcFeatureProperty],
    parameters: &[crate::design::PmDcParameter],
    operations: &BTreeMap<String, operation::Operation>,
    reads: super::super::Reads<'_>,
) -> Vec<LossNote> {
    project_patterns_over(ir, records, &[], properties, parameters, operations, reads)
}

fn project_patterns_over(
    ir: &mut Fixture,
    records: &[crate::feature::PmDcFeature],
    patterns: &[crate::feature::PmDcPatternFeature],
    properties: &[crate::feature::PmDcFeatureProperty],
    parameters: &[crate::design::PmDcParameter],
    operations: &BTreeMap<String, operation::Operation>,
    reads: super::super::Reads<'_>,
) -> Vec<LossNote> {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
    let reads = super::super::Reads {
        nodes: Nodes {
            nodes: std::slice::from_ref(&ir.node),
            operations,
        },
        ..reads
    };
    super::super::project_history(&ctx, &mut ir.ir, reads, false, &mut Vec::new())
        .expect("history");
    let original = ir.model.clone();
    let mut losses = Vec::new();
    let mut inventory = crate::feature::FeatureInventory::default();
    inventory.features = records.to_vec();
    inventory.pattern_features = patterns.to_vec();
    inventory.properties = properties.to_vec();
    let index = super::super::FinishIndex::new(
        &inventory,
        parameters,
        reads.parameters,
        selections::SketchData {
            sketches: &reads.sketches.sketches,
            entities: &reads.sketches.entities,
            arrangements: None,
        },
    );
    project(
        &ctx,
        &mut ir.ir,
        &inventory.properties,
        reads.nodes,
        &index,
        &mut losses,
    )
    .expect("operations");
    assert_eq!(ir.model, original);
    losses
}

fn edges(name: &str) -> operands::EdgeRead {
    operands::EdgeRead::Native(name.to_owned())
}

fn faces() -> operands::FaceRead {
    operands::FaceRead::Native(SELECTION.to_owned())
}

fn marked(operation: &operation::Operation) -> (FeatureOperation, Option<String>) {
    let (stated, reason, partial) = recorded::stated(operation, selections::SketchData::default());
    assert!(partial);
    let wire = json::to_value(&stated).expect("v11 wire");
    let decoded: FeatureOperation = json::from_value(wire).expect("admitted v11 operation");
    assert_eq!(stated, decoded);
    (stated, reason)
}

fn projected(recorded: &operation::Operation) -> (CadIr, Vec<LossNote>) {
    let mut ir = part(recorded);
    let losses = project_noted(&mut ir, recorded.clone());
    (ir.ir, losses)
}

fn validate(ir: &CadIr) -> Vec<cadmpeg_ir::report::check::Finding> {
    super::super::validate_states(ir, &DecodePolicy::service().limits)
}

fn project_noted(ir: &mut Fixture, recorded: operation::Operation) -> Vec<LossNote> {
    project_sketched(ir, recorded, Vec::new())
}

fn project_sketched(
    ir: &mut Fixture,
    recorded: operation::Operation,
    sketches: Vec<crate::sketch::read::ReadSketch>,
) -> Vec<LossNote> {
    let key = ir.node.record.clone();
    let sketches = crate::sketch::read::SketchReads {
        sketches,
        ..crate::sketch::read::SketchReads::EMPTY
    };
    let reads = super::super::Reads {
        sketches: &sketches,
        ..super::super::Reads::EMPTY
    };
    project_over(ir, &[], &[], &[], &BTreeMap::from([(key, recorded)]), reads)
}

fn sketch_read() -> crate::sketch::read::ReadSketch {
    crate::sketch::read::ReadSketch {
        id: mint::<cadmpeg_ir::design::ids::SketchId>("inventor:design:sketch#synthetic"),
        owner: feature_id("inventor:design:feature#sketch"),
        name: None,
        frame: None,
        axes: crate::sketch::read::PlaneFrame::new(
            cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
            cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
            cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("axes"),
        profiles: Vec::new(),
        native_ref: None,
    }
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
fn revolve_keeps_axis_angles_and_output() {
    let result = admit(&operation::Operation::Revolve {
        profile: native_profile(PROFILE_NAME),
        origin: point(1.0, 2.0, 3.0),
        direction: direction(0.0, -4.0, 0.0),
        angle: cadmpeg_ir::scalar::PositiveAngle::new(1.2).expect("angle"),
        op: operation::BodyBoolean::NewBody,
        symmetric: false,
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
fn an_unread_chamfer_support_keeps_the_size_and_marks_the_feature() {
    let angle = cadmpeg_ir::scalar::InteriorAngle::new(0.5).expect("angle");
    for (values, size) in [
        (
            operands::UnreadChamfer::DistanceAngle {
                distance: positive(2.0),
                angle,
            },
            dressup_ops::ChamferSize::DistanceAngle {
                distance: Some(Dimension::Literal(positive(2.0))),
                angle: Some(Dimension::Literal(angle)),
            },
        ),
        (
            operands::UnreadChamfer::TwoDistances {
                first: positive(2.0),
                second: positive(3.0),
            },
            dressup_ops::ChamferSize::Distances {
                first: Some(Dimension::Literal(positive(2.0))),
                second: Some(Dimension::Literal(positive(3.0))),
            },
        ),
    ] {
        let (ir, losses) = projected(&operation::Operation::Chamfer {
            edges: edges(SELECTION),
            size: operands::ChamferSize::Unread {
                values,
                support: "inventor:pmdc:selection#support".to_owned(),
            },
            flip: true,
        });
        let feature = &ir.design.features[0];
        assert_eq!(
            feature.unstated,
            Some(cadmpeg_ir::topology::Unstated::Members)
        );
        let FeatureOperation::Chamfer(value) = &feature.definition.operation else {
            panic!("chamfer");
        };
        assert_eq!(value.sets[0].size, Some(size));
        let reference = value.sets[0].reference.as_ref().expect("reference");
        assert_eq!(reference.at, cadmpeg_ir::design::selection::Anchor::Input);
        assert_eq!(
            reference.picks,
            cadmpeg_ir::design::selection::Picks::Unread
        );
        assert_eq!(
            reference.native.as_ref().expect("support")[0],
            "inventor:pmdc:selection#support"
        );
        assert_eq!(value.sets[0].flip, None);
        assert_eq!(
            value.sets[0].edges.native.as_ref().expect("edges")[0],
            SELECTION
        );
        assert_eq!(losses.len(), 1);
        assert!(losses[0]
            .message
            .contains("the support side of the chamfer is unresolved"));
        assert!(validate(&ir).is_empty());
        let neutral = cadmpeg_check::validate::validate_neutral(&ir).expect("neutral validation");
        assert_eq!(neutral.error_count(), 0, "{:?}", neutral.findings);
    }
}

fn hole_record() -> operation::Operation {
    operation::Operation::Hole(Box::new(operands::Hole {
        head: operands::HoleHead::CounterboreDrilled {
            diameter: positive(4.0),
            depth: positive(2.0),
            tip: cadmpeg_ir::scalar::InteriorAngle::new(1.7).expect("angle"),
        },
        diameter: positive(2.0),
        points: vec![point(1.0, 2.0, 3.0), point(4.0, 2.0, 3.0)],
        direction: unit(0.0, 0.0, -1.0),
        end: operands::HoleEnd::Blind(positive(8.0)),
        thread: None,
    }))
}

#[test]
fn hole_keeps_drilling_positions_head_bottom_and_extent() {
    let FeatureOperation::Hole(value) = admit(&hole_record()) else {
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
fn rectangular_pattern_keeps_grid_counts_spacing_and_omissions() {
    let FeatureOperation::Pattern(value) = admit(&operation::Operation::Pattern {
        seeds: vec![operation::Seed::Feature(feature_id(
            "inventor:design:feature#seed",
        ))],
        law: operation::PatternLaw::Linear {
            direction: Some(direction(-1.0, 0.0, 0.0)),
            spacing: positive(3.0),
            count: 4,
            count_parameter: None,
            symmetric: false,
            second: Some(operation::LinearAxis {
                direction: direction(0.0, 1.0, 0.0),
                spacing: positive(5.0),
                count: 2,
                count_parameter: None,
                symmetric: false,
                whole_length: false,
            }),
            omitted: vec![[2, 1]],
            whole_length: false,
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
fn mirrored_bodies_keep_their_seeds_and_plane_and_mark_the_join() {
    let (ir, losses) = projected(&operation::Operation::MirrorBodies {
        source: body_name(SELECTION),
        plane: mirror::plane(),
    });
    let feature = &ir.design.features[0];
    assert_eq!(
        feature.unstated,
        Some(cadmpeg_ir::topology::Unstated::Members)
    );
    let FeatureOperation::Pattern(value) = &feature.definition.operation else {
        panic!("pattern");
    };
    assert!(matches!(
        &value.seeds,
        body_ops::PatternSeeds::Bodies { bodies, join: None }
            if bodies.native.as_ref().is_some_and(|native| native[0] == SELECTION)
    ));
    mirror::assert_plane(&value.layout);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        InventorLossCode::FeatureDesignOperationNative.kind()
    );
    assert!(losses[0]
        .message
        .contains("the mirror source has no v11 copy or replacement disposition"));
    assert!(validate(&ir).is_empty());
    let neutral = cadmpeg_check::validate::validate_neutral(&ir).expect("neutral validation");
    assert_eq!(neutral.error_count(), 0, "{:?}", neutral.findings);
}

fn wall_record() -> operation::Operation {
    operation::Operation::Wall {
        profile: native_profile(PROFILE_NAME),
        thickness: positive(2.0),
        side: operands::PlateSide::Reverse,
    }
}

struct Fixture {
    ir: CadIr,
    node: Node,
}

impl std::ops::Deref for Fixture {
    type Target = CadIr;
    fn deref(&self) -> &CadIr {
        &self.ir
    }
}

impl std::ops::DerefMut for Fixture {
    fn deref_mut(&mut self) -> &mut CadIr {
        &mut self.ir
    }
}

fn part(_recorded: &operation::Operation) -> Fixture {
    let mut ir = crate::test_support::root_part_ir();
    let record = "inventor:pmdc:feature#synthetic".to_owned();
    crate::test_support::hold_native_record(&mut ir, &record);
    Fixture {
        ir,
        node: Node {
            id: feature_id("inventor:design:feature#synthetic"),
            record,
            ordinal: 0,
            name: None,
            suppressed: None,
            placed: false,
            below_end: false,
            flat_pattern: false,
            holder: crate::feature::history::WorkGeometryHolder::User,
            inputs: Vec::new(),
            shown: None,
            kind: NodeKind::Feature("InventorFeature".to_owned()),
        },
    }
}

#[test]
fn extrusion_sides_bind_their_source_parameter_slots() {
    use crate::design::ParameterValue;
    let record = crate::feature::tests::test_feature(100, 28, &[(4, 70), (27, 71)]);
    let (first, first_value) =
        crate::feature::fillet::tests::parameter(70, ParameterValue::Length(length(8.0)));
    let (second, second_value) =
        crate::feature::fillet::tests::parameter(71, ParameterValue::Length(length(3.0)));
    let mut ir = part(&extrude_record());
    ir.node.record = record.id();
    let read = [first_value.clone(), second_value.clone()];
    let operations = BTreeMap::from([(record.id(), extrude_record())]);
    let reads = super::super::Reads {
        parameters: &read,
        ..super::super::Reads::EMPTY
    };
    let losses = project_over(
        &mut ir,
        &[record],
        &[],
        &[first, second],
        &operations,
        reads,
    );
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
    use crate::design::ParameterValue;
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
    let mut ir = part(&hole_record());
    ir.node.record = record.id();
    let read = pairs.iter().map(|(_, p)| p.clone()).collect::<Vec<_>>();
    let mut raw: Vec<_> = pairs.iter().map(|(p, _)| p.clone()).collect();
    raw.push(raw[3].clone());
    let operations = BTreeMap::from([(record.id(), hole_record())]);
    let reads = super::super::Reads {
        parameters: &read,
        ..super::super::Reads::EMPTY
    };
    project_over(&mut ir, &[record], &[], &raw, &operations, reads);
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
fn combine_of_an_empty_tool_collection_states_no_tool() {
    let mut recorded = operation::Operation::Combine {
        target: body_name(SELECTION),
        tools: maps::BodyOperand::set(Vec::new()),
        op: cadmpeg_ir::design::options::BooleanOp::Join,
        keep_tools: false,
    };
    recorded.resolve(
        &std::collections::HashMap::new(),
        &std::collections::HashSet::new(),
        Some("inventor:pmdc:collection#tools"),
        false,
    );
    let FeatureOperation::Combine(value) = admit(&recorded) else {
        panic!("combine");
    };
    let cadmpeg_ir::design::selection::Picks::Named(picks) = &value.tools.picks else {
        panic!("picks");
    };
    assert!(picks.as_slice().is_empty());
}

#[test]
fn a_thread_without_a_standard_keeps_its_designation_and_class() {
    let mut record = hole_record();
    let operation::Operation::Hole(hole) = &mut record else {
        panic!("hole");
    };
    hole.thread = Some(crate::feature::thread::HoleThreadFields {
        standard: None,
        designation: Some(cadmpeg_core::nonblank_literal!("M4")),
        class: Some(cadmpeg_core::nonblank_literal!("6H")),
        minor_diameter: None,
        pitch: None,
        decimal_comma_assumed: false,
    });
    let (stated, reason, partial) = recorded::stated(&record, selections::SketchData::default());
    assert!(reason.is_some() && partial);
    let FeatureOperation::Hole(value) = stated else {
        panic!("hole");
    };
    for (key, text) in [
        (cadmpeg_ir::codec_name!("inventor:thread_designation"), "M4"),
        (cadmpeg_ir::codec_name!("inventor:thread_class"), "6H"),
    ] {
        assert_eq!(
            value.native_options.get(&key),
            Some(&NativeOption::Text(Dimension::Literal(
                cadmpeg_core::text::NonBlankString::new(text).expect("text")
            )))
        );
    }
}

#[test]
fn cosmetic_thread_keeps_standard_size_and_pitch() {
    let thread = |standard| operation::Operation::Thread {
        face: faces(),
        diameter: Some(positive(4.0)),
        pitch: Some(positive(0.75)),
        standard,
        designation: Some(cadmpeg_core::nonblank_literal!("M4")),
        decimal_comma_assumed: false,
    };
    let (FeatureOperation::Thread(value), None) =
        marked(&thread(Some(cadmpeg_core::nonblank_literal!("Synthetic"))))
    else {
        panic!("thread");
    };
    assert_eq!(
        value.spec.major_diameter,
        Some(Dimension::Literal(positive(4.0)))
    );
    assert_eq!(value.spec.pitch, Some(Dimension::Literal(positive(0.75))));
    assert_eq!(value.spec.modeled, None);
    assert_eq!(
        value.spec.standard.expect("standard").size,
        Some(Dimension::Literal(cadmpeg_core::nonblank_literal!("M4")))
    );
    let (FeatureOperation::Thread(value), Some(reason)) = marked(&thread(None)) else {
        panic!("thread");
    };
    assert_eq!(value.spec.standard, None);
    assert_eq!(reason, "the thread designation has no standard");
}

#[track_caller]
fn assert_unread_extrude_limit(
    recorded: operation::Operation,
    start: Limit<Length>,
    end: Limit<Length>,
) {
    let FeatureOperation::Extrude(mut expected) = admit(&extrude_record()) else {
        panic!("extrude");
    };
    expected.span = Some(Span::Between {
        start: Box::new(start),
        end: Box::new(end),
    });
    let mut ir = part(&extrude_record());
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
    assert_unread_extrude_limit(
        recorded,
        Limit::Unread,
        Limit::Amount(Dimension::Literal(length(8.0))),
    );
}

#[test]
fn symmetric_to_first_keeps_symmetric_limit() {
    let mut recorded = extrude_record();
    let operation::Operation::Extrude { extent, .. } = &mut recorded else {
        panic!("extrude");
    };
    *extent = Box::new(operation::Extent::Symmetric(operation::Side {
        termination: operation::Termination::ToFirst,
        draft: None,
    }));
    let mut ir = part(&extrude_record());
    let losses = project_noted(&mut ir, recorded);
    assert!(losses.is_empty(), "{losses:?}");
    let FeatureOperation::Extrude(extrude) = &ir.design.features[0].definition.operation else {
        panic!("extrude");
    };
    assert!(
        matches!(
            &extrude.span,
            Some(Span::Symmetric {
                amount: None,
                measure: None,
                limit: Some(limit),
            }) if matches!(limit.as_ref(), Limit::Next)
        ),
        "{:?}",
        extrude.span
    );
}

fn rotated_move_steps(
    translation: cadmpeg_ir::scalar::FiniteVector3,
) -> Vec<body_ops::TransformStep> {
    let FeatureOperation::TransformBodies(value) = admit(&operation::Operation::MoveBody {
        bodies: body_name(SELECTION),
        translation,
        rotation: Some(operation::Turn {
            origin: point(0.0, 0.0, 0.0),
            direction: direction(0.0, 0.0, 1.0),
            angle: cadmpeg_ir::scalar::Angle::new(0.5).expect("angle"),
        }),
        copies: 0,
    }) else {
        panic!("move");
    };
    value.transformation.steps.as_slice().to_vec()
}

#[test]
fn body_move_applies_rotation_before_translation() {
    let steps = rotated_move_steps(vector(1.0, 0.0, 0.0));
    assert!(matches!(
        steps.as_slice(),
        [
            body_ops::TransformStep::Rotate { .. },
            body_ops::TransformStep::Components { .. }
        ]
    ));
}

#[test]
fn whole_profile_regions_keep_outer_and_hole_members() {
    let sketch = mint::<cadmpeg_ir::design::ids::SketchId>("inventor:design:sketch#synthetic");
    let ids = ["outer", "hole"].map(|key| {
        cadmpeg_ir::design::ids::SketchEntityId::mint(format!("inventor:design:entity#{key}"))
            .expect("entity")
    });
    let mut recorded = extrude_record();
    let operation::Operation::Extrude { profile, .. } = &mut recorded else {
        panic!("extrude");
    };
    *profile = maps::ProfileRead::Regions {
        sketch: sketch.clone(),
        regions: vec![maps::RegionRead::Loops {
            outer: vec![ids[0].clone()],
            holes: vec![vec![ids[1].clone()]],
        }],
    };
    let (value, reason, partial) = recorded::stated(
        &recorded,
        selections::SketchData {
            sketches: &[sketch_read()],
            entities: &[],
            arrangements: None,
        },
    );
    assert!(
        reason.is_none(),
        "{}",
        reason.as_deref().unwrap_or("reason")
    );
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
fn unread_trimmed_profile_keeps_other_extrusion_operands_and_loss() {
    let sketch = mint::<cadmpeg_ir::design::ids::SketchId>("inventor:design:sketch#synthetic");
    let boundary = maps::BoundaryPiece {
        entity: mint::<cadmpeg_ir::design::ids::SketchEntityId>("inventor:design:entity#synthetic"),
        parameter_range: cadmpeg_ir::scalar::DirectedParameterRange::new([0.25, 0.75])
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
            outer: vec![boundary],
            holes: Vec::new(),
        }],
    };
    let (ir, losses) = projected(&recorded);
    assert_eq!(losses.len(), 1);
    let feature = &ir.design.features[0];
    let FeatureOperation::Extrude(extrude) = &feature.definition.operation else {
        panic!("extrude");
    };
    assert!(matches!(
        extrude.profile.picks,
        cadmpeg_ir::design::selection::Picks::Unread
    ));
    assert!(extrude.direction.is_some());
    assert!(extrude.span.is_some());
    assert_eq!(
        feature.unstated,
        Some(cadmpeg_ir::topology::Unstated::Members)
    );
    let operation::Operation::Extrude { extent, .. } = &mut recorded else {
        panic!("extrude");
    };
    **extent = operation::Extent::One(operation::Side {
        termination: operation::Termination::Unread,
        draft: None,
    });
    let (ir, losses) = projected(&recorded);
    let FeatureOperation::Extrude(extrude) = &ir.design.features[0].definition.operation else {
        panic!("extrude");
    };
    assert!(
        matches!(&extrude.span, Some(Span::Between { start, end }) if matches!(**start, Limit::AtOrigin) && matches!(**end, Limit::Unread))
    );
    assert!(matches!(
        extrude.profile.picks,
        cadmpeg_ir::design::selection::Picks::Unread
    ));
    assert_eq!(losses.len(), 1);
    assert!(losses[0]
        .message
        .contains("the extrusion termination is unread"));
    assert!(losses[0].message.contains("profile"));

    let patch = crate::feature::tests::test_property(
        70,
        crate::feature::PmDcFeaturePropertyKind::References {
            family: crate::feature::PmDcFeatureReferenceFamily::BoundaryPatch,
            items: crate::pmdc::PmDcReferenceList::new(2, None, Vec::new()).expect("list"),
        },
    );
    let record = crate::feature::tests::test_feature(100, 2, &[(1, 70)]);
    let mut ir = part(&recorded);
    ir.node.record = record.id();
    let operations = BTreeMap::from([(record.id(), recorded)]);
    let losses = project_over(
        &mut ir,
        &[record],
        std::slice::from_ref(&patch),
        &[],
        &operations,
        super::super::Reads::EMPTY,
    );
    let FeatureOperation::Extrude(extrude) = &ir.design.features[0].definition.operation else {
        panic!("extrude");
    };
    assert_eq!(
        extrude.profile.native.as_ref().expect("native profile")[0],
        patch.id()
    );
    assert!(losses[0].message.contains("profile"));
}

fn contour_fixture(reversed: bool) -> (operation::Operation, crate::sketch::read::ReadSketch) {
    let entity =
        mint::<cadmpeg_ir::design::ids::SketchEntityId>("inventor:design:entity#synthetic");
    let source = crate::sketch::read::ReadSketch {
        frame: {
            let axes = crate::sketch::read::PlaneFrame::new(
                cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
                cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
                cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
            )
            .expect("placement");
            FrameValue::from_normal_and_u_axis(axes.origin, axes.normal.into(), axes.u_axis.into())
        },
        ..sketch_read()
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
        neutral: None,
        side: crate::feature::operation::operands::PlateSide::Forward,
        attachment: None,
    };
    (recorded, source)
}

#[test]
fn contour_flange_direction_gates_signed_span_and_keeps_bend_operands() {
    for reversed in [false, true] {
        let (recorded, sketch) = contour_fixture(reversed);
        let mut ir = part(&recorded);
        assert!(project_sketched(&mut ir, recorded, vec![sketch]).is_empty());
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
        assert_eq!(
            bend.radius,
            Some(Dimension::Literal(
                cadmpeg_ir::scalar::NonNegativeLength::new(1.5).expect("radius")
            ))
        );
        assert_eq!(
            bend.radius_side,
            Some(cadmpeg_ir::design::ops::sheet_metal::RadiusSide::Inside)
        );
    }
}

#[test]
fn contour_flange_oblique_direction_stays_native() {
    let (mut recorded, sketch) = contour_fixture(false);
    let operation::Operation::Contour { direction, .. } = &mut recorded else {
        panic!("contour");
    };
    *direction = unit(1.0, 0.0, 0.0);
    let mut ir = part(&recorded);
    let losses = project_sketched(&mut ir, recorded, vec![sketch]);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        InventorLossCode::FeatureDesignOperationNative.kind()
    );
}

#[test]
fn zero_control_sweep_states_zero_twist_and_zero_taper() {
    let sweep = operation::Operation::Sweep {
        profile: maps::ProfileRead::Native(PROFILE_NAME.into()),
        path: operation::PathRead::Native(SELECTION.into()),
        op: operation::BodyBoolean::NewBody,
    };
    let (operation, _, _) =
        recorded::stated_with_nodes(&sweep, selections::SketchData::default(), Nodes::EMPTY);
    let FeatureOperation::Sweep(sweep) = operation else {
        panic!("expected sweep");
    };
    let zero = Dimension::Literal(cadmpeg_ir::scalar::Angle::ZERO);
    assert_eq!(
        sweep.controls.twist,
        Some(cadmpeg_ir::design::ops::swept::Twist::Angle(zero.clone()))
    );
    assert_eq!(
        sweep.controls.scaling,
        Some(cadmpeg_ir::design::ops::swept::ScalingLaw::Taper(zero))
    );
}

#[test]
fn recorded_loft_keeps_unread_slot_for_unreadable_section() {
    let sketch = mint::<cadmpeg_ir::design::ids::SketchId>("inventor:design:sketch#synthetic");
    let boundary = maps::BoundaryPiece {
        entity: mint::<cadmpeg_ir::design::ids::SketchEntityId>("inventor:design:entity#synthetic"),
        parameter_range: cadmpeg_ir::scalar::DirectedParameterRange::new([0.25, 0.75])
            .expect("interval"),
        reversed: false,
    };
    let bad_section = maps::ProfileRead::Regions {
        sketch,
        regions: vec![maps::RegionRead::Trimmed {
            outer: vec![boundary],
            holes: Vec::new(),
        }],
    };
    let partial_loft = operation::Operation::Loft {
        sections: vec![
            maps::ProfileRead::Native(PROFILE_NAME.into()),
            bad_section.clone(),
        ],
        op: operation::BodyBoolean::NewBody,
        solid: true,
    };
    let (operation, reason, partial) = recorded::stated_with_nodes(
        &partial_loft,
        selections::SketchData::default(),
        Nodes::EMPTY,
    );
    assert!(partial);
    assert!(reason.is_some());
    let FeatureOperation::Loft(loft) = operation else {
        panic!("expected partial loft, got {operation:?}");
    };
    assert_eq!(loft.sections.len(), 2);
    let cadmpeg_ir::design::ops::swept::SectionForm::Profile(second) = &loft.sections[1].form
    else {
        panic!("expected profile section");
    };
    assert_eq!(second.picks, Picks::Unread);

    let all_bad = operation::Operation::Loft {
        sections: vec![bad_section],
        op: operation::BodyBoolean::NewBody,
        solid: true,
    };
    let (all_bad_op, _, _) =
        recorded::stated_with_nodes(&all_bad, selections::SketchData::default(), Nodes::EMPTY);
    assert!(!matches!(all_bad_op, FeatureOperation::Loft(_)));
}

mod extrude_bodies;
mod mirror;
mod pattern_pitches;
mod pattern_runs;
mod review;
mod shell;
