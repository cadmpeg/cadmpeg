// SPDX-License-Identifier: Apache-2.0

mod sheet_metal;

use crate::feature::node::{Node, NodeKind, Nodes};
use cadmpeg_core::decode::{DecodeArena, DecodePolicy};
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::{
    body as body_ops, dressup as dressup_ops,
    shared::{Limit, LinearLayout, PatternLayout, Spacing, Span},
    sheet_metal::{NormalSide, SheetMetalKind},
};
use cadmpeg_ir::design::options::{BodyForm, Boolean, SymmetricMeasure, Targets};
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

fn direction(x: f64, y: f64, z: f64) -> cadmpeg_ir::units::NonzeroVector3 {
    cadmpeg_ir::units::NonzeroVector3::new(cadmpeg_ir::math::Vector3::new(x, y, z))
        .expect("direction")
}
fn unit(x: f64, y: f64, z: f64) -> cadmpeg_ir::units::UnitVector3 {
    cadmpeg_ir::units::UnitVector3::normalized_nonzero(
        cadmpeg_ir::units::FiniteVector3::new(cadmpeg_ir::math::Vector3::new(x, y, z))
            .expect("vector"),
    )
    .expect("unit")
}
fn vector(x: f64, y: f64, z: f64) -> cadmpeg_ir::units::FiniteVector3 {
    cadmpeg_ir::units::FiniteVector3::new(cadmpeg_ir::math::Vector3::new(x, y, z)).expect("vector")
}
fn point(x: f64, y: f64, z: f64) -> cadmpeg_ir::units::FinitePoint3 {
    cadmpeg_ir::units::FinitePoint3::new(cadmpeg_ir::math::Point3::new(x, y, z)).expect("point")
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

/// The projection of the part's features over `reads`, whose nodes are the
/// features with `operations` as their records.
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

/// [`project_over`] with the rectangular-pattern and mirror records `patterns`.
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
    project(
        &ctx,
        &mut ir.ir,
        Records {
            features: records,
            patterns,
            properties,
        },
        parameters,
        reads,
        &mut losses,
    )
    .expect("operations");
    assert_eq!(ir.model, original);
    losses
}

/// The edges of the record `name`.
fn edges(name: &str) -> operands::EdgeRead {
    operands::EdgeRead::Native(name.to_owned())
}

/// The faces of the record [`SELECTION`].
fn faces() -> operands::FaceRead {
    operands::FaceRead::Native(SELECTION.to_owned())
}

/// The statement of a record that leaves an operand out.
fn marked(operation: &operation::Operation) -> (FeatureOperation, Option<String>) {
    let (stated, reason, partial) = recorded::stated(operation, selections::SketchData::default());
    assert!(partial);
    let wire = json::to_value(&stated).expect("v11 wire");
    let decoded: FeatureOperation = json::from_value(wire).expect("admitted v11 operation");
    assert_eq!(stated, decoded);
    (stated, reason)
}

/// The design of a part whose one feature is `recorded`.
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
        partial_sketches: Vec::new(),
        entities: Vec::new(),
        constraints: Vec::new(),
    };
    let reads = super::super::Reads {
        sketches: &sketches,
        ..super::super::Reads::EMPTY
    };
    project_over(ir, &[], &[], &[], &BTreeMap::from([(key, recorded)]), reads)
}

/// The read of the sketch `synthetic`, with no read frame.
fn sketch_read() -> crate::sketch::read::ReadSketch {
    crate::sketch::read::ReadSketch {
        id: cadmpeg_ir::design::ids::SketchId::mint("inventor:design:sketch#synthetic")
            .expect("sketch"),
        owner: feature_id("inventor:design:feature#sketch"),
        name: None,
        frame: None,
        axes: crate::sketch::read::SketchAxes::new(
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
/// An extrude whose result collection names `names`, resolved against the
/// current bodies `current`.
fn extrude_over_bodies(names: &[&str], current: &[&str]) -> operation::Operation {
    let mut recorded = extrude_record();
    let operation::Operation::Extrude { bodies, .. } = &mut recorded else {
        panic!("extrude");
    };
    *bodies = maps::BodyOperand::grouped(
        "inventor:pmdc:object-collection#synthetic".to_owned(),
        names
            .iter()
            .map(|name| format!("inventor:pmdc:surface-body#{name}"))
            .collect(),
    );
    let current = current
        .iter()
        .map(|name| {
            (
                format!("inventor:pmdc:surface-body#{name}"),
                crate::feature::body_selection::tests::body(name),
            )
        })
        .collect::<std::collections::HashMap<_, _>>();
    recorded.resolve(&current, &std::collections::HashSet::new(), None, false);
    recorded
}

/// The named targets an extrude states, as wrapper names.
fn stated_target_names(value: &FeatureOperation) -> Vec<String> {
    let FeatureOperation::Extrude(value) = value else {
        panic!("extrude");
    };
    let Some(Boolean::Apply {
        targets: Some(Targets::Selected(selection)),
        ..
    }) = &value.output.boolean
    else {
        panic!("stated targets");
    };
    let Picks::Named(members) = &selection.picks else {
        panic!("named targets");
    };
    members
        .as_slice()
        .iter()
        .map(
            |pick| match &pick.native.as_ref().expect("native name").value {
                cadmpeg_ir::design::names::NativeNameValue::Text(text) => text.to_string(),
                other => panic!("text name: {other:?}"),
            },
        )
        .collect()
}

#[test]
fn extrude_body_list_states_the_bodies_its_cut_changes() {
    let value = admit(&extrude_over_bodies(
        &["first", "second"],
        &["first", "second"],
    ));
    let FeatureOperation::Extrude(extrude) = &value else {
        panic!("extrude");
    };
    assert!(matches!(
        extrude.output.boolean,
        Some(Boolean::Apply {
            op: cadmpeg_ir::design::options::BooleanOp::Cut,
            ..
        })
    ));
    assert_eq!(
        stated_target_names(&value),
        [
            "inventor:pmdc:surface-body#first".to_string(),
            "inventor:pmdc:surface-body#second".to_string()
        ]
    );
    let FeatureOperation::Extrude(value) = value else {
        panic!("extrude");
    };
    let Some(Boolean::Apply {
        targets: Some(Targets::Selected(selection)),
        ..
    }) = value.output.boolean
    else {
        panic!("stated targets");
    };
    assert_eq!(
        selection
            .native
            .as_ref()
            .map(|group| group.as_slice().to_vec()),
        Some(vec!["inventor:pmdc:object-collection#synthetic".to_owned()])
    );
}

#[test]
fn extrude_body_list_states_only_the_named_bodies_of_several() {
    let value = admit(&extrude_over_bodies(&["first"], &["first", "second"]));
    assert_eq!(
        stated_target_names(&value),
        ["inventor:pmdc:surface-body#first".to_string()]
    );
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
            measure: Some(SymmetricMeasure::Total),
            limit: None,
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
fn fillet_keeps_every_set_and_radius() {
    let FeatureOperation::Fillet(value) = admit(&operation::Operation::Fillet {
        sets: vec![
            operands::FilletSet {
                edges: edges(SELECTION),
                radius: positive(2.0),
            },
            operands::FilletSet {
                edges: edges("inventor:pmdc:selection#second"),
                radius: positive(3.0),
            },
        ],
    }) else {
        panic!("fillet");
    };
    let radii = value
        .sets
        .iter()
        .map(|set| match set {
            dressup_ops::FilletSet::Edges { section, .. } => section.size.clone(),
            _ => panic!("edges"),
        })
        .collect::<Vec<_>>();
    assert_eq!(
        radii,
        [2.0, 3.0].map(
            |radius| Some(dressup_ops::FilletSize::Radius(Dimension::Literal(
                positive(radius)
            )))
        )
    );
}
#[test]
fn chamfer_keeps_size_and_flip() {
    for size in [
        operands::ChamferSize::Distance(positive(2.0)),
        operands::ChamferSize::Equal(positive(2.0)),
    ] {
        let FeatureOperation::Chamfer(value) = admit(&operation::Operation::Chamfer {
            edges: edges(SELECTION),
            size,
            flip: true,
        }) else {
            panic!("chamfer");
        };
        assert_eq!(value.sets[0].flip, Some(Dimension::Literal(true)));
        assert_eq!(
            value.sets[0].size,
            Some(dressup_ops::ChamferSize::Distance(Dimension::Literal(
                positive(2.0)
            )))
        );
    }
}

/// A chamfer whose support side is unread keeps its edges and sizes, names its
/// support collection as the reference, states no swap, and is marked.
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
        let neutral = cadmpeg_ir::validate::validate_neutral(&ir).expect("neutral validation");
        assert_eq!(neutral.error_count(), 0, "{:?}", neutral.findings);
    }
}

#[test]
fn unequal_two_distance_chamfer_names_its_support_face() {
    let FeatureOperation::Chamfer(value) = admit(&operation::Operation::Chamfer {
        edges: edges(SELECTION),
        size: operands::ChamferSize::TwoDistances {
            first: positive(2.0),
            second: positive(4.0),
            support: operands::InputFace {
                id: cadmpeg_ir::ids::HistoricalFaceId::mint("inventor:input-face#synthetic-9")
                    .expect("id"),
                selector: 9,
            },
        },
        flip: true,
    }) else {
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
    let reference = value.sets[0].reference.as_ref().expect("reference");
    let Picks::Named(picks) = &reference.picks else {
        panic!("named face");
    };
    assert_eq!(
        picks.as_slice()[0].native.as_ref().expect("name").value,
        cadmpeg_ir::design::names::NativeNameValue::Integers(vec![9])
    );
    assert_eq!(value.sets[0].flip, None);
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
fn thicken_keeps_its_thickness_and_join_with_unread_side_and_targets() {
    let (FeatureOperation::Thicken(value), None) = marked(&operation::Operation::Thicken {
        controls: None,
        faces: faces(),
        thickness: positive(2.0),
    }) else {
        panic!("thicken");
    };
    assert_eq!(
        value.thickness,
        Some(cadmpeg_ir::design::options::Thickness::OneSide {
            value: Some(Dimension::Literal(positive(2.0))),
            side: None
        })
    );
    assert!(matches!(
        value.boolean,
        Some(Boolean::Apply {
            op: cadmpeg_ir::design::options::BooleanOp::Join,
            targets: Some(_),
        })
    ));
}

#[test]
fn sweep_and_loft_keep_profiles_paths_and_outputs() {
    let FeatureOperation::Sweep(sweep) = admit(&operation::Operation::Sweep {
        op: crate::feature::operation::BodyBoolean::NewBody,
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

/// The record does not say whether the mirrored source stays, so the pattern
/// states no join and the feature is marked.
#[test]
fn mirrored_bodies_keep_their_seeds_and_plane_and_mark_the_join() {
    let plane_record = "inventor:pmdc:plane#synthetic";
    for named in [None, Some(plane_record)] {
        let (ir, losses) = projected(&operation::Operation::MirrorBodies {
            source: body_name(SELECTION),
            origin: point(1.0, 2.0, 3.0),
            normal: unit(0.0, 1.0, 0.0),
            plane: named.map(str::to_owned),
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
        let PatternLayout::Mirror(mirror) = &value.layout else {
            panic!("mirror");
        };
        let resolved = mirror.plane.resolved.as_ref().expect("plane");
        assert_eq!(resolved.origin, point(1.0, 2.0, 3.0));
        assert_eq!(resolved.normal, unit(0.0, 1.0, 0.0));
        assert_eq!(mirror.plane.inputs.len(), usize::from(named.is_some()));
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code,
            InventorLossCode::FeatureDesignOperationNative.kind()
        );
        assert!(losses[0]
            .message
            .contains("the mirror source has no v11 copy or replacement disposition"));
        assert!(validate(&ir).is_empty());
        let neutral = cadmpeg_ir::validate::validate_neutral(&ir).expect("neutral validation");
        assert_eq!(neutral.error_count(), 0, "{:?}", neutral.findings);
    }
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
    let FeatureOperation::Offset(value) = admit(&operation::Operation::OffsetFaces {
        unread_controls: false,
        faces: faces(),
        distance: length(-2.0),
    }) else {
        panic!("offset");
    };
    assert_eq!(
        value.sets[0].distance,
        Some(Dimension::Literal(length(-2.0)))
    );
}

#[test]
fn sheet_metal_face_keeps_profile_thickness_and_side() {
    let FeatureOperation::SheetMetal(value) = admit(&wall_record()) else {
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

/// A part with one native feature record.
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
fn unsupported_operands_keep_the_family_and_pin_loss() {
    let relief = operands::BendRelief {
        width: positive(1.0),
        depth: positive(3.0),
        minimum_remnant: cadmpeg_ir::scalar::NonNegativeLength::new(0.5).expect("length"),
        seam_gap: cadmpeg_ir::scalar::NonNegativeLength::new(0.25).expect("length"),
    };
    let cases = [
        operation::Operation::Corner {
            bend: feature_id("inventor:design:feature#bend"),
        },
        operation::Operation::Bend(Box::new(operands::Bend {
            plate: feature_id("inventor:design:feature#plate"),
            attachment: edges(SELECTION),
            inside_radius: positive(2.0),
            relief,
            transition: cadmpeg_ir::scalar::NonNegativeLength::new(1.0).expect("length"),
        })),
    ];
    for recorded in cases {
        let (ir, losses) = projected(&recorded);
        assert_eq!(losses.len(), 1);
        assert_eq!(
            InventorLossCode::FeatureDesignOperationNative.code(),
            "feature.design-operation-native"
        );
        assert_eq!(
            losses[0].code,
            InventorLossCode::FeatureDesignOperationNative.kind()
        );
        if matches!(recorded, operation::Operation::Bend(_)) {
            assert!(matches!(
                ir.design.features[0].definition.operation,
                FeatureOperation::Unresolved {
                    family: cadmpeg_ir::design::feature::OperationFamily::SheetMetal,
                    ..
                }
            ));
        }
        if matches!(recorded, operation::Operation::Corner { .. }) {
            let FeatureOperation::Unresolved { native_options, .. } =
                &ir.design.features[0].definition.operation
            else {
                unreachable!()
            };
            assert!(
                matches!(native_options.get(&cadmpeg_ir::codec_name!("inventor:paired_bend")),
                Some(cadmpeg_ir::design::options::NativeOption::Text(cadmpeg_ir::design::dimension::Dimension::Literal(id)))
                    if id.as_str() == "inventor:design:feature#bend")
            );
        }
    }
}

#[test]
fn typed_projection_keeps_v10_and_stored_bodies() {
    let (ir, losses) = projected(&extrude_record());
    assert!(losses.is_empty());
    assert!(matches!(
        ir.design.features[0].definition.operation,
        FeatureOperation::Extrude(_)
    ));
    let body = cadmpeg_ir::ids::BodyId::mint("inventor:brep:body#synthetic").expect("body");
    let (ir, losses) = projected(&operation::Operation::Stored {
        keys: vec!["inventor:wrapper#a".to_owned()],
        bodies: vec![body.clone()],
    });
    assert!(losses.is_empty());
    assert!(
        matches!(&ir.design.features[0].definition.operation, FeatureOperation::Stored { bodies: Some(bodies), .. } if bodies == &[body])
    );
}

#[test]
fn unfold_and_refold_keep_selected_and_unread_bends() {
    let (FeatureOperation::SheetMetal(value), None) = marked(&operation::Operation::Unfold {
        stationary: SELECTION.to_owned(),
        bends: "inventor:pmdc:selection#bends".to_owned(),
    }) else {
        panic!("unfold");
    };
    assert!(matches!(
        value.kind,
        SheetMetalKind::Unfold {
            fixed: Some(_),
            bends: Some(cadmpeg_ir::design::ops::sheet_metal::BendSet::Selected(_))
        }
    ));
    let (FeatureOperation::SheetMetal(value), None) = marked(&operation::Operation::Refold) else {
        panic!("refold");
    };
    assert!(matches!(value.kind, SheetMetalKind::Refold { bends: None }));
}

/// The wall of an attached plate has no field for the edges it attaches to,
/// so it keeps its profile, thickness, and side, and the feature is marked.
#[test]
fn an_attached_plate_is_a_marked_wall() {
    let (ir, losses) = projected(&operation::Operation::AttachedPlate {
        profile: native_profile(PROFILE_NAME),
        thickness: positive(2.0),
        side: operands::PlateSide::Forward,
        attachment: edges(SELECTION),
    });
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        InventorLossCode::FeatureDesignOperationNative.kind()
    );
    let feature = &ir.design.features[0];
    assert_eq!(
        feature.unstated,
        Some(cadmpeg_ir::topology::Unstated::Members)
    );
    let FeatureOperation::SheetMetal(value) = &feature.definition.operation else {
        panic!("sheet metal");
    };
    assert!(matches!(
        &value.kind,
        SheetMetalKind::Wall {
            thickness: Some(_),
            side: Some(NormalSide::Along),
            ..
        }
    ));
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
fn combine_of_an_empty_tool_collection_states_no_tool() {
    let mut recorded = operation::Operation::Combine {
        target: body_name(SELECTION),
        tools: maps::BodyOperand::set(Vec::new()),
        op: operation::CombineOp::Join,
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
fn cosmetic_thread_keeps_standard_size_and_pitch() {
    let thread = |standard| operation::Operation::Thread {
        face: faces(),
        diameter: Some(positive(4.0)),
        pitch: Some(positive(0.75)),
        standard,
        designation: Some(cadmpeg_core::nonblank_literal!("M4")),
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
    // A designation has no field of its own, so it is lost without a standard.
    let (FeatureOperation::Thread(value), Some(reason)) = marked(&thread(None)) else {
        panic!("thread");
    };
    assert_eq!(value.spec.standard, None);
    assert_eq!(reason, "the thread designation has no standard");
}

#[test]
fn split_face_and_surface_trim_keep_every_selection() {
    let FeatureOperation::Split(value) = admit(&operation::Operation::SplitFace {
        targets: SELECTION.to_owned(),
        tool: operation::SplitFaceTool::Plane {
            plane: feature_id("inventor:design:feature#plane"),
        },
    }) else {
        panic!("split face");
    };
    assert!(matches!(
        value.mode,
        body_ops::SplitMode::ByTools {
            tools: body_ops::SplitTool::Plane(_),
            method: Some(body_ops::SplitMethod::Intersect),
            kept: Some(body_ops::Kept::All {
                form: Some(body_ops::PieceForm::Faces)
            }),
            ..
        }
    ));
    let curve = cadmpeg_ir::design::ids::SketchEntityId::mint("inventor:design:sketch-entity#line")
        .expect("curve");
    let FeatureOperation::Split(value) = admit(&operation::Operation::SplitFace {
        targets: SELECTION.to_owned(),
        tool: operation::SplitFaceTool::Sketch {
            native: "inventor:pmdc:selection#patch".to_owned(),
            curves: vec![curve.clone()],
        },
    }) else {
        panic!("sketch split face");
    };
    let body_ops::SplitMode::ByTools {
        tools:
            body_ops::SplitTool::Geometry {
                tools,
                extend: None,
            },
        method: Some(body_ops::SplitMethod::Project(direction)),
        kept:
            Some(body_ops::Kept::All {
                form: Some(body_ops::PieceForm::Faces),
            }),
        ..
    } = value.mode
    else {
        panic!("sketch split mode");
    };
    assert!(matches!(
        *direction,
        cadmpeg_ir::design::options::ProjectionDirection::SketchNormal
    ));
    assert!(matches!(
        tools.picks,
        cadmpeg_ir::design::selection::Picks::Named(members)
            if matches!(members.as_slice(), [pick] if pick.target == cadmpeg_ir::design::selection::PickTarget::SketchEntity(curve))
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
fn face_motions_keep_signed_translation() {
    let FeatureOperation::MoveFaces(value) = admit(&operation::Operation::MoveFaces {
        faces: faces(),
        direction: unit(0.0, 1.0, 0.0),
        distance: length(-3.0),
    }) else {
        panic!("move faces");
    };
    let [body_ops::TransformStep::Translate {
        distance,
        direction,
    }] = value.transformation.steps.as_slice()
    else {
        panic!("translate");
    };
    assert_eq!(*distance, Some(Dimension::Literal(length(-3.0))));
    assert_eq!(direction.resolved, Some(unit(0.0, 1.0, 0.0)));
}

#[test]
fn stored_geometry_without_separate_bodies_keeps_absent_content() {
    let (ir, losses) = projected(&operation::Operation::Stored {
        keys: vec!["inventor:wrapper#a".to_owned()],
        bodies: Vec::new(),
    });
    assert!(losses.is_empty());
    assert!(matches!(
        ir.design.features[0].definition.operation,
        FeatureOperation::Stored { bodies: None, .. }
    ));
}

#[test]
fn a_hole_to_the_next_material_exit_keeps_its_bore_and_marks_the_extent() {
    let mut recorded = hole_record();
    let operation::Operation::Hole(hole) = &mut recorded else {
        panic!("hole");
    };
    hole.end = operands::HoleEnd::ThroughNext;
    let (FeatureOperation::Hole(value), Some(reason)) = marked(&recorded) else {
        panic!("hole");
    };
    assert_eq!(value.extent, None);
    assert!(value.direction.is_some());
    assert_eq!(
        reason,
        "the body that terminates the next-material exit is not read"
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
    let FeatureOperation::Extrude(mut expected) = admit(&extrude_record()) else {
        panic!("extrude");
    };
    expected.span = Some(Span::Between {
        start: Box::new(Limit::Unread),
        end: Box::new(Limit::Amount(Dimension::Literal(length(8.0)))),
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
fn first_face_termination_projects_as_the_next_limit() {
    let mut recorded = extrude_record();
    let operation::Operation::Extrude { extent, .. } = &mut recorded else {
        panic!("extrude");
    };
    **extent = operation::Extent::One(operation::Side {
        termination: operation::Termination::ToFirst,
        draft: None,
    });
    let mut ir = part(&extrude_record());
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
fn unread_termination_keeps_the_extrusion_and_marks_its_unstated_span() {
    let mut recorded = extrude_record();
    let operation::Operation::Extrude { extent, .. } = &mut recorded else {
        panic!("extrude");
    };
    **extent = operation::Extent::One(operation::Side {
        termination: operation::Termination::Unread,
        draft: None,
    });
    let mut ir = part(&extrude_record());
    assert_eq!(project_noted(&mut ir, recorded).len(), 1);
    let feature = &ir.design.features[0];
    let FeatureOperation::Extrude(extrude) = &feature.definition.operation else {
        panic!("extrude");
    };
    assert!(extrude.direction.is_some());
    assert!(extrude.origin.is_some());
    assert!(
        matches!(&extrude.span, Some(Span::Between { start, end }) if matches!(**start, Limit::AtOrigin) && matches!(**end, Limit::Unread))
    );
    assert_eq!(
        feature.unstated,
        Some(cadmpeg_ir::topology::Unstated::Members)
    );
}

#[test]
fn unread_termination_keeps_the_other_side_of_a_two_sided_extrusion() {
    let mut recorded = extrude_record();
    let operation::Operation::Extrude { extent, .. } = &mut recorded else {
        panic!("extrude");
    };
    **extent = operation::Extent::Two {
        first: operation::Side {
            termination: operation::Termination::Unread,
            draft: None,
        },
        second: blind(3.0),
    };
    let (ir, losses) = projected(&recorded);
    let FeatureOperation::Extrude(extrude) = &ir.design.features[0].definition.operation else {
        panic!("extrude");
    };
    let Some(Span::Between { start, end }) = &extrude.span else {
        panic!("span");
    };
    assert!(matches!(**start, Limit::Amount(Dimension::Literal(value)) if value.get() == 3.0));
    assert!(matches!(**end, Limit::Unread));
    assert!(losses[0].message.contains("extent"));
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
        translation: cadmpeg_ir::units::FiniteVector3::ZERO,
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
    let (ir, losses) = projected(&recorded);
    assert_eq!(losses.len(), 1);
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
    let sketch = cadmpeg_ir::design::ids::SketchId::mint("inventor:design:sketch#synthetic")
        .expect("sketch");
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
    let sketch = cadmpeg_ir::design::ids::SketchId::mint("inventor:design:sketch#synthetic")
        .expect("sketch");
    let boundary = maps::BoundaryPiece {
        entity: cadmpeg_ir::design::ids::SketchEntityId::mint("inventor:design:entity#synthetic")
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
    let entity = cadmpeg_ir::design::ids::SketchEntityId::mint("inventor:design:entity#synthetic")
        .expect("entity");
    let source = crate::sketch::read::ReadSketch {
        frame: {
            let axes = crate::sketch::read::SketchAxes::new(
                cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
                cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
                cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
            )
            .expect("placement");
            crate::sketch::read::frame_value(axes.origin, axes.normal, axes.u_axis)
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
fn contour_flange_keeps_its_shape_when_neutral_factor_has_no_field() {
    let (mut recorded, sketch) = contour_fixture(true);
    let operation::Operation::Contour { neutral, .. } = &mut recorded else {
        panic!("contour")
    };
    *neutral = Some(cadmpeg_ir::scalar::FiniteReal::new(0.4).expect("factor"));
    let mut ir = part(&recorded);
    let losses = project_sketched(&mut ir, recorded, vec![sketch]);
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
fn contour_flange_with_a_sharp_bend_states_radius_zero() {
    let (mut recorded, sketch) = contour_fixture(false);
    let zero = cadmpeg_ir::scalar::NonNegativeLength::new(0.0).expect("radius");
    let operation::Operation::Contour { inside_radius, .. } = &mut recorded else {
        panic!("contour");
    };
    *inside_radius = zero;
    let mut ir = part(&recorded);
    assert!(project_sketched(&mut ir, recorded, vec![sketch]).is_empty());
    let FeatureOperation::SheetMetal(value) = &ir.design.features[0].definition.operation else {
        panic!("sheet metal");
    };
    let SheetMetalKind::ContourFlange { bend, .. } = &value.kind else {
        panic!("contour flange");
    };
    assert_eq!(bend.radius, Some(Dimension::Literal(zero)));
}

#[test]
fn extrude_plane_targets_keep_frames_native_names_and_source_modes() {
    let plane = operation::PlaneFrame::new(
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
    assert_eq!(start.resolved.as_ref().expect("frame").origin, plane.origin);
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
    assert_eq!(end.resolved.as_ref().expect("frame").origin, plane.origin);
    assert_eq!(
        end.mode.expect("source").method,
        cadmpeg_ir::design::names::NativeNameValue::Text(cadmpeg_core::nonblank_literal!(
            "face_surface"
        ))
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
    let mut ir = part(&extrude_record());
    project_noted(&mut ir, recorded);
    assert!(validate(&ir).is_empty());
    let neutral = cadmpeg_ir::validate::validate_neutral(&ir).expect("neutral validation");
    assert_eq!(neutral.error_count(), 0, "{:?}", neutral.findings);
}

mod pattern_pitches;
mod review;
mod shell;

#[test]
fn source_boolean_controls_are_stated_on_the_design_operation() {
    use crate::feature::PmDcFeaturePropertyKind;
    use crate::test_support::sheet_metal::{feature, property};
    use cadmpeg_ir::design::options::NativeOption;
    let mut slots = vec![0; 10];
    slots[6] = 1;
    slots[9] = 2;
    let record = feature(100, &slots);
    let boolean = |value| PmDcFeaturePropertyKind::Boolean {
        name: String::new(),
        name_value: 0,
        value,
    };
    let properties = [property(1, &boolean(true)), property(2, &boolean(false))];
    let operation = operation::Operation::Chamfer {
        edges: edges(SELECTION),
        size: operands::ChamferSize::Distance(positive(1.0)),
        flip: false,
    };
    let mut fixture = part(&operation);
    fixture.node.record = record.id();
    let operations = BTreeMap::from([(record.id(), operation)]);
    let reads = super::super::Reads {
        nodes: Nodes {
            nodes: std::slice::from_ref(&fixture.node),
            operations: &operations,
        },
        ..super::super::Reads::EMPTY
    };
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
    super::super::project_history(&ctx, &mut fixture.ir, reads, false, &mut Vec::new())
        .expect("history");
    project(
        &ctx,
        &mut fixture.ir,
        Records {
            features: &[record],
            patterns: &[],
            properties: &properties,
        },
        &[],
        reads,
        &mut Vec::new(),
    )
    .expect("operation");
    let FeatureOperation::Chamfer(chamfer) = &fixture.ir.design.features[0].definition.operation
    else {
        panic!("chamfer")
    };
    assert_eq!(
        chamfer.native_options.get("inventor:property_6_boolean"),
        Some(&NativeOption::Bool(Dimension::Literal(true)))
    );
    assert_eq!(
        chamfer.native_options.get("inventor:property_9_boolean"),
        Some(&NativeOption::Bool(Dimension::Literal(false)))
    );
}

#[test]
fn spotface_form_is_retained_when_the_hole_record_states_it() {
    use crate::feature::{PmDcFeatureEnumFamily, PmDcFeaturePropertyKind};
    use crate::test_support::sheet_metal::{feature, property};
    use cadmpeg_ir::design::options::NativeOption;
    let record = feature(100, &[1]);
    let spotface = property(
        1,
        &PmDcFeaturePropertyKind::Enumeration {
            family: PmDcFeatureEnumFamily::Hole,
            type_value: 0,
            value: 3,
        },
    );
    let options = crate::feature::source_options::controls(&hole_record(), &record, |ordinal| {
        (ordinal == spotface.identity.record_ordinal).then_some(&spotface)
    });
    assert_eq!(
        options.get("inventor:hole_form"),
        Some(&NativeOption::Text(Dimension::Literal(
            cadmpeg_core::nonblank_literal!("spotface")
        )))
    );
}

#[test]
fn symmetric_revolve_uses_the_stored_total_angle() {
    let result = admit(&operation::Operation::Revolve {
        profile: native_profile(PROFILE_NAME),
        origin: point(0.0, 0.0, 0.0),
        direction: direction(1.0, 0.0, 0.0),
        angle: cadmpeg_ir::scalar::PositiveAngle::new(1.2).expect("angle"),
        symmetric: true,
        op: operation::BodyBoolean::NewBody,
        unread_control: false,
    });
    let FeatureOperation::Revolve(value) = result else {
        panic!("revolve");
    };
    assert_eq!(
        value.span,
        Some(Span::Symmetric {
            amount: Some(Dimension::Literal(
                cadmpeg_ir::scalar::Angle::new(1.2).expect("angle")
            )),
            measure: Some(SymmetricMeasure::Total),
            limit: None,
        })
    );
}

#[test]
fn extrude_states_profile_normal_sense() {
    for reversed in [false, true] {
        let mut recorded = extrude_record();
        let operation::Operation::Extrude { profile_normal, .. } = &mut recorded else {
            panic!("extrude");
        };
        *profile_normal = Some(reversed);
        let FeatureOperation::Extrude(value) = admit(&recorded) else {
            panic!("extrude");
        };
        assert_eq!(
            value.direction,
            Some(
                cadmpeg_ir::design::ops::swept::ExtrudeDirection::ProfileNormal {
                    reversed: Some(Dimension::Literal(reversed)),
                }
            )
        );
    }
}
