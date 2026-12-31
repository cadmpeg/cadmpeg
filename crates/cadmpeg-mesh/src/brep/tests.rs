// SPDX-License-Identifier: Apache-2.0
//! Synthetic meshes through [`add_mesh_body`].

use cadmpeg_check::validate::validate_neutral;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::topology::BodyKind;
use cadmpeg_ir::unknown::part::Cause;

use super::{
    add_mesh_body, repair, weld, MeshBrepError, MeshBrepOptions, MeshBrepSummary, MeshInput,
};

type Positions = Vec<[f64; 3]>;
type Triangles = Vec<[u32; 3]>;

fn index(value: usize) -> u32 {
    u32::try_from(value).unwrap()
}

fn convert(
    positions: &[[f64; 3]],
    triangles: &[[u32; 3]],
) -> Result<(CadIr, MeshBrepSummary), MeshBrepError> {
    let mut ir = CadIr::empty();
    let input = MeshInput {
        namespace: ["mesh", "facet"],
        scope: "body/0",
        name: Some("test body"),
        color: None,
        positions,
        triangles,
        groups: None,
    };
    let summary = add_mesh_body(&mut ir, &input, MeshBrepOptions::default())?;
    ir.finalize();
    Ok((ir, summary))
}

pub(super) fn assert_valid(ir: &CadIr) {
    let mut rooted = ir.clone();
    cadmpeg_ir::examples::add_document_root(&mut rooted);
    let report = validate_neutral(&rooted).unwrap();
    let errors: Vec<_> = report
        .findings
        .iter()
        .filter(|f| f.severity >= cadmpeg_ir::report::Severity::Error)
        .map(|f| f.message.clone())
        .collect();
    assert!(errors.is_empty(), "validation errors: {errors:?}");
}

fn quads_to_triangles(quads: &[[u32; 4]]) -> Triangles {
    quads
        .iter()
        .flat_map(|&[a, b, c, d]| [[a, b, c], [a, c, d]])
        .collect()
}

fn cube_corners(origin: [f64; 3], size: f64) -> Positions {
    let [x, y, z] = origin;
    let s = size;
    vec![
        [x, y, z],
        [x + s, y, z],
        [x + s, y + s, z],
        [x, y + s, z],
        [x, y, z + s],
        [x + s, y, z + s],
        [x + s, y + s, z + s],
        [x, y + s, z + s],
    ]
}

const CUBE_QUADS: [[u32; 4]; 6] = [
    [0, 3, 2, 1],
    [4, 5, 6, 7],
    [0, 1, 5, 4],
    [1, 2, 6, 5],
    [2, 3, 7, 6],
    [3, 0, 4, 7],
];

fn cube() -> (Positions, Triangles) {
    (
        cube_corners([0.0; 3], 10.0),
        quads_to_triangles(&CUBE_QUADS),
    )
}

fn body_kind(ir: &CadIr) -> BodyKind {
    ir.geometry.bodies.first().unwrap().kind
}

#[test]
fn unit_cube_has_six_faces() {
    let (positions, triangles) = cube();
    let (ir, summary) = convert(&positions, &triangles).unwrap();
    assert_eq!((summary.faces, summary.edges, summary.vertices), (6, 12, 8));
    assert!(summary.closed);
    assert_eq!((summary.open_edges, summary.non_manifold_edges), (0, 0));
    assert!((summary.signed_volume_mm3 - 1000.0).abs() < 1e-6);
    assert_eq!(body_kind(&ir), BodyKind::Solid);
    assert_eq!(ir.geometry.coedges.len(), 24);
    assert_valid(&ir);
}

#[test]
fn inside_out_cube_is_reversed() {
    let (positions, mut triangles) = cube();
    for triangle in &mut triangles {
        triangle.swap(1, 2);
    }
    let (ir, summary) = convert(&positions, &triangles).unwrap();
    assert!(summary.reversed);
    assert!(summary.closed);
    assert!((summary.signed_volume_mm3 - 1000.0).abs() < 1e-6);
    assert_eq!(body_kind(&ir), BodyKind::Solid);
    assert_valid(&ir);
}

fn noise(state: &mut u64) -> f64 {
    *state = state
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    let high = u32::try_from(*state >> 33).unwrap();
    f64::from(high) / f64::from(1_u32 << 30) - 1.0
}

fn grid_cube(n: u32, jitter: f64) -> (Positions, Triangles) {
    grid_cube_with([n; 6], jitter)
}

fn grid_cube_with(counts: [u32; 6], jitter: f64) -> (Positions, Triangles) {
    let size = 10.0;
    let faces: [([f64; 3], [f64; 3], [f64; 3]); 6] = [
        ([0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]),
        ([0.0, 0.0, size], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        ([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
        ([size, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
        ([0.0, size, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        ([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]),
    ];
    let mut state = 12345_u64;
    let (mut positions, mut triangles) = (Vec::new(), Vec::new());
    for ((origin, u, v), n) in faces.into_iter().zip(counts) {
        let base = index(positions.len());
        for j in 0..=n {
            for i in 0..=n {
                let (s, t) = (
                    f64::from(i) / f64::from(n) * size,
                    f64::from(j) / f64::from(n) * size,
                );
                let mut p = [0.0; 3];
                for k in 0..3 {
                    p[k] = origin[k] + u[k] * s + v[k] * t + jitter * noise(&mut state);
                }
                positions.push(p);
            }
        }
        let at = |i: u32, j: u32| base + j * (n + 1) + i;
        for j in 0..n {
            for i in 0..n {
                triangles.push([at(i, j), at(i + 1, j), at(i + 1, j + 1)]);
                triangles.push([at(i, j), at(i + 1, j + 1), at(i, j + 1)]);
            }
        }
    }
    (positions, triangles)
}

#[test]
fn tessellated_jittered_cube_merges_back_to_six_faces() {
    let (positions, triangles) = grid_cube(3, 1.0e-7);
    let (ir, summary) = convert(&positions, &triangles).unwrap();
    assert_eq!((summary.faces, summary.edges, summary.vertices), (6, 12, 8));
    assert!(summary.closed, "{summary:?}");
    assert_eq!(summary.welded_points, 40);
    assert_valid(&ir);
}

#[test]
fn tessellated_cube_keeps_collinear_vertices_when_tolerance_is_exceeded() {
    let (mut positions, triangles) = grid_cube(2, 0.0);
    for p in &mut positions {
        if (p[0] - 5.0).abs() < 1e-9 && p[1].abs() < 1e-9 && p[2].abs() < 1e-9 {
            p[1] -= 0.1;
        }
    }
    let (ir, summary) = convert(&positions, &triangles).unwrap();
    assert!(summary.vertices > 8 && summary.faces > 6, "{summary:?}");
    assert_valid(&ir);
}

fn plate_with_hole() -> (Positions, Triangles) {
    let outer = [[0.0, 0.0], [20.0, 0.0], [20.0, 20.0], [0.0, 20.0]];
    let inner = [[7.0, 7.0], [13.0, 7.0], [13.0, 13.0], [7.0, 13.0]];
    let mut positions = Vec::new();
    for z in [0.0, 2.0] {
        for [x, y] in outer.into_iter().chain(inner) {
            positions.push([x, y, z]);
        }
    }
    let at = |layer: u32, ring: u32, k: u32| layer * 8 + ring * 4 + k % 4;
    let mut triangles = Vec::new();
    for k in 0..4 {
        let (o0, o1, i1, i0) = (at(1, 0, k), at(1, 0, k + 1), at(1, 1, k + 1), at(1, 1, k));
        triangles.push([o0, o1, i1]);
        triangles.push([o0, i1, i0]);
        let (o0, o1, i1, i0) = (at(0, 0, k), at(0, 0, k + 1), at(0, 1, k + 1), at(0, 1, k));
        triangles.push([o0, i1, o1]);
        triangles.push([o0, i0, i1]);
        let wall = [at(0, 0, k), at(0, 0, k + 1), at(1, 0, k + 1), at(1, 0, k)];
        triangles.extend(quads_to_triangles(&[wall]));
        let hole = [at(0, 1, k + 1), at(0, 1, k), at(1, 1, k), at(1, 1, k + 1)];
        triangles.extend(quads_to_triangles(&[hole]));
    }
    (positions, triangles)
}

#[test]
fn plate_with_through_hole_has_inner_loops() {
    let (positions, triangles) = plate_with_hole();
    let (ir, summary) = convert(&positions, &triangles).unwrap();
    assert_eq!(
        (summary.faces, summary.edges, summary.vertices),
        (10, 24, 16)
    );
    assert!(summary.closed);
    let with_hole = ir
        .geometry
        .faces
        .iter()
        .filter(|f| f.loops.stated().count() == 2)
        .count();
    assert_eq!(with_hole, 2);
    assert!(ir
        .geometry
        .faces
        .iter()
        .filter(|f| f.loops.stated().count() == 2)
        .all(|f| matches!(f.loops, cadmpeg_ir::topology::FaceLoops::Classified { .. })));
    assert_valid(&ir);
}

fn cylinder(segments: u32, radius: f64, height: f64) -> (Positions, Triangles) {
    let mut positions = Vec::new();
    for z in [0.0, height] {
        for k in 0..segments {
            let angle = std::f64::consts::TAU * f64::from(k) / f64::from(segments);
            positions.push([radius * angle.cos(), radius * angle.sin(), z]);
        }
    }
    let (bottom_centre, top_centre) = (2 * segments, 2 * segments + 1);
    positions.push([0.0, 0.0, 0.0]);
    positions.push([0.0, 0.0, height]);
    let mut triangles = Vec::new();
    for k in 0..segments {
        let next = (k + 1) % segments;
        let (b0, b1, t0, t1) = (k, next, segments + k, segments + next);
        triangles.extend(quads_to_triangles(&[[b0, b1, t1, t0]]));
        triangles.push([bottom_centre, b1, b0]);
        triangles.push([top_centre, t0, t1]);
    }
    (positions, triangles)
}

#[test]
fn faceted_cylinder_has_side_faces_and_two_caps() {
    let (positions, triangles) = cylinder(32, 10.0, 20.0);
    let (ir, summary) = convert(&positions, &triangles).unwrap();
    assert_eq!(
        (summary.faces, summary.edges, summary.vertices),
        (34, 96, 64)
    );
    assert!(summary.closed);
    assert_valid(&ir);
}

#[test]
fn fine_cylinder_does_not_drift_into_one_face() {
    let (positions, triangles) = cylinder(360, 10.0, 20.0);
    let (ir, summary) = convert(&positions, &triangles).unwrap();
    assert_eq!(summary.faces, 362);
    assert_valid(&ir);
}

#[test]
fn two_disjoint_cubes_are_two_regions_of_one_body() {
    let (mut positions, mut triangles) = cube();
    let offset = index(positions.len());
    positions.extend(cube_corners([100.0, 0.0, 0.0], 5.0));
    triangles.extend(quads_to_triangles(
        &CUBE_QUADS.map(|q| q.map(|i| i + offset)),
    ));
    let (ir, summary) = convert(&positions, &triangles).unwrap();
    assert_eq!(
        (summary.faces, summary.edges, summary.vertices),
        (12, 24, 16)
    );
    assert_eq!(summary.shells, 2);
    assert_eq!(
        (ir.geometry.bodies.len(), ir.geometry.regions.len()),
        (1, 2)
    );
    assert_eq!(body_kind(&ir), BodyKind::Solid);
    assert_valid(&ir);
}

#[test]
fn cube_without_top_is_a_sheet_with_four_open_edges() {
    let (positions, _) = cube();
    let quads: Vec<[u32; 4]> = CUBE_QUADS
        .iter()
        .copied()
        .filter(|q| *q != CUBE_QUADS[1])
        .collect();
    let (ir, summary) = convert(&positions, &quads_to_triangles(&quads)).unwrap();
    assert_eq!(summary.open_edges, 4);
    assert!(!summary.closed);
    assert_eq!((summary.faces, summary.edges, summary.vertices), (5, 12, 8));
    assert_eq!(body_kind(&ir), BodyKind::Sheet);
    assert_valid(&ir);
}

#[test]
fn hostile_inputs_are_refused_without_panic() {
    let (positions, triangles) = cube();
    let mut bad_index = triangles.clone();
    bad_index[3][1] = 99;
    assert_eq!(
        convert(&positions, &bad_index).unwrap_err(),
        MeshBrepError::IndexOutOfRange {
            triangle: 3,
            index: 99
        }
    );
    let mut nan = positions.clone();
    nan[2][1] = f64::NAN;
    assert_eq!(
        convert(&nan, &triangles).unwrap_err(),
        MeshBrepError::NonFinitePosition { index: 2 }
    );
    assert_eq!(convert(&positions, &[]).unwrap_err(), MeshBrepError::Empty);
    assert_eq!(convert(&[], &[]).unwrap_err(), MeshBrepError::Empty);
    assert_eq!(
        convert(&positions, &[[0, 0, 1], [1, 2, 2]]).unwrap_err(),
        MeshBrepError::AllDegenerate
    );
    let collinear = [[0.0; 3], [1.0, 0.0, 0.0], [2.0, 0.0, 0.0]];
    assert_eq!(
        convert(&collinear, &[[0, 1, 2]]).unwrap_err(),
        MeshBrepError::AllDegenerate
    );
    assert_eq!(MeshBrepError::AllDegenerate.cause(), Cause::Unreadable);
    let within_weld = [[0.0; 3], [1.0e-4, 0.0, 0.0], [0.0, 1.0e-4, 0.0]];
    let collapsed = convert(&within_weld, &[[0, 1, 2]]).unwrap_err();
    assert_eq!(collapsed, MeshBrepError::Collapsed);
    assert_eq!(collapsed.cause(), Cause::Undecoded);
    assert_eq!(MeshBrepError::Empty.cause(), Cause::Undecoded);
    assert_eq!(
        convert(
            &[[1.0e300, 0.0, 0.0], [0.0; 3], [0.0, 1.0, 0.0]],
            &[[0, 1, 2]]
        )
        .unwrap_err(),
        MeshBrepError::CoordinateTooLarge
    );
    let mut ir = CadIr::empty();
    for tolerance in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        let input = MeshInput {
            namespace: ["mesh", "facet"],
            scope: "x",
            name: None,
            color: None,
            positions: &positions,
            triangles: &triangles,
            groups: None,
        };
        let options = MeshBrepOptions {
            weld_tolerance_mm: tolerance,
            ..MeshBrepOptions::default()
        };
        assert_eq!(
            add_mesh_body(&mut ir, &input, options).unwrap_err(),
            MeshBrepError::InvalidTolerance
        );
    }
    assert!(ir.geometry.bodies.is_empty());
}

#[test]
fn three_triangles_on_one_edge_become_a_sheet() {
    let positions = vec![
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [0.0, 10.0, 0.0],
        [0.0, -10.0, 0.0],
        [0.0, 0.0, 10.0],
    ];
    let triangles = vec![[0, 1, 2], [1, 0, 3], [0, 1, 4]];
    let (ir, summary) = convert(&positions, &triangles).unwrap();
    assert_eq!(summary.non_manifold_edges, 1);
    assert!(!summary.closed);
    assert_eq!(body_kind(&ir), BodyKind::Sheet);
    assert_valid(&ir);
}

#[test]
fn same_direction_pair_is_split_and_reported() {
    let positions = vec![
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [0.0, 10.0, 0.0],
        [0.0, -10.0, 0.0],
    ];
    let triangles = vec![[0, 1, 2], [0, 1, 3]];
    let (ir, summary) = convert(&positions, &triangles).unwrap();
    assert_eq!(summary.non_manifold_edges, 1);
    assert_eq!(body_kind(&ir), BodyKind::Sheet);
    assert_valid(&ir);
}

#[test]
fn conversion_is_deterministic() {
    let (positions, triangles) = grid_cube(3, 1.0e-7);
    let (first, first_summary) = convert(&positions, &triangles).unwrap();
    let (second, second_summary) = convert(&positions, &triangles).unwrap();
    assert_eq!(first_summary, second_summary);
    assert_eq!(
        first.to_canonical_json().unwrap(),
        second.to_canonical_json().unwrap()
    );
}

#[test]
fn triangle_groups_stop_planar_merging_and_survive_split_and_reversal() {
    let (positions, mut triangles) = cube();
    for tri in &mut triangles {
        tri.swap(1, 2);
    }
    let mut groups = vec![0_u32; triangles.len()];
    groups[2] = 1;
    groups[3] = 2;
    let mut ir = CadIr::empty();
    let input = MeshInput {
        namespace: ["mesh", "facet"],
        scope: "grouped",
        name: Some("grouped"),
        color: None,
        positions: &positions,
        triangles: &triangles,
        groups: Some(&groups),
    };
    let summary = add_mesh_body(&mut ir, &input, MeshBrepOptions::default()).unwrap();
    ir.finalize();
    assert!(summary.reversed);
    assert_eq!(summary.faces, 7);
    assert_eq!(summary.face_groups.len(), 7);
    assert_eq!(summary.face_groups.iter().filter(|&&g| g == 1).count(), 1);
    assert_eq!(summary.face_groups.iter().filter(|&&g| g == 2).count(), 1);
    assert_eq!(summary.face_groups.iter().filter(|&&g| g == 0).count(), 5);
    assert_valid(&ir);

    let split_pos = vec![
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [10.0, 10.0, 0.0],
        [5.0, 0.0, 0.0],
        [5.0, -5.0, 0.0],
    ];
    let split_tris = vec![[0, 1, 2], [0, 4, 3]];
    let split_groups = vec![7_u32, 9_u32];
    let mut ir2 = CadIr::empty();
    let input2 = MeshInput {
        namespace: ["mesh", "facet"],
        scope: "split-grouped",
        name: Some("split-grouped"),
        color: None,
        positions: &split_pos,
        triangles: &split_tris,
        groups: Some(&split_groups),
    };
    let s2 = add_mesh_body(&mut ir2, &input2, MeshBrepOptions::default()).unwrap();
    ir2.finalize();
    assert_eq!(s2.t_junction_splits, 1);
    assert_eq!(s2.face_groups.iter().filter(|&&g| g == 7).count(), 1);
    assert_eq!(s2.face_groups.iter().filter(|&&g| g == 9).count(), 1);
    assert_valid(&ir2);
}

#[test]
fn weld_joins_points_across_a_cell_boundary() {
    let positions = [
        [0.000_999_9, 0.0, 0.0],
        [0.001_000_1, 0.0, 0.0],
        [5.0, 0.0, 0.0],
    ];
    let welded = weld::weld(&positions, &[[0, 1, 2]], 0.001).unwrap();
    assert_eq!(welded.positions.len(), 2);
    assert_eq!(welded.map, vec![0, 0, 1]);
}

fn sphere(slices: u32, stacks: u32, radius: f64) -> (Positions, Triangles) {
    let mut positions = vec![[0.0, 0.0, radius]];
    for i in 1..stacks {
        let polar = std::f64::consts::PI * f64::from(i) / f64::from(stacks);
        for j in 0..slices {
            let azimuth = std::f64::consts::TAU * f64::from(j) / f64::from(slices);
            positions.push([
                radius * polar.sin() * azimuth.cos(),
                radius * polar.sin() * azimuth.sin(),
                radius * polar.cos(),
            ]);
        }
    }
    positions.push([0.0, 0.0, -radius]);
    let south = index(positions.len() - 1);
    let ring = |i: u32, j: u32| 1 + (i - 1) * slices + j % slices;
    let mut triangles = Vec::new();
    for j in 0..slices {
        triangles.push([0, ring(1, j), ring(1, j + 1)]);
        triangles.push([south, ring(stacks - 1, j + 1), ring(stacks - 1, j)]);
    }
    for i in 1..stacks - 1 {
        for j in 0..slices {
            let (a, b, c, d) = (
                ring(i, j),
                ring(i + 1, j),
                ring(i + 1, j + 1),
                ring(i, j + 1),
            );
            triangles.push([a, b, c]);
            triangles.push([a, c, d]);
        }
    }
    (positions, triangles)
}

#[test]
fn small_sphere_is_valid() {
    let (positions, triangles) = sphere(16, 8, 10.0);
    let (ir, summary) = convert(&positions, &triangles).unwrap();
    assert!(summary.closed);
    assert_valid(&ir);
}

fn box_mesh(sides: [f64; 3]) -> (Positions, Triangles) {
    let positions = cube_corners([0.0; 3], 1.0)
        .into_iter()
        .map(|p| [p[0] * sides[0], p[1] * sides[1], p[2] * sides[2]])
        .collect();
    (positions, quads_to_triangles(&CUBE_QUADS))
}

#[test]
fn t_junction_between_two_quads_is_split() {
    let positions = vec![
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [1.0, 1.0, 0.0],
        [0.0, 1.0, 0.0],
        [1.0, 0.0, 0.0],
        [2.0, 0.0, 0.0],
        [2.0, 0.5, 0.0],
        [1.0, 0.5, 0.0],
        [1.0, 0.5, 0.0],
        [2.0, 0.5, 0.0],
        [2.0, 1.0, 0.0],
        [1.0, 1.0, 0.0],
    ];
    let triangles = quads_to_triangles(&[[0, 1, 2, 3], [4, 5, 6, 7], [8, 9, 10, 11]]);
    let (ir, summary) = convert(&positions, &triangles).unwrap();
    assert_eq!(summary.t_junction_splits, 1);
    assert_eq!(summary.open_edges, 7, "{summary:?}");
    assert!(!summary.closed);
    assert_eq!(body_kind(&ir), BodyKind::Sheet);
    assert_valid(&ir);
}

#[test]
fn cube_of_independent_faces_with_t_junctions_is_one_solid() {
    for jitter in [0.0, 1.0e-4] {
        let (positions, triangles) = grid_cube_with([1, 2, 3, 4, 5, 7], jitter);
        let (ir, summary) = convert(&positions, &triangles).unwrap();
        assert!(summary.t_junction_splits > 0, "{summary:?}");
        assert!(summary.closed, "{summary:?}");
        assert!(!summary.reversed);
        assert_eq!(
            (summary.faces, summary.edges, summary.vertices),
            (6, 12, 8),
            "jitter {jitter}: {summary:?}"
        );
        assert!((summary.signed_volume_mm3 - 1000.0).abs() < 1.0);
        assert_eq!(body_kind(&ir), BodyKind::Solid);
        assert_valid(&ir);
    }
}

#[test]
fn inside_out_cube_with_t_junctions_is_reversed() {
    let (positions, mut triangles) = grid_cube_with([2, 3, 1, 4, 2, 3], 0.0);
    for triangle in &mut triangles {
        triangle.swap(1, 2);
    }
    let (ir, summary) = convert(&positions, &triangles).unwrap();
    assert!(summary.closed && summary.reversed, "{summary:?}");
    assert!(summary.signed_volume_mm3 > 999.0);
    assert_eq!(body_kind(&ir), BodyKind::Solid);
    assert_valid(&ir);
}

#[test]
fn open_cube_with_t_junctions_stays_a_sheet() {
    let (positions, triangles) = grid_cube_with([1, 2, 3, 4, 5, 7], 0.0);
    let top = 2 * 2 * 2;
    let kept: Triangles = triangles
        .iter()
        .enumerate()
        .filter(|(i, _)| !(2..2 + top).contains(i))
        .map(|(_, t)| *t)
        .collect();
    let (ir, summary) = convert(&positions, &kept).unwrap();
    assert!(!summary.closed && summary.open_edges > 0, "{summary:?}");
    assert_eq!(body_kind(&ir), BodyKind::Sheet);
    assert_valid(&ir);
}

#[test]
fn ten_micrometre_plate_survives_the_weld() {
    let (positions, triangles) = box_mesh([10.0, 10.0, 0.01]);
    let (ir, summary) = convert(&positions, &triangles).unwrap();
    assert_eq!(summary.dropped_degenerate_triangles, 0);
    assert_eq!((summary.faces, summary.vertices), (6, 8));
    assert!(summary.closed);
    assert!((summary.signed_volume_mm3 - 1.0).abs() < 1.0e-9);
    assert_eq!(body_kind(&ir), BodyKind::Solid);
    assert_valid(&ir);
}

#[test]
fn micrometre_plate_is_rebuilt_with_the_fine_weld() {
    let (positions, triangles) = box_mesh([10.0, 10.0, 0.001]);
    let (ir, summary) = convert(&positions, &triangles).unwrap();
    assert!(summary.fine_weld);
    assert!(summary.closed);
    assert_eq!(summary.dropped_degenerate_triangles, 0);
    assert_eq!((summary.faces, summary.vertices), (6, 8));
    assert!((summary.signed_volume_mm3 - 0.1).abs() < 1.0e-9);
    assert_eq!(body_kind(&ir), BodyKind::Solid);
    assert_valid(&ir);
}

#[test]
fn repair_leaves_distant_vertices_alone() {
    let positions = [
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [0.0, 10.0, 0.0],
        [5.0, -0.5, 0.0],
        [10.0, -0.5, 0.0],
    ];
    let triangles = [[0, 1, 2], [3, 4, 1]];
    let repaired = repair::split_t_junctions(&positions, &triangles, 0.01).unwrap();
    assert_eq!(repaired.splits, 0);
    assert_eq!(repaired.tris, triangles);
}

#[test]
fn repair_stops_at_the_probe_budget() {
    let mut positions: Vec<[f64; 3]> = Vec::new();
    let mut triangles: Vec<[u32; 3]> = Vec::new();
    let long = 2000_u32;
    for k in 0..long {
        let y = f64::from(k);
        let base = index(positions.len());
        positions.extend([[0.0, y, 0.0], [1.0e5, y, 0.0], [0.0, y, 1.0]]);
        triangles.push([base, base + 1, base + 2]);
    }
    let on_last = index(positions.len());
    positions.extend([
        [5.0e4, f64::from(long - 1), 0.0],
        [5.0e4, 5.0e3, 0.0],
        [5.0e4 + 1.0, 5.0e3, 0.0],
    ]);
    triangles.push([on_last, on_last + 1, on_last + 2]);
    for k in 0..4000 {
        let x = 2.0e6 + f64::from(k) * 0.1;
        let base = index(positions.len());
        positions.extend([[x, 0.0, 0.0], [x + 0.05, 0.0, 0.0], [x, 0.05, 0.0]]);
        triangles.push([base, base + 1, base + 2]);
    }
    let repaired = repair::split_t_junctions(&positions, &triangles, 0.01).unwrap();
    assert_eq!(repaired.splits, 0);
    assert_eq!(repaired.tris, triangles);
}

#[test]
fn double_sided_quad_becomes_single_sided_sheet_with_open_edges() {
    let positions = [
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [10.0, 10.0, 0.0],
        [0.0, 10.0, 0.0],
    ];
    let triangles = [[0, 1, 2], [0, 2, 3], [0, 2, 1], [0, 3, 2]];
    let (ir, summary) = convert(&positions, &triangles).unwrap();
    assert_eq!(summary.deduped_double_sided_triangles, 2);
    assert_eq!(summary.triangles, 2);
    assert_eq!(summary.faces, 1);
    assert_eq!(summary.open_edges, 4);
    assert!(!summary.closed);
    assert_eq!(body_kind(&ir), BodyKind::Sheet);
    assert_valid(&ir);
}

#[test]
fn crack_between_independent_faces_closes() {
    let (mut positions, triangles) = grid_cube(1, 0.0);
    for p in &mut positions[4..8] {
        p[2] += 0.004;
    }
    let (ir, summary) = convert(&positions, &triangles).unwrap();
    assert!(summary.crack_merged_points > 0, "{summary:?}");
    assert!(summary.closed, "{summary:?}");
    assert_eq!((summary.faces, summary.vertices), (6, 8));
    assert_eq!(body_kind(&ir), BodyKind::Solid);
    assert_valid(&ir);
}

#[test]
fn crack_wider_than_the_tolerance_stays_open() {
    let (mut positions, triangles) = grid_cube(1, 0.0);
    for p in &mut positions[4..8] {
        p[2] += 0.05;
    }
    let (_, summary) = convert(&positions, &triangles).unwrap();
    assert_eq!(summary.crack_merged_points, 0);
    assert!(!summary.closed);
}

#[test]
fn two_cubes_touching_along_an_edge_pair_up() {
    let mut positions = cube_corners([0.0; 3], 10.0);
    let mut triangles = quads_to_triangles(&CUBE_QUADS);
    let offset = index(positions.len());
    positions.extend(cube_corners([10.0, 10.0, 0.0], 10.0));
    triangles.extend(
        quads_to_triangles(&CUBE_QUADS)
            .into_iter()
            .map(|t| t.map(|i| i + offset)),
    );
    let (ir, summary) = convert(&positions, &triangles).unwrap();
    assert!(summary.closed, "{summary:?}");
    assert!((summary.signed_volume_mm3 - 2000.0).abs() < 1e-6);
    assert_eq!(body_kind(&ir), BodyKind::Solid);
    assert_valid(&ir);
}

fn add_cube(
    positions: &mut Positions,
    triangles: &mut Triangles,
    origin: [f64; 3],
    size: f64,
    inward: bool,
) {
    let offset = index(positions.len());
    positions.extend(cube_corners(origin, size));
    let mut added = quads_to_triangles(&CUBE_QUADS.map(|q| q.map(|i| i + offset)));
    if inward {
        for triangle in &mut added {
            triangle.swap(1, 2);
        }
    }
    triangles.extend(added);
}

fn shells_of_regions(ir: &CadIr) -> Vec<usize> {
    ir.geometry
        .regions
        .iter()
        .map(|r| r.stated_shells().count())
        .collect()
}

#[test]
fn cube_with_inner_cavity_is_one_region_with_a_void_shell() {
    let (mut positions, mut triangles) = (Vec::new(), Vec::new());
    add_cube(&mut positions, &mut triangles, [0.0; 3], 10.0, false);
    add_cube(&mut positions, &mut triangles, [3.0; 3], 3.0, true);
    let (ir, summary) = convert(&positions, &triangles).unwrap();
    assert!(summary.closed && !summary.reversed, "{summary:?}");
    assert_eq!(shells_of_regions(&ir), [2]);
    assert_eq!((summary.faces, summary.shells), (12, 2));
    assert!((summary.signed_volume_mm3 - 973.0).abs() < 1e-6);
    assert_eq!(body_kind(&ir), BodyKind::Solid);
    assert_valid(&ir);
}

#[test]
fn inside_out_cavity_is_reversed_into_a_void() {
    let (mut positions, mut triangles) = (Vec::new(), Vec::new());
    add_cube(&mut positions, &mut triangles, [0.0; 3], 10.0, false);
    add_cube(&mut positions, &mut triangles, [3.0; 3], 3.0, false);
    let (ir, summary) = convert(&positions, &triangles).unwrap();
    assert_eq!(summary.reversed_components, 1);
    assert_eq!(shells_of_regions(&ir), [2]);
    assert!((summary.signed_volume_mm3 - 973.0).abs() < 1e-6);
    assert_valid(&ir);
}

#[test]
fn separate_cubes_are_outer_even_when_one_is_inside_out() {
    let (mut positions, mut triangles) = (Vec::new(), Vec::new());
    add_cube(&mut positions, &mut triangles, [0.0; 3], 10.0, false);
    add_cube(&mut positions, &mut triangles, [50.0, 0.0, 0.0], 5.0, true);
    let (ir, summary) = convert(&positions, &triangles).unwrap();
    assert_eq!(summary.reversed_components, 1);
    assert_eq!(shells_of_regions(&ir), [1, 1]);
    assert!((summary.signed_volume_mm3 - 1125.0).abs() < 1e-6);
    assert_valid(&ir);
}

#[test]
fn cavity_touching_the_outer_shell_at_a_vertex_stays_a_void() {
    let (mut positions, mut triangles) = (Vec::new(), Vec::new());
    add_cube(&mut positions, &mut triangles, [0.0; 3], 10.0, false);
    let base = index(positions.len());
    positions.extend([
        [0.0, 0.0, 0.0],
        [4.0, 1.0, 1.0],
        [1.0, 4.0, 1.0],
        [1.0, 1.0, 4.0],
    ]);
    triangles.extend([[0, 1, 2], [0, 3, 1], [0, 2, 3], [1, 3, 2]].map(|t| t.map(|i| i + base)));
    let (ir, summary) = convert(&positions, &triangles).unwrap();
    assert!(summary.closed, "{summary:?}");
    assert_eq!(shells_of_regions(&ir), [2]);
    assert!((summary.signed_volume_mm3 - 991.0).abs() < 1e-6);
    assert_valid(&ir);
}

#[test]
fn solid_inside_a_cavity_is_a_second_region() {
    let (mut positions, mut triangles) = (Vec::new(), Vec::new());
    add_cube(&mut positions, &mut triangles, [0.0; 3], 30.0, false);
    add_cube(&mut positions, &mut triangles, [5.0; 3], 20.0, true);
    add_cube(&mut positions, &mut triangles, [10.0; 3], 10.0, false);
    let (ir, summary) = convert(&positions, &triangles).unwrap();
    assert!(!summary.reversed);
    assert_eq!(shells_of_regions(&ir), [2, 1]);
    assert!((summary.signed_volume_mm3 - (27_000.0 - 8_000.0 + 1_000.0)).abs() < 1e-6);
    assert_valid(&ir);
}

#[test]
fn double_sided_zero_volume_component_becomes_single_sided_sheet() {
    let (mut positions, mut triangles) = cube();
    let base = index(positions.len());
    positions.extend([[50.0, 0.0, 0.0], [51.0, 0.0, 0.0], [50.0, 1.0, 0.0]]);
    triangles.extend([[base, base + 1, base + 2], [base, base + 2, base + 1]]);
    let (ir, summary) = convert(&positions, &triangles).unwrap();
    assert_eq!(summary.deduped_double_sided_triangles, 1);
    assert_eq!((summary.faces, ir.geometry.regions.len()), (7, 2));
    assert!(!summary.closed);
    assert_eq!(body_kind(&ir), BodyKind::Sheet);
    assert_valid(&ir);
}

#[test]
fn cavity_thinner_than_the_plane_tolerance_is_kept() {
    let (mut positions, mut triangles) = (Vec::new(), Vec::new());
    add_cube(&mut positions, &mut triangles, [0.0; 3], 10.0, false);
    add_cube(&mut positions, &mut triangles, [3.0; 3], 0.01, true);
    let (ir, summary) = convert(&positions, &triangles).unwrap();
    assert_eq!(summary.triangles, 24);
    assert_eq!(shells_of_regions(&ir), [2]);
    assert!(!summary.reversed);
    assert_valid(&ir);
}

fn cube_with_sliver_on_top_edge() -> (Positions, Triangles) {
    let (mut positions, _) = cube();
    positions.push([5.0, 0.0004, 10.0003]);
    let apex = index(positions.len() - 1);
    let mut triangles = quads_to_triangles(&[
        CUBE_QUADS[0],
        CUBE_QUADS[2],
        CUBE_QUADS[3],
        CUBE_QUADS[4],
        CUBE_QUADS[5],
    ]);
    triangles.extend([[7, 4, apex], [7, apex, 5], [7, 5, 6], [4, 5, apex]]);
    (positions, triangles)
}

#[test]
fn sliver_face_reduced_to_two_vertices_is_removed_and_neighbours_join() {
    let (positions, triangles) = cube_with_sliver_on_top_edge();
    let (ir, summary) = convert(&positions, &triangles).unwrap();
    assert!(summary.closed);
    assert_eq!(summary.collapsed_faces, 1);
    assert_eq!((summary.faces, summary.edges, summary.vertices), (6, 12, 8));
    assert!(ir
        .geometry
        .loops
        .iter()
        .all(|l| matches!(&l.boundary, cadmpeg_ir::topology::LoopBoundary::Ring(r) if r.coedges().len() >= 3)));
    for coedge in &ir.geometry.coedges {
        let other = ir
            .geometry
            .coedges
            .iter()
            .find(|c| c.id == coedge.radial_next)
            .unwrap();
        assert_ne!(other.id, coedge.id);
        assert_eq!(other.edge, coedge.edge);
        assert_eq!(other.radial_next, coedge.id);
    }
    assert_eq!(body_kind(&ir), BodyKind::Solid);
    assert_valid(&ir);
}

fn nesting_of(
    positions: &[[f64; 3]],
    triangles: &[[u32; 3]],
) -> (super::mesh::Mesh, super::nesting::Nesting) {
    let welded = weld::weld(positions, triangles, 0.001).unwrap();
    let mesh = super::mesh::Mesh::build(welded, triangles, None, 0.001).unwrap();
    let adjacency = super::adjacency::build(&mesh.tris).unwrap();
    let nesting = super::nesting::components(&mesh, &adjacency.twin).unwrap();
    (mesh, nesting)
}

#[test]
fn open_sliver_beside_a_solid_is_kept() {
    let (mut positions, mut triangles) = cube();
    let base = index(positions.len());
    positions.extend([[30.0, 0.0, 0.0], [30.01, 0.0, 0.0], [30.0, 0.01, 0.0]]);
    triangles.push([base, base + 1, base + 2]);
    let (mesh, nesting) = nesting_of(&positions, &triangles);
    assert!(nesting.rewrite(&mesh).unwrap().is_none());

    let (mut positions, mut triangles) = cube();
    let base = index(positions.len());
    positions.extend([[30.0, 0.0, 0.0], [30.05, 0.0, 0.0], [30.025, 0.002, 0.0]]);
    triangles.push([base, base + 1, base + 2]);
    let (ir, summary) = convert(&positions, &triangles).unwrap();
    assert_eq!(summary.triangles, 13);
    assert_eq!(summary.faces, 7);
    assert!(!summary.closed);
    assert_eq!(body_kind(&ir), BodyKind::Sheet);
    assert_valid(&ir);
}

#[test]
fn nested_shells_in_a_row_take_the_innermost_shell_around_them() {
    let mut positions = Vec::new();
    let mut triangles = Vec::new();
    let sizes = [1.0, 2.0, 4.0];
    for group in 0..12_u32 {
        for size in sizes {
            let origin = [
                20.0 * f64::from(group) - size / 2.0,
                -size / 2.0,
                -size / 2.0,
            ];
            add_cube(&mut positions, &mut triangles, origin, size, false);
        }
    }
    let (mesh, mut nesting) = nesting_of(&positions, &triangles);
    nesting.nest(&mesh).unwrap();
    assert_eq!(nesting.components.len(), 36);
    for (position, component) in nesting.components.iter().enumerate() {
        let level = position % sizes.len();
        assert_eq!(component.depth, sizes.len() - 1 - level);
        assert_eq!(
            component.parent,
            (level + 1 < sizes.len()).then_some(position + 1)
        );
    }
}

#[test]
fn coincident_opposite_pair_on_solid_edge_closes() {
    let mut positions = cube_corners([0.0; 3], 10.0);
    let mut triangles = quads_to_triangles(&CUBE_QUADS);
    let offset = index(positions.len());
    positions.extend(cube_corners([10.0, 0.0, 0.0], 10.0));
    triangles.extend(
        quads_to_triangles(&CUBE_QUADS)
            .into_iter()
            .map(|t| t.map(|i| i + offset)),
    );
    let (ir, summary) = convert(&positions, &triangles).unwrap();
    assert!(summary.closed, "{summary:?}");
    assert_eq!(summary.non_manifold_edges, 0);
    assert!((summary.signed_volume_mm3 - 2000.0).abs() < 1e-6);
    assert_eq!(body_kind(&ir), BodyKind::Solid);
    assert_valid(&ir);
}

#[test]
fn double_sided_zero_volume_sheet_stays_a_sheet() {
    let positions = cube_corners([0.0; 3], 10.0);
    let mut triangles = quads_to_triangles(&CUBE_QUADS[..5]);
    let opposite: Vec<[u32; 3]> = triangles.iter().map(|&[a, b, c]| [a, c, b]).collect();
    triangles.extend(opposite);
    let (ir, summary) = convert(&positions, &triangles).unwrap();
    assert!(!summary.closed, "{summary:?}");
    assert_eq!(body_kind(&ir), BodyKind::Sheet);
    assert_valid(&ir);
}

#[test]
fn fine_weld_is_skipped_when_extent_raises_it_above_requested() {
    let positions = vec![[2000.0, 0.0, 0.0], [2010.0, 0.0, 0.0], [2000.0, 10.0, 0.0]];
    let (ir, summary) = convert(&positions, &[[0, 1, 2]]).unwrap();
    assert!(!summary.closed);
    assert!(!summary.fine_weld);
    assert_eq!(body_kind(&ir), BodyKind::Sheet);
    assert_valid(&ir);
}

#[test]
fn a_triangle_that_a_closed_crack_collapses_is_counted() {
    let (mut positions, mut triangles) = grid_cube(1, 0.0);
    for p in &mut positions[4..8] {
        p[2] += 0.004;
    }
    let (_, without) = convert(&positions, &triangles).unwrap();
    assert_eq!(without.dropped_degenerate_triangles, 0);
    let [x, y, z] = positions[0];
    let first = index(positions.len());
    positions.extend([[x, y, z], [x, y, z - 0.004], [x - 5.0, y - 5.0, z]]);
    triangles.push([first, first + 1, first + 2]);
    let (_, with) = convert(&positions, &triangles).unwrap();
    assert_eq!(with.dropped_degenerate_triangles, 1, "{with:?}");
}

#[test]
fn corners_off_their_planes_state_the_distance() {
    let tolerances = |size: f64, jitter: f64| {
        let (mut positions, triangles) = (cube_corners([0.0; 3], size), cube().1);
        positions[0][2] += jitter;
        let (ir, _) = convert(&positions, &triangles).unwrap();
        let vertices: Vec<_> = (ir.geometry.vertices.iter())
            .filter_map(|vertex| vertex.tolerance)
            .collect();
        let edges = (ir.geometry.edges.iter())
            .filter(|edge| edge.tolerance.is_some())
            .count();
        (vertices, edges)
    };
    let (vertices, edges) = tolerances(10.0, 0.0);
    assert!(vertices.is_empty());
    assert_eq!(edges, 0);
    let (vertices, edges) = tolerances(10.0, 2.0e-5);
    assert!(!vertices.is_empty());
    assert!(vertices.iter().all(|tolerance| tolerance.get() < 2.1e-5));
    assert!(edges > 0);
}

#[test]
fn single_triangle_collapsed_by_close_cracks_returns_collapsed() {
    let positions = [[0.0, 0.0, 0.0], [0.02, 0.0, 0.0], [0.0, 0.02, 0.0]];
    let err = convert(&positions, &[[0, 1, 2]]).unwrap_err();
    assert_eq!(err, MeshBrepError::Collapsed);
}

#[test]
fn nesting_budget_exhaustion_does_not_turn_separate_cube_into_void() {
    let mut positions = Vec::new();
    let mut triangles = Vec::new();
    // Closed manifold C-shaped solid extruded along Z in [0, 10] with gap [2, 10] x [2, 8].
    let profile: [[f64; 2]; 8] = [
        [0.0, 0.0],
        [10.0, 0.0],
        [10.0, 2.0],
        [2.0, 2.0],
        [2.0, 8.0],
        [10.0, 8.0],
        [10.0, 10.0],
        [0.0, 10.0],
    ];
    for &[x, y] in &profile {
        positions.push([x, y, 0.0]);
    }
    for &[x, y] in &profile {
        positions.push([x, y, 10.0]);
    }
    let n = 8_u32;
    // Side walls (outward CCW).
    for i in 0..n {
        let j = (i + 1) % n;
        triangles.push([i, j, j + n]);
        triangles.push([i, j + n, i + n]);
    }
    // Bottom cap (z = 0, normal -Z) and top cap (z = 10, normal +Z) split into 3 rectangles.
    let rects: [[u32; 4]; 3] = [[0, 1, 2, 3], [0, 3, 4, 7], [4, 5, 6, 7]];
    for [a, b, c, d] in rects {
        triangles.push([a, d, c]);
        triangles.push([a, c, b]);
        triangles.push([a + n, b + n, c + n]);
        triangles.push([a + n, c + n, d + n]);
    }
    // Separate small cube standing inside the C-shape's open gap (bbox strictly inside [0,10]^3).
    add_cube(&mut positions, &mut triangles, [4.0, 4.0, 4.0], 2.0, false);

    let (mesh, mut nesting) = nesting_of(&positions, &triangles);
    assert_eq!(nesting.components.len(), 2);
    assert!(nesting.components.iter().all(|c| c.closed));
    nesting.nest_with_budget(&mesh, 1).unwrap();
    let cube_idx = nesting
        .components
        .iter()
        .position(|c| (c.volume.abs() - 8.0).abs() < 1e-6)
        .expect("separate cube component");
    assert!(nesting.budget_exhausted > 0);
    assert_eq!(
        nesting.components[cube_idx].depth, 0,
        "exhausted budget must not classify a separate cube as a cavity"
    );
    assert_eq!(nesting.components[cube_idx].parent, None);
}

#[test]
fn partial_nesting_budget_leaves_component_unnested_and_unreversed() {
    let mut positions = Vec::new();
    let mut triangles = Vec::new();
    // Three concentric positive-volume cubes: inner (vol 8) sits inside middle (vol 216) and outer (vol 1000).
    // With budget 12, inner checks one enclosing shell (12 tris) and runs out before the second,
    // so it must stay unnested (depth 0, parent None) and must not be reversed as a depth-1 void.
    add_cube(
        &mut positions,
        &mut triangles,
        [-1.0, -1.0, -1.0],
        2.0,
        false,
    );
    add_cube(
        &mut positions,
        &mut triangles,
        [-3.0, -3.0, -3.0],
        6.0,
        false,
    );
    add_cube(
        &mut positions,
        &mut triangles,
        [-5.0, -5.0, -5.0],
        10.0,
        false,
    );

    let (mesh, mut nesting) = nesting_of(&positions, &triangles);
    assert_eq!(nesting.components.len(), 3);
    nesting.nest_with_budget(&mesh, 12).unwrap();
    let inner_idx = nesting
        .components
        .iter()
        .position(|c| (c.volume.abs() - 8.0).abs() < 1e-6)
        .expect("inner cube component");
    assert_eq!(nesting.components[inner_idx].depth, 0);
    assert_eq!(nesting.components[inner_idx].parent, None);
    assert!(
        nesting.rewrite(&mesh).unwrap().is_none(),
        "partially tested inner shell must not be reversed by wrong_sign"
    );
}

#[test]
fn large_oblique_box_rounded_to_f32_metres_keeps_six_faces() {
    let shift = 60_000.0_f64;
    let angle = 0.37_f64;
    let (ca, sa) = (angle.cos(), angle.sin());
    let rot_round = |[x, y, z]: [f64; 3]| -> [f64; 3] {
        let rx = x * ca - y * sa + shift;
        let ry = x * sa + y * ca + shift;
        let rz = z + shift;
        // Round to f32 metres and convert back to mm, matching HSF stream storage.
        let round_m = |mm: f64| {
            let m = mm / 1000.0;
            let bytes = cadmpeg_core::convert::f32_from_f64(m)
                .unwrap()
                .to_le_bytes();
            f64::from(f32::from_le_bytes(bytes)) * 1000.0
        };
        [round_m(rx), round_m(ry), round_m(rz)]
    };
    let (raw_pos, triangles) = grid_cube(8, 0.0);
    let positions: Vec<[f64; 3]> = raw_pos
        .into_iter()
        .map(|p| rot_round([p[0] * 100.0, p[1] * 100.0, p[2] * 100.0]))
        .collect();
    let (ir, summary) = convert(&positions, &triangles).unwrap();
    assert_eq!(
        summary.faces, 6,
        "large oblique box should keep 6 planar faces"
    );
    assert_eq!(body_kind(&ir), BodyKind::Solid);
    assert_valid(&ir);
}
