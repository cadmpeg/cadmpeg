// SPDX-License-Identifier: Apache-2.0
//! The layout that the numbers of a `Draft` array state for its copies.

use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::{FiniteVector3, UnitVector3};

use super::copies::{vector, Refusal};
use super::single_value;
use crate::native::frame::FiniteFrame;
use crate::native::{ProductNodeRecord, PropertyRecord};

/// Slack on a stored full turn, for an angle a unit conversion rounds.
const EPS_FULL_TURN_DEGREES: f64 = 1.0e-9;

/// The index in `ArrayType` of an array along three directions.
const ORTHO: &str = "0";
/// The index in `ArrayType` of an array about an axis.
const POLAR: &str = "1";

/// An array whose numbers give the stored placement of each of its copies.
pub(crate) struct CopyPattern {
    pub(crate) object: String,
    pub(crate) layout: CopyLayout,
}

/// The numbers of an array, with the first copy as the start.
pub(crate) enum CopyLayout {
    /// The directions that place copies, in the order X, Y, Z. The last one
    /// varies fastest in the order of the copies.
    Ortho(Vec<CopyRun>),
    Polar {
        count: u32,
        /// The angle from the first copy to the last, or 360 for a full turn.
        degrees: f64,
        axis: Vector3,
        center: Vector3,
    },
}

/// One direction of an array.
pub(crate) struct CopyRun {
    /// `X`, `Y`, or `Z`, the end of its property names.
    pub(crate) name: &'static str,
    pub(crate) count: u32,
    pub(crate) interval: Vector3,
}

/// The layout of the array `record`, whose properties are `owned`.
pub(super) fn read(
    record: &ProductNodeRecord,
    owned: &[&PropertyRecord],
) -> Result<CopyPattern, Refusal> {
    let one = [1.0; 3];
    if record.scale().is_some_and(|scale| scale != one)
        || record
            .element_scales()
            .iter()
            .any(|scale| scale.get() != one)
    {
        return Err("its copies are scaled".into());
    }
    let kind = property(owned, "ArrayType").ok_or("it stores no ArrayType")?;
    let kind = kind
        .values()
        .first()
        .filter(|value| kind.type_name == "App::PropertyEnumeration" && value.tag == "Integer")
        .and_then(|value| value.attributes.get("value"))
        .map(String::as_str);
    let layout = match kind {
        Some(ORTHO) => ortho(owned)?,
        Some(POLAR) => polar(owned)?,
        _ => return Err("its ArrayType is neither ortho nor polar".into()),
    };
    agree(&layout, record.element_transforms())?;
    // The numbers give these copies, but no circular layout states them.
    if layout.turns_back_a_full_turn() {
        return Err("its Angle of -360 degrees places the last copy on the first, and a circular pattern reads a span of a full turn as equal steps".into());
    }
    Ok(CopyPattern {
        object: record.object.clone(),
        layout,
    })
}

/// Whether the expression engine of `owned` binds `path`.
fn is_bound(owned: &[&PropertyRecord], path: &str) -> bool {
    property(owned, "ExpressionEngine").is_some_and(|engine| {
        engine.values().iter().any(|value| {
            value.tag == "Expression"
                && value
                    .attributes
                    .get("path")
                    .is_some_and(|stored| stored.strip_prefix('.').unwrap_or(stored) == path)
        })
    })
}

fn property<'a>(owned: &[&'a PropertyRecord], name: &str) -> Option<&'a PropertyRecord> {
    owned.iter().copied().find(|property| property.name == name)
}

fn ortho(owned: &[&PropertyRecord]) -> Result<CopyLayout, Refusal> {
    let mut runs = Vec::new();
    for name in ["X", "Y", "Z"] {
        let number = format!("Number{name}");
        let count = count(owned, &number)?;
        let interval = stored_vector(owned, &format!("Interval{name}"))?;
        let has_direction = UnitVector3::normalized(interval).is_some();
        if count > 1 && !has_direction {
            return Err(Refusal::Reason(format!("Interval{name} has no direction")));
        }
        if count > 1 || (has_direction && is_bound(owned, &number)) {
            runs.push(CopyRun {
                name,
                count,
                interval,
            });
        }
    }
    Ok(CopyLayout::Ortho(runs))
}

fn polar(owned: &[&PropertyRecord]) -> Result<CopyLayout, Refusal> {
    if property(owned, "AxisReference").is_some_and(|reference| {
        let mut links = reference.links().iter().flatten();
        links.any(|link| link.document().is_some() || link.object().is_some())
    }) {
        return Err("AxisReference replaces its Axis and Center".into());
    }
    if let Some(interval) = property(owned, "IntervalAxis") {
        let interval = vector(interval).ok_or("IntervalAxis does not read")?;
        if interval != Vector3::new(0.0, 0.0, 0.0) {
            return Err("IntervalAxis moves its copies along the axis".into());
        }
    }
    let axis = stored_vector(owned, "Axis")?;
    if UnitVector3::normalized(axis).is_none() {
        return Err("Axis has no direction".into());
    }
    let angle = property(owned, "Angle").ok_or("it stores no Angle")?;
    let degrees = single_value(angle, "App::PropertyAngle", "Angle", "Float")?
        .attributes
        .get("value")
        .and_then(|value| value.parse::<f64>().ok())
        .filter(|degrees| degrees.is_finite() && *degrees != 0.0)
        .ok_or("Angle turns no copy")?;
    Ok(CopyLayout::Polar {
        count: count(owned, "NumberPolar")?,
        degrees,
        axis,
        center: stored_vector(owned, "Center")?,
    })
}

fn count(owned: &[&PropertyRecord], name: &str) -> Result<u32, Refusal> {
    let missing = || Refusal::Reason(format!("{name} is no number of copies"));
    let property = property(owned, name).ok_or_else(missing)?;
    single_value(property, "App::PropertyInteger", name, "Integer")?
        .attributes
        .get("value")
        .and_then(|value| value.parse::<u32>().ok())
        .filter(|count| *count > 0)
        .ok_or_else(missing)
}

fn stored_vector(owned: &[&PropertyRecord], name: &str) -> Result<Vector3, Refusal> {
    property(owned, name)
        .and_then(vector)
        .ok_or_else(|| Refusal::Reason(format!("{name} does not read")))
}

/// Refuses `layout` where it does not give each of `copies`, in order, from
/// the first.
fn agree(layout: &CopyLayout, copies: &[FiniteFrame]) -> Result<(), Refusal> {
    let numbers = match layout {
        CopyLayout::Ortho(runs) => runs.iter().try_fold(1_usize, |total, run| {
            total.checked_mul(usize::try_from(run.count).ok()?)
        }),
        CopyLayout::Polar { count, .. } => usize::try_from(*count).ok(),
    };
    if numbers != Some(copies.len()) {
        return Err(Refusal::Reason(format!(
            "its numbers do not give its {} copies",
            copies.len()
        )));
    }
    let Some(first) = copies.first() else {
        return Err("it has no copy".into());
    };
    for (position, stored) in copies.iter().enumerate() {
        let agrees = layout
            .motion(position)
            .and_then(|motion| motion.compose(first.transform()).ok())
            .is_some_and(|stated| crate::brep::copies::agrees(stated, stored.transform()));
        if !agrees {
            return Err(Refusal::Reason(format!(
                "its numbers do not give the stored placement of copy {position}"
            )));
        }
    }
    Ok(())
}

impl CopyLayout {
    /// Whether `Angle` is 360, which `Draft` divides into `count` equal steps.
    /// It divides any other angle, -360 included, into `count - 1` steps.
    fn is_full_turn(&self) -> bool {
        matches!(self, Self::Polar { degrees, .. }
            if (degrees - 360.0).abs() <= EPS_FULL_TURN_DEGREES)
    }

    /// Whether `Angle` is -360.
    fn turns_back_a_full_turn(&self) -> bool {
        matches!(self, Self::Polar { degrees, .. }
            if (degrees + 360.0).abs() <= EPS_FULL_TURN_DEGREES)
    }

    /// The coordinate of copy `position` along each run.
    pub(crate) fn index(&self, position: usize) -> Option<Vec<i32>> {
        match self {
            Self::Polar { .. } => Some(vec![i32::try_from(position).ok()?]),
            Self::Ortho(runs) => {
                let mut rest = position;
                let mut index = Vec::new();
                for run in runs.iter().rev() {
                    let count = usize::try_from(run.count).ok()?;
                    index.push(i32::try_from(rest.checked_rem(count)?).ok()?);
                    rest = rest.checked_div(count)?;
                }
                index.reverse();
                Some(index)
            }
        }
    }

    /// The motion that takes the first copy to copy `position`.
    fn motion(&self, position: usize) -> Option<Transform> {
        let index = self.index(position)?;
        match self {
            Self::Ortho(runs) => {
                let moved = runs
                    .iter()
                    .zip(index)
                    .fold(Vector3::new(0.0, 0.0, 0.0), |moved, (run, step)| {
                        moved + run.interval.scale(f64::from(step))
                    });
                Some(Transform::identity().with_translation(FiniteVector3::new(moved)?))
            }
            Self::Polar {
                count,
                degrees,
                axis,
                center,
            } => {
                let gaps = if self.is_full_turn() {
                    *count
                } else {
                    count.checked_sub(1)?.max(1)
                };
                let step = f64::from(*index.first()?);
                turn(
                    *UnitVector3::normalized(*axis)?.as_raw(),
                    *center,
                    degrees.to_radians() * step / f64::from(gaps),
                )
            }
        }
    }
}

/// The right-handed turn by `angle` about the line through `center` along the
/// unit vector `axis`.
fn turn(axis: Vector3, center: Vector3, angle: f64) -> Option<Transform> {
    let (sin, cos) = angle.portable_sin_cos();
    let Vector3 { x, y, z } = axis;
    let versine = 1.0 - cos;
    let linear = [
        [
            x * x * versine + cos,
            x * y * versine - z * sin,
            x * z * versine + y * sin,
        ],
        [
            y * x * versine + z * sin,
            y * y * versine + cos,
            y * z * versine - x * sin,
        ],
        [
            z * x * versine - y * sin,
            z * y * versine + x * sin,
            z * z * versine + cos,
        ],
    ];
    let place = |row: [f64; 3], at: f64| {
        let moved = Vector3::new(row[0], row[1], row[2]).dot(center);
        [row[0], row[1], row[2], at - moved]
    };
    Transform::affine([
        place(linear[0], center.x),
        place(linear[1], center.y),
        place(linear[2], center.z),
    ])
}

#[cfg(test)]
mod tests {
    use super::{turn, CopyLayout, CopyRun};
    use cadmpeg_ir::math::{Point3, Vector3};

    #[test]
    fn the_last_direction_varies_fastest() {
        let run = |name, count| CopyRun {
            name,
            count,
            interval: Vector3::new(1.0, 0.0, 0.0),
        };
        let layout = CopyLayout::Ortho(vec![run("X", 2), run("Z", 3)]);
        let indices = (0..6)
            .map(|position| layout.index(position).expect("index"))
            .collect::<Vec<_>>();
        assert_eq!(
            indices,
            [[0, 0], [0, 1], [0, 2], [1, 0], [1, 1], [1, 2]].map(Vec::from)
        );
    }

    #[test]
    fn a_turn_is_right_handed_about_its_center() {
        let turned = turn(
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            std::f64::consts::FRAC_PI_2,
        )
        .and_then(|turn| turn.apply_point(Point3::new(3.0, 0.0, 5.0)))
        .expect("turned point")
        .get();
        assert!((turned.x - 1.0).abs() < 1.0e-12);
        assert!((turned.y - 2.0).abs() < 1.0e-12);
        assert!((turned.z - 5.0).abs() < 1.0e-12);
    }
}
