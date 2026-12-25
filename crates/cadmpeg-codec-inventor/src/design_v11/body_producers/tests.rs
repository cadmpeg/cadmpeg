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

#[test]
fn selected_boolean_preserves_native_evidence() {
    let (mut ir, _) = part(Boolean::NewBody, join());
    let results = [result("first", "w1"), result("second", "w1")];
    project(&mut ir, &results).expect("project");
    let FeatureOperation::Extrude(op) = &ir.design.features[1].definition.operation else {
        panic!("extrude")
    };
    let Some(Boolean::Apply {
        targets: Some(Targets::Selected(selection)),
        ..
    }) = &op.output.boolean
    else {
        panic!("selected")
    };
    let Picks::Named(picks) = &selection.picks else {
        panic!("picks")
    };
    assert_eq!(
        picks.as_slice()[0].target,
        PickTarget::FeatureResult(results[0].output_of.clone())
    );
    assert!(
        matches!(&picks.as_slice()[0].native.as_ref().expect("native").value, NativeNameValue::Text(text) if text.as_str() == "w1")
    );
}

#[test]
fn unread_wrapper_resolves_but_an_opaque_collection_stays_unread() {
    for (name, exact) in [("wrapper", true), ("collection", false)] {
        let mut selection: cadmpeg_ir::design::selection::SetSelection = Selection {
            at: Anchor::Input,
            picks: Picks::Unread,
            native: Some(vec![name.to_owned()].try_into().expect("native name")),
        };
        let feature = mint::<FeatureId>("inventor:design:feature#producer");
        resolve_selection(&mut selection, |wrapper| {
            (wrapper == "wrapper").then(|| feature.clone())
        })
        .expect("selection");
        assert_eq!(matches!(selection.picks, Picks::Named(_)), exact);
        assert_eq!(selection.native.as_ref().expect("native")[0], name);
        if let Picks::Named(picks) = selection.picks {
            assert_eq!(
                picks.as_slice()[0].target,
                PickTarget::FeatureResult(feature)
            );
            assert!(picks.as_slice()[0].native.is_some());
        }
    }
}

/// A split of `target` by the surface tool `sheet`.
fn surface_split() -> FeatureOperation {
    use cadmpeg_ir::design::ops::body::{Split, SplitMode, SplitTool};
    FeatureOperation::Split(Box::new(Split {
        mode: SplitMode::ByTools {
            targets: Some(super::super::operations::selections::native("target").expect("target")),
            tools: SplitTool::Geometry {
                tools: super::super::operations::selections::native("sheet").expect("tool"),
                extend: None,
            },
            method: None,
            kept: None,
        },
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }))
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
    FeatureOperation::Knit(Box::new(Knit {
        elements: super::super::operations::selections::native(wrapper).expect("elements"),
        tolerance: None,
        simplify: None,
        healing: None,
        federation: None,
        output: cadmpeg_ir::design::options::SheetOutput {
            solid: None,
            boolean: None,
        },
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }))
}

fn face_offset(result: OffsetResult) -> FeatureOperation {
    FeatureOperation::Offset(Box::new(Offset {
        sets: vec![OffsetSet {
            faces: Selection {
                at: Anchor::Input,
                picks: Picks::Unread,
                native: None,
            },
            distance: None,
        }],
        result,
        join: None,
        face_meeting: None,
        native_options: BTreeMap::default(),
        source_settings: BTreeMap::default(),
    }))
}

#[test]
fn a_stitch_and_a_surface_copy_make_the_bodies_that_later_features_name() {
    let copy = OffsetResult::Copy(cadmpeg_ir::design::options::SheetOutput {
        solid: Some(cadmpeg_ir::design::options::Solidify::Sheet),
        boolean: Some(Boolean::NewBody),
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
fn a_stitch_operand_names_the_feature_that_made_it() {
    use super::super::operations::selections;
    let named = |wrapper| selections::named(wrapper, None).expect("pick");
    let pair = selections::selection(vec![named("sheet"), named("other")]).expect("pair");
    for (case, elements) in [
        ("two operands", pair),
        ("one operand", selections::native("sheet").expect("one")),
    ] {
        let (mut ir, _) = part(Boolean::NewBody, join());
        let first = ir.design.features[0].id.clone();
        let FeatureOperation::Knit(mut knit) = stitch("sheet") else {
            panic!("stitch")
        };
        knit.elements = elements.clone();
        ir.design.features[1].definition.operation = FeatureOperation::Knit(knit);
        project(&mut ir, &[result("first", "sheet")]).expect("project");
        let findings = cadmpeg_ir::validate::validate_neutral(&ir)
            .expect("validation")
            .findings;
        assert!(
            !findings.iter().any(|f| f.message.contains("Knit")),
            "{case}: {findings:?}"
        );
        let FeatureOperation::Knit(value) = &ir.design.features[1].definition.operation else {
            panic!("stitch")
        };
        match &value.elements.picks {
            Picks::Named(picks) => {
                assert_eq!(case, "two operands");
                assert_eq!(picks.as_slice()[0].target, PickTarget::FeatureResult(first));
                assert_eq!(picks.as_slice()[1], named("other"));
            }
            _ => assert_eq!(value.elements, elements, "{case}"),
        }
    }
}
