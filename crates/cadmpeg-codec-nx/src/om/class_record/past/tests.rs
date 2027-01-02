// SPDX-License-Identifier: Apache-2.0

use super::{read_past, PastUnread};
use crate::om::class_record::{Link, Unread, Value};
use crate::test_support::test_datums::with_classes;

const OWN: usize = 0x200;

const RULES: [(&str, Option<usize>); 8] = [
    ("UGS::SO_parms", None),
    ("UGS::DIRR_plane_parms", Some(0)),
    ("UGS::System::NativeVersioningService", None),
    ("UGS::Modl::NXParasolidVersioningService", Some(2)),
    ("UGS::Unknown", None),
    ("UGS::DIRR", None),
    ("UGS::DATUM_PARMS", None),
    ("UGS::DIRR_on_curve_parms", Some(0)),
];
const UNKNOWN_RULES: [&str; 4] = [
    "UGS::System::NativeVersioningService",
    "UGS::Modl::NXParasolidVersioningService",
    "UGS::Unknown",
    "UGS::DIRR_on_curve_parms",
];
const ON_PLANE: u8 = 2;
const VERSION: u8 = 4;
const OTHER: u8 = 5;
const DIRECTION: usize = 5;
const PARAMETERS: u8 = 7;
const ON_CURVE: u8 = 8;

/// A direction on the plane `OWN + 3`, whose rule holds an object of `class`
/// with the bytes `object`.
fn on_plane(class: u8, object: &[u8]) -> Vec<u8> {
    let vector = [0x00, 0x00, 0x01, 0x00, 0x00, 0x00];
    let front = [ON_PLANE, 0x00, 0xff, class];
    let behind = [0x00, 0x01, 0x01, 0x01, 0x01, 0x43, 0x01];
    [&vector[..], &front, object, &behind].concat()
}

/// What the direction `bytes` gives past a version object: the class of its
/// rule, the fields of the rule, and whether there is such an object.
fn past(bytes: &[u8]) -> Result<(String, Vec<Value>, bool), PastUnread<'static>> {
    with_classes(&RULES, &UNKNOWN_RULES, &[], |classes| {
        let base = "System::NativeVersioningService";
        let read = read_past(classes, DIRECTION, OWN, bytes, base);
        let (record, passed) = read.map_err(|unread| {
            let named = |class: &str| {
                let class = UNKNOWN_RULES.iter().find(|name| **name == class);
                *class.expect("a class without a list")
            };
            match unread {
                PastUnread::Object(Unread::Class(class)) => {
                    PastUnread::Object(Unread::Class(named(class)))
                }
                PastUnread::Object(Unread::Form) => PastUnread::Object(Unread::Form),
                PastUnread::Length(class) => PastUnread::Length(named(class)),
            }
        })?;
        let fields = record.fields(classes);
        let [_, _, held] = fields.own("DIRR").expect("the fields of a direction") else {
            panic!("three fields");
        };
        let rule = fields.held(held).expect("a rule");
        let class = rule.class().expect("a class").to_owned();
        let own = rule.own("DIRR_plane_parms").expect("the fields of a rule");
        Ok((class, own.to_vec(), passed))
    })
}

#[test]
fn the_fields_behind_a_version_object_end_with_the_record() {
    let plane = Value::Link(Link::Object(OWN + 3));
    let rule = |passed| {
        let fields = vec![plane.clone(), Value::Truth(true)];
        Ok(("DIRR_plane_parms".to_owned(), fields, passed))
    };
    let versions = [&[][..], &[0x07], &[0x01, 0x02, 0x01, 0x00, 0x90, 0xff]];
    for version in versions {
        assert_eq!(
            past(&on_plane(VERSION, version)),
            rule(true),
            "{version:02x?}"
        );
    }
    let mut known = on_plane(VERSION, &[]);
    known.remove(9);
    known.insert(9, 0x00);
    assert_eq!(past(&known), rule(false));
}

#[test]
fn a_version_object_with_no_single_length_is_named() {
    let class = UNKNOWN_RULES[1];
    // From the second byte on, `00 e0 07 07 00 01` is no held object and one
    // number of five bytes.
    let two = on_plane(VERSION, &[0x07, 0x00, 0xe0, 0x07, 0x07]);
    assert_eq!(past(&two), Err(PastUnread::Length(class)));
    let mut none = on_plane(VERSION, &[0x07]);
    *none.last_mut().expect("a truth") = 0x02;
    assert_eq!(past(&none), Err(PastUnread::Length(class)));
}

#[test]
fn an_object_of_another_class_without_a_list_is_not_passed() {
    let unread = past(&on_plane(OTHER, &[0x07]));
    let class = Unread::Class(UNKNOWN_RULES[2]);
    assert_eq!(unread, Err(PastUnread::Object(class)));
}

/// The fields of the rule itself are behind the version object.
#[test]
fn a_rule_without_a_list_around_a_version_object_is_named() {
    let mut bytes = on_plane(VERSION, &[0x07]);
    bytes[6] = ON_CURVE;
    let class = Unread::Class(UNKNOWN_RULES[3]);
    assert_eq!(past(&bytes), Err(PastUnread::Object(class)));
}

/// The first base of a version object is the class that is named. Behind a version
/// object in the list of a parameter object stand the list
/// itself and the other fields of this object.
#[test]
fn a_version_object_before_a_list_is_not_passed() {
    with_classes(&RULES, &UNKNOWN_RULES, &[], |classes| {
        let class = usize::from(PARAMETERS) - 1;
        let bytes = [
            0x01, 0x03, VERSION, 0x07, 0x00, 0x01, 0x01, 0x00, 0x01, 0x00, 0x00, 0x00,
        ];
        let base = "System::NativeVersioningService";
        let unread = read_past(classes, class, OWN, &bytes, base).unwrap_err();
        let class = Unread::Class(UNKNOWN_RULES[0]);
        assert_eq!(unread, PastUnread::Object(class));
    });
}

/// Each of the open rules in front of a version object has fields behind it.
#[test]
fn a_version_object_below_many_open_objects_is_not_passed() {
    const DEPTH: usize = 20_000;
    let rule = [ON_PLANE, 0x00, 0xff];
    let bytes = [
        vec![0x00; 6],
        rule.repeat(DEPTH),
        vec![VERSION],
        vec![0x01; DEPTH],
    ]
    .concat();
    let class = Unread::Class(UNKNOWN_RULES[0]);
    assert_eq!(past(&bytes), Err(PastUnread::Object(class)));
}
