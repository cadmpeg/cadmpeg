// SPDX-License-Identifier: Apache-2.0
//! Circular arc edges that state no parameter range, as wire edges and as
//! edges of a face, written and read back.

use cadmpeg_measure::test_support::round_trip::measures_agree;
use cadmpeg_test_support::arcs::{Arc, ArcCurve};

use super::wire_edges::{near, read_back};
use crate::test_support::{has, losses, round_trip};

#[test]
fn a_wire_edge_on_an_arc_keeps_its_arc() {
    for arc in Arc::all() {
        let ir = arc.wire();
        let points = read_back(&ir);
        let [start, middle, end] = [0.0, 0.5, 1.0].map(|at| {
            let point = arc.at(at);
            [point.x, point.y, point.z]
        });
        assert!(near(points[4], middle), "{arc:?}: {points:?}");
        assert!(
            (near(points[0], start) && near(points[8], end))
                || (near(points[0], end) && near(points[8], start)),
            "{arc:?}: {points:?}"
        );
        let losses = losses(&ir);
        for code in [
            "export.curve-not-written",
            "export.curve-range-not-written",
            "export.edge-range-assumed",
            "record.invalid",
        ] {
            assert!(!has(&losses, code), "{arc:?}: {losses:?}");
        }
    }
}

#[test]
fn a_face_edge_on_an_arc_keeps_its_arc() {
    for arc in Arc::all() {
        let ir = arc.segment();
        let losses = losses(&ir);
        assert!(
            !has(&losses, "export.brep-not-written"),
            "{arc:?}: {losses:?}"
        );
        measures_agree(
            &format!("{arc:?}"),
            &arc.ranged().segment(),
            &round_trip(&ir, "usda-1.0"),
        )
        .expect("the written face lies between the arc and its chord");
    }
}

#[test]
fn an_arc_edge_with_a_vertex_off_its_circle_ends_at_the_foot_of_the_vertex() {
    for arc in Arc::all().filter(|arc| arc.curve != ArcCurve::Seam) {
        let arc = Arc { off: 0.1, ..arc };
        let ir = arc.wire();
        let points = read_back(&ir);
        let middle = arc.at(0.5);
        assert!(
            near(points[4], [middle.x, middle.y, middle.z]),
            "{arc:?}: {points:?}"
        );
        assert!(has(&losses(&ir), "record.invalid"), "{arc:?}");
    }
}

#[test]
fn an_arc_edge_with_an_unresolved_vertex_is_not_written() {
    for curve in [ArcCurve::Trimmed, ArcCurve::Placed] {
        let arc = Arc {
            sweep: 2.0,
            curve,
            clockwise: false,
            against: false,
            off: 0.0,
        };
        let mut ir = arc.wire();
        ir.geometry
            .vertices
            .retain(|vertex| !vertex.id.as_str().ends_with("#end"));
        assert!(
            has(&losses(&ir), "export.curve-not-written"),
            "{curve:?}: {:?}",
            losses(&ir)
        );
    }
}
