// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeSet;

use super::{
    parse, read_members, row_signature, table, Kind, SectionClasses, Shape, LISTS, MAX_CLASS_DEPTH,
    NAMESPACE,
};
use crate::container::scan_bytes;
use crate::om::class_record::{read, Unread};
use crate::om::TypeDefinition;
use crate::test_support::test_datums::with_classes;

const CTC_03: &[u8] =
    include_bytes!("../../../../../corpus/nist-pmi/nx/nist_ctc_03_asme1_nx1980_rc.prt");

#[test]
fn ctc_03_states_the_signature_of_each_row() {
    let container = scan_bytes(CTC_03).expect("a part");
    let mut stated = BTreeSet::from(EXTRUDE_CLASSES.map(|(class, _)| class.to_owned()));
    for (_, section) in container.om_sections().expect("sections") {
        let Some(classes) = SectionClasses::read(&section.types, &[]) else {
            continue;
        };
        for class in &classes.classes {
            let name = class.name.strip_prefix(NAMESPACE).expect("a class name");
            if LISTS.contains_key(name) {
                assert!(class.own.is_some(), "another signature of {name}");
                stated.insert(name.to_owned());
            }
        }
    }
    let rows = table::ROWS.iter().map(|(class, _)| (*class).to_owned());
    assert_eq!(stated, rows.collect::<BTreeSet<_>>());
    assert_eq!(LISTS.len(), table::ROWS.len());
}

#[test]
fn a_row_states_types_arrays_lists_and_optional_fields() {
    let fields = parse("held id[3]*2 number[] first:held? short?").expect("a row");
    let forms = fields
        .iter()
        .map(|field| (field.kind, field.shape, field.optional, field.name))
        .collect::<Vec<_>>();
    assert_eq!(
        forms,
        [
            (Kind::Held, Shape::One, false, None),
            (Kind::Id, Shape::Array(3), false, None),
            (Kind::Id, Shape::Array(3), false, None),
            (Kind::Number, Shape::List, false, None),
            (Kind::Held, Shape::One, true, Some("first")),
            (Kind::Short, Shape::One, true, None),
        ]
    );
    for row in ["", "number ", "word", "id[", "id[x]", "id*x"] {
        assert_eq!(parse(row), None, "{row}");
    }
}

#[test]
fn a_class_stores_the_fields_of_its_bases_first() {
    let classes = [
        ("UGS::OM::TaggedObject", None),
        ("UGS::CONSTR_PARMS", Some(0)),
        ("UGS::CONSTR_DIM_PARMS", Some(1)),
        ("UGS::CONSTR_DIST_PARMS", Some(2)),
    ];
    with_classes(&classes, &[], &[], |classes| {
        let stored = classes.stored(3).expect("known lists");
        let stored = stored
            .iter()
            .map(|field| (field.owner, field.kind))
            .collect::<Vec<_>>();
        // The object ID is not in the object.
        let fields = [
            (1, Kind::Id),
            (1, Kind::Short),
            (2, Kind::Id),
            (3, Kind::Truth),
        ];
        assert_eq!(stored, fields);
    });
}

#[test]
fn a_class_with_another_signature_is_named() {
    let classes = [
        ("UGS::CONSTR_PARMS", None),
        ("UGS::CONSTR_DIM_PARMS", Some(0)),
    ];
    with_classes(&classes, &["UGS::CONSTR_PARMS"], &[], |classes| {
        assert_eq!(classes.stored(1).unwrap_err(), "UGS::CONSTR_PARMS");
    });
}

#[test]
fn bases_that_make_a_ring_or_are_not_declared_give_no_fields() {
    for base in [0, 1, 7] {
        let classes = [
            ("UGS::CONSTR_PARMS", Some(base)),
            ("UGS::CONSTR_DIM_PARMS", Some(0)),
        ];
        with_classes(&classes, &[], &[], |classes| {
            assert!(classes.stored(0).is_err(), "{base}");
            assert!(classes.stored(1).is_err(), "{base}");
        });
    }
}

/// Each class of the registry is the base of the next one, and each has fields.
#[test]
fn a_chain_of_bases_ends_at_its_limit() {
    const NAME: &str = "UGS::DATUM_PARMS";
    const CLASSES: u32 = 20_000;
    let tails = (0..CLASSES).map(|place| {
        // The number of the class before, in a token of three bytes.
        let base = match place.checked_sub(1) {
            Some(base) => (0x0090_0000 | base).to_be_bytes()[1..].to_vec(),
            None => vec![0x00],
        };
        [
            &[0x05],
            &base[..],
            &[0xaa; 4],
            &row_signature(NAME),
            &[0x01],
        ]
        .concat()
    });
    let tails = tails.collect::<Vec<_>>();
    let types = tails.iter().enumerate();
    let types = types.map(|(offset, registry_tail)| TypeDefinition {
        offset,
        name: NAME,
        registry_tail,
    });
    let classes = SectionClasses::read(&types.collect::<Vec<_>>(), &[]).expect("a registry");
    assert_eq!(classes.len(), tails.len());
    let own = classes.stored(0).expect("a known list").len();
    for class in 0..tails.len() {
        let stored = classes.stored(class).map(<[_]>::len);
        let depth = class + 1;
        let known = (depth <= MAX_CLASS_DEPTH).then_some(depth * own);
        assert_eq!(stored, known.ok_or(NAME), "{depth}");
    }
    // No object of a class past the limit reads.
    let unread = read(&classes, tails.len() - 1, 0, &[0x00; 64]);
    assert_eq!(unread, Err(Unread::Class(NAME)));
}

#[test]
fn an_optional_pointer_has_the_type_of_its_field() {
    let classes = [
        ("UGS::RM_entity", None),
        ("UGS::EDGE_REFERENCE", None),
        ("UGS::CM_reference", None),
        ("UGS::SCALAR", None),
    ];
    let members = [
        ("first_record_area", 0),
        ("m_userAttributeList", 0),
        ("usedby_fref_list", 1),
        ("snapshot", 1),
        ("usedby_fref_list", 2),
        ("snapshot", 3),
    ];
    with_classes(&classes, &[], &members, |classes| {
        let kinds = (0..7).map(|member| classes.pointer_kind(member));
        assert_eq!(
            kinds.collect::<Vec<_>>(),
            [
                Some(Kind::Held),
                Some(Kind::Held),
                Some(Kind::Link),
                Some(Kind::Held),
                // The one optional pointer of its class.
                Some(Kind::Link),
                None,
                None,
            ]
        );
    });
}

#[test]
fn members_that_are_cut_or_miscounted_are_not_used() {
    let bytes = [
        0x02, 0x03, b'm', b'n', 0x05, 0x81, 0x23, 0x02, b'o', 0x81, 0x01,
    ];
    assert_eq!(read_members(&bytes, 2), Some(vec![("mn", 1), ("o", 0x123)]));
    assert_eq!(read_members(&bytes, 3), None);
    for end in 0..bytes.len() {
        assert_eq!(read_members(&bytes[..end], 2), None, "{end}");
    }
}

#[test]
fn a_class_has_itself_and_its_bases_as_base() {
    let classes = [
        ("UGS::CONSTR_PARMS", Some(1)),
        ("UGS::CONSTR_DIM_PARMS", Some(0)),
        ("UGS::CONSTR_DIST_PARMS", Some(1)),
        ("UGS::CM_object", Some(9)),
    ];
    with_classes(&classes, &[], &[], |classes| {
        assert!(classes.has_base(2, "CONSTR_DIST_PARMS"));
        assert!(classes.has_base(2, "CONSTR_PARMS"));
        // The first two classes make a ring.
        assert!(!classes.has_base(0, "CONSTR_DIST_PARMS"));
        assert!(!classes.has_base(3, "CONSTR_PARMS"));
        assert!(!classes.has_base(2, "Undeclared"));
    });
}

/// The classes of an extrude that `nist_ctc_03_asme1_nx1980_rc.prt` does not
/// declare, and their signatures by `siemens_nx.md` §7.1.
const EXTRUDE_CLASSES: [(&str, [u8; 4]); 5] = [
    ("LIMITS_SYMMETRIC", [0xa5, 0x57, 0x05, 0x47]),
    ("SNAP_TO_selected", [0x76, 0xbc, 0xba, 0x38]),
    ("SNAP_TO_thru", [0x43, 0xe7, 0x5f, 0xd2]),
    ("TAPER", [0x01, 0xae, 0x02, 0xd8]),
    ("THICKEN", [0x67, 0x04, 0x5d, 0xd3]),
];

#[test]
fn the_other_classes_of_an_extrude_have_their_signatures() {
    for (class, signature) in EXTRUDE_CLASSES {
        assert_eq!(
            row_signature(&format!("UGS::{class}")),
            signature,
            "{class}"
        );
    }
}
