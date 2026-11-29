// SPDX-License-Identifier: Apache-2.0
use super::{apply, collect, BodyCenterScopes, FeatureCenterSlots, SlotOwner};
use crate::history::history_states::PlacedState;
use cadmpeg_ir::document::Model;
use cadmpeg_ir::features::evaluation::FeatureEvaluation;
use cadmpeg_ir::features::selections::{BodySelection, DistinctMembers};
use cadmpeg_ir::features::{Feature, FeatureDefinition, FeatureId, FeatureOperation};
use cadmpeg_ir::ids::{BodyId, ProductDefinitionId};
use cadmpeg_ir::products::{ProductDefinition, Storage};

const BLOB: &str = "shared.smbh";

fn body(slot: i64) -> BodyId {
    BodyId::mint(format!("f3d:brep/{BLOB}/brep:entity#{slot}")).unwrap()
}

fn definition(name: &str, slots: &[i64]) -> ProductDefinition {
    let mut definition = ProductDefinition::new(
        ProductDefinitionId::mint(format!("f3d:model:component#{name}")).unwrap(),
        Storage::Embedded,
    );
    definition.bodies = slots.iter().copied().map(body).collect();
    definition
}

fn feature(name: &str, ordinal: u64, owner: &str, properties: &[(&str, &str)]) -> Feature {
    let mut feature = Feature {
        product_definition: Some(
            ProductDefinitionId::mint(format!("f3d:model:component#{owner}")).unwrap(),
        ),
        id: FeatureId::mint(format!("test:model:feature#{name}")).unwrap(),
        ordinal,
        name: None,
        suppressed: None,
        dependencies: Default::default(),
        source_properties: Default::default(),
        source_tag: Some("Extrude".into()),
        source_text: None,
        source_content: Default::default(),
        evaluation: FeatureEvaluation::new(
            FeatureDefinition::Operation(FeatureOperation::BaseFeature {
                bodies: BodySelection::Native("native:scope".into()),
            }),
            DistinctMembers::default(),
        ),
        native_ref: None,
    };
    for (key, value) in properties {
        feature.source_properties.insert(
            cadmpeg_core::text::NonBlankString::new((*key).to_owned()).unwrap(),
            (*value).to_owned(),
        );
    }
    feature
}

fn property<'a>(feature: &'a Feature, key: &str) -> Option<&'a str> {
    feature
        .source_properties
        .iter()
        .find(|(name, _)| name.as_str() == key)
        .map(|(_, value)| value.as_str())
}

fn scopes(feature: &str, slots: Vec<(i64, SlotOwner)>) -> BodyCenterScopes {
    BodyCenterScopes {
        features: vec![FeatureCenterSlots {
            feature: FeatureId::mint(format!("test:model:feature#{feature}")).unwrap(),
            slots,
        }],
    }
}

/// Two components share one history. The second component's new body
/// lists the first component's body in its state.
fn two_component_model(properties: &[(&str, &str)]) -> Model {
    let mut model = Model::default();
    model.product_definitions = vec![definition("a", &[1]), definition("b", &[2])];
    model.features = vec![
        feature("first", 1, "a", &[("body_centers", "1:0,0,0")]),
        feature("second", 2, "b", properties),
    ];
    model
}

#[test]
fn body_centers_omit_bodies_of_another_product_definition() {
    let mut model = two_component_model(&[
        ("body_centers", "1:0,0,0;2:5,0,0"),
        ("body_centers_exact", "1,2"),
        ("body_centers_incomplete", "1"),
        ("affected_bodies", "2"),
    ]);
    let mut losses = Vec::new();
    apply(
        &mut model,
        &scopes(
            "second",
            vec![(1, SlotOwner::Body(body(1))), (2, SlotOwner::Body(body(2)))],
        ),
        &mut losses,
    );
    let second = &model.features[1];
    assert_eq!(property(second, "body_centers"), Some("2:5,0,0"));
    assert_eq!(property(second, "body_centers_exact"), Some("2"));
    assert_eq!(property(second, "body_centers_incomplete"), None);
    assert!(losses.is_empty());
}

#[test]
fn a_slot_without_a_model_body_takes_the_owner_of_its_first_holder() {
    let first = FeatureId::mint("test:model:feature#first").unwrap();
    let mut model = two_component_model(&[
        ("body_centers", "2:5,0,0;3:9,0,0;4:7,0,0"),
        ("affected_bodies", "2"),
    ]);
    model.features.push(feature("orphan", 0, "c", &[]));
    model.features[2].product_definition = None;
    let orphan = model.features[2].id.clone();
    let mut losses = Vec::new();
    apply(
        &mut model,
        &scopes(
            "second",
            vec![
                (2, SlotOwner::Body(body(2))),
                (3, SlotOwner::Creator(first)),
                (4, SlotOwner::Creator(orphan)),
            ],
        ),
        &mut losses,
    );
    assert_eq!(
        property(&model.features[1], "body_centers"),
        Some("2:5,0,0;4:7,0,0")
    );
    assert_eq!(
        losses
            .iter()
            .map(|note| note.code.clone())
            .collect::<Vec<_>>(),
        [crate::loss::F3dLossCode::HistoricalBodyCenterOwnerAssumed.kind()]
    );
}

#[test]
fn a_feature_keeps_the_bodies_it_changes_in_another_definition() {
    let mut model = two_component_model(&[
        ("body_centers", "1:0,0,0;2:5,0,0"),
        ("affected_bodies", "1,2"),
    ]);
    let mut losses = Vec::new();
    apply(
        &mut model,
        &scopes(
            "second",
            vec![(1, SlotOwner::Body(body(1))), (2, SlotOwner::Body(body(2)))],
        ),
        &mut losses,
    );
    assert_eq!(
        property(&model.features[1], "body_centers"),
        Some("1:0,0,0;2:5,0,0")
    );
    assert!(losses.is_empty());
}

#[test]
fn a_feature_without_a_product_owner_keeps_its_body_centers() {
    let mut model = two_component_model(&[("body_centers", "1:0,0,0;2:5,0,0")]);
    model.features[1].product_definition = None;
    let mut losses = Vec::new();
    apply(
        &mut model,
        &scopes(
            "second",
            vec![(1, SlotOwner::Body(body(1))), (2, SlotOwner::Body(body(2)))],
        ),
        &mut losses,
    );
    assert_eq!(
        property(&model.features[1], "body_centers"),
        Some("1:0,0,0;2:5,0,0")
    );
    assert!(losses.is_empty());
}

#[test]
fn collect_names_the_model_body_or_the_first_holder_of_each_slot() {
    let features = [
        feature("first", 1, "a", &[("body_centers", "1:0,0,0;3:1,0,0")]),
        feature(
            "second",
            2,
            "b",
            &[("body_centers", "1:0,0,0;3:1,0,0;2:5,0,0")],
        ),
    ];
    let history = crate::test_support::history::history(
        format!("f3d:Breps.BlobParts/BREP.{BLOB}:asm-history#0000000001"),
        0,
        None,
        false,
        Vec::new(),
    );
    let placed = |state_id| {
        Some(PlacedState {
            history: 0,
            state_id,
        })
    };
    let active = [1, 2].map(|slot| {
        let mut active = cadmpeg_ir::examples::unit_cube()
            .unwrap()
            .geometry
            .bodies
            .remove(0);
        active.id = body(slot);
        active
    });
    let scopes = collect(
        &features,
        &[history],
        &[placed(5), placed(6)],
        &active,
        None,
    );
    let second = &scopes.features[1];
    assert_eq!(
        second.slots,
        [
            (1, SlotOwner::Body(body(1))),
            (3, SlotOwner::Creator(features[0].id.clone())),
            (2, SlotOwner::Body(body(2))),
        ]
    );
}

#[test]
fn collect_reads_unqualified_bodies_of_a_history_without_a_brep_name() {
    let features = [
        feature("first", 1, "a", &[("body_centers", "1:0,0,0")]),
        feature("second", 2, "b", &[("body_centers", "1:0,0,0;2:5,0,0")]),
    ];
    let history = crate::test_support::history::history(
        "f3d:asm-history#0000000001".into(),
        0,
        None,
        false,
        Vec::new(),
    );
    let placed = |state_id| {
        Some(PlacedState {
            history: 0,
            state_id,
        })
    };
    let mut active = cadmpeg_ir::examples::unit_cube()
        .unwrap()
        .geometry
        .bodies
        .remove(0);
    active.id = BodyId::mint("f3d:brep:entity#1").unwrap();
    let scopes = collect(
        &features,
        &[history],
        &[placed(5), placed(6)],
        &[active],
        None,
    );
    assert_eq!(
        scopes.features[1].slots,
        [
            (
                1,
                SlotOwner::Body(BodyId::mint("f3d:brep:entity#1").unwrap())
            ),
            (2, SlotOwner::Creator(features[1].id.clone())),
        ]
    );
}

#[test]
fn a_body_that_no_definition_lists_stays_listed() {
    let mut model = two_component_model(&[("body_centers", "1:0,0,0;2:5,0,0;7:1,0,0")]);
    let mut losses = Vec::new();
    apply(
        &mut model,
        &scopes(
            "second",
            vec![
                (1, SlotOwner::Body(body(1))),
                (2, SlotOwner::Body(body(2))),
                (7, SlotOwner::Body(body(7))),
            ],
        ),
        &mut losses,
    );
    assert_eq!(
        property(&model.features[1], "body_centers"),
        Some("2:5,0,0;7:1,0,0")
    );
    assert_eq!(
        losses
            .iter()
            .map(|note| note.code.clone())
            .collect::<Vec<_>>(),
        [crate::loss::F3dLossCode::HistoricalBodyCenterOwnerAssumed.kind()]
    );
}

#[test]
fn collect_includes_bodies_that_have_no_centre() {
    let features = [feature(
        "first",
        1,
        "a",
        &[
            ("body_centers", "1:0,0,0"),
            ("body_centers_incomplete", "1;4"),
        ],
    )];
    let history = crate::test_support::history::history(
        format!("f3d:Breps.BlobParts/BREP.{BLOB}:asm-history#0000000001"),
        0,
        None,
        false,
        Vec::new(),
    );
    let scopes = collect(
        &features,
        &[history],
        &[Some(PlacedState {
            history: 0,
            state_id: 5,
        })],
        &[],
        None,
    );
    assert_eq!(
        scopes.features[0].slots,
        [
            (1, SlotOwner::Creator(features[0].id.clone())),
            (4, SlotOwner::Creator(features[0].id.clone())),
        ]
    );
}
