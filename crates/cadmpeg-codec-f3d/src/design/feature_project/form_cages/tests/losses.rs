// SPDX-License-Identifier: Apache-2.0
//! The losses that a Form scope charges, each from the records that cause it.

use std::io::{Cursor, Write};

use super::*;
use crate::loss::F3dLossCode;

const DESIGN: &str = "FusionAssetName[Active]/Design1";
const BODY_TYPE: &str = "FA1F0081-C9A1-4E14-8F25-D12DD868ED90";
const BODY_BASE_TYPE: &str = "CB844AB6-240D-4FC9-9C9F-3679DC896D6F";
const SERIALIZER_TYPE: &str = "830A2A2B-0AA9-4D6A-ACA1-F7A2B2A06571";
const SURFACE_TYPE: &str = "22709494-9149-4A70-A829-7D748A7B5DB1";
const SELECTION_TYPE: &str = "E079B079-016A-43C2-ACC7-9627B32A8960";
const CONTAINER_TYPE: &str = "CD57BC48-50EC-47DC-975A-FB6DEA72F4DA";
const SCENE_TYPE: &str = "702b9cd2-537c-429e-8cc4-22beeeb98c37";
const TRACKED_TYPE: &str = "C46D3EEB-40E1-43FA-83DC-9CB204335417";

type Rows<'a> = &'a [(&'a str, u32, &'a [u64])];

/// The types of the records of [`two_body_form_stream`].
const TWO_BODY_ROWS: Rows<'static> = &[
    (BODY_TYPE, 11, &[500, 300]),
    (SERIALIZER_TYPE, 0, &[299, 499]),
    (SURFACE_TYPE, 0, &[296, 496]),
    (SELECTION_TYPE, 0, &[207]),
    (CONTAINER_TYPE, 4, &[22]),
    (SCENE_TYPE, 1, &[301, 501]),
];

/// `scope` read from an archive whose Design holds `bytes` and, when it has
/// `rows`, a `MetaStream` with these types.
fn read(
    bytes: &[u8],
    rows: Option<Rows<'_>>,
    scope: &crate::records::feature::scope::DesignParameterScope,
    cages: &[cadmpeg_ir::SubdSurface],
) -> (
    Option<FormConstruction>,
    Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let stored = cadmpeg_container::member_options(zip::CompressionMethod::Stored);
    crate::test_support::manifest_fixture::write_synthetic_manifests(&mut archive, stored);
    let mut members = vec![(format!("{DESIGN}/BulkStream.dat"), bytes.to_vec())];
    if let Some(rows) = rows {
        let types = rows
            .iter()
            .map(|&(guid, version, entities)| {
                let base = if guid == BODY_TYPE {
                    BODY_BASE_TYPE
                } else {
                    ""
                };
                (guid, base, version, "Fusion", entities)
            })
            .collect::<Vec<_>>();
        members.push((
            format!("{DESIGN}/MetaStream.dat"),
            crate::test_support::streams_fixture::design_metastream_with_records(&types, &[]),
        ));
    }
    for uuid in [FIRST_CAGE_UUID, SECOND_CAGE_UUID] {
        members.push((
            format!("FusionAssetName[Active]/TSplines.BlobParts/TSpline.{uuid}.tsm"),
            b"synthetic resource".to_vec(),
        ));
    }
    for (name, contents) in members {
        archive.start_file(name, stored).unwrap();
        archive.write_all(&contents).unwrap();
    }
    let archive = archive.finish().unwrap().into_inner();
    let mut losses = Vec::new();
    let construction = crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        crate::design::test_support::with_test_decode_context(|ctx| {
            super::super::FormProjection::new(scan).read(
                ctx,
                scope,
                std::slice::from_ref(scope),
                cages,
                &mut losses,
            )
        })
    })
    .unwrap()
    .map(|(construction, _)| construction);
    (construction, losses)
}

/// Whether `losses` are exactly `codes`, in the order of the reader, and each
/// names `scope`.
#[track_caller]
fn assert_losses(
    losses: &[cadmpeg_ir::report::loss::LossNote],
    codes: &[F3dLossCode],
    scope: &crate::records::feature::scope::DesignParameterScope,
) {
    let mut charged = losses
        .iter()
        .map(|loss| loss.code.clone())
        .collect::<Vec<_>>();
    charged.dedup();
    assert_eq!(
        charged,
        codes.iter().map(|code| code.kind()).collect::<Vec<_>>(),
        "{losses:?}"
    );
    for loss in losses {
        assert!(loss.message.contains(&scope.id), "{}", loss.message);
    }
}

fn two_cages() -> [cadmpeg_ir::SubdSurface; 2] {
    [
        neutral_form_cage("f3d:model:subd#1", FIRST_CAGE_UUID),
        neutral_form_cage("f3d:model:subd#2", SECOND_CAGE_UUID),
    ]
}

fn committed(construction: &FormConstruction) -> Vec<&str> {
    construction
        .committed_cages()
        .map(cadmpeg_ir::ids::SubdId::as_str)
        .collect()
}

/// A version-0 tracking selection of record 226 with owner 220, `count`
/// members stored as `members`, and the 52-byte tail of the frame.
fn tracking_frame(count: u32, members: &[u8]) -> Vec<u8> {
    let mut frame = indexed_frame(b"429", 226, 36);
    frame[21] = 1;
    frame[22..30].copy_from_slice(&220u64.to_le_bytes());
    frame[32..36].copy_from_slice(&count.to_le_bytes());
    frame.extend_from_slice(members);
    frame.extend_from_slice(&[0; 52]);
    frame.extend_from_slice(&indexed_frame(b"264", 226, 30));
    frame
}

/// The records that the list `role` of `construction` names, as the numbers
/// after their `#`.
fn list_members(construction: &FormConstruction, role: FormListRole) -> Vec<&str> {
    construction
        .inputs()
        .lists
        .iter()
        .filter(|list| list.role == role)
        .flat_map(|list| &list.members)
        .filter_map(|member| member.reference.as_str().rsplit_once('#'))
        .map(|(_, record)| record)
        .collect()
}

#[test]
fn a_form_whose_records_all_bind_charges_no_loss() {
    let scope = form_scope(201, vec![207]);
    let (construction, losses) = read(
        &two_body_form_stream(),
        Some(TWO_BODY_ROWS),
        &scope,
        &two_cages(),
    );
    assert_losses(&losses, &[], &scope);
    assert_eq!(
        committed(&construction.unwrap()),
        ["f3d:model:subd#1", "f3d:model:subd#2"]
    );
}

#[test]
fn a_form_scope_of_an_absent_design_stream_is_a_loss_that_names_the_feature() {
    let scope = crate::records::feature::scope::DesignParameterScope::empty(
        "f3d:FusionAssetName[Active]/Design2/BulkStream.dat:scope#201",
        crate::records::feature::scope::DesignFeatureKind::Form,
        201,
    );
    let (construction, losses) = read(
        &two_body_form_stream(),
        Some(TWO_BODY_ROWS),
        &scope,
        &two_cages(),
    );
    assert!(construction.is_none());
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}");
    };
    assert_eq!(loss.code, F3dLossCode::FeatureFormSourceUnavailable.kind());
    let feature = crate::record_ids::neutral_feature_id(&scope);
    assert!(loss.message.contains(feature.as_str()), "{}", loss.message);
}

#[test]
fn a_form_without_a_type_table_keeps_its_owned_cage_list() {
    let mut list = indexed_frame(b"402", 225, 88);
    list[21] = 1;
    list[22..30].copy_from_slice(&220u64.to_le_bytes());
    let bytes = [list, indexed_frame(b"264", 225, 15)].concat();
    let scope = form_scope(220, vec![225]);
    let (construction, losses) = read(&bytes, None, &scope, &[]);
    assert_losses(
        &losses,
        &[F3dLossCode::FeatureFormDefinitionUnavailable],
        &scope,
    );
    let construction = construction.unwrap();
    assert!(construction.membership_is_complete());
    assert_eq!(construction.inputs().lists[0].declared_count, 0);
}

#[test]
fn a_form_that_names_no_cage_is_an_unresolved_membership() {
    let scope = form_scope(220, vec![226]);
    let (construction, losses) = read(
        &tracking_frame(0, &[]),
        Some(&[(SELECTION_TYPE, 0, &[226])]),
        &scope,
        &[],
    );
    assert_losses(
        &losses,
        &[F3dLossCode::FeatureFormMembershipUnresolved],
        &scope,
    );
    assert_eq!(construction.unwrap().inputs().lists[0].declared_count, 0);
}

#[test]
fn a_class_328_form_assumes_the_serializers_and_their_order_as_its_cages() {
    let (mut bytes, _, mut scope) = class_328_form_fixture();
    scope.id = form_scope(201, Vec::new()).id;
    scope.class_tag = "328".to_owned().try_into().unwrap();
    for (record, surface, uuid) in [(800, 700, SECOND_CAGE_UUID), (801, 701, FIRST_CAGE_UUID)] {
        let mut serializer = form_serializer_frame(record, surface, uuid);
        serializer[4..7].copy_from_slice(b"315");
        bytes.extend_from_slice(&serializer);
    }
    bytes.extend_from_slice(&indexed_frame(b"258", 999, 15));
    let (construction, losses) = read(&bytes, None, &scope, &two_cages());
    assert_losses(
        &losses,
        &[
            F3dLossCode::FeatureFormLegacySerializerMembershipAssumed,
            F3dLossCode::FeatureFormLegacySerializerOrderAssumed,
        ],
        &scope,
    );
    assert_eq!(
        committed(&construction.unwrap()),
        ["f3d:model:subd#2", "f3d:model:subd#1"]
    );
}

#[test]
fn a_resource_of_two_cages_leaves_only_its_own_binding_ambiguous() {
    let scope = form_scope(201, vec![207]);
    let [first, second] = two_cages();
    let cages = [
        first,
        second,
        neutral_form_cage("f3d:model:subd#3", FIRST_CAGE_UUID),
    ];
    let (construction, losses) = read(&two_body_form_stream(), Some(TWO_BODY_ROWS), &scope, &cages);
    assert_losses(
        &losses,
        &[
            F3dLossCode::FeatureFormCageBindingAmbiguous,
            F3dLossCode::FeatureFormMembershipUnresolved,
        ],
        &scope,
    );
    assert_eq!(committed(&construction.unwrap()), ["f3d:model:subd#2"]);
}

#[test]
fn a_body_record_without_a_scene_node_keeps_its_cage_and_its_sibling() {
    let mut body = indexed_frame(b"274", 300, 11);
    push_material_envelope(&mut body, "PrismMaterial-001");
    for target in [201, 22, 296] {
        push_marked(&mut body, target);
    }
    body.push(0);
    body.extend_from_slice(&indexed_frame(b"258", 300, 15));
    let bytes = [
        form_serializer_frame(299, 296, FIRST_CAGE_UUID),
        body,
        form_serializer_frame(499, 496, SECOND_CAGE_UUID),
        form_body_frame(500, 0, [201, 22, 496, 501], None),
    ]
    .concat();
    let scope = form_scope(201, Vec::new());
    let (construction, losses) = read(&bytes, Some(TWO_BODY_ROWS), &scope, &two_cages());
    assert_losses(
        &losses,
        &[
            F3dLossCode::FeatureFormBodyReferencesPartialAssumed,
            F3dLossCode::FeatureFormMembershipUnresolved,
        ],
        &scope,
    );
    assert_eq!(
        committed(&construction.unwrap()),
        ["f3d:model:subd#1", "f3d:model:subd#2"]
    );
}

#[test]
fn a_body_record_of_an_unread_type_version_keeps_the_other_body() {
    let scope = form_scope(201, vec![207]);
    let (construction, losses) = read(
        &two_body_form_stream(),
        Some(&[
            (BODY_TYPE, 11, &[300]),
            (BODY_TYPE, 8, &[500]),
            (SERIALIZER_TYPE, 0, &[299, 499]),
            (SURFACE_TYPE, 0, &[296, 496]),
            (SELECTION_TYPE, 0, &[207]),
            (CONTAINER_TYPE, 4, &[22]),
            (SCENE_TYPE, 1, &[301, 501]),
        ]),
        &scope,
        &two_cages(),
    );
    assert_losses(
        &losses,
        &[
            F3dLossCode::FeatureFormBodyRegistrationUnsupported,
            F3dLossCode::FeatureFormMembershipUnresolved,
        ],
        &scope,
    );
    assert_eq!(committed(&construction.unwrap()), ["f3d:model:subd#1"]);
}

#[test]
fn a_tracking_member_of_another_type_keeps_the_next_member() {
    let mut members = vec![1];
    members.extend_from_slice(&228u64.to_le_bytes());
    members.extend_from_slice(&36u32.to_le_bytes());
    members.extend_from_slice(b"00000000-0000-4000-8000-000000000001");
    members.extend_from_slice(&[0, 0]);
    push_marked(&mut members, 230);
    let scope = form_scope(220, vec![226]);
    let (construction, losses) = read(
        &tracking_frame(2, &members),
        Some(&[(SELECTION_TYPE, 0, &[226]), (TRACKED_TYPE, 1, &[228])]),
        &scope,
        &[],
    );
    assert_losses(
        &losses,
        &[
            F3dLossCode::FeatureFormReferenceTypeConflict,
            F3dLossCode::FeatureFormMembershipUnresolved,
        ],
        &scope,
    );
    assert_eq!(
        list_members(&construction.unwrap(), FormListRole::TrackingSelection),
        ["230"]
    );
}

#[test]
fn a_tracking_member_of_another_segment_keeps_the_next_member() {
    let mut members = vec![1];
    members.extend_from_slice(&228u64.to_le_bytes());
    members.extend_from_slice(&[0, 1]);
    members.extend_from_slice(&7u32.to_le_bytes());
    push_marked(&mut members, 230);
    let scope = form_scope(220, vec![226]);
    let (construction, losses) = read(
        &tracking_frame(2, &members),
        Some(&[(SELECTION_TYPE, 0, &[226])]),
        &scope,
        &[],
    );
    assert_losses(
        &losses,
        &[
            F3dLossCode::FeatureFormForeignReferenceUnresolved,
            F3dLossCode::FeatureFormMembershipUnresolved,
        ],
        &scope,
    );
    assert_eq!(
        list_members(&construction.unwrap(), FormListRole::TrackingSelection),
        ["230"]
    );
}

#[test]
fn a_tracking_selection_of_another_owner_keeps_its_members() {
    let mut members = Vec::new();
    push_marked(&mut members, 230);
    let mut bytes = tracking_frame(1, &members);
    bytes[22..30].copy_from_slice(&999u64.to_le_bytes());
    let scope = form_scope(220, vec![226]);
    let (construction, losses) = read(&bytes, Some(&[(SELECTION_TYPE, 0, &[226])]), &scope, &[]);
    assert_losses(
        &losses,
        &[
            F3dLossCode::FeatureFormTrackingOwnerConflict,
            F3dLossCode::FeatureFormMembershipUnresolved,
        ],
        &scope,
    );
    assert_eq!(
        list_members(&construction.unwrap(), FormListRole::TrackingSelection),
        ["230"]
    );
}

#[test]
fn a_sparse_tracking_run_assumes_eleven_byte_slots() {
    // The second slot starts with a byte that is no reference marker, so the
    // members after it are read only at their fixed places.
    let mut members = Vec::new();
    push_marked(&mut members, 228);
    members.extend_from_slice(&[2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    push_marked(&mut members, 230);
    let scope = form_scope(220, vec![226]);
    let (construction, losses) = read(
        &tracking_frame(3, &members),
        Some(&[(SELECTION_TYPE, 0, &[226])]),
        &scope,
        &[],
    );
    assert_losses(
        &losses,
        &[
            F3dLossCode::FeatureFormTrackingFixedSlotsAssumed,
            F3dLossCode::FeatureFormMembershipUnresolved,
        ],
        &scope,
    );
    let construction = construction.unwrap();
    assert_eq!(
        list_members(&construction, FormListRole::TrackingSelection),
        ["228"]
    );
    assert_eq!(
        list_members(&construction, FormListRole::TrackingSelectionFixedAssumed),
        ["228", "230"]
    );
}

#[test]
fn a_serializer_without_a_surface_keeps_the_other_cage() {
    let mut serializer = indexed_frame(b"377", 299, 21);
    lp_utf16(&mut serializer, &format!("TSpline.{FIRST_CAGE_UUID}.tsm"));
    serializer.push(0);
    let bytes = [
        serializer,
        form_body_frame(300, 0, [201, 22, 296, 301], None),
        form_serializer_frame(499, 496, SECOND_CAGE_UUID),
        form_body_frame(500, 0, [201, 22, 496, 501], None),
    ]
    .concat();
    let scope = form_scope(201, Vec::new());
    let (construction, losses) = read(&bytes, Some(TWO_BODY_ROWS), &scope, &two_cages());
    assert_losses(
        &losses,
        &[
            F3dLossCode::FeatureFormSerializerReferenceUnresolved,
            F3dLossCode::FeatureFormMembershipUnresolved,
        ],
        &scope,
    );
    assert_eq!(committed(&construction.unwrap()), ["f3d:model:subd#2"]);
}

#[test]
fn an_empty_owned_list_against_a_body_record_is_a_membership_conflict() {
    let mut list = indexed_frame(b"402", 210, 88);
    list[21] = 1;
    list[22..30].copy_from_slice(&201u64.to_le_bytes());
    let bytes = [
        list,
        indexed_frame(b"264", 210, 15),
        form_serializer_frame(499, 496, SECOND_CAGE_UUID),
        form_body_frame(500, 0, [201, 22, 496, 501], None),
    ]
    .concat();
    let scope = form_scope(201, vec![210]);
    let (construction, losses) = read(
        &bytes,
        Some(&[
            (BODY_TYPE, 11, &[500]),
            (SERIALIZER_TYPE, 0, &[499]),
            (SURFACE_TYPE, 0, &[496]),
            (CONTAINER_TYPE, 4, &[22]),
            (SCENE_TYPE, 1, &[501]),
        ]),
        &scope,
        &two_cages(),
    );
    assert_losses(
        &losses,
        &[
            F3dLossCode::FeatureFormMembershipConflict,
            F3dLossCode::FeatureFormMembershipUnresolved,
        ],
        &scope,
    );
    assert_eq!(committed(&construction.unwrap()), ["f3d:model:subd#2"]);
}
