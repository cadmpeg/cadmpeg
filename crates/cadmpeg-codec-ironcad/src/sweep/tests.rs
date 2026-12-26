// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::topology::Sense;
use cadmpeg_ir::transform::Transform;
use cadmpeg_test_support::polyhedron::{box_faces, polyhedron};
use cadmpeg_test_support::solids::{solid_cylinder, CYLINDER_HEIGHT, CYLINDER_RADIUS};

use super::{BodyFaces, Curve, Extent, Loop, Profile, Segment, Swept};

fn chain(points: &[[f64; 2]], bulges: &[f64]) -> Curve {
    Curve::Chain(Loop {
        segments: points
            .windows(2)
            .zip(bulges)
            .map(|(ends, &bulge)| Segment {
                start: ends[0],
                end: ends[1],
                bulge,
            })
            .collect(),
    })
}

fn rectangle([x0, y0]: [f64; 2], [x1, y1]: [f64; 2]) -> Curve {
    let points = [[x0, y0], [x1, y0], [x1, y1], [x0, y1], [x0, y0]];
    chain(&points, &[0.0; 4])
}

fn circle(radius: f64) -> Curve {
    Curve::Circle {
        center: [0.0, 0.0],
        radius,
    }
}

fn along(curves: Vec<Curve>, behind: f64, ahead: f64) -> Swept {
    Swept {
        profile: Profile {
            frame: Transform::identity(),
            curves,
        },
        extent: Extent::Length { behind, ahead },
        removes: false,
    }
}

/// A profile turned about its y axis, which lies on the z axis.
fn turned(curves: Vec<Curve>) -> Swept {
    let frame = Transform::affine([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, -1.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
    ]);
    Swept {
        profile: Profile {
            frame: frame.expect("finite frame"),
            curves,
        },
        extent: Extent::FullTurn,
        removes: false,
    }
}

fn shifted(x: f64, y: f64, z: f64) -> Transform {
    Transform::affine([[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, y], [0.0, 0.0, 1.0, z]])
        .expect("finite translation")
}

fn block([x0, y0, z0]: [f64; 3], [x1, y1, z1]: [f64; 3]) -> Topology {
    let corners = [z0, z1]
        .into_iter()
        .flat_map(|z| [[x0, y0, z], [x1, y0, z], [x1, y1, z], [x0, y1, z]])
        .collect::<Vec<_>>();
    let faces = box_faces([0, 1, 2, 3, 4, 5, 6, 7]);
    let rings = faces.iter().map(<[usize; 4]>::as_slice).collect::<Vec<_>>();
    polyhedron(&corners, &rings).expect("a block").geometry
}

fn bounds(swept: &Swept, topology: &Topology) -> bool {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default())
        .expect("a decode context");
    swept
        .boundary()
        .expect("the sweep bounds a solid")
        .bounds(&ctx, topology)
        .expect("no refusal")
}

fn bodies(topology: &Topology) -> Vec<BodyId> {
    topology.bodies.iter().map(|body| body.id.clone()).collect()
}

#[test]
fn a_rectangle_is_the_block_of_its_depths_on_both_sides() {
    let kernel = block([0.0, 0.0, -2.0], [10.0, 5.0, 3.0]);
    let profile = || vec![rectangle([0.0, 0.0], [10.0, 5.0])];
    assert!(bounds(&along(profile(), 2.0, 3.0), &kernel));
    assert!(!bounds(&along(profile(), 3.0, 2.0), &kernel), "swapped");
    assert!(!bounds(&along(profile(), 0.0, 5.0), &kernel), "one side");
    let wide = vec![rectangle([0.0, 0.0], [10.001, 5.0])];
    assert!(!bounds(&along(wide, 2.0, 3.0), &kernel), "another width");
}

#[test]
fn a_construction_line_and_an_open_chain_bound_nothing() {
    let kernel = block([0.0, 0.0, 0.0], [10.0, 5.0, 3.0]);
    let lines = || {
        vec![
            Curve::Construction {
                points: [[0.0, 0.0], [1.0, 0.0]],
            },
            chain(&[[0.0, 0.0], [4.0, 0.0], [4.0, 4.0]], &[0.0; 2]),
        ]
    };
    assert!(along(lines(), 0.0, 3.0).boundary().is_none());
    let mut curves = lines();
    curves.push(rectangle([0.0, 0.0], [10.0, 5.0]));
    assert!(bounds(&along(curves, 0.0, 3.0), &kernel));
}

#[test]
fn a_loop_in_a_loop_is_a_hole_that_a_full_block_does_not_have() {
    let kernel = block([0.0, 0.0, 0.0], [10.0, 5.0, 3.0]);
    let hole = rectangle([2.0, 2.0], [3.0, 3.0]);
    let curves = vec![rectangle([0.0, 0.0], [10.0, 5.0]), hole];
    assert!(!bounds(&along(curves, 0.0, 3.0), &kernel));
}

#[test]
fn the_walls_of_a_hole_face_into_it() {
    let inner = block([2.0, 2.0, 0.0], [3.0, 3.0, 3.0]);
    let curves = vec![
        rectangle([0.0, 0.0], [10.0, 5.0]),
        rectangle([2.0, 2.0], [3.0, 3.0]),
    ];
    let boundary = along(curves, 1.0, 5.0).boundary().expect("a solid");
    let faces = BodyFaces::new(&inner);
    assert!(boundary.meets(&faces, &bodies(&inner), true));
    assert!(!boundary.meets(&faces, &bodies(&inner), false));
}

#[test]
fn an_inverted_face_is_not_the_face_of_the_sweep() {
    let mut kernel = block([0.0, 0.0, 0.0], [10.0, 5.0, 3.0]);
    let sweep = along(vec![rectangle([0.0, 0.0], [10.0, 5.0])], 0.0, 3.0);
    assert!(bounds(&sweep, &kernel));
    kernel.faces[2].sense = Sense::Reversed;
    assert!(!bounds(&sweep, &kernel));
}

#[test]
fn a_scaled_body_is_compared_in_millimetres() {
    let mut kernel = block([0.0, 0.0, 0.0], [1.0, 0.5, 0.3]);
    kernel.bodies[0].transform = Transform::affine([
        [10.0, 0.0, 0.0, 0.0],
        [0.0, 10.0, 0.0, 0.0],
        [0.0, 0.0, 10.0, 0.0],
    ]);
    let sweep = along(vec![rectangle([0.0, 0.0], [10.0, 5.0])], 0.0, 3.0);
    assert!(bounds(&sweep, &kernel));
}

#[test]
fn a_circle_is_a_cylinder_and_so_is_a_turned_rectangle() {
    let kernel = solid_cylinder().geometry;
    let (r, h) = (CYLINDER_RADIUS, CYLINDER_HEIGHT);
    assert!(bounds(&along(vec![circle(r)], 0.0, h), &kernel));
    assert!(!bounds(&along(vec![circle(r + 0.001)], 0.0, h), &kernel));
    assert!(!bounds(&along(vec![circle(r)], 0.0, h - 1.0), &kernel));
    for x in [r, -r] {
        let sweep = turned(vec![rectangle([0.0, 0.0], [x, h])]);
        assert!(bounds(&sweep, &kernel), "profile to {x}");
    }
    let sweep = turned(vec![rectangle([1.0, 0.0], [r, h])]);
    assert!(!bounds(&sweep, &kernel), "a tube");
}

#[test]
fn a_turned_profile_across_its_axis_has_no_boundary() {
    let across = turned(vec![rectangle([-1.0, 0.0], [2.0, 3.0])]);
    assert!(across.boundary().is_none());
}

#[test]
fn a_turned_half_circle_has_no_boundary() {
    let profile = |bulge| {
        let points = [[2.0, 0.0], [4.0, 0.0], [2.0, 0.0]];
        turned(vec![chain(&points, &[bulge, 0.0])])
    };
    assert!(profile(0.499).boundary().is_some());
    assert!(profile(0.5).boundary().is_none());
}

#[test]
fn a_segment_without_length_and_a_sweep_without_depth_have_no_boundary() {
    let points = [[0.0, 0.0], [4.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 0.0]];
    let repeated = along(vec![chain(&points, &[0.0; 4])], 0.0, 1.0);
    assert!(repeated.boundary().is_none());
    let flat = along(vec![rectangle([0.0, 0.0], [1.0, 1.0])], 0.0, 0.0);
    assert!(flat.boundary().is_none());
}

#[test]
fn a_profile_of_too_many_segments_has_no_boundary() {
    let disks = |count| along(vec![circle(1.0); count], 0.0, 1.0);
    assert!(disks(2).boundary().is_some());
    assert!(disks(super::MAX_PROFILE_SEGMENTS + 1).boundary().is_none());
}

#[test]
fn a_positive_bulge_is_a_clockwise_arc_to_the_left_of_its_chord() {
    let segment = |bulge| Segment {
        start: [-1.0, 0.0],
        end: [1.0, 0.0],
        bulge,
    };
    let near = |left: f64, right: f64| (left - right).abs() < 1.0e-12;
    let half = segment(0.5).arc().expect("an arc");
    assert!(near(half.radius, 1.0) && near(half.center[1], 0.0));
    let [start, end] = half.counterclockwise();
    assert!(
        near(start.rem_euclid(std::f64::consts::TAU), 0.0)
            && near(end - start, std::f64::consts::PI)
    );
    let ([x, y], _) = segment(0.5).at(0.5);
    assert!(near(x, 0.0) && near(y, 1.0));
    // A height of a quarter of the chord: h = 0.5, r = (1 + 0.25) / (2 · 0.5).
    let flat = segment(-0.25).arc().expect("an arc");
    assert!(near(flat.radius, 1.25) && near(flat.center[1], 0.75));
    let ([_, y], _) = segment(-0.25).at(0.5);
    assert!(near(y, -0.5));
    assert!(segment(0.0).arc().is_none());
}

#[test]
fn a_placed_sweep_meets_the_part_faces_that_it_leaves() {
    let part = block([0.0, 0.0, 0.0], [10.0, 5.0, 3.0]);
    let faces = BodyFaces::new(&part);
    let ids = bodies(&part);
    let sweep = along(vec![rectangle([0.0, 0.0], [4.0, 5.0])], 0.0, 3.0);
    let at = |placement| {
        sweep
            .boundary()
            .and_then(|boundary| boundary.placed(placement))
            .expect("a rigid placement")
    };
    let joined = at(shifted(0.0, 0.0, 0.0));
    assert!(joined.meets(&faces, &ids, false));
    assert!(!joined.meets(&faces, &ids, true), "its normals agree");
    // Only the face at x = 10 stays on the part.
    let beside = at(shifted(6.0, 1.0, 1.0));
    assert!(
        !beside.meets(&faces, &ids, false),
        "one plane fixes one direction"
    );
    let apart = at(shifted(20.0, 20.0, 20.0));
    assert!(!apart.meets(&faces, &ids, false));
    assert!(!joined.covers(&faces, &ids), "the part is longer");
}

#[test]
fn a_placement_that_is_not_rigid_places_nothing() {
    let sweep = along(vec![circle(1.0)], 0.0, 1.0);
    let boundary = sweep.boundary().expect("a cylinder");
    let doubled = Transform::affine([
        [2.0, 0.0, 0.0, 0.0],
        [0.0, 2.0, 0.0, 0.0],
        [0.0, 0.0, 2.0, 0.0],
    ]);
    assert!(boundary.placed(doubled.expect("finite")).is_none());
}

#[test]
fn edges_on_one_line_are_one_edge_of_the_kernel_body() {
    let kernel = block([0.0, 0.0, 0.0], [10.0, 5.0, 3.0]);
    // The chain starts in the middle of a side and has a point in another.
    let points = [
        [4.0, 0.0],
        [10.0, 0.0],
        [10.0, 2.0],
        [10.0, 5.0],
        [0.0, 5.0],
        [0.0, 0.0],
        [4.0, 0.0],
    ];
    assert!(bounds(
        &along(vec![chain(&points, &[0.0; 6])], 0.0, 3.0),
        &kernel
    ));
    let mut bent = points;
    bent[2][0] = 10.01;
    assert!(!bounds(
        &along(vec![chain(&bent, &[0.0; 6])], 0.0, 3.0),
        &kernel
    ));
}

#[test]
fn edges_on_one_circle_are_one_arc() {
    let eighth = (std::f64::consts::FRAC_PI_8 / 2.0).tan() / 2.0;
    let half = std::f64::consts::FRAC_1_SQRT_2;
    let points = [[1.0, 0.0], [half, half], [0.0, 1.0]];
    let joined = |bulges: [f64; 2]| {
        let Curve::Chain(chain) = chain(&points, &bulges) else {
            panic!("a chain");
        };
        chain.joined_segments()
    };
    let [arc] = &joined([-eighth; 2])[..] else {
        panic!("one arc");
    };
    assert_eq!((arc.start, arc.end), (points[0], points[2]));
    let circle = arc.arc().expect("an arc");
    assert!(circle.center[0].hypot(circle.center[1]) < 1.0e-12);
    assert!((circle.radius - 1.0).abs() < 1.0e-12);
    assert_eq!(joined([-eighth, eighth]).len(), 2, "another circle");
    assert_eq!(joined([-eighth, 0.0]).len(), 2, "a line");
}
