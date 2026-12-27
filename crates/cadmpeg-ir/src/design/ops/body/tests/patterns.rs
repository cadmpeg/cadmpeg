// SPDX-License-Identifier: Apache-2.0
//! Pattern layout wire-form tests.

use cadmpeg_core::decode::ResourceLimits;

use super::ordered;
use crate::design::construction::ScalarDimension;
use crate::design::names::NameKind;
use crate::design::ops::shared::tests::fixtures::{
    angle, bound as parameter, id, length, lit as literal, text, unread,
};
use crate::design::ops::shared::tests::generated::{
    axis_construction, direction_construction, instance_orientations, plane_construction,
    point_construction,
};
use crate::design::ops::shared::{
    ChainLayout, ChainLink, ChainLinks, CircularLayout, CompositeStage, DimensionRun,
    DimensionTable, Increment, InstanceOrientation, LinearLayout, LinearRun, Locus, MirrorLayout,
    PatternLayout, PatternRun, RunSides, ScaleLayout, Spacing, TableRow,
};
use crate::design::options::SymmetricMeasure;
use crate::design::read;
use crate::scalar::{Angle, Length, PositiveReal};
use crate::test_support::round_trip::{refuses, to_value};

fn increments() -> Vec<Increment> {
    vec![
        Increment {
            step: Some(ScalarDimension::Length(literal(length(2.0)))),
            ..Increment::new(id("parameter", 4))
        },
        Increment {
            step: Some(ScalarDimension::Angle(parameter(6))),
            ..Increment::new(id("parameter", 5))
        },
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

fn dimension_runs() -> Vec<DimensionRun> {
    vec![
        DimensionRun {
            count: Some(literal(4)),
            increments: increments(),
            ..DimensionRun::new()
        },
        DimensionRun {
            count: Some(parameter(7)),
            ..DimensionRun::new()
        },
    ]
}

fn table_rows() -> Vec<TableRow> {
    vec![
        TableRow {
            values: vec![Some(ScalarDimension::Length(literal(length(12.0)))), None],
            ..TableRow::new(1)
        },
        TableRow::new(2),
    ]
}

fn tables() -> Vec<DimensionTable> {
    vec![
        DimensionTable {
            parameters: vec![id("parameter", 4), id("parameter", 5)],
            rows: table_rows(),
            ..DimensionTable::new()
        },
        DimensionTable::new(),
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
            second,
            seed_only: Some(literal(true)),
            ..LinearLayout::new(first.clone())
        },
        LinearLayout::new(first),
    ]
}

fn circular_layouts() -> Vec<CircularLayout> {
    vec![
        CircularLayout {
            radial: length_runs().pop(),
            orientation: Some(InstanceOrientation::Follow),
            ..CircularLayout::new(axis_construction(NameKind::Face), angle_runs().remove(0))
        },
        CircularLayout::new(axis_construction(NameKind::Face), angle_runs().remove(1)),
    ]
}

fn mirror_layouts() -> Vec<MirrorLayout> {
    vec![
        MirrorLayout {
            stitch_tolerance: Some(literal(length(0.01))),
            ..MirrorLayout::new(plane_construction(NameKind::Face))
        },
        MirrorLayout::new(plane_construction(NameKind::Face)),
    ]
}

fn scale_layouts() -> Vec<ScaleLayout> {
    vec![
        ScaleLayout {
            factor: Some(literal(PositiveReal::new(2.0).unwrap())),
            count: Some(literal(2)),
            ..ScaleLayout::new(Locus::Centroid)
        },
        ScaleLayout {
            factor: Some(parameter(12)),
            count: Some(literal(3)),
            ..ScaleLayout::new(Locus::Point(Box::new(point_construction(NameKind::Face))))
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
