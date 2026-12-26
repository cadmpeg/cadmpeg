// SPDX-License-Identifier: Apache-2.0

use super::*;

mod lens;
mod native_accuracy;
mod shared_recovery;
use crate::families::freeform::owned_patch::{
    line_pcurve, sheet_carrier::Carrier, SheetBoundaryRecovery,
};
use crate::test_support::test_geometry;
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
fn a_turned_shell_turns_its_pcurve_uses() {
    let mut patches = box_patches(
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(2.0, 2.0, 2.0),
        0,
        10,
    );
    let (solid, _) = appended(patches.clone(), &BodyRoots::new());
    assert_pcurve_uses_follow_their_coedges(&solid);

    for patch in &mut patches {
        patch.forward = false;
        patch.sides.reverse();
        for side in &mut patch.sides {
            side.forward = !side.forward;
        }
    }
    let (turned, _) = appended(patches, &BodyRoots::new());
    assert_eq!(turned.geometry.faces, solid.geometry.faces);
    assert_eq!(turned.geometry.loops, solid.geometry.loops);
    assert_pcurve_uses_follow_their_coedges(&turned);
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

#[track_caller]
fn appended(patches: Vec<Patch>, roots: &BodyRoots) -> (CadIr, Vec<LossNote>) {
    let mut ir = CadIr::empty();
    let mut refusal = LaneRefusals::new();
    crate::test_support::with_service_context(|ctx| {
        append(
            &mut ir,
            &mut AnnotationBuilder::new(),
            patches,
            &mut refusal,
            &mut FamilyEntityAdmission::new(ctx),
            roots,
            (0, 0),
        )
    })
    .expect("transfer the sheets");
    (ir, refusal.take_notes())
}

#[track_caller]
fn assert_valid_with_root(ir: &mut CadIr) {
    cadmpeg_ir::examples::add_document_root(ir);
    let report = cadmpeg_ir::validate_neutral(ir).expect("validate the transferred model");
    assert!(report.is_ok(), "{:?}", report.findings);
}

fn box_patches(low: Point3, high: Point3, base: usize, body_slot: usize) -> Vec<Patch> {
    let corners = [
        Point3::new(low.x, low.y, low.z),
        Point3::new(high.x, low.y, low.z),
        Point3::new(high.x, high.y, low.z),
        Point3::new(low.x, high.y, low.z),
        Point3::new(low.x, low.y, high.z),
        Point3::new(high.x, low.y, high.z),
        Point3::new(high.x, high.y, high.z),
        Point3::new(low.x, high.y, high.z),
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
                    edge: base + edge_idx,
                    vertices: [(base + a, pts[0]), (base + b, pts[1])],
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
            face: base + face_id,
            body: (0, body_slot),
            forward: true,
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
}

fn transfer_fit_patches(patches: Vec<Patch>, faces: usize) -> Vec<LossNote> {
    let (ir, notes) = appended(patches, &BodyRoots::new());
    assert_eq!(ir.geometry.faces.len(), faces);
    notes
}

#[track_caller]
fn assert_pcurve_uses_follow_their_coedges(ir: &CadIr) {
    let uses = test_geometry::assert_pcurve_uses_follow_their_coedges(&ir.geometry, 1.0e-9);
    assert_eq!(uses, ir.geometry.coedges.len());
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
fn closed_manifold_shell_promotes_to_solid_with_exact_orientation() {
    let mut patches = box_patches(
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(1.0, 1.0, 1.0),
        0,
        10,
    );
    for patch in &mut patches {
        patch.sense_inferred = true;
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
    assert_valid_with_root(&mut ir);
}

fn cube(lo: f64, hi: f64, base: usize, body_slot: usize) -> Vec<Patch> {
    box_patches(
        Point3::new(lo, lo, lo),
        Point3::new(hi, hi, hi),
        base,
        body_slot,
    )
}

fn inward(mut patches: Vec<Patch>) -> Vec<Patch> {
    for patch in &mut patches {
        patch.forward = false;
        patch.sides.reverse();
        for side in &mut patch.sides {
            side.forward = !side.forward;
        }
    }
    patches
}

#[test]
fn a_body_with_a_closed_and_an_open_shell_is_a_general_body() {
    let solid = cube(0.0, 1.0, 100, 10);
    let mut open = cube(5.0, 6.0, 200, 20);
    open.pop();
    let roots = BodyRoots::from([((0, 10), [1].into()), ((0, 20), [1].into())]);
    let [mut late, mut early] = [solid.clone(), open.clone()];
    for patch in &mut late {
        patch.body = (0, 20);
    }
    for patch in &mut early {
        patch.body = (0, 10);
    }
    for (solid, open) in [(solid, open), (late, early)] {
        let (mut ir, _) = appended([solid, open].concat(), &roots);
        assert_eq!(ir.geometry.shells.len(), 2);
        assert_eq!(ir.geometry.bodies.len(), 1);
        assert_eq!(ir.geometry.bodies[0].kind, BodyKind::General);
        ir.finalize();
        assert_valid_with_root(&mut ir);
    }
}

#[test]
fn a_tiny_closed_shell_is_a_solid_that_runs_outward() {
    let (solid, _) = appended(cube(0.0, 0.05, 100, 10), &BodyRoots::new());
    let (turned, _) = appended(inward(cube(0.0, 0.05, 100, 10)), &BodyRoots::new());
    assert_eq!(solid.geometry.bodies[0].kind, BodyKind::Solid);
    assert_eq!(turned.geometry.bodies[0].kind, BodyKind::Solid);
    assert_eq!(turned.geometry.faces, solid.geometry.faces);
}

fn contained(
    patches: Vec<Patch>,
    roots: &BodyRoots,
    containers: &BTreeMap<(usize, usize), (usize, usize)>,
) -> CadIr {
    let mut ir = CadIr::empty();
    crate::test_support::with_service_context(|ctx| {
        append_with_wires(
            &mut ir,
            &mut AnnotationBuilder::new(),
            TransferInput {
                selected_face_count: patches.len(),
                patches,
                wires: Vec::new(),
                body_roots: roots,
                containers,
                tags: &BTreeMap::new(),
                selected_wire_count: 0,
                unresolved_selected_groups: 0,
                hidden_source: None,
            },
            &mut LaneRefusals::new(),
            &mut FamilyEntityAdmission::new(ctx),
        )
    })
    .expect("transfer the lumps");
    ir
}

#[test]
fn a_second_closed_shell_outside_the_first_of_its_container_is_a_solid_of_its_own() {
    let patches = [cube(0.0, 4.0, 100, 20), cube(10.0, 12.0, 200, 10)].concat();
    let roots = BodyRoots::from([((0, 10), [1].into()), ((0, 20), [1].into())]);
    let containers = BTreeMap::from([((0, 20), (100, 0)), ((0, 10), (100, 1))]);
    let mut ir = contained(patches, &roots, &containers);
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.geometry.bodies[0].kind, BodyKind::Solid);
    assert_eq!(ir.geometry.regions.len(), 2);
    assert!(ir.geometry.faces.iter().all(|f| f.sense == Sense::Forward));
    ir.finalize();
    assert_valid_with_root(&mut ir);
}

#[test]
fn class_60_cavity_shell_stays_inward_on_same_region_while_distinct_lump_mints_new_region() {
    let mut patches = cube(0.0, 4.0, 100, 20);
    patches.extend(inward(cube(1.0, 3.0, 200, 10)));
    patches.extend(inward(cube(10.0, 12.0, 300, 30)));

    let mut roots = BodyRoots::new();
    roots.insert((0, 10), [1].into());
    roots.insert((0, 20), [1].into());
    roots.insert((0, 30), [1].into());

    let mut containers = BTreeMap::new();
    containers.insert((0, 20), (100, 0));
    containers.insert((0, 10), (100, 1));
    containers.insert((0, 30), (200, 0));

    let mut ir = contained(patches, &roots, &containers);

    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.geometry.bodies[0].kind, BodyKind::Solid);
    assert_eq!(ir.geometry.regions.len(), 2);
    assert_eq!(ir.geometry.shells.len(), 3);
    let r0_shells: Vec<_> = ir.geometry.regions[0].stated_shells().collect();
    let r1_shells: Vec<_> = ir.geometry.regions[1].stated_shells().collect();
    assert_eq!(r0_shells.len(), 2);
    assert_eq!(r1_shells.len(), 1);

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
    assert_valid_with_root(&mut ir);
}
