// SPDX-License-Identifier: Apache-2.0

mod free_analytic;
mod wire;

use super::{assert_lossless_and_valid, write_at};
use cadmpeg_test_support::{edit, EditableDecodeResult};

use super::{accepts_non_manifold_write_loss, accepts_procedural_reduction_loss};
use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::geometry::{
    pcurve::{Pcurve, PcurveGeometry, PcurveNurbs, PcurveNurbsPoles},
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, PointId, RegionId, ShellId,
    SurfaceId, VertexId,
};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::report::export::WritePath;
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, Face, Loop, LoopBoundaryRole, Point, Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::CadIr;

use crate::loss::IgesLossCode;
use crate::test_support::test_curves_and_surfaces::{
    circular_arc_file, composite_curve_with_join_gap, conic_arc_file, copious_data_file, line_file,
    nurbs_curve_file,
};
use crate::test_support::test_drawing_and_trimming::{
    explicit_cylinder_seam_file, multi_pcurve_boundary_file,
};
use crate::test_support::test_solids_and_structure::{
    explicit_non_manifold_open_shell_file, explicit_tetrahedron_solid_file,
    explicit_vertex_loop_file, parametrically_bounded_plane_file,
};
use crate::test_support::test_surface_fixtures::{
    bounded_plane_file, bounded_plane_with_resolution_gap_file, composite_ruled_surface_file,
    trimmed_plane_file,
};
use crate::test_support::{beside, decode, plan_at};
use crate::writer::same_float;
use crate::{IgesCodec, IgesVersion};

fn assert_charged(plan: &cadmpeg_ir::codec::write::ExportPlan, code: &str) {
    let losses = &plan.report().losses;
    assert!(
        losses.iter().any(|loss| loss.code.to_string() == code),
        "{code}: {losses:#?}"
    );
}

#[test]
fn encode_regenerates_a_degraded_type_102_as_an_exact_composite_carrier() {
    for version in [IgesVersion::V4_0, IgesVersion::V5_0] {
        let decoded = decode(composite_curve_with_join_gap(0.001_001));
        let plan = plan_at(version, decoded.ir(), None);
        let plan = plan
            .unwrap_or_else(|error| panic!("{version:?} Type 102 semantic plan refused: {error}"));
        let mut written = Vec::new();
        let report = plan.write_to(&mut written).unwrap();
        let round_trip = decode(written);
        assert!(!report.losses.iter().any(|loss| {
            loss.code.taxonomy() == cadmpeg_ir::report::loss::LossTaxonomy::GeometryNotTransferred
        }));
        assert!(
            round_trip
                .ir()
                .native
                .namespace_any("iges")
                .and_then(|namespace| namespace.arenas().get("entities"))
                .is_some_and(|entities| {
                    entities.iter().any(|record| {
                        record.field("entity_type").and_then(|value| value.as_i64()) == Some(102)
                    })
                }),
            "{version:?} output has no Type 102 entity"
        );
        assert!(round_trip
            .ir()
            .native
            .namespace_any("iges")
            .is_some_and(|namespace| {
                namespace.arenas()["entities"].iter().any(|record| {
                    record.field("entity_type").and_then(|value| value.as_i64()) == Some(102)
                        && record.field("label").is_some_and(|label| {
                            crate::test_support::native_bytes(&label).starts_with(b"COMPOSIT")
                        })
                })
            }));
        let validation = cadmpeg_check::validate::validate_neutral(round_trip.ir())
            .expect("validate the neutral model");
        assert!(
            validation.is_ok(),
            "{version:?}: {:#?}",
            validation.findings
        );
    }
}

#[test]
fn encode_regenerates_a_bounded_sheet_with_resolution_tolerances() {
    let decoded = decode(bounded_plane_with_resolution_gap_file());
    let (_, written) = write_at(decoded.ir(), IgesVersion::V5_3);
    let (global, _) =
        crate::test_support::parse_global(&crate::card::scan(&written).unwrap()).unwrap();
    let context = global.length_context().unwrap();
    assert_eq!(context.minimum_resolution_mm(), 0.01);

    let round_trip = decode(written);
    assert_eq!(round_trip.ir().geometry.faces.len(), 1);
    assert_eq!(round_trip.ir().geometry.loops.len(), 1);
    assert_lossless_and_valid(&round_trip);
}

#[test]
fn encode_emits_the_legacy_plane_target_for_4_0_and_5_0() {
    for version in [IgesVersion::V4_0, IgesVersion::V5_0] {
        let mut ir = CadIr::empty();
        ir.geometry.surfaces.push(Surface::new(
            SurfaceId::mint(format!("test:model:surface#{version:?}")).expect("identity grammar"),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                    Point3::new(4.0, 5.0, 6.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    Vector3::new(0.0, 1.0, 0.0),
                )
                .unwrap(),
            )),
        ));
        let plan =
            plan_at(version, &ir, None).unwrap_or_else(|error| panic!("{version:?}: {error}"));
        let mut written = Vec::new();
        let report = plan
            .write_to(&mut written)
            .unwrap_or_else(|error| panic!("{version:?}: {error}"));
        assert!(
            report.losses.is_empty(),
            "{version:?}: {:#?}",
            report.losses
        );

        let decoded = IgesCodec
            .decode(&mut Cursor::new(written), &DecodeOptions::default())
            .unwrap_or_else(|error| panic!("{version:?}: {error}"));
        assert_eq!(decoded.ir().geometry.surfaces.len(), 1, "{version:?}");
        let Some(SolvedSurfaceGeometry::Plane(plane_surface)) =
            decoded.ir().geometry.surfaces[0].geometry.solved()
        else {
            panic!("{version:?}: expected a decoded plane");
        };
        let origin = plane_surface.origin();
        let normal = plane_surface.frame().axis().as_raw();
        let u_axis = plane_surface.frame().reference().as_raw();
        assert!(same_float(origin.x, 4.0), "{version:?}");
        assert!(same_float(origin.y, 5.0), "{version:?}");
        assert!(same_float(origin.z, 6.0), "{version:?}");
        assert_eq!(*normal, Vector3::new(1.0, 0.0, 0.0), "{version:?}");
        assert_eq!(*u_axis, Vector3::new(0.0, 1.0, 0.0), "{version:?}");
        assert!(
            decoded.report().losses.is_empty(),
            "{version:?}: {:#?}",
            decoded.report().losses
        );
        assert!(
            cadmpeg_check::validate::validate_neutral(decoded.ir())
                .expect("validate the neutral model")
                .is_ok(),
            "{version:?}"
        );

        let entities = &decoded.ir().native.namespace_any("iges").unwrap().arenas()["entities"];
        assert!(entities.iter().any(|record| {
            record.field("entity_type").and_then(|value| value.as_i64()) == Some(108)
        }));
        assert!(!entities.iter().any(|record| {
            record.field("entity_type").and_then(|value| value.as_i64()) == Some(190)
        }));
    }
}

#[test]
fn encode_writes_open_shells_before_iges_5_3_as_unjoined_trimmed_surfaces() {
    let decoded = decode(explicit_non_manifold_open_shell_file());
    for version in [IgesVersion::V5_1, IgesVersion::V5_2] {
        let plan = plan_at(version, decoded.ir(), None)
            .unwrap_or_else(|error| panic!("{version:?}: {error}"));
        assert_charged(&plan, "iges/writer.open-shell-unjoined");
        let losses = &plan.report().losses;
        assert!(
            !losses
                .iter()
                .any(|loss| loss.code.to_string() == "iges/writer.face-omitted"),
            "{version:?}: {losses:#?}"
        );
        let mut written = Vec::new();
        plan.write_to(&mut written).unwrap();
        let read = decode(written);
        assert_eq!(read.ir().geometry.faces.len(), 3, "{version:?}");
    }
}

#[test]
fn encode_writes_an_open_shell_beside_a_solid_before_iges_5_3_as_trimmed_surfaces() {
    let cube = cadmpeg_ir::examples::unit_cube().unwrap();
    let ir = beside(
        decode(explicit_non_manifold_open_shell_file()).ir().clone(),
        cube,
    );
    for version in [IgesVersion::V5_1, IgesVersion::V5_2] {
        let plan = plan_at(version, &ir, None).unwrap();
        assert_charged(&plan, "iges/writer.open-shell-unjoined");
        let losses = &plan.report().losses;
        assert!(
            !losses.iter().any(|loss| {
                matches!(
                    loss.code.to_string().as_str(),
                    "iges/writer.face-omitted"
                        | "iges/writer.body-omitted"
                        | "iges/writer.solid-unjoined"
                        | "export/output.empty"
                )
            }),
            "{version:?}: {losses:#?}"
        );
        let mut written = Vec::new();
        plan.write_to(&mut written).unwrap();
        let read = decode(written);
        let geometry = &read.ir().geometry;
        assert_eq!(geometry.faces.len(), 3 + 6, "{version:?}");
        assert_eq!(
            geometry
                .bodies
                .iter()
                .filter(|body| body.kind == BodyKind::Solid)
                .count(),
            1,
            "{version:?}"
        );
    }
}

#[test]
fn encode_regenerates_an_edited_point_from_neutral_ir() {
    let mut ir = CadIr::empty();
    ir.geometry.points.push(Point::new(
        PointId::mint("test:model:point#1").expect("identity grammar"),
        cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(4.0, 5.0, 6.0))
            .expect("a finite position is a point"),
        None,
    ));
    let plan = plan_at(IgesVersion::V5_3, &ir, None).unwrap();
    assert!(matches!(
        plan.report().write_path(),
        WritePath::Synthesized { .. }
    ));
    let mut written = Vec::new();
    let report = plan.write_to(&mut written).unwrap();
    assert!(report.losses.is_empty());
    let scan = crate::card::scan(&written).unwrap();
    crate::test_support::parse_global(&scan).unwrap();
    let global_text = scan
        .section(crate::card::Section::Global)
        .map(|(_, line)| line)
        .flat_map(|line| line.payload.iter().take(72).copied())
        .collect::<Vec<_>>();
    let global_text = String::from_utf8(global_text)
        .expect("generated Global record is ASCII")
        .replace(' ', "");
    assert!(global_text.contains(",6.0000000000000000D0,"));
    assert!(!global_text.contains(",1.0000000000000000D+03,"));

    let decoded = IgesCodec
        .decode(
            &mut Cursor::new(written.as_slice()),
            &DecodeOptions::default(),
        )
        .unwrap();
    assert_eq!(
        decoded.ir().geometry.points[0].position().get(),
        Point3::new(4.0, 5.0, 6.0)
    );
}

#[test]
fn encode_regenerates_a_finite_line_from_neutral_ir() {
    let decoded = decode(line_file(0));
    let (mut ir, _, fidelity) = decoded.into_parts();
    let moved = ir.geometry.points[0].position().get();
    ir.geometry.points[0].set_position(
        cadmpeg_ir::scalar::FinitePoint3::new(cadmpeg_ir::math::Point3::new(
            moved.x + 1.0,
            moved.y,
            moved.z,
        ))
        .expect("a finite position is a point"),
    );
    let plan = plan_at(IgesVersion::V5_3, &ir, Some(&fidelity)).unwrap();
    assert!(matches!(
        plan.report().write_path(),
        WritePath::Synthesized { .. }
    ));
    let mut written = Vec::new();
    let report = plan.write_to(&mut written).unwrap();
    let omitted = report
        .losses
        .iter()
        .filter(|loss| loss.code.to_string() == "export/native.records-omitted")
        .map(|loss| loss.message.as_str())
        .collect::<Vec<_>>();
    assert_eq!(omitted.len(), 3, "{omitted:#?}");
    for (message, arena) in omitted.iter().zip([
        "cards",
        "display_attributes",
        "product_occurrence_expansion",
    ]) {
        assert!(
            message.contains(arena),
            "expected arena {arena:?} in {message:?}"
        );
    }
    let round_trip = IgesCodec
        .decode(
            &mut Cursor::new(written.as_slice()),
            &DecodeOptions::default(),
        )
        .unwrap();
    assert_eq!(round_trip.ir().geometry.curves.len(), 1);
    assert_eq!(round_trip.ir().geometry.edges.len(), 1);
    assert!(matches!(
        round_trip.ir().geometry.curves[0].geometry.solved(),
        Some(SolvedCurveGeometry::Line(_))
    ));
    assert!(round_trip.report().losses.is_empty());
}

#[test]
fn encode_omits_unsupported_curve_geometry_and_names_it() {
    let decoded = decode(line_file(0));
    let (mut ir, _, _) = decoded.into_parts();
    ir.geometry.curves[0].geometry =
        CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None });
    let plan = plan_at(IgesVersion::V5_3, &ir, None).unwrap();
    assert_charged(&plan, "iges/writer.free-geometry-omitted");
}

#[test]
fn encode_writes_an_empty_source_less_model_as_the_empty_file() {
    let ir = CadIr::empty();
    let plan = plan_at(IgesVersion::V5_3, &ir, None).unwrap();
    assert_charged(&plan, "export/output.empty");
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).unwrap();
    let sections = bytes
        .chunks(81)
        .filter_map(|card| card.get(72).copied())
        .collect::<Vec<_>>();
    assert!(sections.contains(&b'S'));
    assert!(sections.contains(&b'G'));
    assert!(sections.contains(&b'T'));
    assert!(!sections.contains(&b'D'));
    assert!(!sections.contains(&b'P'));
    let decoded = decode(bytes);
    assert!(decoded.ir().geometry.bodies.is_empty());
}

#[test]
fn encode_omits_a_native_curve_without_neutral_geometry_and_names_it() {
    let (mut ir, _, _) = decode(line_file(0)).into_parts();
    ir.geometry.curves.clear();
    ir.geometry.edges.clear();
    ir.geometry.vertices.clear();
    ir.geometry.points.clear();
    ir.geometry.bodies.clear();
    ir.geometry.regions.clear();
    ir.geometry.shells.clear();

    let plan = plan_at(IgesVersion::V5_3, &ir, None).unwrap();
    assert_charged(&plan, "export/native.records-omitted");
    assert!(
        plan.report().losses.iter().any(|loss| {
            loss.code.to_string() == "export/native.records-omitted"
                && loss.message.contains("iges:")
        }),
        "{:#?}",
        plan.report().losses
    );
}

#[test]
fn encode_regenerates_supported_analytic_and_spline_curves() {
    let fixtures = [
        ("circle", circular_arc_file()),
        (
            "ellipse",
            conic_arc_file(0, b"104,0.25,0,1,0,0,-1,0,2,0,0,1;"),
        ),
        (
            "hyperbola",
            conic_arc_file(
                2,
                b"104,0.25,0,-0.1111111111111111,0,0,-1,0,2,0,3.086161269630487,3.525603580931404;",
            ),
        ),
        (
            "parabola",
            conic_arc_file(3, b"104,1,0,0,0,-4,0,0,2,1,-2,1;"),
        ),
        ("nurbs", nurbs_curve_file()),
        (
            "polyline",
            copious_data_file(11, b"106,1,2,0,0,0,1,0;", "00000000"),
        ),
    ];
    for (name, bytes) in fixtures {
        let decoded = decode(bytes);
        let plan = plan_at(IgesVersion::V5_3, decoded.ir(), None)
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        let mut written = Vec::new();
        plan.write_to(&mut written)
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        let round_trip = IgesCodec
            .decode(
                &mut Cursor::new(written.as_slice()),
                &DecodeOptions::default(),
            )
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        assert!(
            round_trip.report().losses.is_empty(),
            "{name}: {:?}",
            round_trip.report().losses
        );
        let validation = cadmpeg_check::validate::validate_neutral(round_trip.ir())
            .expect("validate the neutral model");
        assert!(validation.is_ok(), "{name}: {:#?}", validation.findings);
    }
}

#[test]
fn encode_regenerates_planar_and_nurbs_surfaces() {
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.extend([
        Surface::new(
            SurfaceId::mint("test:model:surface#plane").expect("identity grammar"),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                    Point3::new(4.0, 5.0, 6.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .unwrap(),
            )),
        ),
        Surface::new(
            SurfaceId::mint("test:model:surface#nurbs").expect("identity grammar"),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
                NurbsSurface::from_lanes(
                    cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
                        1,
                        vec![0.0, 0.0, 1.0, 1.0],
                        false,
                    ),
                    cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
                        1,
                        vec![0.0, 0.0, 1.0, 1.0],
                        false,
                    ),
                    cadmpeg_ir::geometry::nurbs::NurbsSurfaceLanes::new(
                        vec![
                            vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)],
                            vec![Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 1.0, 0.0)],
                        ],
                        None,
                    ),
                    false,
                )
                .expect("valid test NURBS surface"),
            )),
        ),
    ]);

    let (report, written) = write_at(&ir, IgesVersion::V5_3);
    assert!(report.losses.is_empty(), "{:#?}", report.losses);

    let decoded = decode(written);
    assert_eq!(decoded.ir().geometry.surfaces.len(), 2);
    let plane = decoded
        .ir()
        .geometry
        .surfaces
        .iter()
        .find(|surface| {
            surface.id == SurfaceId::mint("iges:model:surface#D9").expect("identity grammar")
        })
        .unwrap();
    let Some(SolvedSurfaceGeometry::Plane(plane_surface)) = plane.geometry.solved() else {
        panic!("expected a decoded plane");
    };
    let origin = plane_surface.origin();
    let normal = plane_surface.frame().axis().as_raw();
    let u_axis = plane_surface.frame().reference().as_raw();
    assert!((origin.x - 4.0).abs() < 1.0e-10);
    assert!((origin.y - 5.0).abs() < 1.0e-10);
    assert!((origin.z - 6.0).abs() < 1.0e-10);
    assert_eq!(*normal, Vector3::new(0.0, 0.0, 1.0));
    assert_eq!(*u_axis, Vector3::new(1.0, 0.0, 0.0));
    assert_lossless_and_valid(&decoded);
    let entities = &decoded.ir().native.namespace_any("iges").unwrap().arenas()["entities"];
    assert!(entities.iter().any(|record| {
        record.field("entity_type").and_then(|value| value.as_i64()) == Some(190)
    }));
    assert!(entities.iter().any(|record| {
        record.field("entity_type").and_then(|value| value.as_i64()) == Some(128)
    }));
}

#[test]
fn encode_reduces_exact_procedural_carriers_to_solved_geometry() {
    let decoded = decode(composite_ruled_surface_file());
    assert_eq!(decoded.ir().geometry.procedural_surfaces.len(), 1);
    assert_eq!(decoded.ir().geometry.procedural_curves.len(), 2);

    let (report, written) = write_at(decoded.ir(), IgesVersion::V5_3);
    assert!(
        report.losses.iter().any(|loss| {
            loss.code == IgesLossCode::ProceduralReduced.kind()
                && decoded
                    .ir()
                    .geometry
                    .procedural_surfaces
                    .iter()
                    .map(|surface| surface.id.as_str())
                    .chain(
                        decoded
                            .ir()
                            .geometry
                            .procedural_curves
                            .iter()
                            .map(|curve| curve.id.as_str()),
                    )
                    .all(|id| loss.message.contains(id))
        }),
        "{:#?}",
        report.losses
    );
    assert!(
        report.losses.iter().all(
            |loss| accepts_procedural_reduction_loss(loss.code.taxonomy())
                || loss.code == IgesLossCode::WriterSupportEdgeNotRepresented.kind()
                || loss.code == IgesLossCode::WriterSupportGeometryNotRepresented.kind()
        ),
        "{:#?}",
        report.losses
    );
    assert_eq!(
        report
            .losses
            .iter()
            .filter(|loss| loss.code == IgesLossCode::WriterSupportGeometryNotRepresented.kind())
            .count(),
        6
    );

    let support_edge_losses = report
        .losses
        .iter()
        .filter(|loss| loss.code == IgesLossCode::WriterSupportEdgeNotRepresented.kind())
        .collect::<Vec<_>>();
    assert_eq!(support_edge_losses.len(), 2);

    let round_trip = decode(written);
    assert_eq!(round_trip.ir().geometry.surfaces.len(), 1);
    assert!(round_trip.ir().geometry.curves.is_empty());
    assert_lossless_and_valid(&round_trip);
}

#[test]
fn encode_drops_a_cylindrical_face_with_only_a_repeated_seam() {
    let decoded = decode(explicit_cylinder_seam_file());

    let plan = plan_at(IgesVersion::V5_3, decoded.ir(), None).unwrap();
    assert_charged(&plan, "iges/writer.face-omitted");
    assert!(
        plan.report().losses.iter().any(|loss| {
            loss.code == IgesLossCode::WriterFaceOmitted.kind() && loss.message.contains("seam")
        }),
        "{:#?}",
        plan.report().losses
    );
}

#[test]
fn encode_regenerates_a_single_face_trimmed_sheet() {
    let surface_id = SurfaceId::mint("test:model:surface#sheet").expect("identity grammar");
    let body_id = BodyId::mint("test:model:body#sheet").expect("identity grammar");
    let region_id = RegionId::mint("test:model:region#sheet").expect("identity grammar");
    let shell_id = ShellId::mint("test:model:shell#sheet").expect("identity grammar");
    let face_id = FaceId::mint("test:model:face#sheet").expect("identity grammar");
    let loop_id = LoopId::mint("test:model:loop#sheet").expect("identity grammar");
    let positions = [
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(1.0, 0.0, 0.0),
        Point3::new(1.0, 1.0, 0.0),
        Point3::new(0.0, 1.0, 0.0),
    ];
    let point_ids = (0..4)
        .map(|index| {
            PointId::mint(format!("test:model:point#sheet:{index}")).expect("identity grammar")
        })
        .collect::<Vec<_>>();
    let vertex_ids = (0..4)
        .map(|index| {
            VertexId::mint(format!("test:model:vertex#sheet:{index}")).expect("identity grammar")
        })
        .collect::<Vec<_>>();
    let edge_ids = (0..4)
        .map(|index| {
            EdgeId::mint(format!("test:model:edge#sheet:{index}")).expect("identity grammar")
        })
        .collect::<Vec<_>>();
    let curve_ids = (0..4)
        .map(|index| {
            CurveId::mint(format!("test:model:curve#sheet:{index}")).expect("identity grammar")
        })
        .collect::<Vec<_>>();
    let coedge_ids = (0..4)
        .map(|index| {
            CoedgeId::mint(format!("test:model:coedge#sheet:{index}")).expect("identity grammar")
        })
        .collect::<Vec<_>>();
    let pcurve_ids = (0..4)
        .map(|index| {
            PcurveId::mint(format!("test:model:pcurve#sheet:{index}")).expect("identity grammar")
        })
        .collect::<Vec<_>>();
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.push(Surface::new(
        surface_id.clone(),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        )),
    ));
    for (index, position) in positions.into_iter().enumerate() {
        ir.geometry.points.push(Point::new(
            point_ids[index].clone(),
            cadmpeg_ir::scalar::FinitePoint3::new(position).expect("a finite position is a point"),
            None,
        ));
        ir.geometry.vertices.push(Vertex::new(
            vertex_ids[index].clone(),
            point_ids[index].clone(),
        ));
    }
    for index in 0..4 {
        let end = (index + 1) % 4;
        ir.geometry.curves.push(Curve::new(
            curve_ids[index].clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Line(
                cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                    positions[index],
                    positions[index].vector_from(positions[end]),
                )
                .unwrap(),
            )),
        ));
        ir.geometry.edges.push(Edge {
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                vertex_ids[index].clone(),
                vertex_ids[end].clone(),
            )),
            ..Edge::new(
                edge_ids[index].clone(),
                cadmpeg_ir::topology::EdgeCarrier::new(
                    Some(curve_ids[index].clone()),
                    Some([0.0, 1.0]),
                )
                .unwrap(),
            )
        });
        let start = positions[index];
        let end_position = positions[end];
        let pcurve_end = if index == 0 {
            Point2::new(
                start.x.midpoint(end_position.x),
                start.y.midpoint(end_position.y),
            )
        } else {
            Point2::new(end_position.x, end_position.y)
        };
        ir.geometry.pcurves.push(Pcurve {
            id: pcurve_ids[index].clone(),
            geometry: PcurveGeometry::Nurbs {
                nurbs: PcurveNurbs::from_lanes(
                    1,
                    vec![0.0, 0.0, 1.0, 1.0],
                    vec![Point2::new(start.x, start.y), pcurve_end],
                    None,
                    false,
                )
                .expect("valid sheet pcurve"),
            },
            metadata: cadmpeg_ir::geometry::pcurve::PcurveMetadata::general(
                None,
                Some(
                    cadmpeg_ir::scalar::FiniteVector::new([0.0, 1.0])
                        .expect("finite fixture range"),
                ),
                None,
            ),
        });
        let mut pcurve_uses = vec![cadmpeg_ir::topology::PcurveUse {
            isoparametric: Some(false),
            ..cadmpeg_ir::topology::PcurveUse::new(pcurve_ids[index].clone())
        }];
        if index == 0 {
            let midpoint = pcurve_end;
            let split_pcurve_id =
                PcurveId::mint("test:model:pcurve#sheet:split").expect("identity grammar");
            ir.geometry.pcurves.push(Pcurve {
                id: split_pcurve_id.clone(),
                geometry: PcurveGeometry::Nurbs {
                    nurbs: PcurveNurbs::from_lanes(
                        1,
                        vec![0.0, 0.0, 1.0, 1.0],
                        vec![midpoint, Point2::new(end_position.x, end_position.y)],
                        None,
                        false,
                    )
                    .expect("valid split sheet pcurve"),
                },
                metadata: cadmpeg_ir::geometry::pcurve::PcurveMetadata::general(
                    None,
                    Some(
                        cadmpeg_ir::scalar::FiniteVector::new([0.0, 1.0])
                            .expect("finite fixture range"),
                    ),
                    None,
                ),
            });
            pcurve_uses.push(cadmpeg_ir::topology::PcurveUse {
                isoparametric: Some(false),
                ..cadmpeg_ir::topology::PcurveUse::new(split_pcurve_id)
            });
        }
        ir.geometry.coedges.push(Coedge {
            pcurves: pcurve_uses,
            ..Coedge::new(
                coedge_ids[index].clone(),
                loop_id.clone(),
                edge_ids[index].clone(),
                coedge_ids[index].clone(),
                Sense::Forward,
            )
        });
    }
    ir.geometry.loops.push(Loop {
        id: loop_id.clone(),
        face: face_id.clone(),
        boundary: cadmpeg_ir::topology::LoopBoundary::Ring(
            cadmpeg_ir::topology::LoopRing::new(coedge_ids.clone(), Vec::new())
                .expect("valid loop ring"),
        ),
    });
    ir.geometry.faces.push(Face::new(
        face_id.clone(),
        shell_id.clone(),
        surface_id,
        Sense::Forward,
        cadmpeg_ir::topology::FaceLoops::classified(loop_id, Vec::new()),
    ));
    ir.geometry
        .shells
        .push(Shell::new(shell_id.clone(), region_id.clone()));
    ir.geometry
        .regions
        .push(Region::new(region_id, body_id.clone(), vec![shell_id]));
    ir.geometry.bodies.push(Body::new(body_id, BodyKind::Sheet));

    let reversed_order = [
        coedge_ids[3].clone(),
        coedge_ids[2].clone(),
        coedge_ids[1].clone(),
        coedge_ids[0].clone(),
    ];
    let vertex_uses = ir.geometry.loops[0].anchored_vertex_uses().to_vec();
    ir.geometry.loops[0]
        .replace_ring(reversed_order.to_vec(), vertex_uses)
        .expect("reversed loop ring remains valid");
    for coedge_id in &reversed_order {
        let coedge = ir
            .geometry
            .coedges
            .iter_mut()
            .find(|coedge| coedge.id == *coedge_id)
            .unwrap();
        coedge.sense = Sense::Reversed;
    }

    let (report, written) = write_at(&ir, IgesVersion::V5_3);
    assert!(report.losses.is_empty(), "{:#?}", report.losses);
    assert_eq!(report.census.counts.get("102_composite_curve"), Some(&2));
    assert_eq!(
        report.census.counts.get("142_curve_on_parametric_surface"),
        Some(&1)
    );
    assert_eq!(report.census.counts.get("141_boundary"), None);
    assert_eq!(report.census.counts.get("144_trimmed_surface"), Some(&1));

    let decoded = decode(written);
    assert!(decoded
        .ir()
        .geometry
        .bodies
        .iter()
        .any(|body| body.kind == BodyKind::Sheet));
    assert_eq!(decoded.ir().geometry.faces.len(), 1);
    assert_eq!(decoded.ir().geometry.loops.len(), 1);
    assert_eq!(decoded.ir().geometry.coedges.len(), 1);
    assert_eq!(decoded.ir().geometry.pcurves.len(), 1);
    assert_lossless_and_valid(&decoded);
}

#[test]
fn encode_regenerates_decoded_model_curve_bounded_sheet_without_source_bytes() {
    let decoded = decode(bounded_plane_file());
    let (report, written) = write_at(decoded.ir(), IgesVersion::V5_3);
    assert_eq!(report.census.counts.get("143_bounded_surface"), Some(&1));
    let round_trip = decode(written);
    assert_eq!(round_trip.ir().geometry.faces.len(), 1);
    assert_eq!(round_trip.ir().geometry.loops.len(), 1);
    assert_lossless_and_valid(&round_trip);
}

#[test]
fn encode_regenerates_decoded_parametric_bounded_sheet_without_source_bytes() {
    let decoded = decode(parametrically_bounded_plane_file());
    let (report, written) = write_at(decoded.ir(), IgesVersion::V5_3);
    assert_eq!(report.census.counts.get("143_bounded_surface"), Some(&1));
    let round_trip = decode(written);
    assert_eq!(round_trip.ir().geometry.faces.len(), 1);
    assert_eq!(round_trip.ir().geometry.loops.len(), 1);
    assert_eq!(round_trip.ir().geometry.pcurves.len(), 1);
    assert_lossless_and_valid(&round_trip);
}

#[test]
fn encode_declares_topology_preferences_and_hierarchy_consistently() {
    let regenerate = |source: Vec<u8>| {
        let decoded = decode(source);
        let (_, written) = write_at(decoded.ir(), IgesVersion::V5_3);
        decode(written)
    };
    let parameter = |result: &cadmpeg_ir::codec::DecodeResult, entity_type: i64, index: usize| {
        result.ir().native.namespace_any("iges").unwrap().arenas()["entities"]
            .iter()
            .find(|entity| entity.field("entity_type") == Some(entity_type.into()))
            .map(|entity| crate::test_support::native_parameters(result, entity))
            .and_then(|parameters| parameters.as_array().cloned())
            .and_then(|parameters| parameters.get(index).cloned())
            .and_then(|parameter| parameter["value"]["value"].as_i64())
            .expect("generated entity parameter exists")
    };

    let bounded = regenerate(parametrically_bounded_plane_file());
    assert_eq!(parameter(&bounded, 141, 2), 1);

    let trimmed = regenerate(trimmed_plane_file());
    assert_eq!(parameter(&trimmed, 142, 1), 0);
    assert_eq!(parameter(&trimmed, 142, 5), 2);

    let brep = regenerate(explicit_tetrahedron_solid_file());
    let edge_list = brep.ir().native.namespace_any("iges").unwrap().arenas()["entities"]
        .iter()
        .find(|entity| entity.field("entity_type") == Some(504.into()))
        .expect("generated B-rep has an edge list");
    assert_eq!(edge_list.field("subordinate_status"), Some(1.into()));
    assert_eq!(edge_list.field("hierarchy_status"), Some(1.into()));
}

#[test]
fn encode_drops_a_bounded_sheet_with_disagreeing_pcurve_endpoints() {
    let decoded = decode(parametrically_bounded_plane_file());
    let mut decoded = EditableDecodeResult::from(decoded);
    {
        let mut ir = decoded.ir_mut();
        let pcurve = ir.geometry.pcurves.first_mut().unwrap();
        let PcurveGeometry::Nurbs { nurbs } = &mut pcurve.geometry else {
            panic!("decoded bounded-sheet pcurve is not a NURBS carrier");
        };
        nurbs
            .try_map_control_points(|pole_index, point| {
                let mut point = point.get();
                if pole_index == 0 {
                    point.u += 0.25;
                }
                cadmpeg_ir::scalar::FinitePoint2::new(point).ok_or(())
            })
            .unwrap();
    }

    let plan = plan_at(IgesVersion::V5_3, decoded.ir(), None).unwrap();
    assert_charged(&plan, "iges/writer.face-omitted");
    assert!(
        plan.report().losses.iter().any(|loss| {
            loss.code == IgesLossCode::WriterFaceOmitted.kind() && loss.message.contains("pcurve")
        }),
        "{:#?}",
        plan.report().losses
    );
}

#[test]
fn encode_regenerates_decoded_multi_pcurve_bounded_sheet_without_source_bytes() {
    let decoded = decode(multi_pcurve_boundary_file());
    let coedge = decoded
        .ir()
        .geometry
        .coedges
        .iter()
        .find(|coedge| coedge.id.as_str() == "iges:model:coedge#D11:0:0")
        .unwrap_or_else(|| panic!("losses={:#?}", decoded.report().losses));
    assert_eq!(coedge.pcurves.len(), 2);

    let (report, written) = write_at(decoded.ir(), IgesVersion::V5_3);
    assert_eq!(report.census.counts.get("141_boundary"), Some(&1));
    assert_eq!(report.census.counts.get("143_bounded_surface"), Some(&1));

    let round_trip = decode(written);
    assert_eq!(round_trip.ir().geometry.faces.len(), 1);
    assert_eq!(round_trip.ir().geometry.loops.len(), 1);
    assert_eq!(round_trip.ir().geometry.pcurves.len(), 2);
    let round_coedge = round_trip.ir().geometry.coedges.first().unwrap();
    assert_eq!(round_coedge.pcurves.len(), 2);
    assert_lossless_and_valid(&round_trip);
}

#[test]
fn encode_regenerates_a_reversed_multi_pcurve_bounded_sheet() {
    let decoded = decode(multi_pcurve_boundary_file());
    let mut decoded = EditableDecodeResult::from(decoded);
    {
        let mut ir = decoded.ir_mut();
        let coedge = ir.geometry.coedges.first_mut().unwrap();
        coedge.sense = Sense::Reversed;
        coedge.pcurves.reverse();
        let pcurve_ids = coedge
            .pcurves
            .iter()
            .map(|pcurve_use| pcurve_use.pcurve.clone())
            .collect::<Vec<_>>();
        for pcurve_id in pcurve_ids {
            let pcurve = ir
                .geometry
                .pcurves
                .iter_mut()
                .find(|pcurve| pcurve.id == pcurve_id)
                .unwrap();
            let PcurveGeometry::Nurbs { nurbs } = &mut pcurve.geometry else {
                panic!("decoded bounded-sheet pcurve is not a NURBS carrier");
            };
            let mut reversed_points = nurbs.pole_rows().raw_points();
            reversed_points.reverse();
            let reversed_poles =
                PcurveNurbsPoles::from_lanes(reversed_points, nurbs.pole_rows().weights()).unwrap();
            {
                let replacement = reversed_poles;
                edit::replace(nurbs, |previous| {
                    cadmpeg_ir::geometry::pcurve::PcurveNurbs::new(
                        previous.degree(),
                        previous.knots().to_vec(),
                        replacement,
                        previous.periodic(),
                    )
                })
            }
            .unwrap();
        }
    }

    let (report, written) = write_at(decoded.ir(), IgesVersion::V5_3);
    assert_eq!(report.census.counts.get("141_boundary"), Some(&1));
    assert_eq!(report.census.counts.get("143_bounded_surface"), Some(&1));

    let round_trip = decode(written);
    assert_eq!(round_trip.ir().geometry.coedges.len(), 1);
    assert_eq!(round_trip.ir().geometry.coedges[0].sense, Sense::Reversed);
    assert_eq!(round_trip.ir().geometry.coedges[0].pcurves.len(), 2);
    assert_lossless_and_valid(&round_trip);
}

#[test]
fn encode_regenerates_decoded_manifold_brep_without_source_bytes() {
    let decoded = decode(explicit_tetrahedron_solid_file());
    let (report, written) = write_at(decoded.ir(), IgesVersion::V5_3);
    assert!(
        !report.losses.iter().any(|loss| {
            loss.code.to_string() == "export/native.records-omitted"
                && (loss.message.contains("arena `directions`")
                    || loss.message.contains("native topology"))
        }),
        "{:#?}",
        report.losses
    );
    assert_eq!(
        report.census.counts.get("186_manifold_solid_brep"),
        Some(&1)
    );
    assert_eq!(report.census.counts.get("190_pointer_plane"), Some(&4));
    assert_eq!(report.census.counts.get("123_direction"), Some(&8));
    assert_eq!(report.census.counts.get("unknown_entity"), None);
    assert_eq!(report.census.counts.get("502_vertex_list"), Some(&1));
    assert_eq!(report.census.counts.get("504_edge_list"), Some(&1));
    assert_eq!(report.census.counts.get("508_loop"), Some(&4));
    assert_eq!(report.census.counts.get("510_face"), Some(&4));
    assert_eq!(report.census.counts.get("514_shell"), Some(&1));

    let round_trip = decode(written);
    let body = round_trip
        .ir()
        .geometry
        .bodies
        .iter()
        .find(|body| body.kind == BodyKind::Solid)
        .unwrap();
    assert_eq!(body.kind, BodyKind::Solid);
    assert_eq!(round_trip.ir().geometry.faces.len(), 4);
    let topology_edge_ids = round_trip
        .ir()
        .geometry
        .coedges
        .iter()
        .map(|coedge| coedge.edge.clone())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(topology_edge_ids.len(), 6);
    assert_eq!(round_trip.ir().geometry.coedges.len(), 12);
    assert_lossless_and_valid(&round_trip);
}

#[test]
fn encode_orients_a_source_less_brep_pcurve_for_a_reversed_edge_use() {
    let decoded = decode(explicit_tetrahedron_solid_file());
    let mut decoded = EditableDecodeResult::from(decoded);
    let coedge_index = decoded
        .ir()
        .geometry
        .coedges
        .iter()
        .position(|coedge| coedge.sense == Sense::Reversed)
        .unwrap();
    let coedge_id = decoded.ir().geometry.coedges[coedge_index].id.clone();
    let edge_id = decoded.ir().geometry.coedges[coedge_index].edge.clone();
    let edge = decoded
        .ir()
        .geometry
        .edges
        .iter()
        .find(|edge| edge.id == edge_id)
        .unwrap();
    let start = decoded
        .ir()
        .geometry
        .vertices
        .iter()
        .find(|vertex| vertex.id == edge.ends.as_ref().unwrap().start)
        .and_then(|vertex| {
            decoded
                .ir()
                .geometry
                .points
                .iter()
                .find(|point| point.id == vertex.point)
        })
        .unwrap()
        .position()
        .get();
    let end = decoded
        .ir()
        .geometry
        .vertices
        .iter()
        .find(|vertex| vertex.id == edge.ends.as_ref().unwrap().end)
        .and_then(|vertex| {
            decoded
                .ir()
                .geometry
                .points
                .iter()
                .find(|point| point.id == vertex.point)
        })
        .unwrap()
        .position()
        .get();
    let face = decoded
        .ir()
        .geometry
        .faces
        .iter()
        .find(|face| {
            face.loops.stated().any(|loop_id| {
                decoded
                    .ir()
                    .geometry
                    .loops
                    .iter()
                    .find(|loop_| loop_.id == *loop_id)
                    .is_some_and(|loop_| loop_.coedges().contains(&coedge_id))
            })
        })
        .unwrap();
    let surface = decoded
        .ir()
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id == face.surface)
        .unwrap();
    let start_uv = cadmpeg_ir::eval::analytic_surface_parameters(&surface.geometry, start).unwrap();
    let end_uv = cadmpeg_ir::eval::analytic_surface_parameters(&surface.geometry, end).unwrap();
    let pcurve_id = PcurveId::mint("test:model:pcurve#brep:source-less").expect("identity grammar");
    decoded.ir_mut().geometry.pcurves.push(Pcurve {
        id: pcurve_id.clone(),
        geometry: PcurveGeometry::Nurbs {
            nurbs: PcurveNurbs::from_lanes(
                1,
                vec![0.0, 0.0, 1.0, 1.0],
                vec![Point2::from(start_uv), Point2::from(end_uv)],
                None,
                false,
            )
            .expect("valid source-less pcurve"),
        },
        metadata: cadmpeg_ir::geometry::pcurve::PcurveMetadata::general(
            None,
            Some(cadmpeg_ir::scalar::FiniteVector::new([0.0, 1.0]).expect("finite fixture range")),
            None,
        ),
    });
    decoded.ir_mut().geometry.coedges[coedge_index]
        .pcurves
        .push(cadmpeg_ir::topology::PcurveUse {
            isoparametric: Some(false),
            ..cadmpeg_ir::topology::PcurveUse::new(pcurve_id)
        });

    let (report, written) = write_at(decoded.ir(), IgesVersion::V5_3);
    assert_eq!(report.census.counts.get("508_loop"), Some(&4));

    let round_trip = decode(written);
    assert_eq!(round_trip.ir().geometry.pcurves.len(), 1);
    assert!(round_trip
        .ir()
        .geometry
        .coedges
        .iter()
        .any(|coedge| coedge.pcurves.len() == 1));
    assert_lossless_and_valid(&round_trip);
}

#[test]
fn encode_regenerates_decoded_vertex_only_pole_loop_without_source_bytes() {
    let decoded = decode(explicit_vertex_loop_file());
    let (_, written) = write_at(decoded.ir(), IgesVersion::V5_3);

    let round_trip = decode(written);
    assert_eq!(round_trip.ir().geometry.faces.len(), 1);
    assert_eq!(round_trip.ir().geometry.loops.len(), 1);
    let loop_ = &round_trip.ir().geometry.loops[0];
    assert!(loop_.coedges().is_empty());
    assert!(loop_.singular_vertex().is_some());
    assert_lossless_and_valid(&round_trip);
}

#[test]
fn encode_preserves_an_unclassified_brep_loop_without_an_outer_marker() {
    let decoded = decode(explicit_vertex_loop_file());
    let mut decoded = EditableDecodeResult::from(decoded);
    {
        let mut ir = decoded.ir_mut();
        let ids = ir.geometry.faces[0]
            .loops
            .stated()
            .cloned()
            .collect::<Vec<_>>();
        ir.geometry.faces[0].loops = cadmpeg_ir::topology::FaceLoops::unspecified(ids);
    }

    let (_, written) = write_at(decoded.ir(), IgesVersion::V5_3);

    let round_trip = decode(written);
    assert_eq!(
        round_trip
            .ir()
            .geometry
            .faces
            .iter()
            .find(|face| face.id == round_trip.ir().geometry.loops[0].face)
            .map(|face| face.loop_role(&round_trip.ir().geometry.loops[0].id))
            .unwrap_or_default(),
        LoopBoundaryRole::Unspecified
    );
    assert!(
        round_trip.report().losses.is_empty(),
        "{:#?}",
        round_trip.report().losses
    );
}

#[test]
fn encode_declares_the_largest_topology_tolerance_as_minimum_resolution() {
    let decoded = decode(explicit_vertex_loop_file());
    let mut decoded = EditableDecodeResult::from(decoded);
    decoded.ir_mut().geometry.vertices[0].tolerance =
        Some(cadmpeg_ir::scalar::PositiveLength::new(0.25).expect("positive finite tolerance"));

    let (_, written) = write_at(decoded.ir(), IgesVersion::V5_3);
    let (global, _) =
        crate::test_support::parse_global(&crate::card::scan(&written).unwrap()).unwrap();
    let context = global.length_context().unwrap();
    assert_eq!(context.minimum_resolution_mm(), 0.25);

    let round_trip = decode(written);
    assert!(
        round_trip.report().losses.is_empty(),
        "{:#?}",
        round_trip.report().losses
    );
}

#[test]
fn encode_regenerates_decoded_non_manifold_sheet_without_source_bytes() {
    let decoded = decode(explicit_non_manifold_open_shell_file());
    let (report, written) = write_at(decoded.ir(), IgesVersion::V5_3);
    assert!(
        report
            .losses
            .iter()
            .all(|loss| accepts_non_manifold_write_loss(loss.code.taxonomy())),
        "{:#?}",
        report.losses
    );

    let round_trip = decode(written);
    let body = round_trip
        .ir()
        .geometry
        .bodies
        .iter()
        .find(|body| body.kind == BodyKind::Sheet)
        .unwrap();
    let region = round_trip
        .ir()
        .geometry
        .regions
        .iter()
        .find(|region| region.body == body.id)
        .unwrap();
    let shell = round_trip
        .ir()
        .geometry
        .shells
        .iter()
        .find(|shell| shell.id == region.stated_shells().cloned().collect::<Vec<_>>()[0])
        .unwrap();
    assert_eq!(
        round_trip
            .ir()
            .geometry
            .stated_shell_faces(&shell.id)
            .count(),
        3
    );
    let shared_edge = round_trip
        .ir()
        .geometry
        .edges
        .iter()
        .find(|edge| {
            round_trip
                .ir()
                .geometry
                .coedges
                .iter()
                .filter(|coedge| coedge.edge == edge.id)
                .count()
                == 3
        })
        .unwrap();
    let shared_uses = round_trip
        .ir()
        .geometry
        .coedges
        .iter()
        .filter(|coedge| coedge.edge == shared_edge.id)
        .collect::<Vec<_>>();
    assert_eq!(shared_uses.len(), 3);
    let shared_use_ids = shared_uses
        .iter()
        .map(|coedge| coedge.id.clone())
        .collect::<std::collections::BTreeSet<_>>();
    let mut current = shared_uses[0];
    let mut visited = std::collections::BTreeSet::new();
    for _ in 0..3 {
        assert!(visited.insert(current.id.clone()));
        assert!(shared_use_ids.contains(&current.radial_next));
        current = round_trip
            .ir()
            .geometry
            .coedges
            .iter()
            .find(|coedge| coedge.id == current.radial_next)
            .unwrap();
    }
    assert_eq!(current.id, shared_uses[0].id);
    assert_lossless_and_valid(&round_trip);
}

#[test]
fn encode_places_a_brep_outer_loop_first_when_face_storage_is_reordered() {
    let decoded = decode(explicit_non_manifold_open_shell_file());
    let mut decoded = EditableDecodeResult::from(decoded);
    let body = decoded
        .ir()
        .geometry
        .bodies
        .iter()
        .find(|body| body.kind == BodyKind::Sheet)
        .unwrap();
    let region = decoded
        .ir()
        .geometry
        .regions
        .iter()
        .find(|region| region.body == body.id)
        .unwrap();
    let shell_id = region.stated_shells().cloned().collect::<Vec<_>>()[0].clone();
    let shell = decoded
        .ir()
        .geometry
        .shells
        .iter()
        .find(|shell| shell.id == shell_id)
        .unwrap();
    let shell_faces = decoded
        .ir()
        .geometry
        .stated_shell_faces(&shell.id)
        .map(|face| face.id.clone())
        .collect::<Vec<_>>();
    let target_face_id = shell_faces[0].clone();
    let moved_face_id = shell_faces[2].clone();
    let outer_loop_id = decoded
        .ir()
        .geometry
        .faces
        .iter()
        .find(|face| face.id == target_face_id)
        .unwrap()
        .loops
        .stated()
        .next()
        .expect("a decoded face states a loop")
        .clone();
    let moved_loop_id = decoded
        .ir()
        .geometry
        .faces
        .iter()
        .find(|face| face.id == moved_face_id)
        .unwrap()
        .loops
        .stated()
        .next()
        .expect("a decoded face states a loop")
        .clone();

    decoded
        .ir_mut()
        .geometry
        .faces
        .iter_mut()
        .find(|face| face.id == target_face_id)
        .unwrap()
        .loops = cadmpeg_ir::topology::FaceLoops::classified(
        outer_loop_id.clone(),
        vec![moved_loop_id.clone()],
    );
    decoded
        .ir_mut()
        .geometry
        .faces
        .retain(|face| face.id != moved_face_id);
    {
        let mut ir = decoded.ir_mut();
        let moved_loop = ir
            .geometry
            .loops
            .iter_mut()
            .find(|loop_| loop_.id == moved_loop_id)
            .unwrap();
        moved_loop.face = target_face_id;
    }

    let emitted_loop_ids = decoded
        .ir()
        .geometry
        .faces
        .iter()
        .flat_map(|face| face.loops.stated().cloned())
        .collect::<Vec<_>>();
    let outer_loop_index = emitted_loop_ids
        .iter()
        .position(|loop_id| *loop_id == outer_loop_id)
        .unwrap();
    let moved_loop_index = emitted_loop_ids
        .iter()
        .position(|loop_id| *loop_id == moved_loop_id)
        .unwrap();

    let (_, written) = write_at(decoded.ir(), IgesVersion::V5_3);

    let round_trip = decode(written);
    let entities = &round_trip
        .ir()
        .native
        .namespace_any("iges")
        .unwrap()
        .arenas()["entities"];
    let loop_sequences = entities
        .iter()
        .filter(|entity| entity.field("entity_type") == Some(510.into()))
        .count();
    assert_eq!(loop_sequences, 2);
    let loop_sequences = entities
        .iter()
        .filter(|entity| entity.field("entity_type") == Some(508.into()))
        .map(|entity| {
            entity
                .field("directory_sequence")
                .unwrap()
                .as_i64()
                .unwrap()
        })
        .collect::<Vec<_>>();
    let face_parameters = entities
        .iter()
        .filter(|entity| entity.field("entity_type") == Some(510.into()))
        .find_map(|entity| {
            let parameters = crate::test_support::native_parameters(&round_trip, entity);
            let values = parameters.as_array()?;
            (values.get(2)?["value"]["value"].as_i64() == Some(2)).then_some(parameters)
        })
        .unwrap();
    let face = face_parameters.as_array().unwrap();
    assert_eq!(face[3]["value"]["value"].as_i64(), Some(1));
    assert_eq!(
        face[4]["value"]["value"].as_i64(),
        Some(loop_sequences[outer_loop_index])
    );
    assert_eq!(
        face[5]["value"]["value"].as_i64(),
        Some(loop_sequences[moved_loop_index])
    );
    assert!(round_trip.report().losses.is_empty());
    let validation = cadmpeg_check::validate::validate_neutral(round_trip.ir())
        .expect("validate the neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

#[test]
fn faceless_document_with_unowned_pcurve_writes_free_point() {
    let mut ir = CadIr::empty();
    ir.geometry.points.push(Point::new(
        PointId::mint("test:iges:point#free").expect("id"),
        cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(1.0, 2.0, 3.0)).expect("finite"),
        None,
    ));
    let nurbs = PcurveNurbs::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)],
        None,
        false,
    )
    .expect("pcurve nurbs");
    ir.geometry.pcurves.push(Pcurve {
        id: PcurveId::mint("test:iges:pcurve#orphan").expect("id"),
        geometry: PcurveGeometry::Nurbs { nurbs },
        metadata: cadmpeg_ir::geometry::pcurve::PcurveMetadata::general(
            None,
            Some(cadmpeg_ir::scalar::FiniteVector::new([0.0, 1.0]).expect("finite")),
            None,
        ),
    });
    let plan = plan_at(IgesVersion::V5_3, &ir, None).expect("plan");
    let mut output = Vec::new();
    plan.write_to(&mut output).expect("write");
    let round_trip = decode(output);
    let entities = &round_trip
        .ir()
        .native
        .namespace_any("iges")
        .expect("iges native")
        .arenas()["entities"];
    assert!(
        entities
            .iter()
            .any(|entity| entity.field("entity_type").and_then(|v| v.as_i64()) == Some(116)),
        "expected free point as Type 116: {entities:#?}"
    );
}

#[test]
fn global_maximum_coordinate_survives_conic_and_spline_entities() {
    let mut ir = CadIr::empty();
    ir.geometry.points.push(Point::new(
        PointId::mint("test:iges:point#far").expect("id"),
        cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(100.0, 0.0, 0.0)).expect("finite"),
        None,
    ));
    let circle = cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        5.0,
    )
    .expect("circle");
    ir.geometry.curves.push(Curve {
        parameter_range: cadmpeg_ir::scalar::IncreasingParameterInterval::new([
            0.0,
            std::f64::consts::PI,
        ]),
        ..Curve::new(
            CurveId::mint("test:iges:curve#arc").expect("id"),
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)),
        )
    });
    let spline = cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
        None,
        false,
    )
    .expect("nurbs curve");
    ir.geometry.curves.push(Curve {
        parameter_range: cadmpeg_ir::scalar::IncreasingParameterInterval::new([0.0, 1.0]),
        ..Curve::new(
            CurveId::mint("test:iges:curve#spline").expect("id"),
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(spline)),
        )
    });
    let plan = plan_at(IgesVersion::V5_3, &ir, None).expect("plan");
    let mut output = Vec::new();
    plan.write_to(&mut output).expect("write");
    let global_text = output
        .split(|&b| b == b'\n')
        .filter(|line| line.len() >= 73 && line[72] == b'G')
        .flat_map(|line| &line[..72])
        .copied()
        .collect::<Vec<_>>();
    let global_str = std::str::from_utf8(&global_text).expect("ascii global");
    let global_body = global_str
        .strip_prefix("1H,,1H;,")
        .expect("standard delimiters")
        .split(';')
        .next()
        .expect("global record");
    let fields = global_body.split(',').collect::<Vec<_>>();
    // Field 3 is index 0 after stripping fields 1 and 2, so field 20 is index 17.
    let max_coord = fields[17]
        .trim()
        .replace(['D', 'd'], "E")
        .parse::<f64>()
        .expect("Global field 20");
    assert!(
        max_coord >= 100.0,
        "expected Global field 20 >= 100.0, got {max_coord}"
    );
}

#[test]
fn procedural_revolution_writes_composite_generatrix_as_type_102() {
    use cadmpeg_ir::geometry::analytic::{HyperbolaCurve, LineCurve};
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use cadmpeg_ir::geometry::surface_payloads::RevolutionSurfaceConstruction;
    use cadmpeg_ir::geometry::{
        CompositeCurveSegment, CompositeCurveTransition, ProceduralSurface,
    };
    use cadmpeg_ir::ids::ProceduralSurfaceId;
    use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};

    let mut ir = CadIr::empty();
    let line_id = CurveId::mint("test:iges:curve#line").expect("id");
    let hyp_id = CurveId::mint("test:iges:curve#hyp").expect("id");
    let comp_id = CurveId::mint("test:iges:curve#comp").expect("id");
    let rev_id = ProceduralSurfaceId::mint("test:iges:procedural#rev").expect("id");
    let surf_id = SurfaceId::mint("test:iges:surface#rev").expect("id");

    ir.geometry.curves.push(Curve {
        parameter_range: cadmpeg_ir::scalar::IncreasingParameterInterval::new([0.0, 1.0]),
        ..Curve::new(
            line_id.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Line(LineCurve::new(
                FinitePoint3::new(Point3::new(2.0, 0.0, 0.0)).unwrap(),
                UnitVector3::normalized(Vector3::new(0.0, 0.0, 1.0)).unwrap(),
            ))),
        )
    });
    let hyperbola = HyperbolaCurve::try_new(
        Point3::new(1.0, 0.0, 1.0),
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::new(1.0, 0.0, 0.0),
        1.0,
        1.0,
    )
    .expect("hyperbola");
    ir.geometry.curves.push(Curve {
        parameter_range: cadmpeg_ir::scalar::IncreasingParameterInterval::new([0.0, 0.5]),
        ..Curve::new(
            hyp_id.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Hyperbola(hyperbola)),
        )
    });
    ir.geometry.curves.push(Curve::new(
        comp_id.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Composite {
            segments: vec![
                CompositeCurveSegment {
                    curve: line_id,
                    same_sense: true,
                    transition: CompositeCurveTransition::Continuous,
                },
                CompositeCurveSegment {
                    curve: hyp_id,
                    same_sense: true,
                    transition: CompositeCurveTransition::Continuous,
                },
            ]
            .try_into()
            .expect("two segments"),
            self_intersect: None,
        }),
    ));
    let axis = (
        FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
        UnitVector3::normalized(Vector3::new(0.0, 0.0, 1.0)).unwrap(),
    );
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        rev_id.clone(),
        ProceduralSurfaceDefinition::Revolution(
            RevolutionSurfaceConstruction::try_new(
                comp_id,
                axis,
                [0.0, std::f64::consts::FRAC_PI_2],
                None,
                Some([0.0, 1.5]),
                false,
                None,
            )
            .expect("revolution"),
        ),
        None,
    ));
    ir.geometry.surfaces.push(Surface::new(
        surf_id,
        SurfaceGeometry::Procedural {
            construction: rev_id,
            cache: None,
        },
    ));
    let plan = plan_at(IgesVersion::V5_3, &ir, None).expect("plan");
    let mut output = Vec::new();
    let report = plan.write_to(&mut output).expect("write");
    assert!(
        !report
            .losses
            .iter()
            .any(|loss| loss.code == IgesLossCode::WriterFreeGeometryOmitted.kind()),
        "expected revolution with composite generatrix to be written: {:#?}",
        report.losses
    );
    let round_trip = decode(output);
    let entities = &round_trip
        .ir()
        .native
        .namespace_any("iges")
        .expect("iges native")
        .arenas()["entities"];
    assert!(
        entities
            .iter()
            .any(|e| e.field("entity_type").and_then(|v| v.as_i64()) == Some(120)),
        "expected Type 120: {entities:#?}"
    );
    assert!(
        entities
            .iter()
            .any(|e| e.field("entity_type").and_then(|v| v.as_i64()) == Some(102)),
        "expected Type 102: {entities:#?}"
    );
}

mod curves;
mod region_and_surface;
