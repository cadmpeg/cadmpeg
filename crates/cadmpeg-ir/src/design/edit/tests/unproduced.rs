// SPDX-License-Identifier: Apache-2.0
//! Which bodies a history leaves unproduced, and that a configuration exchange
//! keeps them.

use super::*;
use cadmpeg_core::serde_erase::json;

#[test]
fn switching_configurations_preserves_unproduced_bodies_and_their_records() {
    let mut document = configured();
    document.design.scopes[0].unproduced.insert(id("body", 9));
    document.model.product_definitions[0]
        .bodies
        .push(id("body", 9));
    document
        .geometry
        .regions
        .push(Region::new(id("region", 9), id("body", 9), Vec::new()));
    let native: NameEntry = json::from_value(json!({
        "native": {"codec": "test", "value": {"kind": "text", "value": "unproduced"}}
    }))
    .unwrap();
    let mut names = document.design.names.entries().clone();
    names.insert(EntityRef::Body(id("body", 9)), native.clone());
    document.design.names = names.into();
    document
        .set_active_configuration(&definition(), &configuration(2))
        .unwrap();
    assert_eq!(
        document.design.scopes[0].unproduced,
        BTreeSet::from([id("body", 9)])
    );
    assert!(document.geometry.bodies.contains(&body(9)));
    assert!(document
        .geometry
        .regions
        .iter()
        .any(|region| region.id == id("region", 9)));
    assert!(document.model.product_definitions[0]
        .bodies
        .contains(&id("body", 9)));
    assert_eq!(
        document
            .design
            .names
            .entries()
            .get(&EntityRef::Body(id("body", 9))),
        Some(&native)
    );
    assert!(document
        .design
        .evaluations
        .iter()
        .filter_map(|evaluation| evaluation.content.as_ref())
        .all(|content| content
            .delta
            .records
            .bodies
            .iter()
            .all(|body| body.id != id("body", 9))));
}

#[test]
fn a_history_that_cannot_change_a_state_leaves_its_bodies_unproduced() {
    let body: BodyId = id("body", 1);
    let separated = |change: &dyn Fn(&mut CadIr)| {
        let mut document = timeline();
        document.design.scopes[0].current[0].bodies = vec![body.clone()];
        change(&mut document);
        document.separate_unproduced_bodies();
        let scope = &document.design.scopes[0];
        let current = scope.current[0].bodies.contains(&body);
        assert_ne!(current, scope.unproduced.contains(&body));
        !current
    };
    let suppress = |document: &mut CadIr, features: &[usize]| {
        for feature in features {
            document.design.features[*feature].suppressed = Some(Dimension::Literal(true));
        }
    };
    assert!(!separated(&|_| ()));
    assert!(!separated(&|document| suppress(document, &[1])));
    assert!(separated(&|document| suppress(document, &[1, 2])));
    // The features that can make a body stand behind the rollback bar.
    assert!(separated(&|document| {
        let Container::Ordered { rollback, .. } = &mut document.design.containers[0] else {
            panic!("a timeline")
        };
        *rollback = Some(Rollback::Before(Member::Feature(feature(2))));
    }));
    // A feature that the scope leaves out can have made the body.
    assert!(!separated(&|document| {
        suppress(document, &[1, 2]);
        document.design.scopes[0].unstated = Some(crate::topology::Unstated::Members);
    }));
}
