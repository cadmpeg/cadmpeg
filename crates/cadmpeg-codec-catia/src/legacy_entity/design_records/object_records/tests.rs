// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::decode::test_support::work_charged;

use super::{
    DisplayProperty, Item, ObjectRecord, Reference, Value, NODE_CHILDREN, NODE_ENTITY, READS,
};
use crate::legacy_entity::RunStreams;
use crate::test_support::test_legacy_run::Run;

/// The object record of the second entity of a run, from the bytes that
/// `write` appends after the catalog opener.
fn read(version: u8, write: impl Fn(&mut Run)) -> Option<ObjectRecord<'static>> {
    let mut run = Run::in_form(version, false, &[]);
    run.typed_identity(1, &[0x81]).head("Pad", 10);
    run.typed_identity(2, &[0x81]).integer("Memo", 1);
    run.open_objects();
    write(&mut run);
    let bytes: &'static [u8] = run.bytes.leak();
    let streams: &'static _ = Box::leak(Box::new(RunStreams::of(bytes)));
    let runs = streams.runs();
    let design = runs.first()?.records()?;
    assert!(design.resolved);
    design.records.get(1)?.object.clone()
}

/// The references of field `Links` whose value is `value`.
fn links(version: u8, value: &[u8]) -> Option<Vec<Reference<'static>>> {
    let object = read(version, |run| {
        run.raw(&[0x00, 0xfe, 0xfe])
            .name("Other")
            .raw(&[0xfe])
            .name("Links")
            .raw(value)
            .raw(&[0xfe]);
    })?;
    object.references("Links")
}

#[test]
fn a_field_stores_a_list_or_one_reference() {
    use Reference::Entity;
    assert_eq!(links(19, &[0x81, 0x81]), Some(vec![]));
    assert_eq!(
        links(19, &[0x83, 0x81, 0x85, 0xfb, 0x05, 0x86]),
        Some(vec![Entity(4), Entity(5)])
    );
    assert_eq!(links(19, &[0x85]), Some(vec![Entity(4)]));
    assert_eq!(links(19, &[0x05, 0x85]), Some(vec![Entity(4)]));
    assert_eq!(
        links(19, &[0x7f, 0x81, 0x83, 0x85, 0x86, 0x83, 0x87, 0x88]),
        Some(vec![])
    );
}

/// A list item of a late version stores an identity after the reference.
#[test]
fn a_late_version_stores_an_identity_after_each_item() {
    use Reference::Entity;
    let value = [0x83, 0x81, 0x85, 0x91, 0x86, 0x92];
    assert_eq!(links(26, &value), Some(vec![Entity(4), Entity(5)]));
    assert_eq!(links(25, &value), None);
}

#[test]
fn a_reference_can_store_a_document_or_an_identifier() {
    let link = [0xe5, 3, 0, 0, 0, 0xaa, 0xbb, 0xcc, 0x85];
    assert_eq!(
        links(19, &link),
        Some(vec![Reference::Document(&[0xaa, 0xbb, 0xcc])])
    );
    let link = [0x07, 0x85, 0xe5, 3, 0, 0, 0, 0xaa, 0xbb, 0xcc];
    assert_eq!(
        links(19, &link),
        Some(vec![Reference::Document(&[0xaa, 0xbb, 0xcc])])
    );
    let mut identifier = vec![0xf6];
    identifier.extend([0x55; 16]);
    identifier.push(0x85);
    assert_eq!(
        links(19, &identifier),
        Some(vec![Reference::Identifier(&[0x55; 16])])
    );
}

/// The texts of object records follow the texts of the run in one table.
#[test]
fn a_member_and_a_list_prefix_enter_the_string_table() {
    let object = read(19, |run| {
        run.raw(&[0x00, 0xfe, 0xfe])
            .name("Other")
            .raw(&[0xfe])
            .name("Links")
            .raw(&[0x83, 0x81])
            .name("1_2_")
            .raw(&[0xfd, 0x85])
            .name("Member")
            .raw(&[0x86])
            .name("Memo")
            .raw(&[0x87])
            .name("Last")
            .raw(&[0x88, 0xfe]);
    })
    .expect("object record");
    assert_eq!(
        object.references("Links"),
        Some(vec![Reference::Entity(4), Reference::Entity(5)])
    );
    assert_eq!(object.references("Memo"), Some(vec![Reference::Entity(6)]));
    assert_eq!(object.references("Last"), Some(vec![Reference::Entity(7)]));
}

/// The slots stand in the order prototype, member, number, owner.
#[test]
fn the_first_byte_states_the_slots() {
    let object = read(19, |run| {
        run.raw(&[0x0f, 0x90, 0x85])
            .name("Member")
            .raw(&[0x86, 0x87, 0x88, 0xfe, 0xfe]);
    })
    .expect("object record");
    assert_eq!(object.class, Some(Reference::Entity(15)));
    assert_eq!(object.prototype, Some(Reference::Entity(4)));
    assert_eq!(object.owner, Some(Reference::Entity(7)));
}

/// A list of any length can open an entity reference.
#[test]
fn a_record_that_does_not_close_states_nothing() {
    assert_eq!(links(19, &[0x80, 0xff, 0xff, 0xff, 0xff, 0x81, 0x85]), None);
}

/// Each reading of the fields before parallel lists reads the lists again, and
/// all readings have a common bound.
#[test]
fn the_selectors_of_parallel_lists_are_charged() {
    const COUNT: u32 = 1 << 12;
    // With these entries, the bytes 81 and 90 are a name and a reference.
    let texts = (10..99).map(|text| format!("N{text}")).collect::<Vec<_>>();
    let texts = texts.iter().map(String::as_str).collect::<Vec<_>>();
    let read = |ambiguous: usize, end: &[u8]| {
        let mut run = Run::in_form(19, false, &texts);
        run.typed_identity(1, &[0x81]).head("Pad", 10);
        run.typed_identity(2, &[0x81]).integer("Memo", 1);
        run.open_objects();
        run.raw(&[0x00, 0xfe, 0xfe]).name("Pad").raw(&[0xfe]);
        // Two fields with an empty list, or three with one reference.
        run.raw(&[0x90, 0x81, 0x81, 0x90, 0x81, 0x81].repeat(ambiguous));
        run.raw(&[0x90, 0x7f, 0x81]);
        for _ in 0..2 {
            run.selector(COUNT);
            run.raw(&[0x84].repeat(usize::try_from(COUNT).expect("a small count")));
        }
        run.raw(end);
        let (stated, work) = work_charged(|| {
            let streams = RunStreams::of(&run.bytes);
            let runs = streams.runs();
            let design = runs[0].records().expect("the design records");
            design.records[1].object.is_some()
        });
        let limit = u64::try_from(run.bytes.len() * READS).expect("a small limit");
        (stated, work, limit)
    };
    let (stated, work, limit) = read(0, &[0xfe]);
    assert!(stated);
    assert!((u64::from(2 * COUNT)..=limit).contains(&work), "{work}");
    let (stated, work, limit) = read(64, &[]);
    assert!(!stated);
    // The reader reads the records for each of the two ends of a value.
    assert!(work <= 2 * limit, "{work} reads");
}

/// The value of field `Links` of a run whose version is 19.
fn value(value: &[u8]) -> Option<Value<'static>> {
    let object = read(19, |run| {
        run.raw(&[0x00, 0xfe, 0xfe])
            .name("Other")
            .raw(&[0xfe])
            .name("Links")
            .raw(value)
            .raw(&[0xfe]);
    })?;
    let (_, value) = object.fields.iter().find(|(name, _)| *name == b"Links")?;
    Some(value.clone())
}

fn item(entity: u32) -> Item<'static> {
    Item {
        reference: Reference::Entity(entity),
        field: None,
    }
}

#[test]
fn a_list_keeps_the_place_of_a_null_item() {
    assert_eq!(
        value(&[0x84, 0x81, 0x85, 0xfe, 0x86]),
        Some(Value::List(vec![Some(item(4)), None, Some(item(5))]))
    );
}

/// The text of dimensions does not tell the number of items, and a list can
/// have none.
#[test]
fn a_list_of_any_dimension_has_its_counted_items() {
    let two = Value::List(vec![Some(item(4)), Some(item(5))]);
    assert_eq!(value(&[0x83, 0x81, 0x85, 0x86]), Some(two.clone()));
    assert_eq!(value(b"\x83\x81\x02\x31\x85\x86"), Some(two.clone()));
    assert_eq!(value(b"\x83\x81\x05\x31_2_\x85\x86"), Some(two));
}

/// A record of a location states its entity and its children by place.
#[test]
fn a_node_states_an_entity_and_its_children() {
    let mut run = Run::new(&[]);
    run.identity(1).unnamed_head(7);
    run.identity(2).unnamed_head(7);
    run.identity(3);
    run.open_objects();
    run.raw(&[0xfe, 0x85, 0x82, 0x82, 0x86, 0x82, 0x83, 0x87, 0xfe]);
    run.raw(&[0xfe, 0xfe, 0x82, 0x82, 0xfe, 0x82, 0x81]);
    let streams = RunStreams::of(&run.bytes);
    let runs = streams.runs();
    let design = runs[0].records().expect("the design records");
    let objects = design.records[1..]
        .iter()
        .map(|record| record.object.clone().expect("an object record"))
        .collect::<Vec<_>>();
    let node = |owner, entity, children| ObjectRecord {
        class: None,
        prototype: None,
        owner,
        fields: vec![
            (NODE_ENTITY.as_bytes(), Value::List(entity)),
            (NODE_CHILDREN.as_bytes(), Value::List(children)),
        ],
    };
    assert_eq!(
        objects,
        [
            node(
                Some(Reference::Entity(4)),
                vec![Some(item(5))],
                vec![Some(item(6)), None]
            ),
            node(None, vec![None], Vec::new()),
        ]
    );
}

/// The records before the first one that does not close keep their fields.
#[test]
fn a_record_after_an_unread_one_states_nothing() {
    let mut run = Run::new(&[]);
    run.identity(1).head("Pad", 10);
    for entity in 2..5 {
        run.typed_identity(entity, &[0x81]).object("Links", 8, 0xd4);
        if entity != 4 {
            run.head("Pad", 10);
        }
    }
    run.open_objects();
    let record = |run: &mut Run, value: &[u8]| {
        run.raw(&[0x00, 0xfe, 0xfe])
            .name("Pad")
            .raw(&[0xfe])
            .name("Links")
            .raw(value)
            .raw(&[0xfe]);
    };
    record(&mut run, &[0x85]);
    record(&mut run, &[0x00]);
    record(&mut run, &[0x85]);
    let streams = RunStreams::of(&run.bytes);
    let runs = streams.runs();
    let design = runs[0].records().expect("the design records");
    let stated = design
        .records
        .iter()
        .map(|record| record.object.is_some())
        .collect::<Vec<_>>();
    assert_eq!(stated, [false, true, false, false]);
}

/// The display properties of a run of two records, whose bytes are `write`.
fn display(write: impl Fn(&mut Run)) -> Vec<Vec<DisplayProperty<'static>>> {
    let mut run = Run::new(&[]);
    run.identity(1).head("Pad", 10);
    run.typed_identity(2, &[0x81]);
    run.open_objects();
    run.raw(&[0x00, 0xfe, 0xfe]).name("Pad").raw(&[0xfe, 0xfe]);
    write(&mut run);
    let streams: &'static _ = Box::leak(Box::new(RunStreams::of(run.bytes.leak())));
    let runs = streams.runs();
    let design = runs[0].records().expect("the design records");
    design
        .records
        .iter()
        .map(|record| record.display.clone())
        .collect()
}

fn property(name: &'static str, inline: Option<&'static [u8]>) -> DisplayProperty<'static> {
    DisplayProperty {
        name: name.as_bytes(),
        inline,
    }
}

#[test]
fn each_entity_has_a_group_of_display_properties() {
    let write = |run: &mut Run| {
        run.selector(6)
            .name("Null")
            .raw(&[0x81])
            .name("Text")
            .raw(&[0x8c])
            .name("a text")
            .name("Number")
            .raw(&[0x84, 0x90])
            .name("Real")
            .raw(&[0x87, 0xe6, 0, 0, 0, 0, 0, 0, 0xf0, 0x3f])
            .name("List")
            .raw(&[0x8d, 0x83, 0x8f, 0x87, 0xe8])
            .name("VPGlobal")
            .raw(&[0x8e, 0xe9, 0x84, 0x09, 0x00]);
        run.selector(1)
            .name("VPGlobal")
            .raw(&[0x8e, 0xe8, 0x80, 0x01]);
    };
    let stated = [
        vec![
            property("Null", None),
            property("Text", None),
            property("Number", None),
            property("Real", None),
            property("List", None),
            property("VPGlobal", Some(&[0x09, 0x00])),
        ],
        vec![property("VPGlobal", Some(&[0x01]))],
    ];
    for end in [&[0xfe][..], &[0x81, 0xfe]] {
        let read = display(|run| {
            write(run);
            run.raw(end);
        });
        assert_eq!(read, stated);
    }
    let unclosed = display(|run| {
        write(run);
        run.raw(&[0x82]);
    });
    assert_eq!(unclosed, [vec![], vec![]]);
}
