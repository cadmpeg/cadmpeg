// SPDX-License-Identifier: Apache-2.0

use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::FRAC_PI_4;
use std::num::NonZeroU32;

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::ids::{CurveId, SurfaceId};
use cadmpeg_ir::topology::BodyKind;
use cadmpeg_ir::AnnotationBuilder;

use crate::curve::PcurveEndpoints;
use crate::test_support::ruled_rows::{surface_row, Rail};
use crate::topology::{HalfEdge, HalfEdgeId, HalfEdgeVertexIncidence, Side, TopologicalVertex};

fn half_edge(curve_id: u32, side: Side) -> HalfEdgeId {
    HalfEdgeId { curve_id, side }
}

fn closed_body() -> (crate::container::ContainerScan<'static>, CadIr) {
    let mut scan = crate::test_support::empty_container_scan();
    scan.framing.layout = crate::container::Layout::Nd;
    scan.framing.declared_body_count = Some(1);
    let mut ir = CadIr::empty();
    for (face, origin, normal, reference, reversed) in [
        (1, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], true),
        (2, [0.0, 0.0, 6.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], false),
        (3, [0.0; 3], [0.0, -1.0, 0.0], [1.0, 0.0, 0.0], false),
        (4, [0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], true),
    ] {
        let mut row =
            crate::test_support::surface_row(face, crate::surface::SurfaceKind::Plane, 4, 0);
        row.reversed = reversed;
        scan.surfaces.rows.push(row);
        ir.geometry.surfaces.push(Surface::new(
            SurfaceId::mint(format!("creo:visibgeom:surface#{face}")).expect("surface id"),
            SurfaceGeometry::Solved(crate::test_support::plane_geometry(
                origin, normal, reference,
            )),
        ));
    }
    let middle = [2.0_f64.sqrt(), 2.0_f64.sqrt(), 6.0];
    let quarter_bound = std::iter::once(0xed)
        .chain(FRAC_PI_4.to_be_bytes())
        .collect::<Vec<_>>();
    for (face, line, arc) in [
        (
            5,
            Rail::Line {
                ends: [[2.0, 2.0, 0.0], [4.0, 0.0, 0.0]],
                flip: 0xf6,
            },
            Rail::Arc {
                center: [0.0, 0.0, 6.0],
                radius: 2.0,
                ends: [[2.0, 0.0, 6.0], middle],
                bounds: [vec![0x18], quarter_bound.clone()],
                flip: 1,
            },
        ),
        (
            6,
            Rail::Line {
                ends: [[2.0, 2.0, 0.0], [0.0, 4.0, 0.0]],
                flip: 1,
            },
            Rail::Arc {
                center: [0.0, 0.0, 6.0],
                radius: 2.0,
                ends: [middle, [0.0, 2.0, 6.0]],
                bounds: [quarter_bound, vec![0x12]],
                flip: 1,
            },
        ),
    ] {
        let ruled = surface_row(face, false, &[line, arc]);
        scan.surfaces.rows.extend(crate::surface::rows(&ruled));
        scan.surfaces.parameters.extend(
            crate::decode::with_service_context(|ctx| {
                crate::surface::parameter_records(ctx, &ruled)
            })
            .expect("ruled parameters"),
        );
    }
    let vertices = BTreeMap::from([
        (1, [4.0, 0.0, 0.0]),
        (2, [0.0, 4.0, 0.0]),
        (3, [0.0; 3]),
        (4, [2.0, 0.0, 6.0]),
        (5, [0.0, 2.0, 6.0]),
        (6, [0.0, 0.0, 6.0]),
        (7, [2.0, 2.0, 0.0]),
        (8, middle),
    ]);
    let mut starts = BTreeMap::<u32, Vec<HalfEdgeId>>::new();
    for (curve, [start, end], faces) in [
        (10, [1, 7], [5, 1]),
        (11, [2, 3], [4, 1]),
        (12, [3, 1], [3, 1]),
        (13, [4, 8], [2, 5]),
        (14, [5, 6], [2, 4]),
        (15, [6, 4], [2, 3]),
        (16, [1, 4], [3, 5]),
        (17, [2, 5], [6, 4]),
        (18, [3, 6], [4, 3]),
        (19, [7, 8], [5, 6]),
        (20, [7, 2], [6, 1]),
        (21, [8, 5], [2, 6]),
    ] {
        let points = [
            *vertices.get(&start).expect("start"),
            *vertices.get(&end).expect("end"),
        ];
        let chart = |face| match (face, curve) {
            (5, 10) => [[0.0, 0.0], [1.0, 0.0]],
            (5, 13) => [[0.0, 1.0], [1.0, 1.0]],
            (5, 16) => [[0.0, 0.0], [0.0, 1.0]],
            (5, 19) | (6, 17) => [[1.0, 0.0], [1.0, 1.0]],
            (6, 19) => [[0.0, 0.0], [0.0, 1.0]],
            (6, 20) => [[0.0, 0.0], [1.0, 0.0]],
            (6, 21) => [[0.0, 1.0], [1.0, 1.0]],
            (1 | 2, _) => points.map(|[x, y, _]| [x, y]),
            (3, _) => points.map(|[x, _, z]| [x, z]),
            (4, _) => points.map(|[_, y, z]| [y, z]),
            _ => panic!("face chart"),
        };
        scan.curves
            .topology_rows
            .push(crate::curve::CurveTopologyRow {
                directions: [1, 0xf6],
                ..crate::test_support::curve_topology_row(curve, 0, faces)
            });
        scan.curves.pcurves.push(PcurveEndpoints {
            curve_id: curve,
            faces: faces.map(NonZeroU32::new),
            face_0_endpoints: chart(faces[0]),
            face_1_endpoints: chart(faces[1]),
            offset: 0,
        });
        for (side, face, from, to) in [
            (Side::Zero, faces[0], start, end),
            (Side::One, faces[1], end, start),
        ] {
            let id = half_edge(curve, side);
            scan.topology.half_edges.push(HalfEdge {
                id,
                face_id: NonZeroU32::new(face),
                next: None,
            });
            scan.topology
                .half_edge_vertex_incidence
                .push(HalfEdgeVertexIncidence {
                    half_edge: id,
                    start_vertex_id: NonZeroU32::new(from).expect("vertex"),
                    end_vertex_id: NonZeroU32::new(to),
                });
            starts.entry(from).or_default().push(id);
        }
    }
    for (vertex, starts) in starts {
        scan.topology
            .vertices
            .push(TopologicalVertex::new_for_test(vertex, starts).expect("vertex orbit"));
    }
    for (face, edges) in [
        (
            1,
            vec![
                (12, Side::One),
                (11, Side::One),
                (20, Side::One),
                (10, Side::One),
            ],
        ),
        (
            2,
            vec![
                (13, Side::Zero),
                (21, Side::Zero),
                (14, Side::Zero),
                (15, Side::Zero),
            ],
        ),
        (
            3,
            vec![
                (12, Side::Zero),
                (16, Side::Zero),
                (15, Side::One),
                (18, Side::One),
            ],
        ),
        (
            4,
            vec![
                (11, Side::Zero),
                (18, Side::Zero),
                (14, Side::One),
                (17, Side::One),
            ],
        ),
        (
            5,
            vec![
                (10, Side::Zero),
                (19, Side::Zero),
                (13, Side::One),
                (16, Side::One),
            ],
        ),
        (
            6,
            vec![
                (20, Side::Zero),
                (17, Side::Zero),
                (21, Side::One),
                (19, Side::One),
            ],
        ),
    ] {
        scan.topology.loops.push(crate::test_support::closed_loop(
            NonZeroU32::new(face),
            edges
                .into_iter()
                .map(|(curve, side)| half_edge(curve, side))
                .collect(),
        ));
    }
    scan.topology.face_components.push(
        crate::topology::FaceComponent::new_for_test(vec![1, 2, 3, 4, 5, 6], (10..=21).collect())
            .expect("closed component"),
    );
    (scan, ir)
}

#[test]
fn ruled_surface_presence_and_closed_face_loops_admit_a_solid() {
    for (with_surface, contradictory_path) in [(false, false), (true, false), (true, true)] {
        let (mut scan, mut ir) = closed_body();
        if contradictory_path {
            scan.curves
                .pcurves
                .iter_mut()
                .find(|path| path.curve_id == 19)
                .expect("shared ruling")
                .face_0_endpoints = [[0.0, 0.0], [0.0, 1.0]];
        }
        ir.geometry.curves.push(Curve::new(
            CurveId::mint("creo:visibgeom:curve#13").expect("curve id"),
            CurveGeometry::Solved(crate::test_support::circle_geometry(
                [0.0, 0.0, 6.0],
                [0.0, 0.0, 1.0],
                [-1.0, 0.0, 0.0],
                2.0,
            )),
        ));
        let mut annotations = AnnotationBuilder::new();
        let mut source = crate::decode::source_carriers::SourceUnitCarriers::default();
        let mut losses = Vec::new();
        let counts = crate::decode::with_service_context(|ctx| {
            if with_surface {
                assert_eq!(
                    crate::decode::surfaces::positional::transfer_positional_ruled_arc_z_surfaces(
                        ctx,
                        &scan,
                        &mut ir,
                        &mut annotations,
                        &mut source
                    )?,
                    2
                );
            }
            let carriers = crate::decode::analytic::carriers::PlacedCarrierState::new(&scan)?;
            let counts = super::super::transfer_native_brep(
                ctx,
                &scan,
                &mut ir,
                &mut annotations,
                super::super::NativeBrepInputs {
                    carriers: &carriers,
                    derived_intersections: &BTreeSet::new(),
                    nurbs_endpoints: &BTreeSet::new(),
                },
                &mut losses,
                &mut source,
            )?;
            crate::decode::root_definition(ctx, &mut ir).map(|_| counts)
        })
        .expect("transfer the closed body");
        ir.finalize();
        let ruled_face = ir
            .geometry
            .faces
            .iter()
            .find(|face| face.id.as_str() == "creo:visibgeom:face#5");
        assert_eq!(ruled_face.is_some(), with_surface);
        let body = ir.geometry.bodies.first().expect("body");
        assert_eq!(
            body.kind,
            if with_surface {
                BodyKind::Solid
            } else {
                // The shared ruling belongs to neither remaining face.
                BodyKind::General
            }
        );
        if with_surface {
            assert_eq!(counts.diagnostics.admitted_face_count, 6);
            assert_eq!(ir.geometry.coedges.len(), 24);
            if contradictory_path {
                assert!(!ir
                    .geometry
                    .pcurves
                    .iter()
                    .any(|pcurve| pcurve.id.as_str() == "creo:visibgeom:pcurve#19:5"));
                assert!(losses.iter().any(|loss| loss.code
                    == crate::loss::CreoLossCode::VisibGeomCurveUntransferred.kind()));
            } else {
                assert!(ir
                    .geometry
                    .coedges
                    .iter()
                    .all(|coedge| !coedge.pcurves.is_empty()));
            }
            let curved_edge = ir
                .geometry
                .curves
                .iter()
                .find(|curve| curve.id.as_str() == "creo:visibgeom:curve#13")
                .expect("upper rail edge");
            assert!(matches!(
                curved_edge.geometry.solved(),
                Some(SolvedCurveGeometry::Circle(_))
            ));
            assert_eq!(
                curved_edge
                    .parameter_range
                    .map(cadmpeg_ir::scalar::IncreasingParameterInterval::endpoints),
                Some([0.0, FRAC_PI_4])
            );
            if !contradictory_path {
                let validation =
                    cadmpeg_check::validate::validate_neutral(&ir).expect("validate the solid");
                assert!(validation.is_ok(), "{validation:#?}");
            }
        } else {
            assert_eq!(
                counts
                    .diagnostics
                    .evidence(super::super::FaceAdmissionRejection::MissingSurfaceCarrier)
                    .0,
                2
            );
        }
    }
}

#[test]
fn a_component_of_edges_without_a_face_makes_a_wire_body() {
    let (mut scan, mut ir) = closed_body();
    scan.framing.declared_body_count = Some(2);
    let faces = [7, 8];
    scan.curves
        .topology_rows
        .push(crate::curve::CurveTopologyRow {
            directions: [1, 0xf6],
            ..crate::test_support::curve_topology_row(22, 0, faces)
        });
    for (side, face, from, to) in [(Side::Zero, faces[0], 1, 8), (Side::One, faces[1], 8, 1)] {
        let id = half_edge(22, side);
        scan.topology.half_edges.push(HalfEdge {
            id,
            face_id: NonZeroU32::new(face),
            next: None,
        });
        scan.topology
            .half_edge_vertex_incidence
            .push(HalfEdgeVertexIncidence {
                half_edge: id,
                start_vertex_id: NonZeroU32::new(from).expect("vertex"),
                end_vertex_id: NonZeroU32::new(to),
            });
    }
    scan.topology.face_components.push(
        crate::topology::FaceComponent::new_for_test(faces.to_vec(), vec![22])
            .expect("a component of one edge"),
    );

    let mut annotations = AnnotationBuilder::new();
    let mut source = crate::decode::source_carriers::SourceUnitCarriers::default();
    let mut losses = Vec::new();
    crate::decode::with_service_context(|ctx| {
        let carriers = crate::decode::analytic::carriers::PlacedCarrierState::new(&scan)?;
        super::super::transfer_native_brep(
            ctx,
            &scan,
            &mut ir,
            &mut annotations,
            super::super::NativeBrepInputs {
                carriers: &carriers,
                derived_intersections: &BTreeSet::new(),
                nurbs_endpoints: &BTreeSet::new(),
            },
            &mut losses,
            &mut source,
        )
    })
    .expect("transfer both components");

    let kinds: Vec<_> = ir.geometry.bodies.iter().map(|body| body.kind).collect();
    assert_eq!(kinds, [BodyKind::General, BodyKind::Wire]);
}
