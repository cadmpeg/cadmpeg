// SPDX-License-Identifier: Apache-2.0
use super::*;

use cadmpeg_ir::design::feature::Feature;
use cadmpeg_ir::document::Design;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::Unstated;

use crate::design_v11::records::Records;
use crate::loss::F3dLossCode;

const STREAM: &str = "f3d:Design/BulkStream.dat";

fn scope(index: u32, kind: DesignFeatureKind) -> DesignParameterScope {
    DesignParameterScope::try_empty(
        &format!("{STREAM}:design-parameter-scope#{index}"),
        kind,
        index,
    )
    .unwrap()
}

fn feature(scope: &DesignParameterScope, operation: FeatureOperation) -> Feature {
    let mut feature = cadmpeg_test_support::design::bare_feature(
        crate::record_ids::neutral_feature_id(scope),
        operation,
    );
    feature.native_ref = cadmpeg_ir::native::native_record_id(scope.id.clone());
    feature
}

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

fn assert_records(losses: &[LossNote], records: &[u32]) {
    let message = message(losses).expect("incomplete definitions");
    assert_eq!(
        message
            .split_whitespace()
            .next()
            .unwrap()
            .parse::<usize>()
            .unwrap(),
        records.len()
    );
    for record in 1..=3 {
        let id = format!("{STREAM}:design-parameter-scope#{record}");
        assert_eq!(
            message.contains(&id),
            records.contains(&record),
            "{message}"
        );
    }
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
    assert_records(&losses, &[2]);
}

#[test]
fn a_feature_marked_unstated_or_without_an_operation_stays() {
    let (records, mut design) = fixture();
    design.features[0].unstated = Some(Unstated::Members);
    design.features[1].definition.operation = FeatureOperation::unresolved(OperationFamily::Split);
    let native = ids(&design, &[0, 1]);
    let losses = restated(&records, &design, &BTreeSet::new(), &native, &native);
    assert_records(&losses, &[1, 2]);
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

#[test]
fn incomplete_definitions_name_eight_scopes_and_keep_the_total_count() {
    let scopes = (1..=10)
        .map(|index| scope(index, DesignFeatureKind::Split))
        .collect::<Vec<_>>();
    let design = Design {
        features: scopes
            .iter()
            .map(|scope| feature(scope, FeatureOperation::unresolved(OperationFamily::Split)))
            .collect(),
        ..Default::default()
    };
    let records = Records {
        design_parameter_scopes: scopes.clone(),
        ..Default::default()
    };
    let losses = restated(
        &records,
        &design,
        &BTreeSet::new(),
        &BTreeSet::new(),
        &BTreeSet::new(),
    );
    let message = message(&losses).expect("incomplete definitions");
    assert_eq!(
        message
            .split_whitespace()
            .next()
            .unwrap()
            .parse::<usize>()
            .unwrap(),
        10
    );
    for (index, scope) in scopes.iter().enumerate() {
        assert_eq!(message.contains(&scope.id), index < 8, "{message}");
    }
}
