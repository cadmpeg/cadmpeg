// SPDX-License-Identifier: Apache-2.0
use std::collections::BTreeSet;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::CodecError;

use super::{
    Attribute, Constraints, Element, ElementName, Geometry, Pair, PairKind, Relation, Step,
};
use crate::families::named_carrier::NamedCarrier;
use crate::native::named_records::NamedRecords;
use crate::native::object_layer::ObjectLayer;
use crate::product::graph;
use crate::product::tests::graph_structure;
use crate::test_support::test_constraint::{
    product, Carrier, Family, Stored, NESTED_LINK, NESTED_PIN,
};
use crate::test_support::with_service_context;

const ORIENTATION: &str = "CstAttr_Orientation";

fn plane(instance: u32, name: &'static str) -> Family {
    let carrier = Carrier::Plane {
        origin: [1.0, 2.0, 3.0],
        side: -1,
    };
    (name, vec![instance], carrier)
}

fn line(instance: u32, name: &'static str) -> Family {
    let carrier = Carrier::Line {
        origin: [1.0, 2.0, 3.0],
        direction: [0.0, 1.0, 0.0],
    };
    (name, vec![instance], carrier)
}

fn constraints(owner: u32, stored: &Stored, families: &[Family]) -> Constraints {
    graph_structure(&product(owner, stored, families))
        .expect("product structure")
        .constraints
}

fn relation(owner: u32, stored: &Stored, families: &[Family]) -> Option<Relation> {
    let mut constraints = constraints(owner, stored, families);
    assert_eq!(constraints.unread, u64::from(constraints.stated.is_empty()));
    constraints
        .stated
        .pop()
        .map(|constraint| constraint.relation)
}

fn pair_kind(stored: &Stored, families: &[Family]) -> Option<PairKind> {
    match relation(2, stored, families)? {
        Relation::Pair(pair) => Some(pair.kind),
        other => panic!("not a pair: {other:?}"),
    }
}

fn planes() -> [Family; 2] {
    [plane(3, "_Reference"), plane(5, "_Related")]
}

#[test]
fn the_type_number_names_the_relation_in_both_identity_forms() {
    let mut offset = Stored::of_type(2, &[(ORIENTATION, 2)]);
    offset.value = Some(-7.5);
    let mut angle = Stored::of_type(11, &[]);
    angle.value = Some(30.0);
    let coincidence = Stored::of_type(4, &[]);
    let wide = |number| Stored::of_type(0, &[]).with_wide_type(number);
    for (stored, kind) in [
        (offset, Some(PairKind::Offset(-7.5))),
        (angle, Some(PairKind::Angle(30.0))),
        (coincidence, Some(PairKind::Coincidence)),
        (Stored::of_type(7, &[]), Some(PairKind::Contact)),
        (Stored::of_type(13, &[]), Some(PairKind::Parallelism)),
        (wide([0xd3, 0xd6]), Some(PairKind::Coincidence)),
        (wide([0xda, 0x02]), Some(PairKind::Contact)),
        (Stored::of_type(15, &[]), Some(PairKind::Perpendicularity)),
        (wide([0xd7, 0xcf]), Some(PairKind::Coincidence)),
        (Stored::of_type(6, &[]), Some(PairKind::Coincidence)),
        (Stored::of_type(10, &[]), None),
        (Stored::of_type(14, &[]), None),
        (Stored::of_type(2, &[]), None),
    ] {
        assert_eq!(pair_kind(&stored, &planes()), kind);
    }
}

#[test]
fn an_element_has_the_path_the_side_and_the_carrier_of_its_connector() {
    let stored = Stored::of_type(4, &[(ORIENTATION, 3), ("mode", 1)]);
    let families = [plane(3, "_Reference"), line(5, "_Related")];
    let Some(Relation::Pair(pair)) = relation(2, &stored, &families) else {
        panic!("pair");
    };
    assert_eq!(
        (pair.orientation, pair.mode),
        (Attribute::Integer(3), Attribute::Integer(1))
    );
    let [first, second] = &pair.elements;
    assert_eq!(first.path, [Step::Stored(3)]);
    let Geometry::Read {
        carrier: NamedCarrier::Plane(plane),
        reversed: true,
    } = first.geometry
    else {
        panic!("a reversed plane");
    };
    assert_eq!([plane.origin().get().x, plane.origin().get().z], [1.0, 3.0]);
    assert_eq!(plane.frame().axis().as_raw().z, 1.0);
    assert_eq!(second.path, [Step::Stored(5)]);
    let Geometry::Read {
        carrier: NamedCarrier::Line { direction, .. },
        reversed: false,
    } = second.geometry
    else {
        panic!("a line");
    };
    assert_eq!(direction.as_raw().y, 1.0);
}

#[test]
fn a_nested_component_has_a_step_for_each_instance() {
    let stored = Stored::of_type(4, &[]);
    let families = [
        plane(NESTED_PIN, "_Reference"),
        plane(NESTED_LINK, "_Related"),
    ];
    let Some(Relation::Pair(pair)) = relation(2, &stored, &families) else {
        panic!("pair");
    };
    let paths = pair.elements.map(|element| element.path);
    assert_eq!(paths[0], [Step::Stored(7), Step::Stored(10)]);
    assert_eq!(paths[1], [Step::Stored(3), Step::Linked(2)]);
}

#[test]
fn a_constraint_without_the_value_zero_for_its_activity_is_active() {
    for (integers, active) in [
        (vec![], true),
        (vec![("Activity", 1)], true),
        (vec![("Activity", 0)], false),
    ] {
        let read = constraints(2, &Stored::of_type(4, &integers), &planes());
        assert_eq!(read.stated[0].is_active(), active);
        assert_eq!(read.stated[0].name.as_deref(), Some("Constraint.1"));
    }
}

fn pair(owner: u32, stored: &Stored, families: &[Family]) -> Pair {
    match relation(owner, stored, families) {
        Some(Relation::Pair(pair)) => *pair,
        other => panic!("not a pair: {other:?}"),
    }
}

/// A contact of a curved face has a face that is not a plane.
#[test]
fn a_contact_along_a_line_or_at_a_point_is_a_tangency() {
    let families = [
        plane(3, "_Reference"),
        ("_Related", vec![5], Carrier::Missing),
    ];
    for (number, assumed) in [(9, Some(9)), (10, None), (17, Some(17))] {
        let pair = pair(2, &Stored::of_type(number, &[]), &families);
        assert_eq!(
            (pair.kind, pair.assumed_type),
            (PairKind::Tangency, assumed)
        );
    }
}

#[test]
fn a_fix_grounds_an_own_component_and_holds_another_one() {
    const REFERENCE: &str = "CstAttr_Reference";
    let held = |path: &[Step], reference| {
        Some(Relation::Held {
            path: path.to_vec(),
            reference: Attribute::Integer(reference),
        })
    };
    let nested = [Step::Stored(7), Step::Stored(10)];
    let family = |instances: &[u32]| [("_Reference", instances.to_vec(), Carrier::Missing)];
    for (integers, instances, relation) in [
        (vec![(REFERENCE, 0)], vec![3], Some(Relation::Fix(3))),
        (vec![(REFERENCE, 1)], vec![3], None),
        (
            vec![(REFERENCE, 1), ("Activity", 0)],
            vec![3],
            held(&[Step::Stored(3)], 1),
        ),
        (vec![(REFERENCE, 0)], vec![NESTED_PIN], held(&nested, 0)),
        (vec![(REFERENCE, 0)], vec![], held(&[], 0)),
    ] {
        let stored = Stored::of_type(16, &integers);
        assert_eq!(self::relation(2, &stored, &family(&instances)), relation);
    }
}

#[test]
fn the_children_of_a_fix_together_are_two_or_more_components() {
    let mut stored = Stored::of_type(0, &[]);
    stored.class = "AsmBloc";
    let family = |instances: &[u32]| ("_Children", instances.to_vec(), Carrier::Missing);
    assert_eq!(
        relation(2, &stored, &[family(&[3, 5])]),
        Some(Relation::Together(vec![
            vec![Step::Stored(3)],
            vec![Step::Stored(5)]
        ]))
    );
    assert_eq!(relation(2, &stored, &[family(&[3])]), None);
}

/// The document of the component stores the elements of such a constraint.
#[test]
fn a_constraint_of_an_instance_repeats_one_of_its_component() {
    let stored = Stored::of_type(4, &[]);
    let families = [
        ("_Reference", vec![NESTED_LINK], Carrier::Unlinked),
        ("_Related", vec![NESTED_LINK], Carrier::Unlinked),
    ];
    let read = constraints(3, &stored, &families);
    let [constraint] = read.stated.as_slice() else {
        panic!("one constraint");
    };
    assert_eq!(constraint.definition, 2);
    assert_eq!(constraint.within, [Step::Stored(3)]);
    let Relation::Pair(pair) = &constraint.relation else {
        panic!("pair");
    };
    for element in &pair.elements {
        assert_eq!(element.path, [Step::Stored(3), Step::Linked(2)]);
        assert_eq!(element.geometry, Geometry::Unstated);
        assert!(matches!(element.name, Some(ElementName::OwnConnector(_))));
    }
    assert_eq!(relation(3, &stored, &planes()), None);
}

#[test]
fn a_family_without_a_connector_has_lost_its_element() {
    let lost = Element {
        path: Vec::new(),
        name: None,
        point: None,
        geometry: Geometry::Unstated,
    };
    for carrier in [Carrier::Unlinked, Carrier::Published(""), Carrier::Unnamed] {
        let families = [plane(3, "_Reference"), ("_Related", vec![], carrier)];
        let pair = pair(2, &Stored::of_type(4, &[]), &families);
        assert_eq!(pair.elements[1], lost);
    }
}

/// The names of the instances give the component. The document of a component
/// stores the instances inside it.
#[test]
fn a_published_element_has_the_path_that_its_name_states() {
    let pin = cadmpeg_core::text::NonBlankString::new("Pin.1").expect("a name");
    for (name, path) in [
        ("Bolt.1!Pin.1!Seat", [Step::Stored(3), Step::Named(pin)]),
        ("Hinge.1!Pin.1!Seat", [Step::Stored(7), Step::Stored(10)]),
    ] {
        let families = [
            plane(5, "_Reference"),
            ("_Related", vec![], Carrier::Published(name)),
        ];
        let pair = pair(2, &Stored::of_type(4, &[]), &families);
        let element = &pair.elements[1];
        assert_eq!(element.path, path);
        let seat = cadmpeg_core::text::NonBlankString::new("Seat").expect("a name");
        assert_eq!(element.name, Some(ElementName::Publication(seat)));
    }
}

#[test]
fn an_element_states_which_geometry_the_document_has() {
    let origin = [1.0, 2.0, 3.0];
    for (carrier, unread, unsided) in [
        (Carrier::Missing, 1, 0),
        (Carrier::Row { origin }, 0, 1),
        (Carrier::Unlinked, 0, 0),
        (Carrier::Foreign, 0, 0),
    ] {
        let families = [plane(3, "_Reference"), ("_Related", vec![5], carrier)];
        let read = constraints(2, &Stored::of_type(4, &[]), &families);
        assert_eq!(read.stated.len(), 1);
        assert_eq!(
            [
                read.elements(|geometry| *geometry == Geometry::Unread),
                read.elements(|geometry| matches!(geometry, Geometry::Unsided(_))),
            ],
            [unread, unsided]
        );
    }
}

/// The instance of a component lists a copy of each connector that the
/// component has. The original connector has the proxy.
#[test]
fn a_repeated_connector_takes_the_geometry_of_its_original() {
    let origin = [1.0, 2.0, 3.0];
    let families = [
        plane(3, "_Reference"),
        ("_Related", vec![NESTED_PIN], Carrier::Copied { origin }),
    ];
    let pair = pair(2, &Stored::of_type(4, &[]), &families);
    let element = &pair.elements[1];
    assert_eq!(element.path, [Step::Stored(7), Step::Stored(10)]);
    let Geometry::Read {
        carrier: NamedCarrier::Plane(plane),
        reversed: false,
    } = element.geometry
    else {
        panic!("a plane");
    };
    assert_eq!(plane.origin().get().y, 2.0);
    assert!(matches!(element.name, Some(ElementName::Identity(_))));
}

#[test]
fn a_connection_of_an_assembly_feature_is_no_constraint() {
    let families = [("Assy_Symmetry_Plane", vec![3], Carrier::Unlinked)];
    let read = constraints(2, &Stored::of_type(4, &[]), &families);
    assert!(read.stated.is_empty());
    assert_eq!((read.unread, read.feature_inputs), (0, 1));
}

/// Each entity limit below the need of the reading refuses at one charge.
#[test]
fn the_records_and_steps_of_the_constraints_are_charged() {
    let data = product(2, &Stored::of_type(4, &[]), &planes());
    let arena = DecodeArena::new();
    let mut refused = BTreeSet::new();
    with_service_context(|service| {
        let layer = ObjectLayer::unplaced(service, &data).expect("object graphs");
        let named = NamedRecords::of(
            &data,
            &layer.catalogs,
            &layer.object_graphs,
            &layer.entity_records,
        );
        for limit in 0.. {
            let mut policy = DecodePolicy::service();
            policy.limits.max_entities = limit;
            let (ctx, _) =
                DecodeContext::from_root_bytes(&[], &arena, &policy).expect("build the context");
            match graph::read(&ctx, &data, &named, &[]) {
                Err(CodecError::ResourceLimit(limit)) => refused.insert(limit.operation),
                Err(other) => panic!("no refused charge: {other}"),
                Ok(_) => break,
            };
        }
    });
    for operation in [
        "index CATIA product list members",
        "read CATIA connector proxies",
        "read CATIA connector geometry",
        "walk CATIA component path",
    ] {
        assert!(refused.contains(operation), "{operation}");
    }
}
