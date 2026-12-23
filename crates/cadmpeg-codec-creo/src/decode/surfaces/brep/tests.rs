// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::serde_erase::json;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, SurfaceId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::AnnotationBuilder;

use super::{
    admitted_face_components, component_is_closed, curve_geometry_is_typed_nonlinear,
    is_neutral_face_reference, legacy_body_ownership_is_unambiguous, merge_body_components,
    model_typed_nonlinear_curve_ids, native_parameter_loop_polygon,
    ordered_native_parameter_face_loops, push_native_pcurve_candidate,
    split_neutral_component_shells, transfer_native_brep, BrepEdgeIndexes,
    BrepFaceCandidateIndexes, BrepSourceIndexes, BrepTransferDiagnostics, FaceAdmissionDetail,
    FaceAdmissionRejection, NativeBrepCurveEvidence, NativeCurveEvidence, NativePcurveCandidates,
    NativeSurfaceNamespaces, NeutralShellSpec,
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
mod pcurve_emission;
mod semicircle;
mod shell_references;
mod split_shells;

struct BrepEdgeIndexInput {
    rows: Vec<crate::curve::CurveTopologyRow>,
    native_vertices: BTreeMap<u32, [std::num::NonZeroU32; 2]>,
    solved_vertices: BTreeMap<u32, [f64; 3]>,
    ir: CadIr,
}

fn brep_edge_index_input() -> BrepEdgeIndexInput {
    let rows = vec![crate::curve::CurveTopologyRow {
        id: 10,
        type_byte: 0,
        feature_id: 1,
        directions: [0, 0],
        faces: [None, None],
        next_edges: [0, 0],
        offset: 0,
    }];
    let native_vertices = BTreeMap::from([(
        10,
        [1, 2].map(|id| std::num::NonZeroU32::new(id).expect("one-based vertex fixture")),
    )]);
    let solved_vertices = BTreeMap::from([(1, [0.0, 0.0, 0.0]), (2, [1.0, 0.0, 0.0])]);
    BrepEdgeIndexInput {
        rows,
        native_vertices,
        solved_vertices,
        ir: CadIr::empty(),
    }
}

#[test]
fn brep_edge_indexes_preserve_model_curve_multiplicity() {
    let BrepEdgeIndexInput {
        rows,
        native_vertices,
        solved_vertices,
        mut ir,
    } = brep_edge_index_input();
    let curve = Curve {
        parameter_range: None,
        id: CurveId::compose(&crate::identity::VISIBGEOM_CURVE, 10),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
        source_object: None,
    };
    let model_curves = |ir: &CadIr| {
        crate::decode::uniqueness::NumberedIdentityPositions::new(
            ir.geometry.curves.iter().map(|curve| curve.id.as_str()),
            "creo:visibgeom:curve#",
        )
    };
    ir.geometry.curves.push(curve.clone());
    let one = BrepEdgeIndexes::from_rows(
        &rows,
        &native_vertices,
        &solved_vertices,
        &model_curves(&ir),
    );
    assert_eq!(one.edge_vertices[&10], [1, 2]);
    assert_eq!(one.model_curve_counts[&10], 1);
    assert_eq!(one.admitted_edge_curves, BTreeSet::from([10]));
    ir.geometry.curves.push(curve);
    let duplicate = BrepEdgeIndexes::from_rows(
        &rows,
        &native_vertices,
        &solved_vertices,
        &model_curves(&ir),
    );
    assert_eq!(duplicate.model_curve_counts[&10], 2);
    assert!(duplicate.admitted_edge_curves.is_empty());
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

#[test]
fn brep_face_candidate_indexes_preserve_service_selection() {
    let scan = face_candidate_scan();
    let indexes =
        { BrepFaceCandidateIndexes::from_scan(&scan, &NativeSurfaceNamespaces::new(&scan)) };
    assert_eq!(indexes.loops_by_face[&5].len(), 1);
    assert_eq!(indexes.candidate_face_ids, BTreeSet::from([5]));
    assert_eq!(indexes.boundary_curve_ids, BTreeSet::from([10]));
    assert_eq!(indexes.legacy_nonvisible_face_reference_count, 0);
}

#[test]
fn brep_source_indexes_keep_last_duplicate_half_edge_and_incidence() {
    let mut scan = crate::test_support::empty_container_scan();
    let id = crate::topology::HalfEdgeId {
        curve_id: 10,
        side: crate::topology::Side::Zero,
    };
    for face_id in [5, 6] {
        scan.topology.half_edges.push(crate::topology::HalfEdge {
            id,
            face_id: std::num::NonZeroU32::new(face_id),
            next: None,
        });
        scan.topology
            .half_edge_vertex_incidence
            .push(crate::topology::HalfEdgeVertexIncidence {
                half_edge: id,
                start_vertex_id: std::num::NonZeroU32::new(face_id)
                    .expect("one-based vertex fixture"),
                end_vertex_id: None,
            });
    }
    let indexes = { BrepSourceIndexes::from_scan(&BTreeMap::new(), &scan) };
    assert_eq!(
        indexes.half_edges[&id]
            .face_id
            .map(std::num::NonZeroU32::get),
        Some(6)
    );
    assert_eq!(indexes.incidence[&id].start_vertex_id.get(), 6);
}

#[test]
fn brep_pcurve_candidates_preserve_source_order() {
    let candidates = {
        let mut candidates = NativePcurveCandidates::new();
        push_native_pcurve_candidate(&mut candidates, 10, 5, [[0.0, 0.0], [1.0, 0.0]], 4);
        push_native_pcurve_candidate(&mut candidates, 10, 5, [[1.0, 0.0], [2.0, 0.0]], 8);
        candidates
    };
    assert_eq!(candidates[&(10, 5)].len(), 2);
    assert_eq!(candidates[&(10, 5)][0].1, 4);
    assert_eq!(candidates[&(10, 5)][1].1, 8);
}

fn typed_curve_id_fixture() -> CadIr {
    let mut ir = CadIr::empty();
    let circle = |id: u32| Curve {
        parameter_range: None,
        id: CurveId::mint(format!("creo:visibgeom:curve#{id}")).expect("fixture curve identity"),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                1.0,
            )
            .expect("fixture circle"),
        )),
        source_object: None,
    };
    ir.geometry
        .curves
        .extend([circle(10), circle(10), circle(20)]);
    ir
}

#[test]
fn brep_typed_curve_ids_keep_each_distinct_id() {
    let ir = typed_curve_id_fixture();
    let ids = {
        model_typed_nonlinear_curve_ids(
            &ir,
            &crate::decode::source_carriers::SourceUnitCarriers::default(),
        )
    };
    assert_eq!(ids, BTreeSet::from([10, 20]));
    let nurbs = cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
        None,
        false,
    )
    .expect("valid NURBS fixture");
    assert!(curve_geometry_is_typed_nonlinear(
        &SolvedCurveGeometry::Nurbs(nurbs)
    ));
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
            (face_id, surface),
            incidence,
            solved_vertices,
            native_pcurves,
            curve_evidence,
        )
    })
    .expect("build the native parameter loop polygon")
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
            (face_id, surface),
            incidence,
            solved_vertices,
            native_pcurves,
            curve_evidence,
        )
    })
    .expect("order the native parameter face loops")
}

#[test]
fn face_admission_diagnostics_bound_samples_and_record_counts() {
    let mut diagnostics = BrepTransferDiagnostics {
        candidate_face_count: 6,
        admitted_face_count: 1,
        emitted_face_count: 1,
        ..BrepTransferDiagnostics::default()
    };
    {
        for face_id in 10..16 {
            diagnostics.reject_face(FaceAdmissionRejection::MissingLoops, face_id);
        }
    };

    let (count, samples) = diagnostics.evidence(FaceAdmissionRejection::MissingLoops);
    let samples = samples.collect::<Vec<_>>();
    assert_eq!(count, 6);
    assert_eq!(
        samples
            .iter()
            .map(|detail| detail.face_id)
            .collect::<Vec<_>>(),
        vec![10, 11, 12, 13]
    );
    let records = diagnostics.face_admission_rejection_records();
    assert_eq!(records.len(), 6);
    assert_eq!(records[0].id, "creo:brep:face_admission_rejection#10");
    assert_eq!(records[0].face_id, 10);
    assert_eq!(records[0].reason, "missing_loops");
    assert_eq!(records[5].face_id, 15);
    let mut coverage = cadmpeg_ir::report::decode::Coverage::default();
    (diagnostics.record_coverage(&mut coverage));
    assert_eq!(coverage["brep_candidate_face_count"], 6);
    assert_eq!(coverage["brep_admitted_face_count"], 1);
    assert_eq!(coverage["brep_emitted_face_count"], 1);
    assert_eq!(coverage["brep_rejected_face_count"], 6);
    assert_eq!(coverage["brep_rejected_face_missing_loops_count"], 6);
}

#[test]
fn brep_rejection_record_preserves_nested_operands_under_service_profile() {
    let mut diagnostics = BrepTransferDiagnostics::default();
    diagnostics.reject_face_with_detail(
        FaceAdmissionRejection::UnresolvedBoundaryVertices,
        FaceAdmissionDetail {
            face_id: 17,
            boundary_half_edges: vec![crate::topology::HalfEdgeId {
                curve_id: 4,
                side: crate::topology::Side::Zero,
            }],
            vertex_ids: vec![9],
        },
    );
    let records = diagnostics.face_admission_rejection_records();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].id, "creo:brep:face_admission_rejection#17");
    assert_eq!(records[0].reason, "unresolved_boundary_vertices");
    assert_eq!(records[0].boundary_half_edges[0].curve_id, 4);
    assert_eq!(records[0].vertex_ids, [9]);
}

#[test]
fn face_admission_diagnostics_report_missing_surface_carrier() {
    let mut diagnostics = BrepTransferDiagnostics::default();
    diagnostics.reject_face(FaceAdmissionRejection::MissingSurfaceCarrier, 42);

    let (count, samples) = diagnostics.evidence(FaceAdmissionRejection::MissingSurfaceCarrier);
    let samples = samples.collect::<Vec<_>>();
    assert_eq!(count, 1);
    assert_eq!(
        samples
            .iter()
            .map(|detail| detail.face_id)
            .collect::<Vec<_>>(),
        vec![42]
    );
    let mut coverage = cadmpeg_ir::report::decode::Coverage::default();
    (diagnostics.record_coverage(&mut coverage));
    assert_eq!(coverage["brep_rejected_face_count"], 1);
    assert_eq!(
        coverage["brep_rejected_face_missing_surface_carrier_count"],
        1
    );
}

#[test]
fn brep_diagnostics_report_component_gate_inputs() {
    let diagnostics = BrepTransferDiagnostics {
        admitted_component_count: 3,
        selected_body_count: None,
        ..BrepTransferDiagnostics::default()
    };
    let mut coverage = cadmpeg_ir::report::decode::Coverage::default();
    (diagnostics.record_coverage(&mut coverage));

    assert_eq!(coverage["brep_admitted_component_count"], 3);
    assert_eq!(coverage["brep_selected_body_count"], 0);
    assert_eq!(coverage["brep_selected_body_count_unresolved"], 1);
}

#[test]
fn explicit_single_body_merges_disconnected_components() {
    let merged = {
        merge_body_components(vec![
            NeutralShellSpec {
                faces: vec![1.into(), 2.into()],
                wire_curves: BTreeSet::from([10]),
            },
            NeutralShellSpec {
                faces: vec![3.into()],
                wire_curves: BTreeSet::from([11, 12]),
            },
        ])
    };

    assert_eq!(
        merged,
        vec![NeutralShellSpec {
            faces: vec![1.into(), 2.into(), 3.into()],
            wire_curves: BTreeSet::from([10, 11, 12])
        }]
    );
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
    scan.surfaces.rows.push(crate::surface::SurfaceRow {
        id: 5,
        kind: crate::surface::SurfaceKind::Plane,
        feature_id: 0,
        reversed: false,
        boundary_type: crate::surface::BoundaryType::Code00,
        next_surface: 0,
        offset: 0,
    });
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
    scan.surfaces.rows.push(crate::surface::SurfaceRow {
        id: 5,
        kind: crate::surface::SurfaceKind::Plane,
        feature_id: 0,
        reversed: false,
        boundary_type: crate::surface::BoundaryType::Code00,
        next_surface: 0,
        offset: 0,
    });
    scan.surfaces
        .nonvisible_rows
        .push(crate::surface::SurfaceRow {
            id: 7,
            kind: crate::surface::SurfaceKind::Plane,
            feature_id: 0,
            reversed: false,
            boundary_type: crate::surface::BoundaryType::Code00,
            next_surface: 0,
            offset: 0,
        });

    let neutral = |scan: &crate::container::ContainerScan, face_id| {
        is_neutral_face_reference(scan, &NativeSurfaceNamespaces::new(scan), face_id)
    };
    assert!(neutral(&scan, 5));
    assert!(!neutral(&scan, 7));

    scan.framing.layout = crate::container::Layout::Nd;
    assert!(neutral(&scan, 7));
}

#[test]
fn partitions_face_shells_and_retains_unattached_wire_curves() {
    let faces = [1.into(), 2.into(), 3.into()];
    let face_adjacency = BTreeMap::from([
        (1.into(), BTreeSet::from([2.into()])),
        (2.into(), BTreeSet::from([1.into()])),
        (3.into(), BTreeSet::new()),
    ]);
    let face_vertices = BTreeMap::from([
        (1.into(), BTreeSet::from([10, 11])),
        (2.into(), BTreeSet::from([11, 12])),
        (3.into(), BTreeSet::from([30, 31])),
    ]);
    let edge_vertices = BTreeMap::from([(100, [11, 12]), (101, [40, 41])]);

    let shells = {
        split_neutral_component_shells(
            &faces,
            &BTreeSet::from([100, 101]),
            &face_adjacency,
            &face_vertices,
            &edge_vertices,
        )
    };

    assert_eq!(
        shells,
        vec![
            NeutralShellSpec {
                faces: vec![1.into(), 2.into()],
                wire_curves: BTreeSet::from([100]),
            },
            NeutralShellSpec {
                faces: vec![3.into()],
                wire_curves: BTreeSet::new(),
            },
            NeutralShellSpec {
                faces: Vec::new(),
                wire_curves: BTreeSet::from([101]),
            },
        ]
    );
}

#[test]
fn retains_wire_curve_when_shell_attachment_is_ambiguous() {
    let faces = [1.into(), 2.into()];
    let face_adjacency = BTreeMap::from([(1.into(), BTreeSet::new()), (2.into(), BTreeSet::new())]);
    let face_vertices = BTreeMap::from([
        (1.into(), BTreeSet::from([10, 11])),
        (2.into(), BTreeSet::from([20, 21])),
    ]);
    let edge_vertices = BTreeMap::from([(100, [10, 20])]);

    assert_eq!(
        split_neutral_component_shells(
            &faces,
            &BTreeSet::from([100]),
            &face_adjacency,
            &face_vertices,
            &edge_vertices,
        ),
        vec![
            NeutralShellSpec {
                faces: vec![1.into()],
                wire_curves: BTreeSet::new(),
            },
            NeutralShellSpec {
                faces: vec![2.into()],
                wire_curves: BTreeSet::new(),
            },
            NeutralShellSpec {
                faces: Vec::new(),
                wire_curves: BTreeSet::from([100]),
            },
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

#[test]
fn native_parameter_loops_order_non_planar_cylindrical_face() {
    let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
        cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
        )
        .expect("valid CylinderSurface fixture"),
    ));
    let make_loop = |first_curve| {
        crate::test_support::closed_loop(
            std::num::NonZeroU32::new(5),
            (0_u32..4)
                .map(|index| crate::topology::HalfEdgeId {
                    curve_id: first_curve + index,
                    side: crate::topology::Side::Zero,
                })
                .collect(),
        )
    };
    let outer = make_loop(10);
    let inner = make_loop(20);
    let outer_polygon = [[0.0, 0.0], [1.0, 0.0], [1.0, 4.0], [0.0, 4.0]];
    let inner_polygon = [[0.25, 1.0], [0.75, 1.0], [0.75, 3.0], [0.25, 3.0]];
    let mut bindings = Vec::new();
    let mut solved_vertices = BTreeMap::new();
    let mut native_pcurves = BTreeMap::<(u32, u32), Vec<([[f64; 2]; 2], usize)>>::new();
    for (base_vertex, (lp, polygon)) in [
        (1_u32, (&outer, outer_polygon)),
        (5_u32, (&inner, inner_polygon)),
    ] {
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
    let incidence = bindings
        .iter()
        .map(|binding| (binding.half_edge, binding))
        .collect::<BTreeMap<_, _>>();

    let curve_positions = crate::decode::uniqueness::NumberedIdentityPositions::new(
        std::iter::empty::<&str>(),
        "creo:visibgeom:curve#",
    );
    let source_carriers = crate::decode::source_carriers::SourceUnitCarriers::default();
    let curve_evidence = NativeCurveEvidence {
        typed_nonlinear_curve_ids: &BTreeSet::new(),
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

#[test]
fn native_parameter_loops_admit_proven_two_edge_circles() {
    let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("valid PlaneSurface fixture"),
    ));
    let outer = crate::test_support::closed_loop(
        std::num::NonZeroU32::new(5),
        [10_u32, 11]
            .into_iter()
            .map(|curve_id| crate::topology::HalfEdgeId {
                curve_id,
                side: crate::topology::Side::Zero,
            })
            .collect(),
    );
    let inner = crate::test_support::closed_loop(
        std::num::NonZeroU32::new(5),
        [20_u32, 21]
            .into_iter()
            .map(|curve_id| crate::topology::HalfEdgeId {
                curve_id,
                side: crate::topology::Side::Zero,
            })
            .collect(),
    );
    let bindings = [(10, 1, 2), (11, 2, 1), (20, 3, 4), (21, 4, 3)]
        .into_iter()
        .map(|(curve_id, start_vertex_id, end_vertex_id)| {
            crate::topology::HalfEdgeVertexIncidence {
                half_edge: crate::topology::HalfEdgeId {
                    curve_id,
                    side: crate::topology::Side::Zero,
                },
                start_vertex_id: std::num::NonZeroU32::new(start_vertex_id)
                    .expect("one-based vertex fixture"),
                end_vertex_id: std::num::NonZeroU32::new(end_vertex_id),
            }
        })
        .collect::<Vec<_>>();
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
    let circle = |id, radius| Curve {
        parameter_range: None,
        id: CurveId::mint(format!("creo:visibgeom:curve#{id}")).expect("identity grammar"),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                radius,
            )
            .expect("valid CircleCurve fixture"),
        )),
        source_object: None,
    };
    let model_curves = vec![
        circle(10, 2.0),
        circle(11, 2.0),
        circle(20, 1.0),
        circle(21, 1.0),
    ];
    let typed_nonlinear_curve_ids = BTreeSet::from([10, 11, 20, 21]);
    let curve_positions = crate::decode::uniqueness::NumberedIdentityPositions::new(
        model_curves.iter().map(|curve| curve.id.as_str()),
        "creo:visibgeom:curve#",
    );
    let source_carriers = crate::decode::source_carriers::SourceUnitCarriers::default();
    let curve_evidence = NativeCurveEvidence {
        typed_nonlinear_curve_ids: &typed_nonlinear_curve_ids,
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
    let empty_typed = BTreeSet::new();
    assert!(native_parameter_loop_polygon_service(
        &outer,
        5,
        &surface,
        &incidence,
        &solved_vertices,
        &native_pcurves,
        NativeCurveEvidence {
            typed_nonlinear_curve_ids: &empty_typed,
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
    scan.surfaces.rows.push(crate::surface::SurfaceRow {
        id: 5,
        kind: crate::surface::SurfaceKind::Plane,
        feature_id: 0,
        reversed: false,
        boundary_type: crate::surface::BoundaryType::Code00,
        next_surface: 0,
        offset: 0,
    });
    scan.planes
        .positional_frames
        .push(crate::surface::OutlinePlane {
            surface_id: 5,
            origin: [0.0, 0.0, 0.0],
            normal: cadmpeg_ir::units::UnitVector3::Z_AXIS,
            u_axis: cadmpeg_ir::units::UnitVector3::X_AXIS,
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
    ir.geometry.surfaces.push(Surface {
        id: SurfaceId::mint("creo:visibgeom:surface#5".to_string()).expect("identity grammar"),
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
    for (id, origin, direction) in [
        (10, Point3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0)),
        (11, Point3::new(1.0, 0.0, 0.0), Vector3::new(0.0, 1.0, 0.0)),
        (
            12,
            Point3::new(1.0, 1.0, 0.0),
            Vector3::new(-1.0, -1.0, 0.0),
        ),
    ] {
        let curve = Curve {
            parameter_range: None,
            id: CurveId::mint(format!("creo:visibgeom:curve#{id}")).expect("identity grammar"),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
                cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                    origin,
                    direction.unit().expect("valid LineCurve fixture"),
                )
                .expect("valid LineCurve fixture"),
            )),
            source_object: None,
        };
        ir.geometry.curves.extend([curve.clone(), curve]);
    }

    let counts = crate::decode::with_service_context(|ctx| {
        transfer_native_brep(
            ctx,
            &scan,
            &mut ir,
            &mut AnnotationBuilder::new(),
            NativeBrepCurveEvidence {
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
    scan.surfaces.rows.push(crate::surface::SurfaceRow {
        id: 6,
        kind: crate::surface::SurfaceKind::Plane,
        feature_id: 0,
        reversed: false,
        boundary_type: crate::surface::BoundaryType::Code00,
        next_surface: 0,
        offset: 0,
    });
    for pcurve in &mut scan.curves.pcurves {
        pcurve.faces = [5, 6].map(std::num::NonZeroU32::new);
        pcurve.face_1_endpoints = pcurve.face_0_endpoints;
    }
    ir.geometry.surfaces.push(Surface {
        id: SurfaceId::mint("creo:visibgeom:surface#5".to_string()).expect("identity grammar"),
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
    ir.geometry.surfaces.push(Surface {
        id: SurfaceId::mint("creo:visibgeom:surface#6".to_string()).expect("identity grammar"),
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

    let counts = crate::decode::with_service_context(|ctx| {
        transfer_native_brep(
            ctx,
            &scan,
            &mut ir,
            &mut AnnotationBuilder::new(),
            NativeBrepCurveEvidence {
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
    let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("plane"),
    ));
    let outer_points: Vec<[f64; 2]> = vec![[-5.0, -3.0], [5.0, -3.0], [5.0, 3.0], [-5.0, 3.0]];
    for (second_center, admitted) in [(2.0, true), (4.0, false), (-1.0, false)] {
        let mut curves = Vec::new();
        for (index, start) in outer_points.iter().enumerate() {
            let end = outer_points[(index + 1) % outer_points.len()];
            let length = (end[0] - start[0]).hypot(end[1] - start[1]);
            curves.push(Curve {
                id: CurveId::mint(format!("creo:visibgeom:curve#{}", index + 1)).expect("id"),
                parameter_range: None,
                source_object: None,
                geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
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
            });
        }
        for (id, center) in [(5, -2.0), (6, -2.0), (7, second_center), (8, second_center)] {
            curves.push(Curve {
                id: CurveId::mint(format!("creo:visibgeom:curve#{id}")).expect("id"),
                parameter_range: None,
                source_object: None,
                geometry: CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                    cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                        Point3::new(center, 0.0, 0.0),
                        Vector3::new(0.0, 0.0, 1.0),
                        Vector3::new(1.0, 0.0, 0.0),
                        1.0,
                    )
                    .expect("circle"),
                )),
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
                curve_positions: &crate::decode::uniqueness::NumberedIdentityPositions::new(
                    curves.iter().map(|curve| curve.id.as_str()),
                    "creo:visibgeom:curve#",
                ),
                typed_nonlinear_curve_ids: &BTreeSet::from([5, 6, 7, 8]),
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
    source.surfaces.rows.push(crate::surface::SurfaceRow {
        id: 1,
        kind: crate::surface::SurfaceKind::Plane,
        feature_id: 4,
        reversed: false,
        boundary_type: crate::surface::BoundaryType::Code00,
        next_surface: 0,
        offset: 0,
    });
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
    let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("plane"),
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
            curves.push(Curve {
                id: CurveId::mint(format!("creo:visibgeom:curve#{}", index + 1)).expect("id"),
                parameter_range: None,
                source_object: None,
                geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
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
            });
        }
        for (id, center) in [(5, -2.0), (6, -2.0), (7, second_center), (8, second_center)] {
            curves.push(Curve {
                id: CurveId::mint(format!("creo:visibgeom:curve#{id}")).expect("id"),
                parameter_range: Some(
                    cadmpeg_ir::topology::IncreasingParameterInterval::new([
                        0.0,
                        if half_turn {
                            std::f64::consts::PI
                        } else {
                            std::f64::consts::FRAC_PI_2
                        },
                    ])
                    .expect("increasing arc"),
                ),
                source_object: None,
                geometry: CurveGeometry::Solved(SolvedCurveGeometry::Circle(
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
                curve_positions: &crate::decode::uniqueness::NumberedIdentityPositions::new(
                    curves.iter().map(|curve| curve.id.as_str()),
                    "creo:visibgeom:curve#",
                ),
                typed_nonlinear_curve_ids: &BTreeSet::from([5, 6, 7, 8]),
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
                curve_positions: &crate::decode::uniqueness::NumberedIdentityPositions::new(
                    curves.iter().map(|curve| curve.id.as_str()),
                    "creo:visibgeom:curve#",
                ),
                typed_nonlinear_curve_ids: &BTreeSet::from([5, 6, 7, 8]),
                source_carriers: &carriers,
            };
            assert_eq!(
                super::projected_circle_loop_polygon(
                    &first_hole,
                    (5, &surface),
                    &incidence,
                    &points,
                    &BTreeMap::new(),
                    evidence
                ),
                Some(vec![[-1.0, 0.0], [-3.0, 0.0]])
            );
            points.insert(1, [-1.0, 0.0, 1.0]);
            assert!(super::projected_circle_loop_polygon(
                &first_hole,
                (5, &surface),
                &incidence,
                &points,
                &BTreeMap::new(),
                evidence
            )
            .is_none());
            points.insert(1, [-1.0, 0.0, 0.0]);
            let native = BTreeMap::from([((5, 5), vec![([[99.0, 99.0], [99.0, 99.0]], 0)])]);
            assert!(super::projected_circle_loop_polygon(
                &first_hole,
                (5, &surface),
                &incidence,
                &points,
                &native,
                evidence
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
        companion.extend([12, 0x24, 4, 1, 0, 0]);
        companion.extend([
            0x15, 0x18, 0x18, 0x2f, 0x18, 0, 0x48, 0, 0, 0x2f, 0x08, 0, 0x48, 0, 0, 0x2f, 0, 0,
            0x2f, 0x14, 0, 0x2f, 0x10, 0,
        ]);
        companion.push(0xe3);
        companion.extend(frame);
        companion.extend([0x2f, 0, 0, 0xe3]);
        companion.extend(b"crv_array\0\xf3\xf8\0");
        let companion = crate::decode::with_service_context(|ctx| {
            crate::surface::parameter_records_with_losses(ctx, &companion, &mut losses)
        })
        .expect("companion cylinder");
        let companion = companion[0]
            .positional_cylinder_frame()
            .expect("complementary angular bounds");
        let points = [[2.0, 3.0, 4.0], [2.0, 3.0, -2.0]];
        let residual = f64::from_bits(0x3c80_0000_0000_0000);
        let paths = [[[0.0, 0.0], [residual, 6.0]], [[0.0, 0.0], [0.0, 6.0]]];
        assert!(matches!(
            crate::decode::sweep::revolution_carriers::bounded_generator(
                &[cylinder, companion],
                points,
                paths
            ),
            Some(CurveGeometry::Solved(SolvedCurveGeometry::Line(_)))
        ));
        let mut full_turn = paths;
        full_turn[0][1][0] = std::f64::consts::TAU;
        assert!(
            crate::decode::sweep::revolution_carriers::bounded_generator(
                &[cylinder, companion],
                points,
                full_turn
            )
            .is_none()
        );
        let mut without_constant_path = paths;
        without_constant_path[1][1][0] = residual;
        assert!(
            crate::decode::sweep::revolution_carriers::bounded_generator(
                &[cylinder, companion],
                points,
                without_constant_path
            )
            .is_none()
        );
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
                &scan,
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
                &scan,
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

#[test]
fn paired_cylinder_admission_withdraws_sampled_carrier_loss() {
    let mut scan = crate::test_support::empty_container_scan();
    for id in [10_u32, 11] {
        scan.surfaces.rows.push(crate::surface::SurfaceRow {
            id,
            kind: crate::surface::SurfaceKind::Cylinder,
            feature_id: 0,
            reversed: false,
            boundary_type: crate::surface::BoundaryType::Code00,
            next_surface: 0,
            offset: 0,
        });
    }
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
        .collect::<Vec<_>>();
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
    let surface = |id: u32, geometry: SolvedSurfaceGeometry| Surface {
        id: SurfaceId::mint(format!("creo:visibgeom:surface#{id}")).expect("identity grammar"),
        geometry: SurfaceGeometry::Solved(geometry),
        source_object: None,
    };
    let mut ir = CadIr::empty();
    ir.geometry
        .surfaces
        .push(surface(10, SolvedSurfaceGeometry::Cylinder(large)));
    ir.geometry
        .surfaces
        .push(surface(11, SolvedSurfaceGeometry::Cylinder(small)));
    let losses = vec![
        crate::loss::CreoLossCode::SampledPcurveCarrierUnresolved
            .note("Curve 7 chart on face 10 has samples outside its analytic candidate; its sampled path remains native".to_string()),
        crate::loss::CreoLossCode::SampledPcurveCarrierUnresolved
            .note("Curve 7 chart on face 11 has samples outside its analytic candidate; its sampled path remains native".to_string()),
    ];
    let mut losses = losses;
    crate::decode::with_service_context(|ctx| {
        transfer_native_brep(
            ctx,
            &scan,
            &mut ir,
            &mut AnnotationBuilder::new(),
            NativeBrepCurveEvidence {
                derived_intersections: &BTreeSet::new(),
                nurbs_endpoints: &BTreeSet::new(),
            },
            &mut losses,
            &mut crate::decode::source_carriers::SourceUnitCarriers::default(),
        )
    })
    .expect("transfer paired cylinder curve");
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
fn chart_polygon_hole_loops_admit_a_circle_outer_boundary() {
    let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("valid PlaneSurface fixture"),
    ));
    let circle_loop = crate::test_support::closed_loop(
        std::num::NonZeroU32::new(5),
        [10_u32, 11]
            .into_iter()
            .map(|curve_id| crate::topology::HalfEdgeId {
                curve_id,
                side: crate::topology::Side::Zero,
            })
            .collect(),
    );
    let square_loop = crate::test_support::closed_loop(
        std::num::NonZeroU32::new(5),
        [20_u32, 21, 22, 23]
            .into_iter()
            .map(|curve_id| crate::topology::HalfEdgeId {
                curve_id,
                side: crate::topology::Side::Zero,
            })
            .collect(),
    );
    let bindings = [
        (10, 1, 2),
        (11, 2, 1),
        (20, 3, 4),
        (21, 4, 5),
        (22, 5, 6),
        (23, 6, 3),
    ]
    .into_iter()
    .map(
        |(curve_id, start_vertex_id, end_vertex_id)| crate::topology::HalfEdgeVertexIncidence {
            half_edge: crate::topology::HalfEdgeId {
                curve_id,
                side: crate::topology::Side::Zero,
            },
            start_vertex_id: std::num::NonZeroU32::new(start_vertex_id)
                .expect("one-based vertex fixture"),
            end_vertex_id: std::num::NonZeroU32::new(end_vertex_id),
        },
    )
    .collect::<Vec<_>>();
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
    let circle = |id, radius| Curve {
        parameter_range: None,
        id: CurveId::mint(format!("creo:visibgeom:curve#{id}")).expect("identity grammar"),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                radius,
            )
            .expect("valid CircleCurve fixture"),
        )),
        source_object: None,
    };
    let model_curves = vec![circle(10, 5.0), circle(11, 5.0)];
    let typed_nonlinear_curve_ids = BTreeSet::from([10, 11]);
    let curve_positions = crate::decode::uniqueness::NumberedIdentityPositions::new(
        model_curves.iter().map(|curve| curve.id.as_str()),
        "creo:visibgeom:curve#",
    );
    let source_carriers = crate::decode::source_carriers::SourceUnitCarriers::default();
    let loops = [&circle_loop, &square_loop];
    let ordered = crate::decode::with_service_context(|ctx| {
        super::ordered_chart_polygon_hole_loops(
            ctx,
            &loops,
            (5, &surface),
            &incidence,
            &solved_vertices,
            &native_pcurves,
            NativeCurveEvidence {
                typed_nonlinear_curve_ids: &typed_nonlinear_curve_ids,
                model_curves: &model_curves,
                curve_positions: &curve_positions,
                source_carriers: &source_carriers,
            },
        )
    })
    .expect("order the chart polygon hole loops")
    .expect("circle outer boundary with a polygon hole");
    assert_eq!(ordered.len(), 2);
    assert_eq!(ordered[0].half_edges().len(), 2);
    assert_eq!(ordered[1].half_edges().len(), 4);
}
