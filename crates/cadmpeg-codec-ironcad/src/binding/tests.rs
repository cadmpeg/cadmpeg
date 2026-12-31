// SPDX-License-Identifier: Apache-2.0

use super::{bind, Place, ResultSpan};
use crate::placement::{Role, SceneRecord};
use crate::shape_contents::{ObjectKind, SceneObject};
use crate::tree::Assembly;

fn record(name: &str, role: Role, id: Option<u32>) -> SceneRecord {
    SceneRecord {
        name: name.to_owned(),
        role,
        id,
        tree_path: None,
        copy: false,
        paths: Vec::new(),
        transform: None,
        matrix_searched: false,
        version_unrecognized: false,
        embedded: None,
        properties: Vec::new(),
        unread_property: None,
    }
}

fn copy(name: &str, id: Option<u32>, paths: &[&[u32]]) -> SceneRecord {
    SceneRecord {
        copy: true,
        paths: paths.iter().map(|path| path.to_vec()).collect(),
        ..record(name, Role::Part, id)
    }
}

fn object(id: u32, name: &str, end: u64, kind: ObjectKind) -> SceneObject {
    SceneObject {
        id,
        name: name.to_owned(),
        end,
        kind,
    }
}

fn span(child_start: usize, end: usize, assembly: Option<usize>) -> ResultSpan {
    ResultSpan {
        child_start,
        end,
        assembly,
    }
}

#[test]
fn an_identifier_of_another_kind_falls_back_to_the_name() {
    let objects = [
        object(0x45, "Brewer", 200, ObjectKind::Body),
        object(0x53, "Brewer", 200, ObjectKind::Assembly),
    ];
    let records = [
        record("Brewer", Role::Part, Some(0x53)),
        record("Brewer", Role::Assembly, None),
    ];
    let results = [span(50, 200, Some(0))];
    let assemblies = [Assembly {
        parent: None,
        end: 200,
    }];
    let binding = bind(&records, &objects, &results, &assemblies);
    assert_eq!(
        binding.places,
        [Some(Place::Part(0)), Some(Place::Assembly(0))]
    );
}

#[test]
fn a_copy_at_an_empty_node_takes_the_body_its_path_names() {
    let objects = [
        object(0x56, "Stool", 208, ObjectKind::Body),
        object(0x57, "Stool", 300, ObjectKind::Body),
        object(0x57, "Stool", 400, ObjectKind::Body),
        object(0x40, "Scene", 500, ObjectKind::Assembly),
    ];
    let records = [
        copy("Stool", Some(0x56), &[&[0x40, 0x57]]),
        record("Stool", Role::Part, Some(0x57)),
    ];
    let results = [span(210, 300, None), span(310, 400, Some(0))];
    let assemblies = [Assembly {
        parent: None,
        end: 500,
    }];
    let binding = bind(&records, &objects, &results, &assemblies);
    assert_eq!(binding.places[0], Some(Place::Part(1)));
}

#[test]
fn an_unnamed_first_child_takes_the_next_object_and_a_repeat_binds_nothing() {
    let objects = [
        object(0x49, "Knob", 100, ObjectKind::Body),
        object(0x47, "Door", 200, ObjectKind::Body),
        object(0x4f, "Drawers", 200, ObjectKind::Assembly),
    ];
    let records = [
        record("", Role::Part, Some(0x4f)),
        record("", Role::Part, Some(0x47)),
        copy("", Some(0x47), &[]),
    ];
    let results = [span(10, 100, Some(0)), span(110, 200, Some(0))];
    let assemblies = [Assembly {
        parent: None,
        end: 200,
    }];
    let binding = bind(&records, &objects, &results, &assemblies);
    assert_eq!(
        binding.places,
        [Some(Place::Part(0)), Some(Place::Part(1)), None]
    );
    assert_eq!(binding.repeats, [false, false, true]);
}

#[test]
fn assemblies_that_end_together_take_their_nodes_in_closing_order() {
    let objects = [
        object(0x4d, "Drawer", 600, ObjectKind::Assembly),
        object(0x4e, "Drawer", 600, ObjectKind::Assembly),
        object(0x4f, "Drawers", 600, ObjectKind::Assembly),
    ];
    let records = [
        record("Drawer", Role::Assembly, None),
        copy("Drawer", None, &[]),
        record("Drawers", Role::Assembly, None),
    ];
    let assemblies = [
        Assembly {
            parent: Some(1),
            end: 600,
        },
        Assembly {
            parent: None,
            end: 600,
        },
    ];
    let binding = bind(&records, &objects, &[], &assemblies);
    assert_eq!(
        binding.places,
        [
            Some(Place::Assembly(0)),
            Some(Place::Assembly(0)),
            Some(Place::Assembly(1))
        ]
    );
    assert!(!binding.structural);
}

#[test]
fn tree_path_binding_resolves_duplicate_part_names_in_distinct_assemblies_structurally() {
    let objects = [
        object(10, "Bolt", 100, ObjectKind::Body),
        object(20, "Left", 100, ObjectKind::Assembly),
        object(10, "Bolt", 200, ObjectKind::Body),
        object(30, "Right", 200, ObjectKind::Assembly),
    ];
    let mut left_bolt = record("Bolt", Role::Part, Some(10));
    left_bolt.tree_path = Some(vec![20, 10]);
    let mut left_asm = record("Left", Role::Assembly, Some(20));
    left_asm.tree_path = Some(vec![20]);
    let mut right_bolt = record("Bolt", Role::Part, Some(10));
    right_bolt.tree_path = Some(vec![30, 10]);
    let mut right_asm = record("Right", Role::Assembly, Some(30));
    right_asm.tree_path = Some(vec![30]);
    let records = [left_bolt, left_asm, right_bolt, right_asm];
    let results = [span(10, 100, Some(0)), span(110, 200, Some(1))];
    let assemblies = [
        Assembly {
            parent: None,
            end: 100,
        },
        Assembly {
            parent: None,
            end: 200,
        },
    ];
    let binding = bind(&records, &objects, &results, &assemblies);
    assert!(binding.structural);
    assert_eq!(
        binding.places,
        [
            Some(Place::Part(0)),
            Some(Place::Assembly(0)),
            Some(Place::Part(1)),
            Some(Place::Assembly(1)),
        ]
    );
}

#[test]
fn a_repeat_record_that_gets_no_place_is_reported() {
    let objects = [
        object(0x49, "Knob", 100, ObjectKind::Body),
        object(0x47, "Door", 200, ObjectKind::Body),
        object(0x4f, "Drawers", 200, ObjectKind::Assembly),
    ];
    let records = [
        record("", Role::Part, Some(0x4f)),
        record("", Role::Part, Some(0x47)),
        copy("", Some(0x47), &[]),
    ];
    let results = [span(10, 100, Some(0)), span(110, 200, Some(0))];
    let assemblies = [Assembly {
        parent: None,
        end: 200,
    }];
    let mut losses = Vec::new();
    crate::decode::identity_binding(&records, &objects, &results, &assemblies, &mut losses);
    assert_eq!(
        losses
            .iter()
            .filter(|loss| loss.code == crate::loss::IronCadLossCode::PlacementUnbound.note("").code)
            .count(),
        1
    );
}
