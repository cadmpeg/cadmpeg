// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::design_v11::tests::body_results::{join, part, result};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::container::Rollback;
use cadmpeg_ir::design::ops::dressup::Offset;
use cadmpeg_ir::design::ops::dressup::OffsetResult;
use cadmpeg_ir::design::ops::dressup::OffsetSet;
use cadmpeg_ir::design::selection::{Anchor, Picks, Selection};
use cadmpeg_test_support::ids::mint;

#[test]
fn first_result_is_the_producer_even_when_a_later_cut_reuses_it() {
    let (ir, _) = part(Boolean::NewBody, join());
    let results = [result("first", "w1"), result("second", "w1")];
    assert_eq!(
        producer(&ir, &results, &results[1].output_of, "w1"),
        Some(results[0].output_of.clone())
    );
    assert_eq!(producer(&ir, &results, &results[0].output_of, "w1"), None);
    assert_eq!(
        producer(&ir, &results, &results[1].output_of, "missing"),
        None
    );
}

#[test]
fn suppressed_ambiguous_and_multiple_results_remain_native() {
    let (mut ir, _) = part(Boolean::NewBody, join());
    let mut results = vec![result("first", "w1"), result("second", "w1")];
    let consumer = results[1].output_of.clone();
    ir.design.features[0].suppressed = Some(Dimension::Literal(true));
    assert_eq!(producer(&ir, &results, &consumer, "w1"), None);
    ir.design.features[0].suppressed = Some(Dimension::Literal(false));
    results[0]
        .bodies
        .push(NonBlankString::new("w2").expect("wrapper"));
    assert_eq!(producer(&ir, &results, &consumer, "w1"), None);
    results[0].bodies.pop();
    results.push(result("first", "w1"));
    assert_eq!(producer(&ir, &results, &consumer, "w1"), None);
}

#[test]
fn a_feature_after_the_rollback_is_not_a_producer() {
    let (mut ir, _) = part(Boolean::NewBody, join());
    let results = [result("first", "w1"), result("second", "w1")];
    let [first, second] = [0, 1].map(|index| ir.design.features[index].id.clone());
    for (rollback, expected) in [
        (Rollback::End, Some(first.clone())),
        (
            Rollback::Before(Member::Feature(second.clone())),
            Some(first.clone()),
        ),
        (Rollback::Before(Member::Feature(first.clone())), None),
    ] {
        for container in &mut ir.design.containers {
            if let Container::Ordered { rollback: end, .. } = container {
                *end = Some(rollback.clone());
            }
        }
        assert_eq!(
            producer(&ir, &results, &second, "w1"),
            expected,
            "{rollback:?}"
        );
        let mut projected = ir.clone();
        project(&mut projected, &results).expect("project");
        assert_eq!(
            format!("{:?}", projected.design.features[1]).contains("FeatureResult"),
            expected.is_some(),
            "{rollback:?}"
        );
    }
}

fn surface_split() -> FeatureOperation {
    use cadmpeg_ir::design::ops::body::{Split, SplitMode, SplitTool};
    FeatureOperation::Split(Box::new(Split::new(SplitMode::ByTools {
        targets: Some(super::super::operations::selections::native("target").expect("target")),
        tools: SplitTool::Geometry {
            tools: super::super::operations::selections::native("sheet").expect("tool"),
            extend: None,
        },
        method: None,
        kept: None,
    })))
}

fn surface_tool(operation: &FeatureOperation) -> &Picks<cadmpeg_ir::design::selection::Unordered> {
    use cadmpeg_ir::design::ops::body::{SplitMode, SplitTool};
    let FeatureOperation::Split(value) = operation else {
        panic!("split")
    };
    let SplitMode::ByTools {
        tools: SplitTool::Geometry { tools, .. },
        ..
    } = &value.mode
    else {
        panic!("surface tool")
    };
    assert_eq!(tools.native.as_ref().expect("native")[0], "sheet");
    &tools.picks
}

#[test]
fn split_surface_tool_uses_only_an_unambiguous_active_earlier_sheet() {
    for case in ["unique", "ambiguous", "suppressed", "rollback", "later"] {
        let (mut ir, _) = part(Boolean::NewBody, join());
        let first = ir.design.features[0].id.clone();
        ir.design.features[1].definition.operation = surface_split();
        let mut results = vec![result("first", "sheet")];
        match case {
            "ambiguous" => {
                let mut other = ir.design.features[0].clone();
                other.id = mint::<FeatureId>("inventor:design:feature#other");
                for container in &mut ir.design.containers {
                    if let Container::Ordered { members, .. } = container {
                        members.insert(1, Member::Feature(other.id.clone()));
                    }
                }
                results.push(result("other", "sheet"));
                ir.design.features.push(other);
            }
            "suppressed" => ir.design.features[0].suppressed = Some(Dimension::Literal(true)),
            "rollback" => {
                for container in &mut ir.design.containers {
                    if let Container::Ordered { rollback, .. } = container {
                        *rollback = Some(Rollback::Before(Member::Feature(first.clone())));
                    }
                }
            }
            "later" => {
                for container in &mut ir.design.containers {
                    if let Container::Ordered { members, .. } = container {
                        members.reverse();
                    }
                }
            }
            _ => {}
        }
        project(&mut ir, &results).expect("project");
        let tool = surface_tool(&ir.design.features[1].definition.operation);
        let resolved = matches!(tool, Picks::Named(picks)
            if picks.as_slice()[0].target == PickTarget::FeatureResult(first.clone()));
        assert_eq!(resolved, case == "unique", "{case}");
    }
}

fn stitch(wrapper: &str) -> FeatureOperation {
    use cadmpeg_ir::design::ops::surface::Knit;
    FeatureOperation::Knit(Box::new(Knit::new(
        super::super::operations::selections::native(wrapper).expect("elements"),
        cadmpeg_ir::design::options::SheetOutput::new(),
    )))
}

fn face_offset(result: OffsetResult) -> FeatureOperation {
    FeatureOperation::Offset(Box::new(Offset {
        sets: vec![OffsetSet::new(Selection::new(Anchor::Input, Picks::Unread))],
        ..Offset::new(result)
    }))
}

#[test]
fn a_stitch_and_a_surface_copy_make_the_bodies_that_later_features_name() {
    let copy = OffsetResult::Copy(cadmpeg_ir::design::options::SheetOutput {
        solid: Some(cadmpeg_ir::design::options::Solidify::Sheet),
        boolean: Some(Boolean::NewBody),
        ..cadmpeg_ir::design::options::SheetOutput::new()
    });
    for (case, operation, creates) in [
        ("stitch", stitch("input"), true),
        ("surface copy", face_offset(copy), true),
        ("in-place offset", face_offset(OffsetResult::Move {}), false),
    ] {
        let (mut ir, _) = part(Boolean::NewBody, join());
        let first = ir.design.features[0].id.clone();
        ir.design.features[0].definition.operation = operation;
        ir.design.features[1].definition.operation = surface_split();
        project(&mut ir, &[result("first", "sheet")]).expect("project");
        let tool = surface_tool(&ir.design.features[1].definition.operation);
        let resolved = matches!(tool, Picks::Named(picks)
            if picks.as_slice()[0].target == PickTarget::FeatureResult(first.clone()));
        assert_eq!(resolved, creates, "{case}");
    }
}

#[test]
fn the_seed_bodies_of_a_body_pattern_name_the_feature_that_made_them() {
    use cadmpeg_ir::design::construction::Construction;
    use cadmpeg_ir::design::ops::body::{Pattern, PatternInstances, PatternSeeds};
    use cadmpeg_ir::design::ops::shared::{MirrorLayout, PatternLayout};
    let (mut ir, _) = part(Boolean::NewBody, join());
    let first = ir.design.features[0].id.clone();
    ir.design.features[1].definition.operation = FeatureOperation::Pattern(Box::new(Pattern::new(
        PatternSeeds::Bodies {
            bodies: super::super::operations::selections::native("sheet").expect("seeds"),
            join: None,
        },
        PatternLayout::Mirror(MirrorLayout::new(Construction::new(Vec::new(), None))),
        PatternInstances::Implicit(Vec::new()),
    )));

    project(&mut ir, &[result("first", "sheet")]).expect("project");

    let FeatureOperation::Pattern(pattern) = &ir.design.features[1].definition.operation else {
        panic!("pattern")
    };
    let PatternSeeds::Bodies { bodies, .. } = &pattern.seeds else {
        panic!("body seeds")
    };
    assert!(matches!(&bodies.picks, Picks::Named(picks)
        if picks.as_slice()[0].target == PickTarget::FeatureResult(first)));
}
