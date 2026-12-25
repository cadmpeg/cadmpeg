// SPDX-License-Identifier: Apache-2.0
//! Surface extrusion operands, profile and result.

use super::*;

/// A through-all surface extrusion without an earlier solid input.
const SURFACE_CASE: ExtentCase = ExtentCase {
    output: Output::Surface,
    operation: 5,
    extent: 5,
    symmetric: false,
    solid_input: SolidInput::None,
    plane_side_assumed: false,
    slot_count: 30,
    closed_spline: false,
};

/// The operation that the surface fixture `case` projects.
fn surface_case(
    case: ExtentCase,
    slots: &[(usize, u32)],
    extra: Vec<PmDcFeatureProperty>,
) -> Option<Operation> {
    build_extent_extrusion(case, slots, extra, IDENTITY_MATRIX, |_| {}, |_, _, _, _| {})
}

fn surface_extrusion(
    operation: u16,
    extent: u16,
    slots: &[(usize, u32)],
    extra: Vec<PmDcFeatureProperty>,
) -> Option<Operation> {
    surface_case(
        ExtentCase {
            operation,
            extent,
            ..SURFACE_CASE
        },
        slots,
        extra,
    )
}

/// A plane face perpendicular to the +z travel direction at `z` centimetres.
fn plane_face_at(ordinal: u32, z: f64) -> PmDcFeatureProperty {
    plane_surface_with(ordinal, None, z)
}

/// A plane face tilted about the x axis, with unit normal (0, -0.8, 0.6),
/// through (0, 0, `z`) centimetres.
fn tilted_plane_face(ordinal: u32, z: f64, v_axis: [f64; 3]) -> PmDcFeatureProperty {
    let mut surface = plane_face_at(ordinal, z);
    surface.edit(|payload| {
        if let PmDcFeaturePropertyKind::PlaneSurface { v_axis: v, .. } = &mut payload.kind {
            *v = reals(v_axis);
        }
    });
    surface
}

const FROM_TO_SLOTS: [(usize, u32); 4] = [(10, 20), (17, 21), (13, 22), (18, 23)];

/// A plane face through `origin` centimetres with the given axes.
fn framed_plane_face(
    ordinal: u32,
    origin: [f64; 3],
    u: [f64; 3],
    v: [f64; 3],
) -> PmDcFeatureProperty {
    let mut surface = plane_face_at(ordinal, 0.0);
    surface.edit(|payload| {
        if let PmDcFeaturePropertyKind::PlaneSurface {
            origin: o,
            u_axis,
            v_axis,
            ..
        } = &mut payload.kind
        {
            *o = reals(origin);
            *u_axis = reals(u);
            *v_axis = reals(v);
        }
    });
    surface
}

/// The four from-to properties with the given end flag and faces.
fn from_to_properties(
    end_flag: u8,
    start: PmDcFeatureProperty,
    end: PmDcFeatureProperty,
) -> Vec<PmDcFeatureProperty> {
    vec![
        test_property(20, PmDcFeaturePropertyKind::TerminationFlag { value: 1 }),
        start,
        test_property(
            22,
            PmDcFeaturePropertyKind::TerminationFlag { value: end_flag },
        ),
        end,
    ]
}

/// A curve of the profile sketch fixture, in millimetres of the sketch plane.
#[derive(Clone, Copy)]
enum Shape {
    Line([f64; 2], [f64; 2]),
    Point([f64; 2]),
    /// Centre and radius.
    Circle([f64; 2], f64),
    /// Centre and radius; the angles are 0 to pi/2.
    Arc([f64; 2], f64),
    /// Centre, major radius and minor radius.
    Ellipse([f64; 2], f64, f64),
}

/// A sketch entity of the fixture: a shape, whether it is a construction
/// entity and whether it belongs to another sketch than the profile sketch.
#[derive(Clone, Copy)]
struct Member {
    shape: Shape,
    construction: bool,
    other_sketch: bool,
}

impl Member {
    fn profile(shape: Shape) -> Self {
        Self {
            shape,
            construction: false,
            other_sketch: false,
        }
    }
}

/// A from-to surface extrusion between two faces whose profile sketch is
/// placed by `matrix` (centimetres) and holds the given entities. Entities
/// that are not projected neutrally make `incomplete` true.
fn from_to_over_sketch(
    start: PmDcFeatureProperty,
    end: PmDcFeatureProperty,
    matrix: [[f64; 4]; 4],
    members: &[Member],
    incomplete: bool,
) -> Option<Operation> {
    use crate::sketch::read::{ReadCurve, ReadEntity};
    use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
    use cadmpeg_ir::design::ops::sketch::PlanarCurve as Curve;
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::scalar::{Angle, PositiveLength};
    use cadmpeg_ir::units::{FinitePoint2, UnitVector2};
    let members = members.to_vec();
    build_extent_extrusion(
        ExtentCase {
            output: Output::Surface,
            operation: 5,
            extent: 6,
            symmetric: false,
            solid_input: SolidInput::None,
            plane_side_assumed: false,
            slot_count: 30,
            closed_spline: false,
        },
        &FROM_TO_SLOTS,
        from_to_properties(1, start, end),
        matrix,
        |index| {
            let sketch = index
                .sketch_ids
                .values()
                .next()
                .expect("neutral sketch")
                .clone();
            let other = SketchId::mint("test:design:sketch#other".to_owned()).expect("sketch id");
            if incomplete {
                index.incomplete_sketches.insert(("generated", 50));
            }
            for (ordinal, member) in members.into_iter().enumerate() {
                let point =
                    |p: [f64; 2]| FinitePoint2::new(Point2::new(p[0], p[1])).expect("finite point");
                let length = |r: f64| PositiveLength::new(r).expect("length");
                let geometry = match member.shape {
                    Shape::Line(a, b) => Curve::Line {
                        start: point(a),
                        end: point(b),
                    },
                    Shape::Point(p) => Curve::Point(point(p)),
                    Shape::Circle(c, r) => Curve::Circle {
                        center: point(c),
                        radius: length(r),
                    },
                    Shape::Arc(c, r) => Curve::Arc {
                        center: point(c),
                        radius: length(r),
                        start: Angle::new(0.0).expect("angle"),
                        end: Angle::new(std::f64::consts::FRAC_PI_2).expect("angle"),
                    },
                    Shape::Ellipse(c, major, minor) => Curve::Ellipse {
                        center: point(c),
                        major: UnitVector2::new([1.0, 0.0]).expect("unit direction"),
                        radii: [length(major), length(minor)],
                        range: None,
                    },
                };
                let id = SketchEntityId::mint(format!("test:design:entity#{ordinal}"))
                    .expect("entity id");
                let entity = ReadEntity {
                    id: id.clone(),
                    sketch: if member.other_sketch {
                        other.clone()
                    } else {
                        sketch.clone()
                    },
                    curve: ReadCurve::geometric(geometry),
                    construction: member.construction,
                    native_ref: None,
                    endpoint_refs: Vec::new(),
                };
                let entity: &'static ReadEntity = Box::leak(Box::new(entity));
                index
                    .neutral_entities
                    .insert(Box::leak(id.as_str().to_owned().into_boxed_str()), entity);
            }
        },
        |_, _, _, _| {},
    )
}

/// A from-to surface extrusion over the sketch frame of the identity matrix
/// whose profile sketch holds the given non-construction lines.
fn from_to_over_profile(
    start: PmDcFeatureProperty,
    end: PmDcFeatureProperty,
    lines: &[([f64; 2], [f64; 2])],
) -> Option<Operation> {
    let members = lines
        .iter()
        .map(|(a, b)| Member::profile(Shape::Line(*a, *b)))
        .collect::<Vec<_>>();
    from_to_over_sketch(start, end, IDENTITY_MATRIX, &members, false)
}

#[test]
fn from_to_surface_extrusion_orders_tilted_faces_at_the_profile() {
    const NEAR: [([f64; 2], [f64; 2]); 1] = [([0.0, 0.0], [10.0, 0.0])];
    const FAR: [([f64; 2], [f64; 2]); 1] = [([0.0, 100.0], [10.0, 100.0])];
    const SPAN: [([f64; 2], [f64; 2]); 1] = [([0.0, 0.0], [10.0, 100.0])];
    // Travel +z. Face A has normal (0, -0.8, 0.6) through z = 10 mm and face
    // B has normal (0, -0.6, 0.8) through z = 40 mm. The line through a
    // profile point (0, y, 0) meets A at z = (6 + 0.8 y) / 0.6 and B at
    // z = (32 + 0.6 y) / 0.8, so A comes first for y < 51.4 mm and B first
    // beyond: y = 0 gives 16.7 and 50; y = 100 gives 143.3 and 115.
    let a = || tilted_plane_face(21, 1.0, [0.0, 0.6, 0.8]);
    let b = || tilted_plane_face(21, 4.0, [0.0, 0.8, 0.6]);
    let b_end = || tilted_plane_face(23, 4.0, [0.0, 0.8, 0.6]);
    let a_end = || tilted_plane_face(23, 1.0, [0.0, 0.6, 0.8]);
    // Start A, end B: ordered at y = 0, reversed at y = 100.
    assert!(from_to_over_profile(a(), b_end(), &NEAR).is_some());
    assert!(from_to_over_profile(a(), b_end(), &FAR).is_none());
    // Start B, end A: ordered at y = 100, reversed at y = 0.
    assert!(from_to_over_profile(b(), a_end(), &FAR).is_some());
    assert!(from_to_over_profile(b(), a_end(), &NEAR).is_none());
    // A profile that spans y = 0 to 100 meets the faces in both orders.
    assert!(from_to_over_profile(a(), b_end(), &SPAN).is_none());
    assert!(from_to_over_profile(b(), a_end(), &SPAN).is_none());
    // Without a profile curve the order is not defined for tilted planes.
    assert!(from_to_over_profile(a(), b_end(), &[]).is_none());
}

/// The tilted faces of the profile-order tests: face A has normal
/// (0, -0.8, 0.6) through z = 10 mm and face B has normal (0, -0.6, 0.8)
/// through z = 40 mm, in either role. With travel +z the line through a
/// profile point (0, y, 0) meets A at z = 10 + 4y/3 and B at z = 40 + 3y/4, so
/// the gap from the first face to the second is 30 - 7y/12 millimetres, which
/// is positive for y < 51.4.
fn tilted_a(ordinal: u32) -> PmDcFeatureProperty {
    tilted_plane_face(ordinal, 1.0, [0.0, 0.6, 0.8])
}

fn tilted_b(ordinal: u32) -> PmDcFeatureProperty {
    tilted_plane_face(ordinal, 4.0, [0.0, 0.8, 0.6])
}

fn ordered_over(shapes: &[Shape]) -> bool {
    let members = shapes
        .iter()
        .map(|shape| Member::profile(*shape))
        .collect::<Vec<_>>();
    from_to_over_sketch(tilted_a(21), tilted_b(23), IDENTITY_MATRIX, &members, false).is_some()
}

#[test]
fn from_to_profile_corners_cover_points_circles_and_arcs() {
    // The gap is positive at y up to 51.4 mm, so the highest corner decides.
    assert!(ordered_over(&[Shape::Point([0.0, 50.0])]));
    assert!(!ordered_over(&[Shape::Point([0.0, 52.0])]));
    // A circle of centre (0, 40) reaches y = 40 + r in the box corners:
    // r = 10 reaches 50, r = 12 reaches 52.
    assert!(ordered_over(&[Shape::Circle([0.0, 40.0], 10.0)]));
    assert!(!ordered_over(&[Shape::Circle([0.0, 40.0], 12.0)]));
    // An arc is bounded by the box of its full circle.
    assert!(ordered_over(&[Shape::Arc([0.0, 40.0], 10.0)]));
    assert!(!ordered_over(&[Shape::Arc([0.0, 40.0], 12.0)]));
    // Every curve of the sketch bounds the profile.
    assert!(!ordered_over(&[
        Shape::Point([0.0, 0.0]),
        Shape::Circle([0.0, 40.0], 12.0),
    ]));
}

#[test]
fn from_to_profile_corners_exclude_construction_and_other_sketches() {
    let near = Shape::Line([0.0, 0.0], [10.0, 0.0]);
    // A line at y = 100 puts the gap at 30 - 58.3 < 0 in the profile.
    let far = Shape::Line([0.0, 100.0], [10.0, 100.0]);
    let build = |far_member: Member| {
        from_to_over_sketch(
            tilted_a(21),
            tilted_b(23),
            IDENTITY_MATRIX,
            &[Member::profile(near), far_member],
            false,
        )
        .is_some()
    };
    assert!(!build(Member::profile(far)));
    assert!(build(Member {
        construction: true,
        ..Member::profile(far)
    }));
    assert!(build(Member {
        other_sketch: true,
        ..Member::profile(far)
    }));
}

#[test]
fn from_to_unsupported_curves_keep_nonparallel_planes_native() {
    let near = Shape::Line([0.0, 0.0], [10.0, 0.0]);
    assert!(ordered_over(&[near]));
    // The box of an ellipse is not evaluated, so the order is not defined.
    assert!(!ordered_over(&[near, Shape::Ellipse([0.0, 0.0], 2.0, 1.0)]));
    // Parallel planes have a point-independent gap and project without it.
    let members = [Member::profile(Shape::Ellipse([0.0, 0.0], 2.0, 1.0))];
    assert!(from_to_over_sketch(
        plane_face_at(21, 1.0),
        plane_face_at(23, 4.0),
        IDENTITY_MATRIX,
        &members,
        false,
    )
    .is_some());
}

#[test]
fn from_to_sketch_without_a_neutral_entity_keeps_nonparallel_planes_native() {
    let near = [Member::profile(Shape::Line([0.0, 0.0], [10.0, 0.0]))];
    let build = |incomplete| {
        from_to_over_sketch(
            tilted_a(21),
            tilted_b(23),
            IDENTITY_MATRIX,
            &near,
            incomplete,
        )
        .is_some()
    };
    // The same sketch orders the faces when every record projected.
    assert!(build(false));
    // A record that failed neutral projection can lie anywhere.
    assert!(!build(true));
}

#[test]
fn from_to_antiparallel_normals_order_by_the_gap() {
    // Face B has u x v = (0,1,0) x (1,0,0) = (0,0,-1): the normals are
    // antiparallel and both cross the +z travel. A is at z = 10 mm.
    let down =
        |ordinal, z| framed_plane_face(ordinal, [0.0, 0.0, z], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]);
    let line = [Member::profile(Shape::Line([0.0, 0.0], [5.0, 5.0]))];
    for members in [&[][..], &line[..]] {
        let build = |a_z, b_z| {
            from_to_over_sketch(
                plane_face_at(21, a_z),
                down(23, b_z),
                IDENTITY_MATRIX,
                members,
                false,
            )
            .is_some()
        };
        // Travel meets z = 10 then z = 40: gap 30 mm. Swapped: gap -30 mm.
        assert!(build(1.0, 4.0));
        assert!(!build(4.0, 1.0));
    }
}

#[test]
fn from_to_nearly_parallel_planes_use_the_profile_corners() {
    // Face A is the plane z = 10 mm. Face B has normal (0, -s, c) with
    // s = 3e-5, so 1 - c = 4.5e-10 counts as parallel, and passes through
    // z = 10.001 mm. The travel +z meets B at 10.001 + y tan(asin s), so the
    // gap is 0.001 + 3e-5 y mm: 0.004 at y = 100 and -0.002 at y = -100.
    let s: f64 = 3.0e-5;
    let c = (1.0 - s * s).sqrt();
    let b = framed_plane_face(23, [0.0, 0.0, 1.0001], [1.0, 0.0, 0.0], [0.0, c, s]);
    let build = |y: f64| {
        from_to_over_sketch(
            plane_face_at(21, 1.0),
            b.clone(),
            IDENTITY_MATRIX,
            &[Member::profile(Shape::Line([0.0, 0.0], [0.0, y]))],
            false,
        )
        .is_some()
    };
    assert!(build(100.0));
    assert!(!build(-100.0));
}

#[test]
fn from_to_profile_corners_follow_a_rotated_offset_sketch_frame() {
    // The matrix columns are u = (0,0,-1), v = (0,1,0) and normal
    // u x v = (1,0,0), and the translation (1,2,3) cm places the origin at
    // (10, 20, 30) mm. The travel is the normal, +x. The line from (0,0) to
    // (5,7) in the sketch lies at model points (10, 20, 30) and
    // (10 + 0*5, 20 + 7, 30 - 5) = (10, 27, 25).
    let matrix = [
        [0.0, 0.0, 1.0, 1.0],
        [0.0, 1.0, 0.0, 2.0],
        [-1.0, 0.0, 0.0, 3.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    // Face A has normal (0.6,0.8,0) x (0,0,1) = (0.8,-0.6,0) through
    // (20,20,0) mm. From a point (10, y, z) the travel +x meets A after
    // 10 - 0.75 (20 - y) mm. Face B has normal (1,0,0) through x = bx and is
    // met after bx - 10 mm. The gap is bx - 20 + 0.75 (20 - y): bx = 26 gives
    // 6 at y = 20 and 0.75 at y = 27; bx = 24 gives 4 and -1.25.
    let face_a =
        |ordinal| framed_plane_face(ordinal, [2.0, 2.0, 0.0], [0.6, 0.8, 0.0], [0.0, 0.0, 1.0]);
    let face_b = |ordinal, bx_cm| {
        framed_plane_face(ordinal, [bx_cm, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0])
    };
    let line = [Member::profile(Shape::Line([0.0, 0.0], [5.0, 7.0]))];
    let build = |start, end| from_to_over_sketch(start, end, matrix, &line, false).is_some();
    assert!(build(face_a(21), face_b(23, 2.6)));
    assert!(!build(face_a(21), face_b(23, 2.4)));
    // Swapped roles negate the gap.
    assert!(!build(face_b(21, 2.6), face_a(23)));
}

#[test]
fn incomplete_sketches_name_the_sketches_with_an_unprojected_record() {
    use crate::sketch::read::{ReadCurve, ReadEntity};
    use crate::sketch::PmDcSketchEntityKind;
    use cadmpeg_ir::design::ids::SketchEntityId;
    use cadmpeg_ir::design::ops::sketch::PlanarCurve as Curve;
    let polygon = || PmDcSketchEntityKind::Polygon {
        reference: reference(0),
        value: 0,
    };
    let line = || PmDcSketchEntityKind::Line {
        points: reference_list(&[]),
        auxiliary: Vec::new(),
        origin: [cadmpeg_ir::scalar::FiniteReal::ZERO; 2],
        direction: [
            cadmpeg_ir::scalar::FiniteReal::ONE,
            cadmpeg_ir::scalar::FiniteReal::ZERO,
        ],
    };
    // Sketch reference 51 is the record with ordinal 50. In it entity 1
    // projected and entity 3 is a construction line that did not project, so
    // it is complete. Entity 2 in sketch 71 and entity 4 in sketch 61 are no
    // construction lines and did not project.
    let raw = [
        crate::sketch::test_entity(test_header(), reference(51), polygon(), false, segment(), 1),
        crate::sketch::test_entity(test_header(), reference(71), polygon(), false, segment(), 2),
        crate::sketch::test_entity(test_header(), reference(51), line(), true, segment(), 3),
        crate::sketch::test_entity(test_header(), reference(61), polygon(), false, segment(), 4),
    ];
    let sketch = cadmpeg_ir::design::ids::SketchId::mint("test:design:sketch#1".to_owned())
        .expect("sketch id");
    let projected = ReadEntity {
        id: SketchEntityId::mint("test:design:entity#1".to_owned()).expect("entity id"),
        sketch,
        curve: ReadCurve::geometric(Curve::Point(
            cadmpeg_ir::units::FinitePoint2::new(cadmpeg_ir::math::Point2::new(0.0, 0.0))
                .expect("finite point"),
        )),
        construction: false,
        native_ref: Some(raw[0].id()),
        endpoint_refs: Vec::new(),
    };
    let incomplete = crate::feature::extrusion::incomplete_sketches(&raw, &[projected]);
    assert_eq!(
        incomplete,
        std::collections::HashSet::from([("generated", 70), ("generated", 60)])
    );
}

#[test]
fn from_to_surface_extrusion_bounds_the_travel_crossing_by_a_cosine() {
    // Both planes share the normal (s, 0, c), the cosine with the +z travel
    // being c: u x v = (0,1,0) x (-c,0,s) = (s, 0, c). The planes are 30 mm
    // apart along z, so the gap along the travel is 30 for every c.
    let build = |c: f64| {
        let s = (1.0 - c * c).sqrt();
        let face =
            |ordinal, z| framed_plane_face(ordinal, [0.0, 0.0, z], [0.0, 1.0, 0.0], [-c, 0.0, s]);
        surface_extrusion(
            5,
            6,
            &FROM_TO_SLOTS,
            from_to_properties(1, face(21, 1.0), face(23, 4.0)),
        )
    };
    // The bound is 1e-6: a cosine below it does not cross, above it does.
    assert!(build(0.5e-6).is_none());
    assert!(build(2.0e-6).is_some());
}

/// Projects a surface extrusion whose profile selection names a kernel wire of
/// straight `edges` in the plane of a sketch that holds the `lines`.
fn surface_extrusion_over_wire(
    lines: &[[(f64, f64); 2]],
    edges: &[[(f64, f64); 2]],
) -> ProfileRead {
    use crate::feature::profile::{EdgeName, ProfileBody, ProfileEdge, ProfileIndex, ProfileWire};
    use crate::feature::{
        PmDcKernelEntityLink, PmDcKernelEntityLinkPayload, KERNEL_ENTITY_LINK_TYPE,
    };
    use crate::record_identity::{Located, RecordTypeId};
    use crate::sketch::read::{ReadCurve, ReadEntity};
    use cadmpeg_ir::design::ids::SketchEntityId;
    use cadmpeg_ir::design::ops::sketch::PlanarCurve;
    use cadmpeg_ir::math::{Point2, Point3};
    use cadmpeg_ir::units::FinitePoint2;

    const BODY_ORDINAL: u32 = 200;
    const WIRE_KEY: u32 = 7;
    const NAMING_TYPE: u32 = 44;
    let edges: Vec<ProfileEdge> = edges
        .iter()
        .zip(1..)
        .map(|([start, end], associative_id)| ProfileEdge {
            name: Some(EdgeName {
                naming_type: i64::from(NAMING_TYPE),
                associative_id,
            }),
            start: Point3::new(start.0, start.1, 0.0),
            end: Point3::new(end.0, end.1, 0.0),
            middle: None,
            spline: None,
        })
        .collect();
    let mut profile = None;
    build_extent_extrusion(
        SURFACE_CASE,
        &[],
        Vec::new(),
        IDENTITY_MATRIX,
        |index| {
            let sketch = index
                .sketches_by_id
                .values()
                .next()
                .expect("neutral sketch")
                .id
                .clone();
            let point = |(u, v)| FinitePoint2::new(Point2::new(u, v)).expect("point");
            let entities: Vec<_> = lines
                .iter()
                .enumerate()
                .map(|(ordinal, [start, end])| ReadEntity {
                    id: SketchEntityId::mint(format!("test:design:sketch-entity#{ordinal}"))
                        .expect("id"),
                    sketch: sketch.clone(),
                    curve: ReadCurve::geometric(PlanarCurve::Line {
                        start: point(*start),
                        end: point(*end),
                    }),
                    construction: false,
                    native_ref: None,
                    endpoint_refs: Vec::new(),
                })
                .collect();
            let bodies = vec![ProfileBody {
                segment_token: cadmpeg_ir::identity_key!("generated"),
                record_ordinal: BODY_ORDINAL,
                wires: vec![ProfileWire {
                    key: u64::from(WIRE_KEY),
                    edges,
                }],
            }];
            // The fixture's profile selection names record 51.
            let links: Vec<PmDcKernelEntityLink> = vec![Located::new(
                PmDcKernelEntityLinkPayload {
                    save_version_major: 22,
                    header_value: 0,
                    header_id: 0,
                    selection_source: 0,
                    state: 4,
                    body: reference(BODY_ORDINAL + 1),
                    entity_id: WIRE_KEY,
                    entity_type: NAMING_TYPE,
                },
                RecordTypeId::from_bytes(KERNEL_ENTITY_LINK_TYPE),
                cadmpeg_ir::identity_key!("generated"),
                51,
            )];
            index.profiles =
                ProfileIndex::new(bodies.leak(), links.leak(), &[], &[], entities.leak());
        },
        |_, _, _, operation| {
            let Some(Operation::Extrude {
                profile: read,
                solid: false,
                ..
            }) = operation
            else {
                panic!("sheet extrusion");
            };
            profile = Some(read.clone());
        },
    );
    profile.expect("projected profile")
}

#[test]
fn surface_extrusion_takes_the_curves_of_a_selected_open_wire() {
    let line = [(0.0, 0.0), (30.0, 0.0)];
    let ProfileRead::Entities { entities, .. } = surface_extrusion_over_wire(&[line], &[line])
    else {
        panic!("sketch curves");
    };
    let [entity] = entities.as_slice() else {
        panic!("one curve");
    };
    assert_eq!(entity.as_str(), "test:design:sketch-entity#0");
}

#[test]
fn surface_extrusion_keeps_a_trimmed_or_closed_wire_native() {
    let line = [(0.0, 0.0), (30.0, 0.0)];
    let trimmed = surface_extrusion_over_wire(&[line], &[[(0.0, 0.0), (20.0, 0.0)]]);
    assert!(matches!(trimmed, ProfileRead::Selection { .. }));
    let triangle = [line, [(30.0, 0.0), (0.0, 20.0)], [(0.0, 20.0), (0.0, 0.0)]];
    let closed = surface_extrusion_over_wire(&triangle, &triangle);
    assert!(matches!(closed, ProfileRead::Selection { .. }));
}
