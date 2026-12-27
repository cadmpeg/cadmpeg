use super::super::sketch_lists::{
    curve_form, external_record, identifier_trailer_line, listed_entity, record_role,
    record_selector, spatial_coordinates_at, ChordTest, CurveForm, ListedRecord, SketchRecordLists,
};
use crate::design_read::sketches::{SketchGeometry, SketchGeometryDefinition};
use crate::design_read::spatial_sketches::SpatialSketchGeometry;
use crate::records::FeatureInputLane;
use cadmpeg_core::decode::View;
use cadmpeg_ir::design::regions::chains::{bounds_area, path};
use cadmpeg_ir::geometry::nurbs::sameness::ParameterRelation;
use cadmpeg_ir::math::planar::same_circle;
use cadmpeg_ir::math::point_grid::PointGrid;
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::topology::Sense;

const PATH_JOIN_TOLERANCE_MM: f64 = 1.0e-6;
const SAME_CURVE_TOLERANCE_MM: f64 = 1.0e-7;
const SAME_KNOT_TOLERANCE: f64 = 1.0e-12;
// resource-cap: MAX_SWEEP_PATH_CURVES = 4
const MAX_SWEEP_PATH_CURVES: usize = 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Assumption {
    Roster,
    PointBasis,
    Orientation,
}

pub(super) struct ReadPath<G> {
    pub(super) curves: Vec<Curve<G>>,
    pub(super) orientation_assumed: bool,
}

#[derive(Clone)]
pub(super) struct Curve<G> {
    pub(super) offset: usize,
    pub(super) native: String,
    pub(super) geometry: G,
    pub(super) ends: Option<[Point3; 2]>,
    pub(super) assumed: Option<Assumption>,
}

pub(super) fn same_line(left: &SpatialSketchGeometry, right: &SpatialSketchGeometry) -> bool {
    use crate::design_read::spatial_sketches::SpatialSketchGeometryDefinition as Definition;

    let near = |left: Point3, right: Point3| {
        let apart = left.vector_from(right);
        [apart.x, apart.y, apart.z]
            .iter()
            .all(|apart| apart.abs() <= SAME_CURVE_TOLERANCE_MM)
    };
    let (Definition::Line { start, end }, Definition::Line { start: a, end: b }) =
        (left.definition(), right.definition())
    else {
        return false;
    };
    near(start.get(), a.get()) && near(end.get(), b.get())
}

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
            same_circle(
                (center.get(), radius.get()),
                (other_center.get(), other_radius.get()),
                SAME_CURVE_TOLERANCE_MM,
            ) && apart(start_angle.get(), other_start.get()) <= SAME_CURVE_TOLERANCE_MM
                && apart(end_angle.get(), other_end.get()) <= SAME_CURVE_TOLERANCE_MM
        }
        (
            SketchGeometryDefinition::Circle { center, radius },
            SketchGeometryDefinition::Circle {
                center: other_center,
                radius: other_radius,
            },
        ) => same_circle(
            (center.get(), radius.get()),
            (other_center.get(), other_radius.get()),
            SAME_CURVE_TOLERANCE_MM,
        ),
        (
            SketchGeometryDefinition::Nurbs { curve },
            SketchGeometryDefinition::Nurbs { curve: other },
        ) => curve.is_same_curve(
            other,
            Sense::Forward,
            ParameterRelation::Equal,
            SAME_KNOT_TOLERANCE,
            near,
        ),
        _ => false,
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
        let entity = listed_entity(
            &lane.native_payload,
            &lists,
            offset,
            &|_| true,
            &|[u, v]| Some(Point2::new(u * 1000.0, v * 1000.0)),
            ChordTest::Waived,
            classes,
        )?
        .ok()?;
        let geometry = entity.geometry;
        if matches!(
            geometry.definition(),
            SketchGeometryDefinition::Native { .. }
        ) {
            return None;
        }
        let ends = geometry
            .edge_ends()
            .map(|ends| ends.map(|end| Point3::new(end.u, end.v, 0.0)));
        if curves.len() == MAX_SWEEP_PATH_CURVES {
            return None;
        }
        curves.push(Curve {
            offset,
            native: marker.id().to_owned(),
            geometry,
            ends,
            assumed: None,
        });
    }
    ordered(curves, |geometry| {
        matches!(geometry.definition(), SketchGeometryDefinition::Line { .. })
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
            ends: Some([start, end]),
            assumed,
        });
    }
    ordered(curves, |_| true)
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

fn ordered<G>(curves: Vec<Curve<G>>, is_line: impl Fn(&G) -> bool) -> Option<ReadPath<G>> {
    let ends = curves.iter().map(|curve| curve.ends).collect::<Vec<_>>();
    let (order, stated) = order(
        &ends,
        |curve| is_line(&curves[curve].geometry),
        |curve| curves[curve].offset,
    )?;
    let mut taken: Vec<_> = curves.into_iter().map(Some).collect();
    Some(ReadPath {
        curves: order
            .into_iter()
            .map(|curve| taken[curve].take())
            .collect::<Option<_>>()?,
        orientation_assumed: !stated,
    })
}

/// The order of the curves in the one path that they make, and whether they
/// state where it starts and which way it runs. A curve without `ends` is a
/// path by itself only.
pub(crate) fn order<P: Copy + Into<[f64; N]>, const N: usize>(
    ends: &[Option<[P; 2]>],
    is_line: impl Fn(usize) -> bool,
    key: impl Fn(usize) -> usize,
) -> Option<(Vec<usize>, bool)> {
    if let [None] = ends {
        return Some((vec![0], false));
    }
    let mut joints = PointGrid::<P, N>::new(PATH_JOIN_TOLERANCE_MM);
    let ends = ends
        .iter()
        .map(|ends| Some((*ends)?.map(|end| joints.weld(end))))
        .collect::<Option<Vec<_>>>()?;
    let path = path(&ends, key)?;
    if path.closed && !bounds_area(&path.links, is_line) {
        return None;
    }
    let stated = path.stated();
    Some((path.links.iter().map(|link| link.curve).collect(), stated))
}

#[cfg(test)]
mod tests;
