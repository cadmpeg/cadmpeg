// SPDX-License-Identifier: Apache-2.0
//! The feature-vocabulary rules on variations of the design fixture: the
//! fixture's extrude takes each operation in turn.

use cadmpeg_ir::test_support::unsolved_construction;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::text::NonBlankString;

use cadmpeg_ir::test_support::design::id;

use super::super::fixture::{
    assert_finding, assert_no_design_finding, assert_no_finding, assert_warning, design_findings,
};
use cadmpeg_ir::design::configuration::FeatureStateOverride;
use cadmpeg_ir::design::construction::{Construction, FrameAxis, PostStep};
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::ids::{SketchConstraintId, SketchEntityId, SketchId};
use cadmpeg_ir::design::names::{InstanceIndex, NameKind, TopoName};
use cadmpeg_ir::design::ops::assembly::{
    AssemblyContext, ComponentInstance, ComponentPattern, ContextEffect, MirrorComponents,
    MirrorResult, Place, PlaceSet, PlacementBase,
};
use cadmpeg_ir::design::ops::body::{
    Combine, DeleteBodies, InstanceChange, InstanceOverride, Kept, NewComponent, Pattern,
    PatternInstances, PatternSeeds, PieceForm, ScaleFactors, Split, SplitMethod, SplitMode,
    SplitTool, TransformBodies, TransformMode, TransformStep, Transformation,
};
use cadmpeg_ir::design::ops::datum::{Datum, DatumElement};
use cadmpeg_ir::design::ops::dressup::{
    BlendControls, Bore, Draft, DraftAngle, DraftSet, Fillet, FilletSection, FilletSet, FilletSize,
    Hole, HoleHead, HolePositions, HoleShape, StageHole, StandardSize, ThreadSpec, Transition,
    TransitionKind,
};
use cadmpeg_ir::design::ops::shared::{
    AxisLimits, Bounds, CompositeStage, Joint, JointConnector, JointKind, JointMotion, JointOffset,
    Limit, LinearLayout, LinearRun, PatternLayout, PatternRun, RunSides, Spacing, Span,
};
use cadmpeg_ir::design::ops::sheet_metal::{
    BendAllowance, BendSpec, Flange, FlangeWidth, KFactorRow, KFactorTable, SheetMetal,
    SheetMetalKind, SheetMetalRule,
};
use cadmpeg_ir::design::ops::sketch::{
    DefiningRole, EntityDefinition, EntityRole, Operand, Planar, PlanarCurve, Sketch,
    SketchConstraint, SketchEntity, SketchPlane, SketchRelation, SketchSolve,
};
use cadmpeg_ir::design::ops::surface::{Knit, MeshFeature, MeshKind};
use cadmpeg_ir::design::ops::swept::{
    Extrude, ExtrudeDraft, HelicalSection, HelicalSweep, Helix, HelixShape, HelixStart, HoleDraft,
    Loft, PathExtent, Primitive, PrimitiveShape, SpineLimits, Sweep, SweepControls, SweepSection,
};
use cadmpeg_ir::design::options::{
    BodyForm, Boolean, BooleanOp, NativeOption, SheetOutput, SolidOutput, Targets,
};
use cadmpeg_ir::design::parameter::DesignParameter;
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::selection::{
    Anchor, MemberOrder, Members, OccurrencePath, PathStep, PickContext, PickTarget, Picked, Picks,
    Propagation, RuleTerm, Selection, SelectionRule, SetSelection, StepRef, Unordered,
};
use cadmpeg_ir::design::units::ValueKind;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::products::{ExternalDocument, Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::scalar::{Angle, Fraction, Length, NonZeroReal, PositiveLength};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::{FinitePoint2, UnitVector3};

fn feature(key: &str) -> FeatureId {
    cadmpeg_ir::test_support::design::feature(key)
}

fn pick(target: PickTarget) -> Picked {
    Picked::new(target)
}

fn named<O: MemberOrder>(picks: Vec<Picked>) -> Selection<O> {
    Selection {
        at: Anchor::Input,
        picks: Picks::Named(Members::new(picks).unwrap()),
        native: None,
    }
}

fn unread<O: MemberOrder>() -> Selection<O> {
    Selection {
        at: Anchor::Input,
        picks: Picks::Unread,
        native: None,
    }
}

fn entity(kind: NameKind, index: u32) -> Picked {
    pick(PickTarget::Entity(TopoName::Generated {
        kind,
        feature: feature("base"),
        role: None,
        generator: None,
        index: Some(index),
    }))
}

fn sketch_id(key: &str) -> SketchId {
    id("sketch", key)
}

fn sketch_pick() -> Picked {
    pick(PickTarget::Sketch(sketch_id("profile")))
}

fn length(value: f64) -> Length {
    Length::new(value).unwrap()
}

fn positive(value: f64) -> PositiveLength {
    PositiveLength::new(value).unwrap()
}

fn solid() -> SolidOutput {
    SolidOutput {
        body: None,
        boolean: None,
    }
}

fn with(operation: FeatureOperation) -> CadIr {
    let mut ir = cadmpeg_ir::test_support::design::document();
    ir.design.features[0].definition.operation = operation;
    ir
}

fn extrude() -> Extrude {
    Extrude {
        profile: named(vec![sketch_pick()]),
        loops: None,
        direction: None,
        origin: None,
        span: None,
        draft: None,
        fit: None,
        outside: None,
        sheet_cut: None,
        output: solid(),
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }
}

fn profile_sketch() -> Sketch {
    Sketch {
        loops: Vec::new(),
        id: sketch_id("profile"),
        owner: feature("extrude"),
        name: None,
        plane: SketchPlane::Block,
        origin: None,
        solve: SketchSolve {
            state: None,
            status: EvaluationStatus::Current,
        },
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
        native_ref: None,
    }
}

fn extruding(change: impl FnOnce(&mut Extrude)) -> CadIr {
    let mut operation = extrude();
    change(&mut operation);
    let picks_sketch = matches!(
        &operation.profile.picks,
        Picks::Named(picks) if picks.as_slice().contains(&sketch_pick())
    );
    let mut ir = with(FeatureOperation::Extrude(Box::new(operation)));
    if picks_sketch {
        let mut sketch =
            cadmpeg_ir::test_support::design::unresolved("sketch", OperationFamily::Sketch);
        sketch.definition.operation = FeatureOperation::Sketch(sketch_id("profile"));
        ir.design.features.push(sketch);
        if let Container::Ordered { members, .. } = &mut ir.design.containers[0] {
            members.insert(0, Member::Feature(feature("sketch")));
        }
        ir.design.sketches.push(Sketch {
            owner: feature("sketch"),
            ..profile_sketch()
        });
    }
    ir
}

#[test]
fn a_profile_holds_a_pick_of_what_profiles_are_made_of() {
    assert_finding(
        &extruding(|e| e.profile = named(Vec::new())),
        "design.holds-no-pick-profile-holds-least",
    );
    assert_finding(
        &extruding(|e| e.profile = named(vec![entity(NameKind::Vertex, 1)])),
        "design.picks-no-profile-made",
    );
    assert_no_design_finding(&extruding(|e| {
        e.profile = named(vec![entity(NameKind::Face, 1), entity(NameKind::Edge, 2)]);
    }));
}

#[test]
fn a_merged_name_has_a_kind_only_where_its_members_share_one() {
    let merged = |kinds: [NameKind; 2]| {
        let from = kinds
            .into_iter()
            .zip(1..)
            .map(|(kind, index)| match entity(kind, index).target {
                PickTarget::Entity(name) => name,
                _ => panic!("unexpected branch"),
            })
            .collect();
        pick(PickTarget::Entity(TopoName::Merged {
            feature: None,
            from,
        }))
    };
    assert_finding(
        &extruding(|e| e.profile = named(vec![merged([NameKind::Vertex; 2])])),
        "design.picks-no-profile-made",
    );
    assert_no_finding(
        &extruding(|e| e.profile = named(vec![merged([NameKind::Vertex, NameKind::Face])])),
        "design.picks-no-profile-made",
    );
}

#[test]
fn booleans_fit_their_outputs() {
    let apply = |op| Boolean::Apply {
        op,
        targets: Some(Targets::All),
    };
    assert_finding(
        &extruding(|e| e.output.boolean = Some(apply(BooleanOp::Assemble))),
        "design.boolean-op-occurs-only-combine-op",
    );
    assert_finding(
        &extruding(|e| {
            e.output.body = Some(BodyForm::Solid);
            e.output.boolean = Some(apply(BooleanOp::Sew));
        }),
        "design.sew-occurs-only-output-result-sheet",
    );
    assert_no_design_finding(&extruding(|e| {
        e.output.body = Some(BodyForm::Sheet);
        e.output.boolean = Some(apply(BooleanOp::Sew));
    }));
    assert_finding(
        &extruding(|e| {
            e.output.boolean = Some(Boolean::Apply {
                op: BooleanOp::Join,
                targets: Some(Targets::Selected(named(vec![entity(NameKind::Face, 1)]))),
            });
        }),
        "design.targets-selected-picks-picks-resolve-bodies",
    );
}

#[test]
fn spans_have_distinct_ends_and_nonzero_amounts() {
    assert_finding(
        &extruding(|e| {
            e.span = Some(Span::Between {
                start: Box::new(Limit::AtOrigin),
                end: Box::new(Limit::AtOrigin),
            });
        }),
        "design.span-between-atorigin-both-start-end",
    );
    assert_finding(
        &extruding(|e| {
            e.span = Some(Span::Symmetric {
                amount: Some(Dimension::Literal(length(0.0))),
                measure: None,
                limit: None,
            });
        }),
        "design.bounded-value",
    );
}

#[test]
fn an_extrude_draft_states_an_angle_where_its_span_allows() {
    let draft = |start| ExtrudeDraft {
        end: None,
        start,
        neutral: None,
        holes: None,
    };
    assert_finding(
        &extruding(|e| e.draft = Some(draft(None))),
        "design.extrudedraft-states-neither-end-nor-start",
    );
    let angle = || Dimension::Literal(Angle::new(0.1).unwrap());
    assert_finding(
        &extruding(|e| {
            e.span = Some(Span::Symmetric {
                amount: Some(Dimension::Literal(length(2.0))),
                measure: None,
                limit: None,
            });
            e.draft = Some(draft(Some(angle())));
        }),
        "design.extrudedraft-under-symmetric-span-states-start",
    );
    assert_finding(
        &extruding(|e| {
            e.draft = Some(ExtrudeDraft {
                end: Some(angle()),
                holes: Some(HoleDraft::Angles {
                    end: Some(angle()),
                    start: Some(angle()),
                }),
                ..draft(None)
            });
        }),
        "design.holedraft-angles-states-start-where-extrudedraft",
    );
}

#[test]
fn primitives_have_their_own_placement_and_admitted_literals() {
    let primitive = |shape| {
        FeatureOperation::Primitive(Box::new(Primitive {
            shape,
            placement: None,
            output: solid(),
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
        }))
    };
    let prism = |sides| PrimitiveShape::Prism {
        sides: Some(Dimension::Literal(sides)),
        circumradius: Some(Dimension::Literal(positive(1.0))),
        height: Some(Dimension::Literal(positive(1.0))),
    };
    assert_no_design_finding(&with(primitive(prism(3))));
    assert_finding(&with(primitive(prism(2))), "design.bounded-value");
    let mut placed = with(primitive(prism(4)));
    placed.design.features[0].placement = Some(Box::new(unsolved_construction()));
    assert_finding(
        &placed,
        "design.primitive-feature-states-feature-placement-placement",
    );
    let literal = |value| Dimension::Literal(length(value));
    let wedge = PrimitiveShape::Wedge {
        y: [Some(literal(0.0)), Some(literal(1.0))],
        base: [
            Some(literal(0.0)),
            Some(literal(0.0)),
            Some(literal(0.0)),
            Some(literal(1.0)),
        ],
        top: [
            Some(literal(0.0)),
            Some(literal(0.0)),
            Some(literal(0.0)),
            Some(literal(1.0)),
        ],
    };
    assert_finding(&with(primitive(wedge)), "design.bounded-value");
}

#[test]
fn a_loft_has_two_stations_and_no_lone_cross_section() {
    let loft = Loft {
        start: None,
        sections: Vec::new(),
        end: None,
        cross: Vec::new(),
        spine: None,
        guides: Vec::new(),
        correspondence: None,
        shape: cadmpeg_ir::design::ops::swept::LoftShape {
            style: None,
            max_degree: None,
            rebuild: None,
            ruled: None,
            closed: None,
            relimit: None,
            merge_tangent_faces: None,
            smoothing: None,
            section_law: None,
        },
        output: solid(),
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    };
    assert_finding(
        &with(FeatureOperation::Loft(Box::new(loft))),
        "design.loft-sections-point-ends-needs-least",
    );
}

fn fillet(sets: Vec<FilletSet>, transitions: Vec<Transition>) -> FeatureOperation {
    FeatureOperation::Fillet(Box::new(Fillet {
        sets,
        controls: BlendControls {
            corner_style: None,
            corners: Vec::new(),
            limits: Vec::new(),
            keep: None,
            transitions,
            overflow: None,
            keep_features: None,
            round_corners: None,
        },
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }))
}

fn edge_set(size: Option<FilletSize>) -> FilletSet {
    FilletSet::Edges {
        edges: named(vec![entity(NameKind::Edge, 1)]),
        section: FilletSection {
            size,
            profile: None,
            weight: None,
        },
        spine: None,
        hold: [None, None],
    }
}

#[test]
fn a_fillet_has_sets_and_transitions_that_fit_them() {
    let radius = Some(FilletSize::Radius(Dimension::Literal(positive(1.0))));
    assert_no_design_finding(&with(fillet(vec![edge_set(radius.clone())], Vec::new())));
    assert_finding(
        &with(fillet(Vec::new(), Vec::new())),
        "design.fillet-sets-empty",
    );
    assert_finding(
        &with(fillet(vec![edge_set(Some(FilletSize::Held))], Vec::new())),
        "design.filletsize-held-occurs-set-no-hold",
    );
    let blend = Transition {
        between: BTreeSet::from([0]),
        at: None,
        kind: Some(TransitionKind::Blend),
        native_options: BTreeMap::new(),
    };
    assert_finding(
        &with(fillet(vec![edge_set(radius.clone())], vec![blend])),
        "design.transition-members-names-set-past-sets",
    );
    let sphere = Transition {
        between: BTreeSet::from([0, 1]),
        at: None,
        kind: Some(TransitionKind::CornerSphere {
            radius: None,
            lengths: vec![Some(Dimension::Literal(
                cadmpeg_ir::scalar::NonNegativeLength::new(1.0).unwrap(),
            ))],
        }),
        native_options: BTreeMap::new(),
    };
    assert_finding(
        &with(fillet(
            vec![edge_set(radius.clone()), edge_set(radius)],
            vec![sphere],
        )),
        "design.transition-cornersphere-lengths-states-none-three",
    );
}

#[test]
fn a_draft_anchors_its_two_sided_angles() {
    let slope = || Dimension::Literal(cadmpeg_ir::scalar::SlopeAngle::new(0.1).unwrap());
    let draft = |angle, steps| {
        FeatureOperation::Draft(Box::new(Draft {
            sets: vec![DraftSet {
                faces: Some(named(vec![entity(NameKind::Face, 1)])),
                fixed: None,
                angle: Some(angle),
            }],
            pull: None,
            neutral: None,
            parting: None,
            steps,
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
        }))
    };
    let two = DraftAngle::Two {
        first: Some(slope()),
        second: Some(slope()),
    };
    assert_finding(
        &with(draft(two, None)),
        "design.two-symmetric-draft-angle-needs-neutral",
    );
    let steps = Some(cadmpeg_ir::design::ops::dressup::StepFaces::Tapered);
    assert_finding(
        &with(draft(DraftAngle::One(slope()), steps)),
        "design.draft-steps-occurs-only-parting",
    );
    assert_warning(
        &with(draft(DraftAngle::One(slope()), None)),
        "design.draft-states-none-neutral-parting-set",
    );
}

fn hole(head: Option<HoleHead>, series: bool) -> FeatureOperation {
    FeatureOperation::Hole(Box::new(Hole {
        positions: HolePositions::Points {
            points: named(vec![entity(NameKind::Vertex, 1)]),
            centers: None,
        },
        start: None,
        direction: None,
        shape: HoleShape::Bore(Bore {
            diameter: Some(Dimension::Literal(positive(5.0))),
            head,
            taper: None,
            bottom: None,
            near_chamfer: None,
            neck_chamfer: None,
            far_chamfer: None,
        }),
        extent: None,
        standard: None,
        thread: Some(ThreadSpec {
            standard: None,
            major_diameter: Some(Dimension::Literal(positive(6.0))),
            minor_diameter: Some(Dimension::Literal(positive(5.5))),
            pitch_diameter: None,
            pitch: None,
            hand: None,
            length: None,
            modeled: None,
        }),
        targets: Some(Targets::All),
        series: if series {
            vec![cadmpeg_ir::design::ops::dressup::SeriesStage {
                parts: named(Vec::new()),
                hole: cadmpeg_ir::design::ops::dressup::StageHole::PartFeature(feature("fillet")),
            }]
        } else {
            Vec::new()
        },
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }))
}

#[test]
fn a_hole_has_a_wider_head_and_a_series_only_in_an_assembly_feature() {
    assert_no_design_finding(&with(hole(None, false)));
    let narrow = HoleHead::Counterbore {
        diameter: Some(Dimension::Literal(positive(4.0))),
        depth: None,
    };
    assert_finding(&with(hole(Some(narrow), false)), "design.bounded-value");
    assert_finding(
        &with(hole(None, true)),
        "design.hole-series-definition-states-no-assembly",
    );
    assert_no_finding(
        &in_assembly(hole(None, true)),
        "design.hole-series-definition-states-no-assembly",
    );
    assert_finding(
        &with(hole(None, true)),
        "design.stagehole-partfeature-names-no-hole-feature",
    );
}

fn linear(sides: Option<RunSides<Length>>, count: u32) -> PatternLayout {
    PatternLayout::Linear(linear_layout(sides, count))
}

fn linear_stage(count: u32) -> CompositeStage {
    CompositeStage::Linear(linear_layout(None, count))
}

fn linear_layout(sides: Option<RunSides<Length>>, count: u32) -> LinearLayout {
    LinearLayout {
        first: LinearRun {
            direction: Construction {
                resolved: Some(UnitVector3::X_AXIS),
                ..unsolved_construction()
            },
            run: PatternRun {
                spacing: Spacing::Pitch {
                    count: Some(Dimension::Literal(count)),
                    pitch: Some(Dimension::Literal(length(1.0))),
                },
                sides,
                seed: None,
                increments: Vec::new(),
            },
        },
        second: None,
        seed_only: None,
    }
}

fn pattern(layout: PatternLayout, overrides: Vec<InstanceOverride>) -> FeatureOperation {
    pattern_of("fillet", layout, overrides)
}

fn pattern_of(
    seed: &str,
    layout: PatternLayout,
    overrides: Vec<InstanceOverride>,
) -> FeatureOperation {
    FeatureOperation::Pattern(Box::new(Pattern {
        seeds: PatternSeeds::Features {
            features: named(vec![pick(PickTarget::FeatureResult(feature(seed)))]),
            method: None,
        },
        layout,
        instances: PatternInstances::Implicit(overrides),
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }))
}

fn skipped(index: Vec<i32>) -> InstanceOverride {
    InstanceOverride {
        index: InstanceIndex(index),
        change: InstanceChange::Skipped,
    }
}

#[test]
fn a_pattern_layout_and_its_indices_fit_its_runs() {
    let mut ir = cadmpeg_ir::test_support::design::document();
    ir.design.features[1].definition.operation =
        pattern_of("extrude", linear(None, 3), vec![skipped(vec![1])]);
    assert_no_design_finding(&ir);
    assert_finding(
        &with(pattern(linear(None, 0), Vec::new())),
        "design.bounded-value",
    );
    assert_finding(
        &with(pattern(linear(Some(RunSides::Against), 3), Vec::new())),
        "design.runsides-against-occurs-occurs-only-path",
    );
    assert_finding(
        &with(pattern(linear(None, 3), vec![skipped(vec![0])])),
        "design.instance-index-all-zeros-seed",
    );
    assert_finding(
        &with(pattern(linear(None, 3), vec![skipped(vec![1, 1])])),
        "design.instance-index-other-one-coordinate-per",
    );
    assert_finding(
        &with(pattern(
            PatternLayout::Composite(vec![linear_stage(2)]),
            Vec::new(),
        )),
        "design.composite-layout-fewer-two-stages",
    );
    let follow = PatternLayout::Follow(named(vec![pick(PickTarget::Feature(feature("extrude")))]));
    assert_finding(
        &with(pattern(follow, Vec::new())),
        "design.patternlayout-follow-reaches-pattern-itself",
    );
}

fn combine(
    target: Option<Selection<cadmpeg_ir::design::selection::Unordered>>,
    op: BooleanOp,
) -> Combine {
    Combine {
        target,
        tools: named(vec![entity(NameKind::Body, 2)]),
        op: Some(op),
        tools_after: None,
        new_component: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }
}

#[test]
fn a_combine_has_tools_apart_from_its_target() {
    let target = || Some(named(vec![entity(NameKind::Body, 1)]));
    let op = |combine| FeatureOperation::Combine(Box::new(combine));
    assert_no_design_finding(&with(op(combine(target(), BooleanOp::Cut))));
    assert_finding(
        &with(op(combine(None, BooleanOp::Cut))),
        "design.combine-target-none-op-other-join",
    );
    assert_finding(
        &with(op(combine(target(), BooleanOp::Sew))),
        "design.combine-op-sew-join-cut-intersect",
    );
    assert_finding(
        &with(op(combine(target(), BooleanOp::Compound))),
        "design.compound-combine-states-target",
    );
    let shared = Some(named(vec![entity(NameKind::Body, 2)]));
    assert_finding(
        &with(op(combine(shared, BooleanOp::Cut))),
        "design.pick-both-combine-target-combine-tools",
    );
}

#[test]
fn a_transformation_has_steps_and_counts_of_one_or_more() {
    let transform = |steps, mode| {
        FeatureOperation::TransformBodies(Box::new(TransformBodies {
            bodies: named(vec![entity(NameKind::Body, 1)]),
            transformation: Transformation {
                steps,
                resolved: None,
            },
            mode,
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
        }))
    };
    assert_finding(
        &with(transform(Vec::new(), None)),
        "design.transformation-steps-empty",
    );
    let step = TransformStep::Fixed(Transform::identity());
    let copy = TransformMode::Copy {
        count: Some(Dimension::Literal(0)),
        divisions: None,
    };
    assert_finding(
        &with(transform(vec![step], Some(copy))),
        "design.bounded-value",
    );
}

#[test]
fn a_knit_joins_two_elements_and_heals_with_a_tolerance() {
    let knit = |elements, healing| {
        FeatureOperation::Knit(Box::new(Knit {
            elements,
            tolerance: None,
            simplify: None,
            healing,
            federation: None,
            output: SheetOutput {
                solid: None,
                boolean: None,
            },
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
        }))
    };
    assert_finding(
        &with(knit(named(vec![entity(NameKind::Face, 1)]), None)),
        "design.knit-elements-holds-fewer-two-picks",
    );
    let healing = cadmpeg_ir::design::ops::surface::Healing {
        objective: None,
        tangency: None,
        tangency_objective: None,
        frozen: None,
    };
    assert_finding(
        &with(knit(unread(), Some(healing))),
        "design.knit-healing-occurs-without-tolerance",
    );
}

#[test]
fn a_mesh_combine_and_section_name_what_they_use() {
    let mesh = |kind| {
        FeatureOperation::Mesh(Box::new(MeshFeature {
            source: named(vec![entity(NameKind::Body, 1)]),
            kind,
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
        }))
    };
    assert_finding(
        &with(mesh(MeshKind::Combine {
            tools: named(Vec::new()),
            op: Some(BooleanOp::Assemble),
        })),
        "design.meshkind-combine-op-other-join-cut",
    );
    assert_finding(
        &with(mesh(MeshKind::Section {
            sketch: sketch_id("absent"),
        })),
        "design.meshkind-section-names-sketch-no-sketch",
    );
}

fn bend() -> BendSpec {
    BendSpec {
        radius: None,
        radius_side: None,
        relief: None,
    }
}

fn sheet(kind: SheetMetalKind) -> FeatureOperation {
    FeatureOperation::SheetMetal(Box::new(SheetMetal {
        kind,
        allowance: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }))
}

fn rule(key: &str, ratios: &[f64]) -> SheetMetalRule {
    SheetMetalRule {
        id: id("sheet-metal-rule", key),
        scope: id("definition", "part"),
        name: None,
        thickness: None,
        bend: bend(),
        allowance: Some(BendAllowance::KFactorTable(KFactorTable {
            rows: ratios
                .iter()
                .map(|&ratio| KFactorRow {
                    ratio: cadmpeg_ir::scalar::NonNegativeReal::new(ratio).unwrap(),
                    k_factor: Dimension::Literal(cadmpeg_ir::scalar::FiniteReal::new(0.4).unwrap()),
                })
                .collect(),
            lookup: None,
        })),
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
        native_ref: None,
    }
}

#[test]
fn sheet_metal_rules_are_unique_ordered_and_in_scope() {
    let apply = |key| {
        sheet(SheetMetalKind::ApplyRule {
            rule: id("sheet-metal-rule", key),
            bodies: None,
        })
    };
    let mut ir = with(apply("gauge"));
    ir.design.sheet_metal_rules.push(rule("gauge", &[0.5, 1.0]));
    assert_no_design_finding(&ir);
    ir.design.sheet_metal_rules.push(rule("gauge", &[1.0, 0.5]));
    assert_finding(&ir, "design.sheet-metal-rule-id-repeats");
    assert_finding(&ir, "design.kfactortable-empty-ratios-do-not-increase");
    let ir = with(apply("absent"));
    assert_finding(&ir, "design.sheet-metal-rule-no-rule-feature");
}

#[test]
fn a_flange_states_one_width_per_edge() {
    let flange = Flange {
        edges: named(vec![entity(NameKind::Edge, 1), entity(NameKind::Edge, 2)]),
        height: None,
        angle: None,
        width: Some(FlangeWidth::CenteredPerEdge(vec![Some(
            Dimension::Literal(positive(1.0)),
        )])),
        bend: bend(),
        rule: None,
        height_datum: None,
        position: None,
        corner: None,
        outline: None,
    };
    assert_finding(
        &with(sheet(SheetMetalKind::Flange(flange))),
        "design.flangewidth-centeredperedge-widths-edges",
    );
}

fn add_occurrence(ir: &mut CadIr, key: &str, prototype: &str, owner: &str) {
    let occurrence: OccurrenceId = id("occurrence", key);
    ir.model.occurrences.push(Occurrence::new(
        occurrence.clone(),
        id("definition", prototype),
        None,
    ));
    let owner = format!("test:design:definition#{owner}");
    ir.model
        .product_definitions
        .iter_mut()
        .find(|definition| definition.id.as_str() == owner)
        .unwrap()
        .occurrences
        .push(occurrence);
}

fn own_occurrences(ir: &mut CadIr, keys: &[&str]) {
    for key in keys {
        add_occurrence(ir, key, "part", "part");
    }
}

#[test]
fn a_place_set_lists_two_distinct_occurrences() {
    let set = |keys: &[&str]| {
        FeatureOperation::PlaceSet(Box::new(PlaceSet {
            occurrences: keys.iter().map(|key| id("occurrence", key)).collect(),
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
        }))
    };
    let mut ir = with(set(&["a", "a"]));
    own_occurrences(&mut ir, &["a"]);
    assert_finding(&ir, "design.placeset-lists-occurrence-twice-fewer");
    assert_finding(
        &with(set(&["absent", "b"])),
        "design.names-no-occurrence-model",
    );
}

#[test]
fn a_place_states_its_base_with_its_placement() {
    let place = Place {
        occurrence: id("occurrence", "a"),
        placement: Some(unsolved_construction()),
        scale: None,
        base: None,
        constraints: Vec::new(),
        packaged: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    };
    let mut ir = with(FeatureOperation::Place(Box::new(place)));
    own_occurrences(&mut ir, &["a"]);
    assert_finding(&ir, "design.place-base-present-where-placement-not");
}

/// §10: a `Place.scale` occurs only with a `placement`, and a `PerAxis` one
/// states no `frame`.
#[test]
fn a_place_scale_occurs_with_a_placement_and_in_the_placed_axes() {
    let factors =
        [2.0, 1.0, 1.0].map(|factor| Some(Dimension::Literal(NonZeroReal::new(factor).unwrap())));
    let place = |placement: bool, frame: bool| {
        let placement = placement.then(unsolved_construction);
        let mut ir = with(FeatureOperation::Place(Box::new(Place {
            occurrence: id("occurrence", "a"),
            base: placement.as_ref().map(|_| PlacementBase::Parent),
            placement,
            scale: Some(ScaleFactors::PerAxis {
                factors: factors.clone(),
                frame: frame.then(|| Box::new(unsolved_construction())),
            }),
            constraints: Vec::new(),
            packaged: None,
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
        })));
        own_occurrences(&mut ir, &["a"]);
        ir
    };
    assert_no_finding(
        &place(true, false),
        "design.place-scale-present-where-placement-not",
    );
    assert_no_finding(
        &place(true, false),
        "design.peraxis-place-scale-states-frame",
    );
    assert_finding(
        &place(false, false),
        "design.place-scale-present-where-placement-not",
    );
    assert_finding(
        &place(true, true),
        "design.peraxis-place-scale-states-frame",
    );
}

fn joint(kind: JointKind) -> FeatureOperation {
    let frame = || JointConnector::Frame(unsolved_construction());
    FeatureOperation::Joint(Box::new(Joint {
        connectors: [frame(), frame()],
        kind,
        alignment: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }))
}

fn motion(motion: JointMotion, limits: Vec<AxisLimits>) -> JointKind {
    JointKind::Motion {
        motion,
        axes: None,
        offset: JointOffset {
            x: None,
            y: None,
            z: None,
            angle: None,
        },
        limits,
        drives: Vec::new(),
    }
}

#[test]
fn a_motion_joint_limits_the_freedoms_it_leaves() {
    let pin_slot = JointMotion::PinSlot {
        axis: FrameAxis::Z,
        slide: FrameAxis::Z,
    };
    assert_finding(
        &with(joint(motion(pin_slot, Vec::new()))),
        "design.pinslot-slide-axis",
    );
    let slide = |axis| AxisLimits::Translation {
        axis,
        limits: Some(Bounds {
            min: Some(Dimension::Literal(length(2.0))),
            max: Some(Dimension::Literal(length(1.0))),
        }),
        rest: None,
    };
    let revolute = JointMotion::Revolute { axis: FrameAxis::Z };
    let ir = with(joint(motion(revolute, vec![slide(FrameAxis::Z)])));
    assert_finding(&ir, "design.axislimits-names-degree-freedom-motion-does");
    assert_finding(&ir, "design.bounded-value");
    assert_finding(&ir, "design.connector-no-inputs-no-steps-no");
    assert_finding(
        &with(joint(JointKind::Slot {
            position: None,
            lock_rotation: None,
        })),
        "design.joint-connectors-variant-kind-does-not",
    );
}

#[test]
fn component_instances_hold_one_occurrence_per_seed() {
    let component = || {
        let mut component = pick(PickTarget::Component);
        component.context = Some(PickContext::Occurrence(
            cadmpeg_ir::design::selection::OccurrencePath(Vec::new()),
        ));
        component
    };
    let pattern = ComponentPattern {
        seeds: named(vec![component()]),
        layout: linear(None, 3),
        instances: vec![ComponentInstance {
            index: InstanceIndex(vec![1]),
            occurrences: vec![id("occurrence", "a"), id("occurrence", "b")],
        }],
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    };
    let mut ir = with(FeatureOperation::ComponentPattern(Box::new(pattern)));
    own_occurrences(&mut ir, &["a", "b"]);
    assert_finding(&ir, "design.componentinstance-lists-occurrences-seeds");
    let mirror = MirrorComponents {
        seeds: named(vec![entity(NameKind::Body, 1)]),
        plane: unsolved_construction(),
        results: Vec::new(),
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    };
    let ir = with(FeatureOperation::MirrorComponents(Box::new(mirror)));
    assert_finding(&ir, "design.picks-picks-only-component-targets");
    assert_finding(&ir, "design.mirrorcomponents-results-other-one-result-per");
}

#[test]
fn a_new_component_is_created_once() {
    let mut creating = combine(
        Some(named(vec![entity(NameKind::Body, 1)])),
        BooleanOp::Join,
    );
    creating.new_component = Some(NewComponent {
        occurrence: id("occurrence", "a"),
    });
    let mut ir = with(FeatureOperation::Combine(Box::new(creating)));
    let mirror = MirrorComponents {
        seeds: named(Vec::new()),
        plane: unsolved_construction(),
        results: vec![MirrorResult {
            occurrence: id("occurrence", "a"),
            orientation: None,
        }],
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    };
    ir.design.features[1].definition.operation =
        FeatureOperation::MirrorComponents(Box::new(mirror));
    own_occurrences(&mut ir, &["a"]);
    assert_finding(&ir, "design.occurrence-combine-new-component-creates-named");
}

#[test]
fn a_component_names_another_scope() {
    let mut ir = extruding(|_| {});
    ir.design.features[0].component = Some(id("definition", "part"));
    assert_finding(&ir, "design.feature-component-names-no-definition-scope");
}

#[test]
fn a_component_names_a_definition_its_scope_spans() {
    let names = |key: &str| {
        let mut ir = extruding(|_| {});
        for (key, storage) in [
            ("member", Storage::Embedded),
            ("external", Storage::External(ExternalDocument::default())),
        ] {
            ir.model
                .product_definitions
                .push(ProductDefinition::new(id("definition", key), storage));
            let occurrence: OccurrenceId = id("occurrence", key);
            ir.model.occurrences.push(Occurrence::new(
                occurrence.clone(),
                id("definition", key),
                None,
            ));
            ir.model
                .product_definitions
                .iter_mut()
                .find(|definition| definition.id.as_str() == "test:design:definition#part")
                .unwrap()
                .occurrences
                .push(occurrence);
        }
        ir.design.features[0].component = Some(id("definition", key));
        design_findings(&ir).iter().any(|finding| {
            finding.rule.as_str() == "design.feature-component-names-no-definition-scope"
        })
    };
    assert!(!names("member"));
    assert!(!names("part"));
    assert!(names("external"));
}

fn point(x: f64, y: f64) -> FinitePoint2 {
    FinitePoint2::new(Point2::new(x, y)).unwrap()
}

fn sketch_entity(
    key: &str,
    curve: PlanarCurve,
    roles: Vec<EntityRole<Planar>>,
) -> SketchEntity<Planar> {
    SketchEntity {
        id: id::<SketchEntityId>("sketch-entity", key),
        sketch: sketch_id("profile"),
        definition: EntityDefinition::Free(curve),
        roles,
        construction: None,
        centerline: None,
        native: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
        native_ref: None,
    }
}

fn role(of: &str, role: DefiningRole) -> EntityRole<Planar> {
    EntityRole {
        of: id("sketch-entity", of),
        role,
    }
}

fn constraint(key: &str, relation: SketchRelation<Planar>) -> SketchConstraint<Planar> {
    SketchConstraint {
        id: id::<SketchConstraintId>("sketch-constraint", key),
        sketch: sketch_id("profile"),
        relation,
        name: None,
        active: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
        native_ref: None,
    }
}

fn operand(key: &str) -> Operand<Planar> {
    Operand::Entity(id("sketch-entity", key))
}

fn sketched() -> CadIr {
    let mut ir = with(FeatureOperation::Sketch(sketch_id("profile")));
    ir.design.sketches.push(profile_sketch());
    let line = PlanarCurve::Line {
        start: point(0.0, 0.0),
        end: point(1.0, 0.0),
    };
    ir.design.sketch_entities.extend([
        sketch_entity("line", line, Vec::new()),
        sketch_entity(
            "start",
            PlanarCurve::Point(point(0.0, 0.0)),
            vec![role("line", DefiningRole::Start)],
        ),
        sketch_entity(
            "end",
            PlanarCurve::Point(point(1.0, 0.0)),
            vec![role("line", DefiningRole::End)],
        ),
    ]);
    ir.design.sketch_constraints.push(constraint(
        "horizontal",
        SketchRelation::Horizontal {
            a: operand("line"),
            b: None,
        },
    ));
    ir
}

#[test]
fn roles_fit_their_holders_and_targets() {
    let mut ir = sketched();
    ir.design.sketch_entities[1].roles = vec![role("end", DefiningRole::Center)];
    assert_finding(&ir, "design.center-targets-no-circle-arc-ellipse");
    let mut ir = sketched();
    ir.design.sketch_entities[0].roles = vec![role("end", DefiningRole::Start)];
    assert_finding(&ir, "design.entity-holds-point-role-no-point");
    let mut ir = sketched();
    ir.design.sketch_entities[2].roles = vec![role("line", DefiningRole::Start)];
    assert_finding(&ir, "design.entities-hold-one-role-entity");
}

#[test]
fn relations_take_operands_of_their_sketch_and_kind() {
    let mut ir = sketched();
    ir.design.sketch_constraints.push(constraint(
        "equal",
        SketchRelation::Equal {
            members: vec![operand("line"), operand("start")],
        },
    ));
    assert_finding(&ir, "design.equal-takes-least-two-members-one");
    let mut ir = sketched();
    ir.design.sketch_constraints.push(constraint(
        "vertical",
        SketchRelation::Vertical {
            a: operand("start"),
            b: Some(operand("absent")),
        },
    ));
    assert_finding(&ir, "design.constraint-names-no-entity-sketch");
    let mut ir = sketched();
    ir.design.sketch_constraints[0].sketch = sketch_id("absent");
    assert_finding(&ir, "design.record-names-sketch-no-sketch");
}

#[test]
fn a_bound_sketch_dimension_is_named_by_its_parameter_of_the_owner_scope() {
    let mut ir = sketched();
    let parameter: ParameterId = id("parameter", "width");
    let mut record: DesignParameter = cadmpeg_ir::test_support::design::parameter(
        "width",
        ValueKind::Quantity(cadmpeg_ir::design::units::Quantity::LENGTH),
    );
    record.scope = id("definition", "other");
    ir.design.parameters.push(record);
    let mut distance = constraint(
        "distance",
        SketchRelation::Distance {
            a: operand("start"),
            b: operand("end"),
            along: None,
            doubled: None,
            value: Dimension::Parameter(parameter),
        },
    );
    distance.name = Some("width".to_owned());
    ir.design.sketch_constraints.push(distance);
    assert_finding(
        &ir,
        "design.dimension-constraint-binds-parameter-states-name",
    );
    assert_finding(&ir, "design.dimension-binds-parameter-not-owner-scope");
}

#[test]
fn a_profile_region_has_boundaries_of_curves() {
    let mut ir = sketched();
    let region = cadmpeg_ir::design::selection::SketchRegion {
        outer: vec![cadmpeg_ir::design::selection::BoundaryUse::whole(id(
            "sketch-entity",
            "start",
        ))],
        holes: vec![Vec::new()],
    };
    let mut picking = extrude();
    picking.profile = named(vec![pick(PickTarget::SketchRegion {
        sketch: sketch_id("profile"),
        region,
    })]);
    ir.design.features[1].definition.operation = FeatureOperation::Extrude(Box::new(picking));
    assert_finding(&ir, "design.sketchregion-boundary-use-names-no-non");
    assert_finding(&ir, "design.sketchregion-hole-boundary-empty");
}

fn sweep(extent: PathExtent) -> FeatureOperation {
    FeatureOperation::Sweep(Box::new(Sweep {
        section: SweepSection::Profile(unread()),
        path: unread(),
        controls: SweepControls {
            orientation: None,
            twist: None,
            scaling: None,
        },
        guides: Vec::new(),
        extent: Some(extent),
        placement: None,
        limits: SpineLimits {
            start: None,
            end: None,
        },
        transition: None,
        output: solid(),
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }))
}

#[test]
fn an_unstated_path_extent_fraction_is_not_zero() {
    let unstated = PathExtent {
        along: None,
        against: None,
    };
    assert_no_finding(&with(sweep(unstated)), "design.bounded-value");
    let zero = || Some(Dimension::Literal(Fraction::new(0.0).unwrap()));
    let literal = PathExtent {
        along: zero(),
        against: zero(),
    };
    assert_finding(&with(sweep(literal)), "design.bounded-value");
}

#[test]
fn a_connector_placed_by_a_step_has_no_resolved_value_to_state() {
    let stepped = || {
        JointConnector::Frame(Construction {
            after: vec![PostStep::Translate {
                axis: FrameAxis::Z,
                distance: Dimension::Literal(length(1.0)),
            }],
            ..unsolved_construction()
        })
    };
    let mut operation = joint(JointKind::Coincident { offset: None });
    if let FeatureOperation::Joint(joint) = &mut operation {
        joint.connectors = [stepped(), stepped()];
    }
    assert_no_finding(&with(operation), "design.connector-no-inputs-no-steps-no");
    assert_finding(
        &with(joint(JointKind::Coincident { offset: None })),
        "design.connector-no-inputs-no-steps-no",
    );
}

fn contour_flange(extent: Span<Length>) -> FeatureOperation {
    sheet(SheetMetalKind::ContourFlange {
        profile: unread(),
        edges: None,
        width: None,
        extent: Some(extent),
        thickness: None,
        bend: bend(),
        vertex_bends: Vec::new(),
        rule: None,
    })
}

#[test]
fn a_symmetric_contour_flange_extent_is_admitted() {
    let symmetric = Span::Symmetric {
        amount: Some(Dimension::Literal(length(5.0))),
        measure: None,
        limit: None,
    };
    assert_no_finding(&with(contour_flange(symmetric)), "design.bounded-value");
    let negative = Span::Between {
        start: Box::new(Limit::AtOrigin),
        end: Box::new(Limit::Amount(Dimension::Literal(length(-1.0)))),
    };
    assert_finding(&with(contour_flange(negative)), "design.bounded-value");
    let unread_end = Span::Between {
        start: Box::new(Limit::AtOrigin),
        end: Box::new(Limit::Unread),
    };
    assert_no_finding(&with(contour_flange(unread_end)), "design.bounded-value");
}

fn sketched_with_circle() -> CadIr {
    let mut ir = sketched();
    ir.design.sketch_entities.push(sketch_entity(
        "circle",
        PlanarCurve::Circle {
            center: point(0.0, 0.0),
            radius: positive(1.0),
        },
        Vec::new(),
    ));
    ir
}

fn sketch_entity_pick(key: &str) -> Picked {
    pick(PickTarget::SketchEntity(id("sketch-entity", key)))
}

#[test]
fn a_louver_open_edge_is_a_curve_of_its_profile_sketch() {
    use cadmpeg_ir::design::ops::sheet_metal::StampForm;
    let louver = |edge: &str| {
        sheet(SheetMetalKind::Stamp {
            entry: None,
            form: StampForm::Louver {
                profile: named(vec![sketch_pick()]),
                open_edge: named(vec![sketch_entity_pick(edge)]),
                depth: Some(Dimension::Literal(positive(1.0))),
                flap_angle: Some(Dimension::Literal(
                    cadmpeg_ir::scalar::Angle::new(0.5).unwrap(),
                )),
                wall_angle: Some(Dimension::Literal(
                    cadmpeg_ir::scalar::Angle::new(0.5).unwrap(),
                )),
                rim_radius: None,
            },
            rule: None,
        })
    };
    let open_edge = "design.louver-open-edge-no-curve-profile-sketch";
    let mut ir = sketched();
    ir.design.sketches.push(Sketch {
        id: sketch_id("other"),
        ..profile_sketch()
    });
    ir.design.sketch_entities.push(SketchEntity {
        sketch: sketch_id("other"),
        ..sketch_entity(
            "elsewhere",
            PlanarCurve::Line {
                start: point(0.0, 1.0),
                end: point(1.0, 1.0),
            },
            Vec::new(),
        )
    });
    ir.design.features[1].definition.operation = louver("line");
    assert!(!design_findings(&ir)
        .iter()
        .any(|f| f.rule.as_str() == open_edge));
    ir.design.features[1].definition.operation = louver("start");
    assert_finding(&ir, open_edge);
    ir.design.features[1].definition.operation = louver("elsewhere");
    assert_finding(&ir, open_edge);
}

#[test]
fn a_helix_start_circle_picks_a_circle_or_arc() {
    let helical = |key| {
        FeatureOperation::HelicalSweep(Box::new(HelicalSweep {
            section: HelicalSection::Profile(unread()),
            helix: Helix {
                placement: unsolved_construction(),
                start: Some(HelixStart::Circle(named(vec![sketch_entity_pick(key)]))),
                shape: HelixShape::Helix {
                    law: None,
                    taper: None,
                },
                hand: None,
            },
            output: solid(),
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
        }))
    };
    let mut ir = sketched_with_circle();
    ir.design.features[1].definition.operation = helical("line");
    assert_finding(&ir, "design.helixstart-circle-picks-sketch-entity-curve");
    ir.design.features[1].definition.operation = helical("circle");
    assert_no_finding(&ir, "design.helixstart-circle-selects-other-exactly-one");
    assert_no_finding(&ir, "design.helixstart-circle-picks-not-circle-arc");
    assert_no_finding(&ir, "design.helixstart-circle-picks-sketch-entity-curve");
}

#[test]
fn hole_points_pick_points_or_sketches() {
    let at = |picked| {
        let mut operation = hole(None, false);
        if let FeatureOperation::Hole(hole) = &mut operation {
            hole.thread = None;
            hole.positions = HolePositions::Points {
                points: named(vec![picked]),
                centers: None,
            };
        }
        operation
    };
    let mut ir = sketched_with_circle();
    ir.design.features[1].definition.operation = at(sketch_entity_pick("line"));
    assert_finding(&ir, "design.holepositions-points-picks-sketch-entity-datum");
    ir.design.features[1].definition.operation = at(sketch_entity_pick("start"));
    assert_no_finding(&ir, "design.holepositions-points-centers-present-where-no");
    assert_no_finding(&ir, "design.holepositions-points-picks-not-point-sketch");
    assert_no_finding(&ir, "design.holepositions-points-picks-sketch-entity-datum");
    assert_no_finding(&ir, "design.holepositions-points-and-placed-disagree");
    let mut plane = cadmpeg_ir::test_support::design::unresolved("plane", OperationFamily::Datum);
    plane.definition.operation = FeatureOperation::Datum(Box::new(Datum {
        element: DatumElement::Plane(unsolved_construction()),
        link: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }));
    ir.design.features.push(plane);
    ir.design.features[1].definition.operation = at(pick(PickTarget::Datum {
        feature: feature("plane"),
        part: None,
    }));
    assert_finding(&ir, "design.holepositions-points-picks-sketch-entity-datum");
}

mod assembly_rules;
mod bounds;
mod chain_links;
mod corner_relief;
mod corner_seam;
mod drivers;
mod feature_allowance;
mod forms;
mod generators;
mod hem_span_hole;
mod options;
mod own_sketches;
mod partly_read;
mod pattern_coordinates;
mod reverse_bodies;
mod run_ranges;
mod sketch_blocks;
mod sketch_curves;
mod sketch_loops;
mod sketch_names;
mod spine_limits;
mod split_tools;
mod targets;
mod thin_walls;
mod transitions;

#[test]
fn an_assembly_feature_operation_states_no_body_operand() {
    let cutting = |targets| {
        let mut operation = extrude();
        operation.output.boolean = Some(Boolean::Apply {
            op: BooleanOp::Cut,
            targets,
        });
        FeatureOperation::Extrude(Box::new(operation))
    };
    let bodies = Targets::Selected(named(vec![entity(NameKind::Body, 1)]));
    assert_finding(
        &in_assembly(cutting(Some(bodies))),
        "design.definition-states-assembly-states-body-operand",
    );
    assert_no_finding(
        &in_assembly(cutting(None)),
        "design.definition-states-assembly-states-body-operand",
    );
}

fn in_context(operation: FeatureOperation, participants: SetSelection) -> CadIr {
    let mut ir = with(operation);
    ir.design.features[0].definition.assembly = Some(AssemblyContext {
        participants: BTreeMap::from([(Some(ContextEffect::Instances), participants)]),
    });
    ir
}

fn in_assembly(operation: FeatureOperation) -> CadIr {
    in_context(operation, unread())
}

fn split_by_tools(targets: Option<SetSelection>) -> FeatureOperation {
    FeatureOperation::Split(Box::new(Split {
        mode: SplitMode::ByTools {
            targets,
            tools: SplitTool::Geometry {
                tools: named(vec![entity(NameKind::Face, 2)]),
                extend: None,
            },
            method: None,
            kept: None,
        },
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }))
}

#[test]
fn a_by_tools_split_states_targets_exactly_where_its_definition_states_no_assembly() {
    let targets = || Some(named(vec![entity(NameKind::Body, 1)]));
    let unstated = "design.bytools-targets-none-definition-states-no";
    let stated = "design.definition-states-assembly-states-body-operand";
    assert_no_finding(&with(split_by_tools(targets())), unstated);
    assert_no_finding(&with(split_by_tools(targets())), stated);
    assert_finding(&with(split_by_tools(None)), unstated);
    assert_finding(&in_assembly(split_by_tools(targets())), stated);
    assert_no_finding(&in_assembly(split_by_tools(None)), unstated);
    assert_no_finding(&in_assembly(split_by_tools(None)), stated);
}

fn participant(key: &str) -> Picked {
    let mut component = pick(PickTarget::Component);
    component.context = Some(PickContext::Occurrence(OccurrencePath(vec![PathStep {
        occurrence: StepRef::Occurrence(id("occurrence", key)),
        configuration: None,
    }])));
    component
}

fn affected(seeds: Vec<Picked>, propagation: Option<Propagation>) -> RuleTerm<Unordered> {
    RuleTerm {
        rule: SelectionRule::Affected,
        seeds: Members::new(seeds).unwrap(),
        propagation,
    }
}

fn rule_selection(
    terms: Vec<RuleTerm<Unordered>>,
    excluded: Vec<RuleTerm<Unordered>>,
    resolved: Option<Vec<Picked>>,
) -> SetSelection {
    Selection {
        at: Anchor::Input,
        picks: Picks::Rule {
            terms,
            excluded,
            resolved: resolved.map(|picks| Members::new(picks).unwrap()),
        },
        native: None,
    }
}

fn cut() -> FeatureOperation {
    FeatureOperation::Combine(Box::new(combine(None, BooleanOp::Cut)))
}

fn with_participants(entries: Vec<(Option<ContextEffect>, SetSelection)>) -> CadIr {
    let mut ir = with(cut());
    ir.design.features[0].definition.assembly = Some(AssemblyContext {
        participants: entries.into_iter().collect(),
    });
    ir
}

#[test]
fn every_assembly_participant_pick_carries_an_occurrence_context() {
    let message = "design.assembly-participant-pick-carries-no-occurrence";
    assert_finding(
        &in_context(cut(), named(vec![pick(PickTarget::Component)])),
        message,
    );
    let cached = rule_selection(
        vec![affected(Vec::new(), None)],
        Vec::new(),
        Some(vec![pick(PickTarget::Component)]),
    );
    assert_finding(&in_context(cut(), cached), message);
    assert_no_finding(&in_context(cut(), named(vec![participant("a")])), message);
}

#[test]
fn an_assembly_context_lists_each_participant_once_in_one_state() {
    let instances = || Some(ContextEffect::Instances);
    let definitions = || Some(ContextEffect::Definitions);
    let twice = "design.pick-two-selections-assembly-context";
    assert_finding(
        &with_participants(vec![(instances(), named(Vec::new()))]),
        "design.assembly-participant-selection-named-no-pick",
    );
    assert_finding(
        &with_participants(vec![
            (instances(), unread()),
            (definitions(), named(vec![participant("a")])),
        ]),
        "design.assembly-participant-selection-unread-picks-not",
    );
    assert_no_finding(
        &with_participants(vec![(instances(), unread())]),
        "design.assembly-participant-selection-unread-picks-not",
    );
    assert_finding(
        &with_participants(vec![
            (instances(), named(vec![participant("a")])),
            (
                definitions(),
                named(vec![participant("a"), participant("b")]),
            ),
        ]),
        twice,
    );
    let cached = rule_selection(
        vec![affected(Vec::new(), None)],
        Vec::new(),
        Some(vec![participant("a")]),
    );
    assert_finding(
        &with_participants(vec![
            (instances(), cached),
            (definitions(), named(vec![participant("a")])),
        ]),
        twice,
    );
    let mut current = named(vec![participant("b")]);
    current.at = Anchor::Current;
    assert_finding(
        &with_participants(vec![
            (instances(), named(vec![participant("a")])),
            (definitions(), current),
        ]),
        "design.selections-assembly-context-state-more-one",
    );
    let distinct = with_participants(vec![
        (instances(), named(vec![participant("a")])),
        (definitions(), named(vec![participant("b")])),
    ]);
    for rule in [
        "design.pick-two-selections-assembly-context",
        "design.selections-assembly-context-state-more-one",
        "design.assembly-participant-pick-carries-no-occurrence",
    ] {
        assert_no_finding(&distinct, rule);
    }
}

#[test]
fn an_affected_term_is_a_seedless_unpropagated_term_of_one_participant_selection() {
    let instances = || Some(ContextEffect::Instances);
    let only = |term| rule_selection(vec![term], Vec::new(), None);
    let bare = with_participants(vec![(instances(), only(affected(Vec::new(), None)))]);
    assert_no_finding(&bare, "design.affected-rule-term-seeds");
    assert_no_finding(&bare, "design.affected-rule-term-states-propagation");
    assert_no_finding(&bare, "design.affected-rule-term-among-excluded-terms");
    assert_no_finding(&bare, "design.affected-rule-term-outside-assembly-context");
    assert_no_finding(&bare, "design.more-one-selection-assembly-context-holds");
    assert_finding(
        &with_participants(vec![(
            instances(),
            only(affected(vec![participant("a")], None)),
        )]),
        "design.affected-rule-term-seeds",
    );
    assert_finding(
        &with_participants(vec![(
            instances(),
            only(affected(Vec::new(), Some(Propagation::Off))),
        )]),
        "design.affected-rule-term-states-propagation",
    );
    assert_finding(
        &with_participants(vec![
            (instances(), only(affected(Vec::new(), None))),
            (
                Some(ContextEffect::Definitions),
                only(affected(Vec::new(), None)),
            ),
        ]),
        "design.more-one-selection-assembly-context-holds",
    );
    let explicit = RuleTerm {
        rule: SelectionRule::Explicit,
        seeds: Members::new(vec![participant("a")]).unwrap(),
        propagation: None,
    };
    assert_finding(
        &with_participants(vec![(
            instances(),
            rule_selection(vec![explicit], vec![affected(Vec::new(), None)], None),
        )]),
        "design.affected-rule-term-among-excluded-terms",
    );
    assert_finding(
        &with(split_by_tools(Some(only(affected(Vec::new(), None))))),
        "design.affected-rule-term-outside-assembly-context",
    );
}

#[test]
fn an_assembly_combine_states_no_target() {
    let op = |combine| FeatureOperation::Combine(Box::new(combine));
    assert_no_design_finding(&in_assembly(op(combine(None, BooleanOp::Cut))));
    let target = Some(named(vec![entity(NameKind::Body, 1)]));
    assert_finding(
        &in_assembly(op(combine(target, BooleanOp::Cut))),
        "design.definition-states-assembly-states-body-operand",
    );
}

#[test]
fn an_assembly_feature_makes_no_new_body() {
    let mut operation = extrude();
    operation.output.boolean = Some(Boolean::NewBody);
    assert_finding(
        &in_assembly(FeatureOperation::Extrude(Box::new(operation))),
        "design.definition-states-assembly-boolean-newbody",
    );
}

#[test]
fn an_assembly_feature_runs_no_operation_that_states_its_bodies() {
    let excluded = "design.definition-states-assembly-operation-assembly-feature";
    let place_set = FeatureOperation::PlaceSet(Box::new(PlaceSet {
        occurrences: Vec::new(),
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }));
    assert_finding(&in_assembly(place_set), excluded);
    let delete = FeatureOperation::DeleteBodies(Box::new(DeleteBodies {
        bodies: named(vec![entity(NameKind::Body, 1)]),
        retain: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }));
    assert_finding(&in_assembly(delete), excluded);
    let mutual = FeatureOperation::Split(Box::new(Split {
        mode: SplitMode::Mutual {
            elements: named(vec![entity(NameKind::Body, 1), entity(NameKind::Body, 2)]),
            kept: None,
        },
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }));
    assert_finding(&in_assembly(mutual), excluded);
    let knit = FeatureOperation::unresolved(OperationFamily::Knit);
    assert_finding(&in_assembly(knit), excluded);
    let split = FeatureOperation::unresolved(OperationFamily::Split);
    assert_no_finding(&in_assembly(split), excluded);
}

/// §10: a `ByTools` split whose tool is `Silhouette` has `method: None`, and
/// its `kept`, where stated, is `All` or `Native`.
#[test]
fn a_silhouette_split_states_no_method_and_keeps_all_or_native() {
    let silhouette = |method, kept| {
        FeatureOperation::Split(Box::new(Split {
            mode: SplitMode::ByTools {
                targets: Some(named(vec![entity(NameKind::Body, 1)])),
                tools: SplitTool::Silhouette(Box::new(Construction {
                    resolved: Some(UnitVector3::Z_AXIS),
                    ..unsolved_construction()
                })),
                method,
                kept,
            },
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
        }))
    };
    let all = || {
        Some(Kept::All {
            form: Some(PieceForm::Faces),
        })
    };
    let native = Some(Kept::Native(
        NonBlankString::new("f3d:silhouette_split_solid_body").unwrap(),
    ));
    for kept in [all(), native, None] {
        assert_no_finding(
            &with(silhouette(None, kept.clone())),
            "design.silhouette-split-states-method",
        );
        assert_no_finding(
            &with(silhouette(None, kept)),
            "design.silhouette-split-keeps-side-pieces-keeps",
        );
    }
    assert_finding(
        &with(silhouette(Some(SplitMethod::Intersect), all())),
        "design.silhouette-split-states-method",
    );
    let side = Some(Kept::Side {
        side: Dimension::Literal(true),
    });
    assert_finding(
        &with(silhouette(None, side)),
        "design.silhouette-split-keeps-side-pieces-keeps",
    );
}

#[test]
fn a_tapped_series_stage_states_no_standard() {
    let mut operation = hole(None, true);
    if let FeatureOperation::Hole(hole) = &mut operation {
        let FeatureOperation::Hole(tapped) = self::hole(None, false) else {
            panic!("unexpected branch");
        };
        hole.series[0].hole = StageHole::Stated {
            shape: Box::new(tapped.shape),
            extent: None,
            standard: Some(StandardSize {
                standard: NonBlankString::new("ISO").unwrap(),
                kind: None,
                size: None,
                class: None,
            }),
            thread: tapped.thread.map(Box::new),
        };
    }
    assert_finding(
        &with(operation),
        "design.tapped-series-stage-states-stagehole-stated",
    );
}
