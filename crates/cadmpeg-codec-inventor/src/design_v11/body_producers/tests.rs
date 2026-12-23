// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::design_v11::tests::body_results::{join, part, result};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::container::Rollback;
use cadmpeg_ir::design::selection::{Anchor, Picks, Selection};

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
        let feature = FeatureId::mint("inventor:design:feature#producer").expect("feature");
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
