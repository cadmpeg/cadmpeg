// SPDX-License-Identifier: Apache-2.0
use super::exact_path_feature_construction;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::feature::path_features::DesignPathFeatureConstruction;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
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
                solid_flag: None,
            }
        )
    );
}
