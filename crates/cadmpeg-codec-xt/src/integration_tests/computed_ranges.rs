// SPDX-License-Identifier: Apache-2.0
//! The exactness of a range that a transmit file states, and of one that the
//! decoder takes from the curve.

use std::f64::consts::TAU;

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::scalar::{DirectedParameterRange, FiniteVector};
use cadmpeg_ir::Exactness;
use cadmpeg_parasolid::test_support::{transmit::transmit_prefix, xt_nodes::XtNodes};

use super::decode;
use crate::loss::XtLossCode;
use crate::test_support::transmit_file;

type Range = (Option<[f64; 2]>, Option<Exactness>);

fn decoded(nodes: &XtNodes) -> DecodeResult {
    let mut stream = transmit_prefix(b": TRANSMIT FILE", b"SCH_3201255_32001_13006");
    stream.extend(nodes.stream_body());
    decode(&transmit_file("binary", "\n", &stream)).unwrap()
}

fn exactness(decoded: &DecodeResult, id: &str, field: &str) -> Option<Exactness> {
    let annotations = &decoded.source_fidelity().annotations;
    let note = annotations.exactness().get(id)?;
    note.fields()
        .iter()
        .find(|(name, _)| name.as_str() == field)
        .map(|(_, exactness)| *exactness)
}

fn find_edge_range(decoded: &DecodeResult, name: &str) -> Result<(String, Range), String> {
    let edges = &decoded.ir().geometry.edges;
    let edge = edges
        .iter()
        .find(|edge| edge.id.as_str().ends_with(name))
        .ok_or_else(|| format!("edge {name} absent: {:?}", decoded.report().losses))?;
    Ok((
        edge.id.as_str().to_owned(),
        (
            edge.param_range().map(FiniteVector::get),
            exactness(decoded, edge.id.as_str(), "carrier.param_range"),
        ),
    ))
}

fn edge_range(decoded: &DecodeResult, name: &str) -> Range {
    find_edge_range(decoded, name)
        .unwrap_or_else(|err| panic!("{err}"))
        .1
}

fn use_range(decoded: &DecodeResult, name: &str) -> Range {
    let coedges = &decoded.ir().geometry.coedges;
    let coedge = coedges
        .iter()
        .find(|coedge| coedge.id.as_str().ends_with(name))
        .unwrap_or_else(|| panic!("coedge {name}: {:?}", decoded.report().losses));
    let [used] = coedge.pcurves.as_slice() else {
        panic!("a pcurve on {name}: {:?}", decoded.report().losses);
    };
    (
        used.parameter_range.map(DirectedParameterRange::endpoints),
        exactness(decoded, coedge.id.as_str(), "pcurves.0.parameter_range"),
    )
}

/// The range of a wire EDGE that is one whole circle.
fn wire_ring(trimmed: bool) -> Range {
    let start = [0.01, 0.0, 0.0];
    let mut nodes = XtNodes::new();
    nodes
        .body(2, 2, 3, 1)
        .shell(3, 2, 1, 1)
        .byte_at(17, 6)
        .edge(6, 7, if trimmed { 15 } else { 14 })
        .fin(7, 1, 1, 1, 1, 8, 6, true)
        .fin(8, 1, 1, 1, 1, 7, 6, false)
        .circle(14, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 0.01)
        .trimmed_curve(15, 14, [start; 2], [0.0, TAU]);
    edge_range(&decoded(&nodes), "#6")
}

#[test]
fn a_wire_ring_range_is_derived_unless_a_trim_states_it() {
    assert_eq!(wire_ring(true), (Some([0.0, TAU]), None));
    assert_eq!(
        wire_ring(false),
        (Some([0.0, TAU]), Some(Exactness::Derived))
    );
}

/// The nodes of one planar triangle. FIN `base` runs along its first side, and
/// `side` pushes the EDGE and the curve of that side.
struct Triangle {
    base: u16,
    corners: [[f64; 2]; 3],
    side: fn(&mut XtNodes, u16),
}

const ORIGIN: [f64; 2] = [0.0, 0.0];
const RIGHT: [f64; 2] = [1.0, 0.0];
const TOP: [f64; 2] = [0.0, 1.0];

fn sheet(triangles: &[Triangle]) -> DecodeResult {
    let lift = |[x, y]: [f64; 2]| [x, y, 0.0];
    let mut nodes = XtNodes::new();
    nodes
        .body(900, 3, 901, 902)
        .region(902, 900, 901, (1, 1), b'S')
        .shell(901, 900, 902, triangles[0].base + 9)
        .plane(100, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    for (index, triangle) in triangles.iter().enumerate() {
        let base = triangle.base;
        let face = |at: usize| triangles.get(at).map_or(1, |other| other.base + 9);
        let around = (face(index + 1), index.checked_sub(1).map_or(1, face));
        nodes
            .face(base + 9, 901, base + 8, 100, true, around, 1)
            .loop_(base + 8, base, base + 9, 1);
        // The vertex of a FIN is where it ends.
        for (at, (next, previous)) in (0..).zip([(1, 2), (2, 0), (0, 1)]) {
            let end = triangle.corners[(usize::from(at) + 1) % 3];
            let edge = base + 20 + at;
            nodes.fin(
                base + at,
                base + 8,
                base + next,
                base + previous,
                base + 30 + at,
                1,
                edge,
                true,
            );
            if at == 0 {
                (triangle.side)(&mut nodes, base);
            } else {
                let start = triangle.corners[usize::from(at)];
                let run = [end[0] - start[0], end[1] - start[1]];
                let length = run[0].hypot(run[1]);
                nodes.edge(edge, base + at, base + 50 + at).line(
                    base + 50 + at,
                    lift(start),
                    lift(run.map(|component| component / length)),
                );
            }
            nodes
                .vertex(base + 30 + at, base + at, base + 40 + at)
                .point(base + 40 + at, lift(end));
        }
    }
    decoded(&nodes)
}

/// The range of an EDGE from the origin to the right on a B-curve.
fn spline_side(side: fn(&mut XtNodes, u16)) -> Range {
    edge_range(&triangle(side), "#220")
}

const FORWARD: [[f64; 3]; 2] = [[0.0; 3], [1.0, 0.0, 0.0]];
const BACKWARD: [[f64; 3]; 2] = [[1.0, 0.0, 0.0], [0.0; 3]];

/// An EDGE without a trim states no range, whichever way it runs on its curve.
#[test]
fn a_range_from_the_domain_of_a_curve_is_derived_unless_a_trim_states_it() {
    let derived = (Some([0.0, 1.0]), Some(Exactness::Derived));
    let along = spline_side(|nodes, fin| {
        nodes.edge(220, fin, 70);
        spline(nodes, FORWARD);
    });
    assert_eq!(along, derived);
    let against = spline_side(|nodes, fin| {
        nodes.edge(220, fin, 70);
        spline(nodes, BACKWARD);
    });
    assert_eq!(against, derived);
    let trimmed = spline_side(|nodes, fin| {
        nodes.edge(220, fin, 75);
        spline(nodes, BACKWARD);
        nodes.trimmed_curve(75, 70, BACKWARD, [0.0, 1.0]);
    });
    assert_eq!(trimmed, (Some([0.0, 1.0]), None));
}

fn charged(decoded: &DecodeResult, code: XtLossCode) -> bool {
    let losses = &decoded.report().losses;
    losses.iter().any(|loss| loss.code == code.kind())
}

/// A triangle whose first EDGE runs from the origin to the right.
fn triangle(side: fn(&mut XtNodes, u16)) -> DecodeResult {
    sheet(&[Triangle {
        base: 200,
        corners: [ORIGIN, RIGHT, TOP],
        side,
    }])
}

/// A tolerance that equals the distance that it covers is rounded apart from
/// the coordinates, here in the 15th digit.
#[test]
fn a_trim_within_the_rounding_of_its_edge_tolerance_keeps_its_range() {
    let covered = triangle(|nodes, fin| {
        let poles = [[0.0, 0.0, 3.000_000_000_000_01e-5], [1.0, 0.0, 0.0]];
        nodes.edge_within(220, fin, 75, 3.0e-5);
        spline(nodes, poles);
        nodes.trimmed_curve(75, 70, poles, [0.0, 1.0]);
    });
    assert_eq!(edge_range(&covered, "#220"), (Some([0.0, 1.0]), None));
    assert!(!charged(&covered, XtLossCode::TopologyEdgeIntervalDropped));

    let missed = triangle(|nodes, fin| {
        let poles = [[0.0, 0.0, 3.000_001e-5], [1.0, 0.0, 0.0]];
        nodes.edge_within(220, fin, 75, 3.0e-5);
        spline(nodes, poles);
        nodes.trimmed_curve(75, 70, poles, [0.0, 1.0]);
    });
    assert_eq!(edge_range(&missed, "#220"), (None, None));
    assert!(charged(&missed, XtLossCode::TopologyEdgeIntervalDropped));
}

/// The trim ends at a corner of the curve that is no vertex. The curve passes
/// the start vertex twice within the allowance, so the vertices give no range.
/// The ends of the whole curve meet them.
#[test]
fn an_edge_whose_trim_misses_takes_the_whole_curve_that_meets_its_vertices() {
    let decoded = triangle(|nodes, fin| {
        let poles = [
            [0.0, 0.0, 2.0e-6],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, -2.0e-6],
            [1.0, 0.0, 0.0],
        ];
        nodes
            .edge(220, fin, 75)
            .nurbs_curve(70, 71, 1, &poles, &[0.0, 1.0, 2.0, 3.0], &[2, 1, 1, 2])
            .trimmed_curve(75, 70, [poles[0], poles[1]], [0.0, 1.0]);
    });
    assert_eq!(
        edge_range(&decoded, "#220"),
        (Some([0.0, 3.0]), Some(Exactness::Derived))
    );
    assert!(charged(
        &decoded,
        XtLossCode::TopologyEdgeIntervalReanchored
    ));
    assert!(!charged(&decoded, XtLossCode::TopologyEdgeIntervalDropped));
}

fn spline(nodes: &mut XtNodes, poles: [[f64; 3]; 2]) {
    nodes.nurbs_curve(70, 71, 1, &poles, &[0.0, 1.0], &[2, 2]);
}

/// Two FINs on one straight parameter-space curve over the knot domain [0, 1],
/// which is 500 mm long. A trim of the first extends it by 0.5 mm. The second
/// states no trim and keeps the stored domain.
#[test]
fn a_use_of_the_stored_domain_of_an_extended_pcurve_is_derived() {
    const TOLERANCE: f64 = 2.0e-3;
    let decoded = sheet(&[
        Triangle {
            base: 200,
            corners: [ORIGIN, [0.5005, 0.0], TOP],
            side: |nodes, fin| {
                nodes
                    .byte_at(18, 0)
                    .byte_at(19, 75)
                    .tolerant_edge(fin + 20, fin, TOLERANCE)
                    .planar_nurbs_curve(80, 81, 1, &[ORIGIN, [0.5, 0.0]], &[0.0, 1.0], &[2, 2])
                    .sp_curve(70, 100, 80)
                    .trimmed_curve(75, 70, [[0.0; 3], [0.5005, 0.0, 0.0]], [0.0, 1.001]);
            },
        },
        Triangle {
            base: 300,
            corners: [ORIGIN, [0.5, 0.0], TOP],
            side: |nodes, fin| {
                nodes
                    .byte_at(18, 0)
                    .byte_at(19, 70)
                    .tolerant_edge(fin + 20, fin, TOLERANCE);
            },
        },
    ]);
    assert_eq!(use_range(&decoded, "#200"), (Some([0.0, 1.001]), None));
    assert_eq!(
        use_range(&decoded, "#300"),
        (Some([0.0, 1.0]), Some(Exactness::Derived))
    );
}

fn edge_interval_losses(decoded: &DecodeResult) -> Vec<(cadmpeg_ir::report::loss::LossKind, &str)> {
    decoded
        .report()
        .losses
        .iter()
        .filter(|loss| {
            [
                XtLossCode::TopologyEdgeIntervalReanchored,
                XtLossCode::TopologyEdgeIntervalOffChart,
                XtLossCode::TopologyEdgeIntervalDropped,
                XtLossCode::TopologyEdgeIntervalCurveAbsent,
                XtLossCode::TopologyEdgeIntervalUnresolved,
            ]
            .into_iter()
            .any(|code| loss.code == code.kind())
        })
        .map(|loss| (loss.code.clone(), loss.message.as_str()))
        .collect()
}

fn edge_sense_and_ends(
    decoded: &DecodeResult,
    edge_name: &str,
    coedge_name: &str,
) -> Result<(cadmpeg_ir::topology::Sense, Option<String>, Option<String>), String> {
    let coedge = decoded
        .ir()
        .geometry
        .coedges
        .iter()
        .find(|coedge| coedge.id.as_str().ends_with(coedge_name))
        .ok_or_else(|| format!("coedge {coedge_name} absent: {:?}", decoded.report().losses))?;
    let edge = decoded
        .ir()
        .geometry
        .edges
        .iter()
        .find(|edge| edge.id.as_str().ends_with(edge_name))
        .ok_or_else(|| format!("edge {edge_name} absent: {:?}", decoded.report().losses))?;
    let ends = edge.ends.as_ref();
    Ok((
        coedge.sense,
        ends.map(|e| e.start.as_str().to_owned()),
        ends.map(|e| e.end.as_str().to_owned()),
    ))
}

fn decoded_with_patch(nodes: &XtNodes, patch: impl FnOnce(&mut [u8])) -> DecodeResult {
    let mut stream = transmit_prefix(b": TRANSMIT FILE", b"SCH_3201255_32001_13006");
    let mut body = nodes.stream_body();
    patch(&mut body);
    stream.extend(body);
    decode(&transmit_file("binary", "\n", &stream)).unwrap()
}

fn mark_first_bcurve_periodic(body: &mut [u8]) {
    let pos = body
        .windows(3)
        .position(|window| window == [0, 136, 0xff])
        .expect("first NURBS_CURVE descriptor");
    assert_eq!(body[pos + 17], 2);
    body[pos + 18] = 1;
}

fn triangle_at(
    corners: [[f64; 2]; 3],
    side: impl FnOnce(&mut XtNodes, u16),
    patch: impl FnOnce(&mut [u8]),
) -> DecodeResult {
    let lift = |[x, y]: [f64; 2]| [x, y, 0.0];
    let mut nodes = XtNodes::new();
    nodes
        .body(900, 3, 901, 902)
        .region(902, 900, 901, (1, 1), b'S')
        .shell(901, 900, 902, 209)
        .plane(100, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
        .face(209, 901, 208, 100, true, (1, 1), 1)
        .loop_(208, 200, 209, 1);
    let mut side = Some(side);
    for (at, (next, previous)) in (0..).zip([(1, 2), (2, 0), (0, 1)]) {
        let end = corners[(usize::from(at) + 1) % 3];
        let edge = 220 + at;
        nodes.fin(
            200 + at,
            208,
            200 + next,
            200 + previous,
            230 + at,
            1,
            edge,
            true,
        );
        if at == 0 {
            if let Some(side) = side.take() {
                side(&mut nodes, 200);
            }
        } else {
            let start = corners[usize::from(at)];
            let run = [end[0] - start[0], end[1] - start[1]];
            let length = run[0].hypot(run[1]);
            nodes.edge(edge, 200 + at, 250 + at).line(
                250 + at,
                lift(start),
                lift(run.map(|component| component / length)),
            );
        }
        nodes
            .vertex(230 + at, 200 + at, 240 + at)
            .point(240 + at, lift(end));
    }
    decoded_with_patch(&nodes, patch)
}

fn sheet_ring_periodic(trimmed: bool) -> DecodeResult {
    let poles = [
        [0.01, 0.0, 0.0],
        [0.0, 0.01, 0.0],
        [-0.01, 0.0, 0.0],
        [0.0, -0.01, 0.0],
        [0.01, 0.0, 0.0],
    ];
    let mut nodes = XtNodes::new();
    nodes
        .body(900, 3, 901, 902)
        .region(902, 900, 901, (1, 1), b'S')
        .shell(901, 900, 902, 10)
        .face(10, 901, 20, 100, true, (11, 1), 1)
        .face(11, 901, 21, 101, true, (1, 10), 1)
        .loop_(20, 30, 10, 1)
        .loop_(21, 31, 11, 1)
        .fin(30, 20, 30, 30, 1, 31, 40, true)
        .fin(31, 21, 31, 31, 1, 30, 40, false)
        .edge(40, 30, if trimmed { 75 } else { 70 })
        .plane(100, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
        .plane(101, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
        .nurbs_curve(
            70,
            71,
            1,
            &poles,
            &[0.0, 1.0, 2.0, 3.0, 4.0],
            &[2, 1, 1, 1, 2],
        );
    if trimmed {
        nodes.trimmed_curve(75, 70, [poles[0]; 2], [0.0, 10.0]);
    }
    decoded_with_patch(&nodes, mark_first_bcurve_periodic)
}

struct Expected<'a> {
    edge: &'a str,
    coedge: Option<&'a str>,
    range: Option<[f64; 2]>,
    exactness: Option<Exactness>,
    sense: Option<cadmpeg_ir::topology::Sense>,
    losses: &'a [XtLossCode],
}

fn check_case(
    name: &str,
    decoded: &DecodeResult,
    expected: &Expected<'_>,
    failures: &mut Vec<String>,
) {
    let (edge_id, (range, exact)) = match find_edge_range(decoded, expected.edge) {
        Ok(found) => found,
        Err(err) => {
            failures.push(format!("{name}: {err}"));
            return;
        }
    };
    match (range, expected.range) {
        (Some(got), Some(want)) => {
            if (got[0] - want[0]).abs() > 1.0e-9 || (got[1] - want[1]).abs() > 1.0e-9 {
                failures.push(format!("{name}: range {got:?} != {want:?}"));
            }
        }
        (got, want) if got != want => {
            failures.push(format!("{name}: range {got:?} != {want:?}"));
        }
        _ => {}
    }
    if exact != expected.exactness {
        failures.push(format!(
            "{name}: exactness {exact:?} != {:?}",
            expected.exactness
        ));
    }
    if let (Some(coedge_name), Some(want_sense)) = (expected.coedge, expected.sense) {
        match edge_sense_and_ends(decoded, expected.edge, coedge_name) {
            Ok((got_sense, start, end)) => {
                if got_sense != want_sense {
                    failures.push(format!("{name}: sense {got_sense:?} != {want_sense:?}"));
                }
                let ends_ok = if want_sense == cadmpeg_ir::topology::Sense::Forward {
                    start.as_deref().is_some_and(|s| s.ends_with("#232"))
                        && end.as_deref().is_some_and(|s| s.ends_with("#230"))
                } else {
                    start.as_deref().is_some_and(|s| s.ends_with("#230"))
                        && end.as_deref().is_some_and(|s| s.ends_with("#232"))
                };
                if !ends_ok {
                    failures.push(format!("{name}: {want_sense:?} ends {start:?} -> {end:?}"));
                }
            }
            Err(err) => failures.push(format!("{name}: {err}")),
        }
    }
    let losses = edge_interval_losses(decoded);
    let got_codes: Vec<_> = losses.iter().map(|(code, _)| code.clone()).collect();
    let want_codes: Vec<_> = expected.losses.iter().map(|code| code.kind()).collect();
    if got_codes != want_codes {
        failures.push(format!(
            "{name}: losses {got_codes:?} != {want_codes:?} ({losses:?})"
        ));
    }
    for (_, message) in losses {
        if !message.contains(&edge_id) {
            failures.push(format!(
                "{name}: loss message {message:?} does not name {edge_id}"
            ));
        }
    }
}

#[test]
fn edge_range_table_cases_match_ranges_directions_and_losses() {
    use cadmpeg_ir::topology::Sense::{Forward, Reversed};
    use std::f64::consts::{FRAC_PI_2, PI};

    let short = [[0.0, 0.0], [0.0001, 0.0], [0.0, 0.001]];
    let ten_mm = [[0.0, 0.0], [0.010, 0.0], [0.0, 0.010]];
    let one_m = [ORIGIN, RIGHT, TOP];
    let circle_corners = [[0.010, 0.0], [0.0, 0.010], [-0.010, 0.0]];

    let mut failures = Vec::new();
    let mut check = |name: &str,
                     decoded: &DecodeResult,
                     range: Option<[f64; 2]>,
                     exactness: Option<Exactness>,
                     sense: cadmpeg_ir::topology::Sense,
                     losses: &[XtLossCode]| {
        check_case(
            name,
            decoded,
            &Expected {
                edge: "#220",
                coedge: Some("#200"),
                range,
                exactness,
                sense: Some(sense),
                losses,
            },
            &mut failures,
        );
    };

    // (a) trim fits both ways, curve sense stated
    let case_a = triangle_at(
        short,
        |nodes, fin| {
            let poles = [[0.0001, 0.0, 0.0], [0.0, 0.0, 0.0]];
            nodes
                .edge_within(220, fin, 75, 0.002)
                .nurbs_curve(70, 71, 1, &poles, &[0.0, 1.0], &[2, 2])
                .trimmed_curve(75, 70, [poles[0], poles[1]], [0.0, 1.0]);
        },
        |_| {},
    );
    check("a", &case_a, Some([0.0, 1.0]), None, Forward, &[]);

    // (b) and (c) via a curve on EDGE.curve cannot omit a '+'/'-' sense byte
    // (Graph::trimmed_curve requires common_header), so those cases are checked
    // both directly in cadmpeg-parasolid::xt::project::tests::a_stated_direction_stands_where_both_directions_fit
    // and below via a null EDGE.curve whose spatial curve lives on FIN.curve (sense == None).
    let case_b_fin = triangle_at(
        short,
        |nodes, fin| {
            let poles = [[0.0001, 0.0, 0.0], [0.0, 0.0, 0.0]];
            nodes
                .byte_at(18, 0)
                .byte_at(19, 75)
                .tolerant_edge(220, fin, 0.002)
                .nurbs_curve(70, 71, 1, &poles, &[0.0, 1.0], &[2, 2])
                .trimmed_curve(75, 70, [poles[0], poles[1]], [0.0, 1.0]);
        },
        |_| {},
    );
    check("b-fin", &case_b_fin, Some([0.0, 1.0]), None, Reversed, &[]);

    let case_c_fin = triangle_at(
        short,
        |nodes, fin| {
            let poles = [[0.00005, 0.0001, 0.0], [0.00005, -0.0001, 0.0]];
            nodes
                .byte_at(18, 0)
                .byte_at(19, 75)
                .tolerant_edge(220, fin, 0.002)
                .nurbs_curve(70, 71, 1, &poles, &[0.0, 1.0], &[2, 2])
                .trimmed_curve(75, 70, [poles[0], poles[1]], [0.0, 1.0]);
        },
        |_| {},
    );
    check("c-fin", &case_c_fin, Some([0.0, 1.0]), None, Forward, &[]);

    // (d) trim fits only in reverse
    let case_d = triangle_at(
        one_m,
        |nodes, fin| {
            let poles = [[1.0, 0.0, 0.0], [0.0, 0.0, 0.0]];
            nodes
                .edge(220, fin, 75)
                .nurbs_curve(70, 71, 1, &poles, &[0.0, 1.0], &[2, 2])
                .trimmed_curve(75, 70, [poles[0], poles[1]], [0.0, 1.0]);
        },
        |_| {},
    );
    check("d", &case_d, Some([0.0, 1.0]), None, Reversed, &[]);

    // (off-chart) stated trim misses on open degree-1 intersection chart over two analytic supports
    let on_circle = |degrees: f64| {
        let angle = degrees.to_radians();
        [0.004 * angle.cos(), 0.004 * angle.sin(), 0.0]
    };
    let chart_pts = [on_circle(0.0), on_circle(80.0), on_circle(90.0)];
    let chord = [
        chart_pts[1][0] - chart_pts[0][0],
        chart_pts[1][1] - chart_pts[0][1],
    ];
    let chord_len_sq = chord[0] * chord[0] + chord[1] * chord[1];
    let chord_len = chord_len_sq.sqrt();
    let v_start = on_circle(20.0);
    let v_end = on_circle(60.0);
    let t_of = |v: [f64; 3]| {
        ((v[0] - chart_pts[0][0]) * chord[0] + (v[1] - chart_pts[0][1]) * chord[1]) / chord_len_sq
            * chord_len
    };
    let stated_off_chart = [t_of(v_start), t_of(v_end)];
    let case_off_chart = triangle_at(
        [[v_start[0], v_start[1]], [v_end[0], v_end[1]], [0.0, 0.010]],
        |nodes, fin| {
            nodes
                .cylinder(110, [0.0; 3], [0.0, 0.0, 1.0], 0.004, [1.0, 0.0, 0.0])
                .chart(111, (0.0, 1.0), 1.0e-9, &chart_pts)
                .limit(112, b'L', chart_pts[0])
                .limit(113, b'L', chart_pts[2])
                .intersection(70, [110, 100], 111, (112, 113))
                .trimmed_curve(75, 70, [v_start, v_end], stated_off_chart)
                .edge(220, fin, 75);
        },
        |_| {},
    );
    check(
        "off-chart",
        &case_off_chart,
        Some(stated_off_chart),
        None,
        Forward,
        &[XtLossCode::TopologyEdgeIntervalOffChart],
    );

    // (e1) no trim, non-periodic B-curve, domain fits forward (both ways, sense stated), vertices interior
    let case_e1 = triangle_at(
        short,
        |nodes, fin| {
            let poles = [[0.0002, 0.0, 0.0], [-0.0001, 0.0, 0.0]];
            nodes.edge_within(220, fin, 70, 0.002).nurbs_curve(
                70,
                71,
                1,
                &poles,
                &[0.0, 1.0],
                &[2, 2],
            );
        },
        |_| {},
    );
    check(
        "e1",
        &case_e1,
        Some([1.0 / 3.0, 2.0 / 3.0]),
        Some(Exactness::Derived),
        Reversed,
        &[],
    );

    // (e2) via EDGE.curve cannot omit a '+'/'-' sense byte (compact_tail_references
    // calls common_header), so this row is checked directly in
    // cadmpeg-parasolid::xt::project::tests::a_stated_direction_stands_where_both_directions_fit
    // and below via a null EDGE.curve whose untrimmed spatial B_CURVE lives on FIN.curve.
    let case_e2_fin = triangle_at(
        short,
        |nodes, fin| {
            let poles = [[0.0001, 0.0, 0.0], [0.0, 0.0, 0.0]];
            nodes
                .byte_at(18, 0)
                .byte_at(19, 70)
                .tolerant_edge(220, fin, 0.002)
                .nurbs_curve(70, 71, 1, &poles, &[0.0, 1.0], &[2, 2]);
        },
        |_| {},
    );
    check(
        "e2-fin",
        &case_e2_fin,
        Some([0.0, 1.0]),
        Some(Exactness::Derived),
        Reversed,
        &[],
    );

    // (f) no trim, domain fits only in reverse (even when curve passes start twice within 0.01 mm)
    let case_f = triangle_at(
        ten_mm,
        |nodes, fin| {
            let poles = [
                [0.010, 0.0, 0.0],
                [0.0, 0.0, 0.000_000_5],
                [0.005, 0.005, 0.0],
                [0.0, 0.0, -0.000_000_5],
            ];
            nodes.edge(220, fin, 70).nurbs_curve(
                70,
                71,
                1,
                &poles,
                &[0.0, 1.0, 2.0, 3.0],
                &[2, 1, 1, 2],
            );
        },
        |_| {},
    );
    check(
        "f",
        &case_f,
        Some([0.0, 3.0]),
        Some(Exactness::Derived),
        Reversed,
        &[],
    );

    // (e-poly) no trim, open degree-1 B-curve, domain misses, polyline vertex range succeeds
    let case_e_poly = triangle_at(
        ten_mm,
        |nodes, fin| {
            let poles = [
                [-0.010, 0.0, 0.0],
                [0.0, 0.0, 0.0],
                [0.010, 0.0, 0.0],
                [0.020, 0.0, 0.0],
            ];
            nodes.edge(220, fin, 70).nurbs_curve(
                70,
                71,
                1,
                &poles,
                &[0.0, 1.0, 2.0, 3.0],
                &[2, 1, 1, 2],
            );
        },
        |_| {},
    );
    check(
        "e-poly",
        &case_e_poly,
        Some([1.0, 2.0]),
        Some(Exactness::Derived),
        Forward,
        &[],
    );

    // (g1) no trim, non-periodic B-curve, domain fits forward, passes start twice within allowance
    let case_g1 = triangle_at(
        ten_mm,
        |nodes, fin| {
            let poles = [
                [0.0, 0.0, 0.000_002],
                [0.005, 0.005, 0.0],
                [0.0, 0.0, -0.000_002],
                [0.010, 0.0, 0.0],
            ];
            nodes.edge(220, fin, 70).nurbs_curve(
                70,
                71,
                1,
                &poles,
                &[0.0, 1.0, 2.0, 3.0],
                &[2, 1, 1, 2],
            );
        },
        |_| {},
    );
    check(
        "g1",
        &case_g1,
        None,
        None,
        Forward,
        &[XtLossCode::TopologyEdgeIntervalUnresolved],
    );

    // (g2) no trim, non-periodic B-curve, domain misses, passes start twice within allowance
    let case_g2 = triangle_at(
        ten_mm,
        |nodes, fin| {
            let poles = [
                [-0.010, 0.0, 0.0],
                [0.0, 0.0, 0.000_002],
                [0.005, 0.005, 0.0],
                [0.0, 0.0, -0.000_002],
                [0.010, 0.0, 0.0],
            ];
            nodes.edge(220, fin, 70).nurbs_curve(
                70,
                71,
                1,
                &poles,
                &[0.0, 1.0, 2.0, 3.0, 4.0],
                &[2, 1, 1, 1, 2],
            );
        },
        |_| {},
    );
    check(
        "g2",
        &case_g2,
        None,
        None,
        Forward,
        &[XtLossCode::TopologyEdgeIntervalUnresolved],
    );

    // (closed-poly) closed non-periodic degree-1 B-curve, no trim, interior vertices
    let case_closed_poly = triangle_at(
        [[0.005, 0.0], [0.0075, 0.005], [0.0, 0.010]],
        |nodes, fin| {
            let poles = [
                [0.0, 0.0, 0.0],
                [0.010, 0.0, 0.0],
                [0.005, 0.010, 0.0],
                [0.0, 0.0, 0.0],
            ];
            nodes.edge(220, fin, 70).nurbs_curve(
                70,
                71,
                1,
                &poles,
                &[0.0, 1.0, 2.0, 3.0],
                &[2, 1, 1, 2],
            );
        },
        |_| {},
    );
    check(
        "closed-poly",
        &case_closed_poly,
        Some([0.5, 1.5]),
        Some(Exactness::Derived),
        Forward,
        &[],
    );

    // (two-runs-exact) open degree-1, passes start at 0 mm and 0.005 mm, no trim
    let case_two_runs_exact = triangle_at(
        ten_mm,
        |nodes, fin| {
            let poles = [
                [-0.010, 0.0, 0.0],
                [0.0, 0.0, 0.0],
                [0.005, 0.005, 0.0],
                [0.0, 0.0, 0.000_005],
                [0.010, 0.0, 0.0],
            ];
            nodes.edge(220, fin, 70).nurbs_curve(
                70,
                71,
                1,
                &poles,
                &[0.0, 1.0, 2.0, 3.0, 4.0],
                &[2, 1, 1, 1, 2],
            );
        },
        |_| {},
    );
    check(
        "two-runs-exact",
        &case_two_runs_exact,
        Some([1.0, 4.0]),
        Some(Exactness::Derived),
        Forward,
        &[],
    );

    // (h1) trim misses, non-periodic B-curve, domain fits forward, vertices give interior range
    let case_h1 = triangle_at(
        ten_mm,
        |nodes, fin| {
            let poles = [
                [-0.001, 0.0, 0.0],
                [0.0, 0.0, 0.0],
                [0.005, 0.005, 0.0],
                [0.010, 0.0, 0.0],
                [0.011, 0.0, 0.0],
            ];
            nodes
                .edge_within(220, fin, 75, 0.002)
                .nurbs_curve(
                    70,
                    71,
                    1,
                    &poles,
                    &[0.0, 1.0, 2.0, 3.0, 4.0],
                    &[2, 1, 1, 1, 2],
                )
                .trimmed_curve(75, 70, [poles[0], poles[2]], [0.0, 2.0]);
        },
        |_| {},
    );
    check(
        "h1",
        &case_h1,
        Some([1.0, 3.0]),
        Some(Exactness::Derived),
        Forward,
        &[XtLossCode::TopologyEdgeIntervalReanchored],
    );

    // (h2) trim misses, non-periodic B-curve, domain fits only in reverse
    let case_h2 = triangle_at(
        ten_mm,
        |nodes, fin| {
            let poles = [[0.010, 0.0, 0.0], [0.005, 0.005, 0.0], [0.0, 0.0, 0.0]];
            nodes
                .edge(220, fin, 75)
                .nurbs_curve(70, 71, 1, &poles, &[0.0, 1.0, 2.0], &[2, 1, 2])
                .trimmed_curve(75, 70, [poles[0], poles[1]], [0.0, 1.0]);
        },
        |_| {},
    );
    check(
        "h2",
        &case_h2,
        Some([0.0, 2.0]),
        Some(Exactness::Derived),
        Reversed,
        &[XtLossCode::TopologyEdgeIntervalReanchored],
    );

    // (h3) trim misses, degree-1 open B-curve, domain misses, polyline vertex range succeeds
    let case_h3 = triangle_at(
        ten_mm,
        |nodes, fin| {
            let poles = [
                [-0.010, 0.0, 0.0],
                [0.0, 0.0, 0.0],
                [0.010, 0.0, 0.0],
                [0.020, 0.0, 0.0],
            ];
            nodes
                .edge(220, fin, 75)
                .nurbs_curve(70, 71, 1, &poles, &[0.0, 1.0, 2.0, 3.0], &[2, 1, 1, 2])
                .trimmed_curve(75, 70, [poles[0], poles[1]], [0.0, 0.5]);
        },
        |_| {},
    );
    check(
        "h3",
        &case_h3,
        Some([1.0, 2.0]),
        Some(Exactness::Derived),
        Forward,
        &[XtLossCode::TopologyEdgeIntervalReanchored],
    );

    // (h4) trim misses, non-periodic degree-2 B-curve, domain misses, vertex_range_nurbs succeeds
    let case_h4 = triangle_at(
        ten_mm,
        |nodes, fin| {
            let poles = [[-0.010, 0.0, 0.0], [0.005, 0.0, 0.0], [0.020, 0.0, 0.0]];
            nodes
                .edge(220, fin, 75)
                .nurbs_curve(70, 71, 2, &poles, &[0.0, 1.0], &[3, 3])
                .trimmed_curve(75, 70, [poles[0], poles[1]], [0.0, 0.5]);
        },
        |_| {},
    );
    check(
        "h4",
        &case_h4,
        Some([1.0 / 3.0, 2.0 / 3.0]),
        Some(Exactness::Derived),
        Forward,
        &[XtLossCode::TopologyEdgeIntervalReanchored],
    );

    // (h5) trim misses, circle, conic_edge_range succeeds
    let case_h5 = triangle_at(
        circle_corners,
        |nodes, fin| {
            nodes
                .edge(220, fin, 75)
                .circle(70, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 0.010)
                .trimmed_curve(75, 70, [[0.010, 0.0, 0.0], [-0.010, 0.0, 0.0]], [0.0, PI]);
        },
        |_| {},
    );
    check(
        "h5",
        &case_h5,
        Some([0.0, FRAC_PI_2]),
        Some(Exactness::Derived),
        Forward,
        &[XtLossCode::TopologyEdgeIntervalReanchored],
    );

    // (i1) trim misses, vertices give none, domain fits forward
    let case_i1 = triangle_at(
        one_m,
        |nodes, fin| {
            let poles = [
                [0.0, 0.0, 2.0e-6],
                [0.0, 1.0, 0.0],
                [0.0, 0.0, -2.0e-6],
                [1.0, 0.0, 0.0],
            ];
            nodes
                .edge(220, fin, 75)
                .nurbs_curve(70, 71, 1, &poles, &[0.0, 1.0, 2.0, 3.0], &[2, 1, 1, 2])
                .trimmed_curve(75, 70, [poles[0], poles[1]], [0.0, 1.0]);
        },
        |_| {},
    );
    check(
        "i1",
        &case_i1,
        Some([0.0, 3.0]),
        Some(Exactness::Derived),
        Forward,
        &[XtLossCode::TopologyEdgeIntervalReanchored],
    );

    // (i2) trim misses, vertices give none, domain fits only in reverse
    let case_i2 = triangle_at(
        ten_mm,
        |nodes, fin| {
            let poles = [
                [0.010, 0.0, 0.0],
                [0.0, 0.0, 0.000_000_5],
                [0.005, 0.005, 0.0],
                [0.0, 0.0, -0.000_000_5],
            ];
            nodes
                .edge(220, fin, 75)
                .nurbs_curve(70, 71, 1, &poles, &[0.0, 1.0, 2.0, 3.0], &[2, 1, 1, 2])
                .trimmed_curve(75, 70, [poles[0], poles[2]], [0.0, 2.0]);
        },
        |_| {},
    );
    check(
        "i2",
        &case_i2,
        Some([0.0, 3.0]),
        Some(Exactness::Derived),
        Reversed,
        &[XtLossCode::TopologyEdgeIntervalReanchored],
    );

    // (j-ok) circle without trim, vertices on curve
    let case_j_ok = triangle_at(
        circle_corners,
        |nodes, fin| {
            nodes
                .edge(220, fin, 70)
                .circle(70, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 0.010);
        },
        |_| {},
    );
    check(
        "j-ok",
        &case_j_ok,
        Some([0.0, FRAC_PI_2]),
        Some(Exactness::Derived),
        Forward,
        &[],
    );

    // (j-fail) circle without trim, vertex off curve
    let case_j_fail = triangle_at(
        [[0.010, 0.0], [0.0, 0.011], [-0.010, 0.0]],
        |nodes, fin| {
            nodes
                .edge(220, fin, 70)
                .circle(70, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 0.010);
        },
        |_| {},
    );
    check(
        "j-fail",
        &case_j_fail,
        None,
        None,
        Forward,
        &[XtLossCode::TopologyEdgeIntervalUnresolved],
    );

    // (k) line without trim
    let case_k = triangle_at(
        one_m,
        |nodes, fin| {
            nodes.edge(220, fin, 70).line(70, [0.0; 3], [1.0, 0.0, 0.0]);
        },
        |_| {},
    );
    check("k", &case_k, None, None, Forward, &[]);

    // (l-nonring) periodic B-curve without trim, not a ring
    let case_l_nonring = triangle_at(
        circle_corners,
        |nodes, fin| {
            let poles = [
                [0.01, 0.0, 0.0],
                [0.0, 0.01, 0.0],
                [-0.01, 0.0, 0.0],
                [0.0, -0.01, 0.0],
                [0.01, 0.0, 0.0],
            ];
            nodes.edge(220, fin, 70).nurbs_curve(
                70,
                71,
                1,
                &poles,
                &[0.0, 1.0, 2.0, 3.0, 4.0],
                &[2, 1, 1, 1, 2],
            );
        },
        mark_first_bcurve_periodic,
    );
    check(
        "l-nonring",
        &case_l_nonring,
        None,
        None,
        Forward,
        &[XtLossCode::TopologyEdgeIntervalUnresolved],
    );

    // (m-no-curve-trimmed) empty INTERSECTION under a TRIMMED_CURVE
    let case_m_no_curve_trimmed = triangle_at(
        one_m,
        |nodes, fin| {
            nodes
                .edge(220, fin, 75)
                .intersection(70, [1, 1], 1, (1, 1))
                .trimmed_curve(75, 70, [[0.0; 3], [1.0, 0.0, 0.0]], [0.0, 0.001]);
        },
        |_| {},
    );
    check(
        "m-no-curve-trimmed",
        &case_m_no_curve_trimmed,
        None,
        None,
        Forward,
        &[XtLossCode::TopologyEdgeIntervalCurveAbsent],
    );

    // (m-no-curve-pcurve-trimmed) TRIMMED_CURVE over an unsupported planar B-curve:
    // trim_ranges binds it, no 3D curve lifts, so curve is None while a trim is stated.
    let case_m_no_curve_pcurve_trimmed = triangle_at(
        one_m,
        |nodes, fin| {
            nodes
                .edge(220, fin, 75)
                .planar_nurbs_curve(80, 81, 1, &[ORIGIN, RIGHT], &[0.0, 1.0], &[2, 2])
                .trimmed_curve(75, 80, [[0.0; 3], [1.0, 0.0, 0.0]], [0.0, 1.0]);
        },
        |_| {},
    );
    check(
        "m-no-curve-pcurve-trimmed",
        &case_m_no_curve_pcurve_trimmed,
        None,
        None,
        Forward,
        &[XtLossCode::TopologyEdgeIntervalCurveAbsent],
    );

    // (m-no-curve-untrimmed) edge with null curve and no TRIMMED_CURVE
    let case_m_no_curve_untrimmed = triangle_at(
        one_m,
        |nodes, fin| {
            nodes.edge(220, fin, 1);
        },
        |_| {},
    );
    check(
        "m-no-curve-untrimmed",
        &case_m_no_curve_untrimmed,
        None,
        None,
        Forward,
        &[],
    );

    // (m-trim-unbound) periodic B-curve with trim outside knot domain
    let case_m_trim_unbound = triangle_at(
        circle_corners,
        |nodes, fin| {
            let poles = [
                [0.01, 0.0, 0.0],
                [0.0, 0.01, 0.0],
                [-0.01, 0.0, 0.0],
                [0.0, -0.01, 0.0],
                [0.01, 0.0, 0.0],
            ];
            nodes
                .edge(220, fin, 75)
                .nurbs_curve(
                    70,
                    71,
                    1,
                    &poles,
                    &[0.0, 1.0, 2.0, 3.0, 4.0],
                    &[2, 1, 1, 1, 2],
                )
                .trimmed_curve(75, 70, [[0.01, 0.0, 0.0], [0.0, 0.01, 0.0]], [0.0, 10.0]);
        },
        mark_first_bcurve_periodic,
    );
    check(
        "m-trim-unbound",
        &case_m_trim_unbound,
        None,
        None,
        Forward,
        &[XtLossCode::TopologyEdgeIntervalDropped],
    );

    // (m-trim-missed) line with trim missing vertices
    let case_m_trim_missed = triangle_at(
        one_m,
        |nodes, fin| {
            nodes
                .edge(220, fin, 75)
                .line(70, [0.0; 3], [1.0, 0.0, 0.0])
                .trimmed_curve(75, 70, [[0.0; 3], [0.5, 0.0, 0.0]], [0.0, 0.5]);
        },
        |_| {},
    );
    check(
        "m-trim-missed",
        &case_m_trim_missed,
        None,
        None,
        Forward,
        &[XtLossCode::TopologyEdgeIntervalDropped],
    );

    // (m-trim-missed-nurbs) non-periodic B-curve with missed trim, missed domain, and double pass
    let case_m_trim_missed_nurbs = triangle_at(
        ten_mm,
        |nodes, fin| {
            let poles = [
                [-0.010, 0.0, 0.0],
                [0.0, 0.0, 0.000_002],
                [0.005, 0.005, 0.0],
                [0.0, 0.0, -0.000_002],
                [0.010, 0.0, 0.0],
            ];
            nodes
                .edge(220, fin, 75)
                .nurbs_curve(
                    70,
                    71,
                    1,
                    &poles,
                    &[0.0, 1.0, 2.0, 3.0, 4.0],
                    &[2, 1, 1, 1, 2],
                )
                .trimmed_curve(75, 70, [poles[0], poles[2]], [0.0, 2.0]);
        },
        |_| {},
    );
    check(
        "m-trim-missed-nurbs",
        &case_m_trim_missed_nurbs,
        None,
        None,
        Forward,
        &[XtLossCode::TopologyEdgeIntervalDropped],
    );

    // (l-ring) periodic B-curve without trim, vertexless ring on sheet face loop
    check_case(
        "l-ring",
        &sheet_ring_periodic(false),
        &Expected {
            edge: "#40",
            coedge: None,
            range: Some([0.0, 4.0]),
            exactness: Some(Exactness::Derived),
            sense: None,
            losses: &[],
        },
        &mut failures,
    );

    // (l-ring-trim) periodic B-curve with unbound trim, vertexless ring on sheet face loop
    check_case(
        "l-ring-trim",
        &sheet_ring_periodic(true),
        &Expected {
            edge: "#40",
            coedge: None,
            range: Some([0.0, 4.0]),
            exactness: Some(Exactness::Derived),
            sense: None,
            losses: &[XtLossCode::TopologyEdgeIntervalReanchored],
        },
        &mut failures,
    );
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
