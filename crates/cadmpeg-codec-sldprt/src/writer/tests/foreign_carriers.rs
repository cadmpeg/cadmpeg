// SPDX-License-Identifier: Apache-2.0
//! Carriers, topology and history of another format that the semantic writer
//! writes exactly, or leaves out with the body that holds them.

use super::{loss, plan_losses};
use cadmpeg_ir::geometry::{CurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::{BodyId, LoopId, PointId, ProceduralCurveId, ProceduralSurfaceId, VertexId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::topology::{BodyKind, FaceLoops, Loop, LoopBoundary, Point, Vertex};
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_test_support::solids::source_less_cube;

const EPS_COORD: f64 = 1.0e-9;
const EPS_RADIUS: f64 = 1.0e-9;

#[test]
fn procedural_carriers_are_written_from_their_solved_cache() {
    let mut ir = source_less_cube();
    let surface = &mut ir.geometry.surfaces[0];
    let SurfaceGeometry::Solved(solved) = surface.geometry.clone() else {
        panic!("cube surfaces are solved");
    };
    surface.geometry = SurfaceGeometry::Procedural {
        construction: ProceduralSurfaceId::mint("other:model:surface-construction#0").unwrap(),
        cache: Some(solved),
    };
    let curve = &mut ir.geometry.curves[0];
    let CurveGeometry::Solved(solved) = curve.geometry.clone() else {
        panic!("cube curves are solved");
    };
    curve.geometry = CurveGeometry::Procedural {
        construction: ProceduralCurveId::mint("other:model:curve-construction#0").unwrap(),
        cache: Some(solved),
    };
    let losses = plan_losses(&ir);
    assert!(
        loss(&losses, "writer.bodies-omitted").is_none(),
        "{losses:#?}"
    );
    let decoded = crate::test_support::ir::encode_decode(&ir);
    assert_eq!(decoded.geometry.faces.len(), 6);
    assert_eq!(decoded.geometry.edges.len(), 12);
}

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
fn display_mesh_groups_are_left_out_and_named() {
    use cadmpeg_ir::tessellation::{Tessellation, TessellationMesh, TessellationTriangleGroup};
    let mut ir = source_less_cube();
    let mesh = Tessellation::new(
        "other:model:tessellation#mesh".try_into().unwrap(),
        TessellationMesh::List {
            vertices: vec![
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(1.0, 0.0, 0.0),
                Point3::new(0.0, 1.0, 0.0),
            ],
            triangles: vec![[0, 1, 2]],
        },
        Vec::new(),
    )
    .unwrap()
    .with_triangle_groups(vec![TessellationTriangleGroup::new(None, vec![0])])
    .unwrap();
    ir.model.tessellations.push(mesh);
    let losses = plan_losses(&ir);
    assert!(
        losses.iter().any(
            |loss| loss.code.local_code() == "writer.tessellation-metadata-omitted"
                && loss
                    .message
                    .starts_with("1 tessellation triangle group record(s)")
        ),
        "{losses:#?}"
    );
    let decoded = crate::test_support::ir::encode_decode(&ir);
    assert_eq!(decoded.model.tessellations.len(), 1);
}

#[test]
fn a_body_the_encoder_cannot_write_is_left_out_and_the_others_are_written() {
    let mut ir = source_less_cube();
    let mut wire = ir.geometry.bodies[0].clone();
    wire.id = BodyId::mint("other:model:body#wire").unwrap();
    wire.kind = BodyKind::Wire;
    ir.geometry.bodies.push(wire);
    let losses = plan_losses(&ir);
    let bodies = loss(&losses, "writer.bodies-omitted").unwrap();
    assert!(
        bodies.message.contains("other:model:body#wire")
            && !bodies
                .message
                .contains(&format!("{} (", ir.geometry.bodies[0].id.as_str())),
        "{}",
        bodies.message
    );
    let decoded = crate::test_support::ir::encode_decode(&ir);
    assert_eq!(decoded.geometry.faces.len(), 6);
}

#[test]
fn a_procedural_surface_without_a_cache_leaves_its_body_out() {
    let mut ir = source_less_cube();
    let surface = ir.geometry.surfaces[0].id.as_str().to_owned();
    ir.geometry.surfaces[0].geometry = SurfaceGeometry::Procedural {
        construction: ProceduralSurfaceId::mint("other:model:surface-construction#0").unwrap(),
        cache: None,
    };
    let losses = plan_losses(&ir);
    let bodies = loss(&losses, "writer.bodies-omitted").unwrap();
    assert!(
        bodies.message.contains(ir.geometry.bodies[0].id.as_str())
            && bodies.message.contains(&surface),
        "{}",
        bodies.message
    );
    assert!(loss(&losses, "output.empty").is_some(), "{losses:#?}");
    let decoded = crate::test_support::ir::encode_decode(&ir);
    assert!(decoded.geometry.faces.is_empty());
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
fn a_body_whose_every_face_has_no_record_is_left_out() {
    let mut ir = source_less_cube();
    cadmpeg_test_support::cacheless::extrude_first_face(&mut ir);
    let extrusion = ir.geometry.faces[0].surface.clone();
    for face in &mut ir.geometry.faces {
        face.surface = extrusion.clone();
    }
    let losses = plan_losses(&ir);
    let bodies = loss(&losses, "writer.bodies-omitted").unwrap();
    assert!(
        bodies.message.contains(ir.geometry.bodies[0].id.as_str()),
        "{}",
        bodies.message
    );
    assert!(loss(&losses, "output.empty").is_some(), "{losses:#?}");
}

#[test]
fn an_edge_on_a_cacheless_intersection_is_written_without_its_curve() {
    let mut ir = source_less_cube();
    let edge = cadmpeg_test_support::cacheless::intersect_first_edge(&mut ir);
    let losses = plan_losses(&ir);
    assert!(
        loss(&losses, "writer.bodies-omitted").is_none(),
        "{losses:#?}"
    );
    let curves = loss(&losses, "writer.edge-curves-omitted").unwrap();
    assert!(curves.message.contains(edge.as_str()), "{}", curves.message);
    let decoded = crate::test_support::ir::encode_decode(&ir);
    assert_eq!(decoded.geometry.faces.len(), 6);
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
fn a_face_binding_whose_colour_differs_from_the_face_colour_is_named_and_the_body_written() {
    use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
    use cadmpeg_ir::topology::Color;
    let mut ir = source_less_cube();
    let face = ir.geometry.faces[0].id.clone();
    ir.geometry.faces[0].color = Color::new(1.0, 0.0, 0.0, 1.0);
    let appearance = Appearance {
        id: cadmpeg_ir::ids::AppearanceId::mint("other:model:appearance#blue").unwrap(),
        name: Some("Blue".into()),
        asset_guid: None,
        library_id: None,
        visual_guid: None,
        physical_token: None,
        schema: None,
        category: None,
        base_color: Color::new(0.0, 0.0, 1.0, 1.0),
        properties: std::collections::BTreeMap::new(),
        textures: Vec::new(),
    };
    ir.model.appearance_bindings.push(AppearanceBinding {
        id: "other:model:appearance-binding#blue".try_into().unwrap(),
        target: AppearanceTarget::Face(face).into(),
        appearance: appearance.id.clone(),
        precedence: None,
        source_entity_id: None,
        visible: None,
        channels: std::collections::BTreeMap::default(),
        native_ref: None,
    });
    ir.model.appearances.push(appearance);
    let losses = plan_losses(&ir);
    assert!(
        loss(&losses, "writer.bodies-omitted").is_none(),
        "{losses:#?}"
    );
    assert!(
        losses.iter().any(
            |loss| loss.code.local_code() == "writer.appearance-bindings-omitted"
                && loss.message.contains("other:model:appearance-binding#blue")
        ),
        "{losses:#?}"
    );
    let decoded = crate::test_support::ir::encode_decode(&ir);
    assert_eq!(decoded.geometry.faces.len(), 6);
}

#[test]
fn a_carrier_that_states_a_fit_tolerance_is_written_and_the_tolerance_named() {
    use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
    let mut ir = source_less_cube();
    let mut nurbs = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsSurfaceLanes::new(
            vec![
                vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)],
                vec![Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 1.0, 0.0)],
            ],
            None,
        ),
        false,
    )
    .unwrap();
    nurbs.set_cache_fit_tolerance(Some(0.01_f64.try_into().unwrap()));
    let surface = ir.geometry.surfaces[0].id.clone();
    ir.geometry.surfaces[0].geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs));
    let losses = plan_losses(&ir);
    assert!(
        loss(&losses, "writer.bodies-omitted").is_none(),
        "{losses:#?}"
    );
    let note = loss(&losses, "writer.cache-tolerances-omitted").expect("named tolerance");
    assert!(note.message.contains("largest 0.01 mm"), "{}", note.message);
    assert!(note.message.contains(surface.as_str()), "{}", note.message);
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
