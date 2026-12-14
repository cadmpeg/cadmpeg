// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::math::Point3;

use super::{key, longer_edge, opposite_angles_pass_half_turn, FLIP_SLACK_SINE};

#[test]
fn an_equilateral_triangle_splits_the_edge_with_the_lower_vertex_ids() {
    let points = [
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(1.0, 0.0, 0.0),
        Point3::new(0.5, 3.0_f64.sqrt() / 2.0, 0.0),
    ];
    let first = (0, 1);
    let second = (1, 2);
    assert_eq!(
        longer_edge(&points, first, second),
        key(first.0, first.1).cmp(&key(second.0, second.1))
    );
}

#[test]
fn last_place_length_noise_does_not_change_the_split_edge() {
    let one = 1.0_f64;
    let above = f64::from_bits(one.to_bits() + 1);
    let points = [
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(one, 0.0, 0.0),
        Point3::new(above, 0.0, 0.0),
    ];
    assert_eq!(
        longer_edge(&points, (0, 1), (0, 2)),
        key(0, 1).cmp(&key(0, 2))
    );
}

#[test]
fn a_clearly_longer_edge_wins() {
    let points = [
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(1.0, 0.0, 0.0),
        Point3::new(3.0, 0.0, 0.0),
    ];
    assert_eq!(
        longer_edge(&points, (0, 1), (0, 2)),
        std::cmp::Ordering::Less
    );
}

/// Two triangles of a flat square in the parameter plane, with the surface
/// normal `+z` at every corner: the mesh folds when a triangle's corners
/// lie on the surface in the opposite turn.
fn square(points: Vec<Point3>) -> super::Mesh {
    use cadmpeg_ir::math::Vector3;
    super::Mesh {
        uv: vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
        normals: vec![Some(Vector3::new(0.0, 0.0, 1.0)); 4],
        scales: vec![[1.0, 1.0]; 4],
        points,
        triangles: super::adjacency(vec![[0, 1, 2], [0, 2, 3]], &[None; 4]).unwrap(),
        anisotropy: [1.0, 1.0],
    }
}

#[test]
fn edge_flip_keeps_a_fixed_diagonal_and_flips_an_unfixed_one() {
    let mut mesh = square(vec![
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(2.0, 0.0, 0.0),
        Point3::new(2.0, 2.0, 0.0),
        Point3::new(0.0, 1.0, 0.0),
    ]);
    mesh.uv = vec![[0.0, 0.0], [2.0, 0.0], [2.0, 2.0], [0.0, 1.0]];
    let mut fixed = mesh.clone();
    fixed.triangles =
        super::adjacency(vec![[0, 1, 2], [0, 2, 3]], &[Some(2), None, None, None]).unwrap();
    fixed.flip().unwrap();
    assert_eq!(
        fixed
            .triangles
            .iter()
            .map(|t| t.corners())
            .collect::<Vec<_>>(),
        [[0, 1, 2], [0, 2, 3]]
    );

    mesh.flip().unwrap();
    assert_eq!(
        mesh.triangles
            .iter()
            .map(|t| t.corners())
            .collect::<Vec<_>>(),
        [[1, 2, 3], [1, 3, 0]]
    );
}

#[test]
fn a_triangle_against_the_surface_normal_folds_the_mesh() {
    let flat = square(vec![
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(1.0, 0.0, 0.0),
        Point3::new(1.0, 1.0, 0.0),
        Point3::new(0.0, 1.0, 0.0),
    ]);
    assert!(!flat.folded());
    // The fourth corner lands across the diagonal, turning the second
    // triangle over.
    let folded = square(vec![
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(1.0, 0.0, 0.0),
        Point3::new(1.0, 1.0, 0.0),
        Point3::new(1.0, 0.0, 0.0),
    ]);
    assert!(folded.folded());
}

/// The turned-over second triangle holds half the square's model area.
#[test]
fn the_folded_share_is_the_area_of_the_turned_triangles() {
    let flat = square(vec![
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(1.0, 0.0, 0.0),
        Point3::new(1.0, 1.0, 0.0),
        Point3::new(0.0, 1.0, 0.0),
    ]);
    assert_eq!(flat.folded_share(), 0.0);
    let folded = square(vec![
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(1.0, 0.0, 0.0),
        Point3::new(1.0, 1.0, 0.0),
        Point3::new(1.0, 0.0, 0.0),
    ]);
    assert!((folded.folded_share() - 0.5).abs() < 1e-12);
}

/// Height of a triangle's corners above its surface: twice the chord limit.
const LIFT: f64 = 0.02;
/// Chord limit of the lifted-triangle test.
const CHORD: f64 = 0.01;

/// A triangle whose sides are within the chord limit but whose corners lie
/// off the surface misses the limit by a gap no split closes, so it stays.
#[test]
fn a_triangle_within_the_chord_limit_stays_whole() {
    use cadmpeg_core::decode::WorkBudget;
    use cadmpeg_ir::index::ModelIndex;

    let ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let index = ModelIndex::new_model_only(&ir);
    let work = WorkBudget::new(1 << 20);
    let carrier = crate::surface::Carrier::new(
        &index,
        &work,
        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        &ir.geometry.faces[0].surface,
    )
    .unwrap();
    let uv = vec![[0.5, 0.5], [0.504, 0.5], [0.5, 0.504]];
    let mut points = Vec::new();
    let mut normals = Vec::new();
    for at in &uv {
        let on = carrier.point(*at).unwrap().unwrap();
        let normal = carrier.normal(*at).unwrap().unwrap();
        let lift = LIFT / normal.norm();
        points.push(Point3::new(
            on.x + lift * normal.x,
            on.y + lift * normal.y,
            on.z + lift * normal.z,
        ));
        normals.push(Some(normal));
    }
    let mut mesh = super::Mesh {
        uv,
        points,
        normals,
        scales: vec![[1.0, 1.0]; 3],
        triangles: super::adjacency(vec![[0, 1, 2]], &[Some(1), Some(2), Some(0)]).unwrap(),
        anisotropy: [1.0, 1.0],
    };
    let limits = super::Limits {
        chord: CHORD,
        angle: 0.25,
        max_vertices: 1000,
    };
    mesh.refine(&carrier, &limits, None).unwrap();
    assert_eq!(mesh.uv.len(), 3);
}

#[test]
fn adjacency_marks_every_use_of_an_ambiguous_edge() {
    assert_eq!(std::mem::size_of::<super::Tri>(), 28);
    let tris =
        super::adjacency(vec![[0, 1, 2], [1, 0, 3], [0, 1, 4], [5, 6, 5]], &[None; 7]).unwrap();
    assert!(tris.iter().all(|tri| tri.adj[0] == super::NON_MANIFOLD));
    assert_eq!(tris[3].adj[1], super::NON_MANIFOLD);
}

#[test]
fn flips_transfer_fixed_sides_and_reciprocal_links() {
    let mut mesh = square(Vec::new());
    mesh.uv[3] = [0.0, 0.5];
    let fixed = [Some(1), Some(2), Some(3), Some(0)];
    mesh.triangles = super::adjacency(vec![[0, 1, 2], [0, 2, 3]], &fixed).unwrap();
    mesh.flip().unwrap();
    assert_eq!(
        mesh.triangles,
        super::adjacency(vec![[1, 2, 3], [1, 3, 0]], &fixed).unwrap()
    );
}

/// The angle-sum test of a flip agrees with summing the two angles by
/// `atan2` wherever the sum lies more than `1e-12` from the threshold, over
/// corners of every shape and scale, and at the straight-angle limits.
#[test]
fn the_flip_test_agrees_with_the_summed_angles() {
    use cadmpeg_ir::math::portable::Portable;
    let angle = |[at, from, to]: [[f64; 2]; 3]| {
        let (a, b) = (
            [from[0] - at[0], from[1] - at[1]],
            [to[0] - at[0], to[1] - at[1]],
        );
        let sine = (a[0] * b[1] - a[1] * b[0]).abs();
        let cosine = a[0] * b[0] + a[1] * b[1];
        if sine == 0.0 && cosine == 0.0 {
            0.0
        } else {
            sine.portable_atan2(cosine)
        }
    };
    let threshold = std::f64::consts::PI + FLIP_SLACK_SINE;
    // A linear congruential sequence keeps the corners reproducible.
    let mut state = 0x2545_f491_4f6c_dd1d_u64;
    let mut next = || {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let unit = f64::from(u32::try_from(state >> 32).unwrap()) / f64::from(u32::MAX);
        unit * 2.0 - 1.0
    };
    let mut checked = 0;
    for round in 0..200_000 {
        let scale = [1e-6, 1.0, 1e4][round % 3];
        let mut point = || [next() * scale, next() * scale];
        let corners = [[point(), point(), point()], [point(), point(), point()]];
        let sum = angle(corners[0]) + angle(corners[1]);
        if (sum - threshold).abs() <= 1e-12 {
            continue;
        }
        checked += 1;
        assert_eq!(
            opposite_angles_pass_half_turn(corners[0], corners[1]),
            sum > threshold,
            "{corners:?}: {sum}"
        );
    }
    assert!(checked > 190_000);
    let straight = [[0.0, 0.0], [1.0, 0.0], [-2.0, 0.0]];
    let flat = [[0.0, 0.0], [1.0, 0.0], [3.0, 0.0]];
    assert!(opposite_angles_pass_half_turn(straight, straight));
    assert!(!opposite_angles_pass_half_turn(straight, flat));
    assert!(!opposite_angles_pass_half_turn(flat, flat));
    let square = [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]];
    assert!(!opposite_angles_pass_half_turn(square, square));
}
