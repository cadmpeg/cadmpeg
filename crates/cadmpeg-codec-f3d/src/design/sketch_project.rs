// SPDX-License-Identifier: Apache-2.0
//! Project planar and spatial sketch geometry.

use crate::design::dimensions::sketch_normal_sign;
use crate::design::face_resolve::{
    placement_basis, placement_point, placement_vector, sketch_curve_is_spatial,
};
use crate::design::feature_project::sweep_loft::closed_spatial_sketch_profiles;

use crate::design::geometry::closed_sketch_profiles;
use crate::design::sketch_curves::SketchCurveIndex;
use crate::design::sketches::{
    Sketch, SketchEntity, SketchGeometry, SpatialSketch, SpatialSketchConstraint,
    SpatialSketchEntity, SpatialSketchGeometry,
};
use crate::design::solved_relation::{spatial_points_close, spatial_relation};
use cadmpeg_core::decode::{index_from_u32, DecodeContext};
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::{
    sketch_geometry::{
        SketchCurveGeometry, SketchCurveIdentity, SketchPoint, SketchSurface, SketchText,
    },
    sketch_placement::DesignSketchPlacement,
    sketch_relations::{SketchConstraintKind, SketchRelation},
};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::{Angle, PositiveLength};
use cadmpeg_ir::scalar::{FinitePoint2, UnitVector2};
use std::collections::{HashMap, HashSet};

/// Component along the sketch normal below which an axis of an ellipse lies in
/// the sketch plane.
const EPS_IN_PLANE_AXIS: f64 = 1.0e-9;
/// Angle in radians below a whole turn at which an arc is a closed curve.
use crate::design::geometry::FULL_CIRCLE_SPAN_TOLERANCE;
const EPS_SKETCH_PROJECT_PROJECT_SPATIAL_SKETCH_CONSTRAINTS_E9: f64 = 1.0e-9;
const EPS_SKETCH_PROJECT_PROJECT_SPATIAL_SKETCH_CONSTRAINTS_E12: f64 = 1.0e-12;

fn is_full_turn(start: f64, end: f64) -> bool {
    (end - start).abs() >= std::f64::consts::TAU - FULL_CIRCLE_SPAN_TOLERANCE
}

/// The neutral ellipse of an elliptical arc that lies in the sketch plane. The
/// neutral minor axis is the major axis turned a quarter counterclockwise, so a
/// clockwise source arc takes the negated parameter range.
fn planar_ellipse(
    center: Point3,
    [major, minor]: [Vector3; 2],
    radii: [PositiveLength; 2],
    [start, end]: [f64; 2],
    linear_tolerance: f64,
) -> Option<SketchGeometry> {
    if !center.is_finite()
        || center.z.abs() > linear_tolerance
        || major.z.abs() > EPS_IN_PLANE_AXIS
        || minor.z.abs() > EPS_IN_PLANE_AXIS
    {
        return None;
    }
    let orientation = sketch_normal_sign(&major.cross(minor))?;
    let [start, end] = if end < start {
        [end, start]
    } else {
        [start, end]
    };
    let range = if is_full_turn(start, end) {
        None
    } else if orientation > 0.0 {
        Some([Angle::new(start)?, Angle::new(end)?])
    } else {
        Some([Angle::new(-end)?, Angle::new(-start)?])
    };
    Some(SketchGeometry::Curve(PlanarCurve::Ellipse {
        center: FinitePoint2::new(Point2::new(center.x, center.y))?,
        major: UnitVector2::new([major.x, major.y])?,
        radii,
        range,
    }))
}

fn record_spline_segment<'a>(
    segments: &mut HashMap<(&'a str, u32), Option<[Point3; 2]>>,
    scope: &'a str,
    record: u32,
    points: [Point3; 2],
) {
    cadmpeg_core::collections::insert_consistent(segments, (scope, record), points);
}

pub(crate) fn retain_construction(
    curves: &mut [SketchCurveIdentity],
    relations: &[SketchRelation],
    texts: &[SketchText],
) {
    let text = text_frame_curve_records(relations, curves, texts);
    let eligible = curves
        .iter()
        .filter_map(|curve| {
            curve.owner_reference?;
            let scope = native_stream(&curve.id)?;
            (!text.contains(&(scope, curve.record_index))).then_some(curve.id.clone())
        })
        .collect::<HashSet<_>>();
    for curve in curves {
        if !eligible.contains(&curve.id) {
            curve.construction = None;
        }
    }
}

fn distinct_return_member_indices(
    members: &[cadmpeg_f3d_native::records::sketch_relations::SketchRelationReturnMember],
) -> bool {
    let mut seen = HashSet::new();
    for member in members {
        let index = member.reference.record_index();
        if seen.contains(&index) {
            return false;
        }
        seen.insert(index);
    }
    true
}

fn spatial_geometry_owners<'a>(
    points: &'a [SketchPoint],
    curves: &'a [SketchCurveIdentity],
    linear_tolerance: f64,
) -> HashSet<(&'a str, u32)> {
    let mut owners = HashSet::new();
    for curve in curves
        .iter()
        .filter(|curve| sketch_curve_is_spatial(curve, linear_tolerance))
    {
        let (Some(scope), Some(owner)) = (native_stream(&curve.id), curve.owner_reference) else {
            continue;
        };
        if !owners.contains(&(scope, owner)) {
            owners.insert((scope, owner));
        }
    }
    for point in points
        .iter()
        .filter(|point| point.depth().abs() > linear_tolerance)
    {
        let (Some(scope), Some(owner)) = (native_stream(&point.id), point.owner_reference) else {
            continue;
        };
        if !owners.contains(&(scope, owner)) {
            owners.insert((scope, owner));
        }
    }
    owners
}

fn text_frame_curve_records<'a>(
    relations: &'a [SketchRelation],
    curves: &'a [SketchCurveIdentity],
    texts: &'a [SketchText],
) -> HashSet<(&'a str, u32)> {
    let mut curve_owners = HashMap::new();
    for curve in curves {
        let (Some(scope), Some(owner)) = (native_stream(&curve.id), curve.owner_reference) else {
            continue;
        };
        let key = (scope, curve.record_index);
        curve_owners.insert(key, owner);
    }
    let mut text_owners = HashMap::new();
    for text in texts {
        let Some(scope) = native_stream(&text.id) else {
            continue;
        };
        let key = (scope, text.record_index);
        text_owners.insert(key, text.owner_reference);
    }
    let mut frame_curves = HashSet::new();
    for relation in relations {
        let Some(
            cadmpeg_f3d_native::records::sketch_relations::SketchPatternDefinition::TextFrame {
                text_reference,
            },
        ) = relation.definition.pattern()
        else {
            continue;
        };
        let Some(scope) = native_stream(&relation.id) else {
            continue;
        };
        if crate::design::relation_kinds::sole_constraint_kind(relation).is_none()
            || relation
                .members()
                .first()
                .map(|member| member.reference.record_index())
                != Some(*text_reference)
            || !relation
                .auxiliary_references()
                .values()
                .copied()
                .eq([*text_reference])
            || relation.members().len() < 2
            || !relation
                .return_members()
                .iter()
                .map(|member| member.reference.record_index())
                .eq(relation
                    .members()
                    .iter()
                    .skip(1)
                    .map(|member| member.reference.record_index()))
            || text_owners.get(&(scope, *text_reference)) != Some(&relation.owner_reference)
        {
            continue;
        }
        if !relation.return_members().iter().all(|member| {
            curve_owners.get(&(scope, member.reference.record_index()))
                == Some(&relation.owner_reference)
        }) {
            continue;
        }
        for member in relation.return_members().iter() {
            let key = (scope, member.reference.record_index());
            if !frame_curves.contains(&key) {
                frame_curves.insert(key);
            }
        }
    }
    frame_curves
}

/// Each point that a Sketch owns, with the stream and the entity suffix of the
/// Sketch, and with the persistent number that names the point there. The center
/// of a fillet arc repeats the number of an earlier point of the Sketch; the
/// number names the earlier point alone.
fn owned_points(
    points: &[SketchPoint],
) -> impl Iterator<Item = (&SketchPoint, (&str, u32), Option<u64>)> {
    let mut seen = HashSet::new();
    points.iter().filter_map(move |point| {
        let owner = (native_stream(&point.id)?, point.owner_reference?);
        let tag = point
            .persistent_id()
            .filter(|tag| seen.insert((owner, *tag)));
        Some((point, owner, tag))
    })
}

#[derive(Clone, Copy)]
pub(crate) struct SketchProjectInputs<'a> {
    pub(crate) placements: &'a [DesignSketchPlacement],
    pub(crate) points: &'a [SketchPoint],
    pub(crate) curves: &'a [SketchCurveIdentity],
    pub(crate) relations: &'a [SketchRelation],
    pub(crate) texts: &'a [SketchText],
    pub(crate) foot_origin: Option<&'a std::collections::BTreeSet<String>>,
}

impl<'a> SketchProjectInputs<'a> {
    pub(crate) fn new(
        placements: &'a [DesignSketchPlacement],
        points: &'a [SketchPoint],
        curves: &'a [SketchCurveIdentity],
        relations: &'a [SketchRelation],
        texts: &'a [SketchText],
    ) -> Self {
        Self {
            placements,
            points,
            curves,
            relations,
            texts,
            foot_origin: None,
        }
    }

    pub(crate) fn with_foot_origin(
        mut self,
        foot_origin: &'a std::collections::BTreeSet<String>,
    ) -> Self {
        self.foot_origin = Some(foot_origin);
        self
    }
}

pub(crate) fn placement_frame(
    placement: &DesignSketchPlacement,
    foot_origin: bool,
) -> Option<crate::design::sketches::SketchFrame> {
    let (origin, [x, _, z]) = placement_basis(placement, foot_origin);
    crate::design::sketches::SketchFrame::new(origin, z, x)
}

pub(crate) fn planar_curve(
    curve: &SketchCurveIdentity,
    linear_tolerance: f64,
) -> Result<Option<SketchGeometry>, cadmpeg_core::CodecError> {
    use cadmpeg_ir::scalar::{Angle, Length};

    let Some(source) = curve.geometry.as_ref() else {
        return Ok(None);
    };
    Ok(Some(match source {
        SketchCurveGeometry::Line { start, end, .. }
            if !sketch_curve_is_spatial(curve, linear_tolerance) =>
        {
            let start = start.as_raw();
            let end = end.as_raw();
            let Some(geometry) =
                SketchGeometry::line(Point2::new(start.x, start.y), Point2::new(end.x, end.y))
            else {
                return Ok(None);
            };
            geometry
        }
        SketchCurveGeometry::Arc {
            center,
            normal,
            reference_direction,
            radius,
            start_angle,
            end_angle,
        } if !sketch_curve_is_spatial(curve, linear_tolerance) => {
            let Some(orientation) = sketch_normal_sign(normal.as_raw()) else {
                return Ok(None);
            };
            let phase = reference_direction
                .as_raw()
                .y
                .atan2(reference_direction.as_raw().x);
            let start_angle = phase + orientation * start_angle.get();
            let end_angle = phase + orientation * end_angle.get();
            let center = Point2::new(center.get().x, center.get().y);
            let radius = Length::from(*radius);
            let geometry = if is_full_turn(start_angle, end_angle) {
                SketchGeometry::circle(center, radius)
            } else {
                let (Some(start_angle), Some(end_angle)) =
                    (Angle::new(start_angle), Angle::new(end_angle))
                else {
                    return Ok(None);
                };
                SketchGeometry::arc(center, radius, start_angle, end_angle)
            };
            let Some(geometry) = geometry else {
                return Ok(None);
            };
            geometry
        }
        SketchCurveGeometry::Ellipse {
            center,
            major_direction,
            minor_direction,
            major_radius,
            minor_radius,
            start_parameter,
            end_parameter,
        } => {
            let Some(geometry) = planar_ellipse(
                center.get(),
                [*major_direction.as_raw(), *minor_direction.as_raw()],
                [*major_radius, *minor_radius],
                [start_parameter.get(), end_parameter.get()],
                linear_tolerance,
            ) else {
                return Ok(None);
            };
            geometry
        }
        SketchCurveGeometry::Nurbs { geometry, .. }
            if geometry.degree() != 0
                && geometry.poles().point_count() > index_from_u32(geometry.degree())
                && !sketch_curve_is_spatial(curve, linear_tolerance) =>
        {
            let poles = geometry.poles();
            let planar_poles = poles
                .points()
                .map(|point| Point2::new(point.x, point.y))
                .collect::<Vec<_>>();
            let weights = poles
                .weights()
                .next()
                .is_some()
                .then(|| poles.weights().collect::<Vec<_>>());
            SketchGeometry::Curve(PlanarCurve::Nurbs(
                cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
                    geometry.degree(),
                    geometry.knots_copy(),
                    planar_poles,
                    weights,
                    false,
                )?,
            ))
        }
        SketchCurveGeometry::Conic { geometry, .. }
            if !sketch_curve_is_spatial(curve, linear_tolerance) =>
        {
            let poles = geometry.poles();
            SketchGeometry::Curve(PlanarCurve::Nurbs(
                cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
                    geometry.degree(),
                    geometry.knots_copy(),
                    poles
                        .points()
                        .map(|point| Point2::new(point.x, point.y))
                        .collect(),
                    Some(poles.weights().collect()),
                    false,
                )?,
            ))
        }
        _ => return Ok(None),
    }))
}

fn placements_by_owner<'a>(
    placements: impl IntoIterator<Item = &'a DesignSketchPlacement>,
) -> HashMap<(&'a str, u32), &'a DesignSketchPlacement> {
    placements
        .into_iter()
        .filter_map(|placement| Some((placement.owner_key()?, placement)))
        .collect()
}

pub(crate) fn project_planar_sketches(
    inputs: &SketchProjectInputs<'_>,
    linear_tolerance: f64,
) -> Result<(Vec<Sketch>, Vec<SketchEntity>), cadmpeg_core::CodecError> {
    let placements = inputs.placements;
    let points = inputs.points;
    let curves = inputs.curves;
    let relations = inputs.relations;
    let texts = inputs.texts;
    let foot_origin = inputs.foot_origin;

    let text_frame_curves = text_frame_curve_records(relations, curves, texts);
    let placements_by_owner = placements_by_owner(placements);
    let spatial_owners = spatial_geometry_owners(points, curves, linear_tolerance);
    let mut sketches = Vec::new();
    for placement in placements {
        if placement
            .owner_key()
            .is_some_and(|owner| spatial_owners.contains(&owner))
        {
            continue;
        }
        let Some(resolved) = placement_frame(
            placement,
            foot_origin.is_some_and(|set| set.contains(&placement.id)),
        ) else {
            continue;
        };
        let name = placement
            .display_name
            .clone()
            .unwrap_or_else(|| placement.entity_id.as_str().to_owned());
        let native_ref = placement.id.clone();
        sketches.push(Sketch {
            id: crate::record_ids::neutral_sketch_id(placement),
            name: Some(name),
            visible: placement
                .visibility
                .as_ref()
                .map(|visibility| visibility.visible),
            frame: resolved,
            origin: crate::design::face_resolve::placement_origin_kind(
                placement,
                foot_origin.is_some_and(|set| set.contains(&placement.id)),
            ),
            profiles: Vec::new(),
            native_ref: Some(native_ref),
        });
    }
    sketches.sort_by(|a, b| a.id.cmp(&b.id));

    let sketch_curves = SketchCurveIndex::new(curves);
    let mut entities = Vec::new();
    for (point, (scope, owner), tag) in owned_points(points) {
        if spatial_owners.contains(&(scope, owner)) {
            continue;
        }
        let Some(placement) = placements_by_owner.get(&(scope, owner)) else {
            continue;
        };
        let sketch = crate::record_ids::neutral_sketch_id(placement);
        let Some(geometry) = SketchGeometry::point(point.coordinates()) else {
            continue;
        };
        let native_ref = point.id.clone();
        entities.push(
            SketchEntity::new(
                tag.map_or_else(
                    || {
                        cadmpeg_f3d_native::ids::neutral_sketch_record_id(
                            &sketch,
                            point.record_index,
                        )
                    },
                    |persistent_id| {
                        cadmpeg_f3d_native::ids::neutral_sketch_point_id(&sketch, persistent_id)
                    },
                ),
                sketch,
                geometry,
            )
            .with_native_ref(Some(native_ref)),
        );
    }
    for curve in curves {
        let Some(owner) = curve.owner_reference else {
            continue;
        };
        let Some(scope) = native_stream(&curve.id) else {
            continue;
        };
        if spatial_owners.contains(&(scope, owner)) {
            continue;
        }
        let Some(placement) = placements_by_owner.get(&(scope, owner)) else {
            continue;
        };
        let Some(geometry) = planar_curve(curve, linear_tolerance)? else {
            continue;
        };
        let sketch = crate::record_ids::neutral_sketch_id(placement);
        let native_ref = curve.id.clone();
        let entity_id = sketch_curves.entity_id(&sketch, curve);
        let is_construction = text_frame_curves.contains(&(scope, curve.record_index))
            || curve.construction == Some(true);
        entities.push(
            SketchEntity::new(entity_id, sketch, geometry)
                .with_construction(is_construction)
                .with_native_ref(Some(native_ref)),
        );
    }
    for text in texts {
        if crate::design::decode::sketch::sketch_text_neutral_state(text) != Some(true) {
            continue;
        }
        let Some(scope) = native_stream(&text.id) else {
            continue;
        };
        if spatial_owners.contains(&(scope, text.owner_reference)) {
            continue;
        }
        let Some(placement) = placements_by_owner.get(&(scope, text.owner_reference)) else {
            continue;
        };
        let sketch = crate::record_ids::neutral_sketch_id(placement);
        if !crate::design::sketches::text_admits(text) {
            continue;
        }
        let geometry = SketchGeometry::Text(Box::new(text.clone()));
        let native_ref = text.id.clone();
        entities.push(
            SketchEntity::new(
                text.persistent_id.map_or_else(
                    || {
                        cadmpeg_f3d_native::ids::neutral_sketch_record_id(
                            &sketch,
                            text.record_index,
                        )
                    },
                    |persistent_id| {
                        cadmpeg_f3d_native::ids::neutral_sketch_text_id(&sketch, persistent_id)
                    },
                ),
                sketch,
                geometry,
            )
            .with_native_ref(Some(native_ref)),
        );
    }
    entities.sort_by(|a, b| a.id().cmp(b.id()));
    Ok((sketches, entities))
}

pub(crate) fn close_profiles(
    ctx: &DecodeContext<'_>,
    sketches: &mut [Sketch],
    entities: &[SketchEntity],
    linear_tolerance: f64,
) -> Result<
    Vec<(
        cadmpeg_ir::design::ids::SketchEntityId,
        cadmpeg_ir::report::loss::LossNote,
    )>,
    cadmpeg_core::CodecError,
> {
    let mut unprofiled = Vec::new();
    let mut members =
        cadmpeg_f3d_native::history_records::fast_map::FastMap::<_, Vec<_>>::default();
    for entity in entities {
        members.entry(&entity.sketch).or_default().push(entity);
    }
    let results = ctx.map_ordered(sketches, |ctx, sketch| {
        closed_sketch_profiles(
            ctx,
            &sketch.id,
            members.get(&sketch.id).into_iter().flatten().copied(),
            linear_tolerance,
        )
    });
    for (sketch, result) in sketches.iter_mut().zip(results) {
        let closed = result?;
        unprofiled.extend(closed.unprofiled);
        sketch.profiles = closed.profiles;
    }
    Ok(unprofiled)
}

pub(crate) struct SpatialSketchDesign {
    pub(crate) sketches: Vec<crate::design::sketches::SpatialSketch>,
    pub(crate) entities: Vec<crate::design::sketches::SpatialSketchEntity>,
    pub(crate) losses: Vec<cadmpeg_ir::report::loss::LossNote>,
}

pub(crate) fn project_spatial_sketch_design(
    ctx: &DecodeContext<'_>,
    (placements, foot_origin): (
        &[DesignSketchPlacement],
        &std::collections::BTreeSet<String>,
    ),
    points: &[SketchPoint],
    curves: &[SketchCurveIdentity],
    surfaces: &[SketchSurface],
    relations: &[SketchRelation],
    search: SpatialProfileSearch,
) -> Result<SpatialSketchDesign, cadmpeg_core::CodecError> {
    use cadmpeg_ir::scalar::Length;

    let placements_by_owner = placements_by_owner(placements);
    let mut spatial_owners = spatial_geometry_owners(points, curves, search.linear_tolerance);
    for surface in surfaces {
        let (Some(scope), Some(owner)) = (native_stream(&surface.id), surface.owner_reference)
        else {
            continue;
        };
        spatial_owners.insert((scope, owner));
    }
    let mut curves_by_record = HashMap::new();
    for curve in curves {
        let Some(scope) = native_stream(&curve.id) else {
            continue;
        };
        curves_by_record.insert((scope, curve.record_index), curve);
    }
    let mut spline_segments = HashMap::new();
    for relation in relations {
        // Only the second reference run of a relation record is in semantic
        // order: the control polygon ends with the spline there, and the
        // interleaved first run orders its members by nothing a reader can use.
        let members = relation.return_members();
        if crate::design::relation_kinds::unknown_constraint_bits(relation.definition.state()) != 0
            || cadmpeg_f3d_native::records::sketch_relations::constraint_kinds_iter(
                relation.definition.state(),
            )
            .ne([SketchConstraintKind::SplineGroup])
            || members.len() < 2
            || !distinct_return_member_indices(members)
        {
            continue;
        }
        let Some(scope) = native_stream(&relation.id) else {
            continue;
        };
        let Some(curve) = members
            .last()
            .and_then(|member| curves_by_record.get(&(scope, member.reference.record_index())))
        else {
            continue;
        };
        let Some(SketchCurveGeometry::Nurbs { geometry, .. }) = curve.geometry.as_ref() else {
            continue;
        };
        let poles = geometry.poles();
        if curve.owner_reference != Some(relation.owner_reference)
            || poles.point_count() != members.len()
        {
            continue;
        }
        let mut segments = Vec::new();
        let mut complete = true;
        for (member, (first, second)) in members[..members.len() - 1]
            .iter()
            .zip(poles.points().zip(poles.points().skip(1)))
        {
            let candidate = (|| {
                let record = member.reference.record_index();
                let member = curves_by_record.get(&(scope, record))?;
                if member.owner_reference != Some(relation.owner_reference) {
                    return None;
                }
                match member.geometry.as_ref() {
                    None => Some((record, [*first, *second])),
                    Some(SketchCurveGeometry::Line { start, end, .. })
                        if start.as_raw().distance(*first) <= search.linear_tolerance
                            && end.as_raw().distance(*second) <= search.linear_tolerance =>
                    {
                        Some((record, [*start.as_raw(), *end.as_raw()]))
                    }
                    _ => None,
                }
            })();
            let Some(candidate) = candidate else {
                complete = false;
                break;
            };
            segments.push(candidate);
        }
        if !complete {
            continue;
        }
        for (record, points) in segments {
            record_spline_segment(&mut spline_segments, scope, record, points);
        }
    }
    let transform_point = |placement: &DesignSketchPlacement, point: &Point3| {
        placement_point(placement, foot_origin.contains(&placement.id), point)
    };
    let transform_vector = placement_vector;

    let sketch_curves = SketchCurveIndex::new(curves);
    let mut entities = Vec::new();
    for curve in curves {
        let Some(scope) = native_stream(&curve.id) else {
            continue;
        };
        let Some(owner) = curve.owner_reference else {
            continue;
        };
        if !spatial_owners.contains(&(scope, owner)) {
            continue;
        }
        let Some(placement) = placements_by_owner.get(&(scope, owner)) else {
            continue;
        };
        let segment = spline_segments
            .get(&(scope, curve.record_index))
            .copied()
            .flatten();
        let geometry = match (segment, curve.geometry.as_ref()) {
            (Some([start, end]), _) => SpatialSketchGeometry::line(
                transform_point(placement, &start),
                transform_point(placement, &end),
            )
            .ok_or("line"),
            (None, None) => Err("curve"),
            (None, Some(SketchCurveGeometry::Line { start, end, .. })) => {
                SpatialSketchGeometry::line(
                    transform_point(placement, start.as_raw()),
                    transform_point(placement, end.as_raw()),
                )
                .ok_or("line")
            }
            (
                None,
                Some(SketchCurveGeometry::Arc {
                    center,
                    normal,
                    reference_direction,
                    radius,
                    start_angle,
                    end_angle,
                }),
            ) => {
                let center = transform_point(placement, center.as_raw());
                let normal = transform_vector(placement, normal.as_raw());
                let reference_direction = transform_vector(placement, reference_direction.as_raw());
                let radius = Length::from(*radius);
                if is_full_turn(start_angle.get(), end_angle.get()) {
                    SpatialSketchGeometry::circle(center, normal, reference_direction, radius)
                        .ok_or("circle")
                } else {
                    SpatialSketchGeometry::arc(
                        center,
                        normal,
                        reference_direction,
                        radius,
                        [*start_angle, *end_angle],
                    )
                    .ok_or("arc")
                }
            }
            (
                None,
                Some(SketchCurveGeometry::Ellipse {
                    center,
                    major_direction,
                    minor_direction,
                    major_radius,
                    minor_radius,
                    start_parameter,
                    end_parameter,
                }),
            ) => {
                let full = is_full_turn(start_parameter.get(), end_parameter.get());
                SpatialSketchGeometry::ellipse(
                    transform_point(placement, &center.get()),
                    [
                        transform_vector(placement, major_direction.as_raw()),
                        transform_vector(placement, minor_direction.as_raw()),
                    ],
                    [*major_radius, *minor_radius],
                    (!full).then_some([*start_parameter, *end_parameter]),
                )
                .ok_or("ellipse")
            }
            (None, Some(SketchCurveGeometry::Nurbs { geometry, .. })) => {
                let poles = geometry.poles();
                let transformed_poles = poles
                    .points()
                    .map(|point| transform_point(placement, point))
                    .collect::<Vec<_>>();
                let weights = poles
                    .weights()
                    .next()
                    .is_some()
                    .then(|| poles.weights().collect::<Vec<_>>());
                cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
                    geometry.degree(),
                    geometry.knots_copy(),
                    transformed_poles,
                    weights,
                    false,
                )
                .ok()
                .and_then(SpatialSketchGeometry::nurbs)
                .ok_or("nurbs")
            }
            (None, Some(SketchCurveGeometry::Conic { geometry, .. })) => {
                let poles = geometry.poles();
                cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
                    geometry.degree(),
                    geometry.knots_copy(),
                    poles
                        .points()
                        .map(|point| transform_point(placement, point))
                        .collect(),
                    Some(poles.weights().collect()),
                    false,
                )
                .ok()
                .and_then(SpatialSketchGeometry::nurbs)
                .ok_or("conic")
            }
        };
        let geometry = geometry.unwrap_or_else(|kind| SpatialSketchGeometry::Native { kind });
        let sketch = crate::record_ids::neutral_spatial_sketch_id(placement);
        let native_ref = curve.id.clone();
        let entity_id = sketch_curves.spatial_entity_id(&sketch, curve);
        entities.push(
            SpatialSketchEntity::new(entity_id, sketch, geometry).with_native_ref(Some(native_ref)),
        );
    }
    for (point, (scope, owner), tag) in owned_points(points) {
        if !spatial_owners.contains(&(scope, owner)) {
            continue;
        }
        let Some(placement) = placements_by_owner.get(&(scope, owner)) else {
            continue;
        };
        let sketch = crate::record_ids::neutral_spatial_sketch_id(placement);
        let depth = point.depth();
        let Some(geometry) = SpatialSketchGeometry::point(transform_point(
            placement,
            &Point3::new(point.coordinates().u, point.coordinates().v, depth),
        )) else {
            continue;
        };
        let native_ref = point.id.clone();
        entities.push(
            SpatialSketchEntity::new(
                tag.map_or_else(
                    || {
                        cadmpeg_f3d_native::ids::neutral_sketch_record_id(
                            &sketch,
                            point.record_index,
                        )
                    },
                    |persistent_id| {
                        cadmpeg_f3d_native::ids::neutral_sketch_point_id(&sketch, persistent_id)
                    },
                ),
                sketch,
                geometry,
            )
            .with_native_ref(Some(native_ref)),
        );
    }
    let mut losses = Vec::new();
    for surface in surfaces {
        let Some(scope) = native_stream(&surface.id) else {
            continue;
        };
        let Some(owner) = surface.owner_reference else {
            continue;
        };
        let Some(placement) = placements_by_owner.get(&(scope, owner)) else {
            continue;
        };
        let sketch = crate::record_ids::neutral_spatial_sketch_id(placement);
        let entity_id = cadmpeg_f3d_native::ids::neutral_spatial_sketch_surface_id(
            &sketch,
            surface.persistent_id.get(),
        );
        let u_knots = surface
            .geometry
            .u_knots
            .iter()
            .copied()
            .map(cadmpeg_ir::scalar::FiniteReal::get)
            .collect::<Vec<_>>();
        let v_knots = surface
            .geometry
            .v_knots
            .iter()
            .copied()
            .map(cadmpeg_ir::scalar::FiniteReal::get)
            .collect::<Vec<_>>();
        let mut control_points = Vec::new();
        for row in &surface.geometry.control_points {
            let points = row
                .iter()
                .map(|point| transform_point(placement, &point.get()))
                .collect::<Vec<_>>();
            control_points.push(points);
        }
        let stream =
            cadmpeg_f3d_native::ids::stream_entry_name(scope).unwrap_or_else(|| scope.to_owned());
        let record =
            crate::design::decode::record::DesignRecord::entity(&stream, surface.record_index);
        let record = usize::try_from(surface.byte_offset)
            .ok()
            .map_or(record, |offset| record.at(offset));
        let Some(bspline) = crate::design::decode::record::recover(
            cadmpeg_ir::geometry::nurbs::BsplineSurface::new(
                surface.geometry.u_degree.get(),
                surface.geometry.v_degree.get(),
                u_knots,
                v_knots,
                control_points,
            )
            .map_err(|error| {
                crate::design::text::malformed_design(format_args!(
                    "F3D spatial sketch surface {} is invalid: {error}",
                    surface.id
                ))
            }),
            &mut losses,
            cadmpeg_ir::unknown::part::Cause::Unreadable,
            record,
            format_args!("Sketch surface record {} in {stream}", surface.record_index),
        )?
        else {
            continue;
        };
        let native_ref = surface.id.clone();
        entities.push(
            SpatialSketchEntity::new(
                entity_id,
                sketch,
                SpatialSketchGeometry::NurbsSurface { surface: bspline },
            )
            .with_native_ref(Some(native_ref)),
        );
    }
    entities.sort_by(|a, b| a.id().cmp(b.id()));
    let mut entities_by_sketch = HashMap::<_, Vec<_>>::new();
    for entity in &entities {
        entities_by_sketch
            .entry(&entity.sketch)
            .or_default()
            .push(entity);
    }
    let mut sketches = Vec::new();
    let mut capped_profile_searches = 0usize;
    for placement in placements {
        let id = crate::record_ids::neutral_spatial_sketch_id(placement);
        let Some(sketch_entities) = entities_by_sketch.get(&id) else {
            continue;
        };
        let budget = cadmpeg_core::decode::WorkBudget::new(search.work);
        let profiles = if let Some(profiles) =
            closed_spatial_sketch_profiles(ctx, sketch_entities, search.linear_tolerance, &budget)?
        {
            profiles
        } else {
            capped_profile_searches += 1;
            Vec::new()
        };
        let name = placement
            .display_name
            .clone()
            .unwrap_or_else(|| placement.entity_id.as_str().to_owned());
        let native_ref = placement.id.clone();
        sketches.push(SpatialSketch {
            profiles,
            id,
            name: Some(name),
            visible: placement
                .visibility
                .as_ref()
                .map(|visibility| visibility.visible),
            native_ref: Some(native_ref),
        });
    }
    sketches.sort_by(|a, b| a.id.cmp(&b.id));
    if capped_profile_searches != 0 {
        let work = search.work;
        losses.push(crate::loss::F3dLossCode::SketchProfileSearchCapped.note(format!(
            "{capped_profile_searches} spatial sketch(es) have no closed profiles because their profile search exceeded the local work cap SPATIAL_PROFILE_SEARCH_WORK ({work})."
        )));
    }
    Ok(SpatialSketchDesign {
        sketches,
        entities,
        losses,
    })
}

pub(crate) fn project_spatial_sketch_constraints(
    placements: &[DesignSketchPlacement],
    relations: &[SketchRelation],
    points: &[SketchPoint],
    curves: &[SketchCurveIdentity],
    surfaces: &[SketchSurface],
    entities: &[crate::design::sketches::SpatialSketchEntity],
    linear_tolerance: f64,
) -> Vec<crate::design::sketches::SpatialSketchConstraint> {
    use crate::design::sketches::SpatialSketchConstraintDefinition as Definition;

    let spatial_ids: HashSet<_> = entities.iter().map(|entity| &entity.sketch).collect();
    let sketches = placements_by_owner(placements.iter().filter(|placement| {
        spatial_ids.contains(&crate::record_ids::neutral_spatial_sketch_id(placement))
    }))
    .into_iter()
    .map(|(owner, placement)| {
        (
            owner,
            (
                crate::record_ids::neutral_spatial_sketch_id(placement),
                placement,
            ),
        )
    })
    .collect::<HashMap<_, _>>();
    let mut record_indices = HashMap::new();
    for (native_ref, record_index) in curves
        .iter()
        .map(|curve| (curve.id.as_str(), curve.record_index))
        .chain(
            points
                .iter()
                .map(|point| (point.id.as_str(), point.record_index)),
        )
        .chain(
            surfaces
                .iter()
                .map(|surface| (surface.id.as_str(), surface.record_index)),
        )
    {
        record_indices.insert(native_ref, record_index);
    }
    let mut projected = HashMap::new();
    for entity in entities {
        let Some((key, value)) = (|| {
            let native_ref = entity.native_ref.as_deref()?;
            Some((
                (native_stream(native_ref)?, *record_indices.get(native_ref)?),
                entity,
            ))
        })() else {
            continue;
        };
        projected.insert(key, value);
    }
    let mut constraints = Vec::new();
    for relation in relations {
        let Some(constraint) = (|| -> Option<SpatialSketchConstraint> {
            let sole_kind = crate::design::relation_kinds::sole_constraint_kind(relation)?;
            let scope = native_stream(&relation.id)?;
            let (sketch, placement) = sketches.get(&(scope, relation.owner_reference))?;
            // The second relation run is the semantic member order. The first
            // run interleaves per-member relation ordinals and has no role
            // order, so it cannot define a neutral spatial constraint.
            let mut semantic_entities = Vec::new();
            for member in relation.return_members().iter() {
                let entity = projected
                    .get(&(scope, member.reference.record_index()))
                    .copied()?;
                semantic_entities.push(entity);
            }
            let members: Vec<_> = semantic_entities
                .iter()
                .map(|entity| entity.id().clone())
                .collect();
            let mut distinct = HashSet::new();
            for member in &members {
                distinct.insert(member);
            }
            if distinct.len() != members.len() {
                return None;
            }
            let definition = match sole_kind {
                SketchConstraintKind::Coincident => {
                    let [first, second] = semantic_entities.as_slice() else {
                        return None;
                    };
                    let point_on_surface = match (&first.geometry, &second.geometry) {
                        (
                            SpatialSketchGeometry::Point { .. },
                            SpatialSketchGeometry::NurbsSurface { .. },
                        ) => Some((first, second)),
                        (
                            SpatialSketchGeometry::NurbsSurface { .. },
                            SpatialSketchGeometry::Point { .. },
                        ) => Some((second, first)),
                        _ => None,
                    };
                    if let Some((point, surface)) = point_on_surface {
                        Definition::PointOnSurface {
                            point: point.id().clone(),
                            surface: surface.id().clone(),
                        }
                    } else {
                        spatial_relation(sole_kind, first, second, linear_tolerance)?
                    }
                }
                SketchConstraintKind::Concentric => {
                    let [first, second] = semantic_entities.as_slice() else {
                        return None;
                    };
                    spatial_relation(sole_kind, first, second, linear_tolerance)?
                }
                SketchConstraintKind::SplineGroup if members.len() >= 2 => {
                    Definition::SplineGroup { entities: members }
                }
                SketchConstraintKind::Tangent => {
                    let [first, second] = semantic_entities.as_slice() else {
                        return None;
                    };
                    if !first.geometry.is_curve() || !second.geometry.is_curve() {
                        return None;
                    }
                    Definition::Tangent {
                        first: first.id().clone(),
                        second: second.id().clone(),
                    }
                }
                SketchConstraintKind::Midpoint => {
                    let [first, second] = semantic_entities.as_slice() else {
                        return None;
                    };
                    let (point, curve, position) = match (&first.geometry, &second.geometry) {
                        (SpatialSketchGeometry::Point { position }, _) => (first, second, position),
                        (_, SpatialSketchGeometry::Point { position }) => (second, first, position),
                        _ => return None,
                    };
                    let midpoint = match &curve.geometry {
                        SpatialSketchGeometry::Line { start, end } => Point3::new(
                            (start.x + end.x) * 0.5,
                            (start.y + end.y) * 0.5,
                            (start.z + end.z) * 0.5,
                        ),
                        SpatialSketchGeometry::Arc {
                            center,
                            normal,
                            reference_direction,
                            radius,
                            start_angle,
                            end_angle,
                        } => {
                            let mid = 0.5 * (start_angle.get() + end_angle.get());
                            let bitangent = normal.as_raw().cross(*reference_direction.as_raw());
                            let direction = reference_direction.as_raw().scale(mid.cos())
                                + bitangent.scale(mid.sin());
                            center.get().translated(direction, radius.get())
                        }
                        _ => return None,
                    };
                    if !spatial_points_close(position.get(), midpoint, linear_tolerance) {
                        return None;
                    }
                    Definition::Midpoint {
                        point: point.id().clone(),
                        entity: curve.id().clone(),
                    }
                }
                kind @ (SketchConstraintKind::Horizontal | SketchConstraintKind::Vertical) => {
                    let [entity] = semantic_entities.as_slice() else {
                        return None;
                    };
                    let SpatialSketchGeometry::Line { start, end } = entity.geometry else {
                        return None;
                    };
                    let column = usize::from(kind == SketchConstraintKind::Vertical);
                    let direction = Vector3::new(
                        placement.transform()[0][column],
                        placement.transform()[1][column],
                        placement.transform()[2][column],
                    );
                    let line = end.vector_from(start.get());
                    let cross = line.cross(direction);
                    if line.norm() <= EPS_SKETCH_PROJECT_PROJECT_SPATIAL_SKETCH_CONSTRAINTS_E12
                        || cross.norm()
                            > EPS_SKETCH_PROJECT_PROJECT_SPATIAL_SKETCH_CONSTRAINTS_E9 * line.norm()
                    {
                        return None;
                    }
                    Definition::ParallelToDirection {
                        entity: entity.id().clone(),
                        direction: cadmpeg_ir::scalar::UnitVector3::new(direction)?,
                    }
                }
                _ => return None,
            };
            let definition = definition.consistent()?;
            let sketch = sketch.clone();
            let native_ref = relation.id.clone();
            Some(SpatialSketchConstraint {
                id: cadmpeg_f3d_native::ids::neutral_sketch_constraint_id(
                    &relation.id,
                    relation.record_index,
                ),
                sketch,
                definition,
                driving: None,
                native_ref: Some(native_ref),
            })
        })() else {
            continue;
        };
        constraints.push(constraint);
    }
    constraints.sort_by(|a, b| a.id.cmp(&b.id));
    constraints
}

#[cfg(test)]
mod tests;

pub(crate) const SPATIAL_PROFILE_SEARCH_WORK: usize = 1 << 24;

#[derive(Debug, Clone, Copy)]
pub(crate) struct SpatialProfileSearch {
    pub(crate) linear_tolerance: f64,
    pub(crate) work: usize,
}
