// SPDX-License-Identifier: Apache-2.0

use super::*;
use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs};
use cadmpeg_ir::math::Point2;

pub(super) fn transfer_with_notes(patches: Vec<Patch>) -> (CadIr, Vec<LossNote>) {
    let (mut ir, notes) = appended(patches, &BodyRoots::new());
    ir.finalize();
    (ir, notes)
}

fn assert_reconciliation(notes: &[LossNote], expected: [usize; 4], max_gap_mm: f64) {
    let notes = notes
        .iter()
        .filter(|note| note.code.local_code() == "topology.shared-boundary-reconciled")
        .collect::<Vec<_>>();
    let [note] = notes.as_slice() else {
        panic!("one shared-boundary reconciliation note");
    };
    for (label, count) in ["vertex repair", "seed alignment", "shared-edge retry"]
        .into_iter()
        .zip(expected)
    {
        assert!(
            note.message.contains(&format!("{label} on {count} faces")),
            "{}",
            note.message
        );
    }
    assert!(
        note.message.contains(&format!(
            "Replaced shared curves on {} previously admitted faces",
            expected[3]
        )),
        "{}",
        note.message
    );
    assert!(
        note.message
            .contains(&format!("Largest discrepancy was {max_gap_mm:.9} mm")),
        "{}",
        note.message
    );
}

fn assert_no_reconciliation(notes: &[LossNote]) {
    assert!(notes
        .iter()
        .all(|note| note.code.local_code() != "topology.shared-boundary-reconciled"));
}

pub(super) fn assert_shared_sheet(ir: &CadIr) {
    let mut rooted = ir.clone();
    cadmpeg_ir::examples::add_document_root(&mut rooted);
    let validation =
        cadmpeg_check::validate::validate_neutral(&rooted).expect("validate recovered sheet");
    assert!(validation.is_ok(), "{:?}", validation.findings);
    assert_eq!(ir.geometry.faces.len(), 2);
    assert_eq!(ir.geometry.edges.len(), 7);
    assert_eq!(ir.geometry.coedges.len(), 8);
    for face in &ir.geometry.faces {
        assert_outer_winding(ir, face);
    }
    let shared = ir
        .geometry
        .coedges
        .iter()
        .filter(|side| side.radial_next != side.id)
        .collect::<Vec<_>>();
    let [first, second] = shared.as_slice() else {
        panic!("one shared edge");
    };
    assert_eq!(first.edge, second.edge);
    assert_ne!(first.sense, second.sense);
    assert_eq!(first.radial_next, second.id);
    assert_eq!(second.radial_next, first.id);
}

fn bow_shared_edge(patch: &mut Patch, offset: f64) {
    let side = &mut patch.sides[3];
    let points = [
        Point2::new(1.0, 0.0),
        Point2::new(1.0 + offset, 0.5),
        Point2::new(1.0, 1.0),
    ];
    let knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
    side.curve = NurbsCurve::from_lanes(
        2,
        knots.clone(),
        points
            .map(|point| Point3::new(point.u, point.v, 0.0))
            .to_vec(),
        None,
        false,
    )
    .expect("bowed boundary curve");
    side.pcurve = PcurveGeometry::Nurbs {
        nurbs: PcurveNurbs::from_lanes(2, knots, points.to_vec(), None, false)
            .expect("bowed boundary pcurve"),
    };
}

#[test]
fn shared_sheet_retries_after_a_later_neighbor_is_admitted() {
    let mut patches = two_face_sheet();
    patches[1].sides[0].vertices[0].1.x += 0.003;
    patches.reverse();
    let (ir, notes) = transfer_with_notes(patches);
    assert_shared_sheet(&ir);
    assert_reconciliation(&notes, [1, 0, 1, 0], 0.003);
}

#[test]
fn shared_sheet_centers_incident_endpoints_within_the_surface_tolerance() {
    let mut patches = two_face_sheet();
    let side = &mut patches[1].sides[0];
    let uv = [[1.0015, 0.0], [2.0, 0.0]];
    side.curve = NurbsCurve::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        uv.map(|[x, y]| Point3::new(x, y, 0.0)).to_vec(),
        None,
        false,
    )
    .expect("incident curve");
    side.pcurve = line_pcurve([0.0, 1.0], uv).expect("incident pcurve");
    let mut records = BTreeMap::new();
    reconcile_admitted_vertices(&mut patches, &BTreeSet::from([0, 1]), &mut records);
    for side in patches.iter().flat_map(|patch| &patch.sides) {
        for (&(vertex, point), t) in side.vertices.iter().zip(side.curve.full_knot_endpoints()) {
            if vertex == 1 {
                assert!((point.x - 1.00075).abs() < 1.0e-12);
                assert!(
                    curve_point(&side.curve, t)
                        .expect("endpoint")
                        .distance(point)
                        <= GAP_MM
                );
            }
        }
    }
    assert_shared_sheet(&transfer_with_notes(patches).0);
}

#[test]
fn shared_sheet_recovery_preserves_hole_containment() {
    let mut patches = two_face_sheet();
    let patch = &mut patches[1];
    bow_shared_edge(patch, -0.004);
    let corners = [[1.0005, 0.4], [0.9995, 0.4], [0.9995, 0.6], [1.0005, 0.6]];
    patch.inner_starts.push(4);
    for index in 0..4 {
        let next = (index + 1) % 4;
        let uv = [corners[index], corners[next]];
        let points = uv.map(|[x, y]| Point3::new(x, y, 0.0));
        patch.sides.push(Use {
            edge: 10 + index,
            vertices: [(10 + index, points[0]), (10 + next, points[1])],
            curve: NurbsCurve::from_lanes(
                1,
                vec![0.0, 0.0, 1.0, 1.0],
                points.to_vec(),
                None,
                false,
            )
            .expect("hole edge"),
            pcurve: line_pcurve([0.0, 1.0], uv).expect("hole pcurve"),
            forward: true,
            inferred_accuracy: None,
            lift_error_mm: 0.0,
        });
    }
    let (ir, notes) = transfer_with_notes(patches);
    assert_eq!(ir.geometry.faces.len(), 1);
    assert_no_reconciliation(&notes);
}

#[test]
fn recovered_vertex_moves_the_shared_curve_only_when_both_faces_accept_it() {
    let fit = |offset: f64| {
        let mut patches = two_face_sheet();
        patches[0].recovery.endpoint_vertex_shift = 0.002;
        for patch in &mut patches {
            for (id, point) in patch.sides.iter_mut().flat_map(|side| &mut side.vertices) {
                if *id == 1 {
                    point.y = 0.002;
                }
            }
        }
        patches[1].surface = SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                Point3::new(0., 0., offset),
                Vector3::new(0., 0., 1.),
                Vector3::new(1., 0., 0.),
            )
            .expect("plane"),
        );
        let mut records = BTreeMap::new();
        fit_recovered_ends(&mut patches, &BTreeSet::from([0, 1]), &mut records);
        [patches[0].sides[1].clone(), patches[1].sides[3].clone()]
    };
    for side in fit(0.0) {
        let start = curve_point(&side.curve, 0.).expect("start");
        assert!(start.distance(Point3::new(1., 0.002, 0.)) < 1e-12);
        let uv = cadmpeg_ir::eval::decode::pcurve_uv(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &side.pcurve,
            0.,
        )
        .expect("projected start")
        .get();
        assert!((uv.v - start.y).abs() <= GAP_MM);
    }
    for side in fit(2. * GAP_MM) {
        assert!(curve_point(&side.curve, 0.).expect("start").y.abs() < 1e-12);
    }
}

#[test]
fn full_chart_retry_respects_live_edges_and_traversal() {
    let make = || box_patches(Point3::new(0., 0., 0.), Point3::new(1., 1., 1.), 0, 10);
    for (reverse, expected) in [(false, 6), (true, 5)] {
        let mut patches = make();
        patches[5].recovery.full_rolling_retry = true;
        if reverse {
            patches[5].sides[0].forward = !patches[5].sides[0].forward;
        }
        let (ir, _) = transfer_with_notes(patches);
        assert_eq!(ir.geometry.faces.len(), expected);
        assert_pcurve_uses_follow_their_coedges(&ir);
    }
    let mut patches = make();
    let mut duplicate = patches[5].clone();
    duplicate.face = 100;
    duplicate.recovery.full_rolling_retry = true;
    patches.push(duplicate);
    let (ir, _) = transfer_with_notes(patches);
    assert_eq!(ir.geometry.faces.len(), 6);
}
