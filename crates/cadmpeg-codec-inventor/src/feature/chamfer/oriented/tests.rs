// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::feature::node::Node;
use crate::feature::operation::operands::{ChamferSize, EdgeRead, UnreadChamfer};
use crate::feature::operation::{Operation, Operations};
use crate::feature::{
    edge_selection::{geometry::EdgeGeometry, historical::SelectedEdge},
    face_selection::{SelectedFace, Surface},
    tests::{test_feature, test_property},
    PmDcFeaturePropertyKind,
};
use crate::test_support::context;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::units::UnitVector3;

/// Lengths of slots 2 and 3; the first is the larger one.
const SLOT_FIRST: f64 = 3.0;
const SLOT_SECOND: f64 = 2.0;
/// The slot-10 angle of a distance-angle chamfer.
const SLOT_ANGLE: f64 = 0.5;
const EDGE_SOURCE: u32 = 9;
const EDGE_SOURCE_TWO: u32 = 10;
const FACE_SOURCE: u32 = 9;
const EDGE_FACES: [i64; 2] = [21, 22];

fn point(x: f64) -> cadmpeg_ir::units::FinitePoint3 {
    cadmpeg_ir::units::FinitePoint3::new(Point3::new(x, 0.0, 0.0)).expect("point")
}

fn token(inventory: &FeatureInventory) -> String {
    inventory.features[0]
        .identity
        .segment_token
        .as_str()
        .to_owned()
}

/// An unequal two-distance chamfer of form 2 with one edge selector and one
/// support-face selector, both joined, and the native oriented group.
#[derive(Clone)]
struct TestFeature {
    node: Node,
    operation: Operation,
}

fn fixture() -> (FeatureInventory, TestFeature) {
    let (original, mut properties) = crate::feature::chamfer::tests::fixture(2);
    let mut slots = original
        .properties
        .references()
        .iter()
        .enumerate()
        .filter_map(|(slot, reference)| Some((slot, reference.record_ordinal()?)))
        .collect::<Vec<_>>();
    for (slot, ordinal, value) in [(6, 80, true), (9, 81, false)] {
        slots.push((slot, ordinal));
        properties.push(test_property(
            ordinal,
            PmDcFeaturePropertyKind::Boolean {
                name: String::new(),
                name_value: 0,
                value,
            },
        ));
    }
    // The result-body collection of slot 11 holds one surface body.
    slots.push((11, 90));
    properties.push(test_property(
        90,
        PmDcFeaturePropertyKind::References {
            family: crate::feature::PmDcFeatureReferenceFamily::ObjectCollection,
            items: crate::feature::tests::reference_list(&[92]),
        },
    ));
    properties.push(test_property(
        91,
        PmDcFeaturePropertyKind::SurfaceBody {
            body: crate::feature::tests::reference(0),
        },
    ));
    let source = test_feature(
        original.identity.record_ordinal,
        original.properties.references().len(),
        &slots,
    );
    let label = crate::feature::fillet::tests::label(true);
    let feature = TestFeature {
        node: Node::feature(&source.identity, source.id(), 0, Some(&label)).expect("feature"),
        operation: Operation::Chamfer {
            edges: EdgeRead::Native(source.id()),
            size: ChamferSize::Unread {
                values: UnreadChamfer::TwoDistances {
                    first: length(SLOT_FIRST),
                    second: length(SLOT_SECOND),
                },
                support: "support".to_owned(),
            },
            flip: true,
        },
    };
    let mut inventory = FeatureInventory {
        features: vec![source],
        properties,
        labels: vec![label],
        ..FeatureInventory::default()
    };
    let token = token(&inventory);
    inventory.edge_inputs.historical.insert(
        (token.clone(), EDGE_SOURCE),
        SelectedEdge {
            owner: 1,
            owners: 1,
            item: 2,
            geometry: EdgeGeometry {
                start: point(0.0),
                end: point(2.0),
                interior: point(1.0),
                tangent: UnitVector3::X_AXIS,
            },
            faces: Some(EDGE_FACES),
            qualifier_assumed: false,
            fitted: false,
        },
    );
    inventory.edge_inputs.faces.insert(
        (token, FACE_SOURCE),
        SelectedFace {
            schema: 42,
            owner: 5,
            owners: vec![5, EDGE_FACES[0]],
            generators: 1,
            repeated_attribute: false,
            qualifier_assumed: false,
            unshared_family: false,
            form: face_selection::SelectorForm::Direct,
            item: 6,
            surface: Surface::Plane,
            state: -1,
            feature_sources: Vec::new(),
            sample: None,
        },
    );
    (inventory, feature)
}

fn run(inventory: &FeatureInventory, feature: &TestFeature) -> TestFeature {
    let mut operations =
        Operations::from([(feature.node.record.clone(), feature.operation.clone())]);
    project(
        &context(),
        std::slice::from_ref(&feature.node),
        &mut operations,
        inventory,
        |token, reference| {
            inventory.properties.iter().find(|property| {
                property.identity.segment_token.as_str() == token
                    && Some(property.identity.record_ordinal) == reference.record_ordinal()
            })
        },
        |_, slot| match slot {
            2 => Length::new(SLOT_FIRST),
            3 => Length::new(SLOT_SECOND),
            _ => None,
        },
        |_, slot| {
            if slot == 10 {
                Angle::new(SLOT_ANGLE)
            } else {
                None
            }
        },
    )
    .expect("projection");
    TestFeature {
        node: feature.node.clone(),
        operation: operations.remove(&feature.node.record).expect("operation"),
    }
}

fn group(feature: &TestFeature) -> (&EdgeRead, &ChamferSize) {
    let Operation::Chamfer { edges, size, .. } = &feature.operation else {
        panic!("chamfer")
    };
    (edges, size)
}

fn length(value: f64) -> PositiveLength {
    PositiveLength::new(value).expect("length")
}

#[test]
fn the_first_distance_is_slot_two_on_the_support_face_and_the_second_is_slot_three() {
    for repeated_attribute in [false, true] {
        let (mut inventory, feature) = fixture();
        let key = (token(&inventory), FACE_SOURCE);
        inventory
            .edge_inputs
            .faces
            .get_mut(&key)
            .expect("face")
            .repeated_attribute = repeated_attribute;
        let projected = run(&inventory, &feature);
        let (edges, size) = group(&projected);
        let token = token(&inventory);
        let face = face_selection::face_id(&token, FACE_SOURCE).expect("face");
        assert!(
            matches!(size, ChamferSize::TwoDistances { first, second, support }
                if *first == length(SLOT_FIRST)
                    && *second == length(SLOT_SECOND)
                    && support.id == face),
            "repeated={repeated_attribute}"
        );
        let EdgeRead::Historical { edges, native } = edges else {
            panic!("historical edges")
        };
        assert_eq!(native, &inventory.properties[0].id());
        assert_eq!(
            edges[0].id,
            historical::edge_id(&token, EDGE_SOURCE).expect("edge")
        );
        assert_eq!(edges[0].sample.interior, point(1.0));
    }
}

/// Adds a second joined edge item whose edge holds exactly one matched owner
/// of the support selector among its two faces.
fn with_second_edge(inventory: &mut FeatureInventory, faces: [i64; 2]) {
    inventory.properties.push(test_property(
        7,
        PmDcFeaturePropertyKind::EdgeItem {
            index_references: crate::pmdc::PmDcU32List::new(
                2,
                Some(crate::pmdc::PmDcListMetadata::U32([1, 0])),
                vec![EDGE_SOURCE_TWO],
            )
            .expect("list"),
            index_reference_value: -1,
            value: 0,
        },
    ));
    inventory.properties[0].edit(|payload| {
        if let PmDcFeaturePropertyKind::References { items, .. } = &mut payload.kind {
            *items = crate::feature::tests::reference_list(&[3, 8]);
        }
    });
    let token = token(inventory);
    let first = inventory
        .edge_inputs
        .historical
        .get(&(token.clone(), EDGE_SOURCE))
        .expect("edge")
        .clone();
    inventory.edge_inputs.historical.insert(
        (token, EDGE_SOURCE_TWO),
        SelectedEdge {
            item: 7,
            faces: Some(faces),
            ..first
        },
    );
}

#[test]
fn an_edge_without_the_support_face_keeps_the_whole_chamfer_native() {
    let (mut inventory, feature) = fixture();
    with_second_edge(&mut inventory, [EDGE_FACES[1], 30]);
    let projected = run(&inventory, &feature);
    assert_eq!(group(&projected).0, group(&feature).0);
    assert!(matches!(
        group(&projected).1,
        ChamferSize::Unread {
            values: UnreadChamfer::TwoDistances { .. },
            ..
        }
    ));
}

/// Projects the fixture through the whole feature projection, with the
/// lengths of slots 2 and 3 as parameters.
fn whole_projection(inventory: FeatureInventory) -> crate::feature::FeatureProjection {
    use crate::feature::tests::{neutral_parameter, raw_parameter};
    let raw = vec![raw_parameter(49), raw_parameter(50)];
    let neutral = [
        neutral_parameter(
            &raw[0],
            crate::design::ParameterValue::Length(Length::new(SLOT_FIRST).expect("length")),
        ),
        neutral_parameter(
            &raw[1],
            crate::design::ParameterValue::Length(Length::new(SLOT_SECOND).expect("length")),
        ),
    ];
    crate::feature::fillet::tests::project_inventory_fixture(inventory, raw, &neutral)
}

fn chamfer_group(projection: &crate::feature::FeatureProjection) -> (&EdgeRead, &ChamferSize) {
    let [node] = projection.nodes.as_slice() else {
        panic!("one feature")
    };
    let Operation::Chamfer { edges, size, .. } =
        projection.operations.get(&node.record).expect("operation")
    else {
        panic!("chamfer")
    };
    (edges, size)
}

#[test]
fn the_whole_projection_charges_the_orientation_note_for_a_chamfer_that_stays_native() {
    let (mut inventory, _) = fixture();
    inventory.edge_inputs.historical.clear();
    let projection = whole_projection(inventory);
    assert!(matches!(
        chamfer_group(&projection).1,
        ChamferSize::Unread {
            values: UnreadChamfer::TwoDistances { .. },
            ..
        }
    ));
    assert!(matches!(chamfer_group(&projection).0, EdgeRead::Native(_)));
    let [loss] = projection.edge_treatment_losses.as_slice() else {
        panic!("one orientation note")
    };
    assert_eq!(loss.code.local_code(), "feature.chamfer-operands-native");
    assert!(loss.message.contains("support-side ownership"));
    assert_eq!(projection.unresolved_features, 1);
}
