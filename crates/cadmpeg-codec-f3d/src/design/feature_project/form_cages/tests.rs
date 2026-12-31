// SPDX-License-Identifier: Apache-2.0
#![allow(
    clippy::cloned_ref_to_slice_refs,
    clippy::default_trait_access,
    clippy::trivially_copy_pass_by_ref,
    clippy::uninlined_format_args
)]

use crate::test_support::lp_utf16;
use cadmpeg_core::decode::index_from_u32;

use super::{
    form_body_references, form_cage_serializers, form_class_328_envelope, form_typed_serializers,
    FormCageSerializers, FormRecordTypes,
};
use crate::design::feature_project::form_cages::construction::*;
use crate::metastream::IndexedRecordOffsets;

mod empty_form;
mod final_boundaries;
mod reference_groups;
mod resource_associations;
mod review;
mod review1368;
mod tracking;

fn parsed_serializers(
    bytes: &[u8],
    records: &crate::metastream::IndexedRecordOffsets,
) -> FormCageSerializers {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .unwrap();
    form_cage_serializers(&ctx, bytes, records).unwrap()
}

fn indexed_frame(class: &[u8; 3], record_index: u32, length: usize) -> Vec<u8> {
    let mut frame = vec![0; length];
    frame[..4].copy_from_slice(&3u32.to_le_bytes());
    frame[4..7].copy_from_slice(class);
    frame[7..11].copy_from_slice(&record_index.to_le_bytes());
    frame
}

fn serializer_frame(class: &[u8; 3], record: u32, entry_name: &str, surface: u64) -> Vec<u8> {
    let mut serializer = indexed_frame(class, record, 132);
    serializer[21..25].copy_from_slice(&48u32.to_le_bytes());
    for (ordinal, code_unit) in entry_name.encode_utf16().enumerate() {
        let at = 25 + ordinal * 2;
        serializer[at..at + 2].copy_from_slice(&code_unit.to_le_bytes());
    }
    serializer[121] = 1;
    serializer[122..130].copy_from_slice(&surface.to_le_bytes());
    serializer
}

#[test]
fn form_serializer_unicode_name_round_trips() {
    let entry_name = format!("TSpline.{}😀.tsm", "é".repeat(34));
    assert_eq!(entry_name.encode_utf16().count(), 48);
    let serializer = serializer_frame(b"315", 8305, &entry_name, 8304);
    let following = indexed_frame(b"457", 8306, 15);
    let bytes = [serializer, following].concat();
    let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
    assert_eq!(
        parsed_serializers(&bytes, &records).entry_name(8304),
        Some(entry_name.as_str())
    );
}

fn class_328_form_fixture() -> (
    Vec<u8>,
    crate::metastream::IndexedRecordOffsets,
    cadmpeg_f3d_native::records::feature::scope::DesignParameterScope,
) {
    let scope_record = 201;
    let group_record = 205;
    let metadata_record = 207;
    let scope_frame = indexed_frame(
        b"328",
        scope_record,
        crate::layout::form_class_328_scope::LEN,
    );
    let scope_paired = indexed_frame(b"267", scope_record, 15);

    let mut group = indexed_frame(
        b"417",
        group_record,
        crate::layout::form_class_328_cage_group::LEN,
    );
    group[crate::layout::form_class_328_cage_group::OWNER_MARKER] = 1;
    group[crate::layout::form_class_328_cage_group::OWNER_SCOPE_RECORD_INDEX
        ..crate::layout::form_class_328_cage_group::OWNER_SCOPE_RECORD_INDEX + 8]
        .copy_from_slice(&u64::from(scope_record).to_le_bytes());
    group[crate::layout::form_class_328_cage_group::MEMBER_COUNT
        ..crate::layout::form_class_328_cage_group::MEMBER_COUNT + 4]
        .copy_from_slice(&4u32.to_le_bytes());
    group[crate::layout::form_class_328_cage_group::TERMINAL_U32
        ..crate::layout::form_class_328_cage_group::TERMINAL_U32 + 4]
        .copy_from_slice(&1u32.to_le_bytes());
    group[crate::layout::form_class_328_cage_group::FIRST_TAIL_MARKER] = 1;
    group[crate::layout::form_class_328_cage_group::FIRST_TAIL_RECORD_INDEX
        ..crate::layout::form_class_328_cage_group::FIRST_TAIL_RECORD_INDEX + 8]
        .copy_from_slice(&206u64.to_le_bytes());
    group[crate::layout::form_class_328_cage_group::SECOND_TAIL_MARKER] = 1;
    group[crate::layout::form_class_328_cage_group::SECOND_TAIL_RECORD_INDEX
        ..crate::layout::form_class_328_cage_group::SECOND_TAIL_RECORD_INDEX + 8]
        .copy_from_slice(&208u64.to_le_bytes());
    group[crate::layout::form_class_328_cage_group::FINAL_SCOPE_MARKER] = 1;
    group[crate::layout::form_class_328_cage_group::FINAL_SCOPE_RECORD_INDEX
        ..crate::layout::form_class_328_cage_group::FINAL_SCOPE_RECORD_INDEX + 8]
        .copy_from_slice(&u64::from(scope_record).to_le_bytes());
    let group_paired = indexed_frame(b"267", group_record, 15);

    let mut metadata = indexed_frame(
        b"341",
        metadata_record,
        crate::layout::form_class_328_metadata_group::LEN,
    );
    metadata[crate::layout::form_class_328_metadata_group::OWNER_MARKER] = 1;
    metadata[crate::layout::form_class_328_metadata_group::OWNER_SCOPE_RECORD_INDEX
        ..crate::layout::form_class_328_metadata_group::OWNER_SCOPE_RECORD_INDEX + 8]
        .copy_from_slice(&u64::from(scope_record).to_le_bytes());
    metadata[crate::layout::form_class_328_metadata_group::MEMBER_COUNT
        ..crate::layout::form_class_328_metadata_group::MEMBER_COUNT + 4]
        .copy_from_slice(&19u32.to_le_bytes());
    metadata[crate::layout::form_class_328_metadata_group::TAIL_U32
        ..crate::layout::form_class_328_metadata_group::TAIL_U32 + 4]
        .copy_from_slice(&61u32.to_le_bytes());
    metadata[crate::layout::form_class_328_metadata_group::TAIL_SCALAR
        ..crate::layout::form_class_328_metadata_group::TAIL_SCALAR + 8]
        .copy_from_slice(&1.0f64.to_le_bytes());
    metadata[crate::layout::form_class_328_metadata_group::FIRST_TAIL_MARKER] = 1;
    metadata[crate::layout::form_class_328_metadata_group::FIRST_TAIL_RECORD_INDEX
        ..crate::layout::form_class_328_metadata_group::FIRST_TAIL_RECORD_INDEX + 8]
        .copy_from_slice(&209u64.to_le_bytes());
    metadata[crate::layout::form_class_328_metadata_group::SECOND_TAIL_MARKER] = 1;
    metadata[crate::layout::form_class_328_metadata_group::SECOND_TAIL_RECORD_INDEX
        ..crate::layout::form_class_328_metadata_group::SECOND_TAIL_RECORD_INDEX + 8]
        .copy_from_slice(&210u64.to_le_bytes());
    metadata[crate::layout::form_class_328_metadata_group::FINAL_SCOPE_MARKER] = 1;
    metadata[crate::layout::form_class_328_metadata_group::FINAL_SCOPE_RECORD_INDEX
        ..crate::layout::form_class_328_metadata_group::FINAL_SCOPE_RECORD_INDEX + 8]
        .copy_from_slice(&u64::from(scope_record).to_le_bytes());
    let metadata_paired = indexed_frame(b"267", metadata_record, 15);

    let mut member_frames = Vec::new();
    for (ordinal, member_record) in (301u32..305).enumerate() {
        let mut member = indexed_frame(b"350", member_record, 40);
        member[27] = 1;
        member[28..36].copy_from_slice(&u64::from(group_record).to_le_bytes());
        member[39] = 1;
        group[crate::layout::form_class_328_cage_group::MEMBER_ENTRIES
            + ordinal * crate::layout::form_class_328_reference_entry::LEN] = 1;
        group[crate::layout::form_class_328_cage_group::MEMBER_ENTRIES
            + ordinal * crate::layout::form_class_328_reference_entry::LEN
            + crate::layout::form_class_328_reference_entry::RECORD_INDEX
            ..crate::layout::form_class_328_cage_group::MEMBER_ENTRIES
                + ordinal * crate::layout::form_class_328_reference_entry::LEN
                + crate::layout::form_class_328_reference_entry::RECORD_INDEX
                + 8]
            .copy_from_slice(&u64::from(member_record).to_le_bytes());
        member_frames.push(member);
        member_frames.push(indexed_frame(b"351", member_record, 15));
    }

    for (ordinal, member_record) in (4000u32..4019).enumerate() {
        metadata[crate::layout::form_class_328_metadata_group::MEMBER_ENTRIES
            + ordinal * crate::layout::form_class_328_reference_entry::LEN] = 1;
        metadata[crate::layout::form_class_328_metadata_group::MEMBER_ENTRIES
            + ordinal * crate::layout::form_class_328_reference_entry::LEN
            + crate::layout::form_class_328_reference_entry::RECORD_INDEX
            ..crate::layout::form_class_328_metadata_group::MEMBER_ENTRIES
                + ordinal * crate::layout::form_class_328_reference_entry::LEN
                + crate::layout::form_class_328_reference_entry::RECORD_INDEX
                + 8]
            .copy_from_slice(&u64::from(member_record).to_le_bytes());
    }

    let mut chunks = vec![
        scope_frame,
        scope_paired,
        group,
        group_paired,
        metadata,
        metadata_paired,
    ];
    chunks.extend(member_frames);
    chunks.extend([
        indexed_frame(b"272", 206, 15),
        indexed_frame(b"404", 208, 15),
        indexed_frame(b"259", 209, 15),
        indexed_frame(b"404", 210, 15),
    ]);
    chunks.extend((4000..4019).map(|record| indexed_frame(b"320", record, 15)));
    let bytes = chunks.concat();
    let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
    let mut scope = cadmpeg_f3d_native::records::feature::scope::DesignParameterScope::try_empty(
        "scope",
        cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Form,
        scope_record,
    )
    .unwrap();
    scope
        .try_edit(|draft| {
            draft.reference_members =
                cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(vec![
                    group_record,
                    metadata_record,
                ]);
            draft.layout_fixture_frame();
        })
        .unwrap();
    (bytes, records, scope)
}

#[test]
fn legacy_catalog_keeps_siblings_and_all_ambiguous_surface_paths() {
    use std::io::{Cursor, Write};
    const THIRD: &str = "33333333-3333-4333-8333-333333333333";
    for (ambiguous, invalid_object) in [(false, false), (true, false), (false, true), (true, true)]
    {
        let mut table = indexed_frame(b"325", 309, 1850);
        table[20] = 1;
        table[26] = 1;
        table[27..35].copy_from_slice(&315u64.to_le_bytes());
        table[37..41].copy_from_slice(&32u32.to_le_bytes());
        let mut entries = Vec::new();
        for ordinal in 0..32u32 {
            let object = 1000 + ordinal * 2;
            let companion = 2000 + ordinal * 2;
            let at = 41 + index_from_u32(ordinal) * 30;
            table[at] = if invalid_object && ordinal == 1 { 2 } else { 1 };
            table[at + 1..at + 9].copy_from_slice(&u64::from(object).to_le_bytes());
            table[at + 11..at + 19].copy_from_slice(&(307u64 + u64::from(ordinal)).to_le_bytes());
            table[at + 19] = 1;
            table[at + 20..at + 28].copy_from_slice(&u64::from(companion).to_le_bytes());
            let mut frame = indexed_frame(b"289", object, 80);
            if ordinal == 0 || ordinal == 2 {
                frame[20] = 1;
                frame[21..25]
                    .copy_from_slice(&(if ordinal == 0 { 700u32 } else { 702u32 }).to_le_bytes());
            }
            if ordinal == 0 && ambiguous {
                frame[40] = 1;
                frame[41..45].copy_from_slice(&701u32.to_le_bytes());
            }
            entries.push(frame);
            entries.push(indexed_frame(b"258", object, 15));
            if ordinal != 1 {
                entries.push(indexed_frame(b"273", companion, 15));
            }
        }
        let mut serializers = Vec::new();
        for (record, surface, uuid) in [
            (800, 700, FIRST_CAGE_UUID),
            (801, 701, SECOND_CAGE_UUID),
            (802, 702, THIRD),
        ] {
            let mut serializer = form_serializer_frame(record, surface, uuid);
            serializer[4..7].copy_from_slice(b"315");
            serializers.push(serializer);
        }
        let bytes = [
            table,
            indexed_frame(b"258", 309, 15),
            indexed_frame(b"407", 315, 15),
            entries.concat(),
            indexed_frame(b"310", 700, 15),
            indexed_frame(b"310", 701, 15),
            indexed_frame(b"310", 702, 15),
            serializers.concat(),
            indexed_frame(b"258", 999, 15),
        ]
        .concat();
        let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
        let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = cadmpeg_container::member_options(zip::CompressionMethod::Stored);
        crate::test_support::manifest_fixture::write_synthetic_manifests(&mut archive, options);
        for uuid in [FIRST_CAGE_UUID, SECOND_CAGE_UUID, THIRD] {
            archive
                .start_file(
                    format!("FusionAssetName[Active]/TSplines.BlobParts/TSpline.{uuid}.tsm"),
                    options,
                )
                .unwrap();
            archive.write_all(b"synthetic").unwrap();
        }
        let archive = archive.finish().unwrap().into_inner();
        let mut scope = form_scope(309, vec![315]);
        scope.class_tag = "325".to_owned().try_into().unwrap();
        let cages = [
            neutral_form_cage("f3d:model:subd#1", FIRST_CAGE_UUID),
            neutral_form_cage("f3d:model:subd#2", SECOND_CAGE_UUID),
            neutral_form_cage("f3d:model:subd#3", THIRD),
        ];
        crate::test_support::zip_fixture::with_scan(&archive, |scan| {
            crate::design::test_support::with_test_decode_context(|ctx| {
                let mut facts = super::FormFacts {
                    inputs: super::form_inputs(&scope)?,
                    observations: Vec::new(),
                    index: Default::default(),
                };
                let source = super::FormSource {
                    bytes: &bytes,
                    records: &records,
                    scope: &scope,
                    cages: &cages,
                    stream: "FusionAssetName[Active]/Design1/BulkStream.dat",
                };
                let membership = super::collect_membership(
                    ctx,
                    scan,
                    source,
                    std::slice::from_ref(&scope),
                    &mut facts,
                    &mut super::ReferenceGroups::default(),
                    &mut Vec::new(),
                )?;
                let result =
                    FormConstruction::try_new(facts.inputs, facts.observations, membership)
                        .unwrap();
                assert!(!result.membership_is_complete());
                assert_eq!(result.inputs().lists[0].declared_count, 32);
                assert_eq!(
                    result.inputs().lists[0].members.len(),
                    if invalid_object { 31 } else { 32 }
                );
                let companions = result
                    .inputs()
                    .lists
                    .iter()
                    .find(|list| list.role == FormListRole::CageCatalogCompanions)
                    .unwrap();
                assert_eq!(companions.declared_count, 32);
                assert!(companions
                    .members
                    .iter()
                    .any(|member| member.ordinal == 1
                        && member.reference.as_str().ends_with("#2002")));
                assert!(result
                    .committed_cages()
                    .any(|id| id.as_str() == "f3d:model:subd#3"));
                assert_eq!(
                    result
                        .committed_cages()
                        .any(|id| id.as_str() == "f3d:model:subd#1"),
                    !ambiguous
                );
                let expected = if ambiguous {
                    vec![700u64, 701, 702]
                } else {
                    vec![700u64, 702]
                };
                for surface in expected {
                    assert!(result
                        .observations()
                        .iter()
                        .flat_map(|observation| &observation.paths)
                        .any(|path| path
                            .references
                            .iter()
                            .any(|id| id.as_str().ends_with(&format!("#{surface}")))
                            && path.references.iter().any(|id| id
                                .as_str()
                                .ends_with(&format!("#{}", 800 + surface - 700)))));
                }
                Ok::<(), cadmpeg_core::CodecError>(())
            })
        })
        .unwrap();
    }
}

#[test]
fn duplicate_surface_serializers_stay_ambiguous() {
    let entry_name = "TSpline.00000000-0000-0000-0000-000000000000.tsm";
    let mut chunks = Vec::new();
    for (ordinal, surface) in [8304u64, 8307, 8304, 8304].into_iter().enumerate() {
        let record = 8400 + u32::try_from(ordinal).expect("fixture value fits u32") * 2;
        let serializer = serializer_frame(b"315", record, entry_name, surface);
        chunks.push(serializer);
        chunks.push(indexed_frame(b"457", record + 1, 15));
    }
    let bytes = chunks.concat();
    let serializers = parsed_serializers(
        &bytes,
        &crate::design::test_support::indexed_record_offsets_for_test(&bytes),
    );
    assert_eq!(serializers.ordered, vec![8304, 8307]);
    assert_eq!(serializers.entry_name(8304), None);
    assert_eq!(serializers.entry_name(8307), Some(entry_name));
}

#[test]
fn class_328_form_group_rejects_each_duplicate_member_without_heap_growth() {
    use crate::layout::{
        form_class_328_cage_group as group, form_class_328_reference_entry as entry,
        form_class_328_scope as scope_layout,
    };
    let (bytes, records, scope) = class_328_form_fixture();
    assert!(form_class_328_envelope(&bytes, &records, &scope));
    for ordinal in 1..4 {
        let mut duplicate = bytes.clone();
        let at = scope_layout::LEN
            + 15
            + group::MEMBER_ENTRIES
            + ordinal * entry::LEN
            + entry::RECORD_INDEX;
        duplicate[at..at + 8].copy_from_slice(&301u64.to_le_bytes());
        assert!(
            !form_class_328_envelope(&duplicate, &records, &scope),
            "duplicate group member {ordinal}"
        );
    }
}

fn push_marked(out: &mut Vec<u8>, record_index: u32) {
    out.push(1);
    out.extend_from_slice(&u64::from(record_index).to_le_bytes());
    out.extend_from_slice(&[0, 0]);
}

fn body_reference_runs(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    body: u32,
) -> Vec<[Option<super::FormReference>; 4]> {
    crate::design::test_support::with_test_decode_context(|ctx| {
        form_body_references(ctx, bytes, records, body)
    })
    .unwrap()
    .into_iter()
    .map(|run| run.references)
    .collect()
}

fn expected_local_run(
    values: [Option<u64>; 4],
    inline: Option<&str>,
) -> [Option<super::FormReference>; 4] {
    values.map(|target| {
        target.map(|target| cadmpeg_f3d_native::bytes::Reference::Local {
            target,
            inline_type_guid: inline.map(str::to_owned),
        })
    })
}

fn push_material_envelope(out: &mut Vec<u8>, token: &str) {
    lp_utf16(out, "00000000-0000-4000-8000-000000000001");
    lp_utf16(out, "C1EEA57C-3F56-45FC-B8CB-A9EC46A9994C");
    out.extend_from_slice(&0u32.to_le_bytes());
    lp_utf16(out, token);
}

fn form_body_frame(
    body: u32,
    prefix: usize,
    references: [u32; 4],
    second_run: Option<[u32; 4]>,
) -> Vec<u8> {
    let mut frame = indexed_frame(b"274", body, 11);
    frame.extend(std::iter::repeat_n(0xa5, prefix));
    push_material_envelope(&mut frame, "PrismMaterial-018");
    for reference in references {
        push_marked(&mut frame, reference);
    }
    push_material_envelope(
        &mut frame,
        if second_run.is_some() {
            "PrismMaterial-019"
        } else {
            "PrismMaterial-018_physmat_aspects:Prism-256"
        },
    );
    match second_run {
        Some(run) => {
            for reference in run {
                push_marked(&mut frame, reference);
            }
        }
        None => frame.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0x80, 0x3f]),
    }
    frame.extend_from_slice(&indexed_frame(b"258", body, 30));
    frame
}

fn form_serializer_frame(serializer: u32, surface: u32, uuid: &str) -> Vec<u8> {
    let mut frame = indexed_frame(b"377", serializer, 21);
    lp_utf16(&mut frame, &format!("TSpline.{uuid}.tsm"));
    push_marked(&mut frame, surface);
    frame
}

fn form_selection_group_frame(group: u32, owner: u32, member_count: u32) -> Vec<u8> {
    let mut frame = indexed_frame(b"429", group, 89);
    frame[21] = 1;
    frame[22..30].copy_from_slice(&u64::from(owner).to_le_bytes());
    frame[32..36].copy_from_slice(&member_count.to_le_bytes());
    frame.extend_from_slice(&indexed_frame(b"264", group, 30));
    frame
}

fn form_meta(rows: &[(&str, u32, &[u32])]) -> crate::metastream::MetaStream {
    crate::metastream::MetaStream {
        types: rows
            .iter()
            .map(|&(type_guid, version, entities)| {
                cadmpeg_f3d_native::records::entity_header::SegmentTypeData {
                    byte_offset: 0,
                    type_guid: type_guid.to_owned().try_into().unwrap(),
                    type_guid_offset: 0,
                    base_type_guid: if type_guid == "FA1F0081-C9A1-4E14-8F25-D12DD868ED90" {
                        cadmpeg_f3d_native::records::entity_header::BaseTypeGuid::Guid {
                            value: cadmpeg_f3d_native::records::DATA_MODEL_BASE_TYPE_GUID
                                .to_owned()
                                .try_into()
                                .unwrap(),
                            offset: 0,
                        }
                    } else {
                        cadmpeg_f3d_native::records::entity_header::BaseTypeGuid::Absent
                    },
                    version,
                    version_offset: 0,
                    module: "Fusion".to_owned(),
                    entities: cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(
                        entities.iter().map(|entity| u64::from(*entity)).collect(),
                    ),
                }
            })
            .collect(),
        records: Vec::new(),
        secondary_records: Vec::new(),
    }
}

fn form_scope(
    record_index: u32,
    references: Vec<u32>,
) -> cadmpeg_f3d_native::records::feature::scope::DesignParameterScope {
    let mut scope = cadmpeg_f3d_native::records::feature::scope::DesignParameterScope::try_empty(
        &format!("f3d:FusionAssetName[Active]/Design1/BulkStream.dat:scope#{record_index}"),
        cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Form,
        record_index,
    )
    .unwrap();
    if references.is_empty() {
        return scope;
    }
    scope
        .try_edit(|draft| {
            draft.reference_members =
                cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(references);
            draft.layout_fixture_frame();
        })
        .unwrap();
    scope
}

fn neutral_form_cage(id: &str, uuid: &str) -> cadmpeg_ir::SubdSurface {
    cadmpeg_ir::SubdSurface {
        source_object: Some(cadmpeg_ir::SourceObjectAssociation::new(
            cadmpeg_ir::codec_id!("f3d"),
            cadmpeg_core::text::NonBlankString::new(format!(
                "FusionAssetName[Active]/TSplines.BlobParts/TSpline.{uuid}.tsm"
            ))
            .unwrap(),
        )),
        ..cadmpeg_ir::SubdSurface::new(
            cadmpeg_ir::ids::SubdId::mint(id).expect("identity grammar"),
            cadmpeg_ir::subd::SubdScheme::CatmullClark,
            cadmpeg_ir::subd::SubdCage::default(),
        )
    }
}

const FIRST_CAGE_UUID: &str = "11111111-1111-4111-8111-111111111111";
const SECOND_CAGE_UUID: &str = "22222222-2222-4222-8222-222222222222";

fn two_body_form_meta() -> crate::metastream::MetaStream {
    form_meta(&[
        ("FA1F0081-C9A1-4E14-8F25-D12DD868ED90", 11, &[500, 300]),
        ("830A2A2B-0AA9-4D6A-ACA1-F7A2B2A06571", 0, &[299, 499]),
        ("22709494-9149-4A70-A829-7D748A7B5DB1", 0, &[296, 496]),
        ("E079B079-016A-43C2-ACC7-9627B32A8960", 0, &[207]),
        ("CD57BC48-50EC-47DC-975A-FB6DEA72F4DA", 4, &[22]),
        ("702b9cd2-537c-429e-8cc4-22beeeb98c37", 1, &[301, 501]),
    ])
}

fn two_body_form_stream() -> Vec<u8> {
    [
        form_selection_group_frame(207, 201, 1),
        form_serializer_frame(299, 296, FIRST_CAGE_UUID),
        form_body_frame(300, 7, [201, 22, 296, 301], None),
        form_serializer_frame(499, 496, SECOND_CAGE_UUID),
        form_body_frame(500, 23, [201, 22, 496, 501], None),
    ]
    .concat()
}

fn body_construction(
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
    scope: &cadmpeg_f3d_native::records::feature::scope::DesignParameterScope,
    cages: &[cadmpeg_ir::SubdSurface],
) -> FormConstruction {
    body_construction_with_losses(bytes, meta, scope, cages).0
}

fn body_construction_with_losses(
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
    scope: &cadmpeg_f3d_native::records::feature::scope::DesignParameterScope,
    cages: &[cadmpeg_ir::SubdSurface],
) -> (FormConstruction, Vec<cadmpeg_ir::report::loss::LossNote>) {
    body_construction_in(
        bytes,
        meta,
        scope,
        cages,
        &[FIRST_CAGE_UUID, SECOND_CAGE_UUID],
        None,
        &[],
    )
}

fn body_construction_in(
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
    scope: &cadmpeg_f3d_native::records::feature::scope::DesignParameterScope,
    cages: &[cadmpeg_ir::SubdSurface],
    entries: &[&str],
    ordinary: Option<&FormMembership>,
    form_scopes: &[cadmpeg_f3d_native::records::feature::scope::DesignParameterScope],
) -> (FormConstruction, Vec<cadmpeg_ir::report::loss::LossNote>) {
    use std::io::{Cursor, Write};
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let stored = cadmpeg_container::member_options(zip::CompressionMethod::Stored);
    crate::test_support::manifest_fixture::write_synthetic_manifests(&mut archive, stored);
    for uuid in entries {
        archive
            .start_file(
                format!("FusionAssetName[Active]/TSplines.BlobParts/TSpline.{uuid}.tsm"),
                stored,
            )
            .unwrap();
        archive.write_all(b"synthetic resource").unwrap();
    }
    let archive = archive.finish().unwrap().into_inner();
    let mut result = None;
    let mut losses = Vec::new();
    crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        crate::design::test_support::with_test_decode_context(|ctx| {
            let records = crate::design::test_support::indexed_record_offsets_for_test(bytes);
            let mut facts = super::FormFacts {
                inputs: super::form_inputs(scope)?,
                observations: Vec::new(),
                index: Default::default(),
            };
            let source = super::FormSource {
                bytes,
                records: &records,
                scope,
                cages,
                stream: "FusionAssetName[Active]/Design1/BulkStream.dat",
            };
            let types = FormRecordTypes::of(meta);
            facts.tracking(ctx, source, &types, &mut Vec::new())?;
            let mut serializers = super::form_serializers(ctx, bytes, &records, Some(&types))?;
            let mut groups = super::ReferenceGroups::default();
            super::bind_serializers(ctx, source, &mut serializers, &mut groups)?;
            super::retain_unbound_serializers(
                ctx,
                scan,
                source,
                &serializers,
                &mut facts,
                &mut Vec::new(),
            )?;
            let membership = super::body_membership(
                ctx,
                scan,
                source,
                (
                    &types,
                    &serializers,
                    &form_scopes.iter().collect::<Vec<_>>(),
                ),
                (&mut facts, &mut groups),
                ordinary.cloned(),
                &mut losses,
            )?;
            result = Some(
                FormConstruction::try_new(facts.inputs, facts.observations, membership).unwrap(),
            );
            Ok::<(), cadmpeg_core::CodecError>(())
        })
    })
    .unwrap();
    (result.unwrap(), losses)
}

#[test]
fn form_body_records_of_other_versions_withhold_closure() {
    let meta = form_meta(&[("FA1F0081-C9A1-4E14-8F25-D12DD868ED90", 8, &[300])]);
    let types = FormRecordTypes::of(&meta);
    assert!(types.bodies.is_empty());
    assert!(types.unsupported_bodies);
    for version in [9, 10, 11] {
        let meta = form_meta(&[("FA1F0081-C9A1-4E14-8F25-D12DD868ED90", version, &[300])]);
        assert_eq!(FormRecordTypes::of(&meta).bodies, [300]);
    }
}

#[test]
fn a_form_selection_group_has_the_version_of_its_only_row() {
    const GROUP: &str = "E079B079-016A-43C2-ACC7-9627B32A8960";
    let meta = form_meta(&[
        (GROUP, 0, &[1, 1, 2, 5]),
        (GROUP, 0, &[2]),
        (GROUP, 1, &[3]),
        (super::FORM_SURFACE_TYPE_GUID, 0, &[4, 5]),
    ]);
    let groups = FormRecordTypes::of(&meta).selection_groups;
    let versions = [1, 2, 3, 4, 5].map(|group| groups.get(&group).copied());
    assert_eq!(
        versions,
        [Some(Some(0)), Some(None), Some(Some(1)), None, Some(None)]
    );
}

#[test]
fn typed_form_serializer_joins_its_surface_under_any_class_tag() {
    let bytes = two_body_form_stream();
    let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .unwrap();
    let typed = form_typed_serializers(
        &ctx,
        &bytes,
        &records,
        &FormRecordTypes::of(&two_body_form_meta()),
    )
    .unwrap();
    assert_eq!(
        typed.entry_name(296),
        Some(format!("TSpline.{FIRST_CAGE_UUID}.tsm").as_str())
    );
    assert_eq!(
        typed.entry_name(496),
        Some(format!("TSpline.{SECOND_CAGE_UUID}.tsm").as_str())
    );
    assert_eq!(parsed_serializers(&bytes, &records).entry_name(296), None);
}

#[test]
fn form_typed_serializers_consume_inline_surface_references_and_preserve_siblings() {
    let plain = form_serializer_frame(299, 296, FIRST_CAGE_UUID);
    let type_at = plain.len() - 2;
    let mut inline = plain[..type_at].to_vec();
    inline.extend_from_slice(&36u32.to_le_bytes());
    inline.extend_from_slice(b"22709494-9149-4A70-A829-7D748A7B5DB1");
    inline.extend_from_slice(&[0, 0]);
    let cages = [
        neutral_form_cage("f3d:model:subd#1", FIRST_CAGE_UUID),
        neutral_form_cage("f3d:model:subd#2", SECOND_CAGE_UUID),
    ];
    let construction = |serializer| {
        let bytes = [
            serializer,
            form_body_frame(300, 0, [201, 22, 296, 301], None),
            form_serializer_frame(499, 496, SECOND_CAGE_UUID),
            form_body_frame(500, 0, [201, 22, 496, 501], None),
        ]
        .concat();
        body_construction(
            &bytes,
            &two_body_form_meta(),
            &form_scope(201, vec![205]),
            &cages,
        )
    };
    for serializer in [plain, inline.clone()] {
        let result = construction(serializer);
        assert!(result.membership_is_complete());
        assert_eq!(
            result.committed_cages().collect::<Vec<_>>(),
            [&cages[0].id, &cages[1].id]
        );
    }
    let mut bad_guid = inline.clone();
    bad_guid[type_at + 4] = b'z';
    let mut bad_flags = inline.clone();
    *bad_flags.last_mut().unwrap() = 1;
    let mut extra_tail = inline.clone();
    extra_tail.push(0);
    let mut null = inline.clone();
    null[type_at - 9] = 0;
    for serializer in [
        inline[..inline.len() - 5].to_vec(),
        bad_guid,
        bad_flags,
        extra_tail,
        null,
    ] {
        let result = construction(serializer);
        assert!(!result.membership_is_complete());
        assert_eq!(result.committed_cages().collect::<Vec<_>>(), [&cages[1].id]);
        assert!(result
            .observations()
            .iter()
            .any(|observation| matches!(observation.binding, FormCageBinding::Unresolved {})));
    }
}

#[test]
fn form_body_records_bind_the_owning_scope_cages_in_body_record_order() {
    let bytes = two_body_form_stream();
    let cages = [
        neutral_form_cage("f3d:model:subd#2", SECOND_CAGE_UUID),
        neutral_form_cage("f3d:model:subd#1", FIRST_CAGE_UUID),
    ];
    let construction = body_construction(
        &bytes,
        &two_body_form_meta(),
        &form_scope(201, vec![205, 207]),
        &cages,
    );
    assert!(construction.membership_is_complete());
    assert_eq!(
        construction
            .committed_cages()
            .map(cadmpeg_ir::ids::SubdId::as_str)
            .collect::<Vec<_>>(),
        ["f3d:model:subd#1", "f3d:model:subd#2"]
    );
    assert_eq!(
        super::every_cage(&construction),
        Some(vec![cages[1].id.clone(), cages[0].id.clone()])
    );
    let partial = body_construction(
        &bytes,
        &two_body_form_meta(),
        &form_scope(201, vec![205, 207]),
        &cages[..1],
    );
    assert!(!partial.membership_is_complete());
    assert_eq!(super::every_cage(&partial), None);
    assert_eq!(
        partial
            .committed_cages()
            .map(cadmpeg_ir::ids::SubdId::as_str)
            .collect::<Vec<_>>(),
        ["f3d:model:subd#2"]
    );
    assert!(partial.observations().iter().any(|observation| matches!(
        observation.binding,
        FormCageBinding::Undecoded {
            availability: FormResourceAvailability::ActiveUndecoded,
            ..
        }
    )));
}

#[test]
fn form_body_order_disagreeing_with_an_owned_list_order_leaves_order_unknown() {
    let complete = FormConstruction::complete(vec![
        cadmpeg_ir::ids::SubdId::mint("f3d:model:subd#a").unwrap(),
        cadmpeg_ir::ids::SubdId::mint("f3d:model:subd#b").unwrap(),
    ])
    .unwrap();
    let claim = |members: [usize; 2]| FormMembership::Complete {
        members: members.into_iter().map(FormObservationIndex).collect(),
        order: FormKnownOrder::Source,
        certainty: FormKnownOrder::Source,
    };
    let mut facts = super::FormFacts {
        inputs: FormInputs::default(),
        observations: complete.observations().to_vec(),
        index: Default::default(),
    };
    let membership = facts.reconcile(claim([0, 1]), claim([1, 0]));
    assert!(
        matches!(membership, FormMembership::Partial { order: FormOrder::Unknown, ref members, .. } if members.len() == 2),
        "{membership:?}"
    );
}

#[test]
fn form_registry_aliases_do_not_duplicate_bodies_or_serializer_alternatives() {
    let bytes = two_body_form_stream();
    let mut meta = two_body_form_meta();
    meta.types[0].entities =
        cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(vec![500u64, 300, 300, 500]);
    meta.types[1].entities =
        cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(vec![499u64, 299, 499, 299]);
    let cages = [
        neutral_form_cage("f3d:model:subd#2", SECOND_CAGE_UUID),
        neutral_form_cage("f3d:model:subd#1", FIRST_CAGE_UUID),
    ];
    let construction = body_construction(&bytes, &meta, &form_scope(201, vec![205, 207]), &cages);
    assert!(construction.membership_is_complete());
    assert_eq!(construction.observations().len(), 2);
    assert_eq!(
        construction
            .committed_cages()
            .map(cadmpeg_ir::ids::SubdId::as_str)
            .collect::<Vec<_>>(),
        ["f3d:model:subd#1", "f3d:model:subd#2"]
    );
}

#[test]
fn form_body_envelopes_accept_empty_library_labels_and_inline_typed_references() {
    for (library, label, token) in [
        ("", "", "MaterialInv_001"),
        (
            "C1EEA57C-3F56-45FC-B8CB-A9EC46A9994C",
            "Metal",
            "PrismMaterial-001",
        ),
    ] {
        let mut bytes = indexed_frame(b"274", 300, 11);
        lp_utf16(&mut bytes, "00000000-0000-4000-8000-000000000001");
        lp_utf16(&mut bytes, library);
        lp_utf16(&mut bytes, label);
        lp_utf16(&mut bytes, token);
        for target in [201u64, 22, 296, 301] {
            bytes.push(1);
            bytes.extend_from_slice(&target.to_le_bytes());
            bytes.extend_from_slice(&36u32.to_le_bytes());
            bytes.extend_from_slice(b"00000000-0000-4000-8000-000000000002");
            bytes.extend_from_slice(&[0, 0]);
        }
        bytes.extend_from_slice(&indexed_frame(b"258", 300, 15));
        let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
        assert_eq!(
            body_reference_runs(&bytes, &records, 300),
            vec![expected_local_run(
                [Some(201), Some(22), Some(296), Some(301)],
                Some("00000000-0000-4000-8000-000000000002")
            )]
        );
    }
}

#[test]
fn form_preserves_sibling_bindings_around_an_unresolved_middle_member() {
    let bytes = [
        form_serializer_frame(299, 296, FIRST_CAGE_UUID),
        form_body_frame(300, 0, [201, 22, 296, 301], None),
        form_body_frame(400, 0, [201, 22, 396, 401], None),
        form_serializer_frame(499, 496, SECOND_CAGE_UUID),
        form_body_frame(500, 0, [201, 22, 496, 501], None),
    ]
    .concat();
    let meta = form_meta(&[
        ("FA1F0081-C9A1-4E14-8F25-D12DD868ED90", 10, &[300, 400, 500]),
        ("830A2A2B-0AA9-4D6A-ACA1-F7A2B2A06571", 0, &[299, 499]),
        ("22709494-9149-4A70-A829-7D748A7B5DB1", 0, &[296, 396, 496]),
        ("CD57BC48-50EC-47DC-975A-FB6DEA72F4DA", 4, &[22]),
        ("702b9cd2-537c-429e-8cc4-22beeeb98c37", 1, &[301, 401, 501]),
    ]);
    let cages = [
        neutral_form_cage("f3d:model:subd#1", FIRST_CAGE_UUID),
        neutral_form_cage("f3d:model:subd#3", SECOND_CAGE_UUID),
    ];
    let construction = body_construction(&bytes, &meta, &form_scope(201, vec![]), &cages);
    assert!(!construction.membership_is_complete());
    assert_eq!(
        construction
            .committed_cages()
            .map(cadmpeg_ir::ids::SubdId::as_str)
            .collect::<Vec<_>>(),
        ["f3d:model:subd#1", "f3d:model:subd#3"]
    );
    let FormMembership::Partial {
        cardinality,
        members,
        ..
    } = construction.membership()
    else {
        panic!("partial");
    };
    assert_eq!(*cardinality, Some(3));
    assert_eq!(
        members
            .iter()
            .map(|member| member.ordinal)
            .collect::<Vec<_>>(),
        [Some(0), Some(1), Some(2)]
    );
    assert!(matches!(
        construction.observations()[members[1].observation.0].binding,
        FormCageBinding::Unresolved {}
    ));
}

#[test]
fn form_resource_activity_uses_the_exact_active_asset_without_a_parse_diagnosis() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use std::io::{Cursor, Write};
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let stored = cadmpeg_container::member_options(zip::CompressionMethod::Stored);
    crate::test_support::manifest_fixture::write_synthetic_manifests(&mut archive, stored);
    archive
        .start_file(
            format!("FusionAssetName[Active]/TSplines.BlobParts/TSpline.{FIRST_CAGE_UUID}.tsm"),
            stored,
        )
        .unwrap();
    archive.write_all(b"undecoded synthetic program").unwrap();
    let archive = archive.finish().unwrap().into_inner();
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(&archive, &arena, &DecodePolicy::default()).unwrap();
    let mut scan = crate::container::scan(&ctx, root).unwrap();
    let scope = form_scope(201, vec![]);
    let bytes = [
        form_serializer_frame(299, 296, FIRST_CAGE_UUID),
        form_serializer_frame(499, 496, SECOND_CAGE_UUID),
        indexed_frame(b"258", 499, 15),
    ]
    .concat();
    let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
    let mut serializers = form_typed_serializers(
        &ctx,
        &bytes,
        &records,
        &FormRecordTypes::of(&two_body_form_meta()),
    )
    .unwrap();
    let mut facts = super::FormFacts {
        inputs: FormInputs::default(),
        observations: Vec::new(),
        index: Default::default(),
    };
    let mut wrong_asset = neutral_form_cage("f3d:model:subd#other", FIRST_CAGE_UUID);
    wrong_asset.source_object.as_mut().unwrap().object_id =
        cadmpeg_core::text::NonBlankString::new(format!(
            "OtherAsset/TSplines.BlobParts/TSpline.{FIRST_CAGE_UUID}.tsm"
        ))
        .unwrap();
    let cages = [wrong_asset];
    let source = super::FormSource {
        bytes: &bytes,
        records: &records,
        scope: &scope,
        cages: &cages,
        stream: "FusionAssetName[Active]/Design1/BulkStream.dat",
    };
    super::bind_serializers(
        &ctx,
        source,
        &mut serializers,
        &mut super::ReferenceGroups::default(),
    )
    .unwrap();
    facts
        .surface(
            &ctx,
            &scan,
            source,
            super::FormSurface {
                path: super::input_path(&scope, &[296]).unwrap(),
                record: Some(296),
            },
            &serializers,
            &mut Vec::new(),
        )
        .unwrap();
    facts
        .surface(
            &ctx,
            &scan,
            source,
            super::FormSurface {
                path: super::input_path(&scope, &[496]).unwrap(),
                record: Some(496),
            },
            &serializers,
            &mut Vec::new(),
        )
        .unwrap();
    assert!(matches!(
        facts.observations[0].binding,
        FormCageBinding::Undecoded {
            availability: FormResourceAvailability::ActiveUndecoded,
            ..
        }
    ));
    assert!(matches!(
        facts.observations[1].binding,
        FormCageBinding::Undecoded {
            availability: FormResourceAvailability::Inactive,
            ..
        }
    ));
    scan.kind = crate::container::F3dContainerKind::MultiDocument {
        matched: scan.kind.dialect().clone(),
    };
    facts
        .surface(
            &ctx,
            &scan,
            source,
            super::FormSurface {
                path: super::input_path(&scope, &[296]).unwrap(),
                record: Some(296),
            },
            &serializers,
            &mut Vec::new(),
        )
        .unwrap();
    assert!(matches!(
        facts.observations[2].binding,
        FormCageBinding::Undecoded {
            availability: FormResourceAvailability::Unknown,
            ..
        }
    ));
}

#[test]
fn form_source_recovery_propagates_a_resource_refusal() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use std::io::Cursor;
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    crate::test_support::manifest_fixture::write_synthetic_manifests(
        &mut archive,
        cadmpeg_container::member_options(zip::CompressionMethod::Stored),
    );
    let archive = archive.finish().unwrap().into_inner();
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::default();
    policy.limits.max_retained_bytes = 0;
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    assert!(matches!(
        ctx.retain_bytes(1, "Form test fuse"),
        Err(cadmpeg_core::CodecError::ResourceLimit(_))
    ));
    let scope = form_scope(201, vec![205]);
    let mut losses = Vec::new();
    crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        assert!(matches!(
            super::FormProjection::new(scan).read(&ctx, &scope, &[], &[], &mut losses),
            Err(cadmpeg_core::CodecError::ResourceLimit(_))
        ));
    });
    assert!(losses.is_empty());
}

#[test]
fn form_body_failure_keeps_owned_siblings_and_foreign_targets_do_not_poison_ownership() {
    let cages = [neutral_form_cage("f3d:model:subd#1", FIRST_CAGE_UUID)];
    for foreign in [false, true] {
        let other = if foreign {
            form_body_frame(500, 0, [999, 999, 999, 999], None)
        } else {
            [
                indexed_frame(b"274", 500, 15),
                indexed_frame(b"258", 500, 15),
            ]
            .concat()
        };
        let bytes = [
            form_serializer_frame(299, 296, FIRST_CAGE_UUID),
            form_body_frame(300, 0, [201, 22, 296, 301], None),
            other,
        ]
        .concat();
        let construction = body_construction(
            &bytes,
            &two_body_form_meta(),
            &form_scope(201, vec![]),
            &cages,
        );
        assert_eq!(construction.membership_is_complete(), foreign);
        if !foreign {
            let FormMembership::Partial {
                cardinality,
                order,
                members,
            } = construction.membership()
            else {
                panic!("partial");
            };
            assert_eq!(*cardinality, None);
            assert_eq!(*order, FormOrder::Unknown);
            assert_eq!(members[0].ordinal, None);
        }
        assert_eq!(
            construction
                .committed_cages()
                .map(cadmpeg_ir::ids::SubdId::as_str)
                .collect::<Vec<_>>(),
            ["f3d:model:subd#1"]
        );
    }
}
