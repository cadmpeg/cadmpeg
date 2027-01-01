// SPDX-License-Identifier: Apache-2.0
//! Curved faces of meshes of known solids.

use cadmpeg_core::convert::f32_from_f64;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::topology::{BodyKind, Sense};

use super::holds_inside;
use crate::brep::tests::assert_valid;
use crate::brep::{add_mesh_body, MeshBrepOptions, MeshBrepSummary, MeshInput};

type Triangles = Vec<[u32; 3]>;

fn index(value: usize) -> u32 {
    u32::try_from(value).expect("a small mesh")
}

fn step(value: usize, count: usize) -> f64 {
    f64::from(index(value)) / f64::from(index(count))
}

/// The solid of a section of radius and height, from the lower to the upper
/// end of its axis, turned in `count` steps.
fn turned(section: &[[f64; 2]], count: usize) -> (Vec<[f64; 3]>, Triangles) {
    let mut positions = Vec::new();
    let mut rows = Vec::new();
    for &[radius, height] in section {
        let first = positions.len();
        if radius == 0.0 {
            positions.push([0.0, 0.0, height]);
            rows.push(vec![index(first); count]);
        } else {
            for k in 0..count {
                let (sin, cos) = (TAU * step(k, count)).sin_cos();
                positions.push([radius * cos, radius * sin, height]);
            }
            rows.push((first..first + count).map(index).collect());
        }
    }
    let mut triangles = Vec::new();
    for pair in rows.windows(2) {
        for k in 0..count {
            let next = (k + 1) % count;
            let [a, b, c, d] = [pair[0][k], pair[0][next], pair[1][next], pair[1][k]];
            triangles.extend([[a, b, c], [a, c, d]]);
        }
    }
    triangles.retain(|[a, b, c]| a != b && b != c && a != c);
    (positions, triangles)
}

/// A square plate with a round hole through it.
fn drilled(half: f64, radius: f64, height: f64, count: usize) -> (Vec<[f64; 3]>, Triangles) {
    let mut positions = Vec::new();
    for z in [0.0, height] {
        for k in 0..count {
            let (sin, cos) = (TAU * step(k, count)).sin_cos();
            let reach = half / sin.abs().max(cos.abs());
            positions.push([reach * cos, reach * sin, z]);
            positions.push([radius * cos, radius * sin, z]);
        }
    }
    let at = |level: usize, k: usize, inner: usize| index(2 * (level * count + k % count) + inner);
    let mut triangles = Vec::new();
    for k in 0..count {
        let mut quad = |[a, b, c, d]: [u32; 4]| triangles.extend([[a, b, c], [a, c, d]]);
        quad([at(1, k, 1), at(1, k, 0), at(1, k + 1, 0), at(1, k + 1, 1)]);
        quad([at(0, k, 0), at(0, k, 1), at(0, k + 1, 1), at(0, k + 1, 0)]);
        quad([at(0, k, 0), at(0, k + 1, 0), at(1, k + 1, 0), at(1, k, 0)]);
        quad([at(0, k + 1, 1), at(0, k, 1), at(1, k, 1), at(1, k + 1, 1)]);
    }
    (positions, triangles)
}

fn recognized(mesh: &(Vec<[f64; 3]>, Triangles)) -> (CadIr, MeshBrepSummary) {
    let (ir, summary) = converted(mesh);
    assert!(summary.closed);
    assert_eq!(ir.geometry.bodies[0].kind, BodyKind::Solid);
    (ir, summary)
}

fn converted((positions, triangles): &(Vec<[f64; 3]>, Triangles)) -> (CadIr, MeshBrepSummary) {
    let mut ir = CadIr::empty();
    let summary = add_mesh_body(
        &mut ir,
        &MeshInput {
            namespace: ["mesh", "facet"],
            scope: "0",
            name: None,
            color: None,
            positions,
            triangles,
            groups: None,
        },
        MeshBrepOptions {
            separate_bodies: true,
            recognize_curved: true,
            ..MeshBrepOptions::default()
        },
    )
    .expect("the mesh gives a body");
    ir.finalize();
    assert_valid(&ir);
    (ir, summary)
}

fn surfaces(ir: &CadIr) -> Vec<&SolvedSurfaceGeometry> {
    ir.geometry
        .surfaces
        .iter()
        .filter_map(|surface| match &surface.geometry {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_)) => None,
            SurfaceGeometry::Solved(solved) => Some(solved),
            SurfaceGeometry::Procedural { .. } => None,
        })
        .collect()
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1.0e-4
}

const CYLINDER: [[f64; 2]; 4] = [[0.0, 0.0], [5.0, 0.0], [5.0, 20.0], [0.0, 20.0]];

#[test]
fn a_tessellated_cylinder_has_two_curved_and_two_plane_faces() {
    let (ir, summary) = recognized(&turned(&CYLINDER, 48));
    assert_eq!((summary.faces, summary.curved_faces), (4, 2));
    assert_eq!((summary.edges, summary.vertices), (6, 4));
    for surface in surfaces(&ir) {
        let SolvedSurfaceGeometry::Cylinder(cylinder) = surface else {
            panic!("a cylinder, not {surface:?}")
        };
        assert!(close(cylinder.radius().get(), 5.0));
    }
}

#[test]
fn a_turned_cylinder_of_single_precision_keeps_its_radius() {
    let (mut positions, triangles) = turned(&CYLINDER, 64);
    let (sin, cos) = 0.7_f64.sin_cos();
    for p in &mut positions {
        let [x, y, z] = *p;
        let tilted = [x, y * cos - z * sin, y * sin + z * cos];
        *p = [
            tilted[0] * cos - tilted[1] * sin + 31.7,
            tilted[0] * sin + tilted[1] * cos - 12.3,
            tilted[2],
        ]
        .map(|c| f64::from(f32_from_f64(c).expect("a single")));
    }
    let (ir, summary) = recognized(&(positions, triangles));
    assert_eq!((summary.faces, summary.curved_faces), (4, 2));
    assert!(surfaces(&ir).iter().all(|surface| matches!(surface,
        SolvedSurfaceGeometry::Cylinder(c) if close(c.radius().get(), 5.0))));
}

#[test]
fn the_wall_of_a_hole_faces_the_axis() {
    let (ir, summary) = recognized(&drilled(10.0, 4.0, 5.0, 40));
    assert_eq!((summary.faces, summary.curved_faces), (8, 2));
    let walls: Vec<_> = ir
        .geometry
        .faces
        .iter()
        .filter(|face| face.sense == Sense::Reversed)
        .collect();
    assert_eq!(walls.len(), 2);
}

#[test]
fn a_cone_a_sphere_and_a_rounded_rim_are_recognized() {
    let cone = [[0.0, 0.0], [8.0, 0.0], [3.0, 10.0], [0.0, 10.0]];
    let (ir, summary) = recognized(&turned(&cone, 48));
    assert_eq!((summary.faces, summary.curved_faces), (4, 2));
    assert!(surfaces(&ir).iter().all(|surface| matches!(surface,
        SolvedSurfaceGeometry::Cone(c) if close(c.half_angle().get(), 0.5_f64.atan()))));

    let sphere: Vec<[f64; 2]> = (0..=24)
        .map(|k| {
            let (sin, cos) = (PI * step(k, 24)).sin_cos();
            [if k % 24 == 0 { 0.0 } else { 6.0 * sin }, -6.0 * cos]
        })
        .collect();
    let (ir, summary) = recognized(&turned(&sphere, 48));
    assert_eq!((summary.faces, summary.curved_faces), (2, 2));
    assert!(surfaces(&ir).iter().all(|surface| matches!(surface,
        SolvedSurfaceGeometry::Sphere(s) if close(s.radius().get(), 6.0))));

    let mut rounded = vec![[0.0, 0.0], [5.0, 0.0]];
    rounded.extend((0..=12).map(|k| {
        let (sin, cos) = (FRAC_PI_2 * step(k, 12)).sin_cos();
        [3.0 + 2.0 * cos, 8.0 + 2.0 * sin]
    }));
    rounded.push([0.0, 10.0]);
    let (ir, summary) = recognized(&turned(&rounded, 64));
    assert_eq!((summary.faces, summary.curved_faces), (6, 4));
    let rims = surfaces(&ir)
        .iter()
        .filter(|surface| {
            matches!(surface,
            SolvedSurfaceGeometry::Torus(t) if close(t.major_radius().get(), 3.0)
                && close(t.minor_radius().get(), 2.0))
        })
        .count();
    assert_eq!(rims, 2);
}

#[test]
fn a_triangle_over_the_tip_of_a_cone_needs_a_corner_there() {
    let corners = [[-1.0, -1.0, 0.0], [1.0, -1.0, 0.0], [0.0, 1.0, 0.0]];
    for (tip, crossed) in [
        ([0.0, 0.0, 0.001], true),
        ([0.0, -1.001, 0.0], true),
        ([0.0, 0.0, 0.1], false),
        ([0.0, -1.1, 0.0], false),
        ([0.0, 1.0, 0.001], false),
    ] {
        assert_eq!(holds_inside(corners, tip), crossed, "{tip:?}");
    }

    // A cone, and one that is nearly a plane.
    for (height, curved) in [(6.0, 2), (0.1, 0)] {
        let pointed = [[0.0, 0.0], [8.0, 0.0], [0.0, height]];
        let (_, summary) = recognized(&turned(&pointed, 48));
        assert_eq!(summary.curved_faces, curved);
    }
}

#[test]
fn a_shallow_cap_of_a_sphere_is_one_face_without_a_seam() {
    let cap = (0..=8).rev().map(|k| {
        let (sin, cos) = (PI / 4.0 * step(k, 8)).sin_cos();
        [if k == 0 { 0.0 } else { 6.0 * sin }, 6.0 * cos]
    });
    let rim = 6.0 * (PI / 4.0).sin();
    // On a plane, and at the end of a cylinder.
    for (base, faces) in [(rim, 2), (0.0, 4)] {
        let mut section = vec![[0.0, base]];
        if base < rim {
            section.push([rim, base]);
        }
        section.extend(cap.clone());
        let (ir, summary) = recognized(&turned(&section, 48));
        assert_eq!((summary.faces, summary.curved_faces), (faces, faces - 1));
        let spheres = surfaces(&ir)
            .iter()
            .filter(|surface| matches!(surface, SolvedSurfaceGeometry::Sphere(_)))
            .count();
        assert_eq!(spheres, 1);
    }
}

#[test]
fn a_hole_that_touches_the_outline_is_a_loop_of_its_own() {
    let positions = [
        [0.0, 0.0],
        [4.0, 0.0],
        [4.0, 4.0],
        [0.0, 4.0],
        [3.0, 1.0],
        [1.0, 3.0],
    ];
    let positions = positions.map(|[x, y]| [x, y, 0.0]).to_vec();
    let triangles = vec![[0, 1, 4], [1, 2, 4], [2, 5, 4], [2, 3, 5], [3, 0, 5]];
    let (ir, summary) = converted(&(positions, triangles));
    assert_eq!((summary.faces, ir.geometry.loops.len()), (1, 2));
    assert_eq!(ir.geometry.coedges.len(), 7);
}

#[test]
fn a_prism_and_a_shape_of_no_known_surface_stay_plane() {
    let (_, prism) = recognized(&turned(&CYLINDER, 8));
    assert_eq!((prism.faces, prism.curved_faces), (10, 0));

    let bowl: Vec<[f64; 2]> = (0..=10)
        .map(|k| {
            let radius = 10.0 * step(k, 10);
            [radius, radius.powi(4) / 1000.0]
        })
        .chain([[0.0, 10.0]])
        .collect();
    let (ir, _) = recognized(&turned(&bowl, 32));
    assert!(surfaces(&ir).iter().all(|surface| matches!(
        surface,
        SolvedSurfaceGeometry::Cone(_) | SolvedSurfaceGeometry::Sphere(_)
    )));
}

#[test]
fn a_capsule_keeps_its_cylinder_between_two_spheres() {
    let mut section: Vec<[f64; 2]> = (0..=12)
        .map(|k| {
            let (sin, cos) = (FRAC_PI_2 * step(k, 12)).sin_cos();
            [5.0 * sin, 5.0 - 5.0 * cos]
        })
        .collect();
    let upper: Vec<[f64; 2]> = section.iter().rev().map(|&[r, z]| [r, 40.0 - z]).collect();
    section.extend(upper);
    section[0][0] = 0.0;
    let (ir, summary) = recognized(&turned(&section, 48));
    assert_eq!(summary.faces, summary.curved_faces);
    let found = surfaces(&ir);
    let spheres = found
        .iter()
        .filter(|s| matches!(s, SolvedSurfaceGeometry::Sphere(s) if close(s.radius().get(), 5.0)))
        .count();
    let cylinders = found
        .iter()
        .filter(|s| matches!(s, SolvedSurfaceGeometry::Cylinder(c) if close(c.radius().get(), 5.0)))
        .count();
    assert_eq!((spheres, cylinders, found.len()), (4, 2, 6));
}
