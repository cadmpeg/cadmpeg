use super::super::sketch_lists::{
    curve_form, external_record, identifier_trailer_line, off_chord_arc, record_role,
    record_selector, spatial_coordinates_at, CurveForm, ListedRecord, SketchRecordLists,
};
use crate::design_read::sketches::{SketchGeometry, SketchGeometryDefinition};
use crate::design_read::spatial_sketches::SpatialSketchGeometry;
use crate::records::FeatureInputLane;
use cadmpeg_core::decode::View;
use cadmpeg_ir::math::{Point2, Point3};

const PATH_JOIN_TOLERANCE_MM: f64 = 1.0e-7;
/// The distance within which a path curve and a sketch entity are one curve.
const SAME_CURVE_TOLERANCE_MM: f64 = 1.0e-7;
// resource-cap: MAX_SWEEP_PATH_CURVES = 4
const MAX_SWEEP_PATH_CURVES: usize = 1024;

/// A reading of a path curve record that the format does not establish.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Assumption {
    /// An unframed spatial line with an identifier trailer, read by one-based
    /// position in the primary-point roster.
    Roster,
    /// The endpoint indices of a curve record of a curve list of a spatial
    /// sketch, read as point-record positions by the basis that the curve
    /// lists of a planar sketch establish. No stored result tests that basis
    /// in a spatial sketch.
    PointBasis,
    /// The selected curves form one chain or one cycle, but their stored
    /// directions are not already one open chain. A path of one full circle
    /// uses the same reading.
    Orientation,
}

/// The ordered curves of one path, and whether that order assumes a direction
/// the records do not already state.
pub(super) struct ReadPath<G> {
    pub(super) curves: Vec<Curve<G>>,
    pub(super) orientation_assumed: bool,
}

#[derive(Clone)]
pub(super) struct Curve<G> {
    pub(super) offset: usize,
    pub(super) native: String,
    pub(super) geometry: G,
    pub(super) start: Point3,
    pub(super) end: Point3,
    pub(super) assumed: Option<Assumption>,
}

/// Whether `left` and `right` are one line or one arc, as two readings of the
/// same record differ in the last digits of their coordinates.
pub(super) fn same_curve(left: &SketchGeometry, right: &SketchGeometry) -> bool {
    let near = |left: Point2, right: Point2| {
        (left.u - right.u).abs() <= SAME_CURVE_TOLERANCE_MM
            && (left.v - right.v).abs() <= SAME_CURVE_TOLERANCE_MM
    };
    match (left.definition(), right.definition()) {
        (
            SketchGeometryDefinition::Line { start, end },
            SketchGeometryDefinition::Line {
                start: other_start,
                end: other_end,
            },
        ) => near(start.get(), other_start.get()) && near(end.get(), other_end.get()),
        (
            SketchGeometryDefinition::Arc {
                center,
                radius,
                start_angle,
                end_angle,
            },
            SketchGeometryDefinition::Arc {
                center: other_center,
                radius: other_radius,
                start_angle: other_start,
                end_angle: other_end,
            },
        ) => {
            let apart = |left: f64, right: f64| {
                let turn = (left - right).rem_euclid(std::f64::consts::TAU);
                turn.min(std::f64::consts::TAU - turn) * radius.get()
            };
            near(center.get(), other_center.get())
                && (radius.get() - other_radius.get()).abs() <= SAME_CURVE_TOLERANCE_MM
                && apart(start_angle.get(), other_start.get()) <= SAME_CURVE_TOLERANCE_MM
                && apart(end_angle.get(), other_end.get()) <= SAME_CURVE_TOLERANCE_MM
        }
        (
            SketchGeometryDefinition::Circle { center, radius },
            SketchGeometryDefinition::Circle {
                center: other_center,
                radius: other_radius,
            },
        ) => {
            near(center.get(), other_center.get())
                && (radius.get() - other_radius.get()).abs() <= SAME_CURVE_TOLERANCE_MM
        }
        _ => false,
    }
}

fn planar_ends(geometry: &SketchGeometry) -> Option<(Point3, Point3)> {
    let point = |point: Point2| Point3::new(point.u, point.v, 0.0);
    match geometry.definition() {
        SketchGeometryDefinition::Line { start, end } => {
            Some((point(start.get()), point(end.get())))
        }
        SketchGeometryDefinition::Arc {
            center,
            radius,
            start_angle,
            end_angle,
        } => {
            let at = |angle: f64| {
                Point3::new(
                    center.get().u + radius.get() * angle.cos(),
                    center.get().v + radius.get() * angle.sin(),
                    0.0,
                )
            };
            Some((at(start_angle.get()), at(end_angle.get())))
        }
        SketchGeometryDefinition::Circle { center, radius } => {
            let point = Point3::new(center.get().u + radius.get(), center.get().v, 0.0);
            Some((point, point))
        }
        _ => None,
    }
}

/// Selector bit 0 is not a sketch curve. Selector bit 3 is construction geometry.
const NOT_A_PATH_MEMBER: u16 = 1 | 8;

fn selected_curve(payload: &[u8], offset: usize) -> bool {
    record_role(payload, offset) == Some(1)
        && record_selector(payload, offset)
            .is_some_and(|selector| selector & NOT_A_PATH_MEMBER == 0)
}

pub(super) fn planar(
    lane: &FeatureInputLane,
    owner: &str,
    classes: Option<&std::collections::HashMap<u16, String>>,
) -> Option<ReadPath<SketchGeometry>> {
    let lists = SketchRecordLists::new(&lane.native_payload);
    let owned = lane
        .sketch_entities
        .iter()
        .filter(|marker| marker.feature_ref.as_deref() == Some(owner))
        .collect::<Vec<_>>();
    let mut sketches = std::collections::BTreeSet::new();
    for marker in &owned {
        let offset = usize::try_from(marker.offset()).ok()?;
        if let Some(ListedRecord::Curve { sketch, .. }) = lists.record(offset) {
            sketches.insert(sketch.point(0)?);
        }
    }
    for offset in lists.curves_in(0..lane.native_payload.len()) {
        let Some(ListedRecord::Curve {
            sketch,
            later: false,
        }) = lists.record(offset)
        else {
            continue;
        };
        if sketches.contains(&sketch.point(0)?)
            && selected_curve(&lane.native_payload, offset)
            && !owned
                .iter()
                .any(|marker| usize::try_from(marker.offset()).ok() == Some(offset))
        {
            return None;
        }
    }
    let mut curves = Vec::new();
    for marker in lane
        .sketch_entities
        .iter()
        .filter(|marker| marker.feature_ref.as_deref() == Some(owner))
    {
        let offset = usize::try_from(marker.offset()).ok()?;
        if !selected_curve(&lane.native_payload, offset) {
            continue;
        }
        match lists.record(offset) {
            Some(ListedRecord::Point | ListedRecord::Curve { later: true, .. }) => continue,
            Some(ListedRecord::Curve { later: false, .. }) => {}
            _ => return None,
        }
        // The record's own geometry from the point records of its sketch, with
        // no chord test: the projection only scales, so it cannot move an arc's
        // ends off its endpoint point records.
        let entity = off_chord_arc(
            &lane.native_payload,
            &lists,
            offset,
            &|[u, v]| Some(Point2::new(u * 1000.0, v * 1000.0)),
            classes,
        )?;
        let assumed = None;
        let geometry = entity.geometry;
        if matches!(geometry.definition(), SketchGeometryDefinition::Line { start, end } if start == end)
        {
            return None;
        }
        let (start, end) = planar_ends(&geometry)?;
        if curves.len() == MAX_SWEEP_PATH_CURVES {
            return None;
        }
        curves.push(Curve {
            offset,
            native: marker.id().to_owned(),
            geometry,
            start,
            end,
            assumed,
        });
    }
    read_planar(curves)
}

fn read_planar(curves: Vec<Curve<SketchGeometry>>) -> Option<ReadPath<SketchGeometry>> {
    let circle = |curve: &Curve<SketchGeometry>| {
        matches!(
            curve.geometry.definition(),
            SketchGeometryDefinition::Circle { .. }
        )
    };
    if curves.len() == 1 && curves.first().is_some_and(circle) {
        return Some(ReadPath {
            curves,
            orientation_assumed: true,
        });
    }
    if curves.iter().any(circle) {
        return None;
    }
    let (curves, orientation_assumed) = ordered(curves)?;
    Some(ReadPath {
        curves,
        orientation_assumed,
    })
}

pub(super) fn spatial(
    lane: &FeatureInputLane,
    owner: &str,
) -> Option<ReadPath<SpatialSketchGeometry>> {
    let payload = &lane.native_payload;
    let lists = SketchRecordLists::new(payload);
    let points = spatial_primary_points(lane, owner);
    let mut curves = Vec::new();
    for marker in lane
        .sketch_entities
        .iter()
        .filter(|marker| marker.feature_ref.as_deref() == Some(owner))
    {
        let offset = usize::try_from(marker.offset()).ok()?;
        if !selected_curve(payload, offset) {
            continue;
        }
        let sketch = match lists.record(offset) {
            Some(ListedRecord::Curve { sketch, later }) => {
                let first = sketch.point(0)?;
                let owner_of_points = lane
                    .sketch_entities
                    .iter()
                    .find(|marker| usize::try_from(marker.offset()).ok() == Some(first))
                    .and_then(|marker| marker.feature_ref.as_deref());
                if owner_of_points.is_some_and(|value| value != owner) {
                    None
                } else if later {
                    return None;
                } else {
                    Some(sketch)
                }
            }
            Some(_) => continue,
            None => None,
        };
        let form = curve_form(payload, offset);
        let CurveForm::Line { start, end } = (match (form, sketch) {
            // An unlisted primary point record is read through the point roster; any
            // other unlisted selected record may be a path member, so the path stays native.
            (None, None) if record_selector(payload, offset)? & 15 == 4 => {
                continue;
            }
            (None, None) => return None,
            (Some(form), _) => form,
            (None, Some(_)) => return None,
        }) else {
            return None;
        };
        let coordinate = |index: usize| {
            let Some(sketch) = sketch else {
                return points
                    .as_ref()?
                    .get(index.checked_sub(1)?)
                    .and_then(|(_, point)| *point);
            };
            point3_at(
                payload,
                spatial_coordinates_at(payload, sketch.point(index)?)?,
            )
        };
        // The endpoint indices of a curve record of a curve list are
        // point-record positions in a spatial sketch as in a planar one
        // (`docs/formats/sldprt.md` §2.3), and no stored result tests that
        // basis in a spatial sketch.
        let assumed = if sketch.is_some() {
            Some(Assumption::PointBasis)
        } else {
            identifier_trailer_line(payload, offset).then_some(Assumption::Roster)
        };
        let start = coordinate(start)?;
        let end = coordinate(end)?;
        let geometry = SpatialSketchGeometry::try_line_from_parts(
            cadmpeg_ir::units::FinitePoint3::new(start)?,
            cadmpeg_ir::units::FinitePoint3::new(end)?,
        )
        .ok()?;
        if curves.len() == MAX_SWEEP_PATH_CURVES {
            return None;
        }
        curves.push(Curve {
            offset,
            native: marker.id().to_owned(),
            geometry,
            start,
            end,
            assumed,
        });
    }
    let (curves, orientation_assumed) = ordered(curves)?;
    Some(ReadPath {
        curves,
        orientation_assumed,
    })
}

fn spatial_primary_points(
    lane: &FeatureInputLane,
    owner: &str,
) -> Option<Vec<(usize, Option<Point3>)>> {
    let payload = &lane.native_payload;
    let mut points = Vec::new();
    for marker in lane
        .sketch_entities
        .iter()
        .filter(|marker| marker.feature_ref.as_deref() == Some(owner))
    {
        let offset = usize::try_from(marker.offset()).ok()?;
        if !selected_curve(payload, offset)
            || record_selector(payload, offset)? & 15 != 4
            || curve_form(payload, offset).is_some()
        {
            continue;
        }
        if external_record(payload, offset) {
            return None;
        }
        let coordinates = spatial_coordinates_at(payload, offset)?;
        points.push((offset, point3_at(payload, coordinates)));
    }
    points.sort_unstable_by_key(|(offset, _)| *offset);
    Some(points)
}

fn point3_at(payload: &[u8], offset: usize) -> Option<Point3> {
    let point = Point3::new(
        View::f64_le_at(payload, offset)? * 1000.0,
        View::f64_le_at(payload, offset + 8)? * 1000.0,
        View::f64_le_at(payload, offset + 16)? * 1000.0,
    );
    cadmpeg_ir::units::FinitePoint3::new(point).map(cadmpeg_ir::units::FinitePoint3::get)
}

fn coincident(left: Point3, right: Point3) -> bool {
    (left.x - right.x).abs() <= PATH_JOIN_TOLERANCE_MM
        && (left.y - right.y).abs() <= PATH_JOIN_TOLERANCE_MM
        && (left.z - right.z).abs() <= PATH_JOIN_TOLERANCE_MM
}

fn ordered<G>(curves: Vec<Curve<G>>) -> Option<(Vec<Curve<G>>, bool)> {
    if curves.is_empty() {
        return None;
    }
    if let Some(order) = directed_order(&curves) {
        return Some((permute(curves, &order)?, false));
    }
    let order = undirected_order(&curves)?;
    Some((permute(curves, &order)?, true))
}

fn directed_order<G>(curves: &[Curve<G>]) -> Option<Vec<usize>> {
    let mut starts = (0..curves.len()).filter(|&index| {
        !curves
            .iter()
            .any(|other| coincident(other.end, curves[index].start))
    });
    let first = starts.next()?;
    if starts.next().is_some() {
        return None;
    }
    let mut order = Vec::with_capacity(curves.len());
    let mut used = vec![false; curves.len()];
    order.push(first);
    used[first] = true;
    while order.len() < curves.len() {
        let end = curves[*order.last()?].end;
        let mut next =
            (0..curves.len()).filter(|&index| !used[index] && coincident(end, curves[index].start));
        let index = next.next()?;
        if next.next().is_some() {
            return None;
        }
        used[index] = true;
        order.push(index);
    }
    Some(order)
}

fn side_point<G>(curve: &Curve<G>, side: usize) -> Point3 {
    if side == 0 {
        curve.start
    } else {
        curve.end
    }
}

/// One chain or one cycle joined at either end of each curve. The returned
/// order is the walk with fewer reversals; a tie keeps the earliest record
/// and then the stored direction of that record.
fn undirected_order<G>(curves: &[Curve<G>]) -> Option<Vec<usize>> {
    let mut links: Vec<[Option<(usize, usize)>; 2]> = vec![[None, None]; curves.len()];
    let count = links.len();
    for left in 0..count {
        for right in left + 1..count {
            for (left_side, right_side) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
                if !coincident(
                    side_point(&curves[left], left_side),
                    side_point(&curves[right], right_side),
                ) {
                    continue;
                }
                if links[left][left_side].is_some() || links[right][right_side].is_some() {
                    return None;
                }
                links[left][left_side] = Some((right, right_side));
                links[right][right_side] = Some((left, left_side));
            }
        }
    }
    let degree = |index: usize| links[index].iter().filter(|link| link.is_some()).count();
    if (0..count).any(|index| {
        let linked = degree(index);
        linked == 0 || linked > 2
    }) {
        return None;
    }
    let ends = (0..count)
        .filter(|&index| degree(index) == 1)
        .collect::<Vec<_>>();
    let candidates = if ends.is_empty() {
        let start = (0..count).min_by_key(|&index| curves[index].offset)?;
        vec![(start, 0), (start, 1)]
    } else if ends.len() == 2 {
        ends.iter()
            .map(|&index| {
                let enter = usize::from(links[index][0].is_some());
                (index, enter)
            })
            .collect()
    } else {
        return None;
    };
    let mut best: Option<(Vec<usize>, usize, usize)> = None;
    for (start, enter) in candidates {
        let Some((order, reversals)) = walk(&links, start, enter) else {
            continue;
        };
        let first = curves[order[0]].offset;
        let replace = match &best {
            None => true,
            Some((previous, previous_reversals, previous_enter)) => {
                let previous_first = curves[previous[0]].offset;
                reversals < *previous_reversals
                    || (reversals == *previous_reversals && first < previous_first)
                    || (reversals == *previous_reversals
                        && first == previous_first
                        && enter < *previous_enter)
            }
        };
        if replace {
            best = Some((order, reversals, enter));
        }
    }
    best.map(|(order, _, _)| order)
}

fn walk(
    links: &[[Option<(usize, usize)>; 2]],
    start: usize,
    enter: usize,
) -> Option<(Vec<usize>, usize)> {
    let mut seen = vec![false; links.len()];
    let mut order = Vec::with_capacity(links.len());
    let mut reversals = 0;
    let mut index = start;
    let mut enter = enter;
    loop {
        if seen[index] {
            return (order.len() == links.len()).then_some((order, reversals));
        }
        seen[index] = true;
        reversals += enter;
        order.push(index);
        match links[index][1 - enter] {
            Some((next, next_side)) => {
                index = next;
                enter = next_side;
            }
            None => return (order.len() == links.len()).then_some((order, reversals)),
        }
    }
}

fn permute<G>(curves: Vec<Curve<G>>, order: &[usize]) -> Option<Vec<Curve<G>>> {
    if order.len() != curves.len() {
        return None;
    }
    let mut taken = curves.into_iter().map(Some).collect::<Vec<_>>();
    let mut result = Vec::with_capacity(order.len());
    for &index in order {
        result.push(taken.get_mut(index)?.take()?);
    }
    Some(result)
}

#[cfg(test)]
mod tests;
