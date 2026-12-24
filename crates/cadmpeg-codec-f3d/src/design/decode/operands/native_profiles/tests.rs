// SPDX-License-Identifier: Apache-2.0

use super::{members, unstated_profile_losses, MemberRecords, Members};
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::face::DesignFaceOperand;
use crate::test_support::extrusion::new_body;
use crate::test_support::history::{
    bounded_face_member, four_face_bounded_operand, operand_group_wire,
};
use cadmpeg_core::serde_erase::json;

const STREAM: &str = "f3d:Design/BulkStream.dat";

fn group(members: &[u32]) -> DesignConstructionOperandGroup {
    let id = format!("{STREAM}:design-construction-operand-group#100");
    let mut wire = operand_group_wire(&id, 42, members);
    wire["record_index"] = 100.into();
    wire["scope_reference_ordinal"] = 0.into();
    wire["role"] = 279_172_874_240_u64.into();
    wire["extrude_role"] = "profile".into();
    json::from_value(wire).unwrap()
}

fn scope() -> DesignParameterScope {
    DesignParameterScope::empty(
        &format!("{STREAM}:design-parameter-scope#42"),
        DesignFeatureKind::Extrude,
        42,
    )
}

/// The member `record` with the faces `slots` and, where `named`, with names
/// that occur in the preceding state.
fn face(record: u32, ordinal: u32, slots: &[i64], named: bool) -> DesignFaceOperand {
    let mut member = bounded_face_member(100, record, ordinal);
    member.resolved_face_slots = slots.to_vec();
    member.recipe_references = if named {
        four_face_bounded_operand().recipe_references
    } else {
        Vec::new()
    };
    member
}

fn records<'a>(
    groups: &'a [DesignConstructionOperandGroup],
    faces: &'a [DesignFaceOperand],
) -> MemberRecords<'a> {
    MemberRecords {
        groups,
        headers: &[],
        faces,
        curves: &[],
        placements: &[],
    }
}

#[test]
fn each_member_without_a_face_has_a_cause() {
    let scope = scope();
    let groups = [group(&[110, 111, 112, 113])];
    let faces = [
        face(110, 0, &[7], true),
        face(111, 1, &[], true),
        face(112, 2, &[], false),
    ];
    let native = ProfileRef::Planar(PlanarProfileRef::Native(groups[0].id.clone()));
    let extrusion = new_body(&scope, native);
    let read = |sketchless: u32| {
        members(&extrusion, STREAM, &records(&groups, &faces), |record| {
            Ok(record == sketchless)
        })
        .unwrap()
    };
    let found = read(0).unwrap();
    assert_eq!(
        found,
        Members {
            absent: vec![112],
            open: vec![111],
            unread: vec![113],
        }
    );
    let reason = found.reason().unwrap();
    for member in ["[111]", "[112]", "[113]"] {
        assert!(reason.contains(member), "{reason}");
    }
    assert_eq!(read(113), None, "a selection without a Sketch");
    assert_eq!(Members::default().reason(), None);
}

#[test]
fn a_native_face_profile_names_its_feature_and_a_resolved_one_has_no_note() {
    let scope = scope();
    let groups = [group(&[110])];
    let archive = crate::test_support::zip_fixture::f3d_with_smbh_and_instance_properties_and_design_with_metastream(
        &[],
        &[],
        &[],
        &[],
    );
    let notes = |profile: PlanarProfileRef, slots: &[i64]| {
        let faces = [face(110, 0, slots, true)];
        let extrusion = new_body(&scope, ProfileRef::Planar(profile));
        crate::test_support::zip_fixture::with_scan(&archive, |scan| {
            unstated_profile_losses(
                scan,
                std::slice::from_ref(&extrusion),
                &records(&groups, &faces),
            )
            .unwrap()
        })
    };
    let native = || PlanarProfileRef::Native(groups[0].id.clone());
    let losses = notes(native(), &[]);
    let [loss] = losses.as_slice() else {
        panic!("one note: {losses:?}")
    };
    assert_eq!(loss.code.local_code(), "feature.profile-region-unresolved");
    let feature = crate::record_ids::neutral_feature_id(&scope);
    assert!(loss.message.starts_with(&format!(
        "Feature {feature} keeps its profile as a native pick: "
    )));
    assert!(notes(native(), &[7]).is_empty());
    let faces = PlanarProfileRef::historical_faces(1, vec![7], vec![groups[0].id.clone()]);
    assert!(notes(faces.unwrap(), &[7]).is_empty());
}
