// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use super::sketch_dimensions::charges;
use super::*;
use crate::loss::SolidEdgeLossCode;
use crate::test_support::{elliptical_arc_body, spline_body};
use cadmpeg_ir::design::ops::sketch::SketchEntity;

const NO_POINT: u32 = 0xFFFF_FFFF;
const WHOLE: u32 = 0x4000;

type Curve = (&'static str, Vec<u8>);

fn line() -> Curve {
    ("CLSID_JLine2d", line_body(0.001, 0.002, 0.007, 0.010))
}

fn circle() -> Curve {
    ("CLSID_JCircle2d", circle_body(0.003, 0.004, 0.010))
}

/// An arc about (3, 4) mm with radius 10 mm. Its stored start is (13, 4) mm
/// and its stored end is (3, 14) mm.
fn arc(direction: u8) -> Curve {
    (
        "CLSID_JArc2d",
        arc_body(0.003, 0.004, 0.010, direction, 0.0, FRAC_PI_2),
    )
}

fn hole() -> Curve {
    let mut body = vec![0_u8; 48 - 8];
    put_f64(&mut body, 8, 0.005);
    put_f64(&mut body, 16, 0.006);
    ("CLSID_JHole2d", body)
}

fn sketch_point() -> Curve {
    let mut body = vec![0_u8; 30 - 8];
    put_f64(&mut body, 10, 0.008);
    put_f64(&mut body, 18, 0.009);
    ("CLSID_JPoint2d", body)
}

/// An elliptical arc about (3, 4) mm with radii 10 mm and 5 mm. Its stored
/// start is (13, 4) mm and its stored end is (3, 9) mm.
fn elliptical_arc(direction: u8) -> Curve {
    (
        "CLSID_JEllipArc2d",
        elliptical_arc_body(&[0.003, 0.004, 0.010, 0.0, 0.5, 0.0, FRAC_PI_2], direction),
    )
}

/// A clamped spline of degree 2 from (1, 2) mm to (7, 3) mm.
fn spline() -> Curve {
    (
        "CLSID_JBspCurve2d",
        spline_body(
            &[[0.001, 0.002], [0.004, 0.008], [0.007, 0.003]],
            &[(3, 0.0), (3, 1.0)],
        ),
    )
}

fn fix_body(number: u32, repeated: u32, selector: u32) -> Vec<u8> {
    let mut body = vec![0_u8; 30 - 8];
    put_u32(&mut body, 8, 200);
    put_u32(&mut body, 12, number);
    put_u32(&mut body, 22, repeated);
    put_u32(&mut body, 26, selector);
    body
}

/// A sketch with the curve 200, a separate line 201 and the fix relation 300.
fn fixed((class, curve): Curve, fix: Vec<u8>) -> DecodeResult {
    decode(build_doc(
        &[200, 201, 300],
        vec![
            (200, class, curve),
            (201, "CLSID_JLine2d", line_body(0.05, 0.05, 0.06, 0.05)),
            (300, "CLSID_JFix2d", fix),
        ],
    ))
}

fn fixed_entity(result: &DecodeResult) -> &SketchEntity<Planar> {
    let design = &result.ir().design;
    let ids: Vec<_> = design
        .sketch_constraints
        .iter()
        .filter_map(|constraint| match &constraint.relation {
            SketchRelation::Fixed {
                of: Operand::Entity(id),
            } => Some(id),
            _ => None,
        })
        .collect();
    let [id] = ids[..] else {
        panic!("expected one fixed entity, found {ids:?}");
    };
    design
        .sketch_entities
        .iter()
        .find(|entity| &entity.id == id)
        .unwrap()
}

fn assert_fixed_point(result: &DecodeResult, role: Option<&DefiningRole>, (u, v): (f64, f64)) {
    assert!(!charges(result, SolidEdgeLossCode::SketchRelationsUnread));
    assert_checks(result);
    let entity = fixed_entity(result);
    assert_eq!(entity.roles.first().map(|entry| &entry.role), role);
    let Some(PlanarCurve::Point(point)) = entity.definition.solved_curve() else {
        panic!("expected a fixed point");
    };
    let point = point.get();
    assert!(
        (point.u - u).hypot(point.v - v) < 1e-9,
        "{point:?} is not ({u}, {v})"
    );
}

fn assert_unread(result: &DecodeResult) {
    assert!(charges(result, SolidEdgeLossCode::SketchRelationsUnread));
    assert!(!charges(result, SolidEdgeLossCode::SketchFixedPointAssumed));
    assert!(result.ir().design.sketch_constraints.is_empty());
    assert_eq!(result.ir().design.sketch_entities.len(), 2);
}

#[test]
fn a_fix_on_one_point_states_the_point_that_the_selector_names() {
    for (curve, number, selector, role, position) in [
        (line(), 0, 0x1, Some(DefiningRole::Start), (1.0, 2.0)),
        (line(), 1, 0x2, Some(DefiningRole::End), (7.0, 10.0)),
        (line(), 2, 0x20, None, (4.0, 6.0)),
        (circle(), 0, 0x4, Some(DefiningRole::Center), (3.0, 4.0)),
        (hole(), 0, 0x4, None, (5.0, 6.0)),
        (sketch_point(), 0, 0x4, None, (8.0, 9.0)),
        (sketch_point(), 0, 0x40, None, (8.0, 9.0)),
        (arc(1), 0, 0x4, Some(DefiningRole::Center), (3.0, 4.0)),
        (arc(1), 1, 0x1, Some(DefiningRole::Start), (13.0, 4.0)),
        (arc(1), 2, 0x2, Some(DefiningRole::End), (3.0, 14.0)),
        (arc(0), 0, 0x4, Some(DefiningRole::Center), (3.0, 4.0)),
        (arc(0), 1, 0x1, Some(DefiningRole::End), (13.0, 4.0)),
        (arc(0), 2, 0x2, Some(DefiningRole::Start), (3.0, 14.0)),
        (
            elliptical_arc(1),
            0,
            0x4,
            Some(DefiningRole::Center),
            (3.0, 4.0),
        ),
        (
            elliptical_arc(1),
            1,
            0x1,
            Some(DefiningRole::Start),
            (13.0, 4.0),
        ),
        (
            elliptical_arc(1),
            2,
            0x2,
            Some(DefiningRole::End),
            (3.0, 9.0),
        ),
        (
            elliptical_arc(0),
            1,
            0x1,
            Some(DefiningRole::End),
            (13.0, 4.0),
        ),
        (
            elliptical_arc(0),
            2,
            0x2,
            Some(DefiningRole::Start),
            (3.0, 9.0),
        ),
        (spline(), 0, 0x1, Some(DefiningRole::Start), (1.0, 2.0)),
        (spline(), 1, 0x2, Some(DefiningRole::End), (7.0, 3.0)),
    ] {
        let assumed = !matches!(
            curve.0,
            "CLSID_JLine2d" | "CLSID_JCircle2d" | "CLSID_JArc2d"
        );
        let result = fixed(curve, fix_body(number, number, selector));
        assert_fixed_point(&result, role.as_ref(), position);
        assert_eq!(
            charges(&result, SolidEdgeLossCode::SketchFixedPointAssumed),
            assumed
        );
    }
}

#[test]
fn a_point_number_with_the_whole_curve_selector_is_an_assumed_line_end() {
    for (number, role, position) in [
        (0, DefiningRole::Start, (1.0, 2.0)),
        (1, DefiningRole::End, (7.0, 10.0)),
    ] {
        let result = fixed(line(), fix_body(number, NO_POINT, WHOLE));
        assert_fixed_point(&result, Some(&role), position);
        assert!(charges(&result, SolidEdgeLossCode::SketchFixedPointAssumed));
    }
    for (curve, number) in [(line(), 2), (circle(), 0), (arc(1), 1), (hole(), 0)] {
        assert_unread(&fixed(curve, fix_body(number, NO_POINT, WHOLE)));
    }
}

#[test]
fn a_fixed_line_midpoint_stays_bound_to_its_line() {
    let result = fixed(line(), fix_body(2, 2, 0x20));
    let point = &fixed_entity(&result).id;
    let midpoints: Vec<_> = result
        .ir()
        .design
        .sketch_constraints
        .iter()
        .filter_map(|constraint| match &constraint.relation {
            SketchRelation::Midpoint {
                point,
                of: Operand::Entity(of),
            } => Some((point, of)),
            _ => None,
        })
        .collect();
    assert_eq!(midpoints.len(), 1);
    assert_eq!(midpoints[0].0, point);
    assert!(midpoints[0].1.as_str().ends_with("#200"));
}

#[test]
fn a_fixed_hole_position_is_the_hole_entity() {
    let result = fixed(hole(), fix_body(0, 0, 0x4));
    assert!(fixed_entity(&result).id.as_str().ends_with("#200"));
    assert_eq!(result.ir().design.sketch_entities.len(), 2);
}

#[test]
fn a_point_number_that_disagrees_keeps_the_fix_unread() {
    for (curve, number, repeated, selector) in [
        (line(), 0, 1, 0x1),
        (line(), 1, 0, 0x1),
        (line(), 0, NO_POINT, 0x1),
        (line(), NO_POINT, 0, 0x1),
        (line(), 0, 0, 0x2),
        (line(), 1, 1, 0x20),
        (line(), 2, 2, 0x2),
        (circle(), 1, 1, 0x4),
        (hole(), 1, 1, 0x4),
        (arc(1), 0, 0, 0x1),
        (arc(1), 1, 1, 0x2),
        (arc(0), 1, 1, 0x2),
        (arc(0), 2, 2, 0x1),
        (elliptical_arc(1), 0, 0, 0x1),
        (elliptical_arc(1), 1, 1, 0x2),
        (elliptical_arc(0), 2, 2, 0x1),
        (spline(), 0, 0, 0x2),
        (spline(), 1, 0, 0x2),
    ] {
        assert_unread(&fixed(curve, fix_body(number, repeated, selector)));
    }
}

#[test]
fn an_unknown_fix_selector_or_point_number_stays_unread() {
    for (curve, number, selector) in [
        (line(), 0, 0x8),
        (line(), 0, 0x3),
        (line(), 0, WHOLE),
        (line(), 3, 0x20),
        (circle(), 0, 0x80),
        (arc(1), 3, 0x20),
        (hole(), 0, 0x40),
        (elliptical_arc(1), 3, 0x20),
        (spline(), 0, 0x200),
        (spline(), 2, 0x200),
        (line(), NO_POINT, 0x1),
    ] {
        assert_unread(&fixed(curve, fix_body(number, number, selector)));
    }
}

#[test]
fn a_fix_with_a_byte_that_is_not_zero_before_the_repeated_number_stays_unread() {
    for (number, selector) in [(0, 0x1), (NO_POINT, WHOLE)] {
        for offset in 16..22 {
            let mut fix = fix_body(number, number, selector);
            fix[offset - 8] = 1;
            assert_unread(&fixed(line(), fix));
        }
    }
}

#[test]
fn a_fix_on_a_whole_curve_states_the_curve() {
    for curve in [
        line(),
        circle(),
        arc(1),
        arc(0),
        hole(),
        elliptical_arc(0),
        spline(),
    ] {
        let result = fixed(curve, fix_body(NO_POINT, NO_POINT, WHOLE));
        assert!(!charges(&result, SolidEdgeLossCode::SketchRelationsUnread));
        assert!(!charges(
            &result,
            SolidEdgeLossCode::SketchFixedPointAssumed
        ));
        assert_checks(&result);
        assert!(fixed_entity(&result).id.as_str().ends_with("#200"));
        assert_eq!(result.ir().design.sketch_entities.len(), 2);
        assert_eq!(result.ir().design.sketch_constraints.len(), 1);
    }
}

#[test]
fn a_point_and_a_spline_with_older_class_names_read_as_the_current_classes() {
    for ((current, body), selector, older) in [
        (sketch_point(), 0x4, "Point Object"),
        (spline(), 0x1, "BspCurve Object"),
    ] {
        let read = |class| {
            let result = fixed((class, body.clone()), fix_body(0, 0, selector));
            assert!(!charges(&result, SolidEdgeLossCode::SketchRelationsUnread));
            assert_checks(&result);
            fixed_entity(&result);
            let assumed = charges(&result, SolidEdgeLossCode::FeatureLegacyOperandsAssumed);
            (result.ir().design.sketch_entities.clone(), assumed)
        };
        let (expected, assumed) = read(current);
        assert!(!assumed);
        assert_eq!(read(older), (expected, true), "{older}");
    }
}
