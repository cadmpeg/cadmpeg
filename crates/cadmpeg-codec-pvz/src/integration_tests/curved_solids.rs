// SPDX-License-Identifier: Apache-2.0
//! Code-built closed solids with curved, B-spline, singular, and nested
//! faces, decoded through the codec and measured in model space.
//!
//! Expected volumes and areas come from the solid dimensions of
//! [`crate::test_support::solids`], in millimetres.

use std::collections::BTreeMap;
use std::f64::consts::PI;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::ShellId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::check::Check;
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::topology::{BodyKind, EdgeCarrier, FaceLoops};
use cadmpeg_ir::CadIr;
use cadmpeg_measure::report::BodyMeasures;
use cadmpeg_measure::value::Quantity;
use cadmpeg_measure::{MeasureInput, MeasureOptions, Measurer, Selection, SurfaceKind};

use super::decode;
use crate::loss::PvzLossCode;
use crate::test_support::exact::CUBE_SIZE;
use crate::test_support::solids::{
    cone_stream, cylinder_stream, holed_block, nested_cubes, polyhedron_stream, PlanarCarrier,
    BLOCK_SIDE, BLOCK_THICKNESS, HEIGHT, HOLE_SIDE, RADIUS,
};
use crate::test_support::{cube_package, solid_package};
use cadmpeg_test_support::losses::loss_kinds;

/// Neutral millimetres per stream metre (§8.21).
const MM: f64 = 1000.0;
const MEASURE_RELATIVE_FLOOR: f64 = 1.0e-9;

fn decode_clean(bytes: &[u8], exact: &[PvzLossCode]) -> CadIr {
    let result = decode(bytes);
    let mut expected = vec![
        PvzLossCode::StructureBoundsNotTransferred.kind(),
        PvzLossCode::AttributeAppearanceTail.kind(),
    ];
    expected.extend(exact.iter().map(|code| code.kind()));
    let codes = loss_kinds(&result);
    assert_eq!(codes.len(), expected.len(), "{codes:?}");
    assert!(
        expected.iter().all(|code| codes.contains(code)),
        "{codes:?}"
    );
    assert!(result.report().geometry_transferred());
    let report = cadmpeg_check::validate::validate_neutral(result.ir()).unwrap();
    let serious: Vec<_> = report
        .findings
        .iter()
        .filter(|finding| finding.severity >= Severity::Warning)
        .collect();
    assert!(serious.is_empty(), "{serious:?}");
    result.ir().clone()
}

fn measured_solid(ir: &CadIr) -> BodyMeasures {
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.geometry.bodies[0].kind, BodyKind::Solid);
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let ctx = DecodeContext::for_loaded_input(&arena, &policy, 0).unwrap();
    let input = MeasureInput {
        ir,
        fidelity: None,
        geometry_transferred: true,
    };
    let report = Measurer::new(input, MeasureOptions::default())
        .measure(&ctx, &Selection::default())
        .unwrap();
    let orientation: Vec<_> = cadmpeg_measure::findings(&ctx, ir, MeasureOptions::default())
        .unwrap()
        .into_iter()
        .filter(|finding| finding.check == Check::Orientation)
        .collect();
    ctx.finish_session().unwrap();
    assert!(orientation.is_empty(), "{orientation:?}");
    let [body] = report.bodies().as_slice() else {
        panic!("one body row");
    };
    body.clone()
}

fn assert_measured(
    quantity: Option<&Quantity<cadmpeg_measure::value::Scalar>>,
    expected: f64,
    what: &str,
) {
    let measured = quantity.and_then(Quantity::measured).expect(what);
    let (value, error) = (measured.value().value.get(), measured.numeric_error().get());
    let allowed = error + MEASURE_RELATIVE_FLOOR * expected.abs().max(1.0);
    assert!(
        (value - expected).abs() <= allowed,
        "{what}: measured {value}, expected {expected}, allowed {allowed}"
    );
}

fn assert_solid(ir: &CadIr, kinds: &[(SurfaceKind, usize)], volume: f64, area: f64) {
    let body = measured_solid(ir);
    let expected: BTreeMap<SurfaceKind, usize> = kinds.iter().copied().collect();
    assert_eq!(body.surface_kinds(), &expected);
    assert_measured(body.volume().as_ref(), volume, "volume");
    assert_measured(body.area().as_ref(), area, "area");
}

#[test]
fn a_cylinder_with_a_seam_decodes_to_a_closed_solid() {
    let ir = decode_clean(&solid_package(cylinder_stream()), &[]);
    let (r, h) = (RADIUS * MM, HEIGHT * MM);
    assert_solid(
        &ir,
        &[(SurfaceKind::Plane, 2), (SurfaceKind::Cylinder, 1)],
        PI * r * r * h,
        2.0 * PI * r * r + 2.0 * PI * r * h,
    );
    let geometry = &ir.geometry;
    assert_eq!((geometry.edges.len(), geometry.vertices.len()), (3, 2));
    let seam = geometry
        .edges
        .iter()
        .find(|edge| edge.ends.as_ref().unwrap().start != edge.ends.as_ref().unwrap().end)
        .unwrap();
    let uses: Vec<_> = geometry
        .coedges
        .iter()
        .filter(|coedge| coedge.edge == seam.id)
        .collect();
    assert_eq!(uses.len(), 2);
    assert_eq!(uses[0].owner_loop, uses[1].owner_loop);
    assert_ne!(uses[0].sense, uses[1].sense);
}

#[test]
fn a_cone_with_a_singular_apex_decodes_to_a_closed_solid() {
    let ir = decode_clean(&solid_package(cone_stream()), &[]);
    let (r, h) = (RADIUS * MM, HEIGHT * MM);
    assert_solid(
        &ir,
        &[(SurfaceKind::Plane, 1), (SurfaceKind::Cone, 1)],
        PI * r * r * h / 3.0,
        PI * r * r + PI * r * r.hypot(h),
    );
    let geometry = &ir.geometry;
    let apex = geometry
        .edges
        .iter()
        .find(|edge| {
            let EdgeCarrier::Curve(curve) = &edge.carrier else {
                return false;
            };
            geometry.curves.iter().any(|candidate| {
                candidate.id == *curve
                    && matches!(
                        candidate.geometry,
                        CurveGeometry::Solved(SolvedCurveGeometry::Degenerate(_))
                    )
            })
        })
        .expect("apex edge on a degenerate curve");
    assert_eq!(
        apex.ends.as_ref().unwrap().start,
        apex.ends.as_ref().unwrap().end
    );
}

#[test]
fn a_rational_bspline_face_closes_a_cube() {
    let ir = decode_clean(&cube_package(1, PlanarCarrier::RationalBspline), &[]);
    let s = CUBE_SIZE * MM;
    assert_solid(
        &ir,
        &[(SurfaceKind::Plane, 5), (SurfaceKind::Nurbs, 1)],
        s * s * s,
        6.0 * s * s,
    );
}

#[test]
fn a_face_with_secondary_pcurves_keeps_its_plane_carrier() {
    let ir = decode_clean(
        &cube_package(1, PlanarCarrier::SecondaryPcurves),
        &[PvzLossCode::ExactSecondaryPcurveOmitted],
    );
    let s = CUBE_SIZE * MM;
    assert_solid(&ir, &[(SurfaceKind::Plane, 6)], s * s * s, 6.0 * s * s);
    let face = ir
        .geometry
        .faces
        .iter()
        .find(|face| face.id.as_str() == "pvz:model:face#part.ol:1:0")
        .expect("face 1");
    let pcurves = ir
        .geometry
        .coedges
        .iter()
        .filter(|coedge| {
            ir.geometry
                .loops
                .iter()
                .any(|loop_| loop_.id == coedge.owner_loop && loop_.face == face.id)
        })
        .map(|coedge| coedge.pcurves.len())
        .collect::<Vec<_>>();
    assert_eq!(pcurves, [0; 4]);
}

#[test]
fn a_closed_shell_inside_a_solid_is_a_void_of_it() {
    let ir = decode_clean(
        &solid_package(polyhedron_stream(&nested_cubes(&[1.0, 0.5]))),
        &[PvzLossCode::ExactShellVoidAssumed],
    );
    let side = CUBE_SIZE * MM;
    assert_solid(
        &ir,
        &[(SurfaceKind::Plane, 12)],
        side.powi(3) * (1.0 - 0.125),
        6.0 * side.powi(2) * (1.0 + 0.25),
    );
    let [region] = ir.geometry.regions.as_slice() else {
        panic!("one region: {:?}", ir.geometry.regions);
    };
    let centre = Point3::new(side / 2.0, side / 2.0, side / 2.0);
    let heights = |shell: &ShellId| {
        ir.geometry
            .faces
            .iter()
            .filter(|face| face.shell == *shell)
            .map(|face| {
                let surface = ir.geometry.surfaces.iter().find(|s| s.id == face.surface);
                let Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane))) =
                    surface.map(|surface| &surface.geometry)
                else {
                    panic!("plane carrier");
                };
                plane.project(centre).1.abs()
            })
            .collect::<Vec<_>>()
    };
    let shells: Vec<Vec<f64>> = region.stated_shells().map(heights).collect();
    assert_eq!(shells.iter().map(Vec::len).collect::<Vec<_>>(), [6, 6]);
    for (shell, expected) in shells.iter().zip([side / 2.0, side / 4.0]) {
        assert!(
            shell
                .iter()
                .all(|height| (height - expected).abs() < 1.0e-9),
            "{shells:?}"
        );
    }
}

#[test]
fn a_solid_inside_a_void_keeps_its_own_region() {
    let ir = decode_clean(
        &solid_package(polyhedron_stream(&nested_cubes(&[1.0, 0.5, 0.25]))),
        &[PvzLossCode::ExactShellVoidAssumed],
    );
    let shells: Vec<usize> = ir
        .geometry
        .regions
        .iter()
        .map(|region| region.stated_shells().count())
        .collect();
    assert_eq!(shells, [2, 1]);
}

#[test]
fn inner_loops_nest_in_the_faces_of_a_holed_block() {
    let ir = decode_clean(&solid_package(polyhedron_stream(&holed_block())), &[]);
    let (side, hole, thickness) = (BLOCK_SIDE * MM, HOLE_SIDE * MM, BLOCK_THICKNESS * MM);
    let face_area = side * side - hole * hole;
    assert_solid(
        &ir,
        &[(SurfaceKind::Plane, 10)],
        face_area * thickness,
        2.0 * face_area + 4.0 * (side + hole) * thickness,
    );
    let nested: Vec<usize> = ir
        .geometry
        .faces
        .iter()
        .filter_map(|face| match &face.loops {
            FaceLoops::Classified { inner, .. } if !inner.is_empty() => Some(inner.len()),
            _ => None,
        })
        .collect();
    assert_eq!(nested, [1, 1]);
}
