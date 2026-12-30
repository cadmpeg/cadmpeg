// SPDX-License-Identifier: Apache-2.0

use super::{format_at, walk};
use cadmpeg_ir::design::dimension::ParamRef;
use cadmpeg_ir::test_support::process::document;

#[test]
fn the_walk_finds_the_values_a_record_holds() {
    let ir = document();
    let mill = &ir.process.operations[2];
    let found = walk(mill);
    let at: Vec<String> = found
        .choices
        .iter()
        .map(|choice| format_at(&choice.at))
        .collect();
    assert_eq!(at, ["/heights/bottom/from"]);
    assert!(matches!(
        found.references.as_slice(),
        [(at, ParamRef::Process(id))] if format_at(at) == "/heights/bottom/offset/value" && id.as_str() == "test:process:parameter#depth"
    ));
    assert_eq!(
        found
            .workpieces
            .iter()
            .map(|(at, idx)| (format_at(at), *idx))
            .collect::<Vec<_>>(),
        [("/geometry/0/source/value/0".to_owned(), Some(0))]
    );
    assert_eq!(found.anchors.len(), 1);
}

#[test]
fn a_walk_error_is_reported_rather_than_dropped() {
    use crate::validate::process::fixture::process_findings;
    use cadmpeg_ir::design::expr::{Expression, Neutral, Node};
    use cadmpeg_ir::process::groups::ProcessDefinition;
    use cadmpeg_ir::report::Severity;

    let mut ir = document();
    ir.process.parameters[0].definition =
        ProcessDefinition::Expression(Expression::Neutral(Neutral(Node::All(Vec::new()))));
    let found = process_findings(&ir);
    assert!(
        found.iter().any(|finding| {
            finding.severity == Severity::Error
                && finding.rule.as_str() == "process.record-cannot-be-walked"
        }),
        "expected process.record-cannot-be-walked when walking a record fails serialization, got: {found:#?}"
    );
}

#[test]
fn map_keys_with_slashes_keep_distinct_anchors() {
    use super::Found;
    use cadmpeg_ir::design::selection::{Anchor, PickTarget, Picked};

    let pinned = Anchor::Pinned(cadmpeg_ir::test_support::design::after("extrude"));
    let segs = |items: &[&str]| items.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    let found = Found {
        anchors: vec![
            (
                segs(&["native_options", "f3d:x", "value", "0"]),
                pinned.clone(),
            ),
            (segs(&["native_options", "f3d:x/value/0"]), Anchor::Current),
        ],
        picks: vec![
            (
                segs(&["native_options", "f3d:x", "value", "0", "picks", "0"]),
                Picked::new(PickTarget::Native { within: None }),
            ),
            (
                segs(&["native_options", "f3d:x/value/0", "picks", "0"]),
                Picked::new(PickTarget::Native { within: None }),
            ),
        ],
        ..Found::default()
    };
    let pairs: Vec<Anchor> = found
        .anchored_picks()
        .map(|(_, anchor, _)| anchor.clone())
        .collect();
    assert_eq!(pairs, vec![pinned, Anchor::Current]);
}
