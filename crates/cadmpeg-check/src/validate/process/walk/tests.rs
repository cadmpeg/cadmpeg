// SPDX-License-Identifier: Apache-2.0

use super::walk;
use cadmpeg_ir::design::dimension::ParamRef;
use cadmpeg_ir::test_support::process::document;

#[test]
fn the_walk_finds_the_values_a_record_holds() {
    let ir = document();
    let mill = &ir.process.operations[2];
    let found = walk(mill);
    let at: Vec<&str> = found
        .choices
        .iter()
        .map(|choice| choice.at.as_str())
        .collect();
    assert_eq!(at, ["/heights/bottom/from"]);
    assert!(matches!(
        found.references.as_slice(),
        [(at, ParamRef::Process(id))] if at == "/heights/bottom/offset/value" && id.as_str() == "test:process:parameter#depth"
    ));
    assert_eq!(
        found.workpieces,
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
        ProcessDefinition::Expression(Expression::Neutral(Neutral(Node::Number(-1.0))));
    let found = process_findings(&ir);
    assert!(
        found
            .iter()
            .any(|finding| finding.severity == Severity::Error),
        "expected an error when walking a record fails serialization, got: {found:#?}"
    );
}

#[test]
fn native_option_keys_with_slashes_keep_distinct_anchors() {
    use cadmpeg_ir::design::names::CodecName;
    use cadmpeg_ir::design::options::NativeOption;
    use cadmpeg_ir::design::selection::{Anchor, PickTarget, Picked, Selection};

    let ir = document();
    let mut mill = ir.process.operations[2].clone();
    let pinned = Anchor::Pinned(cadmpeg_ir::test_support::design::after("extrude"));
    let sel_pinned = Selection::one(
        pinned.clone(),
        Picked::new(PickTarget::Native { within: None }),
    );
    let sel_current = Selection::one(
        Anchor::Current,
        Picked::new(PickTarget::Native { within: None }),
    );
    let f3d = cadmpeg_ir::codec_id!("f3d");
    mill.native_options.insert(
        CodecName::new(&f3d, "x").unwrap(),
        NativeOption::List(vec![NativeOption::Selection(sel_pinned)]),
    );
    mill.native_options.insert(
        CodecName::new(&f3d, "x/value/0").unwrap(),
        NativeOption::Selection(sel_current),
    );
    let found = walk(&mill);
    let pairs: Vec<Anchor> = found
        .anchored_picks()
        .map(|(_, anchor, _)| anchor.clone())
        .collect();
    assert!(
        pairs.contains(&pinned),
        "expected pinned anchor to survive key containing '/', got: {pairs:#?}"
    );
    assert!(
        pairs.contains(&Anchor::Current),
        "expected current anchor to survive key containing '/', got: {pairs:#?}"
    );
}
