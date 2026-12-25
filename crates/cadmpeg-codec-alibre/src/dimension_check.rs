// SPDX-License-Identifier: Apache-2.0
//! Agreement of the points and the measurement of a linear dimension with its
//! axis and its parameter (`alibre.md` §4.2).

use crate::history::{Vec2, CM_TO_MM};
use crate::part21::{Instance, Part21, Value};

const HOLDS_WITHIN_MM: f64 = 1e-5;

fn feet(points: &[Vec2; 3], direction: Option<Vec2>, length: Option<f64>) -> &'static str {
    let Some([x, y]) = direction else {
        return "the dimension axis is not read";
    };
    let Some(length) = length else {
        return "the parameter is no length, so the two feet are not compared";
    };
    let [[ax, ay], [bx, by], _] = *points;
    let along = (bx - ax) * x + (by - ay) * y;
    let across = (bx - ax) * y - (by - ay) * x;
    if across.abs() <= HOLDS_WITHIN_MM && (along.abs() - length.abs()).abs() <= HOLDS_WITHIN_MM {
        "the two feet lie the value of the parameter apart along the dimension axis"
    } else {
        "the two feet do not lie the value of the parameter apart along the dimension axis"
    }
}

fn third(points: &[Vec2; 3], direction: Option<Vec2>) -> &'static str {
    let Some([x, y]) = direction else {
        return "the place of the third point is not compared";
    };
    let [[ax, ay], [bx, by], [cx, cy]] = *points;
    let off = (cx - f64::midpoint(ax, bx)) * x + (cy - f64::midpoint(ay, by)) * y;
    if off.abs() <= HOLDS_WITHIN_MM {
        "the third point lies over the middle of the feet"
    } else {
        "the third point does not lie over the middle of the feet"
    }
}

pub(crate) fn describe(points: &[Vec2; 3], direction: Option<Vec2>, length: Option<f64>) -> String {
    format!(
        "{}, and {}",
        feet(points, direction, length),
        third(points, direction)
    )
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
