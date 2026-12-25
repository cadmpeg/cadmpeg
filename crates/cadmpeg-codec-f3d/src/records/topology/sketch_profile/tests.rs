// SPDX-License-Identifier: Apache-2.0
//! Sketch-profile operands and profile region members.

use crate::test_support::assert_wire_preserved;
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;

fn sketch_profile_operand() -> super::DesignSketchProfileOperand {
    json::from_value(json!({
        "scope_reference_ordinal": 0, "record_index": 7, "byte_offset": 0,
        "class_tag": "300", "paired_class_tag": "301", "paired_byte_offset": 160,
        "asset_id": "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d", "asset_id_offset": 32,
        "entity_id": "Sketch_1", "entity_suffix": 1, "entity_reference_offset": 80
    }))
    .unwrap()
}

#[test]
fn sketch_profile_operand_borrowed_wire_matches_owned_wire_bytes() {
    let mut operand = sketch_profile_operand();
    for selection in [
        None,
        Some(super::DesignSketchProfileRegionSelection {
            atomic_regions: Vec::new(),
            record_index: 8,
            byte_offset: 90,
            class_tag: "302".to_owned().try_into().unwrap(),
            region_count_offset: 100,
            regions: Vec::new(),
            companion_class_tag: "303".to_owned().try_into().unwrap(),
            companion_byte_offset: 140,
        }),
    ] {
        operand.region_selection = selection;
        let owned = super::DesignSketchProfileOperandWire::from(operand.clone());
        assert_eq!(
            json::to_vec(&operand).unwrap(),
            json::to_vec(&owned).unwrap()
        );
    }
}

#[test]
fn a_member_of_kind_zero_reports_the_assumed_kind() {
    let member = |kind: u32| {
        json!({
            "kind": kind, "kind_offset": 0, "curve_primary_id": 5, "curve_primary_id_offset": 4,
            "incidence_words": [0, 0, 0, 0, 1, 1, 0, 0], "incidence_words_offset": 8,
        })
    };
    let selection = |own: u32, atomic: u32| -> super::DesignSketchProfileRegionSelection {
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
    assert!(operand.member_kind_assumption_loss().is_none());
    for (own, atomic, assumed) in [(2, 3, false), (0, 0, true), (3, 0, true), (0, 3, true)] {
        operand.region_selection = Some(selection(own, atomic));
        assert_eq!(
            operand.member_kind_assumption_loss().map(|loss| loss.code),
            assumed.then(|| crate::loss::F3dLossCode::FeatureProfileEntryKindAssumed.kind())
        );
    }
}

#[test]
fn sketch_profile_operand_native_retained_limit_refuses_before_clone() {
    let operand = sketch_profile_operand();
    crate::test_support::native_fixture::assert_nested_native_retained_limit(
        "f3d:native:sketch-profile#0",
        &operand,
        "design_parameter_scopes",
        &super::SKETCH_PROFILE_OPERAND_CLONE_COUNT,
    );
}

#[test]
fn profile_region_member_preserves_fixed_words_and_nonzero_incidence_values() {
    let wire = |kind: u32, identity: u64, words: [u32; 8]| {
        format!("{{\"kind\":{kind},\"kind_offset\":40,\"curve_primary_id\":{identity},\"curve_primary_id_offset\":44,\"incidence_words\":{},\"incidence_words_offset\":48}}", json::to_string(&words).expect("incidence words"))
    };
    for kind in [0, 2, 3] {
        for identity in [1, u64::from(u32::MAX)] {
            for flag in [0, 1] {
                for first in [1, 2, 3, 11, u32::MAX] {
                    for second in [1, 2, 3, 12, u32::MAX] {
                        let json = wire(kind, identity, [0, 0, 0, flag, first, second, 0, 0]);
                        assert_wire_preserved::<super::DesignSketchProfileRegionMember>(&json);
                    }
                }
            }
        }
    }
    for kind in [1, 4, u32::MAX] {
        let error = serde_json::from_str::<super::DesignSketchProfileRegionMember>(&wire(
            kind,
            1,
            [0, 0, 0, 0, 1, 1, 0, 0],
        ))
        .expect_err("fixed kind");
        assert!(error.to_string().contains("kind"));
    }
    for identity in [0, u64::from(u32::MAX) + 1, u64::MAX] {
        let error = serde_json::from_str::<super::DesignSketchProfileRegionMember>(&wire(
            3,
            identity,
            [0, 0, 0, 0, 1, 1, 0, 0],
        ))
        .expect_err("nonzero u32 identity");
        assert!(error.to_string().contains("curve_primary_id"));
    }
    // The word at index 1 is the secondary curve identity.
    let json = wire(3, 1, [0, 3, 0, 0, 1, 1, 0, 0]);
    let member: super::DesignSketchProfileRegionMember = assert_wire_preserved(&json);
    assert_eq!(
        member.curve_secondary_id.map(std::num::NonZeroU32::get),
        Some(3)
    );
    for index in [0, 2, 3, 4, 5, 6, 7] {
        let mut words = [0, 0, 0, 0, 1, 1, 0, 0];
        words[index] = if matches!(index, 4 | 5) { 0 } else { 3 };
        let error =
            serde_json::from_str::<super::DesignSketchProfileRegionMember>(&wire(3, 1, words))
                .expect_err("invalid incidence word");
        assert!(error.to_string().contains("incidence_words"));
    }
}

#[test]
fn sketch_profile_offsets_must_follow_their_predecessors() {
    use super::DesignSketchProfileOperand;
    let wire = json!({
        "scope_reference_ordinal": 0, "record_index": 7, "byte_offset": 0,
        "class_tag": "300", "paired_class_tag": "301", "paired_byte_offset": 160,
        "asset_id": "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d", "asset_id_offset": 32,
        "entity_id": "Sketch_1", "entity_suffix": 1, "entity_reference_offset": 80
    });
    let admitted: DesignSketchProfileOperand = json::from_value(wire.clone()).unwrap();
    let mut draft = admitted.into_draft();
    draft.byte_offset = draft.asset_id_offset;
    assert!(DesignSketchProfileOperand::try_new(draft).is_err());
    for (field, preceding) in [
        ("asset_id_offset", 0),
        ("entity_reference_offset", 32),
        ("paired_byte_offset", 80),
    ] {
        let mut invalid = wire.clone();
        invalid[field] = preceding.into();
        assert!(json::from_value::<DesignSketchProfileOperand>(invalid).is_err());
    }
}

fn selection_with_loops(holes: &[bool]) -> super::DesignSketchProfileRegionSelection {
    let loops: Vec<_> = holes
        .iter()
        .map(|hole| {
            json!({
                "member_count_offset": 0,
                "members": [],
                "hole": hole,
            })
        })
        .collect();
    json::from_value(json!({
        "record_index": 8, "byte_offset": 90, "class_tag": "302",
        "region_count_offset": 100, "regions": loops,
        "companion_class_tag": "303", "companion_byte_offset": 140
    }))
    .unwrap()
}

#[test]
fn selection_beyond_one_face_rings_is_reported() {
    // An outer loop whose later loops are holes: the exterior bytes are 1, 0, 0.
    assert!(selection_with_loops(&[false, true, true]).is_beyond_one_face_rings());
    // Only the last loop is a hole, or every loop is outer.
    assert!(!selection_with_loops(&[false, true]).is_beyond_one_face_rings());
    assert!(!selection_with_loops(&[false, false]).is_beyond_one_face_rings());
}

#[test]
fn selection_with_atomic_regions_is_beyond_one_face_rings() {
    let mut selection = selection_with_loops(&[false]);
    assert!(!selection.is_beyond_one_face_rings());
    selection
        .atomic_regions
        .push(super::DesignSketchProfileAtomicRegion {
            region_ordinal: 0,
            loop_count_offset: 0,
            loops: Vec::new(),
        });
    assert!(selection.is_beyond_one_face_rings());
}

#[test]
fn selection_with_two_selected_regions_is_beyond_one_face_rings() {
    let mut selection = selection_with_loops(&[false, false]);
    assert!(!selection.is_beyond_one_face_rings());
    selection.regions[1].region_ordinal = 1;
    assert!(selection.is_beyond_one_face_rings());
}
