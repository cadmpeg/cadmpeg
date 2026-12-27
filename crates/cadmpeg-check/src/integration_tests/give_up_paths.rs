// SPDX-License-Identifier: Apache-2.0
//! A design written past a bound, or whose scope is given up, keeps no
//! record whose scope or container is gone (§3.3, §3.4, §5.1, §5.2).

use crate::validate::validate_neutral;
use cadmpeg_ir::bounds::MAX_EXPRESSION_DEPTH;
use cadmpeg_ir::codec::write::Encoder;
use cadmpeg_ir::codec::write::{CadirEncoder, EncodeInput};
use cadmpeg_ir::design::expr::Expression;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::test_support::design::id;
use cadmpeg_ir::test_support::give_up_paths::placing_a_bolt;
use cadmpeg_ir::test_support::negations;
use cadmpeg_ir::CadIr;
use std::collections::BTreeSet;

fn errors(ir: &CadIr) -> BTreeSet<(String, Option<String>)> {
    validate_neutral(ir)
        .expect("validation runs")
        .findings
        .into_iter()
        .filter(|finding| finding.severity >= Severity::Error)
        .map(|finding| (finding.rule.as_str().to_owned(), finding.entity))
        .collect()
}

#[test]
fn the_cadir_writer_keeps_a_scope_that_holds_an_expression_past_its_bound() {
    let ir = placing_a_bolt(Expression::Neutral(negations(MAX_EXPRESSION_DEPTH + 1)));
    let part: ProductDefinitionId = id("definition", "part");
    let before = errors(&ir);

    let plan = CadirEncoder
        .plan(EncodeInput::new(&ir, None))
        .expect("an expression past the bound does not refuse the write");
    let unwritable = plan
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == "value.unwritable")
        .collect::<Vec<_>>();
    let [loss] = unwritable.as_slice() else {
        panic!("one loss for the one restated scope: {unwritable:?}");
    };
    assert!(
        loss.message.contains(part.as_str()) && loss.message.contains("design.scopes"),
        "{}",
        loss.message
    );
    let mut encoded = Vec::new();
    plan.write_to(&mut encoded).expect("the write completes");
    let written = CadIr::from_json(std::str::from_utf8(&encoded).expect("UTF-8"))
        .expect("the written document reads");

    assert_eq!(written.design.scopes.len(), ir.design.scopes.len());
    assert_eq!(written.design.containers, ir.design.containers);
    assert_eq!(written.design.features, ir.design.features);
    assert_eq!(written.design.configurations, ir.design.configurations);
    assert_eq!(written.design.evaluations, ir.design.evaluations);
    let scope = written
        .design
        .scopes
        .iter()
        .find(|scope| scope.definition == part)
        .expect("the part's scope stays");
    let overrides: Vec<_> = scope
        .occurrences
        .values()
        .flat_map(|occurrence| occurrence.parameters.values())
        .collect();
    let [only] = overrides.as_slice() else {
        panic!("one override: {overrides:?}");
    };
    assert!(
        matches!(&only.expression, Some(Expression::Source { tokens, .. }) if tokens.is_empty()),
        "{:?}",
        only.expression
    );
    let after = errors(&written);
    assert!(
        after.is_subset(&before),
        "new errors: {:?}",
        after.difference(&before).collect::<Vec<_>>()
    );
}
