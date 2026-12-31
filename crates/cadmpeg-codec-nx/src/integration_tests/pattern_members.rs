// SPDX-License-Identifier: Apache-2.0
//! End-to-end contract for the seeds and the members of patterns.

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::body::{PatternInstances, PatternSeeds};
use cadmpeg_ir::design::selection::{PickTarget, Picks};

use crate::test_support::decode_prt;

const CTC_03: &[u8] =
    include_bytes!("../../../../corpus/nist-pmi/nx/nist_ctc_03_asme1_nx1980_rc.prt");

#[test]
fn ctc_03_patterns_name_their_seeds_and_the_copies_of_each_instance() {
    let result = decode_prt(CTC_03.to_vec());
    let features = &result.ir().design.features;
    let labels = |ids: &[FeatureId]| {
        ids.iter()
            .map(|id| {
                let feature = features.iter().find(|feature| feature.id == *id);
                let name = feature.and_then(|feature| feature.name.as_deref());
                name.expect("a labeled feature")
            })
            .collect::<Vec<_>>()
    };
    let mut patterns = Vec::new();
    for feature in features {
        assert_ne!(feature.name.as_deref(), Some("Instance Feature"));
        let FeatureOperation::Pattern(pattern) = &feature.definition.operation else {
            continue;
        };
        let PatternSeeds::Features {
            features: seeds, ..
        } = &pattern.seeds
        else {
            panic!("a pattern of features");
        };
        let Picks::Named(seeds) = &seeds.picks else {
            panic!("named seeds");
        };
        let seeds = seeds
            .as_slice()
            .iter()
            .map(|seed| match &seed.target {
                PickTarget::FeatureResult(feature) => feature.clone(),
                other => panic!("the result of a feature: {other:?}"),
            })
            .collect::<Vec<_>>();
        let PatternInstances::Members(members) = &pattern.instances else {
            panic!("instances with features of their own");
        };
        let places = members
            .iter()
            .map(|member| {
                assert_eq!(labels(&member.features), labels(&seeds));
                member.index.0.clone()
            })
            .collect::<Vec<_>>();
        patterns.push((places, labels(&seeds)));
    }
    patterns.sort();
    let grid =
        |labels: &[&'static str]| (vec![vec![1, 0], vec![0, 1], vec![1, 1]], labels.to_vec());
    let hole = ["DATUM_CSYS", "SKETCH", "HOLE PACKAGE", "SIMPLE HOLE"];
    let on_face = [&["EXTRACT_FACE"], &hole[..]].concat();
    let between_planes = [
        &["EXTRACT_FACE", "EXTRACT_DATUM_PLANE", "EXTRACT_DATUM_PLANE"],
        &hole[..],
    ]
    .concat();
    assert_eq!(
        patterns,
        [
            (vec![vec![1], vec![2], vec![3]], between_planes),
            grid(&on_face),
            grid(&on_face),
        ]
    );
}
