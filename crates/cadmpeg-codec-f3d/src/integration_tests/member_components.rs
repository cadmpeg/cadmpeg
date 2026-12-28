// SPDX-License-Identifier: Apache-2.0
//! Component ownership through document and archive decode boundaries.

use std::collections::BTreeMap;

use cadmpeg_ir::CadIr;

use crate::loss::F3dLossCode;
use crate::test_support::assembly_fixture::{f3d_with_identity_xrefs, f3z_archive, XREF_ROLE};
use crate::test_support::native_fixture::decode_full;

/// Features in a root component and in two inner components. Each component has a body, and
/// features of an inner component pick a plane of the root component.
const ORIGIN_PLANE: &[u8] =
    include_bytes!("../../../../corpus/f3d/mirror_bodies_root_origin_plane.f3d");
const WORK_PLANE: &[u8] = include_bytes!("../../../../corpus/f3d/mirror_body_root_plane.f3d");

/// Features of an inner component that sweep a sketch of the root component. The inner
/// component moved after the pick.
const NESTED_SKETCH: &[u8] =
    include_bytes!("../../../../corpus/f3d/extrude_root_sketch_nested_moved.f3d");
const PASTED_SKETCH: &[u8] =
    include_bytes!("../../../../corpus/f3d/extrude_root_sketch_pasted_moved.f3d");
const REVOLVED_SKETCH: &[u8] =
    include_bytes!("../../../../corpus/f3d/revolve_root_sketch_moved.f3d");
const PROFILE_PLACEMENT: &str = "f3d:ProfilePlacement";

type Places = BTreeMap<String, (Option<String>, Vec<serde_json::Value>)>;

/// Each pick context and each profile placement of `value`, in document order.
fn contexts(value: &serde_json::Value, found: &mut Vec<serde_json::Value>) {
    match value {
        serde_json::Value::Object(fields) => {
            for (key, value) in fields {
                if (key == "context" && !value.is_null()) || key == PROFILE_PLACEMENT {
                    found.push(value.clone());
                } else {
                    contexts(value, found);
                }
            }
        }
        serde_json::Value::Array(values) => {
            for value in values {
                contexts(value, found);
            }
        }
        _ => {}
    }
}

/// The component and the pick contexts of each feature of the file `key`, by its native record.
fn stated_places(ir: &CadIr, key: Option<&str>) -> Places {
    ir.design
        .features
        .iter()
        .filter_map(|feature| {
            let native = feature.native_ref.as_ref()?;
            if cadmpeg_f3d_native::ids::member_key(native.as_str()) != key {
                return None;
            }
            let mut found = Vec::new();
            contexts(
                &cadmpeg_core::serde_erase::json::to_value(feature).unwrap(),
                &mut found,
            );
            let component = feature.component.as_ref().map(|id| id.as_str().to_owned());
            Some((native.as_str().to_owned(), (component, found)))
        })
        .collect()
}

/// Assert that the file `key` of `archived` states each owner and each pick context as the
/// file alone does. The file definition stands for the root component, and every other
/// identity takes the key. The file that places `key` holds that definition; `placer` is its
/// key and `@`, empty for the root document.
fn assert_as_alone(archived: &CadIr, (placer, key): (&str, &str), member: &[u8]) {
    let alone = decode_full(member);
    let root_component = alone.ir().design.scopes[0].definition.as_str().to_owned();
    let stated = stated_places(alone.ir(), None);
    let owners = stated.values().filter_map(|(owner, _)| owner.as_ref());
    assert!(owners.clone().any(|owner| *owner == root_component));
    assert!(owners.clone().any(|owner| *owner != root_component));
    assert!(stated.values().any(|(_, contexts)| !contexts.is_empty()));
    let expected = serde_json::to_string(&stated)
        .unwrap()
        .replace(&root_component, "ROOT")
        .replace("\"f3d:", &format!("\"f3d:{key}@"))
        .replace(
            "ROOT",
            &format!("f3d:{placer}xref:product-definition#{key}"),
        );
    let linked = stated_places(archived, Some(key));
    assert_eq!(serde_json::to_string(&linked).unwrap(), expected);
    for (owner, _) in linked.values() {
        let Some(owner) = owner else { continue };
        let definitions = &archived.model.product_definitions;
        assert!(definitions.iter().any(|held| held.id.as_str() == owner));
    }
}

#[test]
fn a_linked_document_states_the_owners_and_contexts_of_the_document_alone() {
    for member in [ORIGIN_PLANE, WORK_PLANE] {
        let root =
            f3d_with_identity_xrefs("assembly-design", "root.f3d", &[("member.f3d", XREF_ROLE)]);
        let archived = decode_full(&f3z_archive(
            "root.f3d",
            &[("root.f3d", &root), ("member.f3d", member)],
        ));
        assert_as_alone(archived.ir(), ("", "member.f3d"), member);
        let unstated = F3dLossCode::HistoryMemberComponentUnstated.kind();
        let losses = &archived.report().losses;
        assert!(losses.iter().all(|loss| loss.code != unstated));
    }
}

#[test]
fn a_linked_document_keeps_the_placement_of_a_profile_whose_component_moved() {
    let omitted = F3dLossCode::FeatureDesignOperandOmitted.kind();
    for member in [NESTED_SKETCH, PASTED_SKETCH, REVOLVED_SKETCH] {
        let root =
            f3d_with_identity_xrefs("assembly-design", "root.f3d", &[("member.f3d", XREF_ROLE)]);
        let archived = decode_full(&f3z_archive(
            "root.f3d",
            &[("root.f3d", &root), ("member.f3d", member)],
        ));
        assert_as_alone(archived.ir(), ("", "member.f3d"), member);
        let alone = decode_full(member);
        let placements = |result: &cadmpeg_ir::codec::DecodeResult| {
            let losses = result.report().losses.iter();
            losses
                .filter(|loss| loss.code == omitted && loss.message.contains(PROFILE_PLACEMENT))
                .count()
        };
        assert!(placements(&alone) > 0);
        assert_eq!(placements(&archived), placements(&alone));
    }
}

#[test]
fn repeated_links_share_owners_and_equal_local_ids_of_distinct_files_stay_separate() {
    let root = f3d_with_identity_xrefs(
        "assembly-design",
        "root.f3d",
        &[
            ("first.f3d", XREF_ROLE),
            ("first.f3d", "11111111-2222-4333-8444-555555555555"),
            ("second.f3d", "22222222-3333-4444-8555-666666666666"),
        ],
    );
    let archived = decode_full(&f3z_archive(
        "root.f3d",
        &[
            ("root.f3d", &root),
            ("first.f3d", ORIGIN_PLANE),
            ("second.f3d", ORIGIN_PLANE),
        ],
    ));
    for key in ["first.f3d", "second.f3d"] {
        assert_as_alone(archived.ir(), ("", key), ORIGIN_PLANE);
    }
    let occurrences = &archived.ir().model.occurrences;
    let placed = |key: &str| {
        let file = format!("f3d:xref:product-definition#{key}");
        let of_file = occurrences
            .iter()
            .filter(|held| held.prototype.as_str() == file);
        of_file.count()
    };
    assert_eq!((placed("first.f3d"), placed("second.f3d")), (2, 1));
}

#[test]
fn a_linked_document_with_further_links_keeps_each_history_in_its_own_file() {
    use std::io::{Cursor, Write};

    let mut zip = zip::ZipWriter::new_append(Cursor::new(ORIGIN_PLANE.to_vec())).unwrap();
    zip.start_file(
        "RedirectionsStream.dat",
        cadmpeg_container::member_options(zip::CompressionMethod::Stored),
    )
    .unwrap();
    zip.write_all(
        crate::test_support::assembly_fixture::redirections_json(
            "outer.f3d",
            &[("inner.f3d", XREF_ROLE)],
        )
        .as_bytes(),
    )
    .unwrap();
    let outer = zip.finish().unwrap().into_inner();
    let root = f3d_with_identity_xrefs("assembly-design", "root.f3d", &[("outer.f3d", XREF_ROLE)]);
    let archived = decode_full(&f3z_archive(
        "root.f3d",
        &[
            ("root.f3d", &root),
            ("outer.f3d", &outer),
            ("inner.f3d", WORK_PLANE),
        ],
    ));
    assert_as_alone(archived.ir(), ("", "outer.f3d"), ORIGIN_PLANE);
    assert_as_alone(archived.ir(), ("outer.f3d@", "inner.f3d"), WORK_PLANE);
}
