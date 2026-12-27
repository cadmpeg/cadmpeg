// SPDX-License-Identifier: Apache-2.0
//! A stored helix feature: its form, its driving quantities and its geometry.

use cadmpeg_ir::design::options::Hand;
use cadmpeg_ir::math::{Point3, Vector3};
use serde_json::Value;

use super::features;
use super::refusal::{Cause, Reading, Refusal};
use super::sketch::SketchFrame;
use super::topology::{self, Inputs};

pub(super) const FACE_FRAME_ASSUMED: &str = "a helix on a cylindrical face advances along the stored face axis through the whole axial extent of the face, and its zero angle lies along the cross product of the lowest-magnitude world axis with the face axis";

/// The two quantities that drive a helix, in millimetres and turns.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Law {
    PitchTurns { pitch: f64, turns: f64 },
    HeightTurns { height: f64, turns: f64 },
    PitchHeight { pitch: f64, height: f64 },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Helix {
    /// The axis is the normal and the start lies on the u axis.
    pub(super) frame: SketchFrame,
    pub(super) start: [f64; 3],
    pub(super) radius: f64,
    pub(super) law: Law,
    pub(super) hand: Hand,
    pub(super) on_face: bool,
}

/// Reads the helix feature `record`. `quantity` gives the value of a quantity row.
pub(super) fn read(
    record: &Value,
    ordinal: usize,
    inputs: &Inputs<'_>,
    quantity: &dyn Fn(&'static str) -> Reading<f64>,
) -> Reading<Helix> {
    for key in [
        "endRadToggle",
        "roundUpPitch",
        "roundUpTurns",
        "oppositeOrigin",
    ] {
        if features::enabled(record, key)? {
            return Err(format!("helix {key} is not supported").into());
        }
    }
    let hand = match features::value(record, "handedness") {
        Some("CW") => Hand::Right,
        Some("CCW") => Hand::Left,
        _ => return Err("helix handedness requires CW or CCW".into()),
    };
    let reverse = features::enabled(record, "oppositeDirection")?;
    let positive = |key: &'static str| {
        let value = quantity(key)?;
        (value > 0.0).then_some(value).ok_or_else(|| {
            Refusal::new(
                Cause::Parameter(key.to_owned()),
                format!("helix {key} is not positive"),
            )
        })
    };
    let axis_type = features::value(record, "axisType");
    if axis_type.is_none() && features::parameter(record, "entities").is_ok() {
        return on_face(record, ordinal, inputs, quantity, &positive, reverse, hand);
    }
    if axis_type != Some("AXIS") {
        return Err("helix axisType requires AXIS; SURFACE and CIRCLE are not supported".into());
    }
    if features::value(record, "startType") != Some("START_POINT") {
        return Err("helix startType requires START_POINT; START_ANGLE is not supported".into());
    }
    let law = match features::value(record, "pathType") {
        Some("TURNS_PITCH") => Law::PitchTurns {
            pitch: positive("helicalPitch")?,
            turns: positive("revolutions")?,
        },
        Some("TURNS" | "PITCH") if features::value(record, "endType") != Some("HEIGHT") => {
            return Err("helix endType requires HEIGHT; END_POINT is not supported".into());
        }
        Some("TURNS") => Law::HeightTurns {
            height: positive("height")?,
            turns: positive("revolutions")?,
        },
        Some("PITCH") => Law::PitchHeight {
            height: positive("height")?,
            pitch: positive("helicalPitch")?,
        },
        _ => return Err("helix pathType is not supported".into()),
    };
    let sketches = inputs.sketches.borrow();
    let axis = features::sketch_axis(record, &sketches)
        .or_else(|_| features::load(inputs, ordinal, record)?.axis(record, "axis"))?;
    let selected = features::sketch_entities_in_order(
        features::queries(record, "startPoint")?,
        &sketches,
        "VERTEX",
    )?;
    let [point] = selected.entities.as_slice() else {
        return Err("helix startPoint needs one point".into());
    };
    let sketch = super::sketch::find(&sketches, selected.sketch.as_str())
        .ok_or("helix startPoint sketch is missing")?;
    let start = sketch.frame.at(sketch
        .entity(point.as_str())
        .ok_or("helix startPoint is missing")?
        .geometry
        .at("position")?);
    let sign = if reverse { -1.0 } else { 1.0 };
    let z = topology::unit(axis.direction)?.map(|n| sign * n);
    let foot = Point3::from(axis.origin);
    let out = Vector3::from(topology::sub(start, axis.origin));
    let along = Vector3::from(z).scale(out.dot(Vector3::from(z)));
    let across = <[f64; 3]>::from(out - along);
    Ok(Helix {
        frame: SketchFrame {
            origin: (foot + along).into(),
            normal: z,
            u_axis: topology::unit(across)?,
        },
        start,
        radius: Vector3::from(across).norm(),
        law,
        hand,
        on_face: false,
    })
}

fn on_face(
    record: &Value,
    ordinal: usize,
    inputs: &Inputs<'_>,
    quantity: &dyn Fn(&'static str) -> Reading<f64>,
    positive: &dyn Fn(&'static str) -> Reading<f64>,
    reverse: bool,
    hand: Hand,
) -> Reading<Helix> {
    if features::value(record, "helixType") != Some("TURNS") {
        return Err("helix helixType requires TURNS when a cylindrical face is the axis".into());
    }
    if features::parameter(record, "startAngle").is_ok() && quantity("startAngle")? != 0.0 {
        return Err("helix startAngle other than zero is not supported".into());
    }
    let cylinder = features::load(inputs, ordinal, record)?.cylinder(record, "entities")?;
    let (sign, from) = if reverse {
        (-1.0, -cylinder.high)
    } else {
        (1.0, cylinder.low)
    };
    let z = cylinder.axis.map(|n| sign * n);
    let origin: [f64; 3] = std::array::from_fn(|i| cylinder.origin[i] + from * z[i]);
    let x = reference(cylinder.axis)?;
    Ok(Helix {
        frame: SketchFrame {
            origin,
            normal: z,
            u_axis: x,
        },
        start: std::array::from_fn(|i| origin[i] + cylinder.radius * x[i]),
        radius: cylinder.radius,
        law: Law::HeightTurns {
            height: cylinder.high - cylinder.low,
            turns: positive("revolutions")?,
        },
        hand,
        on_face: true,
    })
}

fn reference(axis: [f64; 3]) -> Reading<[f64; 3]> {
    let axis = cadmpeg_ir::units::UnitVector3::normalized(cadmpeg_ir::math::Vector3::from(axis))
        .ok_or("a vector has zero length")?;
    Ok((*cadmpeg_ir::units::reference::ReferenceRule::ONSHAPE_HELIX
        .direction(axis)
        .as_raw())
    .into())
}

impl Helix {
    /// The end point and the unit tangent there. A right-hand helix turns
    /// counterclockwise about its axis as it advances.
    pub(super) fn end(&self) -> Reading<([f64; 3], [f64; 3])> {
        let (height, turns) = match self.law {
            Law::PitchTurns { pitch, turns } => (pitch * turns, turns),
            Law::HeightTurns { height, turns } => (height, turns),
            Law::PitchHeight { pitch, height } => (height, height / pitch),
        };
        let turned = if self.hand == Hand::Right {
            turns
        } else {
            -turns
        };
        let sweep = std::f64::consts::TAU * turned;
        let SketchFrame {
            origin,
            normal: z,
            u_axis: x,
        } = self.frame;
        let y = topology::cross(z, x);
        let (sin, cos) = sweep.sin_cos();
        let point = std::array::from_fn(|i| {
            origin[i] + self.radius * (cos * x[i] + sin * y[i]) + height * z[i]
        });
        let rate = sweep * self.radius;
        let tangent = std::array::from_fn(|i| rate * (-sin * x[i] + cos * y[i]) + height * z[i]);
        Ok((point, topology::unit(tangent)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: [f64; 3], b: [f64; 3]) -> bool {
        a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-9)
    }

    #[test]
    fn the_zero_angle_direction_is_perpendicular_to_the_axis() {
        for axis in [
            [1.0, 0.0, 0.0],
            [-1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, -1.0],
            [0.6, 0.0, 0.8],
        ] {
            let x = reference(axis).unwrap();
            assert!(x.iter().zip(axis).map(|(a, b)| a * b).sum::<f64>().abs() < 1e-12);
            assert!((x.iter().map(|v| v * v).sum::<f64>() - 1.0).abs() < 1e-12);
        }
    }

    #[test]
    fn a_whole_turn_ends_above_the_start_with_the_tangent_of_the_rise_over_the_circumference() {
        let mut helix = Helix {
            frame: SketchFrame {
                origin: [0.0; 3],
                normal: [0.0, 0.0, 1.0],
                u_axis: [1.0, 0.0, 0.0],
            },
            start: [2.0, 0.0, 0.0],
            radius: 2.0,
            law: Law::PitchHeight {
                pitch: 10.0,
                height: 10.0,
            },
            hand: Hand::Right,
            on_face: false,
        };
        let (end, tangent) = helix.end().unwrap();
        assert!(close(end, [2.0, 0.0, 10.0]));
        let circumference = std::f64::consts::TAU * 2.0;
        let length = circumference.hypot(10.0);
        assert!(close(tangent, [0.0, circumference / length, 10.0 / length]));
        helix.hand = Hand::Left;
        let (_, left) = helix.end().unwrap();
        assert!(close(left, [0.0, -circumference / length, 10.0 / length]));
    }
}
