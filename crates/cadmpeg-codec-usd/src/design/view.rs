// SPDX-License-Identifier: Apache-2.0
//! The prims that show a design record in a viewer (spec §19.5): the camera of
//! a saved view, and the guide curves of a cable route or a motion trace.

use cadmpeg_core::json;
use cadmpeg_ir::math::array::cross;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point3, Vector3};
use serde_json::Value;

use super::table::at;
use crate::schema::xform::{local_transform, XformError};
use crate::schema::{choice, vector, Issues};
use crate::stage::Prim;

pub(crate) const CAMERA: &str = "Camera";
pub(crate) const CURVES: &str = "BasisCurves";

/// Height of the image of a perspective camera, in tenths of a stage unit.
const APERTURE: f64 = 24.0;
/// Tenths of a stage unit in a stage unit.
const TENTHS: f64 = 10.0;

type V3 = [f64; 3];

/// The values of a `Camera` prim, in stage units and degrees.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Camera {
    /// The rows of the transform: the axes of the camera and its position.
    pub(crate) rows: [V3; 4],
    pub(crate) perspective: bool,
    pub(crate) focus_distance: f64,
    pub(crate) focal_length: f64,
    pub(crate) vertical_aperture: f64,
}

pub(crate) fn point(value: &Value) -> Option<V3> {
    let field = |name: &str| value.get(name)?.as_f64();
    Some([field("x")?, field("y")?, field("z")?])
}

fn xyz([x, y, z]: V3) -> Value {
    json!({ "x": x, "y": y, "z": z })
}

fn length(a: V3) -> f64 {
    (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt()
}

fn unit(a: V3) -> Option<V3> {
    let size = length(a);
    (size.is_finite() && size > 0.0).then(|| a.map(|value| value / size))
}

impl Camera {
    /// The camera of the view camera `record`, whose lengths are millimetres.
    /// `None` where the record gives no line of sight.
    pub(crate) fn of(record: &Value, millimetres: f64) -> Option<Self> {
        let eye = point(at(record, "eye")?)?;
        let target = point(at(record, "target")?)?;
        let sight: V3 = std::array::from_fn(|axis| target[axis] - eye[axis]);
        let forward = unit(sight)?;
        let right = unit(cross(forward, point(at(record, "up")?)?))?;
        let projection = at(record, "projection")?;
        let perspective = match projection.get("kind")?.as_str()? {
            "perspective" => true,
            "orthographic" => false,
            _ => return None,
        };
        let (focal_length, vertical_aperture) = if perspective {
            let angle = projection.get("field_of_view")?.as_f64()?;
            (APERTURE / (2.0 * (angle / 2.0).portable_tan()), APERTURE)
        } else {
            let height = projection.get("height")?.as_f64()? / millimetres * TENTHS;
            (height, height)
        };
        Some(Self {
            rows: [
                right,
                cross(right, forward),
                forward.map(|value| 0.0 - value),
                eye.map(|value| value / millimetres),
            ],
            perspective,
            focus_distance: length(sight) / millimetres,
            focal_length,
            vertical_aperture,
        })
    }

    /// The view camera that this camera gives: the inverse of [`Self::of`].
    pub(crate) fn record(&self, millimetres: f64) -> Option<Value> {
        let [_, up, back, eye] = self.rows;
        let (up, back) = (unit(up)?, unit(back)?);
        let positive = |value: f64| (value.is_finite() && value > 0.0).then_some(value);
        let distance = positive(self.focus_distance)?;
        let aperture = positive(self.vertical_aperture)?;
        let projection = if self.perspective {
            let angle = 2.0 * (aperture / (2.0 * positive(self.focal_length)?)).portable_atan();
            json!({ "kind": "perspective", "field_of_view": angle })
        } else {
            json!({ "kind": "orthographic", "height": aperture / TENTHS * millimetres })
        };
        let target: V3 = std::array::from_fn(|axis| eye[axis] - back[axis] * distance);
        Some(json!({
            "eye": xyz(eye.map(|value| value * millimetres)),
            "target": xyz(target.map(|value| value * millimetres)),
            "up": xyz(up),
            "projection": projection,
        }))
    }
}

/// The view camera that a `Camera` prim gives. A value that the prim does not
/// state is the one that the schema of the prim gives it.
pub(crate) fn read(
    prim: &Prim<'_>,
    millimetres: f64,
    issues: &mut Issues,
    unread: &mut Vec<String>,
) -> Result<Value, String> {
    let local = local_transform(prim, issues).map_err(|error| match error {
        XformError::Malformed(reason) | XformError::Unread(reason) => reason,
    })?;
    let axis = |x, y, z| {
        let axis = local.matrix.apply_vector(Vector3::new(x, y, z))?;
        let axis = Vector3::from(axis);
        Some([axis.x, axis.y, axis.z])
    };
    let rows = || {
        let eye = Point3::from(local.matrix.apply_point(Point3::new(0.0, 0.0, 0.0))?);
        Some([
            axis(1.0, 0.0, 0.0)?,
            axis(0.0, 1.0, 0.0)?,
            axis(0.0, 0.0, 1.0)?,
            [eye.x, eye.y, eye.z],
        ])
    };
    let rows = rows();
    let mut real = |name: &str, unstated: f64| {
        vector(prim, name, 1, issues)
            .and_then(|values| values.first().copied())
            .unwrap_or(unstated)
    };
    let focus_distance = real("focusDistance", 0.0);
    let focal_length = real("focalLength", 50.0);
    let vertical_aperture = real("verticalAperture", 15.2908);
    let before_unread = unread.len();
    let perspective = choice(
        prim,
        "projection",
        &[("perspective", true), ("orthographic", false)],
        issues,
        unread,
    )
    .unwrap_or_else(|| unread.len() == before_unread);
    rows.and_then(|rows| {
        Camera {
            rows,
            perspective,
            focus_distance,
            focal_length,
            vertical_aperture,
        }
        .record(millimetres)
    })
    .ok_or_else(|| format!("{}: the camera gives no line of sight", prim.path))
}

/// The polylines in millimetres that show a record: the spans of the accepted
/// shape of a cable, or the positions of a traced point.
pub(crate) fn polylines(record: &Value) -> Vec<Vec<V3>> {
    let line = |points: Option<&Value>| -> Option<Vec<V3>> {
        let points: Vec<V3> = points?
            .as_array()?
            .iter()
            .map(point)
            .collect::<Option<_>>()?;
        (points.len() >= 2).then_some(points)
    };
    at(record, "installed/spans")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|span| span.get("points"))
        .chain([record.get("positions")])
        .filter_map(line)
        .collect()
}

/// The width of a cable in millimetres, where its route states one.
pub(crate) fn width(route: &Value) -> Option<f64> {
    ["section/diameter", "section/width"]
        .into_iter()
        .find_map(|path| at(route, path)?.as_f64())
}

#[cfg(test)]
mod tests;
