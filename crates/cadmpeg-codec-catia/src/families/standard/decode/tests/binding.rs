use crate::assemble::circle_parameter_range_from_surface_branch;
use crate::assemble::ordered_range;
use crate::assemble::rational_pcurve_arc;
use crate::families::b2::records::B2OwnerReferenceEncoding;
use crate::families::standard::decode::associate_standard_freeform_e5_surfaces;
use crate::families::standard::decode::bind_standard_a5_owner_surfaces;
use crate::families::standard::decode::edge_geometry::build_standard_edge_curve;
use crate::families::standard::decode::edge_geometry::plane_intersection_line;
use crate::families::standard::decode::edge_geometry::standard_analytic_curve_parameter_range;
use crate::families::standard::decode::edge_geometry::standard_oriented_analytic_curve_parameter_range;
use crate::families::standard::decode::edge_geometry::witness_arc_end;
use crate::families::standard::decode::emit_standard_topology;
use crate::families::standard::decode::invariant_face_carrier_bindings;
use crate::families::standard::decode::owner_contains_face_bounds;
use crate::families::standard::decode::owner_matches_a5_carrier;
use crate::families::standard::decode::standard_face_boundary_witnesses;
use crate::families::standard::decode::standard_freeform_e5_carrier_ids;
use crate::families::standard::decode::standard_id;
use crate::families::standard::decode::StandardConsolidatedSource;
use crate::families::standard::decode::StandardRollingBallSource;
use crate::families::standard::decode::StandardSurfaceProcedure;
use crate::families::standard::decode::{
    add_e5_rolling_ball_procedures, associate_standard_freeform_e5_rolling_ball_jets,
};
use crate::families::standard::records::StandardCurveGeometry;
use crate::families::standard::records::StandardCurveSupport;
use crate::families::standard::records::StandardFaceBounds;
use crate::families::standard::records::StandardSurfaceRecord;
use crate::families::standard::topology::StandardTopology;
use crate::native::owner_numeric_tail::CatiaOwnerNumericTail;
use crate::test_support::test_b5::point;
use crate::test_support::test_e5::{append_e5_record, e5_d8_rolling_ball_stream, e5_torus_stream};
use cadmpeg_core::decode::WorkBudget;
use cadmpeg_ir::document::CadIr;

use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::Curve;
use cadmpeg_ir::geometry::CurveGeometry;
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::geometry::Surface;
use cadmpeg_ir::geometry::SurfaceGeometry;
use cadmpeg_ir::ids::FaceId;
use cadmpeg_ir::ids::PointId;
use cadmpeg_ir::ids::ShellId;
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::ids::VertexId;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::topology::Face;
use cadmpeg_ir::topology::Point;
use cadmpeg_ir::topology::Sense;
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::AnnotationBuilder;
use std::collections::HashMap;

fn standard_pcurve_geometry(
    surface: &SurfaceGeometry,
    support: &StandardCurveSupport,
    start: Point3,
    end: Point3,
    witness: Option<FinitePoint3>,
    edge_curve: Option<&CurveGeometry>,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Option<(PcurveGeometry, [f64; 2])> {
    crate::test_support::with_service_context(|ctx| {
        crate::families::standard::decode::edge_geometry::standard_pcurve_geometry(
            ctx,
            surface,
            support,
            (start, end),
            witness,
            edge_curve,
            refusal,
        )
    })
    .expect("compute the standard pcurve geometry")
}

fn unit_square_surface() -> NurbsSurface {
    NurbsSurface::from_lanes(
        cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        cadmpeg_ir::geometry::nurbs::NurbsSurfaceLanes::new(
            vec![
                vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)],
                vec![Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 1.0, 0.0)],
            ],
            None,
        ),
        false,
    )
    .expect("valid unit-square surface")
}

fn owner_tail(lower: [f64; 2], upper: [f64; 2], bounds: [[f32; 2]; 3]) -> CatiaOwnerNumericTail {
    CatiaOwnerNumericTail::new([0x84, 0x41, 0, 0, 0x0d], lower, upper, bounds)
        .expect("increasing owner numeric tail")
}

#[test]
fn owner_carrier_candidate_requires_parameter_and_model_space_containment() {
    let surface = unit_square_surface();
    let admitted = owner_tail(
        [0.25, 0.25],
        [0.75, 0.75],
        [[0.2, 0.8], [0.2, 0.8], [-0.1, 0.1]],
    );
    let outside_parameter_domain = owner_tail(
        [-0.25, 0.25],
        [0.75, 0.75],
        [[-0.3, 0.8], [0.2, 0.8], [-0.1, 0.1]],
    );
    let clipped_model_bounds = owner_tail(
        [0.25, 0.25],
        [0.75, 0.75],
        [[0.3, 0.8], [0.2, 0.8], [-0.1, 0.1]],
    );

    assert_eq!(
        owner_matches_a5_carrier(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &admitted,
            &surface
        ),
        Ok(true)
    );
    assert_eq!(
        owner_matches_a5_carrier(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &outside_parameter_domain,
            &surface
        ),
        Ok(false)
    );
    assert_eq!(
        owner_matches_a5_carrier(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &clipped_model_bounds,
            &surface
        ),
        Ok(false)
    );
}

#[test]
fn owner_face_candidate_requires_complete_trimmed_bounds_containment() {
    let owner = owner_tail(
        [0.0, 0.0],
        [1.0, 1.0],
        [[-1.0, 1.0], [-2.0, 2.0], [-3.0, 3.0]],
    );
    let contained = StandardFaceBounds {
        aabb_center: [
            crate::test_support::test_b5::finite(0.0),
            crate::test_support::test_b5::finite(0.0),
            crate::test_support::test_b5::finite(0.0),
        ],
        aabb_half_extents: [
            crate::test_support::test_b5::nonnegative_length(0.5),
            crate::test_support::test_b5::nonnegative_length(1.5),
            crate::test_support::test_b5::nonnegative_length(2.5),
        ],
        sphere_center: [
            crate::test_support::test_b5::finite(0.0),
            crate::test_support::test_b5::finite(0.0),
            crate::test_support::test_b5::finite(0.0),
        ],
        sphere_radius: crate::test_support::test_b5::nonnegative_length(3.0),
    };
    let protruding = StandardFaceBounds {
        aabb_half_extents: [
            crate::test_support::test_b5::nonnegative_length(1.5),
            crate::test_support::test_b5::nonnegative_length(1.5),
            crate::test_support::test_b5::nonnegative_length(2.5),
        ],
        ..contained
    };

    assert!(owner_contains_face_bounds(
        B2OwnerReferenceEncoding::AllCompact,
        &owner,
        contained,
    ));
    assert!(!owner_contains_face_bounds(
        B2OwnerReferenceEncoding::AllCompact,
        &owner,
        protruding,
    ));
}

#[test]
fn owner_face_bounds_are_not_a_witness_for_other_fixed_nine_dialects() {
    let owner = owner_tail(
        [0.0, 0.0],
        [1.0, 1.0],
        [[-1.0, 1.0], [-2.0, 2.0], [-3.0, 3.0]],
    );
    let face = StandardFaceBounds {
        aabb_center: [
            crate::test_support::test_b5::finite(0.0),
            crate::test_support::test_b5::finite(0.0),
            crate::test_support::test_b5::finite(0.0),
        ],
        aabb_half_extents: [
            crate::test_support::test_b5::nonnegative_length(0.5),
            crate::test_support::test_b5::nonnegative_length(1.5),
            crate::test_support::test_b5::nonnegative_length(2.5),
        ],
        sphere_center: [
            crate::test_support::test_b5::finite(0.0),
            crate::test_support::test_b5::finite(0.0),
            crate::test_support::test_b5::finite(0.0),
        ],
        sphere_radius: crate::test_support::test_b5::nonnegative_length(3.0),
    };

    for encoding in [
        B2OwnerReferenceEncoding::TaggedU16Strong,
        B2OwnerReferenceEncoding::WidthCodedStrong,
    ] {
        assert!(!owner_contains_face_bounds(encoding, &owner, face));
    }
}

#[test]
fn owner_face_swaps_bind_when_every_complete_matching_has_one_carrier() {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[0],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .expect("build the decode context");
    let domains = vec![
        vec![(0, vec![7]), (1, vec![7]), (2, vec![7])],
        vec![(0, vec![7]), (1, vec![7])],
    ];

    assert_eq!(
        invariant_face_carrier_bindings(&ctx, &domains, 3, &WorkBudget::new(1_000))
            .expect("compute the invariant face carrier bindings"),
        Some(vec![Some(7), Some(7)])
    );
}

#[test]
fn owner_face_matching_withholds_carrier_labels_that_change_under_a_swap() {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[0],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .expect("build the decode context");
    let domains = vec![
        vec![(0, vec![7]), (1, vec![9])],
        vec![(0, vec![9]), (1, vec![7])],
    ];

    assert_eq!(
        invariant_face_carrier_bindings(&ctx, &domains, 2, &WorkBudget::new(1_000))
            .expect("compute the invariant face carrier bindings"),
        Some(vec![None, None])
    );
}

#[test]
fn owner_face_matching_removes_labels_outside_every_complete_matching() {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[0],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .expect("build the decode context");
    let domains = vec![vec![(0, vec![7]), (1, vec![99])], vec![(1, vec![11])]];

    assert_eq!(
        invariant_face_carrier_bindings(&ctx, &domains, 2, &WorkBudget::new(1_000))
            .expect("compute the invariant face carrier bindings"),
        Some(vec![Some(7), Some(11)])
    );
}

#[test]
fn owner_face_matching_requires_every_face_to_have_a_distinct_owner() {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[0],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .expect("build the decode context");
    let domains = vec![vec![(0, vec![7])], Vec::new()];

    assert_eq!(
        invariant_face_carrier_bindings(&ctx, &domains, 2, &WorkBudget::new(1_000))
            .expect("compute the invariant face carrier bindings"),
        None
    );
}

#[test]
fn reverse_angular_interval_becomes_an_increasing_nurbs_domain() {
    let range = ordered_range([0.0, -std::f64::consts::PI]);
    let arc = rational_pcurve_arc(
        [0.0, 0.0],
        2.0,
        range,
        &mut crate::nurbs::LaneRefusals::new(),
        "test record",
    )
    .expect("reverse semicircle");
    let PcurveGeometry::Nurbs { nurbs } = &arc else {
        panic!("expected rational NURBS arc");
    };
    assert!(nurbs.knots().windows(2).all(|pair| pair[0] <= pair[1]));
    assert_eq!(range, [-std::f64::consts::PI, 0.0]);
    let start = cadmpeg_ir::eval::decode::pcurve_uv(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        &arc,
        range[0],
    )
    .expect("start evaluation");
    let end = cadmpeg_ir::eval::decode::pcurve_uv(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        &arc,
        range[1],
    )
    .expect("end evaluation");
    assert!((start.u + 2.0).abs() < 1.0e-12);
    assert!(start.v.abs() < 1.0e-12);
    assert!((end.u - 2.0).abs() < 1.0e-12);
    assert!(end.v.abs() < 1.0e-12);
}

#[test]
fn canonical_periodic_range_snaps_roundoff_at_the_turn_seam() {
    let tau = std::f64::consts::TAU;
    let range = crate::nurbs::canonical_periodic_range([tau - 1e-14, tau + 0.25])
        .expect("canonical seam range");
    assert_eq!(range[0], 0.0);
    assert!((range[1] - 0.25).abs() < 2e-14);
}

#[test]
fn plane_intersection_preserves_tiny_nonzero_angle_and_finite_origin() {
    let tiny = 1e-200;
    assert_eq!(
        plane_intersection_line(
            Point3::new(1.0, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
            Vector3::new(1.0, tiny, 0.0),
        ),
        Some((Point3::new(1.0, 0.0, 0.0), Vector3::new(0.0, 0.0, 1.0),))
    );
}

#[test]
fn standard_freeform_face_uses_exact_e5_surface_wrapper_identity() {
    let mut stream = e5_torus_stream();
    let mut wrapper = vec![0x85, 0x80, 0x81, 0x82, 0x83, 0x84];
    wrapper.extend_from_slice(&[0; 28]);
    append_e5_record(&mut stream, 0xf1, 8, &wrapper);
    append_e5_record(&mut stream, 0x00, 7, &[0x82, 0x88, 0x89, 1, 0]);

    let records = [freeform_face(7)];

    let associated = associate_standard_freeform_e5_surfaces(
        &records,
        &stream,
        &|at| at,
        &mut crate::nurbs::LaneRefusals::new(),
    )
    .expect("associate standard freeform E5 surfaces");
    assert!(matches!(
        associated.get(&7),
        Some((
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(_)),
            false
        ))
    ));
}

#[test]
fn standard_freeform_face_uses_the_analytic_surface_that_it_names() {
    let mut stream = e5_torus_stream();
    append_e5_record(&mut stream, 0x00, 7, &[0x82, 0x80, 0x89, 1, 0]);
    let associated = associate_standard_freeform_e5_surfaces(
        &[freeform_face(7)],
        &stream,
        &|at| at,
        &mut crate::nurbs::LaneRefusals::new(),
    )
    .expect("associate standard freeform E5 surfaces");
    assert!(matches!(
        associated.get(&7),
        Some((
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(_)),
            false
        ))
    ));
}

fn freeform_face(tag: u32) -> StandardSurfaceRecord {
    StandardSurfaceRecord::Freeform {
        pos: 0,
        tag,
        bounds: StandardFaceBounds {
            aabb_center: [
                crate::test_support::test_b5::finite(0.0),
                crate::test_support::test_b5::finite(0.0),
                crate::test_support::test_b5::finite(0.0),
            ],
            aabb_half_extents: [
                crate::test_support::test_b5::nonnegative_length(1.0),
                crate::test_support::test_b5::nonnegative_length(1.0),
                crate::test_support::test_b5::nonnegative_length(1.0),
            ],
            sphere_center: [
                crate::test_support::test_b5::finite(0.0),
                crate::test_support::test_b5::finite(0.0),
                crate::test_support::test_b5::finite(0.0),
            ],
            sphere_radius: crate::test_support::test_b5::nonnegative_length(1.0),
        },
        forward: true,
    }
}

#[test]
fn standard_freeform_face_uses_exact_e5_d8_rolling_ball_identity() {
    let mut stream = e5_d8_rolling_ball_stream();
    let mut wrapper = vec![0x85, 0xaa, 0x81, 0x82, 0x83, 0x84];
    wrapper.extend_from_slice(&[0; 28]);
    append_e5_record(&mut stream, 0xf1, 8, &wrapper);
    append_e5_record(&mut stream, 0x00, 7, &[0x82, 0x88, 0x89, 1, 0]);

    let records = [freeform_face(7)];

    let jets = crate::families::e5::records::e5_rolling_ball_jets(&stream);
    let associated = associate_standard_freeform_e5_rolling_ball_jets(&records, &stream, &jets);
    assert!(matches!(
        associated.get(&7),
        Some(StandardSurfaceProcedure::RollingBall {
            carrier_object_id: 42,
            source: StandardRollingBallSource::E5D8,
            definition,
    }) if matches!(
        definition.as_ref(),
        ProceduralSurfaceDefinition::RollingBallJet(jet)
            if jet.degree() == 5
            && jet.stations().iter().map(|station| station.knot.get()).collect::<Vec<_>>()
            == vec![2.0, 5.0]
            && jet.stations().iter().map(|station| station.multiplicity).collect::<Vec<_>>() == vec![6, 6]
            && jet.stations().len() == 2)));

    let mut opposite_records = records;
    let StandardSurfaceRecord::Freeform { forward, .. } = &mut opposite_records[0] else {
        panic!("synthetic D8 face record");
    };
    *forward = false;
    assert!(
        associate_standard_freeform_e5_rolling_ball_jets(&opposite_records, &stream, &jets)
            .is_empty()
    );

    let mut reverse_stream = stream.clone();
    let d8_payload_size = usize::from(u16::from_le_bytes(
        reverse_stream[5..7].try_into().expect("D8 payload size"),
    ));
    let sense_offset = 13 + d8_payload_size - 63 + 5 * std::mem::size_of::<f64>();
    let encoded_sense_offset = reverse_stream
        .windows(std::mem::size_of::<i32>())
        .position(|bytes| bytes == (-1_i32).to_le_bytes());
    assert_eq!(Some(sense_offset), encoded_sense_offset);
    reverse_stream[sense_offset..sense_offset + std::mem::size_of::<i32>()]
        .copy_from_slice(&1_i32.to_le_bytes());
    let reverse_jets = crate::families::e5::records::e5_rolling_ball_jets(&reverse_stream);
    assert_eq!(
        reverse_jets[0].sense,
        crate::families::e5::graph::Sign::Positive
    );
    assert!(associate_standard_freeform_e5_rolling_ball_jets(
        &opposite_records,
        &reverse_stream,
        &reverse_jets
    )
    .contains_key(&7));
}

#[test]
fn a_standard_face_takes_a_rolling_ball_with_wider_maximal_limits() {
    use std::collections::{HashMap, HashSet};
    // The last field before the three end bytes is the upper maximal limit.
    // The stored section ends at 2.
    for (widest, assumed_faces) in [(2.0_f64, HashSet::new()), (5.0, HashSet::from([7]))] {
        let mut stream = e5_d8_rolling_ball_stream();
        let end = stream.len() - 3;
        stream[end - 8..end].copy_from_slice(&widest.to_le_bytes());
        let mut wrapper = vec![0x85, 0xaa, 0x81, 0x82, 0x83, 0x84];
        wrapper.extend_from_slice(&[0; 28]);
        append_e5_record(&mut stream, 0xf1, 8, &wrapper);
        append_e5_record(&mut stream, 0x00, 7, &[0x82, 0x88, 0x89, 1, 0]);
        let jets = crate::families::e5::records::e5_rolling_ball_jets(&stream);
        let joined =
            associate_standard_freeform_e5_rolling_ball_jets(&[freeform_face(7)], &stream, &jets);
        assert_eq!(joined.len(), 1);

        let mut procedures = HashMap::new();
        let mut assumed = HashSet::new();
        add_e5_rolling_ball_procedures(&mut procedures, &mut assumed, joined.clone(), &jets);
        assert_eq!(assumed, assumed_faces);
        assert!(procedures == joined);

        // Another record of the face states an equal ball under its own identity.
        let mut other = joined.clone();
        let Some(StandardSurfaceProcedure::RollingBall {
            carrier_object_id, ..
        }) = other.get_mut(&7)
        else {
            panic!("rolling-ball procedure");
        };
        *carrier_object_id = 43;
        let mut other_assumed = HashSet::new();
        let exact = other.clone();
        add_e5_rolling_ball_procedures(&mut other, &mut other_assumed, joined.clone(), &jets);
        assert!(other_assumed.is_empty());
        assert_eq!(other.contains_key(&7), !assumed_faces.is_empty());

        // When an assumed jet arrives first, a later exact jet replaces it and clears assumed.
        if !assumed_faces.is_empty() {
            let mut replaced = joined;
            let mut replaced_assumed = assumed_faces.clone();
            add_e5_rolling_ball_procedures(
                &mut replaced,
                &mut replaced_assumed,
                exact.clone(),
                &jets,
            );
            assert!(replaced_assumed.is_empty());
            assert!(replaced == exact);

            // An unrelated assumed E5 jet sharing a numeric id with a B5 carrier
            // does not mark the B5 procedure as assumed.
            let StandardSurfaceProcedure::RollingBall { definition, .. } = &exact[&7] else {
                panic!("rolling-ball procedure");
            };
            let mut b5_procedures = HashMap::from([(
                7,
                StandardSurfaceProcedure::RollingBall {
                    carrier_object_id: jets[0].record_id,
                    definition: definition.clone(),
                    source: StandardRollingBallSource::ObjectStreamA8,
                },
            )]);
            let mut b5_assumed = HashSet::new();
            add_e5_rolling_ball_procedures(&mut b5_procedures, &mut b5_assumed, exact, &jets);
            assert!(!b5_procedures.contains_key(&7));
            assert!(b5_assumed.is_empty());
        }
    }
}

#[test]
fn standard_plane_line_inverts_to_exact_parameter_line() {
    let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
            Point3::new(1.0, 2.0, 3.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("valid PlaneSurface fixture"),
    ));
    let support = StandardCurveSupport {
        pos: 0,
        tag: 1,
        faces: [0, 1],
        geometry: StandardCurveGeometry::Line,
    };
    let (geometry, range) = standard_pcurve_geometry(
        &surface,
        &support,
        Point3::new(2.0, 4.0, 3.0),
        Point3::new(5.0, 8.0, 3.0),
        None,
        None,
        &mut crate::nurbs::LaneRefusals::new(),
    )
    .expect("plane line pcurve");
    assert_eq!(range, [0.0, 1.0]);
    assert_eq!(
        geometry,
        PcurveGeometry::Line(
            cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                cadmpeg_ir::math::Point2::new(1.0, 2.0),
                cadmpeg_ir::math::Point2::new(3.0, 4.0)
            )
            .expect("valid LinePcurve fixture")
        )
    );
}

#[test]
fn standard_emission_reverses_face_pcurve_range() {
    for reversed in [false, true] {
        let mut ir = CadIr::empty();
        ir.geometry.points.extend([
            Point::new(
                PointId::mint("catia:test:point#point-0").expect("identity grammar"),
                cadmpeg_ir::units::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0))
                    .expect("a finite position is a point"),
                None,
            ),
            Point::new(
                PointId::mint("catia:test:point#point-1").expect("identity grammar"),
                cadmpeg_ir::units::FinitePoint3::new(Point3::new(1.0, 0.0, 0.0))
                    .expect("a finite position is a point"),
                None,
            ),
        ]);
        ir.geometry.surfaces.push(Surface {
            id: SurfaceId::mint("catia:test:surface#surface-0").expect("identity grammar"),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .expect("valid PlaneSurface fixture"),
            )),
            source_object: None,
        });
        ir.geometry.faces.push(Face {
            id: FaceId::mint("catia:standard:face#0").expect("identity grammar"),
            shell: ShellId::mint("catia:test:shell#shell-0").expect("identity grammar"),
            surface: SurfaceId::mint("catia:test:surface#surface-0").expect("identity grammar"),
            sense: Sense::Forward,
            loops: cadmpeg_ir::topology::FaceLoops::unspecified(Vec::new()),
            name: None,
            color: None,
            tolerance: None,
        });
        let bindings = [(
            SurfaceId::mint("catia:test:surface#surface-0").expect("identity grammar"),
            false,
            0,
        )];
        let surface_indices = HashMap::from([(bindings[0].0.clone(), 0)]);
        let supports = [StandardCurveSupport {
            pos: 0,
            tag: 1,
            faces: [0, 0],
            geometry: StandardCurveGeometry::Line,
        }];
        let topology = StandardTopology::new(
            &[vec![vec![(0, reversed), (0, !reversed)]]],
            vec![[0, 1]],
            [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]].map(point).to_vec(),
        )
        .expect("closed topology");
        let mut annotations = AnnotationBuilder::new();
        crate::test_support::with_service_context(|ctx| {
            let mut admission = crate::families::FamilyEntityAdmission::new(ctx);
            emit_standard_topology(
                ctx,
                crate::families::standard::decode::EmitStandardTopologyInputs {
                    ir: &mut ir,
                    annotations: &mut annotations,
                    bindings: &bindings,
                    brep: &[],
                    face_bounds: &[],
                    surface_indices: &surface_indices,
                    supports: &supports,
                    topology: &topology,
                    edge_samples: &[],
                    native_edge_supports: &[None],
                    limit_curve_bindings: &[None],
                    limit_curves: &[],
                    refusal: &mut crate::nurbs::LaneRefusals::new(),
                    admission: &mut admission,
                },
            )
        })
        .expect("valid source object identity");

        let vertex = |last: bool| {
            VertexId::mint(format!("catia:standard:v#{}", usize::from(last)))
                .expect("identity grammar")
        };
        let [loop_] = ir.geometry.loops.as_slice() else {
            panic!("standard edge emission must create one loop");
        };
        let [vertex_use, closing_use] = loop_.anchored_vertex_uses() else {
            panic!("standard edge emission must retain both closed-cycle vertex uses");
        };
        assert_eq!(vertex_use.vertex, vertex(!reversed));
        assert_eq!(
            vertex_use.after,
            cadmpeg_ir::ids::CoedgeId::mint("catia:standard:coedge#0:0:0".to_string())
                .expect("identity grammar")
        );

        assert_eq!(closing_use.vertex, vertex(reversed));
        assert_eq!(
            closing_use.after,
            cadmpeg_ir::ids::CoedgeId::mint("catia:standard:coedge#0:0:1".to_string())
                .expect("identity grammar")
        );

        let [pcurve] = ir.geometry.coedges[0].pcurves.as_slice() else {
            panic!("standard line occurrence must retain its pcurve");
        };
        assert_eq!(
            pcurve
                .parameter_range
                .map(cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange::endpoints),
            reversed.then_some([1.0, 0.0])
        );
    }
}

#[test]
fn standard_planar_solid_emission_preserves_native_face_sense() {
    use cadmpeg_ir::ids::BodyId;
    use cadmpeg_ir::topology::{Body, BodyKind};
    let mut ir = CadIr::empty();
    let points = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
    for (index, [x, y, z]) in points.into_iter().enumerate() {
        ir.geometry.points.push(Point::new(
            PointId::mint(format!("catia:test:point#{index}")).expect("fixture point id"),
            FinitePoint3::new(Point3::new(x, y, z)).expect("finite fixture point"),
            None,
        ));
    }
    let surface_id = SurfaceId::mint("catia:test:surface#0").expect("fixture surface id");
    ir.geometry.surfaces.push(Surface {
        id: surface_id.clone(),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .expect("fixture plane"),
        )),
        source_object: None,
    });
    ir.geometry.bodies.push(Body {
        id: BodyId::mint("catia:test:body#0").expect("fixture body id"),
        kind: BodyKind::Solid,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    });
    ir.geometry.faces.push(Face {
        id: FaceId::mint("catia:standard:face#0").expect("fixture face id"),
        shell: ShellId::mint("catia:test:shell#0").expect("fixture shell id"),
        surface: surface_id.clone(),
        sense: Sense::Reversed,
        loops: cadmpeg_ir::topology::FaceLoops::unspecified(Vec::new()),
        name: None,
        color: None,
        tolerance: None,
    });
    let supports = [1, 2, 3].map(|tag| StandardCurveSupport {
        pos: 0,
        tag,
        faces: [0, 0],
        geometry: StandardCurveGeometry::Line,
    });
    let topology = StandardTopology::new(
        &[vec![vec![(0, false), (1, false), (2, false)]]],
        vec![[0, 1], [1, 2], [2, 0]],
        points.map(point).to_vec(),
    )
    .expect("admitted fixture topology");
    crate::test_support::with_service_context(|ctx| {
        emit_standard_topology(
            ctx,
            super::super::EmitStandardTopologyInputs {
                ir: &mut ir,
                annotations: &mut AnnotationBuilder::new(),
                bindings: &[(surface_id.clone(), false, 0)],
                brep: &[],
                face_bounds: &[],
                surface_indices: &HashMap::from([(surface_id, 0)]),
                supports: &supports,
                topology: &topology,
                edge_samples: &[],
                native_edge_supports: &[None; 3],
                limit_curve_bindings: &[None; 3],
                limit_curves: &[],
                refusal: &mut crate::nurbs::LaneRefusals::new(),
                admission: &mut crate::families::FamilyEntityAdmission::new(ctx),
            },
        )
    })
    .expect("emit planar solid face");

    assert_eq!(ir.geometry.faces[0].sense, Sense::Reversed);
    assert_eq!(
        ir.geometry.faces[0].loops.role(&ir.geometry.loops[0].id),
        cadmpeg_ir::topology::LoopBoundaryRole::Outer
    );
}

#[test]
fn standard_plane_circle_pcurve_preserves_contained_carrier() {
    let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("valid PlaneSurface fixture"),
    ));
    let center = Point3::new(0.0, 0.0, 0.0);
    let radius = 2.0;
    let support = StandardCurveSupport {
        pos: 0,
        tag: 1,
        faces: [0, 1],
        geometry: super::checked_circle(center, radius),
    };
    let carrier = CurveGeometry::Solved(SolvedCurveGeometry::Circle(
        cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
            center,
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            radius,
        )
        .expect("valid CircleCurve fixture"),
    ));
    let start = Point3::new(radius, 0.0, 0.0);
    let end = Point3::new(0.0, radius, 0.0);
    let (geometry, range) = standard_pcurve_geometry(
        &surface,
        &support,
        start,
        end,
        None,
        Some(&carrier),
        &mut crate::nurbs::LaneRefusals::new(),
    )
    .expect("contained plane circle pcurve");
    let mapped = range.map(|parameter| {
        let uv = cadmpeg_ir::eval::decode::pcurve_uv(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &geometry,
            parameter,
        )
        .expect("plane circle pcurve endpoint");
        cadmpeg_ir::eval::decode::surface_point(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &surface,
            uv.u,
            uv.v,
        )
        .expect("plane circle surface endpoint")
    });
    assert!(mapped[0].distance(start) <= 1.0e-9);
    assert!(mapped[1].distance(end) <= 1.0e-9);
}

#[test]
fn standard_plane_full_circle_pcurve_preserves_closed_carrier() {
    let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("valid PlaneSurface fixture"),
    ));
    let center = Point3::new(0.0, 0.0, 0.0);
    let radius = 2.0;
    let start = Point3::new(radius, 0.0, 0.0);
    let support = StandardCurveSupport {
        pos: 0,
        tag: 1,
        faces: [0, 1],
        geometry: super::checked_circle(center, radius),
    };
    let carrier = CurveGeometry::Solved(SolvedCurveGeometry::Circle(
        cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
            center,
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            radius,
        )
        .expect("valid CircleCurve fixture"),
    ));
    let (geometry, range) = standard_pcurve_geometry(
        &surface,
        &support,
        start,
        start,
        None,
        Some(&carrier),
        &mut crate::nurbs::LaneRefusals::new(),
    )
    .expect("closed contained plane circle pcurve");
    assert_eq!(range, [0.0, std::f64::consts::TAU]);
    let PcurveGeometry::Nurbs { nurbs } = &geometry else {
        panic!("closed plane circle must use a rational arc");
    };
    assert_eq!(nurbs.degree(), 2);
    assert_eq!(nurbs.knots().len(), 12);
    assert_eq!(nurbs.control_points().len(), 9);
    assert_eq!(nurbs.weights().map(|weights| weights.len()), Some(9));
    for parameter in [range[0], range[1]] {
        let uv = cadmpeg_ir::eval::decode::pcurve_uv(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &geometry,
            parameter,
        )
        .expect("closed pcurve endpoint");
        let point = cadmpeg_ir::eval::decode::surface_point(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &surface,
            uv.u,
            uv.v,
        )
        .expect("closed surface endpoint");
        assert!(point.distance(start) <= 1.0e-9);
    }
    let midpoint_uv = cadmpeg_ir::eval::decode::pcurve_uv(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        &geometry,
        std::f64::consts::PI,
    )
    .expect("closed pcurve midpoint");
    let midpoint = cadmpeg_ir::eval::decode::surface_point(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        &surface,
        midpoint_uv.u,
        midpoint_uv.v,
    )
    .expect("closed surface midpoint");
    assert!(midpoint.distance(Point3::new(-radius, 0.0, 0.0)) <= 1.0e-9);
}

mod curve_bindings;
mod cylindrical_arcs;

#[test]
fn owner_carrier_helper_preserves_session_depth_refusal() {
    let surface = unit_square_surface();
    let tail = owner_tail(
        [0.25, 0.25],
        [0.75, 0.75],
        [[0.2, 0.8], [0.2, 0.8], [-0.1, 0.1]],
    );
    crate::test_support::with_depth_limit(0, |ctx| {
        assert_eq!(owner_matches_a5_carrier(ctx, &tail, &surface), Ok(true));
        let original = ctx
            .enter_nested_limit("owner test outer frame")
            .expect_err("outer frame refuses");
        let limit = owner_matches_a5_carrier(ctx, &tail, &surface)
            .expect_err("first evaluator frame refuses");
        assert_eq!(limit, original);
        assert_eq!(
            limit.dimension,
            cadmpeg_core::decode::ResourceDimension::RecursionDepth
        );
        assert_eq!((limit.limit, limit.used, limit.additional), (0, 0, 1));
        assert_eq!(ctx.resource_refusal(), Some(limit));
        assert_eq!(owner_matches_a5_carrier(ctx, &tail, &surface), Err(limit));
    });
}

#[test]
fn freeform_e5_carrier_ids_resolve_a_record_to_its_wrapped_surface() {
    let mut stream = e5_torus_stream();
    let mut wrapper = vec![0x85, 0xaa, 0x81, 0x82, 0x83, 0x84];
    wrapper.extend_from_slice(&[0; 28]);
    append_e5_record(&mut stream, 0xf1, 8, &wrapper);
    append_e5_record(&mut stream, 0x00, 7, &[0x82, 0x88, 0x89, 1, 0]);
    assert_eq!(standard_freeform_e5_carrier_ids(&stream).get(&7), Some(&42));
}

fn e5_unit_nurbs_payload() -> Vec<u8> {
    let mut payload = vec![0x80];
    for _ in 0..2 {
        payload.extend_from_slice(&1_u32.to_le_bytes());
        payload.extend_from_slice(&[0; 8]);
        payload.extend_from_slice(&2_u32.to_le_bytes());
        payload.extend_from_slice(&[0; 4]);
        payload.extend_from_slice(&0.0_f64.to_le_bytes());
        payload.extend_from_slice(&1.0_f64.to_le_bytes());
        payload.extend_from_slice(&2_u32.to_le_bytes());
        payload.extend_from_slice(&2_u32.to_le_bytes());
    }
    payload.extend_from_slice(&0_u16.to_le_bytes());
    for point in [
        [0.0_f64, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [1.0, 0.0, 0.0],
        [1.0, 1.0, 0.0],
    ] {
        for value in point {
            payload.extend_from_slice(&value.to_le_bytes());
        }
    }
    for arc in [1_u16; 4] {
        payload.extend_from_slice(&arc.to_le_bytes());
    }
    for value in [0.0_f64, 1.0, 0.0, 1.0, 1.0, 0.0, 1.0, 0.0] {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    payload.extend_from_slice(&[0; 76]);
    payload
}

#[test]
fn freeform_e5_carrier_ids_resolve_a_face_to_its_direct_nurbs_surface() {
    for tail in [&[][..], &[0], &[1]] {
        let mut stream = Vec::new();
        append_e5_record(&mut stream, 0xe7, 42, &e5_unit_nurbs_payload());
        let mut face = vec![0x82, 0xaa, 0x89, 1, 0];
        face.extend_from_slice(tail);
        append_e5_record(&mut stream, 0x00, 7, &face);
        assert_eq!(standard_freeform_e5_carrier_ids(&stream).get(&7), Some(&42));
    }
}

#[test]
fn standard_freeform_face_uses_exact_e5_direct_nurbs_identity() {
    const FIRST_AXIS_WORD: usize = 9;
    let records = [freeform_face(7)];
    for (axis_word, assumed) in [(0, false), (1, true)] {
        let mut payload = e5_unit_nurbs_payload();
        payload[FIRST_AXIS_WORD] = axis_word;
        let mut stream = Vec::new();
        append_e5_record(&mut stream, 0xe7, 42, &payload);
        append_e5_record(&mut stream, 0x00, 7, &[0x82, 0xaa, 0x89, 1, 0]);
        let associated = associate_standard_freeform_e5_surfaces(
            &records,
            &stream,
            &|at| at,
            &mut crate::nurbs::LaneRefusals::new(),
        )
        .expect("associate standard freeform E5 surfaces");
        let Some((geometry, assumed_form)) = associated.get(&7) else {
            panic!("the face names one E5 carrier");
        };
        assert!(matches!(
            geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_))
        ));
        assert_eq!(*assumed_form, assumed);
    }
}

#[test]
fn invariant_face_carrier_binding_selects_a_sole_candidate() {
    let domains = vec![vec![(0, vec![7])]];
    assert_eq!(
        crate::test_support::with_service_context(|ctx| {
            invariant_face_carrier_bindings(ctx, &domains, 1, &WorkBudget::new(1_000))
        })
        .expect("compute the invariant face carrier bindings"),
        Some(vec![Some(7)])
    );
}

#[test]
fn face_boundary_witnesses_are_empty_without_faces() {
    let mut ir = CadIr::empty();
    ir.geometry.points.push(Point::new(
        PointId::mint("catia:test:point#a5-witness").expect("identity grammar"),
        FinitePoint3::new(Point3::new(1.0, 0.0, 0.0)).expect("finite point"),
        None,
    ));
    assert!(crate::test_support::with_service_context(|ctx| {
        standard_face_boundary_witnesses(ctx, &ir)
    })
    .expect("compute the standard face boundary witnesses")
    .is_empty());
}

#[test]
fn a5_owner_binding_binds_no_surface_without_face_bounds() {
    let mut bytes = crate::test_support::test_a5a8::a5_surface_stream();
    bytes.extend(crate::test_support::test_b2::b2_all_compact_owner_packet_stream());
    let records = crate::wire::records::consolidated_records(&bytes);
    let carriers = crate::families::a5a8::records::a5_surfaces_from_records(
        &bytes,
        &records,
        &mut crate::nurbs::LaneRefusals::new(),
    )
    .expect("decode the A5 surfaces");
    assert!(!carriers.is_empty());
    assert!(
        !crate::families::b2::records::b2_owner_packets_from_records(&bytes, &records)
            .collect::<Vec<_>>()
            .is_empty()
    );
    let mut ir = CadIr::empty();
    let surface_id = SurfaceId::mint("catia:standard:surface#a5-limit").expect("identity grammar");
    ir.geometry.surfaces.push(Surface {
        id: surface_id.clone(),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
        source_object: None,
    });
    ir.geometry.faces.push(Face {
        id: FaceId::mint("catia:standard:face#0").expect("identity grammar"),
        shell: ShellId::mint("catia:standard:shell#0").expect("identity grammar"),
        surface: surface_id,
        sense: Sense::Forward,
        loops: cadmpeg_ir::topology::FaceLoops::unspecified(Vec::new()),
        name: None,
        color: None,
        tolerance: None,
    });
    let source = StandardConsolidatedSource {
        data: &bytes,
        records: &records,
    };
    assert_eq!(
        crate::test_support::with_service_context(|ctx| {
            bind_standard_a5_owner_surfaces(
                ctx,
                &mut ir,
                &mut AnnotationBuilder::new(),
                source,
                &[],
                &cadmpeg_core::decode::WorkBudget::new(100),
                &carriers,
            )
        })
        .expect("bind standard A5 owner surfaces"),
        0
    );
}

#[test]
fn standard_loop_id_uses_the_catia_standard_namespace() {
    use cadmpeg_ir::ids::LoopId;
    let admitted =
        standard_id("loop", format_args!("0:0"), LoopId::mint).expect("valid loop identity");
    assert_eq!(admitted.as_str(), "catia:standard:loop#0:0");
}
