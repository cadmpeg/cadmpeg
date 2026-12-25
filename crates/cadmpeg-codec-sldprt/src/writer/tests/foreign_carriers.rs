// SPDX-License-Identifier: Apache-2.0
//! Carriers, topology and history of another format that the semantic writer
//! writes exactly, or leaves out with the body that holds them.

use super::{loss, plan_losses};
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::{LoopId, PointId, VertexId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::topology::{BodyKind, FaceLoops, Loop, LoopBoundary, Point, Vertex};
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_test_support::solids::source_less_cube;

const EPS_COORD: f64 = 1.0e-9;
const EPS_RADIUS: f64 = 1.0e-9;

#[test]
fn a_vertex_loop_is_written_as_the_sole_fin_of_its_loop() {
    let mut ir = source_less_cube();
    let face = ir.geometry.faces[0].clone();
    let ring = face.loops.stated().next().unwrap().clone();
    let ring = ir.geometry.loops.iter().find(|row| row.id == ring).unwrap();
    let mut corners = Vec::new();
    for coedge in ring.coedges() {
        let coedge = ir
            .geometry
            .coedges
            .iter()
            .find(|row| &row.id == coedge)
            .unwrap();
        let edge = ir
            .geometry
            .edges
            .iter()
            .find(|row| row.id == coedge.edge)
            .unwrap();
        let vertex = ir
            .geometry
            .vertices
            .iter()
            .find(|row| Some(&row.id) == edge.vertices().next())
            .unwrap();
        let point = ir
            .geometry
            .points
            .iter()
            .find(|row| row.id == vertex.point)
            .unwrap();
        corners.push(point.position().get());
    }
    let count = f64::from(u32::try_from(corners.len()).unwrap());
    let centre = corners
        .iter()
        .fold(Point3::new(0.0, 0.0, 0.0), |sum, corner| {
            Point3::new(
                sum.x + corner.x / count,
                sum.y + corner.y / count,
                sum.z + corner.z / count,
            )
        });
    let point = PointId::mint("other:model:point#pole").unwrap();
    let vertex = VertexId::mint("other:model:vertex#pole").unwrap();
    let pole_loop = LoopId::mint("other:model:loop#pole").unwrap();
    ir.geometry.points.push(Point::new(
        point.clone(),
        FinitePoint3::new(centre).unwrap(),
        None,
    ));
    ir.geometry.vertices.push(Vertex {
        id: vertex.clone(),
        point,
        tolerance: None,
    });
    ir.geometry.loops.push(Loop {
        id: pole_loop.clone(),
        face: face.id.clone(),
        boundary: LoopBoundary::Vertex {
            vertex,
            pcurves: Vec::new(),
        },
    });
    let mut loops = face.loops.stated().cloned().collect::<Vec<_>>();
    loops.push(pole_loop);
    ir.geometry.faces[0].loops = FaceLoops::unspecified(loops);
    let decoded = crate::test_support::ir::encode_decode(&ir);
    let poles = decoded
        .geometry
        .loops
        .iter()
        .filter_map(|row| row.singular_vertex())
        .map(|(vertex, _)| vertex)
        .collect::<Vec<_>>();
    assert_eq!(poles.len(), 1, "{:#?}", decoded.geometry.loops);
    let vertex = decoded
        .geometry
        .vertices
        .iter()
        .find(|row| &row.id == poles[0])
        .unwrap();
    let position = decoded
        .geometry
        .points
        .iter()
        .find(|row| row.id == vertex.point)
        .unwrap()
        .position()
        .get();
    assert!(
        (position.x - centre.x).abs() < EPS_COORD
            && (position.y - centre.y).abs() < EPS_COORD
            && (position.z - centre.z).abs() < EPS_COORD,
        "{position:?} {centre:?}"
    );
    assert_eq!(decoded.geometry.faces.len(), 6);
}

#[test]
fn a_face_on_a_cacheless_extrusion_is_left_out_and_the_body_is_written() {
    let mut ir = source_less_cube();
    let face = cadmpeg_test_support::cacheless::extrude_first_face(&mut ir);
    let losses = plan_losses(&ir);
    assert!(
        loss(&losses, "writer.bodies-omitted").is_none(),
        "{losses:#?}"
    );
    let faces = loss(&losses, "writer.faces-omitted").unwrap();
    assert!(
        faces.message.contains(face.as_str()) && faces.message.contains("Extrusion"),
        "{}",
        faces.message
    );
    let decoded = crate::test_support::ir::encode_decode(&ir);
    assert_eq!(decoded.geometry.faces.len(), 5);
    assert_eq!(decoded.geometry.edges.len(), 12);
    assert_eq!(decoded.geometry.bodies[0].kind, BodyKind::Sheet);
}

#[test]
fn every_shell_of_a_region_is_written_in_its_shell_chain() {
    use cadmpeg_ir::ids::ShellId;
    use cadmpeg_ir::topology::Shell;
    let mut ir = source_less_cube();
    let region = ir.geometry.regions[0].id.clone();
    let second = ShellId::mint("other:model:shell#second").unwrap();
    ir.geometry.shells.push(Shell::new(second.clone(), region));
    ir.geometry.regions[0].push_shell(second.clone());
    for face in ir.geometry.faces.iter_mut().skip(3) {
        face.shell = second.clone();
    }
    let decoded = crate::test_support::ir::encode_decode(&ir);
    assert_eq!(decoded.geometry.faces.len(), 6);
    assert_eq!(decoded.geometry.shells.len(), 2);
    assert_eq!(decoded.geometry.regions[0].stated_shells().count(), 2);
}

#[test]
fn a_signed_sphere_is_written_reversed_and_a_signed_or_spindle_torus_keeps_its_sense() {
    use cadmpeg_ir::geometry::analytic::{SphereSurface, TorusSurface};
    use cadmpeg_ir::math::Vector3;
    use cadmpeg_ir::topology::Sense;
    let origin = Point3::new(0.0, 0.0, 0.0);
    let axis = Vector3::new(0.0, 0.0, 1.0);
    let reference = Vector3::new(1.0, 0.0, 0.0);
    let cases = [
        (
            SolvedSurfaceGeometry::Sphere(
                SphereSurface::try_new(origin, axis, reference, -2.0).unwrap(),
            ),
            true,
        ),
        (
            SolvedSurfaceGeometry::Torus(
                TorusSurface::try_new(origin, axis, reference, 2.0, -0.5).unwrap(),
            ),
            false,
        ),
        (
            SolvedSurfaceGeometry::Torus(
                TorusSurface::try_new(origin, axis, reference, 2.0, 3.0).unwrap(),
            ),
            false,
        ),
    ];
    for (geometry, reversed) in cases {
        let mut ir = source_less_cube();
        let surface = ir.geometry.surfaces[0].id.clone();
        ir.geometry.surfaces[0].geometry = SurfaceGeometry::Solved(geometry.clone());
        let sense = ir
            .geometry
            .faces
            .iter()
            .find(|face| face.surface == surface)
            .unwrap()
            .sense;
        let losses = plan_losses(&ir);
        assert!(
            loss(&losses, "writer.bodies-omitted").is_none(),
            "{losses:#?}"
        );
        let decoded = crate::test_support::ir::encode_decode(&ir);
        let (written, face) =
            decoded
                .geometry
                .faces
                .iter()
                .find_map(|face| {
                    let surface = decoded
                        .geometry
                        .surfaces
                        .iter()
                        .find(|row| row.id == face.surface)?;
                    match surface.geometry.solved()? {
                        found @ (SolvedSurfaceGeometry::Sphere(_)
                        | SolvedSurfaceGeometry::Torus(_)) => Some((found.clone(), face)),
                        _ => None,
                    }
                })
                .unwrap();
        match (&geometry, &written) {
            (SolvedSurfaceGeometry::Sphere(stated), SolvedSurfaceGeometry::Sphere(read)) => {
                assert!((read.radius().get() - stated.radius().get().abs()).abs() < EPS_RADIUS);
            }
            (SolvedSurfaceGeometry::Torus(stated), SolvedSurfaceGeometry::Torus(read)) => {
                assert!(
                    (read.minor_radius().get() - stated.minor_radius().get().abs()).abs()
                        < EPS_RADIUS
                );
                assert!(
                    (read.major_radius().get() - stated.major_radius().get()).abs() < EPS_RADIUS
                );
            }
            other => panic!("{other:?}"),
        }
        let expected = if reversed {
            match sense {
                Sense::Forward => Sense::Reversed,
                Sense::Reversed => Sense::Forward,
            }
        } else {
            sense
        };
        assert_eq!(face.sense, expected);
    }
}

#[test]
fn a_torus_with_a_reversed_parameter_frame_reads_back_reversed_with_its_sense() {
    use cadmpeg_ir::geometry::analytic::TorusSurface;
    use cadmpeg_ir::math::Vector3;
    let standard = TorusSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        2.0,
        0.5,
    )
    .unwrap();
    let mut ir = source_less_cube();
    let surface = ir.geometry.surfaces[0].id.clone();
    ir.geometry.surfaces[0].geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(
        TorusSurface::with_parameter_frame_reversed(
            standard.center(),
            *standard.frame(),
            standard.major_radius(),
            standard.minor_radius(),
            true,
        ),
    ));
    let sense = ir
        .geometry
        .faces
        .iter()
        .find(|face| face.surface == surface)
        .unwrap()
        .sense;
    let losses = plan_losses(&ir);
    assert!(
        loss(&losses, "writer.bodies-omitted").is_none(),
        "{losses:#?}"
    );
    let decoded = crate::test_support::ir::encode_decode(&ir);
    let (read, face) = decoded
        .geometry
        .faces
        .iter()
        .find_map(|face| {
            let surface = decoded
                .geometry
                .surfaces
                .iter()
                .find(|row| row.id == face.surface)?;
            match surface.geometry.solved()? {
                SolvedSurfaceGeometry::Torus(torus) => Some((*torus, face)),
                _ => None,
            }
        })
        .unwrap();
    assert!(read.parameter_frame_reversed());
    assert!((read.major_radius().get() - 2.0).abs() < 1.0e-9);
    assert!((read.minor_radius().get() - 0.5).abs() < 1.0e-9);
    assert_eq!(face.sense, sense);
}

#[test]
fn a_face_loop_whose_coedges_do_not_meet_is_named() {
    use cadmpeg_ir::topology::Sense;
    let mut ir = source_less_cube();
    let face = ir.geometry.faces[0].clone();
    let first = ir
        .geometry
        .loops
        .iter()
        .find(|row| row.face == face.id)
        .unwrap()
        .coedges()[0]
        .clone();
    assert!(crate::writer::reduce::unchained_face_loops(&ir).is_none());
    for coedge in &mut ir.geometry.coedges {
        if coedge.id == first {
            coedge.sense = match coedge.sense {
                Sense::Forward => Sense::Reversed,
                Sense::Reversed => Sense::Forward,
            };
        }
    }
    let note = crate::writer::reduce::unchained_face_loops(&ir).expect("named face");
    assert_eq!(note.code.local_code(), "writer.face-loops-unchained");
    assert!(note.message.contains(face.id.as_str()), "{}", note.message);
    // The faces across the edges at the break are named with it.
    assert!(note.message.starts_with("4 face(s)"), "{}", note.message);
}
