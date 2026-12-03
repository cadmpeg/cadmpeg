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
use crate::test_support::parasolid::bridge;
use crate::test_support::parasolid::coedge;
use crate::test_support::parasolid::compact_counted_nurbs_surface_carrier;
use crate::test_support::parasolid::edge_use;
use crate::test_support::parasolid::line_carrier;
use crate::test_support::parasolid::loop_head;
use crate::test_support::parasolid::nurbs_curve_carrier;
use crate::test_support::parasolid::nurbs_surface_carrier_with_terminal_knot_slot;
use crate::test_support::parasolid::parasolid_with_body;
use crate::test_support::parasolid::triangle_body;
use crate::test_support::parasolid::vertex_use;
use crate::test_support::parasolid::world_point;
use crate::test_support::parasolid::DIRTY_TERMINAL_KNOT;
use crate::writer::SourceInput;
use crate::SldprtCodec;

#[test]
fn native_patch_edits_compact_counted_nurbs_surface_arrays() {
    use cadmpeg_ir::geometry::SolvedSurfaceGeometry;

    let mut bytes = compact_counted_nurbs_surface_carrier(180, 181, 10);
    let carrier = crate::brep::spline::scan_surface_carriers(&bytes, &mut Vec::new())
        .remove(&180)
        .expect("compact NURBS carrier");
    let Some(SolvedSurfaceGeometry::Nurbs(old)) = carrier.geometry.solved() else {
        panic!("compact NURBS surface");
    };
    let mut new = old.clone();
    let target = new.v_count() + 1;
    new.try_map_control_points(|index, pole| {
        let mut pole = pole.get();
        if index == target {
            pole.z = 750.0;
        }
        cadmpeg_ir::features::geometry::FinitePoint3::new(pole).ok_or_else(|| {
            cadmpeg_ir::geometry::nurbs::NurbsError::Structure(
                "control_points contains a non-finite point".into(),
            )
        })
    })
    .unwrap();
    edit::replace(&mut new, |previous| {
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
    edit::replace(&mut new, |previous| {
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
    let dirty_slots = [
        f64::from_bits(0x7ff8_0000_0000_0001).to_be_bytes(),
        f64::from_bits(0x7ff8_0000_0000_0002).to_be_bytes(),
    ];

    crate::brep::spline::patch_nurbs_surface(&mut bytes, 0, old, &new, 0.001)
        .expect("compact NURBS patch fits policy")
        .expect("compact NURBS patch");

    let patched = crate::brep::spline::scan_surface_carriers(&bytes, &mut Vec::new())
        .remove(&180)
        .expect("patched compact NURBS carrier");
    let Some(SolvedSurfaceGeometry::Nurbs(patched)) = patched.geometry.solved() else {
        panic!("patched compact NURBS surface");
    };
    assert_eq!(patched, &new);
    for dirty in dirty_slots {
        assert_eq!(
            bytes
                .windows(dirty.len())
                .filter(|window| *window == dirty)
                .count(),
            2
        );
    }
}

#[test]
fn native_patch_edits_nurbs_carriers_beside_untyped_surfaces() {
    use cadmpeg_ir::geometry::{
        CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
    };

    let mut body = triangle_body();
    let bridge_offset = body.windows(2).position(|w| w == [0x00, 0x0e]).unwrap();
    body[bridge_offset + 26..bridge_offset + 28].copy_from_slice(&180u16.to_be_bytes());
    let edge = body.windows(2).position(|w| w == [0x00, 0x10]).unwrap();
    body[edge + 24..edge + 26].copy_from_slice(&170u16.to_be_bytes());
    body.extend(nurbs_curve_carrier(170, 171));
    body.extend(nurbs_surface_carrier_with_terminal_knot_slot(180, 181, 10));
    body.extend(bridge(210, 220, 999));
    body.extend(loop_head(220, 230, 210));
    body.extend(coedge(230, 220, 231, 250, 0, 240, false));
    body.extend(coedge(231, 220, 232, 251, 0, 241, false));
    body.extend(coedge(232, 220, 230, 252, 0, 242, false));
    body.extend(edge_use(240, 0));
    body.extend(edge_use(241, 0));
    body.extend(edge_use(242, 0));
    body.extend(vertex_use(250, 260));
    body.extend(vertex_use(251, 261));
    body.extend(vertex_use(252, 262));
    body.extend(world_point(260, [10.0, 0.0, 0.0]));
    body.extend(world_point(261, [11.0, 0.0, 0.0]));
    body.extend(world_point(262, [10.0, 1.0, 0.0]));

    crate::test_support::parasolid::complete_fixture_vertex_owners(&mut body);
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&body)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = EditableDecodeResult::from(decoded);
    let (expected_curve, expected_surface) = {
        let mut ir_edit = decoded.ir_mut();
        let curve = ir_edit
            .geometry
            .curves
            .iter_mut()
            .find_map(|curve| match &mut curve.geometry {
                CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) => Some(nurbs),
                _ => None,
            })
            .unwrap();
        curve
            .try_map_control_points(|index, point| {
                let mut point = point.get();
                if index == 1 {
                    point.y = 1_500.0;
                }
                cadmpeg_ir::features::geometry::FinitePoint3::new(point).ok_or_else(|| {
                    cadmpeg_ir::geometry::nurbs::NurbsError::Structure(
                        "control_points contains a non-finite point".into(),
                    )
                })
            })
            .unwrap();
        curve
            .edit_knots(|knots| {
                knots[3..].fill(2.0);
            })
            .unwrap();
        let expected_curve = curve.clone();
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
                cadmpeg_ir::features::geometry::FinitePoint3::new(pole).ok_or_else(|| {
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
        let expected_surface = surface.clone();
        (expected_curve, expected_surface)
    };

    let mut encoded = Vec::new();
    crate::test_support::plan_fixture_write_with_native_envelope(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut encoded,
    )
    .unwrap();
    assert!(crate::test_support::container::scan(&encoded)
        .blocks
        .iter()
        .flat_map(|block| block.ps_streams.iter())
        .any(|stream| stream
            .payload
            .windows(DIRTY_TERMINAL_KNOT.len())
            .any(|window| { window == DIRTY_TERMINAL_KNOT })));
    let regenerated = SldprtCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .unwrap();

    assert!(regenerated.ir().geometry.curves.iter().any(
        |curve| matches!(&curve.geometry, CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(value)) if value == &expected_curve)
    ));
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

/// A triangle on an untyped surface whose three corner points the native
/// patch writes in place.
fn untyped_triangle_body() -> Vec<u8> {
    let mut body = Vec::new();
    body.extend(bridge(10, 20, 999));
    body.extend(loop_head(20, 30, 10));
    body.extend(coedge(30, 20, 31, 50, 0, 40, false));
    body.extend(coedge(31, 20, 32, 51, 0, 41, false));
    body.extend(coedge(32, 20, 30, 52, 0, 42, false));
    body.extend(edge_use(40, 0));
    body.extend(edge_use(41, 0));
    body.extend(edge_use(42, 0));
    body.extend(vertex_use(50, 60));
    body.extend(vertex_use(51, 61));
    body.extend(vertex_use(52, 62));
    body.extend(world_point(60, [0.0, 0.0, 0.0]));
    body.extend(world_point(61, [1.0, 0.0, 0.0]));
    body.extend(world_point(62, [0.0, 1.0, 0.0]));
    crate::test_support::parasolid::complete_fixture_vertex_owners(&mut body);
    body
}

#[test]
fn native_patch_edits_points_without_dropping_untyped_surfaces() {
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};

    let body = untyped_triangle_body();
    let deltas = parasolid_with_body(
        "deltas body",
        "SCH_SW_33103_11000",
        &line_carrier(800, [0.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
    );
    let mut source = sldprt_with_body(&body);
    source.extend(make_block(0x21, "Contents/Config-0-Deltas", &deltas));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let mut decoded = EditableDecodeResult::from(decoded);
    let moved = decoded.ir_mut().geometry.points[1].position().get();
    decoded.ir_mut().geometry.points[1].set_position(
        cadmpeg_ir::features::geometry::FinitePoint3::new(cadmpeg_ir::math::Point3::new(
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
    let source = Some(input.image(&ctx).unwrap());
    let mut moved = decoded.ir().clone();
    let point = &mut moved.geometry.points[1];
    let position = point.position().get();
    point.set_position(
        cadmpeg_ir::features::geometry::FinitePoint3::new(cadmpeg_ir::math::Point3::new(
            1_250.0, position.y, position.z,
        ))
        .expect("a finite position is a point"),
    );
    let id = point.id.as_str().to_owned();
    let stated = annotations.provenance[id.as_str()].clone();
    assert!(stated.offset.is_some());
    assert!(
        super::patch_partition(&moved, annotations, source, 0.001, &ctx)
            .unwrap()
            .is_some()
    );

    // A point the decoder built has no provenance, or a stream and no
    // position: the patch declines and the writer rebuilds the BREP.
    let mut unnoted = annotations.clone();
    unnoted.provenance.remove(id.as_str());
    assert!(
        super::patch_partition(&moved, &unnoted, source, 0.001, &ctx)
            .unwrap()
            .is_none()
    );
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
    assert!(
        super::patch_partition(&moved, &unplaced, source, 0.001, &ctx)
            .unwrap()
            .is_none()
    );
}

#[test]
fn native_patch_edits_analytic_carriers_beside_untyped_surfaces() {
    use cadmpeg_ir::geometry::{
        CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
    };

    let mut body = triangle_body();
    body.extend(line_carrier(70, [0.0, 0.0, 0.0], [1.0, 0.0, 0.0]));
    body.extend(edge_use(40, 70));
    body.extend(bridge(210, 220, 999));
    body.extend(loop_head(220, 230, 210));
    body.extend(coedge(230, 220, 231, 250, 0, 240, false));
    body.extend(coedge(231, 220, 232, 251, 0, 241, false));
    body.extend(coedge(232, 220, 230, 252, 0, 242, false));
    body.extend(edge_use(240, 0));
    body.extend(edge_use(241, 0));
    body.extend(edge_use(242, 0));
    body.extend(vertex_use(250, 260));
    body.extend(vertex_use(251, 261));
    body.extend(vertex_use(252, 262));
    body.extend(world_point(260, [10.0, 0.0, 0.0]));
    body.extend(world_point(261, [11.0, 0.0, 0.0]));
    body.extend(world_point(262, [10.0, 1.0, 0.0]));

    crate::test_support::parasolid::complete_fixture_vertex_owners(&mut body);
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&body)),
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
            unreachable!()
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
            unreachable!()
        };
        let direction = line_curve.direction();
        let mut origin = line_curve.origin().get();
        origin.y = 12.0;
        let origin = cadmpeg_ir::features::geometry::FinitePoint3::new(origin).unwrap();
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

    let mut body = Vec::new();
    body.extend(bridge(10, 20, 999));
    body.extend(loop_head(20, 30, 10));
    body.extend(coedge(30, 20, 31, 50, 0, 40, false));
    body.extend(coedge(31, 20, 32, 51, 0, 41, false));
    body.extend(coedge(32, 20, 30, 52, 0, 42, false));
    body.extend(edge_use(40, 0));
    body.extend(edge_use(41, 0));
    body.extend(edge_use(42, 0));
    body.extend(vertex_use(50, 60));
    body.extend(vertex_use(51, 61));
    body.extend(vertex_use(52, 62));
    body.extend(world_point(60, [0.0, 0.0, 0.0]));
    body.extend(world_point(61, [1.0, 0.0, 0.0]));
    body.extend(world_point(62, [0.0, 1.0, 0.0]));
    crate::test_support::parasolid::complete_fixture_vertex_owners(&mut body);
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
    let brep_hash = crate::decode::brep_local_sha256(&ctx, decoded.ir()).unwrap();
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
        crate::decode::brep_local_sha256(&ctx, decoded.ir()).unwrap(),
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

    let mut body = triangle_body();
    body.extend(edge_use(40, 999));
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&body)),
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
        cadmpeg_ir::features::geometry::FinitePoint3::new(cadmpeg_ir::math::Point3::new(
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

/// A Parasolid stream whose header states a body offset past the bytes the
/// extractor gives it: a second `PS\0\0` signature stands inside this stream's
/// own description, so the extracted payload ends before the header does.
/// `crate::brep::graph::decode_bodies` refuses it by name.
fn deltas_stream_whose_header_overruns_its_payload() -> Vec<u8> {
    const SCHEMA: &[u8] = b"SCH_SW_33103_11000";
    let mut nested = Vec::new();
    nested.extend_from_slice(b"PS\0\0");
    nested.extend_from_slice(&6u16.to_be_bytes());
    nested.extend_from_slice(b"deltas");
    nested.extend_from_slice(&[0x00, 0x00]);
    nested.push(u8::try_from(SCHEMA.len()).expect("length fits u8"));
    nested.extend_from_slice(SCHEMA);

    let mut description = b"deltas ".to_vec();
    description.extend_from_slice(&nested);

    let mut payload = Vec::new();
    payload.extend_from_slice(b"PS\0\0");
    payload.extend_from_slice(
        &(u16::try_from(description.len()).expect("length fits u16")).to_be_bytes(),
    );
    payload.extend_from_slice(&description);
    payload.extend_from_slice(&[0x00, 0x00]);
    payload.push(u8::try_from(SCHEMA.len()).expect("length fits u8"));
    payload.extend_from_slice(SCHEMA);
    payload.extend_from_slice(&[0u8; 8]);
    payload
}

#[test]
fn native_patch_refuses_a_baseline_its_own_decoder_refuses() {
    let mut body = Vec::new();
    body.extend(bridge(10, 20, 999));
    body.extend(loop_head(20, 30, 10));
    body.extend(coedge(30, 20, 31, 50, 0, 40, false));
    body.extend(coedge(31, 20, 32, 51, 0, 41, false));
    body.extend(coedge(32, 20, 30, 52, 0, 42, false));
    body.extend(edge_use(40, 0));
    body.extend(edge_use(41, 0));
    body.extend(edge_use(42, 0));
    body.extend(vertex_use(50, 60));
    body.extend(vertex_use(51, 61));
    body.extend(vertex_use(52, 62));
    body.extend(world_point(60, [0.0, 0.0, 0.0]));
    body.extend(world_point(61, [1.0, 0.0, 0.0]));
    body.extend(world_point(62, [0.0, 1.0, 0.0]));

    crate::test_support::parasolid::complete_fixture_vertex_owners(&mut body);
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&body)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = EditableDecodeResult::from(decoded);
    let moved = decoded.ir_mut().geometry.points[1].position().get();
    decoded.ir_mut().geometry.points[1].set_position(
        cadmpeg_ir::features::geometry::FinitePoint3::new(cadmpeg_ir::math::Point3::new(
            1_250.0, moved.y, moved.z,
        ))
        .expect("a finite position is a point"),
    );

    // The retained baseline carries a deltas site beside the partition the
    // patch route edits. Both sites join the baseline decode.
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
                cadmpeg_ir::source_fidelity::RetainedBytes::Inline { data: image },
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
fn partition_graph_comparison_includes_pcurve_geometry_and_face_colours() {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let pcurve = cadmpeg_ir::geometry::pcurve::Pcurve {
        id: "test:model:pcurve#patch".try_into().unwrap(),
        geometry: cadmpeg_ir::geometry::pcurve::PcurveGeometry::Line(
            cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                cadmpeg_ir::math::Point2::new(0.0, 0.0),
                cadmpeg_ir::math::Point2::new(1.0, 0.0),
            )
            .unwrap(),
        ),
        metadata: cadmpeg_ir::geometry::pcurve::PcurveMetadata::default(),
    };
    ir.geometry.pcurves.push(pcurve);
    let native = crate::brep::graph::Brep {
        bodies: ir.geometry.bodies.clone(),
        regions: ir.geometry.regions.clone(),
        shells: ir.geometry.shells.clone(),
        faces: ir.geometry.faces.clone(),
        loops: ir.geometry.loops.clone(),
        coedges: ir.geometry.coedges.clone(),
        edges: ir.geometry.edges.clone(),
        vertices: ir.geometry.vertices.clone(),
        points: ir.geometry.points.clone(),
        surfaces: ir.geometry.surfaces.clone(),
        curves: ir.geometry.curves.clone(),
        pcurves: ir.geometry.pcurves.clone(),
        ..crate::brep::graph::Brep::default()
    };
    assert!(super::same_graph(&ir, &native));
    let baseline = ir.clone();
    ir.geometry.pcurves[0].geometry = cadmpeg_ir::geometry::pcurve::PcurveGeometry::Line(
        cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
            cadmpeg_ir::math::Point2::new(2.0, 0.0),
            cadmpeg_ir::math::Point2::new(1.0, 0.0),
        )
        .unwrap(),
    );
    assert!(!super::same_graph(&ir, &native));
    ir = baseline;
    ir.geometry.faces[0].color =
        Some(cadmpeg_ir::topology::Color::new(0.2, 0.3, 0.4, 1.0).unwrap());
    assert!(!super::same_graph(&ir, &native));
}

#[test]
fn native_partition_patch_refuses_changed_face_colours_and_pcurves() {
    let mut body = triangle_body();
    body.extend(edge_use(40, 999));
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
    let source = Some(input.image(&ctx).unwrap());
    assert!(
        super::patch_partition(decoded.ir(), annotations, source, 0.001, &ctx)
            .unwrap()
            .is_some()
    );
    let mut changed = decoded.ir().clone();
    changed.geometry.faces[0].color =
        Some(cadmpeg_ir::topology::Color::new(0.2, 0.3, 0.4, 1.0).unwrap());
    let error = super::patch_partition(&changed, annotations, source, 0.001, &ctx).unwrap_err();
    assert!(error
        .to_string()
        .contains("cannot write changed face colours"));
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
    let error = super::patch_partition(&changed, annotations, source, 0.001, &ctx).unwrap_err();
    assert!(error
        .to_string()
        .contains("cannot write changed pcurve geometry or metadata"));
}

/// Each pass of one write patches against the partition the first pass
/// decoded: passes after the first charge the session no further entities.
#[test]
fn every_pass_of_a_write_patches_against_one_partition_decode() {
    let mut body = triangle_body();
    body.extend(edge_use(40, 999));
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
        let source = input.as_ref().map(|input| input.image(&ctx)).transpose()?;
        (0..count)
            .map(|_| {
                super::patch_partition(decoded.ir(), annotations, source, 0.001, &ctx)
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
