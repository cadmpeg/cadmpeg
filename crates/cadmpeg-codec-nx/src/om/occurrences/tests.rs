// SPDX-License-Identifier: Apache-2.0

use super::{occurrences, Component, FamilyState, Occurrences};
use crate::om::model_objects::{ExtLink, OmSectionSpan};
use crate::om::section_frame::FramedSection;
use crate::test_support::test_occurrences::{
    component, main_object, objects, override_of, section, suppressed_below, Occurrence, To,
    CLASSES, COMPONENT, FIRST_BELOW, INSTANCE, MAIN, MEMBER, OVERRIDE, SECOND_BELOW,
};
use crate::test_support::type_definitions;

fn read(objects: &[Vec<u8>]) -> Occurrences {
    let bytes = section(objects);
    let framed = FramedSection::parse(OmSectionSpan {
        file_offset: 0,
        bytes: &bytes,
    })
    .expect("framed section");
    occurrences(Some(&framed), &type_definitions(CLASSES))
}

const FIRST_INSTANCE: ExtLink = ExtLink {
    section_kind: 1,
    object_id: 6,
};

#[track_caller]
fn only(read: &Occurrences) -> &Component {
    let [component] = read.components.as_slice() else {
        panic!("one component: {read:?}");
    };
    component
}

#[test]
fn the_assembly_suppresses_an_instance_of_its_component() {
    let objects = objects(b"placement");
    let read = read(&objects);
    let component = only(&read);
    assert!(!component.suppressed);
    assert_eq!(component.suppressed_below, [[FIRST_INSTANCE]]);
    let length = component.instance.end - component.instance.start;
    assert_eq!(length, u64::try_from(objects[INSTANCE].len()).unwrap());
    assert_eq!(
        (read.unread, read.unread_overrides, read.complete),
        (0, 0, true)
    );
    assert_eq!(read.family, FamilyState::None);
}

#[test]
fn the_last_two_bytes_state_whether_a_component_is_suppressed() {
    for more in [
        None,
        Some(To::Null),
        Some(To::Object(OVERRIDE)),
        Some(To::Row(1)),
    ] {
        for (state, suppressed) in [([0, 0], false), ([1, 1], true)] {
            let mut objects = objects(b"");
            objects[COMPONENT] = Occurrence {
                state,
                more,
                ..component()
            }
            .bytes();
            assert_eq!(only(&read(&objects)).suppressed, suppressed);
        }
    }
    for state in [[0, 1], [1, 0], [2, 2]] {
        let mut objects = objects(b"");
        objects[COMPONENT] = Occurrence {
            state,
            ..component()
        }
        .bytes();
        let read = read(&objects);
        assert!(read.components.is_empty());
        // The path of the override leads over the record that does not read.
        assert_eq!((read.unread, read.unread_overrides), (1, 1));
    }
}

#[test]
fn an_instance_that_is_suppressed_without_an_override_is_unread() {
    let mut objects = objects(b"");
    objects[FIRST_BELOW] = Occurrence {
        change: To::Null,
        ..suppressed_below()
    }
    .bytes();
    let read = read(&objects);
    assert!(only(&read).suppressed_below.is_empty());
    assert_eq!(read.unread_overrides, 1);
}

#[test]
fn an_override_that_names_another_path_suppresses_nothing() {
    for path in [
        &[][..],
        &[To::Object(INSTANCE)],
        &[To::Row(1), To::Object(INSTANCE)],
        &[To::Row(0), To::Row(1)],
        &[To::Row(0), To::Row(0), To::Object(INSTANCE)],
        &[To::Row(9), To::Object(INSTANCE)],
    ] {
        let mut objects = objects(b"");
        objects[OVERRIDE] = override_of(path);
        let read = read(&objects);
        assert!(only(&read).suppressed_below.is_empty());
        assert_eq!(read.unread_overrides, 1);
    }
    // An override of another kind: the instance is not suppressed.
    let mut objects = objects(b"");
    objects[FIRST_BELOW] = Occurrence {
        state: [0, 0],
        ..suppressed_below()
    }
    .bytes();
    assert_eq!(read(&objects).unread_overrides, 1);
}

#[test]
fn a_chain_that_does_not_end_is_not_complete() {
    let mut objects = objects(b"");
    objects[SECOND_BELOW] = crate::test_support::test_occurrences::occurrence(
        SECOND_BELOW,
        To::Object(COMPONENT),
        To::Object(COMPONENT),
        To::Row(1),
    )
    .bytes();
    let read = read(&objects);
    assert!(!read.complete);
    assert!(!only(&read).suppressed);

    let missing = occurrences(None, &type_definitions(CLASSES));
    assert!(missing.components.is_empty() && !missing.complete);
    assert_eq!(missing.family, FamilyState::Unread);
    let other = occurrences(None, &type_definitions(["UGS::OCC_part"]));
    assert!(other.complete);
    assert_eq!(other.family, FamilyState::None);
}

#[test]
fn each_cut_of_an_occurrence_leaves_out_its_state_and_no_other() {
    let whole = objects(b"");
    for len in 3..whole[COMPONENT].len() {
        let mut objects = whole.clone();
        objects[COMPONENT].truncate(len);
        let read = read(&objects);
        assert!(read.components.is_empty(), "{len}");
        assert_eq!((read.unread, read.complete), (1, true), "{len}");
    }
}

#[test]
fn a_part_that_was_made_from_a_family_names_the_family() {
    let mut objects = objects(b"");
    objects[MAIN] = main_object(To::Object(MEMBER));
    let family = ExtLink {
        section_kind: 2,
        object_id: 77,
    };
    assert_eq!(read(&objects).family, FamilyState::Member(family));
    for len in 0..objects[MEMBER].len() {
        let mut objects = objects.clone();
        objects[MEMBER].truncate(len);
        // An object has one byte or more.
        objects[MEMBER].push(0xff);
        assert_eq!(read(&objects).family, FamilyState::Unread, "{len}");
    }
    objects[MAIN] = main_object(To::Row(1));
    assert_eq!(read(&objects).family, FamilyState::Unread);
}
