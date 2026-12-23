// SPDX-License-Identifier: Apache-2.0
//! Legacy runs in the form of object graphs.

use super::super::design_records::{
    DesignRecords, NodeKey, ENUMERATION, PLAIN_INTEGER, PLAIN_REAL, QUANTITY, STRING,
};
use super::{identity, restate, Locations, MAX_LOCATION_DEPTH, MAX_LOCATION_NODES};
use crate::legacy_entity::RunStreams;
use crate::native::named_records::{NamedRecord, NamedRecords};
use crate::native::named_value::{named_value, StoredValue};
use crate::native::object_layer::ObjectLayer;
use crate::test_support::test_legacy_run::{class_link, Run};
use crate::test_support::with_service_context;
use crate::wire::tokens::entity_identity;

/// The records of the graph that restates `run`.
fn with_records<T>(run: &Run, read: impl FnOnce(&NamedRecords<'_>, &[NamedRecord<'_>]) -> T) -> T {
    let streams = RunStreams::of(&run.bytes);
    let runs = streams.runs();
    let [run] = runs.as_slice() else {
        panic!("one run");
    };
    let stream = restate(run.records().expect("the design records")).expect("an object graph");
    with_service_context(|ctx| {
        let layer = ObjectLayer::unplaced(ctx, &stream).expect("the object layer");
        let named = NamedRecords::of(
            &stream,
            &layer.catalogs,
            &layer.object_graphs,
            &layer.entity_records,
        );
        let [graph] = named.graphs() else {
            panic!("one graph");
        };
        read(&named, named.records(graph))
    })
}

#[test]
fn a_record_keeps_its_class_its_name_its_owner_and_its_fields() {
    // The entity 11 of the document of the sketch elements.
    let link = class_link(
        &[
            0x09, 0xdc, 0x64, 0x11, 0, 0, 0, 0xeb, 0x35, 0xdc, 0x48, 0, 0, 0, 0, 0x01,
        ],
        11,
    );
    let mut run = Run::new(&[]);
    run.typed_identity(1, &[0x81]).head("Axis Name", 7);
    run.typed_identity(2, &link)
        .object("One", 8, 0xd4)
        .object("Many", 8, 0xd4)
        .object("Part", 8, 0xd4)
        .reals("DataBloc", &[2.5, 0.0, 1.0])
        .field_real("Offset", 4.0)
        .octets("MngFlgs", &[2, 0xfe, 9])
        .integer("Rev", 1)
        .text("Alias", "a name")
        .name("ReportName")
        .selector(7)
        .raw(&[0xe8, 0xe0, 0x1c, 0x01, 0x82, 0x81, 0x89, 0xfe])
        .head("Pad", 9);
    run.typed_identity(300, &[0x81]).integer("Rev", 1);
    run.open_objects();
    run.raw(&[0x04, 0xfe])
        .raw(&link)
        .raw(&[0x81])
        .name("Axis Name")
        .selector(300)
        .raw(&[0xfe])
        .name("One")
        .selector(300)
        .name("Many")
        .raw(&[0x84, 0x81, 0x83, 0xfe])
        .selector(300)
        .name("Part")
        .raw(&[0xfd])
        .selector(300)
        .name("Rev")
        .raw(&[0xfe]);
    run.raw(&[0x00, 0xfe, 0xfe]).name("Pad").raw(&[0xfe, 0xfe]);
    with_records(&run, |named, records| {
        let [opening, axis, pad] = records else {
            panic!("three records");
        };
        assert_eq!((opening.class(), opening.entity.entity_id), ("", 1));
        assert_eq!((axis.class(), axis.entity.entity_id), ("SketchSupport", 2));
        assert_eq!(axis.second_name().as_deref(), Some("Axis Name"));
        assert_eq!(axis.object.owner_entity_id(), Some(300));
        assert!(axis.fields().is_complete());
        assert_eq!(
            named.target(axis, "One").map(NamedRecord::class),
            Some("Pad")
        );
        assert_eq!(axis.fields().list("Many"), Some(&[2, 0, 300][..]));
        assert_eq!(axis.fields().field_of("Part", "Rev"), Some(300));
        let properties = axis.properties();
        assert_eq!(properties.reals("DataBloc"), Some(vec![2.5, 0.0, 1.0]));
        assert_eq!(properties.reals("Offset"), Some(vec![4.0]));
        assert_eq!(properties.octets("MngFlgs"), [2, 0xfe, 9]);
        assert_eq!(properties.integer("Rev"), Some(1));
        assert_eq!(properties.integers("ReportName"), Some(vec![8]));
        let alias = properties.text("Alias").expect("a text");
        assert_eq!(alias.entry.value, "a name");
        assert!(properties.lacks("Absent"));
        // A record whose type is no known class has the class that it names.
        assert_eq!((pad.class(), pad.entity.entity_id), ("Pad", 300));
        assert_eq!(pad.object.owner_entity_id(), None);
    });
}

#[test]
fn a_value_record_keeps_its_type_its_name_and_its_value() {
    let mut run = Run::new(&[]);
    run.identity(1).value_head("Depth", 7);
    run.identity(2)
        .real_value("LENGTH", 12.5)
        .value_head("Depth", 7);
    run.identity(3)
        .text("name", "Own Name")
        .plain_real(-1.0)
        .value_head("Mode", 7);
    run.identity(4)
        .integer_value("PrismLimitType", 4)
        .value_head("active", 7);
    run.identity(5)
        .integer_value("Boolean", 1)
        .value_head("active", 7);
    run.identity(6)
        .integer_value("Boolean", 2)
        .value_head("Count", 7);
    run.identity(7).plain_integer(6000).value_head("Label", 7);
    run.identity(8).string(Some("dish")).value_head("Label", 7);
    run.identity(9).string(None);
    run.open_objects();
    for name in [
        "Depth", "Depth", "Mode", "active", "active", "Count", "Label", "Label",
    ] {
        run.raw(&[0x00, 0xfe, 0xfe]).name(name).raw(&[0xfe, 0xfe]);
    }
    with_records(&run, |_, records| {
        let values = records
            .iter()
            .filter_map(|record| named_value(record.entity, record.catalog))
            .map(|value| (value.value_type, value.name, value.value))
            .collect::<Vec<_>>();
        assert_eq!(
            values,
            [
                ("LENGTH", "Depth", StoredValue::Real(12.5)),
                ("Real", "Own Name", StoredValue::Real(-1.0)),
                ("PrismLimitType", "Mode", StoredValue::Integer(4)),
                ("Boolean", "active", StoredValue::Boolean(false)),
                ("Boolean", "active", StoredValue::Boolean(true)),
                ("Integer", "Count", StoredValue::Integer(6000)),
                ("String", "Label", StoredValue::Text("dish")),
                ("String", "Label", StoredValue::Unread),
            ]
        );
    });
}

/// The types of the two stores differ by one constant.
#[test]
fn the_type_of_a_value_is_an_identity_token() {
    for (legacy, kind) in [
        (PLAIN_REAL, 0x07),
        (ENUMERATION, 0x11),
        (STRING, 0x12),
        (QUANTITY, 0x15),
        (PLAIN_INTEGER, 0x1c),
    ] {
        assert_eq!(entity_identity(&[legacy], 0), Some((kind, 1)));
    }
}

/// One node of a location: its key and its object record.
struct Stored<'k> {
    key: &'k [u8],
    entity: Option<u32>,
    children: &'k [u32],
}

/// A run whose entity 2 selects the location that the node 3 opens. The nodes
/// have the entities from 3 on.
fn located(nodes: &[Stored<'_>]) -> Run {
    let mut run = Run::new(&[]);
    run.identity(1).head("BrpRsur", 7);
    run.typed_identity(2, &[0x81]).object("_Support", 8, 0xd4);
    for (entity, node) in (3..).zip(nodes) {
        run.unnamed_head(7)
            .raw(&[0xea])
            .raw(&u32::to_le_bytes(entity))
            .raw(&[0x82, 0x81, 0x82])
            .name("Holder")
            .name("data")
            .selector(u32::try_from(node.key.len()).expect("a short key"));
        for byte in node.key {
            run.selector(u32::from(*byte));
        }
        run.raw(&[0x81, 0xfe]);
    }
    run.open_objects();
    run.raw(&[0x00, 0xfe, 0xfe])
        .name("BrpRsur")
        .raw(&[0xfe])
        .name("_Support")
        .selector(3)
        .raw(&[0xfe]);
    for node in nodes {
        run.raw(&[0xfe, 0xfe, 0x82, 0x82]);
        match node.entity {
            Some(entity) => run.selector(entity),
            None => run.raw(&[0xfe]),
        };
        run.raw(&[0x82])
            .selector(u32::try_from(node.children.len()).expect("few children"));
        for child in node.children {
            run.selector(*child);
        }
    }
    run
}

fn key(text: &str) -> Vec<u8> {
    let mut key = u32::try_from(text.len())
        .expect("a short text")
        .to_le_bytes()
        .to_vec();
    key.extend(text.as_bytes());
    key
}

fn label(nodes: &[Stored<'_>]) -> Option<(String, Vec<u32>)> {
    with_records(&located(nodes), |named, records| {
        let location = named.target(&records[1], "_Support")?;
        (location.class() == "ShortBrpLocation").then(|| {
            let label = location.properties().octets("_Label").to_vec();
            (
                String::from_utf8(label).expect("a text"),
                location.fields().entities("_SpecList").to_vec(),
            )
        })
    })
}

#[test]
fn the_nodes_of_a_location_become_one_label() {
    let (side, copy) = (key("0"), key("1-2"));
    let nodes = [
        Stored {
            key: &[],
            entity: Some(90),
            children: &[4, 6],
        },
        Stored {
            key: &side,
            entity: Some(91),
            children: &[5],
        },
        Stored {
            key: &copy,
            entity: Some(92),
            children: &[],
        },
        Stored {
            key: &[],
            entity: None,
            children: &[5],
        },
    ];
    assert_eq!(
        label(&nodes),
        Some((
            "2(E(E,0(E,1-2))(S(E,1-2)))".to_owned(),
            vec![90, 91, 92, 92]
        ))
    );
}

#[test]
fn a_node_whose_key_is_no_text_has_an_unread_letter() {
    let text = key("a(b");
    for stored in [&[1, 2, 3, 4][..], &text] {
        let node = Stored {
            key: stored,
            entity: Some(90),
            children: &[],
        };
        assert_eq!(label(&[node]), Some(("2(T)".to_owned(), vec![90])));
    }
}

#[test]
fn a_location_that_repeats_or_nests_too_deep_has_no_label() {
    fn node(children: &[u32]) -> Stored<'_> {
        Stored {
            key: &[],
            entity: Some(90),
            children,
        }
    }
    assert_eq!(label(&[node(&[3])]), None);
    let depth = u32::try_from(MAX_LOCATION_DEPTH).expect("a small depth");
    for (nodes, stated) in [(depth, true), (depth + 1, false)] {
        let children = (4..3 + nodes).map(|child| vec![child]).collect::<Vec<_>>();
        let chain = children
            .iter()
            .map(|child| node(child))
            .chain([node(&[])])
            .collect::<Vec<_>>();
        assert_eq!(label(&chain).is_some(), stated);
    }
}

/// A location without a label takes the nodes that it opens from the room of
/// the run, and a list that is longer than a location opens none of its nodes.
#[test]
fn a_location_without_a_label_takes_room() {
    let opened = |children: &[u32]| {
        let root = Stored {
            key: &[],
            entity: Some(90),
            children,
        };
        let leaf = Stored {
            key: &[],
            entity: Some(90),
            children: &[],
        };
        let run = located(&[root, leaf]);
        let streams = RunStreams::of(&run.bytes);
        let runs = streams.runs();
        let design = runs[0].records().expect("the design records");
        let mut locations = Locations::new(&design.records);
        let room = locations.room;
        let root = design.records.iter().find(|record| record.entity_id == 3);
        let location = locations.of(root.expect("the root"));
        (location.is_some(), room - locations.room)
    };
    assert_eq!(opened(&[4, 4]), (true, 3));
    // The entity 9 is no node.
    assert_eq!(opened(&[4, 9]), (false, 3));
    assert_eq!(opened(&vec![4; MAX_LOCATION_NODES]), (false, 1));
}

#[test]
fn each_identity_has_a_token_of_its_range() {
    for value in [0, 79, 80, 255, 256, 5119, 5120, 70_000, u32::MAX] {
        let token = identity(value);
        assert_eq!(entity_identity(&token, 0), Some((value, token.len())));
    }
}

#[test]
fn a_run_without_records_has_no_graph() {
    let design = DesignRecords {
        records: Vec::new(),
        resolved: true,
    };
    assert_eq!(restate(&design), None);
    assert_eq!(NodeKey::read(&[]), Some(NodeKey::None));
}

#[test]
fn the_display_properties_are_one_value_block_with_a_group_for_each_entity() {
    let mut run = Run::new(&[]);
    run.identity(1).head("Pad", 7);
    run.typed_identity(2, &[0x81]);
    run.open_objects();
    run.raw(&[0x00, 0xfe, 0xfe]).name("Pad").raw(&[0xfe, 0xfe]);
    run.selector(0)
        .selector(2)
        .name("OwnerName")
        .raw(&[0x8f])
        .name("VPGlobal")
        .raw(&[0x8e, 0xe9, 0x84, 0x09, 0x00, 0xfe]);
    let streams = RunStreams::of(&run.bytes);
    let runs = streams.runs();
    let stream = restate(runs[0].records().expect("the design records")).expect("an object graph");
    let blocks = crate::value_block::parse(&stream);
    let [block] = blocks.as_slice() else {
        panic!("one value block");
    };
    let groups = crate::value_block::groups(&block.payload).expect("the property groups");
    let [first, second] = groups.as_slice() else {
        panic!("a group for each entity");
    };
    assert!(first.is_empty());
    let catalog = with_service_context(|ctx| {
        let layer = ObjectLayer::unplaced(ctx, &stream).expect("the object layer");
        layer.catalogs[0].clone()
    });
    let stated = second
        .iter()
        .map(|property| {
            let name = catalog.entries[property.key].value.as_str();
            (name, property.inline)
        })
        .collect::<Vec<_>>();
    assert_eq!(
        stated,
        [("OwnerName", None), ("VPGlobal", Some(&[0x09, 0x00][..]))]
    );
}

#[test]
fn assembly_class_links_name_constraints_and_rigid_groups() {
    let link = |entity| {
        class_link(
            &[
                0x09, 0xdc, 0x64, 0x11, 0, 0, 0x01, 0x1e, 0x35, 0xdc, 0x47, 0xa1, 0, 0, 0, 0x01,
            ],
            entity,
        )
    };
    assert_eq!(super::classes::named(&link(28)[5..]), Some("ConstraintASM"));
    assert_eq!(super::classes::named(&link(61)[5..]), Some("AsmBloc"));
}

#[test]
fn user_feature_class_links_name_sets_instances_and_outputs() {
    let link = |entity| {
        class_link(
            &[
                0xac, 0x96, 0x03, 0x67, 0x00, 0x00, 0x00, 0x5a, 0x37, 0xf3, 0x5c, 0x49, 0x00, 0x00,
                0x00, 0x01,
            ],
            entity,
        )
    };
    assert_eq!(super::classes::named(&link(3)[5..]), Some("UdfFeatureSet"));
    assert_eq!(super::classes::named(&link(4)[5..]), Some("UdfFeature"));
    assert_eq!(
        super::classes::named(&link(6)[5..]),
        Some("UdfFeatureOutput")
    );
}

#[test]
fn restated_proxies_become_inline_proxy_records() {
    let mut point = [0xa1, 0x0b, 0, 0, 0].to_vec();
    point.extend(1_i32.to_le_bytes());
    for coord in [1.0_f64, 2.0, 3.0] {
        point.extend(coord.to_le_bytes());
    }
    point.push(0xfe);
    let proxy = super::ProxyRecord {
        entity_id: 7,
        element: Some(&[0x11, 0x03, 0xaa]),
        point: &point,
    };
    let stream = super::restate_proxies(&[proxy]).expect("restated proxies");
    with_service_context(|ctx| {
        let layer = ObjectLayer::unplaced(ctx, &stream).expect("object layer");
        let named = NamedRecords::of(
            &stream,
            &layer.catalogs,
            &layer.object_graphs,
            &layer.entity_records,
        );
        let [graph] = named.graphs() else {
            panic!("one graph");
        };
        assert!(graph.names("CATAsmCstProxy"));
        let [record] = named.records(graph) else {
            panic!("one proxy record");
        };
        assert_eq!(record.entity.entity_id, 7);
        assert!(record.entity.inline_body().is_some());
    });
}

#[test]
fn a_legacy_identity_list_keeps_external_and_local_entries() {
    let mut run = Run::new(&[]);
    run.identity(1).head("Family", 7);
    run.typed_identity(2, &[0x81])
        .name("_ToProxies")
        .selector(7)
        .raw(&[
            0xe8, 0xe0, 0x18, 0x01, 0x83, 0x81, 0x81, 0xe5, 3, 0, 0, 0, 1, 2, 3, 0x81, 0xe8, 0x01,
            0x6f, 0xfe,
        ]);
    run.open_objects();
    run.raw(&[0x00, 0xfe, 0xfe])
        .name("Family")
        .raw(&[0xfe, 0xfe]);
    with_records(&run, |_, records| {
        let ids = records[1]
            .properties()
            .identities("_ToProxies")
            .collect::<Vec<_>>();
        assert_eq!(ids, [&[1, 2, 3][..]]);
    });
}

#[test]
fn stamped_legacy_proxy_records_are_read_and_restated() {
    let mut point = [0xa1, 0x0b, 0, 0, 0].to_vec();
    point.extend(1_i32.to_le_bytes());
    for coord in [1.0_f64, 2.0, 3.0] {
        point.extend(coord.to_le_bytes());
    }
    point.push(0xfe);

    let stamps: [&[u8]; 2] = [
        &[
            0xfe, 0xf6, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16,
        ],
        &[0x82, 0x01],
    ];
    for stamp in stamps {
        let mut run = Run::new(&[]);
        run.identity(1);
        run.raw(b"\x08\x0fCATAsmCstProxy\x0cAsmCstProxy");
        run.raw(stamp);
        run.raw(&[0x81, 0x81, 0xea, 7, 0, 0, 0, 0xfe]);
        run.raw(&point);
        run.bytes.extend(crate::legacy_entity::CATALOG_OPEN);
        let streams = RunStreams::of(&run.bytes);
        let runs = streams.runs();
        let [stored] = runs.as_slice() else {
            panic!("one run");
        };
        let proxies = stored.proxy_records().expect("stamped proxy record");
        assert_eq!(proxies.len(), 1);
        assert_eq!(proxies[0].entity_id, 7);
        assert_eq!(proxies[0].element, None);
        assert_eq!(proxies[0].point, point.as_slice());

        with_service_context(|ctx| {
            let source =
                super::DesignSource::new(ctx, &run.bytes, &runs, None).expect("design source");
            let layer = ObjectLayer::for_design(ctx, &source).expect("object layer");
            let named = NamedRecords::of(
                source.bytes(),
                &layer.catalogs,
                &layer.object_graphs,
                &layer.entity_records,
            );
            let [graph] = named.graphs() else {
                panic!("one restated graph");
            };
            assert!(graph.names("CATAsmCstProxy"));
            let [record] = named.records(graph) else {
                panic!("one proxy record");
            };
            assert_eq!(record.entity.entity_id, 7);
            assert!(record.entity.inline_body().is_some());
        });
    }
}
