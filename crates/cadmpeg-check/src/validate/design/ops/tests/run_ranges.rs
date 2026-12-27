// SPDX-License-Identifier: Apache-2.0
//! Instance indices against the coordinate ranges of their runs (§6.5,
//! part 10 "Patterns" and "Sketches").

use cadmpeg_ir::test_support::design::id;

use super::super::super::fixture::{assert_finding, assert_no_design_finding, design_findings};
use super::{
    constraint, length, linear, linear_layout, linear_stage, pattern, pattern_of, point,
    sketch_entity, sketched, skipped, with,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::names::InstanceIndex;
use cadmpeg_ir::design::ops::shared::{CompositeStage, PatternLayout, RunSides, Spacing};
use cadmpeg_ir::design::ops::sketch::{PlanarCurve, SketchRelation};
use cadmpeg_ir::document::CadIr;

/// Part 10: an override's instance index lies in each run's coordinate
/// range, and under a literal `seed_only: true` of a two-run linear stage
/// it has a zero coordinate in that stage (§6.5).
#[test]
fn an_override_index_lies_in_its_runs_and_a_seed_only_stage() {
    const OUTSIDE: &str = "design.instance-index-lies-outside-run-coordinate";
    const SEED_ONLY: &str = "design.instance-index-no-zero-coordinate-under";
    let indices = |index: Vec<i32>| {
        let mut ir = cadmpeg_ir::test_support::design::document();
        ir.design.features[1].definition.operation =
            pattern_of("extrude", linear(None, 3), vec![skipped(index)]);
        ir
    };
    assert_no_design_finding(&indices(vec![2]));
    assert_finding(&indices(vec![3]), OUTSIDE);

    let two_runs = || {
        let mut layout = linear_layout(None, 2);
        layout.second = Some(layout.first.clone());
        layout.seed_only = Some(Dimension::Literal(true));
        layout
    };
    let staged = |index: Vec<i32>| {
        with(pattern(
            PatternLayout::Composite(vec![CompositeStage::Linear(two_runs()), linear_stage(2)]),
            vec![skipped(index)],
        ))
    };
    let found = |ir: &CadIr| {
        design_findings(ir)
            .into_iter()
            .any(|finding| finding.rule.as_str() == SEED_ONLY)
    };
    assert!(!found(&staged(vec![1, 0, 1])));
    assert!(found(&staged(vec![1, 1, 0])));
}

/// Part 10: a sketch pattern's instance indices are not the seed's and lie in
/// its runs' coordinate ranges (§6.5). A run of two instances, the seed first,
/// on one side holds coordinates 0 and 1. The spacing of a second side follows
/// the rules of the first, and no sketch run goes against a path.
#[test]
fn a_sketch_pattern_instance_lies_in_its_runs() {
    use cadmpeg_ir::design::ops::sketch::{
        SketchPattern, SketchPatternAxis, SketchPatternInstance, SketchPatternLayout,
    };
    const OUTSIDE: &str = "design.instance-index-lies-outside-run-coordinate";
    let patterned = |sides: RunSides<_>, coordinate: i32| {
        let mut ir = sketched();
        ir.design.sketch_entities.push(sketch_entity(
            "copy",
            PlanarCurve::Line {
                start: point(0.0, 1.0),
                end: point(1.0, 1.0),
            },
            Vec::new(),
        ));
        ir.design.sketch_constraints.push(constraint(
            "pattern",
            SketchRelation::Pattern(Box::new(SketchPattern {
                seeds: vec![id("sketch-entity", "line")],
                layout: SketchPatternLayout::Linear {
                    directions: vec![SketchPatternAxis {
                        direction: None,
                        spacing: Spacing::Pitch {
                            count: Some(Dimension::Literal(2)),
                            pitch: Some(Dimension::Literal(length(1.0))),
                        },
                        sides: Some(sides.clone()),
                    }],
                },
                instances: vec![SketchPatternInstance {
                    index: InstanceIndex(vec![coordinate]),
                    entities: vec![id("sketch-entity", "copy")],
                    suppressed: None,
                }],
            })),
        ));
        ir
    };
    let sketch_findings = |ir: &CadIr| {
        design_findings(ir)
            .into_iter()
            .filter(|finding| {
                finding
                    .entity
                    .as_deref()
                    .is_some_and(|entity| entity.contains("sketch"))
            })
            .collect::<Vec<_>>()
    };
    let finds = |ir: &CadIr, rule: &str| {
        sketch_findings(ir)
            .iter()
            .any(|finding| finding.rule.as_str() == rule)
    };
    assert!(sketch_findings(&patterned(RunSides::One, 1)).is_empty());
    assert!(finds(&patterned(RunSides::One, 2), OUTSIDE));
    assert!(finds(&patterned(RunSides::One, -1), OUTSIDE));
    assert!(finds(
        &patterned(RunSides::One, 0),
        "design.instance-index-all-zeros-seed"
    ));
    assert!(finds(
        &patterned(RunSides::Against, -1),
        "design.runsides-against-occurs-occurs-only-path"
    ));
    let empty = RunSides::Reverse(Box::new(Spacing::Pitch {
        count: Some(Dimension::Literal(0)),
        pitch: None,
    }));
    assert!(finds(&patterned(empty, 1), "design.bounded-value"));
}
