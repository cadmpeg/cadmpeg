// SPDX-License-Identifier: Apache-2.0

use super::*;

mod native_accuracy;
mod shared_recovery;
use crate::families::freeform::owned_patch::{
    line_pcurve, sheet_carrier::Carrier, SheetBoundaryRecovery,
};
use cadmpeg_ir::geometry::{analytic::PlaneSurface, nurbs::NurbsCurve, SolvedSurfaceGeometry};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::report::loss::LossNote;

fn two_face_sheet() -> Vec<Patch> {
    let vertices = [
        [0.0, 0.0],
        [1.0, 0.0],
        [1.0, 1.0],
        [0.0, 1.0],
        [2.0, 0.0],
        [2.0, 1.0],
    ];
    let plane = PlaneSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .expect("fixture plane");
    let edge = |edge, a, b, forward| {
        let uv: [[f64; 2]; 2] = [vertices[a], vertices[b]];
        let points = uv.map(|[x, y]| Point3::new(x, y, 0.0));
        Use {
            edge,
            vertices: [(a, points[0]), (b, points[1])],
            curve: NurbsCurve::from_lanes(
                1,
                vec![0.0, 0.0, 1.0, 1.0],
                points.to_vec(),
                None,
                false,
            )
            .expect("linear fixture edge"),
            pcurve: line_pcurve([0.0, 1.0], uv).expect("linear fixture pcurve"),
            forward,
            inferred_accuracy: None,
            lift_error_mm: 0.0,
        }
    };
    let patch = |face, forward, sides| Patch {
        face,
        body: (0, 10),
        forward,
        sense_inferred: false,
        surface_fit: None,
        surface: SolvedSurfaceGeometry::Plane(plane),
        priority: 0,
        sides,
        inner_starts: Vec::new(),
        recovery: SheetBoundaryRecovery::default(),
    };
    vec![
        patch(
            20,
            true,
            vec![
                edge(0, 0, 1, true),
                edge(1, 1, 2, true),
                edge(2, 2, 3, true),
                edge(3, 3, 0, true),
            ],
        ),
        patch(
            30,
            true,
            vec![
                edge(4, 1, 4, true),
                edge(5, 4, 5, true),
                edge(6, 5, 2, true),
                edge(1, 1, 2, false),
            ],
        ),
    ]
}

#[test]
fn owned_sheet_emits_one_shared_edge_and_reports_partial_transfer() {
    let mut ir = CadIr::empty();
    let mut annotations = AnnotationBuilder::new();
    let loss = crate::test_support::with_service_context(|ctx| {
        append(
            &mut ir,
            &mut annotations,
            two_face_sheet(),
            &mut crate::nurbs::LaneRefusals::new(),
            &mut FamilyEntityAdmission::new(ctx),
            &BodyRoots::new(),
            (0, 0),
        )
    })
    .expect("sheet transfer succeeds")
    .loss
    .expect("sheet transfer reports partial recovery");

    assert_eq!(loss.code.local_code(), "topology.owned-patch-subset");
    assert!(loss.message.starts_with("Transferred 2 bounded faces"));
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.geometry.bodies[0].kind, BodyKind::Sheet);
    assert_eq!(ir.geometry.faces.len(), 2);
    for face in &ir.geometry.faces {
        assert_outer_winding(&ir, face);
        assert_eq!(face.sense, Sense::Forward);
    }
    assert_eq!(ir.geometry.edges.len(), 7);
    assert_eq!(ir.geometry.coedges.len(), 8);
    let shared: Vec<_> = ir
        .geometry
        .coedges
        .iter()
        .filter(|side| side.radial_next != side.id)
        .collect();
    assert_eq!(shared.len(), 2);
    assert_eq!(shared[0].edge, shared[1].edge);
    assert_ne!(shared[0].owner_loop, shared[1].owner_loop);
    assert_eq!(shared[0].radial_next, shared[1].id);
    assert_eq!(shared[1].radial_next, shared[0].id);
    assert_eq!(shared[0].sense, Sense::Forward);
    assert_eq!(shared[1].sense, Sense::Reversed);
}

#[test]
fn owned_sheet_reports_a_fitted_offset_surface() {
    use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};

    let domain = [[0.0, 1.0]; 2];
    let axis = || NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false);
    let support = NurbsSurface::new(
        axis(),
        axis(),
        NurbsPoleGrid::Polynomial {
            rows: [0.0, 1.0]
                .map(|u| vec![Point3::new(u, 0.0, -1.0), Point3::new(u, 1.0, -1.0)])
                .to_vec(),
        },
        false,
    )
    .expect("planar spline support");
    let offset = Carrier::OffsetTensor(&support, domain, 1.0);
    let mut patches = two_face_sheet();
    patches[0].surface = offset
        .solved(domain, false)
        .expect("fit the offset carrier");
    patches[0].surface_fit = offset.surface_fit();

    let notes = transfer_fit_patches(patches, 2);
    let [fit] = notes.as_slice() else {
        panic!("one fitting loss for the offset face");
    };
    assert_eq!(fit.code.local_code(), "geometry.sheet-surface-fitted");
    assert!(fit.message.contains("1 offset"));
}

#[test]
fn owned_sheet_reports_a_fitted_extrusion() {
    use crate::families::freeform::owned_patch::extrusion::Extrusion;

    let domain = [[0.0, 1.0]; 2];
    let mut chart_bytes = vec![0x03];
    chart_bytes.extend(
        [0.0_f64, 1.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0]
            .into_iter()
            .flat_map(f64::to_le_bytes),
    );
    chart_bytes.extend([0x05, 0x05]);
    let chart = Extrusion::read(&chart_bytes, domain).expect("unit extrusion chart");

    let mut offset_bytes = vec![0x03];
    offset_bytes.extend([0.0_f64, 1.0].into_iter().flat_map(f64::to_le_bytes));
    offset_bytes.push(0x05);
    offset_bytes.extend(
        [1.0_f64, 0.0, 1.0, 0.0, 0.0, 1.0]
            .into_iter()
            .flat_map(f64::to_le_bytes),
    );
    let (_, offset) = chart.offset(&offset_bytes).expect("unit directrix offset");
    let surface = chart
        .surface(&offset, |u| Some(Point3::new(u, 0.0, -1.0)))
        .expect("fit the extrusion directrix");
    let carrier = Carrier::Extrusion(Box::new(surface));
    let mut patches = two_face_sheet();
    patches[0].surface = carrier.solved(domain, false).expect("extrusion carrier");
    patches[0].surface_fit = carrier.surface_fit();

    let notes = transfer_fit_patches(patches, 2);
    let [fit] = notes.as_slice() else {
        panic!("one fitting loss for the extrusion face");
    };
    assert_eq!(fit.code.local_code(), "geometry.sheet-surface-fitted");
    assert!(fit.message.contains("1 extrusion"));
}

#[test]
fn owned_sheet_reports_actual_rolling_ball_rail_movement() {
    use crate::families::a5a8::records::a5_owned_rolling_curves;
    use crate::families::freeform::owned_patch::{fit, Boundary, Member, Side};
    use crate::test_support::test_a5a8::a5_freeform_curve_stream;
    use crate::wire::records::consolidated_records;
    use cadmpeg_ir::geometry::ProceduralSurface;
    use cadmpeg_ir::ids::ProceduralSurfaceId;
    use cadmpeg_ir::units::FinitePoint3;

    let bytes = a5_freeform_curve_stream();
    let records = consolidated_records(&bytes);
    let mut jet = a5_owned_rolling_curves(&bytes, &records)
        .next()
        .expect("rolling-ball fixture");
    jet.sites[1].site = jet.sites[0].site.clone();
    let upper_point =
        |x, y| FinitePoint3::new(Point3::new(x, y, 1.0)).expect("finite upper station point");
    jet.sites[1].site.limit1 = upper_point(1.0, 0.0);
    jet.sites[1].site.limit2 = upper_point(0.0, 1.0);
    jet.sites[1].site.center = upper_point(0.0, 0.0);

    let u = [jet.sites[0].knot.get(), jet.sites[1].knot.get()];
    let radius = 1.000_000_2;
    let chart_end = jet.chart_v_end;
    let carrier = Carrier::rolling_ball_at_radius(jet, radius, chart_end)
        .expect("rolling-ball carrier with adjusted rails");
    let Carrier::OwnedRollingBall { ref definition, .. } = carrier else {
        panic!("owned rolling-ball carrier");
    };
    let mut source = CadIr::empty();
    let construction =
        ProceduralSurfaceId::mint("catia:test:construction#0").expect("fixture construction ID");
    source
        .geometry
        .procedural_surfaces
        .push(ProceduralSurface::new(
            construction.clone(),
            definition.as_ref().as_ref().clone(),
            None,
        ));
    source.geometry.surfaces.push(Surface {
        id: SurfaceId::mint("catia:test:surface#0").expect("fixture surface ID"),
        geometry: SurfaceGeometry::Procedural {
            construction,
            cache: None,
        },
        source_object: None,
    });

    let corners = [[u[0], 0.0], [u[1], 0.0], [u[1], radius], [u[0], radius]];
    let boundary = Boundary {
        carrier: 0,
        sides: [0, 1, 2, 3].map(|edge| {
            let vertices = [edge, (edge + 1) % 4];
            Side {
                edge,
                vertices,
                uv: vertices.map(|index| corners[index]),
            }
        }),
        u,
        radius,
    };
    let member = Member {
        body: (0, 10),
        forward: true,
    };
    let mut patch = fit(&source, 0, 20, member, &boundary).expect("fit the rolling-ball face");
    patch.surface_fit = carrier.surface_fit();

    let notes = transfer_fit_patches(vec![patch], 1);
    assert!(notes.iter().any(|note| {
        note.code.local_code() == "geometry.sheet-surface-fitted"
            && note.message.contains("1 rolling-ball")
    }));
    let adjusted = notes
        .iter()
        .find(|note| note.code.local_code() == "geometry.rolling-ball-rails-adjusted")
        .expect("rail-adjustment loss");
    assert!(adjusted.message.contains("1 rolling-ball sheet faces"));
    assert!(adjusted.message.contains(&format!("{} mm", radius - 1.0)));
}

fn transfer_fit_patches(patches: Vec<Patch>, faces: usize) -> Vec<LossNote> {
    let mut ir = CadIr::empty();
    let mut refusal = LaneRefusals::new();
    crate::test_support::with_service_context(|ctx| {
        append(
            &mut ir,
            &mut AnnotationBuilder::new(),
            patches,
            &mut refusal,
            &mut FamilyEntityAdmission::new(ctx),
            &BodyRoots::new(),
            (0, 0),
        )
    })
    .expect("transfer the sheet");
    assert_eq!(ir.geometry.faces.len(), faces);
    refusal.take_notes()
}

fn assert_outer_winding(ir: &CadIr, face: &Face) {
    let FaceLoops::Classified { outer, .. } = &face.loops else {
        panic!("fixture face must have an outer loop");
    };
    let boundary = ir
        .geometry
        .loops
        .iter()
        .find(|loop_| &loop_.id == outer)
        .expect("emitted outer loop");
    let surface = ir
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id == face.surface)
        .expect("emitted face carrier");
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) = &surface.geometry else {
        panic!("fixture carrier must be planar");
    };
    let normal = *plane.frame().axis().as_raw();
    let oriented_normal = match face.sense {
        Sense::Forward => normal,
        Sense::Reversed => normal.scale(-1.0),
    };
    let point = |vertex_id: &VertexId| {
        let vertex = ir
            .geometry
            .vertices
            .iter()
            .find(|vertex| &vertex.id == vertex_id)
            .expect("emitted vertex");
        ir.geometry
            .points
            .iter()
            .find(|point| point.id == vertex.point)
            .expect("emitted point")
            .position()
            .get()
    };
    let origin = plane.origin().get();
    let area_twice: f64 = boundary
        .coedges()
        .iter()
        .map(|id| {
            let coedge = ir
                .geometry
                .coedges
                .iter()
                .find(|coedge| &coedge.id == id)
                .expect("emitted coedge");
            let edge = ir
                .geometry
                .edges
                .iter()
                .find(|edge| edge.id == coedge.edge)
                .expect("emitted edge");
            let (start, end) = match coedge.sense {
                Sense::Forward => (
                    &edge.ends.as_ref().expect("edge has vertices").start,
                    &edge.ends.as_ref().expect("edge has vertices").end,
                ),
                Sense::Reversed => (
                    &edge.ends.as_ref().expect("edge has vertices").end,
                    &edge.ends.as_ref().expect("edge has vertices").start,
                ),
            };
            point(start)
                .vector_from(origin)
                .cross(point(end).vector_from(origin))
                .dot(oriented_normal)
        })
        .sum();
    assert!(
        area_twice > 0.0,
        "outer loop on {} must run counterclockwise about its oriented normal",
        face.id
    );
}

#[test]
fn planar_transfer_preserves_pcurves_with_native_accuracy() {
    use crate::families::freeform::owned_patch::InferredEdgeAccuracy;

    let mut patches = two_face_sheet();
    patches[0].sides[0].inferred_accuracy = Some(InferredEdgeAccuracy {
        source: 17,
        bound_mm: 0.02,
    });
    patches[0].sides[0].lift_error_mm = 0.02;
    let mut ir = CadIr::empty();
    let mut annotations = AnnotationBuilder::new();
    crate::test_support::with_service_context(|ctx| {
        append(
            &mut ir,
            &mut annotations,
            patches,
            &mut crate::nurbs::LaneRefusals::new(),
            &mut FamilyEntityAdmission::new(ctx),
            &BodyRoots::new(),
            (0, 0),
        )
    })
    .expect("transfer");
    assert_eq!(ir.geometry.pcurves.len(), 8);
    assert!(ir
        .geometry
        .coedges
        .iter()
        .all(|side| side.pcurves.len() == 1));
    assert_eq!(
        ir.geometry.edges[0]
            .tolerance
            .map(cadmpeg_ir::scalar::PositiveLength::get),
        Some(0.02 + GAP_MM)
    );
}

#[test]
fn reused_native_faces_keep_distinct_owner_occurrences() {
    let mut patches = two_face_sheet();
    let mut reused = two_face_sheet();
    for patch in &mut reused {
        patch.body = (0, 11);
    }
    patches.extend(reused);
    let mut ir = CadIr::empty();
    crate::test_support::with_service_context(|ctx| {
        append(
            &mut ir,
            &mut AnnotationBuilder::new(),
            patches,
            &mut LaneRefusals::new(),
            &mut FamilyEntityAdmission::new(ctx),
            &BodyRoots::new(),
            (0, 0),
        )
    })
    .expect("transfer shared native faces");
    ir.finalize();
    assert_eq!(ir.geometry.bodies.len(), 2);
    assert_eq!(ir.geometry.faces.len(), 4);
    assert_eq!(ir.geometry.edges.len(), 14);
    cadmpeg_ir::examples::add_document_root(&mut ir);
    let validation = cadmpeg_ir::validate_neutral(&ir).expect("validate owner occurrences");
    assert!(validation.is_ok(), "{:?}", validation.findings);
}

#[test]
fn disconnected_recovered_shells_keep_their_native_body_owner() {
    let mut patches = two_face_sheet();
    for side in &mut patches[1].sides {
        side.edge += 100;
        for (vertex, _) in &mut side.vertices {
            *vertex += 100;
        }
    }
    let mut ir = CadIr::empty();
    crate::test_support::with_service_context(|ctx| {
        append(
            &mut ir,
            &mut AnnotationBuilder::new(),
            patches,
            &mut LaneRefusals::new(),
            &mut FamilyEntityAdmission::new(ctx),
            &BodyRoots::new(),
            (0, 0),
        )
    })
    .expect("transfer disconnected native body subsets");
    ir.finalize();
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.geometry.regions.len(), 1);
    assert_eq!(ir.geometry.shells.len(), 2);
    assert_eq!(ir.geometry.regions[0].stated_shells().count(), 2);
    assert_eq!(ir.geometry.regions[0].body, ir.geometry.bodies[0].id);
    assert_eq!(ir.geometry.faces.len(), 2);
    cadmpeg_ir::examples::add_document_root(&mut ir);
    let report = cadmpeg_ir::validate_neutral(&ir).expect("validate ownership");
    assert!(report.is_ok(), "{:?}", report.findings);
}

#[test]
fn one_native_body_keeps_multiple_face_rosters() {
    let mut patches = two_face_sheet();
    patches[1].body = (0, 11);
    let roots = [
        ((0, 10), BTreeSet::from([100])),
        ((0, 11), BTreeSet::from([100])),
    ]
    .into();
    let mut ir = CadIr::empty();
    crate::test_support::with_service_context(|ctx| {
        append(
            &mut ir,
            &mut AnnotationBuilder::new(),
            patches,
            &mut LaneRefusals::new(),
            &mut FamilyEntityAdmission::new(ctx),
            &roots,
            (0, 0),
        )
    })
    .expect("transfer body with two face rosters");
    ir.finalize();
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.geometry.regions.len(), 1);
    assert_eq!(ir.geometry.regions[0].stated_shells().count(), 2);
    assert_eq!(ir.geometry.faces.len(), 2);
    cadmpeg_ir::examples::add_document_root(&mut ir);
    let report = cadmpeg_ir::validate_neutral(&ir).expect("validate body ownership");
    assert!(report.is_ok(), "{:?}", report.findings);
}

#[test]
fn reused_face_roster_keeps_each_native_body_instance() {
    let roots = [((0, 10), BTreeSet::from([100, 200]))].into();
    let mut ir = CadIr::empty();
    crate::test_support::with_service_context(|ctx| {
        append(
            &mut ir,
            &mut AnnotationBuilder::new(),
            two_face_sheet(),
            &mut LaneRefusals::new(),
            &mut FamilyEntityAdmission::new(ctx),
            &roots,
            (0, 0),
        )
    })
    .expect("transfer reused roster instances");
    ir.finalize();
    assert_eq!(ir.geometry.bodies.len(), 2);
    assert_eq!(ir.geometry.regions.len(), 2);
    assert_eq!(ir.geometry.faces.len(), 4);
    assert_eq!(ir.geometry.edges.len(), 14);
    cadmpeg_ir::examples::add_document_root(&mut ir);
    let report = cadmpeg_ir::validate_neutral(&ir).expect("validate roster instances");
    assert!(report.is_ok(), "{:?}", report.findings);
}

#[test]
fn closed_manifold_shell_promotes_to_solid_with_exact_orientation() {
    let corners = [
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(1.0, 0.0, 0.0),
        Point3::new(1.0, 1.0, 0.0),
        Point3::new(0.0, 1.0, 0.0),
        Point3::new(0.0, 0.0, 1.0),
        Point3::new(1.0, 0.0, 1.0),
        Point3::new(1.0, 1.0, 1.0),
        Point3::new(0.0, 1.0, 1.0),
    ];
    let edge_defs = [
        (0, 1),
        (1, 2),
        (2, 3),
        (3, 0),
        (4, 5),
        (5, 6),
        (6, 7),
        (7, 4),
        (0, 4),
        (1, 5),
        (2, 6),
        (3, 7),
    ];
    let make_face = |face_id: usize,
                     origin: Point3,
                     normal: Vector3,
                     u_axis: Vector3,
                     loop_edges: [(usize, bool); 4]| {
        let plane = PlaneSurface::try_new(origin, normal, u_axis).expect("box plane");
        let v_axis = normal.cross(u_axis);
        let sides = loop_edges
            .into_iter()
            .map(|(edge_idx, forward)| {
                let (a, b) = edge_defs[edge_idx];
                let pts = [corners[a], corners[b]];
                let uv = pts.map(|p| {
                    let d = p.vector_from(origin);
                    [d.dot(u_axis), d.dot(v_axis)]
                });
                Use {
                    edge: edge_idx,
                    vertices: [(a, pts[0]), (b, pts[1])],
                    curve: NurbsCurve::from_lanes(
                        1,
                        vec![0.0, 0.0, 1.0, 1.0],
                        pts.to_vec(),
                        None,
                        false,
                    )
                    .expect("box edge curve"),
                    pcurve: line_pcurve([0.0, 1.0], uv).expect("box edge pcurve"),
                    forward,
                    inferred_accuracy: None,
                    lift_error_mm: 0.0,
                }
            })
            .collect();
        Patch {
            face: face_id,
            body: (0, 10),
            forward: true,
            sense_inferred: true,
            surface_fit: None,
            surface: SolvedSurfaceGeometry::Plane(plane),
            priority: 0,
            sides,
            inner_starts: Vec::new(),
            recovery: SheetBoundaryRecovery::default(),
        }
    };
    let patches = vec![
        make_face(
            1,
            corners[0],
            Vector3::new(0.0, 0.0, -1.0),
            Vector3::new(1.0, 0.0, 0.0),
            [(3, false), (2, false), (1, false), (0, false)],
        ),
        make_face(
            2,
            corners[4],
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            [(4, true), (5, true), (6, true), (7, true)],
        ),
        make_face(
            3,
            corners[0],
            Vector3::new(0.0, -1.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            [(0, true), (9, true), (4, false), (8, false)],
        ),
        make_face(
            4,
            corners[3],
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(-1.0, 0.0, 0.0),
            [(2, true), (11, true), (6, false), (10, false)],
        ),
        make_face(
            5,
            corners[0],
            Vector3::new(-1.0, 0.0, 0.0),
            Vector3::new(0.0, -1.0, 0.0),
            [(3, true), (8, true), (7, false), (11, false)],
        ),
        make_face(
            6,
            corners[1],
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            [(1, true), (10, true), (5, false), (9, false)],
        ),
    ];
    let mut ir = CadIr::empty();
    let mut annotations = AnnotationBuilder::new();
    let mut refusal = LaneRefusals::new();
    let outcome = crate::test_support::with_service_context(|ctx| {
        append(
            &mut ir,
            &mut annotations,
            patches,
            &mut refusal,
            &mut FamilyEntityAdmission::new(ctx),
            &BodyRoots::new(),
            (6, 0),
        )
    })
    .expect("closed box transfer");
    assert!(!outcome.complete_exact);
    let subset_loss = outcome
        .loss
        .expect("closed-shell promotion is not complete_exact");
    assert_eq!(subset_loss.code.local_code(), "topology.owned-patch-subset");
    let notes = refusal.take_notes();
    assert!(notes
        .iter()
        .any(|n| n.code.local_code() == "topology.closed-shell-solid-inferred"));
    assert!(notes
        .iter()
        .any(|n| n.code.local_code() == "topology.owned-patch-sense-inferred"));
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.geometry.bodies[0].kind, BodyKind::Solid);
    assert_eq!(ir.geometry.faces.len(), 6);
    assert_eq!(ir.geometry.edges.len(), 12);
    let annotations = annotations.build();
    for face in &ir.geometry.faces {
        assert_eq!(
            annotations
                .exactness()
                .get(face.id.as_str())
                .and_then(|e| e.fields().get("sense").copied()),
            Some(Exactness::Inferred)
        );
    }
    ir.finalize();
    cadmpeg_ir::examples::add_document_root(&mut ir);
    let report = cadmpeg_ir::validate_neutral(&ir).expect("validate solid box");
    assert!(report.is_ok(), "{:?}", report.findings);
}

#[test]
fn unresolved_selected_group_withholds_complete_exact() {
    let mut patches = two_face_sheet();
    for patch in &mut patches {
        patch.sense_inferred = false;
    }
    let mut ir = CadIr::empty();
    let mut annotations = AnnotationBuilder::new();
    let mut refusal = LaneRefusals::new();
    let outcome = crate::test_support::with_service_context(|ctx| {
        append(
            &mut ir,
            &mut annotations,
            patches,
            &mut refusal,
            &mut FamilyEntityAdmission::new(ctx),
            &BodyRoots::new(),
            (2, 1),
        )
    })
    .expect("transfer succeeds");
    assert!(!outcome.complete_exact);
    assert_eq!(
        outcome.loss.expect("subset loss").code.local_code(),
        "topology.owned-patch-subset"
    );
}

#[test]
fn hidden_inverted_and_multi_lump_closed_solids_validate_cleanly() {
    let make_box = |offset_x: f64, face_base: usize, body_slot: usize, forward: bool| {
        let corners = [
            Point3::new(offset_x, 0.0, 0.0),
            Point3::new(offset_x + 2.0, 0.0, 0.0),
            Point3::new(offset_x + 2.0, 2.0, 0.0),
            Point3::new(offset_x, 2.0, 0.0),
            Point3::new(offset_x, 0.0, 2.0),
            Point3::new(offset_x + 2.0, 0.0, 2.0),
            Point3::new(offset_x + 2.0, 2.0, 2.0),
            Point3::new(offset_x, 2.0, 2.0),
        ];
        let edge_defs = [
            (0, 1),
            (1, 2),
            (2, 3),
            (3, 0),
            (4, 5),
            (5, 6),
            (6, 7),
            (7, 4),
            (0, 4),
            (1, 5),
            (2, 6),
            (3, 7),
        ];
        let make_face = |face_id,
                         origin: Point3,
                         normal: Vector3,
                         u_axis: Vector3,
                         edges: [(usize, bool); 4]| {
            let plane = PlaneSurface::try_new(origin, normal, u_axis).expect("box plane");
            let v_axis = normal.cross(u_axis);
            let sides = edges
                .into_iter()
                .map(|(edge_idx, edge_fwd)| {
                    let (a, b) = edge_defs[edge_idx];
                    let pts = [corners[a], corners[b]];
                    let uv = pts.map(|p| {
                        let d = p.vector_from(origin);
                        [d.dot(u_axis), d.dot(v_axis)]
                    });
                    Use {
                        edge: face_base + edge_idx,
                        vertices: [(face_base + a, pts[0]), (face_base + b, pts[1])],
                        curve: NurbsCurve::from_lanes(
                            1,
                            vec![0.0, 0.0, 1.0, 1.0],
                            pts.to_vec(),
                            None,
                            false,
                        )
                        .expect("box edge"),
                        pcurve: line_pcurve([0.0, 1.0], uv).expect("box pcurve"),
                        forward: edge_fwd,
                        inferred_accuracy: None,
                        lift_error_mm: 0.0,
                    }
                })
                .collect();
            Patch {
                face: face_base + face_id,
                body: (0, body_slot),
                forward,
                sense_inferred: false,
                surface_fit: None,
                surface: SolvedSurfaceGeometry::Plane(plane),
                priority: 0,
                sides,
                inner_starts: Vec::new(),
                recovery: SheetBoundaryRecovery::default(),
            }
        };
        vec![
            make_face(
                1,
                corners[0],
                Vector3::new(0.0, 0.0, -1.0),
                Vector3::new(1.0, 0.0, 0.0),
                [(3, false), (2, false), (1, false), (0, false)],
            ),
            make_face(
                2,
                corners[4],
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                [(4, true), (5, true), (6, true), (7, true)],
            ),
            make_face(
                3,
                corners[0],
                Vector3::new(0.0, -1.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
                [(0, true), (9, true), (4, false), (8, false)],
            ),
            make_face(
                4,
                corners[3],
                Vector3::new(0.0, 1.0, 0.0),
                Vector3::new(-1.0, 0.0, 0.0),
                [(2, true), (11, true), (6, false), (10, false)],
            ),
            make_face(
                5,
                corners[0],
                Vector3::new(-1.0, 0.0, 0.0),
                Vector3::new(0.0, -1.0, 0.0),
                [(3, true), (8, true), (7, false), (11, false)],
            ),
            make_face(
                6,
                corners[1],
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
                [(1, true), (10, true), (5, false), (9, false)],
            ),
        ]
    };
    let mut patches = make_box(0.0, 100, 10, false);
    patches.extend(make_box(10.0, 200, 20, true));
    let mut roots = BodyRoots::new();
    roots.insert((0, 10), [1].into());
    roots.insert((0, 20), [1].into());
    let mut ir = CadIr::empty();
    let mut annotations = AnnotationBuilder::new();
    let mut refusal = LaneRefusals::new();
    let outcome = crate::test_support::with_service_context(|ctx| {
        let empty_containers = BTreeMap::new();
        append_with_wires(
            &mut ir,
            &mut annotations,
            TransferInput {
                patches,
                wires: Vec::new(),
                body_roots: &roots,
                containers: &empty_containers,
                selected_face_count: 12,
                selected_wire_count: 0,
                unresolved_selected_groups: 0,
                hidden_source: Some(0),
            },
            &mut refusal,
            &mut FamilyEntityAdmission::new(ctx),
        )
    })
    .expect("hidden multi-lump solid transfer");
    assert!(!outcome.complete_exact);
    assert_eq!(
        outcome
            .loss
            .expect("closed-shell promotion is not complete_exact")
            .code
            .local_code(),
        "topology.owned-patch-subset"
    );
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.geometry.bodies[0].kind, BodyKind::Solid);
    assert_eq!(ir.geometry.bodies[0].visible, Some(false));
    assert_eq!(ir.geometry.regions.len(), 2);
    assert_eq!(ir.geometry.shells.len(), 2);
    ir.finalize();
    cadmpeg_ir::examples::add_document_root(&mut ir);
    let report = cadmpeg_ir::validate_neutral(&ir).expect("validate multi-lump solid");
    assert!(report.is_ok(), "{:?}", report.findings);
}

#[test]
fn class_60_cavity_shell_stays_inward_on_same_region_while_distinct_lump_mints_new_region() {
    let make_box = |lo: f64, hi: f64, face_base: usize, body_slot: usize, outward: bool| {
        let corners = [
            Point3::new(lo, lo, lo),
            Point3::new(hi, lo, lo),
            Point3::new(hi, hi, lo),
            Point3::new(lo, hi, lo),
            Point3::new(lo, lo, hi),
            Point3::new(hi, lo, hi),
            Point3::new(hi, hi, hi),
            Point3::new(lo, hi, hi),
        ];
        let edge_defs = [
            (0, 1),
            (1, 2),
            (2, 3),
            (3, 0),
            (4, 5),
            (5, 6),
            (6, 7),
            (7, 4),
            (0, 4),
            (1, 5),
            (2, 6),
            (3, 7),
        ];
        let make_face = |face_id,
                         origin: Point3,
                         normal: Vector3,
                         u_axis: Vector3,
                         edges: [(usize, bool); 4]| {
            let plane = PlaneSurface::try_new(origin, normal, u_axis).expect("box plane");
            let v_axis = normal.cross(u_axis);
            let ordered_edges: Vec<(usize, bool)> = if outward {
                edges.to_vec()
            } else {
                edges
                    .into_iter()
                    .rev()
                    .map(|(idx, fwd)| (idx, !fwd))
                    .collect()
            };
            let sides = ordered_edges
                .into_iter()
                .map(|(edge_idx, edge_fwd)| {
                    let (a, b) = edge_defs[edge_idx];
                    let pts = [corners[a], corners[b]];
                    let uv = pts.map(|p| {
                        let d = p.vector_from(origin);
                        [d.dot(u_axis), d.dot(v_axis)]
                    });
                    Use {
                        edge: face_base + edge_idx,
                        vertices: [(face_base + a, pts[0]), (face_base + b, pts[1])],
                        curve: NurbsCurve::from_lanes(
                            1,
                            vec![0.0, 0.0, 1.0, 1.0],
                            pts.to_vec(),
                            None,
                            false,
                        )
                        .expect("box edge"),
                        pcurve: line_pcurve([0.0, 1.0], uv).expect("box pcurve"),
                        forward: edge_fwd,
                        inferred_accuracy: None,
                        lift_error_mm: 0.0,
                    }
                })
                .collect();
            Patch {
                face: face_base + face_id,
                body: (0, body_slot),
                forward: outward,
                sense_inferred: false,
                surface_fit: None,
                surface: SolvedSurfaceGeometry::Plane(plane),
                priority: 0,
                sides,
                inner_starts: Vec::new(),
                recovery: SheetBoundaryRecovery::default(),
            }
        };
        vec![
            make_face(
                1,
                corners[0],
                Vector3::new(0.0, 0.0, -1.0),
                Vector3::new(1.0, 0.0, 0.0),
                [(3, false), (2, false), (1, false), (0, false)],
            ),
            make_face(
                2,
                corners[4],
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                [(4, true), (5, true), (6, true), (7, true)],
            ),
            make_face(
                3,
                corners[0],
                Vector3::new(0.0, -1.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
                [(0, true), (9, true), (4, false), (8, false)],
            ),
            make_face(
                4,
                corners[3],
                Vector3::new(0.0, 1.0, 0.0),
                Vector3::new(-1.0, 0.0, 0.0),
                [(2, true), (11, true), (6, false), (10, false)],
            ),
            make_face(
                5,
                corners[0],
                Vector3::new(-1.0, 0.0, 0.0),
                Vector3::new(0.0, -1.0, 0.0),
                [(3, true), (8, true), (7, false), (11, false)],
            ),
            make_face(
                6,
                corners[1],
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
                [(1, true), (10, true), (5, false), (9, false)],
            ),
        ]
    };

    // Container 100 has outer shell (slot 20, order 0, positive) and cavity shell (slot 10, order 1, negative).
    // Even with slot 10 < slot 20, shell order puts exterior 20 first and keeps cavity 10 inward on the same region.
    // Container 200 is a second class-65 lump_ref (slot 30, order 0) and mints a second region.
    let mut patches = make_box(0.0, 4.0, 100, 20, true);
    patches.extend(make_box(1.0, 3.0, 200, 10, false));
    patches.extend(make_box(10.0, 12.0, 300, 30, false));

    let mut roots = BodyRoots::new();
    roots.insert((0, 10), [1].into());
    roots.insert((0, 20), [1].into());
    roots.insert((0, 30), [1].into());

    let mut containers = BTreeMap::new();
    containers.insert((0, 20), (100, 0));
    containers.insert((0, 10), (100, 1));
    containers.insert((0, 30), (200, 0));

    let mut ir = CadIr::empty();
    let mut annotations = AnnotationBuilder::new();
    let mut refusal = LaneRefusals::new();
    crate::test_support::with_service_context(|ctx| {
        append_with_wires(
            &mut ir,
            &mut annotations,
            TransferInput {
                patches,
                wires: Vec::new(),
                body_roots: &roots,
                containers: &containers,
                selected_face_count: 18,
                selected_wire_count: 0,
                unresolved_selected_groups: 0,
                hidden_source: None,
            },
            &mut refusal,
            &mut FamilyEntityAdmission::new(ctx),
        )
    })
    .expect("cavity and second lump transfer");

    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.geometry.bodies[0].kind, BodyKind::Solid);
    assert_eq!(ir.geometry.regions.len(), 2);
    assert_eq!(ir.geometry.shells.len(), 3);
    let r0_shells: Vec<_> = ir.geometry.regions[0].stated_shells().collect();
    let r1_shells: Vec<_> = ir.geometry.regions[1].stated_shells().collect();
    assert_eq!(r0_shells.len(), 2);
    assert_eq!(r1_shells.len(), 1);

    // Exterior shell (20) stays Forward; cavity shell (10) stays Reversed (inward, not flipped to lump);
    // second lump shell (30) flips to Forward so its disjoint region has positive volume.
    let exterior_shell = r0_shells[0];
    let cavity_shell = r0_shells[1];
    let second_lump_shell = r1_shells[0];
    assert!(ir
        .geometry
        .faces
        .iter()
        .filter(|f| &f.shell == exterior_shell)
        .all(|f| f.sense == cadmpeg_ir::topology::Sense::Forward));
    assert!(ir
        .geometry
        .faces
        .iter()
        .filter(|f| &f.shell == cavity_shell)
        .all(|f| f.sense == cadmpeg_ir::topology::Sense::Reversed));
    assert!(ir
        .geometry
        .faces
        .iter()
        .filter(|f| &f.shell == second_lump_shell)
        .all(|f| f.sense == cadmpeg_ir::topology::Sense::Forward));

    ir.finalize();
    cadmpeg_ir::examples::add_document_root(&mut ir);
    let report = cadmpeg_ir::validate_neutral(&ir).expect("validate cavity solid");
    assert!(report.is_ok(), "{:?}", report.findings);
}

#[test]
fn closed_manifold_shell_promotes_to_solid_with_exact_orientation() {
    let corners = [
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(1.0, 0.0, 0.0),
        Point3::new(1.0, 1.0, 0.0),
        Point3::new(0.0, 1.0, 0.0),
        Point3::new(0.0, 0.0, 1.0),
        Point3::new(1.0, 0.0, 1.0),
        Point3::new(1.0, 1.0, 1.0),
        Point3::new(0.0, 1.0, 1.0),
    ];
    let edge_defs = [
        (0, 1),
        (1, 2),
        (2, 3),
        (3, 0),
        (4, 5),
        (5, 6),
        (6, 7),
        (7, 4),
        (0, 4),
        (1, 5),
        (2, 6),
        (3, 7),
    ];
    let make_face = |face_id: usize,
                     origin: Point3,
                     normal: Vector3,
                     u_axis: Vector3,
                     loop_edges: [(usize, bool); 4]| {
        let plane = PlaneSurface::try_new(origin, normal, u_axis).expect("box plane");
        let v_axis = normal.cross(u_axis);
        let sides = loop_edges
            .into_iter()
            .map(|(edge_idx, forward)| {
                let (a, b) = edge_defs[edge_idx];
                let pts = [corners[a], corners[b]];
                let uv = pts.map(|p| {
                    let d = p.vector_from(origin);
                    [d.dot(u_axis), d.dot(v_axis)]
                });
                Use {
                    edge: edge_idx,
                    vertices: [(a, pts[0]), (b, pts[1])],
                    curve: NurbsCurve::from_lanes(
                        1,
                        vec![0.0, 0.0, 1.0, 1.0],
                        pts.to_vec(),
                        None,
                        false,
                    )
                    .expect("box edge curve"),
                    pcurve: line_pcurve([0.0, 1.0], uv).expect("box edge pcurve"),
                    forward,
                    inferred_accuracy: None,
                    lift_error_mm: 0.0,
                }
            })
            .collect();
        Patch {
            face: face_id,
            body: (0, 10),
            forward: true,
            sense_inferred: true,
            surface_fit: None,
            surface: SolvedSurfaceGeometry::Plane(plane),
            priority: 0,
            sides,
            inner_starts: Vec::new(),
            recovery: SheetBoundaryRecovery::default(),
        }
    };
    let patches = vec![
        make_face(
            1,
            corners[0],
            Vector3::new(0.0, 0.0, -1.0),
            Vector3::new(1.0, 0.0, 0.0),
            [(3, false), (2, false), (1, false), (0, false)],
        ),
        make_face(
            2,
            corners[4],
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            [(4, true), (5, true), (6, true), (7, true)],
        ),
        make_face(
            3,
            corners[0],
            Vector3::new(0.0, -1.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            [(0, true), (9, true), (4, false), (8, false)],
        ),
        make_face(
            4,
            corners[3],
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(-1.0, 0.0, 0.0),
            [(2, true), (11, true), (6, false), (10, false)],
        ),
        make_face(
            5,
            corners[0],
            Vector3::new(-1.0, 0.0, 0.0),
            Vector3::new(0.0, -1.0, 0.0),
            [(3, true), (8, true), (7, false), (11, false)],
        ),
        make_face(
            6,
            corners[1],
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            [(1, true), (10, true), (5, false), (9, false)],
        ),
    ];
    let mut ir = CadIr::empty();
    let mut annotations = AnnotationBuilder::new();
    let mut refusal = LaneRefusals::new();
    let outcome = crate::test_support::with_service_context(|ctx| {
        append(
            &mut ir,
            &mut annotations,
            patches,
            &mut refusal,
            &mut FamilyEntityAdmission::new(ctx),
            &BodyRoots::new(),
            (6, 0),
        )
    })
    .expect("closed box transfer");
    assert!(!outcome.complete_exact);
    let subset_loss = outcome
        .loss
        .expect("closed-shell promotion is not complete_exact");
    assert_eq!(subset_loss.code.local_code(), "topology.owned-patch-subset");
    let notes = refusal.take_notes();
    assert!(notes
        .iter()
        .any(|n| n.code.local_code() == "topology.closed-shell-solid-inferred"));
    assert!(notes
        .iter()
        .any(|n| n.code.local_code() == "topology.owned-patch-sense-inferred"));
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.geometry.bodies[0].kind, BodyKind::Solid);
    assert_eq!(ir.geometry.faces.len(), 6);
    assert_eq!(ir.geometry.edges.len(), 12);
    let annotations = annotations.build();
    for face in &ir.geometry.faces {
        assert_eq!(
            annotations
                .exactness()
                .get(face.id.as_str())
                .and_then(|e| e.fields().get("sense").copied()),
            Some(Exactness::Inferred)
        );
    }
    ir.finalize();
    cadmpeg_ir::examples::add_document_root(&mut ir);
    let report = cadmpeg_ir::validate_neutral(&ir, vec![]).expect("validate solid box");
    assert!(report.is_ok(), "{:?}", report.findings);
}

#[test]
fn unresolved_selected_group_withholds_complete_exact() {
    let mut patches = two_face_sheet();
    for patch in &mut patches {
        patch.sense_inferred = false;
    }
    let mut ir = CadIr::empty();
    let mut annotations = AnnotationBuilder::new();
    let mut refusal = LaneRefusals::new();
    let outcome = crate::test_support::with_service_context(|ctx| {
        append(
            &mut ir,
            &mut annotations,
            patches,
            &mut refusal,
            &mut FamilyEntityAdmission::new(ctx),
            &BodyRoots::new(),
            (2, 1),
        )
    })
    .expect("transfer succeeds");
    assert!(!outcome.complete_exact);
    assert_eq!(
        outcome.loss.expect("subset loss").code.local_code(),
        "topology.owned-patch-subset"
    );
}
