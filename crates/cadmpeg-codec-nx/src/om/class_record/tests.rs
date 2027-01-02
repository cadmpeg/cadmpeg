// SPDX-License-Identifier: Apache-2.0

use super::{read, read_prefix, Link, Record, Unread, Value};
use crate::om::class_fields::SectionClasses;
use crate::test_support::test_datums::with_classes;

const CLASSES: [(&str, Option<usize>); 9] = [
    ("UGS::CONSTR_PARMS", None),
    ("UGS::CONSTR_DIM_PARMS", Some(0)),
    ("UGS::CONSTR_DIST_PARMS", Some(1)),
    ("UGS::CM_reference", None),
    ("UGS::EDGE_REFERENCE", Some(3)),
    ("UGS::OM::OptAttValue", None),
    ("UGS::OM::OptPointerValue", Some(5)),
    ("UGS::EREF_curve_snapshot", None),
    ("UGS::Unknown", None),
];
const DISTANCE: usize = 2;
const EDGE: usize = 4;
const OPTION: u8 = 7;
const SNAPSHOT: u8 = 8;
const UNKNOWN: u8 = 9;

const OWN: usize = 0x200;

fn with<T>(read: impl FnOnce(&SectionClasses<'_>) -> T) -> T {
    let members = [("usedby_fref_list", EDGE), ("snapshot", EDGE)];
    with_classes(&CLASSES, &["UGS::Unknown"], &members, read)
}

fn whole(class: usize, bytes: &[u8]) -> Result<Record, Unread<'static>> {
    with(|classes| {
        read(classes, class, OWN, bytes).map_err(|unread| match unread {
            Unread::Class(class) => {
                assert_eq!(class, "UGS::Unknown");
                Unread::Class("UGS::Unknown")
            }
            Unread::Form => Unread::Form,
        })
    })
}

/// A list of two ids, a short, an id, and a truth value.
const DISTANCE_BYTES: [u8; 9] = [0x01, 0x03, 0x41, 0x81, 0x23, 0x02, 0xf0, 0x07, 0x01];

#[test]
fn the_fields_of_an_object_read_by_their_class() {
    let record = whole(DISTANCE, &DISTANCE_BYTES).expect("an object");
    with(|classes| {
        let fields = record.fields(classes);
        assert_eq!(fields.class(), Some("CONSTR_DIST_PARMS"));
        let references = [OWN + 1, 0x123].map(|index| Value::Link(Link::Object(index)));
        assert_eq!(
            fields.own("CONSTR_PARMS"),
            Some([Value::List(references.to_vec()), Value::Number(1)].as_slice())
        );
        assert_eq!(
            fields.own("CONSTR_DIM_PARMS"),
            Some([Value::Link(Link::Row(7))].as_slice())
        );
        assert_eq!(
            fields.own("CONSTR_DIST_PARMS"),
            Some([Value::Truth(true)].as_slice())
        );
        assert_eq!(fields.own("CM_reference"), None);
    });
}

#[test]
fn an_object_that_is_cut_or_too_long_does_not_read() {
    for end in 0..DISTANCE_BYTES.len() {
        let cut = whole(DISTANCE, &DISTANCE_BYTES[..end]);
        assert_eq!(cut, Err(Unread::Form), "{end}");
    }
    let mut no_truth = DISTANCE_BYTES;
    no_truth[DISTANCE_BYTES.len() - 1] = 0x02;
    assert_eq!(whole(DISTANCE, &no_truth), Err(Unread::Form));
    let long = [&DISTANCE_BYTES[..], &[0x00]].concat();
    assert_eq!(whole(DISTANCE, &long), Err(Unread::Form));
    let end = with(|classes| {
        read_prefix(classes, DISTANCE, OWN, &long)
            .map(|(_, end)| end)
            .ok()
    });
    assert_eq!(end, Some(DISTANCE_BYTES.len()));
}

/// An edge record whose first field holds `options`.
fn edge(options: &[u8], topology: &[u8]) -> Vec<u8> {
    let fields = [0x01, 0x42, 0x43, 0x0b, 0x80, 0x8c, 0xf0, 0x05];
    [options, &fields, topology].concat()
}

#[test]
fn a_chain_of_optional_fields_reads_links_and_held_objects() {
    // The outer option is the link, the inner one the held object.
    let options = [
        OPTION, OPTION, 0x00, 0xf0, 0x01, SNAPSHOT, 0x44, 0x01, 0xf0, 0x00, 0x45,
    ];
    let record = whole(EDGE, &edge(&options, &[0x01; 3])).expect("an edge record");
    with(|classes| {
        let fields = record.fields(classes);
        let [option, _] = fields.own("CM_reference").expect("fields") else {
            panic!("two fields");
        };
        let outer = fields.held(option).expect("the outer option");
        assert_eq!(
            outer.own("OM::OptPointerValue"),
            Some([Value::Link(Link::Object(OWN + 5))].as_slice())
        );
        let [inner, member] = outer.own("OM::OptAttValue").expect("fields") else {
            panic!("two fields");
        };
        assert_eq!(*member, Value::Link(Link::Row(0)));
        let inner = outer.held(inner).expect("the inner option");
        let [snapshot] = inner.own("OM::OptPointerValue").expect("fields") else {
            panic!("one field");
        };
        let snapshot = inner.held(snapshot).expect("a held object");
        assert_eq!(snapshot.class(), Some("EREF_curve_snapshot"));
    });
    // A member that the section does not declare.
    let options = [OPTION, 0x00, 0xf0, 0x02, 0x45];
    assert_eq!(whole(EDGE, &edge(&options, &[0x01; 3])), Err(Unread::Form));
}

#[test]
fn a_topological_entity_has_two_numbers_and_a_class() {
    for topology in [
        &[0x01, 0x01, 0x01][..],
        &[0x09, 0x86, 0xaf, 0x93, 0x8a],
        &[0x26, 0xa0, 0x1c, 0xde, 0x97, 0x75],
    ] {
        assert!(
            whole(EDGE, &edge(&[0x00], topology)).is_ok(),
            "{topology:02x?}"
        );
    }
    for topology in [&[0x01, 0x01][..], &[0x01, 0x01, 0x02], &[0x09, 0x09, 0x93]] {
        let unread = whole(EDGE, &edge(&[0x00], topology));
        assert_eq!(unread, Err(Unread::Form), "{topology:02x?}");
    }
}

#[test]
fn an_object_that_holds_a_class_without_a_list_names_it() {
    let unread = whole(EDGE, &edge(&[UNKNOWN], &[0x01; 3]));
    assert_eq!(unread, Err(Unread::Class("UGS::Unknown")));
    // The section has nine classes.
    let unread = whole(EDGE, &edge(&[UNKNOWN + 1], &[0x01; 3]));
    assert_eq!(unread, Err(Unread::Form));
}

#[test]
fn objects_can_hold_each_other_to_any_depth() {
    const DEPTH: usize = 200_000;
    let mut options = vec![OPTION; DEPTH];
    options.push(0x00);
    for _ in 0..DEPTH {
        options.extend([0xf0, 0x00, 0xff]);
    }
    assert!(whole(EDGE, &edge(&options, &[0x01; 3])).is_ok());
}
