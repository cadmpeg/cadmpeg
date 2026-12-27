// SPDX-License-Identifier: Apache-2.0
//! The layout that the numbers of a `Draft` array state for its copies.

use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::transform::{Transform, Turn};
use cadmpeg_ir::units::{FiniteVector3, UnitVector3};

use super::copies::{vector, Refusal};
use super::single_value;
use crate::enumeration::Enumeration;
use crate::native::frame::FiniteFrame;
use crate::native::{ProductNodeRecord, PropertyRecord};

pub(crate) const EPS_FULL_TURN_DEGREES: f64 = 1.0e-9;

const ORTHO: &str = "ortho";
const POLAR: &str = "polar";

pub(crate) struct CopyPattern {
    pub(crate) object: String,
    pub(crate) layout: CopyLayout,
}

pub(crate) enum CopyLayout {
    Ortho(Vec<CopyRun>),
    Polar {
        count: u32,
        degrees: f64,
        axis: Vector3,
        center: Vector3,
    },
}

pub(crate) struct CopyRun {
    pub(crate) name: &'static str,
    pub(crate) count: u32,
    pub(crate) interval: Vector3,
}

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
    let kind = Enumeration::of(kind).and_then(|kind| kind.entry(&[ORTHO, POLAR]));
    let layout = match kind {
        Some(ORTHO) => ortho(owned)?,
        Some(POLAR) => polar(owned)?,
        _ => return Err("its ArrayType is neither ortho nor polar".into()),
    };
    agree(&layout, record.element_transforms())?;
    if layout.turns_back_a_full_turn() {
        return Err("its Angle of -360 degrees places the last copy on the first, and a circular pattern reads a span of a full turn as equal steps".into());
    }
    Ok(CopyPattern {
        object: record.object.clone(),
        layout,
    })
}

fn is_bound(owned: &[&PropertyRecord], path: &str) -> bool {
    property(owned, "ExpressionEngine")
        .is_some_and(|engine| engine.bindings().any(|binding| binding.path == path))
}

fn property<'a>(owned: &[&'a PropertyRecord], name: &str) -> Option<&'a PropertyRecord> {
    owned.iter().copied().find(|property| property.name == name)
}

pub(crate) fn is_full_turn(degrees: f64) -> bool {
    (degrees - 360.0).abs() <= EPS_FULL_TURN_DEGREES
}

pub(crate) fn read_ortho<E>(
    owned: &[&PropertyRecord],
    mut read_count: impl FnMut(&[&PropertyRecord], &str) -> Result<u32, E>,
    mut read_vector: impl FnMut(&[&PropertyRecord], &str) -> Result<Vector3, E>,
    mut keep: impl FnMut(&[&PropertyRecord], &str, u32, bool) -> bool,
    mut no_direction: impl FnMut(&'static str) -> E,
) -> Result<Vec<CopyRun>, E> {
    let mut runs = Vec::new();
    for name in ["X", "Y", "Z"] {
        let number = format!("Number{name}");
        let count = read_count(owned, &number)?;
        let interval = read_vector(owned, &format!("Interval{name}"))?;
        let has_direction = UnitVector3::normalized(interval).is_some();
        if count > 1 && !has_direction {
            return Err(no_direction(name));
        }
        if keep(owned, &number, count, has_direction) {
            runs.push(CopyRun {
                name,
                count,
                interval,
            });
        }
    }
    Ok(runs)
}

fn ortho(owned: &[&PropertyRecord]) -> Result<CopyLayout, Refusal> {
    read_ortho(
        owned,
        count,
        stored_vector,
        |owned, number, count, has_direction| {
            count > 1 || (has_direction && is_bound(owned, number))
        },
        |name| Refusal::Reason(format!("Interval{name} has no direction")),
    )
    .map(CopyLayout::Ortho)
}

pub(crate) fn read_polar<E>(
    owned: &[&PropertyRecord],
    mut read_count: impl FnMut(&[&PropertyRecord], &str) -> Result<u32, E>,
    mut read_angle: impl FnMut(&[&PropertyRecord], &str) -> Result<f64, E>,
    mut read_axis: impl FnMut(&[&PropertyRecord], &str) -> Result<Vector3, E>,
    mut read_center: impl FnMut(&[&PropertyRecord], &str) -> Result<Vector3, E>,
    mut rejected: impl FnMut(&'static str) -> E,
) -> Result<CopyLayout, E> {
    if property(owned, "AxisReference").is_some_and(|reference| {
        reference
            .links()
            .iter()
            .flatten()
            .any(|link| link.document().is_some() || link.object().is_some())
    }) {
        return Err(rejected("AxisReference replaces its Axis and Center"));
    }
    if let Some(interval) = property(owned, "IntervalAxis") {
        let interval = vector(interval).ok_or_else(|| rejected("IntervalAxis does not read"))?;
        if interval != Vector3::new(0.0, 0.0, 0.0) {
            return Err(rejected("IntervalAxis moves its copies along the axis"));
        }
    }
    let axis = read_axis(owned, "Axis")?;
    if UnitVector3::normalized(axis).is_none() {
        return Err(rejected("Axis has no direction"));
    }
    let degrees = read_angle(owned, "Angle")?;
    Ok(CopyLayout::Polar {
        count: read_count(owned, "NumberPolar")?,
        degrees,
        axis,
        center: read_center(owned, "Center")?,
    })
}

fn polar(owned: &[&PropertyRecord]) -> Result<CopyLayout, Refusal> {
    read_polar(
        owned,
        count,
        |owned, name| {
            let angle = property(owned, name).ok_or("it stores no Angle")?;
            single_value(angle, "App::PropertyAngle", name, "Float")?
                .attributes
                .get("value")
                .and_then(|value| value.parse::<f64>().ok())
                .filter(|degrees| degrees.is_finite() && *degrees != 0.0)
                .ok_or_else(|| Refusal::Reason("Angle turns no copy".into()))
        },
        stored_vector,
        stored_vector,
        |reason| Refusal::Reason(reason.to_owned()),
    )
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
    fn is_full_turn(&self) -> bool {
        matches!(self, Self::Polar { degrees, .. } if is_full_turn(*degrees))
    }

    fn turns_back_a_full_turn(&self) -> bool {
        matches!(self, Self::Polar { degrees, .. }
            if (degrees + 360.0).abs() <= EPS_FULL_TURN_DEGREES)
    }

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
                let angle = degrees.to_radians() * step / f64::from(gaps);
                let center = Point3::new(center.x, center.y, center.z);
                Turn::new(UnitVector3::normalized(*axis)?, angle)
                    .transform(center)
                    .map(Transform::from)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{CopyLayout, CopyRun};
    use cadmpeg_ir::math::Vector3;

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
}
