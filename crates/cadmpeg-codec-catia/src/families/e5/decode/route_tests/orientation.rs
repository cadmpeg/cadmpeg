// SPDX-License-Identifier: Apache-2.0

use crate::families::e5::decode::e5_stored_sense;
use crate::families::e5::graph::{
    E5Edge, E5Face, E5Loop, E5OrientedMember, E5Pcurve, E5PcurveKind, E5Topology, Sign,
};
use crate::families::e5::records::{E5Procedure, E5Surface};
use crate::families::e5::tests::e5_loop_members;
use crate::test_support::test_b5::finite_pair;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::LinearSweepSurfaceConstruction;
use cadmpeg_ir::geometry::SurfaceGeometry;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::Sense;
use std::collections::BTreeMap;

fn oriented_loop(
    record_id: u32,
    pcurves: &[u32],
    edges: &[u32],
    reversed: &[bool],
    outer: bool,
) -> E5Loop {
    E5Loop {
        record_id,
        surface: 2,
        members: e5_loop_members(pcurves, edges, reversed),
        oriented_members: Some(
            (0..pcurves.len())
                .map(|serialized_index| E5OrientedMember {
                    serialized_index,
                    reversed: reversed[serialized_index],
                })
                .collect(),
        ),
        outer,
        absolute_orientation: Sign::Positive,
    }
}

fn swept_surface(
    record_id: u32,
    profile: cadmpeg_ir::geometry::SolvedCurveGeometry,
    definition: impl FnOnce(cadmpeg_ir::ids::CurveId) -> ProceduralSurfaceDefinition,
) -> E5Surface {
    let directrix = cadmpeg_ir::ids::CurveId::mint("catia:test:profile#0").expect("curve id");
    E5Surface {
        pos: 0,
        record_id,
        geometry: SurfaceGeometry::Procedural {
            construction: cadmpeg_ir::ids::ProceduralSurfaceId::mint("catia:test:sweep#0")
                .expect("construction id"),
            cache: None,
        },
        uv_scale: finite_pair([1.0, 1.0]),
        procedure: Some(E5Procedure {
            definition: definition(directrix.clone()),
            directrix: Some((
                directrix,
                cadmpeg_ir::geometry::CurveGeometry::Solved(profile),
            )),
            offset_base: None,
        }),
        assumed_form: false,
    }
}

fn extrusion_along_z(directrix: cadmpeg_ir::ids::CurveId) -> ProceduralSurfaceDefinition {
    ProceduralSurfaceDefinition::LinearSweep(
        LinearSweepSurfaceConstruction::try_new(directrix, Vector3::new(0.0, 0.0, 1.0))
            .expect("extrusion"),
    )
}

fn unit_circle() -> cadmpeg_ir::geometry::SolvedCurveGeometry {
    cadmpeg_test_support::model::xy_circle(1.0)
}

#[test]
fn an_unwrap_takes_one_step_and_refuses_a_value_without_turn_precision() {
    let tau = std::f64::consts::TAU;
    let unwrap = |value: f64| super::super::e5_unwrap(0.0, value, tau);
    assert_eq!(unwrap(3.0), Some(3.0));
    assert_eq!(unwrap(1.5 * tau), Some(1.5 * tau - tau));
    assert_eq!(unwrap(-1.5 * tau), Some(tau - 1.5 * tau));
    let far = unwrap(1.0e6 * tau + 0.25).expect("a turn is above the float spacing");
    assert!((far - 0.25).abs() < 1.0e-8);
    for value in [1.0e12, -1.0e12, 1.0e300, f64::INFINITY, f64::NAN] {
        assert_eq!(unwrap(value), None);
    }
    assert_eq!(
        super::super::e5_unwrap(1.0e300, 1.0e300, tau),
        Some(1.0e300)
    );
}

#[test]
fn a_face_takes_the_root_sign_of_its_record() {
    use crate::families::e5::support::{E5CurveSupport, E5CurveSupportKind, E5EdgeSupport};
    use cadmpeg_ir::topology::{Point, Vertex};

    let third = std::f64::consts::TAU / 3.0;
    let surface = swept_surface(100, unit_circle(), extrusion_along_z);
    for (orientation, trailer_sign, expected) in [
        (Sign::Positive, Sign::Positive, Sense::Forward),
        (Sign::Positive, Sign::Negative, Sense::Forward),
        (Sign::Negative, Sign::Positive, Sense::Reversed),
        (Sign::Negative, Sign::Negative, Sense::Reversed),
    ] {
        let mut ring = oriented_loop(2, &[30, 31, 32], &[20, 21, 22], &[false; 3], true);
        ring.surface = 100;
        let mut topology = E5Topology {
            bodies: vec![crate::families::e5::graph::E5Body {
                record_id: 99,
                skin: false,
                faces: vec![crate::families::e5::graph::E5BodyFace {
                    record_id: 1,
                    orientation,
                }],
            }],
            faces: vec![E5Face {
                record_id: 1,
                surface: 100,
                trailer_sign,
                loops: vec![ring],
            }],
            edges: BTreeMap::new(),
            pcurves: BTreeMap::new(),
            bounds: BTreeMap::new(),
            curve_supports: BTreeMap::new(),
            vertex_refs: vec![10, 11, 12],
        };
        let mut ir = cadmpeg_ir::document::CadIr::empty();
        for index in 0..3_u32 {
            let angle = third * f64::from(index);
            topology.edges.insert(
                20 + index,
                E5Edge {
                    support: 40 + index,
                    start_vertex: 10 + index,
                    end_vertex: 10 + (index + 1) % 3,
                    parameter_start: 0,
                    parameter_end: 0,
                },
            );
            topology.pcurves.insert(
                30 + index,
                E5Pcurve {
                    surface: 100,
                    range: finite_pair([0.0, third]),
                    kind: E5PcurveKind::Line {
                        origin: finite_pair([angle, 0.0]),
                        direction: finite_pair([1.0, 0.0]),
                    },
                },
            );
            topology.curve_supports.insert(
                40 + index,
                E5EdgeSupport::Read(E5CurveSupport {
                    kind: E5CurveSupportKind::Boundary {
                        reference_curve: 30 + index,
                    },
                    range: finite_pair([0.0, third]),
                }),
            );
            let point = cadmpeg_ir::ids::PointId::mint(format!("catia:test:point#{index}"))
                .expect("point id");
            ir.geometry.points.push(Point::new(
                point.clone(),
                cadmpeg_ir::units::FinitePoint3::new(Point3::new(angle.cos(), angle.sin(), 0.0))
                    .expect("finite point"),
                None,
            ));
            ir.geometry.vertices.push(Vertex::new(
                cadmpeg_ir::ids::VertexId::mint(format!("catia:test:vertex#{index}"))
                    .expect("vertex id"),
                point,
            ));
        }
        assert!(crate::test_support::with_service_context(|ctx| {
            super::transferred(
                ctx,
                (&mut ir, &mut cadmpeg_ir::AnnotationBuilder::new()),
                &topology,
                &surface,
                &mut super::super::FamilyEntityAdmission::new(ctx),
            )
        }));
        assert_eq!(ir.geometry.faces[0].sense, expected);
    }
}

#[test]
fn a_chart_that_mirrors_the_native_one_reverses_the_stored_sense() {
    let mirrored = |scale: [f64; 2]| E5Surface {
        uv_scale: scale.map(crate::test_support::test_b5::finite),
        ..E5Surface::unread(1)
    };
    for (scale, positive, negative) in [
        ([1.0, 1.0], Sense::Forward, Sense::Reversed),
        ([1.0, -1.0], Sense::Reversed, Sense::Forward),
        ([-1.0, -1.0], Sense::Forward, Sense::Reversed),
    ] {
        let surface = mirrored(scale);
        assert_eq!(e5_stored_sense(&surface, Sign::Positive), positive);
        assert_eq!(e5_stored_sense(&surface, Sign::Negative), negative);
    }
}

#[test]
fn an_offset_of_a_revolution_has_a_point_along_the_chart_normal() {
    use cadmpeg_ir::geometry::analytic::LineCurve;
    use cadmpeg_ir::geometry::surface_payloads::AxisRevolutionSurfaceConstruction;

    let line = cadmpeg_ir::geometry::SolvedCurveGeometry::Line(
        LineCurve::try_new(Point3::new(2.0, 0.0, 0.0), Vector3::new(0.0, 0.0, 1.0))
            .expect("profile"),
    );
    let cylinder = swept_surface(3, line, |directrix| {
        ProceduralSurfaceDefinition::AxisRevolution(
            AxisRevolutionSurfaceConstruction::try_new(
                directrix,
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
            )
            .expect("revolution"),
        )
    });
    let point = crate::test_support::with_service_context(|ctx| {
        super::super::e5_offset_point(ctx, &cylinder, 0.5, std::f64::consts::FRAC_PI_2, 3.0)
    })
    .expect("evaluate the offset")
    .expect("point of the offset revolution");
    assert!(point.get().distance(Point3::new(0.0, 2.5, 3.0)) < 1.0e-12);
}

#[test]
fn a_sampled_inverse_of_a_curved_occurrence_reaches_the_point() {
    let cylinder = E5Surface {
        geometry: crate::test_support::test_geometry::cylinder_surface(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0,
        ),
        uv_scale: finite_pair([1.0, 1.0]),
        ..E5Surface::unread(0)
    };
    let pcurve = E5Pcurve {
        surface: 0,
        range: finite_pair([0.0, 6.0]),
        kind: E5PcurveKind::Line {
            origin: finite_pair([0.0, 0.0]),
            direction: finite_pair([1.0, 0.0]),
        },
    };
    let expected = 1.234_567_f64;
    let point = Point3::new(1.5 * expected.cos(), 1.5 * expected.sin(), 0.0);
    let found = crate::test_support::with_service_context(|ctx| {
        super::super::e5_sampled_parameter_of_point(ctx, &pcurve, &cylinder, (point, 0.6))
    })
    .expect("invert the occurrence")
    .expect("parameter of the point");
    assert!((found - expected).abs() < 1.0e-12, "{}", found - expected);
}
