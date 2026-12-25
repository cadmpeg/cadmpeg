// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::AttributeValue;

use crate::native::named_records::NamedRecords;
use crate::native::object_layer::ObjectLayer;
use crate::product::graph;
use crate::product::paths::Step;
use crate::product::structure::{Component, DocumentLink, Placement, Structure, UnreadLink};
use crate::product::tests::graph_structure;
use crate::test_support::test_product::{
    definition, embedded, entity, external, external_identity, frame, instance, length,
    linked_identity, nested_frame, plain, representation, stream, tag, with_entity, with_list,
    with_text, ProductRecord, DOCUMENT, IDENTITY,
};
use crate::test_support::with_service_context;

fn structure(records: Vec<ProductRecord>) -> Structure {
    graph_structure(&stream(records)).expect("product structure")
}

fn link(time: u32) -> DocumentLink {
    DocumentLink {
        document: DOCUMENT,
        time,
        entity_id: 2,
    }
}

/// Entity identity of each definition and of the instances it owns.
fn tree(structure: &Structure) -> Vec<(u32, Vec<u32>)> {
    structure
        .definitions
        .iter()
        .map(|definition| {
            let instances = definition.instances.iter();
            (
                definition.entity_id,
                instances.map(|instance| instance.entity_id).collect(),
            )
        })
        .collect()
}

#[test]
fn a_definition_owns_the_instances_its_component_list_names() {
    let structure = structure(frame());
    assert_eq!(tree(&structure), [(2, vec![3, 5, 7]), (9, vec![10])]);
    assert!(!structure.unread_instances);
    let root = &structure.definitions[0];
    assert_eq!(root.name.as_deref(), Some("Frame"));
    assert_eq!(root.part_number.as_deref(), Some("Frame"));
    let components = root
        .instances
        .iter()
        .map(|instance| {
            (
                instance.name.as_deref(),
                instance.recorded_part_number.as_deref(),
                instance.component.clone(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        components,
        [
            (Some("Bolt.1"), Some("Bolt"), Component::Document(link(9))),
            (Some("Bolt.2"), Some("Bolt"), Component::Document(link(9))),
            (Some("Hinge.1"), Some("Hinge"), Component::Embedded(9)),
        ]
    );
}

/// The position comes from the representation that the instance lists, not
/// from the record order.
#[test]
fn a_position_belongs_to_the_instance_that_lists_its_record() {
    let mut raised = IDENTITY[..11].to_vec();
    raised.push(0xe7);
    let mut first = instance(3, "Bolt.1", "Bolt", external(9, 2));
    let mut second = instance(4, "Bolt.2", "Bolt", external(9, 2));
    first.0.payload = vec![tag("_BagRepsList"), 0x82, 0x81, 0x81 + 6, 0x81, 0xfe];
    second.0.payload = vec![tag("_BagRepsList"), 0x82, 0x81, 0x81 + 5, 0x81, 0xfe];
    let structure = structure(vec![
        definition(2, "Frame", &[3, 4]),
        first,
        second,
        representation(5, Some(&IDENTITY)),
        representation(6, Some(&raised)),
    ]);
    let heights = structure
        .instances()
        .map(|instance| {
            instance
                .placement
                .transform()
                .map(|transform| transform.rows()[2][3])
        })
        .collect::<Vec<_>>();
    assert_eq!(heights, [Some(1.0), Some(0.0)]);
}

/// An owner-less record that lists components is a definition without a
/// reference-product field.
#[test]
fn an_owner_less_component_list_is_a_definition() {
    let mut root = definition(2, "Frame", &[3]);
    root.0.payload = vec![tag("_Component"), 0x82, 0x81, 0x84, 0x81, 0xfe];
    root.1 = vec![0x05, 0x38, 0x86];
    let bolt = instance(3, "Bolt.1", "Bolt", external(9, 2));
    let records = vec![root, bolt, representation(4, Some(&IDENTITY))];
    assert_eq!(tree(&structure(records)), [(2, vec![3])]);
}

/// A definition that no instance places is not part of the structure.
#[test]
fn an_unplaced_definition_is_not_reached() {
    let structure = structure(vec![
        definition(2, "Frame", &[]),
        definition(3, "Hinge", &[]),
    ]);
    assert_eq!(tree(&structure), [(2, vec![])]);
    assert!(!structure.unread_instances);
}

#[test]
fn a_listed_identity_without_a_record_is_unread() {
    let structure = structure(vec![
        definition(2, "Frame", &[3, 8]),
        instance(3, "Bolt.1", "Bolt", external(9, 2)),
        representation(4, Some(&IDENTITY)),
    ]);
    assert_eq!(tree(&structure), [(2, vec![3])]);
    assert!(structure.unread_instances);
}

/// Only the instances that place a definition inside itself are unread. The
/// instance that places the definition from outside stays.
#[test]
fn a_definition_placed_inside_itself_is_unread() {
    let structure = structure(vec![
        definition(2, "Frame", &[3, 5]),
        instance(3, "Bolt.1", "Bolt", external(9, 2)),
        representation(4, Some(&IDENTITY)),
        instance(5, "Hinge.1", "Hinge", embedded(7, 2)),
        representation(6, Some(&IDENTITY)),
        definition(7, "Hinge", &[8, 10]),
        instance(8, "Pin.1", "Hinge", embedded(7, 7)),
        representation(9, Some(&IDENTITY)),
        instance(10, "Pin.2", "Frame", embedded(2, 7)),
        representation(11, Some(&IDENTITY)),
    ]);
    assert_eq!(tree(&structure), [(2, vec![3, 5]), (7, vec![])]);
    assert!(structure.unread_instances);
}

/// The head of an instance without a prototype slot names its class and its
/// owner only.
#[test]
fn instances_without_a_prototype_share_a_component_by_class_and_part_number() {
    let structure = structure(vec![
        definition(2, "Frame", &[3, 5, 7]),
        instance(3, "Bolt.1", "Bolt", vec![0x12, 0x85, 0x83]),
        representation(4, Some(&IDENTITY)),
        instance(5, "Bolt.2", "Bolt", vec![0x14, 0x01, 0x85, 0x83]),
        representation(6, Some(&IDENTITY)),
        instance(7, "Pin.1", "Pin", vec![0x12, 0x85, 0x83]),
        representation(8, Some(&IDENTITY)),
    ]);
    let unlinked = |part_number: &str| Component::Unlinked {
        class: Some("ASMPRODUCT".to_owned()),
        part_number: Some(part_number.to_owned()),
    };
    let components = structure
        .instances()
        .map(|instance| instance.component.clone())
        .collect::<Vec<_>>();
    assert_eq!(
        components,
        [unlinked("Bolt"), unlinked("Bolt"), unlinked("Pin")]
    );
}

/// The component of an instance with `head` beside the definition of entity 8.
fn component(head: Vec<u8>) -> Component {
    let structure = structure(vec![
        definition(2, "Frame", &[3]),
        instance(3, "Bolt.1", "Bolt", head),
        representation(4, Some(&IDENTITY)),
        definition(8, "Hinge", &[]),
    ]);
    let component = structure.instances().next().expect("one instance");
    component.component.clone()
}

/// The lead `15` is the class of a head whose bits state a persistent identity
/// and an owner.
#[test]
fn each_head_form_gives_the_persistent_identity() {
    let slot = external_identity(9);
    let linked = |opening: &[u8], tail: &[u8]| component([opening, &slot, tail].concat());
    let document = Component::Document(link(9));
    assert_eq!(linked(&[0x16, 0x85], &[0x83]), document);
    assert_eq!(linked(&[0x14, 0x00], &[0x83]), document);
    assert_eq!(linked(&[0x15], &[0x83, 0xfe]), document);
    let embedded = Component::Embedded(8);
    assert_eq!(component(vec![0x14, 0x00, 0x89, 0x83]), embedded);
    assert_eq!(component(vec![0x15, 0x89, 0x83, 0xfe]), embedded);
}

/// An identity without the time of its document does not name one document.
#[test]
fn an_identity_of_another_form_is_an_unread_link() {
    let identity = &external_identity(9)[5..34];
    let mut head = vec![0x16, 0x85, 0xe5, 29, 0, 0, 0];
    head.extend_from_slice(identity);
    head.extend([0x86, 0x83]);
    assert_eq!(
        component(head),
        Component::Unread(UnreadLink::Identity(identity.to_vec()))
    );
    assert_eq!(
        component(embedded(4, 2)),
        Component::Unread(UnreadLink::Entity(4))
    );
}

/// The byte `00` opens no field.
#[test]
fn an_uncovered_byte_does_not_hide_the_fields_before_it() {
    let mut root = definition(2, "Frame", &[3]);
    root.0.payload.insert(root.0.payload.len() - 1, 0x00);
    let bolt = instance(3, "Bolt.1", "Bolt", external(9, 2));
    let records = vec![
        root,
        bolt,
        representation(4, Some(&IDENTITY)),
        definition(5, "Hinge", &[]),
    ];
    assert_eq!(tree(&structure(records)), [(2, vec![3])]);
}

#[test]
fn a_component_list_behind_an_uncovered_byte_states_unread_instances() {
    let mut root = definition(2, "Frame", &[3]);
    let list = root.0.payload[..5].to_vec();
    root.0.payload = [&[tag("_RefProduct"), 0x83, 0x00][..], &list, &[0xfe]].concat();
    let structure = structure(vec![
        root,
        instance(3, "Bolt.1", "Bolt", external(9, 2)),
        representation(4, Some(&IDENTITY)),
    ]);
    assert_eq!(tree(&structure), [(2, vec![])]);
    assert!(structure.unread_instances);
}

/// The placement of an instance whose representation record is `record`.
fn placement(record: Option<ProductRecord>) -> Placement {
    let mut records = vec![
        definition(2, "Frame", &[3]),
        instance(3, "Bolt.1", "Bolt", external(9, 2)),
    ];
    records.extend(record);
    let structure = structure(records);
    let instance = structure.instances().next().expect("one instance");
    instance.placement
}

/// The byte `00` opens no property, and a null position is a property.
#[test]
fn an_instance_stands_at_its_assembly_where_its_representation_has_no_position() {
    let with_value = |value: Vec<u8>| {
        let (mut record, head) = representation(4, None);
        record.value = value;
        Some((record, head))
    };
    assert_eq!(
        placement(Some(representation(4, None))),
        Placement::AssemblyFrame
    );
    assert_eq!(
        Placement::AssemblyFrame.transform(),
        Some(cadmpeg_ir::transform::Transform::identity())
    );
    let null = vec![tag("_Position"), 0x81, 0xe8, 0xf4, 0x07, 0x37, 0xfe, 0xfe];
    for unread in [None, with_value(vec![0x00]), with_value(null)] {
        assert_eq!(placement(unread), Placement::Unread);
    }
}

#[test]
fn an_inner_instance_has_the_way_from_the_definition_and_its_own_position() {
    let structure = structure(nested_frame());
    let inner = structure
        .contextual
        .iter()
        .map(|inner| {
            let height = inner
                .state
                .transform
                .map(|transform| transform.rows()[2][3]);
            (inner.entity_id, inner.path.as_slice(), height)
        })
        .collect::<Vec<_>>();
    assert_eq!(
        inner,
        [
            (14, &[Step::Stored(3), Step::Linked(2)][..], None),
            (12, &[Step::Stored(7), Step::Stored(10)][..], Some(1.0)),
        ]
    );
}

/// The set 6 lists a value with a user name, a value that repeats a parameter
/// of another document, and the set 9.
#[test]
fn the_parameter_sets_of_a_record_list_its_user_values() {
    let values = || {
        let mut repeated = length(8, "Pin", 2.0);
        repeated.0.payload = vec![tag("RefRefLink")];
        repeated.0.payload.extend(linked_identity(DOCUMENT, 4, 9));
        repeated.0.payload.push(0xfe);
        vec![
            with_list(
                plain(6, "ParameterSet", "ParameterSet"),
                "Components",
                &[7, 8, 9],
            ),
            with_text(length(7, "LENGTH", 47.5), "name", "Hinge"),
            repeated,
            with_list(
                plain(9, "ParameterSet", "ParameterSet"),
                "Components",
                &[10, 6],
            ),
            length(10, "Bolt", 3.0),
        ]
    };
    let bolt = || instance(3, "Bolt.1", "Bolt", external(9, 2));
    let mut records = vec![
        with_list(definition(2, "Frame", &[3]), "_AttrForLiterals", &[6]),
        bolt(),
        representation(4, Some(&IDENTITY)),
    ];
    records.extend(values());
    let of_definition = structure(records);
    let stated = of_definition
        .user_values()
        .map(|value| (value.entity_id, value.name.as_str(), value.external))
        .collect::<Vec<_>>();
    assert_eq!(
        stated,
        [(7, "Hinge", false), (8, "Pin", true), (10, "Bolt", false)]
    );

    let mut records = vec![
        definition(2, "Frame", &[3]),
        with_text(
            with_list(bolt(), "_AttrForLiterals", &[6]),
            "_DescriptionInst",
            "Frame",
        ),
        representation(4, Some(&IDENTITY)),
    ];
    records.extend(values());
    let of_instance = structure(records);
    let float = |value| AttributeValue::float(value);
    assert_eq!(
        of_instance.instances().next().expect("bolt").attributes,
        [
            (
                "_DescriptionInst".to_owned(),
                Some(AttributeValue::String("Frame".to_owned()))
            ),
            ("Hinge".to_owned(), float(47.5)),
            ("Pin".to_owned(), float(2.0)),
            ("Bolt".to_owned(), float(3.0)),
        ]
    );
    assert_eq!(of_instance.external_instance_values(), 1);
}

/// A component field that holds one entity in place of a list names one
/// instance, and the entity zero names none.
#[test]
fn a_component_field_can_hold_one_entity() {
    for (stored, instances) in [(entity(3), vec![3]), (entity(0), vec![])] {
        let mut root = definition(2, "Frame", &[]);
        root.0.payload = vec![
            tag("_Component"),
            stored,
            tag("_RefProduct"),
            entity(2),
            0xfe,
        ];
        let structure = structure(vec![
            root,
            instance(3, "Bolt.1", "Bolt", external(9, 2)),
            representation(4, Some(&IDENTITY)),
        ]);
        assert_eq!(tree(&structure), [(2, instances)]);
        assert!(!structure.unread_instances);
    }

    let mut records = frame();
    let hinge = records.remove(5);
    records.insert(5, with_entity(hinge, "_Component", 12));
    records.extend([
        instance(12, "Pin.1", "Pin", embedded(10, 7)),
        representation(13, Some(&IDENTITY)),
    ]);
    let structure = structure(records);
    let [inner] = structure.contextual.as_slice() else {
        panic!("one inner instance");
    };
    assert_eq!(inner.path, [Step::Stored(7), Step::Stored(10)]);
}

/// Each instance lists the set 40, whose 20 values are read again for each of
/// the 20 instances. One reading is below both limits.
#[test]
fn the_user_values_of_each_instance_are_charged() {
    let instances = (3..23).collect::<Vec<_>>();
    let values = (41..61).collect::<Vec<_>>();
    let bolts = |listing: u32| {
        let mut records = vec![definition(2, "Frame", &instances)];
        records.extend(instances.iter().map(|entity_id| {
            let bolt = instance(*entity_id, "Bolt.1", "Bolt", external(9, 2));
            if *entity_id < 3 + listing {
                with_list(bolt, "_AttrForLiterals", &[40])
            } else {
                bolt
            }
        }));
        records.push(with_list(
            plain(40, "ParameterSet", "ParameterSet"),
            "Components",
            &values,
        ));
        records.extend(values.iter().map(|value| length(*value, "Bolt", 3.0)));
        stream(records)
    };
    let refused = |data: &[u8], max_entities, max_retained_bytes| {
        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::service();
        policy.limits.max_entities = max_entities;
        policy.limits.max_retained_bytes = max_retained_bytes;
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
        with_service_context(|service| {
            let layer = ObjectLayer::unplaced(service, data).expect("object graphs");
            let named = NamedRecords::of(
                data,
                &layer.catalogs,
                &layer.object_graphs,
                &layer.entity_records,
            );
            match graph::read(&ctx, data, &named, &[]) {
                Ok(_) => None,
                Err(CodecError::ResourceLimit(limit)) => Some(limit.operation),
                Err(other) => panic!("no refused charge: {other}"),
            }
        })
    };
    let (one, all) = (bolts(1), bolts(20));
    assert_eq!(refused(&one, 300, 1000), None);
    assert_eq!(
        refused(&all, 300, 10_000),
        Some("list CATIA product user values")
    );
    assert_eq!(
        refused(&all, 10_000, 1000),
        Some("retain CATIA product user value")
    );
}

/// Two component fields select no one list.
#[test]
fn a_component_field_without_a_reading_states_unread_instances() {
    let mut root = definition(2, "Frame", &[3]);
    let list = root.0.payload[..5].to_vec();
    root.0.payload = [&list[..], &list, &[tag("_RefProduct"), entity(2), 0xfe]].concat();
    let structure = structure(vec![
        root,
        instance(3, "Bolt.1", "Bolt", external(9, 2)),
        representation(4, Some(&IDENTITY)),
    ]);
    assert_eq!(tree(&structure), [(2, vec![])]);
    assert!(structure.unread_instances);
}

fn legacy_structure(data: &[u8]) -> Option<Structure> {
    let streams = crate::legacy_entity::RunStreams::of(data);
    let runs = streams.runs();
    with_service_context(|ctx| {
        let design =
            crate::legacy_entity::restatement::DesignSource::new(ctx, data, &runs, None).ok()?;
        let layer = ObjectLayer::for_design(ctx, &design).ok()?;
        let named = NamedRecords::of(
            design.bytes(),
            &layer.catalogs,
            &layer.object_graphs,
            &layer.entity_records,
        );
        graph::read(ctx, design.bytes(), &named, &[]).ok()?
    })
}

fn legacy_document(time: u32) -> Component {
    Component::Document(DocumentLink {
        document: DOCUMENT,
        time,
        entity_id: 2,
    })
}

fn legacy_entities(
    entities: &[(u32, crate::test_support::test_legacy_product::Entity)],
) -> Structure {
    use crate::test_support::test_legacy_product::product;
    legacy_structure(&product(19, false, entities)).expect("product structure")
}

/// The slot bits and the item identities depend on the version, and the
/// lengths on the byte order.
#[test]
fn each_legacy_stream_version_states_the_same_structure() {
    use crate::test_support::test_legacy_product::{
        definition, instance, legacy_frame, product, representation, Position, Target, IDENTITY,
    };
    let expected = legacy_structure(&legacy_frame(19)).expect("product structure");
    assert_eq!(tree(&expected), [(2, vec![3, 5, 7]), (9, vec![10])]);
    assert!(!expected.unread_instances);
    for version in [5, 6, 9, 10, 14, 15, 25, 26] {
        let found = legacy_structure(&legacy_frame(version)).expect("product structure");
        assert_eq!(tree(&found), tree(&expected));
        assert_eq!(found.definitions, expected.definitions);
        assert_eq!(found.unread_instances, expected.unread_instances);
    }
    let entities = [
        definition(2, "Frame", &[3]),
        instance(3, "Bolt.1", "Bolt", Some(Target::Document(9)), 2),
        representation(4, Position::Reals(IDENTITY.to_vec())),
    ];
    let big = legacy_structure(&product(12, true, &entities)).expect("big endian");
    let little = legacy_structure(&product(12, false, &entities)).expect("little endian");
    assert_eq!(big.definitions, little.definitions);
}

/// The type is the component of an instance without a prototype. The document
/// that types the root definition types the catalog classes.
#[test]
fn a_legacy_instance_without_a_prototype_places_its_type() {
    use crate::test_support::test_legacy_product::{
        definition, instance, representation, Position, Target,
    };
    let typed = |entity_id, target| {
        let (entity_id, mut entity) = instance(entity_id, "Bolt.1", "Bolt", None, 2);
        entity.typed = target;
        (entity_id, entity)
    };
    let structure = legacy_entities(&[
        definition(2, "Frame", &[3, 5, 7, 9]),
        typed(3, Target::Document(9)),
        representation(4, Position::Absent),
        typed(5, Target::Entity(11)),
        representation(6, Position::Absent),
        typed(7, Target::Entity(11)),
        representation(8, Position::Absent),
        typed(9, Target::Catalog),
        representation(10, Position::Absent),
        definition(11, "Hinge", &[]),
    ]);
    let components = structure
        .instances()
        .map(|instance| instance.component.clone())
        .collect::<Vec<_>>();
    assert_eq!(
        components,
        [
            legacy_document(9),
            Component::Embedded(11),
            Component::Embedded(11),
            Component::Unlinked {
                class: Some("Bolt".to_owned()),
                part_number: Some("Bolt".to_owned()),
            },
        ]
    );
}

/// A record that no entity owns and that lists nothing is a definition when an
/// instance places it.
#[test]
fn an_unowned_legacy_component_is_a_definition() {
    use crate::test_support::test_legacy_product::{
        definition, instance, representation, Position, Target,
    };
    let mut hinge = definition(5, "Hinge", &[]);
    hinge.1.lists.clear();
    let mut owned = instance(6, "Hinge.2", "Hinge", None, 2);
    owned.1.lists.clear();
    let structure = legacy_entities(&[
        definition(2, "Frame", &[3, 7]),
        instance(3, "Hinge.1", "Hinge", Some(Target::Entity(5)), 2),
        representation(4, Position::Absent),
        hinge,
        owned,
        instance(7, "Hinge.3", "Hinge", Some(Target::Entity(6)), 2),
        representation(8, Position::Absent),
    ]);
    let embedded = structure
        .instances()
        .map(|instance| instance.component == Component::Embedded(5))
        .collect::<Vec<_>>();
    assert_eq!(embedded, [true, false]);
    assert_eq!(tree(&structure), [(2, vec![3, 7]), (5, vec![])]);
}

/// The stored coefficients are the three axes and the origin of the component.
#[test]
fn a_legacy_position_places_the_component_by_its_axes() {
    use crate::test_support::test_legacy_product::{
        definition, instance, representation, Position, Target, IDENTITY,
    };
    let placements = |position| {
        legacy_entities(&[
            definition(2, "Frame", &[3]),
            instance(3, "Bolt.1", "Bolt", Some(Target::Document(9)), 2),
            representation(4, position),
        ])
        .instances()
        .map(|instance| instance.placement)
        .collect::<Vec<_>>()
    };
    let quarter_turn = [
        0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 10.0, 20.0, 30.0,
    ];
    let [Placement::Stored(turned)] = placements(Position::Reals(quarter_turn.to_vec()))[..] else {
        panic!("a stored placement");
    };
    assert_eq!(
        turned.affine_rows(),
        [
            [0.0, -1.0, 0.0, 10.0],
            [1.0, 0.0, 0.0, 20.0],
            [0.0, 0.0, 1.0, 30.0],
        ]
    );
    assert_eq!(placements(Position::Absent), [Placement::AssumedFrame]);
    assert_eq!(placements(Position::Empty), [Placement::AssumedFrame]);
    let mut scaled = IDENTITY;
    scaled[0] = 2.0;
    for unread in [scaled.to_vec(), IDENTITY[..9].to_vec()] {
        assert_eq!(placements(Position::Reals(unread)), [Placement::Unread]);
    }
}

/// The representation of an assembly has the `_Reps` role and stores no shape.
#[test]
fn a_legacy_stored_shape_list_makes_a_component_a_part() {
    use crate::test_support::test_legacy_product::{
        definition, instance, representation, Position, Target,
    };
    use cadmpeg_ir::products::ProductDefinitionKind;
    let mut part = representation(4, Position::Absent);
    part.1.lists.push(("_Reps", vec![9]));
    let mut unstated = representation(8, Position::Absent);
    unstated.1.shapes = false;
    let structure = legacy_entities(&[
        definition(2, "Frame", &[3, 5, 7]),
        instance(3, "Bolt.1", "Bolt", Some(Target::Document(9)), 2),
        part,
        instance(5, "Hinge.1", "Hinge", Some(Target::Document(10)), 2),
        representation(6, Position::Absent),
        instance(7, "Pin.1", "Pin", Some(Target::Document(11)), 2),
        unstated,
    ]);
    let kinds = structure
        .instances()
        .map(|instance| instance.document_kind)
        .collect::<Vec<_>>();
    assert_eq!(
        kinds,
        [
            Some(ProductDefinitionKind::Part),
            Some(ProductDefinitionKind::Assembly),
            None,
        ]
    );
}

/// The run and its object records state one type for each entity.
#[test]
fn legacy_object_records_of_another_type_order_state_no_structure() {
    use crate::test_support::test_legacy_product::legacy_frame;
    let mut data = legacy_frame(19);
    assert!(legacy_structure(&data).is_some());
    let opener = memchr::memmem::find(&data, crate::legacy_entity::CATALOG_OPEN).expect("opener");
    let first = opener + crate::legacy_entity::CATALOG_OPEN.len() + 3;
    assert_eq!(data[first], 0x10);
    data[first] = 0x20;
    assert_eq!(legacy_structure(&data), None);
}

#[test]
fn a_legacy_representation_with_non_real_or_truncated_position_is_unread() {
    use crate::test_support::test_legacy_product::{
        definition, instance, product, representation, Position, Target,
    };

    let data = product(
        19,
        false,
        &[
            definition(2, "Frame", &[3]),
            instance(3, "Bolt.1", "Bolt", Some(Target::Document(9)), 2),
            representation(4, Position::Reals(vec![1.0])),
        ],
    );
    let streams = crate::legacy_entity::RunStreams::of(&data);
    let runs = streams.runs();
    let base_restated = with_service_context(|ctx| {
        let source =
            crate::legacy_entity::restatement::DesignSource::new(ctx, &data, &runs, None).ok()?;
        Some(source.bytes().to_vec())
    })
    .expect("restated legacy product");

    let placement_of = |restated: &[u8]| {
        with_service_context(|ctx| {
            let layer = ObjectLayer::unplaced(ctx, restated).ok()?;
            let mut graphs = layer.object_graphs.clone();
            for graph in &mut graphs {
                graph.legacy_run = Some(0);
            }
            let named = NamedRecords::of(restated, &layer.catalogs, &graphs, &layer.entity_records);
            graph::read(ctx, restated, &named, &[])
                .ok()??
                .instances()
                .next()
                .map(|instance| instance.placement)
        })
    };

    let last_7c07 = memchr::memmem::rfind(&base_restated, &[0x7c, 0x07]).expect("7C07");
    let total_len = usize::try_from(u32::from_le_bytes(
        base_restated[last_7c07 + 2..last_7c07 + 6]
            .try_into()
            .unwrap(),
    ))
    .unwrap();
    let rep_payload = &base_restated[last_7c07 + 6..last_7c07 + total_len];
    let pos_token = &rep_payload[..5];

    // Replace `_Position` with a valid text property of the same name.
    let mut non_real_payload = Vec::new();
    non_real_payload.extend_from_slice(pos_token);
    non_real_payload.extend_from_slice(&[0x81, 0xe8, 0xc4, 0x12, 0x34]);
    non_real_payload.extend_from_slice(pos_token);
    non_real_payload.push(0xfe);

    let build_with_payload = |new_payload: &[u8]| {
        let old_payload_len = total_len - 6;
        let new_7c07_len = 6 + new_payload.len();
        let delta =
            isize::try_from(new_payload.len()).unwrap() - isize::try_from(old_payload_len).unwrap();
        let last_7c05 =
            memchr::memmem::rfind(&base_restated[..last_7c07], &[0x7c, 0x05]).expect("7C05");
        let old_7c05_len = isize::try_from(u32::from_le_bytes(
            base_restated[last_7c05 + 2..last_7c05 + 6]
                .try_into()
                .unwrap(),
        ))
        .unwrap();
        let mut out = base_restated[..last_7c07 + 6].to_vec();
        let new_7c05_u32 = u32::try_from(old_7c05_len + delta).unwrap();
        out[last_7c05 + 2..last_7c05 + 6].copy_from_slice(&new_7c05_u32.to_le_bytes());
        out[last_7c07 + 2..last_7c07 + 6]
            .copy_from_slice(&u32::try_from(new_7c07_len).unwrap().to_le_bytes());
        out.extend_from_slice(new_payload);
        out.extend_from_slice(&base_restated[last_7c07 + total_len..]);
        out
    };
    assert_eq!(
        placement_of(&build_with_payload(&non_real_payload)),
        Some(Placement::Unread)
    );

    let mut truncated = base_restated.clone();
    truncated[last_7c07 + 6] = 0x01;
    assert_eq!(placement_of(&truncated), Some(Placement::Unread));
}
