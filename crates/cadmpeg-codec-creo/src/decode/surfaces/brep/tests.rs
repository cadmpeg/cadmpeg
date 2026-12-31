// SPDX-License-Identifier: Apache-2.0

use crate::test_support::{model_surface, plane_geometry, surface_row};
use cadmpeg_core::serde_erase::json;
use cadmpeg_test_support::bytes::push_fields;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, SurfaceId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::AnnotationBuilder;

use super::{
    admitted_face_components, component_is_closed, is_neutral_face_reference,
    legacy_body_ownership_is_unambiguous, native_parameter_loop_polygon,
    ordered_native_parameter_face_loops, split_neutral_component_shells, transfer_native_brep,
    BrepFaceCandidateIndexes, BrepTransferDiagnostics, FaceAdmissionDetail, FaceAdmissionRejection,
    NativeBrepInputs, NativeCurveEvidence, NativePcurveCandidates, NativeSurfaceNamespaces,
    NeutralShellSpec,
};

mod body_index;
mod carrier_shells;
mod chart_hole_order;
mod chord_arc;
mod component_topology;
mod disjoint_regions;
mod eligible_index;
mod face_references;
mod loop_ring;
mod planar_face_transfer;
mod polar_paths;
mod ruled_faces;
mod ruling_slits;
mod semicircle;
mod split_shells;
mod stated_paths;
mod stated_regions;

fn wire_shell(faces: &[u32], wire_curves: &[u32]) -> NeutralShellSpec {
    NeutralShellSpec {
        faces: faces.iter().copied().map(Into::into).collect(),
        wire_curves: wire_curves.iter().copied().collect(),
    }
}

fn face_candidate_scan() -> crate::container::ContainerScan<'static> {
    let mut scan = crate::test_support::empty_container_scan();
    scan.framing.layout = crate::container::Layout::Nd;
    scan.topology.loops.push(crate::test_support::closed_loop(
        std::num::NonZeroU32::new(5),
        vec![crate::topology::HalfEdgeId {
            curve_id: 10,
            side: crate::topology::Side::Zero,
        }],
    ));
    scan.curves
        .topology_rows
        .push(crate::curve::CurveTopologyRow {
            id: 10,
            type_byte: 0,
            feature_id: 1,
            directions: [1, 0xf6],
            faces: [std::num::NonZeroU32::new(5), None],
            next_edges: [10, 0],
            offset: 0,
        });
    scan
}

fn native_parameter_loop_polygon_service(
    lp: &crate::topology::Loop,
    face_id: u32,
    surface: &SurfaceGeometry,
    incidence: &BTreeMap<crate::topology::HalfEdgeId, &crate::topology::HalfEdgeVertexIncidence>,
    solved_vertices: &BTreeMap<u32, [f64; 3]>,
    native_pcurves: &super::NativePcurveCandidates,
    curve_evidence: NativeCurveEvidence<'_>,
) -> Option<Vec<[f64; 2]>> {
    crate::decode::with_service_context(|ctx| {
        native_parameter_loop_polygon(
            ctx,
            lp,
            &super::FaceBoundary {
                face_id,
                surface,
                incidence,
                vertices: solved_vertices,
                native_pcurves,
                chart_paths: &crate::curve::ChartPaths::default(),
                curves: curve_evidence,
            },
        )
    })
    .expect("build the native parameter loop polygon")
    .map(|stored| stored.polygon)
}

fn ordered_native_parameter_face_loops_service<'a>(
    loops: &[&'a crate::topology::Loop],
    face_id: u32,
    surface: &SurfaceGeometry,
    incidence: &BTreeMap<crate::topology::HalfEdgeId, &crate::topology::HalfEdgeVertexIncidence>,
    solved_vertices: &BTreeMap<u32, [f64; 3]>,
    native_pcurves: &super::NativePcurveCandidates,
    curve_evidence: NativeCurveEvidence<'_>,
) -> Option<Vec<&'a crate::topology::Loop>> {
    crate::decode::with_service_context(|ctx| {
        ordered_native_parameter_face_loops(
            ctx,
            loops,
            &super::FaceBoundary {
                face_id,
                surface,
                incidence,
                vertices: solved_vertices,
                native_pcurves,
                chart_paths: &crate::curve::ChartPaths::default(),
                curves: curve_evidence,
            },
        )
    })
    .expect("order the native parameter face loops")
}

#[test]
fn face_admission_diagnostics_record_unresolved_boundary_operands() {
    let resolved = crate::topology::HalfEdgeId {
        curve_id: 10,
        side: crate::topology::Side::Zero,
    };
    let unresolved = crate::topology::HalfEdgeId {
        curve_id: 11,
        side: crate::topology::Side::One,
    };
    let loop_record =
        crate::test_support::closed_loop(std::num::NonZeroU32::new(5), vec![resolved, unresolved]);
    let resolved_binding = crate::topology::HalfEdgeVertexIncidence {
        half_edge: resolved,
        start_vertex_id: std::num::NonZeroU32::new(1).expect("one-based vertex fixture"),
        end_vertex_id: std::num::NonZeroU32::new(2),
    };
    let unresolved_binding = crate::topology::HalfEdgeVertexIncidence {
        half_edge: unresolved,
        start_vertex_id: std::num::NonZeroU32::new(3).expect("one-based vertex fixture"),
        end_vertex_id: std::num::NonZeroU32::new(4),
    };
    let incidence = BTreeMap::from([
        (resolved, &resolved_binding),
        (unresolved, &unresolved_binding),
    ]);
    let detail = {
        FaceAdmissionDetail::unresolved_boundary(
            5,
            &[&loop_record],
            &BTreeMap::from([(10, [1, 2])]),
            &incidence,
        )
    };

    assert_eq!(detail.face_id, 5);
    assert_eq!(detail.boundary_half_edges, vec![unresolved]);
    assert_eq!(detail.vertex_ids, vec![3, 4]);

    let mut diagnostics = BrepTransferDiagnostics::default();
    diagnostics.reject_face_with_detail(FaceAdmissionRejection::UnresolvedBoundaryVertices, detail);
    let (count, samples) = diagnostics.evidence(FaceAdmissionRejection::UnresolvedBoundaryVertices);
    let samples = samples.collect::<Vec<_>>();
    assert_eq!(count, 1);
    assert_eq!(
        samples
            .iter()
            .map(|detail| detail.face_id)
            .collect::<Vec<_>>(),
        vec![5]
    );
    assert_eq!(samples.len(), 1);
    assert_eq!(samples[0].boundary_half_edges, vec![unresolved]);
    assert_eq!(samples[0].vertex_ids, vec![3, 4]);
}

#[test]
fn legacy_brep_admission_retains_components_with_eligible_visible_faces() {
    let mut scan = crate::test_support::empty_container_scan();
    scan.framing.layout = crate::test_support::legacy_layout();
    scan.surfaces
        .rows
        .push(surface_row(5, crate::surface::SurfaceKind::Plane, 0, 0));
    scan.topology.face_components = vec![
        crate::topology::FaceComponent::new_for_test(vec![1], vec![10])
            .expect("valid component fixture"),
        crate::topology::FaceComponent::new_for_test(vec![5], vec![11])
            .expect("valid component fixture"),
        crate::topology::FaceComponent::new_for_test(vec![1, 5], vec![12])
            .expect("valid component fixture"),
    ];

    assert_eq!(
        admitted_face_components(&scan, &BTreeSet::from([5]))
            .into_iter()
            .cloned()
            .collect::<Vec<_>>(),
        vec![
            crate::topology::FaceComponent::new_for_test(vec![5], vec![11])
                .expect("valid component fixture"),
            crate::topology::FaceComponent::new_for_test(vec![1, 5], vec![12])
                .expect("valid component fixture"),
        ]
    );

    let all_components = scan.topology.face_components.clone();
    scan.framing.layout = crate::container::Layout::Nd;
    assert_eq!(
        admitted_face_components(&scan, &BTreeSet::new())
            .into_iter()
            .cloned()
            .collect::<Vec<_>>(),
        all_components
    );

    scan.framing.layout = crate::test_support::legacy_layout();
    assert!(!legacy_body_ownership_is_unambiguous(&scan, 2));
    assert!(legacy_body_ownership_is_unambiguous(&scan, 1));
    scan.framing.declared_body_count = Some(2);
    assert!(legacy_body_ownership_is_unambiguous(&scan, 2));
}

#[test]
fn legacy_brep_admission_excludes_nonvisible_face_references() {
    let mut scan = crate::test_support::empty_container_scan();
    scan.framing.layout = crate::test_support::legacy_layout();
    scan.surfaces
        .rows
        .push(surface_row(5, crate::surface::SurfaceKind::Plane, 0, 0));
    scan.surfaces
        .nonvisible_rows
        .push(surface_row(7, crate::surface::SurfaceKind::Plane, 0, 0));

    let neutral = |scan: &crate::container::ContainerScan, face_id| {
        is_neutral_face_reference(scan, &NativeSurfaceNamespaces::new(scan), face_id)
    };
    assert!(neutral(&scan, 5));
    assert!(!neutral(&scan, 7));

    scan.framing.layout = crate::container::Layout::Nd;
    assert!(!neutral(&scan, 7));
}

#[test]
fn partitions_face_shells_and_retains_unattached_wire_curves() {
    let faces = [1.into(), 2.into(), 3.into()];
    let face_vertices = BTreeMap::from([
        (1.into(), BTreeSet::from([10, 11])),
        (2.into(), BTreeSet::from([11, 12])),
        (3.into(), BTreeSet::from([30, 31])),
    ]);
    let edge_vertices = BTreeMap::from([(100, [11, 12]), (101, [40, 41])]);

    let shells = split_neutral_component_shells(
        &faces,
        &BTreeSet::from([100, 101]),
        &face_vertices,
        &edge_vertices,
    );

    assert_eq!(
        shells,
        vec![
            wire_shell(&[1, 2], &[100]),
            wire_shell(&[3], &[]),
            wire_shell(&[], &[101]),
        ]
    );
}

#[test]
fn retains_wire_curve_when_shell_attachment_is_ambiguous() {
    let faces = [1.into(), 2.into()];
    let face_vertices = BTreeMap::from([
        (1.into(), BTreeSet::from([10, 11])),
        (2.into(), BTreeSet::from([20, 21])),
    ]);
    let edge_vertices = BTreeMap::from([(100, [10, 20])]);

    assert_eq!(
        split_neutral_component_shells(
            &faces,
            &BTreeSet::from([100]),
            &face_vertices,
            &edge_vertices,
        ),
        vec![
            wire_shell(&[1], &[]),
            wire_shell(&[2], &[]),
            wire_shell(&[], &[100]),
        ]
    );
}

#[test]
fn closed_component_counts_both_native_half_edge_faces() {
    let edge = |curve_id, side, face_id| {
        (
            crate::topology::HalfEdgeId { curve_id, side },
            crate::topology::HalfEdge {
                id: crate::topology::HalfEdgeId { curve_id, side },
                face_id: std::num::NonZeroU32::new(face_id),
                next: None,
            },
        )
    };
    let half_edges = BTreeMap::from([
        edge(7, crate::topology::Side::Zero, 5),
        edge(7, crate::topology::Side::One, 5),
    ]);
    let half_edges = half_edges
        .iter()
        .map(|(id, edge)| (*id, edge))
        .collect::<BTreeMap<_, _>>();
    let one_emitted = BTreeSet::from([crate::topology::HalfEdgeId {
        curve_id: 7,
        side: crate::topology::Side::Zero,
    }]);
    let both_emitted = BTreeSet::from([
        crate::topology::HalfEdgeId {
            curve_id: 7,
            side: crate::topology::Side::Zero,
        },
        crate::topology::HalfEdgeId {
            curve_id: 7,
            side: crate::topology::Side::One,
        },
    ]);

    assert!(component_is_closed(
        &BTreeSet::from([7]),
        &both_emitted,
        &half_edges,
        &[5.into()],
    ));
    assert!(component_is_closed(
        &BTreeSet::from([7]),
        &one_emitted,
        &half_edges,
        &[5.into()],
    ));
    assert!(!component_is_closed(
        &BTreeSet::from([7]),
        &both_emitted,
        &half_edges,
        &[6.into()],
    ));
    let other_face = BTreeMap::from([
        edge(7, crate::topology::Side::Zero, 5),
        edge(7, crate::topology::Side::One, 6),
    ]);
    let other_face = other_face
        .iter()
        .map(|(id, edge)| (*id, edge))
        .collect::<BTreeMap<_, _>>();
    assert!(!component_is_closed(
        &BTreeSet::from([7]),
        &both_emitted,
        &other_face,
        &[5.into()],
    ));
    let open_face = BTreeMap::from([
        edge(7, crate::topology::Side::Zero, 5),
        (
            crate::topology::HalfEdgeId {
                curve_id: 7,
                side: crate::topology::Side::One,
            },
            crate::topology::HalfEdge {
                id: crate::topology::HalfEdgeId {
                    curve_id: 7,
                    side: crate::topology::Side::One,
                },
                face_id: None,
                next: None,
            },
        ),
    ]);
    let open_face = open_face
        .iter()
        .map(|(id, edge)| (*id, edge))
        .collect::<BTreeMap<_, _>>();
    assert!(!component_is_closed(
        &BTreeSet::from([7]),
        &both_emitted,
        &open_face,
        &[5.into()],
    ));
}

fn side_zero(curve_id: u32) -> crate::topology::HalfEdgeId {
    crate::topology::HalfEdgeId {
        curve_id,
        side: crate::topology::Side::Zero,
    }
}

#[test]
fn a_curve_with_no_proved_interval_withholds_only_the_faces_it_bounds() {
    let (first, second) = (side_zero_loop([10, 11]), side_zero_loop([11, 12]));
    let mut eligible = BTreeMap::from([(1, vec![&first]), (2, vec![&second])]);
    let mut losses = Vec::new();
    crate::decode::sweep::revolution_carriers::retain_proved_boundaries(
        &mut eligible,
        &BTreeSet::from([10]),
        &mut losses,
    );
    assert_eq!(eligible.keys().copied().collect::<Vec<_>>(), [2]);
    assert_eq!(losses.len(), 1);
}

fn side_zero_loop(curve_ids: impl IntoIterator<Item = u32>) -> crate::topology::Loop {
    crate::test_support::closed_loop(
        std::num::NonZeroU32::new(5),
        curve_ids.into_iter().map(side_zero).collect(),
    )
}

fn side_zero_bindings(
    ends: impl IntoIterator<Item = (u32, u32, u32)>,
) -> Vec<crate::topology::HalfEdgeVertexIncidence> {
    ends.into_iter()
        .map(|(curve_id, start_vertex_id, end_vertex_id)| {
            crate::topology::HalfEdgeVertexIncidence {
                half_edge: side_zero(curve_id),
                start_vertex_id: std::num::NonZeroU32::new(start_vertex_id)
                    .expect("one-based vertex fixture"),
                end_vertex_id: std::num::NonZeroU32::new(end_vertex_id),
            }
        })
        .collect()
}

fn z_circle_curve(id: u32, radius: f64) -> Curve {
    Curve::new(
        CurveId::mint(format!("creo:visibgeom:curve#{id}")).expect("identity grammar"),
        CurveGeometry::Solved(crate::test_support::circle_geometry(
            [0.0; 3],
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0],
            radius,
        )),
    )
}

struct CylinderBoundaries {
    surface: SurfaceGeometry,
    bindings: Vec<crate::topology::HalfEdgeVertexIncidence>,
    solved_vertices: BTreeMap<u32, [f64; 3]>,
    native_pcurves: NativePcurveCandidates,
}

fn cylinder_boundaries(
    loops: [&crate::topology::Loop; 2],
    polygons: [[[f64; 2]; 4]; 2],
) -> CylinderBoundaries {
    let surface = SurfaceGeometry::Solved(crate::test_support::cylinder_geometry(
        [0.0; 3],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        2.0,
    ));
    let mut bindings = Vec::new();
    let mut solved_vertices = BTreeMap::new();
    let mut native_pcurves = NativePcurveCandidates::new();
    for (base_vertex, (lp, polygon)) in [1_u32, 5].into_iter().zip(loops.into_iter().zip(polygons))
    {
        for index in 0..4 {
            let half_edge = lp.half_edges()[index];
            let offset = u32::try_from(index).expect("four boundary edges");
            let next_offset = u32::try_from((index + 1) % 4).expect("four boundary edges");
            let start_vertex_id = base_vertex + offset;
            let end_vertex_id = base_vertex + next_offset;
            let start_uv = polygon[index];
            let end_uv = polygon[(index + 1) % 4];
            let point = cadmpeg_ir::eval::decode::surface_point(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                &surface,
                start_uv[0],
                start_uv[1],
            )
            .expect("analytic cylinder endpoint");
            solved_vertices.insert(start_vertex_id, [point.x, point.y, point.z]);
            bindings.push(crate::topology::HalfEdgeVertexIncidence {
                half_edge,
                start_vertex_id: std::num::NonZeroU32::new(start_vertex_id)
                    .expect("one-based vertex fixture"),
                end_vertex_id: std::num::NonZeroU32::new(end_vertex_id),
            });
            native_pcurves
                .entry((half_edge.curve_id, 5))
                .or_default()
                .push(([start_uv, end_uv], 0));
        }
    }
    CylinderBoundaries {
        surface,
        bindings,
        solved_vertices,
        native_pcurves,
    }
}

#[test]
fn native_parameter_loops_order_non_planar_cylindrical_face() {
    for turns in [0.0, 1.0] {
        let outer = side_zero_loop(10..14);
        let inner = side_zero_loop(20..24);
        let outer_polygon = [[0.0, 0.0], [1.0, 0.0], [1.0, 4.0], [0.0, 4.0]]
            .map(|[u, v]| [u + turns * std::f64::consts::TAU, v]);
        let inner_polygon = [[0.25, 1.0], [0.75, 1.0], [0.75, 3.0], [0.25, 3.0]];
        let CylinderBoundaries {
            surface,
            bindings,
            solved_vertices,
            native_pcurves,
        } = cylinder_boundaries([&outer, &inner], [outer_polygon, inner_polygon]);
        let incidence = bindings
            .iter()
            .map(|binding| (binding.half_edge, binding))
            .collect::<BTreeMap<_, _>>();

        let curve_positions = crate::uniqueness::NumberedIdentityPositions::new(
            std::iter::empty::<&str>(),
            "creo:visibgeom:curve#",
        );
        let source_carriers = crate::decode::source_carriers::SourceUnitCarriers::default();
        let curve_evidence = NativeCurveEvidence {
            model_curves: &[],
            curve_positions: &curve_positions,
            source_carriers: &source_carriers,
        };
        assert_eq!(
            native_parameter_loop_polygon_service(
                &outer,
                5,
                &surface,
                &incidence,
                &solved_vertices,
                &native_pcurves,
                curve_evidence,
            ),
            Some(outer_polygon.into_iter().collect())
        );
        let ordered = ordered_native_parameter_face_loops_service(
            &[&inner, &outer],
            5,
            &surface,
            &incidence,
            &solved_vertices,
            &native_pcurves,
            curve_evidence,
        )
        .expect("one parameter-space outer loop");
        assert_eq!(ordered[0].half_edges()[0].curve_id, 10);
        assert_eq!(ordered[1].half_edges()[0].curve_id, 20);
    }
}

#[test]
fn native_parameter_loops_admit_proven_two_edge_circles() {
    let surface = SurfaceGeometry::Solved(crate::test_support::plane_geometry(
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
    ));
    let outer = side_zero_loop([10, 11]);
    let inner = side_zero_loop([20, 21]);
    let bindings = side_zero_bindings([(10, 1, 2), (11, 2, 1), (20, 3, 4), (21, 4, 3)]);
    let incidence = bindings
        .iter()
        .map(|binding| (binding.half_edge, binding))
        .collect::<BTreeMap<_, _>>();
    let solved_vertices = BTreeMap::from([
        (1, [2.0, 0.0, 0.0]),
        (2, [-2.0, 0.0, 0.0]),
        (3, [1.0, 0.0, 0.0]),
        (4, [-1.0, 0.0, 0.0]),
    ]);
    let native_pcurves = BTreeMap::from([
        ((10, 5), vec![([[2.0, 0.0], [-2.0, 0.0]], 0)]),
        ((11, 5), vec![([[-2.0, 0.0], [2.0, 0.0]], 0)]),
        ((20, 5), vec![([[1.0, 0.0], [-1.0, 0.0]], 0)]),
        ((21, 5), vec![([[-1.0, 0.0], [1.0, 0.0]], 0)]),
    ]);
    let model_curves = vec![
        z_circle_curve(10, 2.0),
        z_circle_curve(11, 2.0),
        z_circle_curve(20, 1.0),
        z_circle_curve(21, 1.0),
    ];
    let curve_positions = crate::uniqueness::NumberedIdentityPositions::new(
        model_curves.iter().map(|curve| curve.id.as_str()),
        "creo:visibgeom:curve#",
    );
    let source_carriers = crate::decode::source_carriers::SourceUnitCarriers::default();
    let curve_evidence = NativeCurveEvidence {
        model_curves: &model_curves,
        curve_positions: &curve_positions,
        source_carriers: &source_carriers,
    };

    assert_eq!(
        native_parameter_loop_polygon_service(
            &outer,
            5,
            &surface,
            &incidence,
            &solved_vertices,
            &native_pcurves,
            curve_evidence,
        ),
        Some(vec![[2.0, 0.0], [-2.0, 0.0]])
    );
    let no_curves = crate::uniqueness::NumberedIdentityPositions::new(
        std::iter::empty::<&str>(),
        "creo:visibgeom:curve#",
    );
    assert!(native_parameter_loop_polygon_service(
        &outer,
        5,
        &surface,
        &incidence,
        &solved_vertices,
        &native_pcurves,
        NativeCurveEvidence {
            curve_positions: &no_curves,
            ..curve_evidence
        },
    )
    .is_none());

    let ordered = ordered_native_parameter_face_loops_service(
        &[&inner, &outer],
        5,
        &surface,
        &incidence,
        &solved_vertices,
        &native_pcurves,
        curve_evidence,
    )
    .expect("concentric two-edge circles have a proven outer loop");
    assert_eq!(ordered[0].half_edges()[0].curve_id, 10);
    assert_eq!(ordered[1].half_edges()[0].curve_id, 20);
}

#[test]
fn native_brep_rejects_ambiguous_model_carriers() {
    let mut scan = crate::test_support::empty_container_scan();
    scan.framing.declared_body_count = Some(1);
    scan.surfaces
        .rows
        .push(surface_row(5, crate::surface::SurfaceKind::Plane, 0, 0));
    scan.planes
        .positional_frames
        .push(crate::surface::OutlinePlane {
            surface_id: 5,
            origin: [0.0, 0.0, 0.0],
            normal: cadmpeg_ir::scalar::UnitVector3::Z_AXIS,
            u_axis: cadmpeg_ir::scalar::UnitVector3::X_AXIS,
            offset: 0,
        });
    scan.planes
        .local_systems
        .push(crate::surface::PlaneLocalSystem {
            surface_id: 5,
            body: Vec::new(),
            slots: [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0].map(Some),
            layout: Some(crate::scalar::PlaneSupportFrameLayout::CompactRotation),
            classification: crate::surface::LocalSystemClassification::Simple,
            row_offset: 0,
            offset: 0,
        });
    let points = [
        [[0.0, 0.0], [1.0, 0.0]],
        [[1.0, 0.0], [1.0, 1.0]],
        [[1.0, 1.0], [0.0, 0.0]],
    ];
    scan.curves.topology_rows = [10_u32, 11, 12]
        .into_iter()
        .map(|id| crate::curve::CurveTopologyRow {
            id,
            type_byte: 0,
            feature_id: 0,
            directions: [0x01, 0xf6],
            faces: [std::num::NonZeroU32::new(5), None],
            next_edges: [id, 0],
            offset: 0,
        })
        .collect();
    scan.curves.pcurves = [10_u32, 11, 12]
        .into_iter()
        .zip(points)
        .map(|(curve_id, endpoints)| crate::curve::PcurveEndpoints {
            curve_id,
            faces: [5, 0].map(std::num::NonZeroU32::new),
            face_0_endpoints: endpoints,
            face_1_endpoints: [[0.0, 0.0], [0.0, 0.0]],
            offset: 0,
        })
        .collect();
    scan.topology.half_edges = [10_u32, 11, 12]
        .into_iter()
        .map(|curve_id| crate::topology::HalfEdge {
            id: crate::topology::HalfEdgeId {
                curve_id,
                side: crate::topology::Side::Zero,
            },
            face_id: std::num::NonZeroU32::new(5),
            next: None,
        })
        .chain(
            [10_u32, 11, 12]
                .into_iter()
                .map(|curve_id| crate::topology::HalfEdge {
                    id: crate::topology::HalfEdgeId {
                        curve_id,
                        side: crate::topology::Side::One,
                    },
                    face_id: None,
                    next: None,
                }),
        )
        .collect();
    scan.topology.loops.push(crate::test_support::closed_loop(
        std::num::NonZeroU32::new(5),
        [10_u32, 11, 12]
            .into_iter()
            .map(|curve_id| crate::topology::HalfEdgeId {
                curve_id,
                side: crate::topology::Side::Zero,
            })
            .collect(),
    ));
    scan.topology.face_components.push(
        crate::topology::FaceComponent::new_for_test(vec![5], vec![10, 11, 12])
            .expect("valid component fixture"),
    );
    scan.topology.vertices = [1_u32, 2, 3]
        .into_iter()
        .zip([10_u32, 11, 12])
        .map(|(id, curve_id)| {
            crate::topology::TopologicalVertex::new_for_test(
                id,
                vec![crate::topology::HalfEdgeId {
                    curve_id,
                    side: crate::topology::Side::Zero,
                }],
            )
            .expect("valid vertex fixture")
        })
        .collect();
    let endpoint_pairs = [(10, 1, 2), (11, 2, 3), (12, 3, 1)];
    scan.topology.half_edge_vertex_incidence = endpoint_pairs
        .into_iter()
        .flat_map(|(curve_id, start, end)| {
            [
                crate::topology::HalfEdgeVertexIncidence {
                    half_edge: crate::topology::HalfEdgeId {
                        curve_id,
                        side: crate::topology::Side::Zero,
                    },
                    start_vertex_id: std::num::NonZeroU32::new(start)
                        .expect("one-based vertex fixture"),
                    end_vertex_id: std::num::NonZeroU32::new(end),
                },
                crate::topology::HalfEdgeVertexIncidence {
                    half_edge: crate::topology::HalfEdgeId {
                        curve_id,
                        side: crate::topology::Side::One,
                    },
                    start_vertex_id: std::num::NonZeroU32::new(end)
                        .expect("one-based vertex fixture"),
                    end_vertex_id: std::num::NonZeroU32::new(start),
                },
            ]
        })
        .collect();

    let mut ir = CadIr::empty();
    ir.geometry.surfaces.push(model_surface(
        5,
        plane_geometry([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
    ));
    for (id, origin, direction) in [
        (10, Point3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0)),
        (11, Point3::new(1.0, 0.0, 0.0), Vector3::new(0.0, 1.0, 0.0)),
        (
            12,
            Point3::new(1.0, 1.0, 0.0),
            Vector3::new(-1.0, -1.0, 0.0),
        ),
    ] {
        let curve = Curve::new(
            CurveId::mint(format!("creo:visibgeom:curve#{id}")).expect("identity grammar"),
            CurveGeometry::Solved(SolvedCurveGeometry::Line(
                cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                    origin,
                    direction.unit().expect("valid LineCurve fixture"),
                )
                .expect("valid LineCurve fixture"),
            )),
        );
        ir.geometry.curves.extend([curve.clone(), curve]);
    }

    let carrier_state =
        crate::decode::analytic::carriers::PlacedCarrierState::new(&scan).expect("carrier state");
    let counts = crate::decode::with_service_context(|ctx| {
        transfer_native_brep(
            ctx,
            &scan,
            &mut ir,
            &mut AnnotationBuilder::new(),
            NativeBrepInputs {
                carriers: &carrier_state,
                derived_intersections: &BTreeSet::new(),
                nurbs_endpoints: &BTreeSet::new(),
            },
            &mut Vec::new(),
            &mut crate::decode::source_carriers::SourceUnitCarriers::default(),
        )
    })
    .expect("valid source object identity");

    assert_eq!(counts.topological_point_count, 3);
    assert_eq!(counts.native_topological_edge_count, 0);
    assert_eq!(
        ir.geometry
            .points
            .iter()
            .map(|point| point.id.to_string())
            .collect::<BTreeSet<_>>(),
        BTreeSet::from([
            "creo:visibgeom:point#1".to_string(),
            "creo:visibgeom:point#2".to_string(),
            "creo:visibgeom:point#3".to_string(),
        ])
    );
    assert_eq!(
        ir.geometry
            .points
            .iter()
            .map(|point| {
                let source = point.source_object.as_ref().expect("point provenance");
                (source.format.as_str(), source.object_id.as_str())
            })
            .collect::<Vec<_>>(),
        vec![
            ("creo", "topology:vertex#1"),
            ("creo", "topology:vertex#2"),
            ("creo", "topology:vertex#3"),
        ]
    );
    assert!(ir.geometry.vertices.is_empty());
    assert!(ir.geometry.edges.is_empty());
    assert!(ir.geometry.faces.is_empty());
    assert!(ir.geometry.loops.is_empty());
    assert!(ir.geometry.coedges.is_empty());
    assert!(ir.geometry.bodies.is_empty());
    assert!(ir.geometry.regions.is_empty());
    assert!(ir.geometry.shells.is_empty());

    ir.geometry.curves.clear();
    scan.surfaces
        .rows
        .push(surface_row(6, crate::surface::SurfaceKind::Plane, 0, 0));
    for pcurve in &mut scan.curves.pcurves {
        pcurve.faces = [5, 6].map(std::num::NonZeroU32::new);
        pcurve.face_1_endpoints = pcurve.face_0_endpoints;
    }
    ir.geometry.surfaces.push(model_surface(
        5,
        plane_geometry([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
    ));
    ir.geometry.surfaces.push(model_surface(
        6,
        plane_geometry([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
    ));

    let carrier_state =
        crate::decode::analytic::carriers::PlacedCarrierState::new(&scan).expect("carrier state");
    let counts = crate::decode::with_service_context(|ctx| {
        transfer_native_brep(
            ctx,
            &scan,
            &mut ir,
            &mut AnnotationBuilder::new(),
            NativeBrepInputs {
                carriers: &carrier_state,
                derived_intersections: &BTreeSet::new(),
                nurbs_endpoints: &BTreeSet::new(),
            },
            &mut Vec::new(),
            &mut crate::decode::source_carriers::SourceUnitCarriers::default(),
        )
    })
    .expect("valid source object identity");

    assert_eq!(counts.topological_point_count, 3);
    assert_eq!(counts.native_topological_edge_count, 3);
    assert!(ir.geometry.faces.is_empty());
    assert!(ir.geometry.loops.is_empty());
    assert!(ir.geometry.coedges.is_empty());
    assert_eq!(ir.geometry.edges.len(), 3);
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.geometry.shells.len(), 1);
    assert_eq!(ir.geometry.shells[0].wire_edges().count(), 3);
}
#[test]
fn brep_face_candidate_keeps_a_closed_loop_beside_rows_outside_it() {
    for next_edges in [[0, 0], [99, 0]] {
        let mut scan = face_candidate_scan();
        scan.curves
            .topology_rows
            .push(crate::curve::CurveTopologyRow {
                id: 11,
                type_byte: 1,
                feature_id: 1,
                directions: [1, 0xf6],
                faces: [std::num::NonZeroU32::new(5), std::num::NonZeroU32::new(6)],
                next_edges,
                offset: 0,
            });
        let indexes =
            BrepFaceCandidateIndexes::from_scan(&scan, &NativeSurfaceNamespaces::new(&scan));
        assert!(indexes.loops_by_face.contains_key(&5));
    }
}

#[test]
fn compact_rotation_cylinder_caps_order_disjoint_circular_holes() {
    let face = std::num::NonZeroU32::new(5);
    let make_loop = |ids: &[u32]| {
        crate::test_support::closed_loop(
            face,
            ids.iter()
                .map(|id| crate::topology::HalfEdgeId {
                    curve_id: *id,
                    side: crate::topology::Side::Zero,
                })
                .collect(),
        )
    };
    let outer = make_loop(&[1, 2, 3, 4]);
    let first_hole = make_loop(&[5, 6]);
    let second_hole = make_loop(&[7, 8]);
    let surface = SurfaceGeometry::Solved(crate::test_support::plane_geometry(
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
    ));
    let outer_points: Vec<[f64; 2]> = vec![[-5.0, -3.0], [5.0, -3.0], [5.0, 3.0], [-5.0, 3.0]];
    for (second_center, admitted) in [(2.0, true), (4.0, false), (-1.0, false)] {
        let mut curves = Vec::new();
        for (index, start) in outer_points.iter().enumerate() {
            let end = outer_points[(index + 1) % outer_points.len()];
            let length = (end[0] - start[0]).hypot(end[1] - start[1]);
            curves.push(Curve::new(
                CurveId::mint(format!("creo:visibgeom:curve#{}", index + 1)).expect("id"),
                CurveGeometry::Solved(SolvedCurveGeometry::Line(
                    cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                        Point3::new(start[0], start[1], 0.0),
                        Vector3::new(
                            (end[0] - start[0]) / length,
                            (end[1] - start[1]) / length,
                            0.0,
                        ),
                    )
                    .expect("line"),
                )),
            ));
        }
        for (id, center) in [(5, -2.0), (6, -2.0), (7, second_center), (8, second_center)] {
            curves.push(Curve::new(
                CurveId::mint(format!("creo:visibgeom:curve#{id}")).expect("id"),
                CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                    cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                        Point3::new(center, 0.0, 0.0),
                        Vector3::new(0.0, 0.0, 1.0),
                        Vector3::new(1.0, 0.0, 0.0),
                        1.0,
                    )
                    .expect("circle"),
                )),
            ));
        }
        let polygons = [
            vec![[second_center - 1.0, 0.0], [second_center + 1.0, 0.0]],
            outer_points.clone(),
            vec![[-3.0, 0.0], [-1.0, 0.0]],
        ];
        let ordered = super::ordered_polygon_circle_loops(
            &[&second_hole, &outer, &first_hole],
            &polygons,
            &surface,
            NativeCurveEvidence {
                model_curves: &curves,
                curve_positions: &crate::uniqueness::NumberedIdentityPositions::new(
                    curves.iter().map(|curve| curve.id.as_str()),
                    "creo:visibgeom:curve#",
                ),
                source_carriers: &crate::decode::source_carriers::SourceUnitCarriers::default(),
            },
        );
        assert_eq!(ordered.is_some(), admitted);
        if let Some(ordered) = ordered {
            assert_eq!(ordered[0].half_edges()[0].curve_id, 1);
        }
    }
}

#[test]
fn bounded_circle_arcs_prove_disjoint_cap_holes() {
    let mut native = CadIr::empty();
    native.geometry.bodies.push(
        json::from_value(cadmpeg_core::json!({
            "id": "creo:visibgeom:body#2", "kind": "solid"
        }))
        .expect("native body"),
    );
    native.geometry.regions.push(
        json::from_value(cadmpeg_core::json!({
            "id": "creo:visibgeom:region#3", "body": "creo:visibgeom:body#2", "shells": ["creo:visibgeom:shell#6"]
        }))
        .expect("native region"),
    );
    native.geometry.shells.push(
        json::from_value(cadmpeg_core::json!({
            "id": "creo:visibgeom:shell#6", "region": "creo:visibgeom:region#3", "members": []
        }))
        .expect("native shell"),
    );
    native.geometry.faces.push(
        json::from_value(cadmpeg_core::json!({
            "id": "creo:visibgeom:face#1", "shell": "creo:visibgeom:shell#6", "surface": "creo:visibgeom:surface#1",
            "sense": "forward", "loops": {"kind": "unspecified", "loops": ["creo:visibgeom:loop#1"]}
        }))
        .expect("native face"),
    );
    let mut source = crate::test_support::empty_container_scan();
    source
        .surfaces
        .rows
        .push(surface_row(1, crate::surface::SurfaceKind::Plane, 4, 0));
    assert!(
        crate::decode::sweep::revolution_carriers::native_solid_contains_feature(
            &source, &native, 4
        )
    );
    assert!(
        !crate::decode::sweep::revolution_carriers::native_solid_contains_feature(
            &source, &native, 5
        )
    );
    native.geometry.bodies[0].kind = cadmpeg_ir::topology::BodyKind::Sheet;
    assert!(
        !crate::decode::sweep::revolution_carriers::native_solid_contains_feature(
            &source, &native, 4
        )
    );

    let face = std::num::NonZeroU32::new(5);
    let make_loop = |ids: &[u32]| {
        crate::test_support::closed_loop(
            face,
            ids.iter()
                .map(|id| crate::topology::HalfEdgeId {
                    curve_id: *id,
                    side: crate::topology::Side::Zero,
                })
                .collect(),
        )
    };
    let outer = make_loop(&[1, 2, 3, 4]);
    let first_hole = make_loop(&[5, 6]);
    let second_hole = make_loop(&[7, 8]);
    let surface = SurfaceGeometry::Solved(crate::test_support::plane_geometry(
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
    ));
    let outer_points: Vec<[f64; 2]> = vec![[-5.0, -3.0], [5.0, -3.0], [5.0, 3.0], [-5.0, 3.0]];
    for (second_center, half_turn, complementary, shifted, admitted) in [
        (2.0, true, true, false, true),
        (4.0, true, true, false, false),
        (-1.0, true, true, false, false),
        (2.0, false, true, false, false),
        (2.0, true, false, false, false),
        (2.0, true, true, true, false),
    ] {
        let mut curves = Vec::new();
        for (index, start) in outer_points.iter().enumerate() {
            let end = outer_points[(index + 1) % outer_points.len()];
            let length = (end[0] - start[0]).hypot(end[1] - start[1]);
            curves.push(Curve::new(
                CurveId::mint(format!("creo:visibgeom:curve#{}", index + 1)).expect("id"),
                CurveGeometry::Solved(SolvedCurveGeometry::Line(
                    cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                        Point3::new(start[0], start[1], 0.0),
                        Vector3::new(
                            (end[0] - start[0]) / length,
                            (end[1] - start[1]) / length,
                            0.0,
                        ),
                    )
                    .expect("line"),
                )),
            ));
        }
        for (id, center) in [(5, -2.0), (6, -2.0), (7, second_center), (8, second_center)] {
            curves.push(Curve {
                parameter_range: Some(
                    cadmpeg_ir::scalar::IncreasingParameterInterval::new([
                        0.0,
                        if half_turn {
                            std::f64::consts::PI
                        } else {
                            std::f64::consts::FRAC_PI_2
                        },
                    ])
                    .expect("increasing arc"),
                ),
                ..Curve::new(
                    CurveId::mint(format!("creo:visibgeom:curve#{id}")).expect("id"),
                    CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                        cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                            Point3::new(center, 0.0, 0.0),
                            Vector3::new(0.0, 0.0, 1.0),
                            if shifted {
                                Vector3::new(0.0, if id % 2 == 0 { -1.0 } else { 1.0 }, 0.0)
                            } else {
                                Vector3::new(
                                    if id % 2 == 0 && complementary {
                                        -1.0
                                    } else {
                                        1.0
                                    },
                                    0.0,
                                    0.0,
                                )
                            },
                            1.0,
                        )
                        .expect("circle"),
                    )),
                )
            });
        }
        let polygons = [
            vec![[second_center - 1.0, 0.0], [second_center + 1.0, 0.0]],
            outer_points.clone(),
            vec![[-3.0, 0.0], [-1.0, 0.0]],
        ];
        let ordered = super::ordered_polygon_circle_loops(
            &[&second_hole, &outer, &first_hole],
            &polygons,
            &surface,
            NativeCurveEvidence {
                model_curves: &curves,
                curve_positions: &crate::uniqueness::NumberedIdentityPositions::new(
                    curves.iter().map(|curve| curve.id.as_str()),
                    "creo:visibgeom:curve#",
                ),
                source_carriers: &crate::decode::source_carriers::SourceUnitCarriers::default(),
            },
        );
        assert_eq!(ordered.is_some(), admitted);
        if let Some(ordered) = ordered {
            assert_eq!(ordered[0].half_edges()[0].curve_id, 1);
            let bindings = [(5, 1, 2), (6, 2, 1)].map(|(curve_id, start, end)| {
                crate::topology::HalfEdgeVertexIncidence {
                    half_edge: crate::topology::HalfEdgeId {
                        curve_id,
                        side: crate::topology::Side::Zero,
                    },
                    start_vertex_id: std::num::NonZeroU32::new(start).expect("vertex"),
                    end_vertex_id: std::num::NonZeroU32::new(end),
                }
            });
            let incidence = bindings
                .iter()
                .map(|binding| (binding.half_edge, binding))
                .collect();
            let mut points = BTreeMap::from([(1, [-1.0, 0.0, 0.0]), (2, [-3.0, 0.0, 0.0])]);
            let carriers = crate::decode::source_carriers::SourceUnitCarriers::default();
            let evidence = NativeCurveEvidence {
                model_curves: &curves,
                curve_positions: &crate::uniqueness::NumberedIdentityPositions::new(
                    curves.iter().map(|curve| curve.id.as_str()),
                    "creo:visibgeom:curve#",
                ),
                source_carriers: &carriers,
            };
            assert_eq!(
                super::projected_circle_loop_polygon(
                    &first_hole,
                    &super::FaceBoundary {
                        face_id: 5,
                        surface: &surface,
                        incidence: &incidence,
                        vertices: &points,
                        native_pcurves: &BTreeMap::new(),
                        chart_paths: &crate::curve::ChartPaths::default(),
                        curves: evidence
                    }
                ),
                Some(vec![[-1.0, 0.0], [-3.0, 0.0]])
            );
            points.insert(1, [-1.0, 0.0, 1.0]);
            assert!(super::projected_circle_loop_polygon(
                &first_hole,
                &super::FaceBoundary {
                    face_id: 5,
                    surface: &surface,
                    incidence: &incidence,
                    vertices: &points,
                    native_pcurves: &BTreeMap::new(),
                    chart_paths: &crate::curve::ChartPaths::default(),
                    curves: evidence
                }
            )
            .is_none());
            points.insert(1, [-1.0, 0.0, 0.0]);
            let native = BTreeMap::from([((5, 5), vec![([[99.0, 99.0], [99.0, 99.0]], 0)])]);
            assert!(super::projected_circle_loop_polygon(
                &first_hole,
                &super::FaceBoundary {
                    face_id: 5,
                    surface: &surface,
                    incidence: &incidence,
                    vertices: &points,
                    native_pcurves: &native,
                    chart_paths: &crate::curve::ChartPaths::default(),
                    curves: evidence
                }
            )
            .is_none());
        }
    }
    let frame = [
        0x0f, 0x18, 0xe5, 0x10, 0x18, 0xe5, 0x10, 0x18, 0x2f, 0x08, 0, 0x2f, 0x10, 0,
    ];
    for (conflicting_box, reflected, descending) in [
        (false, false, false),
        (true, false, false),
        (false, true, false),
        (false, false, true),
    ] {
        let mut envelope = vec![
            0x18, 0x18, 0x11, 0x2f, 0x18, 0, 0x48, 0, 0, 0x0f, 0x48, 0, 0, 0x2f, 0, 0, 0x2f, 0x08,
            0, 0x2f, 0x10, 0,
        ];
        if conflicting_box {
            envelope[9] = 0x18;
        }
        if descending {
            envelope[2] = 0x15;
        }
        let mut matrix = frame;
        if reflected {
            matrix[6] = 0x0f;
        }
        let mut payload = b"srf_array\0\xf8\x01".to_vec();
        payload.extend([11, 0x24, 4, 1, 0, 0]);
        payload.extend(envelope);
        payload.push(0xe3);
        payload.extend(matrix);
        payload.extend([0x2f, 0, 0, 0xe3]);
        payload.extend(b"crv_array\0\xf3\xf8\0");
        let mut losses = Vec::new();
        let parameters = crate::decode::with_service_context(|ctx| {
            crate::surface::parameter_records_with_losses(ctx, &payload, &mut losses)
        })
        .expect("bounded parameter records");
        assert_eq!(parameters.len(), 1);
        let mut scan = crate::test_support::empty_container_scan();
        scan.surfaces.rows = crate::surface::rows(&payload);
        scan.surfaces.parameters = parameters;
        assert_eq!(
            scan.surfaces.parameters[0]
                .positional_cylinder_frame()
                .is_some(),
            !(conflicting_box || reflected || descending)
        );
        if conflicting_box || reflected || descending {
            assert!(scan.surfaces.parameters[0]
                .positional_cylinder_frame()
                .is_none());
            assert!(losses.iter().any(|loss| loss.code
                == crate::loss::CreoLossCode::RevolutionCarrierUnresolved.kind()
                && loss.message.contains("11")));
            continue;
        }
        let cylinder = scan.surfaces.parameters[0]
            .positional_cylinder_frame()
            .expect("bounded cylinder");
        assert_eq!(
            cylinder.parameter_bounds(),
            Some([[0.0, std::f64::consts::PI], [0.0, 6.0]])
        );
        let mut companion = b"srf_array\0\xf8\x01".to_vec();
        push_fields(
            &mut companion,
            "0c 24 04 01 00 00 15 18 18 2f 18 00 48 00 00 2f 08 00 48 00 00 2f 00 00 2f 14 00 \
                 2f 10 00 e3",
        );
        companion.extend(frame);
        companion.extend([0x2f, 0, 0, 0xe3]);
        companion.extend(b"crv_array\0\xf3\xf8\0");
        scan.surfaces.rows.extend(crate::surface::rows(&companion));
        scan.surfaces.parameters.extend(
            crate::decode::with_service_context(|ctx| {
                crate::surface::parameter_records_with_losses(ctx, &companion, &mut losses)
            })
            .expect("companion cylinder"),
        );
        let companion = scan.surfaces.parameters[1]
            .positional_cylinder_frame()
            .expect("complementary angular bounds");
        let patches =
            [cylinder, companion].map(|frame| crate::decode::sweep::generator::CylinderPatch {
                frame,
                bounds: frame.parameter_bounds().expect("patch bounds"),
            });
        let points = [[2.0, 3.0, 4.0], [2.0, 3.0, -2.0]];
        let residual = f64::from_bits(0x3c80_0000_0000_0000);
        let paths = [[[0.0, 0.0], [residual, 6.0]], [[0.0, 0.0], [0.0, 6.0]]];
        assert!(matches!(
            crate::decode::sweep::generator::shared_generator(&patches, paths, points),
            Some(CurveGeometry::Solved(SolvedCurveGeometry::Line(_)))
        ));
        let mut full_turn = paths;
        full_turn[0][1][0] = std::f64::consts::TAU;
        assert!(
            crate::decode::sweep::generator::shared_generator(&patches, full_turn, points)
                .is_none()
        );
        let edge = crate::curve::CurveTopologyRow {
            id: 9,
            type_byte: 8,
            feature_id: 4,
            directions: [0x01, 0xf6],
            faces: [11, 12].map(std::num::NonZeroU32::new),
            next_edges: [9, 9],
            offset: 11,
        };
        let residual = [0x19, 0x80, 0, 0, 0, 0, 0, 0];
        for (last_angle, constant) in [(&[0x18_u8][..], true), (&residual[..], false)] {
            let mut body = vec![0x18; 4];
            body.extend(residual);
            body.extend([0x2f, 0x18, 0]);
            body.extend(last_angle);
            body.extend([0x2f, 0x18, 0]);
            scan.curves.parameters = vec![crate::curve::CurveParameterRecord {
                curve_id: 9,
                type_byte: 8,
                body,
                scalar_tokens: Vec::new(),
                references: Vec::new(),
                opaque_spans: Vec::new(),
                reference_geometry: [Some(0); 2],
                offset: 0,
                body_offset: 0,
                suffix_offset: 0,
                count_framed: false,
            }];
            assert_eq!(
                matches!(
                    crate::decode::sweep::revolution_carriers::generator_carrier(
                        &crate::decode::sweep::revolution_carriers::RevolutionBoundaries::new(
                            &scan
                        ),
                        &edge,
                        points
                    ),
                    Some(Ok(_))
                ),
                constant
            );
        }
        let circle = CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                Point3::new(0.0, 3.0, 4.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                2.0,
            )
            .expect("circle"),
        ));
        for reversed in [false, true] {
            let mut geometry = circle.clone();
            let mut points = [[2.0, 3.0, 4.0], [-2.0, 3.0, 4.0]];
            if reversed {
                points.reverse();
            }
            let interval = crate::decode::sweep::revolution_carriers::circle_parameter_range(
                &crate::decode::sweep::revolution_carriers::RevolutionBoundaries::new(&scan),
                &mut geometry,
                [11, 9],
                points,
                13,
                &mut losses,
            );
            assert!(
                matches!(interval, crate::decode::sweep::revolution_carriers::CircleInterval::Admitted(interval) if interval.lower() == 0.0 && (interval.upper() - std::f64::consts::PI).abs() < 1.0e-12)
            );
            let Some(SolvedCurveGeometry::Circle(circle)) = geometry.solved() else {
                panic!("circle");
            };
            assert_eq!(
                circle.frame().axis().as_raw().z,
                if reversed { 1.0 } else { -1.0 }
            );
        }
        let mut geometry = circle;
        assert!(matches!(
            crate::decode::sweep::revolution_carriers::circle_parameter_range(
                &crate::decode::sweep::revolution_carriers::RevolutionBoundaries::new(&scan),
                &mut geometry,
                [11, 9],
                [[0.0, 5.0, 4.0], [-2.0, 3.0, 4.0]],
                13,
                &mut losses,
            ),
            crate::decode::sweep::revolution_carriers::CircleInterval::Unresolved
        ));
        assert!(losses.iter().any(|loss| loss.code
            == crate::loss::CreoLossCode::RevolutionBoundaryIntervalUnresolved.kind()
            && loss.message.contains("13")));
    }
}

fn assert_sampled_curve_transfer_withdraws_losses(
    surfaces: [(crate::surface::SurfaceKind, SolvedSurfaceGeometry); 2],
    samples: Vec<[[f64; 2]; 2]>,
) {
    let mut scan = crate::test_support::empty_container_scan();
    for (id, (kind, _)) in [10_u32, 11].into_iter().zip(&surfaces) {
        scan.surfaces.rows.push(surface_row(id, *kind, 0, 0));
    }
    scan.curves
        .two_chart_pcurves
        .push(crate::curve::TwoChartPcurveSamples {
            curve_id: 7,
            faces: [10, 11],
            samples,
            offset: 0,
        });
    scan.curves
        .topology_rows
        .push(crate::curve::CurveTopologyRow {
            id: 7,
            type_byte: 0,
            feature_id: 0,
            directions: [0x01, 0xf6],
            faces: [std::num::NonZeroU32::new(10), std::num::NonZeroU32::new(11)],
            next_edges: [0, 0],
            offset: 0,
        });
    for (side, face_id) in [
        (crate::topology::Side::Zero, 10_u32),
        (crate::topology::Side::One, 11),
    ] {
        scan.topology.half_edges.push(crate::topology::HalfEdge {
            id: crate::topology::HalfEdgeId { curve_id: 7, side },
            face_id: std::num::NonZeroU32::new(face_id),
            next: None,
        });
    }
    for (vertex_id, side) in [
        (1_u32, crate::topology::Side::Zero),
        (2, crate::topology::Side::One),
    ] {
        scan.topology.vertices.push(
            crate::topology::TopologicalVertex::new_for_test(
                vertex_id,
                vec![crate::topology::HalfEdgeId { curve_id: 7, side }],
            )
            .expect("valid vertex fixture"),
        );
    }
    scan.topology.half_edge_vertex_incidence = [
        (crate::topology::Side::Zero, 1_u32, 2_u32),
        (crate::topology::Side::One, 2, 1),
    ]
    .into_iter()
    .map(
        |(side, start, end)| crate::topology::HalfEdgeVertexIncidence {
            half_edge: crate::topology::HalfEdgeId { curve_id: 7, side },
            start_vertex_id: std::num::NonZeroU32::new(start).expect("one-based vertex fixture"),
            end_vertex_id: Some(std::num::NonZeroU32::new(end).expect("one-based vertex fixture")),
        },
    )
    .collect();
    let surface = |id: u32, geometry: SolvedSurfaceGeometry| {
        Surface::new(
            SurfaceId::mint(format!("creo:visibgeom:surface#{id}")).expect("identity grammar"),
            SurfaceGeometry::Solved(geometry),
        )
    };
    let mut ir = CadIr::empty();
    for (id, (_, geometry)) in [10, 11].into_iter().zip(surfaces) {
        ir.geometry.surfaces.push(surface(id, geometry));
    }
    let mut losses = [10, 11]
        .map(|face| crate::decode::analytic::pcurves::sampled_path_loss(7, face))
        .to_vec();
    let carrier_state =
        crate::decode::analytic::carriers::PlacedCarrierState::new(&scan).expect("carrier state");
    crate::decode::with_service_context(|ctx| {
        transfer_native_brep(
            ctx,
            &scan,
            &mut ir,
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
    .expect("transfer sampled curve");
    assert!(ir.geometry.curves.iter().any(|curve| {
        curve.id.as_str() == "creo:visibgeom:curve#7"
            && matches!(
                curve.geometry,
                CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(_))
            )
    }));
    assert!(losses.iter().all(|loss| {
        loss.code != crate::loss::CreoLossCode::SampledPcurveCarrierUnresolved.kind()
    }));
}

#[test]
fn paired_cylinder_admission_withdraws_sampled_carrier_loss() {
    let large = cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        10.0,
    )
    .expect("large cylinder");
    let small = cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
        Point3::new(2.5, 8.0, -1.5),
        Vector3::new(0.0, -1.0, 0.0),
        Vector3::new(-1.0, 0.0, 0.0),
        1.2,
    )
    .expect("small cylinder");
    let samples = (0..24)
        .map(|index| {
            let u = std::f64::consts::PI * (1.0 - f64::from(index) / 23.0);
            let x = 2.5 - 1.2 * u.cos();
            let z = -1.5 - 1.2 * u.sin();
            let y = -(100.0 - x * x).sqrt();
            [[y.atan2(x), z], [u, 8.0 - y]]
        })
        .collect();
    assert_sampled_curve_transfer_withdraws_losses(
        [
            (
                crate::surface::SurfaceKind::Cylinder,
                SolvedSurfaceGeometry::Cylinder(large),
            ),
            (
                crate::surface::SurfaceKind::Cylinder,
                SolvedSurfaceGeometry::Cylinder(small),
            ),
        ],
        samples,
    );
}

#[test]
fn sampled_curve_admission_withdraws_sampled_carrier_loss() {
    let cylinder = cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        10.0,
    )
    .expect("cylinder");
    let slope = 1.25_f64.sqrt();
    let plane = crate::test_support::plane_geometry(
        [0.0, 0.0, 0.0],
        [-0.5 / slope, 0.0, 1.0 / slope],
        [1.0 / slope, 0.0, 0.5 / slope],
    );
    let samples = (0..24)
        .map(|index| {
            let (sin, cos) = (std::f64::consts::FRAC_PI_2 * f64::from(index) / 23.0).sin_cos();
            [
                [sin.atan2(cos), 5.0 * cos],
                [10.0 * cos * slope, 10.0 * sin],
            ]
        })
        .collect();
    assert_sampled_curve_transfer_withdraws_losses(
        [
            (
                crate::surface::SurfaceKind::Cylinder,
                SolvedSurfaceGeometry::Cylinder(cylinder),
            ),
            (crate::surface::SurfaceKind::Plane, plane),
        ],
        samples,
    );
}

#[test]
fn chart_polygon_hole_loops_admit_a_circle_outer_boundary() {
    let surface = SurfaceGeometry::Solved(crate::test_support::plane_geometry(
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
    ));
    let circle_loop = side_zero_loop([10, 11]);
    let square_loop = side_zero_loop([20, 21, 22, 23]);
    let bindings = side_zero_bindings([
        (10, 1, 2),
        (11, 2, 1),
        (20, 3, 4),
        (21, 4, 5),
        (22, 5, 6),
        (23, 6, 3),
    ]);
    let incidence = bindings
        .iter()
        .map(|binding| (binding.half_edge, binding))
        .collect::<BTreeMap<_, _>>();
    let solved_vertices = BTreeMap::from([
        (1, [5.0, 0.0, 0.0]),
        (2, [-5.0, 0.0, 0.0]),
        (3, [-1.0, -1.0, 0.0]),
        (4, [1.0, -1.0, 0.0]),
        (5, [1.0, 1.0, 0.0]),
        (6, [-1.0, 1.0, 0.0]),
    ]);
    let native_pcurves = BTreeMap::from([
        ((10, 5), vec![([[5.0, 0.0], [-5.0, 0.0]], 0)]),
        ((11, 5), vec![([[-5.0, 0.0], [5.0, 0.0]], 0)]),
    ]);
    let model_curves = vec![z_circle_curve(10, 5.0), z_circle_curve(11, 5.0)];
    let curve_positions = crate::uniqueness::NumberedIdentityPositions::new(
        model_curves.iter().map(|curve| curve.id.as_str()),
        "creo:visibgeom:curve#",
    );
    let source_carriers = crate::decode::source_carriers::SourceUnitCarriers::default();
    let loops = [&circle_loop, &square_loop];
    let ordered = crate::decode::with_service_context(|ctx| {
        super::ordered_chart_polygon_hole_loops(
            ctx,
            &loops,
            &super::FaceBoundary {
                face_id: 5,
                surface: &surface,
                incidence: &incidence,
                vertices: &solved_vertices,
                native_pcurves: &native_pcurves,
                chart_paths: &crate::curve::ChartPaths::default(),
                curves: NativeCurveEvidence {
                    model_curves: &model_curves,
                    curve_positions: &curve_positions,
                    source_carriers: &source_carriers,
                },
            },
        )
    })
    .expect("order the chart polygon hole loops")
    .expect("circle outer boundary with a polygon hole");
    assert_eq!(ordered.len(), 2);
    assert_eq!(ordered[0].half_edges().len(), 2);
    assert_eq!(ordered[1].half_edges().len(), 4);
}

#[test]
fn planar_native_endpoints_define_a_chord_without_a_native_chart() {
    let mut scan = crate::test_support::empty_container_scan();
    scan.curves.pcurves.push(crate::curve::PcurveEndpoints {
        curve_id: 7,
        faces: [std::num::NonZeroU32::new(10), None],
        face_0_endpoints: [[0.0, 0.0], [1.0, 1.0]],
        face_1_endpoints: [[0.0; 2]; 2],
        offset: 0,
    });
    let planes = BTreeMap::from([(
        10,
        crate::plane::PlaneEquation {
            origin: [0.0, 0.0, 2.0],
            normal: [0.0, 0.0, 1.0],
        },
    )]);
    let ends = [[3.0, 4.0, 2.0], [5.0, 7.0, 2.0]];
    let chord =
        super::planar_endpoint_chord(&scan, 7, [10, 0], &planes, ends).expect("planar chord");
    assert!(crate::decode::surfaces::intersection_resolve::curve_contains_points(&chord, ends));
    assert!(
        super::planar_endpoint_chord(&scan, 7, [10, 0], &planes, [[3.0, 4.0, 3.0], ends[1]])
            .is_none()
    );
    assert!(super::planar_endpoint_chord(&scan, 7, [10, 0], &planes, [ends[0]; 2]).is_none());
    assert!(super::planar_endpoint_chord(&scan, 7, [11, 0], &planes, ends).is_none());
}

#[test]
fn cap_edges_whose_values_form_no_carrier_are_charged() {
    use crate::loss::CreoLossCode;
    let mut scan = crate::test_support::empty_container_scan();
    for (id, kind) in [
        (1, crate::surface::SurfaceKind::Plane),
        (2, crate::surface::SurfaceKind::Plane),
        (7, crate::surface::SurfaceKind::Cylinder),
    ] {
        let row = crate::test_support::surface_row(id, kind, 4, 0);
        scan.surfaces.rows.push(row);
    }
    let heights = [(11, 1, 0.0), (12, 2, 38.0)];
    scan.planes.outlines = heights
        .map(|(_, plane, height)| crate::surface::OutlinePlane {
            surface_id: plane,
            origin: [0.0, height, 0.0],
            normal: cadmpeg_ir::scalar::UnitVector3::Y_AXIS,
            u_axis: cadmpeg_ir::scalar::UnitVector3::X_AXIS,
            offset: 0,
        })
        .to_vec();
    scan.curves.topology_rows = heights
        .map(|(curve, plane, _)| crate::curve::CurveTopologyRow {
            id: curve,
            type_byte: 5,
            feature_id: 4,
            directions: [0; 2],
            faces: [
                std::num::NonZeroU32::new(7),
                std::num::NonZeroU32::new(plane),
            ],
            next_edges: [0; 2],
            offset: 0,
        })
        .to_vec();
    scan.curves.fc05_circles = heights
        .map(|(curve_id, _, height)| crate::curve::Fc05Circle {
            curve_id,
            center_row_frame: [2.0, 3.0],
            radius_mm: 0.0,
            sample_direction_row_frame:
                cadmpeg_ir::scalar::HypotDirection2::normalized_with_length([1.0, 0.0])
                    .expect("unit sample direction")
                    .0,
            angle_parameter: crate::curve::Fc05AngleParameterRelation::Inconsistent,
            cap_ordinate_row_frame: Some(height),
            point_count: 8,
            max_residual: 0.0,
            offset: 0,
        })
        .to_vec();
    scan.curves
        .fc05_cylinder_cap_pairs
        .push(crate::curve::Fc05CylinderCapPair {
            surface_id: 7,
            cap_edges: heights
                .map(
                    |(curve_id, cap_plane_id, height)| crate::curve::Fc05CapEdge {
                        curve_id,
                        cap_plane_id,
                        cap_ordinate_row_frame: height,
                    },
                )
                .to_vec(),
            center_row_frame: [2.0, 3.0],
            radius_mm: 0.0,
            reference_direction_row_frame: [1.0, 0.0],
            parameter_sense: crate::curve::ParameterSense::Increasing,
            cap_ordinates_row_frame: vec![0.0, 38.0],
            offset: 0,
        });
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    crate::decode::with_service_context(|ctx| {
        let annotations = &mut AnnotationBuilder::new();
        let carriers = &mut crate::decode::source_carriers::SourceUnitCarriers::default();
        crate::decode::surfaces::fc05::transfer_fc05_cap_cylinders(
            ctx,
            &scan,
            &mut ir,
            annotations,
            &mut losses,
            carriers,
        )
    })
    .expect("transfer cap edges");
    assert!(ir.geometry.surfaces.is_empty() && ir.geometry.curves.is_empty());
    assert_eq!(
        losses
            .iter()
            .map(|loss| loss.code.clone())
            .collect::<Vec<_>>(),
        [
            CreoLossCode::VisibGeomCurveUntransferred.kind(),
            CreoLossCode::VisibGeomCurveUntransferred.kind(),
            CreoLossCode::VisibGeomSurfaceUntransferred.kind(),
        ]
    );
}

#[test]
fn cap_pair_cylinder_reconciles_origin_against_resolved_tangent_plane() {
    let mut scan = crate::test_support::empty_container_scan();
    scan.surfaces.rows.extend([
        crate::surface::SurfaceRow {
            id: 7,
            kind: crate::surface::SurfaceKind::Cylinder,
            feature_id: 4,
            reversed: false,
            boundary_type: crate::surface::BoundaryType::Code01,
            next_surface: 0,
            offset: 0,
        },
        crate::surface::SurfaceRow {
            id: 1,
            kind: crate::surface::SurfaceKind::Plane,
            feature_id: 4,
            reversed: false,
            boundary_type: crate::surface::BoundaryType::Code01,
            next_surface: 0,
            offset: 0,
        },
    ]);
    let heights = [(11_u32, 21_u32, 0.0_f64), (12, 22, 10.0)];
    scan.planes.outlines = heights
        .map(|(_, id, height)| crate::surface::OutlinePlane {
            surface_id: id,
            origin: [0.0, height, 0.0],
            normal: cadmpeg_ir::scalar::UnitVector3::Y_AXIS,
            u_axis: cadmpeg_ir::scalar::UnitVector3::X_AXIS,
            offset: 0,
        })
        .to_vec();
    scan.curves
        .topology_rows
        .extend(
            heights.map(|(curve, plane, _)| crate::curve::CurveTopologyRow {
                id: curve,
                type_byte: 5,
                feature_id: 4,
                directions: [0; 2],
                faces: [
                    std::num::NonZeroU32::new(7),
                    std::num::NonZeroU32::new(plane),
                ],
                next_edges: [0; 2],
                offset: 0,
            }),
        );
    // Edge connecting cylinder 7 to resolved tangent plane 1 (x = 3.0 -> tangent to ref center x = 2.0, r = 1.0).
    scan.curves
        .topology_rows
        .push(crate::curve::CurveTopologyRow {
            id: 13,
            type_byte: 0,
            feature_id: 4,
            directions: [0; 2],
            faces: [std::num::NonZeroU32::new(7), std::num::NonZeroU32::new(1)],
            next_edges: [0; 2],
            offset: 0,
        });
    scan.curves.fc05_circles = heights
        .map(|(curve_id, _, height)| crate::curve::Fc05Circle {
            curve_id,
            center_row_frame: [0.0, 0.0],
            radius_mm: 1.0,
            sample_direction_row_frame:
                cadmpeg_ir::scalar::HypotDirection2::normalized_with_length([1.0, 0.0])
                    .expect("unit sample direction")
                    .0,
            angle_parameter: crate::curve::Fc05AngleParameterRelation::Inconsistent,
            cap_ordinate_row_frame: Some(height),
            point_count: 8,
            max_residual: 0.0,
            offset: 0,
        })
        .to_vec();
    scan.references.circles.push(
        crate::reference::ReferenceCircle::try_new(
            11,
            crate::reference::ReferenceCircleCenter::Stored(
                cadmpeg_ir::scalar::FinitePoint3::new([2.0, 0.0, 0.0].into())
                    .expect("finite center"),
            ),
            cadmpeg_ir::scalar::PositiveLength::new(1.0).expect("positive radius"),
            cadmpeg_ir::scalar::UnitVector3::Y_AXIS,
            [
                cadmpeg_ir::scalar::FinitePoint3::new([3.0, 0.0, 0.0].into())
                    .expect("finite start"),
                cadmpeg_ir::scalar::FinitePoint3::new([2.0, 0.0, 1.0].into()).expect("finite end"),
            ],
            8,
        )
        .expect("reference circle"),
    );
    scan.curves
        .fc05_cylinder_cap_pairs
        .push(crate::curve::Fc05CylinderCapPair {
            surface_id: 7,
            cap_edges: heights
                .map(
                    |(curve_id, cap_plane_id, height)| crate::curve::Fc05CapEdge {
                        curve_id,
                        cap_plane_id,
                        cap_ordinate_row_frame: height,
                    },
                )
                .to_vec(),
            center_row_frame: [0.0, 0.0],
            radius_mm: 1.0,
            reference_direction_row_frame: [1.0, 0.0],
            parameter_sense: crate::curve::ParameterSense::Increasing,
            cap_ordinates_row_frame: vec![0.0, 10.0],
            offset: 0,
        });
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.push(model_surface(
        1,
        plane_geometry([3.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
    ));
    let mut losses = Vec::new();
    crate::decode::with_service_context(|ctx| {
        let annotations = &mut AnnotationBuilder::new();
        let carriers = &mut crate::decode::source_carriers::SourceUnitCarriers::default();
        crate::decode::surfaces::fc05::transfer_fc05_cap_cylinders(
            ctx,
            &scan,
            &mut ir,
            annotations,
            &mut losses,
            carriers,
        )
    })
    .expect("transfer cap pair cylinder");
    let cylinder = ir
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id.as_str() == "creo:visibgeom:surface#7")
        .expect("transferred cylinder");
    let cadmpeg_ir::geometry::SurfaceGeometry::Solved(
        cadmpeg_ir::geometry::SolvedSurfaceGeometry::Cylinder(cylinder),
    ) = &cylinder.geometry
    else {
        panic!("expected cylinder geometry");
    };
    assert!(
        (cylinder.origin().get().x - 2.0).abs() < 1.0e-9,
        "expected reconciled x=2.0, got {}",
        cylinder.origin().get().x
    );
}
