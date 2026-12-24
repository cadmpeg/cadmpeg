// SPDX-License-Identifier: Apache-2.0
//! A reversal picks bodies, and no assembly feature runs it (§6.5, §6.7).

use super::*;
use crate::design::ops::body::ReverseBodies;

fn reverse_of(pick: Picked) -> FeatureOperation {
    FeatureOperation::ReverseBodies(Box::new(ReverseBodies {
        bodies: named(vec![pick]),
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }))
}

#[test]
fn a_reversal_picks_bodies() {
    let refused = "ReverseBodies.bodies picks";
    assert_finding(&with(reverse_of(entity(NameKind::Face, 1))), refused);
    assert_no_finding_containing(&with(reverse_of(entity(NameKind::Body, 1))), refused);
}

#[test]
fn an_assembly_feature_runs_no_reversal() {
    let excluded = "which an assembly feature does not run";
    for reverse in [
        reverse_of(entity(NameKind::Body, 1)),
        FeatureOperation::unresolved(OperationFamily::ReverseBodies),
    ] {
        assert_finding(&in_assembly(reverse), excluded);
    }
}
