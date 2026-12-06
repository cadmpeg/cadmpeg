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

/// Allowance of a measured value against its expression beyond the value's
/// numeric error, per unit of the larger of the expected magnitude and 1.
const TEST_ABSOLUTE_FLOOR: f64 = 1.0e-9;

/// The 10 mm example cube moved by `transform`, with each surface and curve stated as
/// its unplaced carrier under `transform`.
fn placed_cube(transform: Transform) -> CadIr {
    let mut ir = unit_cube().expect("unit cube");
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

fn written(ir: &CadIr) -> (CadIr, Vec<cadmpeg_ir::report::loss::LossNote>) {
    let plan = plan_at(IgesVersion::V5_3, ir, None).expect("plan the cube");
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

/// The 10 mm cube under a quarter turn about Z and the translation
/// `(1, 2, 3)` keeps its six faces, its volume 1000 and its centroid, the
/// image `(-4, 7, 8)` of `(5, 5, 5)`.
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

/// A cube under a uniform scale changes the parameters of each placed
/// surface, so its faces stay omitted and named.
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
