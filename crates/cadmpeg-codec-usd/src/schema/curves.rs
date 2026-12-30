// SPDX-License-Identifier: Apache-2.0
//! The `BasisCurves` and `NurbsCurves` schemas (spec §13) as NURBS curves.
//!
//! Every basis curve has an exact NURBS form. A linear curve is degree 1. A
//! cubic Bezier curve is degree 3 with triple interior knots. A cubic
//! B-spline curve is a uniform B-spline. A Catmull-Rom segment is the Bezier
//! segment with the same end points and end tangents. A periodic curve is
//! unrolled into an open curve that repeats its first points; a pinned curve
//! carries its phantom points.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::geometry::nurbs::index_knots;
use cadmpeg_ir::unknown::part::Cause;

use crate::schema::{index, integers, reals, token, vectors3, Issues};
use crate::stage::Prim;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CurveData {
    pub(crate) degree: u32,
    pub(crate) knots: Vec<f64>,
    pub(crate) points: Vec<[f64; 3]>,
    pub(crate) weights: Option<Vec<f64>>,
    pub(crate) range: Option<[f64; 2]>,
}

impl CurveData {
    /// Whether the curve breaks §13.2: knots that decrease, or a range
    /// outside `knots[k-1] ≤ min < max ≤ knots[n]`.
    pub(crate) fn breaks_rules(&self) -> bool {
        if self.knots.windows(2).any(|pair| pair[1] < pair[0]) {
            return true;
        }
        let Some([min, max]) = self.range else {
            return false;
        };
        let low = usize::try_from(self.degree)
            .ok()
            .and_then(|degree| self.knots.get(degree));
        let (Some(low), Some(high)) = (low, self.knots.get(self.points.len())) else {
            return false;
        };
        let inside = *low <= min && min < max && max <= *high;
        !inside
    }
}

/// The curves of a batch and the number of curves left out: those that
/// break the rules of §13, and those with a form that has no reading.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Batch {
    pub(crate) curves: Vec<CurveData>,
    pub(crate) broken: usize,
    pub(crate) unread: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Refusal {
    /// The vertex count breaks the condition of its type and wrap (§13.1).
    Broken,
    Unread,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Basis {
    Bezier,
    Bspline,
    CatmullRom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wrap {
    Nonperiodic,
    Periodic,
    Pinned,
}

fn uniform_knots(count: usize) -> Vec<f64> {
    (0..count)
        .map(|knot| cadmpeg_core::convert::f64_from_index(knot).unwrap_or(f64::NAN))
        .collect()
}

fn bezier_knots(segments: usize, degree: usize) -> Vec<f64> {
    let mut knots = Vec::new();
    for segment in 0..=segments {
        let value = cadmpeg_core::convert::f64_from_index(segment).unwrap_or(f64::NAN);
        let multiplicity = if segment == 0 || segment == segments {
            degree.checked_add(1).unwrap_or(degree)
        } else {
            degree
        };
        knots.extend((0..multiplicity).map(|_| value));
    }
    knots
}

fn add(left: [f64; 3], right: [f64; 3]) -> [f64; 3] {
    [left[0] + right[0], left[1] + right[1], left[2] + right[2]]
}

fn sub(left: [f64; 3], right: [f64; 3]) -> [f64; 3] {
    [left[0] - right[0], left[1] - right[1], left[2] - right[2]]
}

fn scale(vector: [f64; 3], factor: f64) -> [f64; 3] {
    vector.map(|component| component * factor)
}

/// `points` with the pinned phantom points (§13.1).
fn pinned(points: &[[f64; 3]]) -> Option<Vec<[f64; 3]>> {
    let first = *points.first()?;
    let second = *points.get(1)?;
    let last = *points.last()?;
    let before = *points.get(points.len().checked_sub(2)?)?;
    let mut out = vec![sub(scale(first, 2.0), second)];
    out.extend_from_slice(points);
    out.push(sub(scale(last, 2.0), before));
    Some(out)
}

/// One basis curve as NURBS data, or why it has none. A cubic curve whose
/// vertex count breaks the condition of §13.1 is broken; a linear curve
/// below two points, or three when periodic, and a periodic cubic curve of
/// no points have no reading.
fn basis_curve(
    points: &[[f64; 3]],
    cubic: Option<Basis>,
    wrap: Wrap,
) -> Result<CurveData, Refusal> {
    let count = points.len();
    let Some(basis) = cubic else {
        let mut points = points.to_vec();
        match wrap {
            Wrap::Periodic if count >= 3 => points.push(points[0]),
            Wrap::Nonperiodic | Wrap::Pinned if count >= 2 => {}
            _ => return Err(Refusal::Unread),
        }
        return Ok(CurveData {
            degree: 1,
            knots: index_knots(points.len()),
            points,
            weights: None,
            range: None,
        });
    };
    if wrap == Wrap::Periodic && count == 0 {
        return Err(Refusal::Unread);
    }
    let wrap = if basis == Basis::Bezier && wrap == Wrap::Pinned {
        Wrap::Nonperiodic
    } else {
        wrap
    };
    let points: Vec<[f64; 3]> = match wrap {
        Wrap::Nonperiodic => points.to_vec(),
        Wrap::Pinned => pinned(points).ok_or(Refusal::Broken)?,
        Wrap::Periodic => {
            let repeat = if basis == Basis::Bezier { 1 } else { 3 };
            let mut out = points.to_vec();
            out.extend(points.iter().cycle().take(repeat).copied());
            out
        }
    };
    match basis {
        Basis::Bezier => {
            let count = points.len();
            let Some(spans) = count.checked_sub(1) else {
                return Err(Refusal::Broken);
            };
            if count < 4 || !spans.is_multiple_of(3) {
                return Err(Refusal::Broken);
            }
            let knots = bezier_knots(spans / 3, 3);
            Ok(CurveData {
                degree: 3,
                knots,
                points,
                weights: None,
                range: None,
            })
        }
        Basis::Bspline => {
            if points.len() < 4 {
                return Err(Refusal::Broken);
            }
            let knot_len = points.len().checked_add(4).ok_or(Refusal::Broken)?;
            let knots = uniform_knots(knot_len);
            Ok(CurveData {
                degree: 3,
                knots,
                points,
                weights: None,
                range: None,
            })
        }
        Basis::CatmullRom => {
            if points.len() < 4 {
                return Err(Refusal::Broken);
            }
            let mut out = vec![points[1]];
            for window in points.windows(4) {
                let [p0, p1, p2, p3] = [window[0], window[1], window[2], window[3]];
                out.push(add(p1, scale(sub(p2, p0), 1.0 / 6.0)));
                out.push(sub(p2, scale(sub(p3, p1), 1.0 / 6.0)));
                out.push(p2);
            }
            let segments = points.len().checked_sub(3).ok_or(Refusal::Broken)?;
            Ok(CurveData {
                degree: 3,
                knots: bezier_knots(segments, 3),
                points: out,
                weights: None,
                range: None,
            })
        }
    }
}

/// The points of each curve. A count that is negative or exceeds the points
/// leaves no start for the curves after it, which have no points then.
fn split<'p>(
    prim: &Prim<'_>,
    points: &'p [[f64; 3]],
    issues: &mut Issues,
) -> Option<Vec<Option<&'p [[f64; 3]]>>> {
    let counts = integers(prim, "curveVertexCounts", issues)?;
    let mut rest = Some(points);
    Some(
        counts
            .iter()
            .map(|count| {
                let (slice, after) = rest.take()?.split_at_checked(index(*count)?)?;
                rest = Some(after);
                Some(slice)
            })
            .collect(),
    )
}

pub(crate) fn basis_curves(prim: &Prim<'_>, issues: &mut Issues) -> Result<Batch, Cause> {
    let since = issues.malformed.len();
    let points = vectors3(prim, "points", issues).ok_or_else(|| issues.cause_since(since))?;
    let cubic = match token(prim, "type", issues).as_deref() {
        Some("linear") => None,
        None | Some("cubic") => Some(match token(prim, "basis", issues).as_deref() {
            None | Some("bezier") => Basis::Bezier,
            Some("bspline") => Basis::Bspline,
            Some("catmullRom") => Basis::CatmullRom,
            Some(_) => {
                return Ok(Batch {
                    unread: 1,
                    ..Batch::default()
                })
            }
        }),
        Some(_) => {
            return Ok(Batch {
                unread: 1,
                ..Batch::default()
            })
        }
    };
    let wrap = match token(prim, "wrap", issues).as_deref() {
        None | Some("nonperiodic") => Wrap::Nonperiodic,
        Some("periodic") => Wrap::Periodic,
        Some("pinned") => Wrap::Pinned,
        Some(_) => {
            return Ok(Batch {
                unread: 1,
                ..Batch::default()
            })
        }
    };
    let mut out = Batch::default();
    let since = issues.malformed.len();
    let slices = split(prim, &points, issues).ok_or_else(|| issues.cause_since(since))?;
    for slice in slices {
        match slice.map(|points| basis_curve(points, cubic, wrap)) {
            Some(Ok(curve)) => out.curves.push(curve),
            Some(Err(Refusal::Unread)) => {
                if let Some(next) = out.unread.checked_add(1) {
                    out.unread = next;
                }
            }
            None | Some(Err(Refusal::Broken)) => {
                if let Some(next) = out.broken.checked_add(1) {
                    out.broken = next;
                }
            }
        }
    }
    Ok(out)
}

pub(crate) fn nurbs_curves(prim: &Prim<'_>, issues: &mut Issues) -> Result<Batch, Cause> {
    let since = issues.malformed.len();
    let points = vectors3(prim, "points", issues).ok_or_else(|| issues.cause_since(since))?;
    let orders = integers(prim, "order", issues).ok_or_else(|| issues.cause_since(since))?;
    let knots = reals(prim, "knots", 1, issues).ok_or_else(|| issues.cause_since(since))?;
    let ranges = reals(prim, "ranges", 2, issues);
    let weights = reals(prim, "pointWeights", 1, issues);
    if weights
        .as_ref()
        .is_some_and(|weights| weights.len() != points.len())
    {
        return Err(Cause::Unreadable);
    }
    let mut out = Batch::default();
    let mut point_start = 0_usize;
    let mut knot_start = Some(0_usize);
    let since = issues.malformed.len();
    let slices = split(prim, &points, issues).ok_or_else(|| issues.cause_since(since))?;
    for (curve, slice) in slices.into_iter().enumerate() {
        let parsed = slice.and_then(|slice| {
            let count = slice.len();
            let start = knot_start.take()?;
            let order = index(*orders.get(curve)?)?;
            let knot_end = start.checked_add(count.checked_add(order)?)?;
            knot_start = Some(knot_end);
            let points_of_curve = point_start..point_start.checked_add(count)?;
            point_start = points_of_curve.end;
            if !(1..=count).contains(&order) {
                return None;
            }
            let curve_knots = knots.get(start..knot_end)?.to_vec();
            let curve_weights = weights
                .as_ref()
                .and_then(|weights| weights.get(points_of_curve))
                .map(<[f64]>::to_vec);
            let degree_usize = order.checked_sub(1)?;
            let domain = [*curve_knots.get(degree_usize)?, *curve_knots.get(count)?];
            let range_start = curve.checked_mul(2)?;
            let range_end = range_start.checked_add(2)?;
            let range = ranges
                .as_ref()
                .and_then(|ranges| ranges.get(range_start..range_end))
                .map(|range| [range[0], range[1]])
                .filter(|range| *range != domain);
            Some(CurveData {
                degree: u32::try_from(degree_usize).ok()?,
                knots: curve_knots,
                points: slice.to_vec(),
                weights: curve_weights,
                range,
            })
        });
        match parsed {
            Some(curve) => out.curves.push(curve),
            None => {
                if let Some(next) = out.broken.checked_add(1) {
                    out.broken = next;
                }
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
