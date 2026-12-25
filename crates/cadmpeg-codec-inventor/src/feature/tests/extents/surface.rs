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

/// A surface extrusion whose slot-14 wrapper is the result wrapper of an
/// earlier new-body solid extrusion.
fn surface_extrusion_over_solid(
    extent: u16,
    slots: &[(usize, u32)],
    extra: Vec<PmDcFeatureProperty>,
) -> Option<Operation> {
    surface_extrusion_with_input(SolidInput::Earlier, extent, slots, extra)
}

fn surface_extrusion_with_input(
    solid_input: SolidInput,
    extent: u16,
    slots: &[(usize, u32)],
    extra: Vec<PmDcFeatureProperty>,
) -> Option<Operation> {
    surface_case(
        ExtentCase {
            extent,
            solid_input,
            ..SURFACE_CASE
        },
        slots,
        extra,
    )
}

fn surface_body(ordinal: u32) -> PmDcFeatureProperty {
    test_property(
        ordinal,
        PmDcFeaturePropertyKind::SurfaceBody {
            body: reference(31),
        },
    )
}

/// Ordinal of the true Boolean that replaces slot 3.
const TRUE_SLOT_3: u32 = 23;

#[test]
fn a_surface_extrusion_states_the_assumed_polarity_for_both_slot_3_values() {
    let reversed = surface_extrusion(
        5,
        5,
        &[(3, TRUE_SLOT_3)],
        vec![test_property(
            TRUE_SLOT_3,
            PmDcFeaturePropertyKind::Boolean {
                name: String::new(),
                name_value: 0,
                value: true,
            },
        )],
    )
    .expect("reversed surface");
    let direction = |feature: &Operation| match feature {
        Operation::Extrude { direction, .. } => *direction,
        _ => panic!("not an extrusion"),
    };
    let plain = surface_extrusion(5, 5, &[], Vec::new()).expect("plain surface");
    assert_ne!(direction(&reversed), direction(&plain));
}

#[test]
fn surface_extrusion_without_a_neutral_sketch_keeps_its_profile_native() {
    let feature = build_extent_extrusion(
        SURFACE_CASE,
        &[],
        Vec::new(),
        IDENTITY_MATRIX,
        |index| {
            index.sketch_ids.clear();
        },
        |_, _, _, operation| {
            let Operation::Extrude { profile, .. } = operation.expect("projected") else {
                panic!("extrusion");
            };
            assert!(matches!(profile, ProfileRead::Native(_)));
        },
    );
    assert!(feature.is_some());
}

#[test]
fn through_all_surface_extrusion_is_a_new_sheet_with_a_selected_profile() {
    let feature = surface_extrusion(5, 5, &[], Vec::new()).expect("through-all surface");
    let Operation::Extrude {
        profile,
        op,
        solid,
        extent,
        origin,
        ..
    } = feature
    else {
        panic!("extrusion")
    };
    assert_eq!(op, BodyBoolean::NewBody);
    assert!(!solid);
    assert!(matches!(origin, ExtrudeOrigin::ProfilePlane));
    assert!(matches!(
        *extent,
        Extent::One(Side {
            termination: Termination::ThroughAll,
            draft: None
        })
    ));
    assert!(matches!(profile, ProfileRead::Selection { .. }));
}

/// The one side of `feature` ends on the plane of the face that property 21
/// stores.
#[track_caller]
fn assert_ends_at_stored_face(feature: &Operation) {
    let Extent::One(side) = extrude_definition(feature).0 else {
        panic!("to-face surface extrusion is one-sided");
    };
    assert_to_plane(
        &side.termination,
        [0.0, 0.0, 40.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        &plane_surface(21).id(),
    );
}

#[test]
fn to_face_surface_extrusion_ends_at_the_stored_face_plane() {
    let feature = surface_extrusion(
        5,
        7,
        &[(13, 20), (18, 21)],
        vec![
            test_property(20, PmDcFeaturePropertyKind::TerminationFlag { value: 1 }),
            plane_surface(21),
        ],
    )
    .expect("to-face surface");
    assert_ends_at_stored_face(&feature);
}

/// A surface extrusion fixture whose feature record stores `slot_count`
/// property slots.
fn surface_extrusion_slots(
    extent: u16,
    slots: &[(usize, u32)],
    extra: Vec<PmDcFeatureProperty>,
    slot_count: usize,
) -> Option<Operation> {
    surface_case(
        ExtentCase {
            extent,
            slot_count,
            ..SURFACE_CASE
        },
        slots,
        extra,
    )
}

#[test]
fn fixed_distance_surface_extrusion_projects_as_a_sheet() {
    for slot_count in [30, 31] {
        let feature = surface_extrusion_slots(1, &[], Vec::new(), slot_count)
            .expect("fixed-distance surface extrusion");
        let Operation::Extrude {
            op, solid, extent, ..
        } = feature
        else {
            panic!("extrusion")
        };
        assert_eq!(op, BodyBoolean::NewBody);
        assert!(!solid);
        assert!(matches!(
            *extent,
            Extent::One(Side {
                termination: Termination::Blind(length),
                draft: None
            }) if length.get() == 12.0
        ));
    }
}

#[test]
fn fixed_distance_surface_extrusion_refuses_a_nonnull_last_slot_and_a_taper() {
    assert!(surface_extrusion_slots(
        1,
        &[(30, 90)],
        vec![test_property(
            90,
            PmDcFeaturePropertyKind::Boolean {
                name: String::new(),
                name_value: 0,
                value: false,
            }
        )],
        31,
    )
    .is_none());
    assert!(surface_extrusion_slots(1, &[(5, 73)], Vec::new(), 30).is_none());
}

#[test]
fn to_face_surface_extrusion_projects_in_the_31_slot_form() {
    let feature = surface_extrusion_slots(
        7,
        &[(13, 20), (18, 21)],
        vec![
            test_property(20, PmDcFeaturePropertyKind::TerminationFlag { value: 1 }),
            plane_surface(21),
        ],
        31,
    )
    .expect("to-face surface extrusion in the 31-slot form");
    assert_ends_at_stored_face(&feature);
}

#[test]
fn to_plane_surface_extrusion_takes_its_travel_from_the_plane() {
    let feature = surface_extrusion(
        5,
        7,
        &[(13, 20), (18, 21)],
        vec![
            test_property(20, PmDcFeaturePropertyKind::TerminationFlag { value: 1 }),
            plane_face_at(21, -4.0),
        ],
    )
    .expect("to-plane surface behind the profile plane");
    let Operation::Extrude { direction, .. } = &feature else {
        panic!("extrusion")
    };
    assert_eq!(
        *direction.as_raw(),
        cadmpeg_ir::math::Vector3::new(0.0, 0.0, -1.0)
    );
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

fn from_to_surface(
    start_z: f64,
    end_z: f64,
    slots: &[(usize, u32)],
    start_flag: u8,
) -> Option<Operation> {
    surface_extrusion(
        5,
        6,
        slots,
        vec![
            test_property(
                20,
                PmDcFeaturePropertyKind::TerminationFlag { value: start_flag },
            ),
            plane_face_at(21, start_z),
            test_property(22, PmDcFeaturePropertyKind::TerminationFlag { value: 1 }),
            plane_face_at(23, end_z),
        ],
    )
}

#[test]
fn from_to_surface_extrusion_spans_the_start_face_to_the_end_face() {
    let feature = from_to_surface(1.0, 4.0, &FROM_TO_SLOTS, 1).expect("from-to surface");
    let Operation::Extrude { solid, .. } = &feature else {
        panic!("not an extrusion");
    };
    assert!(!solid);
    let (extent, start) = extrude_definition(&feature);
    let ExtrudeOrigin::Plane(crate::feature::operation::PlaneTarget {
        plane,
        native,
        source,
    }) = start
    else {
        panic!("from-to surface starts at a plane");
    };
    assert_eq!(*source, PlaneSource::FaceSurface);
    assert_eq!(native.as_str(), plane_face_at(21, 1.0).id());
    assert!((plane.origin.get().z - 10.0).abs() < EPS_SAME_COORDINATE);
    let Extent::One(side) = extent else {
        panic!("from-to surface extrusion is one-sided");
    };
    assert!(matches!(
        side.termination,
        Termination::ToPlane(crate::feature::operation::PlaneTarget {
            source: PlaneSource::FaceSurface,
            ..
        })
    ));
    assert_to_plane(
        &side.termination,
        [0.0, 0.0, 40.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        &plane_face_at(23, 4.0).id(),
    );
    assert_eq!(super::face_targets::native_face_targets(&feature), 2);
}

fn from_to_tilted(start: (f64, [f64; 3]), end: (f64, [f64; 3])) -> Option<Operation> {
    surface_extrusion(
        5,
        6,
        &FROM_TO_SLOTS,
        vec![
            test_property(20, PmDcFeaturePropertyKind::TerminationFlag { value: 1 }),
            tilted_plane_face(21, start.0, start.1),
            test_property(22, PmDcFeaturePropertyKind::TerminationFlag { value: 1 }),
            tilted_plane_face(23, end.0, end.1),
        ],
    )
}

#[test]
fn from_to_surface_extrusion_orders_tilted_faces_along_the_travel() {
    let tilt = [0.0, 0.6, 0.8];
    assert!(from_to_tilted((1.0, tilt), (4.0, tilt)).is_some());
    assert!(from_to_tilted((4.0, tilt), (1.0, tilt)).is_none());
    let other = [0.0, 0.8, 0.6];
    assert!(from_to_tilted((1.0, tilt), (4.0, other)).is_none());
    assert!(from_to_tilted((4.0, tilt), (1.0, other)).is_none());
    assert!(from_to_tilted((1.0, [0.0, 0.0, 1.0]), (4.0, [0.0, 0.0, 1.0])).is_none());
}

#[test]
fn from_to_surface_extrusion_refuses_operands_it_does_not_define() {
    assert!(from_to_surface(1.0, 4.0, &[(8, 41), (13, 22), (18, 23)], 1).is_none());
    assert!(from_to_surface(1.0, 4.0, &FROM_TO_SLOTS, 0).is_none());
    assert!(from_to_surface(1.0, 4.0, &[(10, 20), (13, 22), (18, 23)], 1).is_none());
    assert!(surface_extrusion_over_solid(
        6,
        &[(10, 20), (17, 21), (13, 22), (18, 23), (14, 24)],
        vec![
            test_property(20, PmDcFeaturePropertyKind::TerminationFlag { value: 1 }),
            plane_face_at(21, 1.0),
            test_property(22, PmDcFeaturePropertyKind::TerminationFlag { value: 1 }),
            plane_face_at(23, 4.0),
            surface_body(24),
        ],
    )
    .is_none());
    assert!(from_to_surface(4.0, 1.0, &FROM_TO_SLOTS, 1).is_none());
    assert!(from_to_surface(2.0, 2.0, &FROM_TO_SLOTS, 1).is_none());
    assert!(surface_extrusion(
        5,
        7,
        &[(10, 20), (17, 21), (13, 22), (18, 23)],
        vec![
            test_property(20, PmDcFeaturePropertyKind::TerminationFlag { value: 1 }),
            plane_face_at(21, 1.0),
            test_property(22, PmDcFeaturePropertyKind::TerminationFlag { value: 1 }),
            plane_face_at(23, 4.0),
        ],
    )
    .is_none());
}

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

fn true_boolean(ordinal: u32) -> PmDcFeatureProperty {
    test_property(
        ordinal,
        PmDcFeaturePropertyKind::Boolean {
            name: String::new(),
            name_value: 0,
            value: true,
        },
    )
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
    let a = || tilted_plane_face(21, 1.0, [0.0, 0.6, 0.8]);
    let b = || tilted_plane_face(21, 4.0, [0.0, 0.8, 0.6]);
    let b_end = || tilted_plane_face(23, 4.0, [0.0, 0.8, 0.6]);
    let a_end = || tilted_plane_face(23, 1.0, [0.0, 0.6, 0.8]);
    assert!(from_to_over_profile(a(), b_end(), &NEAR).is_some());
    assert!(from_to_over_profile(a(), b_end(), &FAR).is_none());
    assert!(from_to_over_profile(b(), a_end(), &FAR).is_some());
    assert!(from_to_over_profile(b(), a_end(), &NEAR).is_none());
    assert!(from_to_over_profile(a(), b_end(), &SPAN).is_none());
    assert!(from_to_over_profile(b(), a_end(), &SPAN).is_none());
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
    assert!(ordered_over(&[Shape::Point([0.0, 50.0])]));
    assert!(!ordered_over(&[Shape::Point([0.0, 52.0])]));
    assert!(ordered_over(&[Shape::Circle([0.0, 40.0], 10.0)]));
    assert!(!ordered_over(&[Shape::Circle([0.0, 40.0], 12.0)]));
    assert!(ordered_over(&[Shape::Arc([0.0, 40.0], 10.0)]));
    assert!(!ordered_over(&[Shape::Arc([0.0, 40.0], 12.0)]));
    assert!(!ordered_over(&[
        Shape::Point([0.0, 0.0]),
        Shape::Circle([0.0, 40.0], 12.0),
    ]));
}

#[test]
fn from_to_profile_corners_exclude_construction_and_other_sketches() {
    let near = Shape::Line([0.0, 0.0], [10.0, 0.0]);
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
    assert!(!ordered_over(&[near, Shape::Ellipse([0.0, 0.0], 2.0, 1.0)]));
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
    assert!(build(false));
    assert!(!build(true));
}

#[test]
fn from_to_parallel_planes_project_without_sketch_entities() {
    for (start, end) in [(1.0, 4.0), (4.0, 1.0)] {
        let projected = from_to_over_sketch(
            plane_face_at(21, start),
            plane_face_at(23, end),
            IDENTITY_MATRIX,
            &[],
            false,
        )
        .is_some();
        assert_eq!(projected, start < end);
    }
}

#[test]
fn from_to_antiparallel_normals_order_by_the_gap() {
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
        assert!(build(1.0, 4.0));
        assert!(!build(4.0, 1.0));
    }
}

#[test]
fn from_to_nearly_parallel_planes_use_the_profile_corners() {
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
fn from_to_gap_that_depends_on_x_bounds_a_diagonal_profile() {
    let a = framed_plane_face(21, [0.0, 0.0, 1.0], [0.0, 1.0, 0.0], [-0.8, 0.0, 0.6]);
    let build = |end: [f64; 2]| {
        from_to_over_sketch(
            a.clone(),
            plane_face_at(23, 4.0),
            IDENTITY_MATRIX,
            &[Member::profile(Shape::Line([0.0, 0.0], end))],
            false,
        )
        .is_some()
    };
    assert!(build([-30.0, 30.0]));
    assert!(!build([-50.0, 50.0]));
    assert!(build([30.0, -30.0]));
}

#[test]
fn from_to_profile_corners_follow_a_rotated_offset_sketch_frame() {
    let matrix = [
        [0.0, 0.0, 1.0, 1.0],
        [0.0, 1.0, 0.0, 2.0],
        [-1.0, 0.0, 0.0, 3.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let face_a =
        |ordinal| framed_plane_face(ordinal, [2.0, 2.0, 0.0], [0.6, 0.8, 0.0], [0.0, 0.0, 1.0]);
    let face_b = |ordinal, bx_cm| {
        framed_plane_face(ordinal, [bx_cm, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0])
    };
    let line = [Member::profile(Shape::Line([0.0, 0.0], [5.0, 7.0]))];
    let build = |start, end| from_to_over_sketch(start, end, matrix, &line, false).is_some();
    assert!(build(face_a(21), face_b(23, 2.6)));
    assert!(!build(face_a(21), face_b(23, 2.4)));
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
fn from_to_surface_extrusion_follows_the_slot_3_travel() {
    let travel = vec![true_boolean(24)];
    let slots = [(3, 24), (10, 20), (17, 21), (13, 22), (18, 23)];
    let build = |start_z: f64, end_z: f64| {
        let mut extra = from_to_properties(1, plane_face_at(21, start_z), plane_face_at(23, end_z));
        extra.extend(travel.clone());
        surface_extrusion(5, 6, &slots, extra)
    };
    assert!(build(4.0, 1.0).is_some());
    assert!(build(1.0, 4.0).is_none());
}

#[test]
fn from_to_surface_extrusion_follows_a_travel_other_than_z() {
    let slots = [(2, 62), (10, 20), (17, 21), (13, 22), (18, 23)];
    let face =
        |ordinal, x| framed_plane_face(ordinal, [x, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    let build = |start_x: f64, end_x: f64| {
        surface_extrusion(
            5,
            6,
            &slots,
            from_to_properties(1, face(21, start_x), face(23, end_x)),
        )
    };
    assert!(build(1.0, 4.0).is_some());
    assert!(build(4.0, 1.0).is_none());
}

#[test]
fn from_to_surface_extrusion_requires_the_operands_of_its_form() {
    let faces =
        |end_flag| from_to_properties(end_flag, plane_face_at(21, 1.0), plane_face_at(23, 4.0));
    assert!(surface_extrusion(5, 6, &FROM_TO_SLOTS, faces(0)).is_none());
    assert!(surface_extrusion(5, 6, &FROM_TO_SLOTS, faces(1)).is_some());
    let with_work_plane = faces(1);
    assert!(surface_extrusion(
        5,
        6,
        &[(8, 41), (10, 20), (17, 21), (13, 22), (18, 23)],
        with_work_plane,
    )
    .is_none());
    let mut two_sided = faces(1);
    two_sided.push(enum_property(25, PmDcFeatureEnumFamily::Extent, 1));
    let mut slots = FROM_TO_SLOTS.to_vec();
    slots.push((29, 25));
    assert!(surface_extrusion(5, 6, &slots, two_sided).is_none());
    assert!(build_extent_extrusion(
        ExtentCase {
            output: Output::Surface,
            operation: 5,
            extent: 6,
            symmetric: true,
            solid_input: SolidInput::None,
            plane_side_assumed: false,
            slot_count: 30,
            closed_spline: false,
        },
        &FROM_TO_SLOTS,
        faces(1),
        IDENTITY_MATRIX,
        |_| {},
        |_, _, _, _| {},
    )
    .is_none());
    assert!(surface_extrusion(5, 5, &FROM_TO_SLOTS, faces(1)).is_none());
}

#[test]
fn from_to_surface_extrusion_bounds_the_travel_crossing_by_a_cosine() {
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
    assert!(build(0.5e-6).is_none());
    assert!(build(2.0e-6).is_some());
}

#[test]
fn surface_extrusion_refuses_operands_it_does_not_define() {
    for operation in [1, 2, 3, 4, 6] {
        assert!(surface_extrusion(operation, 5, &[], Vec::new()).is_none());
    }
    assert!(surface_extrusion(5, 5, &[(14, 22)], vec![surface_body(22)]).is_none());
    assert!(surface_extrusion(5, 5, &[(26, 22)], vec![surface_body(22)]).is_none());
    assert!(surface_extrusion(5, 5, &[(8, 40)], Vec::new()).is_none());
    assert!(surface_extrusion(5, 2, &[], Vec::new()).is_none());
    assert!(surface_extrusion(5, 7, &[], Vec::new()).is_none());
    assert!(extent_extrusion(1, false, &[], Vec::new()).is_some());
    assert!(surface_extrusion(5, 1, &[], Vec::new()).is_some());
    assert!(extent_extrusion(7, false, &[(11, 40)], Vec::new()).is_some());
    assert!(surface_extrusion(5, 7, &[(11, 40)], Vec::new()).is_none());
}

#[test]
fn the_solid_decoder_refuses_the_surface_operation() {
    let solid = build_extent_extrusion(
        ExtentCase {
            output: Output::Solid,
            ..SURFACE_CASE
        },
        &[],
        Vec::new(),
        IDENTITY_MATRIX,
        |_| {},
        |_, _, _, _| {},
    );
    assert!(solid.is_none());
}

#[test]
fn through_all_surface_extrusion_over_a_solid_body_is_a_new_sheet() {
    let feature = surface_extrusion_over_solid(5, &[(14, 22)], vec![surface_body(22)])
        .expect("through-all surface over a solid");
    let Operation::Extrude {
        extent,
        op: BodyBoolean::NewBody,
        solid: false,
        ..
    } = feature
    else {
        panic!("surface extrusion")
    };
    assert!(matches!(
        *extent,
        Extent::One(Side {
            termination: Termination::ThroughAll,
            draft: None
        })
    ));
}

#[test]
fn surface_extrusion_over_a_solid_body_refuses_other_slot_14_forms() {
    assert!(surface_extrusion(5, 5, &[(14, 22)], vec![surface_body(22)]).is_none());
    assert!(surface_extrusion_over_solid(
        7,
        &[(13, 20), (18, 21), (14, 22)],
        vec![
            test_property(20, PmDcFeaturePropertyKind::TerminationFlag { value: 1 }),
            plane_surface(21),
            surface_body(22),
        ],
    )
    .is_none());
    assert!(surface_extrusion_with_input(
        SolidInput::Later,
        5,
        &[(14, 22)],
        vec![surface_body(22)]
    )
    .is_none());
    assert!(surface_extrusion_over_solid(5, &[(14, 8)], Vec::new()).is_none());
    assert!(surface_extrusion_over_solid(
        5,
        &[(14, 22)],
        vec![test_property(
            22,
            PmDcFeaturePropertyKind::Boolean {
                name: String::new(),
                name_value: 0,
                value: false,
            },
        )],
    )
    .is_none());
}

#[test]
fn symmetric_distance_surface_extrusion_preserves_extent_and_sheet_output() {
    let operation = build_extent_extrusion(
        ExtentCase {
            output: Output::Surface,
            operation: 5,
            extent: 2,
            symmetric: true,
            solid_input: SolidInput::None,
            plane_side_assumed: false,
            slot_count: 31,
            closed_spline: false,
        },
        &[],
        Vec::new(),
        IDENTITY_MATRIX,
        |_| {},
        |_, _, _, _| {},
    )
    .expect("symmetric sheet extrusion");
    let Operation::Extrude { solid, extent, .. } = operation else {
        panic!("extrusion");
    };
    assert!(!solid);
    assert!(matches!(extent.as_ref(), Extent::Symmetric(_)));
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
