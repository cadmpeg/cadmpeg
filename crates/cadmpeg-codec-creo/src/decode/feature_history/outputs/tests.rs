// SPDX-License-Identifier: Apache-2.0

use super::FeatureOutputIndex;

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::topology::{Body, BodyKind};
use std::collections::BTreeMap;

use crate::decode::feature_record::FeatureRecord;
use crate::decode::operation::{Operand, Operation, Thicken};
use crate::decode::source_carriers::SourceUnitCarriers;

/// A feature whose operand is a face of the result of feature 50.
fn thickened_feature() -> SourceUnitCarriers {
    let id = |id| cadmpeg_ir::design::ids::FeatureId::mint(id).expect("identity grammar");
    let mut carriers = SourceUnitCarriers::default();
    carriers
        .admit_feature(FeatureRecord::new(
            id("creo:model:feature#10"),
            Operation::Thicken(Thicken {
                faces: Operand::generated(
                    vec![(id("creo:model:feature#50"), 7)],
                    "creo:generated-face#7".to_string(),
                ),
                offset: None,
            }),
        ))
        .expect("feature admission");
    carriers
}

#[test]
fn suffix_refresh_follows_an_earlier_producers_generated_input() {
    let scan = crate::test_support::empty_container_scan();
    let mut ir = CadIr::empty();
    let body = BodyId::mint("creo:feature:extrusion#50:body".to_string()).unwrap();
    ir.geometry.bodies.push(Body {
        id: body.clone(),
        kind: BodyKind::Solid,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    });
    let mut carriers = thickened_feature(); // 10 consumes 50.
    let mut positions = BTreeMap::new();
    assert!(!FeatureOutputIndex::index_features(
        &mut positions,
        carriers.features(),
        0
    ));
    let id = |id| cadmpeg_ir::design::ids::FeatureId::mint(id).unwrap();
    carriers
        .admit_feature(FeatureRecord::new(
            id("creo:model:feature#20"),
            Operation::Thicken(Thicken {
                faces: Operand::generated(
                    vec![(id("creo:model:feature#10"), 8)],
                    "creo:generated-face#8".to_string(),
                ),
                offset: None,
            }),
        ))
        .unwrap();
    assert!(!FeatureOutputIndex::index_features(
        &mut positions,
        carriers.features(),
        1
    ));
    let index = FeatureOutputIndex::new(&scan, &ir);
    let outputs = index
        .outputs_of_each_from(carriers.features(), &positions, 1)
        .unwrap();
    assert_eq!(outputs, vec![Some(vec![body])]);
}

/// Thicken features that each consume the results of the features they name.
fn consuming_features(consumers: &[(u32, &[u32])]) -> Vec<FeatureRecord> {
    let id = |id: u32| {
        cadmpeg_ir::design::ids::FeatureId::mint(format!("creo:model:feature#{id}"))
            .expect("identity grammar")
    };
    consumers
        .iter()
        .map(|(consumer, producers)| {
            FeatureRecord::new(
                id(*consumer),
                Operation::Thicken(Thicken {
                    faces: Operand::generated(
                        producers
                            .iter()
                            .map(|&producer| (id(producer), 7))
                            .collect(),
                        format!("creo:generated-face#{consumer}"),
                    ),
                    offset: None,
                }),
            )
        })
        .collect()
}

fn extrusion_body(feature_id: u32) -> Body {
    Body {
        id: BodyId::mint(format!("creo:feature:extrusion#{feature_id}:body"))
            .expect("identity grammar"),
        kind: BodyKind::Solid,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    }
}

#[test]
fn shared_producers_are_walked_once_per_query() {
    const LAYERS: u32 = 60;
    let producers = (0..LAYERS)
        .map(|layer| [2 * layer + 3, 2 * layer + 4])
        .collect::<Vec<_>>();
    let mut consumers = Vec::new();
    for (layer, next) in (0..LAYERS).zip(&producers) {
        let next = next.as_slice();
        consumers.push((2 * layer + 1, next));
        consumers.push((2 * layer + 2, next));
    }
    let features = consuming_features(&consumers);
    let scan = crate::test_support::empty_container_scan();
    let mut ir = CadIr::empty();
    ir.geometry.bodies.extend([
        extrusion_body(2 * LAYERS + 2),
        extrusion_body(2 * LAYERS + 1),
    ]);
    let expected = vec![
        ir.geometry.bodies[1].id.clone(),
        ir.geometry.bodies[0].id.clone(),
    ];
    assert_eq!(
        FeatureOutputIndex::new(&scan, &ir)
            .output_bodies(&features, 1)
            .expect("compute the feature output bodies"),
        expected
    );
}

#[test]
fn a_long_chain_of_consuming_features_has_the_bodies_of_each_link() {
    const LINKS: u32 = 1_000;
    let links: Vec<(u32, [u32; 1])> = (1..LINKS).map(|id| (id, [id + 1])).collect();
    let consumers: Vec<(u32, &[u32])> = links
        .iter()
        .map(|(id, consumed)| (*id, &consumed[..]))
        .collect();
    let features = consuming_features(&consumers);
    let scan = crate::test_support::empty_container_scan();
    let mut ir = CadIr::empty();
    ir.geometry
        .bodies
        .extend([extrusion_body(1), extrusion_body(LINKS)]);
    assert_eq!(
        FeatureOutputIndex::new(&scan, &ir)
            .output_bodies(&features, 1)
            .expect("compute the feature output bodies"),
        [extrusion_body(1).id, extrusion_body(LINKS).id]
    );
}

#[test]
fn outputs_of_a_producer_cycle_do_not_depend_on_query_order() {
    // 1 and 2 consume each other; 3 consumes both, and 2 also consumes 4.
    let features = consuming_features(&[(1, &[2]), (2, &[1, 4]), (3, &[1, 2]), (4, &[])]);
    let scan = crate::test_support::empty_container_scan();
    let mut ir = CadIr::empty();
    ir.geometry.bodies.extend((1..=4).map(extrusion_body));
    let index = FeatureOutputIndex::new(&scan, &ir);
    let mut positions = BTreeMap::new();
    FeatureOutputIndex::index_features(&mut positions, &features, 0);
    let outputs = index
        .outputs_of_each_from(&features, &positions, 0)
        .expect("compute the feature output bodies");
    let bodies = |ids: &[u32]| {
        Some(
            ids.iter()
                .map(|&id| extrusion_body(id).id)
                .collect::<Vec<_>>(),
        )
    };
    assert_eq!(
        outputs,
        vec![
            bodies(&[1, 2, 4]),
            bodies(&[2, 1, 4]),
            bodies(&[3, 1, 2, 4]),
            bodies(&[4]),
        ]
    );
}
