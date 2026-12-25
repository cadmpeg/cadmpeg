// SPDX-License-Identifier: Apache-2.0
//! Filled Draft objects that an extrusion or a revolution takes as its profile.

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve, Sketch, SketchLoop};
use cadmpeg_ir::design::selection::{PickTarget, Picks};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::DecodeResult;

use crate::loss::FreecadLossCode;
use crate::test_support::test_archive::assert_valid_document;
use crate::FcstdCodec;

const EPS: f64 = 1e-9;

fn decode() -> DecodeResult {
    let data = include_bytes!("../../../../corpus/freecad_fcstd/fixtures/draft_profiles.FCStd");
    let decoded = FcstdCodec
        .decode(&mut Cursor::new(data.as_slice()), &DecodeOptions::default())
        .expect("the fixture decodes");
    assert_valid_document(decoded.ir());
    decoded
}

fn messages(decoded: &DecodeResult, code: FreecadLossCode) -> Vec<&str> {
    let code = code.note("").code;
    decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == code)
        .map(|loss| loss.message.as_str())
        .collect()
}

/// The regions that the step labelled `label` takes as its profile, with their
/// sketch. `None` where its profile is not stated.
fn regions<'a>(decoded: &'a DecodeResult, label: &str) -> Option<(&'a Sketch, Vec<u32>)> {
    let design = &decoded.ir().design;
    let feature = design
        .features
        .iter()
        .find(|feature| {
            feature
                .name
                .as_ref()
                .is_some_and(|name| name.as_str() == label)
        })
        .unwrap_or_else(|| panic!("{label}"));
    let picks = match &feature.definition.operation {
        FeatureOperation::Extrude(extrude) => &extrude.profile.picks,
        FeatureOperation::Revolve(revolve) => &revolve.profile.picks,
        operation => panic!("{label}: {operation:?}"),
    };
    let Picks::Named(picks) = picks else {
        return None;
    };
    let mut from = None;
    let outer = picks
        .as_slice()
        .iter()
        .map(|pick| {
            let PickTarget::SketchLoopRegion {
                sketch,
                outer,
                holes,
            } = &pick.target
            else {
                panic!("{label}: {:?}", pick.target)
            };
            assert!(holes.is_empty(), "{label}");
            from = Some(sketch);
            *outer
        })
        .collect();
    let sketch = design
        .sketches
        .iter()
        .find(|sketch| Some(&sketch.id) == from);
    Some((sketch.expect("the picked sketch"), outer))
}

/// The curves of the loop `index` of `sketch` with their ends along the loop,
/// and the area that the loop goes round.
fn walk(decoded: &DecodeResult, sketch: &Sketch, index: u32) -> (Vec<PlanarCurve>, f64) {
    let SketchLoop::Boundary(boundary) = &sketch.loops[usize::try_from(index).expect("an index")]
    else {
        panic!("a boundary")
    };
    let mut curves = Vec::new();
    let mut ends = Vec::new();
    let mut area = 0.0;
    for used in boundary {
        let entity = decoded
            .ir()
            .design
            .sketch_entities
            .iter()
            .find(|entity| entity.id == used.entity)
            .expect("the entity");
        let EntityDefinition::Free(curve) = &entity.definition else {
            panic!("{:?}", entity.definition)
        };
        let side = if used.reversed == Some(true) {
            -1.0
        } else {
            1.0
        };
        let (start, end) = match curve {
            PlanarCurve::Line { start, end } => (start.get(), end.get()),
            PlanarCurve::Arc {
                center,
                radius,
                start,
                end,
            } => {
                let turn = end.get() - start.get();
                assert!(turn > 0.0, "an arc runs counterclockwise");
                area += side * radius.get().powi(2) * (turn - turn.portable_sin_cos().0) / 2.0;
                let at = |angle: f64| {
                    let (sin, cos) = angle.portable_sin_cos();
                    Point2::new(center.u + radius.get() * cos, center.v + radius.get() * sin)
                };
                (at(start.get()), at(end.get()))
            }
            PlanarCurve::Circle { radius, .. } => {
                area += side * std::f64::consts::PI * radius.get().powi(2);
                (Point2::new(0.0, 0.0), Point2::new(0.0, 0.0))
            }
            curve => panic!("{curve:?}"),
        };
        let (start, end) = if side < 0.0 {
            (end, start)
        } else {
            (start, end)
        };
        area += (start.u * end.v - end.u * start.v) / 2.0;
        ends.push((start, end));
        curves.push(curve.clone());
    }
    for (index, (_, end)) in ends.iter().enumerate() {
        let (next, _) = ends[(index + 1) % ends.len()];
        assert!((end.u - next.u).hypot(end.v - next.v) < EPS, "{ends:?}");
    }
    (curves, area.abs())
}

#[test]
fn a_filled_draft_object_is_the_sketch_of_the_step_that_takes_it() {
    let decoded = decode();
    let pi = std::f64::consts::PI;
    let rounded = 12.0 * 7.0 - (4.0 - pi) * 4.0;
    let hexagon = 1.5 * 3.0_f64.sqrt() * 25.0;
    for (label, lines, arcs, circles, area) in [
        ("OnRectangle", 4, 0, 0, 84.0),
        ("OnCircle", 0, 0, 1, 25.0 * pi),
        ("OnRounded", 4, 4, 0, rounded),
        ("OnClockwise", 4, 4, 0, rounded),
        ("Turned", 4, 0, 0, 21.0),
        ("Pad", 6, 0, 0, hexagon),
    ] {
        let (sketch, outer) = regions(&decoded, label).unwrap_or_else(|| panic!("{label}"));
        assert_eq!(outer, [0], "{label}");
        let (curves, found) = walk(&decoded, sketch, 0);
        let count = |matches: fn(&PlanarCurve) -> bool| {
            curves.iter().filter(|curve| matches(curve)).count()
        };
        assert_eq!(
            [
                count(|curve| matches!(curve, PlanarCurve::Line { .. })),
                count(|curve| matches!(curve, PlanarCurve::Arc { .. })),
                count(|curve| matches!(curve, PlanarCurve::Circle { .. })),
            ],
            [lines, arcs, circles],
            "{label}"
        );
        assert!((found - area).abs() < 1e-6, "{label}: {found} for {area}");
    }
    assert_eq!(
        messages(&decoded, FreecadLossCode::DesignDraftOutlineAsCurves).len(),
        6
    );
}

/// The extrusion of the Part workbench takes a text outside a Body.
#[test]
fn a_text_outside_a_body_is_the_sketch_of_its_extrusion() {
    let decoded = decode();
    let (_, outer) = regions(&decoded, "OnText").expect("the regions of the text");
    assert_eq!(outer, [0]);
    assert_eq!(
        messages(&decoded, FreecadLossCode::DesignTextOutlineAsCurves).len(),
        1
    );
}

/// A closed Draft spline is periodic, and the sketch states no such curve.
#[test]
fn a_draft_object_with_no_stated_outline_stays_native_and_says_why() {
    let decoded = decode();
    assert!(regions(&decoded, "OnSpline").is_none());
    let unstated = messages(&decoded, FreecadLossCode::DesignDraftOutlineUnstated);
    assert!(
        matches!(unstated.as_slice(), [message]
            if message.contains("BSpline") && message.contains("end to end")),
        "{unstated:?}"
    );
}
