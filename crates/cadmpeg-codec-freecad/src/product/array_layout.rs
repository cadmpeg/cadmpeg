// SPDX-License-Identifier: Apache-2.0
//! The layout that the numbers of a `Draft` array state for its copies.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{FiniteVector3, UnitVector3};
use cadmpeg_ir::transform::{Transform, Turn};

use super::copies::{vector, Refusal};
use super::{bool_value, single_link, single_value};
use crate::enumeration::Enumeration;
use crate::native::frame::FiniteFrame;
use crate::native::{parse_finite, ObjectRecord, ProductNodeRecord, PropertyRecord};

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
    Path {
        path_object: String,
        count: u32,
        span: f64,
        step: Vector3,
    },
}

pub(crate) struct CopyRun {
    pub(crate) name: &'static str,
    pub(crate) count: u32,
    pub(crate) interval: Vector3,
}

pub(super) fn read<'a, 'b>(
    ctx: &DecodeContext<'_>,
    record: &ProductNodeRecord,
    owned: &[&PropertyRecord],
    path_array: bool,
    lookup: impl Fn(&str) -> Option<(&'a ObjectRecord, &'b [&'a PropertyRecord])>,
) -> Result<CopyPattern, Refusal>
where
    'a: 'b,
{
    let one = [1.0; 3];
    if record.scale().is_some_and(|scale| scale != one)
        || record
            .element_scales()
            .iter()
            .any(|scale| scale.get() != one)
    {
        return Err("its copies are scaled".into());
    }
    let layout = if let Some(kind) = property(owned, "ArrayType") {
        let kind = Enumeration::of(kind).and_then(|kind| kind.entry(&[ORTHO, POLAR]));
        match kind {
            Some(ORTHO) => ortho(owned)?,
            Some(POLAR) => polar(owned)?,
            _ => return Err("its ArrayType is neither ortho nor polar".into()),
        }
    } else if path_array && property(owned, "PathObject").is_some() {
        read_path(ctx, owned, 2, lookup)?
    } else {
        return Err("it stores no ArrayType".into());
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
    check_bound: bool,
    mut read_count: impl FnMut(&str) -> Result<u32, E>,
    mut read_interval: impl FnMut(&str) -> Result<Vector3, E>,
    no_direction: impl Fn(&'static str) -> E,
) -> Result<Vec<CopyRun>, E> {
    let mut runs = Vec::new();
    for (name, count_name, interval_name) in [
        ("X", "NumberX", "IntervalX"),
        ("Y", "NumberY", "IntervalY"),
        ("Z", "NumberZ", "IntervalZ"),
    ] {
        let count = read_count(count_name)?;
        if count <= 1 && !(check_bound && is_bound(owned, count_name)) {
            continue;
        }
        let interval = read_interval(interval_name)?;
        let has_direction = UnitVector3::normalized(interval).is_some();
        if count > 1 && !has_direction {
            return Err(no_direction(name));
        }
        if count > 1 || has_direction {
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
        true,
        |name| count(owned, name),
        |name| stored_vector(owned, name),
        |name| Refusal::Reason(format!("Interval{name} has no direction")),
    )
    .map(CopyLayout::Ortho)
}

pub(crate) fn check_polar_axes(owned: &[&PropertyRecord]) -> Result<(), &'static str> {
    if property(owned, "AxisReference").is_some_and(|reference| {
        reference
            .links()
            .iter()
            .flatten()
            .any(|link| link.document().is_some() || link.object().is_some())
    }) {
        return Err("AxisReference replaces its Axis and Center");
    }
    if let Some(interval) = property(owned, "IntervalAxis") {
        let interval = vector(interval).ok_or("IntervalAxis does not read")?;
        if interval != Vector3::new(0.0, 0.0, 0.0) {
            return Err("IntervalAxis moves its copies along the axis");
        }
    }
    Ok(())
}

fn polar(owned: &[&PropertyRecord]) -> Result<CopyLayout, Refusal> {
    check_polar_axes(owned)?;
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

pub(crate) fn read_path<'a, 'b>(
    ctx: &DecodeContext<'_>,
    owned: &[&PropertyRecord],
    min_count: u32,
    lookup: impl Fn(&str) -> Option<(&'a ObjectRecord, &'b [&'a PropertyRecord])>,
) -> Result<CopyLayout, Refusal>
where
    'a: 'b,
{
    let path_prop = property(owned, "PathObject").ok_or("it stores no PathObject")?;
    let expected = if path_prop.type_name == "App::PropertyLinkGlobal" {
        "App::PropertyLinkGlobal"
    } else {
        "App::PropertyLink"
    };
    let link = single_link(path_prop, expected, "Link", "PathObject")?
        .filter(|link| link.document().is_none() && link.subelements().is_empty())
        .ok_or("PathObject names no local object")?;
    let path_object = link.object().ok_or("PathObject names no local object")?;
    if let Some(subs) = property(owned, "PathSubelements") {
        let entries = subs.links().iter().flatten().collect::<Vec<_>>();
        let selects_sole_edge = matches!(
            entries.as_slice(),
            [entry]
                if entry.document().is_none()
                    && entry.object() == Some(path_object)
                    && entry.subelements() == ["Edge1"]
        );
        let empty = entries
            .iter()
            .all(|entry| entry.object().is_none() && entry.subelements().is_empty());
        if !empty && !selects_sole_edge {
            return Err("PathSubelements restricts the copies to subelements".into());
        }
    }
    if let Some(align) = property(owned, "Align") {
        if bool_value(align, "Align")? {
            return Err("Align orients copies along the path".into());
        }
    }
    let count = count(owned, "Count")?;
    if count < min_count {
        return Err(Refusal::Reason(format!("Count is below {min_count}")));
    }
    let start_offset = length_or_zero(owned, "StartOffset")?;
    let end_offset = length_or_zero(owned, "EndOffset")?;
    let (target, target_props) =
        lookup(path_object).ok_or("PathObject names an object the document does not hold")?;
    if target.type_name != "Sketcher::SketchObject" {
        return Err("PathObject is not a Sketcher::SketchObject".into());
    }
    let segment = single_sketch_line(ctx, target_props)?;
    let placement = match property(target_props, "Placement") {
        Some(placement) => crate::placement::own_placement_matrix(placement)?
            .ok_or("PathObject Placement is not stated")?
            .transform(),
        None if property(target_props, "AttachmentSupport").is_some() => {
            return Err("PathObject has no stored Placement".into());
        }
        None => Transform::identity(),
    };
    let rows = placement.rows();
    let world = Vector3::new(
        rows[0][0] * segment.x + rows[0][1] * segment.y + rows[0][2] * segment.z,
        rows[1][0] * segment.x + rows[1][1] * segment.y + rows[1][2] * segment.z,
        rows[2][0] * segment.x + rows[2][1] * segment.y + rows[2][2] * segment.z,
    );
    let length = world.norm();
    if !length.is_finite() || length <= 0.0 {
        return Err("PathObject offsets leave no positive span".into());
    }
    let (span, step) = if count == 1 {
        (0.0, Vector3::new(0.0, 0.0, 0.0))
    } else {
        let span = length - start_offset - end_offset;
        if !span.is_finite() || span <= 0.0 {
            return Err("PathObject offsets leave no positive span".into());
        }
        let gaps = f64::from(count.checked_sub(1).ok_or("Count is below 2")?);
        (span, world.scale((span / gaps) / length))
    };
    Ok(CopyLayout::Path {
        path_object: target.id().to_owned(),
        count,
        span,
        step,
    })
}

fn length_or_zero(owned: &[&PropertyRecord], name: &str) -> Result<f64, Refusal> {
    let Some(prop) = property(owned, name) else {
        return Ok(0.0);
    };
    let value = single_value(prop, "App::PropertyLength", name, "Float")?
        .attributes
        .get("value")
        .and_then(|value| parse_finite(value))
        .filter(|value| *value >= 0.0)
        .ok_or_else(|| Refusal::Reason(format!("{name} is not a nonnegative length")))?;
    Ok(value)
}

fn single_sketch_line(
    ctx: &DecodeContext<'_>,
    owned: &[&PropertyRecord],
) -> Result<Vector3, Refusal> {
    let geometry = property(owned, "Geometry").ok_or("PathObject stores no Geometry")?;
    if geometry.type_name != "Part::PropertyGeometryList" {
        return Err("PathObject Geometry is not a Part::PropertyGeometryList".into());
    }
    let xml = ctx.parse_xml(geometry.xml.text(), "FreeCAD XML tree")?;
    let mut containers = xml
        .tree()
        .root_element()
        .children()
        .filter(|node| node.is_element() && node.has_tag_name("GeometryList"));
    let Some(container) = containers.next() else {
        return Err("PathObject Geometry has no GeometryList".into());
    };
    if containers.next().is_some()
        || xml
            .tree()
            .descendants()
            .filter(|node| node.has_tag_name("GeometryList"))
            .count()
            != 1
    {
        return Err("PathObject Geometry must contain one GeometryList".into());
    }
    let declared = container
        .attribute("count")
        .and_then(|value| value.parse::<usize>().ok())
        .ok_or("PathObject GeometryList has an invalid count")?;
    let records = container
        .children()
        .filter(|node| node.is_element() && node.has_tag_name("Geometry"))
        .collect::<Vec<_>>();
    if records.len() != declared {
        return Err("PathObject GeometryList count does not match its records".into());
    }
    let mut lines = records
        .into_iter()
        .filter(|node| !is_construction_geometry(*node));
    let Some(node) = lines.next() else {
        return Err("PathObject has no non-construction geometry".into());
    };
    if lines.next().is_some() {
        return Err("PathObject has more than one non-construction curve".into());
    }
    if node.attribute("type") != Some("Part::GeomLineSegment") {
        return Err("PathObject curve is not a line segment".into());
    }
    let mut carriers = node.children().filter(|child| {
        child.is_element()
            && !matches!(
                child.tag_name().name(),
                "Construction" | "GeoExtensions" | "UID"
            )
    });
    let carrier = carriers
        .next()
        .filter(|carrier| carrier.has_tag_name("LineSegment"))
        .ok_or("PathObject line segment has no LineSegment carrier")?;
    if carriers.next().is_some() {
        return Err("PathObject line segment has multiple carriers".into());
    }
    let coord = |attr: &str| {
        carrier
            .attribute(attr)
            .and_then(parse_finite)
            .ok_or_else(|| Refusal::Reason(format!("PathObject line segment lacks {attr}")))
    };
    let coord_opt = |attr: &str| match carrier.attribute(attr) {
        Some(text) => parse_finite(text)
            .ok_or_else(|| Refusal::Reason(format!("PathObject line segment has invalid {attr}"))),
        None => Ok(0.0),
    };
    Ok(Vector3::new(
        coord("EndX")? - coord("StartX")?,
        coord("EndY")? - coord("StartY")?,
        coord_opt("EndZ")? - coord_opt("StartZ")?,
    ))
}

fn is_construction_geometry(node: roxmltree::Node<'_, '_>) -> bool {
    let mut stated = node
        .descendants()
        .filter(|child| child.has_tag_name("Construction"))
        .peekable();
    if stated.peek().is_some() {
        return stated.any(|child| child.attribute("value").is_some_and(|value| value != "0"));
    }
    node.descendants().any(|child| {
        child.has_tag_name("GeoExtension")
            && child.attribute("type") == Some("Sketcher::SketchGeometryExtension")
            && child
                .attribute("geometryModeFlags")
                .is_some_and(|flags| flags.chars().rev().nth(1) == Some('1'))
    })
}

pub(crate) fn agree(layout: &CopyLayout, copies: &[FiniteFrame]) -> Result<(), Refusal> {
    let numbers = match layout {
        CopyLayout::Ortho(runs) => runs.iter().try_fold(1_usize, |total, run| {
            total.checked_mul(usize::try_from(run.count).ok()?)
        }),
        CopyLayout::Polar { count, .. } | CopyLayout::Path { count, .. } => {
            usize::try_from(*count).ok()
        }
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
            Self::Polar { .. } | Self::Path { .. } => Some(vec![i32::try_from(position).ok()?]),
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
            Self::Path { step, .. } => {
                let moved = step.scale(f64::from(*index.first()?));
                Some(Transform::identity().with_translation(FiniteVector3::new(moved)?))
            }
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
