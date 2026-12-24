// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;

use cadmpeg_core::nonblank_literal;

use super::{lowering_report, FreezeCut};
use crate::design::feature::{Driver, FeatureOperation};
use crate::design::ids::FeatureId;
use crate::design::names::CodecName;
use crate::document::CadIr;
use crate::report::export::LoweringOutcome;
use crate::test_support::bare_feature;

fn id(key: u32) -> FeatureId {
    FeatureId::mint(format!("test:model:feature#{key}")).unwrap()
}

/// A design whose features 2 and 3 are each driven by the one before.
fn design() -> CadIr {
    let mut ir = CadIr::empty();
    for key in 1..=4 {
        let mut feature = bare_feature(
            id(key),
            FeatureOperation::Native {
                kind: CodecName::new(&crate::codec_id!("test"), "step").unwrap(),
                marker: None,
                native_options: BTreeMap::new(),
                source_settings: BTreeMap::new(),
            },
        );
        if (2..=3).contains(&key) {
            feature.driven_by = Some(Driver::Feature(id(key - 1)));
        }
        ir.design.features.push(feature);
    }
    ir
}

fn cut(frozen: Vec<FeatureId>) -> FreezeCut {
    FreezeCut {
        targets: vec![nonblank_literal!("Stored")],
        trigger: id(3),
        frozen,
        downstream: vec![id(1), id(4)],
    }
}

#[test]
fn a_feature_is_frozen_kept_or_left_out() {
    let ir = design();
    let report = lowering_report(
        &ir,
        ir.design.features[..3].iter().map(|feature| {
            (
                feature,
                (feature.id != id(1)).then(|| vec![nonblank_literal!("Kept")]),
            )
        }),
        [cut(vec![id(3)])],
    )
    .unwrap();
    assert_eq!(
        report
            .features
            .iter()
            .map(|row| (
                row.source_feature.clone(),
                row.outcome,
                row.target_features.clone()
            ))
            .collect::<Vec<_>>(),
        [
            (id(1), LoweringOutcome::Omitted, vec![]),
            (
                id(2),
                LoweringOutcome::Editable,
                vec![nonblank_literal!("Kept")]
            ),
            (
                id(3),
                LoweringOutcome::Frozen,
                vec![nonblank_literal!("Stored")]
            ),
            (id(4), LoweringOutcome::Omitted, vec![]),
        ]
    );
}

/// The link from a frozen feature to one that stays editable is severed, and
/// what the editable one names is not. Only an editable feature is live.
#[test]
fn a_boundary_names_the_links_it_severs_and_what_stays_live() {
    let ir = design();
    let report = |kept: &[u32]| {
        lowering_report(
            &ir,
            ir.design.features.iter().map(|feature| {
                (
                    feature,
                    kept.iter()
                        .any(|key| feature.id == id(*key))
                        .then(|| vec![nonblank_literal!("Kept")]),
                )
            }),
            [cut(vec![id(3)]), cut(Vec::new())],
        )
        .unwrap()
        .freeze_boundaries
    };
    let [boundary]: [_; 1] = report(&[2, 4]).try_into().unwrap();
    assert_eq!(boundary.severed_features, [id(2)]);
    assert_eq!(boundary.live_downstream_features, [id(4)]);
    let [boundary]: [_; 1] = report(&[]).try_into().unwrap();
    assert_eq!(boundary.severed_features, [id(1), id(2)]);
    assert!(boundary.live_downstream_features.is_empty());
}
