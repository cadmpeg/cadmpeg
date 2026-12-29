// SPDX-License-Identifier: Apache-2.0
//! Indexed records whose primary headers the decoder retains.

use cadmpeg_f3d_native::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayload,
};

#[test]
fn split_face_collector_retains_metadata_selected_carrier_header_for_native_admission() {
    use cadmpeg_f3d_native::records::identity::{Located, ReferenceRun};
    use std::io::{Cursor, Write};
    let bulk_name = "FusionAssetName[Active]/Design1/BulkStream.dat";
    let meta_name = "FusionAssetName[Active]/Design1/MetaStream.dat";
    let stream = cadmpeg_f3d_native::ids::native_scope(bulk_name);
    let mut scope = DesignParameterScope::try_empty(
        &format!("{stream}:design-parameter-scope#1"),
        DesignFeatureKind::SplitFace,
        1,
    )
    .unwrap();
    scope.try_edit(|draft| {
        draft.byte_offset = 1000;
        draft.frame_length = 408;
        draft.reference_count_offset = 1120;
        draft.reference_members = ReferenceRun::located(vec![Located { value: 9, offset: 1125 }]);
        draft.kind_offset = 1143;
        draft.feature_ordinal_offset = 1330;
        draft.paired_byte_offset = 1408;
        let DesignScopePayload::SplitFace(slot) = &mut draft.payload else { panic!("SplitFace") };
        *slot = Some(serde_json::from_str(r#"{"method_offset":1032,"control":{"family":0,"projection":1,"extension":0},"direction_reference":{"kind":"local","target":{"value":55,"offset":1022},"inline_type_guid":null},"carrier_frame":{"primary_offset":120,"secondary_offset":228,"end_offset":239,"version":1},"direction":{"value":[2.4,0.0,0.0],"offset":169},"inputs_complete":false}"#).unwrap());
    }).unwrap();
    let mut bulk = vec![0_u8; 1419];
    for (at, index) in [
        (10, 55),
        (120, 55),
        (228, 55),
        (239, 56),
        (800, 9),
        (1000, 1),
    ] {
        let mut header = Vec::new();
        let tag = if index == 55 { *b"256" } else { *b"257" };
        crate::test_support::indexed_header(&mut header, tag, index);
        bulk[at..at + header.len()].copy_from_slice(&header);
    }
    let meta = crate::test_support::split_face::metadata(
        &[
            (
                cadmpeg_f3d_native::records::feature::work_geometry::POINT_DIRECTION_TYPE_GUID,
                1,
                &[55],
            ),
            ("00000000-0000-0000-0000-000000000002", 1, &[1, 9, 56]),
        ],
        &[(55, 120), (56, 239), (9, 800), (1, 1000)],
        &[(55, 228)],
    );
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let stored = cadmpeg_container::member_options(zip::CompressionMethod::Stored);
    crate::test_support::manifest_fixture::write_synthetic_manifests(&mut zip, stored);
    zip.start_file(meta_name, stored).unwrap();
    zip.write_all(&meta).unwrap();
    zip.start_file(bulk_name, stored).unwrap();
    zip.write_all(&bulk).unwrap();
    let archive = zip.finish().unwrap().into_inner();
    crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        let mut indices =
            super::super::design_intent::scope_related_indices(std::slice::from_ref(&scope));
        assert!(indices.contains(&(stream.clone(), 55)));
        indices.extend([(stream.clone(), 1), (stream.clone(), 56)]);
        let mut headers = Vec::new();
        super::super::prereqs::append_related_record_headers(scan, &mut headers, &indices).unwrap();
        assert_eq!(
            headers
                .iter()
                .find(|header| header.record_index == 55)
                .unwrap()
                .byte_offset,
            120
        );
        let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
        {
            let mut native = crate::test_support::native_fixture::f3d_native_mut(&mut ir);
            native.design_types = crate::design::decode::meta::decode_types(scan).unwrap();
            native.design_record_headers = headers;
            native.design_parameter_scopes.push(scope.clone());
        }
        let findings = crate::test_support::with_decode_context(|ctx| {
            crate::validate::validate_native(ctx, &ir).unwrap()
        });
        assert!(!findings.iter().any(|finding| finding
            .message
            .starts_with("Fusion Design parameter scope has an invalid paired frame")));
    });
}

/// A legacy owner stores scope `0` as a sentinel; the owner's related records
/// are its parameter and companion, and an ordinary owner adds its scope.
#[test]
fn owner_related_records_skip_the_zero_scope_sentinel() {
    let owner = |record_index: u32, scope_record_index: u32, frame_length: u64| {
        cadmpeg_f3d_native::records::parameters::DesignParameterOwner::try_from(
            cadmpeg_f3d_native::records::parameters::DesignParameterOwnerWire {
                id: format!("f3d:Design/BulkStream.dat:design-parameter-owner#{record_index}"),
                byte_offset: u64::from(record_index) * 200,
                frame_length,
                class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
                    "385".to_owned(),
                )
                .unwrap(),
                record_index,
                scope_record_index,
                local_ordinal: 0,
                evaluated_value: cadmpeg_ir::scalar::FiniteReal::new(0.06).unwrap(),
                evaluated_value_offset: u64::from(record_index) * 200 + 40,
                parameter_record_index: record_index + 1,
                owned_ordinal: 0,
                variant: None,
                companion_record_index: record_index + 2,
            },
        )
        .unwrap()
    };
    let indices = super::super::design_intent::owner_related_indices(&[
        owner(251, 0, 68),
        owner(300, 207, 103),
    ]);
    let stream = "f3d:Design/BulkStream.dat".to_owned();
    assert_eq!(
        indices,
        [
            (stream.clone(), 252),
            (stream.clone(), 253),
            (stream.clone(), 207),
            (stream.clone(), 301),
            (stream, 302)
        ]
    );
}
