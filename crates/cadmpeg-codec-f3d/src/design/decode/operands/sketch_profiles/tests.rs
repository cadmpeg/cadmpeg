// SPDX-License-Identifier: Apache-2.0
//! Sketch-profile operands and profile region members.

use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;

fn sketch_profile_operand(
) -> cadmpeg_f3d_native::records::topology::sketch_profile::DesignSketchProfileOperand {
    json::from_value(json!({
        "scope_reference_ordinal": 0, "record_index": 7, "byte_offset": 0,
        "class_tag": "300", "paired_class_tag": "301", "paired_byte_offset": 160,
        "asset_id": "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d", "asset_id_offset": 32,
        "entity_id": "Sketch_1", "entity_suffix": 1, "entity_reference_offset": 80
    }))
    .unwrap()
}

#[test]
fn the_selected_regions_of_an_operand_are_region_groups() {
    let ring = |region: u32, hole: bool, curves: &[u32], kind: u32| {
        let members = curves
            .iter()
            .map(|curve| {
                json!({
                    "kind": kind, "kind_offset": 0,
                    "curve_primary_id": curve, "curve_primary_id_offset": 4,
                    "incidence_words": [0, 0, 0, 1, 1, 1, 0, 0], "incidence_words_offset": 8,
                })
            })
            .collect::<Vec<_>>();
        json!({
            "member_count_offset": 104, "members": members,
            "region_ordinal": region, "hole": hole
        })
    };
    let selection = json::from_value(json!({
        "record_index": 8, "byte_offset": 90, "class_tag": "302", "region_count_offset": 100,
        "regions": [
            ring(0, false, &[5, 6, 7], 2),
            ring(0, true, &[8], 2),
            ring(1, false, &[9, 10], 0),
        ],
        "companion_class_tag": "303", "companion_byte_offset": 200,
    }))
    .unwrap();
    let groups = super::region_groups(&selection);
    let shape = groups
        .iter()
        .map(|group| {
            assert!(group.further.is_empty());
            group
                .region
                .iter()
                .map(|ring| {
                    let curves = ring.entries.iter().map(|entry| entry.primary_id);
                    (ring.outer, curves.collect::<Vec<_>>())
                })
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    assert_eq!(
        shape,
        [
            vec![(true, vec![5, 6, 7]), (false, vec![8])],
            vec![(true, vec![9, 10])],
        ]
    );
    let kinds = groups
        .iter()
        .flat_map(|group| &group.region)
        .flat_map(|ring| &ring.entries)
        .map(|entry| entry.assumed_kind)
        .collect::<Vec<_>>();
    assert_eq!(kinds, [None, None, None, None, Some(0), Some(0)]);
}

#[test]
fn a_member_of_kind_zero_reports_the_assumed_kind() {
    let member = |kind: u32| {
        json!({
            "kind": kind, "kind_offset": 0, "curve_primary_id": 5, "curve_primary_id_offset": 4,
            "incidence_words": [0, 0, 0, 0, 1, 1, 0, 0], "incidence_words_offset": 8,
        })
    };
    let selection =
        |own: u32,
         atomic: u32|
         -> cadmpeg_f3d_native::records::topology::sketch_profile::DesignSketchProfileRegionSelection {
            json::from_value(json!({
            "record_index": 8, "byte_offset": 90, "class_tag": "302", "region_count_offset": 100,
            "regions": [{"member_count_offset": 104, "members": [member(own)]}],
            "atomic_regions": [{
                "region_ordinal": 0, "loop_count_offset": 150,
                "loops": [{"member_count_offset": 154, "members": [member(atomic)]}],
            }],
            "companion_class_tag": "303", "companion_byte_offset": 200,
        }))
        .unwrap()
        };
    let mut operand = sketch_profile_operand();
    assert!(super::profile_member_kind_assumption_loss(&operand).is_none());
    for (own, atomic, assumed) in [(2, 3, false), (0, 0, true), (3, 0, true), (0, 3, true)] {
        operand.region_selection = Some(selection(own, atomic));
        assert_eq!(
            super::profile_member_kind_assumption_loss(&operand).map(|loss| loss.code),
            assumed.then(|| crate::loss::F3dLossCode::FeatureProfileEntryKindAssumed.kind())
        );
    }
}

#[test]
fn rings_take_the_place_of_a_native_profile_and_of_lost_faces() {
    use crate::design::profiles::{PlanarProfileRef, ProfileRef};

    let planar = ProfileRef::Planar;
    let native = planar(PlanarProfileRef::Native("group".into()));
    let faces = planar(PlanarProfileRef::Faces(vec![
        cadmpeg_f3d_native::ids::brep_face_id(7),
    ]));
    for (profile, is_lost, gives_way) in [
        (&native, false, true),
        (&native, true, true),
        (&faces, false, false),
        (&faces, true, true),
    ] {
        assert_eq!(super::gives_way_to_rings(profile, is_lost), gives_way);
    }
}
