use super::super::sketch_lists::{
    curve_form, external_record, identifier_trailer_line, off_chord_arc, record_role,
    record_selector, spatial_coordinates_at, CurveForm, ListedRecord, SketchRecordLists,
};
use crate::design_read::sketches::{SketchGeometry, SketchGeometryDefinition};
use crate::design_read::spatial_sketches::SpatialSketchGeometry;
use crate::records::FeatureInputLane;
use cadmpeg_core::decode::View;
use cadmpeg_ir::design::regions::chains::{begun_by_least, chains, Chain};
use cadmpeg_ir::math::point_grid::PointGrid;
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

/// The curves as one chain or one cycle, joined at either end of each curve, and
/// whether that order assumes a direction. The order is the one with fewer
/// reversals; a tie keeps the earliest record and then the stored direction of
/// that record.
fn ordered<G>(curves: Vec<Curve<G>>) -> Option<(Vec<Curve<G>>, bool)> {
    let mut joints = PointGrid::<Point3, 3>::new(PATH_JOIN_TOLERANCE_MM);
    let ends: Vec<_> = curves
        .iter()
        .map(|curve| [curve.start, curve.end].map(|point| joints.weld(point)))
        .collect();
    let offset = |curve: usize| curves[curve].offset;
    let mut found = chains(&ends);
    let (mut links, closed) = match (found.pop()?, found.is_empty()) {
        (Chain::Open(links), true) => (links, false),
        (Chain::Closed(links), true) if links.len() > 1 => (begun_by_least(links, offset), true),
        _ => return None,
    };
    let forward = links.iter().filter(|link| !link.reversed).count();
    let backward = links.len() - forward;
    let [first, last] = [links.first()?, links.last()?].map(|link| offset(link.curve));
    if forward < backward || (forward == backward && !closed && last < first) {
        links[usize::from(closed)..].reverse();
    }
    let mut taken: Vec<_> = curves.into_iter().map(Some).collect();
    let curves = links
        .iter()
        .map(|link| taken[link.curve].take())
        .collect::<Option<Vec<_>>>()?;
    Some((curves, closed || forward.min(backward) > 0))
}

#[cfg(test)]
mod tests;
