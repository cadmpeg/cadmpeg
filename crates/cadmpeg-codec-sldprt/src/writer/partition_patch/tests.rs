// SPDX-License-Identifier: Apache-2.0
//! Native partition patch tests.

use cadmpeg_test_support::{edit, EditableDecodeResult};

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::test_support::container::anchored_cache_cell;
use crate::test_support::container::make_block;
use crate::test_support::container::native_envelope_fixture;
use crate::test_support::container::sldprt_with_body;
use crate::test_support::history::sldprt_with_body_and_history;
use crate::test_support::native::sldprt_native;
use crate::test_support::native::update_sldprt_native;
use crate::test_support::parasolid::parasolid_with_body;
use crate::test_support::parasolid::triangle_line;
use crate::test_support::parasolid::triangle_sheet;
use crate::test_support::parasolid::Triangle;
use crate::writer::SourceInput;
use crate::SldprtCodec;

#[test]
fn native_patch_edits_nurbs_surfaces_beside_untyped_surfaces() {
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};

    let mut nodes = triangle_sheet(&[
        Triangle::at(10, [0.0; 3]).on_surface(180),
        Triangle::at(210, [10.0, 0.0, 0.0]).on_surface(999),
    ]);
    nodes.nurbs_surface(
        180,
        181,
        ([1, 1], [2, 2]),
        &[
            [0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
        ],
        [&[0.0, 1.0], &[0.0, 1.0]],
        [&[2, 2], &[2, 2]],
    );
    let body = nodes.stream_body();

    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(native_envelope_fixture(&sldprt_with_body(&body))),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = EditableDecodeResult::from(decoded);
    let expected_surface = {
        let mut ir_edit = decoded.ir_mut();
        let surface = ir_edit
            .geometry
            .surfaces
            .iter_mut()
            .find_map(|surface| match &mut surface.geometry {
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) => Some(nurbs),
                _ => None,
            })
            .unwrap();
        let target = surface.v_count() + 1;
        surface
            .try_map_control_points(|index, pole| {
                let mut pole = pole.get();
                if index == target {
                    pole.z = 750.0;
                }
                cadmpeg_ir::scalar::FinitePoint3::new(pole).ok_or_else(|| {
                    cadmpeg_ir::geometry::nurbs::NurbsError::Structure(
                        "control_points contains a non-finite point".into(),
                    )
                })
            })
            .unwrap();
        edit::replace(surface, |previous| {
            let mut knots = previous.u_knots().to_vec();
            {
                let knots: &mut [f64] = &mut knots;
                knots[2..].fill(2.0);
            };
            cadmpeg_ir::geometry::nurbs::NurbsSurface::new(
                cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
                    previous.u_degree(),
                    knots,
                    previous.u_periodic(),
                ),
                cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
                    previous.v_degree(),
                    previous.v_knots().to_vec(),
                    previous.v_periodic(),
                ),
                previous.pole_grid().clone(),
                previous.normal_reversed(),
            )
        })
        .unwrap();
        edit::replace(surface, |previous| {
            let mut knots = previous.v_knots().to_vec();
            {
                let knots: &mut [f64] = &mut knots;
                knots[2..].fill(3.0);
            };
            cadmpeg_ir::geometry::nurbs::NurbsSurface::new(
                cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
                    previous.u_degree(),
                    previous.u_knots().to_vec(),
                    previous.u_periodic(),
                ),
                cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
                    previous.v_degree(),
                    knots,
                    previous.v_periodic(),
                ),
                previous.pole_grid().clone(),
                previous.normal_reversed(),
            )
        })
        .unwrap();
        surface.clone()
    };

    let mut encoded = Vec::new();
    crate::test_support::plan_fixture_write_with_native_envelope(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut encoded,
    )
    .unwrap();
    let regenerated = SldprtCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .unwrap();

    assert!(regenerated.ir().geometry.surfaces.iter().any(
        |surface| matches!(&surface.geometry, SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(value)) if value == &expected_surface)
    ));
    assert!(regenerated
        .ir()
        .geometry
        .surfaces
        .iter()
        .any(|surface| matches!(
            surface.geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. })
        )));
}

fn untyped_triangle_body() -> Vec<u8> {
    triangle_sheet(&[Triangle::at(10, [0.0; 3]).on_surface(999)]).stream_body()
}

#[test]
fn native_patch_edits_points_without_dropping_untyped_surfaces() {
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};

    let body = untyped_triangle_body();
    let deltas = parasolid_with_body(
        crate::test_support::parasolid::DELTAS_DESCRIPTION,
        crate::test_support::parasolid::BODY_SCHEMA,
        &cadmpeg_parasolid::test_support::xt_nodes::XtNodes::new()
            .line(800, [0.0, 0.0, 0.0], [1.0, 0.0, 0.0])
            .stream_body(),
    );
    let mut source = sldprt_with_body(&body);
    source.extend(make_block(0x21, "Contents/Config-0-Deltas", &deltas));
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(native_envelope_fixture(&source)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = EditableDecodeResult::from(decoded);
    let moved = decoded.ir_mut().geometry.points[1].position().get();
    decoded.ir_mut().geometry.points[1].set_position(
        cadmpeg_ir::scalar::FinitePoint3::new(cadmpeg_ir::math::Point3::new(
            1_250.0, moved.y, moved.z,
        ))
        .expect("a finite position is a point"),
    );

    let mut encoded = Vec::new();
    crate::test_support::plan_fixture_write_with_native_envelope(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut encoded,
    )
    .unwrap();
    let regenerated = EditableDecodeResult::from(
        SldprtCodec
            .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
            .unwrap(),
    );

    assert_eq!(
        regenerated.ir().geometry.points[1].position().get().x,
        1_250.0
    );
    assert!(matches!(
        regenerated.ir().geometry.surfaces[0].geometry,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. })
    ));
    assert_eq!(regenerated.ir().geometry.faces.len(), 1);
    let written = regenerated
        .source_fidelity()
        .retained_record("sldprt:file:source-image#0")
        .and_then(|record| record.data())
        .unwrap();
    let scan = crate::test_support::container::scan(written);
    assert!(scan.blocks.iter().any(|block| {
        block.section.name() == Some("Contents/Config-0-Deltas") && block.payload == deltas
    }));
}

#[test]
fn native_patch_falls_back_for_a_moved_point_with_no_source_position() {
    let decoded = EditableDecodeResult::from(
        SldprtCodec
            .decode(
                &mut Cursor::new(sldprt_with_body(&untyped_triangle_body())),
                &DecodeOptions::default(),
            )
            .unwrap(),
    );
    let records = crate::source_records(decoded.ir(), decoded.source_fidelity()).unwrap();
    let annotations = &decoded.source_fidelity().annotations;
    let image = records
        .iter()
        .find(|record| record.id.as_str() == "sldprt:file:source-image#0")
        .and_then(|record| record.data)
        .unwrap();
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let input = SourceInput::new(image);
    let source = Some((input.image(&ctx).unwrap(), decoded.ir()));
    let mut moved = decoded.ir().clone();
    let point = &mut moved.geometry.points[1];
    let position = point.position().get();
    point.set_position(
        cadmpeg_ir::scalar::FinitePoint3::new(cadmpeg_ir::math::Point3::new(
            1_250.0, position.y, position.z,
        ))
        .expect("a finite position is a point"),
    );
    let id = point.id.as_str().to_owned();
    let stated = annotations.provenance[id.as_str()].clone();
    assert!(stated.offset.is_some());
    assert!(super::patch_partition(&moved, annotations, source, &ctx)
        .unwrap()
        .is_some());

    let mut unnoted = annotations.clone();
    unnoted.provenance.remove(id.as_str());
    assert!(super::patch_partition(&moved, &unnoted, source, &ctx)
        .unwrap()
        .is_none());
    let mut builder = cadmpeg_ir::AnnotationBuilder::resume(annotations.clone());
    let stream = cadmpeg_ir::annotations::StreamHandle::new(
        cadmpeg_ir::StreamName::try_from(stated.stream().to_owned()).unwrap(),
    );
    builder.note(
        crate::annotations::native_key(&id).unwrap(),
        &stream,
        None,
        stated.tag.as_deref(),
    );
    let unplaced = builder.build();
    assert_eq!(unplaced.provenance[id.as_str()].offset, None);
    assert!(super::patch_partition(&moved, &unplaced, source, &ctx)
        .unwrap()
        .is_none());
}

#[test]
fn native_patch_edits_analytic_carriers_beside_untyped_surfaces() {
    use cadmpeg_ir::geometry::{
        CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
    };

    let body = triangle_sheet(&[
        Triangle::at(10, [0.0; 3]),
        Triangle::at(210, [10.0, 0.0, 0.0]).on_surface(999),
    ])
    .stream_body();

    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(native_envelope_fixture(&sldprt_with_body(&body))),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = EditableDecodeResult::from(decoded);
    {
        let mut ir_edit = decoded.ir_mut();
        let plane = ir_edit
            .geometry
            .surfaces
            .iter_mut()
            .find(|surface| {
                matches!(
                    surface.geometry,
                    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_))
                )
            })
            .unwrap();
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface)) =
            &mut plane.geometry
        else {
            panic!("unexpected branch")
        };
        let origin = plane_surface.origin();
        let normal = plane_surface.frame().axis().as_raw();
        let u_axis = plane_surface.frame().reference().as_raw();
        let mut origin = *origin;
        origin.x = 25.0;
        *plane_surface =
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(origin, *normal, *u_axis)
                .unwrap();
        let line = ir_edit
            .geometry
            .curves
            .iter_mut()
            .find(|curve| {
                matches!(
                    curve.geometry,
                    CurveGeometry::Solved(SolvedCurveGeometry::Line(_))
                )
            })
            .unwrap();
        let CurveGeometry::Solved(SolvedCurveGeometry::Line(line_curve)) = &mut line.geometry
        else {
            panic!("unexpected branch")
        };
        let direction = line_curve.direction();
        let mut origin = line_curve.origin().get();
        origin.y = 12.0;
        let origin = cadmpeg_ir::scalar::FinitePoint3::new(origin).unwrap();
        *line_curve = cadmpeg_ir::geometry::analytic::LineCurve::new(origin, direction);
    }

    let mut encoded = Vec::new();
    crate::test_support::plan_fixture_write_with_native_envelope(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut encoded,
    )
    .unwrap();
    let regenerated = SldprtCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .unwrap();

    assert!(regenerated.ir().geometry.surfaces.iter().any(
        |surface| matches!(surface.geometry, SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface))
        if {
            let origin = plane_surface.origin();
            origin.x == 25.0
        })
    ));
    assert!(regenerated
        .ir()
        .geometry
        .surfaces
        .iter()
        .any(|surface| matches!(
            surface.geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. })
        )));
    assert!(regenerated.ir().geometry.curves.iter().any(
        |curve| matches!(curve.geometry, CurveGeometry::Solved(SolvedCurveGeometry::Line(line_curve))
        if {
            let origin = line_curve.origin().get();
            origin.y == 12.0
        })
    ));
}

#[test]
fn auxiliary_edit_retains_opaque_partition_payload() {
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};

    let body = untyped_triangle_body();
    let mut source = sldprt_with_body_and_history(&body);
    source.extend(make_block(
        0x66,
        "Contents/Config-0-Deltas",
        b"opaque-deltas",
    ));
    source.extend(make_block(
        0x67,
        "Contents/Config-0-GhostPartition",
        b"opaque-ghost",
    ));
    source.extend(anchored_cache_cell(
        100,
        9,
        "Contents/Config-0-Partition",
        0,
    ));
    source.extend(anchored_cache_cell(100, 10, "swXmlContents/KeyWords", 0xff));
    source = native_envelope_fixture(&source);
    let source_scan = crate::test_support::container::scan(&source);
    let source_cache = source_scan
        .cache_cells
        .iter()
        .find(|cell| cell.name == "Contents/Config-0-Partition")
        .map(|cell| source[cell.physical_range.clone().unwrap()].to_vec())
        .unwrap();
    let source_partition = source_scan
        .blocks
        .iter()
        .find(|block| block.section.name() == Some("Contents/Config-0-Partition"))
        .unwrap()
        .payload
        .clone();
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let mut decoded = EditableDecodeResult::from(decoded);
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let brep_hash = crate::writer::digests::brep_local_sha256(&ctx, decoded.ir()).unwrap();
    let document_hash = crate::test_support::document_local_sha256(decoded.ir()).unwrap();
    update_sldprt_native(&mut decoded.ir_mut(), |native| {
        native.feature_histories[0].features[0]
            .parameters
            .insert(cadmpeg_core::nonblank_literal!("Depth"), "30000mm".into());
    });
    {
        let source_fidelity = decoded.source_fidelity_mut();
        let mut annotations =
            cadmpeg_ir::AnnotationBuilder::resume(std::mem::take(&mut source_fidelity.annotations));
        annotations.retain_exactness(|_| false);
        source_fidelity.annotations = annotations.build();
    }
    assert_eq!(
        crate::writer::digests::brep_local_sha256(&ctx, decoded.ir()).unwrap(),
        brep_hash
    );
    assert_ne!(
        crate::test_support::document_local_sha256(decoded.ir()).unwrap(),
        document_hash
    );

    let mut encoded = Vec::new();
    crate::test_support::plan_fixture_write_with_native_envelope(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut encoded,
    )
    .unwrap();
    let written_scan = crate::test_support::container::scan(&encoded);
    let written_partition = written_scan
        .blocks
        .iter()
        .find(|block| block.section.name() == Some("Contents/Config-0-Partition"))
        .unwrap();
    assert_eq!(written_partition.payload, source_partition);
    assert!(written_scan.blocks.iter().any(|block| {
        block.section.name() == Some("Contents/Config-0-Deltas")
            && block.payload == b"opaque-deltas"
    }));
    assert_eq!(written_scan.cache_cells.len(), 1);
    assert_eq!(
        written_scan.cache_cells[0].name,
        "Contents/Config-0-Partition"
    );
    assert_eq!(written_scan.cache_cells[0].logical_len, 900);
    let partition_directory = written_scan
        .directory
        .iter()
        .find(|entry| entry.name == "Contents/Config-0-Partition")
        .unwrap();
    assert_eq!(
        &partition_directory.descriptor[..10],
        &[0, 0, 0, 0, 1, 0, 0, 0, 0, 0]
    );
    let relative = u32::from_le_bytes(partition_directory.descriptor[10..14].try_into().unwrap());
    assert_eq!(
        usize::try_from(relative).unwrap() + 12,
        written_partition.offset
    );
    let retained = &written_scan.cache_cells[0];
    assert_eq!(
        &encoded[retained.physical_range.clone().unwrap()],
        source_cache.as_slice()
    );
    let keywords_directory = written_scan
        .directory
        .iter()
        .find(|entry| entry.name == "swXmlContents/KeyWords")
        .unwrap();
    assert_eq!(
        &keywords_directory.descriptor[..10],
        &[0, 0, 0, 0, 1, 0, 0, 0, 0, 0]
    );
    assert!(written_scan.blocks.iter().any(|block| {
        block.section.name() == Some("Contents/Config-0-GhostPartition")
            && block.payload == b"opaque-ghost"
    }));
    let regenerated = SldprtCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .unwrap();
    assert!(matches!(
        regenerated.ir().geometry.surfaces[0].geometry,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. })
    ));
    assert_eq!(
        sldprt_native(regenerated.ir()).feature_histories[0].features[0].parameters["Depth"],
        "30000mm"
    );
}

#[test]
fn opaque_curve_is_retained_and_does_not_block_point_edits() {
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};

    let mut nodes = triangle_sheet(&[Triangle::at(10, [0.0; 3]).with_curves([999, 71, 72])]);
    triangle_line(&mut nodes, 10, [0.0; 3], 1);
    triangle_line(&mut nodes, 10, [0.0; 3], 2);
    let body = nodes.stream_body();
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(native_envelope_fixture(&sldprt_with_body(&body))),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = EditableDecodeResult::from(decoded);

    let curve_id = decoded.ir().geometry.edges[0]
        .curve()
        .expect("opaque edge curve");
    let curve = decoded
        .ir()
        .geometry
        .curves
        .iter()
        .find(|curve| curve.id == *curve_id)
        .expect("opaque curve carrier");
    let Some(SolvedCurveGeometry::Unknown {
        record: Some(record),
    }) = curve.geometry.solved()
    else {
        panic!("opaque curve has no replay record");
    };
    let unknowns = decoded.ir().native_unknowns("sldprt").unwrap();
    let retained = unknowns
        .iter()
        .find(|unknown| unknown.id == *record)
        .expect("opaque curve record");
    assert!(retained
        .links
        .iter()
        .any(|link| link.as_str() == curve.id.as_str()));

    let moved = decoded.ir_mut().geometry.points[1].position().get();
    decoded.ir_mut().geometry.points[1].set_position(
        cadmpeg_ir::scalar::FinitePoint3::new(cadmpeg_ir::math::Point3::new(
            1_500.0, moved.y, moved.z,
        ))
        .expect("a finite position is a point"),
    );
    let mut encoded = Vec::new();
    crate::test_support::plan_fixture_write_with_native_envelope(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut encoded,
    )
    .unwrap();
    let regenerated = SldprtCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .unwrap();

    assert_eq!(
        regenerated.ir().geometry.points[1].position().get().x,
        1_500.0
    );
    assert!(regenerated
        .ir()
        .geometry
        .curves
        .iter()
        .any(|curve| matches!(
            curve.geometry,
            CurveGeometry::Solved(SolvedCurveGeometry::Unknown { .. })
        )));
}

fn deltas_stream_whose_header_overruns_its_payload() -> Vec<u8> {
    const SCHEMA: &[u8] = b"SCH_SW_33103_11000";
    let schema_length = u32::try_from(SCHEMA.len()).expect("length fits u32");
    let mut nested = Vec::new();
    nested.extend_from_slice(b"PS");
    nested.extend_from_slice(&6u32.to_be_bytes());
    nested.extend_from_slice(b"deltas");
    nested.extend_from_slice(&schema_length.to_be_bytes());
    nested.extend_from_slice(SCHEMA);

    let mut description = b"deltas ".to_vec();
    description.extend_from_slice(&nested);

    let mut payload = Vec::new();
    payload.extend_from_slice(b"PS");
    payload.extend_from_slice(
        &(u32::try_from(description.len()).expect("length fits u32")).to_be_bytes(),
    );
    payload.extend_from_slice(&description);
    payload.extend_from_slice(&schema_length.to_be_bytes());
    payload.extend_from_slice(SCHEMA);
    payload.extend_from_slice(&[0u8; 8]);
    payload
}

#[test]
fn native_patch_refuses_a_baseline_its_own_decoder_refuses() {
    let body = untyped_triangle_body();
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&body)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = EditableDecodeResult::from(decoded);
    let moved = decoded.ir_mut().geometry.points[1].position().get();
    decoded.ir_mut().geometry.points[1].set_position(
        cadmpeg_ir::scalar::FinitePoint3::new(cadmpeg_ir::math::Point3::new(
            1_250.0, moved.y, moved.z,
        ))
        .expect("a finite position is a point"),
    );

    let mut image = crate::test_support::container::outer_header();
    image.extend(make_block(
        0x20,
        "Contents/Config-0-Partition",
        &parasolid_with_body("partition body", "SCH_SW_33103_11000", &body),
    ));
    image.extend(make_block(
        0x20,
        "Contents/Config-0-Deltas",
        &deltas_stream_whose_header_overruns_its_payload(),
    ));
    let fidelity = decoded.source_fidelity_mut();
    fidelity
        .remove_retained_record(crate::SOURCE_IMAGE_ID)
        .expect("the decode retains the source image");
    fidelity
        .insert_retained_record(
            crate::source_image_id(),
            cadmpeg_ir::RetainedSourceRecord::from_bytes(
                "source",
                0,
                cadmpeg_ir::source_fidelity::RetainedBytes::Inline { data: image.into() },
            )
            .expect("the retained baseline is a source record"),
        )
        .expect("the source image record was removed first");

    let error =
        crate::test_support::plan_inherited_write_declined(decoded.ir(), decoded.source_fidelity());
    assert!(
        error.contains("states body offset") && error.contains("past its"),
        "the write must state the baseline decode's cause, not report no patch: {error}"
    );
}

#[test]
fn a_partition_patch_declines_an_edit_that_it_does_not_write() {
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};

    let decoded = EditableDecodeResult::from(
        SldprtCodec
            .decode(
                &mut Cursor::new(sldprt_with_body(&untyped_triangle_body())),
                &DecodeOptions::default(),
            )
            .unwrap(),
    );
    let records = crate::source_records(decoded.ir(), decoded.source_fidelity()).unwrap();
    let annotations = &decoded.source_fidelity().annotations;
    let image = records
        .iter()
        .find(|record| record.id.as_str() == crate::SOURCE_IMAGE_ID)
        .and_then(|record| record.data)
        .unwrap();
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let input = SourceInput::new(image);
    let source = Some((input.image(&ctx).unwrap(), decoded.ir()));
    let patched = |edit: &dyn Fn(&mut cadmpeg_ir::brep::Topology)| {
        let mut ir = decoded.ir().clone();
        edit(&mut ir.geometry);
        super::patch_partition(&ir, annotations, source, &ctx)
            .unwrap()
            .is_some()
    };
    let tolerance = cadmpeg_ir::scalar::PositiveLength::new(0.5);

    assert!(patched(&|_| ()));
    assert!(!patched(&|geometry| geometry.edges[0].tolerance = tolerance));
    assert!(!patched(
        &|geometry| geometry.vertices[0].tolerance = tolerance
    ));
    assert!(!patched(&|geometry| geometry.faces[0].tolerance = tolerance));
    assert!(!patched(&|geometry| {
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record }) =
            &mut geometry.surfaces[0].geometry
        else {
            panic!("the fixture has an untyped surface");
        };
        *record = match record {
            Some(_) => None,
            None => Some("test:model:unknown#edited".try_into().unwrap()),
        };
    }));
}

#[test]
fn native_partition_patch_refuses_changed_face_colours_and_pcurves() {
    let mut nodes = triangle_sheet(&[Triangle::at(10, [0.0; 3]).with_curves([999, 71, 72])]);
    triangle_line(&mut nodes, 10, [0.0; 3], 1);
    triangle_line(&mut nodes, 10, [0.0; 3], 2);
    let body = nodes.stream_body();
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&body)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let decoded = EditableDecodeResult::from(decoded);
    let records = crate::source_records(decoded.ir(), decoded.source_fidelity()).unwrap();
    let annotations = &decoded.source_fidelity().annotations;
    let image = records
        .iter()
        .find(|record| record.id.as_str() == "sldprt:file:source-image#0")
        .and_then(|record| record.data)
        .unwrap();
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let input = SourceInput::new(image);
    let source = Some((input.image(&ctx).unwrap(), decoded.ir()));
    assert!(
        super::patch_partition(decoded.ir(), annotations, source, &ctx)
            .unwrap()
            .is_some()
    );
    let mut changed = decoded.ir().clone();
    changed.geometry.faces[0].color =
        Some(cadmpeg_ir::topology::Color::new(0.2, 0.3, 0.4, 1.0).unwrap());
    let patched = super::patch_partition(&changed, annotations, source, &ctx).unwrap();
    assert!(patched.is_none());
    changed = decoded.ir().clone();
    if let Some(pcurve) = changed.geometry.pcurves.first_mut() {
        pcurve.geometry = cadmpeg_ir::geometry::pcurve::PcurveGeometry::Line(
            cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                cadmpeg_ir::math::Point2::new(2.0, 0.0),
                cadmpeg_ir::math::Point2::new(1.0, 0.0),
            )
            .unwrap(),
        );
    } else {
        changed
            .geometry
            .pcurves
            .push(cadmpeg_ir::geometry::pcurve::Pcurve {
                id: "test:model:pcurve#patch".try_into().unwrap(),
                geometry: cadmpeg_ir::geometry::pcurve::PcurveGeometry::Line(
                    cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                        cadmpeg_ir::math::Point2::new(2.0, 0.0),
                        cadmpeg_ir::math::Point2::new(1.0, 0.0),
                    )
                    .unwrap(),
                ),
                metadata: cadmpeg_ir::geometry::pcurve::PcurveMetadata::default(),
            });
    }
    let patched = super::patch_partition(&changed, annotations, source, &ctx).unwrap();
    assert!(patched.is_none());
}

#[test]
fn every_pass_of_a_write_patches_against_one_partition_decode() {
    let mut nodes = triangle_sheet(&[Triangle::at(10, [0.0; 3]).with_curves([999, 71, 72])]);
    triangle_line(&mut nodes, 10, [0.0; 3], 1);
    triangle_line(&mut nodes, 10, [0.0; 3], 2);
    let body = nodes.stream_body();
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&body)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let decoded = EditableDecodeResult::from(decoded);
    let records = crate::source_records(decoded.ir(), decoded.source_fidelity()).unwrap();
    let annotations = &decoded.source_fidelity().annotations;
    let passes = |max_entities: u64, count: usize| {
        let limits = cadmpeg_core::decode::ResourceLimits {
            max_entities,
            ..cadmpeg_core::decode::ResourceLimits::desktop()
        };
        let policy = cadmpeg_core::decode::DecodePolicy { limits };
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let ctx = cadmpeg_core::decode::DecodeContext::new(
            &arena,
            &policy,
            cadmpeg_core::decode::DecodeDepth::Design,
        );
        let input = records
            .iter()
            .find(|record| record.id.as_str() == crate::SOURCE_IMAGE_ID)
            .and_then(|record| record.data)
            .map(SourceInput::new);
        let source = input
            .as_ref()
            .map(|input| input.image(&ctx))
            .transpose()?
            .map(|image| (image, decoded.ir()));
        (0..count)
            .map(|_| {
                super::patch_partition(decoded.ir(), annotations, source, &ctx)
                    .map(|patched| patched.is_some())
            })
            .collect::<Result<Vec<_>, _>>()
    };
    let (mut refused, mut admitted) = (0, 1 << 32);
    assert!(passes(admitted, 1).unwrap().iter().all(|patched| *patched));
    while admitted - refused > 1 {
        let middle = refused + (admitted - refused) / 2;
        if passes(middle, 1).is_ok() {
            admitted = middle;
        } else {
            refused = middle;
        }
    }
    assert!(matches!(
        passes(refused, 1),
        Err(cadmpeg_core::CodecError::ResourceLimit(_))
    ));
    assert_eq!(passes(admitted, 3).unwrap(), [true; 3]);
}

#[test]
fn a_changed_face_colour_keeps_the_stored_history() {
    let mut bytes = sldprt_with_body(&untyped_triangle_body());
    bytes.extend(crate::test_support::container::make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Extrusion Name="Boss" Type="BossExtrude" id="7"><Dimension Name="Depth">12mm</Dimension></Extrusion></Keywords>"#,
    ));
    let bytes = crate::test_support::container::native_envelope_fixture(&bytes);
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    let mut decoded = EditableDecodeResult::from(decoded);
    decoded.ir_mut().geometry.faces[0].color =
        Some(cadmpeg_ir::topology::Color::new(0.2, 0.3, 0.4, 1.0).unwrap());
    let written = crate::test_support::write_patched(decoded.ir(), decoded.source_fidelity());
    crate::test_support::design::feature(written.ir(), "Boss");
}

fn shared_spun_profile_body(profile_range: [f64; 2]) -> Vec<u8> {
    let mut nodes = triangle_sheet(&[
        Triangle::at(10, [1.0, 0.0, 0.0]).on_surface(180),
        Triangle::at(210, [10.0, 0.0, 0.0]).on_surface(999),
    ]);
    nodes.spun_surface(180, 70, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
    let mut body = nodes.stream_body();
    let tail = body.len() - 4;
    body[tail - 48..tail - 40].copy_from_slice(&profile_range[0].to_be_bytes());
    body[tail - 40..tail - 32].copy_from_slice(&profile_range[1].to_be_bytes());
    body
}

#[test]
fn editing_a_spun_profile_copy_keeps_the_spun_surface_and_other_carriers() {
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_parasolid::xt::layout_profile::ParasolidFixedLayout;
    use cadmpeg_parasolid::xt::node_kind::NodeKind;
    use cadmpeg_parasolid::xt::topology::Graph;

    let body = shared_spun_profile_body([0.0, 1.0]);
    let decoded = EditableDecodeResult::from(
        SldprtCodec
            .decode(
                &mut Cursor::new(native_envelope_fixture(&sldprt_with_body(&body))),
                &DecodeOptions::default(),
            )
            .unwrap(),
    );
    let source_records = crate::source_records(decoded.ir(), decoded.source_fidelity()).unwrap();
    let image = source_records
        .iter()
        .find(|record| record.id.as_str() == crate::SOURCE_IMAGE_ID)
        .and_then(|record| record.data)
        .unwrap();
    let before_scan = crate::test_support::container::scan(image);
    let before_partition = before_scan
        .blocks
        .iter()
        .find(|block| block.section.name() == Some("Contents/Config-0-Partition"))
        .unwrap()
        .payload
        .clone();
    let before_graph = Graph::parse(&before_partition, &ParasolidFixedLayout);
    let before_spun = before_graph.spun_surfaces();
    assert_eq!(before_spun.len(), 1);
    assert_eq!(before_spun[0].profile_range, Some([0.0, 1.0]));
    let spun_node = before_graph.of_kind(NodeKind::SpunSurface).next().unwrap();
    assert_eq!(spun_node.kind(), NodeKind::SpunSurface);

    let mut edited = decoded.ir().clone();
    let annotations = &decoded.source_fidelity().annotations;
    let copy_id = {
        let copy = edited
            .geometry
            .curves
            .iter_mut()
            .find(|curve| curve.parameter_range.is_some())
            .expect("SPUN_SURF creates a bounded copy of the shared profile curve");
        assert_eq!(
            annotations.provenance[copy.id.as_str()].offset,
            Some(u64::try_from(spun_node.pos()).unwrap())
        );
        let CurveGeometry::Solved(SolvedCurveGeometry::Line(line)) = &mut copy.geometry else {
            panic!("expected a line copy");
        };
        let origin = cadmpeg_ir::scalar::FinitePoint3::new(cadmpeg_ir::math::Point3::new(
            2000.0, 3000.0, 4000.0,
        ))
        .unwrap();
        let direction = cadmpeg_ir::scalar::UnitVector3::X_AXIS;
        *line = cadmpeg_ir::geometry::analytic::LineCurve::new(origin, direction);
        copy.id.clone()
    };

    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let input = SourceInput::new(image);
    let source = Some((input.image(&ctx).unwrap(), decoded.ir()));
    let patched = super::patch_partition(&edited, annotations, source, &ctx).unwrap();
    assert!(
        patched.is_none(),
        "a copy whose row names a SPUN_SURF must not be patched at that position"
    );

    let mut encoded = Vec::new();
    let report = crate::test_support::plan_fixture_with_native_envelope(
        cadmpeg_ir::codec::write::EncodeInput::new(&edited, Some(decoded.source_fidelity())),
        cadmpeg_ir::codec::write::target::TargetRequest::Unnamed,
    )
    .unwrap()
    .write_to(&mut encoded)
    .unwrap();
    assert!(
        report
            .losses
            .iter()
            .any(|loss| loss.code == crate::loss::SldprtLossCode::WriterBodiesOmitted.kind()),
        "expected WriterBodiesOmitted for the body on the untyped surface; got {:?}",
        report.losses.iter().map(|l| &l.code).collect::<Vec<_>>()
    );
    let after_scan = crate::test_support::container::scan(&encoded);
    let after_partition = &after_scan
        .blocks
        .iter()
        .find(|block| block.section.name() == Some("Contents/Config-0-Partition"))
        .unwrap()
        .payload;
    let after_graph = Graph::parse(after_partition, &ParasolidFixedLayout);
    let after_spun = after_graph.spun_surfaces();
    assert_eq!(after_spun.len(), 1);
    assert_eq!(after_spun[0].profile_range, before_spun[0].profile_range);
    assert_eq!(after_spun[0].axis.as_raw(), before_spun[0].axis.as_raw());
    assert_eq!(
        after_spun[0].full_revolution,
        before_spun[0].full_revolution
    );

    let regenerated = SldprtCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .unwrap();
    let regen_geom = &regenerated.ir().geometry;
    assert_eq!(regen_geom.bodies.len(), 1);
    assert_eq!(regen_geom.faces.len(), 1);
    let expected_copy = edited
        .geometry
        .curves
        .iter()
        .find(|c| c.id == copy_id)
        .unwrap();
    assert!(
        regen_geom.curves.iter().any(|curve| {
            curve.parameter_range == expected_copy.parameter_range
                && curve.geometry == expected_copy.geometry
        }),
        "regenerated SPUN_SURF profile copy must carry the edited line geometry and original range"
    );
    let spun_body_points = [
        cadmpeg_ir::math::Point3::new(1000.0, 0.0, 0.0),
        cadmpeg_ir::math::Point3::new(2000.0, 0.0, 0.0),
        cadmpeg_ir::math::Point3::new(1000.0, 1000.0, 0.0),
    ];
    for pos in spun_body_points {
        assert!(
            regen_geom
                .points
                .iter()
                .any(|point| point.position().get() == pos),
            "missing SPUN_SURF body point {pos:?}"
        );
    }
    let spun_body_lines = decoded
        .ir()
        .geometry
        .curves
        .iter()
        .filter(|curve| curve.id != copy_id && curve.parameter_range.is_none())
        .filter(|curve| {
            let CurveGeometry::Solved(SolvedCurveGeometry::Line(line)) = &curve.geometry else {
                return false;
            };
            line.origin().get().x < 5000.0
        });
    for original in spun_body_lines {
        assert!(
            regen_geom.curves.iter().any(|curve| {
                curve.parameter_range.is_none() && curve.geometry == original.geometry
            }),
            "original line changed: {}",
            original.id
        );
    }
}

fn renote_offset(
    annotations: &cadmpeg_ir::Annotations,
    id: &str,
    offset: usize,
) -> cadmpeg_ir::Annotations {
    let stated = &annotations.provenance[id];
    let stream = cadmpeg_ir::annotations::StreamHandle::new(
        cadmpeg_ir::StreamName::try_from(stated.stream().to_owned()).unwrap(),
    );
    let mut builder = cadmpeg_ir::AnnotationBuilder::resume(annotations.clone());
    builder.note(
        crate::annotations::native_key(id).unwrap(),
        &stream,
        Some(u64::try_from(offset).unwrap()),
        stated.tag.as_deref(),
    );
    builder.build()
}

fn partition_bytes(image: &[u8]) -> Vec<u8> {
    crate::test_support::container::scan(image)
        .blocks
        .iter()
        .find(|block| block.section.name() == Some("Contents/Config-0-Partition"))
        .unwrap()
        .payload
        .clone()
}

fn changed_byte_indices(before: &[u8], after: &[u8]) -> Vec<usize> {
    assert_eq!(before.len(), after.len());
    before
        .iter()
        .zip(after.iter())
        .enumerate()
        .filter_map(|(index, (a, b))| (a != b).then_some(index))
        .collect()
}

fn decode_body(body: &[u8]) -> (EditableDecodeResult, Vec<u8>) {
    let decoded = EditableDecodeResult::from(
        SldprtCodec
            .decode(
                &mut Cursor::new(native_envelope_fixture(&sldprt_with_body(body))),
                &DecodeOptions::default(),
            )
            .unwrap(),
    );
    let records = crate::source_records(decoded.ir(), decoded.source_fidelity()).unwrap();
    let image = records
        .iter()
        .find(|record| record.id.as_str() == crate::SOURCE_IMAGE_ID)
        .and_then(|record| record.data)
        .unwrap()
        .to_vec();
    (decoded, image)
}

fn edited_line(
    line: &cadmpeg_ir::geometry::analytic::LineCurve,
    origin_y: f64,
) -> cadmpeg_ir::geometry::analytic::LineCurve {
    let mut origin = line.origin().get();
    origin.y = origin_y;
    cadmpeg_ir::geometry::analytic::LineCurve::new(
        cadmpeg_ir::scalar::FinitePoint3::new(origin).unwrap(),
        line.direction(),
    )
}

fn edited_plane(
    plane: &cadmpeg_ir::geometry::analytic::PlaneSurface,
    origin_x: f64,
) -> cadmpeg_ir::geometry::analytic::PlaneSurface {
    let mut origin = plane.origin().get();
    origin.x = origin_x;
    cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
        origin,
        *plane.frame().axis().as_raw(),
        *plane.frame().reference().as_raw(),
    )
    .unwrap()
}

#[test]
fn native_patch_refuses_row_pointing_to_another_node_kind() {
    use cadmpeg_ir::geometry::{
        CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
    };
    use cadmpeg_parasolid::xt::layout_profile::ParasolidFixedLayout;
    use cadmpeg_parasolid::xt::node_kind::NodeKind;
    use cadmpeg_parasolid::xt::topology::Graph;

    let body = triangle_sheet(&[
        Triangle::at(10, [0.0; 3]),
        Triangle::at(210, [10.0, 0.0, 0.0]).on_surface(999),
    ])
    .stream_body();
    let (decoded, image) = decode_body(&body);
    let annotations = &decoded.source_fidelity().annotations;
    let payload = partition_bytes(&image);
    let graph = Graph::parse(&payload, &ParasolidFixedLayout);
    let plane_pos = graph.of_kind(NodeKind::Plane).next().unwrap().pos();
    let line_pos = graph.of_kind(NodeKind::Line).next().unwrap().pos();
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let input = SourceInput::new(&image);
    let source = Some((input.image(&ctx).unwrap(), decoded.ir()));

    let mut line_edited = decoded.ir().clone();
    let line_id = {
        let curve = line_edited
            .geometry
            .curves
            .iter_mut()
            .find(|c| {
                matches!(
                    c.geometry,
                    CurveGeometry::Solved(SolvedCurveGeometry::Line(_))
                )
            })
            .unwrap();
        let CurveGeometry::Solved(SolvedCurveGeometry::Line(line)) = &mut curve.geometry else {
            panic!("expected line");
        };
        *line = edited_line(line, 250.0);
        curve.id.clone()
    };
    let wrong_line_row = renote_offset(annotations, line_id.as_str(), plane_pos);
    assert!(
        super::patch_partition(&line_edited, &wrong_line_row, source, &ctx)
            .unwrap()
            .is_none()
    );

    let mut plane_edited = decoded.ir().clone();
    let plane_id = {
        let surface = plane_edited
            .geometry
            .surfaces
            .iter_mut()
            .find(|s| {
                matches!(
                    s.geometry,
                    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_))
                )
            })
            .unwrap();
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) = &mut surface.geometry
        else {
            panic!("expected plane");
        };
        *plane = edited_plane(plane, 50.0);
        surface.id.clone()
    };
    let wrong_plane_row = renote_offset(annotations, plane_id.as_str(), line_pos);
    assert!(
        super::patch_partition(&plane_edited, &wrong_plane_row, source, &ctx)
            .unwrap()
            .is_none()
    );

    let mut both_edited = decoded.ir().clone();
    {
        let curve = both_edited
            .geometry
            .curves
            .iter_mut()
            .find(|c| c.id == line_id)
            .unwrap();
        let CurveGeometry::Solved(SolvedCurveGeometry::Line(line)) = &mut curve.geometry else {
            panic!("expected line");
        };
        *line = edited_line(line, 250.0);
        let surface = both_edited
            .geometry
            .surfaces
            .iter_mut()
            .find(|s| s.id == plane_id)
            .unwrap();
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) = &mut surface.geometry
        else {
            panic!("expected plane");
        };
        *plane = edited_plane(plane, 50.0);
    }
    assert!(
        super::patch_partition(&both_edited, &wrong_plane_row, source, &ctx)
            .unwrap()
            .is_none()
    );

    let mut nurbs_nodes = triangle_sheet(&[
        Triangle::at(10, [0.0; 3])
            .on_surface(180)
            .with_curves([170, 71, 72]),
        Triangle::at(210, [10.0, 0.0, 0.0]).on_surface(999),
    ]);
    triangle_line(&mut nurbs_nodes, 10, [0.0; 3], 1);
    triangle_line(&mut nurbs_nodes, 10, [0.0; 3], 2);
    nurbs_nodes
        .nurbs_curve(
            170,
            171,
            2,
            &[[0.0, 0.0, 0.0], [0.5, 1.0, 0.0], [1.0, 0.0, 0.0]],
            &[0.0, 1.0],
            &[3, 3],
        )
        .nurbs_surface(
            180,
            181,
            ([1, 1], [2, 2]),
            &[
                [0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [1.0, 0.0, 0.0],
                [1.0, 1.0, 0.5],
            ],
            [&[0.0, 1.0], &[0.0, 1.0]],
            [&[2, 2], &[2, 2]],
        );
    let (ndecoded, nimage) = decode_body(&nurbs_nodes.stream_body());
    let nann = &ndecoded.source_fidelity().annotations;
    let npayload = partition_bytes(&nimage);
    let ngraph = Graph::parse(&npayload, &ParasolidFixedLayout);
    let nline_pos = ngraph.of_kind(NodeKind::Line).next().unwrap().pos();
    let ninput = SourceInput::new(&nimage);
    let nsource = Some((ninput.image(&ctx).unwrap(), ndecoded.ir()));

    let mut nc_edited = ndecoded.ir().clone();
    let nc_id = {
        let curve = nc_edited
            .geometry
            .curves
            .iter_mut()
            .find(|c| {
                matches!(
                    c.geometry,
                    CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(_))
                )
            })
            .unwrap();
        let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) = &mut curve.geometry else {
            panic!("expected nurbs curve");
        };
        nurbs
            .try_map_control_points(|index, pole| {
                let mut p = pole.get();
                if index == 1 {
                    p.y = 2000.0;
                }
                cadmpeg_ir::scalar::FinitePoint3::new(p).ok_or_else(|| {
                    cadmpeg_ir::geometry::nurbs::NurbsError::Structure("non-finite".into())
                })
            })
            .unwrap();
        curve.id.clone()
    };
    let wrong_nc_row = renote_offset(nann, nc_id.as_str(), nline_pos);
    assert!(
        super::patch_partition(&nc_edited, &wrong_nc_row, nsource, &ctx)
            .unwrap()
            .is_none()
    );

    let mut ns_edited = ndecoded.ir().clone();
    let ns_id = {
        let surface = ns_edited
            .geometry
            .surfaces
            .iter_mut()
            .find(|s| {
                matches!(
                    s.geometry,
                    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_))
                )
            })
            .unwrap();
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) = &mut surface.geometry
        else {
            panic!("expected nurbs surface");
        };
        nurbs
            .try_map_control_points(|index, pole| {
                let mut p = pole.get();
                if index == 3 {
                    p.z = 900.0;
                }
                cadmpeg_ir::scalar::FinitePoint3::new(p).ok_or_else(|| {
                    cadmpeg_ir::geometry::nurbs::NurbsError::Structure("non-finite".into())
                })
            })
            .unwrap();
        surface.id.clone()
    };
    let wrong_ns_row = renote_offset(nann, ns_id.as_str(), nline_pos);
    assert!(
        super::patch_partition(&ns_edited, &wrong_ns_row, nsource, &ctx)
            .unwrap()
            .is_none()
    );
}

#[test]
fn native_patch_handles_shared_point_row_edits() {
    use cadmpeg_parasolid::xt::layout_profile::ParasolidFixedLayout;
    use cadmpeg_parasolid::xt::node_kind::NodeKind;
    use cadmpeg_parasolid::xt::topology::Graph;

    let (decoded, image) = decode_body(&untyped_triangle_body());
    let mut stored = decoded.ir().clone();
    let shared_pos = stored.geometry.points[1].position();
    stored.geometry.points[2].set_position(shared_pos);
    let shared_id = stored.geometry.points[1].id.as_str().to_owned();
    let copy_id = stored.geometry.points[2].id.as_str().to_owned();
    let shared_offset = usize::try_from(
        decoded.source_fidelity().annotations.provenance[shared_id.as_str()]
            .offset
            .unwrap(),
    )
    .unwrap();
    let shared_annotations = renote_offset(
        &decoded.source_fidelity().annotations,
        copy_id.as_str(),
        shared_offset,
    );
    let before_payload = partition_bytes(&image);
    let graph = Graph::parse(&before_payload, &ParasolidFixedLayout);
    let xyz_at = graph
        .at_pos(shared_offset)
        .filter(|node| node.kind() == NodeKind::Point)
        .unwrap()
        .point_coordinate_offset()
        .unwrap();
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let input = SourceInput::new(&image);
    let source = Some((input.image(&ctx).unwrap(), &stored));
    let moved_to = |x: f64| {
        let mut p = shared_pos.get();
        p.x = x;
        cadmpeg_ir::scalar::FinitePoint3::new(p).unwrap()
    };

    let mut one_edited = stored.clone();
    one_edited.geometry.points[2].set_position(moved_to(1250.0));
    assert!(
        super::patch_partition(&one_edited, &shared_annotations, source, &ctx)
            .unwrap()
            .is_none()
    );

    let mut diff_edited = stored.clone();
    diff_edited.geometry.points[1].set_position(moved_to(1250.0));
    diff_edited.geometry.points[2].set_position(moved_to(1500.0));
    assert!(
        super::patch_partition(&diff_edited, &shared_annotations, source, &ctx)
            .unwrap()
            .is_none()
    );

    let mut valid_plus_conflict = diff_edited;
    let first = valid_plus_conflict.geometry.points[0].position().get();
    valid_plus_conflict.geometry.points[0].set_position(
        cadmpeg_ir::scalar::FinitePoint3::new(cadmpeg_ir::math::Point3::new(
            first.x + 100.0,
            first.y,
            first.z,
        ))
        .unwrap(),
    );
    assert!(
        super::patch_partition(&valid_plus_conflict, &shared_annotations, source, &ctx)
            .unwrap()
            .is_none()
    );

    let mut both_alike = stored.clone();
    both_alike.geometry.points[1].set_position(moved_to(1250.0));
    both_alike.geometry.points[2].set_position(moved_to(1250.0));
    let (_, patched) = super::patch_partition(&both_alike, &shared_annotations, source, &ctx)
        .unwrap()
        .expect("two records edited to the same value patch in place");
    let changed = changed_byte_indices(&before_payload, &patched);
    assert!(!changed.is_empty());
    assert!(changed.iter().all(|&i| (xyz_at..xyz_at + 24).contains(&i)));
    let regenerated = EditableDecodeResult::from(
        SldprtCodec
            .decode(
                &mut Cursor::new(native_envelope_fixture(&sldprt_with_body(
                    &patched[before_payload.len() - untyped_triangle_body().len()..],
                ))),
                &DecodeOptions::default(),
            )
            .unwrap(),
    );
    assert_eq!(
        regenerated.ir().geometry.points[0],
        decoded.ir().geometry.points[0]
    );
    assert_eq!(
        regenerated.ir().geometry.points[1].position().get().x,
        1250.0
    );
    assert_eq!(
        regenerated.ir().geometry.points[2],
        decoded.ir().geometry.points[2]
    );
    assert_eq!(
        regenerated.ir().geometry.curves,
        decoded.ir().geometry.curves
    );
    assert_eq!(
        regenerated.ir().geometry.surfaces,
        decoded.ir().geometry.surfaces
    );
}

#[test]
fn native_patch_handles_shared_curve_row_edits() {
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_parasolid::xt::layout_profile::ParasolidFixedLayout;
    use cadmpeg_parasolid::xt::node_kind::NodeKind;
    use cadmpeg_parasolid::xt::topology::Graph;

    let body = untyped_triangle_body();
    let (decoded, image) = decode_body(&body);
    let mut stored = decoded.ir().clone();
    let base_idx = stored
        .geometry
        .curves
        .iter()
        .position(|c| {
            matches!(
                c.geometry,
                CurveGeometry::Solved(SolvedCurveGeometry::Line(_))
            )
        })
        .unwrap();
    let copy_idx = stored
        .geometry
        .curves
        .iter()
        .enumerate()
        .position(|(i, c)| {
            i != base_idx
                && matches!(
                    c.geometry,
                    CurveGeometry::Solved(SolvedCurveGeometry::Line(_))
                )
        })
        .unwrap();
    let base_geom = stored.geometry.curves[base_idx].geometry.clone();
    let CurveGeometry::Solved(SolvedCurveGeometry::Line(base_line)) = base_geom.clone() else {
        panic!("expected line");
    };
    stored.geometry.curves[copy_idx].geometry = base_geom;
    stored.geometry.curves[copy_idx].parameter_range =
        Some(cadmpeg_ir::scalar::IncreasingParameterInterval::new([0.0, 500.0]).unwrap());
    let base_id = stored.geometry.curves[base_idx].id.as_str().to_owned();
    let copy_id = stored.geometry.curves[copy_idx].id.as_str().to_owned();
    let shared_offset = usize::try_from(
        decoded.source_fidelity().annotations.provenance[base_id.as_str()]
            .offset
            .unwrap(),
    )
    .unwrap();
    let shared_annotations = renote_offset(
        &decoded.source_fidelity().annotations,
        copy_id.as_str(),
        shared_offset,
    );
    let before_payload = partition_bytes(&image);
    let graph = Graph::parse(&before_payload, &ParasolidFixedLayout);
    let line_node = graph
        .at_pos(shared_offset)
        .filter(|node| node.kind() == NodeKind::Line)
        .unwrap();
    let line_values_range = line_node.end() - 48..line_node.end();
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let input = SourceInput::new(&image);
    let source = Some((input.image(&ctx).unwrap(), &stored));

    let mut one_edited = stored.clone();
    one_edited.geometry.curves[copy_idx].geometry =
        CurveGeometry::Solved(SolvedCurveGeometry::Line(edited_line(&base_line, 250.0)));
    assert!(
        super::patch_partition(&one_edited, &shared_annotations, source, &ctx)
            .unwrap()
            .is_none()
    );

    let mut diff_edited = stored.clone();
    diff_edited.geometry.curves[base_idx].geometry =
        CurveGeometry::Solved(SolvedCurveGeometry::Line(edited_line(&base_line, 250.0)));
    diff_edited.geometry.curves[copy_idx].geometry =
        CurveGeometry::Solved(SolvedCurveGeometry::Line(edited_line(&base_line, 500.0)));
    assert!(
        super::patch_partition(&diff_edited, &shared_annotations, source, &ctx)
            .unwrap()
            .is_none()
    );

    let mut both_alike = stored.clone();
    let target = CurveGeometry::Solved(SolvedCurveGeometry::Line(edited_line(&base_line, 250.0)));
    both_alike.geometry.curves[base_idx].geometry = target.clone();
    both_alike.geometry.curves[copy_idx].geometry = target.clone();
    let (_, patched) = super::patch_partition(&both_alike, &shared_annotations, source, &ctx)
        .unwrap()
        .expect("two curve records edited to the same value patch in place");
    let changed = changed_byte_indices(&before_payload, &patched);
    assert!(!changed.is_empty());
    assert!(changed.iter().all(|&i| line_values_range.contains(&i)));
    let regenerated = EditableDecodeResult::from(
        SldprtCodec
            .decode(
                &mut Cursor::new(native_envelope_fixture(&sldprt_with_body(
                    &patched[before_payload.len() - body.len()..],
                ))),
                &DecodeOptions::default(),
            )
            .unwrap(),
    );
    assert_eq!(regenerated.ir().geometry.curves[base_idx].geometry, target);
    assert_eq!(
        regenerated.ir().geometry.curves[copy_idx],
        decoded.ir().geometry.curves[copy_idx]
    );
    assert_eq!(
        regenerated.ir().geometry.points,
        decoded.ir().geometry.points
    );
    assert_eq!(
        regenerated.ir().geometry.surfaces,
        decoded.ir().geometry.surfaces
    );
}

#[test]
fn native_patch_still_edits_unshared_line_circle_plane_and_nurbs_in_place() {
    use cadmpeg_ir::geometry::{
        CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
    };
    use cadmpeg_parasolid::xt::layout_profile::ParasolidFixedLayout;
    use cadmpeg_parasolid::xt::node_kind::NodeKind;
    use cadmpeg_parasolid::xt::topology::Graph;

    let ctx = cadmpeg_core::decode::test_support::service_decode_context();

    // Unshared line and plane.
    let analytic_body = triangle_sheet(&[
        Triangle::at(10, [0.0; 3]),
        Triangle::at(210, [10.0, 0.0, 0.0]).on_surface(999),
    ])
    .stream_body();
    let (decoded, image) = decode_body(&analytic_body);
    let annotations = &decoded.source_fidelity().annotations;
    let before = partition_bytes(&image);
    let graph = Graph::parse(&before, &ParasolidFixedLayout);
    let input = SourceInput::new(&image);
    let source = Some((input.image(&ctx).unwrap(), decoded.ir()));

    let mut line_ir = decoded.ir().clone();
    let (line_id, new_line) = {
        let curve = line_ir
            .geometry
            .curves
            .iter_mut()
            .find(|c| {
                matches!(
                    c.geometry,
                    CurveGeometry::Solved(SolvedCurveGeometry::Line(_))
                )
            })
            .unwrap();
        let CurveGeometry::Solved(SolvedCurveGeometry::Line(line)) = &mut curve.geometry else {
            panic!("expected line");
        };
        *line = edited_line(line, 12.0);
        (curve.id.clone(), *line)
    };
    let line_off =
        usize::try_from(annotations.provenance[line_id.as_str()].offset.unwrap()).unwrap();
    let line_node = graph
        .at_pos(line_off)
        .filter(|n| n.kind() == NodeKind::Line)
        .unwrap();
    let (_, patched) = super::patch_partition(&line_ir, annotations, source, &ctx)
        .unwrap()
        .expect("unshared line patches in place");
    let changed = changed_byte_indices(&before, &patched);
    assert!(!changed.is_empty());
    assert!(changed
        .iter()
        .all(|&i| (line_node.end() - 48..line_node.end()).contains(&i)));
    let regen = EditableDecodeResult::from(
        SldprtCodec
            .decode(
                &mut Cursor::new(native_envelope_fixture(&sldprt_with_body(
                    &patched[before.len() - analytic_body.len()..],
                ))),
                &DecodeOptions::default(),
            )
            .unwrap(),
    );
    assert!(regen.ir().geometry.curves.iter().any(|c| {
        c.id == line_id && c.geometry == CurveGeometry::Solved(SolvedCurveGeometry::Line(new_line))
    }));
    assert_eq!(regen.ir().geometry.points, decoded.ir().geometry.points);
    assert_eq!(regen.ir().geometry.surfaces, decoded.ir().geometry.surfaces);

    let mut plane_ir = decoded.ir().clone();
    let (plane_id, new_plane) = {
        let surface = plane_ir
            .geometry
            .surfaces
            .iter_mut()
            .find(|s| {
                matches!(
                    s.geometry,
                    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_))
                )
            })
            .unwrap();
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) = &mut surface.geometry
        else {
            panic!("expected plane");
        };
        *plane = edited_plane(plane, 25.0);
        (surface.id.clone(), *plane)
    };
    let plane_off =
        usize::try_from(annotations.provenance[plane_id.as_str()].offset.unwrap()).unwrap();
    let plane_node = graph
        .at_pos(plane_off)
        .filter(|n| n.kind() == NodeKind::Plane)
        .unwrap();
    let (_, patched) = super::patch_partition(&plane_ir, annotations, source, &ctx)
        .unwrap()
        .expect("unshared plane patches in place");
    let changed = changed_byte_indices(&before, &patched);
    assert!(!changed.is_empty());
    assert!(changed
        .iter()
        .all(|&i| (plane_node.end() - 72..plane_node.end()).contains(&i)));
    let regen = EditableDecodeResult::from(
        SldprtCodec
            .decode(
                &mut Cursor::new(native_envelope_fixture(&sldprt_with_body(
                    &patched[before.len() - analytic_body.len()..],
                ))),
                &DecodeOptions::default(),
            )
            .unwrap(),
    );
    assert!(regen.ir().geometry.surfaces.iter().any(|s| {
        s.id == plane_id
            && s.geometry == SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(new_plane))
    }));
    assert_eq!(regen.ir().geometry.points, decoded.ir().geometry.points);
    assert_eq!(regen.ir().geometry.curves, decoded.ir().geometry.curves);

    // Unshared circle beside untyped surface.
    let mut circle_nodes = crate::test_support::parasolid::closed_edge_sheet(70, [1.0, 0.0, 0.0]);
    circle_nodes
        .plane(100, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
        .circle(70, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 1.0)
        .body(1110, 1, 1111, 1112)
        .region(1112, 1110, 1111, (1, 1), b'S')
        .shell(1111, 1110, 1112, 210);
    crate::test_support::parasolid::triangle_face(
        &mut circle_nodes,
        &Triangle::at(210, [10.0, 0.0, 0.0]).on_surface(999),
        1111,
    );
    let circle_body = circle_nodes.stream_body();
    let (cdecoded, cimage) = decode_body(&circle_body);
    let cann = &cdecoded.source_fidelity().annotations;
    let cbefore = partition_bytes(&cimage);
    let cgraph = Graph::parse(&cbefore, &ParasolidFixedLayout);
    let cinput = SourceInput::new(&cimage);
    let csource = Some((cinput.image(&ctx).unwrap(), cdecoded.ir()));
    let mut circle_ir = cdecoded.ir().clone();
    let (circle_id, new_circle) = {
        let curve = circle_ir
            .geometry
            .curves
            .iter_mut()
            .find(|c| {
                matches!(
                    c.geometry,
                    CurveGeometry::Solved(SolvedCurveGeometry::Circle(_))
                )
            })
            .unwrap();
        let CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)) = &mut curve.geometry else {
            panic!("expected circle");
        };
        *circle = cadmpeg_ir::geometry::analytic::CircleCurve::new(
            circle.center(),
            *circle.frame(),
            cadmpeg_ir::scalar::PositiveLength::new(2500.0).unwrap(),
        );
        (curve.id.clone(), *circle)
    };
    let circle_off = usize::try_from(cann.provenance[circle_id.as_str()].offset.unwrap()).unwrap();
    let circle_node = cgraph
        .at_pos(circle_off)
        .filter(|n| n.kind() == NodeKind::Circle)
        .unwrap();
    let (_, cpatched) = super::patch_partition(&circle_ir, cann, csource, &ctx)
        .unwrap()
        .expect("unshared circle patches in place");
    let changed = changed_byte_indices(&cbefore, &cpatched);
    assert!(!changed.is_empty());
    assert!(changed
        .iter()
        .all(|&i| (circle_node.end() - 80..circle_node.end()).contains(&i)));
    let cregen = EditableDecodeResult::from(
        SldprtCodec
            .decode(
                &mut Cursor::new(native_envelope_fixture(&sldprt_with_body(
                    &cpatched[cbefore.len() - circle_body.len()..],
                ))),
                &DecodeOptions::default(),
            )
            .unwrap(),
    );
    assert!(cregen.ir().geometry.curves.iter().any(|c| {
        c.id == circle_id
            && c.geometry == CurveGeometry::Solved(SolvedCurveGeometry::Circle(new_circle))
    }));
    assert_eq!(cregen.ir().geometry.points, cdecoded.ir().geometry.points);
    assert_eq!(
        cregen.ir().geometry.surfaces,
        cdecoded.ir().geometry.surfaces
    );

    // Unshared NURBS curve and surface beside untyped surface.
    let mut nurbs_nodes = triangle_sheet(&[
        Triangle::at(10, [0.0; 3])
            .on_surface(180)
            .with_curves([170, 71, 72]),
        Triangle::at(210, [10.0, 0.0, 0.0]).on_surface(999),
    ]);
    triangle_line(&mut nurbs_nodes, 10, [0.0; 3], 1);
    triangle_line(&mut nurbs_nodes, 10, [0.0; 3], 2);
    nurbs_nodes
        .nurbs_curve(
            170,
            171,
            2,
            &[[0.0, 0.0, 0.0], [0.5, 1.0, 0.0], [1.0, 0.0, 0.0]],
            &[0.0, 1.0],
            &[3, 3],
        )
        .nurbs_surface(
            180,
            181,
            ([1, 1], [2, 2]),
            &[
                [0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [1.0, 0.0, 0.0],
                [1.0, 1.0, 0.5],
            ],
            [&[0.0, 1.0], &[0.0, 1.0]],
            [&[2, 2], &[2, 2]],
        );
    let nurbs_body = nurbs_nodes.stream_body();
    let (ndecoded, nimage) = decode_body(&nurbs_body);
    let nann = &ndecoded.source_fidelity().annotations;
    let nbefore = partition_bytes(&nimage);
    let ninput = SourceInput::new(&nimage);
    let nsource = Some((ninput.image(&ctx).unwrap(), ndecoded.ir()));

    let mut nc_ir = ndecoded.ir().clone();
    let (nc_id, new_nc) = {
        let curve = nc_ir
            .geometry
            .curves
            .iter_mut()
            .find(|c| {
                matches!(
                    c.geometry,
                    CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(_))
                )
            })
            .unwrap();
        let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) = &mut curve.geometry else {
            panic!("expected nurbs curve");
        };
        nurbs
            .try_map_control_points(|index, pole| {
                let mut p = pole.get();
                if index == 1 {
                    p.y = 2000.0;
                }
                cadmpeg_ir::scalar::FinitePoint3::new(p).ok_or_else(|| {
                    cadmpeg_ir::geometry::nurbs::NurbsError::Structure("non-finite".into())
                })
            })
            .unwrap();
        (curve.id.clone(), nurbs.clone())
    };
    let (_, nc_patched) = super::patch_partition(&nc_ir, nann, nsource, &ctx)
        .unwrap()
        .expect("unshared NURBS curve patches in place");
    let nc_changed = changed_byte_indices(&nbefore, &nc_patched);
    assert!(!nc_changed.is_empty());
    assert!(nc_changed.last().unwrap() - nc_changed.first().unwrap() < 8);
    let nc_regen = EditableDecodeResult::from(
        SldprtCodec
            .decode(
                &mut Cursor::new(native_envelope_fixture(&sldprt_with_body(
                    &nc_patched[nbefore.len() - nurbs_body.len()..],
                ))),
                &DecodeOptions::default(),
            )
            .unwrap(),
    );
    assert!(nc_regen.ir().geometry.curves.iter().any(|c| {
        c.id == nc_id
            && c.geometry == CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(new_nc.clone()))
    }));
    assert_eq!(nc_regen.ir().geometry.points, ndecoded.ir().geometry.points);
    assert_eq!(
        nc_regen.ir().geometry.surfaces,
        ndecoded.ir().geometry.surfaces
    );

    let mut ns_ir = ndecoded.ir().clone();
    let (ns_id, new_ns) = {
        let surface = ns_ir
            .geometry
            .surfaces
            .iter_mut()
            .find(|s| {
                matches!(
                    s.geometry,
                    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_))
                )
            })
            .unwrap();
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) = &mut surface.geometry
        else {
            panic!("expected nurbs surface");
        };
        nurbs
            .try_map_control_points(|index, pole| {
                let mut p = pole.get();
                if index == 3 {
                    p.z = 900.0;
                }
                cadmpeg_ir::scalar::FinitePoint3::new(p).ok_or_else(|| {
                    cadmpeg_ir::geometry::nurbs::NurbsError::Structure("non-finite".into())
                })
            })
            .unwrap();
        (surface.id.clone(), nurbs.clone())
    };
    let (_, ns_patched) = super::patch_partition(&ns_ir, nann, nsource, &ctx)
        .unwrap()
        .expect("unshared NURBS surface patches in place");
    let ns_changed = changed_byte_indices(&nbefore, &ns_patched);
    assert!(!ns_changed.is_empty());
    assert!(ns_changed.last().unwrap() - ns_changed.first().unwrap() < 8);
    let ns_regen = EditableDecodeResult::from(
        SldprtCodec
            .decode(
                &mut Cursor::new(native_envelope_fixture(&sldprt_with_body(
                    &ns_patched[nbefore.len() - nurbs_body.len()..],
                ))),
                &DecodeOptions::default(),
            )
            .unwrap(),
    );
    assert!(ns_regen.ir().geometry.surfaces.iter().any(|s| {
        s.id == ns_id
            && s.geometry == SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(new_ns.clone()))
    }));
    assert_eq!(ns_regen.ir().geometry.points, ndecoded.ir().geometry.points);
    assert_eq!(ns_regen.ir().geometry.curves, ndecoded.ir().geometry.curves);
}
