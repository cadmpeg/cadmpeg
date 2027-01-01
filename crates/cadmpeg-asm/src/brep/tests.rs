// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::default_trait_access)]
//! Unit tests for B-rep topology decode, geometry recognition, and
//! procedural carrier classification.
use cadmpeg_test_support::edit;

use super::dense::{
    IdCache, ReachableBits, RecordTableView, R_CURVE, R_EDGE, R_EMITTED_ATTR, R_EMITTED_BODY,
    R_EMITTED_ENTITY, R_EMITTED_SHELL, R_LOOP, R_POINT, R_SURFACE,
};
use super::emit::{emit_attributes_dense, emit_container_rows, emit_edges, CurveSenseRefs};
use super::geometry::{
    analytic_procedural_surface, classify_body_kinds, coedge_pcurve_interval,
    collapsed_edges_dense, point_vector, rational_four_arc_circle, straight_parameter_scale,
};
use super::records;
use super::{decode_with_purpose, id, AsmBrep, DecodePurpose, Reachable};
use crate::fast_hash::FastSet;
use crate::ids::IdFormat;
use crate::nurbs;
use crate::sab::{Record, Token};
use cadmpeg_ir::attributes::SourceAttribute;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::{EdgeId, FaceId, LoopId, RegionId, ShellId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::{Loop, Shell};
use cadmpeg_ir::Exactness;
use std::collections::HashMap;

const FORMAT: IdFormat = crate::asm_format!("f3d");
const NO_RECORDS: &[Record] = &[];

fn exact_circle_directrix() -> cadmpeg_ir::geometry::nurbs::NurbsCurve {
    let center = Point3::new(2.0, 3.0, 4.0);
    let point = |x, y| Point3::new(center.x + x, center.y + y, center.z);
    cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 4.0, 4.0, 4.0],
        vec![
            point(5.0, 0.0),
            point(5.0, 5.0),
            point(0.0, 5.0),
            point(-5.0, 5.0),
            point(-5.0, 0.0),
            point(-5.0, -5.0),
            point(0.0, -5.0),
            point(5.0, -5.0),
            point(5.0, 0.0),
        ],
        Some(vec![
            1.0,
            std::f64::consts::FRAC_1_SQRT_2,
            1.0,
            std::f64::consts::FRAC_1_SQRT_2,
            1.0,
            std::f64::consts::FRAC_1_SQRT_2,
            1.0,
            std::f64::consts::FRAC_1_SQRT_2,
            1.0,
        ]),
        false,
    )
    .unwrap()
}

#[test]
fn exact_circle_extrusion_reduces_to_cylinder_only_along_normal() {
    let definition =
        |direction| nurbs::proc_surface::DecodedProceduralSurfaceDefinition::Extrusion {
            directrix: exact_circle_directrix(),
            parameter_interval: [0.0, 4.0],
            direction,
            native_position: Point3::new(0.0, 0.0, 0.0),
            revision_form: None,
        };
    let Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder_surface))) =
        analytic_procedural_surface(&definition(Vector3::new(0.0, 0.0, -8.0)))
    else {
        panic!("exact circle extrusion did not reduce")
    };
    let origin = cylinder_surface.origin();
    let axis = cylinder_surface.frame().axis().as_raw();
    let ref_direction = cylinder_surface.frame().reference().as_raw();
    let radius = cylinder_surface.radius().get();
    assert!(point_vector(Point3::new(2.0, 3.0, 4.0), origin.get()).norm() < 1.0e-12);
    assert_eq!(*axis, Vector3::new(0.0, 0.0, -1.0));
    assert!((ref_direction.x - 1.0).abs() < 1.0e-12);
    assert!(ref_direction.y.abs() < 1.0e-12);
    assert!(ref_direction.z.abs() < 1.0e-12);
    assert!((radius - 5.0).abs() < 1.0e-12);
    assert!(analytic_procedural_surface(&definition(Vector3::new(1.0, 0.0, 8.0))).is_none());
    let mut approximate = exact_circle_directrix();
    approximate
        .try_map_control_points(|index, point| {
            let mut point = point.get();
            if index == 3 {
                point.x += 1.0e-5;
            }
            cadmpeg_ir::scalar::FinitePoint3::new(point).ok_or_else(|| {
                cadmpeg_ir::geometry::nurbs::NurbsError::Structure(
                    "control_points contains a non-finite point".into(),
                )
            })
        })
        .unwrap();
    assert!(rational_four_arc_circle(&approximate).is_none());
}

fn degree_elevated_circle() -> cadmpeg_ir::geometry::nurbs::NurbsCurve {
    let quadratic = exact_circle_directrix();
    let weights = quadratic.weights().unwrap();
    let homogeneous = |index: usize| {
        let point = quadratic.control_points()[index];
        let weight = weights[index].get() * 7.0;
        [point.x * weight, point.y * weight, point.z * weight, weight]
    };
    let combine = |first: [f64; 4], first_scale: f64, second: [f64; 4], second_scale: f64| {
        std::array::from_fn(|coordinate| {
            first_scale * first[coordinate] + second_scale * second[coordinate]
        })
    };
    let mut elevated = Vec::new();
    for span in 0..4 {
        let [first, middle, last] = [
            homogeneous(span * 2),
            homogeneous(span * 2 + 1),
            homogeneous(span * 2 + 2),
        ];
        let span = [
            first,
            combine(first, 1.0 / 3.0, middle, 2.0 / 3.0),
            combine(middle, 2.0 / 3.0, last, 1.0 / 3.0),
            last,
        ];
        elevated.extend_from_slice(if elevated.is_empty() {
            &span
        } else {
            &span[1..]
        });
    }
    let (control_points, weights): (Vec<_>, Vec<_>) = elevated
        .into_iter()
        .map(|point| {
            (
                Point3::new(
                    point[0] / point[3],
                    point[1] / point[3],
                    point[2] / point[3],
                ),
                point[3],
            )
        })
        .unzip();
    cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
        3,
        vec![
            0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 3.0, 3.0, 3.0, 4.0, 4.0, 4.0, 4.0,
        ],
        control_points,
        Some(weights),
        false,
    )
    .unwrap()
}

#[test]
fn exact_circle_recognition_is_projective_and_degree_invariant() {
    let mut scaled = exact_circle_directrix();
    let scaled_weights = scaled.weights().map(|weights| {
        weights
            .into_iter()
            .map(|weight| weight.get() * 7.0)
            .collect()
    });
    {
        let replacement = cadmpeg_ir::geometry::nurbs::NurbsPoles3::from_lanes(
            scaled.pole_rows().raw_points(),
            scaled_weights,
        )
        .expect("scaled weights are finite and non-zero");
        edit::replace(&mut scaled, |previous| {
            cadmpeg_ir::geometry::nurbs::NurbsCurve::new(
                previous.degree(),
                previous.knots().to_vec(),
                replacement,
                previous.periodic(),
            )
        })
    }
    .unwrap();
    assert!(rational_four_arc_circle(&scaled).is_some());

    let mut elevated = degree_elevated_circle();
    assert!(rational_four_arc_circle(&elevated).is_some());
    assert!(matches!(
        analytic_procedural_surface(
            &nurbs::proc_surface::DecodedProceduralSurfaceDefinition::Extrusion {
                directrix: elevated.clone(),
                parameter_interval: [0.0, 4.0],
                direction: Vector3::new(0.0, 0.0, 3.0),
                native_position: Point3::new(0.0, 0.0, 0.0),
                revision_form: None,
            }
        ),
        Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(_)))
    ));
    elevated
        .try_map_control_points(|index, point| {
            let mut point = point.get();
            if index == 5 {
                point.x += 1.0e-5;
            }
            cadmpeg_ir::scalar::FinitePoint3::new(point).ok_or_else(|| {
                cadmpeg_ir::geometry::nurbs::NurbsError::Structure(
                    "control_points contains a non-finite point".into(),
                )
            })
        })
        .unwrap();
    assert!(rational_four_arc_circle(&elevated).is_none());
}

fn plane(origin: Point3, normal: Vector3, u_axis: Vector3) -> SurfaceGeometry {
    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(origin, normal, u_axis).unwrap(),
    ))
}

fn cylinder(origin: Point3, axis: Vector3, radius: f64) -> SurfaceGeometry {
    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
        cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
            origin,
            axis,
            Vector3::new(1.0, 0.0, 0.0),
            radius,
        )
        .unwrap(),
    ))
}

fn linear_spine(points: Vec<Point3>) -> cadmpeg_ir::geometry::nurbs::NurbsCurve {
    cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        points,
        None,
        false,
    )
    .unwrap()
}

#[test]
fn constant_circular_plane_plane_blend_reduces_to_tangent_cylinder() {
    let mut definition = nurbs::proc_surface::DecodedProceduralSurfaceDefinition::Blend {
        supports: Box::new([
            Some(plane(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
            )),
            Some(plane(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
            )),
        ]),
        spine: Some(linear_spine(vec![
            Point3::new(2.0, 2.0, -4.0),
            Point3::new(2.0, 2.0, 0.0),
            Point3::new(2.0, 2.0, 7.0),
        ])),
        radius_offsets: [-2.0, -2.0],
        cross_section: cadmpeg_ir::geometry::blends::BlendCrossSection::Circular,
        native: None,
    };
    assert!(
        matches!(analytic_procedural_surface(&definition), Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder_surface)))
                if {
                    let origin = cylinder_surface.origin();
        let axis = cylinder_surface.frame().axis().as_raw();
        let radius = cylinder_surface.radius().get();
                    origin.get() == Point3::new(2.0, 2.0, -4.0)
                        && *axis == Vector3::new(0.0, 0.0, 1.0)
                        && radius == 2.0
                })
    );

    let nurbs::proc_surface::DecodedProceduralSurfaceDefinition::Blend {
        spine: Some(spine), ..
    } = &mut definition
    else {
        panic!("unexpected branch")
    };
    spine
        .try_map_control_points(|index, point| {
            let mut point = point.get();
            if index == 1 {
                point.x = 2.1;
            }
            cadmpeg_ir::scalar::FinitePoint3::new(point).ok_or_else(|| {
                cadmpeg_ir::geometry::nurbs::NurbsError::Structure(
                    "control_points contains a non-finite point".into(),
                )
            })
        })
        .unwrap();
    assert!(analytic_procedural_surface(&definition).is_none());
}

#[test]
fn constant_circular_plane_cylinder_blend_reduces_to_tangent_torus() {
    let mut circle = exact_circle_directrix();
    circle
        .try_map_control_points(|_, point| {
            let mut point = point.get();
            point.x -= 2.0;
            point.y -= 3.0;
            point.z -= 3.0;
            cadmpeg_ir::scalar::FinitePoint3::new(point).ok_or_else(|| {
                cadmpeg_ir::geometry::nurbs::NurbsError::Structure(
                    "control_points contains a non-finite point".into(),
                )
            })
        })
        .unwrap();
    let mut definition = nurbs::proc_surface::DecodedProceduralSurfaceDefinition::Blend {
        supports: Box::new([
            Some(plane(
                Point3::new(0.0, 0.0, -1.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )),
            Some(cylinder(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                3.0,
            )),
        ]),
        spine: Some(circle),
        radius_offsets: [-2.0, -2.0],
        cross_section: cadmpeg_ir::geometry::blends::BlendCrossSection::Circular,
        native: None,
    };
    assert!(
        matches!(analytic_procedural_surface(&definition), Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(torus_surface)))
                if {
                    let center = torus_surface.center();
        let axis = torus_surface.frame().axis().as_raw();
        let ref_direction = torus_surface.frame().reference().as_raw();
        let major_radius = torus_surface.major_radius().get();
        let minor_radius = torus_surface.minor_radius().get();
                    *center == Point3::new(0.0, 0.0, 1.0)
                        && *axis == Vector3::new(0.0, 0.0, 1.0)
                        && *ref_direction == Vector3::new(1.0, 0.0, 0.0)
                        && major_radius == 5.0
                        && minor_radius == -2.0
                })
    );

    let nurbs::proc_surface::DecodedProceduralSurfaceDefinition::Blend { supports, .. } =
        &mut definition
    else {
        panic!("unexpected branch")
    };
    supports[0] = Some(plane(
        Point3::new(0.0, 0.0, -1.0),
        Vector3::new(
            0.0,
            std::f64::consts::FRAC_1_SQRT_2,
            std::f64::consts::FRAC_1_SQRT_2,
        ),
        Vector3::new(1.0, 0.0, 0.0),
    ));
    assert!(analytic_procedural_surface(&definition).is_none());
}

#[test]
fn saved_top_level_edge_projects_as_a_wire_body() {
    let record = |index, name: &str, tokens: Vec<Token>| Record {
        index,
        name: name.into(),

        tokens: tokens.into(),
        offset: 0,
        len: 0,
    };
    let records = vec![
        record(0, "asmheader", Vec::new()),
        record(
            1,
            "edge",
            vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Ref(-1),
                Token::Ref(2),
                Token::Double(0.0),
                Token::Ref(3),
                Token::Double(1.0),
                Token::Ref(-1),
                Token::Ref(6),
                Token::False,
            ],
        ),
        record(
            2,
            "vertex",
            vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Ref(-1),
                Token::Ref(1),
                Token::Long(0),
                Token::Ref(4),
            ],
        ),
        record(
            3,
            "vertex",
            vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Ref(-1),
                Token::Ref(1),
                Token::Long(1),
                Token::Ref(5),
            ],
        ),
        record(
            4,
            "point",
            vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Ref(-1),
                Token::Position([0.0, 0.0, 0.0]),
            ],
        ),
        record(
            5,
            "point",
            vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Ref(-1),
                Token::Position([1.0, 0.0, 0.0]),
            ],
        ),
        record(
            6,
            "straight-curve",
            vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Ref(-1),
                Token::Position([0.0, 0.0, 0.0]),
                Token::Vector3([1.0, 0.0, 0.0]),
            ],
        ),
    ];
    let mut bytes = Vec::from(&b"ASM BinaryFile4"[..]);
    bytes.extend_from_slice(&22500u32.to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&2u32.to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());

    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &bytes,
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .expect("fixture is within the service input limit");
    let brep = decode_with_purpose(
        &ctx,
        &records,
        &bytes,
        "BREP.saved-edge.smbh",
        FORMAT,
        DecodePurpose::Model,
    )
    .expect("valid BREP tolerances");

    assert_eq!(brep.bodies.len(), 1);
    assert!(super::emit::is_saved_free_edge_body(&brep.bodies[0].id));
    assert_eq!(brep.bodies[0].kind, cadmpeg_ir::topology::BodyKind::Wire);
    assert_eq!(brep.regions.len(), 1);
    assert_eq!(brep.shells.len(), 1);
    assert_eq!(
        brep.shells[0].wire_edges().cloned().collect::<Vec<_>>(),
        vec![EdgeId::mint(id(FORMAT, 1).as_str()).expect("identity grammar")]
    );
    assert_eq!(brep.edges.len(), 1);
    assert_eq!(brep.vertices.len(), 2);
    assert_eq!(brep.points.len(), 2);
    assert_eq!(brep.curves.len(), 1);
}

pub(in crate::brep) const CONE_WITH_POINT_APEX_SAT: &[u8] = b"23200 0 1 0 \n\
14 cadmpeg-tests 4 ACIS 0 \n\
1 1e-06 1e-10 \n\
body $-1 -1 $-1 $1 $-1 $-1 #\n\
lump $-1 -1 $-1 $-1 $2 $0 #\n\
shell $-1 -1 $-1 $-1 $-1 $3 $-1 $1 #\n\
face $-1 -1 $-1 $4 $5 $2 $-1 $7 forward single #\n\
face $-1 -1 $-1 $-1 $6 $2 $-1 $8 forward single #\n\
loop $-1 -1 $-1 $9 $10 $3 #\n\
loop $-1 -1 $-1 $-1 $11 $4 #\n\
cone-surface $-1 -1 $-1 0 0 0 0 0 1 5 0 0 1 I I -0.4472135954999579 0.8944271909999159 5 forward I I I I #\n\
plane-surface $-1 -1 $-1 0 0 0 0 0 -1 1 0 0 forward_v I I I I #\n\
loop $-1 -1 $-1 $-1 $12 $3 #\n\
coedge $-1 -1 $-1 $10 $10 $11 $13 forward $5 0 $-1 #\n\
coedge $-1 -1 $-1 $11 $11 $10 $13 reversed $6 0 $-1 #\n\
coedge $-1 -1 $-1 $12 $12 $-1 $14 forward $9 0 $-1 #\n\
edge $-1 -1 $-1 $15 0 $15 6.283185307179586 $10 $17 forward @7 unknown #\n\
edge $-1 -1 $-1 $16 1 $16 0 $12 $-1 forward @7 unknown #\n\
vertex $-1 -1 $-1 $13 0 $18 #\n\
vertex $-1 -1 $-1 $14 0 $19 #\n\
ellipse-curve $-1 -1 $-1 0 0 0 0 0 1 5 0 0 1 I I #\n\
point $-1 -1 $-1 5 0 0 #\n\
point $-1 -1 $-1 0 0 10 #\n\
End-of-ASM-data \n";

/// Two forward faces on tori of opposite minor-radius sign. `asm.md` states
/// that a negative minor radius points the native normal toward the tube
/// center, and the neutral normal `Su × Sv` points away from it for either
/// sign, so only the negative-minor face reverses in the normalized B-rep.
#[test]
fn negative_minor_torus_reverses_the_normalized_face_sense() {
    let source: &[u8] = b"23200 0 1 0 \n\
14 cadmpeg-tests 4 ACIS 0 \n\
1 1e-06 1e-10 \n\
body $-1 -1 $-1 $1 $-1 $-1 #\n\
lump $-1 -1 $-1 $-1 $2 $0 #\n\
shell $-1 -1 $-1 $-1 $-1 $3 $-1 $1 #\n\
face $-1 -1 $-1 $4 $-1 $2 $-1 $5 forward single #\n\
face $-1 -1 $-1 $-1 $-1 $2 $-1 $6 forward single #\n\
torus-surface $-1 -1 $-1 0 0 0 0 0 1 6 -2 1 0 0 forward_v I I I I #\n\
torus-surface $-1 -1 $-1 0 0 0 0 0 1 6 2 1 0 0 forward_v I I I I #\n\
End-of-ASM-data \n";
    crate::test_support::with_service_context(source, |ctx| {
        let parsed = crate::sat::parse(ctx, source).expect("synthetic SAT stream");
        let header = parsed.header.as_kernel_header();
        let brep = super::decode_with_header(
            ctx,
            &parsed.records,
            source,
            Some(&header),
            "stream",
            FORMAT,
            DecodePurpose::Model,
        )
        .expect("synthetic torus faces decode");

        let senses = brep.faces.iter().map(|face| face.sense).collect::<Vec<_>>();
        assert_eq!(
            senses,
            [
                cadmpeg_ir::topology::Sense::Reversed,
                cadmpeg_ir::topology::Sense::Forward
            ]
        );
        let flipped = brep
            .face_sidedness
            .iter()
            .map(|sidedness| sidedness.carrier_flipped)
            .collect::<Vec<_>>();
        assert_eq!(flipped, [true, false]);
    })
    .expect("fixture is within the service input limit");
}

#[test]
fn an_inner_sheet_torus_face_reverses_for_a_positive_minor_radius() {
    let source: &[u8] = b"23200 0 1 0 \n\
14 cadmpeg-tests 4 ACIS 0 \n\
1 1e-06 1e-10 \n\
body $-1 -1 $-1 $1 $-1 $-1 #\n\
lump $-1 -1 $-1 $-1 $2 $0 #\n\
shell $-1 -1 $-1 $-1 $-1 $3 $-1 $1 #\n\
face $-1 -1 $-1 $4 $-1 $2 $-1 $9 forward single #\n\
face $-1 -1 $-1 $5 $-1 $2 $-1 $10 forward single #\n\
face $-1 -1 $-1 $6 $-1 $2 $-1 $11 forward single #\n\
face $-1 -1 $-1 $7 $-1 $2 $-1 $12 forward single #\n\
face $-1 -1 $-1 $8 $-1 $2 $-1 $13 forward single #\n\
face $-1 -1 $-1 $-1 $-1 $2 $-1 $14 forward single #\n\
torus-surface $-1 -1 $-1 0 0 0 0 0 1 -1 -3 1 0 0 forward_v I I I I #\n\
torus-surface $-1 -1 $-1 0 0 0 0 0 1 -1 3 1 0 0 forward_v I I I I #\n\
torus-surface $-1 -1 $-1 0 0 0 0 0 1 1 -3 1 0 0 forward_v I I I I #\n\
torus-surface $-1 -1 $-1 0 0 0 0 0 1 1 3 1 0 0 forward_v I I I I #\n\
torus-surface $-1 -1 $-1 0 0 0 0 0 1 -6 -2 1 0 0 forward_v I I I I #\n\
torus-surface $-1 -1 $-1 0 0 0 0 0 1 -6 2 1 0 0 forward_v I I I I #\n\
End-of-ASM-data \n";
    crate::test_support::with_service_context(source, |ctx| {
        let parsed = crate::sat::parse(ctx, source).expect("synthetic SAT stream");
        let header = parsed.header.as_kernel_header();
        let brep = super::decode_with_header(
            ctx,
            &parsed.records,
            source,
            Some(&header),
            "stream",
            FORMAT,
            DecodePurpose::Model,
        )
        .expect("synthetic torus faces decode");

        let senses = brep.faces.iter().map(|face| face.sense).collect::<Vec<_>>();
        assert_eq!(
            senses,
            [
                cadmpeg_ir::topology::Sense::Forward,
                cadmpeg_ir::topology::Sense::Reversed,
                cadmpeg_ir::topology::Sense::Reversed,
                cadmpeg_ir::topology::Sense::Forward,
                cadmpeg_ir::topology::Sense::Reversed,
                cadmpeg_ir::topology::Sense::Forward
            ]
        );
        let flipped = brep
            .face_sidedness
            .iter()
            .map(|sidedness| sidedness.carrier_flipped)
            .collect::<Vec<_>>();
        assert_eq!(flipped, [false, true, true, false, true, false]);
    })
    .expect("fixture is within the service input limit");
}

fn edge_by_record(brep: &AsmBrep, index: i64) -> &cadmpeg_ir::topology::Edge {
    let edge = EdgeId::mint(id(FORMAT, index).as_str()).expect("identity grammar");
    brep.edges
        .iter()
        .find(|candidate| candidate.id == edge)
        .expect("edge record decodes")
}

#[test]
fn null_curve_apex_edge_is_a_point_edge_of_a_solid() {
    let source = CONE_WITH_POINT_APEX_SAT;
    crate::test_support::with_service_context(source, |ctx| {
        let parsed = crate::sat::parse(ctx, source).expect("synthetic SAT stream");
        let header = parsed.header.as_kernel_header();
        let brep = super::decode_with_header(
            ctx,
            &parsed.records,
            source,
            Some(&header),
            "stream",
            FORMAT,
            DecodePurpose::Model,
        )
        .expect("synthetic cone solid decodes");

        assert_eq!(brep.bodies.len(), 1);
        assert_eq!(brep.bodies[0].kind, cadmpeg_ir::topology::BodyKind::Solid);
        let apex = edge_by_record(&brep, 14);
        assert_eq!(
            apex.ends.as_ref().unwrap().start,
            apex.ends.as_ref().unwrap().end
        );
        assert_eq!(apex.param_range(), None);
        let carrier = apex.curve().expect("apex edge carrier");
        let curve = brep
            .curves
            .iter()
            .find(|curve| &curve.id == carrier)
            .expect("apex carrier curve");
        let point = match curve.geometry {
            cadmpeg_ir::geometry::CurveGeometry::Solved(
                cadmpeg_ir::geometry::SolvedCurveGeometry::Degenerate(point),
            ) => Some(point.point().get()),
            _ => None,
        }
        .expect("apex carrier is a point");
        assert!(
            point.distance(Point3::new(0.0, 0.0, 10.0)) < 1.0e-12,
            "{point:?}"
        );
        let rim = edge_by_record(&brep, 13).curve().expect("rim curve");
        assert_eq!(brep.curves.len(), 2);
        assert_eq!(
            origin(&brep, carrier.as_str()),
            (false, Exactness::Derived, false)
        );
        assert_eq!(
            origin(&brep, rim.as_str()),
            (true, Exactness::ByteExact, false)
        );
    })
    .expect("fixture is within the service input limit");
}

/// Whether the annotations of `brep` give the record `id` a provenance, its
/// exactness, and whether they mark its geometry derived.
fn origin(brep: &AsmBrep, id: &str) -> (bool, Exactness, bool) {
    let mut annotations = cadmpeg_ir::annotations::AnnotationBuilder::new();
    super::annotations::annotate(&mut annotations, &brep.annotation_records, |stream| {
        cadmpeg_ir::StreamName::try_from(stream.to_owned()).expect("stream name")
    })
    .expect("the annotations are admitted");
    let annotations = annotations.build();
    let note = annotations.exactness().get(id);
    (
        annotations.provenance.contains_key(id),
        note.map_or(
            Exactness::ByteExact,
            cadmpeg_ir::annotations::ExactnessNote::entity,
        ),
        note.is_some_and(|note| note.fields().contains_key("geometry")),
    )
}

/// `cadir-v11.md` §3.2: a record that the source does not store has no
/// provenance and is derived as a whole. A stored record keeps its provenance,
/// also when the decoder computes its geometry.
#[test]
fn the_reversed_copy_of_a_computed_curve_has_no_source_record() {
    const CURVE: &str = "f3d:brep:entity#17";
    const REVERSED: &str = "f3d:brep:entity#17:reversed";

    let source = String::from_utf8(CONE_WITH_POINT_APEX_SAT.to_vec())
        .expect("ASCII fixture")
        .replace("$15 0 $15 6.283185307179586", "$15 0 $15 1")
        .replace(
            "$16 1 $16 0 $12 $-1 forward",
            "$16 -1 $16 0 $12 $17 reversed",
        );
    let source = source.as_bytes();
    crate::test_support::with_service_context(source, |ctx| {
        let parsed = crate::sat::parse(ctx, source).expect("synthetic SAT stream");
        let header = parsed.header.as_kernel_header();
        let decoded = |records: &[Record]| {
            let brep = super::decode_with_header(
                ctx,
                records,
                source,
                Some(&header),
                "stream",
                FORMAT,
                DecodePurpose::Model,
            )
            .expect("synthetic cone decodes");
            let curves: Vec<_> = brep.curves.iter().map(|curve| curve.id.as_str()).collect();
            assert_eq!(curves, [REVERSED, CURVE]);
            brep
        };

        let stored = decoded(&parsed.records);
        assert_eq!(origin(&stored, CURVE), (true, Exactness::ByteExact, false));

        let mut records = parsed.records.clone();
        records[17] = crate::test_support::cacheless_par_int_cur_record(17);
        let computed = decoded(&records);
        assert_eq!(origin(&computed, CURVE), (true, Exactness::ByteExact, true));
        assert_eq!(
            origin(&computed, REVERSED),
            (false, Exactness::Derived, false)
        );
    })
    .expect("fixture is within the service input limit");
}

#[test]
fn null_curve_edge_between_distinct_vertices_stays_curveless() {
    let source = String::from_utf8(CONE_WITH_POINT_APEX_SAT.to_vec())
        .expect("ASCII fixture")
        .replace("edge $-1 -1 $-1 $16 1 $16 0", "edge $-1 -1 $-1 $16 1 $15 0");
    let source = source.as_bytes();
    crate::test_support::with_service_context(source, |ctx| {
        let parsed = crate::sat::parse(ctx, source).expect("synthetic SAT stream");
        let header = parsed.header.as_kernel_header();
        let brep = super::decode_with_header(
            ctx,
            &parsed.records,
            source,
            Some(&header),
            "stream",
            FORMAT,
            DecodePurpose::Model,
        )
        .expect("synthetic cone solid decodes");

        assert_eq!(edge_by_record(&brep, 14).curve(), None);
        assert_eq!(brep.curves.len(), 1);
        assert_eq!(brep.bodies[0].kind, cadmpeg_ir::topology::BodyKind::Sheet);
    })
    .expect("fixture is within the service input limit");
}

fn emit_attributes(
    brep: &mut AsmBrep,
    records: &[Record],
    emitted: &[(usize, u32)],
) -> FastSet<i64> {
    let view = RecordTableView::new(None, records).expect("record table");
    let mut reach = ReachableBits::new(&view, false);
    for &(pos, kind) in emitted {
        reach.insert(pos, kind);
    }
    emit_attributes_dense(
        brep,
        records,
        &view,
        &crate::fast_hash::FastMap::default(),
        &mut reach,
        &mut IdCache::new(FORMAT, &view),
        FORMAT,
    )
    .expect("finite attribute values");
    (0..records.len())
        .filter(|&pos| reach.has(pos, R_EMITTED_ATTR))
        .map(|pos| view.indices[pos])
        .collect()
}

#[test]
fn nested_attributes_inherit_their_topology_owner() {
    use cadmpeg_ir::attributes::AttributeTarget;

    let current_attribute = |index, owner| Record {
        index,
        name: "ATTRIB_CUSTOM-attrib".into(),

        tokens: vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            Token::Ref(-1),
            Token::Ref(owner),
        ]
        .into(),
        offset: 0,
        len: 0,
    };
    let legacy_attribute = |index, owner| Record {
        index,
        name: "ATTRIB_CUSTOM-attrib".into(),

        tokens: vec![
            Token::Ref(-1),
            Token::Ref(-1),
            Token::Ref(-1),
            Token::Ref(owner),
        ]
        .into(),
        offset: 0,
        len: 0,
    };
    let edge = Record {
        index: 3,
        name: "edge".into(),
        tokens: vec![Token::Ref(-1)].into(),
        offset: 0,
        len: 0,
    };
    let records = [
        edge,
        current_attribute(7, 3),
        legacy_attribute(8, 7),
        current_attribute(9, 10),
        legacy_attribute(10, 9),
    ];
    let mut brep = AsmBrep::default();

    assert_eq!(
        emit_attributes(&mut brep, &records, &[(0, R_EDGE)]),
        FastSet::from_iter([7, 8])
    );
    let expected = AttributeTarget::Edge(EdgeId::from(id(FORMAT, 3)));
    assert_eq!(
        brep.attributes
            .iter()
            .map(|attribute| (attribute.id.as_str(), &attribute.target.entity))
            .collect::<Vec<_>>(),
        [
            ("f3d:brep:attribute#7", &expected),
            ("f3d:brep:attribute#8", &expected)
        ]
    );
}

#[test]
fn standard_attribute_chain_uses_forward_links_and_first_exact_color() {
    use super::attributes::{
        attribute_chain_color_carrier, collect_attributes, DirectColorCarrier,
    };
    use cadmpeg_ir::attributes::AttributeTarget;

    let record = |index, name: &str, next, payload: Vec<Token>| {
        let mut tokens = vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(next),
            Token::Ref(-1),
            Token::Ref(0),
        ];
        tokens.extend(payload);
        Record {
            index,
            name: name.into(),

            tokens: tokens.into(),
            offset: 0,
            len: 0,
        }
    };
    let entity = Record {
        index: 0,
        name: "face".into(),

        tokens: vec![Token::Ref(1)].into(),
        offset: 0,
        len: 0,
    };
    let attributes = [
        record(1, "color-adesk-attrib", 2, vec![Token::Long(5)]),
        record(
            2,
            "material-adesk-attrib",
            3,
            vec![Token::Long(7), Token::Long(11)],
        ),
        record(
            3,
            "truecolor-adesk-attrib",
            4,
            vec![Token::Int64(i64::from(0xc3_40_80_c0_u32))],
        ),
        record(
            4,
            "rgb_color-st-attrib",
            5,
            vec![
                Token::Double(0.25),
                Token::Double(0.5),
                Token::Double(0.75),
                Token::Double(0.5),
            ],
        ),
        record(
            5,
            "truecolor-adesk-attrib",
            6,
            vec![Token::Int64(i64::from(0xc2_40_80_c0_u32))],
        ),
        record(
            6,
            "entatt_color-bt-attrib",
            -1,
            vec![Token::Str("16711680".into())],
        ),
    ];
    let by_index = attributes
        .iter()
        .map(|attribute| {
            let index = i64::try_from(attribute.index).expect("index fits");
            (index, attribute)
        })
        .collect::<crate::fast_hash::FastMap<_, _>>();

    let (carrier, decoded) =
        attribute_chain_color_carrier(&entity, |index| by_index.get(&index).copied()).unwrap();
    assert_eq!(carrier.index, 5);
    assert_eq!(
        decoded.carrier,
        DirectColorCarrier::AutodeskTrueColor { field: 5 }
    );
    assert_eq!(
        (
            decoded.color.r(),
            decoded.color.g(),
            decoded.color.b(),
            decoded.color.a(),
        ),
        (64.0 / 255.0, 128.0 / 255.0, 192.0 / 255.0, 1.0)
    );

    let mut emitted = FastSet::default();
    let mut source = Vec::new();
    let view = RecordTableView::new(None, NO_RECORDS).expect("record table");
    collect_attributes(
        entity.ref_at(0).expect("chain head"),
        &AttributeTarget::Face(FaceId::mint("test:model:face#0").expect("identity grammar")),
        |index| by_index.get(&index).copied(),
        |index| emitted.insert(index),
        &mut source,
        &mut IdCache::new(FORMAT, &view),
        FORMAT,
    )
    .expect("finite attribute values");
    assert_eq!(
        source
            .iter()
            .map(|attribute| attribute.name.as_str())
            .collect::<Vec<_>>(),
        [
            "color-adesk-attrib",
            "material-adesk-attrib",
            "truecolor-adesk-attrib",
            "rgb_color-st-attrib",
            "truecolor-adesk-attrib",
            "entatt_color-bt-attrib",
        ]
    );
}

#[test]
fn legacy_attribute_chain_uses_second_field_forward_link() {
    use super::attributes::{
        attribute_chain_color_carrier, attribute_chain_name, collect_attributes,
    };
    use cadmpeg_ir::attributes::AttributeTarget;

    let entity = Record {
        index: 0,
        name: "face".into(),

        tokens: vec![Token::Ref(1)].into(),
        offset: 0,
        len: 0,
    };
    let color = Record {
        index: 1,
        name: "rgb_color-st-attrib".into(),

        tokens: vec![
            Token::Ref(-1),
            Token::Ref(2),
            Token::Ref(-1),
            Token::Ref(0),
            Token::Double(0.25),
            Token::Double(0.5),
            Token::Double(0.75),
        ]
        .into(),
        offset: 0,
        len: 0,
    };
    let name = Record {
        index: 2,
        name: "string_attrib-name_attrib-gen-attrib".into(),

        tokens: vec![
            Token::Ref(-1),
            Token::Ref(-1),
            Token::Ref(1),
            Token::Ref(0),
            Token::Str("name".into()),
            Token::Str("legacy face".into()),
        ]
        .into(),
        offset: 0,
        len: 0,
    };
    let by_index = HashMap::from([(1, &color), (2, &name)]);

    let (carrier, decoded) =
        attribute_chain_color_carrier(&entity, |index| by_index.get(&index).copied()).unwrap();
    assert_eq!(carrier.index, 1);
    assert_eq!(
        decoded.carrier,
        super::attributes::DirectColorCarrier::NormalizedRgb { fields: [4, 5, 6] }
    );
    assert_eq!(
        attribute_chain_name(&entity, &by_index).as_deref(),
        Some("legacy face")
    );

    let mut emitted = FastSet::default();
    let mut source = Vec::new();
    let view = RecordTableView::new(None, NO_RECORDS).expect("record table");
    collect_attributes(
        entity.ref_at(0).expect("chain head"),
        &AttributeTarget::Face(FaceId::mint("test:model:face#0").expect("identity grammar")),
        |index| by_index.get(&index).copied(),
        |index| emitted.insert(index),
        &mut source,
        &mut IdCache::new(FORMAT, &view),
        FORMAT,
    )
    .expect("finite attribute values");
    assert_eq!(
        source
            .iter()
            .map(|attribute| attribute.name.as_str())
            .collect::<Vec<_>>(),
        [
            "rgb_color-st-attrib",
            "string_attrib-name_attrib-gen-attrib"
        ]
    );
}

#[test]
fn shell_and_loop_attribute_chains_retain_their_native_owners() {
    use cadmpeg_ir::attributes::AttributeTarget;

    let record = |index, name: &str, tokens: Vec<Token>| Record {
        index,
        name: name.into(),

        tokens: tokens.into(),
        offset: 0,
        len: 0,
    };
    let records = vec![
        record(0, "asmheader", vec![]),
        record(1, "ATTRIB_CUSTOM-attrib", vec![Token::Ref(-1)]),
        record(2, "ATTRIB_CUSTOM-attrib", vec![Token::Ref(-1)]),
        record(3, "shell", vec![Token::Ref(1)]),
        record(4, "loop", vec![Token::Ref(2)]),
    ];
    let face_id = FaceId::mint("test:model:face#0").expect("identity grammar");
    let mut brep = AsmBrep {
        shells: vec![Shell::new(
            ShellId::mint(id(FORMAT, 3).as_str()).expect("identity grammar"),
            RegionId::mint("test:model:region#0").expect("identity grammar"),
        )],
        loops: vec![Loop {
            id: LoopId::mint(id(FORMAT, 4).as_str()).expect("identity grammar"),
            face: face_id,
            boundary: cadmpeg_ir::topology::LoopBoundary::Ring(
                cadmpeg_ir::topology::LoopRing::new(
                    vec![cadmpeg_ir::ids::CoedgeId::mint("test:model:coedge#0")
                        .expect("identity grammar")],
                    Vec::new(),
                )
                .expect("valid loop ring"),
            ),
        }],
        ..AsmBrep::default()
    };

    assert_eq!(
        emit_attributes(&mut brep, &records, &[(3, R_EMITTED_SHELL), (4, R_LOOP)]),
        FastSet::from_iter([1, 2])
    );
    assert!(brep
        .attributes
        .iter()
        .any(|attribute| attribute.target.entity
            == AttributeTarget::Shell(
                ShellId::mint(id(FORMAT, 3).as_str()).expect("identity grammar")
            )));
    assert!(brep
        .attributes
        .iter()
        .any(|attribute| attribute.target.entity
            == AttributeTarget::Loop(
                LoopId::mint(id(FORMAT, 4).as_str()).expect("identity grammar")
            )));
}

#[test]
fn lump_named_attributes_bind_to_their_owning_body() {
    use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue};
    use cadmpeg_ir::ids::BodyId;

    let record = |index, name: &str, tokens: Vec<Token>| Record {
        index,
        name: name.into(),

        tokens: tokens.into(),
        offset: 0,
        len: 0,
    };
    let records = vec![
        record(1, "body", vec![Token::Ref(-1)]),
        record(
            2,
            "lump",
            vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Ref(1),
            ],
        ),
        record(
            3,
            "name_attrib-gen-attrib",
            vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Ref(2),
                Token::Enum(1),
                Token::Enum(3),
                Token::Enum(1),
                Token::Enum(1),
                Token::Str("MBRD_ST_SHEETMETAL_LUMP".into()),
            ],
        ),
    ];
    let body_id = BodyId::mint(id(FORMAT, 1).as_str()).expect("identity grammar");

    let brep = crate::test_support::with_service_context(&[], |ctx| {
        emit_container_rows(ctx, &records, &[], &[], FORMAT)
    })
    .expect("an empty source is within the service input limit")
    .expect("finite attribute values");

    assert_eq!(
        brep.attributes,
        vec![SourceAttribute {
            values: vec![
                Some(AttributeValue::Reference("f3d:brep:entity#-1".into())),
                Some(AttributeValue::Integer(-1)),
                Some(AttributeValue::Reference("f3d:brep:entity#-1".into())),
                Some(AttributeValue::Reference("f3d:brep:entity#-1".into())),
                Some(AttributeValue::Reference("f3d:brep:entity#2".into())),
                Some(AttributeValue::Integer(1)),
                Some(AttributeValue::Integer(3)),
                Some(AttributeValue::Integer(1)),
                Some(AttributeValue::Integer(1)),
                Some(AttributeValue::String("MBRD_ST_SHEETMETAL_LUMP".into())),
            ],
            ..SourceAttribute::new(
                cadmpeg_ir::ids::AttributeId::mint("f3d:brep:attribute#3")
                    .expect("identity grammar"),
                AttributeTarget::Body(body_id).into(),
                "name_attrib-gen-attrib".into()
            )
        }]
    );
}

#[test]
fn a_pcurve_interval_runs_in_the_direction_of_its_coedge() {
    use cadmpeg_ir::topology::Sense::{Forward, Reversed};

    let edge = Record {
        index: 1,
        name: "edge".into(),
        tokens: vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            Token::Ref(2),
            Token::Double(0.55),
            Token::Ref(3),
            Token::Double(0.60),
            Token::Ref(-1),
            Token::Ref(4),
            Token::True,
        ]
        .into(),
        offset: 0,
        len: 0,
    };
    let line = |[first, last]: [f64; 2]| {
        cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
            1,
            vec![first, first, last, last],
            vec![
                cadmpeg_ir::math::Point2::new(0.0, 0.0),
                cadmpeg_ir::math::Point2::new(1.0, 0.0),
            ],
            None,
            false,
        )
        .unwrap()
    };
    for (domain, sense, wrapper_reversed, expected, fallback) in [
        ([-1.0, 1.0], Forward, false, [0.55, 0.60], false),
        ([-1.0, 1.0], Forward, true, [-0.55, -0.60], false),
        ([-1.0, 1.0], Reversed, false, [-0.60, -0.55], false),
        ([-1.0, 1.0], Reversed, true, [0.60, 0.55], false),
        ([0.0, 1.0], Forward, false, [0.55, 0.60], false),
        ([0.0, 1.0], Reversed, false, [0.60, 0.55], false),
        ([-1.0, 0.0], Forward, false, [-0.55, -0.60], false),
        ([-1.0, 0.0], Reversed, false, [-0.60, -0.55], false),
        ([2.0, 3.0], Forward, false, [2.0, 3.0], true),
        ([2.0, 3.0], Reversed, false, [2.0, 3.0], true),
        ([2.0, 3.0], Reversed, true, [3.0, 2.0], true),
    ] {
        assert_eq!(
            coedge_pcurve_interval(&line(domain), Some(&edge), sense, wrapper_reversed),
            (Some(expected), fallback),
            "{domain:?} {sense:?} {wrapper_reversed}"
        );
    }
}

#[test]
fn carrierless_edge_retains_raw_parameter_range_without_a_domain() {
    let edge = Record {
        index: 1,
        name: "edge".into(),

        tokens: vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            Token::Ref(2),
            Token::Double(1.0),
            Token::Ref(3),
            Token::Double(0.0),
            Token::Ref(-1),
            Token::Ref(-1),
            Token::False,
        ]
        .into(),
        offset: 0,
        len: 0,
    };
    let records = [edge];
    let by_index = records
        .iter()
        .map(|record| (i64::try_from(record.index).expect("index fits"), record))
        .collect::<crate::fast_hash::FastMap<_, _>>();
    let mut brep = AsmBrep::default();
    let reach = Reachable {
        edges: FastSet::from_iter([1]),
        vertices: FastSet::from_iter([2, 3]),
        ..Reachable::default()
    };

    emit_edges(
        &mut brep,
        &records,
        &by_index,
        &reach,
        CurveSenseRefs {
            reversed_curve_refs: &FastSet::default(),
            forward_curve_refs: &FastSet::default(),
        },
        FORMAT,
    )
    .expect("valid edge tolerance");

    assert_eq!(brep.edges.len(), 1);
    assert_eq!(brep.edges[0].curve(), None);
    assert_eq!(
        brep.edges[0]
            .param_range()
            .map(cadmpeg_ir::scalar::FiniteVector::get),
        Some([1.0, 0.0])
    );
}

#[test]
fn tolerant_edge_tail_admits_only_nonnegative_finite_source_tolerance() {
    for (source_tolerance, expected_tolerance, expected_tails) in [
        (0.5, Some(0.5 * crate::units::LEN_TO_MM), 1),
        (-1.0, None, 0),
        (f64::NAN, None, 0),
    ] {
        let edge = Record {
            index: 1,
            name: "tedge".into(),
            tokens: vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Ref(-1),
                Token::Ref(2),
                Token::Double(1.0),
                Token::Ref(3),
                Token::Double(0.0),
                Token::Ref(-1),
                Token::Ref(-1),
                Token::False,
                Token::False,
                Token::Double(source_tolerance),
                Token::Long(2_250_003),
                Token::Long(7),
            ]
            .into(),
            offset: 0,
            len: 0,
        };
        let records = [edge];
        let by_index = records
            .iter()
            .map(|record| (i64::try_from(record.index).expect("index fits"), record))
            .collect::<crate::fast_hash::FastMap<_, _>>();
        let reach = Reachable {
            edges: FastSet::from_iter([1]),
            vertices: FastSet::from_iter([2, 3]),
            ..Reachable::default()
        };
        let mut brep = AsmBrep::default();
        emit_edges(
            &mut brep,
            &records,
            &by_index,
            &reach,
            CurveSenseRefs {
                reversed_curve_refs: &FastSet::default(),
                forward_curve_refs: &FastSet::default(),
            },
            FORMAT,
        )
        .expect("edge emission");
        assert_eq!(
            brep.edges[0]
                .tolerance
                .map(cadmpeg_ir::scalar::PositiveLength::get),
            expected_tolerance
        );
        assert_eq!(brep.tolerant_edge_tails.len(), expected_tails);
    }
}

#[test]
fn a_restated_join_map_names_no_wire_key() {
    let brep = AsmBrep::default();
    let value = cadmpeg_core::serde_erase::to_json_value(&brep).expect("AsmBrep serializes");
    cadmpeg_core::serde_erase::from_json_value::<AsmBrep>(&value)
        .expect("the key records alone read");
    for restated in ["face_keys", "body_keys"] {
        let serde_json::Value::Object(mut fields) = value.clone() else {
            panic!("AsmBrep serializes as a map");
        };
        fields.insert(restated.to_string(), cadmpeg_core::json!({}));
        let Err(error) = cadmpeg_core::serde_erase::from_json_value::<AsmBrep>(
            &serde_json::Value::Object(fields),
        ) else {
            panic!("a restated join map is an unknown field");
        };
        let error = error.to_string();
        assert!(error.contains(restated), "{error}");
    }
}

#[test]
fn circle_recognition_is_invariant_under_common_weight_scale() {
    for curve in [exact_circle_directrix(), degree_elevated_circle()] {
        for scale in [1e-200, 1.0, 1e200] {
            let rescaled = cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
                curve.degree(),
                curve.knots().to_vec(),
                curve.pole_rows().raw_points(),
                Some(
                    curve
                        .weights()
                        .unwrap()
                        .iter()
                        .map(|w| w.get() * scale)
                        .collect(),
                ),
                false,
            )
            .unwrap();
            assert!(rational_four_arc_circle(&rescaled).is_some());
        }
    }
    let curve = exact_circle_directrix();
    for scale in [1e-200, 1.0, 1e200] {
        let polynomial = cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
            curve.degree(),
            curve.knots().to_vec(),
            curve.pole_rows().raw_points(),
            Some(vec![scale; 9]),
            false,
        )
        .unwrap();
        assert!(rational_four_arc_circle(&polynomial).is_none());
    }
}

#[test]
fn a_non_finite_attribute_double_is_refused() {
    use super::attributes::source_attribute;
    use cadmpeg_ir::attributes::AttributeTarget;

    let record = Record {
        index: 1,
        name: "real-st-attrib".into(),
        tokens: vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            Token::Ref(-1),
            Token::Ref(0),
            Token::Double(f64::NAN),
        ]
        .into(),
        offset: 0,
        len: 0,
    };
    let view = RecordTableView::new(None, NO_RECORDS).expect("record table");
    let error = source_attribute(
        &record,
        AttributeTarget::Document,
        &mut IdCache::new(FORMAT, &view),
        FORMAT,
    )
    .expect_err("a NaN attribute double is refused");
    assert_eq!(
        error.to_string(),
        "malformed container: attribute record 1 (real-st-attrib) holds a non-finite number"
    );
}

#[test]
fn collapsed_edges_need_one_vertex_and_a_point_carrier() {
    let edge = |index, start, end, curve| Record {
        index,
        name: "edge".into(),
        tokens: vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            Token::Ref(start),
            Token::Double(0.0),
            Token::Ref(end),
            Token::Double(0.0),
            Token::Ref(-1),
            Token::Ref(curve),
            Token::False,
        ]
        .into(),
        offset: 0,
        len: 0,
    };
    let curve = |index, name: &str| Record {
        index,
        name: name.into(),
        tokens: Vec::new().into(),
        offset: 0,
        len: 0,
    };
    let records = vec![
        edge(1, 10, 10, -1),
        edge(2, 10, 10, 20),
        edge(3, 10, 10, 21),
        edge(4, 10, 11, -1),
        edge(5, 10, 10, -1),
        curve(20, "degenerate_curve"),
        curve(21, "intcurve-curve"),
    ];
    let view = RecordTableView::new(None, &records).expect("record table");
    let reach = ReachableBits::from_reachable(
        &view,
        &Reachable {
            edges: FastSet::from_iter([1, 2, 3, 4]),
            ..Reachable::default()
        },
    );

    let collapsed =
        collapsed_edges_dense(&records, &view, &reach, &mut IdCache::new(FORMAT, &view));

    assert_eq!(
        collapsed,
        FastSet::from_iter([EdgeId::from(id(FORMAT, 1)), EdgeId::from(id(FORMAT, 2))])
    );
}

mod attribute_limits;
mod carrier_attributes;

#[test]
fn a_body_of_single_sided_loopless_faces_is_a_solid() {
    use cadmpeg_ir::ids::{BodyId, SurfaceId};
    use cadmpeg_ir::topology::{Body, BodyKind, Face, FaceLoops, Region, Sense};

    let body_id = BodyId::mint(id(FORMAT, 1).as_str()).expect("identity grammar");
    let region_id = RegionId::mint(id(FORMAT, 2).as_str()).expect("identity grammar");
    let shell_id = ShellId::mint(id(FORMAT, 3).as_str()).expect("identity grammar");
    let face_id = FaceId::mint(id(FORMAT, 4).as_str()).expect("identity grammar");
    let mut brep = AsmBrep {
        bodies: vec![Body::new(body_id.clone(), BodyKind::Sheet)],
        regions: vec![Region::new(
            region_id.clone(),
            body_id,
            vec![shell_id.clone()],
        )],
        shells: vec![Shell::new(shell_id.clone(), region_id)],
        faces: vec![Face::new(
            face_id.clone(),
            shell_id,
            SurfaceId::mint(id(FORMAT, 5).as_str()).expect("identity grammar"),
            Sense::Forward,
            FaceLoops::unspecified(Vec::new()),
        )],
        ..AsmBrep::default()
    };
    classify_body_kinds(&mut brep, &FastSet::default());
    assert_eq!(brep.bodies[0].kind, BodyKind::Solid);

    brep.face_sidedness.push(records::FaceSidedness {
        source_namespace: records::identity::NativeRecordNamespace::new(FORMAT),
        record_index: 4,
        face: face_id,
        native_sense: Sense::Forward,
        carrier_flipped: false,
        containment: Some(records::FaceContainment::Out),
    });
    classify_body_kinds(&mut brep, &FastSet::default());
    assert_eq!(brep.bodies[0].kind, BodyKind::Sheet);
}

#[test]
fn straight_parameter_scale_multiplies_direction_length_by_the_explicit_scale() {
    let straight = |tokens: Vec<Token>| Record {
        index: 0,
        name: "straight".into(),
        tokens: tokens.into(),
        offset: 0,
        len: 0,
    };
    let head = || {
        vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            Token::Position([0.9, 1.5, 0.0]),
        ]
    };
    let with = |direction: [f64; 3], tail: Vec<Token>| {
        let mut tokens = head();
        tokens.push(Token::Vector3(direction));
        tokens.extend(tail);
        straight(tokens)
    };
    let near = |record: Record, expected: f64| {
        let scale = straight_parameter_scale(&record);
        assert!((scale - expected).abs() < 1e-12, "{scale} != {expected}");
    };
    near(with([1.0, 0.0, 0.0], Vec::new()), 1.0);
    near(with([0.0, -1.0, 0.0], vec![Token::Double(1.0)]), 1.0);
    let unit = [-0.196_116_135_138_184_1, 0.0, 0.980_580_675_690_920_5];
    let scale = (0.2f64 * 0.2 + 1.0).sqrt();
    near(with(unit, vec![Token::Double(scale)]), scale);
    near(with([3.0, 4.0, 0.0], Vec::new()), 5.0);
    let bound = vec![Token::True, Token::Double(7.0), Token::False];
    near(with([1.0, 0.0, 0.0], bound), 1.0);
}

#[test]
fn decode_graph_purpose_parity_model_neutral_state_unit_history() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    let text = concat!(
        "700 0 1 0\n",
        "10 cadmpeg_test 11 ASM_VERSION 24 Thu Jan  1 00:00:00 1970\n",
        "10 9.9999999999999995e-07 1e-10\n",
        "asmheader $-1 -1 $-1 224 0 0 #\n",
        "body $1 -1 $-1 $-1 $2 $-1 $-1 #\n",
        "text_attrib $-1 -1 $-1 $0 $0 0 @4 name #\n",
        "lump $-1 -1 $-1 $-1 $3 $0 #\n",
        "shell $-1 -1 $-1 $-1 $-1 $4 $2 #\n",
        "face $-1 -1 $-1 $-1 $2 $-1 $5 forward single #\n",
        "plane $-1 -1 $-1 0 0 0 0 0 1 1 0 0 forward_v I I I I #\n",
        "End-of-ASM-data\n",
    );
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) =
        DecodeContext::from_root_bytes(text.as_bytes(), &arena, &policy).expect("root bytes");
    let parsed = crate::sat::parse(&ctx, text.as_bytes()).expect("SAT parses");
    let table = nurbs::toks::SubtypeTable::from_records(&parsed.records)
        .with_save_format_version(Some(224));

    let model = super::decode_with_table(
        &ctx,
        &parsed.records,
        text.as_bytes(),
        (None, &table),
        "test",
        FORMAT,
        DecodePurpose::Model,
    )
    .expect("Model decode");
    let neutral = super::decode_with_table(
        &ctx,
        &parsed.records,
        text.as_bytes(),
        (None, &table),
        "test",
        FORMAT,
        DecodePurpose::Neutral,
    )
    .expect("Neutral decode");
    let history = super::decode_history_with_header_and_subtypes(
        &ctx,
        &parsed.records,
        text.as_bytes(),
        None,
        FORMAT,
        &table,
    )
    .expect("History decode");

    let carriers = super::carriers::StreamCarriers::new(&table);
    let state = super::decode_with_carriers(
        &ctx,
        &parsed.records,
        text.as_bytes(),
        None,
        &carriers,
        "test",
        FORMAT,
    )
    .expect("State decode");
    let unit = ctx
        .scratch(text.len(), |scratch| {
            super::inspect(
                scratch,
                &parsed.records,
                super::DecodeOptions {
                    header: None,
                    source_bytes: None,
                    subtypes: super::SubtypeSource::Table(&table),
                    stream: "test",
                    format: FORMAT,
                },
            )
        })
        .expect("scratch context")
        .expect("Unit inspect");

    for other in [&neutral, &state, &history, &unit] {
        assert_eq!(model.bodies.len(), other.bodies.len());
        assert_eq!(model.faces.len(), other.faces.len());
        assert_eq!(model.surfaces.len(), other.surfaces.len());
        assert_eq!(model.shells.len(), other.shells.len());
        assert_eq!(model.regions.len(), other.regions.len());
    }
    assert!(neutral.annotation_records.is_empty());
    assert!(state.annotation_records.is_empty());
    assert!(history.withheld.is_empty());
}

/// `asm.md` §6.3: a negative ellipse ratio is a flipped parameterization, and
/// the stored range is direct.
#[test]
fn an_edge_on_a_conic_of_negative_ratio_meets_its_vertices() {
    for (ratio, end) in [("-0.5", "0 -2.5 0"), ("-1", "0 -5 0"), ("0.5", "0 2.5 0")] {
        let source = format!(
            "23200 0 1 0 \n\
14 cadmpeg-tests 4 ACIS 0 \n\
1 1e-06 1e-10 \n\
body $-1 -1 $-1 $1 $-1 $-1 #\n\
lump $-1 -1 $-1 $-1 $2 $0 #\n\
shell $-1 -1 $-1 $-1 $-1 $3 $-1 $1 #\n\
face $-1 -1 $-1 $-1 $4 $2 $-1 $12 forward single #\n\
loop $-1 -1 $-1 $-1 $5 $3 #\n\
coedge $-1 -1 $-1 $5 $5 $-1 $6 forward $4 0 $-1 #\n\
edge $-1 -1 $-1 $7 0 $8 1.5707963267948966 $5 $9 forward @7 unknown #\n\
vertex $-1 -1 $-1 $6 0 $10 #\n\
vertex $-1 -1 $-1 $6 0 $11 #\n\
ellipse-curve $-1 -1 $-1 0 0 0 0 0 1 5 0 0 {ratio} I I #\n\
point $-1 -1 $-1 5 0 0 #\n\
point $-1 -1 $-1 {end} #\n\
plane-surface $-1 -1 $-1 0 0 0 0 0 1 1 0 0 forward_v I I I I #\n\
End-of-ASM-data \n"
        );
        crate::test_support::with_service_context(source.as_bytes(), |ctx| {
            let parsed = crate::sat::parse(ctx, source.as_bytes()).expect("synthetic SAT stream");
            let header = parsed.header.as_kernel_header();
            let brep = super::decode_with_header(
                ctx,
                &parsed.records,
                source.as_bytes(),
                Some(&header),
                "stream",
                FORMAT,
                DecodePurpose::Model,
            )
            .expect("synthetic conic face decodes");
            let edge = edge_by_record(&brep, 6);
            let range = edge.param_range().expect("the edge states a range");
            for (parameter, point) in range.get().into_iter().zip(&brep.points) {
                let on_curve =
                    cadmpeg_ir::eval::decode::curve_point(ctx, &brep.curves[0].geometry, parameter)
                        .expect("the conic evaluates")
                        .get();
                assert!(
                    on_curve.distance(point.position().get()) < 1.0e-9,
                    "ratio {ratio} at {parameter}: {on_curve:?}"
                );
            }
        })
        .expect("fixture is within the service input limit");
    }
}

#[test]
fn out_of_domain_edge_interval_for_pcurve_reports_a_loss() {
    let record = |index: usize, name: &str, tokens: Vec<Token>| Record {
        index,
        name: name.into(),
        tokens: tokens.into(),
        offset: 0,
        len: 0,
    };
    let mut pcurve_tokens = vec![
        Token::Ref(-1),
        Token::Long(-1),
        Token::Ref(-1),
        Token::Long(0),
        Token::False,
        Token::SubtypeOpen,
        Token::Ident("exp_par_cur".into()),
        Token::Ident("nubs".into()),
        Token::Long(1),
        Token::Enum(0),
        Token::Long(2),
        Token::Double(2.0),
        Token::Long(1),
        Token::Double(3.0),
        Token::Long(1),
    ];
    pcurve_tokens.extend([0.0, 0.0, 1.0, 0.0].map(Token::Double));
    pcurve_tokens.push(Token::SubtypeClose);
    let records = vec![
        record(
            0,
            "face",
            vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Ref(1),
                Token::Ref(6),
                Token::Ref(-1),
                Token::Ref(5),
                Token::False,
                Token::False,
            ],
        ),
        record(
            5,
            "plane",
            vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Ref(-1),
                Token::Position([0.0, 0.0, 0.0]),
                Token::Vector3([0.0, 0.0, 1.0]),
                Token::Vector3([1.0, 0.0, 0.0]),
                Token::False,
                Token::False,
                Token::False,
                Token::False,
                Token::False,
            ],
        ),
        record(
            1,
            "loop",
            vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Ref(2),
                Token::Ref(0),
            ],
        ),
        record(
            2,
            "coedge",
            vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Ref(-1),
                Token::Ref(2),
                Token::Ref(2),
                Token::Ref(-1),
                Token::Ref(3),
                Token::False,
                Token::Ref(1),
                Token::Ref(4),
            ],
        ),
        record(
            3,
            "edge",
            vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Double(12.0),
                Token::Ref(-1),
                Token::Double(14.0),
                Token::Ref(2),
                Token::Ref(-1),
                Token::False,
            ],
        ),
        record(4, "pcurve", pcurve_tokens),
        record(
            6,
            "shell",
            vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Ref(0),
                Token::Ref(-1),
                Token::Ref(7),
            ],
        ),
        record(
            7,
            "lump",
            vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Ref(6),
                Token::Ref(8),
            ],
        ),
        record(
            8,
            "body",
            vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Ref(-1),
                Token::Ref(7),
            ],
        ),
    ];
    let brep = crate::test_support::with_service_context(&[], |ctx| {
        super::decode_with_header(
            ctx,
            &records,
            &[],
            None,
            "stream",
            FORMAT,
            DecodePurpose::Model,
        )
        .expect("decode succeeds")
    })
    .expect("service context");
    assert_eq!(brep.pcurves.len(), 1);
    assert!(
        brep.losses().iter().any(|loss| matches!(
            loss,
            super::loss::AsmLoss::PcurveIntervalFallback { coedges: 1 }
        )),
        "expected PcurveIntervalFallback loss, got {:?}",
        brep.losses()
    );
}

fn kind_of_face_over_point_edges(
    surface: &str,
    sides: &str,
    equator: bool,
) -> cadmpeg_ir::topology::BodyKind {
    let head = "$-1 -1 $-1";
    let curve = if equator { "$15" } else { "$-1" };
    let second = if equator { "5 0 0" } else { "0 0 -5" };
    let end = if equator { std::f64::consts::TAU } else { 1.0 };
    let text = format!(
        "23200 0 1 0 \n14 cadmpeg-tests 4 ACIS 0 \n1 1e-06 1e-10 \n\
         body {head} $1 $-1 $-1 #\n\
         lump {head} $-1 $2 $0 #\n\
         shell {head} $-1 $-1 $3 $-1 $1 #\n\
         face {head} $-1 $5 $2 $-1 $4 forward {sides} #\n\
         {surface}\n\
         loop {head} $6 $7 $3 #\n\
         loop {head} $-1 $8 $3 #\n\
         coedge {head} $7 $7 $-1 $9 forward $5 0 $-1 #\n\
         coedge {head} $8 $8 $-1 $10 forward $6 0 $-1 #\n\
         edge {head} $11 0 $11 1 $7 $-1 forward @7 unknown #\n\
         edge {head} $12 0 $12 {end} $8 {curve} forward @7 unknown #\n\
         vertex {head} $9 0 $13 #\n\
         vertex {head} $10 0 $14 #\n\
         point {head} 0 0 5 #\n\
         point {head} {second} #\n\
         ellipse-curve {head} 0 0 0 0 0 1 5 0 0 1 I I #\n\
         End-of-ASM-data \n"
    );
    let source = text.as_bytes();
    crate::test_support::with_service_context(source, |ctx| {
        let parsed = crate::sat::parse(ctx, source).expect("SAT stream");
        let header = parsed.header.as_kernel_header();
        let brep = super::decode_with_header(
            ctx,
            &parsed.records,
            source,
            Some(&header),
            "stream",
            FORMAT,
            DecodePurpose::Model,
        )
        .expect("face decodes");
        assert_eq!(brep.faces.len(), 1);
        assert_eq!(brep.coedges.len(), 2);
        assert_eq!(brep.bodies.len(), 1);
        brep.bodies[0].kind
    })
    .expect("service context")
}

#[test]
fn a_sphere_whose_edges_are_its_poles_is_a_solid() {
    use cadmpeg_ir::topology::BodyKind;

    let sphere = "sphere-surface $-1 -1 $-1 0 0 0 5 1 0 0 0 0 1 forward_v I I I I #";
    assert_eq!(
        kind_of_face_over_point_edges(sphere, "single", false),
        BodyKind::Solid
    );
    assert_eq!(
        kind_of_face_over_point_edges(sphere, "double out", false),
        BodyKind::Sheet
    );
    let plane = "plane-surface $-1 -1 $-1 0 0 0 0 0 1 1 0 0 forward_v I I I I #";
    assert_eq!(
        kind_of_face_over_point_edges(plane, "single", false),
        BodyKind::Sheet
    );
}

#[test]
fn a_sphere_with_an_equator_edge_stays_a_sheet() {
    let sphere = "sphere-surface $-1 -1 $-1 0 0 0 5 1 0 0 0 0 1 forward_v I I I I #";
    assert_eq!(
        kind_of_face_over_point_edges(sphere, "single", true),
        cadmpeg_ir::topology::BodyKind::Sheet
    );
}
