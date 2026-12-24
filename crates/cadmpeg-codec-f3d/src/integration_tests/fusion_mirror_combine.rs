// SPDX-License-Identifier: Apache-2.0
//! A CC0 Fusion API save of a body Mirror with Combine.

use crate::test_support::design_facts::{feature, operation, picks, wire};

#[test]
fn a_mirror_with_combine_merges_the_copy_with_its_seed() {
    // Fusion: Mirror1 of P1 across its own face with isCombine = true. The
    // final model holds P1 and P2.
    let result = super::corpus_decode(include_bytes!(
        "../../../../corpus/f3d/mirror_body_combine.f3d"
    ));
    assert_eq!(result.ir().geometry.bodies.len(), 2);
    let ir = wire(result.ir());
    let seeds = &operation(feature(&ir, "Mirror1"), "pattern")["seeds"];
    assert_eq!(seeds["kind"], "bodies", "{seeds}");
    assert_eq!(seeds["join"], true, "{seeds}");
    assert_eq!(picks(&seeds["bodies"]).len(), 1, "{seeds}");
}
