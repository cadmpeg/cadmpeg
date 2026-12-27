// SPDX-License-Identifier: Apache-2.0

use std::f64::consts::{FRAC_PI_2, TAU};

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::geometry::analytic::{CircleCurve, ConeSurface, CylinderSurface};
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::{EdgeCarrier, Sense};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_test_support::polyhedron::{box_faces, polyhedron};
use cadmpeg_test_support::solids::{solid_cylinder, CYLINDER_HEIGHT, CYLINDER_RADIUS};

use super::{BodyFaces, Boundary, Curve, End, Extent, Loop, Profile, Segment, Swept};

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
        construction: false,
    }
}

fn along(curves: Vec<Curve>, behind: f64, ahead: f64) -> Swept {
    Swept {
        profile: Profile {
            frame: Transform::identity(),
            curves,
        },
        extent: Extent::Length {
            behind: End::At(behind),
            ahead: End::At(ahead),
        },
        draft: 0.0,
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
        extent: Extent::Turn(TAU),
        draft: 0.0,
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

fn with_context<T>(run: impl FnOnce(&DecodeContext<'_>) -> T) -> T {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default())
        .expect("a decode context");
    run(&ctx)
}

fn bounds(swept: &Swept, topology: &Topology) -> bool {
    let boundary = swept.boundary(topology).expect("the sweep bounds a solid");
    with_context(|ctx| boundary.bounds(ctx, topology)).expect("no refusal")
}

/// The boundary of a sweep whose ends its definition states.
fn stated(swept: &Swept) -> Option<Boundary> {
    swept.boundary(&Topology::default())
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
    assert!(stated(&along(lines(), 0.0, 3.0)).is_none());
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
    let boundary = stated(&along(curves, 1.0, 5.0)).expect("a solid");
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
    assert!(stated(&across).is_none());
}

#[test]
fn a_turned_half_circle_has_no_boundary() {
    let profile = |bulge| {
        let points = [[2.0, 0.0], [4.0, 0.0], [2.0, 0.0]];
        turned(vec![chain(&points, &[bulge, 0.0])])
    };
    assert!(stated(&profile(0.499)).is_some());
    assert!(stated(&profile(0.5)).is_none());
}

#[test]
fn a_segment_without_length_and_a_sweep_without_depth_have_no_boundary() {
    let points = [[0.0, 0.0], [4.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 0.0]];
    let repeated = along(vec![chain(&points, &[0.0; 4])], 0.0, 1.0);
    assert!(stated(&repeated).is_none());
    let flat = along(vec![rectangle([0.0, 0.0], [1.0, 1.0])], 0.0, 0.0);
    assert!(stated(&flat).is_none());
}

#[test]
fn a_profile_of_too_many_segments_has_no_boundary() {
    let disks = |count| along(vec![circle(1.0); count], 0.0, 1.0);
    assert!(stated(&disks(2)).is_some());
    assert!(stated(&disks(super::MAX_PROFILE_SEGMENTS + 1)).is_none());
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
        stated(&sweep)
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
    let boundary = stated(&sweep).expect("a cylinder");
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

#[test]
fn arcs_of_one_circle_in_one_turn_are_that_circle() {
    let kernel = solid_cylinder().geometry;
    let (r, h) = (CYLINDER_RADIUS, CYLINDER_HEIGHT);
    let arcs = |bulges: &[f64]| {
        let points = [[r, 0.0], [-r, 0.0], [r, 0.0]];
        along(vec![chain(&points, bulges)], 0.0, h)
    };
    assert!(bounds(&arcs(&[0.5, 0.5]), &kernel));
    assert!(bounds(&arcs(&[-0.5, -0.5]), &kernel), "the other direction");
    assert!(!bounds(&arcs(&[0.5, 0.4]), &kernel), "two circles");
    let half = turned(vec![chain(
        &[[4.0, 0.0], [2.0, 0.0], [4.0, 0.0]],
        &[0.5, 0.5],
    )]);
    assert!(stated(&half).is_some(), "a ring");
}

#[test]
fn a_construction_circle_bounds_nothing() {
    let guide = Curve::Circle {
        center: [0.0, 0.0],
        radius: 1.0,
        construction: true,
    };
    assert!(stated(&along(vec![guide.clone()], 0.0, 3.0)).is_none());
    let kernel = block([0.0, 0.0, 0.0], [10.0, 5.0, 3.0]);
    let curves = vec![guide, rectangle([0.0, 0.0], [10.0, 5.0])];
    assert!(bounds(&along(curves, 0.0, 3.0), &kernel));
}

#[test]
fn an_end_through_the_part_ends_with_its_kernel_body_past_the_part() {
    let tool = block([0.0, 0.0, -2.0], [10.0, 5.0, 9.0]);
    let mut sweep = along(vec![rectangle([0.0, 0.0], [10.0, 5.0])], 2.0, 3.0);
    assert!(!bounds(&sweep, &tool), "a stored length");
    sweep.extent = Extent::Length {
        behind: End::At(2.0),
        ahead: End::ThroughAll,
    };
    assert!(bounds(&sweep, &tool));
    sweep.extent = Extent::Length {
        behind: End::At(1.0),
        ahead: End::ThroughAll,
    };
    assert!(!bounds(&sweep, &tool), "the other end has a length");
    sweep.extent = Extent::Length {
        behind: End::ThroughAll,
        ahead: End::ThroughAll,
    };
    assert!(bounds(&sweep, &tool));

    let boundary = sweep.boundary(&tool).expect("a block");
    let through = |low: f64, high: f64| {
        let part = block([-5.0, -5.0, low], [20.0, 20.0, high]);
        boundary.goes_through(&BodyFaces::new(&part), &bodies(&part))
    };
    assert!(through(-1.0, 8.0));
    assert!(through(-2.0, 9.0), "a tool can end at the material");
    assert!(!through(-1.0, 9.5), "material past the end");
    assert!(!through(-2.5, 8.0), "material past the other end");
}

/// [`solid_cylinder`] whose side leans by `draft` to its axis.
fn frustum(draft: f64) -> Topology {
    let mut solid = solid_cylinder().geometry;
    let top = CYLINDER_HEIGHT.mul_add(-draft.tan(), CYLINDER_RADIUS);
    let (axis, reference) = (Vector3::new(0.0, 0.0, 1.0), Vector3::new(1.0, 0.0, 0.0));
    let cone = ConeSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        axis,
        reference,
        CYLINDER_RADIUS,
        1.0,
        -draft,
    );
    for surface in &mut solid.surfaces {
        if let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(_)) = surface.geometry {
            surface.geometry =
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone.expect("a cone")));
        }
    }
    for point in &mut solid.points {
        let at = point.position().get();
        if at.z > 0.0 {
            let moved = FinitePoint3::new(Point3::new(top, 0.0, at.z)).expect("finite");
            *point = cadmpeg_ir::topology::Point::new(point.id.clone(), moved, None);
        }
    }
    solid
}

#[test]
fn a_draft_leans_the_sides_to_the_material_away_from_the_profile() {
    let draft = 5.0_f64.to_radians();
    let kernel = frustum(draft);
    let with = |draft, behind: f64, ahead| {
        let sweep = along(vec![circle(CYLINDER_RADIUS)], behind, ahead);
        Swept { draft, ..sweep }
    };
    assert!(bounds(&with(draft, 0.0, CYLINDER_HEIGHT), &kernel));
    assert!(!bounds(&with(-draft, 0.0, CYLINDER_HEIGHT), &kernel));
    assert!(!bounds(&with(0.0, 0.0, CYLINDER_HEIGHT), &kernel));
    assert!(!bounds(&with(draft * 1.01, 0.0, CYLINDER_HEIGHT), &kernel));
    assert!(stated(&with(draft, 1.0, CYLINDER_HEIGHT)).is_none());
}

#[test]
fn a_drafted_profile_with_a_corner_or_a_hole_has_no_boundary() {
    let drafted = |curves| Swept {
        draft: 0.1,
        ..along(curves, 0.0, 3.0)
    };
    assert!(stated(&drafted(vec![rectangle([0.0, 0.0], [10.0, 5.0])])).is_none());
    assert!(stated(&drafted(vec![circle(2.0), circle(1.0)])).is_none());
    // Two half circles and the two lines that are tangent to them.
    let slot = [[0.0, 0.0], [4.0, 0.0], [4.0, 2.0], [0.0, 2.0], [0.0, 0.0]];
    let slot = chain(&slot, &[0.0, -0.5, 0.0, -0.5]);
    assert!(stated(&drafted(vec![slot])).is_some());
}

/// A quarter of a cylinder about the y axis, from `+x` to `side`.
fn quarter(side: f64) -> Topology {
    let (r, h) = (4.0, 3.0);
    let corners = [
        [0.0, 0.0, 0.0],
        [r, 0.0, 0.0],
        [0.0, 0.0, side * r],
        [0.0, h, 0.0],
        [r, h, 0.0],
        [0.0, h, side * r],
    ];
    let mut faces: [&mut [usize]; 5] = [
        &mut [0, 2, 1],
        &mut [3, 4, 5],
        &mut [0, 1, 4, 3],
        &mut [0, 3, 5, 2],
        &mut [1, 2, 5, 4],
    ];
    if side > 0.0 {
        for ring in &mut faces {
            ring.reverse();
        }
    }
    let mut solid = polyhedron(&corners, &faces.each_ref().map(|ring| &**ring))
        .expect("a wedge")
        .geometry;
    let axis = Vector3::new(0.0, -side, 0.0);
    let reference = Vector3::new(1.0, 0.0, 0.0);
    let curved = solid.faces[4].surface.clone();
    let cylinder = CylinderSurface::try_new(Point3::new(0.0, 0.0, 0.0), axis, reference, r);
    for surface in solid.surfaces.iter_mut().filter(|it| it.id == curved) {
        surface.geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            cylinder.expect("a cylinder"),
        ));
    }
    let points = super::vertex_points(&solid);
    let arcs: Vec<_> = (0..solid.edges.len())
        .filter_map(|at| {
            let ends = solid.edges[at].ends.as_ref()?;
            let (start, end) = (points[&ends.start], points[&ends.end]);
            (start.x == r && end.x == 0.0 && start.y == end.y && end.z != 0.0)
                .then_some((at, start.y))
        })
        .collect();
    assert_eq!(arcs.len(), 2);
    for (at, y) in arcs {
        let edge = &mut solid.edges[at];
        let EdgeCarrier::Bounded(id, _) = edge.carrier.clone() else {
            panic!("a bounded edge");
        };
        edge.carrier =
            EdgeCarrier::new(Some(id.clone()), Some([0.0, FRAC_PI_2])).expect("a quarter");
        let circle = CircleCurve::try_new(Point3::new(0.0, y, 0.0), axis, reference, r);
        for curve in solid.curves.iter_mut().filter(|curve| curve.id == id) {
            curve.geometry =
                CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle.expect("a circle")));
        }
    }
    solid
}

#[test]
fn a_partial_turn_starts_at_the_profile_and_is_right_handed() {
    let sweep = |turn, x| Swept {
        extent: Extent::Turn(turn),
        ..along(vec![rectangle([0.0, 0.0], [x, 3.0])], 0.0, 0.0)
    };
    assert!(bounds(&sweep(FRAC_PI_2, 4.0), &quarter(-1.0)));
    assert!(
        !bounds(&sweep(FRAC_PI_2, 4.0), &quarter(1.0)),
        "left-handed"
    );
    assert!(!bounds(&sweep(FRAC_PI_2, -4.0), &quarter(-1.0)));
    assert!(!bounds(&sweep(1.5, 4.0), &quarter(-1.0)), "a smaller turn");
    assert!(!bounds(&sweep(TAU, 4.0), &quarter(-1.0)), "a full turn");
    assert!(stated(&sweep(-FRAC_PI_2, 4.0)).is_none());
}

#[test]
fn the_boundary_of_a_solid_meets_the_part_that_holds_it() {
    let solid = block([0.0, 0.0, 0.0], [4.0, 5.0, 3.0]);
    let part = block([0.0, 0.0, 0.0], [10.0, 5.0, 3.0]);
    let boundary = with_context(|ctx| Boundary::of_solid(ctx, &solid))
        .expect("no refusal")
        .expect("one solid");
    let (faces, ids) = (BodyFaces::new(&part), bodies(&part));
    assert!(boundary.meets(&faces, &ids, false));
    assert!(!boundary.meets(&faces, &ids, true));
    assert!(!boundary.covers(&faces, &ids), "the part is longer");
    assert!(boundary.covers(&BodyFaces::new(&solid), &bodies(&solid)));
    let away = boundary.placed(shifted(1.0, 1.0, 1.0)).expect("rigid");
    assert!(!away.meets(&faces, &ids, false));
}

#[test]
fn a_reflected_placement_moves_a_boundary_and_keeps_outward_normals() {
    let solid = block([0.0, 0.0, 0.0], [4.0, 5.0, 3.0]);
    let target = block([-4.0, 0.0, 0.0], [0.0, 5.0, 3.0]);
    let boundary = with_context(|ctx| Boundary::of_solid(ctx, &solid))
        .expect("no refusal")
        .expect("one solid");
    let reflect_x = Transform::affine([
        [-1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .expect("reflection");
    let placed = boundary
        .placed(reflect_x)
        .expect("reflection is orthogonal");
    assert!(placed.covers(&BodyFaces::new(&target), &bodies(&target)));
}
