// SPDX-License-Identifier: Apache-2.0
use super::{exact_path_feature_construction, loft_lists_loss, three_flag_loft_settings_loss};
use crate::records::feature::extrude::DesignExtrudeOperation;
use crate::records::feature::path_features::DesignPathFeatureConstruction;
use crate::records::feature::scope::DesignParameterScope;
use crate::test_support::indexed_header;
use crate::test_support::optional_reference;
use cadmpeg_core::decode::u64_from_index;

mod end_conditions;
mod stored_flags;

fn loft_prefix(operation_offset: usize, standard: bool, three_flags: bool) -> Vec<u8> {
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"449", 20);
    bytes.resize(128, 0);
    if standard {
        bytes[20] = 1;
    } else if three_flags {
        bytes[21..24].copy_from_slice(&[1, 1, 0]);
    } else {
        bytes[21..25].fill(1);
    }
    bytes[operation_offset..operation_offset + 4].copy_from_slice(&1u32.to_le_bytes());
    bytes[operation_offset + 5..operation_offset + 9].fill(0xff);
    bytes
}

fn loft_scope() -> DesignParameterScope {
    let mut scope = DesignParameterScope::empty(
        "generated:loft#20",
        crate::records::feature::scope::DesignFeatureKind::Loft,
        20,
    );
    scope
        .try_edit(|draft| {
            draft.frame_length = 128;
            draft.paired_byte_offset = draft.byte_offset + draft.frame_length;
            draft.layout_fixture_tail();
        })
        .unwrap();
    scope
}

fn decoded_loft(
    bytes: &[u8],
) -> Option<crate::records::feature::path_features::DesignLoftConstruction> {
    match exact_path_feature_construction(
        bytes,
        &crate::design::test_support::indexed_record_offsets_for_test(bytes),
        &loft_scope(),
        &[],
    )? {
        DesignPathFeatureConstruction::Loft(construction) => Some(construction),
        _ => None,
    }
}

fn assert_loft_operation(bytes: &[u8], offset: u64) {
    assert_eq!(
        decoded_loft(bytes),
        Some(
            crate::records::feature::path_features::DesignLoftConstruction {
                operation: DesignExtrudeOperation::Join,
                operation_offset: offset,
                reference_target: None,
                section_records: Vec::new(),
                rail_groups: Vec::new(),
                closed_flag: None,
                solid_flag: None,
                merge_flag: None,
                first_condition: None,
                last_condition: None,
            }
        )
    );
}

#[test]
fn compact_loft_reads_operation() {
    assert_loft_operation(&loft_prefix(25, false, false), 25);
}

#[test]
fn three_flag_compact_loft_reads_operation() {
    let mut bytes = loft_prefix(24, false, true);
    assert_loft_operation(&bytes, 24);
    bytes[23] = 1;
    assert_loft_operation(&bytes, 24);
}

#[test]
fn standard_loft_reads_operation() {
    assert_loft_operation(&loft_prefix(29, true, false), 29);
}

#[test]
fn three_flag_standard_loft_reads_operation() {
    assert_loft_operation(&loft_prefix(28, true, true), 28);
}

#[test]
fn standard_loft_reads_marked_group_reference() {
    let mut bytes = loft_prefix(29, true, false);
    bytes[33..38].copy_from_slice(&[0, 1, 0, 0, 0]);
    assert_loft_operation(&bytes, 29);

    bytes[33] = 1;
    bytes[34..42].copy_from_slice(&16015u64.to_le_bytes());
    bytes[42..48].copy_from_slice(&[0, 0, 0xff, 0xff, 0xff, 0xff]);
    let construction = decoded_loft(&bytes).expect("standard Loft with a marked reference");
    assert_eq!(
        construction,
        crate::records::feature::path_features::DesignLoftConstruction {
            operation: DesignExtrudeOperation::Join,
            operation_offset: 29,
            reference_target: Some(16015),
            section_records: Vec::new(),
            rail_groups: Vec::new(),
            closed_flag: None,
            solid_flag: None,
            merge_flag: None,
            first_condition: None,
            last_condition: None,
        }
    );

    let scope = DesignParameterScope::empty(
        "generated:loft#20",
        crate::records::feature::scope::DesignFeatureKind::Loft,
        20,
    );
    for reference in [
        [1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        [1, 0x8f, 0x3e, 0, 0, 0, 0, 0, 0, 1, 0],
        [2, 0x8f, 0x3e, 0, 0, 0, 0, 0, 0, 0, 0],
    ] {
        bytes[33..44].copy_from_slice(&reference);
        assert_eq!(
            exact_path_feature_construction(
                &bytes,
                &crate::design::test_support::indexed_record_offsets_for_test(&bytes),
                &scope,
                &[]
            ),
            None
        );
    }
}

#[test]
fn three_flag_standard_loft_with_zero_byte_33_reads_operation_at_28() {
    for (value, operation) in [
        (1u32, DesignExtrudeOperation::Join),
        (2, DesignExtrudeOperation::Cut),
        (3, DesignExtrudeOperation::Intersect),
        (4, DesignExtrudeOperation::NewBody),
    ] {
        let mut bytes = loft_prefix(28, true, true);
        bytes[28..32].copy_from_slice(&value.to_le_bytes());
        bytes[32..34].fill(0);
        assert_eq!(
            decoded_loft(&bytes),
            Some(
                crate::records::feature::path_features::DesignLoftConstruction {
                    operation,
                    operation_offset: 28,
                    reference_target: None,
                    section_records: Vec::new(),
                    rail_groups: Vec::new(),
                    closed_flag: None,
                    solid_flag: None,
                    merge_flag: None,
                    first_condition: None,
                    last_condition: None,
                }
            )
        );
    }
}

#[test]
fn three_flag_standard_loft_requires_null_reference() {
    let mut bytes = loft_prefix(28, true, true);
    bytes[32] = 0;
    assert_loft_operation(&bytes, 28);
    bytes[32] = 1;
    let scope = DesignParameterScope::empty(
        "generated:loft#20",
        crate::records::feature::scope::DesignFeatureKind::Loft,
        20,
    );
    assert_eq!(
        exact_path_feature_construction(
            &bytes,
            &crate::design::test_support::indexed_record_offsets_for_test(&bytes),
            &scope,
            &[]
        ),
        None
    );
}

#[test]
fn loft_forms_reject_invalid_operations() {
    for (offset, standard, three_flags) in [
        (25, false, false),
        (24, false, true),
        (29, true, false),
        (28, true, true),
    ] {
        let mut bytes = loft_prefix(offset, standard, three_flags);
        let scope = DesignParameterScope::empty(
            "generated:loft#20",
            crate::records::feature::scope::DesignFeatureKind::Loft,
            20,
        );
        for value in [0u32, 5] {
            bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
            assert_eq!(
                exact_path_feature_construction(
                    &bytes,
                    &crate::design::test_support::indexed_record_offsets_for_test(&bytes),
                    &scope,
                    &[]
                ),
                None
            );
        }
    }
}

#[test]
fn unrecognized_loft_has_no_construction() {
    let mut bytes = loft_prefix(25, false, false);
    bytes[21] = 2;
    let scope = DesignParameterScope::empty(
        "generated:loft#20",
        crate::records::feature::scope::DesignFeatureKind::Loft,
        20,
    );
    assert_eq!(
        exact_path_feature_construction(
            &bytes,
            &crate::design::test_support::indexed_record_offsets_for_test(&bytes),
            &scope,
            &[]
        ),
        None
    );
}

fn push_reference(bytes: &mut Vec<u8>, target: u64, typed: bool) {
    optional_reference(
        bytes,
        target,
        typed.then_some("2CA5A1CD-C99B-4C9B-91AF-57989148E841"),
    );
}

fn push_loft_body(
    bytes: &mut Vec<u8>,
    selector: bool,
    rails: &[u64],
    sections: &[u64],
    typed: bool,
) {
    bytes.extend_from_slice(&(-1i32).to_le_bytes());
    bytes.extend_from_slice(&6u32.to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.push(0);
    if selector {
        bytes.extend_from_slice(&0u32.to_le_bytes());
    }
    bytes.push(0);
    bytes.extend_from_slice(&u32::try_from(rails.len()).unwrap().to_le_bytes());
    for rail in rails {
        push_reference(bytes, *rail, typed);
    }
    bytes.extend_from_slice(&[0; 6]);
    bytes.push(0);
    bytes.extend_from_slice(&u32::try_from(sections.len()).unwrap().to_le_bytes());
    for section in sections {
        push_reference(bytes, *section, typed);
    }
    bytes.resize(bytes.len().max(240), 0);
}

fn loft_scope_with_members(members: Vec<u32>) -> DesignParameterScope {
    let mut scope = DesignParameterScope::empty(
        "generated:loft#20",
        crate::records::feature::scope::DesignFeatureKind::Loft,
        20,
    );
    scope
        .try_edit(|draft| {
            draft.reference_count_offset = 240;
            draft.reference_members = crate::records::identity::ReferenceRun::unlocated(members);
            draft.layout_fixture_frame();
        })
        .unwrap();
    scope
}

fn listed_loft(
    bytes: &[u8],
    members: Vec<u32>,
) -> crate::records::feature::path_features::DesignLoftConstruction {
    match exact_path_feature_construction(
        bytes,
        &crate::design::test_support::indexed_record_offsets_for_test(bytes),
        &loft_scope_with_members(members),
        &[],
    ) {
        Some(DesignPathFeatureConstruction::Loft(construction)) => construction,
        other => panic!("Loft construction: {other:?}"),
    }
}

const LISTED_LOFT_MEMBERS: [u32; 8] = [30, 31, 40, 41, 45, 46, 50, 51];

#[test]
fn standard_loft_body_reads_the_rail_and_section_lists_after_the_selector() {
    let mut bytes = loft_prefix(29, true, false);
    bytes.truncate(33);
    bytes.push(0);
    push_loft_body(&mut bytes, true, &[40, 50], &[29, 44], false);
    let construction = listed_loft(&bytes, LISTED_LOFT_MEMBERS.to_vec());
    assert_eq!(construction.section_records, vec![29, 44]);
    assert_eq!(construction.rail_groups, vec![40, 50]);
    assert_eq!(loft_lists_loss(&loft_scope(), &construction), None);
}

#[test]
fn compact_loft_body_reads_typed_lists_without_the_selector() {
    let mut bytes = loft_prefix(25, false, false);
    bytes.truncate(30);
    push_loft_body(&mut bytes, false, &[50], &[29, 44], true);
    let construction = listed_loft(&bytes, LISTED_LOFT_MEMBERS.to_vec());
    assert_eq!(construction.operation_offset, 25);
    assert_eq!(construction.section_records, vec![29, 44]);
    assert_eq!(construction.rail_groups, vec![50]);
}

#[test]
fn a_loft_body_that_both_readings_accept_stays_unread() {
    let mut bytes = loft_prefix(29, true, false);
    bytes.truncate(33);
    bytes.push(0);
    let second_reference = bytes.len() + 13;
    push_loft_body(&mut bytes, false, &[40], &[29, 44], false);
    bytes.splice(
        second_reference..=second_reference,
        [1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0],
    );
    let construction = listed_loft(&bytes, LISTED_LOFT_MEMBERS.to_vec());
    assert!(construction.section_records.is_empty());
    assert!(construction.rail_groups.is_empty());
    assert_eq!(
        loft_lists_loss(&loft_scope(), &construction).map(|loss| loss.code),
        Some(crate::loss::F3dLossCode::FeatureLoftListsUnresolved.kind())
    );
}

#[test]
fn loft_body_lists_outside_the_reference_table_stay_unread() {
    for (rails, sections) in [
        (&[60][..], &[29, 44][..]),
        (&[40][..], &[29, 59][..]),
        (&[40][..], &[29][..]),
    ] {
        let mut bytes = loft_prefix(29, true, false);
        bytes.truncate(33);
        bytes.push(0);
        push_loft_body(&mut bytes, true, rails, sections, false);
        let construction = listed_loft(&bytes, LISTED_LOFT_MEMBERS.to_vec());
        assert!(
            construction.section_records.is_empty(),
            "{rails:?} {sections:?}"
        );
        assert!(
            construction.rail_groups.is_empty(),
            "{rails:?} {sections:?}"
        );
        let loss = loft_lists_loss(&loft_scope(), &construction).expect("lists loss");
        assert_eq!(
            loss.code,
            crate::loss::F3dLossCode::FeatureLoftListsUnresolved.kind()
        );
        assert_eq!(
            loss.message,
            "Loft scope generated:loft#20 has no unique reading of the rail list and the section list in its scope body (DR-331), and the scope stays native."
        );
    }
}

#[test]
fn two_lane_sweep_scope_from_corpus_admits_exact_along_and_against_distances() {
    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let corpus_path = manifest_dir.join("../../corpus/f3d/1WireRGBWController.f3d");
    if !corpus_path.exists() {
        return;
    }
    let file_bytes = std::fs::read(&corpus_path).expect("read corpus file");
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::service();
    let (ctx, root) =
        cadmpeg_core::decode::DecodeContext::from_root_bytes(&file_bytes, &arena, &policy).unwrap();
    let archive = cadmpeg_container::ArchiveSnapshot::new(&ctx, root).unwrap();
    let view = archive
        .open(&ctx, "FusionAssetName[Active]/Design1/BulkStream.dat")
        .unwrap();
    let bytes = view.unread().to_vec();

    let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
    let mut scope = DesignParameterScope::empty(
        "f3d:FusionAssetName[Active]/Design1/BulkStream.dat:design-parameter-scope#97558",
        crate::records::feature::scope::DesignFeatureKind::Sweep,
        97558,
    );
    scope.class_tag =
        crate::records::references::DesignClassTag::try_from("372".to_owned()).unwrap();
    scope.paired_class_tag =
        crate::records::references::DesignClassTag::try_from("260".to_owned()).unwrap();
    scope
        .try_edit(|draft| {
            draft.byte_offset = 1_148_744;
            draft.frame_length = 433;
            draft.reference_count_offset = draft.byte_offset + 9;
            draft.paired_byte_offset = draft.byte_offset + draft.frame_length;
            draft.reference_members = crate::records::identity::ReferenceRun::unlocated(vec![
                97559, 97562, 97566, 97569, 97573, 97576, 97580, 97583, 97586,
            ]);
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
        })
        .unwrap();

    let construction = exact_path_feature_construction(&bytes, &records, &scope, &[])
        .expect("two-lane sweep construction from corpus bytes");
    assert_eq!(
        construction,
        DesignPathFeatureConstruction::Sweep(
            crate::records::feature::path_features::DesignSweepConstruction {
                profile_scaling: None,
                operation: DesignExtrudeOperation::Join,
                operation_offset: 1_148_765,
                values: vec![
                    cadmpeg_ir::scalar::FiniteReal::new(1.0).unwrap(),
                    cadmpeg_ir::scalar::FiniteReal::new(0.0).unwrap(),
                ],
                record_indexes: vec![97580, 97583],
                value_offsets: vec![1_152_647, 1_152_971],
                orientation: Some(
                    crate::records::feature::path_features::DesignSweepOrientation {
                        value: 2,
                        offset: 1_148_853,
                    }
                ),
                solid_flag: None,
            }
        )
    );
}

#[test]
fn compact_two_lane_sweep_pins_admission_rules_and_rejects_mutations() {
    let sweep_start = 200usize;
    let mut bytes = vec![0; sweep_start];
    indexed_header(&mut bytes, *b"372", 90);
    bytes.resize(sweep_start + 433, 0);
    bytes[sweep_start + 21..sweep_start + 25].copy_from_slice(&1u32.to_le_bytes());
    bytes[sweep_start + 25] = 1;

    let sweep_values = [1.0f64, 0.0f64];
    let scalar_indices = [91u32, 92u32];
    let mut value_offsets = Vec::new();
    for (ordinal, (record_index, value)) in scalar_indices.into_iter().zip(sweep_values).enumerate()
    {
        let scalar_start = bytes.len();
        let mut scalar = vec![0; 100];
        scalar[0..4].copy_from_slice(&3u32.to_le_bytes());
        scalar[4..7].copy_from_slice(b"277");
        scalar[7..11].copy_from_slice(&record_index.to_le_bytes());
        scalar[19..24].copy_from_slice(&[1, 1, 0, 0, 0]);
        scalar[24] = 1;
        scalar[25..29].copy_from_slice(&90u32.to_le_bytes());
        scalar[35] = u8::try_from(ordinal).expect("u8 ordinal");
        scalar[40..48].copy_from_slice(&value.to_le_bytes());
        scalar.extend_from_slice(&3u32.to_le_bytes());
        scalar.extend_from_slice(b"261");
        scalar.extend_from_slice(&record_index.to_le_bytes());
        value_offsets.push(u64_from_index(scalar_start) + 40);
        bytes.extend_from_slice(&scalar);
    }

    let make_scope = || {
        let mut scope = DesignParameterScope::empty(
            "generated:sweep#90",
            crate::records::feature::scope::DesignFeatureKind::Sweep,
            90,
        );
        scope.class_tag =
            crate::records::references::DesignClassTag::try_from("372".to_owned()).unwrap();
        scope.paired_class_tag =
            crate::records::references::DesignClassTag::try_from("260".to_owned()).unwrap();
        scope
            .try_edit(|draft| {
                draft.byte_offset = u64_from_index(sweep_start);
                draft.frame_length = 433;
                draft.reference_count_offset = draft.byte_offset + 9;
                draft.paired_byte_offset = draft.byte_offset + draft.frame_length;
                draft.reference_members = crate::records::identity::ReferenceRun::unlocated(vec![
                    1, 2, 3, 4, 5, 6, 7, 91, 92,
                ]);
                draft.layout_fixture_references();
                draft.layout_fixture_tail();
            })
            .unwrap();
        scope
    };

    let scope = make_scope();
    let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
    let construction = exact_path_feature_construction(&bytes, &records, &scope, &[])
        .expect("exact 2-lane sweep construction");
    assert_eq!(
        construction,
        DesignPathFeatureConstruction::Sweep(
            crate::records::feature::path_features::DesignSweepConstruction {
                profile_scaling: None,
                operation: DesignExtrudeOperation::Join,
                operation_offset: u64_from_index(sweep_start + 21),
                values: vec![
                    cadmpeg_ir::scalar::FiniteReal::new(1.0).unwrap(),
                    cadmpeg_ir::scalar::FiniteReal::new(0.0).unwrap(),
                ],
                record_indexes: vec![91, 92],
                value_offsets: value_offsets.clone(),
                orientation: None,
                solid_flag: None,
            }
        )
    );

    // The orientation word follows the operation by 88 bytes.
    let mut oriented = bytes.clone();
    oriented[sweep_start + 109..sweep_start + 113].copy_from_slice(&1u32.to_le_bytes());
    oriented[sweep_start + 113..sweep_start + 117].copy_from_slice(&1u32.to_le_bytes());
    let Some(DesignPathFeatureConstruction::Sweep(oriented)) =
        exact_path_feature_construction(&oriented, &records, &scope, &[])
    else {
        panic!("expected a sweep construction")
    };
    assert_eq!(
        oriented.orientation,
        Some(
            crate::records::feature::path_features::DesignSweepOrientation {
                value: 1,
                offset: u64_from_index(sweep_start + 109),
            }
        )
    );

    // Sentinel at offset 25 != 1
    let mut mutated = bytes.clone();
    mutated[sweep_start + 25] = 0;
    assert_eq!(
        exact_path_feature_construction(&mutated, &records, &scope, &[]),
        None
    );
    mutated[sweep_start + 25] = 2;
    assert_eq!(
        exact_path_feature_construction(&mutated, &records, &scope, &[]),
        None
    );

    // Operation at offset 21 invalid
    let mut mutated = bytes.clone();
    mutated[sweep_start + 21] = 0;
    assert_eq!(
        exact_path_feature_construction(&mutated, &records, &scope, &[]),
        None
    );
    mutated[sweep_start + 21] = 5;
    assert_eq!(
        exact_path_feature_construction(&mutated, &records, &scope, &[]),
        None
    );

    // Non-zero byte in offsets 11..21
    let mut mutated = bytes.clone();
    mutated[sweep_start + 15] = 1;
    assert_eq!(
        exact_path_feature_construction(&mutated, &records, &scope, &[]),
        None
    );

    // Class tag mismatch
    let mut mutated_scope = make_scope();
    mutated_scope.class_tag =
        crate::records::references::DesignClassTag::try_from("373".to_owned()).unwrap();
    assert_eq!(
        exact_path_feature_construction(&bytes, &records, &mutated_scope, &[]),
        None
    );

    // Paired class tag mismatch
    let mut mutated_scope = make_scope();
    mutated_scope.paired_class_tag =
        crate::records::references::DesignClassTag::try_from("261".to_owned()).unwrap();
    assert_eq!(
        exact_path_feature_construction(&bytes, &records, &mutated_scope, &[]),
        None
    );

    // Frame length mismatch (payload length != 423)
    let mut mutated_scope = make_scope();
    mutated_scope
        .try_edit(|draft| {
            draft.frame_length = 434;
            draft.paired_byte_offset = draft.byte_offset + draft.frame_length;
            draft.layout_fixture_tail();
        })
        .unwrap();
    assert_eq!(
        exact_path_feature_construction(&bytes, &records, &mutated_scope, &[]),
        None
    );

    // Member count mismatch != 9
    let mut mutated_scope = make_scope();
    mutated_scope
        .try_edit(|draft| {
            draft.reference_members =
                crate::records::identity::ReferenceRun::unlocated(vec![1, 2, 3, 4, 5, 6, 91, 92]);
            draft.layout_fixture_references();
        })
        .unwrap();
    assert_eq!(
        exact_path_feature_construction(&bytes, &records, &mutated_scope, &[]),
        None
    );

    // Non-[0, 1] scalar ordinals (e.g. ordinal 2 on second scalar)
    let mut mutated = bytes.clone();
    let second_scalar_offset = usize::try_from(value_offsets[1] - 40).expect("usize offset");
    mutated[second_scalar_offset + 35] = 2;
    let mutated_records = crate::design::test_support::indexed_record_offsets_for_test(&mutated);
    assert_eq!(
        exact_path_feature_construction(&mutated, &mutated_records, &scope, &[]),
        None
    );
}

#[test]
fn a_standard_two_lane_sweep_reads_its_lanes_between_null_references() {
    use crate::layout::two_lane_sweep_controls as controls;
    let start = 200usize;
    let operation = start + 25;
    let build = |edit: Option<(usize, u8)>| {
        // The records 93 to 96 of the six-lane bytes are no member of the scope.
        let (mut bytes, _) = six_lane_sweep_bytes(&[
            (20, 1),
            (25, 4),
            (29, 1),
            (30, 3),
            (36, 1),
            (25 + controls::ORIENTATION, 2),
            (25 + controls::ORIENTATION + 4, 1),
        ]);
        for (field, record) in [
            (controls::AGAINST_REFERENCE, 92),
            (controls::ALONG_REFERENCE, 91),
        ] {
            bytes[operation + field] = 1;
            bytes[operation + field + 1] = record;
        }
        if let Some((field, value)) = edit {
            bytes[operation + field] = value;
        }
        let mut scope = six_lane_sweep_scope();
        scope
            .try_edit(|draft| {
                draft.reference_members = crate::records::identity::ReferenceRun::unlocated(
                    (1..=9).chain([91, 92]).collect(),
                );
                draft.layout_fixture_references();
                draft.layout_fixture_tail();
            })
            .unwrap();
        let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
        exact_path_feature_construction(&bytes, &records, &scope, &[])
    };
    let Some(DesignPathFeatureConstruction::Sweep(sweep)) = build(None) else {
        panic!("a two-lane Sweep")
    };
    assert_eq!(sweep.operation, DesignExtrudeOperation::NewBody);
    assert_eq!(sweep.record_indexes, vec![91, 92]);
    assert_eq!(
        sweep.orientation.map(|read| (read.value, read.offset)),
        Some((2, u64_from_index(operation + controls::ORIENTATION)))
    );
    for edit in [
        (4, 0),
        (5, 2),
        (controls::AGAINST_REFERENCE + 1, 91),
        (controls::AGAINST_RAIL_NULL, 1),
        (controls::ALONG_REFERENCE, 0),
    ] {
        assert_eq!(build(Some(edit)), None, "{edit:?}");
    }
}

fn settings_loss_message(bytes: &[u8]) -> Option<String> {
    let construction = decoded_loft(bytes).expect("Loft construction");
    three_flag_loft_settings_loss(bytes, &loft_scope(), &construction).map(|loss| {
        assert_eq!(
            loss.code,
            crate::loss::F3dLossCode::FeatureLoftSettingsAssumed.kind()
        );
        loss.message
    })
}

#[test]
fn three_flag_compact_loft_reports_assumed_settings() {
    let mut bytes = loft_prefix(24, false, true);
    assert_loft_operation(&bytes, 24);
    assert_eq!(
        settings_loss_message(&bytes).as_deref(),
        Some("Loft scope generated:loft#20 stores the three-flag compact prefix with flag bytes 01 01 00 at prefix offset 21; the Loft settings these flags select are unresolved (DR-294), and a Loft projected from the scope uses closed false, ruled false, and linearize false.")
    );
    bytes[23] = 1;
    assert_loft_operation(&bytes, 24);
    assert_eq!(
        settings_loss_message(&bytes).as_deref(),
        Some("Loft scope generated:loft#20 stores the three-flag compact prefix with flag bytes 01 01 01 at prefix offset 21; the Loft settings these flags select are unresolved (DR-294), and a Loft projected from the scope uses closed false, ruled false, and linearize false.")
    );
}

#[test]
fn three_flag_standard_loft_reports_assumed_settings() {
    let mut bytes = loft_prefix(28, true, true);
    bytes[25..28].copy_from_slice(&[1, 0, 1]);
    assert_loft_operation(&bytes, 28);
    assert_eq!(
        settings_loss_message(&bytes).as_deref(),
        Some("Loft scope generated:loft#20 stores the three-flag standard prefix with flag bytes 01 00 01 at prefix offset 25; the Loft settings these flags select are unresolved (DR-294), and a Loft projected from the scope uses closed false, ruled false, and linearize false.")
    );
}

#[test]
fn four_flag_loft_forms_have_no_settings_loss() {
    assert_eq!(settings_loss_message(&loft_prefix(25, false, false)), None);
    assert_eq!(settings_loss_message(&loft_prefix(29, true, false)), None);
}

/// A six-lane Sweep scope at offset 200 with its six fixed scalar records, and
/// the scalar value offsets.
fn six_lane_sweep_bytes(prologue: &[(usize, u8)]) -> (Vec<u8>, Vec<u64>) {
    let sweep_start = 200usize;
    let mut bytes = vec![0; sweep_start];
    indexed_header(&mut bytes, *b"277", 90);
    bytes.resize(sweep_start + 523, 0);
    for (offset, value) in prologue {
        bytes[sweep_start + offset] = *value;
    }
    let mut value_offsets = Vec::new();
    for (ordinal, record_index) in (91u32..97).enumerate() {
        let scalar_start = bytes.len();
        let mut scalar = vec![0; 100];
        scalar[0..4].copy_from_slice(&3u32.to_le_bytes());
        scalar[4..7].copy_from_slice(b"311");
        scalar[7..11].copy_from_slice(&record_index.to_le_bytes());
        scalar[19..24].copy_from_slice(&[1, 1, 0, 0, 0]);
        scalar[24] = 1;
        scalar[25..29].copy_from_slice(&90u32.to_le_bytes());
        scalar[35] = u8::try_from(ordinal).expect("u8 ordinal");
        scalar[40..48].copy_from_slice(&1.0f64.to_le_bytes());
        scalar.extend_from_slice(&3u32.to_le_bytes());
        scalar.extend_from_slice(b"263");
        scalar.extend_from_slice(&record_index.to_le_bytes());
        value_offsets.push(u64_from_index(scalar_start) + 40);
        bytes.extend_from_slice(&scalar);
    }
    (bytes, value_offsets)
}

fn six_lane_sweep_scope() -> DesignParameterScope {
    let mut scope = DesignParameterScope::empty(
        "generated:sweep#90",
        crate::records::feature::scope::DesignFeatureKind::Sweep,
        90,
    );
    scope.class_tag =
        crate::records::references::DesignClassTag::try_from("277".to_owned()).unwrap();
    scope.paired_class_tag =
        crate::records::references::DesignClassTag::try_from("263".to_owned()).unwrap();
    scope
        .try_edit(|draft| {
            draft.byte_offset = 200;
            draft.frame_length = 523;
            draft.reference_count_offset = draft.byte_offset + 250;
            draft.paired_byte_offset = draft.byte_offset + draft.frame_length;
            draft.reference_members = crate::records::identity::ReferenceRun::unlocated(vec![
                1, 2, 3, 4, 5, 6, 7, 91, 92, 93, 94, 95, 96,
            ]);
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
        })
        .unwrap();
    scope
}

fn six_lane_sweep_operation(prologue: &[(usize, u8)]) -> Option<(DesignExtrudeOperation, u64)> {
    let (bytes, value_offsets) = six_lane_sweep_bytes(prologue);
    let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
    match exact_path_feature_construction(&bytes, &records, &six_lane_sweep_scope(), &[])? {
        DesignPathFeatureConstruction::Sweep(sweep) => {
            assert_eq!(sweep.record_indexes, (91..97).collect::<Vec<_>>());
            assert_eq!(sweep.value_offsets, value_offsets);
            Some((sweep.operation, sweep.operation_offset))
        }
        _ => None,
    }
}

#[test]
fn six_lane_sweep_reads_the_operation_of_its_prologue_form() {
    assert_eq!(
        six_lane_sweep_operation(&[(20, 1), (25, 2), (29, 1)]),
        Some((DesignExtrudeOperation::Cut, 225))
    );
    assert_eq!(
        six_lane_sweep_operation(&[(21, 2), (25, 1), (26, 3)]),
        Some((DesignExtrudeOperation::Cut, 221))
    );
    assert_eq!(
        six_lane_sweep_operation(&[(21, 1), (25, 1), (26, 3)]),
        Some((DesignExtrudeOperation::Join, 221))
    );
    assert_eq!(six_lane_sweep_operation(&[(21, 5), (25, 1)]), None);
    assert_eq!(
        six_lane_sweep_operation(&[(21, 1)]),
        Some((DesignExtrudeOperation::Join, 221))
    );
    assert_eq!(six_lane_sweep_operation(&[(21, 5)]), None);
    assert_eq!(
        six_lane_sweep_operation(&[(15, 1), (21, 2), (25, 1)]),
        Some((DesignExtrudeOperation::Join, 225))
    );
}

const TYPED_REVOLVE_STREAM: &str = "f3d:synthetic.f3d@Design1/BulkStream.dat";
const TYPED_REVOLVE_MEMBERS: [u32; 6] = [31, 40, 44, 53, 57, 60];
const TYPED_REVOLVE_ANGLE_OWNER: u32 = 57;
const TYPED_REVOLVE_OWNER_OFFSET: u64 = 4096;

fn typed_revolve_scope(frame_length: u64, members: Vec<u32>) -> DesignParameterScope {
    let mut scope = DesignParameterScope::empty(
        &format!("{TYPED_REVOLVE_STREAM}:design-parameter-scope#0"),
        crate::records::feature::scope::DesignFeatureKind::Revolve,
        30,
    );
    scope
        .try_edit(|draft| {
            draft.reference_members = crate::records::identity::ReferenceRun::unlocated(members);
            draft.layout_fixture_references();
            draft.paired_byte_offset = frame_length;
            draft.frame_length = frame_length;
            draft.layout_fixture_tail();
        })
        .unwrap();
    scope
}

fn typed_revolve_owner(
    record_index: u32,
    local_ordinal: u32,
    angle: f64,
) -> crate::records::parameters::DesignParameterOwner {
    crate::records::parameters::DesignParameterOwner::try_from(
        crate::records::parameters::DesignParameterOwnerWire {
            id: format!(
                "{TYPED_REVOLVE_STREAM}:design-parameter-owner#{TYPED_REVOLVE_OWNER_OFFSET}"
            ),
            byte_offset: TYPED_REVOLVE_OWNER_OFFSET,
            frame_length: 104,
            class_tag: "378".to_owned().try_into().unwrap(),
            record_index,
            scope_record_index: 30,
            local_ordinal,
            evaluated_value: angle,
            evaluated_value_offset: TYPED_REVOLVE_OWNER_OFFSET + 40,
            parameter_record_index: record_index + 1,
            owned_ordinal: local_ordinal,
            variant: Some(0),
            companion_record_index: record_index + 2,
        },
    )
    .unwrap()
}

/// The typed-reference prologue: the unmarked u32-one fields with the
/// angle-owner reference at offset 34 in the 51-byte typed spelling.
fn typed_revolve_bytes(operation: u32, extent_kind: u32, typed: bool) -> Vec<u8> {
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"334", 30);
    bytes.extend_from_slice(&[0; 10]);
    bytes.extend_from_slice(&operation.to_le_bytes());
    bytes.extend_from_slice(&extent_kind.to_le_bytes());
    bytes.push(0);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    push_reference(&mut bytes, u64::from(TYPED_REVOLVE_ANGLE_OWNER), typed);
    bytes.resize(920, 0);
    bytes
}

fn typed_revolve(
    bytes: &[u8],
    frame_length: u64,
    members: Vec<u32>,
    owners: &[crate::records::parameters::DesignParameterOwner],
) -> Option<crate::records::feature::path_features::DesignRevolveConstruction> {
    match exact_path_feature_construction(
        bytes,
        &crate::design::test_support::indexed_record_offsets_for_test(bytes),
        &typed_revolve_scope(frame_length, members),
        owners,
    ) {
        Some(DesignPathFeatureConstruction::Revolve(construction)) => Some(construction),
        None => None,
        other => panic!("Revolve construction: {other:?}"),
    }
}

#[test]
fn typed_reference_revolve_reads_operation_and_angle_owner() {
    let owners = [typed_revolve_owner(
        TYPED_REVOLVE_ANGLE_OWNER,
        0,
        std::f64::consts::TAU,
    )];
    let bytes = typed_revolve_bytes(4, 2, true);
    let construction = typed_revolve(&bytes, 914, TYPED_REVOLVE_MEMBERS.to_vec(), &owners)
        .expect("typed-reference Revolve");
    assert_eq!(construction.operation, DesignExtrudeOperation::NewBody);
    assert_eq!(construction.operation_offset, 21);
    assert_eq!(construction.angle_record_index, TYPED_REVOLVE_ANGLE_OWNER);
    assert_eq!(construction.angle_offset, TYPED_REVOLVE_OWNER_OFFSET + 40);
    assert_eq!(
        construction.travel,
        crate::records::feature::path_features::DesignRevolveTravel::Angle(
            cadmpeg_ir::scalar::PositiveAngle::FULL_TURN
        )
    );
    assert!(!construction.reversed);
    let joined = typed_revolve_bytes(1, 2, true);
    assert_eq!(
        typed_revolve(&joined, 914, TYPED_REVOLVE_MEMBERS.to_vec(), &owners)
            .map(|construction| construction.operation),
        Some(DesignExtrudeOperation::Join)
    );
}

#[test]
fn typed_reference_revolve_rejects_other_frames() {
    let owners = [typed_revolve_owner(TYPED_REVOLVE_ANGLE_OWNER, 0, 1.5)];
    let members = TYPED_REVOLVE_MEMBERS.to_vec();
    let bytes = typed_revolve_bytes(4, 2, true);
    assert!(typed_revolve(&bytes, 914, members.clone(), &owners).is_some());
    // Another frame length is another form.
    assert!(typed_revolve(&bytes, 913, members.clone(), &owners).is_none());
    // The ordered table must hold six references.
    assert!(typed_revolve(&bytes, 914, members[..5].to_vec(), &owners).is_none());
    // Extent kind `1` ends at targets, not at an angle.
    assert!(typed_revolve(
        &typed_revolve_bytes(4, 1, true),
        914,
        members.clone(),
        &owners
    )
    .is_none());
    // The result operation is `1` through `4`.
    assert!(typed_revolve(
        &typed_revolve_bytes(0, 2, true),
        914,
        members.clone(),
        &owners
    )
    .is_none());
    // The angle reference has the typed spelling.
    assert!(typed_revolve(
        &typed_revolve_bytes(4, 2, false),
        914,
        members.clone(),
        &owners
    )
    .is_none());
    // The angle owner is a member of the ordered table at local ordinal zero.
    let mut foreign = members.clone();
    foreign[4] = 58;
    assert!(typed_revolve(&bytes, 914, foreign, &owners).is_none());
    let opposite = [typed_revolve_owner(TYPED_REVOLVE_ANGLE_OWNER, 1, 1.5)];
    assert!(typed_revolve(&bytes, 914, members.clone(), &opposite).is_none());
    let negative = [typed_revolve_owner(TYPED_REVOLVE_ANGLE_OWNER, 0, -1.5)];
    assert!(typed_revolve(&bytes, 914, members, &negative).is_none());
}

fn six_lane_sweep_orientation(
    prologue: &[(usize, u8)],
) -> Option<crate::records::feature::path_features::DesignSweepOrientation> {
    let (bytes, _) = six_lane_sweep_bytes(prologue);
    let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
    match exact_path_feature_construction(&bytes, &records, &six_lane_sweep_scope(), &[])? {
        DesignPathFeatureConstruction::Sweep(sweep) => sweep.orientation,
        _ => panic!("expected a sweep construction"),
    }
}

#[test]
fn six_lane_sweep_reads_its_section_orientation_after_the_operation() {
    use crate::records::feature::path_features::DesignSweepOrientationKind;
    let standard = |value| vec![(20, 1), (25, 1), (29, 1), (153, value), (157, 1)];
    let compact = |value| vec![(21, 1), (25, 1), (26, 3), (149, value), (153, 1)];
    for (value, kind) in [
        (1, DesignSweepOrientationKind::Parallel),
        (2, DesignSweepOrientationKind::Perpendicular),
    ] {
        let found = six_lane_sweep_orientation(&standard(value)).expect("standard orientation");
        assert_eq!(found.value, u32::from(value));
        assert_eq!(found.offset, 353);
        assert_eq!(found.kind(), Some(kind));
        let found = six_lane_sweep_orientation(&compact(value)).expect("compact orientation");
        assert_eq!(found.offset, 349);
        assert_eq!(found.kind(), Some(kind));
    }
    // An unknown orientation value stays unread.
    assert_eq!(six_lane_sweep_orientation(&standard(0)), None);
    // Orientations 3 and 4 belong to a Sweep with a guide rail.
    assert_eq!(six_lane_sweep_orientation(&standard(3)), None);
    assert_eq!(six_lane_sweep_orientation(&standard(4)), None);
    // The word that follows the orientation must be one.
    let mut prologue = standard(2);
    prologue.pop();
    assert_eq!(six_lane_sweep_orientation(&prologue), None);
    // The word must follow the end of a marked reference.
    let mut prologue = standard(2);
    prologue.push((152, 1));
    assert_eq!(six_lane_sweep_orientation(&prologue), None);
}

#[test]
fn to_object_revolve_retains_non_final_inline_scope_reference() {
    use crate::layout::marked_to_object_revolve_prologue as layout;

    let members = vec![31, 40, 44, 53, 57, 60, 65, 70];
    let scope = typed_revolve_scope(397, members);
    let owners = [typed_revolve_owner(TYPED_REVOLVE_ANGLE_OWNER, 0, 0.0)];
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"334", 30);
    bytes.resize(layout::OWNER_REFERENCE, 0);
    bytes[layout::MARKER] = 1;
    bytes[layout::OPERATION..layout::OPERATION + 4].copy_from_slice(&4u32.to_le_bytes());
    bytes[layout::EXTENT_KIND..layout::EXTENT_KIND + 4].copy_from_slice(&1u32.to_le_bytes());
    bytes[layout::SOLID] = 1;
    push_reference(&mut bytes, u64::from(TYPED_REVOLVE_ANGLE_OWNER), false);
    push_reference(&mut bytes, 44, false);
    bytes.push(0);
    let reference_at = bytes.len();
    push_reference(&mut bytes, 60, false);
    push_reference(&mut bytes, 65, false);
    let construction = super::to_object_revolve_construction(&bytes, &scope, &owners, 0)
        .expect("to-object Revolve with an ordered scope reference");
    let crate::records::feature::path_features::DesignRevolveTravel::ToTargets(targets) =
        construction.travel
    else {
        panic!("to-object travel");
    };
    assert_eq!(targets.side_one.value, 65);
    assert!(targets.side_two.is_none());
    assert_eq!(construction.operation, DesignExtrudeOperation::NewBody);
    assert_eq!(
        super::referenced_revolve_reference_loss(&bytes, &scope, &construction)
            .unwrap()
            .code,
        crate::loss::F3dLossCode::FeatureRevolveLayoutAssumed.kind()
    );
    bytes[reference_at + 1..reference_at + 5].copy_from_slice(&99u32.to_le_bytes());
    assert!(super::to_object_revolve_construction(&bytes, &scope, &owners, 0).is_none());
}

/// The bytes that a guide-rail Sweep sets from its operation at `operation`:
/// the solid flag prefix, the two scaling bytes, the rail reference and the
/// orientation.
fn rail_sweep(operation: usize, scaling: [u8; 2], orientation: u8) -> Vec<(usize, u8)> {
    let prologue = if operation == 25 { (20, 1) } else { (21, 1) };
    let mut bytes = vec![
        prologue,
        (operation, 1),
        (operation + 4, 1),
        (operation + 5, 3),
    ];
    bytes.extend([
        (operation + 12, scaling[0]),
        (operation + 13, scaling[1]),
        (operation + 94, 1),
        (operation + 95, 7),
        (operation + 138, orientation),
        (operation + 142, 1),
    ]);
    bytes
}

fn rail_sweep_construction(
    prologue: &[(usize, u8)],
) -> crate::records::feature::path_features::DesignSweepConstruction {
    let (bytes, _) = six_lane_sweep_bytes(prologue);
    let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
    match exact_path_feature_construction(&bytes, &records, &six_lane_sweep_scope(), &[]) {
        Some(DesignPathFeatureConstruction::Sweep(sweep)) => sweep,
        other => panic!("expected a sweep construction: {other:?}"),
    }
}

#[test]
fn a_guide_rail_sweep_reads_its_orientation_and_profile_scaling() {
    use crate::records::feature::path_features::{
        DesignSweepOrientationKind as Kind, DesignSweepProfileScaling as Scaling,
    };
    for operation in [21, 25] {
        for (value, kind) in [(3, Kind::RailToPathEnd), (4, Kind::RailFullExtent)] {
            for (scaling, expected) in [
                ([1, 1], Some(Scaling::Scale)),
                ([1, 0], Some(Scaling::Stretch)),
                ([0, 0], Some(Scaling::None)),
                ([0, 1], None),
                ([2, 1], None),
            ] {
                let sweep = rail_sweep_construction(&rail_sweep(operation, scaling, value));
                let orientation = sweep.orientation.expect("the orientation");
                assert_eq!(orientation.kind(), Some(kind));
                assert_eq!(orientation.offset, u64_from_index(200 + operation + 138));
                assert_eq!(sweep.profile_scaling, expected);
            }
        }
        // Orientations 1 and 2 belong to a Sweep without a guide rail.
        for value in [1, 2, 5] {
            let sweep = rail_sweep_construction(&rail_sweep(operation, [1, 1], value));
            assert_eq!(sweep.orientation, None);
        }
        // Without the lead flag the scope body has another form.
        let mut prologue = rail_sweep(operation, [1, 1], 3);
        prologue.push((operation + 5, 0));
        let sweep = rail_sweep_construction(&prologue);
        assert_eq!((sweep.orientation, sweep.profile_scaling), (None, None));
    }
}
