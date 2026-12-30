// SPDX-License-Identifier: Apache-2.0

use std::collections::HashMap;

use super::withdraw;
use crate::design::decode::operands::limit_places::{LimitPlace, LimitPlaces};
use crate::design::decode::operands::lost_references::LostReferences;
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::loss::F3dLossCode;
use crate::test_support::extrusion::new_body;
use crate::test_support::history::{bounded_face_member, history_scope, operand_group_wire};
use crate::test_support::indexed_header;
use crate::test_support::lost_reference_records::{marker_payload, status_payload};
use crate::test_support::streams_fixture::design_metastream;
use crate::test_support::zip_fixture::{design_stream_archive, with_scan};
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::records::feature::extrude::limit_face::DesignOccurrencePlace;
use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;
use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_ir::report::loss::LossNote;

const STREAM: &str = "f3d:Design/BulkStream.dat";
const GROUP: &str = "f3d:Design/BulkStream.dat:design-construction-operand-group#100";
/// The role of a profile group.
const PROFILE: u64 = 0x41 << 32;
const CACHED: u32 = 7300;
const FOUND: u32 = 7400;
const USE_CACHE: &str = "ENTITY_REFERENCE_LOST_USE_CACHE";

fn lost(marker: &str) -> LostReferences {
    let mut bulk = Vec::new();
    indexed_header(&mut bulk, *b"301", CACHED);
    bulk.extend_from_slice(&[0; 10]);
    indexed_header(&mut bulk, *b"304", CACHED + 2);
    bulk.extend_from_slice(&status_payload(&[CACHED + 3], None));
    indexed_header(&mut bulk, *b"305", CACHED + 3);
    bulk.extend_from_slice(&marker_payload(marker));
    indexed_header(&mut bulk, *b"306", CACHED + 4);
    let entry = "FusionAssetName[Active]/Design1/BulkStream.dat";
    let archive = design_stream_archive(entry, &bulk, &design_metastream(&[]));
    let read = with_scan(&archive, |scan| LostReferences::read(scan).unwrap());
    let mut lost = LostReferences::default();
    lost.merge_mapped(read, |_| STREAM.to_owned());
    lost
}

fn places() -> HashMap<String, LimitPlaces> {
    let context = "11111111-1111-1111-1111-111111111111";
    let place = || LimitPlace {
        context: context.to_owned().try_into().unwrap(),
        place: DesignOccurrencePlace {
            keys: vec![context.to_owned().try_into().unwrap()],
            placement: SketchPlacementMatrix::IDENTITY,
        },
    };
    HashMap::from([(
        GROUP.to_owned(),
        LimitPlaces {
            own: place(),
            target: place(),
            confirmed: None,
        },
    )])
}

struct Withdrawn {
    profile: ProfileRef,
    inferred: bool,
    slots: Vec<Vec<i64>>,
    places: usize,
    losses: Vec<LossNote>,
}

/// The state that [`withdraw`] leaves of a profile whose members select one face
/// each, faces 7, 8 and on. The first two losses name the group and its first
/// member, and the third names another record.
fn withdrawn(marker: &str, records: &[u32], native: &[&str]) -> Withdrawn {
    let mut wire = operand_group_wire(GROUP, 42, records);
    wire["role"] = PROFILE.into();
    let mut group: DesignConstructionOperandGroup = json::from_value(wire).unwrap();
    group.record_index = 100;
    let slots = (7..).take(records.len()).collect::<Vec<i64>>();
    let mut operands = Vec::new();
    for ((ordinal, record), slot) in (0..).zip(records).zip(&slots) {
        let mut operand = bounded_face_member(100, *record, ordinal);
        operand.resolved_face_slots = vec![*slot];
        operands.push(operand);
    }
    let scope = history_scope(
        &format!("{STREAM}:design-parameter-scope#42"),
        DesignFeatureKind::Extrude,
        42,
        Some(2),
        Some(1),
    );
    let native = native.iter().map(|id| (*id).to_owned()).collect();
    let faces = PlanarProfileRef::historical_faces(1, slots, native).unwrap();
    let mut extrusion = new_body(&scope, ProfileRef::Planar(faces));
    extrusion.inferred = true;
    let mut losses = losses(&operands[0].id);
    let mut places = places();
    withdraw(
        std::slice::from_mut(&mut extrusion),
        &mut operands,
        &[group],
        &lost(marker),
        &mut places,
        &mut losses,
    );
    Withdrawn {
        profile: extrusion.profile.clone(),
        inferred: extrusion.inferred,
        slots: operands
            .into_iter()
            .map(|operand| operand.resolved_face_slots)
            .collect(),
        places: places.len(),
        losses,
    }
}

fn losses(member: &str) -> Vec<LossNote> {
    let order = F3dLossCode::FeatureExtrudeProfileFaceOrderAssumed;
    let own_name = F3dLossCode::FeatureFaceRecipeOwnNameAssumed;
    vec![
        order.note(format!("Extrude profile group {GROUP}: its members.")),
        own_name.note(format!("Face operand {member} selects a face.")),
        own_name.note(format!("Face operand {member}1 selects a face.")),
    ]
}

fn member(record: u32) -> String {
    bounded_face_member(100, record, 0).id
}

fn native(id: &str) -> ProfileRef {
    ProfileRef::Planar(PlanarProfileRef::Native(id.to_owned()))
}

#[test]
fn a_profile_member_that_uses_cached_geometry_selects_no_face() {
    let left = withdrawn(USE_CACHE, &[CACHED], &[GROUP]);
    assert_eq!(left.profile, native(GROUP));
    assert!(!left.inferred);
    assert_eq!(left.slots, [vec![]]);
    assert_eq!(left.places, 0);
    assert_eq!(left.losses, losses(&member(CACHED))[2..]);
}

#[test]
fn the_other_members_of_the_group_keep_their_faces_and_the_loss_of_the_group() {
    let left = withdrawn(USE_CACHE, &[CACHED, FOUND], &[GROUP]);
    assert_eq!(left.profile, native(GROUP));
    assert_eq!(left.slots, [vec![], vec![8]]);
    let [order, _, other] = losses(&member(CACHED)).try_into().unwrap();
    assert_eq!(left.losses, [order, other]);
}

#[test]
fn a_profile_of_several_groups_becomes_the_profile_of_the_feature() {
    let left = withdrawn(USE_CACHE, &[CACHED], &[GROUP, "another"]);
    let scope = format!("{STREAM}:design-parameter-scope#42");
    assert_eq!(left.profile, native(&scope));
}

#[test]
fn a_member_without_cached_geometry_keeps_its_face() {
    for (marker, record) in [("FACE_REFERENCE_LOST", CACHED), (USE_CACHE, FOUND)] {
        let left = withdrawn(marker, &[record], &[GROUP]);
        assert!(
            matches!(
                left.profile,
                ProfileRef::Planar(PlanarProfileRef::HistoricalFaces { .. })
            ),
            "{marker} {record}"
        );
        assert!(left.inferred);
        assert_eq!(left.slots, [vec![7]]);
        assert_eq!(left.places, 1);
        assert_eq!(left.losses, losses(&member(record)));
    }
}
