// SPDX-License-Identifier: Apache-2.0

use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU32;

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::analytic::{CircleCurve, EllipseCurve, LineCurve};
use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::CurveId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::IncreasingParameterInterval;
use cadmpeg_ir::AnnotationBuilder;

use super::super::{
    transfer_native_brep, BrepTransferDiagnostics, NativeBrepInputs, NativeCurveEvidence,
};
use crate::container::ContainerScan;
use crate::curve::{CurveTopologyRow, PcurveEndpoints};
use crate::topology::{HalfEdge, HalfEdgeId, HalfEdgeVertexIncidence, Side, TopologicalVertex};

const FACE: u32 = 5;

/// One boundary edge of the face on the plane `z = 0`.
#[derive(Clone)]
struct BoundaryEdge {
    curve: u32,
    ends: [[f64; 2]; 2],
    geometry: SolvedCurveGeometry,
    range: Option<[f64; 2]>,
}

fn line_edge(curve: u32, ends: [[f64; 2]; 2]) -> BoundaryEdge {
    let [start, end] = ends;
    BoundaryEdge {
        curve,
        ends,
        geometry: SolvedCurveGeometry::Line(
            LineCurve::try_new(
                Point3::new(start[0], start[1], 0.0),
                Vector3::new(end[0] - start[0], end[1] - start[1], 0.0)
                    .unit()
                    .expect("line direction"),
            )
            .expect("line"),
        ),
        range: None,
    }
}

fn arc_edge(curve: u32, center: [f64; 2], radius: f64, range: [f64; 2]) -> BoundaryEdge {
    BoundaryEdge {
        curve,
        ends: range.map(|angle| {
            [
                center[0] + radius * angle.cos(),
                center[1] + radius * angle.sin(),
            ]
        }),
        geometry: SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                Point3::new(center[0], center[1], 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                radius,
            )
            .expect("circle"),
        ),
        range: Some(range),
    }
}

fn closed_lines(first_curve: u32, points: &[[f64; 2]]) -> Vec<BoundaryEdge> {
    (first_curve..)
        .zip(points)
        .zip(points.iter().cycle().skip(1))
        .map(|((curve, start), end)| line_edge(curve, [*start, *end]))
        .collect()
}

struct PlanarFace {
    scan: ContainerScan<'static>,
    ir: CadIr,
}

impl PlanarFace {
    /// A face with one loop for each list of edges. Hidden boundaries take
    /// their curve rows and their curves from the nonvisible section.
    fn new(loops: &[Vec<BoundaryEdge>], hidden: bool) -> Self {
        let mut scan = crate::test_support::empty_container_scan();
        scan.framing.declared_body_count = Some(1);
        scan.surfaces.rows.push(crate::test_support::surface_row(
            FACE,
            crate::surface::SurfaceKind::Plane,
            0,
            0,
        ));
        let mut ir = CadIr::empty();
        ir.geometry
            .surfaces
            .push(crate::test_support::xy_plane_surface(FACE));
        let namespace = if hidden { "novisgeom" } else { "visibgeom" };
        let mut rows = Vec::new();
        let mut vertex = 1_u32;
        for edges in loops {
            let first_vertex = vertex;
            let count = u32::try_from(edges.len()).expect("small loop");
            for (index, edge) in (0..count).zip(edges) {
                let [start, end] =
                    [index, (index + 1) % count].map(|position| first_vertex + position);
                let side = |side| HalfEdgeId {
                    curve_id: edge.curve,
                    side,
                };
                rows.push(CurveTopologyRow {
                    directions: [0x01, 0xf6],
                    faces: [NonZeroU32::new(FACE), None],
                    ..crate::test_support::curve_topology_row(edge.curve, 0, [FACE, 6])
                });
                scan.curves.pcurves.push(PcurveEndpoints {
                    curve_id: edge.curve,
                    faces: [NonZeroU32::new(FACE), None],
                    face_0_endpoints: edge.ends,
                    face_1_endpoints: [[0.0; 2]; 2],
                    offset: 0,
                });
                for (id, face_id) in [(Side::Zero, NonZeroU32::new(FACE)), (Side::One, None)] {
                    scan.topology.half_edges.push(HalfEdge {
                        id: side(id),
                        face_id,
                        next: None,
                    });
                }
                scan.topology.vertices.push(
                    TopologicalVertex::new_for_test(start, vec![side(Side::Zero)]).expect("vertex"),
                );
                for (id, from, to) in [(Side::Zero, start, end), (Side::One, end, start)] {
                    scan.topology
                        .half_edge_vertex_incidence
                        .push(HalfEdgeVertexIncidence {
                            half_edge: side(id),
                            start_vertex_id: NonZeroU32::new(from).expect("vertex"),
                            end_vertex_id: NonZeroU32::new(to),
                        });
                }
                ir.geometry.curves.push(Curve {
                    parameter_range: edge
                        .range
                        .map(|range| IncreasingParameterInterval::new(range).expect("range")),
                    ..Curve::new(
                        CurveId::mint(format!("creo:{namespace}:curve#{}", edge.curve))
                            .expect("identity grammar"),
                        CurveGeometry::Solved(edge.geometry.clone()),
                    )
                });
            }
            vertex += count;
            scan.topology.loops.push(crate::test_support::closed_loop(
                NonZeroU32::new(FACE),
                edges
                    .iter()
                    .map(|edge| HalfEdgeId {
                        curve_id: edge.curve,
                        side: Side::Zero,
                    })
                    .collect(),
            ));
        }
        scan.topology.face_components.push(
            crate::topology::FaceComponent::new_for_test(
                vec![FACE],
                loops.iter().flatten().map(|edge| edge.curve).collect(),
            )
            .expect("component"),
        );
        if hidden {
            scan.curves.scoped_nonvisible_topology_rows = rows;
        } else {
            scan.curves.topology_rows = rows;
        }
        Self { scan, ir }
    }

    fn transfer(
        &mut self,
    ) -> (
        BrepTransferDiagnostics,
        Vec<cadmpeg_ir::report::loss::LossNote>,
    ) {
        let mut losses = Vec::new();
        let carrier_state = crate::decode::analytic::carriers::PlacedCarrierState::new(&self.scan)
            .expect("carrier state");
        let counts = crate::decode::with_service_context(|ctx| {
            transfer_native_brep(
                ctx,
                &self.scan,
                &mut self.ir,
                &mut AnnotationBuilder::new(),
                NativeBrepInputs {
                    carriers: &carrier_state,
                    derived_intersections: &BTreeSet::new(),
                    nurbs_endpoints: &BTreeSet::new(),
                },
                &mut losses,
                &mut crate::decode::source_carriers::SourceUnitCarriers::default(),
            )
        })
        .expect("transfer the planar face");
        (counts.diagnostics, losses)
    }
}

#[test]
fn hidden_boundary_curves_bound_a_face_as_visible_ones_do() {
    let half = |curve, reference: f64| BoundaryEdge {
        curve,
        ends: [[2.0 * reference, 0.0], [-2.0 * reference, 0.0]],
        geometry: SolvedCurveGeometry::Ellipse(
            EllipseCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(reference, 0.0, 0.0),
                2.0,
                1.0,
            )
            .expect("ellipse"),
        ),
        range: Some([0.0, std::f64::consts::PI]),
    };
    for hidden in [false, true] {
        let mut face = PlanarFace::new(&[vec![half(10, 1.0), half(11, -1.0)]], hidden);
        let (diagnostics, _) = face.transfer();
        assert_eq!(diagnostics.admitted_face_count, 1, "hidden: {hidden}");
        assert_eq!(face.ir.geometry.coedges.len(), 2, "hidden: {hidden}");
        assert!(
            face.ir
                .geometry
                .coedges
                .iter()
                .all(|coedge| coedge.pcurves.len() == 1),
            "hidden: {hidden}"
        );
    }
}

#[test]
fn hidden_bounded_arcs_must_prove_the_same_circle_as_visible_ones() {
    let loops = [[1, 2, 3, 4].as_slice(), [5, 6].as_slice()].map(|curves| {
        crate::test_support::closed_loop(
            NonZeroU32::new(FACE),
            curves
                .iter()
                .map(|curve_id| HalfEdgeId {
                    curve_id: *curve_id,
                    side: Side::Zero,
                })
                .collect(),
        )
    });
    let outer = [[-5.0, -3.0], [5.0, -3.0], [5.0, 3.0], [-5.0, 3.0]];
    let polygons = [outer.to_vec(), vec![[1.0, 0.0], [-1.0, 0.0]]];
    let surface = cadmpeg_ir::geometry::SurfaceGeometry::Solved(
        crate::test_support::plane_geometry([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
    );
    let carriers = crate::decode::source_carriers::SourceUnitCarriers::default();
    for namespace in ["visibgeom", "novisgeom"] {
        let mut edges = closed_lines(1, &outer);
        edges.extend(
            [5, 6]
                .map(|curve| arc_edge(curve, [0.0, 0.0], 1.0, [0.0, std::f64::consts::FRAC_PI_2])),
        );
        let curves: Vec<_> = edges
            .into_iter()
            .map(|edge| Curve {
                parameter_range: edge
                    .range
                    .map(|range| IncreasingParameterInterval::new(range).expect("range")),
                ..Curve::new(
                    CurveId::mint(format!("creo:{namespace}:curve#{}", edge.curve))
                        .expect("identity grammar"),
                    CurveGeometry::Solved(edge.geometry),
                )
            })
            .collect();
        assert!(
            super::super::ordered_polygon_circle_loops(
                &[&loops[0], &loops[1]],
                &polygons,
                &surface,
                NativeCurveEvidence {
                    model_curves: &curves,
                    curve_positions:
                        &crate::uniqueness::NumberedIdentityPositions::new_with_prefixes(
                            curves.iter().map(|curve| curve.id.as_str()),
                            &["creo:visibgeom:curve#", "creo:novisgeom:curve#"],
                        ),
                    source_carriers: &carriers,
                },
            )
            .is_none(),
            "two quarter arcs close no circle in {namespace}"
        );
    }
}

#[test]
fn two_stored_readings_of_one_pcurve_leave_the_coedge_the_projected_one() {
    let mut face = PlanarFace::new(
        &[closed_lines(10, &[[0.0, 0.0], [4.0, 0.0], [0.0, 3.0]])],
        false,
    );
    let mut second = face.scan.curves.pcurves[0].clone();
    second.face_0_endpoints[1][0] += 1.0e-10;
    face.scan.curves.pcurves.push(second);
    let (diagnostics, _) = face.transfer();
    assert_eq!(diagnostics.admitted_face_count, 1);
    let uses: BTreeMap<_, _> = face
        .ir
        .geometry
        .coedges
        .iter()
        .map(|coedge| (coedge.edge.as_str(), coedge.pcurves.len()))
        .collect();
    assert_eq!(
        uses,
        BTreeMap::from([
            ("creo:visibgeom:edge#10", 1),
            ("creo:visibgeom:edge#11", 1),
            ("creo:visibgeom:edge#12", 1),
        ])
    );
}

#[test]
fn unsampled_arc_that_bulges_over_a_loop_does_not_separate_from_it() {
    let bulge = [
        arc_edge(10, [0.0, 0.0], 3.0, [0.0, std::f64::consts::PI]),
        line_edge(11, [[-3.0, 0.0], [0.0, -2.0]]),
        line_edge(12, [[0.0, -2.0], [3.0, 0.0]]),
    ];
    for (height, regions) in [(1.0, None), (4.0, Some(2))] {
        let mut face = PlanarFace::new(
            &[
                bulge.to_vec(),
                closed_lines(
                    20,
                    &[
                        [-0.5, height],
                        [0.5, height],
                        [0.5, height + 3.0],
                        [-0.5, height + 3.0],
                    ],
                ),
            ],
            false,
        );
        let (diagnostics, _) = face.transfer();
        assert_eq!(
            (diagnostics.admitted_face_count == 1).then_some(face.ir.geometry.faces.len()),
            regions,
            "loop at {height}"
        );
    }
}

#[test]
fn hole_circle_with_an_interval_from_its_samples_carries_no_interval_loss() {
    let mut face = PlanarFace::new(
        &[vec![
            arc_edge(10, [0.0, 0.0], 3.0, [0.0, std::f64::consts::PI]),
            line_edge(11, [[-3.0, 0.0], [0.0, -2.0]]),
            line_edge(12, [[0.0, -2.0], [3.0, 0.0]]),
        ]],
        false,
    );
    face.scan
        .features
        .rows
        .push(crate::feature::rows::FeatureRow {
            feature_id: 50,
            root_schema_class: Some(crate::feature::schema::SchemaClass::Hole),
            stream_offset: 0,
            body: vec![0; 2].try_into().expect("row body"),
            body_offset: 0,
            offset: 0,
        });
    let row = &mut face.scan.curves.topology_rows[0];
    row.feature_id = 50;
    row.faces[1] = NonZeroU32::new(6);
    face.ir
        .geometry
        .surfaces
        .push(crate::test_support::model_surface(
            6,
            cadmpeg_ir::geometry::SolvedSurfaceGeometry::Sphere(
                cadmpeg_ir::geometry::analytic::SphereSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    3.0,
                )
                .expect("sphere"),
            ),
        ));
    face.scan
        .curves
        .two_chart_pcurves
        .push(crate::curve::TwoChartPcurveSamples {
            curve_id: 10,
            faces: [FACE, 6],
            samples: [0.0, 0.25, 0.5, 0.75, 1.0]
                .map(|turn: f64| turn * std::f64::consts::PI)
                .map(|angle| [[3.0 * angle.cos(), 3.0 * angle.sin()], [angle, 0.0]])
                .to_vec(),
            offset: 0,
        });
    let (_, losses) = face.transfer();
    let edge = face
        .ir
        .geometry
        .edges
        .iter()
        .find(|edge| edge.id.as_str() == "creo:visibgeom:edge#10")
        .expect("circle edge");
    assert!(edge.carrier.param_range().is_some());
    assert!(!losses
        .iter()
        .any(|loss| loss.code == crate::loss::CreoLossCode::HoleCircleIntervalUnresolved.kind()));
}

/// The two half circles of a loop, run counterclockwise or clockwise.
fn circle_loop(first_curve: u32, radius: f64, clockwise: bool) -> Vec<BoundaryEdge> {
    const HALF: f64 = std::f64::consts::PI;
    let mut halves = [[0.0, HALF], [HALF, 2.0 * HALF]];
    if clockwise {
        halves.reverse();
    }
    let mut edges: Vec<_> = (first_curve..)
        .zip(halves)
        .map(|(curve, range)| arc_edge(curve, [0.0; 2], radius, range))
        .collect();
    if clockwise {
        for edge in &mut edges {
            edge.ends.reverse();
        }
    }
    edges
}

#[test]
fn a_disc_inside_a_hole_is_a_face_of_its_own() {
    for stored_ranges in [true, false] {
        let mut circles = [(10, 3.0, false), (20, 2.0, true), (30, 1.0, false)]
            .map(|(curve, radius, clockwise)| circle_loop(curve, radius, clockwise));
        if !stored_ranges {
            for edge in circles.iter_mut().flatten() {
                edge.range = None;
            }
        }
        let mut face = PlanarFace::new(&circles, false);
        face.transfer();
        let mut loops: Vec<_> = face
            .ir
            .geometry
            .faces
            .iter()
            .map(|face| face.loops.stated().count())
            .collect();
        loops.sort_unstable();
        assert_eq!(loops, [1, 2], "stored ranges: {stored_ranges}");
    }
}

#[test]
fn an_unstated_arc_keeps_the_face_and_charges_one_edge_loss() {
    use crate::loss::CreoLossCode;
    use std::f64::consts::PI;

    for sampled in [false, true] {
        let mut arc = arc_edge(10, [0.0; 2], 2.0, [0.0, PI]);
        arc.range = None;
        let mut face = PlanarFace::new(
            &[vec![
                arc,
                line_edge(11, [[-2.0, 0.0], [0.0, -2.0]]),
                line_edge(12, [[0.0, -2.0], [2.0, 0.0]]),
            ]],
            false,
        );
        face.scan.curves.pcurves.retain(|path| path.curve_id != 10);
        if sampled {
            face.scan
                .curves
                .cap_chart_pcurves
                .push(crate::curve::TwoChartPcurveSamples {
                    curve_id: 10,
                    faces: [FACE, 0],
                    samples: vec![
                        [[2.0, 0.0], [0.0; 2]],
                        [[0.0, 2.0], [0.0; 2]],
                        [[-2.0, 0.0], [0.0; 2]],
                    ],
                    offset: 0,
                });
        }
        let (_, losses) = face.transfer();
        assert_eq!(face.ir.geometry.faces.len(), 1);
        let edge = face
            .ir
            .geometry
            .edges
            .iter()
            .find(|edge| edge.id.as_str() == "creo:visibgeom:edge#10")
            .expect("arc edge");
        assert_eq!(edge.param_range().is_some(), sampled);
        assert_eq!(
            losses
                .iter()
                .filter(|loss| {
                    loss.code == CreoLossCode::ConicIntervalUnresolved.kind()
                        && loss.is_about(&edge.id)
                })
                .count(),
            usize::from(!sampled)
        );
        assert_eq!(
            losses
                .iter()
                .filter(|loss| {
                    loss.code == CreoLossCode::ConicIntervalSingleChart.kind()
                        && loss.is_about(&edge.id)
                })
                .count(),
            usize::from(sampled)
        );
    }
}

#[test]
fn an_existing_middle_sample_range_precedes_conflicting_cap_samples() {
    use std::f64::consts::PI;

    let mut results = Vec::new();
    for conflicting in [false, true] {
        let mut face = PlanarFace::new(
            &[vec![
                arc_edge(10, [0.0; 2], 2.0, [0.0, PI]),
                line_edge(11, [[-2.0, 0.0], [0.0, -2.0]]),
                line_edge(12, [[0.0, -2.0], [2.0, 0.0]]),
            ]],
            false,
        );
        face.ir
            .geometry
            .surfaces
            .push(crate::test_support::xy_plane_surface(6));
        let path = crate::curve::TwoChartPcurveSamples {
            curve_id: 10,
            faces: [FACE, 6],
            samples: vec![[[2.0, 0.0]; 2], [[0.0, 2.0]; 2], [[-2.0, 0.0]; 2]],
            offset: 0,
        };
        face.scan.curves.two_chart_pcurves.push(path.clone());
        if conflicting {
            let mut opposite = path;
            opposite
                .samples
                .get_mut(1)
                .expect("interior")
                .iter_mut()
                .for_each(|point| point[1] = -2.0);
            face.scan.curves.cap_chart_pcurves.push(opposite);
        }
        let (_, losses) = face.transfer();
        assert!(!losses
            .iter()
            .any(|loss| loss.code == crate::loss::CreoLossCode::ConicIntervalSingleChart.kind()));
        let edge = face
            .ir
            .geometry
            .edges
            .iter()
            .find(|edge| edge.id.as_str() == "creo:visibgeom:edge#10")
            .expect("arc edge");
        let range = edge.param_range().expect("main middle-sample range").get();
        assert!((range[1] - range[0] - PI).abs() < 1.0e-9);
        results.push(range);
    }
    assert_eq!(results[0], results[1]);
}

#[test]
fn a_loop_of_straight_sides_that_crosses_itself_keeps_the_face_with_a_loss() {
    use crate::loss::CreoLossCode;

    let crossed = [[0.0, 0.0], [20.0, 20.0], [20.0, 0.0], [0.0, 14.0]];
    let simple = [[0.0, 0.0], [20.0, 0.0], [20.0, 20.0], [0.0, 14.0]];
    for (points, losses_expected) in [(crossed, 1), (simple, 0)] {
        let mut face = PlanarFace::new(&[closed_lines(10, &points)], false);
        let (_, losses) = face.transfer();
        assert_eq!(face.ir.geometry.faces.len(), 1);
        assert_eq!(
            losses
                .iter()
                .filter(|loss| loss.code == CreoLossCode::TopologyLoopCrossesItself.kind())
                .count(),
            losses_expected
        );
    }
}
