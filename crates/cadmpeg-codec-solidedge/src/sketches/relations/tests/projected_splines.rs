// SPDX-License-Identifier: Apache-2.0
//! Links and relations to the spline that a topology proxy embeds (§5.5).
#![allow(clippy::unwrap_used)]

use super::projected::{
    assumed_uses, keypoint_body, point_on_body, reading, related, relation, symmetric_body,
    witness, Reading, PROXY, PROXY_ID, TANGENT,
};
use super::projected_dimensions::{
    assert_witness_point, dimension, distance, split, steep, CURRENT, CURVE, DIM, FIRST,
    HORIZONTAL, LINEAR, SECOND,
};
use super::projected_links::{
    count, line, link_record, losses, offset_record, row, sketch, stated, tagged_line, Member,
    Stated, LINE_MARKER, LINK, LINK_2D, OFFSET, OFFSET_FORMS,
};
use super::*;
use crate::loss::SolidEdgeLossCode;
use crate::test_support::shorter_relations::{numbered_point_on, numbered_points, plain_pair};
use crate::test_support::{spline_body, spline_curve};
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, EntityForm};
use cadmpeg_ir::design::selection::{Picks, Witness};
use cadmpeg_ir::geometry::InlineCurve;
use cadmpeg_ir::scalar::FinitePoint3;

const SPLINE: &str = "CLSID_JBspCurve2d";
const SPLINE_MARKER: [u8; 19] = [
    0x02, 0x00, 0x43, 0x83, 0x94, 0xE1, 0xD3, 0xCD, 0x11, 0x8A, 0xEA, 0x08, 0x00, 0x36, 0x01, 0xB4,
    0x4A, 0x00, 0x00,
];
const CIRCLE_MARKER: [u8; 19] = [
    0x02, 0x80, 0xD2, 0x2A, 0x90, 0xE1, 0xD3, 0xCD, 0x11, 0x8A, 0xEA, 0x08, 0x00, 0x36, 0x01, 0xB4,
    0x4A, 0x00, 0x00,
];
const EDGE_TAG: [u8; 5] = [0xC8, 0x02, 0x93, 0x42, 0x02];
const TAGS: [[u8; 5]; 5] = [
    EDGE_TAG,
    [0xC8, 0x0B, 0x93, 0x07, 0x00],
    [0xC8, 0x0B, 0x93, 0x05, 0x00],
    [0xC8, 0x0B, 0x93, 0x03, 0x00],
    [0xC8, 0x0B, 0x93, 0x09, 0x00],
];

/// A clamped spline of degree 2, in metres, without symmetry.
const POLES: [[f64; 2]; 4] = [[0.0, 0.0], [0.01, 0.02], [0.03, 0.02], [0.05, -0.01]];
const KNOTS: [(u32, f64); 3] = [(3, 0.0), (1, 0.4), (3, 1.0)];
/// A linked curve kind that §5.5 gives no meaning.
const OTHER_KIND: u32 = 6;

fn saved(poles: &[[f64; 2]], knots: &[(u32, f64)]) -> Member {
    (200, SPLINE, spline_body(poles, knots))
}

/// The marker of a spline and its body. The two words before the pole count are
/// not those of the sketch spline.
fn embedded() -> Vec<u8> {
    let mut body = spline_curve(&POLES, &KNOTS);
    body[..4].copy_from_slice(&1_u32.to_le_bytes());
    body[4..8].copy_from_slice(&0x8000_0003_u32.to_le_bytes());
    [SPLINE_MARKER.to_vec(), body].concat()
}

/// A proxy with the tag `header`, then `content` as its last bytes.
fn proxy(header: [u8; 5], content: &[u8]) -> Vec<u8> {
    let mut body = make_g2d_proxy(header, &[], &[], None);
    body.extend_from_slice(content);
    body
}

/// The sketch curve and the proxy 400 in an offset record at distance zero.
fn projected(curve: Member, proxy: Vec<u8>) -> DecodeResult {
    let record = offset_record(OFFSET_FORMS[0], &[(PROXY_ID, 200)], 0.0, 1);
    sketch(vec![curve], vec![(PROXY_ID, PROXY, proxy)], OFFSET, record)
}

fn linked(curve: Member, proxy: Member, class: &'static str, kind: u32) -> DecodeResult {
    let record = link_record(26, PROXY_ID, 200, kind);
    sketch(vec![curve], vec![proxy], class, record)
}

fn polynomial(result: &DecodeResult) -> usize {
    count(result, SolidEdgeLossCode::SketchPolynomialAssumed)
}

/// The poles, in millimetres, of the one spline of `witness`.
fn assert_witness_poles(witness: &Witness) {
    let [InlineCurve::Nurbs(curve)] = witness.curves.as_slice() else {
        panic!("expected one spline, got {:?}", witness.curves);
    };
    assert_eq!(curve.degree(), 2);
    assert_eq!(
        curve.knots().as_slice(),
        [0.0, 0.0, 0.0, 0.4, 1.0, 1.0, 1.0]
    );
    let poles = curve.control_points();
    assert_eq!(poles.len(), POLES.len());
    for (read, stored) in poles.iter().zip(POLES) {
        let read = read.get();
        assert!((read.x - stored[0] * 1000.0).abs() < 1e-9);
        assert!((read.y - stored[1] * 1000.0).abs() < 1e-9);
        assert!(read.z.abs() < 1e-9);
    }
}

#[test]
fn each_tag_states_the_projection_of_a_spline() {
    for header in TAGS {
        for form in OFFSET_FORMS {
            let record = offset_record(form, &[(PROXY_ID, 200)], 0.0, 1);
            let result = sketch(
                vec![saved(&POLES, &KNOTS)],
                vec![(PROXY_ID, PROXY, proxy(header, &embedded()))],
                OFFSET,
                record,
            );
            let case = format!("{header:02x?}, {form:?}");
            assert_eq!(stated(&result, 200), Stated::Project, "{case}");
            assert_eq!(losses(&result), [0, 0, 0], "{case}");
            assert_eq!(assumed_uses(&result), 0, "{case}");
            assert_eq!(polynomial(&result), 1, "{case}");
        }
    }
}

#[test]
fn the_source_of_a_projected_spline_carries_the_edge_curve() {
    let result = projected(saved(&POLES, &KNOTS), proxy(EDGE_TAG, &embedded()));
    let derivation = result
        .ir()
        .design
        .sketch_entities
        .iter()
        .find_map(|entity| match &entity.definition {
            EntityDefinition::Defined { form, .. } => match form.as_ref() {
                EntityForm::Derived(derivation) => Some(derivation),
                _ => None,
            },
            EntityDefinition::Free(_) => None,
        })
        .unwrap();
    let Picks::Named(picks) = &derivation.source.picks else {
        panic!("expected named picks");
    };
    let [pick] = picks.as_slice() else {
        panic!("expected one pick");
    };
    let witness = pick.witness.as_ref().unwrap();
    assert_witness_poles(witness);
    let [start, end] = witness.endpoints.unwrap().map(FinitePoint3::get);
    assert!(start.x.hypot(start.y) < 1e-9);
    assert!((end.x - 50.0).hypot(end.y + 10.0) < 1e-9);
}

#[test]
fn a_spline_in_the_reversed_direction_is_the_projection() {
    let mut reversed = POLES;
    reversed.reverse();
    // The same curve in [0, 1] and in [-1, 0].
    for knots in [
        [(3, 0.0), (1, 0.6), (3, 1.0)],
        [(3, -1.0), (1, -0.4), (3, 0.0)],
    ] {
        let result = projected(saved(&reversed, &knots), proxy(EDGE_TAG, &embedded()));
        assert_eq!(stated(&result, 200), Stated::Project, "{knots:?}");
        assert_eq!(losses(&result), [0, 0, 0], "{knots:?}");
    }
    // Reversed poles with the knots of the other direction are another curve.
    let result = projected(saved(&reversed, &KNOTS), proxy(EDGE_TAG, &embedded()));
    assert_eq!(stated(&result, 200), Stated::Free);
    assert_eq!(losses(&result), [0, 1, 0]);
}

#[test]
fn a_link_states_the_projection_of_a_spline_with_an_assumed_kind() {
    // The last case has the older name of the proxy class.
    for (class, proxy_class) in [
        (LINK, PROXY),
        (LINK_2D, PROXY),
        (LINK, "TopologyProxyObject"),
    ] {
        for (kind, expected, unread) in [
            (OTHER_KIND, Stated::Project, 0),
            (1, Stated::Free, 1),
            (4, Stated::Free, 1),
            (5, Stated::Free, 1),
        ] {
            let source = (PROXY_ID, proxy_class, proxy(EDGE_TAG, &embedded()));
            let result = linked(saved(&POLES, &KNOTS), source, class, kind);
            let case = format!("{class}, {proxy_class}, {kind}");
            assert_eq!(stated(&result, 200), expected, "{case}");
            assert_eq!(losses(&result), [unread, 0, 0], "{case}");
            assert_eq!(assumed_uses(&result), 1 - unread, "{case}");
        }
    }
}

#[test]
fn an_unknown_link_kind_needs_a_spline_on_both_sides() {
    for curve in [saved(&POLES, &KNOTS), line(200, row(0))] {
        let class = curve.1;
        let source = tagged_line([0xC8, 0x02, 0x93, 0x46, 0x02]);
        let result = linked(curve, source, LINK, OTHER_KIND);
        assert_eq!(stated(&result, 200), Stated::Free, "{class}");
        assert_eq!(losses(&result), [1, 0, 0], "{class}");
    }
}

#[test]
fn a_spline_with_one_other_pole_disagrees() {
    let mut poles = POLES;
    poles[1][1] += 0.0001;
    let source = || proxy(EDGE_TAG, &embedded());
    for result in [
        projected(saved(&poles, &KNOTS), source()),
        linked(
            saved(&poles, &KNOTS),
            (PROXY_ID, PROXY, source()),
            LINK,
            OTHER_KIND,
        ),
    ] {
        assert_eq!(stated(&result, 200), Stated::Free);
        assert_eq!(losses(&result), [0, 1, 0]);
        assert_eq!(assumed_uses(&result), 0);
    }
}

#[test]
fn a_spline_with_other_knots_is_unread() {
    let shorter = [[0.0, 0.0], [0.01, 0.02], [0.03, 0.02]];
    for (name, curve) in [
        (
            "another inner knot",
            saved(&POLES, &[(3, 0.0), (1, 0.5), (3, 1.0)]),
        ),
        (
            "another range",
            saved(&POLES, &[(3, 0.0), (1, 0.4), (3, 0.9)]),
        ),
        ("fewer knots", saved(&shorter, &[(3, 0.0), (3, 1.0)])),
    ] {
        let result = projected(curve, proxy(EDGE_TAG, &embedded()));
        assert_eq!(stated(&result, 200), Stated::Free, "{name}");
        assert_eq!(losses(&result), [1, 0, 0], "{name}");
    }
}

#[test]
fn an_offset_of_a_projected_spline_is_unread() {
    let raised = POLES.map(|[x, y]| [x, y + 0.002]);
    let record = offset_record(OFFSET_FORMS[0], &[(PROXY_ID, 200)], 0.002, 1);
    let result = sketch(
        vec![saved(&raised, &KNOTS)],
        vec![(PROXY_ID, PROXY, proxy(EDGE_TAG, &embedded()))],
        OFFSET,
        record,
    );
    assert_eq!(stated(&result, 200), Stated::Free);
    assert_eq!(losses(&result), [1, 0, 0]);
}

#[test]
fn a_proxy_without_one_complete_spline_is_unread() {
    let whole = embedded();
    // The pole count follows the marker and two words.
    let with_count = |poles: u32| {
        let mut content = whole.clone();
        content[27..31].copy_from_slice(&poles.to_le_bytes());
        content
    };
    let and = |marker: &[u8]| [&whole[..], marker, &[0_u8; 40]].concat();
    for (name, content) in [
        ("no body", SPLINE_MARKER.to_vec()),
        ("no last byte", whole[..whole.len() - 1].to_vec()),
        ("ends in the poles", whole[..60].to_vec()),
        ("more poles than bytes", with_count(1000)),
        ("the largest pole count", with_count(u32::MAX)),
        ("no poles", with_count(0)),
        ("two splines", and(&SPLINE_MARKER)),
        ("a spline and a line", and(&LINE_MARKER)),
        ("a spline and a circle", and(&CIRCLE_MARKER)),
    ] {
        for header in [EDGE_TAG, [0xC8, 0x0B, 0x93, 0x05, 0x00]] {
            let result = projected(saved(&POLES, &KNOTS), proxy(header, &content));
            assert_eq!(stated(&result, 200), Stated::Free, "{name}");
            assert_eq!(losses(&result), [1, 0, 0], "{name}");
        }
    }
}

#[test]
fn a_line_with_a_spline_marker_beside_it_is_unread() {
    let ends: Vec<u8> = row(0)
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect();
    let alone = [&LINE_MARKER[..], &ends].concat();
    let both = [&alone[..], &embedded()].concat();
    for (content, expected, unread) in [(alone, Stated::Project, 0), (both, Stated::Free, 1)] {
        let result = projected(line(200, row(0)), proxy(EDGE_TAG, &content));
        assert_eq!(stated(&result, 200), expected);
        assert_eq!(losses(&result), [unread, 0, 0]);
    }
}

#[test]
fn the_tag_with_the_byte_nine_holds_a_line_and_a_circle() {
    let header = [0xC8, 0x0B, 0x93, 0x09, 0x00];
    let circle = (200, "CLSID_JCircle2d", circle_body(0.0, 0.0, 0.01));
    let circle_source = make_g2d_proxy(header, &CIRCLE_MARKER, &[0.0, 0.0, 0.01], None);
    for (curve, source, kind) in [
        (line(200, row(0)), tagged_line(header), 1),
        (circle, (PROXY_ID, PROXY, circle_source), 4),
    ] {
        let class = curve.1;
        let result = linked(curve, source, LINK_2D, kind);
        assert_eq!(stated(&result, 200), Stated::Project, "{class}");
        assert_eq!(losses(&result), [0, 0, 0], "{class}");
        assert_eq!(assumed_uses(&result), 0, "{class}");
    }
}

/// A line that starts at `start`, related to the point `selector` of the
/// embedded spline.
fn joined(header: [u8; 5], start: [f64; 2], selector: u32) -> DecodeResult {
    let [x, y] = start;
    related(
        vec![line(200, [x, y, x, y - 0.02])],
        (
            "CLSID_JKeyPoint2d",
            keypoint_body([(200, 0x1), (PROXY_ID, selector)]),
        ),
        proxy(header, &embedded()),
    )
}

#[test]
fn a_keypoint_joins_the_ends_of_a_projected_spline() {
    for header in TAGS {
        for (selector, end) in [(0x1, POLES[0]), (0x2, POLES[3])] {
            let result = joined(header, end, selector);
            assert_eq!(reading(&result), Reading::Stated, "{header:02x?}");
            let SketchRelation::Coincident { b, .. } = relation(&result) else {
                panic!("expected a coincident relation");
            };
            let witness = witness(b);
            assert_witness_poles(witness);
            let point = witness.point.unwrap().get();
            assert!((point.x - end[0] * 1000.0).hypot(point.y - end[1] * 1000.0) < 1e-9);
            // No sketch spline charges the assumption here.
            assert_eq!(polynomial(&result), 1, "{header:02x?}");
        }
        let other_end = joined(header, POLES[0], 0x2);
        assert_eq!(reading(&other_end), Reading::Disagrees, "{header:02x?}");
        assert_eq!(polynomial(&other_end), 0, "{header:02x?}");
        let middle = joined(header, POLES[0], 0x20);
        assert_eq!(reading(&middle), Reading::Unread, "{header:02x?}");
    }
}

/// The point of the spline at its inner knot: the point that divides the line
/// from the second pole to the third pole at the parameter 0.4.
const INNER: [f64; 2] = [0.018, 0.02];

#[test]
fn a_point_lies_on_a_projected_spline() {
    let [u, v] = INNER;
    let shorter = |len| numbered_point_on(len, (200, 0), PROXY_ID);
    for (record, off) in [
        // The extension of a spline is not known.
        (point_on_body(200, PROXY_ID, 0x1), Reading::Unread),
        (shorter(22), Reading::Disagrees),
        (shorter(26), Reading::Disagrees),
    ] {
        for (start, expected) in [([u, v], Reading::Stated), ([u, v + 0.002], off)] {
            let result = related(
                vec![line(200, [start[0], start[1], 0.04, 0.05])],
                ("CLSID_JPointOn2d", record.clone()),
                proxy(EDGE_TAG, &embedded()),
            );
            assert_eq!(reading(&result), expected, "{start:?}");
            let stated = usize::from(expected == Reading::Stated);
            assert_eq!(assumed_uses(&result), stated, "{start:?}");
            assert_eq!(polynomial(&result), stated, "{start:?}");
            if expected == Reading::Stated {
                let SketchRelation::Coincident {
                    a: Operand::Entity(_),
                    b,
                } = relation(&result)
                else {
                    panic!("expected a coincident relation");
                };
                assert_witness_poles(witness(b));
            }
        }
    }
}

#[test]
fn an_end_of_a_projected_spline_lies_on_a_sketch_line() {
    let [u, v] = POLES[3];
    for (u, expected) in [(u, Reading::Stated), (u + 0.001, Reading::Disagrees)] {
        let result = related(
            vec![line(200, [u, v - 0.02, u, v - 0.01])],
            ("CLSID_JPointOn2d", point_on_body(PROXY_ID, 200, 0x2)),
            proxy(EDGE_TAG, &embedded()),
        );
        assert_eq!(reading(&result), expected, "{u}");
        let stated = usize::from(expected == Reading::Stated);
        assert_eq!(assumed_uses(&result), stated, "{u}");
        assert_eq!(polynomial(&result), stated, "{u}");
    }
}

#[test]
fn a_point_lies_at_the_intersection_of_a_line_and_a_projected_spline() {
    let [u, v] = INNER;
    for (at, constraints) in [(v, 2), (v + 0.002, 0)] {
        let mut record = vec![0_u8; 38 - 8];
        put_u32(&mut record, 8, 200);
        put_u32(&mut record, 12, 201);
        put_u32(&mut record, 16, PROXY_ID);
        put_u32(&mut record, 34, 0x1);
        let result = related(
            vec![
                line(200, [u, at, 0.04, 0.05]),
                line(201, [u, v - 0.01, u, v + 0.01]),
            ],
            ("CLSID_JIntersect2d", record),
            proxy(EDGE_TAG, &embedded()),
        );
        assert_checks(&result);
        let stated = usize::from(constraints > 0);
        assert_eq!(result.ir().design.sketch_constraints.len(), constraints);
        assert_eq!(losses(&result), [1 - stated, 0, 0], "{at}");
        assert_eq!(assumed_uses(&result), stated, "{at}");
        assert_eq!(polynomial(&result), stated, "{at}");
    }
}

/// The projected spline leaves (0, 0) along (1, 2).
#[test]
fn a_shorter_tangent_to_a_projected_spline_is_decided_at_a_common_end() {
    for (ends, expected) in [
        ([0.0, 0.0, -0.005, -0.010], Reading::Stated),
        ([0.0, 0.0, -0.005, 0.0], Reading::Disagrees),
        ([0.0, 0.050, 0.005, 0.060], Reading::Unread),
    ] {
        for (first, second) in [(200, PROXY_ID), (PROXY_ID, 200)] {
            let result = related(
                vec![line(200, ends)],
                (TANGENT, plain_pair(first, second)),
                proxy(EDGE_TAG, &embedded()),
            );
            assert_eq!(reading(&result), expected, "{ends:?}, {first}");
            let stated = usize::from(expected == Reading::Stated);
            assert_eq!(polynomial(&result), stated, "{ends:?}, {first}");
        }
        // A record of the current length does not decide it.
        let result = related(
            vec![line(200, ends)],
            (TANGENT, pair_body(200, PROXY_ID)),
            proxy(EDGE_TAG, &embedded()),
        );
        assert_eq!(reading(&result), Reading::Unread, "{ends:?}");
    }
}

#[test]
fn a_point_number_of_a_projected_spline_is_unread() {
    for number in [0, 1, 2] {
        let result = related(
            vec![line(200, [0.0, 0.0, 0.0, -0.02])],
            (
                "CLSID_JKeyPoint2d",
                numbered_points(26, [(200, 0), (PROXY_ID, number)]),
            ),
            proxy(EDGE_TAG, &embedded()),
        );
        assert_eq!(reading(&result), Reading::Unread, "{number}");
        assert_eq!(polynomial(&result), 0, "{number}");
    }
}

#[test]
fn a_projected_spline_is_no_mirror_image() {
    let mirrored = POLES.map(|[x, y]| [x, -y]);
    let result = related(
        vec![line(201, [0.0, 0.0, 0.02, 0.0]), saved(&mirrored, &KNOTS)],
        (
            "CLSID_JSymmetric2d",
            symmetric_body(201, 200, PROXY_ID, 0x4),
        ),
        proxy(EDGE_TAG, &embedded()),
    );
    assert_eq!(reading(&result), Reading::Unread);
    assert_eq!(assumed_uses(&result), 0);
}

#[test]
fn a_record_with_one_trimmed_spline_states_no_projection() {
    let trimmed = spline_body(&POLES, &[(3, 0.0), (1, 0.5), (3, 1.0)]);
    let proxies = [PROXY_ID, 401].map(|id| (id, PROXY, proxy(EDGE_TAG, &embedded())));
    let result = sketch(
        vec![saved(&POLES, &KNOTS), (201, SPLINE, trimmed)],
        proxies.to_vec(),
        OFFSET,
        offset_record(OFFSET_FORMS[0], &[(PROXY_ID, 200), (401, 201)], 0.0, 1),
    );
    assert_eq!(stated(&result, 200), Stated::Free);
    assert_eq!(stated(&result, 201), Stated::Free);
    assert_eq!(losses(&result), [1, 0, 0]);
}

#[test]
fn a_dimension_to_the_end_of_a_projected_spline_charges_both_assumptions() {
    // The spline ends at (50, -10) mm, 30 mm along x from the start of the line.
    for (value, expected) in [(0.030, Reading::Stated), (0.031, Reading::Disagrees)] {
        let operands = [(CURVE, FIRST), (PROXY_ID, SECOND)];
        let body = dimension(CURRENT, (LINEAR, HORIZONTAL), operands, value, 0);
        let result = related(vec![steep()], (DIM, body), proxy(EDGE_TAG, &embedded()));
        assert_eq!(reading(&result), expected);
        let stated = usize::from(expected == Reading::Stated);
        assert_eq!(assumed_uses(&result), stated);
        assert_eq!(polynomial(&result), stated);
        if stated == 1 {
            let (_, length, operands) = distance(&result);
            assert!((length - 30.0).abs() < 1e-9);
            assert_witness_point(split(operands).0, [50.0, -10.0]);
        }
    }
}
