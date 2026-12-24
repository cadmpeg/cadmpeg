// SPDX-License-Identifier: Apache-2.0
use super::*;

use cadmpeg_ir::design::feature::{Feature, FeatureDefinition};
use cadmpeg_ir::document::Design;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::Unstated;

use crate::design_v11::records::Records;
use crate::loss::F3dLossCode;

const STREAM: &str = "f3d:Design/BulkStream.dat";

fn scope(index: u32, kind: DesignFeatureKind) -> DesignParameterScope {
    DesignParameterScope::empty(
        &format!("{STREAM}:design-parameter-scope#{index}"),
        kind,
        index,
    )
}

fn feature(scope: &DesignParameterScope, operation: FeatureOperation) -> Feature {
    Feature {
        id: crate::record_ids::neutral_feature_id(scope),
        name: None,
        suppressed: None,
        definition: FeatureDefinition {
            operation,
            assembly: None,
            refine: None,
            fuzzy_tolerance: None,
        },
        placement: None,
        component: None,
        driven_by: None,
        unstated: None,
        native_ref: cadmpeg_ir::native::native_record_id(scope.id.clone()),
    }
}

/// A design with a stated Combine, a stated Split, and a stated Chamfer, each
/// complete in its operation.
fn fixture() -> (Records, Design) {
    let scopes = [
        scope(1, DesignFeatureKind::Combine),
        scope(2, DesignFeatureKind::Split),
        scope(3, DesignFeatureKind::Chamfer),
    ];
    let mut design = Design::default();
    for scope in &scopes {
        design
            .features
            .push(feature(scope, FeatureOperation::MaterialRemoval));
    }
    let records = Records {
        design_parameter_scopes: scopes.to_vec(),
        ..Default::default()
    };
    (records, design)
}

fn ids(design: &Design, at: &[usize]) -> BTreeSet<FeatureId> {
    at.iter()
        .map(|index| design.features[*index].id.clone())
        .collect()
}

/// The losses after a report of `incomplete` and `native` and a restate with
/// `cleared`.
fn restated(
    records: &Records,
    design: &Design,
    incomplete: &BTreeSet<FeatureId>,
    native: &BTreeSet<FeatureId>,
    cleared: &BTreeSet<FeatureId>,
) -> Vec<LossNote> {
    let reported = incomplete.union(native).cloned().collect();
    let mut losses = Vec::new();
    crate::design_v11::gaps::report(records, &[], design, &reported, [None; 2], &mut losses);
    let mut native = native.clone();
    crate::design_v11::restate_incomplete(
        records,
        design,
        (incomplete, &mut native),
        cleared,
        &mut losses,
    );
    losses
}

fn message(losses: &[LossNote]) -> Option<&str> {
    losses
        .iter()
        .find(|note| note.code == F3dLossCode::FeatureDefinitionIncomplete.kind())
        .map(|note| note.message.as_str())
}

#[test]
fn a_feature_whose_native_fields_all_resolve_leaves_the_count() {
    let (records, design) = fixture();
    let native = ids(&design, &[0, 1]);
    let losses = restated(
        &records,
        &design,
        &BTreeSet::new(),
        &native,
        &ids(&design, &[0]),
    );
    assert_eq!(
        message(&losses),
        Some("1 feature scope(s) have no complete neutral feature definition: Split=1.")
    );
}

#[test]
fn the_note_is_dropped_when_no_feature_stays_incomplete() {
    let (records, design) = fixture();
    let native = ids(&design, &[0]);
    let losses = restated(&records, &design, &BTreeSet::new(), &native, &native);
    assert_eq!(message(&losses), None);
}

#[test]
fn a_feature_whose_native_fields_partly_resolve_stays() {
    let (records, design) = fixture();
    let native = ids(&design, &[0, 1]);
    let losses = restated(
        &records,
        &design,
        &BTreeSet::new(),
        &native,
        &BTreeSet::new(),
    );
    assert_eq!(
        message(&losses),
        Some("2 feature scope(s) have no complete neutral feature definition: Combine=1, Split=1.")
    );
}

#[test]
fn a_feature_with_an_unread_or_unstated_operand_stays() {
    let (records, design) = fixture();
    let native = ids(&design, &[0]);
    let losses = restated(&records, &design, &native, &native, &native);
    assert_eq!(
        message(&losses),
        Some("1 feature scope(s) have no complete neutral feature definition: Combine=1.")
    );
}

#[test]
fn a_feature_marked_unstated_or_without_an_operation_stays() {
    let (records, mut design) = fixture();
    design.features[0].unstated = Some(Unstated::Members);
    design.features[1].definition.operation = FeatureOperation::unresolved(OperationFamily::Split);
    let native = ids(&design, &[0, 1]);
    let losses = restated(&records, &design, &BTreeSet::new(), &native, &native);
    assert_eq!(
        message(&losses),
        Some("2 feature scope(s) have no complete neutral feature definition: Combine=1, Split=1.")
    );
}

#[test]
fn a_cleared_feature_with_another_gap_stays_and_no_note_is_added() {
    let (records, design) = fixture();
    let incomplete = ids(&design, &[2]);
    let mut losses = restated(
        &records,
        &design,
        &incomplete,
        &BTreeSet::new(),
        &ids(&design, &[2]),
    );
    assert_eq!(
        message(&losses),
        Some("1 feature scope(s) have no complete neutral feature definition: Chamfer=1.")
    );
    losses.clear();
    crate::design_v11::restate_incomplete(
        &records,
        &design,
        (&BTreeSet::new(), &mut ids(&design, &[0])),
        &ids(&design, &[0]),
        &mut losses,
    );
    assert!(losses.is_empty());
}

#[test]
fn a_later_restate_does_not_count_again_a_feature_that_an_earlier_one_cleared() {
    let (records, design) = fixture();
    let mut native = ids(&design, &[0, 1]);
    let mut losses = Vec::new();
    crate::design_v11::gaps::report(&records, &[], &design, &native, [None; 2], &mut losses);
    crate::design_v11::restate_incomplete(
        &records,
        &design,
        (&BTreeSet::new(), &mut native),
        &ids(&design, &[0]),
        &mut losses,
    );
    assert_eq!(native, ids(&design, &[1]));
    crate::design_v11::restate_incomplete(
        &records,
        &design,
        (&BTreeSet::new(), &mut native),
        &ids(&design, &[1]),
        &mut losses,
    );
    assert!(native.is_empty());
    assert_eq!(message(&losses), None);
}
