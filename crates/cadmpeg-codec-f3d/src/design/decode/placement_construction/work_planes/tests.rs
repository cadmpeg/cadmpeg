// SPDX-License-Identifier: Apache-2.0

use crate::test_support::zip_fixture::design_stream_archive;

#[track_caller]
fn assert_frame_unbound(
    scope: &mut cadmpeg_f3d_native::records::feature::scope::DesignParameterScope,
    candidates: &[cadmpeg_f3d_native::records::placement_construction::DesignPlacementConstruction],
) {
    let losses = super::bind(std::slice::from_mut(scope), candidates);
    assert!(scope.work_plane_frame().is_none());
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::F3dLossCode::WorkPlaneFrameUnbound
            .note("")
            .code
    );
}

#[test]
fn work_plane_binds_explicit_unmarked_and_identity_placements() {
    use crate::test_support::work_plane::{placements, scope};
    use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
    for placement in placements()
        .into_iter()
        .chain(crate::test_support::placement_construction::modern_placements())
    {
        let mut scope = scope(&placement);
        let expected = placement.fields.matrix.as_ref().map_or(
            cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix::IDENTITY,
            |matrix| matrix.value,
        );
        let losses = super::bind(std::slice::from_mut(&mut scope), &[placement]);
        assert!(losses.is_empty());
        assert_eq!(scope.work_plane_transform(), Some(expected));
        let wire = cadmpeg_f3d_native::native::parameter_scope_to_json_value(&scope).unwrap();
        let restored: DesignParameterScope =
            cadmpeg_f3d_native::native::parameter_scope_from_json_value(wire).unwrap();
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
        cadmpeg_f3d_native::ids::native_stream(&placement.id).unwrap(),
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
        assert_frame_unbound(&mut scope, &candidates);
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
fn work_plane_binds_stored_matrix_with_nonzero_inferred_axis_bytes_and_reports_assumption() {
    use crate::test_support::work_plane::{placements, scope};
    for placement in placements()
        .into_iter()
        .chain(crate::test_support::placement_construction::modern_placements())
    {
        let expected = placement.fields.matrix.as_ref().map_or(
            cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix::IDENTITY,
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
) -> std::collections::BTreeMap<(String, u32), Option<super::StatedName>> {
    super::feature_names(
        &super::decode_constructed_plane_entities(scan, &[], &mut super::UnreadPlanes::default())
            .unwrap(),
    )
}

type WorkPlaneTestSpec<'a> = (&'a str, u64, u64, [u8; 2], u8, &'a str);

type PlaneEntityForm = (&'static [u8], usize);

const WITHOUT_PROPERTIES: PlaneEntityForm = (&[0], 130);

fn build_work_plane_test_archive(
    planes: &[WorkPlaneTestSpec<'_>],
    form: PlaneEntityForm,
) -> Vec<u8> {
    build_registered_work_planes(planes, form, super::WORK_PLANE_FEATURE_NAME_VERSION)
}

fn build_registered_work_planes(
    planes: &[WorkPlaneTestSpec<'_>],
    form: PlaneEntityForm,
    version: u32,
) -> Vec<u8> {
    use crate::test_support::manifest_fixture::write_synthetic_manifests;
    use crate::test_support::streams_fixture::design_metastream_with_records;
    use cadmpeg_core::decode::u64_from_index;
    use cadmpeg_test_support::bytes::push_lp;
    use std::io::{Cursor, Write};
    use zip::CompressionMethod;

    let stored = cadmpeg_container::member_options(CompressionMethod::Stored);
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
            push_lp(&mut bulk, "256");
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
                version,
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
        let mut scope = named_plane_scope(stream);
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
fn a_plane_name_of_another_type_version_is_reported() {
    let stream = "FusionAssetName[Active]/Design1/BulkStream.dat";
    for (version, reported) in [(1, false), (2, true)] {
        let archive = build_registered_work_planes(
            &[(stream, 405, 407, [0, 1], 1, "Floor")],
            WITHOUT_PROPERTIES,
            version,
        );
        crate::test_support::zip_fixture::with_scan(&archive, |scan| {
            let mut scope = named_plane_scope(stream);
            let losses =
                super::bind_constructed_planes(scan, std::slice::from_mut(&mut scope), &[]);
            let expected =
                reported.then(|| crate::loss::F3dLossCode::WorkPlaneDisplayNameUndecoded.kind());
            let codes = losses.iter().map(|loss| loss.code.clone());
            assert!(codes.eq(expected));
        });
    }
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
            Some(&Some(Some("Stream1 Feature".to_string())))
        );
        assert_eq!(
            names.get(&(
                "FusionAssetName[Active]/FusionDesignSegmentType2/BulkStream.dat".to_string(),
                407
            )),
            Some(&Some(Some("Stream2 Feature".to_string())))
        );
    });
}

#[test]
fn a_plane_entity_with_the_wrong_id_suffix_reports_an_undecoded_name() {
    use std::io::{Cursor, Read, Write};
    let stream = "FusionAssetName[Active]/Design1/BulkStream.dat";
    let archive = build_work_plane_test_archive(
        &[(stream, 405, 407, [0, 1], 1, "Floor")],
        WITHOUT_PROPERTIES,
    );
    let needle: Vec<u8> = "0_405".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let mut reader = zip::ZipArchive::new(Cursor::new(archive)).unwrap();
    let mut rebuilt = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let stored = cadmpeg_container::member_options(zip::CompressionMethod::Stored);
    let mut patched = 0usize;
    for i in 0..reader.len() {
        let mut entry = reader.by_index(i).unwrap();
        let name = entry.name().unwrap().into_owned();
        let mut data = Vec::new();
        entry.read_to_end(&mut data).unwrap();
        if name == stream {
            let hits: Vec<usize> = data
                .windows(needle.len())
                .enumerate()
                .filter(|(_, window)| *window == needle.as_slice())
                .map(|(index, _)| index)
                .collect();
            assert_eq!(hits.len(), 1);
            data[hits[0] + needle.len() - 2] = b'6';
            patched += 1;
        }
        rebuilt.start_file(name, stored).unwrap();
        rebuilt.write_all(&data).unwrap();
    }
    assert_eq!(patched, 1);
    let archive = rebuilt.finish().unwrap().into_inner();
    crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        let mut unread = super::UnreadPlanes::default();
        let entities = super::decode_constructed_plane_entities(scan, &[], &mut unread).unwrap();
        assert!(entities.is_empty());
        assert_eq!(unread.unreadable_body.unknown.count(), 1);
        assert!(unread.unreadable_body.not_origin.is_empty());
        assert!(unread.refused_type.unknown.is_empty());
        assert!(unread.refused_type.not_origin.is_empty());
        assert!(unread.unscoped_named.is_empty());
        let mut scope = named_plane_scope(stream);
        let losses = super::bind_constructed_planes(scan, std::slice::from_mut(&mut scope), &[]);
        assert_eq!(scope.display_name, None);
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code,
            crate::loss::F3dLossCode::WorkPlaneDisplayNameUndecoded
                .note("")
                .code
        );
    });
}

fn named_plane_scope(
    stream: &str,
) -> cadmpeg_f3d_native::records::feature::scope::DesignParameterScope {
    let mut scope = crate::test_support::work_plane::scope_referencing(&[73]);
    scope.id = format!("f3d:{stream}:design-parameter-scope#407");
    scope.record_index = 407;
    scope
}

#[test]
fn work_plane_bind_feature_names_reports_undecoded_loss_on_corrupt_entry() {
    use crate::test_support::manifest_fixture::write_synthetic_manifests;
    use crate::test_support::streams_fixture::design_metastream_with_records;
    use crate::test_support::zip_fixture::with_scan;
    use std::io::{Cursor, Write};
    use zip::CompressionMethod;

    let stream = "FusionAssetName[Active]/Design1/BulkStream.dat";
    let stored = cadmpeg_container::member_options(CompressionMethod::Stored);
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    write_synthetic_manifests(&mut zip, stored);
    zip.start_file(stream, stored).unwrap();
    zip.write_all(b"short").unwrap();
    let archive = zip.finish().unwrap().into_inner();

    with_scan(&archive, |scan| {
        let mut scope = named_plane_scope(stream);
        let losses = super::bind_constructed_planes(scan, std::slice::from_mut(&mut scope), &[]);
        assert!(losses.is_empty());
    });

    let mut bulk = Vec::new();
    cadmpeg_test_support::bytes::push_lp(&mut bulk, "256");
    bulk.extend_from_slice(&406u64.to_le_bytes());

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
    let archive = design_stream_archive(stream, &bulk, &meta_bytes);

    with_scan(&archive, |scan| {
        let mut unread = super::UnreadPlanes::default();
        let entities = super::decode_constructed_plane_entities(scan, &[], &mut unread).unwrap();
        assert!(entities.is_empty());
        assert_eq!(unread.refused_type.unknown.count(), 1);
        assert!(unread.refused_type.not_origin.is_empty());
        assert!(unread.unreadable_body.unknown.is_empty());
        assert!(unread.unreadable_body.not_origin.is_empty());
        assert!(unread.unscoped_named.is_empty());
        let mut scope = named_plane_scope(stream);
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
fn a_scope_explicit_sketch_at_a_work_plane_origin_measures_from_the_foot() {
    use crate::test_support::work_plane::{placements, scope};
    use cadmpeg_f3d_native::records::sketch_placement::{
        DesignSketchFrame, DesignSketchFrameForm, DesignSketchPlacement, SketchPlacementMatrix,
    };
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
                cadmpeg_f3d_native::ids::native_stream(&placement.id).unwrap()
            ),
            scope_record_index: Some(10),
            entity_id: cadmpeg_f3d_native::records::identity::DesignEntityId::try_from(
                "0_100".to_owned(),
            )
            .unwrap(),
            visibility: None,
            display_name: None,
            class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
                "293".to_owned(),
            )
            .unwrap(),
            record_index: 11,
            paired_class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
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

#[test]
fn a_member_run_sketch_on_a_foot_origin_plane_keeps_its_stored_origin() {
    use crate::test_support::work_plane::{placements, scope};
    use cadmpeg_f3d_native::records::sketch_placement::{
        DesignSketchFrame, DesignSketchFrameForm, DesignSketchPlacement, SketchPlacementMatrix,
    };
    let mut placement = placements()
        .into_iter()
        .find(|placement| super::super::checked_solved_frame(placement).is_some())
        .expect("a checked work plane placement");
    placement.fields.ref_type.value = super::FOOT_ORIGIN_REF_TYPE;
    let plane = super::super::checked_solved_frame(&placement)
        .unwrap()
        .value
        .rows();
    let scope = scope(&placement);
    let sketch = |id: &str, form: DesignSketchFrameForm| DesignSketchPlacement {
        frame: DesignSketchFrame::new(0, form).unwrap(),
        id: format!(
            "{}:design-sketch-placement#{id}",
            cadmpeg_f3d_native::ids::native_stream(&placement.id).unwrap()
        ),
        scope_record_index: Some(10),
        entity_id: cadmpeg_f3d_native::records::identity::DesignEntityId::try_from(
            "0_100".to_owned(),
        )
        .unwrap(),
        visibility: None,
        display_name: None,
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "293".to_owned(),
        )
        .unwrap(),
        record_index: 11,
        paired_class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "261".to_owned(),
        )
        .unwrap(),
    };
    let matrix = SketchPlacementMatrix::try_from(plane).unwrap();
    let sketches = [
        sketch("1", DesignSketchFrameForm::ScopeExplicit(matrix)),
        sketch(
            "2",
            DesignSketchFrameForm::MemberExplicit {
                paired_byte_offset: 600,
                transform: matrix,
                typed_reference: false,
            },
        ),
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

#[test]
fn an_origin_plane_entity_reports_no_undecoded_display_name_loss() {
    use crate::test_support::manifest_fixture::write_synthetic_manifests;
    use crate::test_support::streams_fixture::design_metastream_with_records;
    use crate::test_support::zip_fixture::with_scan;
    use cadmpeg_f3d_native::records::entity_header::DESIGN_MODULE_GEOMETRY;
    use std::io::{Cursor, Write};
    use zip::CompressionMethod;

    let stream = "FusionAssetName[Active]/Design1/BulkStream.dat";
    let meta_stream = "FusionAssetName[Active]/Design1/MetaStream.dat";
    let mut record = Vec::new();
    record.extend_from_slice(&3u32.to_le_bytes());
    record.extend_from_slice(b"256");
    record.extend_from_slice(&10u32.to_le_bytes());
    record.extend_from_slice(&[0; 9]);
    record.push(0); // no property block
    record.extend_from_slice(&0u32.to_le_bytes()); // plane_kind
    record.extend_from_slice(&0.25f64.to_le_bytes());
    record.extend_from_slice(&0.25f64.to_le_bytes());
    record.push(0);
    record.extend_from_slice(&[0; 72]); // origin, u_direction, v_direction
    record.extend_from_slice(&2.0f64.to_le_bytes());
    record.extend_from_slice(&2.0f64.to_le_bytes());
    record.extend_from_slice(&[0; 5]);
    record.extend_from_slice(&u32::MAX.to_le_bytes());
    record.push(1);
    crate::test_support::lp_utf16(&mut record, "XY");
    record.extend_from_slice(&[0, 0, 1]);
    record.extend_from_slice(&[0; 8]);
    let metastream = design_metastream_with_records(
        &[(
            super::WORK_PLANE_FEATURE_NAME_TYPE_GUID,
            super::WORK_PLANE_FEATURE_NAME_BASE_TYPE_GUID,
            super::WORK_PLANE_FEATURE_NAME_VERSION,
            DESIGN_MODULE_GEOMETRY,
            &[10],
        )],
        &[(10, 0)],
    );
    let stored = cadmpeg_container::member_options(CompressionMethod::Stored);
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    write_synthetic_manifests(&mut zip, stored);
    zip.start_file(meta_stream, stored).unwrap();
    zip.write_all(&metastream).unwrap();
    zip.start_file(stream, stored).unwrap();
    zip.write_all(&record).unwrap();
    let archive = zip.finish().unwrap().into_inner();

    let types = crate::test_support::origin_types::origin_design_types(
        &cadmpeg_f3d_native::ids::native_scope(meta_stream),
        7,
    );
    with_scan(&archive, |scan| {
        let losses = super::bind_constructed_planes(scan, &mut [], &types);
        assert!(losses.is_empty(), "unexpected losses: {losses:?}");
    });
}

#[test]
fn a_version_zero_plane_entity_with_a_null_scope_reports_no_loss() {
    use crate::test_support::manifest_fixture::write_synthetic_manifests;
    use crate::test_support::streams_fixture::design_metastream_with_records;
    use crate::test_support::zip_fixture::with_scan;
    use cadmpeg_f3d_native::records::entity_header::DESIGN_MODULE_GEOMETRY;
    use std::io::{Cursor, Write};
    use zip::CompressionMethod;

    let stream = "FusionAssetName[Active]/Design1/BulkStream.dat";
    let meta_stream = "FusionAssetName[Active]/Design1/MetaStream.dat";
    let mut record = Vec::new();
    record.extend_from_slice(&3u32.to_le_bytes());
    record.extend_from_slice(b"256");
    record.extend_from_slice(&560u32.to_le_bytes());
    record.extend_from_slice(&[0; 9]);
    record.push(0); // no property block
    record.extend_from_slice(&[0; 105]); // version-0 plane geometry
    record.extend_from_slice(&1u32.to_le_bytes()); // ordinal
    record.extend_from_slice(&[0; 5]);
    record.push(0); // null scope reference
    record.extend_from_slice(&[0; 21]);
    record.extend_from_slice(&1.0f32.to_le_bytes());
    record.extend_from_slice(&1.0f32.to_le_bytes());
    record.extend_from_slice(&[0; 5]);
    crate::test_support::push_reference_u64(&mut record, 169);
    let metastream = design_metastream_with_records(
        &[(
            super::WORK_PLANE_FEATURE_NAME_TYPE_GUID,
            super::WORK_PLANE_FEATURE_NAME_BASE_TYPE_GUID,
            super::PLANE_ENTITY_VERSION_WITHOUT_ID,
            DESIGN_MODULE_GEOMETRY,
            &[560],
        )],
        &[(560, 0)],
    );
    let stored = cadmpeg_container::member_options(CompressionMethod::Stored);
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    write_synthetic_manifests(&mut zip, stored);
    zip.start_file(meta_stream, stored).unwrap();
    zip.write_all(&metastream).unwrap();
    zip.start_file(stream, stored).unwrap();
    zip.write_all(&record).unwrap();
    let archive = zip.finish().unwrap().into_inner();

    with_scan(&archive, |scan| {
        let mut unread = super::UnreadPlanes::default();
        let entities = super::decode_constructed_plane_entities(scan, &[], &mut unread).unwrap();
        assert!(entities.is_empty());
        assert!(unread.refused_type.unknown.is_empty());
        assert!(unread.unreadable_body.unknown.is_empty());
        assert!(unread.unscoped_named.is_empty());
        let losses = super::bind_constructed_planes(scan, &mut [], &[]);
        assert!(losses.is_empty(), "unexpected losses: {losses:?}");
    });
}

/// The bytes of a constructed plane entity of scope 407 with the origin, the u
/// direction, and the v direction `frame`.
fn plane_entity_bytes(version: u32, frame: [[f64; 3]; 3]) -> Vec<u8> {
    let (mut bytes, origin) = if version == super::PLANE_ENTITY_VERSION_WITHOUT_ID {
        let mut bytes = vec![0; 126];
        bytes.extend_from_slice(&1_u32.to_le_bytes());
        bytes.extend_from_slice(&[0; 5]);
        crate::test_support::push_reference_u64(&mut bytes, 407);
        (bytes, 38)
    } else {
        let mut bytes = vec![0; 130];
        append_work_plane_frame(&mut bytes, 0, 405, 407, [0, 1], 1, "Floor");
        (bytes, 42)
    };
    for (value, at) in frame.iter().flatten().zip((origin..).step_by(8)) {
        bytes[at..at + 8].copy_from_slice(&value.to_le_bytes());
    }
    bytes
}

/// f3d.md: the plane entity stores the plane in the component of the
/// `WorkPlane`, and the placement matrix can be in another component.
#[test]
fn a_plane_entity_gives_the_frame_of_its_work_plane_in_the_own_component() {
    use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
    use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;
    let own = SketchPlacementMatrix::try_from([
        [0.0, -1.0, 0.0, 1.0],
        [1.0, 0.0, 0.0, 2.0],
        [0.0, 0.0, 1.0, 3.0],
        [0.0, 0.0, 0.0, 1.0],
    ])
    .unwrap();
    let axes = [[1.0, 2.0, 3.0], [0.0, 1.0, 0.0], [-1.0, 0.0, 0.0]];
    let stream = "Design/BulkStream.dat";
    for version in [
        super::PLANE_ENTITY_VERSION_WITHOUT_ID,
        super::WORK_PLANE_FEATURE_NAME_VERSION,
    ] {
        let read = |axes| {
            let bytes = plane_entity_bytes(version, axes);
            let Some(super::PlaneBody::Scope { frame, .. }) =
                super::constructed_plane_scope(&bytes, 405, version)
            else {
                panic!("version {version} names its scope")
            };
            frame
        };
        assert_eq!(read(axes), Some(own));
        assert_eq!(read([axes[0], axes[1], axes[1]]), None);

        for (stored, moved) in [(own, None), (SketchPlacementMatrix::IDENTITY, Some(own))] {
            let mut scope = crate::test_support::work_plane::scope_referencing(&[73]);
            scope.record_index = 407;
            scope.with_work_plane_transform(stored);
            let entity = super::ConstructedPlaneEntity {
                entry_name: stream.to_owned(),
                entity_id: 405,
                version,
                scope_record_index: 407,
                display_name: None,
                frame: Some(own),
            };
            super::bind_plane_entities(
                &[entity],
                std::slice::from_mut(&mut scope),
                &[crate::test_support::origin_types::plane_entity_row(
                    "f3d:Design/MetaStream.dat",
                    405,
                )],
            );
            let frame = scope.work_plane_frame().unwrap();
            assert_eq!(frame.work_plane_entity, Some(405));
            assert_eq!(frame.work_plane_component_transform, moved);
            assert_eq!(scope.work_plane_transform(), Some(stored));
            assert_eq!(scope.work_plane_component_transform(), Some(own));
            let wire = cadmpeg_f3d_native::native::parameter_scope_to_json_value(&scope).unwrap();
            let restored: DesignParameterScope =
                cadmpeg_f3d_native::native::parameter_scope_from_json_value(wire).unwrap();
            assert_eq!(restored, scope);
        }
    }
}
