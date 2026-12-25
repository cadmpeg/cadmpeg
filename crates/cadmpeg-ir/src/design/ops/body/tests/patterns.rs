// SPDX-License-Identifier: Apache-2.0
//! Patterns, their layouts, runs, spacing, and instances.

use cadmpeg_core::decode::ResourceLimits;
use std::collections::BTreeMap;

use super::{faces, options, ordered, settings};
use crate::design::construction::ScalarDimension;
use crate::design::expr::{Expression, ExpressionDialect, ExpressionToken, Neutral, Node};
use crate::design::ids::ParameterId;
use crate::design::names::InstanceIndex;
use crate::design::names::NameKind;
use crate::design::ops::body::{
    AdjustAgainst, InstanceChange, InstanceOverride, Pattern, PatternInstances, PatternMember,
    PatternMethod, PatternSeeds,
};
use crate::design::ops::shared::tests::fixtures::{
    angle, bound as parameter, id, length, lit as literal, text, unread,
};
use crate::design::ops::shared::tests::fixtures::{
    angle_fills, angle_sides, angle_spacings, length_fills, length_sides,
};
use crate::design::ops::shared::tests::generated::instance_orientations;
use crate::design::ops::shared::tests::generated::{
    axis_construction, direction_construction, plane_construction, point_construction,
};
use crate::design::ops::shared::{
    ChainLayout, ChainLink, ChainLinks, CircularLayout, CompositeStage, DimensionRun,
    DimensionTable, Increment, InstanceOrientation, LinearLayout, LinearRun, Locus, MirrorLayout,
    PathReference, PatternLayout, PatternRun, RunSides, ScaleLayout, Spacing, TableRow, UpToFill,
};
use crate::design::options::SymmetricMeasure;
use crate::design::read;
use crate::design::tests::arm_failures;
use crate::scalar::{Angle, Length, PositiveReal};
use crate::test_support::round_trip::{refuses, to_value, Report};

fn increments() -> Vec<Increment> {
    vec![
        Increment {
            parameter: id("parameter", 4),
            step: Some(ScalarDimension::Length(literal(length(2.0)))),
        },
        Increment {
            parameter: id("parameter", 5),
            step: Some(ScalarDimension::Angle(parameter(6))),
        },
    ]
}

fn loci() -> Vec<Locus> {
    vec![
        Locus::Centroid,
        Locus::Point(Box::new(point_construction(NameKind::Face))),
    ]
}

fn length_spacings() -> Vec<Spacing<Length>> {
    vec![
        Spacing::Pitch {
            count: Some(literal(4)),
            pitch: Some(literal(length(2.5))),
        },
        Spacing::Span {
            count: Some(parameter(1)),
            span: Some(parameter(2)),
        },
        Spacing::PitchSpan {
            pitch: Some(literal(length(2.0))),
            span: Some(literal(length(10.0))),
        },
        Spacing::Fit {
            count: Some(literal(6)),
        },
        Spacing::UpTo {
            reference: Box::new(ordered(5)),
            fill: Some(UpToFill::Pitch(literal(length(3.0)))),
            offset: Some(literal(length(1.0))),
            from: Some(Locus::Centroid),
        },
        Spacing::UpTo {
            reference: Box::new(unread()),
            fill: Some(UpToFill::Count(literal(3))),
            offset: None,
            from: None,
        },
        Spacing::List(vec![Some(literal(length(1.0))), Some(literal(length(2.0)))]),
        Spacing::Native(text("f3d:path_spacing")),
    ]
}

fn length_runs() -> Vec<PatternRun<Length>> {
    vec![
        PatternRun {
            spacing: Spacing::Pitch {
                count: Some(literal(3)),
                pitch: Some(literal(length(4.0))),
            },
            sides: Some(RunSides::Against),
            seed: Some(literal(1)),
            increments: increments(),
        },
        PatternRun {
            spacing: Spacing::Fit {
                count: Some(literal(5)),
            },
            sides: None,
            seed: None,
            increments: Vec::new(),
        },
    ]
}

fn angle_runs() -> Vec<PatternRun<Angle>> {
    vec![
        PatternRun {
            spacing: Spacing::Span {
                count: Some(literal(6)),
                span: Some(literal(angle(std::f64::consts::TAU))),
            },
            sides: Some(RunSides::Symmetric {
                count: Some(SymmetricMeasure::PerSide),
                extent: None,
            }),
            seed: Some(parameter(3)),
            increments: Vec::new(),
        },
        PatternRun {
            spacing: Spacing::Pitch {
                count: Some(literal(2)),
                pitch: Some(literal(angle(0.5))),
            },
            sides: None,
            seed: None,
            increments: Vec::new(),
        },
    ]
}

fn linear_runs() -> Vec<LinearRun> {
    length_runs()
        .into_iter()
        .map(|run| LinearRun {
            direction: direction_construction(NameKind::Face),
            run,
        })
        .collect()
}

fn path_references() -> Vec<PathReference> {
    vec![
        PathReference::PlaneNormal,
        PathReference::Direction(Box::new(direction_construction(NameKind::Face))),
    ]
}

fn dimension_runs() -> Vec<DimensionRun> {
    vec![
        DimensionRun {
            count: Some(literal(4)),
            increments: increments(),
        },
        DimensionRun {
            count: Some(parameter(7)),
            increments: Vec::new(),
        },
    ]
}

fn table_rows() -> Vec<TableRow> {
    vec![
        TableRow {
            instance: 1,
            values: vec![Some(ScalarDimension::Length(literal(length(12.0)))), None],
        },
        TableRow {
            instance: 2,
            values: Vec::new(),
        },
    ]
}

fn tables() -> Vec<DimensionTable> {
    vec![
        DimensionTable {
            parameters: vec![id("parameter", 4), id("parameter", 5)],
            rows: table_rows(),
        },
        DimensionTable {
            parameters: Vec::new(),
            rows: Vec::new(),
        },
    ]
}

fn chain_links() -> Vec<ChainLinks> {
    vec![
        ChainLinks::Connected(vec![ChainLink {
            pins: [
                axis_construction(NameKind::Face),
                axis_construction(NameKind::Face),
            ],
        }]),
        ChainLinks::Connected(Vec::new()),
        ChainLinks::Native {
            kind: text("sldprt:distance_chain"),
            picks: ordered(8),
        },
    ]
}

fn chain_layouts() -> Vec<ChainLayout> {
    chain_links()
        .into_iter()
        .map(|links| ChainLayout {
            path: ordered(9),
            links,
        })
        .collect()
}

fn linear_layouts() -> Vec<LinearLayout> {
    let mut linear = linear_runs();
    let second = linear.pop();
    let first = linear.pop().unwrap();
    vec![
        LinearLayout {
            first: first.clone(),
            second,
            seed_only: Some(literal(true)),
        },
        LinearLayout {
            first,
            second: None,
            seed_only: None,
        },
    ]
}

fn circular_layouts() -> Vec<CircularLayout> {
    vec![
        CircularLayout {
            axis: axis_construction(NameKind::Face),
            angular: angle_runs().remove(0),
            radial: length_runs().pop(),
            orientation: Some(InstanceOrientation::Follow),
        },
        CircularLayout {
            axis: axis_construction(NameKind::Face),
            angular: angle_runs().remove(1),
            radial: None,
            orientation: None,
        },
    ]
}

fn mirror_layouts() -> Vec<MirrorLayout> {
    vec![
        MirrorLayout {
            plane: plane_construction(NameKind::Face),
            stitch_tolerance: Some(literal(length(0.01))),
        },
        MirrorLayout {
            plane: plane_construction(NameKind::Face),
            stitch_tolerance: None,
        },
    ]
}

fn scale_layouts() -> Vec<ScaleLayout> {
    vec![
        ScaleLayout {
            factor: Some(literal(PositiveReal::new(2.0).unwrap())),
            count: Some(literal(2)),
            center: Locus::Centroid,
        },
        ScaleLayout {
            factor: Some(parameter(12)),
            count: Some(literal(3)),
            center: Locus::Point(Box::new(point_construction(NameKind::Face))),
        },
    ]
}

fn stages() -> Vec<CompositeStage> {
    vec![
        CompositeStage::Linear(linear_layouts().remove(0)),
        CompositeStage::Circular(circular_layouts().remove(1)),
        CompositeStage::Mirror(mirror_layouts().remove(1)),
        CompositeStage::Scale(scale_layouts().remove(0)),
        CompositeStage::Native(text("fcstd:Transformed")),
    ]
}

fn layouts() -> Vec<PatternLayout> {
    let mut layouts: Vec<PatternLayout> = linear_layouts()
        .into_iter()
        .map(PatternLayout::Linear)
        .collect();
    layouts.extend(circular_layouts().into_iter().map(PatternLayout::Circular));
    layouts.extend([
        PatternLayout::Path {
            path: ordered(10),
            run: length_runs().remove(0),
            orientation: instance_orientations("nx:pattern_orientation").pop(),
        },
        PatternLayout::Path {
            path: unread(),
            run: length_runs().remove(1),
            orientation: None,
        },
        PatternLayout::Points {
            points: ordered(11),
            reference: Some(Locus::Point(Box::new(point_construction(NameKind::Face)))),
        },
        PatternLayout::Points {
            points: ordered(11),
            reference: None,
        },
        PatternLayout::Dimensions(dimension_runs()),
        PatternLayout::Table(tables().remove(0)),
    ]);
    layouts.extend(mirror_layouts().into_iter().map(PatternLayout::Mirror));
    layouts.push(PatternLayout::Composite(stages()));
    layouts.extend(scale_layouts().into_iter().map(PatternLayout::Scale));
    layouts.extend([
        PatternLayout::Follow(ordered(13)),
        PatternLayout::Chain(chain_layouts().remove(0)),
        PatternLayout::Native(text("nx:along_path")),
    ]);
    layouts
}

fn indices() -> Vec<InstanceIndex> {
    vec![
        InstanceIndex(vec![1, 0]),
        InstanceIndex(vec![-2]),
        InstanceIndex(Vec::new()),
    ]
}

fn expression_map() -> BTreeMap<ParameterId, Expression> {
    BTreeMap::from([
        (
            id("parameter", 1),
            Expression::Neutral(Neutral(Node::Boolean(true))),
        ),
        (
            id("parameter", 2),
            Expression::Source {
                dialect: ExpressionDialect::SolidWorks,
                tokens: vec![ExpressionToken::Text("12mm".to_owned())],
                unplaced: Vec::new(),
            },
        ),
    ])
}

fn changes() -> Vec<InstanceChange> {
    vec![
        InstanceChange::Skipped,
        InstanceChange::Varied {
            parameters: expression_map(),
        },
        InstanceChange::Varied {
            parameters: BTreeMap::new(),
        },
    ]
}

fn overrides() -> Vec<InstanceOverride> {
    changes()
        .into_iter()
        .zip(indices())
        .map(|(change, index)| InstanceOverride { index, change })
        .collect()
}

fn members() -> Vec<PatternMember> {
    vec![
        PatternMember {
            index: InstanceIndex(vec![1]),
            features: vec![id("feature", 20), id("feature", 21)],
        },
        PatternMember {
            index: InstanceIndex(vec![2]),
            features: Vec::new(),
        },
    ]
}

fn instances() -> Vec<PatternInstances> {
    vec![
        PatternInstances::Implicit(overrides()),
        PatternInstances::Implicit(Vec::new()),
        PatternInstances::Members(members()),
    ]
}

fn methods() -> Vec<PatternMethod> {
    vec![
        PatternMethod::Identical,
        PatternMethod::Adjust {
            against: Some(AdjustAgainst::ModelSoFar),
        },
        PatternMethod::Adjust { against: None },
        PatternMethod::Native(text("inventor:pattern_compute")),
    ]
}

fn seeds() -> Vec<PatternSeeds> {
    vec![
        PatternSeeds::Features {
            features: ordered(14),
            method: Some(PatternMethod::Adjust {
                against: Some(AdjustAgainst::ModelBefore),
            }),
        },
        PatternSeeds::Features {
            features: ordered(14),
            method: None,
        },
        PatternSeeds::Faces(faces(15)),
        PatternSeeds::Bodies {
            bodies: faces(16),
            join: Some(true),
        },
        PatternSeeds::Bodies {
            bodies: faces(16),
            join: None,
        },
    ]
}

fn patterns() -> Vec<Pattern> {
    vec![
        Pattern {
            seeds: seeds().remove(0),
            layout: layouts().remove(0),
            instances: instances().remove(0),
            native_options: options(),
            source_settings: settings(),
        },
        Pattern {
            seeds: seeds().remove(3),
            layout: PatternLayout::Mirror(mirror_layouts().remove(1)),
            instances: PatternInstances::Members(members()),
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
        },
    ]
}

#[test]
fn every_pattern_type_round_trips() {
    let mut report = Report::default();
    report.check("Pattern", patterns());
    report.check("PatternSeeds", seeds());
    report.check("PatternMethod", methods());
    report.check(
        "AdjustAgainst",
        vec![AdjustAgainst::ModelSoFar, AdjustAgainst::ModelBefore],
    );
    report.check("PatternLayout", layouts());
    report.check("CompositeStage", stages());
    report.check("LinearLayout", linear_layouts());
    report.check("CircularLayout", circular_layouts());
    report.check("MirrorLayout", mirror_layouts());
    report.check("ScaleLayout", scale_layouts());
    report.check("ChainLayout", chain_layouts());
    report.check("ChainLinks", chain_links());
    report.check(
        "ChainLink",
        vec![ChainLink {
            pins: [
                axis_construction(NameKind::Face),
                axis_construction(NameKind::Face),
            ],
        }],
    );
    report.check("LinearRun", linear_runs());
    report.check("PatternRun<Length>", length_runs());
    report.check("PatternRun<Angle>", angle_runs());
    report.check("RunSides<Length>", length_sides());
    report.check("RunSides<Angle>", angle_sides());
    report.check("Spacing<Length>", length_spacings());
    report.check("Spacing<Angle>", angle_spacings());
    report.check("UpToFill<Length>", length_fills());
    report.check("UpToFill<Angle>", angle_fills());
    report.check("Locus", loci());
    report.check(
        "InstanceOrientation",
        instance_orientations("nx:pattern_orientation"),
    );
    report.check("PathReference", path_references());
    report.check("Increment", increments());
    report.check("DimensionRun", dimension_runs());
    report.check("DimensionTable", tables());
    report.check("TableRow", table_rows());
    report.check("PatternInstances", instances());
    report.check("InstanceIndex", indices());
    report.check("InstanceOverride", overrides());
    report.check("InstanceChange", changes());
    report.check("PatternMember", members());
    report.finish();
}

/// §5.10: a pattern is the `FeatureOperation` arm `pattern`, holding the
/// pattern as its value.
#[test]
fn every_pattern_is_a_feature_operation_arm() {
    use crate::design::feature::{FeatureOperation as Op, OperationFamily as Family};
    let failures = arm_failures(Family::Pattern, patterns(), Op::Pattern);
    assert!(failures.is_empty(), "{failures:#?}");
}

/// §6.5: a stage is a linear, circular, mirror, or scale layout or a native
/// stage, holding the struct of the layout of that name and written as that
/// layout's arm.
#[test]
fn a_composite_stage_is_written_as_the_layout_of_its_name() {
    let stage = |stage: &CompositeStage| to_value(stage);
    let layout = |layout: PatternLayout| to_value(&layout);
    let stages = stages();
    assert_eq!(
        stage(&stages[0]),
        layout(PatternLayout::Linear(linear_layouts().remove(0)))
    );
    assert_eq!(
        stage(&stages[1]),
        layout(PatternLayout::Circular(circular_layouts().remove(1)))
    );
    assert_eq!(
        stage(&stages[2]),
        layout(PatternLayout::Mirror(mirror_layouts().remove(1)))
    );
    assert_eq!(
        stage(&stages[3]),
        layout(PatternLayout::Scale(scale_layouts().remove(0)))
    );
    assert_eq!(
        stage(&stages[4]),
        layout(PatternLayout::Native(text("fcstd:Transformed")))
    );
}

/// §6.5: a `Composite` does not nest a `Composite`, and no stage is a path,
/// points, dimensions, table, follow, or chain layout.
#[test]
fn a_composite_stage_is_no_other_layout() {
    let native = r#"{"kind":"native","value":"leaf"}"#;
    let composite = |stage: &str| format!(r#"{{"kind":"composite","value":[{native},{stage}]}}"#);
    assert!(
        read::from_str::<PatternLayout>(&composite(native), &ResourceLimits::desktop()).is_ok()
    );
    let nested = composite(&composite(native));
    refuses::<PatternLayout>(&nested);
    for layout in layouts().into_iter().filter(|layout| {
        !matches!(
            layout,
            PatternLayout::Linear(_)
                | PatternLayout::Circular(_)
                | PatternLayout::Mirror(_)
                | PatternLayout::Scale(_)
                | PatternLayout::Native(_)
        )
    }) {
        refuses::<PatternLayout>(&composite(&to_value(&layout).to_string()));
    }
}
