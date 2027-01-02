// SPDX-License-Identifier: Apache-2.0
//! A hole position that a perpendicular relation puts on a line (§5.5).

use super::projected::{
    assumed_uses, line_proxy, reading, relation, witness, Reading, EDGE_TAG, LINE, PERPENDICULAR,
    PROXY, PROXY_ID, RELATION, TANGENT,
};
use super::*;
use crate::test_support::shorter_relations::plain_pair;
use crate::test_support::spline_body;

const HOLE: u32 = 200;
const OTHER: u32 = 201;
const OLDER_PERPENDICULAR: &str = "Perpendicular Constraint";
const OLDER_PROXY: &str = "TopologyProxyObject";

type Curve = (&'static str, Vec<u8>);

/// A hole position at (5, `v`) mm.
fn hole(v: f64) -> Curve {
    let mut body = vec![0_u8; 48 - 8];
    put_f64(&mut body, 8, 0.005);
    put_f64(&mut body, 16, v);
    ("CLSID_JHole2d", body)
}

/// A sketch with `first` as member 200 and one relation. `other` is member 201,
/// or the topology proxy that the member list does not name.
fn sketch(first: Curve, other: Curve, (class, body): Curve) -> DecodeResult {
    let in_sketch = ![PROXY, OLDER_PROXY].contains(&other.0);
    let (other_id, members) = if in_sketch {
        (OTHER, vec![HOLE, OTHER, RELATION])
    } else {
        (PROXY_ID, vec![HOLE, RELATION])
    };
    decode(build_doc(
        &members,
        vec![
            (HOLE, first.0, first.1),
            (other_id, other.0, other.1),
            (RELATION, class, body),
        ],
    ))
}

fn assert_hole(operand: &Operand<Planar>) {
    let Operand::Entity(id) = operand else {
        panic!("expected the hole position, got {operand:?}");
    };
    assert!(id.as_str().ends_with("#200"));
}

#[test]
fn a_hole_centre_is_on_the_projected_line_of_a_perpendicular_relation() {
    // The line runs from (10, 6) mm to (20, 6) mm, so the hole is on its extension.
    for class in [PERPENDICULAR, OLDER_PERPENDICULAR] {
        for proxy in [PROXY, OLDER_PROXY] {
            for order in [[HOLE, PROXY_ID], [PROXY_ID, HOLE]] {
                for (v, expected) in [(0.006, Reading::Stated), (0.007, Reading::Disagrees)] {
                    let result = sketch(
                        hole(v),
                        (proxy, line_proxy([0.010, 0.006, 0.020, 0.006])),
                        (class, pair_body(order[0], order[1])),
                    );
                    assert_eq!(reading(&result), expected, "{class} {proxy} {order:?} {v}");
                    assert_eq!(assumed_uses(&result), 0);
                    assert!(messages(&result, "sketch.proxy-tag-assumed").is_empty());
                    if expected == Reading::Stated {
                        let SketchRelation::Coincident { a, b } = relation(&result) else {
                            panic!("expected coincident");
                        };
                        assert_hole(a);
                        assert!(witness(b).endpoints.is_some());
                    }
                }
            }
        }
    }
}

#[test]
fn a_projected_line_with_an_older_tag_charges_the_tag() {
    let mut tag = EDGE_TAG;
    tag[2] = 0x01;
    let line = [0.0, 0.006, 0.020, 0.006];
    let marker = &super::super::origin_proxy::G2D_LINE_MARKER;
    let result = sketch(
        hole(0.006),
        (PROXY, make_g2d_proxy(tag, marker, &line, None)),
        (PERPENDICULAR, pair_body(HOLE, PROXY_ID)),
    );
    assert_eq!(reading(&result), Reading::Stated);
    assert_eq!(messages(&result, "sketch.proxy-tag-assumed").len(), 1);
}

#[test]
fn a_hole_centre_is_on_the_sketch_line_of_a_perpendicular_relation() {
    for order in [[HOLE, OTHER], [OTHER, HOLE]] {
        for (v, expected) in [(0.006, Reading::Stated), (0.007, Reading::Disagrees)] {
            let result = sketch(
                hole(v),
                (LINE, line_body(0.0, 0.006, 0.020, 0.006)),
                (PERPENDICULAR, pair_body(order[0], order[1])),
            );
            assert_eq!(reading(&result), expected, "{order:?} {v}");
            if expected == Reading::Stated {
                let SketchRelation::Coincident {
                    a,
                    b: Operand::Entity(line),
                } = relation(&result)
                else {
                    panic!("expected coincident");
                };
                assert_hole(a);
                assert!(line.as_str().ends_with("#201"));
            }
        }
    }
}

#[test]
fn other_relations_of_a_hole_stay_unread() {
    let marker = &super::super::origin_proxy::G2D_CIRCLE_MARKER;
    let projected_line = || (PROXY, line_proxy([0.0, 0.006, 0.020, 0.006]));
    let projected_circle = make_g2d_proxy(EDGE_TAG, marker, &[0.005, 0.006, 0.004], None);
    let sketch_line = || (LINE, line_body(0.0, 0.006, 0.020, 0.006));
    let arc = arc_body(0.005, 0.006, 0.004, 1, 0.0, FRAC_PI_2);
    let spline = spline_body(
        &[[0.005, 0.006], [0.008, 0.008], [0.012, 0.006]],
        &[(3, 0.0), (3, 1.0)],
    );
    let mut point = vec![0_u8; 30 - 8];
    put_f64(&mut point, 10, 0.005);
    put_f64(&mut point, 18, 0.006);
    let to_proxy = || pair_body(HOLE, PROXY_ID);
    let to_sketch = || pair_body(HOLE, OTHER);
    let cases = [
        (hole(0.006), projected_line(), (TANGENT, to_proxy())),
        (
            hole(0.006),
            (PROXY, projected_circle),
            (PERPENDICULAR, to_proxy()),
        ),
        (
            hole(0.006),
            ("CLSID_JArc2d", arc),
            (PERPENDICULAR, to_sketch()),
        ),
        (
            hole(0.006),
            ("CLSID_JBspCurve2d", spline),
            (PERPENDICULAR, to_sketch()),
        ),
        (
            ("CLSID_JPoint2d", point),
            sketch_line(),
            (PERPENDICULAR, to_sketch()),
        ),
        (
            hole(0.006),
            projected_line(),
            (PERPENDICULAR, plain_pair(HOLE, PROXY_ID)),
        ),
        (
            hole(0.006),
            sketch_line(),
            (PERPENDICULAR, plain_pair(HOLE, OTHER)),
        ),
    ];
    for (index, (first, other, record)) in cases.into_iter().enumerate() {
        let result = sketch(first, other, record);
        assert_eq!(reading(&result), Reading::Unread, "case {index}");
    }
}
