// SPDX-License-Identifier: Apache-2.0
//! Project planar and spatial sketch geometry.

use crate::design::dimensions::sketch_normal_sign;
use crate::design::face_resolve::{
    placement_origin, placement_point, placement_vector, sketch_curve_is_spatial,
};
use crate::design::feature_project::sweep_loft::closed_spatial_sketch_profiles;

use crate::design::geometry::closed_sketch_profiles;
use crate::design::sketches::{
    Sketch, SketchEntity, SketchGeometry, SpatialSketch, SpatialSketchConstraint,
    SpatialSketchEntity, SpatialSketchGeometry,
};
use crate::ids::native_stream;
use crate::records::{
    sketch_geometry::{
        SketchCurveGeometry, SketchCurveIdentity, SketchPoint, SketchSurface, SketchText,
    },
    sketch_placement::DesignSketchPlacement,
    sketch_relations::{SketchConstraintKind, SketchRelation},
};
use cadmpeg_core::decode::{index_from_u32, DecodeContext};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::{Angle, PositiveLength};
use cadmpeg_ir::units::{FinitePoint2, UnitVector2};
use std::collections::{HashMap, HashSet};

const EPS_SKETCH_PROJECT_PROJECT_SKETCH_DESIGN_E9: f64 = 1.0e-9;
const EPS_SKETCH_PROJECT_PROJECT_SPATIAL_SKETCH_DESIGN_E9: f64 = 1.0e-9;
const EPS_SKETCH_PROJECT_PROJECT_SPATIAL_SKETCH_CONSTRAINTS_E9: f64 = 1.0e-9;
const EPS_SKETCH_PROJECT_PROJECT_SPATIAL_SKETCH_CONSTRAINTS_E12: f64 = 1.0e-12;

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
        || major.z.abs() > EPS_SKETCH_PROJECT_PROJECT_SKETCH_DESIGN_E9
        || minor.z.abs() > EPS_SKETCH_PROJECT_PROJECT_SKETCH_DESIGN_E9
    {
        return None;
    }
    let orientation = sketch_normal_sign(&major.cross(minor))?;
    let range = if (end - start).abs()
        >= std::f64::consts::TAU - EPS_SKETCH_PROJECT_PROJECT_SKETCH_DESIGN_E9
    {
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
    segments
        .entry((scope, record))
        .and_modify(|existing| {
            if *existing != Some(points) {
                *existing = None;
            }
        })
        .or_insert(Some(points));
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
    members: &[crate::records::sketch_relations::SketchRelationReturnMember],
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

/// Curve identity pairs that more than one curve record of one owning Sketch
/// carries. Such a pair names no single curve record.
fn shared_curve_identities(curves: &[SketchCurveIdentity]) -> HashSet<(&str, u32, u64, u64)> {
    let mut seen = HashSet::new();
    let mut shared = HashSet::new();
    for curve in curves {
        let (Some(scope), Some(owner)) = (native_stream(&curve.id), curve.owner_reference) else {
            continue;
        };
        let key = (scope, owner, curve.primary_id.get(), curve.secondary_id);
        if !seen.insert(key) {
            shared.insert(key);
        }
    }
    shared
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
        let Some(crate::records::sketch_relations::SketchPatternDefinition::TextFrame {
            text_reference,
        }) = relation.definition.pattern()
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

/// Borrowed inputs for projecting planar Design sketches and their entities.
#[derive(Clone, Copy)]
pub(crate) struct SketchProjectInputs<'a> {
    pub(crate) placements: &'a [DesignSketchPlacement],
    pub(crate) points: &'a [SketchPoint],
    pub(crate) curves: &'a [SketchCurveIdentity],
    pub(crate) relations: &'a [SketchRelation],
    pub(crate) texts: &'a [SketchText],
    /// Ids of the placements that measure from the foot of the design origin.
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

/// The plane of a placed sketch. `foot_origin` says that its coordinates start
/// from the foot of the design origin.
pub(crate) fn placement_frame(
    placement: &DesignSketchPlacement,
    foot_origin: bool,
) -> Option<crate::design::sketches::SketchFrame> {
    let rows = placement.transform();
    let column = |index: usize| Vector3::new(rows[0][index], rows[1][index], rows[2][index]);
    crate::design::sketches::SketchFrame::new(
        placement_origin(placement, foot_origin),
        column(2),
        column(0),
    )
}

/// The geometry of a curve record on the plane of its sketch, `None` where the
/// record states no planar curve.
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
            let geometry = if (end_angle - start_angle).abs()
                >= std::f64::consts::TAU - EPS_SKETCH_PROJECT_PROJECT_SKETCH_DESIGN_E9
            {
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

/// Project placed Design sketches and their exact planar point/curve records.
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
    let mut placements_by_suffix = HashMap::new();
    for placement in placements {
        let (Some(scope), Ok(owner)) = (
            native_stream(&placement.id),
            u32::try_from(placement.entity_id.suffix()),
        ) else {
            continue;
        };
        placements_by_suffix.insert((scope, owner), placement);
    }
    let spatial_owners = spatial_geometry_owners(points, curves, linear_tolerance);
    let mut sketches = Vec::new();
    for placement in placements {
        if u32::try_from(placement.entity_id.suffix()).is_ok_and(|owner| {
            native_stream(&placement.id)
                .is_some_and(|scope| spatial_owners.contains(&(scope, owner)))
        }) {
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

    let shared_identities = shared_curve_identities(curves);
    let mut entities = Vec::new();
    // A point id repeats only the `pt_tag` of an earlier point of the same
    // owner when the point is the center of a fillet arc; the later point
    // takes the record-index key.
    let mut seen_point_tags = HashSet::new();
    for point in points {
        let Some(owner) = point.owner_reference else {
            continue;
        };
        let Some(scope) = native_stream(&point.id) else {
            continue;
        };
        let repeated_tag = point
            .persistent_id()
            .is_some_and(|tag| !seen_point_tags.insert((scope, owner, tag)));
        if spatial_owners.contains(&(scope, owner)) {
            continue;
        }
        let Some(placement) = placements_by_suffix.get(&(scope, owner)) else {
            continue;
        };
        let sketch = crate::record_ids::neutral_sketch_id(placement);
        let Some(geometry) = SketchGeometry::point(point.coordinates()) else {
            continue;
        };
        let native_ref = point.id.clone();
        entities.push(
            SketchEntity::new(
                point.persistent_id().filter(|_| !repeated_tag).map_or_else(
                    || crate::ids::neutral_sketch_record_id(&sketch, point.record_index),
                    |persistent_id| crate::ids::neutral_sketch_point_id(&sketch, persistent_id),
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
        let Some(placement) = placements_by_suffix.get(&(scope, owner)) else {
            continue;
        };
        let Some(geometry) = planar_curve(curve, linear_tolerance)? else {
            continue;
        };
        let sketch = crate::record_ids::neutral_sketch_id(placement);
        let native_ref = curve.id.clone();
        let entity_id = if shared_identities.contains(&(
            scope,
            owner,
            curve.primary_id.get(),
            curve.secondary_id,
        )) {
            crate::ids::neutral_sketch_record_id(&sketch, curve.record_index)
        } else {
            crate::ids::neutral_sketch_curve_id(&sketch, curve.primary_id.get(), curve.secondary_id)
        };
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
        // A model-space sketch has no planar sketch to own a text entity.
        if spatial_owners.contains(&(scope, text.owner_reference)) {
            continue;
        }
        let Some(placement) = placements_by_suffix.get(&(scope, text.owner_reference)) else {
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
                    || crate::ids::neutral_sketch_record_id(&sketch, text.record_index),
                    |persistent_id| crate::ids::neutral_sketch_text_id(&sketch, persistent_id),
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

/// Close the profile loops of `sketches`. The curves in no closed loop, each
/// with its loss note.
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
    let mut members = crate::history_records::fast_map::FastMap::<_, Vec<_>>::default();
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

/// Model-space spatial sketches projected from one Design.
pub(crate) struct SpatialSketchDesign {
    pub(crate) sketches: Vec<crate::design::sketches::SpatialSketch>,
    pub(crate) entities: Vec<crate::design::sketches::SpatialSketchEntity>,
    /// Losses of the projection, such as a capped profile search.
    pub(crate) losses: Vec<cadmpeg_ir::report::loss::LossNote>,
}

/// Project non-planar Design sketch curves into model-space spatial sketches.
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

    let mut placements_by_suffix = HashMap::new();
    for placement in placements {
        let (Some(scope), Ok(owner)) = (
            native_stream(&placement.id),
            u32::try_from(placement.entity_id.suffix()),
        ) else {
            continue;
        };
        placements_by_suffix.insert((scope, owner), placement);
    }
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
            || crate::records::sketch_relations::constraint_kinds_iter(relation.definition.state())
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
                        if start.as_raw() == first && end.as_raw() == second =>
                    {
                        Some((record, [*first, *second]))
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

    let shared_identities = shared_curve_identities(curves);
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
        let Some(placement) = placements_by_suffix.get(&(scope, owner)) else {
            continue;
        };
        let segment = spline_segments
            .get(&(scope, curve.record_index))
            .copied()
            .flatten();
        // A curve that has no spatial geometry is still an entity of its
        // sketch: the error names its source form.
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
                if (end_angle.get() - start_angle.get()).abs()
                    >= std::f64::consts::TAU - EPS_SKETCH_PROJECT_PROJECT_SPATIAL_SKETCH_DESIGN_E9
                {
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
                let full = (end_parameter.get() - start_parameter.get()).abs()
                    >= std::f64::consts::TAU - EPS_SKETCH_PROJECT_PROJECT_SPATIAL_SKETCH_DESIGN_E9;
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
                let curve3d = cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
                    geometry.degree(),
                    geometry.knots_copy(),
                    transformed_poles,
                    weights,
                    false,
                )?;
                SpatialSketchGeometry::nurbs(curve3d).ok_or("nurbs")
            }
            (None, Some(SketchCurveGeometry::Conic { geometry, .. })) => {
                let poles = geometry.poles();
                let curve3d = cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
                    geometry.degree(),
                    geometry.knots_copy(),
                    poles
                        .points()
                        .map(|point| transform_point(placement, point))
                        .collect(),
                    Some(poles.weights().collect()),
                    false,
                )?;
                SpatialSketchGeometry::nurbs(curve3d).ok_or("conic")
            }
        };
        let geometry = geometry.unwrap_or_else(|kind| SpatialSketchGeometry::Native { kind });
        let sketch = crate::record_ids::neutral_spatial_sketch_id(placement);
        let native_ref = curve.id.clone();
        let entity_id = if shared_identities.contains(&(
            scope,
            owner,
            curve.primary_id.get(),
            curve.secondary_id,
        )) {
            crate::ids::neutral_spatial_sketch_record_id(&sketch, curve.record_index)
        } else {
            crate::ids::neutral_spatial_sketch_curve_id(
                &sketch,
                curve.primary_id.get(),
                curve.secondary_id,
            )
        };
        entities.push(
            SpatialSketchEntity::new(entity_id, sketch, geometry).with_native_ref(Some(native_ref)),
        );
    }
    for point in points {
        let Some(scope) = native_stream(&point.id) else {
            continue;
        };
        let Some(owner) = point.owner_reference else {
            continue;
        };
        if !spatial_owners.contains(&(scope, owner)) {
            continue;
        }
        let Some(placement) = placements_by_suffix.get(&(scope, owner)) else {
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
                point.persistent_id().map_or_else(
                    || crate::ids::neutral_spatial_sketch_record_id(&sketch, point.record_index),
                    |persistent_id| {
                        crate::ids::neutral_spatial_sketch_point_id(&sketch, persistent_id)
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
        let Some(placement) = placements_by_suffix.get(&(scope, owner)) else {
            continue;
        };
        let sketch = crate::record_ids::neutral_spatial_sketch_id(placement);
        let entity_id =
            crate::ids::neutral_spatial_sketch_surface_id(&sketch, surface.persistent_id.get());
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
        let stream = scope
            .strip_prefix(crate::ids::SCHEME_PREFIX)
            .and_then(crate::ids::decode_identity_key_component)
            .unwrap_or_else(|| scope.to_owned());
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

/// Project exact aggregate relations owned by model-space spatial sketches.
pub(crate) fn project_spatial_sketch_constraints(
    placements: &[DesignSketchPlacement],
    relations: &[SketchRelation],
    points: &[SketchPoint],
    curves: &[SketchCurveIdentity],
    surfaces: &[SketchSurface],
    entities: &[crate::design::sketches::SpatialSketchEntity],
) -> Vec<crate::design::sketches::SpatialSketchConstraint> {
    use crate::design::sketches::SpatialSketchConstraintDefinition as Definition;

    let spatial_ids: HashSet<_> = entities.iter().map(|entity| &entity.sketch).collect();
    let mut sketches = HashMap::new();
    for placement in placements {
        let id = crate::record_ids::neutral_spatial_sketch_id(placement);
        if !spatial_ids.contains(&id) {
            continue;
        }
        let Some((key, value)) = (|| {
            Some((
                (
                    native_stream(&placement.id)?,
                    u32::try_from(placement.entity_id.suffix()).ok()?,
                ),
                (id, placement),
            ))
        })() else {
            continue;
        };
        sketches.insert(key, value);
    }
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
                        let (
                            SpatialSketchGeometry::Point {
                                position: first_position,
                            },
                            SpatialSketchGeometry::Point {
                                position: second_position,
                            },
                        ) = (&first.geometry, &second.geometry)
                        else {
                            return None;
                        };
                        let scale = 1.0
                            + first_position
                                .x
                                .abs()
                                .max(first_position.y.abs())
                                .max(first_position.z.abs())
                                .max(second_position.x.abs())
                                .max(second_position.y.abs())
                                .max(second_position.z.abs());
                        if (first_position.x - second_position.x).abs()
                            > scale * EPS_SKETCH_PROJECT_PROJECT_SPATIAL_SKETCH_CONSTRAINTS_E9
                            || (first_position.y - second_position.y).abs()
                                > scale * EPS_SKETCH_PROJECT_PROJECT_SPATIAL_SKETCH_CONSTRAINTS_E9
                            || (first_position.z - second_position.z).abs()
                                > scale * EPS_SKETCH_PROJECT_PROJECT_SPATIAL_SKETCH_CONSTRAINTS_E9
                        {
                            return None;
                        }
                        Definition::Coincident {
                            first: first.id().clone(),
                            second: second.id().clone(),
                        }
                    }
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
                    let (point, line, position, start, end) =
                        match (&first.geometry, &second.geometry) {
                            (
                                SpatialSketchGeometry::Point { position },
                                SpatialSketchGeometry::Line { start, end },
                            ) => (first, second, position, start, end),
                            (
                                SpatialSketchGeometry::Line { start, end },
                                SpatialSketchGeometry::Point { position },
                            ) => (second, first, position, start, end),
                            _ => return None,
                        };
                    let midpoint = Point3::new(
                        (start.x + end.x) * 0.5,
                        (start.y + end.y) * 0.5,
                        (start.z + end.z) * 0.5,
                    );
                    let scale = 1.0 + midpoint.x.abs().max(midpoint.y.abs()).max(midpoint.z.abs());
                    if (position.x - midpoint.x).abs()
                        > scale * EPS_SKETCH_PROJECT_PROJECT_SPATIAL_SKETCH_CONSTRAINTS_E9
                        || (position.y - midpoint.y).abs()
                            > scale * EPS_SKETCH_PROJECT_PROJECT_SPATIAL_SKETCH_CONSTRAINTS_E9
                        || (position.z - midpoint.z).abs()
                            > scale * EPS_SKETCH_PROJECT_PROJECT_SPATIAL_SKETCH_CONSTRAINTS_E9
                    {
                        return None;
                    }
                    Definition::Midpoint {
                        point: point.id().clone(),
                        entity: line.id().clone(),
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
                        direction: cadmpeg_ir::units::UnitVector3::new(direction)?,
                    }
                }
                _ => return None,
            };
            let definition = definition.consistent()?;
            let sketch = sketch.clone();
            let native_ref = relation.id.clone();
            Some(SpatialSketchConstraint {
                id: crate::ids::neutral_sketch_constraint_id(&relation.id, relation.record_index),
                sketch,
                definition,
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

/// Local work cap for the closed-profile chain search of one spatial sketch.
///
/// Each chain step scans every unused open edge, so the search is quadratic
/// in the sketch's open edges. An exhausted cap leaves the sketch with no
/// derived profiles.
pub(crate) const SPATIAL_PROFILE_SEARCH_WORK: usize = 1 << 24;

/// The closed-profile chain search of each spatial sketch.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SpatialProfileSearch {
    /// Distance within which two chain ends join.
    pub(crate) linear_tolerance: f64,
    /// Work cap of one sketch's search; Design decode passes
    /// [`SPATIAL_PROFILE_SEARCH_WORK`].
    pub(crate) work: usize,
}
