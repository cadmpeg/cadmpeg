// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::serde_erase::json;

#[test]
fn work_plane_binds_explicit_unmarked_and_identity_placements() {
    use crate::records::feature::scope::DesignParameterScope;
    use crate::test_support::work_plane::{placements, scope};
    for placement in placements()
        .into_iter()
        .chain(crate::test_support::placement_construction::modern_placements())
    {
        let mut scope = scope(&placement);
        let expected = placement.fields.matrix.as_ref().map_or(
            crate::records::sketch_placement::SketchPlacementMatrix::IDENTITY,
            |matrix| matrix.value,
        );
        let losses = super::bind(std::slice::from_mut(&mut scope), &[placement]);
        assert!(losses.is_empty());
        assert_eq!(scope.work_plane_transform(), Some(expected));
        let wire = json::to_value(&scope).unwrap();
        let restored: DesignParameterScope = json::from_value(wire).unwrap();
        assert_eq!(restored, scope);
    }
}

#[test]
fn work_plane_refuses_missing_foreign_ambiguous_and_overflowing_placements_with_loss() {
    use crate::test_support::work_plane::placements;
    let placement = placements().remove(0);
    let mut foreign = placement.clone();
    foreign.id = "f3d:Other/BulkStream.dat:placement#13".into();
    let mut overflow = placement.clone();
    let matrix = overflow.fields.matrix.as_mut().unwrap();
    let mut rows = matrix.value.rows();
    rows[0][3] = f64::MAX;
    matrix.value = rows.try_into().unwrap();
    let mut second = placement.clone();
    second.record_index = placement.record_index + 1;
    second.id = format!(
        "{}:design-placement-construction#{}",
        crate::ids::native_stream(&placement.id).unwrap(),
        second.record_index
    );
    let both = [placement.record_index, second.record_index];
    for (candidates, references) in [
        (vec![], &both[..1]),
        (vec![foreign], &both[..1]),
        (vec![placement.clone(), second], &both[..]),
        (vec![overflow], &both[..1]),
    ] {
        let mut scope = crate::test_support::work_plane::scope_referencing(references);
        let losses = super::bind(std::slice::from_mut(&mut scope), &candidates);
        assert!(scope.work_plane_frame().is_none());
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code,
            crate::loss::F3dLossCode::WorkPlaneFrameUnbound
                .note("")
                .code
        );
    }
}

#[test]
fn work_plane_refuses_nonzero_axis_states_and_direction_controls() {
    use crate::test_support::work_plane::{placements, scope};
    let placement = placements().remove(0);
    for slot in 0..3 {
        let mut candidate = placement.clone();
        match slot {
            0 => candidate.fields.z_flip.value = 1,
            1 => candidate.fields.axis_flipped.as_mut().unwrap().value = 1,
            2 => candidate.fields.use_u_direction.as_mut().unwrap().value = 2,
            _ => panic!("unexpected branch"),
        }
        let mut scope = scope(&placement);
        let losses = super::bind(std::slice::from_mut(&mut scope), &[candidate]);
        assert!(scope.work_plane_frame().is_none());
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code,
            crate::loss::F3dLossCode::WorkPlaneFrameUnbound
                .note("")
                .code
        );
    }
}

#[test]
fn work_plane_modern_frames_refuse_unchecked_periodic_and_direction_modes_with_loss() {
    use crate::test_support::placement_construction::modern_placements;
    for placement in modern_placements()
        .into_iter()
        .filter(|p| p.type_version == 16)
    {
        for slot in 0..4 {
            let mut candidate = placement.clone();
            match slot {
                0 => candidate.fields.periodic_face_mode.as_mut().unwrap().value = 1,
                1 => candidate.fields.use_u_direction.as_mut().unwrap().value = 2,
                2 => candidate.fields.z_flip.value = 1,
                3 => candidate.fields.axis_flipped.as_mut().unwrap().value = 1,
                _ => panic!("unexpected branch"),
            }
            let mut scope = crate::test_support::work_plane::scope(&candidate);
            let losses = super::bind(std::slice::from_mut(&mut scope), &[candidate]);
            assert!(scope.work_plane_frame().is_none());
            assert_eq!(losses.len(), 1);
            assert_eq!(
                losses[0].code,
                crate::loss::F3dLossCode::WorkPlaneFrameUnbound
                    .note("")
                    .code
            );
        }
    }
}

#[test]
fn work_plane_modern_join_uses_member_identity_independent_of_table_position_and_count() {
    for placement in crate::test_support::placement_construction::modern_placements() {
        for members in [
            [71, placement.record_index, 73].as_slice(),
            [71, 72, 73, placement.record_index].as_slice(),
        ] {
            let mut scope = crate::test_support::work_plane::scope_referencing(members);
            let losses = super::bind(
                std::slice::from_mut(&mut scope),
                std::slice::from_ref(&placement),
            );
            assert!(losses.is_empty());
            assert!(scope.work_plane_frame().is_some());
            assert!(scope.work_plane_construction().is_none());
            assert!(scope.work_plane_reference().is_none());
        }
    }
}

#[test]
fn work_plane_frames_check_direction_values() {
    let legacy = crate::test_support::work_plane::placements().remove(0);
    assert_eq!(legacy.type_version, 14);
    let mut version_12 = legacy.clone();
    version_12.type_version = 12;
    for placement in [legacy, version_12]
        .into_iter()
        .chain(crate::test_support::placement_construction::modern_placements())
    {
        for direction in [0, 1] {
            let mut candidate = placement.clone();
            candidate.fields.use_u_direction.as_mut().unwrap().value = direction;
            let mut scope = crate::test_support::work_plane::scope(&candidate);
            assert!(super::bind(std::slice::from_mut(&mut scope), &[candidate]).is_empty());
            assert_eq!(
                scope.work_plane_transform(),
                Some(placement.fields.matrix.as_ref().map_or(
                    crate::records::sketch_placement::SketchPlacementMatrix::IDENTITY,
                    |matrix| matrix.value,
                ))
            );
        }
        let mut candidate = placement.clone();
        candidate.fields.use_u_direction.as_mut().unwrap().value = 2;
        let mut scope = crate::test_support::work_plane::scope(&candidate);
        let losses = super::bind(std::slice::from_mut(&mut scope), &[candidate]);
        assert!(scope.work_plane_frame().is_none());
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code,
            crate::loss::F3dLossCode::WorkPlaneFrameUnbound
                .note("")
                .code
        );
    }
}

#[test]
fn work_plane_binds_stored_matrix_with_nonzero_inferred_axis_bytes_and_reports_assumption() {
    use crate::test_support::work_plane::{placements, scope};
    for placement in placements()
        .into_iter()
        .chain(crate::test_support::placement_construction::modern_placements())
    {
        let expected = placement.fields.matrix.as_ref().map_or(
            crate::records::sketch_placement::SketchPlacementMatrix::IDENTITY,
            |matrix| matrix.value,
        );
        for (inferred_x_axis, inferred_z_axis) in [(1, 0), (0, 1), (155, 220)] {
            let mut candidate = placement.clone();
            candidate.fields.inferred_x_axis.value = inferred_x_axis;
            candidate.fields.inferred_z_axis.value = inferred_z_axis;
            let mut scope = scope(&candidate);
            let losses = super::bind(std::slice::from_mut(&mut scope), &[candidate]);
            assert_eq!(scope.work_plane_transform(), Some(expected));
            assert_eq!(losses.len(), 1);
            assert_eq!(
                losses[0].code,
                crate::loss::F3dLossCode::WorkPlaneInferredAxisAssumed
                    .note("")
                    .code
            );
        }
    }
}

#[test]
fn work_plane_binds_version_seven_and_ten_grammar_frames() {
    use crate::test_support::placement_construction::{grammar_placement, GRAMMAR_FRAME_ROWS};
    for (version, use_u_direction) in [(7, 0), (10, 0), (10, 1)] {
        let placement = grammar_placement(version, use_u_direction);
        let mut scope =
            crate::test_support::work_plane::scope_referencing(&[38, 39, placement.record_index]);
        assert!(super::bind(std::slice::from_mut(&mut scope), &[placement]).is_empty());
        let transform = scope.work_plane_transform().unwrap();
        assert_eq!(transform.rows(), GRAMMAR_FRAME_ROWS);
        let frame = crate::design::datum::Frame::from(transform)
            .plane()
            .unwrap();
        assert_eq!(
            frame.origin.get(),
            cadmpeg_ir::math::Point3::new(-35.0, 2.5, 0.0)
        );
        assert_eq!(
            *frame.normal.as_raw(),
            cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0)
        );
        assert_eq!(
            *frame.x_axis.as_raw(),
            cadmpeg_ir::math::Vector3::new(0.0, 1.0, 0.0)
        );
    }
}

#[test]
fn class_pair_frame_with_nonzero_inferred_axis_bytes_keeps_matrix_and_reports_assumption() {
    use crate::records::sketch_placement::SketchPlacementMatrix;
    use crate::test_support::work_plane::{placements, scope, scope_referencing};
    let transform = SketchPlacementMatrix::try_from([
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 2.5],
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ])
    .unwrap();
    let mut class_pair = scope_referencing(&[73]);
    class_pair.with_work_plane_transform(transform);
    let inferred_axes =
        std::collections::HashMap::from([(class_pair.id.clone(), (0, [0x4d, 0x90]))]);
    let losses = super::class_pair_inferred_axis_losses(
        std::slice::from_ref(&class_pair),
        &[],
        &inferred_axes,
    );
    assert_eq!(class_pair.work_plane_transform(), Some(transform));
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::F3dLossCode::WorkPlaneInferredAxisAssumed
            .note("")
            .code
    );
    assert!(losses[0]
        .message
        .contains("isInferredXAxis byte is 77 and isInferredZAxis byte is 144"));

    let replaced = std::collections::HashMap::from([(class_pair.id.clone(), (49, [1, 1]))]);
    assert!(super::class_pair_inferred_axis_losses(
        std::slice::from_ref(&class_pair),
        &[],
        &replaced
    )
    .is_empty());

    let placement = placements().remove(0);
    let mut registered = scope(&placement);
    registered.with_work_plane_transform(transform);
    let registered_axes = std::collections::HashMap::from([(registered.id.clone(), (0, [1, 1]))]);
    assert!(super::class_pair_inferred_axis_losses(
        std::slice::from_ref(&registered),
        &[placement],
        &registered_axes
    )
    .is_empty());
}

fn append_work_plane_frame(
    bulk: &mut Vec<u8>,
    record_start: usize,
    entity_id: u64,
    feature_record_index: u64,
    marker: [u8; 2],
    marked_ref_byte: u8,
    display_name: &str,
) {
    if bulk.len() < record_start + 130 {
        bulk.resize(record_start + 130, 0);
    }
    let entity_id_str = format!("0_{entity_id}");
    bulk.extend_from_slice(&u32::try_from(entity_id_str.len()).unwrap().to_le_bytes());
    for unit in entity_id_str.encode_utf16() {
        bulk.extend_from_slice(&unit.to_le_bytes());
    }
    crate::test_support::push_reference_u64(bulk, 12);
    bulk.extend_from_slice(&1u32.to_le_bytes());
    bulk.extend_from_slice(&[0u8; 5]);
    bulk.push(marked_ref_byte);
    bulk.extend_from_slice(&feature_record_index.to_le_bytes());
    bulk.extend_from_slice(&[0, 0]);
    bulk.extend_from_slice(&marker);
    bulk.extend_from_slice(&u32::try_from(display_name.len()).unwrap().to_le_bytes());
    for unit in display_name.encode_utf16() {
        bulk.extend_from_slice(&unit.to_le_bytes());
    }
}

fn feature_names(
    scan: &crate::container::ContainerScan,
) -> std::collections::BTreeMap<(String, u32), super::WorkPlaneFeatureName> {
    super::feature_names(&super::decode_constructed_plane_entities(scan).unwrap())
}

type WorkPlaneTestSpec<'a> = (&'a str, u64, u64, [u8; 2], u8, &'a str);

/// The property block written at offset 20 and the offset of the entity ID.
type PlaneEntityForm = (&'static [u8], usize);

const WITHOUT_PROPERTIES: PlaneEntityForm = (&[0], 130);
const EMPTY_PROPERTIES: PlaneEntityForm = (&[1, 0, 0, 0, 0], 134);
const ENTITY_GENESIS: PlaneEntityForm = (
    b"\x01\x01\x00\x00\x00\x0d\x00\x00\x00EntityGenesis\x17\x00\x00\x00IntrinsicMetaTypeuint64\x00\x00\x00\x00\x00\x00\x00\x00",
    186,
);

fn build_work_plane_test_archive(
    planes: &[WorkPlaneTestSpec<'_>],
    form: PlaneEntityForm,
) -> Vec<u8> {
    use crate::test_support::lp_ascii;
    use crate::test_support::manifest_fixture::write_synthetic_manifests;
    use crate::test_support::streams_fixture::design_metastream_with_records;
    use cadmpeg_core::decode::u64_from_index;
    use std::io::{Cursor, Write};
    use zip::CompressionMethod;

    let stored = crate::zip_write::file_options(CompressionMethod::Stored);
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    write_synthetic_manifests(&mut zip, stored);

    let mut stream_names = Vec::new();
    for &(stream, _, _, _, _, _) in planes {
        if !stream_names.contains(&stream) {
            stream_names.push(stream);
        }
    }

    for stream in stream_names {
        let stream_planes: Vec<_> = planes.iter().filter(|p| p.0 == stream).copied().collect();

        let mut bulk = Vec::new();
        let mut records = Vec::new();
        let mut entity_ids = Vec::new();

        for &(_, entity_id, feature_rec, marker, marked_byte, name) in &stream_planes {
            let offset = bulk.len();
            lp_ascii(&mut bulk, "256");
            bulk.extend_from_slice(&entity_id.to_le_bytes());
            let (properties, entity_id_at) = form;
            bulk.resize(offset + entity_id_at, 0);
            bulk[offset + 20..offset + 20 + properties.len()].copy_from_slice(properties);
            append_work_plane_frame(
                &mut bulk,
                offset,
                entity_id,
                feature_rec,
                marker,
                marked_byte,
                name,
            );

            records.push((entity_id, u64_from_index(offset)));
            entity_ids.push(entity_id);
        }

        zip.start_file(stream, stored).unwrap();
        zip.write_all(&bulk).unwrap();

        let meta_name = stream.replace("BulkStream.dat", "MetaStream.dat");
        zip.start_file(&meta_name, stored).unwrap();
        let meta_bytes = design_metastream_with_records(
            &[(
                super::WORK_PLANE_FEATURE_NAME_TYPE_GUID,
                super::WORK_PLANE_FEATURE_NAME_BASE_TYPE_GUID,
                super::WORK_PLANE_FEATURE_NAME_VERSION,
                "Geometry",
                &entity_ids,
            )],
            &records,
        );
        zip.write_all(&meta_bytes).unwrap();
    }

    zip.finish().unwrap().into_inner()
}

#[test]
fn work_plane_feature_name_decodes_cleanly() {
    use crate::test_support::zip_fixture::with_scan;

    for form in [WITHOUT_PROPERTIES, EMPTY_PROPERTIES, ENTITY_GENESIS] {
        let archive = build_work_plane_test_archive(
            &[(
                "FusionAssetName[Active]/Design1/BulkStream.dat",
                405,
                407,
                [0, 1],
                1,
                "Body Split",
            )],
            form,
        );

        with_scan(&archive, |scan| {
            let names = feature_names(scan);
            assert_eq!(
                names.get(&(
                    "FusionAssetName[Active]/Design1/BulkStream.dat".to_string(),
                    407
                )),
                Some(&super::WorkPlaneFeatureName::Unique(Some(
                    "Body Split".to_string()
                ))),
                "form {form:?}"
            );
        });
    }
}

#[test]
fn work_plane_feature_name_reads_the_entity_id_after_the_property_block() {
    use crate::test_support::zip_fixture::with_scan;

    let misplaced: [PlaneEntityForm; 4] = [
        (WITHOUT_PROPERTIES.0, 186),
        (EMPTY_PROPERTIES.0, 130),
        (ENTITY_GENESIS.0, 134),
        (&[2], 130),
    ];
    for form in misplaced {
        let archive = build_work_plane_test_archive(
            &[(
                "FusionAssetName[Active]/Design1/BulkStream.dat",
                405,
                407,
                [0, 1],
                1,
                "Body Split",
            )],
            form,
        );

        with_scan(&archive, |scan| {
            let names = feature_names(scan);
            assert!(names.is_empty(), "form {form:?}: {names:?}");
        });
    }
}

/// A version-0 plane entity stores the reference of its scope behind the
/// property block, the upper display corner, an ordinal, and five zero bytes.
#[test]
fn a_plane_entity_without_an_id_references_its_work_plane_scope() {
    let frame = |zero_byte: u8, marked: bool| {
        let mut bytes = vec![0; 135];
        bytes[37] = zero_byte;
        bytes[126] = 3;
        if marked {
            crate::test_support::push_reference_u64(&mut bytes, 407);
        }
        bytes.resize(200, 0);
        bytes
    };
    let scope = |bytes: &[u8], version| super::constructed_plane_scope(bytes, 406, version);
    assert_eq!(scope(&frame(0, true), 0), Some((407, None)));
    assert_eq!(scope(&frame(0, false), 0), None);
    assert_eq!(scope(&frame(1, true), 0), None);
    assert_eq!(scope(&frame(0, true), 1), None);
    assert_eq!(scope(&frame(0, true), 2), None);
    let mut nonzero = frame(0, true);
    nonzero[130] = 1;
    assert_eq!(scope(&nonzero, 0), None);

    let mut empty_block = frame(0, true);
    empty_block.splice(20..21, [1, 0, 0, 0, 0]);
    assert_eq!(scope(&empty_block, 0), Some((407, None)));
    let mut unmarked_block = frame(0, true);
    unmarked_block.splice(20..21, [0; 5]);
    assert_eq!(scope(&unmarked_block, 0), None);
}

/// The entity of a scope is the constructed plane entity directly before it
/// whose reference names it.
#[test]
fn a_work_plane_scope_takes_the_plane_entity_that_references_it() {
    use crate::test_support::origin_types::{other_type_row, plane_entity_row};
    use crate::test_support::zip_fixture::with_scan;
    const STREAM: &str = "FusionAssetName[Active]/Design1/BulkStream.dat";
    const META: &str = "f3d:FusionAssetName[Active]/Design1/MetaStream.dat";
    let entity = |entity_id, scope_record, marked, types: &[_]| {
        let archive = build_work_plane_test_archive(
            &[(STREAM, entity_id, scope_record, [0, 1], marked, "Plane1")],
            EMPTY_PROPERTIES,
        );
        with_scan(&archive, |scan| {
            let mut scope = crate::test_support::work_plane::scope_referencing(&[73]);
            scope.id = format!("f3d:{STREAM}:design-parameter-scope#407");
            scope.record_index = 407;
            scope.with_work_plane_transform(
                [
                    [1.0, 0.0, 0.0, 0.0],
                    [0.0, 1.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0, 0.0],
                    [0.0, 0.0, 0.0, 1.0],
                ]
                .try_into()
                .unwrap(),
            );
            super::bind_constructed_planes(scan, std::slice::from_mut(&mut scope), types);
            scope.work_plane_frame().unwrap().work_plane_entity
        })
    };
    let listed = [plane_entity_row(META, 406)];
    assert_eq!(entity(406, 407, 1, &listed), Some(406));
    assert_eq!(entity(406, 409, 1, &listed), None);
    assert_eq!(entity(406, 407, 0, &listed), None);
    assert_eq!(entity(405, 407, 1, &[plane_entity_row(META, 405)]), None);
    assert_eq!(entity(406, 407, 1, &[other_type_row(META, 406)]), None);
}

#[test]
fn work_plane_feature_name_conflicts_fail_closed_and_emit_loss() {
    use crate::test_support::zip_fixture::with_scan;

    let stream = "FusionAssetName[Active]/Design1/BulkStream.dat";
    let archive = build_work_plane_test_archive(
        &[
            (stream, 405, 407, [0, 1], 1, "Body Split"),
            (stream, 406, 407, [0, 1], 1, "Conflicting Floor"),
        ],
        WITHOUT_PROPERTIES,
    );

    with_scan(&archive, |scan| {
        let mut scope = crate::test_support::work_plane::scope_referencing(&[73]);
        scope.id = format!("f3d:{stream}:design-parameter-scope#407");
        scope.record_index = 407;
        let losses = super::bind_constructed_planes(scan, std::slice::from_mut(&mut scope), &[]);
        assert_eq!(scope.display_name, None);
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code,
            crate::loss::F3dLossCode::WorkPlaneDisplayNameAmbiguous
                .note("")
                .code
        );
    });
}

#[test]
fn work_plane_feature_name_supports_typed_references_and_skips_origin_planes() {
    use crate::test_support::lp_ascii;
    use crate::test_support::manifest_fixture::write_synthetic_manifests;
    use crate::test_support::streams_fixture::design_metastream_with_records;
    use crate::test_support::zip_fixture::with_scan;
    use cadmpeg_core::decode::u64_from_index;
    use std::io::{Cursor, Write};
    use zip::CompressionMethod;

    let stream = "FusionAssetName[Active]/Design1/BulkStream.dat";
    let mut bulk = Vec::new();
    let origin_offset = bulk.len();
    lp_ascii(&mut bulk, "256");
    bulk.extend_from_slice(&42u64.to_le_bytes());
    bulk.resize(origin_offset + 130, 0);
    bulk.extend_from_slice(&0u32.to_le_bytes());
    bulk.extend_from_slice(&[0xff, 0xff, 0xff, 0xff, 0x01]);
    crate::test_support::lp_utf16(&mut bulk, "XY");

    let push_typed_ref = |out: &mut Vec<u8>, target: u64, guid: &str| {
        out.push(1);
        out.extend_from_slice(&target.to_le_bytes());
        lp_ascii(out, guid);
        out.extend_from_slice(&[0, 0]);
    };

    let constructed_offset = bulk.len();
    lp_ascii(&mut bulk, "256");
    bulk.extend_from_slice(&406u64.to_le_bytes());
    bulk.resize(constructed_offset + 130, 0);
    crate::test_support::lp_utf16(&mut bulk, "12_406");
    push_typed_ref(&mut bulk, 12, "A7AEA631-985B-4DD1-8CE2-DE2C14B54081");
    bulk.extend_from_slice(&2u32.to_le_bytes());
    bulk.extend_from_slice(&[0; 5]);
    push_typed_ref(&mut bulk, 407, "D869265F-F339-4751-A066-91D30F81FF08");
    bulk.extend_from_slice(&[0, 1]);
    crate::test_support::lp_utf16(&mut bulk, "Typed Plane");

    let stored = crate::zip_write::file_options(CompressionMethod::Stored);
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    write_synthetic_manifests(&mut zip, stored);
    zip.start_file(stream, stored).unwrap();
    zip.write_all(&bulk).unwrap();
    let meta_name = stream.replace("BulkStream.dat", "MetaStream.dat");
    zip.start_file(&meta_name, stored).unwrap();
    let meta_bytes = design_metastream_with_records(
        &[(
            super::WORK_PLANE_FEATURE_NAME_TYPE_GUID,
            super::WORK_PLANE_FEATURE_NAME_BASE_TYPE_GUID,
            super::WORK_PLANE_FEATURE_NAME_VERSION,
            "Geometry",
            &[42, 406],
        )],
        &[
            (42, u64_from_index(origin_offset)),
            (406, u64_from_index(constructed_offset)),
        ],
    );
    zip.write_all(&meta_bytes).unwrap();
    let archive = zip.finish().unwrap().into_inner();

    with_scan(&archive, |scan| {
        let mut scope = crate::test_support::work_plane::scope_referencing(&[73]);
        scope.id = format!("f3d:{stream}:design-parameter-scope#407");
        scope.record_index = 407;
        let losses = super::bind_constructed_planes(scan, std::slice::from_mut(&mut scope), &[]);
        assert!(losses.is_empty());
        assert_eq!(scope.display_name.as_deref(), Some("Typed Plane"));
    });
}

#[test]
fn work_plane_feature_name_isolated_by_stream() {
    use crate::test_support::zip_fixture::with_scan;

    let archive = build_work_plane_test_archive(
        &[
            (
                "FusionAssetName[Active]/Design1/BulkStream.dat",
                405,
                407,
                [0, 1],
                1,
                "Stream1 Feature",
            ),
            (
                "FusionAssetName[Active]/FusionDesignSegmentType2/BulkStream.dat",
                405,
                407,
                [0, 1],
                1,
                "Stream2 Feature",
            ),
        ],
        WITHOUT_PROPERTIES,
    );

    with_scan(&archive, |scan| {
        let names = feature_names(scan);
        assert_eq!(
            names.get(&(
                "FusionAssetName[Active]/Design1/BulkStream.dat".to_string(),
                407
            )),
            Some(&super::WorkPlaneFeatureName::Unique(Some(
                "Stream1 Feature".to_string()
            )))
        );
        assert_eq!(
            names.get(&(
                "FusionAssetName[Active]/FusionDesignSegmentType2/BulkStream.dat".to_string(),
                407
            )),
            Some(&super::WorkPlaneFeatureName::Unique(Some(
                "Stream2 Feature".to_string()
            )))
        );
    });
}

#[test]
fn work_plane_feature_name_rejects_corrupt_marker_safely() {
    use crate::test_support::zip_fixture::with_scan;

    let archive = build_work_plane_test_archive(
        &[(
            "FusionAssetName[Active]/Design1/BulkStream.dat",
            405,
            407,
            [0, 2],
            1,
            "Should Not Decode",
        )],
        WITHOUT_PROPERTIES,
    );

    with_scan(&archive, |scan| {
        let names = feature_names(scan);
        assert!(!names.contains_key(&(
            "FusionAssetName[Active]/Design1/BulkStream.dat".to_string(),
            407
        )));
    });
}

#[test]
fn work_plane_bind_feature_names_handles_metadata_mismatch_without_failing() {
    use crate::test_support::manifest_fixture::write_synthetic_manifests;
    use crate::test_support::streams_fixture::design_metastream_with_records;
    use crate::test_support::zip_fixture::with_scan;
    use cadmpeg_core::decode::u64_from_index;
    use std::io::{Cursor, Write};
    use zip::CompressionMethod;

    let stream = "FusionAssetName[Active]/Design1/BulkStream.dat";
    let mut bulk = Vec::new();
    let constructed_offset = bulk.len();
    crate::test_support::lp_ascii(&mut bulk, "256");
    bulk.extend_from_slice(&406u64.to_le_bytes());
    bulk.resize(constructed_offset + 130, 0);
    crate::test_support::lp_utf16(&mut bulk, "12_406");
    bulk.push(1);
    bulk.extend_from_slice(&12u64.to_le_bytes());
    crate::test_support::lp_ascii(&mut bulk, "A7AEA631-985B-4DD1-8CE2-DE2C14B54081");
    bulk.extend_from_slice(&[0, 0]);
    bulk.extend_from_slice(&2u32.to_le_bytes());
    bulk.extend_from_slice(&[0; 5]);
    bulk.push(1);
    bulk.extend_from_slice(&407u64.to_le_bytes());
    crate::test_support::lp_ascii(&mut bulk, "D869265F-F339-4751-A066-91D30F81FF08");
    bulk.extend_from_slice(&[0, 0, 0, 1]);
    crate::test_support::lp_utf16(&mut bulk, "Typed Plane");

    let stored = crate::zip_write::file_options(CompressionMethod::Stored);
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    write_synthetic_manifests(&mut zip, stored);
    zip.start_file(stream, stored).unwrap();
    zip.write_all(&bulk).unwrap();
    let meta_name = stream.replace("BulkStream.dat", "MetaStream.dat");
    zip.start_file(&meta_name, stored).unwrap();
    // Register with a mismatched base GUID
    let meta_bytes = design_metastream_with_records(
        &[(
            super::WORK_PLANE_FEATURE_NAME_TYPE_GUID,
            "00000000-0000-0000-0000-000000000000",
            super::WORK_PLANE_FEATURE_NAME_VERSION,
            "Geometry",
            &[406],
        )],
        &[(406, u64_from_index(constructed_offset))],
    );
    zip.write_all(&meta_bytes).unwrap();
    let archive = zip.finish().unwrap().into_inner();

    with_scan(&archive, |scan| {
        let mut scope = crate::test_support::work_plane::scope_referencing(&[73]);
        scope.id = format!("f3d:{stream}:design-parameter-scope#407");
        scope.record_index = 407;
        let losses = super::bind_constructed_planes(scan, std::slice::from_mut(&mut scope), &[]);
        assert!(losses.is_empty());
        assert_eq!(scope.display_name, None);
    });
}

#[test]
fn work_plane_bind_feature_names_reports_undecoded_loss_on_corrupt_entry() {
    use crate::test_support::manifest_fixture::write_synthetic_manifests;
    use crate::test_support::streams_fixture::design_metastream_with_records;
    use crate::test_support::zip_fixture::with_scan;
    use std::io::{Cursor, Write};
    use zip::CompressionMethod;

    let stream = "FusionAssetName[Active]/Design1/BulkStream.dat";
    let stored = crate::zip_write::file_options(CompressionMethod::Stored);
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    write_synthetic_manifests(&mut zip, stored);
    zip.start_file(stream, stored).unwrap();
    zip.write_all(b"short").unwrap();
    // Missing MetaStream causes decode_constructed_plane_entities to fail or skip
    let archive = zip.finish().unwrap().into_inner();

    with_scan(&archive, |scan| {
        let mut scope = crate::test_support::work_plane::scope_referencing(&[73]);
        scope.id = format!("f3d:{stream}:design-parameter-scope#407");
        scope.record_index = 407;
        let losses = super::bind_constructed_planes(scan, std::slice::from_mut(&mut scope), &[]);
        // With missing MetaStream, metadata_for_bulk_stream returns Ok(None), so no failure
        assert!(losses.is_empty());
    });

    // An archive with duplicate plane entity registration to cause typed_primary_frames to fail
    let mut bulk = Vec::new();
    crate::test_support::lp_ascii(&mut bulk, "256");
    bulk.extend_from_slice(&406u64.to_le_bytes());

    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    write_synthetic_manifests(&mut zip, stored);
    zip.start_file(stream, stored).unwrap();
    zip.write_all(&bulk).unwrap();
    let meta_name = stream.replace("BulkStream.dat", "MetaStream.dat");
    zip.start_file(&meta_name, stored).unwrap();
    let meta_bytes = design_metastream_with_records(
        &[
            (
                super::WORK_PLANE_FEATURE_NAME_TYPE_GUID,
                super::WORK_PLANE_FEATURE_NAME_BASE_TYPE_GUID,
                super::WORK_PLANE_FEATURE_NAME_VERSION,
                "Geometry",
                &[406],
            ),
            (
                super::WORK_PLANE_FEATURE_NAME_TYPE_GUID,
                super::WORK_PLANE_FEATURE_NAME_BASE_TYPE_GUID,
                super::WORK_PLANE_FEATURE_NAME_VERSION,
                "Geometry",
                &[406],
            ),
        ],
        &[(406, 0)],
    );
    zip.write_all(&meta_bytes).unwrap();
    let archive = zip.finish().unwrap().into_inner();

    with_scan(&archive, |scan| {
        let mut scope = crate::test_support::work_plane::scope_referencing(&[73]);
        scope.id = format!("f3d:{stream}:design-parameter-scope#407");
        scope.record_index = 407;
        let losses = super::bind_constructed_planes(scan, std::slice::from_mut(&mut scope), &[]);
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code,
            crate::loss::F3dLossCode::WorkPlaneDisplayNameUndecoded
                .note("")
                .code
        );
        assert_eq!(scope.display_name, None);
    });
}

#[test]
fn work_plane_keeps_a_construction_bound_on_its_solved_frame_only() {
    use crate::records::feature::scope::{DesignScopePayloadMut, DesignWorkPlaneTransform};
    use crate::records::feature::work_geometry::{DesignVertexRecipe, DesignWorkPlaneConstruction};
    use crate::test_support::work_plane::{placements, scope};
    let placement = placements().remove(0);
    let frame = super::solved_frame(&scope(&placement), std::slice::from_ref(&placement))
        .expect("checked solved frame");
    let recipe: DesignVertexRecipe = json::from_value(cadmpeg_core::json!({
        "record_index": 2, "byte_offset": 10, "class_tag": "369", "paired_byte_offset": 20,
        "paired_class_tag": "261", "recipe_record_index": 5, "recipe_record_byte_offset": 30,
        "recipe_id": "f3d:design:recipe#1", "recipe_prefix_offset": 41,
        "recipe_prefix_bytes": "00ff", "recipe_references": [],
        "recipe_program_offset": 43, "recipe_program": [0], "next_record_index": 7, "next_byte_offset": 50
    }))
    .unwrap();
    let construction = DesignWorkPlaneConstruction::try_new(
        21,
        Box::new([recipe.clone(), recipe.clone(), recipe]),
    )
    .unwrap();
    let bound = |frame: DesignWorkPlaneTransform| {
        let mut bound = scope(&placement);
        if let DesignScopePayloadMut::WorkPlane(slot) = bound.payload_mut() {
            *slot = Some(DesignWorkPlaneTransform {
                work_plane_construction: Some(construction.clone()),
                ..frame
            });
        }
        let losses = super::bind(
            std::slice::from_mut(&mut bound),
            std::slice::from_ref(&placement),
        );
        (bound, losses)
    };
    let (kept, losses) = bound(frame.clone());
    assert!(losses.is_empty(), "{losses:#?}");
    assert_eq!(kept.work_plane_construction(), Some(&construction));
    assert_eq!(
        kept.work_plane_transform(),
        Some(frame.work_plane_transform)
    );
    let (moved, losses) = bound(DesignWorkPlaneTransform {
        work_plane_transform_offset: frame.work_plane_transform_offset + 1,
        ..frame.clone()
    });
    let [withheld] = losses.as_slice() else {
        panic!("one loss: {losses:#?}");
    };
    assert_eq!(
        withheld.code,
        crate::loss::F3dLossCode::WorkPlaneThreePointUnchecked.kind()
    );
    assert_eq!(moved.work_plane_construction(), None);
    assert_eq!(moved.work_plane_frame(), Some(&frame));
}

#[test]
fn a_scope_explicit_sketch_at_a_work_plane_origin_measures_from_the_foot() {
    use crate::records::sketch_placement::{
        DesignSketchFrame, DesignSketchFrameForm, DesignSketchPlacement, SketchPlacementMatrix,
    };
    use crate::test_support::work_plane::{placements, scope};
    let placement = placements()
        .into_iter()
        .find(|placement| {
            placement.fields.ref_type.value != 5
                && super::super::checked_solved_frame(placement).is_some()
        })
        .expect("a checked work plane placement");
    let plane = super::super::checked_solved_frame(&placement)
        .unwrap()
        .value
        .rows();
    let scope = scope(&placement);
    // The sketch shares the plane's origin and normal and turns its in-plane
    // axes by a quarter turn.
    let mut turned = plane;
    for row in &mut turned {
        let (x, y) = (row[0], row[1]);
        row[0] = y;
        row[1] = -x;
    }
    let mut moved = plane;
    moved[0][3] += 1.0;
    let sketch = |id: &str,
                  form: fn(SketchPlacementMatrix) -> DesignSketchFrameForm,
                  rows: [[f64; 4]; 4]| {
        DesignSketchPlacement {
            frame: DesignSketchFrame::new(0, form(SketchPlacementMatrix::try_from(rows).unwrap()))
                .unwrap(),
            id: format!(
                "{}:design-sketch-placement#{id}",
                crate::ids::native_stream(&placement.id).unwrap()
            ),
            scope_record_index: Some(10),
            entity_id: crate::records::identity::DesignEntityId::try_from("0_100".to_owned())
                .unwrap(),
            visibility: None,
            display_name: None,
            class_tag: crate::records::references::DesignClassTag::try_from("293".to_owned())
                .unwrap(),
            record_index: 11,
            paired_class_tag: crate::records::references::DesignClassTag::try_from(
                "261".to_owned(),
            )
            .unwrap(),
        }
    };
    let member = |transform| DesignSketchFrameForm::MemberExplicit {
        paired_byte_offset: 600,
        transform,
        typed_reference: false,
    };
    let sketches = [
        sketch("1", DesignSketchFrameForm::ScopeExplicit, turned),
        sketch("2", member, turned),
        sketch("3", DesignSketchFrameForm::ScopeExplicit, moved),
    ];
    let foot = super::foot_origin_placements(
        &sketches,
        std::slice::from_ref(&scope),
        std::slice::from_ref(&placement),
    );
    assert_eq!(
        foot.into_iter().collect::<Vec<_>>(),
        [sketches[0].id.clone()]
    );
}
