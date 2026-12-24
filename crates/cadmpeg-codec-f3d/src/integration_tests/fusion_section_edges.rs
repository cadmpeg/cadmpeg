// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion API saves of a Loft from a body edge, and of a Ruled Surface and
//! a Sweep along the free edge of a sheet.

use serde_json::Value;

use crate::loss::F3dLossCode;
use crate::test_support::design_facts::{rows, sole_operation, wire};

/// The one entity that the sole pick of `selection` resolves to, an edge.
fn picked_edge(selection: &Value) -> &str {
    let [pick] = rows(&selection["picks"]["value"]) else {
        panic!("one pick: {selection}")
    };
    let [entity] = rows(&pick["resolved"]) else {
        panic!("one entity: {pick}")
    };
    assert_eq!(entity["kind"], "edge", "{pick}");
    entity["value"].as_str().expect("an edge id")
}

/// The positions of the ends of the edge `id`.
fn ends(ir: &cadmpeg_ir::CadIr, id: &str) -> [[f64; 3]; 2] {
    let geometry = &ir.geometry;
    let edge = geometry
        .edges
        .iter()
        .find(|edge| edge.id.as_str() == id)
        .expect("the edge");
    let ends = edge.ends.as_ref().expect("the ends of the edge");
    [&ends.start, &ends.end].map(|id| {
        let vertex = geometry
            .vertices
            .iter()
            .find(|vertex| vertex.id == *id)
            .expect("the vertex");
        let point = geometry
            .points
            .iter()
            .find(|point| point.id == vertex.point)
            .expect("the point")
            .position()
            .get();
        [point.x, point.y, point.z]
    })
}

fn assert_near(point: [f64; 3], expected: [f64; 3]) {
    let near = point
        .iter()
        .zip(expected)
        .all(|(value, expected)| (value - expected).abs() < 1.0e-9);
    assert!(near, "{point:?} is not {expected:?}");
}

/// The edge `id` is the edge of the sheet at `z = 20` mm.
fn assert_top_edge(ir: &cadmpeg_ir::CadIr, id: &str) {
    let mut ends = ends(ir, id);
    ends.sort_by(|left, right| left[0].total_cmp(&right[0]));
    assert_near(ends[0], [0.0, 0.0, 20.0]);
    assert_near(ends[1], [40.0, 0.0, 20.0]);
}

#[test]
fn a_loft_section_names_the_edge_between_two_faces_of_a_body() {
    let result = super::corpus_decode(include_bytes!("../../../../corpus/f3d/loft_body_edge.f3d"));
    let losses = &result.report().losses;
    let ir = wire(result.ir());
    let loft = sole_operation(&ir, "loft", losses);
    let edge = picked_edge(&loft["sections"][0]["form"]);
    for [x, y, z] in ends(result.ir(), edge) {
        assert!((x.hypot(y) - 10.0).abs() < 1.0e-9, "{x} {y}");
        assert!((z - 20.0).abs() < 1.0e-9, "{z}");
    }
    assert!(!losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::FeatureLoftSectionUnresolved.kind()));
}

#[test]
fn a_ruled_surface_names_the_free_edge_of_a_sheet() {
    let result = super::corpus_decode(include_bytes!(
        "../../../../corpus/f3d/ruled_sheet_edge.f3d"
    ));
    let ir = wire(result.ir());
    let ruled = sole_operation(&ir, "implicit_sweep", &result.report().losses);
    let guide = &ruled["section"]["value"]["mode"]["value"]["guide"];
    assert_top_edge(result.ir(), picked_edge(guide));
}

#[test]
fn a_sweep_path_names_the_free_edge_of_a_sheet() {
    let result = super::corpus_decode(include_bytes!(
        "../../../../corpus/f3d/sweep_sheet_edge.f3d"
    ));
    let ir = wire(result.ir());
    let sweep = sole_operation(&ir, "sweep", &result.report().losses);
    assert_top_edge(result.ir(), picked_edge(&sweep["path"]));
}
