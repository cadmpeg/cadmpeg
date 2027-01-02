// SPDX-License-Identifier: Apache-2.0
//! The position of a Hole by the distances to its two reference edges.

use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::design::selection::Witness;
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};

use crate::design_v11::body::Source;

const EPS_ACROSS: f64 = 1.0e-9;
const EPS_PARALLEL_SINE_SQUARED: f64 = 1.0e-9;

/// A straight reference edge and the distance of the position from its line.
struct Row {
    origin: Point3,
    direction: UnitVector3,
    distance: f64,
}

/// The position with the stored distances to both reference edges that is
/// nearest to `stored`. `None` where `stored` has these distances, or where the
/// edges are no two lines across `axis` that meet.
pub(super) fn position(
    axis: UnitVector3,
    stored: FinitePoint3,
    source: &Source<'_>,
) -> Option<FinitePoint3> {
    let groups = super::reference_edges(source);
    let [first, second] = groups.as_slice() else {
        return None;
    };
    let tolerance = source.read.tolerances.linear.get();
    let row = |group: &DesignConstructionOperandGroup, role: &str| {
        let [member] = group.members() else {
            return None;
        };
        let witness = source.read.pick(source.scope, member.value).witness?;
        let (origin, direction) = line(&witness, tolerance)?;
        let parameter = source.role(role, &ValueKind::Quantity(Quantity::LENGTH))?;
        let Some(ParameterValue::Number(distance)) = &parameter.value else {
            return None;
        };
        Some(Row {
            origin,
            direction,
            distance: distance.get(),
        })
    };
    let rows = [row(first, "RefDim1")?, row(second, "RefDim2")?];
    measured(Vector3::from(axis), stored.get(), &rows, tolerance).and_then(FinitePoint3::new)
}

/// The line of a straight edge: its middle lies on its chord, and its tangent
/// there runs along the chord.
fn line(edge: &Witness, tolerance: f64) -> Option<(Point3, UnitVector3)> {
    let [start, end] = edge.endpoints?.map(FinitePoint3::get);
    let off = edge
        .point?
        .get()
        .segment_distance_if_nondegenerate(start, end)?;
    if off > tolerance {
        return None;
    }
    let direction = UnitVector3::normalized(end.vector_from(start))?;
    let bends = edge.direction.is_some_and(|tangent| {
        let across = Vector3::from(tangent).cross(Vector3::from(direction));
        across.dot(across) > EPS_PARALLEL_SINE_SQUARED
    });
    (!bends).then_some((start, direction))
}

fn measured(axis: Vector3, stored: Point3, rows: &[Row; 2], tolerance: f64) -> Option<Point3> {
    let step = |row: &Row| {
        let direction = Vector3::from(row.direction);
        if direction.dot(axis).abs() > EPS_ACROSS || row.distance < 0.0 {
            return None;
        }
        let across = Vector3::from(UnitVector3::normalized(direction.cross(axis))?);
        let held = stored.vector_from(row.origin).dot(across);
        let wanted = if row.distance <= tolerance {
            0.0
        } else if held.abs() <= tolerance {
            return None;
        } else {
            row.distance.copysign(held)
        };
        Some((across, wanted - held))
    };
    let [(first, along_first), (second, along_second)] = [step(&rows[0])?, step(&rows[1])?];
    let cosine = first.dot(second);
    let sine_squared = 1.0 - cosine * cosine;
    if sine_squared <= EPS_PARALLEL_SINE_SQUARED {
        return None;
    }
    let moved = stored
        .translated(first, (along_first - cosine * along_second) / sine_squared)
        .translated(second, (along_second - cosine * along_first) / sine_squared);
    (stored.distance(moved) > tolerance).then_some(moved)
}

#[cfg(test)]
mod tests;
