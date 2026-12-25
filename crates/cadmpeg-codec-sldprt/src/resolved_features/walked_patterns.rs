//! Circular-pattern operands the exact archive walk read (sldprt.md §2.2,
//! §2.3).

use std::collections::HashMap;

use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::units::UnitVector3;

use super::axes::line_segment;
use crate::carchive::reader::V;
use crate::carchive::PatternSeeds;

#[cfg(test)]
mod tests;

pub(crate) type WalkedPatterns = HashMap<String, Vec<PatternSeeds>>;

const NATIVE_TO_IR: f64 = 1000.0;

const EPS_UNIT_DIRECTION: f64 = 1e-9;

/// How far a circular pattern's angle may lie from a full turn.
pub(crate) const EPS_FULL_TURN_RAD: f64 = 1e-9;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WalkedCircular {
    pub(crate) seeds: Option<Vec<String>>,
    pub(crate) axis: Option<(FinitePoint3, UnitVector3)>,
    pub(crate) segment: Option<(FinitePoint3, FinitePoint3)>,
    pub(crate) count: Option<(String, u32)>,
    pub(crate) angle: Option<(String, f64)>,
}

pub(crate) fn walked_circular(
    walked: &WalkedPatterns,
    lane: &str,
    name: &str,
    listed: impl Fn(&str) -> bool,
) -> Option<WalkedCircular> {
    let mut matching = walked
        .get(lane)?
        .iter()
        .filter(|pattern| pattern.pattern.as_deref() == Some(name));
    let pattern = matching.next()?;
    if matching.next().is_some() || (pattern.other_sources && pattern.body_sources.is_none()) {
        return None;
    }
    let seeds = pattern
        .seeds
        .iter()
        .cloned()
        .collect::<Option<Vec<_>>>()
        .filter(|seeds| !seeds.is_empty());
    let axis = pattern.axis.and_then(|(tail, _)| {
        let origin = FinitePoint3::new(Point3::new(
            tail[1] * NATIVE_TO_IR,
            tail[2] * NATIVE_TO_IR,
            tail[3] * NATIVE_TO_IR,
        ))?;
        let raw = Vector3::new(tail[4], tail[5], tail[6]);
        if (raw.dot(raw) - 1.0).abs() > EPS_UNIT_DIRECTION {
            return None;
        }
        Some((origin, UnitVector3::normalized(raw)?))
    });
    let segment = pattern
        .axis
        .zip(axis)
        .filter(|_| pattern.axis_line)
        .and_then(|((tail, _), (origin, direction))| line_segment(origin, direction, tail[0]));
    let listed_value = |class: &str| {
        let mut values = pattern
            .parameters
            .iter()
            .filter_map(|parameter| match &parameter.name {
                V::Str(name) if &*parameter.class == class && listed(name) => {
                    Some((name.clone(), parameter.value))
                }
                _ => None,
            });
        let value = values.next()?;
        values.next().is_none().then_some(value)
    };
    let count = listed_value("moIntegerParameter_c").and_then(|(name, count)| {
        let count = Some(count)
            .filter(|count| count.fract() == 0.0)
            .and_then(cadmpeg_core::convert::truncate_f64_to_u32)
            .filter(|count| *count > 0)?;
        Some((name, count))
    });
    let angle = listed_value("moAngleParameter_c").filter(|(_, angle)| angle.is_finite());
    Some(WalkedCircular {
        seeds,
        axis,
        segment,
        count,
        angle,
    })
}
