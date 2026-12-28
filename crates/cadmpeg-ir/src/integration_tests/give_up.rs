// SPDX-License-Identifier: Apache-2.0
//! A design written past a bound, or whose scope is given up, keeps no
//! record whose scope or container is gone (§3.3, §3.4, §5.1, §5.2).

use crate::arenas::{Arena, Seed};
use crate::bounds::MAX_EXPRESSION_DEPTH;
use crate::design::expr::Expression;
use crate::give_up::{release_records, ReleaseMode};
use crate::ids::ProductDefinitionId;
use crate::report::Severity;
use crate::test_support::design::{document, id};
use crate::test_support::give_up_paths::placing_a_bolt;
use crate::test_support::negations;
use crate::DecodeResult;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

/// The decode wrapper states `Source` an expression past its bound as the
/// CADIR writer does, and keeps the scope that holds it (§3.3).
#[test]
fn the_decode_wrapper_keeps_a_scope_that_holds_an_expression_past_its_bound() {
    use crate::codec::{DecodeBody, Decoded};
    use crate::report::decode::DecodeTransfer;
    use crate::report::strictness::Strictness;
    use crate::source_fidelity::SourceFidelity;

    let ir = placing_a_bolt(Expression::Neutral(negations(MAX_EXPRESSION_DEPTH + 1)));
    let part: ProductDefinitionId = id("definition", "part");
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default())
        .expect("a decode context");
    let decoded = Decoded {
        ir: ir.clone(),
        body: DecodeBody::new(DecodeTransfer::at(
            cadmpeg_core::decode::DecodeDepth::Design,
            true,
        )),
        source_fidelity: SourceFidelity::new(crate::hash::digest::Sha256Digest::digest(
            b"test source",
        )),
    };
    let result = DecodeResult::from_decoded(
        &ctx,
        decoded,
        crate::format_id!("test"),
        &Strictness::default(),
        crate::codec::ContentDigest::Record,
    )
    .expect("an expression past the bound does not refuse the decode");

    let undecoded = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == crate::unknown::part::record_undecoded_kind())
        .collect::<Vec<_>>();
    let [loss] = undecoded.as_slice() else {
        panic!("one loss for the one restated scope: {undecoded:?}");
    };
    assert_eq!(loss.severity, Severity::Warning);
    assert!(
        loss.message.contains(part.as_str()) && loss.message.contains("design.scopes"),
        "{}",
        loss.message
    );
    assert!(result.source_fidelity().content_digest.is_some());
    let decoded = result.ir();
    assert_eq!(decoded.design.scopes.len(), ir.design.scopes.len());
    assert_eq!(decoded.design.containers, ir.design.containers);
    assert_eq!(decoded.design.features, ir.design.features);
    let scope = decoded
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
}

#[test]
fn a_dropped_scope_keeps_its_containers_and_their_records() {
    let mut ir = document();
    let before = ir.design.clone();
    let part: ProductDefinitionId = id("definition", "part");
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default())
        .expect("a decode context");
    let removed = release_records(
        &ctx,
        &mut ir,
        vec![Seed {
            arena: Arena::home("design", "scopes").expect("a registered arena"),
            id: part.as_str().to_owned(),
        }],
        ReleaseMode::Drop,
    )
    .expect("the removal completes");

    let [(_, released)] = removed.as_slice() else {
        panic!("one removal: {removed:?}");
    };
    assert!(released.dropped.is_empty());
    assert!(released.marked.is_empty());
    let design = &ir.design;
    assert!(design.scopes.is_empty());
    assert_eq!(design.containers, before.containers);
    assert_eq!(design.features, before.features);
    assert_eq!(design.configurations, before.configurations);
    assert_eq!(design.evaluations, before.evaluations);
    assert!(ir
        .model
        .product_definitions
        .iter()
        .any(|definition| definition.id == part));
}
