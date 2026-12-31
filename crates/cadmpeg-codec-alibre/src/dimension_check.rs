// SPDX-License-Identifier: Apache-2.0
//! Agreement of a linear dimension with its axis, its parameter, and the
//! extrusion that states it (`alibre.md` §4.2).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::math::Point2;
use cadmpeg_ir::numeric::planar::ccw_range;

use crate::frame::{Frame, Vec2, Vec3};
use crate::part21::{Instance, Part21, Value};
use crate::sketch::{Curve, Sketch};
use crate::units::CM_TO_MM;

const HOLDS_WITHIN_MM: f64 = 1e-5;

#[derive(Debug)]
pub(crate) struct DimensionAnnotation {
    pub(crate) feature: usize,
    pub(crate) parameter: usize,
    pub(crate) plane: Frame,
    pub(crate) points: [Vec2; 3],
    pub(crate) direction: Option<Vec2>,
    pub(crate) length: Option<f64>,
    pub(crate) font: Option<String>,
}

/// The font that both text bundles of the dimension name.
pub(crate) fn font<'a>(part: &'a Part21, linear: &Instance) -> Option<&'a str> {
    let annotation = part.of(linear.arg(3)?.as_ref()?, "DIMENSIONANNOTATION")?;
    let family = |index: usize| {
        let bundle = part.of(annotation.arg(index)?.as_ref()?, "TEXTBUNDLE")?;
        let font = part.of(bundle.arg(3)?.as_ref()?, "FONTDESCRIPTION")?;
        font.arg(0)?.as_str()
    };
    let first = family(13)?;
    (family(14)? == first && !first.trim().is_empty()).then_some(first)
}

fn in_space(frame: &Frame, [u, v]: Vec2) -> Vec3 {
    std::array::from_fn(|at| frame.origin[at] + u * frame.x[at] + v * frame.y[at])
}

fn in_frame(frame: &Frame, point: Vec3) -> Vec3 {
    let from: Vec3 = std::array::from_fn(|at| point[at] - frame.origin[at]);
    [frame.x, frame.y, frame.z]
        .map(|axis| from[0] * axis[0] + from[1] * axis[1] + from[2] * axis[2])
}

fn apart(a: Vec2, b: Vec2) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

fn gap(curve: &Curve, at: Vec2) -> f64 {
    match *curve {
        Curve::Point(point) => apart(point, at),
        Curve::Line { start, end } => {
            let [dx, dy] = [end[0] - start[0], end[1] - start[1]];
            let square = dx * dx + dy * dy;
            let along = if square > 0.0 {
                (((at[0] - start[0]) * dx + (at[1] - start[1]) * dy) / square).clamp(0.0, 1.0)
            } else {
                0.0
            };
            apart([start[0] + along * dx, start[1] + along * dy], at)
        }
        Curve::Circle { center, radius } => (apart(center, at) - radius).abs(),
        Curve::Arc {
            center,
            radius,
            start,
            end,
        } => {
            let [c, s, e, p] = [center, start, end, at].map(|[u, v]| Point2::new(u, v));
            let within = ccw_range(c, s, e)
                .zip(ccw_range(c, s, p))
                .is_some_and(|([_, end], [_, at])| at.get() <= end.get());
            if within {
                (apart(center, at) - radius).abs()
            } else {
                apart(start, at).min(apart(end, at))
            }
        }
    }
}

fn feet_deviation(dimension: &DimensionAnnotation) -> Option<&'static str> {
    let Some([x, y]) = dimension.direction else {
        return Some("the dimension axis is not read");
    };
    let Some(length) = dimension.length else {
        return Some("the parameter is no length");
    };
    let [[ax, ay], [bx, by], _] = dimension.points;
    let along = (bx - ax) * x + (by - ay) * y;
    let across = (bx - ax) * y - (by - ay) * x;
    let holds =
        across.abs() <= HOLDS_WITHIN_MM && (along.abs() - length.abs()).abs() <= HOLDS_WITHIN_MM;
    (!holds).then_some(
        "the two feet do not lie the value of the parameter apart along the dimension axis",
    )
}

fn line_deviation(dimension: &DimensionAnnotation) -> Option<&'static str> {
    let [x, y] = dimension.direction?;
    let [[ax, ay], [bx, by], [cx, cy]] = dimension.points;
    let off = (cx - f64::midpoint(ax, bx)) * x + (cy - f64::midpoint(ay, by)) * y;
    (off.abs() > HOLDS_WITHIN_MM)
        .then_some("the third point does not lie over the middle of the feet")
}

fn profile_deviation(
    dimension: &DimensionAnnotation,
    profile: Option<&Sketch>,
) -> Option<&'static str> {
    let Some(profile) = profile else {
        return Some("the feet are not compared with the operation");
    };
    let [first, second, _] = dimension
        .points
        .map(|point| in_frame(&profile.frame, in_space(&dimension.plane, point)));
    let foot = [first[0], first[1]];
    let holds = first[2].abs() <= HOLDS_WITHIN_MM
        && apart(foot, [second[0], second[1]]) <= HOLDS_WITHIN_MM
        && profile
            .primitives
            .iter()
            .any(|primitive| gap(&primitive.curve, foot) <= HOLDS_WITHIN_MM);
    (!holds).then_some("the feet do not run from a profile curve along the extrusion")
}

pub(crate) fn placement_deviations(
    dimension: &DimensionAnnotation,
    profile: Option<&Sketch>,
) -> Vec<String> {
    [
        feet_deviation(dimension),
        line_deviation(dimension),
        profile_deviation(dimension, profile),
    ]
    .into_iter()
    .flatten()
    .map(str::to_owned)
    .collect()
}

fn measurement<'a>(part: &'a Part21, linear: &Instance) -> Option<&'a Instance> {
    let annotation = part.of(linear.arg(3)?.as_ref()?, "DIMENSIONANNOTATION")?;
    let composite = part.of(annotation.arg(12)?.as_ref()?, "COMPOSITEMEASUREMENT")?;
    let [measurement] = composite.arg(0)?.refs()?[..] else {
        return None;
    };
    part.of(measurement, "MEASUREMENT")
}

fn is_unset(value: &Value) -> bool {
    *value == Value::Null || value.as_real() == Some(0.0) || value.as_str() == Some("")
}

pub(crate) fn measurement_deviations(
    part: &Part21,
    linear: &Instance,
    length: Option<f64>,
) -> Vec<String> {
    let Some(measurement) = measurement(part, linear) else {
        return vec!["the measurement of the dimension is not read".to_owned()];
    };
    let mut deviations = Vec::new();
    match measurement.arg(2).and_then(Value::as_real) {
        None => deviations.push("the measurement states no value".to_owned()),
        Some(stored) => {
            let stored = stored * CM_TO_MM;
            if let Some(length) = length.filter(|length| (stored - length).abs() > HOLDS_WITHIN_MM)
            {
                deviations.push(format!(
                    "the measurement states {stored} mm, and the parameter {length} mm"
                ));
            }
        }
    }
    let tolerance = measurement
        .arg(0)
        .and_then(Value::as_ref)
        .and_then(|tolerance| part.of(tolerance, "TOLERANCE"));
    match tolerance {
        None => deviations.push("the tolerance of the measurement is not read".to_owned()),
        Some(tolerance) if !tolerance.args.iter().all(is_unset) => {
            deviations.push(format!(
                "the TOLERANCE record #{} states a tolerance that is not mapped",
                tolerance.id
            ));
        }
        Some(_) => {}
    }
    deviations
}

#[cfg(test)]
mod tests;
