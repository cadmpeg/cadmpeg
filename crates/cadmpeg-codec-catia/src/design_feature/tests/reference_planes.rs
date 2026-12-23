// SPDX-License-Identifier: Apache-2.0
//! Reference-plane owner transfer tests.

use crate::design_feature::tests::compact_entity;
use crate::design_feature::tests::declared_object;
use crate::design_feature::tests::design_object;
use crate::design_feature::tests::object_record;
use crate::design_feature::tests::transfer_native;
use crate::native::CatiaNative;
use crate::native::CatiaObjectGraph;
use crate::operation::Operation;
use std::collections::HashSet;

#[test]
fn transfers_exact_reference_plane_owners_as_planes() {
    for (class_name, class_entry) in [
        ("GSMPlaneAngle", "plane-angle-entry"),
        ("GSMPlaneOffset", "plane-offset-entry"),
    ] {
        let parent = design_object("synthetic:test:object#parent-object", None);
        let plane = declared_object(
            "synthetic:test:object#plane-object",
            Some("synthetic:test:object#parent-object"),
            21,
            "plane-record",
            class_name,
            class_entry,
        );
        let native = CatiaNative {
            design_objects: vec![parent, plane],
            object_graphs: vec![CatiaObjectGraph {
                id: "graph".to_string(),
                byte_offset: 0,
                byte_len: 0,
                finjpl_segment: None,
                outer_container: None,
                catalog_byte_offset: None,
                catalog: None,
                legacy_run: None,
                records: vec![
                    object_record("parent-record", None, Some(15), None, None, None),
                    object_record(
                        "plane-record",
                        Some("synthetic:test:object#parent-object"),
                        Some(21),
                        Some(15),
                        Some(class_name),
                        Some(class_entry),
                    ),
                ],
            }],
            ..CatiaNative::default()
        };

        let transfer =
            crate::test_support::with_service_context(|ctx| transfer_native(ctx, &native)).unwrap();

        assert_eq!(transfer.operations.len(), 1);
        assert_eq!(transfer.operations[0].operation, Operation::Plane);
        assert_eq!(
            transfer.operations[0].native_ref,
            "synthetic:test:object#plane-object"
        );
        assert_eq!(
            transfer.reference_plane_records,
            HashSet::from(["plane-record".to_string()])
        );
        assert_eq!(
            transfer.consumed_records().cloned().collect::<HashSet<_>>(),
            HashSet::from(["plane-record".to_string()])
        );
    }
}

/// A reference-plane owner transfers only where the owner entity's compact
/// class is a plane class (`catia.md` §7.3.2).
#[test]
fn a_reference_plane_owner_whose_entity_is_another_class_is_no_plane() {
    assert_eq!(planes("GSMPlaneOffset", None).len(), 1);
    assert_eq!(planes("Pad", None).len(), 0);
    assert_eq!(planes("", None).len(), 1);
}

/// A definition record that a plane owns states that plane (`catia.md`
/// §7.3.2).
#[test]
fn a_definition_record_that_a_plane_owns_states_its_owner() {
    for (owner, stated) in [
        ("GSMPlane", "parent-object"),
        ("HybridBody", "plane-object"),
    ] {
        assert_eq!(
            planes("GSMPlaneOffset", Some(owner)),
            [format!("synthetic:test:object#{stated}")]
        );
    }
}

/// The objects that transfer as planes: an object of class `class` with the
/// declaration of an offset plane, in an owner of class `owner`.
fn planes(class: &str, owner: Option<&str>) -> Vec<String> {
    let parent = match owner {
        Some(owner) => declared_object(
            "synthetic:test:object#parent-object",
            None,
            15,
            "parent-record",
            owner,
            "parent-entry",
        ),
        None => design_object("synthetic:test:object#parent-object", None),
    };
    let plane = declared_object(
        "synthetic:test:object#plane-object",
        Some("synthetic:test:object#parent-object"),
        21,
        "plane-record",
        "GSMPlaneOffset",
        "plane-offset-entry",
    );
    let mut native = CatiaNative {
        design_objects: vec![parent, plane],
        object_graphs: vec![CatiaObjectGraph {
            id: "graph".to_string(),
            byte_offset: 0,
            byte_len: 0,
            finjpl_segment: None,
            outer_container: None,
            catalog_byte_offset: None,
            catalog: None,
            legacy_run: None,
            records: vec![
                object_record("parent-record", None, Some(15), None, None, None),
                object_record(
                    "plane-record",
                    Some("synthetic:test:object#parent-object"),
                    Some(21),
                    Some(15),
                    Some("GSMPlaneOffset"),
                    Some("plane-offset-entry"),
                ),
            ],
        }],
        ..CatiaNative::default()
    };
    native.entity_records = std::iter::once((1, class))
        .chain(owner.map(|owner| (0, owner)))
        .map(|(record, class)| compact_entity(&mut native.object_graphs[0].records[record], class))
        .collect();
    crate::test_support::with_service_context(|ctx| transfer_native(ctx, &native))
        .unwrap()
        .operations
        .into_iter()
        .map(|operation| operation.native_ref)
        .collect()
}
