// SPDX-License-Identifier: Apache-2.0
//! The form of a `Distance` joint with an element whose shape the decoder
//! does not hold, from the connector frames at the saved positions.
//!
//! An unread face or edge has every type its name allows. Each type gives the
//! joint a form ([`classify`]), and the saved frames rule out the forms that
//! do not hold there. The joint has the form that is left where there is one.

use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::transform::Transform;

use super::distance::{
    classify, CurveType, Element, Extruded, Form, Side, SurfaceType, Unresolved,
};
use super::CONFUSION;

/// The miss, in millimetres or as the sine of an angle, that rules a form
/// out. A miss between it and [`CONFUSION`] leaves the form possible and
/// proves nothing.
const RULED_OUT: f64 = 1e-5;

/// Why the saved frames settle no form.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Refusal {
    /// No form that the element types allow holds.
    Contradicted,
    /// The frames do not tell the forms that the element types allow apart.
    Open,
}

impl Refusal {
    /// The reason, as a clause of a loss message.
    pub(super) fn text(self) -> &'static str {
        match self {
            Self::Contradicted => {
                "no form that its element types allow holds at the saved positions"
            }
            Self::Open => "its saved positions fit more than one form",
        }
    }
}

/// The saved connector frames of a joint in the assembly.
pub(super) struct Frames {
    /// The frames in the stored order of the references.
    pub(super) stored: [Transform; 2],
    /// The frames after `FreeCAD` exchanges the references.
    pub(super) exchanged: [Transform; 2],
    /// The two slots have one detach flag, and one offset where attached, so
    /// that a relation that reads the same in both orders is one relation.
    pub(super) symmetric: bool,
}

impl Frames {
    fn of(&self, exchanged: bool) -> &[Transform; 2] {
        if exchanged {
            &self.exchanged
        } else {
            &self.stored
        }
    }
}

/// The form of the joint between `sides` with stored distance `distance`, and
/// whether `FreeCAD` exchanges the references first.
///
/// A form that adds an unread radius fits any frames far enough apart, so
/// that it leaves the joint open, except where the axes alone rule out each
/// other pair of element types. The joint is then a cylinder on a plane, and
/// the radius is the one the frames give. An exchange that only the unread
/// type implies leaves the joint open too: `FreeCAD` stores the order it
/// solves.
pub(super) fn settle(
    sides: [&Side; 2],
    frames: &Frames,
    distance: f64,
) -> Result<(bool, Form), Refusal> {
    let [first_least, second_least] = sides.map(|side| readings(side, 0.0));
    let [first_wide, second_wide] = sides.map(|side| readings(side, 1.0));
    let mut possible = Vec::<(bool, Form)>::new();
    let mut orders = [false; 2];
    let mut aligned = 0_usize;
    let mut radius = None;
    for (first, first_wide) in first_least.iter().zip(&first_wide) {
        for (second, second_wide) in second_least.iter().zip(&second_wide) {
            let (Ok((exchanged, form)), Ok((_, wide))) = (
                classify([first, second]),
                classify([first_wide, second_wide]),
            ) else {
                return Err(Refusal::Open);
            };
            orders[usize::from(exchanged)] = true;
            let miss = Miss::of(form, frames.of(exchanged), distance);
            aligned += usize::from(miss.turn <= RULED_OUT);
            if wide != form {
                if miss.leaves_radius() {
                    radius = Some((exchanged, form, miss));
                }
            } else if miss.within(RULED_OUT) && !possible.contains(&(exchanged, form)) {
                possible.push((exchanged, form));
            }
        }
    }
    if let Some((exchanged, form, miss)) = radius {
        let [gap, _] = miss.lengths;
        return match form {
            Form::LineInPlane { extra } if aligned == 1 && !exchanged && gap > RULED_OUT => {
                if miss.turn > CONFUSION {
                    return Err(Refusal::Contradicted);
                }
                Ok((false, Form::LineInPlane { extra: extra + gap }))
            }
            _ => Err(Refusal::Open),
        };
    }
    let (exchanged, form) = match possible.as_slice() {
        [] => return Err(Refusal::Contradicted),
        [only] => *only,
        [(_, form), (_, other)] if form == other && frames.symmetric => (false, *form),
        _ => return Err(Refusal::Open),
    };
    if exchanged && orders == [true, true] {
        return Err(Refusal::Open);
    }
    if !Miss::of(form, frames.of(exchanged), distance).within(CONFUSION) {
        return Err(Refusal::Contradicted);
    }
    Ok((exchanged, form))
}

/// The elements that `side` can be, with `radius` for each unread radius.
fn readings(side: &Side, radius: f64) -> Vec<Side> {
    let face = |surface, radius| Element::Face { surface, radius };
    let edge = |curve, radius| Element::Edge { curve, radius };
    let elements = match (&side.element, side.kind.as_str()) {
        (Err(Unresolved), "Face") => match side.extruded {
            Some(Extruded::End) => vec![face(SurfaceType::Plane, 0.0)],
            Some(Extruded::Side) => vec![
                face(SurfaceType::Plane, 0.0),
                face(SurfaceType::Cylinder, radius),
                face(SurfaceType::Other, 0.0),
            ],
            None => vec![
                face(SurfaceType::Plane, 0.0),
                face(SurfaceType::Cylinder, radius),
                face(SurfaceType::Cone, 0.0),
                face(SurfaceType::Sphere, radius),
                face(SurfaceType::Torus, 0.0),
                face(SurfaceType::Other, 0.0),
            ],
        },
        (Err(Unresolved), "Edge") => vec![
            edge(CurveType::Line, 0.0),
            edge(CurveType::Circle, radius),
            edge(CurveType::Other, 0.0),
        ],
        _ => return vec![side.clone()],
    };
    elements
        .into_iter()
        .map(|element| Side {
            element: Ok(Some(element)),
            ..side.clone()
        })
        .collect()
}

/// How far two frames are from a form.
struct Miss {
    /// The sine of the angle between the axes and the direction the form
    /// gives them; zero where it gives none.
    turn: f64,
    /// The length to add to the form's distance so that it holds. A form that
    /// squares its separation has two.
    lengths: [f64; 2],
}

impl Miss {
    fn of(form: Form, [first, second]: &[Transform; 2], distance: f64) -> Self {
        let (origin, axis) = origin_and_axis(*first);
        let (point, direction) = origin_and_axis(*second);
        let between = point.vector_from(origin);
        let along = between.dot(axis);
        let beside = between.cross(axis).norm();
        let off_parallel = axis.cross(direction).norm();
        let off_perpendicular = axis.dot(direction).abs();
        let one = |length: f64| [length, length];
        let (turn, lengths) = match form {
            Form::Planar => (off_parallel, one(along - distance)),
            Form::PointInPlane { extra } => (0.0, one(along - (distance + extra))),
            Form::LineInPlane { extra } => (off_perpendicular, one(along - (distance + extra))),
            Form::RevCyl { extra } => (
                off_parallel,
                [beside - (distance + extra), -beside - (distance + extra)],
            ),
            Form::CylSph { extra } => (
                0.0,
                [beside - (distance + extra), -beside - (distance + extra)],
            ),
            Form::SphSph { extra } => (0.0, one(between.norm() - (distance + extra))),
            Form::PointPoint if distance < CONFUSION => (0.0, one(between.norm())),
            Form::PointPoint => (0.0, one(between.norm() - distance)),
        };
        Self { turn, lengths }
    }

    /// Whether the form holds within `tolerance`.
    fn within(&self, tolerance: f64) -> bool {
        self.turn <= tolerance && self.lengths.iter().any(|length| length.abs() <= tolerance)
    }

    /// Whether a positive unread radius can make the form hold.
    fn leaves_radius(&self) -> bool {
        self.turn <= RULED_OUT && self.lengths.iter().any(|length| *length > CONFUSION)
    }
}

/// The origin and z axis of `frame`.
fn origin_and_axis(frame: Transform) -> (Point3, Vector3) {
    let [x, y, z] = frame.affine_rows();
    (
        Point3::new(x[3], y[3], z[3]),
        Vector3::new(x[2], y[2], z[2]),
    )
}

#[cfg(test)]
mod tests;
