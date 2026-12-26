// SPDX-License-Identifier: Apache-2.0
//! The direction of a tolerant edge whose curve one of its FINs names.
//!
//! The codec keeps the edges as the topology projection states them: nothing
//! turns an edge along its curve afterwards.

use cadmpeg_ir::topology::Sense;
use cadmpeg_parasolid::test_support::{parasolid::parasolid_with_body, xt_nodes::XtNodes};

use super::decode;
use crate::test_support::transmit_file;

/// Which FIN of EDGE 41 names the curve.
#[derive(Clone, Copy, PartialEq)]
enum Owner {
    /// FIN 31, the canonical one. It runs from VERTEX 50 to VERTEX 51.
    First,
    /// FIN 33, its radial partner of sense `-`. It runs from VERTEX 51 to
    /// VERTEX 50.
    Partner,
}

/// The senses of EDGE 41 and its coedges.
#[derive(Debug, PartialEq)]
struct Direction {
    starts_at_vertex_50: bool,
    coedge_31: Sense,
    coedge_33: Sense,
}

/// The curve runs from VERTEX 50 to VERTEX 51.
const FROM_50: Direction = Direction {
    starts_at_vertex_50: true,
    coedge_31: Sense::Forward,
    coedge_33: Sense::Reversed,
};

/// The curve runs from VERTEX 51 to VERTEX 50.
const FROM_51: Direction = Direction {
    starts_at_vertex_50: false,
    coedge_31: Sense::Reversed,
    coedge_33: Sense::Forward,
};

/// VERTEX 50 on the plane of both triangles.
const AT_50: [f64; 2] = [0.0, 0.0];
/// VERTEX 51 there.
const AT_51: [f64; 2] = [1.0, 0.0];

/// Decode two planar triangles that share the tolerant EDGE 41. `owner` names
/// an SP_CURVE of the sense `forward` over the pcurve from `from` to `to`,
/// through a TRIMMED_CURVE where `trim` states one.
fn direction(
    owner: Owner,
    forward: bool,
    [from, to]: [[f64; 2]; 2],
    trim: Option<[f64; 2]>,
) -> Direction {
    let half = std::f64::consts::FRAC_1_SQRT_2;
    let (short, long) = (1.0 / 5.0_f64.sqrt(), 2.0 / 5.0_f64.sqrt());
    let curve = if trim.is_some() { 75 } else { 70 };
    let mut nodes = XtNodes::new();
    nodes
        .body(900, 3, 901, 902)
        .region(902, 900, 901, (1, 1), b'S')
        .shell(901, 900, 902, 10)
        .face(10, 901, 20, 100, true, (11, 1), 1)
        .face(11, 901, 21, 100, true, (1, 10), 1)
        .loop_(20, 30, 10, 1)
        .loop_(21, 33, 11, 1)
        .fin(30, 20, 31, 32, 50, 1, 40, true)
        .fin(31, 20, 32, 30, 51, 33, 41, true);
    if owner == Owner::First {
        nodes.byte_at(18, 0).byte_at(19, curve);
    }
    nodes
        .fin(32, 20, 30, 31, 52, 1, 42, true)
        .fin(33, 21, 34, 35, 50, 31, 41, false);
    if owner == Owner::Partner {
        nodes.byte_at(18, 0).byte_at(19, curve);
    }
    nodes
        .fin(34, 21, 35, 33, 53, 1, 43, true)
        .fin(35, 21, 33, 34, 51, 1, 44, true)
        .edge(40, 30, 76)
        .tolerant_edge(41, 31, 2.0e-6)
        .edge(42, 32, 77)
        .edge(43, 34, 78)
        .edge(44, 35, 79)
        .vertex(50, 30, 60)
        .vertex(51, 31, 61)
        .vertex(52, 32, 62)
        .vertex(53, 34, 63)
        .point(60, [0.0, 0.0, 0.0])
        .point(61, [1.0, 0.0, 0.0])
        .point(62, [0.0, 1.0, 0.0])
        .point(63, [0.5, -1.0, 0.0])
        .line(76, [0.0, 1.0, 0.0], [0.0, -1.0, 0.0])
        .line(77, [1.0, 0.0, 0.0], [-half, half, 0.0])
        .line(78, [0.0, 0.0, 0.0], [short, -long, 0.0])
        .line(79, [0.5, -1.0, 0.0], [short, long, 0.0])
        .plane(100, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
        .planar_nurbs_curve(80, 81, 1, &[from, to], &[0.0, 1.0], &[2, 2])
        .sp_curve(70, 100, 80)
        .sense(forward);
    if let Some(trim) = trim {
        let at = |t: f64| {
            [
                from[0] + t * (to[0] - from[0]),
                from[1] + t * (to[1] - from[1]),
                0.0,
            ]
        };
        nodes.trimmed_curve(75, 70, trim.map(at), trim);
    }
    let stream = parasolid_with_body(
        ": TRANSMIT FILE created by test",
        "SCH_3201255_32001_13006",
        &nodes.stream_body(),
    );
    let decoded = decode(&transmit_file("binary", "\n", &stream)).unwrap();
    let model = &decoded.ir().geometry;
    let edge = model
        .edges
        .iter()
        .find(|edge| edge.id.as_str().ends_with("edge#41"))
        .unwrap_or_else(|| panic!("edge 41: {:?}", decoded.report().losses));
    assert!(edge.curve().is_some(), "{:?}", decoded.report().losses);
    let coedge = |name: &str| {
        model
            .coedges
            .iter()
            .find(|coedge| coedge.id.as_str().ends_with(name))
            .expect("a coedge of edge 41")
            .sense
    };
    Direction {
        starts_at_vertex_50: edge
            .ends
            .as_ref()
            .expect("edge ends")
            .start
            .as_str()
            .ends_with("vertex#50"),
        coedge_31: coedge("coedge#31"),
        coedge_33: coedge("coedge#33"),
    }
}

#[test]
fn a_falling_trim_runs_the_curve_against_its_fin() {
    let first = |span, trim| direction(Owner::First, true, span, Some(trim));
    assert_eq!(first([AT_50, AT_51], [0.0, 1.0]), FROM_50);
    assert_eq!(first([AT_51, AT_50], [1.0, 0.0]), FROM_51);
}

#[test]
fn a_trim_settles_the_direction_whatever_the_surface_curve_sense() {
    for forward in [true, false] {
        let first = |span, trim| direction(Owner::First, forward, span, Some(trim));
        assert_eq!(first([AT_50, AT_51], [0.0, 1.0]), FROM_50, "{forward}");
        assert_eq!(first([AT_51, AT_50], [1.0, 0.0]), FROM_51, "{forward}");
    }
}

#[test]
fn an_untrimmed_surface_curve_runs_by_its_own_sense() {
    let first = |forward, span| direction(Owner::First, forward, span, None);
    assert_eq!(first(true, [AT_50, AT_51]), FROM_50);
    assert_eq!(first(false, [AT_51, AT_50]), FROM_51);
}

#[test]
fn a_curve_of_the_partner_fin_runs_by_that_fin() {
    let partner = |forward, span, trim| direction(Owner::Partner, forward, span, trim);
    assert_eq!(
        partner(true, [AT_51, AT_50], Some([0.0, 1.0])),
        FROM_51,
        "a rising trim"
    );
    assert_eq!(
        partner(true, [AT_50, AT_51], Some([1.0, 0.0])),
        FROM_50,
        "a falling trim"
    );
    assert_eq!(partner(true, [AT_51, AT_50], None), FROM_51, "sense +");
    assert_eq!(partner(false, [AT_50, AT_51], None), FROM_50, "sense -");
}
