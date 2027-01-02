// SPDX-License-Identifier: Apache-2.0

use super::{materials, Material, Materials};
use crate::om::model_objects::{ModelObjectTable, OmSectionSpan};
use crate::test_support::test_materials::{material, objects, section, Body, CLASSES, MATERIAL};
use crate::test_support::type_definitions;

fn read(objects: &[Vec<u8>]) -> Materials {
    let bytes = section(objects);
    let table = ModelObjectTable::parse(OmSectionSpan {
        file_offset: 0,
        bytes: &bytes,
    })
    .expect("object table");
    materials(Some(&table), &type_definitions(CLASSES))
}

#[track_caller]
fn only(read: &Materials) -> &Material {
    let [material] = read.read.as_slice() else {
        panic!("one material: {read:?}");
    };
    material
}

#[test]
fn a_material_states_its_name_its_library_and_its_bodies() {
    for (library, stated) in [("steels.xml", Some("steels.xml")), ("", None)] {
        for bodies in [&[Body::First][..], &[Body::First, Body::Second]] {
            let mut objects = objects(&[]);
            objects[MATERIAL] = material("Alloy", library, bodies, 4);
            let read = read(&objects);
            assert_eq!((read.unread, read.complete), (0, true));
            let material = only(&read);
            assert_eq!(material.name.as_deref(), Some("Alloy"));
            assert_eq!(material.library.as_deref(), stated);
            let places = bodies.iter().map(|body| body.place());
            assert_eq!(material.bodies, places.collect::<Vec<_>>());
        }
    }
}

#[test]
fn a_material_that_the_part_does_not_have_now_is_not_an_unread_one() {
    let mut objects = objects(&[]);
    objects[MATERIAL] = material("Alloy", "", &[Body::First], 1);
    let read = read(&objects);
    assert!(read.read.is_empty());
    assert_eq!((read.unread, read.complete), (0, true));
}

#[test]
fn a_cut_material_is_unread() {
    let objects = objects(&[]);
    // The link to the values and the bytes behind it are not read.
    for len in 3..objects[MATERIAL].len() - 5 {
        let mut objects = objects.clone();
        objects[MATERIAL].truncate(len);
        let read = read(&objects);
        assert!(read.read.is_empty(), "{len}");
        assert_eq!((read.unread, read.complete), (1, true), "{len}");
    }
    assert!(!materials(None, &type_definitions(CLASSES)).complete);
}
