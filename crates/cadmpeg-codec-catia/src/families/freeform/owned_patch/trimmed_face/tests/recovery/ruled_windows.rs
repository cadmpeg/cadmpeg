// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::families::a5a8::records::a5_guide_curves_from_records;
use crate::families::freeform::owned_patch::ruled::Ruled;
use crate::loss::CatiaLossCode;
use crate::test_support::test_a5a8::a5_guide_curve_stream;
use crate::wire::records::consolidated_records;
use cadmpeg_ir::units::FiniteVector;

fn ruled_face(v: [f64; 2]) -> DecodedFace<'static> {
    let bytes = a5_guide_curve_stream();
    let records = consolidated_records(&bytes);
    let mut guide = a5_guide_curves_from_records(&bytes, &[], &records)
        .pop()
        .expect("synthetic guide");
    assert_eq!(guide.sites.len(), 2);
    for (site, u) in guide.sites.iter_mut().zip([0.0, 1.0]) {
        site.point = FiniteVector::new([u, 0.0, 0.0]).expect("guide point");
        site.reference_point = FiniteVector::new([u, 1.0, 0.0]).expect("reference point");
        site.first_derivative =
            FiniteVector::new([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]).expect("guide tangent");
        site.second_derivative = FiniteVector::new([0.0; 6]).expect("linear guide");
    }
    let carrier = Carrier::Ruled(
        Ruled::offset(&guide, [0.0, 1.0], [[0.0, 1.0]; 2], 0.25).expect("offset ruled carrier"),
    );
    let corners = [[0.2, v[0]], [0.8, v[0]], [0.8, v[1]], [0.2, v[1]]];
    let trims = (0..4)
        .map(|i| {
            let j = (i + 1) % 4;
            Trim {
                edge: 10 + i,
                source: 10 + i,
                vertices: [i, j],
                pcurve: line_pcurve([0.0, 1.0], [corners[i], corners[j]])
                    .expect("native trim")
                    .into(),
                range: [0.0, 1.0],
                mapped_range: None,
                affine_map: false,
                spline_range: None,
                stations: [Some(0.0), Some(1.0)],
                primary_stations: [None, None],
                sphere_circle: None,
                alternate_line: None,
                bound_origin_alternative: false,
                symmetric_line: false,
                inferred_accuracy: None,
            }
        })
        .collect();
    DecodedFace {
        face_pos: 20,
        member: Member {
            body: (0, 1),
            forward: true,
        },
        carrier,
        outer: Ring {
            trims,
            bounds: None,
        },
        inner: vec![],
        failed_sites: BTreeMap::new(),
    }
}

fn shell_edges(v: [f64; 2]) -> Vec<Use> {
    let corners = [[0.2, v[0]], [0.8, v[0]], [0.8, v[1]], [0.2, v[1]]];
    (0..4)
        .map(|i| {
            let j = (i + 1) % 4;
            let uv = [corners[i], corners[j]];
            let points = uv.map(|[u, v]| Point3::new(u, v, 0.25));
            Use {
                edge: 10 + i,
                vertices: [(i, points[0]), (j, points[1])],
                curve: NurbsCurve::from_lanes(
                    1,
                    vec![0.0, 0.0, 1.0, 1.0],
                    points.to_vec(),
                    None,
                    false,
                )
                .expect("established shell edge"),
                pcurve: line_pcurve([0.0, 1.0], uv).expect("shell pcurve"),
                forward: true,
                inferred_accuracy: None,
                lift_error_mm: 0.0,
            }
        })
        .collect()
}

#[test]
fn ruled_shell_recovery_reports_only_emitted_window_extensions() {
    for (v, expected_window) in [
        ([-0.003, 0.8], Some([-0.003, 1.0])),
        ([0.2, 1.003], Some([0.0, 1.003])),
        ([0.2, 0.8], None),
    ] {
        let face = ruled_face(v);
        let edges = shell_edges(v);
        let by_edge = edges.iter().map(|edge| (edge.edge, edge)).collect();
        let patch = face
            .recover_from_shell_edges(&by_edge)
            .expect("bounded ruled recovery");
        if let Some(window) = expected_window {
            let extension = patch.recovery.ruled_extension.expect("window extension");
            assert_eq!(extension.original_v, [0.0, 1.0]);
            assert_eq!(extension.recovered_v, window);
            assert!((extension.max_extension_mm - 0.003).abs() < 1e-12);
        } else {
            assert!(patch.recovery.ruled_extension.is_none());
        }
        for [u, v] in [[0.2, v[0]], [0.8, v[0]], [0.8, v[1]], [0.2, v[1]]] {
            let point = eval::decode::surface_point_solved(
                EvaluationAdmission::Standard,
                &patch.surface,
                u,
                v,
            )
            .expect("recovered surface corner")
            .get();
            assert!(point.distance(Point3::new(u, v, 0.25)) <= GAP_MM);
        }
        let (ir, notes) = transfer(patch);
        assert_eq!(ir.geometry.faces.len(), 1);
        let losses: Vec<_> = notes
            .iter()
            .filter(|note| note.code == CatiaLossCode::GeometryRuledSheetExtended.kind())
            .collect();
        assert_eq!(losses.len(), usize::from(expected_window.is_some()));
        if let Some([lower, upper]) = expected_window {
            assert!(losses[0].message.contains("source offset 20"));
            assert!(losses[0].message.contains("stored window [0, 1]"));
            assert!(losses[0]
                .message
                .contains(&format!("V window [{lower}, {upper}]")));
            assert!(losses[0]
                .message
                .contains("largest extension 0.003000000 mm"));
        }
    }
}

#[test]
fn ruled_shell_recovery_rejects_window_overruns_above_the_numeric_bound() {
    for v in [[-0.006, 0.8], [0.2, 1.006]] {
        let face = ruled_face(v);
        let edges = shell_edges(v);
        let by_edge = edges.iter().map(|edge| (edge.edge, edge)).collect();
        assert!(face.recover_from_shell_edges(&by_edge).is_none());
    }
}

#[test]
fn ruled_shell_recovery_uses_the_stated_face_window_and_model_bounds() {
    let v = [-2.0, 3.0];
    let mut face = ruled_face(v);
    face.outer.bounds = Some(RingBounds {
        chart: [[0.2, 0.8], v],
        model: [[0.2, 0.8], v, [0.25, 0.25]],
    });
    let edges = shell_edges(v);
    let by_edge = edges.iter().map(|edge| (edge.edge, edge)).collect();
    let patch = face
        .recover_from_shell_edges(&by_edge)
        .expect("stated face window");
    let extension = patch.recovery.ruled_extension.expect("window selection");
    assert_eq!(extension.original_v, [0.0, 1.0]);
    assert_eq!(extension.recovered_v, v);
    assert_eq!(extension.max_extension_mm, 2.0);
    assert!(extension.from_face_bounds);
    for u in [0.2, 0.5, 0.8] {
        for v in [-2.0, 0.5, 3.0] {
            let point = eval::decode::surface_point_solved(
                EvaluationAdmission::Standard,
                &patch.surface,
                u,
                v,
            )
            .expect("face chart point")
            .get();
            assert!(point.distance(Point3::new(u, v, 0.25)) <= GAP_MM);
        }
    }
    let (ir, notes) = transfer(patch);
    assert_eq!(ir.geometry.faces.len(), 1);
    assert!(notes.iter().any(|note| {
        note.code == CatiaLossCode::GeometryRuledSheetExtended.kind()
            && note
                .message
                .contains("selected the outer-loop ruled V window [-2, 3]")
    }));
}

#[test]
fn ruled_shell_recovery_rejects_face_windows_that_contradict_the_shared_edges() {
    let v = [-2.0, 3.0];
    let edges = shell_edges(v);
    let by_edge = edges.iter().map(|edge| (edge.edge, edge)).collect();
    for stated in [
        RingBounds {
            chart: [[0.2, 0.8], v],
            model: [[0.2, 0.8], v, [0.5, 0.5]],
        },
        RingBounds {
            chart: [[0.2, 0.8], [0.0, 1.0]],
            model: [[0.2, 0.8], v, [0.25, 0.25]],
        },
        RingBounds {
            chart: [[-0.2, 0.8], v],
            model: [[0.2, 0.8], v, [0.25, 0.25]],
        },
    ] {
        let mut face = ruled_face(v);
        face.outer.bounds = Some(stated);
        assert!(face.recover_from_shell_edges(&by_edge).is_none());
    }
}

#[test]
fn an_outline_contains_the_loops_inside_its_polygon() {
    let square = |low: [f64; 2], size: f64, vertex: usize| {
        let [u, v] = low;
        let corners = [[u, v], [u + size, v], [u + size, v + size], [u, v + size]];
        (0..4)
            .map(|i| {
                let j = (i + 1) % 4;
                let ends = [corners[i], corners[j]];
                let points = ends.map(|[u, v]| Point3::new(u, v, 0.0));
                Use {
                    edge: vertex + i,
                    vertices: [(vertex + i, points[0]), (vertex + j, points[1])],
                    curve: NurbsCurve::from_lanes(
                        1,
                        vec![0.0, 0.0, 1.0, 1.0],
                        points.to_vec(),
                        None,
                        false,
                    )
                    .expect("side"),
                    pcurve: line_pcurve([0.0, 1.0], ends).expect("side chart"),
                    forward: true,
                    inferred_accuracy: None,
                    lift_error_mm: 0.0,
                }
            })
            .collect::<Vec<_>>()
    };
    let outline = Outline::new(&square([0.0, 0.0], 10.0, 0));
    for (low, inside) in [
        ([4.0, 4.0], true),
        ([0.5, 8.5], true),
        ([9.5, 4.0], false),
        ([4.0, 9.5], false),
        ([4.0, -3.0], false),
        ([12.0, 4.0], false),
    ] {
        assert_eq!(outline.contains(&square(low, 1.0, 10)), Some(inside));
    }
    assert_eq!(outline.contains(&square([4.0, 4.0], 1.0, 2)), Some(false));
}
