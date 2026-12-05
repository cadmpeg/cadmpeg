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
fn end_caps_confirm_a_two_direction_reversal() {
    let ir = model();
    let evidence = Evidence::new(&ir.geometry, &ir.model.tessellations);
    for (start, first, second, expected) in [
        (4.0, 4.0, 6.0, true),
        (4.0, 6.0, 4.0, false),
        (5.0, 5.0, 5.0, false),
    ] {
        let mut swept = extrusion(start, 1.0, false);
        swept.reach = Reach::TwoSided { first, second };
        assert_eq!(evidence.confirms(&swept), expected);
    }
}
