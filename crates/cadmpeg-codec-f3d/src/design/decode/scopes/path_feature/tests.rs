// SPDX-License-Identifier: Apache-2.0

use super::exact_path_feature_construction;
use crate::test_support::indexed_header;
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::feature::path_features::DesignPathFeatureConstruction;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;

mod stored_flags;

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
    let mut scope = DesignParameterScope::try_empty(
        "f3d:FusionAssetName[Active]/Design1/BulkStream.dat:design-parameter-scope#97558",
        cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Sweep,
        97558,
    )
    .unwrap();
    scope.class_tag =
        cadmpeg_f3d_native::records::references::DesignClassTag::try_from("372".to_owned())
            .unwrap();
    scope.paired_class_tag =
        cadmpeg_f3d_native::records::references::DesignClassTag::try_from("260".to_owned())
            .unwrap();
    scope
        .try_edit(|draft| {
            draft.byte_offset = 1_148_744;
            draft.frame_length = 433;
            draft.reference_count_offset = draft.byte_offset + 9;
            draft.paired_byte_offset = draft.byte_offset + draft.frame_length;
            draft.reference_members =
                cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(vec![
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
            cadmpeg_f3d_native::records::feature::path_features::DesignSweepConstruction {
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
                    cadmpeg_f3d_native::records::feature::path_features::DesignSweepOrientation {
                        value: 2,
                        offset: 1_148_853,
                    }
                ),
                chain_selection: None,
                solid_flag: None,
            }
        )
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
                draft.reference_members =
                    cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(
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
        (4, 2),
        (5, 2),
        (controls::AGAINST_REFERENCE + 1, 91),
        (controls::AGAINST_RAIL_NULL, 1),
        (controls::ALONG_REFERENCE, 0),
    ] {
        assert_eq!(build(Some(edit)), None, "{edit:?}");
    }
}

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
    let mut scope = DesignParameterScope::try_empty(
        "generated:sweep#90",
        cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Sweep,
        90,
    )
    .unwrap();
    scope.class_tag =
        cadmpeg_f3d_native::records::references::DesignClassTag::try_from("277".to_owned())
            .unwrap();
    scope.paired_class_tag =
        cadmpeg_f3d_native::records::references::DesignClassTag::try_from("263".to_owned())
            .unwrap();
    scope
        .try_edit(|draft| {
            draft.byte_offset = 200;
            draft.frame_length = 523;
            draft.reference_count_offset = draft.byte_offset + 250;
            draft.paired_byte_offset = draft.byte_offset + draft.frame_length;
            draft.reference_members =
                cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(vec![
                    1, 2, 3, 4, 5, 6, 7, 91, 92, 93, 94, 95, 96,
                ]);
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
        })
        .unwrap();
    scope
}
