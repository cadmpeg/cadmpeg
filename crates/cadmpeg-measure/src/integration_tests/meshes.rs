// SPDX-License-Identifier: Apache-2.0
//! Faces on polygonal carriers and the bodies they close, with expectations
//! from geometry.

use cadmpeg_ir::geometry::sampled::PolygonalSurface;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::topology::{BodyKind, Sense};
use cadmpeg_ir::CadIr;

use crate::reason::{Category, UnavailableReason};
use crate::report::{BodyMeasures, FaceMeasures, MeasureReport, RegionRule};
use crate::select::Selection;
use crate::test_support::builders::{
    assert_measured, assert_tight_box, measure, Builder, TEST_ABSOLUTE_FLOOR,
};
use crate::value::{Method, Quantity, Reading, Tensor};

/// The cube edge length.
const SIZE: f64 = 10.0;

/// The cube's lowest corner.
const LOW: [f64; 3] = [1.0, 2.0, 3.0];

/// The twelve triangles of a cube on the corners `x + 2y + 4z`,
/// counterclockwise about the outward normal.
const CUBE: [[u32; 3]; 12] = [
    [0, 2, 3],
    [0, 3, 1],
    [4, 5, 7],
    [4, 7, 6],
    [0, 1, 5],
    [0, 5, 4],
    [2, 6, 7],
    [2, 7, 3],
    [0, 4, 6],
    [0, 6, 2],
    [1, 3, 7],
    [1, 7, 5],
];

fn corners() -> Vec<Point3> {
    (0..8)
        .map(|index: u32| {
            let at = |shift: u32, axis: usize| LOW[axis] + SIZE * f64::from((index >> shift) & 1);
            Point3::new(at(0, 0), at(1, 1), at(2, 2))
        })
        .collect()
}

/// A solid whose one face covers the cube mesh `triangles` with `sense`.
fn mesh_solid(triangles: &[[u32; 3]], sense: Sense) -> CadIr {
    let mut builder = Builder::new();
    let mesh = PolygonalSurface::new(corners(), triangles.to_vec(), 0.0).expect("mesh");
    let surface = builder.surface(SolvedSurfaceGeometry::Polygonal(mesh));
    builder.face(&surface, sense, &[], false);
    builder.finish(BodyKind::Solid)
}

fn only_body(report: &MeasureReport) -> &BodyMeasures {
    let [body] = report.bodies().as_slice() else {
        panic!("one body row");
    };
    body
}

fn only_face(report: &MeasureReport) -> &FaceMeasures {
    let [face] = report.faces().as_slice() else {
        panic!("one face row");
    };
    face
}

fn every_face(ir: &CadIr) -> Selection {
    Selection {
        faces: ir
            .geometry
            .faces
            .iter()
            .map(|face| face.id.clone())
            .collect(),
        ..Selection::default()
    }
}

#[test]
fn a_closed_mesh_face_covers_its_mesh() {
    let ir = mesh_solid(&CUBE, Sense::Forward);
    let report = measure(&ir, &every_face(&ir));
    let face = only_face(&report);
    let area = &face.measures.area;
    assert_measured(area, 6.0 * SIZE * SIZE, SIZE * SIZE);
    assert_eq!(area.measured().expect("area").method(), Method::ClosedForm);
    assert_tight_box(&face.measures.bbox, LOW, LOW.map(|low| low + SIZE), SIZE);
    assert_eq!(face.measures.region, Some(RegionRule::WholeSurface));
}

#[test]
fn a_closed_mesh_body_has_the_cube_volume_centroid_and_moments() {
    let ir = mesh_solid(&CUBE, Sense::Forward);
    let report = measure(&ir, &Selection::default());
    let body = only_body(&report);
    let volume = SIZE.powi(3);
    assert_measured(body.volume().as_ref().expect("volume"), volume, volume);
    let centroid = body
        .centroid()
        .as_ref()
        .and_then(Quantity::measured)
        .expect("centroid");
    let point = centroid.value().value.get();
    for (value, low) in [point.x, point.y, point.z].into_iter().zip(LOW) {
        let expected = low + SIZE / 2.0;
        assert!(
            (value - expected).abs() <= centroid.numeric_error().get() + TEST_ABSOLUTE_FLOOR * SIZE,
            "{value} vs {expected}"
        );
    }
    let moment = volume * SIZE * SIZE / 12.0;
    let tensor: &Quantity<Tensor> = body.second_moments().as_ref().expect("second moments");
    let measured = tensor.measured().expect("measured second moments");
    for (entry, expected) in measured
        .value()
        .value
        .entries()
        .into_iter()
        .zip([moment, moment, moment, 0.0, 0.0, 0.0])
    {
        assert!(
            (entry - expected).abs()
                <= measured.numeric_error().get() + TEST_ABSOLUTE_FLOOR * moment,
            "{entry} vs {expected}"
        );
    }
    assert!(*body.shells()[0].closed());
    assert_eq!(*body.orientation().consistent(), Some(true));
}

#[test]
fn a_reversed_mesh_face_reverses_the_volume() {
    let ir = mesh_solid(&CUBE, Sense::Reversed);
    let report = measure(&ir, &Selection::default());
    let body = only_body(&report);
    let Quantity::Unavailable(volume) = body.volume().as_ref().expect("volume") else {
        panic!("the volume is unavailable");
    };
    assert_eq!(
        volume.reason(),
        UnavailableReason::VolumeOrientationConflict
    );
    let face_sense = volume
        .candidates()
        .iter()
        .find(|candidate| candidate.reading() == Reading::FaceSense)
        .map(|candidate| candidate.value().value.get())
        .expect("face-sense candidate");
    let expected = -SIZE.powi(3);
    assert!(
        (face_sense - expected).abs() <= TEST_ABSOLUTE_FLOOR * expected.abs(),
        "{face_sense}"
    );
}

#[test]
fn an_open_mesh_opens_its_shell() {
    let ir = mesh_solid(&CUBE[1..], Sense::Forward);
    let report = measure(&ir, &Selection::default());
    let body = only_body(&report);
    let Quantity::Unavailable(volume) = body.volume().as_ref().expect("volume") else {
        panic!("the volume is unavailable");
    };
    assert_eq!(volume.reason(), UnavailableReason::VolumeShellOpen);
    assert_measured(
        body.area().as_ref().expect("area"),
        5.5 * SIZE * SIZE,
        SIZE * SIZE,
    );
}

#[test]
fn a_mesh_face_with_loops_has_no_region() {
    let mut builder = Builder::new();
    let [a, b, c] = [[0, 0], [1, 0], [0, 1]].map(|[x, y]| {
        builder.vertex([
            LOW[0] + SIZE * f64::from(x),
            LOW[1] + SIZE * f64::from(y),
            LOW[2],
        ])
    });
    let ring = vec![
        (builder.line(&a, &b), Sense::Forward),
        (builder.line(&b, &c), Sense::Forward),
        (builder.line(&c, &a), Sense::Forward),
    ];
    let mesh = PolygonalSurface::new(corners(), CUBE.to_vec(), 0.0).expect("mesh");
    let surface = builder.surface(SolvedSurfaceGeometry::Polygonal(mesh));
    builder.face(&surface, Sense::Forward, &[ring], true);
    let ir = builder.finish(BodyKind::Sheet);
    let report = measure(&ir, &every_face(&ir));
    let face = only_face(&report);
    let Quantity::Unavailable(area) = &face.measures.area else {
        panic!("the area is unavailable");
    };
    assert_eq!(area.reason(), UnavailableReason::RegionPolygonalLoops);
    assert_eq!(area.category(), Category::Unsupported);
    assert_measured(
        &face.measures.boundary_length,
        SIZE * (2.0 + 2.0_f64.sqrt()),
        SIZE,
    );
}
