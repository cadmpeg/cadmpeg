// SPDX-License-Identifier: Apache-2.0

use super::super::super::graph::{
    controls::B5FramingControl, B5Face, B5Graph, B5IncidenceLane, B5LogicalVertex, B5Loop,
    B5OffsetCarrierKind, B5OffsetSurface, B5OpaquePcurve, B5ParameterIncidence, B5Pcurve,
    B5PcurveParameterization, B5SphereGreatCirclePcurve, B5Surface,
};
use super::super::surfaces::{rational_arc, revolve_nurbs};
use crate::families::b5::graph::vertex_refs::B5VertexRef;
use crate::families::b5::tests::{test_loop_members, test_loop_metadata};
use crate::families::b5::transfer::transfer;
use crate::test_support::test_geometry::assert_pcurve_uses_follow_their_coedges;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::ids::UnknownId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::AnnotationBuilder;
use std::collections::BTreeMap;

fn walk_along_one_pcurve() -> B5Graph {
    let mut graph = B5Graph {
        topology: crate::families::b5::graph::B5Topology {
            complete: true,
            faces: vec![B5Face {
                object_id: 1,
                surface: 10,
                loops: vec![2],
                terminal_control: None,
            }],
            loops: BTreeMap::from([(
                2,
                B5Loop {
                    object_id: 2,
                    members: test_loop_members(&[20, 20, 20], &[30, 31, 32]),
                    metadata: test_loop_metadata(),
                    surface: 10,
                },
            )]),
            chart_senses: BTreeMap::new(),
        },
        face_records: BTreeMap::new(),
        pcurves: BTreeMap::from([(
            20,
            B5Pcurve {
                object_id: 20,
                surface: 10,
                degree: 1,
                distinct_knots: crate::test_support::test_b5::finite_lane(&[0.0, 1.0]),
                multiplicities: vec![2, 2],
                control_points: vec![
                    crate::test_support::test_b5::finite_vector([0.0, 0.0]),
                    crate::test_support::test_b5::finite_vector([1.0, 0.0]),
                ],
                weights: None,
                parameter_range: None,
                parameterization: B5PcurveParameterization::Native,
                class_21_suffix_scalar: None,
                lifted_endpoints: None,
            },
        )]),
        opaque_pcurves: BTreeMap::new(),
        implicit_pcurves: BTreeMap::new(),
        surfaces: BTreeMap::from([(
            10,
            B5Surface::Plane {
                origin: crate::test_support::test_b5::point([0.0, 0.0, 0.0]),
                frame: crate::test_support::test_b5::plane_frame([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
                direction_v: crate::test_support::test_b5::exact_unit([0.0, 1.0, 0.0]),
                u_range: crate::test_support::test_b5::increasing([-1.0, 1.0]),
                v_range: crate::test_support::test_b5::increasing([-1.0, 1.0]),
                chart_scale: cadmpeg_ir::scalar::PositiveReal::ONE,
            },
        )]),
        surface_aliases: BTreeMap::new(),
        surface_copies: BTreeMap::new(),
        offset_surfaces: BTreeMap::new(),
        extrusion_surfaces: BTreeMap::new(),
        revolution_profiles: BTreeMap::new(),
        supported_surfaces: BTreeMap::new(),
        parameter_incidences: BTreeMap::from([
            (
                40,
                B5ParameterIncidence {
                    object_id: 40,
                    lanes: vec![B5IncidenceLane {
                        curve: 20,
                        parameter: crate::test_support::test_b5::finite(0.0),
                        control: 0,
                    }],
                },
            ),
            (
                41,
                B5ParameterIncidence {
                    object_id: 41,
                    lanes: vec![B5IncidenceLane {
                        curve: 20,
                        parameter: crate::test_support::test_b5::finite(0.5),
                        control: 0,
                    }],
                },
            ),
            (
                42,
                B5ParameterIncidence {
                    object_id: 42,
                    lanes: vec![B5IncidenceLane {
                        curve: 20,
                        parameter: crate::test_support::test_b5::finite(1.0),
                        control: 0,
                    }],
                },
            ),
        ]),
        edges: BTreeMap::new(),
        vertex_incidence_links: BTreeMap::new(),
        vertices: crate::families::b5::graph::vertex_refs::B5Vertices::try_new(
            Vec::new(),
            vec![
                B5LogicalVertex {
                    object_id: 50,
                    point: crate::test_support::test_b5::point([0.0, 0.0, 0.0]),
                },
                B5LogicalVertex {
                    object_id: 51,
                    point: crate::test_support::test_b5::point([0.5, 0.0, 0.0]),
                },
                B5LogicalVertex {
                    object_id: 52,
                    point: crate::test_support::test_b5::point([1.0, 0.0, 0.0]),
                },
            ],
            BTreeMap::from([
                (30, [B5VertexRef::Logical(0), B5VertexRef::Logical(1)]),
                (31, [B5VertexRef::Logical(1), B5VertexRef::Logical(2)]),
                (32, [B5VertexRef::Logical(2), B5VertexRef::Logical(0)]),
            ]),
        )
        .expect("valid vertex bindings"),
        edge_parameter_incidences: BTreeMap::from([(30, [40, 41]), (31, [41, 42]), (32, [42, 40])]),
        vertex_residuals: BTreeMap::new(),
        vertex_gaps: BTreeMap::new(),
        profiles: BTreeMap::new(),
    };
    graph
        .topology
        .loops
        .get_mut(&2)
        .expect("required loop")
        .members[2]
        .controls[2] = -1;
    graph
}

fn transferred(graph: &B5Graph) -> (CadIr, Vec<cadmpeg_ir::report::loss::LossNote>) {
    let mut ir = CadIr::empty();
    let mut refusal = crate::nurbs::LaneRefusals::new();
    crate::test_support::with_service_context(|ctx| {
        let mut admission = crate::admission::FamilyEntityAdmission::new(ctx);
        assert!(transfer(
            &mut ir,
            &mut AnnotationBuilder::new(),
            graph,
            &UnknownId::mint("catia:test:unknown#catia:test-payload".to_string())
                .expect("identity grammar"),
            &mut refusal,
            &mut admission,
        )
        .expect("transfer the B5 topology"));
    });
    (ir, refusal.take_notes())
}

#[test]
fn a_pcurve_without_a_span_loses_only_its_own_use() {
    let mut graph = walk_along_one_pcurve();
    let mut unspanned = graph.pcurves[&20].clone();
    unspanned.object_id = 21;
    unspanned.parameter_range = Some(crate::test_support::test_b5::finite_pair([
        1.0 + 1.0e-12,
        1.0 + 2.0e-12,
    ]));
    graph.pcurves.insert(21, unspanned);
    graph
        .topology
        .loops
        .get_mut(&2)
        .expect("required loop")
        .members[1]
        .pcurve = 21;

    let (ir, notes) = transferred(&graph);
    assert_eq!(
        ir.geometry
            .coedges
            .iter()
            .map(|coedge| coedge.pcurves.len())
            .collect::<Vec<_>>(),
        [1, 0, 1]
    );
    assert_eq!(
        assert_pcurve_uses_follow_their_coedges(&ir.geometry, 1.0e-9),
        2
    );
    let [note] = notes.as_slice() else {
        panic!("one loss note: {notes:?}");
    };
    assert_eq!(
        note.code.local_code(),
        "geometry.pcurve-source-use-untransferred"
    );
    assert!(note.message.contains("object id: 21."));
}

#[test]
fn exact_revolution_builders_reject_unbounded_subdivision_counts() {
    assert!(rational_arc(
        [0.0; 3],
        ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        1.0e-300,
        [0.0, 1.0],
        &"test record",
        &mut crate::nurbs::LaneRefusals::new(),
    )
    .is_none());
    let profile = NurbsCurve::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 0.0, 1.0)],
        None,
        false,
    )
    .expect("valid revolution profile");
    let axis = (Point3::new(0.0, 0.0, 0.0), UnitVector3::Z_AXIS);
    let quarters = |count: f64| {
        crate::nurbs::bounded_arc([0.0, count * std::f64::consts::FRAC_PI_2], [0.0, 1.0])
    };
    assert!(crate::nurbs::bounded_arc([0.0, 1.0e300], [0.0, 1.0]).is_none());
    let turn = quarters(4096.0).expect("a turn of the most spans");
    assert!(revolve_nurbs(
        &profile,
        axis,
        turn,
        &"test record",
        &mut crate::nurbs::LaneRefusals::new(),
    )
    .is_some());
    let mut wide_knots = vec![0.0; 123];
    wide_knots.extend([1.0, 1.0]);
    let wide_profile = NurbsCurve::from_lanes(
        1,
        wide_knots,
        vec![Point3::new(1.0, 0.0, 0.0); 123],
        None,
        false,
    )
    .expect("valid wide revolution profile");
    assert!(revolve_nurbs(
        &wide_profile,
        axis,
        turn,
        &"test record",
        &mut crate::nurbs::LaneRefusals::new(),
    )
    .is_none());
}

fn great_circle_walk_on_a_sphere() -> B5Graph {
    let chart_scale = 8.0;
    let radius = 5.0;
    let sphere = B5Surface::Sphere {
        center: crate::test_support::test_b5::point([0.0, 0.0, 0.0]),
        frame: crate::test_support::test_b5::frame([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        direction_y: crate::test_support::test_b5::unit([0.0, 1.0, 0.0]),
        radius: crate::test_support::test_b5::positive_length(radius),
        azimuth_range: crate::test_support::test_b5::increasing([0.0, std::f64::consts::TAU]),
        latitude_range: crate::test_support::test_b5::increasing([
            -std::f64::consts::FRAC_PI_2,
            std::f64::consts::FRAC_PI_2,
        ]),
        construction_radius: crate::test_support::test_b5::positive_length(chart_scale),
        chart_origin: crate::test_support::test_b5::finite(0.0),
    };
    let make_pcurve = |object_id, bounds, shift, direction| B5OpaquePcurve {
        object_id,
        surface: 2,
        class: 0x1d,
        payload: Vec::new(),
        sphere_great_circle: Some(B5SphereGreatCirclePcurve {
            u_bounds: crate::test_support::test_b5::increasing(bounds),
            v_bounds: crate::test_support::test_b5::finite_pair([
                0.0,
                std::f64::consts::TAU * chart_scale,
            ]),
            chart_shift: crate::test_support::test_b5::finite(shift),
            direction: crate::test_support::test_b5::finite(direction),
            chart_scale: crate::test_support::test_b5::positive(chart_scale),
            slope: crate::test_support::test_b5::finite(0.0),
            phase: crate::test_support::test_b5::finite(0.0),
            reflected: None,
        }),
    };
    let mut members = test_loop_members(&[4, 8, 9], &[5, 6, 7]);
    members[0].controls[2] = -1;
    members[2].controls[2] = -1;
    let point_at = |angle: f64| {
        crate::test_support::test_b5::point([radius * angle.cos(), radius * angle.sin(), 0.0])
    };
    B5Graph {
        topology: crate::families::b5::graph::B5Topology {
            complete: true,
            faces: vec![B5Face {
                object_id: 1,
                surface: 2,
                loops: vec![3],
                terminal_control: None,
            }],
            loops: BTreeMap::from([(
                3,
                B5Loop {
                    object_id: 3,
                    members,
                    metadata: test_loop_metadata(),
                    surface: 2,
                },
            )]),
            chart_senses: BTreeMap::new(),
        },
        face_records: BTreeMap::new(),
        pcurves: BTreeMap::new(),
        opaque_pcurves: BTreeMap::from([
            (4, make_pcurve(4, [8.0, 16.0], 24.0, -1.0)),
            (8, make_pcurve(8, [16.0, 24.0], 0.0, 1.0)),
            (9, make_pcurve(9, [8.0, 24.0], 0.0, 1.0)),
        ]),
        implicit_pcurves: BTreeMap::new(),
        surfaces: BTreeMap::from([(2, sphere)]),
        surface_aliases: BTreeMap::new(),
        surface_copies: BTreeMap::new(),
        offset_surfaces: BTreeMap::new(),
        extrusion_surfaces: BTreeMap::new(),
        revolution_profiles: BTreeMap::new(),
        supported_surfaces: BTreeMap::new(),
        parameter_incidences: BTreeMap::new(),
        edges: BTreeMap::new(),
        vertex_incidence_links: BTreeMap::new(),
        vertices: crate::families::b5::graph::vertex_refs::B5Vertices::try_new(
            vec![point_at(1.0), point_at(2.0), point_at(3.0)],
            Vec::new(),
            BTreeMap::from([
                (5, [B5VertexRef::Raw(0), B5VertexRef::Raw(1)]),
                (6, [B5VertexRef::Raw(1), B5VertexRef::Raw(2)]),
                (7, [B5VertexRef::Raw(2), B5VertexRef::Raw(0)]),
            ]),
        )
        .expect("valid vertex bindings"),
        edge_parameter_incidences: BTreeMap::new(),
        vertex_residuals: BTreeMap::new(),
        vertex_gaps: BTreeMap::new(),
        profiles: BTreeMap::new(),
    }
}

#[test]
fn reversed_principal_sphere_great_circle_passes_neutral_validation() {
    let graph = great_circle_walk_on_a_sphere();
    let payload = UnknownId::mint("catia:test:unknown#catia:test-payload".to_string())
        .expect("identity grammar");
    let mut ir = CadIr::empty();
    crate::test_support::with_service_context(|ctx| {
        let mut admission = crate::admission::FamilyEntityAdmission::new(ctx);
        assert!(transfer(
            &mut ir,
            &mut AnnotationBuilder::new(),
            &graph,
            &payload,
            &mut crate::nurbs::LaneRefusals::new(),
            &mut admission,
        )
        .expect("transfer the B5 topology"));
    });
    let report = cadmpeg_check::validate::validate_neutral(&ir).expect("validate neutral model");
    let geometry_errors: Vec<_> = report
        .findings
        .iter()
        .filter(|finding| {
            matches!(
                finding.rule.as_str(),
                "geometry_consistency.pcurve-interval-runs-against-coedge"
                    | "geometry_consistency.pcurve-mapped-through-face-surface-misses"
            )
        })
        .map(|finding| (finding.rule.as_str(), finding.entity.as_deref()))
        .collect();
    assert_eq!(geometry_errors, Vec::<(&str, Option<&str>)>::new());
}

#[test]
fn a_face_on_a_sphere_without_an_outer_loop_is_withheld() {
    let mut graph = great_circle_walk_on_a_sphere();
    graph
        .topology
        .loops
        .get_mut(&3)
        .expect("required loop")
        .metadata
        .framing_controls[1] = B5FramingControl::Control03;
    let mut refusal = crate::nurbs::LaneRefusals::new();
    let transferred = crate::test_support::with_service_context(|ctx| {
        transfer(
            &mut CadIr::empty(),
            &mut AnnotationBuilder::new(),
            &graph,
            &UnknownId::mint("catia:test:unknown#catia:test-payload".to_string())
                .expect("identity grammar"),
            &mut refusal,
            &mut crate::admission::FamilyEntityAdmission::new(ctx),
        )
    })
    .expect("transfer the B5 topology");
    assert!(!transferred);
    assert_eq!(
        refusal
            .take_notes()
            .iter()
            .map(|note| note.code.local_code().to_owned())
            .collect::<Vec<_>>(),
        ["topology.b5-faces-withheld"]
    );
}

#[test]
fn a_pcurve_on_a_rolling_ball_without_a_width_is_withheld() {
    use cadmpeg_ir::geometry::blends::RollingBallJetStations;
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;

    let stream = crate::test_support::test_e5::e5_d8_rolling_ball_stream();
    let Some(ProceduralSurfaceDefinition::RollingBallJet(constant)) =
        crate::families::e5::records::e5_rolling_ball_jets(&stream)[0].definition()
    else {
        panic!("rolling-ball definition")
    };
    let mut stations = constant.stations().to_vec();
    let site = &mut stations[1].site;
    let center = site.center.get();
    for limit in [&mut site.first_limit, &mut site.second_limit] {
        let at = limit.get();
        *limit = crate::test_support::test_b5::point([
            2.0 * at.x - center.x,
            2.0 * at.y - center.y,
            2.0 * at.z - center.z,
        ]);
    }
    let definition = ProceduralSurfaceDefinition::RollingBallJet(
        RollingBallJetStations::from_parts(constant.degree(), stations)
            .expect("stations with two radii"),
    );
    let mut graph = walk_along_one_pcurve();
    graph.surfaces.insert(
        10,
        B5Surface::RollingBall {
            carrier_object_id: 10,
            definition: Box::new(definition),
        },
    );
    let (ir, notes) = transferred(&graph);
    assert_eq!(ir.geometry.faces.len(), 1);
    assert!(ir
        .geometry
        .coedges
        .iter()
        .all(|coedge| coedge.pcurves.is_empty()));
    assert!(notes
        .iter()
        .any(|note| note.code.local_code() == "geometry.pcurve-source-use-untransferred"));
}

#[test]
fn a_cone_reports_the_offset_construction_that_its_chart_does_not_state() {
    use crate::test_support::test_b5::{
        finite, finite_vector, frame, increasing, point, positive, unit,
    };
    use cadmpeg_ir::geometry::analytic::ConeSurface;

    let radial_angle = 0.25_f64;
    let cone = B5Surface::Cone {
        origin: point([0.0; 3]),
        frame: frame([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        direction_y: unit([0.0, 1.0, 0.0]),
        radial_angle: cadmpeg_ir::scalar::PositiveAngle::new(radial_angle).expect("angle"),
        reference_radius: finite(2.0),
        angular_range: increasing([-1.0, 1.0]),
        slant_range: increasing([0.0, 1.0]),
        slant_shift: finite(0.0),
        angular_scale: positive(1.0),
        angular_domain: increasing([-1.0, 1.0]),
        chart_scale: cadmpeg_ir::scalar::PositiveReal::ONE,
        surface: ConeSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
            cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
            2.0,
            1.0,
            std::f64::consts::FRAC_PI_2 - radial_angle,
        )
        .ok(),
    };
    let mut graph = walk_along_one_pcurve();
    graph.surfaces = BTreeMap::from([(10, cone.clone()), (11, cone)]);
    graph
        .pcurves
        .get_mut(&20)
        .expect("required pcurve")
        .control_points = vec![finite_vector([0.0, 0.0]), finite_vector([0.0, 1.0])];
    let (sine, cosine) = radial_angle.sin_cos();
    let vertex = |object_id, slant: f64| B5LogicalVertex {
        object_id,
        point: point([2.0 + slant * cosine, 0.0, slant * sine]),
    };
    graph.vertices = crate::families::b5::graph::vertex_refs::B5Vertices::try_new(
        Vec::new(),
        vec![vertex(50, 0.0), vertex(51, 0.5), vertex(52, 1.0)],
        graph.vertices.edges().clone(),
    )
    .expect("valid vertex bindings");
    graph.offset_surfaces.insert(
        10,
        B5OffsetSurface {
            object_id: 10,
            carrier_surface: 10,
            source_surface: 11,
            distance: finite(1.0),
            carrier_kind: B5OffsetCarrierKind::Cone,
            parameter_bounds: [increasing([-1.0, 1.0]), increasing([0.0, 1.0])],
        },
    );
    let (ir, notes) = transferred(&graph);
    assert!(ir.geometry.procedural_surfaces.is_empty());
    assert_eq!(
        notes
            .iter()
            .filter(|note| note.code
                == crate::loss::CatiaLossCode::GeometryB5ConeOffsetNotTransferred.kind())
            .count(),
        1
    );
}

#[test]
fn supports_with_one_pair_of_ends_and_different_paths_do_not_agree() {
    use crate::families::b5::transfer::edges::{b5_supports_agree, SupportLifts};
    use crate::families::b5::transfer::SurfacePlan;
    use crate::test_support::test_b5::finite_pair;
    use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs};
    use cadmpeg_ir::math::{Point2, Vector3};

    let surfaces = BTreeMap::from([(
        1,
        SurfacePlan {
            geometry: crate::test_support::test_geometry::plane(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            ),
            procedure: None,
        },
    )]);
    let range = finite_pair([0.0, 1.0]);
    let arch = |height: f64| {
        let nurbs = PcurveNurbs::from_lanes(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![
                Point2::new(0.0, 0.0),
                Point2::new(0.5, height),
                Point2::new(1.0, 0.0),
            ],
            None,
            false,
        )
        .expect("pcurve");
        (PcurveGeometry::Nurbs { nurbs }, false, range)
    };
    let pcurves = BTreeMap::from([(1, arch(0.0)), (2, arch(1.0e-6)), (3, arch(1.0))]);
    let agree = |other| {
        crate::test_support::with_service_context(|ctx| {
            let lifts = SupportLifts::new(ctx, &surfaces, &pcurves);
            b5_supports_agree(&lifts, &[(1, 1, range), (1, other, range)])
        })
        .expect("lift the supports")
    };
    assert_eq!([2, 3].map(agree), [true, false]);
}

#[test]
fn conflicting_helix_edge_keeps_body_and_drops_edge_curve() {
    use crate::test_support::test_b5::{finite, finite_lane, finite_vector, increasing, point};
    use cadmpeg_ir::scalar::OrthonormalFrame3;

    let cylinder = |ref_dir: [f64; 3]| B5Surface::Cylinder {
        origin: point([0.0, 0.0, 0.0]),
        frame: OrthonormalFrame3::from_units(
            crate::test_support::test_b5::unit([0.0, 0.0, 1.0]),
            crate::test_support::test_b5::unit(ref_dir),
        )
        .expect("frame"),
        radius: cadmpeg_ir::scalar::PositiveLength::new(1.0).expect("radius"),
        u_range: increasing([-10.0, 10.0]),
        v_range: increasing([-10.0, 10.0]),
        angular_scale: finite(1.0),
        chart_origin: finite(0.0),
        chart_scale: cadmpeg_ir::scalar::PositiveReal::ONE,
    };
    let slanted = |id: u32, surface: u32, start_u: f64, end_u: f64| B5Pcurve {
        object_id: id,
        surface,
        degree: 1,
        distinct_knots: finite_lane(&[0.0, 1.0]),
        multiplicities: vec![2, 2],
        control_points: vec![finite_vector([start_u, 0.0]), finite_vector([end_u, 1.0])],
        weights: None,
        parameter_range: None,
        parameterization: B5PcurveParameterization::Native,
        class_21_suffix_scalar: None,
        lifted_endpoints: None,
    };
    let vertical = |id: u32, surface: u32, u: f64| B5Pcurve {
        object_id: id,
        surface,
        degree: 1,
        distinct_knots: finite_lane(&[0.0, 1.0]),
        multiplicities: vec![2, 2],
        control_points: vec![finite_vector([u, 1.0]), finite_vector([u, 0.0])],
        weights: None,
        parameter_range: None,
        parameterization: B5PcurveParameterization::Native,
        class_21_suffix_scalar: None,
        lifted_endpoints: None,
    };
    let theta = std::f64::consts::TAU;
    let p0 = [1.0, 0.0, 0.0];
    let p1 = [1.0, 0.0, 1.0];
    let graph = B5Graph {
        topology: crate::families::b5::graph::B5Topology {
            complete: true,
            faces: vec![
                B5Face {
                    object_id: 1,
                    surface: 10,
                    loops: vec![2],
                    terminal_control: None,
                },
                B5Face {
                    object_id: 3,
                    surface: 11,
                    loops: vec![4],
                    terminal_control: None,
                },
            ],
            loops: BTreeMap::from([
                (
                    2,
                    B5Loop {
                        object_id: 2,
                        members: test_loop_members(&[20, 22], &[30, 31]),
                        metadata: test_loop_metadata(),
                        surface: 10,
                    },
                ),
                (
                    4,
                    B5Loop {
                        object_id: 4,
                        members: test_loop_members(&[21, 23], &[30, 31]),
                        metadata: test_loop_metadata(),
                        surface: 11,
                    },
                ),
            ]),
            chart_senses: BTreeMap::new(),
        },
        face_records: BTreeMap::new(),
        pcurves: BTreeMap::from([
            (20, slanted(20, 10, 0.0, theta)),
            (
                21,
                slanted(
                    21,
                    11,
                    -std::f64::consts::FRAC_PI_2,
                    theta - std::f64::consts::FRAC_PI_2,
                ),
            ),
            (22, vertical(22, 10, 0.0)),
            (23, vertical(23, 11, -std::f64::consts::FRAC_PI_2)),
        ]),
        opaque_pcurves: BTreeMap::new(),
        implicit_pcurves: BTreeMap::new(),
        surfaces: BTreeMap::from([
            (10, cylinder([1.0, 0.0, 0.0])),
            (11, cylinder([0.0, 1.0, 0.0])),
        ]),
        surface_aliases: BTreeMap::new(),
        surface_copies: BTreeMap::new(),
        offset_surfaces: BTreeMap::new(),
        extrusion_surfaces: BTreeMap::new(),
        revolution_profiles: BTreeMap::new(),
        supported_surfaces: BTreeMap::new(),
        parameter_incidences: BTreeMap::from([
            (
                40,
                B5ParameterIncidence {
                    object_id: 40,
                    lanes: vec![
                        B5IncidenceLane {
                            curve: 20,
                            parameter: finite(0.0),
                            control: 0,
                        },
                        B5IncidenceLane {
                            curve: 21,
                            parameter: finite(0.0),
                            control: 0,
                        },
                        B5IncidenceLane {
                            curve: 22,
                            parameter: finite(1.0),
                            control: 0,
                        },
                        B5IncidenceLane {
                            curve: 23,
                            parameter: finite(1.0),
                            control: 0,
                        },
                    ],
                },
            ),
            (
                41,
                B5ParameterIncidence {
                    object_id: 41,
                    lanes: vec![
                        B5IncidenceLane {
                            curve: 20,
                            parameter: finite(1.0),
                            control: 0,
                        },
                        B5IncidenceLane {
                            curve: 21,
                            parameter: finite(1.0),
                            control: 0,
                        },
                        B5IncidenceLane {
                            curve: 22,
                            parameter: finite(0.0),
                            control: 0,
                        },
                        B5IncidenceLane {
                            curve: 23,
                            parameter: finite(0.0),
                            control: 0,
                        },
                    ],
                },
            ),
        ]),
        vertex_incidence_links: BTreeMap::new(),
        vertices: crate::families::b5::graph::vertex_refs::B5Vertices::try_new(
            Vec::new(),
            vec![
                B5LogicalVertex {
                    object_id: 50,
                    point: point(p0),
                },
                B5LogicalVertex {
                    object_id: 51,
                    point: point(p1),
                },
            ],
            BTreeMap::from([
                (30, [B5VertexRef::Logical(0), B5VertexRef::Logical(1)]),
                (31, [B5VertexRef::Logical(1), B5VertexRef::Logical(0)]),
            ]),
        )
        .expect("vertices"),
        edges: BTreeMap::new(),
        edge_parameter_incidences: BTreeMap::from([(30, [40, 41]), (31, [41, 40])]),
        vertex_residuals: BTreeMap::new(),
        vertex_gaps: BTreeMap::new(),
        profiles: BTreeMap::new(),
    };
    let mut ir = CadIr::empty();
    let mut annotations = AnnotationBuilder::new();
    let mut refusal = crate::nurbs::LaneRefusals::new();
    let payload = UnknownId::mint("catia:payload:unknown#test".to_string()).expect("id");
    let emitted = crate::test_support::with_service_context(|ctx| {
        let mut admission = crate::admission::FamilyEntityAdmission::new(ctx);
        transfer(
            &mut ir,
            &mut annotations,
            &graph,
            &payload,
            &mut refusal,
            &mut admission,
        )
    })
    .expect("transfer");
    assert!(emitted, "conflicting helix edge must not refuse the body");
}
