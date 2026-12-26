// SPDX-License-Identifier: Apache-2.0
//! The seams, the pole edges and the parameter curves of the written faces.

use std::f64::consts::PI;
use std::io::Cursor;

use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::geometry::analytic::{CircleCurve, SphereSurface};
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::{FaceLoops, Loop, LoopBoundary, LoopRing, Sense};
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::{CadIr, Codec, DecodeOptions};
use cadmpeg_measure::test_support::round_trip::measured;
use cadmpeg_measure::value::Quantity;
use cadmpeg_test_support::solids::{solid_cylinder, CYLINDER_HEIGHT, CYLINDER_RADIUS};

use crate::FcstdCodec;

fn written(ir: &CadIr) -> CadIr {
    let mut bytes = Vec::new();
    FcstdCodec
        .plan(EncodeInput::new(ir, None))
        .expect("the body is written")
        .write_to(&mut bytes)
        .expect("the archive is written");
    FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("the archive reads back")
        .ir()
        .clone()
}

fn volume(ir: &CadIr) -> f64 {
    let report = measured("closed faces", ir).expect("measured");
    let [body] = report.bodies().as_slice() else {
        panic!("one body");
    };
    body.volume()
        .as_ref()
        .and_then(Quantity::measured)
        .map(|value| value.value().value.get())
        .expect("the body encloses a volume")
}

/// The loops and the coedges of the one face of `ir` that is not planar, each
/// of which has its parameter curves.
fn curved(ir: &CadIr) -> (usize, usize) {
    let planar = |id| {
        ir.geometry.surfaces.iter().any(|surface| {
            surface.id == id
                && matches!(
                    surface.geometry.solved(),
                    Some(SolvedSurfaceGeometry::Plane(_))
                )
        })
    };
    let mut faces = ir
        .geometry
        .faces
        .iter()
        .filter(|face| !planar(face.surface.clone()));
    let face = faces.next().expect("a curved face");
    assert!(faces.next().is_none(), "one curved face");
    let loops: Vec<_> = face.loops.stated().collect();
    let coedges: Vec<_> = ir
        .geometry
        .coedges
        .iter()
        .filter(|coedge| loops.contains(&&coedge.owner_loop))
        .collect();
    assert!(coedges.iter().all(|coedge| !coedge.pcurves.is_empty()));
    (loops.len(), coedges.len())
}

/// The cylinder with two rings around its side in place of a seam.
fn without_seam() -> CadIr {
    let mut ir = solid_cylinder();
    let geometry = &mut ir.geometry;
    let seam = |id: &str| id.contains("seam");
    geometry.coedges.retain(|coedge| !seam(coedge.id.as_str()));
    geometry.edges.retain(|edge| !seam(edge.id.as_str()));
    geometry.curves.retain(|curve| !seam(curve.id.as_str()));
    let face = geometry
        .faces
        .iter_mut()
        .find(|face| face.name.as_deref() == Some("side"))
        .expect("the side");
    let first = face.loops.stated().next().expect("a loop").clone();
    let second = format!("{first}-top").try_into().expect("an identity");
    let mut rings = Vec::new();
    for coedge in &mut geometry.coedges {
        if coedge.owner_loop == first {
            if !rings.is_empty() {
                coedge.owner_loop = second;
                rings.push((coedge.owner_loop.clone(), coedge.id.clone()));
                break;
            }
            rings.push((first.clone(), coedge.id.clone()));
        }
    }
    face.loops = FaceLoops::unspecified(rings.iter().map(|(id, _)| id.clone()).collect());
    geometry.loops.retain(|boundary| boundary.id != first);
    for (id, coedge) in rings {
        geometry.loops.push(Loop {
            id,
            face: face.id.clone(),
            boundary: LoopBoundary::Ring(LoopRing::new(vec![coedge], Vec::new()).expect("a ring")),
        });
    }
    ir.finalize();
    ir
}

fn cylinder_volume() -> f64 {
    PI * CYLINDER_RADIUS * CYLINDER_RADIUS * CYLINDER_HEIGHT
}

#[test]
fn a_band_between_two_rings_is_written_with_a_seam() {
    let read = written(&without_seam());
    assert_eq!(curved(&read), (1, 4));
    assert!((volume(&read) - cylinder_volume()).abs() < 1e-6 * cylinder_volume());
}

#[test]
fn a_seam_splits_a_ring_that_has_no_vertex_on_it() {
    let mut ir = without_seam();
    // The top ring starts a quarter turn further.
    let circle = CircleCurve::try_new(
        Point3::new(0.0, 0.0, CYLINDER_HEIGHT),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(0.0, 1.0, 0.0),
        CYLINDER_RADIUS,
    )
    .expect("a circle");
    for curve in &mut ir.geometry.curves {
        if curve.id.as_str().contains("top") {
            curve.geometry = CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle));
        }
    }
    for point in &mut ir.geometry.points {
        if point.id.as_str().contains("top") {
            let start = Point3::new(0.0, CYLINDER_RADIUS, CYLINDER_HEIGHT);
            point.set_position(FinitePoint3::new(start).expect("finite"));
        }
    }
    let read = written(&ir);
    assert_eq!(curved(&read), (1, 5));
    assert!((volume(&read) - cylinder_volume()).abs() < 1e-6 * cylinder_volume());
}

/// One sphere of radius two, whose face states no loop.
fn sphere(radius: f64, sense: Sense) -> CadIr {
    let mut ir = solid_cylinder();
    let geometry = &mut ir.geometry;
    geometry
        .faces
        .retain(|face| face.name.as_deref() == Some("side"));
    let face = &mut geometry.faces[0];
    face.loops = FaceLoops::unspecified(Vec::new());
    face.sense = sense;
    let side = face.surface.clone();
    geometry.surfaces.retain(|surface| surface.id == side);
    geometry.surfaces[0].geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
        SphereSurface::try_new(
            Point3::new(1.0, 2.0, 3.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            radius,
        )
        .expect("a sphere"),
    ));
    geometry.loops.clear();
    geometry.coedges.clear();
    geometry.edges.clear();
    geometry.curves.clear();
    geometry.vertices.clear();
    geometry.points.clear();
    ir.finalize();
    ir
}

#[test]
fn a_whole_sphere_is_written_with_a_seam_and_two_pole_edges() {
    let whole = 4.0 / 3.0 * PI * 8.0;
    for (radius, sense) in [(2.0, Sense::Forward), (-2.0, Sense::Reversed)] {
        let read = written(&sphere(radius, sense));
        assert_eq!(curved(&read), (1, 4));
        assert!((volume(&read) - whole).abs() < 1e-6 * whole, "{radius}");
    }
}

#[test]
fn a_cap_is_written_with_a_seam_to_its_pole() {
    // The bottom disc and half a sphere above it.
    let mut ir = without_seam();
    let geometry = &mut ir.geometry;
    let top = |id: &str| id.contains("top");
    geometry
        .faces
        .retain(|face| face.name.as_deref() != Some("top"));
    geometry.loops.retain(|item| !top(item.id.as_str()));
    geometry.coedges.retain(|item| !top(item.id.as_str()));
    geometry.edges.retain(|item| !top(item.id.as_str()));
    geometry.curves.retain(|item| !top(item.id.as_str()));
    geometry.vertices.retain(|item| !top(item.id.as_str()));
    geometry.points.retain(|item| !top(item.id.as_str()));
    geometry.surfaces.retain(|item| !top(item.id.as_str()));
    let kept = geometry
        .loops
        .iter()
        .map(|item| (item.face.clone(), item.id.clone()));
    let kept: Vec<_> = kept.collect();
    for face in &mut geometry.faces {
        let loops = kept.iter().filter(|(owner, _)| *owner == face.id);
        face.loops = FaceLoops::unspecified(loops.map(|(_, id)| id.clone()).collect());
        if face.name.as_deref() == Some("side") {
            for surface in &mut geometry.surfaces {
                if surface.id == face.surface {
                    surface.geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
                        SphereSurface::try_new(
                            Point3::new(0.0, 0.0, 0.0),
                            Vector3::new(0.0, 0.0, 1.0),
                            Vector3::new(1.0, 0.0, 0.0),
                            CYLINDER_RADIUS,
                        )
                        .expect("a sphere"),
                    ));
                }
            }
        }
    }
    ir.finalize();
    let read = written(&ir);
    assert_eq!(curved(&read), (1, 4));
    let half = 2.0 / 3.0 * PI * CYLINDER_RADIUS.powi(3);
    assert!((volume(&read) - half).abs() < 1e-6 * half);
}
