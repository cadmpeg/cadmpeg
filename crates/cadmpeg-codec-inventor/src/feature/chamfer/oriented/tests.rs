// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::feature::node::Node;
use crate::feature::operation::operands::{ChamferSize, EdgeRead, UnreadChamfer};
use crate::feature::operation::{Operation, Operations};
use crate::feature::{
    edge_selection::{geometry::EdgeGeometry, historical::SelectedEdge},
    face_selection::{SelectedFace, Surface},
    tests::{test_feature, test_property},
    PmDcFeatureEnumFamily, PmDcFeaturePropertyKind,
};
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

fn context() -> DecodeContext<'static> {
    // The arena outlives every test context.
    let arena: &'static cadmpeg_core::decode::DecodeArena =
        Box::leak(Box::new(cadmpeg_core::decode::DecodeArena::new()));
    DecodeContext::from_root_bytes(&[], arena, &cadmpeg_core::decode::DecodePolicy::service())
        .expect("context")
        .0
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

#[test]
fn the_support_face_may_be_either_face_of_the_edge() {
    let (mut inventory, feature) = fixture();
    let key = (token(&inventory), FACE_SOURCE);
    inventory
        .edge_inputs
        .faces
        .get_mut(&key)
        .expect("face")
        .owners = vec![5, EDGE_FACES[1]];
    let projected = run(&inventory, &feature);
    assert!(matches!(
        group(&projected).1,
        ChamferSize::TwoDistances { .. }
    ));
}

#[test]
fn a_distance_angle_chamfer_resolves_its_support_face() {
    let (mut inventory, mut feature) = fixture();
    inventory.properties[2].edit(|payload| {
        if let PmDcFeaturePropertyKind::Enumeration { value, .. } = &mut payload.kind {
            *value = 1;
        }
    });
    let angle = InteriorAngle::try_from(Angle::new(SLOT_ANGLE).expect("angle")).expect("interior");
    if let Operation::Chamfer { size, .. } = &mut feature.operation {
        *size = ChamferSize::Unread {
            values: UnreadChamfer::DistanceAngle {
                distance: length(SLOT_FIRST),
                angle,
            },
            support: "support".to_owned(),
        };
    }
    let projected = run(&inventory, &feature);
    let (edges, size) = group(&projected);
    let face = face_selection::face_id(&token(&inventory), FACE_SOURCE).expect("face");
    assert!(
        matches!(size, ChamferSize::DistanceAngle { distance, angle: a, support }
        if *distance == length(SLOT_FIRST) && *a == angle && support.id == face)
    );
    assert!(matches!(edges, EdgeRead::Historical { .. }));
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
fn a_chamfer_with_several_edges_resolves_each_support_face() {
    let (mut inventory, feature) = fixture();
    with_second_edge(&mut inventory, [EDGE_FACES[0], 30]);
    let projected = run(&inventory, &feature);
    let (edges, size) = group(&projected);
    assert!(matches!(size, ChamferSize::TwoDistances { .. }));
    let EdgeRead::Historical { edges, .. } = edges else {
        panic!("historical edges")
    };
    assert_eq!(edges.len(), 2);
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

#[test]
fn every_missing_proof_of_the_support_side_keeps_the_native_group() {
    type Edit = fn(&mut FeatureInventory, &mut TestFeature);
    let edits: [(&str, Edit); 16] = [
        ("face selector stores state 2", |inventory, _| {
            let key = (token(inventory), FACE_SOURCE);
            inventory
                .edge_inputs
                .faces
                .get_mut(&key)
                .expect("selected")
                .state = 2;
        }),
        ("both faces of the edge own the selector", |inventory, _| {
            let key = (token(inventory), FACE_SOURCE);
            inventory
                .edge_inputs
                .faces
                .get_mut(&key)
                .expect("selected")
                .owners = vec![EDGE_FACES[0], EDGE_FACES[1]];
        }),
        ("no owner uses the edge", |inventory, _| {
            let key = (token(inventory), FACE_SOURCE);
            inventory
                .edge_inputs
                .faces
                .get_mut(&key)
                .expect("selected")
                .owners = vec![5, 6];
        }),
        ("edge has no face pair", |inventory, _| {
            let key = (token(inventory), EDGE_SOURCE);
            inventory
                .edge_inputs
                .historical
                .get_mut(&key)
                .expect("selected")
                .faces = None;
        }),
        ("edge has several owners", |inventory, _| {
            let key = (token(inventory), EDGE_SOURCE);
            inventory
                .edge_inputs
                .historical
                .get_mut(&key)
                .expect("selected")
                .owners = 2;
        }),
        ("edge item differs", |inventory, _| {
            let key = (token(inventory), EDGE_SOURCE);
            inventory
                .edge_inputs
                .historical
                .get_mut(&key)
                .expect("selected")
                .item = 3;
        }),
        ("face item differs", |inventory, _| {
            let key = (token(inventory), FACE_SOURCE);
            inventory
                .edge_inputs
                .faces
                .get_mut(&key)
                .expect("selected")
                .item = 7;
        }),
        ("face selector has three generators", |inventory, _| {
            let key = (token(inventory), FACE_SOURCE);
            inventory
                .edge_inputs
                .faces
                .get_mut(&key)
                .expect("selected")
                .generators = 3;
        }),
        (
            "face selector has an unshared generated-name family",
            |inventory, _| {
                let key = (token(inventory), FACE_SOURCE);
                inventory
                    .edge_inputs
                    .faces
                    .get_mut(&key)
                    .expect("selected")
                    .unshared_family = true;
            },
        ),
        ("edge selector is not joined", |inventory, _| {
            inventory.edge_inputs.historical.clear();
        }),
        ("face selector is not joined", |inventory, _| {
            inventory.edge_inputs.faces.clear();
        }),
        ("two edge selectors", |inventory, _| {
            inventory.properties[1].edit(|payload| {
                if let PmDcFeaturePropertyKind::EdgeItem {
                    index_references, ..
                } = &mut payload.kind
                {
                    *index_references = crate::pmdc::PmDcU32List::new(
                        2,
                        Some(crate::pmdc::PmDcListMetadata::U32([1, 0])),
                        vec![EDGE_SOURCE, EDGE_SOURCE + 1],
                    )
                    .expect("list");
                }
            });
        }),
        ("two face selectors", |inventory, _| {
            inventory.properties[5].edit(|payload| {
                if let PmDcFeaturePropertyKind::FaceItem { index_references } = &mut payload.kind {
                    *index_references = crate::pmdc::PmDcU32List::new(
                        2,
                        Some(crate::pmdc::PmDcListMetadata::U32([1, 0])),
                        vec![FACE_SOURCE, FACE_SOURCE + 1],
                    )
                    .expect("list");
                }
            });
        }),
        ("direction control is false", |_, feature| {
            if let Operation::Chamfer { flip, .. } = &mut feature.operation {
                *flip = false;
            }
        }),
        ("edge control is false", |inventory, _| {
            let control = inventory
                .properties
                .iter_mut()
                .find(|property| property.identity.record_ordinal == 80)
                .expect("control");
            control.edit(|payload| {
                if let PmDcFeaturePropertyKind::Boolean { value, .. } = &mut payload.kind {
                    *value = false;
                }
            });
        }),
        ("form is distance and angle", |inventory, _| {
            inventory.properties[2].edit(|payload| {
                if let PmDcFeaturePropertyKind::Enumeration { family, value, .. } =
                    &mut payload.kind
                {
                    assert_eq!(*family, PmDcFeatureEnumFamily::Chamfer);
                    *value = 1;
                }
            });
        }),
    ];
    for (label, edit) in edits {
        let (mut inventory, mut feature) = fixture();
        edit(&mut inventory, &mut feature);
        let projected = run(&inventory, &feature);
        assert_eq!(group(&projected).0, group(&feature).0, "{label}");
        assert!(
            matches!(
                group(&projected).1,
                ChamferSize::Unread {
                    values: UnreadChamfer::TwoDistances { .. },
                    ..
                }
            ),
            "{label}"
        );
    }
}

#[test]
fn a_chamfer_with_resolved_dimensions_is_not_rewritten() {
    let (inventory, mut feature) = fixture();
    if let Operation::Chamfer { size, .. } = &mut feature.operation {
        *size = ChamferSize::Equal(length(1.0));
    }
    let projected = run(&inventory, &feature);
    assert_eq!(group(&projected), group(&feature));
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
fn the_whole_projection_charges_no_orientation_note_for_a_joined_chamfer() {
    for repeated_attribute in [false, true] {
        let (mut inventory, _) = fixture();
        let key = (token(&inventory), FACE_SOURCE);
        inventory
            .edge_inputs
            .faces
            .get_mut(&key)
            .expect("selected")
            .repeated_attribute = repeated_attribute;
        let projection = whole_projection(inventory);
        assert!(matches!(
            chamfer_group(&projection).1,
            ChamferSize::TwoDistances { .. }
        ));
        assert!(matches!(
            chamfer_group(&projection).0,
            EdgeRead::Historical { .. }
        ));
        assert!(
            projection.edge_treatment_losses.is_empty(),
            "repeated={repeated_attribute}"
        );
        assert_eq!(
            projection.unresolved_features, 0,
            "repeated={repeated_attribute}"
        );
    }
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
