// SPDX-License-Identifier: Apache-2.0
//! Typed-reference profile selections that list Sketch curve loops.

use crate::test_support::operand_group_frame;
use crate::test_support::typed_local_reference;
use cadmpeg_core::decode::u64_from_index;

use crate::records::decal::DesignRecordHeader;
use crate::records::identity::Located;
use crate::records::references::DesignClassTag;
use crate::records::topology::construction::{
    DesignConstructionOperandGroup, DesignConstructionOperandGroupDraft,
    DesignConstructionOperandGroupFrame, DesignConstructionOperandGroupFrameDraft,
    DesignConstructionOperandRole,
};
use crate::records::topology::extrude_selection::DesignOperandRole;
use crate::test_support::lp_utf16;

const TYPE: &str = "11111111-2222-3333-4444-555555555555";

fn typed_reference(out: &mut Vec<u8>, target: u32) {
    typed_local_reference(out, u64::from(target), TYPE);
}

fn header(out: &mut Vec<u8>, class_tag: &[u8; 3], record_index: u32) {
    out.extend_from_slice(&3u32.to_le_bytes());
    out.extend_from_slice(class_tag);
    out.extend_from_slice(&record_index.to_le_bytes());
}

fn group() -> DesignConstructionOperandGroup {
    DesignConstructionOperandGroup::try_from(DesignConstructionOperandGroupDraft {
        id: "f3d:Design/BulkStream.dat:construction-group#90".into(),
        scope_record_index: 80,
        scope_reference_ordinal: 0,
        record_index: 90,
        byte_offset: 1000,
        class_tag: DesignClassTag::try_from("289".to_owned()).unwrap(),
        members: vec![Located {
            value: 100,
            offset: 1026,
        }],
        lost_edge_references: Vec::new(),
        frame: DesignConstructionOperandGroupFrame::try_from(
            DesignConstructionOperandGroupFrameDraft {
                trailing_records: vec![Located {
                    value: 300,
                    offset: 1100,
                }],
                opaque_index: 100,
                opaque_scalar: 0.5,
                ..operand_group_frame(1021, 1128)
            },
        )
        .unwrap(),
        operand_role: DesignConstructionOperandRole::Other(DesignOperandRole::PROFILE),
        role_offset: 1110,
        paired_class_tag: DesignClassTag::try_from("259".to_owned()).unwrap(),
        paired_byte_offset: 1200,
    })
    .unwrap()
}

fn entry(out: &mut Vec<u8>, primary_id: u64) {
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&primary_id.to_le_bytes());
    out.extend_from_slice(&0u64.to_le_bytes());
    out.extend_from_slice(&[0, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0]);
    out.extend_from_slice(&[0; 8]);
}

/// Selection record 100, its paired header, the chain record 101 naming
/// Sketch scope 77, record 102, and identity record 103 with one outer loop
/// of three curves and one inner loop of one curve.
fn chain(inner_loop: bool) -> Vec<u8> {
    let mut bytes = Vec::new();
    header(&mut bytes, b"264", 100);
    bytes.extend_from_slice(&[0; 10]);
    typed_reference(&mut bytes, 103);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    lp_utf16(&mut bytes, "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee");
    lp_utf16(&mut bytes, "75");
    bytes.extend_from_slice(&[0; 8]);
    header(&mut bytes, b"262", 100);
    header(&mut bytes, b"277", 101);
    bytes.extend_from_slice(&[0; 14]);
    bytes.extend_from_slice(&[1, 1, 1, 0, 0, 0]);
    typed_reference(&mut bytes, 77);
    header(&mut bytes, b"273", 102);
    bytes.extend_from_slice(&[0; 22]);
    header(&mut bytes, b"297", 103);
    bytes.extend_from_slice(&[0; 10]);
    typed_reference(&mut bytes, 100);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.extend_from_slice(&3u32.to_le_bytes());
    for id in [11, 12, 13] {
        entry(&mut bytes, id);
    }
    bytes.push(1);
    if inner_loop {
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&1u32.to_le_bytes());
        entry(&mut bytes, 14);
        bytes.push(1);
    } else {
        bytes.extend_from_slice(&0u32.to_le_bytes());
    }
    header(&mut bytes, b"275", 103);
    bytes.extend_from_slice(&[0; 8]);
    bytes
}

/// The header of the selection record, at the start of the stream.
fn selection_header() -> DesignRecordHeader {
    DesignRecordHeader {
        id: "f3d:Design/BulkStream.dat:design-record-header#0".into(),
        record_index: 100,
        class_tag: DesignClassTag::try_from("264".to_owned()).unwrap(),
        byte_offset: 0,
    }
}

fn parse(
    bytes: &[u8],
) -> Option<crate::records::topology::entity_selection::DesignProfileCurveSelection> {
    let records = crate::design::test_support::indexed_record_offsets_for_test(bytes);
    crate::test_support::with_decode_context(|ctx| {
        super::super::sketch_profiles::parse_profile_curve_selection(
            ctx,
            bytes,
            &records,
            &group(),
            0,
            &selection_header(),
        )
    })
    .unwrap()
}

#[test]
fn typed_profile_selection_reads_entry_kinds_zero_and_two() {
    let bytes = chain(true);
    let selection = parse(&bytes).expect("typed profile selection");
    let with_kind = |kind: u32| {
        let mut bytes = bytes.clone();
        for entry in selection
            .regions()
            .flatten()
            .flat_map(|loop_| &loop_.entries)
        {
            let kind_at = usize::try_from(entry.primary_id_offset).unwrap() - 4;
            bytes[kind_at..kind_at + 4].copy_from_slice(&kind.to_le_bytes());
        }
        parse(&bytes)
    };
    let losses =
        |selection: &crate::records::topology::entity_selection::DesignProfileCurveSelection| {
            super::super::sketch_profiles::profile_entry_kind_losses(std::slice::from_ref(
                selection,
            ))
            .map(|loss| loss.code)
            .collect::<Vec<_>>()
        };
    assert_eq!(with_kind(2).as_ref(), Some(&selection));
    assert!(losses(&selection).is_empty());
    let mut assumed = with_kind(0).expect("typed profile selection of kind 0");
    assert_eq!(
        losses(&assumed),
        [crate::loss::F3dLossCode::FeatureProfileEntryKindAssumed.kind()]
    );
    for group in &mut assumed.groups {
        for entry in std::iter::once(&mut group.region)
            .chain(&mut group.further)
            .flatten()
            .flat_map(|loop_| &mut loop_.entries)
        {
            assert_eq!(entry.assumed_kind.take(), Some(0));
        }
    }
    assert_eq!(assumed, selection);
    for kind in [1, 3] {
        assert_eq!(with_kind(kind), None);
    }
}

fn typed_reference_of(out: &mut Vec<u8>, target: u32, guid: &str) {
    typed_local_reference(out, u64::from(target), guid);
}

fn region_chain() -> Vec<u8> {
    let mut bytes = chain(false);
    let identity = bytes
        .windows(7)
        .position(|window| window == b"\x03\x00\x00\x00297")
        .unwrap();
    let paired = bytes
        .windows(7)
        .rposition(|window| window == b"\x03\x00\x00\x00275")
        .unwrap();
    let mut lists = Vec::new();
    lists.extend_from_slice(&1u32.to_le_bytes());
    lists.extend_from_slice(&2u32.to_le_bytes());
    lists.extend_from_slice(&1u32.to_le_bytes());
    entry(&mut lists, 14);
    lists.push(0);
    lists.extend_from_slice(&3u32.to_le_bytes());
    for id in [11, 12, 13] {
        entry(&mut lists, id);
    }
    lists.push(1);
    lists.extend_from_slice(&0u32.to_le_bytes());
    bytes.splice(
        identity + crate::layout::typed_reference_profile_identity_record::REGION_GROUP_COUNT
            ..paired,
        lists,
    );
    bytes
}

#[test]
fn typed_profile_selection_reads_region_holes_before_exterior() {
    let selection = parse(&region_chain()).unwrap();
    assert!(selection.valid_layout());
    let region = &selection.groups[0].region;
    assert_eq!(region.len(), 2);
    assert!(!region[0].outer);
    assert!(region[1].outer);
    assert_eq!(region[0].entries[0].primary_id, 14);
    assert_eq!(
        region[1]
            .entries
            .iter()
            .map(|entry| entry.primary_id)
            .collect::<Vec<_>>(),
        [11, 12, 13]
    );
}

fn compact_chain() -> Vec<u8> {
    fn reference(out: &mut Vec<u8>, target: u32) {
        out.push(1);
        out.extend_from_slice(&u64::from(target).to_le_bytes());
        out.extend_from_slice(&[0; 2]);
    }
    let mut bytes = Vec::new();
    header(&mut bytes, b"264", 100);
    bytes.extend_from_slice(&[0; 10]);
    reference(&mut bytes, 103);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    lp_utf16(&mut bytes, "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee");
    lp_utf16(&mut bytes, "75");
    bytes.extend_from_slice(&[0; 8]);
    header(&mut bytes, b"262", 100);
    header(&mut bytes, b"277", 101);
    bytes.extend_from_slice(&[0; 14]);
    bytes.extend_from_slice(&[1, 1, 1, 0, 0, 0]);
    reference(&mut bytes, 77);
    header(&mut bytes, b"273", 102);
    bytes.extend_from_slice(&[0; 22]);
    header(&mut bytes, b"297", 103);
    bytes.extend_from_slice(&[0; 10]);
    reference(&mut bytes, 100);
    bytes.extend_from_slice(&2u32.to_le_bytes());
    for id in [11u64, 13] {
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&3u32.to_le_bytes());
        bytes.extend_from_slice(&id.to_le_bytes());
        let secondary = if id == 11 { 21u64 } else { 0 };
        bytes.extend_from_slice(&secondary.to_le_bytes());
        for operand in [0u32, 1, 1] {
            bytes.extend_from_slice(&operand.to_le_bytes());
        }
        bytes.extend_from_slice(&[0; 8]);
        bytes.push(1);
        bytes.extend_from_slice(&0u32.to_le_bytes());
    }
    header(&mut bytes, b"275", 103);
    bytes
}

#[test]
fn compact_profile_selection_requires_its_entry_kind_and_complete_counts() {
    let bytes = compact_chain();
    let selection = parse(&bytes).unwrap();
    let kind_at =
        usize::try_from(selection.groups[0].region[0].entries[0].primary_id_offset).unwrap() - 4;
    let mut wrong_kind = bytes.clone();
    wrong_kind[kind_at..kind_at + 4].copy_from_slice(&2u32.to_le_bytes());
    assert!(parse(&wrong_kind).is_none());
    let count_at = usize::try_from(selection.region_group_count_offset().unwrap()).unwrap();
    for count in [0u32, 1, 3, u32::MAX] {
        let mut changed = bytes.clone();
        changed[count_at..count_at + 4].copy_from_slice(&count.to_le_bytes());
        assert!(parse(&changed).is_none());
    }
    let mut wrong_companion = bytes.clone();
    let companion_at = usize::try_from(selection.identity_end_offset).unwrap();
    wrong_companion[companion_at + 7..companion_at + 11].copy_from_slice(&104u32.to_le_bytes());
    assert!(parse(&wrong_companion).is_none());
    let mut wrong_flag = bytes;
    wrong_flag[kind_at + 40] = 2;
    assert!(parse(&wrong_flag).is_none());
}

/// The `compact_chain` records with owner text `owner` and a compact
/// sketchless chain record 101 whose reference to selection record 100 has
/// the compact spelling, or the typed spelling when `typed_reference_back`.
fn compact_sketchless_chain(owner: &str, typed_reference_back: bool) -> Vec<u8> {
    let plain = compact_chain();
    let owner_at = plain
        .windows(6)
        .position(|window| window == [2, 0, 0, 0, b'7', 0])
        .unwrap();
    let chain_at = plain
        .windows(7)
        .position(|window| window == [3, 0, 0, 0, b'2', b'7', b'7'])
        .unwrap();
    let next_at = plain
        .windows(7)
        .position(|window| window == [3, 0, 0, 0, b'2', b'7', b'3'])
        .unwrap();
    let mut bytes = plain[..owner_at].to_vec();
    lp_utf16(&mut bytes, owner);
    bytes.extend_from_slice(&plain[owner_at + 8..chain_at]);
    header(&mut bytes, b"277", 101);
    bytes.extend_from_slice(&[0; 14]);
    bytes.extend_from_slice(&[1, 1, 0, 0, 0, 0]);
    if typed_reference_back {
        typed_reference(&mut bytes, 100);
    } else {
        bytes.push(1);
        bytes.extend_from_slice(&100u64.to_le_bytes());
        bytes.extend_from_slice(&[0; 2]);
    }
    bytes.extend_from_slice(&[0xd2, 0x0c, 0x8f, 0x2a, 0xeb, 0x7f, 0x05, 0x00]);
    bytes.extend_from_slice(&plain[next_at..]);
    bytes
}

#[test]
fn sketchless_selection_of_another_asset_names_its_asset_guid() {
    let note = super::super::sketch_profiles::sketchless_profile_selection_loss(
        100,
        "extrude-80",
        "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee",
        Some("12345678-1234-1234-1234-123456789abc"),
    );
    assert_eq!(
        note.code.local_code(),
        "feature.extrude-profile-sketch-absent"
    );
    assert_eq!(
        note.message,
        "Feature extrude-80: profile selection record 100 has a chain record that names no Sketch; its asset GUID aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee is not the Design's asset GUID, and the profile stays native."
    );
}

const STATUS_REFERENCE: &str = "1ABFB679-C79B-4F24-AD6C-215A7DCE1AC4";

/// `chain(false)` with status record 102 counting typed references to
/// `targets` of type `guid`, followed by lost profile-reference record 120.
fn chain_with_status(targets: &[u32], guid: &str, marker: &[u8]) -> Vec<u8> {
    let plain = chain(false);
    let status = plain
        .windows(7)
        .position(|window| window == b"\x03\x00\x00\x00273")
        .unwrap();
    let identity = plain
        .windows(7)
        .position(|window| window == b"\x03\x00\x00\x00297")
        .unwrap();
    let mut record = Vec::new();
    header(&mut record, b"290", 102);
    record.extend_from_slice(&[0; 9]);
    record.extend_from_slice(&1u32.to_le_bytes());
    record.push(0);
    record.extend_from_slice(&u32::try_from(targets.len()).unwrap().to_le_bytes());
    for &target in targets {
        typed_reference_of(&mut record, target, guid);
    }
    record.extend_from_slice(&u32::from(!targets.is_empty()).to_le_bytes());
    let mut bytes = plain;
    bytes.splice(status..identity, record);
    header(&mut bytes, b"411", 120);
    bytes.extend_from_slice(&[0; 14]);
    bytes.extend_from_slice(&u32::try_from(marker.len()).unwrap().to_le_bytes());
    bytes.extend_from_slice(marker);
    header(&mut bytes, b"262", 121);
    bytes
}

#[test]
fn typed_profile_status_record_lists_lost_profile_references() {
    let lost = parse(&chain_with_status(
        &[120],
        STATUS_REFERENCE,
        b"PROFILE_REFERENCE_LOST",
    ))
    .expect("typed profile selection");
    assert!(lost.valid_layout());
    assert_eq!(lost.lost_reference_records, [120]);
    assert!(lost.reference_lost());
    let live = parse(&chain_with_status(
        &[],
        STATUS_REFERENCE,
        b"PROFILE_REFERENCE_LOST",
    ))
    .expect("typed profile selection");
    assert!(!live.reference_lost());
    // A reference of another type, or to a record without the marker, names
    // no lost profile reference.
    for (guid, marker) in [
        (TYPE, &b"PROFILE_REFERENCE_LOST"[..]),
        (STATUS_REFERENCE, &b"EDGE_REFERENCE_LOST"[..]),
    ] {
        let selection = parse(&chain_with_status(&[120], guid, marker)).unwrap();
        assert!(selection.lost_reference_records.is_empty());
    }
    // The plain chain has no status record fields.
    assert!(!parse(&chain(false)).unwrap().reference_lost());
}

#[test]
fn sketchless_notes_require_an_extrude_profile_role_and_native_outcome() {
    use crate::design::extrude_travel::{ExtrudeTravel, TravelSides, TravelStart};
    use crate::design::extrusions::Extrusion;
    use crate::design::profiles::{PlanarProfileRef, ProfileRef};
    use crate::records::feature::extrude::DesignExtrudeOperation;
    use cadmpeg_ir::design::ids::SketchId;

    use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};

    let stream = "f3d:FusionAssetName[Active]/Design1/BulkStream.dat";
    let mut group = group();
    group.id = format!("{stream}:construction-group#90");
    let header = DesignRecordHeader {
        id: format!("{stream}:design-record-header#0"),
        record_index: 100,
        class_tag: DesignClassTag::try_from("264".to_owned()).unwrap(),
        byte_offset: 0,
    };
    let archive = crate::test_support::zip_fixture::f3d_with_smbh_and_instance_properties_and_design_with_metastream(
        &[],
        &[],
        &compact_sketchless_chain("e57eeaa6-ede5-4d34-9f6f-80ee1dad42ca", false),
        &[],
    );
    crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        for kind in [DesignFeatureKind::Extrude, DesignFeatureKind::Revolve] {
            let scope = DesignParameterScope::empty(
                &format!("{stream}:design-parameter-scope#80"),
                kind.clone(),
                80,
            );
            for native in [true, false] {
                let profile = if native {
                    PlanarProfileRef::Native(group.id.clone())
                } else {
                    PlanarProfileRef::Sketch(SketchId::mint("synthetic:test:sketch#75").unwrap())
                };
                let extrusion = Extrusion {
                    scope: &scope,
                    feature: crate::record_ids::neutral_feature_id(&scope),
                    profile: ProfileRef::Planar(profile),
                    inferred: false,
                    travel: ExtrudeTravel {
                        operation: DesignExtrudeOperation::NewBody,
                        reversed: None,
                        start: TravelStart::Unread,
                        sides: TravelSides::Unread,
                    },
                    absent_curves: None,
                    properties: Default::default(),
                };
                for role in [
                    DesignConstructionOperandRole::ExtrudeProfile,
                    DesignConstructionOperandRole::Other(DesignOperandRole::BODIES_A),
                ] {
                    group.operand_role = role;
                    let losses =
                        super::super::sketch_profiles::sketchless_profile_selection_losses(
                            scan,
                            std::slice::from_ref(&scope),
                            std::slice::from_ref(&group),
                            std::slice::from_ref(&header),
                            std::slice::from_ref(&extrusion),
                        )
                        .unwrap();
                    let expected = usize::from(
                        kind == DesignFeatureKind::Extrude
                            && native
                            && role == DesignConstructionOperandRole::ExtrudeProfile,
                    );
                    assert_eq!(losses.len(), expected, "{kind:?}, {native}, {role:?}");
                    if let Some(loss) = losses.first() {
                        assert!(loss.message.contains(extrusion.feature.as_str()));
                        assert_eq!(
                            loss.code.local_code(),
                            "feature.extrude-profile-sketch-absent"
                        );
                    }
                }
            }
        }
    });
}

#[test]
fn a_selection_of_sketch_curves_does_not_borrow_a_later_face_recipe() {
    use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
    use crate::records::identity::ReferenceRun;
    use crate::records::recipes::{ConstructionRecipe, ConstructionRecipeKind};

    let stream = "f3d:FusionAssetName[Active]/Design1/BulkStream.dat";
    let mut bytes = chain(false);
    for index in [200, 200, 201, 202, 203] {
        header(&mut bytes, b"306", index);
        bytes.extend_from_slice(&[0; 10]);
    }
    bytes.extend_from_slice(&16u32.to_le_bytes());
    let recipe_at = u64_from_index(bytes.len());
    bytes.extend_from_slice(b"face_recipe_data");
    for value in [0i32, -1] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    header(&mut bytes, b"306", 204);
    bytes.extend_from_slice(&[0; 10]);
    let mut scope = DesignParameterScope::empty(
        &format!("{stream}:design-parameter-scope#80"),
        DesignFeatureKind::Extrude,
        80,
    );
    // The profile selection is the last reference, so no later one bounds it.
    scope
        .try_edit(|draft| {
            draft.frame_length = 192;
            draft.paired_byte_offset = 192;
            draft.reference_members = ReferenceRun::unlocated(vec![90, 100]);
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
        })
        .unwrap();
    let mut group = group();
    group.id = format!("{stream}:construction-group#90");
    group.operand_role = DesignConstructionOperandRole::ExtrudeProfile;
    let header = DesignRecordHeader {
        id: format!("{stream}:design-record-header#0"),
        record_index: 100,
        class_tag: DesignClassTag::try_from("264".to_owned()).unwrap(),
        byte_offset: 0,
    };
    let recipe = ConstructionRecipe {
        id: format!("{stream}:construction-recipe#{recipe_at}"),
        byte_offset: recipe_at,
        kind: ConstructionRecipeKind::Face,
        design: None,
        recipe_index: 0,
        record_index: None,
    };
    let archive = crate::test_support::body_reference_tail_fixture::archive(&bytes, &[]);
    crate::test_support::with_decode_context(|ctx| {
        crate::test_support::zip_fixture::with_scan(&archive, |scan| {
            let (operands, _) =
                crate::design::decode::operands::face_operands::decode_face_operands(
                    ctx,
                    scan,
                    std::slice::from_ref(&scope),
                    std::slice::from_ref(&group),
                    std::slice::from_ref(&header),
                    std::slice::from_ref(&recipe),
                    &[],
                )
                .unwrap();
            assert!(operands.is_empty(), "{operands:?}");
        });
    });
}
