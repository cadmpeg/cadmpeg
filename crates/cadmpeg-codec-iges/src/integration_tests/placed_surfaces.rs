// SPDX-License-Identifier: Apache-2.0
//! Faces on rigidly placed surfaces across an IGES write round trip.

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::geometry::{
    CurveGeometry, PlacedCurve, PlacedSurface, SolvedCurveGeometry, SolvedSurfaceGeometry,
    SurfaceGeometry,
};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;
use cadmpeg_measure::test_support::round_trip::measures_agree;
use cadmpeg_measure::value::Quantity;

use crate::loss::IgesLossCode;
use crate::test_support::plan_at;
use crate::{IgesCodec, IgesVersion};

const TEST_ABSOLUTE_FLOOR: f64 = 1.0e-9;

fn placed(mut ir: CadIr, transform: Transform) -> CadIr {
    for point in &mut ir.geometry.points {
        let placed = transform
            .apply_point(point.position().get())
            .expect("a finite point");
        point.set_position(placed);
    }
    for surface in &mut ir.geometry.surfaces {
        let SurfaceGeometry::Solved(basis) = &surface.geometry else {
            panic!("a solved surface");
        };
        surface.geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Transformed(
            PlacedSurface::try_new(Box::new(basis.clone()), transform).expect("a placed surface"),
        ));
    }
    for curve in &mut ir.geometry.curves {
        let CurveGeometry::Solved(basis) = &curve.geometry else {
            panic!("a solved curve");
        };
        curve.geometry = CurveGeometry::Solved(SolvedCurveGeometry::Transformed(
            PlacedCurve::try_new(Box::new(basis.clone()), transform).expect("a placed curve"),
        ));
    }
    ir
}

fn placed_cube(transform: Transform) -> CadIr {
    placed(unit_cube().expect("unit cube"), transform)
}

fn omitted_faces(losses: &[cadmpeg_ir::report::loss::LossNote]) -> usize {
    losses
        .iter()
        .filter(|loss| loss.code == IgesLossCode::WriterFaceOmitted.kind())
        .count()
}

fn written(ir: &CadIr) -> (CadIr, Vec<cadmpeg_ir::report::loss::LossNote>) {
    written_at(IgesVersion::V5_3, ir)
}

fn written_at(
    version: IgesVersion,
    ir: &CadIr,
) -> (CadIr, Vec<cadmpeg_ir::report::loss::LossNote>) {
    let plan = plan_at(version, ir, None).expect("plan the cube");
    let mut output = Vec::new();
    let report = plan.write_to(&mut output).expect("write the cube");
    let decoded = IgesCodec
        .decode(&mut Cursor::new(output), &DecodeOptions::default())
        .expect("decode the written cube");
    (decoded.ir().clone(), report.losses)
}

fn assert_close(computed: f64, expected: f64, numeric: f64) {
    let allowed = numeric + TEST_ABSOLUTE_FLOOR * expected.abs().max(1.0);
    assert!(
        (computed - expected).abs() <= allowed,
        "{computed} lies within {allowed} of {expected}"
    );
}

#[test]
fn a_rigidly_placed_cube_keeps_its_faces_and_measure() {
    let transform = Transform::affine([
        [0.0, -1.0, 0.0, 1.0],
        [1.0, 0.0, 0.0, 2.0],
        [0.0, 0.0, 1.0, 3.0],
    ])
    .expect("a rigid motion");
    let ir = placed_cube(transform);
    let (decoded, losses) = written(&ir);
    assert!(
        !losses
            .iter()
            .any(|loss| loss.code == IgesLossCode::WriterFaceOmitted.kind()),
        "{losses:?}"
    );
    assert_eq!(decoded.geometry.faces.len(), 6);
    let (_, _, after) =
        measures_agree("placed cube", &ir, &decoded).expect("the round trip keeps its measure");
    let [body] = after.bodies().as_slice() else {
        panic!("one body row");
    };
    let volume = body
        .volume()
        .as_ref()
        .and_then(Quantity::measured)
        .expect("a measured volume");
    assert_close(
        volume.value().value.get(),
        1000.0,
        volume.numeric_error().get(),
    );
    let centroid = body
        .centroid()
        .as_ref()
        .and_then(Quantity::measured)
        .expect("a measured centroid");
    let numeric = centroid.numeric_error().get();
    let centroid = centroid.value().value.get();
    assert_close(centroid.x, -4.0, numeric);
    assert_close(centroid.y, 7.0, numeric);
    assert_close(centroid.z, 8.0, numeric);
}

#[test]
fn a_scaled_cube_keeps_its_faces_omitted() {
    let transform = Transform::affine([
        [2.0, 0.0, 0.0, 0.0],
        [0.0, 2.0, 0.0, 0.0],
        [0.0, 0.0, 2.0, 0.0],
    ])
    .expect("a similarity");
    let (_, losses) = written(&placed_cube(transform));
    let omitted = losses
        .iter()
        .filter(|loss| loss.code == IgesLossCode::WriterFaceOmitted.kind())
        .count();
    assert_eq!(omitted, 6, "{losses:?}");
}

fn mirrored_line(geometry: &CurveGeometry, transform: Transform) -> SolvedCurveGeometry {
    let Some(SolvedCurveGeometry::Transformed(placed)) = geometry.solved() else {
        panic!("a placed curve");
    };
    let SolvedCurveGeometry::Line(line) = placed.basis() else {
        panic!("a line");
    };
    let origin = transform
        .apply_point(line.origin().get())
        .expect("a finite point")
        .get();
    let (start, direction) = (line.origin().get(), *line.direction().as_raw());
    let tip = transform
        .apply_point(cadmpeg_ir::math::Point3::new(
            start.x + direction.x,
            start.y + direction.y,
            start.z + direction.z,
        ))
        .expect("a finite point")
        .get();
    SolvedCurveGeometry::Line(
        cadmpeg_ir::geometry::analytic::LineCurve::try_new(origin, tip.vector_from(origin))
            .expect("a line"),
    )
}

#[test]
fn a_mirrored_cube_keeps_its_faces_and_measure() {
    let transform = Transform::affine([
        [-1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .expect("a mirror");
    let mut ir = placed_cube(transform);
    for curve in &mut ir.geometry.curves {
        curve.geometry = CurveGeometry::Solved(mirrored_line(&curve.geometry, transform));
    }
    let (decoded, losses) = written(&ir);
    assert_eq!(omitted_faces(&losses), 0, "{losses:?}");
    assert_eq!(decoded.geometry.faces.len(), 6);
    measures_agree("mirrored cube", &ir, &decoded).expect("the round trip keeps its measure");
}

#[test]
fn a_rigidly_placed_cylinder_keeps_its_faces_and_measure() {
    let transform = Transform::affine([
        [0.0, -1.0, 0.0, 1.0],
        [1.0, 0.0, 0.0, 2.0],
        [0.0, 0.0, 1.0, 3.0],
    ])
    .expect("a rigid motion");
    let source = cadmpeg_test_support::solids::solid_cylinder();
    let (unplaced, unplaced_losses) = written(&source);
    let ir = placed(source, transform);
    let (decoded, losses) = written(&ir);
    assert_eq!(
        omitted_faces(&losses),
        omitted_faces(&unplaced_losses),
        "{losses:?}"
    );
    assert_eq!(decoded.geometry.faces.len(), unplaced.geometry.faces.len());
    measures_agree("placed cylinder", &ir, &decoded).expect("the round trip keeps its measure");
}

#[test]
fn a_placed_cylinder_without_a_face_is_withheld() {
    let mut ir = CadIr::empty();
    ir.geometry
        .surfaces
        .push(cadmpeg_ir::geometry::Surface::new(
            "test:model:surface#free"
                .try_into()
                .expect("identity grammar"),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Transformed(
                PlacedSurface::try_new(
                    Box::new(SolvedSurfaceGeometry::Cylinder(
                        cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                            cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
                            cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
                            cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
                            2.0,
                        )
                        .expect("a cylinder"),
                    )),
                    Transform::affine([
                        [0.0, -1.0, 0.0, 1.0],
                        [1.0, 0.0, 0.0, 2.0],
                        [0.0, 0.0, 1.0, 3.0],
                    ])
                    .expect("a rigid motion"),
                )
                .expect("a placed surface"),
            )),
        ));
    let (decoded, losses) = written(&ir);
    assert!(decoded.geometry.surfaces.is_empty(), "{losses:?}");
    assert!(
        losses.iter().any(
            |loss| loss.code == IgesLossCode::WriterFreeGeometryOmitted.kind()
                && loss.message.contains("test:model:surface#free")
        ),
        "{losses:?}"
    );
}

fn surface_kinds(ir: &CadIr) -> Vec<String> {
    let mut kinds = ir
        .geometry
        .surfaces
        .iter()
        .map(|surface| {
            surface.geometry.solved().map_or_else(
                || "procedural".to_owned(),
                |solved| {
                    let debug = format!("{solved:?}");
                    debug
                        .split(['(', ' ', '{'])
                        .next()
                        .unwrap_or_default()
                        .to_owned()
                },
            )
        })
        .collect::<Vec<_>>();
    kinds.sort();
    kinds
}

#[test]
fn a_placed_cylinder_outside_a_b_rep_is_written_as_an_unplaced_one() {
    let transform = Transform::affine([
        [0.0, -1.0, 0.0, 1.0],
        [1.0, 0.0, 0.0, 2.0],
        [0.0, 0.0, 1.0, 3.0],
    ])
    .expect("a rigid motion");
    let source = cadmpeg_test_support::solids::solid_cylinder();
    let (unplaced, unplaced_losses) = written_at(IgesVersion::V5_0, &source);
    let ir = placed(source, transform);
    let (decoded, losses) = written_at(IgesVersion::V5_0, &ir);
    assert_eq!(
        omitted_faces(&losses),
        omitted_faces(&unplaced_losses),
        "{losses:?}"
    );
    assert_eq!(decoded.geometry.faces.len(), unplaced.geometry.faces.len());
    assert_eq!(surface_kinds(&decoded), surface_kinds(&unplaced));
}
