// SPDX-License-Identifier: Apache-2.0

use super::*;
use cadmpeg_ir::document::{CadIr, Topology};
use cadmpeg_ir::math::Point3;
use std::collections::HashSet;

fn model() -> CadIr {
    cadmpeg_ir::examples::unit_cube().expect("synthetic cube")
}

fn extrusion(start: f64, normal: f64, reversed: bool) -> Swept {
    Swept {
        origin: Point3::new(0.0, 0.0, start),
        normal: Vector3::new(0.0, 0.0, normal),
        points: Some(
            [(2.0, 2.0), (8.0, 2.0), (8.0, 8.0), (2.0, 8.0)]
                .into_iter()
                .map(|(x, y)| Point3::new(x, y, start))
                .collect(),
        ),
        adds: true,
        reach: Reach::OneSided {
            reversed,
            depth: Some(10.0),
        },
    }
}

fn contradicts(ir: &CadIr, swept: &Swept) -> bool {
    Evidence::new(&ir.geometry, &ir.model.tessellations).verdict(swept) == Some(false)
}

fn remove_cap(geometry: &mut Topology, z: f64) {
    let ids: HashSet<_> = geometry
        .surfaces
        .iter()
        .filter_map(|surface| {
            let SolvedSurfaceGeometry::Plane(plane) = surface.geometry.solved()? else {
                return None;
            };
            (plane.frame().axis().as_raw().z.abs() == 1.0 && plane.origin().get().z == z)
                .then_some(surface.id.clone())
        })
        .collect();
    geometry.faces.retain(|face| !ids.contains(&face.surface));
}

#[test]
fn opposite_caps_contradict_implicit_and_reversed_travel() {
    let ir = model();
    for (start, normal, reversed, expected) in [
        (10.0, 1.0, false, true),
        (10.0, -1.0, false, false),
        (0.0, 1.0, false, false),
        (0.0, -1.0, false, true),
        (10.0, 1.0, true, false),
        (10.0, -1.0, true, true),
        (0.0, 1.0, true, true),
        (0.0, -1.0, true, false),
    ] {
        assert_eq!(
            contradicts(&ir, &extrusion(start, normal, reversed)),
            expected
        );
    }
}

#[test]
fn absent_caps_do_not_contradict_implicit_travel() {
    for missing in [0.0, 10.0] {
        let mut ir = model();
        remove_cap(&mut ir.geometry, missing);
        assert!(!contradicts(&ir, &extrusion(10.0, 1.0, false)));
    }
}

#[test]
fn cut_witness_uses_the_cavity_face_sense() {
    let mut ir = model();
    for face in &mut ir.geometry.faces {
        face.sense = Sense::Reversed;
    }
    let mut swept = extrusion(10.0, 1.0, false);
    swept.adds = false;
    assert!(contradicts(&ir, &swept));
}

#[test]
fn placed_body_caps_are_compared_in_model_space() {
    let mut ir = model();
    ir.geometry.bodies[0].transform = Transform::affine([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 20.0],
    ]);
    assert!(contradicts(&ir, &extrusion(30.0, 1.0, false)));
}

#[test]
fn bounded_planar_meshes_supply_finite_cap_witnesses() {
    use cadmpeg_ir::tessellation::{Tessellation, TessellationId, TessellationMesh};
    let mut ir = model();
    ir.geometry.loops.clear();
    ir.geometry.coedges.clear();
    ir.geometry.edges.clear();
    ir.geometry.vertices.clear();
    ir.geometry.points.clear();
    ir.geometry.curves.clear();
    for (i, face) in ir.geometry.faces.iter().enumerate() {
        let surface = ir
            .geometry
            .surfaces
            .iter()
            .find(|s| s.id == face.surface)
            .unwrap();
        let Some(SolvedSurfaceGeometry::Plane(plane)) = surface.geometry.solved() else {
            continue;
        };
        if plane.frame().axis().as_raw().z.abs() != 1.0 {
            continue;
        }
        let z = plane.origin().get().z + EPS_CAP_MESH_DISTANCE / 2.0;
        let mut mesh = Tessellation::new(
            TessellationId::mint(format!("synthetic:travel:mesh#{i}")).unwrap(),
            TessellationMesh::List {
                vertices: vec![
                    Point3::new(0.0, 0.0, z),
                    Point3::new(10.0, 0.0, z),
                    Point3::new(10.0, 10.0, z),
                    Point3::new(0.0, 10.0, z),
                ],
                triangles: vec![[0, 1, 2], [0, 2, 3]],
            },
            Vec::new(),
        )
        .unwrap();
        mesh.of = cadmpeg_ir::tessellation::Meshed::Body {
            body: ir.geometry.bodies[0].id.clone(),
            faces: vec![face.id.clone()],
        };
        ir.model.tessellations.push(mesh);
    }
    let swept = extrusion(10.0, 1.0, false);
    assert!(contradicts(&ir, &swept));
    let witness = evidence(
        &ir.geometry,
        &ir.model.tessellations,
        &WorkBudget::new(MAX_WITNESS_WORK),
        true,
    )
    .unwrap();
    assert_ne!(verdict(&swept, &witness, &WorkBudget::new(0)), Some(false));
}

#[test]
fn mesh_work_counts_each_face_and_triangle_vertex() {
    use cadmpeg_ir::tessellation::{Tessellation, TessellationId, TessellationMesh};
    let mut ir = model();
    let mut mesh = Tessellation::new(
        TessellationId::mint("synthetic:travel:mesh#shared").unwrap(),
        TessellationMesh::List {
            vertices: vec![
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(10.0, 0.0, 0.0),
                Point3::new(0.0, 10.0, 0.0),
            ],
            triangles: (0..300).map(|_| [0, 1, 2]).collect(),
        },
        Vec::new(),
    )
    .unwrap();
    mesh.of = cadmpeg_ir::tessellation::Meshed::Body {
        body: ir.geometry.bodies[0].id.clone(),
        faces: ir
            .geometry
            .faces
            .iter()
            .map(|face| face.id.clone())
            .collect(),
    };
    ir.model.tessellations.push(mesh);
    assert!(evidence(
        &ir.geometry,
        &ir.model.tessellations,
        &WorkBudget::new(4000),
        true
    )
    .is_none());
}

#[test]
fn the_solid_span_bounds_circles_and_refuses_unknown_edges() {
    let mut solid = Solid {
        points: vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 0.0, 10.0)],
        circles: vec![(Point3::new(0.0, 0.0, 1.0), Vector3::new(1.0, 0.0, 0.0), 2.0)],
        unknown: false,
    };
    let z = Vector3::new(0.0, 0.0, 1.0);
    assert_eq!(
        solid.span(Point3::new(0.0, 0.0, 0.0), z),
        Some((-1.0, 10.0))
    );
    solid.unknown = true;
    assert_eq!(solid.span(Point3::new(0.0, 0.0, 0.0), z), None);
}

#[test]
fn end_caps_hold_or_contradict_a_two_direction_reversal() {
    let ir = model();
    let evidence = Evidence::new(&ir.geometry, &ir.model.tessellations);
    for (reversed, first, second, expected) in [
        (true, 4.0, 6.0, Some(true)),
        (true, 6.0, 4.0, Some(false)),
        (false, 4.0, 6.0, Some(false)),
        (false, 6.0, 4.0, Some(true)),
        (true, 5.0, 5.0, None),
    ] {
        let mut swept = extrusion(4.0, 1.0, false);
        swept.reach = Reach::TwoSided {
            reversed,
            first,
            second,
        };
        assert_eq!(evidence.verdict(&swept), expected, "{reversed} {first}");
    }
}

#[test]
fn the_floors_of_a_two_direction_cut_hold_or_contradict_its_reversal() {
    let mut ir = model();
    for face in &mut ir.geometry.faces {
        face.sense = Sense::Reversed;
    }
    let evidence = Evidence::new(&ir.geometry, &ir.model.tessellations);
    for (reversed, first, second, expected) in [
        (true, 4.0, 6.0, Some(true)),
        (false, 4.0, 6.0, Some(false)),
        (true, 5.0, 5.0, None),
    ] {
        let mut swept = extrusion(4.0, 1.0, false);
        swept.adds = false;
        swept.reach = Reach::TwoSided {
            reversed,
            first,
            second,
        };
        assert_eq!(evidence.verdict(&swept), expected, "{reversed} {first}");
    }
}

/// The unit cube whose top face mesh leaves the square from `(4, 4)` to
/// `(6, 6)` open.
fn opened() -> CadIr {
    use cadmpeg_ir::tessellation::{Meshed, Tessellation, TessellationId, TessellationMesh};
    let mut ir = model();
    let top = ir
        .geometry
        .faces
        .iter()
        .find(|face| {
            let surface = ir.geometry.surfaces.iter().find(|s| s.id == face.surface);
            matches!(
                surface.and_then(|surface| surface.geometry.solved()),
                Some(SolvedSurfaceGeometry::Plane(plane)) if plane.origin().get().z == 10.0
                    && plane.frame().axis().as_raw().z.abs() == 1.0
            )
        })
        .unwrap()
        .id
        .clone();
    let corners = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)];
    let inner = [(4.0, 4.0), (6.0, 4.0), (6.0, 6.0), (4.0, 6.0)];
    let mut mesh = Tessellation::new(
        TessellationId::mint("synthetic:travel:mesh#opening").unwrap(),
        TessellationMesh::List {
            vertices: corners
                .into_iter()
                .chain(inner)
                .map(|(x, y)| Point3::new(x, y, 10.0))
                .collect(),
            triangles: (0..4)
                .flat_map(|side| {
                    let next = (side + 1) % 4;
                    [[side, next, next + 4], [side, next + 4, side + 4]]
                })
                .collect(),
        },
        Vec::new(),
    )
    .unwrap();
    mesh.of = Meshed::Body {
        body: ir.geometry.bodies[0].id.clone(),
        faces: vec![top],
    };
    ir.model.tessellations.push(mesh);
    ir
}

/// A cut of the profile `corners` on the plane `z = 10` with normal
/// `(0, 0, normal)`.
fn cut(normal: f64, corners: [(f64, f64); 4]) -> Swept {
    Swept {
        origin: Point3::new(0.0, 0.0, 10.0),
        normal: Vector3::new(0.0, 0.0, normal),
        points: Some(
            corners
                .into_iter()
                .map(|(x, y)| Point3::new(x, y, 10.0))
                .collect(),
        ),
        adds: false,
        reach: Reach::OneSided {
            reversed: false,
            depth: None,
        },
    }
}

/// A cut enters the material against the outward normal of the face around
/// its opening, whichever sense its profile normal has.
#[test]
fn a_cut_enters_against_the_outward_normal_of_the_face_around_its_opening() {
    let ir = opened();
    let evidence = Evidence::new(&ir.geometry, &ir.model.tessellations);
    let opening = [(4.0, 4.0), (6.0, 4.0), (6.0, 6.0), (4.0, 6.0)];
    assert_eq!(evidence.entry(&cut(1.0, opening)), Some(true));
    assert_eq!(evidence.entry(&cut(-1.0, opening)), Some(false));
    let mut cavity = opened();
    for face in &mut cavity.geometry.faces {
        face.sense = Sense::Reversed;
    }
    let evidence = Evidence::new(&cavity.geometry, &cavity.model.tessellations);
    assert_eq!(evidence.entry(&cut(1.0, opening)), Some(false));
}

/// A face that covers the profile, an extrusion that adds material, and a
/// profile off every face leave the side unknown.
#[test]
fn a_covered_profile_states_no_entry() {
    let ir = model();
    let evidence = Evidence::new(&ir.geometry, &ir.model.tessellations);
    let inside = [(2.0, 2.0), (8.0, 2.0), (8.0, 8.0), (2.0, 8.0)];
    assert_eq!(evidence.entry(&cut(1.0, inside)), None);
    let opened = opened();
    let evidence = Evidence::new(&opened.geometry, &opened.model.tessellations);
    let mut adds = cut(1.0, [(4.0, 4.0), (6.0, 4.0), (6.0, 6.0), (4.0, 6.0)]);
    adds.adds = true;
    assert_eq!(evidence.entry(&adds), None);
    let off = [(4.0, 4.0), (16.0, 4.0), (16.0, 6.0), (4.0, 6.0)];
    assert_eq!(evidence.entry(&cut(1.0, off)), None);
}
