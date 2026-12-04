// SPDX-License-Identifier: Apache-2.0

use super::{group, names, Document};
use crate::design::decode::scopes::parameter_scope::parse_parameter_scope;
use crate::design::test_support::indexed_record_offsets_for_test;
use crate::records::feature::scope::DesignParameterScope;
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::extrude_selection::DesignOperandRole;
use crate::test_support::lp_utf16;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::body::Heal;
use cadmpeg_ir::design::selection::Picks;

fn named_delete_scope(kind: &str, label: &str) -> Vec<u8> {
    let mut bytes = vec![0; 127];
    bytes[0..4].copy_from_slice(&3u32.to_le_bytes());
    bytes[4..7].copy_from_slice(b"361");
    bytes[7..11].copy_from_slice(&77u32.to_le_bytes());
    bytes[20] = 1;
    bytes[33..37].copy_from_slice(&1u32.to_le_bytes());
    bytes[37] = 1;
    bytes[38..42].copy_from_slice(&100u32.to_le_bytes());
    bytes.extend_from_slice(&2u32.to_le_bytes());
    for member in [100u32, 200] {
        bytes.push(1);
        bytes.extend_from_slice(&member.to_le_bytes());
        bytes.extend_from_slice(&[0; 6]);
    }
    bytes.extend_from_slice(&7u32.to_le_bytes());
    lp_utf16(&mut bytes, kind);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 4]);
    lp_utf16(&mut bytes, label);
    bytes.extend_from_slice(&[0; 7]);
    bytes.extend_from_slice(&[1, 90]);
    bytes.extend_from_slice(&1u64.to_le_bytes());
    bytes.extend_from_slice(&[0; 2]);
    bytes.extend_from_slice(&9u32.to_le_bytes());
    bytes.extend_from_slice(&257u32.to_le_bytes());
    bytes.extend_from_slice(&0.25f64.to_le_bytes());
    bytes.extend_from_slice(&257u32.to_le_bytes());
    bytes.extend_from_slice(&[1, 89]);
    bytes.extend_from_slice(&1u64.to_le_bytes());
    bytes.extend_from_slice(&[0, 1, 0, 0, 1, 88]);
    bytes.extend_from_slice(&1u64.to_le_bytes());
    bytes.extend_from_slice(&[0; 3]);
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"258");
    bytes.extend_from_slice(&77u32.to_le_bytes());
    bytes
}

fn parsed(bytes: &[u8]) -> DesignParameterScope {
    let mut scope = parse_parameter_scope(
        bytes,
        &indexed_record_offsets_for_test(bytes),
        77,
        &"361".to_owned().try_into().unwrap(),
        0,
    )
    .unwrap()
    .unwrap();
    scope.id = format!("{}:design-parameter-scope#77", super::STREAM);
    scope
}

fn face_group() -> DesignConstructionOperandGroup {
    let mut group = group(0, 100, &[200], DesignOperandRole::ROLE_0X10);
    group.scope_record_index = 77;
    group
}

#[test]
fn named_delete_faces_project_with_their_healing_mode_and_display_label() {
    for (kind, heal) in [
        ("DeleteFace", Heal::Extend),
        ("SurfaceDeleteFace", Heal::Open),
    ] {
        for label in ["Remove selected faces", "Face \u{1f30a}"] {
            let scopes = [parsed(&named_delete_scope(kind, label))];
            let timelines = crate::design::test_support::synthetic_feature_timelines(&scopes);
            let ordinals = crate::design::features::ordinals(&scopes, &timelines);
            let features = crate::design::features::read(&scopes, &ordinals, &[], &mut Vec::new());
            assert_eq!(features.len(), 1);
            assert_eq!(features[0].name, label);
            let document = Document::new(scopes).groups([face_group()]);
            let FeatureOperation::DeleteFaces(delete) = document.stated().operation else {
                panic!("expected a face deletion")
            };
            assert_eq!(names(&delete.faces), [200]);
            assert_eq!(delete.heal, Some(heal.clone()));
        }
    }
}

#[test]
fn fixed_surface_delete_faces_project_with_the_wide_prologue() {
    for count_offset in [123, 128, 134] {
        let named = named_delete_scope("SurfaceDeleteFace", "Unused");
        let mut bytes = named[..127].to_vec();
        bytes.resize(count_offset, 0);
        bytes.extend_from_slice(&named[127..195]);
        let mut tail = [0; 76];
        tail[0..4].copy_from_slice(&1u32.to_le_bytes());
        tail[30..34].copy_from_slice(&2u32.to_le_bytes());
        bytes.extend_from_slice(&tail);
        bytes.extend_from_slice(&3u32.to_le_bytes());
        bytes.extend_from_slice(b"258");
        bytes.extend_from_slice(&77u32.to_le_bytes());
        let document = Document::new([parsed(&bytes)]).groups([face_group()]);
        let FeatureOperation::DeleteFaces(delete) = document.stated().operation else {
            panic!("expected a face deletion")
        };
        assert_eq!(names(&delete.faces), [200]);
        assert_eq!(delete.heal, Some(Heal::Open));
    }
}

#[test]
fn delete_faces_preserve_unknown_frames_and_missing_group_definitions() {
    for (kind, heal) in [
        ("DeleteFace", Heal::Extend),
        ("SurfaceDeleteFace", Heal::Open),
    ] {
        for unfamiliar_frame in [false, true] {
            for missing_group in [false, true] {
                let mut bytes = named_delete_scope(kind, "Remove faces");
                if unfamiliar_frame {
                    bytes.splice(127..127, [0; 73]);
                }
                let mut document = Document::new([parsed(&bytes)]);
                if !missing_group {
                    document = document.groups([face_group()]);
                }
                let FeatureOperation::DeleteFaces(delete) = document.stated().operation else {
                    panic!("expected a face deletion")
                };
                if missing_group {
                    assert!(matches!(delete.faces.picks, Picks::Unread));
                } else {
                    assert_eq!(names(&delete.faces), [200]);
                }
                assert_eq!(delete.heal, Some(heal.clone()));
            }
        }
    }
}
