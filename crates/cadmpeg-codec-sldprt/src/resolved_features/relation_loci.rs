//! Relation definition and profile locus resolution.

use super::grid::{quantize, GridPoint};
use super::markers::marker_is_geometry_locus;
use super::measure;
use super::relation_geometry::{
    collect_handle_markers, relation_operand_geometry_ref_matches,
    relation_uses_solver_line_operand, solver_line_geometry_ref_matches,
};
use super::relation_records::{relation_uses_dynamic_operands, relation_uses_solver_points};
use super::roster::{
    known_operands, merge_coincident, only_operands, LineAt, PointAt, SketchRelationEntities,
};
use super::transforms::{
    compatible_marker_transform_candidates, marker_entities, marker_transforms_with_frame_fallback,
    sketch_entity_locus_points, sort_marker_entity_ids, MarkerEntityFilter, MarkerTransform,
    ProfileAxis,
};
use super::typed_relations::{
    line_endpoint_markers, relation_link_identifies_owner, relation_link_is_geometric_operand,
    relation_owner_markers, sketch_entity_contains_point,
};
use crate::design_read::nodes::Node;
use crate::design_read::parameters::{DimensionDisplay, Parameter};
use crate::design_read::relations::SketchConstraintDefinitionInput;
use crate::design_read::sketches::{SketchEntity, SketchGeometry, SketchGeometryDefinition};
use crate::records::operand_tag::NativeOperandTag;
use crate::records::{
    FeatureInputLane, FeatureInputOperandKind, FeatureInputRelationFamily,
    FeatureInputRelationInstance, SketchInputEntity, SketchInputKind,
};
use crate::sole::{only_match, only_pair, sole};
use cadmpeg_core::decode::{index_from_u64, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::sketch_measure::{Straight, Tolerance};
use cadmpeg_ir::design::stated_relation::{CurvePoint, Place, SketchLocus};
use cadmpeg_ir::index::FastBuildHasher;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::{Angle, Length};
use std::collections::{HashMap, HashSet};

// Relation geometry is projected after feature coordinates are rounded to the
// model-space quantum. Keep the ordinary identity comparison strict, but allow
// the bounded error that two independently rounded operand points can add to a
// stored dimensional value.
const RELATION_DIMENSION_RELATIVE_TOLERANCE: f64 = 1.0e-9;
const RELATION_GEOMETRY_QUANTUM_MM: f64 = 1.0e-8;
const RELATION_GEOMETRY_ABSOLUTE_TOLERANCE_MM: f64 = 2.0 * RELATION_GEOMETRY_QUANTUM_MM;
const EPS_RELATION_LOCI_SAME_DIMENSION_ANGLE_E9: f64 = 1e-9;
const EPS_RELATION_LOCI_MARKER_CENTER_DIMENSIONED_ENTITY_E8: f64 = 1e-8;
const EPS_RELATION_LOCI_SAME_DIMENSION_LENGTH_E9: f64 = 1e-9;

fn same_relation_dimension_length(left: f64, right: f64) -> bool {
    (left - right).abs() <= DimensionRounding.length(left.abs().max(right.abs()))
}

pub(super) fn linked_single_arc_entity(
    ctx: &DecodeContext<'_>,
    marker: &SketchInputEntity,
    markers_by_id: &HashMap<&str, &SketchInputEntity>,
    loci_by_marker: &HashMap<String, Vec<SketchLocus>>,
) -> Result<Option<SketchEntityId>, CodecError> {
    let mut has_link = false;
    for link in marker.links() {
        if relation_link_identifies_owner(marker, link) {
            continue;
        }
        has_link = true;
        if !matches!(
            markers_by_id
                .get(link.entity_ref.as_str())
                .map(|marker| marker.kind()),
            Some(SketchInputKind::Arc)
        ) {
            return Ok(None);
        }
    }
    if !has_link {
        return Ok(None);
    }
    let Some(entities) = linked_single_entities(ctx, marker, markers_by_id, loci_by_marker)? else {
        return Ok(None);
    };
    Ok(if entities.len() == 1 {
        entities.into_iter().next()
    } else {
        None
    })
}

pub(super) fn linked_single_ellipse_entity(
    ctx: &DecodeContext<'_>,
    marker: &SketchInputEntity,
    markers_by_id: &HashMap<&str, &SketchInputEntity>,
    loci_by_marker: &HashMap<String, Vec<SketchLocus>>,
    sketch_entities: &[SketchEntity],
) -> Result<Option<SketchEntityId>, CodecError> {
    let Some(entities) = linked_single_entities(ctx, marker, markers_by_id, loci_by_marker)? else {
        return Ok(None);
    };
    let [identity] = entities.as_slice() else {
        return Ok(None);
    };
    let Some(entity) = find_profile_entity(sketch_entities, identity) else {
        return Ok(None);
    };
    if !matches!(
        entity.geometry.definition(),
        SketchGeometryDefinition::Ellipse { .. }
    ) {
        return Ok(None);
    }
    Ok(entities.into_iter().next())
}

pub(super) fn linked_midpoint_operands(
    marker: &SketchInputEntity,
    markers_by_id: &HashMap<&str, &SketchInputEntity>,
    loci_by_marker: &HashMap<String, Vec<SketchLocus>>,
) -> Option<(SketchLocus, SketchEntityId)> {
    let mut links = marker
        .links()
        .iter()
        .filter(|link| !relation_link_identifies_owner(marker, link));
    let (Some(first), Some(second), None) = (links.next(), links.next(), links.next()) else {
        return None;
    };
    let mut point = None;
    let mut entity = None;
    for link in [first, second] {
        let linked_marker = markers_by_id.get(link.entity_ref.as_str())?;
        let loci = loci_by_marker.get(&link.entity_ref)?;
        let locus = unique_locus(loci)?;
        match linked_marker.kind() {
            SketchInputKind::Point | SketchInputKind::ConstrainedPoint if point.is_none() => {
                point = Some(locus);
            }
            SketchInputKind::LineOrCircle | SketchInputKind::Arc if entity.is_none() => {
                entity = Some(locus.entity().clone());
            }
            _ => return None,
        }
    }
    point.zip(entity)
}

pub(super) fn relation_operand_loci(
    relation: &SketchInputEntity,
    markers_by_id: &HashMap<&str, &SketchInputEntity>,
    loci_by_marker: &HashMap<String, Vec<SketchLocus>>,
) -> Option<Vec<SketchLocus>> {
    let owners = relation_owner_markers(relation, markers_by_id);
    let mut loci = Vec::new();
    for marker in relation
        .links()
        .iter()
        .filter(|link| relation_link_is_geometric_operand(relation, link, markers_by_id))
        .map(|link| link.entity_ref.as_str())
        .chain(owners.iter().map(|owner| owner.id()))
    {
        let locus = marker_point_locus(marker, markers_by_id, loci_by_marker)?;
        if loci.contains(&locus) {
            continue;
        }
        loci.push(locus);
    }
    (!loci.is_empty()).then_some(loci)
}

pub(super) fn linked_single_entities(
    ctx: &DecodeContext<'_>,
    marker: &SketchInputEntity,
    markers_by_id: &HashMap<&str, &SketchInputEntity>,
    loci_by_marker: &HashMap<String, Vec<SketchLocus>>,
) -> Result<Option<Vec<SketchEntityId>>, CodecError> {
    let mut result: Vec<SketchEntityId> = Vec::new();
    for link in marker.links() {
        if relation_link_identifies_owner(marker, link) {
            continue;
        }
        let entities = marker_entities(
            ctx,
            &link.entity_ref,
            markers_by_id,
            loci_by_marker,
            MarkerEntityFilter::All,
        )?;
        let [entity] = entities.as_slice() else {
            return Ok(None);
        };
        if result.contains(entity) {
            continue;
        }
        if let Some(entity) = entities.into_iter().next() {
            result.push(entity);
        }
    }
    Ok(Some(result))
}

/// How exact a stored dimension and the two rounded operands are that it
/// measures.
struct DimensionRounding;

impl Tolerance for DimensionRounding {
    fn length(&self, size: f64) -> f64 {
        RELATION_GEOMETRY_ABSOLUTE_TOLERANCE_MM
            .max(RELATION_DIMENSION_RELATIVE_TOLERANCE * size.max(1.0))
    }

    fn angle(&self, spread: f64) -> f64 {
        EPS_RELATION_LOCI_SAME_DIMENSION_ANGLE_E9.mul_add(
            std::f64::consts::TAU,
            RELATION_GEOMETRY_ABSOLUTE_TOLERANCE_MM * spread,
        )
    }
}

/// Whether the solved sketch geometry contradicts the typed reading of a
/// dimensional relation: its operands measure another value than the stored
/// one, or the stored value has another quantity than the reading measures.
pub(super) fn relation_contradicts_geometry(
    parameter: Option<&Parameter>,
    definition: &SketchConstraintDefinitionInput,
    sketch_entities: &[SketchEntity],
) -> bool {
    let (_, relation) = definition.stated();
    let (Some(parameter), Some(quantity)) = (parameter, relation.quantity()) else {
        return false;
    };
    let Some(value) = parameter.stored(quantity) else {
        return true;
    };
    measure::contradicts(
        &relation,
        Some(value.get()),
        |id| find_profile_entity(sketch_entities, id),
        &DimensionRounding,
    )
}

pub(super) fn typed_relation_definition(
    ctx: &DecodeContext<'_>,
    relation: &FeatureInputRelationInstance,
    parameter: Option<&Parameter>,
    sketch: &SketchId,
    sketch_entities: &[SketchEntity],
    markers_by_id: &HashMap<&str, &SketchInputEntity>,
    loci_by_marker: &HashMap<String, Vec<SketchLocus>>,
) -> Result<Option<SketchConstraintDefinitionInput>, CodecError> {
    typed_relation_definition_with_profile_axis(
        ctx,
        relation,
        parameter,
        SketchRelationEntities {
            sketch,
            sketch_entities,
        },
        markers_by_id,
        loci_by_marker,
        None,
    )
}

pub(super) fn typed_relation_definition_with_profile_axis(
    ctx: &DecodeContext<'_>,
    relation: &FeatureInputRelationInstance,
    parameter: Option<&Parameter>,
    profile: SketchRelationEntities<'_>,
    markers_by_id: &HashMap<&str, &SketchInputEntity>,
    loci_by_marker: &HashMap<String, Vec<SketchLocus>>,
    profile_axis: Option<ProfileAxis>,
) -> Result<Option<SketchConstraintDefinitionInput>, CodecError> {
    use FeatureInputRelationFamily::{
        Angle, CircleDiameter, LineLineDistance, PointLineDistance, PointPointDistance,
        PointPointHorizontalDistance, PointPointVerticalDistance,
    };
    let Some(parameter) = parameter else {
        return Ok(None);
    };
    let record = DimensionRecord {
        ctx,
        relation,
        profile,
        markers_by_id,
        loci_by_marker,
    };
    match relation.family {
        PointPointDistance => record.point_distance(parameter, None),
        PointPointHorizontalDistance => {
            record.point_distance(parameter, Some(profile_axis.unwrap_or(ProfileAxis::U)))
        }
        PointPointVerticalDistance => {
            record.point_distance(parameter, Some(profile_axis.unwrap_or(ProfileAxis::V)))
        }
        PointLineDistance => record.point_line_distance(parameter),
        LineLineDistance => record.line_distance(parameter),
        Angle => record.line_angle(parameter),
        CircleDiameter => record.circle_size(parameter),
    }
}

/// The record of a dimensional relation, with the sketch and the markers that
/// its operands name.
struct DimensionRecord<'a, 'c> {
    ctx: &'a DecodeContext<'c>,
    relation: &'a FeatureInputRelationInstance,
    profile: SketchRelationEntities<'a>,
    markers_by_id: &'a HashMap<&'a str, &'a SketchInputEntity>,
    loci_by_marker: &'a HashMap<String, Vec<SketchLocus>>,
}

impl<'a> DimensionRecord<'a, '_> {
    /// The distance between two points, or between their coordinates along
    /// `axis`.
    fn point_distance(
        &self,
        parameter: &Parameter,
        axis: Option<ProfileAxis>,
    ) -> Result<Option<SketchConstraintDefinitionInput>, CodecError> {
        let known = [self.point(0)?, self.point(1)?];
        if relation_uses_solver_points(self.relation) && known.contains(&None) {
            return Ok(None);
        }
        if let ([Some(first), Some(second)], []) = (&known, self.profile.sketch_entities) {
            let pair = (first != second).then(|| [first.clone(), second.clone()]);
            return Ok(pair.map(|pair| point_dimension(pair, axis, parameter)));
        }
        let Some(expected) = parameter.length().map(Length::get) else {
            return Ok(None);
        };
        let measure = |first: Point2, second: Point2| match axis {
            Some(axis) => axis.separation(first, second),
            None => (second.u - first.u).hypot(second.v - first.v),
        };
        let fits = |first, second| same_relation_dimension_length(measure(first, second), expected);
        let fits_exactly = |first, second| same_dimension_length(measure(first, second), expected);
        if relation_uses_dynamic_operands(self.relation) {
            let pair = self.dynamic_points(&known, fits, fits_exactly)?;
            return Ok(pair.map(|pair| point_dimension(pair, axis, parameter)));
        }
        let owner = match (&known, axis) {
            ([Some(_), None], None) => Some((0, 1)),
            ([None, Some(_)], None) => Some((1, 0)),
            _ => None,
        };
        let ends = owner.and_then(|operands| {
            doubled_profile_distance_loci(
                self.relation,
                operands,
                self.profile.sketch,
                parameter,
                self.profile.sketch_entities,
                self.markers_by_id,
            )
        });
        if let Some((start, end)) = ends {
            return Ok(Some(point_dimension([start, end], axis, parameter)));
        }
        let Some(points) = known_operands(&known, |locus| self.profile.point(locus.place())) else {
            return Ok(None);
        };
        if let [Some((first, at)), Some((second, to))] = points {
            let axis = match axis {
                None if !fits(at, to) => self.projected_axis(at, to, expected),
                axis => axis,
            };
            let pair = (first != second).then(|| [first, second].map(SketchLocus::from));
            return Ok(pair.map(|pair| point_dimension(pair, axis, parameter)));
        }
        let pair = only_operands(points, || self.profile.points(), fits_exactly);
        Ok(pair.map(|pair| point_dimension(pair.map(SketchLocus::from), axis, parameter)))
    }

    /// The axis along which the operands of a projected distance are
    /// `expected` apart, where only one is.
    fn projected_axis(&self, first: Point2, second: Point2, expected: f64) -> Option<ProfileAxis> {
        let projected = self.relation.operands.iter().all(|operand| {
            operand.kind == FeatureInputOperandKind::Native(NativeOperandTag::TAG_BC7C)
        });
        let along =
            |axis: ProfileAxis| same_dimension_length(axis.separation(first, second), expected);
        match (projected, along(ProfileAxis::U), along(ProfileAxis::V)) {
            (true, true, false) => Some(ProfileAxis::U),
            (true, false, true) => Some(ProfileAxis::V),
            _ => None,
        }
    }

    /// The two points of a dynamic relation that `fits` accepts: the `known`
    /// ones, or the only pair that the markers of the operands name, or that
    /// the direct points of the feature give, or that the whole sketch gives.
    fn dynamic_points(
        &self,
        known: &[Option<SketchLocus>; 2],
        fits: impl Fn(Point2, Point2) -> bool,
        fits_exactly: impl Fn(Point2, Point2) -> bool,
    ) -> Result<Option<[SketchLocus; 2]>, CodecError> {
        let points = known_operands(known, |locus| self.profile.point(locus.place()));
        if let Some([Some((first, at)), Some((second, to))]) = points {
            if fits(at, to) {
                return Ok((first != second).then(|| [first, second].map(SketchLocus::from)));
            }
        }
        let [first, second] = [
            self.point_candidates(0, known[0].clone())?,
            self.point_candidates(1, known[1].clone())?,
        ];
        let named = only_match(&self.located(&first), &self.located(&second), &fits);
        if let Some(mut pair) = named {
            pair.sort_unstable();
            return Ok(Some(pair.map(SketchLocus::from)));
        }
        if self.names_an_entity() {
            return Ok(None);
        }
        if let Some(pair) = only_pair(&self.direct_points(), fits) {
            return Ok(Some(pair.map(SketchLocus::from)));
        }
        // A family-scoped native tag is not a locus identity. Where no marker
        // resolves to a center carrier, the points of the whole sketch are the
        // witness; an ambiguous center must not be bypassed by a distance that
        // coincides elsewhere in the sketch.
        for marker in [self.marker(0), self.marker(1)].into_iter().flatten() {
            let centers = dynamic_marker_center_candidates(
                self.ctx,
                marker,
                self.profile.sketch,
                self.markers_by_id,
                self.loci_by_marker,
                self.profile.sketch_entities,
            )?;
            if centers.is_some() {
                return Ok(None);
            }
        }
        let pair = only_pair(&self.profile.points(), fits_exactly);
        Ok(pair.map(|pair| pair.map(SketchLocus::from)))
    }

    fn point_line_distance(
        &self,
        parameter: &Parameter,
    ) -> Result<Option<SketchConstraintDefinitionInput>, CodecError> {
        let Some(expected) = parameter.length().map(Length::get) else {
            return Ok(None);
        };
        let distance = |point: Point2, line: Straight| line.distance(measure::planar(point));
        let fits = |point, line| same_relation_dimension_length(distance(point, line), expected);
        let fits_exactly = |point, line| same_dimension_length(distance(point, line), expected);
        let (point, line) = (self.point(0)?, self.curve(1)?);
        let both = point.is_some() && line.is_some();
        let definition = |pair: [Place<'_, SketchEntityId>; 2]| {
            point_dimension(pair.map(SketchLocus::from), None, parameter)
        };
        if !relation_uses_dynamic_operands(self.relation) {
            let (points, lines) = self.point_and_line(point.as_ref(), line.as_ref());
            let pair = only_match(&points, &lines, |point, line| {
                both || fits_exactly(point, line)
            });
            return Ok(pair.map(definition));
        }
        let points = match &point {
            Some(point) => vec![point.clone()],
            None => self.point_candidates(0, None)?,
        };
        let lines = self.line_candidates(1)?;
        if let Some(pair) = only_match(&self.located(&points), &self.lines(&lines), fits) {
            return Ok(Some(definition(pair)));
        }
        // An operand that names an entity narrows the sketch to it.
        let explicit = |index: usize| {
            let operand = self.relation.operands.get(index);
            operand.is_some_and(|operand| operand.entity_ref.is_some())
        };
        if (point.is_some() || !explicit(0)) && (line.is_some() || !explicit(1)) {
            let (points, lines) = self.point_and_line(
                point.as_ref().filter(|_| explicit(0)),
                line.as_ref().filter(|_| explicit(1)),
            );
            if let Some(pair) = only_match(&points, &lines, fits_exactly) {
                return Ok(Some(definition(pair)));
            }
        }
        if !both {
            return Ok(None);
        }
        let (points, lines) = self.point_and_line(point.as_ref(), line.as_ref());
        Ok(only_match(&points, &lines, fits).map(definition))
    }

    /// The point and the line that are known, or each one of the sketch.
    fn point_and_line<'k>(
        &self,
        point: Option<&'k SketchLocus>,
        line: Option<&'k SketchEntityId>,
    ) -> (Vec<PointAt<'k>>, Vec<LineAt<'k>>)
    where
        'a: 'k,
    {
        let points = match point {
            Some(point) => self.profile.point(point.place()).into_iter().collect(),
            None => self.profile.points(),
        };
        let lines = match line {
            Some(line) => self.profile.line(line).into_iter().collect(),
            None => self.profile.lines(None),
        };
        (points, lines)
    }

    fn line_distance(
        &self,
        parameter: &Parameter,
    ) -> Result<Option<SketchConstraintDefinitionInput>, CodecError> {
        let Some(expected) = parameter.length().map(Length::get) else {
            return Ok(None);
        };
        let fits = |first: Straight, second: Straight| {
            measure::line_distance(first, second)
                .is_some_and(|measured| same_relation_dimension_length(measured, expected))
        };
        let fits_exactly = |first: Straight, second: Straight| {
            measure::line_distance(first, second)
                .is_some_and(|measured| same_dimension_length(measured, expected))
        };
        let definition =
            |pair: [Place<'_, SketchEntityId>; 2]| SketchConstraintDefinitionInput::Distance {
                entities: pair.iter().map(|(id, _)| (*id).clone()).collect(),
                parameter: parameter.id.clone(),
            };
        // Two operands of different index that resolve to one line leave the
        // other line open.
        let other_line = |line| match self.relation.operands.as_slice() {
            [first, second] if first.entity_index != second.entity_index => only_operands(
                [Some(line), None],
                || self.profile.lines(None),
                fits_exactly,
            ),
            _ => None,
        };
        if !relation_uses_dynamic_operands(self.relation) {
            let known = [self.distance_line(0)?, self.distance_line(1)?];
            let Some(lines) = known_operands(&known, |id| self.profile.line(id)) else {
                return Ok(None);
            };
            let pair = match lines {
                [Some((first, at)), Some((second, to))] if first != second => {
                    measure::line_distance(at, to).map(|_| [first, second])
                }
                [Some(line), Some(_)] => other_line(line),
                lines => {
                    let unknown = usize::from(lines[0].is_some());
                    let marker =
                        relation_line_point_marker(self.relation, unknown, self.markers_by_id)
                            .filter(|_| lines.iter().any(Option::is_some));
                    let on = marker.and_then(|marker| {
                        let locus = marker_point_locus(
                            marker.id(),
                            self.markers_by_id,
                            self.loci_by_marker,
                        )?;
                        profile_locus_point(&locus, self.profile.sketch_entities)
                    });
                    if marker.is_some() && on.is_none() {
                        return Ok(None);
                    }
                    only_operands(lines, || self.profile.lines(on), fits_exactly)
                }
            };
            return Ok(pair.map(definition));
        }
        let [first, second] = [self.line_candidates(0)?, self.line_candidates(1)?];
        if let Some(mut pair) = only_match(&self.lines(&first), &self.lines(&second), fits) {
            pair.sort_unstable();
            return Ok(Some(definition(pair)));
        }
        let known = [self.curve(0)?, self.curve(1)?];
        let lines = known_operands(&known, |id| self.profile.line(id))
            .filter(|lines| lines.iter().any(Option::is_some));
        let pair = lines
            .and_then(|lines| only_operands(lines, || self.profile.lines(None), fits))
            .or_else(|| {
                // A dynamic operand carries a family tag, not the identity of a
                // line, so the whole sketch is the remaining scope.
                (!self.names_an_entity())
                    .then(|| only_pair(&self.profile.lines(None), fits_exactly))
                    .flatten()
            })
            .or_else(|| match lines? {
                [Some((first, at)), Some((second, _))] if first == second => {
                    other_line((first, at))
                }
                _ => None,
            });
        Ok(pair.map(definition))
    }

    fn line_angle(
        &self,
        parameter: &Parameter,
    ) -> Result<Option<SketchConstraintDefinitionInput>, CodecError> {
        let Some(expected) = parameter.angle().map(Angle::get) else {
            return Ok(None);
        };
        let definition = |[first, second]: [Place<'_, SketchEntityId>; 2]| {
            SketchConstraintDefinitionInput::Angle {
                first: first.0.clone(),
                second: second.0.clone(),
                parameter: parameter.id.clone(),
            }
        };
        let known = [self.curve(0)?, self.curve(1)?];
        let lines = known_operands(&known, |id| self.profile.line(id));
        if !relation_uses_dynamic_operands(self.relation) {
            let pair = match lines {
                Some([Some((first, _)), Some((second, _))]) => {
                    (first != second).then_some([first, second])
                }
                lines => lines.and_then(|lines| {
                    only_operands(
                        lines,
                        || self.profile.lines(None),
                        |first, second| same_dimension_angle(first.angle(second), expected),
                    )
                }),
            };
            return Ok(pair.map(definition));
        }
        // The line role of a dynamic operand states no direction.
        let fits = |first: Straight, second: Straight| {
            same_undirected_angle(first.angle(second), expected)
        };
        let [first, second] = [self.line_candidates(0)?, self.line_candidates(1)?];
        let pair = only_match(&self.lines(&first), &self.lines(&second), fits)
            .or_else(|| only_operands(lines?, || self.profile.lines(None), fits));
        Ok(pair.map(definition))
    }

    /// The radius or the diameter of a circle, or of several.
    fn circle_size(
        &self,
        parameter: &Parameter,
    ) -> Result<Option<SketchConstraintDefinitionInput>, CodecError> {
        let Some(display) = parameter.display else {
            return Ok(None);
        };
        let SketchRelationEntities {
            sketch,
            sketch_entities,
        } = self.profile;
        let parameter_id = parameter.id.clone();
        if let Some(entities) = repeated_dimensioned_circular_entities(
            self.relation,
            parameter,
            sketch,
            sketch_entities,
        ) {
            return Ok(Some(match display {
                DimensionDisplay::Radius => SketchConstraintDefinitionInput::RepeatedRadius {
                    entities,
                    parameter: parameter_id,
                },
                DimensionDisplay::Diameter => SketchConstraintDefinitionInput::RepeatedDiameter {
                    entities,
                    parameter: parameter_id,
                },
            }));
        }
        let stated = self.profile.entities().find(|entity| {
            entity.geometry_ref.as_deref() == Some(self.relation.id.as_str())
                && circular(entity).is_some()
        });
        let named = match (stated, self.marker(0)) {
            (Some(entity), _) => Some(entity.id().clone()),
            (None, Some(marker)) => {
                match marker_center_dimensioned_entity(marker, sketch, sketch_entities, parameter) {
                    Some(entity) => Some(entity),
                    None if sketch_entities.is_empty() => single_marker_entity(
                        self.ctx,
                        marker,
                        self.markers_by_id,
                        self.loci_by_marker,
                    )?,
                    None => single_marker_circular_entity(
                        self.ctx,
                        marker,
                        self.markers_by_id,
                        self.loci_by_marker,
                        sketch_entities,
                    )?,
                }
            }
            (None, None) => None,
        };
        let Some(entity) =
            named.or_else(|| unique_dimensioned_circle_entity(sketch, sketch_entities, parameter))
        else {
            return Ok(None);
        };
        if !sketch_entities.is_empty()
            && (parameter.length().is_none()
                || find_profile_entity(sketch_entities, &entity)
                    .and_then(circular)
                    .is_none())
        {
            return Ok(None);
        }
        Ok(Some(match display {
            DimensionDisplay::Radius => SketchConstraintDefinitionInput::Radius {
                entity,
                parameter: parameter_id,
            },
            DimensionDisplay::Diameter => SketchConstraintDefinitionInput::Diameter {
                entity,
                parameter: parameter_id,
            },
        }))
    }

    fn marker(&self, index: usize) -> Option<&'a str> {
        relation_operand_marker(
            self.relation,
            index,
            self.profile.sketch,
            self.markers_by_id,
        )
    }

    /// Whether an operand of the record names an entity.
    fn names_an_entity(&self) -> bool {
        let mut operands = self.relation.operands.iter();
        operands.any(|operand| operand.entity_ref.is_some())
    }

    /// The point that operand `index` states.
    fn point(&self, index: usize) -> Result<Option<SketchLocus>, CodecError> {
        let entities = self.profile.sketch_entities;
        let is_point = |entity: &SketchEntity| {
            matches!(
                entity.geometry.definition(),
                SketchGeometryDefinition::Point { .. }
            )
        };
        let solved = entities
            .iter()
            .find(|entity| {
                entity.geometry_ref.as_deref().is_some_and(|geometry_ref| {
                    relation_operand_geometry_ref_matches(geometry_ref, self.relation, index)
                })
            })
            .filter(|entity| is_point(entity));
        if let Some(entity) = solved {
            return Ok(Some(SketchLocus::Entity(entity.id().clone())));
        }
        let Some(marker) = self.marker(index) else {
            return Ok(None);
        };
        if matches!(
            self.relation
                .operands
                .get(index)
                .map(|operand| operand.kind),
            Some(FeatureInputOperandKind::Native(
                NativeOperandTag::TAG_837B | NativeOperandTag::TAG_BC7C
            ))
        ) {
            let locus = qualified_or_linked_point_locus(
                marker,
                self.markers_by_id,
                self.loci_by_marker,
                entities,
            );
            if locus.is_some() {
                return Ok(locus);
            }
        }
        let named = entities
            .iter()
            .find(|entity| entity.native_ref.as_deref() == Some(marker) && is_point(entity));
        if let Some(entity) = named {
            return Ok(Some(SketchLocus::Entity(entity.id().clone())));
        }
        if relation_uses_dynamic_operands(self.relation)
            && dynamic_point_operand(self.relation, index)
        {
            return dynamic_marker_point_locus(
                self.ctx,
                marker,
                self.profile.sketch,
                self.markers_by_id,
                self.loci_by_marker,
                entities,
            );
        }
        Ok(marker_point_locus(
            marker,
            self.markers_by_id,
            self.loci_by_marker,
        ))
    }

    /// The line that operand `index` states.
    fn curve(&self, index: usize) -> Result<Option<SketchEntityId>, CodecError> {
        let solved = solver_line_entity(
            self.relation,
            index,
            self.profile.sketch,
            self.profile.sketch_entities,
        );
        match (solved, self.marker(index)) {
            (Some(entity), _) => Ok(Some(entity)),
            (None, Some(marker)) => self.marker_line(marker),
            (None, None) => Ok(None),
        }
    }

    /// The line that operand `index` of a distance of lines states, or that
    /// goes through the point that it states.
    fn distance_line(&self, index: usize) -> Result<Option<SketchEntityId>, CodecError> {
        if let Some(entity) = self.curve(index)? {
            return Ok(Some(entity));
        }
        match self.marker(index) {
            Some(_) => Ok(None),
            None => relation_line_point_marker(self.relation, index, self.markers_by_id)
                .map_or(Ok(None), |marker| self.marker_line(marker.id())),
        }
    }

    fn marker_line(&self, marker: &str) -> Result<Option<SketchEntityId>, CodecError> {
        single_marker_line_entity(
            self.ctx,
            marker,
            self.markers_by_id,
            self.loci_by_marker,
            self.profile.sketch_entities,
        )
    }

    /// The `known` point and the points that the marker of the dynamic operand
    /// `index` gives.
    fn point_candidates(
        &self,
        index: usize,
        known: Option<SketchLocus>,
    ) -> Result<Vec<SketchLocus>, CodecError> {
        let mut candidates = known.into_iter().collect::<Vec<_>>();
        if let Some(marker) = self.marker(index) {
            candidates.extend(dynamic_marker_point_candidates(
                self.ctx,
                marker,
                self.profile.sketch,
                self.markers_by_id,
                self.loci_by_marker,
                self.profile.sketch_entities,
            )?);
        }
        Ok(candidates)
    }

    /// The positions of `loci`, each once, under the first that has it.
    fn located<'l>(&self, loci: &'l [SketchLocus]) -> Vec<PointAt<'l>> {
        let mut points = loci
            .iter()
            .filter_map(|locus| self.profile.point(locus.place()))
            .collect();
        merge_coincident(&mut points);
        points
    }

    /// The points that the direct point markers of the feature give, where
    /// both operands name such a marker.
    fn direct_points(&self) -> Vec<PointAt<'a>> {
        let is_direct = |marker: &str| {
            self.markers_by_id.get(marker).is_some_and(|marker| {
                marker.feature_ref.as_deref() == Some(self.relation.feature_ref.as_str())
                    && marker.coordinates_m.is_some()
                    && marker.links().is_empty()
                    && matches!(
                        marker.kind(),
                        SketchInputKind::Point | SketchInputKind::ConstrainedPoint
                    )
            })
        };
        if !(0..2).all(|index| self.marker(index).is_some_and(is_direct)) {
            return Vec::new();
        }
        let mut points = self
            .profile
            .entities()
            .filter(|entity| entity.native_ref.as_deref().is_some_and(is_direct))
            .filter_map(|entity| Some(((entity.id(), None), measure::position(entity, None)?)))
            .collect::<Vec<_>>();
        points.sort_unstable_by_key(|(place, _)| *place);
        merge_coincident(&mut points);
        points
    }

    /// The lines of the sketch that the dynamic operand `index` can name.
    fn line_candidates(&self, index: usize) -> Result<Vec<SketchEntityId>, CodecError> {
        let SketchRelationEntities {
            sketch,
            sketch_entities,
        } = self.profile;
        if let Some(entity) = solver_line_entity(self.relation, index, sketch, sketch_entities) {
            return Ok(vec![entity]);
        }
        let marker = self.marker(index).or_else(|| {
            relation_line_point_marker(self.relation, index, self.markers_by_id)
                .map(SketchInputEntity::id)
        });
        let Some(marker) = marker else {
            return Ok(Vec::new());
        };
        let mut lines = dynamic_marker_line_candidates(
            self.ctx,
            marker,
            self.markers_by_id,
            self.loci_by_marker,
            sketch_entities,
        )?;
        lines.retain(|line| {
            find_profile_entity(sketch_entities, line)
                .is_some_and(|entity| entity.sketch == *sketch)
        });
        Ok(lines)
    }

    fn lines<'l>(&self, lines: &'l [SketchEntityId]) -> Vec<LineAt<'l>> {
        lines
            .iter()
            .filter_map(|line| self.profile.line(line))
            .collect()
    }
}

/// The distance of two places, or of their coordinates along `axis`.
fn point_dimension(
    [first, second]: [SketchLocus; 2],
    axis: Option<ProfileAxis>,
    parameter: &Parameter,
) -> SketchConstraintDefinitionInput {
    let parameter = parameter.id.clone();
    match axis {
        None => SketchConstraintDefinitionInput::DistanceLoci {
            first,
            second,
            parameter,
        },
        Some(ProfileAxis::U) => SketchConstraintDefinitionInput::HorizontalDistance {
            first,
            second,
            parameter,
        },
        Some(ProfileAxis::V) => SketchConstraintDefinitionInput::VerticalDistance {
            first,
            second,
            parameter,
        },
    }
}

/// The center and the radius of a circle or an arc.
fn circular(entity: &SketchEntity) -> Option<(Point2, f64)> {
    match entity.geometry.definition() {
        SketchGeometryDefinition::Circle { center, radius }
        | SketchGeometryDefinition::Arc { center, radius, .. } => {
            Some((center.get(), radius.get()))
        }
        _ => None,
    }
}

fn solver_line_entity(
    relation: &FeatureInputRelationInstance,
    index: usize,
    sketch: &SketchId,
    sketch_entities: &[SketchEntity],
) -> Option<SketchEntityId> {
    let operand = relation.operands.get(index)?;
    if !relation_uses_solver_line_operand(relation, index) {
        return None;
    }
    if let Some(entity_ref) = operand.entity_ref.as_deref() {
        let mut selected = None;
        for entity in sketch_entities {
            if entity.sketch != *sketch
                || entity.native_ref.as_deref() != Some(entity_ref)
                || !matches!(
                    entity.geometry.definition(),
                    SketchGeometryDefinition::Line { .. }
                )
            {
                continue;
            }
            if selected.is_some() {
                return None;
            }
            selected = Some(entity.id());
        }
        if let Some(entity) = selected {
            return Some(entity.clone());
        }
        if !relation_uses_dynamic_operands(relation) {
            return None;
        }
    }
    let mut selected = None;
    for entity in sketch_entities {
        if entity.sketch != *sketch
            || !entity.geometry_ref.as_deref().is_some_and(|geometry_ref| {
                solver_line_geometry_ref_matches(
                    geometry_ref,
                    &relation.feature_ref,
                    operand.entity_index,
                )
            })
            || !matches!(
                entity.geometry.definition(),
                SketchGeometryDefinition::Line { .. }
            )
        {
            continue;
        }
        if selected.is_some() {
            return None;
        }
        selected = Some(entity.id());
    }
    selected.cloned()
}

fn repeated_dimensioned_circular_entities(
    relation: &FeatureInputRelationInstance,
    parameter: &Parameter,
    sketch: &SketchId,
    sketch_entities: &[SketchEntity],
) -> Option<Vec<SketchEntityId>> {
    // Display-only scalar runs use the owner sketch's radius population.
    let repeated_display = relation.parameter_scalar_ref().is_none()
        && relation.scalar_refs().len() >= 2
        && relation.operands.len() == 1
        && parameter.native_ref.is_none()
        && super::relation_geometry::is_reference_relation_parameter(&parameter.properties)
        && parameter
            .properties
            .get(super::relation_geometry::RELATION_PARAMETER_ID_PROPERTY)
            == Some(&relation.id);
    let parameter_native_ref = parameter.native_ref.as_deref();
    if !repeated_display && relation.parameter_scalar_ref() != parameter_native_ref {
        return None;
    }
    let expected_radius = parameter.radius()?;
    let matches = |entity: &SketchEntity| -> bool {
        if entity.sketch != *sketch
            || (!repeated_display && entity.geometry_ref.as_deref() != parameter_native_ref)
        {
            return false;
        }
        circular(entity).is_some_and(|(_, radius)| same_dimension_length(radius, expected_radius))
    };
    let mut count = 0usize;
    for entity in sketch_entities {
        if matches(entity) {
            count += 1;
        }
    }
    if count < 2 || count > relation.scalar_refs().len() {
        return None;
    }
    let mut entities = Vec::new();
    for entity in sketch_entities {
        if matches(entity) {
            entities.push(entity.id().clone());
        }
    }
    Some(entities)
}

pub(super) fn doubled_profile_distance_loci(
    relation: &FeatureInputRelationInstance,
    operands: (usize, usize),
    sketch: &SketchId,
    parameter: &Parameter,
    sketch_entities: &[SketchEntity],
    markers_by_id: &HashMap<&str, &SketchInputEntity>,
) -> Option<(SketchLocus, SketchLocus)> {
    const NATIVE_TO_IR: f64 = 1000.0;
    let expected = parameter.length()?;
    let line_marker_id = relation_operand_marker(relation, operands.0, sketch, markers_by_id)?;
    let center_marker_id = relation_operand_marker(relation, operands.1, sketch, markers_by_id)?;
    let line_marker = markers_by_id.get(line_marker_id)?;
    let center_marker = markers_by_id.get(center_marker_id)?;
    if line_marker.feature_ref.as_deref() != Some(relation.feature_ref.as_str())
        || center_marker.feature_ref.as_deref() != Some(relation.feature_ref.as_str())
    {
        return None;
    }
    let mut center_is_distance_handle = false;
    for marker in markers_by_id.values() {
        if marker.feature_ref.as_deref() != Some(relation.feature_ref.as_str())
            || marker.kind()
                != SketchInputKind::Relation(crate::records::SketchRelationKind::Distance)
        {
            continue;
        }
        let [link] = marker.links() else {
            continue;
        };
        if link.entity_ref == center_marker.id() {
            center_is_distance_handle = true;
            break;
        }
    }
    if !center_is_distance_handle {
        return None;
    }
    let line_coordinates = line_marker.coordinates_m?;
    let center_coordinates = center_marker.coordinates_m?;
    let [line_u, line_v] = line_coordinates.get();
    let [center_u, center_v] = center_coordinates.get();
    if ![
        (center_u - line_u).abs() * NATIVE_TO_IR * 2.0,
        (center_v - line_v).abs() * NATIVE_TO_IR * 2.0,
    ]
    .into_iter()
    .any(|distance| same_dimension_length(distance, expected.get()))
    {
        return None;
    }
    let mut selected = None;
    for entity in sketch_entities {
        if entity.sketch != *sketch || entity.native_ref.as_deref() != Some(line_marker_id) {
            continue;
        }
        let SketchGeometryDefinition::Line { start, end } = *entity.geometry.definition() else {
            continue;
        };
        if !same_dimension_length((end.u - start.u).hypot(end.v - start.v), expected.get()) {
            continue;
        }
        if selected.is_some() {
            return None;
        }
        selected = Some(entity.id());
    }
    let identity = selected?;
    Some((
        SketchLocus::Start(identity.clone()),
        SketchLocus::End(identity.clone()),
    ))
}

pub(super) fn find_profile_entity<'a>(
    entities: &'a [SketchEntity],
    id: &SketchEntityId,
) -> Option<&'a SketchEntity> {
    entities.iter().find(|entity| entity.id() == id)
}

fn dynamic_marker_point_candidates(
    ctx: &DecodeContext<'_>,
    marker: &str,
    sketch: &SketchId,
    markers_by_id: &HashMap<&str, &SketchInputEntity>,
    loci_by_marker: &HashMap<String, Vec<SketchLocus>>,
    sketch_entities: &[SketchEntity],
) -> Result<Vec<SketchLocus>, CodecError> {
    let mut marker_ids = HashSet::new();
    collect_marker_identity_ids(ctx, marker, markers_by_id, &mut marker_ids)?;
    let centers = dynamic_marker_center_candidates(
        ctx,
        marker,
        sketch,
        markers_by_id,
        loci_by_marker,
        sketch_entities,
    )?;
    if let Some(centers) = centers.filter(|centers| !centers.is_empty()) {
        return Ok(if centers.len() == 1 {
            centers
        } else {
            Vec::new()
        });
    }
    let mut candidates = Vec::new();
    if let Some(locus) = marker_point_locus(marker, markers_by_id, loci_by_marker) {
        if let Some(entity) = find_profile_entity(sketch_entities, locus.entity()) {
            if entity.sketch == *sketch && profile_locus_point(&locus, sketch_entities).is_some() {
                candidates.push(locus);
            }
        }
    }
    for entity in sketch_entities {
        if entity.sketch != *sketch
            || !matches!(
                entity.geometry.definition(),
                SketchGeometryDefinition::Point { .. }
            )
        {
            continue;
        }
        if dynamic_entity_has_marker_identity(entity, &marker_ids) {
            candidates.push(SketchLocus::Entity(entity.id().clone()));
        }
    }
    sort_profile_loci(&mut candidates);
    Ok(candidates)
}

fn dynamic_entity_has_marker_identity(entity: &SketchEntity, marker_ids: &HashSet<&str>) -> bool {
    for reference in entity
        .native_ref
        .as_deref()
        .into_iter()
        .chain(entity.geometry_ref.as_deref())
        .chain(entity.endpoint_refs.iter().map(std::string::String::as_str))
    {
        if marker_ids.contains(reference) {
            return true;
        }
    }
    false
}

fn dynamic_marker_point_locus(
    ctx: &DecodeContext<'_>,
    marker: &str,
    sketch: &SketchId,
    markers_by_id: &HashMap<&str, &SketchInputEntity>,
    loci_by_marker: &HashMap<String, Vec<SketchLocus>>,
    sketch_entities: &[SketchEntity],
) -> Result<Option<SketchLocus>, CodecError> {
    match dynamic_marker_center_candidates(
        ctx,
        marker,
        sketch,
        markers_by_id,
        loci_by_marker,
        sketch_entities,
    )? {
        Some(candidates) if !candidates.is_empty() => Ok(if candidates.len() == 1 {
            candidates.into_iter().next()
        } else {
            None
        }),
        Some(_) | None => Ok(marker_point_locus(marker, markers_by_id, loci_by_marker)),
    }
}

fn dynamic_marker_center_candidates(
    ctx: &DecodeContext<'_>,
    marker: &str,
    sketch: &SketchId,
    markers_by_id: &HashMap<&str, &SketchInputEntity>,
    loci_by_marker: &HashMap<String, Vec<SketchLocus>>,
    sketch_entities: &[SketchEntity],
) -> Result<Option<Vec<SketchLocus>>, CodecError> {
    let mut marker_ids = HashSet::new();
    collect_marker_identity_ids(ctx, marker, markers_by_id, &mut marker_ids)?;
    let mut has_arc_marker = false;
    let mut centers = Vec::new();
    for marker_id in marker_ids {
        let Some(marker) = markers_by_id.get(marker_id) else {
            continue;
        };
        if !matches!(marker.kind(), SketchInputKind::Arc) {
            continue;
        }
        has_arc_marker = true;
        let Some(locus) = marker_point_locus(marker_id, markers_by_id, loci_by_marker) else {
            continue;
        };
        let Some(entity) = find_profile_entity(sketch_entities, locus.entity()) else {
            continue;
        };
        if entity.sketch == *sketch
            && matches!(
                entity.geometry.definition(),
                SketchGeometryDefinition::Arc { .. }
            )
        {
            centers.push(SketchLocus::Center(entity.id().clone()));
        }
    }
    if !has_arc_marker {
        return Ok(None);
    }
    sort_profile_loci(&mut centers);
    Ok(Some(centers))
}

fn dynamic_marker_line_candidates(
    ctx: &DecodeContext<'_>,
    marker: &str,
    markers_by_id: &HashMap<&str, &SketchInputEntity>,
    loci_by_marker: &HashMap<String, Vec<SketchLocus>>,
    sketch_entities: &[SketchEntity],
) -> Result<Vec<SketchEntityId>, CodecError> {
    let mut marker_ids = HashSet::new();
    collect_marker_identity_ids(ctx, marker, markers_by_id, &mut marker_ids)?;
    let mut candidates = marker_entities(
        ctx,
        marker,
        markers_by_id,
        loci_by_marker,
        MarkerEntityFilter::Lines(sketch_entities),
    )?;
    for entity in sketch_entities {
        if matches!(
            entity.geometry.definition(),
            SketchGeometryDefinition::Line { .. }
        ) && dynamic_entity_has_marker_identity(entity, &marker_ids)
        {
            candidates.push(entity.id().clone());
        }
    }
    if candidates.is_empty() {
        if let Some(entity) =
            single_marker_line_entity(ctx, marker, markers_by_id, loci_by_marker, sketch_entities)?
        {
            candidates.push(entity);
        }
    }
    candidates.sort_unstable_by(Ord::cmp);
    candidates.dedup();
    Ok(candidates)
}

/// Collect the markers that the links of `marker_id` reach, itself included.
///
/// A sketch can chain hundreds of markers, so the walk keeps its pending
/// markers in a list and takes one nesting level however long the chain is.
/// Each marker is followed once.
fn collect_marker_identity_ids<'a>(
    ctx: &DecodeContext<'_>,
    marker_id: &'a str,
    markers_by_id: &HashMap<&str, &'a SketchInputEntity>,
    marker_ids: &mut HashSet<&'a str>,
) -> Result<(), CodecError> {
    const OPERATION: &str = "collect SLDPRT dynamic marker identities";
    let _depth = ctx.enter_nested(OPERATION)?;
    let mut pending = vec![marker_id];
    while let Some(marker_id) = pending.pop() {
        if !marker_ids.insert(marker_id) {
            continue;
        }
        let Some(marker) = markers_by_id.get(marker_id) else {
            continue;
        };
        for link in marker.links() {
            if link.entity_ref != marker_id
                && (!matches!(marker.kind(), SketchInputKind::Relation(_))
                    || !relation_link_identifies_owner(marker, link))
            {
                pending.push(&link.entity_ref);
            }
        }
    }
    Ok(())
}

pub(super) fn same_dimension_angle(left: f64, right: f64) -> bool {
    (left - right).abs()
        <= EPS_RELATION_LOCI_SAME_DIMENSION_ANGLE_E9 * left.abs().max(right.abs()).max(1.0)
}

/// Whether two angles between lines that have no direction are equal. Such an
/// angle stands for its supplement too.
pub(super) fn same_undirected_angle(left: f64, right: f64) -> bool {
    let fold = |angle: f64| {
        let angle = angle.rem_euclid(std::f64::consts::PI);
        angle.min(std::f64::consts::PI - angle)
    };
    same_dimension_angle(fold(left), fold(right))
}

pub(super) fn profile_locus_point(
    locus: &SketchLocus,
    sketch_entities: &[SketchEntity],
) -> Option<Point2> {
    let (id, point) = locus.place();
    measure::position(find_profile_entity(sketch_entities, id)?, point)
}

fn canonicalize_physical_loci(
    loci: &mut Vec<SketchLocus>,
    entities_by_id: &HashMap<&SketchEntityId, &SketchEntity>,
    quantum: f64,
) {
    if loci.len() < 2 {
        return;
    }
    let mut first_point = None;
    let mut coincident = true;
    let mut minimum = 0;
    for (index, locus) in loci.iter().enumerate() {
        let Some(entity) = entities_by_id.get(locus.entity()) else {
            return;
        };
        let Some(point) = measure::position(entity, locus.place().1) else {
            return;
        };
        let point = quantize(point, quantum);
        if let Some(first) = first_point {
            coincident &= point == first;
        } else {
            first_point = Some(point);
        }
        if locus.place() < loci[minimum].place() {
            minimum = index;
        }
    }
    if coincident {
        loci.swap(0, minimum);
        loci.truncate(1);
    }
}

pub(super) fn relation_operand_marker<'a>(
    relation: &'a FeatureInputRelationInstance,
    index: usize,
    sketch: &SketchId,
    markers_by_id: &HashMap<&str, &'a SketchInputEntity>,
) -> Option<&'a str> {
    let operand = relation.operands.get(index)?;
    if sketch.as_str().contains("sketch#compact:") && operand.kind == FeatureInputOperandKind::D6 {
        let mut coordinate_handles = collect_handle_markers(
            markers_by_id.values().copied(),
            &relation.feature_ref,
            |marker| {
                marker.coordinates_m.is_some()
                    && matches!(
                        marker.kind(),
                        SketchInputKind::Point | SketchInputKind::ConstrainedPoint
                    )
            },
        );
        coordinate_handles.sort_unstable_by_key(|left| left.offset());
        return coordinate_handles
            .get(usize::from(operand.entity_index))
            .map(|marker| marker.id());
    }
    match operand.entity_ref.as_deref() {
        Some(marker) => Some(marker),
        None => dynamic_relation_marker(relation, index, markers_by_id),
    }
}

fn dynamic_point_operand(relation: &FeatureInputRelationInstance, index: usize) -> bool {
    matches!(
        (relation.family, index),
        (
            FeatureInputRelationFamily::PointPointDistance
                | FeatureInputRelationFamily::PointPointHorizontalDistance
                | FeatureInputRelationFamily::PointPointVerticalDistance,
            0 | 1
        ) | (FeatureInputRelationFamily::PointLineDistance, 0)
    )
}

fn dynamic_relation_marker<'a>(
    relation: &FeatureInputRelationInstance,
    index: usize,
    markers_by_id: &HashMap<&str, &'a SketchInputEntity>,
) -> Option<&'a str> {
    if !relation_uses_dynamic_operands(relation) {
        return None;
    }
    let point_role = dynamic_point_operand(relation, index);
    let line_role = matches!(
        (relation.family, index),
        (
            FeatureInputRelationFamily::LineLineDistance | FeatureInputRelationFamily::Angle,
            0 | 1
        ) | (FeatureInputRelationFamily::PointLineDistance, 1)
    );
    if !point_role && !line_role {
        return None;
    }
    let operand = relation.operands.get(index)?;
    let address = u32::from(operand.entity_index);
    let direct_kind = |marker: &SketchInputEntity| {
        if point_role {
            matches!(
                marker.kind(),
                SketchInputKind::Point | SketchInputKind::ConstrainedPoint
            )
        } else {
            matches!(
                marker.kind(),
                SketchInputKind::LineOrCircle | SketchInputKind::Arc
            )
        }
    };
    let address_kind = |marker: &SketchInputEntity| {
        direct_kind(marker)
            || (point_role && matches!(marker.kind(), SketchInputKind::Arc))
            || matches!(marker.kind(), SketchInputKind::Relation(_))
    };
    let by_object = collect_handle_markers(
        markers_by_id.values().copied(),
        &relation.feature_ref,
        |marker| marker.object_index() == Some(address) && address_kind(marker),
    );
    if !by_object.is_empty() {
        if point_role {
            if let Some(marker) = unique_dynamic_marker(by_object.iter().copied(), direct_kind) {
                return Some(marker);
            }
            if let Some(marker) = unique_dynamic_marker(by_object.iter().copied(), |marker| {
                matches!(marker.kind(), SketchInputKind::Arc)
            }) {
                return Some(marker);
            }
        }
        return unique_dynamic_marker(by_object.into_iter(), |_| true);
    }
    let by_local = collect_handle_markers(
        markers_by_id.values().copied(),
        &relation.feature_ref,
        |marker| marker.local_id() == Some(address) && address_kind(marker),
    );
    if !by_local.is_empty() {
        if point_role {
            if let Some(marker) = unique_dynamic_marker(by_local.iter().copied(), direct_kind) {
                return Some(marker);
            }
            if let Some(marker) = unique_dynamic_marker(by_local.iter().copied(), |marker| {
                matches!(marker.kind(), SketchInputKind::Arc)
            }) {
                return Some(marker);
            }
        }
        return unique_dynamic_marker(by_local.into_iter(), |_| true);
    }
    let mut ordinal = collect_handle_markers(
        markers_by_id.values().copied(),
        &relation.feature_ref,
        direct_kind,
    );
    ordinal.sort_unstable_by(|left, right| {
        left.offset()
            .cmp(&right.offset())
            .then_with(|| left.ordinal().cmp(&right.ordinal()))
            .then_with(|| left.id().cmp(right.id()))
    });
    ordinal
        .get(usize::from(operand.entity_index))
        .map(|marker| marker.id())
}

fn unique_dynamic_marker<'a>(
    candidates: impl Iterator<Item = &'a SketchInputEntity>,
    matches: impl Fn(&SketchInputEntity) -> bool,
) -> Option<&'a str> {
    let mut selected = None;
    for candidate in candidates {
        if !matches(candidate) {
            continue;
        }
        if selected.is_some_and(|id| id != candidate.id()) {
            return None;
        }
        selected = Some(candidate.id());
    }
    selected
}

fn relation_line_point_marker<'a>(
    relation: &FeatureInputRelationInstance,
    index: usize,
    markers_by_id: &HashMap<&str, &'a SketchInputEntity>,
) -> Option<&'a SketchInputEntity> {
    let operand = relation.operands.get(index)?;
    if operand.kind != FeatureInputOperandKind::Native(NativeOperandTag::TAG_8386)
        || operand.entity_ref.is_some()
    {
        return None;
    }
    let mut selected = None;
    for marker in markers_by_id.values().copied() {
        if marker.feature_ref.as_deref() != Some(relation.feature_ref.as_str())
            || marker.local_id() != Some(u32::from(operand.entity_index))
            || marker.coordinates_m.is_none()
            || !matches!(
                marker.kind(),
                SketchInputKind::Point | SketchInputKind::ConstrainedPoint
            )
        {
            continue;
        }
        if selected.is_some() {
            return None;
        }
        selected = Some(marker);
    }
    selected
}

fn marker_center_dimensioned_entity(
    marker_id: &str,
    sketch: &SketchId,
    sketch_entities: &[SketchEntity],
    parameter: &Parameter,
) -> Option<SketchEntityId> {
    let expected = parameter.radius()?;
    let profile = SketchRelationEntities {
        sketch,
        sketch_entities,
    };
    let cell = |point| quantize(point, EPS_RELATION_LOCI_MARKER_CENTER_DIMENSIONED_ENTITY_E8);
    let marked = profile
        .entities()
        .filter(|entity| entity.native_ref.as_deref() == Some(marker_id));
    let center = cell(sole(
        marked.filter_map(|entity| measure::position(entity, None)),
    )?);
    let dimensioned = sole(profile.entities().filter(|entity| {
        circular(entity).is_some_and(|(at, radius)| {
            cell(at) == center && same_dimension_length(radius, expected)
        })
    }))?;
    Some(dimensioned.id().clone())
}

fn unique_dimensioned_circle_entity(
    sketch: &SketchId,
    sketch_entities: &[SketchEntity],
    parameter: &Parameter,
) -> Option<SketchEntityId> {
    let expected = parameter.radius()?;
    let profile = SketchRelationEntities {
        sketch,
        sketch_entities,
    };
    let dimensioned = sole(profile.entities().filter(|entity| {
        circular(entity).is_some_and(|(_, radius)| same_dimension_length(radius, expected))
    }))?;
    Some(dimensioned.id().clone())
}

pub(super) fn same_dimension_length(left: f64, right: f64) -> bool {
    (left - right).abs()
        <= EPS_RELATION_LOCI_SAME_DIMENSION_LENGTH_E9 * left.abs().max(right.abs()).max(1.0)
}

pub(super) fn profile_axis_for_relation(
    relation: &FeatureInputRelationInstance,
    transforms: Option<&[MarkerTransform]>,
) -> Option<ProfileAxis> {
    let (native_axis, default_axis) = match relation.family {
        FeatureInputRelationFamily::PointPointHorizontalDistance => (0, ProfileAxis::U),
        FeatureInputRelationFamily::PointPointVerticalDistance => (1, ProfileAxis::V),
        _ => return None,
    };
    let Some(transforms) = transforms else {
        return Some(default_axis);
    };
    if transforms.is_empty() {
        return Some(default_axis);
    }
    let mut first = None;
    let mut disagreement = false;
    for transform in transforms {
        let axis = transform.profile_axis_for_native(native_axis)?;
        if let Some(first) = first {
            if axis != first {
                disagreement = true;
            }
        } else {
            first = Some(axis);
        }
    }
    first.filter(|_| !disagreement)
}

fn qualified_point_loci<'a>(
    marker_id: &str,
    loci_by_marker: &'a HashMap<String, Vec<SketchLocus>>,
) -> Option<&'a [SketchLocus]> {
    loci_by_marker
        .get(&format!("{marker_id}:qualified-point"))
        .map(Vec::as_slice)
}

pub(super) fn marker_point_locus(
    marker_id: &str,
    markers_by_id: &HashMap<&str, &SketchInputEntity>,
    loci_by_marker: &HashMap<String, Vec<SketchLocus>>,
) -> Option<SketchLocus> {
    if let Some(loci) = qualified_point_loci(marker_id, loci_by_marker) {
        if let Some(locus) = unique_locus(loci) {
            return Some(locus);
        }
    }
    resolved_marker_locus(marker_id, markers_by_id, loci_by_marker)
}

fn qualified_or_linked_point_locus(
    marker_id: &str,
    markers_by_id: &HashMap<&str, &SketchInputEntity>,
    loci_by_marker: &HashMap<String, Vec<SketchLocus>>,
    sketch_entities: &[SketchEntity],
) -> Option<SketchLocus> {
    let marker = markers_by_id.get(marker_id)?;
    if matches!(
        marker.kind(),
        SketchInputKind::LineOrCircle | SketchInputKind::Arc
    ) {
        let mut selected = None;
        let mut ambiguous = false;
        for link in marker.links() {
            if link.entity_ref == marker_id {
                continue;
            }
            if matches!(
                markers_by_id
                    .get(link.entity_ref.as_str())
                    .map(|marker| marker.kind()),
                Some(SketchInputKind::Relation(_))
            ) {
                continue;
            }
            let Some(locus) =
                resolved_marker_locus(&link.entity_ref, markers_by_id, loci_by_marker)
            else {
                continue;
            };
            let Some(entity) = find_profile_entity(sketch_entities, locus.entity()) else {
                continue;
            };
            if !matches!(
                entity.geometry.definition(),
                SketchGeometryDefinition::Point { .. }
            ) {
                continue;
            }
            if selected.as_ref().is_some_and(|selected| selected != &locus) {
                ambiguous = true;
            }
            selected = Some(locus);
        }
        if selected.is_some() && !ambiguous {
            return selected;
        }
    }
    if let Some(loci) = qualified_point_loci(marker_id, loci_by_marker) {
        return unique_locus(loci);
    }
    let locus = marker_point_locus(marker_id, markers_by_id, loci_by_marker)?;
    let entity = find_profile_entity(sketch_entities, locus.entity())?;
    matches!(
        entity.geometry.definition(),
        SketchGeometryDefinition::Point { .. }
    )
    .then_some(locus)
}

#[cfg(test)]
pub(super) fn qualified_point_marker_key(marker_id: &str) -> String {
    format!("{marker_id}:qualified-point")
}

fn resolved_marker_locus(
    marker_id: &str,
    markers_by_id: &HashMap<&str, &SketchInputEntity>,
    loci_by_marker: &HashMap<String, Vec<SketchLocus>>,
) -> Option<SketchLocus> {
    let locus = linked_locus(marker_id, markers_by_id, loci_by_marker)?;
    Some(locus.clone())
}

/// The loci that the links of a marker lead to.
#[derive(Clone, Copy)]
enum LinkedLoci<'loci> {
    None,
    One(&'loci SketchLocus),
    Differ,
}

impl LinkedLoci<'_> {
    fn admit(&mut self, other: Self) {
        *self = match (*self, other) {
            (Self::None, loci) | (loci, Self::None) => loci,
            (Self::One(first), Self::One(second)) if first == second => Self::One(first),
            _ => Self::Differ,
        };
    }
}

/// A marker on the path of [`linked_locus`].
struct LinkedMarker<'a, 'loci> {
    marker_id: &'a str,
    links: std::vec::IntoIter<&'a str>,
    /// The order in which the walk entered the marker.
    place: usize,
    /// The lowest place of the markers that it is known to reach.
    lowest: usize,
    loci: LinkedLoci<'loci>,
}

/// The locus of `marker_id`: its own when it has one, else the only locus that
/// its links lead to. Markers that lead to each other share the loci that the
/// links out of their cycle lead to. A marker whose links lead to two loci has
/// none, and adds none to the markers that link to it.
fn linked_locus<'a, 'loci>(
    marker_id: &'a str,
    markers_by_id: &HashMap<&str, &'a SketchInputEntity>,
    loci_by_marker: &'loci HashMap<String, Vec<SketchLocus>>,
) -> Option<&'loci SketchLocus> {
    let own = |marker_id: &str| match loci_by_marker.get(marker_id).map(Vec::as_slice) {
        Some([locus]) => Some(locus),
        _ => None,
    };
    let enter = |marker_id: &'a str, place: usize| {
        let links = markers_by_id
            .get(marker_id)
            .into_iter()
            .flat_map(|marker| marker.links())
            .map(|link| link.entity_ref.as_str())
            .filter(|linked| {
                !matches!(
                    markers_by_id.get(linked).map(|marker| marker.kind()),
                    Some(SketchInputKind::Relation(_))
                )
            })
            .collect::<Vec<_>>();
        LinkedMarker {
            marker_id,
            links: links.into_iter(),
            place,
            lowest: place,
            loci: LinkedLoci::None,
        }
    };
    if let Some(locus) = own(marker_id) {
        return Some(locus);
    }
    let mut places = HashMap::from([(marker_id, 0)]);
    let mut settled = HashMap::new();
    // The markers entered and not settled, in the order of their places.
    let mut unsettled = vec![marker_id];
    let mut path = vec![enter(marker_id, 0)];
    while let Some(marker) = path.last_mut() {
        if let Some(linked) = marker.links.next() {
            let known = own(linked)
                .map(LinkedLoci::One)
                .or_else(|| settled.get(linked).copied());
            if let Some(loci) = known {
                marker.loci.admit(loci);
            } else if let Some(&place) = places.get(linked) {
                marker.lowest = marker.lowest.min(place);
            } else {
                let place = places.len();
                places.insert(linked, place);
                unsettled.push(linked);
                path.push(enter(linked, place));
            }
            continue;
        }
        let Some(done) = path.pop() else {
            break;
        };
        let mut loci = done.loci;
        if done.lowest == done.place {
            // The markers entered since then lead to each other.
            if matches!(loci, LinkedLoci::Differ) {
                loci = LinkedLoci::None;
            }
            while let Some(member) = unsettled.pop() {
                settled.insert(member, loci);
                if member == done.marker_id {
                    break;
                }
            }
        }
        match path.last_mut() {
            Some(parent) => {
                parent.lowest = parent.lowest.min(done.lowest);
                parent.loci.admit(loci);
            }
            None => {
                return match loci {
                    LinkedLoci::One(locus) => Some(locus),
                    LinkedLoci::None | LinkedLoci::Differ => None,
                }
            }
        }
    }
    None
}

fn unique_locus(loci: &[SketchLocus]) -> Option<SketchLocus> {
    let [locus] = loci else {
        return None;
    };
    Some(locus.clone())
}

fn single_marker_entity(
    ctx: &DecodeContext<'_>,
    marker_id: &str,
    markers_by_id: &HashMap<&str, &SketchInputEntity>,
    loci_by_marker: &HashMap<String, Vec<SketchLocus>>,
) -> Result<Option<SketchEntityId>, CodecError> {
    let entities = marker_entities(
        ctx,
        marker_id,
        markers_by_id,
        loci_by_marker,
        MarkerEntityFilter::All,
    )?;
    Ok(if entities.len() == 1 {
        entities.into_iter().next()
    } else {
        None
    })
}

fn single_marker_circular_entity(
    ctx: &DecodeContext<'_>,
    marker_id: &str,
    markers_by_id: &HashMap<&str, &SketchInputEntity>,
    loci_by_marker: &HashMap<String, Vec<SketchLocus>>,
    sketch_entities: &[SketchEntity],
) -> Result<Option<SketchEntityId>, CodecError> {
    let mut identities = marker_entities(
        ctx,
        marker_id,
        markers_by_id,
        loci_by_marker,
        MarkerEntityFilter::All,
    )?;
    let mut count = 0;
    for index in 0..identities.len() {
        let Some(entity) = find_profile_entity(sketch_entities, &identities[index]) else {
            continue;
        };
        if !matches!(
            entity.geometry.definition(),
            SketchGeometryDefinition::Circle { .. } | SketchGeometryDefinition::Arc { .. }
        ) {
            continue;
        }
        identities.swap(count, index);
        count += 1;
    }
    identities.truncate(count);
    sort_marker_entity_ids(&mut identities);
    Ok(if identities.len() == 1 {
        identities.into_iter().next()
    } else {
        None
    })
}

pub(super) fn single_marker_line_entity(
    ctx: &DecodeContext<'_>,
    marker_id: &str,
    markers_by_id: &HashMap<&str, &SketchInputEntity>,
    loci_by_marker: &HashMap<String, Vec<SketchLocus>>,
    sketch_entities: &[SketchEntity],
) -> Result<Option<SketchEntityId>, CodecError> {
    let mut entities = marker_entities(
        ctx,
        marker_id,
        markers_by_id,
        loci_by_marker,
        MarkerEntityFilter::Lines(sketch_entities),
    )?;
    entities.sort_unstable_by(Ord::cmp);
    entities.dedup();
    if entities.len() == 1 {
        return Ok(entities.into_iter().next());
    }
    let Some(marker) = markers_by_id.get(marker_id) else {
        return Ok(None);
    };
    let fallback = || {
        Ok(unique_line_containing_marker_point(
            marker_id,
            markers_by_id,
            loci_by_marker,
            sketch_entities,
        ))
    };
    let mut links = [None, None];
    let mut other = false;
    for link in marker.links() {
        if link.entity_ref == marker_id
            || (matches!(marker.kind(), SketchInputKind::Relation(_))
                && relation_link_identifies_owner(marker, link))
        {
            continue;
        }
        if links[0].is_none() {
            links[0] = Some(link);
        } else if links[1].is_none() {
            links[1] = Some(link);
        } else {
            other = true;
        }
    }
    let [Some(first_link), Some(second_link)] = links else {
        return fallback();
    };
    if other {
        return fallback();
    }
    let Some(first_locus) =
        marker_point_locus(&first_link.entity_ref, markers_by_id, loci_by_marker)
    else {
        return fallback();
    };
    let Some(second_locus) =
        marker_point_locus(&second_link.entity_ref, markers_by_id, loci_by_marker)
    else {
        return fallback();
    };
    let Some(first_entity) = find_profile_entity(sketch_entities, first_locus.entity()) else {
        return fallback();
    };
    let sketch = &first_entity.sketch;
    let Some(second_entity) = find_profile_entity(sketch_entities, second_locus.entity()) else {
        return fallback();
    };
    if second_entity.sketch != *sketch {
        return fallback();
    }
    let Some(first) = profile_locus_point(&first_locus, sketch_entities) else {
        return Ok(None);
    };
    let Some(second) = profile_locus_point(&second_locus, sketch_entities) else {
        return Ok(None);
    };
    if same_dimension_length(first.u, second.u) && same_dimension_length(first.v, second.v) {
        return fallback();
    }
    match unique_profile_line_through_points(sketch, sketch_entities, &[first, second]) {
        Some(identity) => Ok(Some(identity)),
        None => fallback(),
    }
}

fn unique_line_containing_marker_point(
    marker_id: &str,
    markers_by_id: &HashMap<&str, &SketchInputEntity>,
    loci_by_marker: &HashMap<String, Vec<SketchLocus>>,
    sketch_entities: &[SketchEntity],
) -> Option<SketchEntityId> {
    let marker = markers_by_id.get(marker_id)?;
    if !matches!(
        marker.kind(),
        SketchInputKind::Point | SketchInputKind::ConstrainedPoint
    ) {
        return None;
    }
    let locus = marker_point_locus(marker_id, markers_by_id, loci_by_marker)?;
    let point = profile_locus_point(&locus, sketch_entities)?;
    let entity = find_profile_entity(sketch_entities, locus.entity())?;
    unique_profile_line_through_points(&entity.sketch, sketch_entities, &[point])
}

fn unique_profile_line_through_points(
    sketch: &SketchId,
    sketch_entities: &[SketchEntity],
    points: &[Point2],
) -> Option<SketchEntityId> {
    let mut selected: Option<&SketchEntityId> = None;
    for entity in sketch_entities {
        if entity.sketch != *sketch
            || !matches!(
                entity.geometry.definition(),
                SketchGeometryDefinition::Line { .. }
            )
        {
            continue;
        }
        if !points
            .iter()
            .all(|point| sketch_entity_contains_point(entity, *point))
        {
            continue;
        }
        if selected.is_some_and(|selected| selected != entity.id()) {
            return None;
        }
        selected = Some(entity.id());
    }
    selected.cloned()
}

fn sort_profile_loci(loci: &mut Vec<SketchLocus>) {
    // Equal sort keys identify equal locus values.
    loci.sort_unstable_by(|left, right| left.place().cmp(&right.place()));
    loci.dedup();
}

pub(super) fn profile_loci_by_marker(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    nodes: &[Node],
    sketches: &[crate::design_read::sketches::Sketch],
    sketch_entities: &[SketchEntity],
    lanes: &[FeatureInputLane],
) -> Result<HashMap<String, Vec<SketchLocus>>, CodecError> {
    const NATIVE_TO_IR: f64 = 1000.0;
    const QUANTUM: f64 = 1e-8;

    let qualified_point_markers = lanes
        .iter()
        .flat_map(|lane| &lane.relation_instances)
        .flat_map(|relation| &relation.operands)
        .filter(|operand| {
            matches!(
                operand.kind,
                FeatureInputOperandKind::D6
                    | FeatureInputOperandKind::Native(
                        NativeOperandTag::TAG_80CC
                            | NativeOperandTag::TAG_8152
                            | NativeOperandTag::TAG_81B2
                            | NativeOperandTag::TAG_837B
                            | NativeOperandTag::TAG_8AB6
                            | NativeOperandTag::TAG_8DCB
                            | NativeOperandTag::TAG_929D
                            | NativeOperandTag::TAG_BC7C
                            | NativeOperandTag::TAG_BD69
                    )
            )
        })
        .filter_map(|operand| operand.entity_ref.as_deref())
        .collect::<HashSet<_>>();
    let sketches_by_feature = nodes
        .iter()
        .filter_map(|node| Some((node.native_ref.as_str(), node.sketch()?)))
        .collect::<HashMap<_, _>>();
    let mut profile_loci = HashMap::<&SketchId, Vec<(Point2, SketchLocus)>>::new();
    let mut line_midpoints = HashMap::<&SketchId, Vec<(Point2, SketchLocus)>>::new();
    let entities_by_id = sketch_entities
        .iter()
        .map(|entity| (entity.id(), entity))
        .collect::<HashMap<_, _>>();
    let transforms =
        marker_transform_candidates_by_feature(nodes, sketches, sketch_entities, lanes);
    let markers_by_id = lanes
        .iter()
        .flat_map(|lane| &lane.sketch_entities)
        .map(|marker| (marker.id(), marker))
        .collect::<HashMap<_, _>>();
    let native_point_markers_with_nonpoint_carrier = sketch_entities
        .iter()
        .filter(|entity| {
            !matches!(
                *entity.geometry.definition(),
                SketchGeometryDefinition::Point { .. }
            )
        })
        .filter_map(|entity| entity.native_ref.as_deref())
        .collect::<HashSet<_>>();
    for entity in sketch_entities {
        let points = sketch_entity_locus_points(entity);
        let count = points.iter().flatten().count();
        if count != 0 {
            let loci = profile_loci.entry(&entity.sketch).or_default();
            for (point, role) in points.into_iter().flatten() {
                loci.push((point, SketchLocus::from((entity.id(), role))));
            }
        }
        if let SketchGeometryDefinition::Line { start, end } = entity.geometry.definition() {
            let midpoints = line_midpoints.entry(&entity.sketch).or_default();
            midpoints.push((
                Point2::new((start.u + end.u) * 0.5, (start.v + end.v) * 0.5),
                SketchLocus::Entity(entity.id().clone()),
            ));
        }
    }
    let mut result = HashMap::<String, Vec<SketchLocus>>::new();
    for entity in sketch_entities {
        let (marker, qualified_point) =
            if let Some(marker) = entity.native_ref.as_ref() {
                (
                    marker,
                    matches!(
                        *entity.geometry.definition(),
                        SketchGeometryDefinition::Point { .. }
                    ) && native_point_markers_with_nonpoint_carrier.contains(marker.as_str()),
                )
            } else {
                let Some(reference) = entity.geometry_ref.as_ref().filter(|reference| {
                    reference.starts_with("sldprt:feature-input:sketch-entity#")
                }) else {
                    continue;
                };
                (
                    reference,
                    matches!(
                        *entity.geometry.definition(),
                        SketchGeometryDefinition::Point { .. }
                    ),
                )
            };
        if !markers_by_id.contains_key(marker.as_str()) {
            continue;
        }
        let role = if entity.id().as_str().contains("sketch-entity#compact:")
            && matches!(
                *entity.geometry.definition(),
                SketchGeometryDefinition::Line { .. }
            ) {
            Some(CurvePoint::Start)
        } else if markers_by_id.get(marker.as_str()).is_some_and(|marker| {
            matches!(
                marker.kind(),
                SketchInputKind::Point | SketchInputKind::ConstrainedPoint
            )
        }) && matches!(
            *entity.geometry.definition(),
            SketchGeometryDefinition::Circle { .. }
                | SketchGeometryDefinition::Arc { .. }
                | SketchGeometryDefinition::Ellipse { .. }
        ) {
            Some(CurvePoint::Center)
        } else {
            None
        };
        let marker = if qualified_point {
            format!("{marker}:qualified-point")
        } else {
            marker.clone()
        };
        let loci = vec![SketchLocus::from((entity.id(), role))];
        result.insert(marker, loci);
    }
    let mut endpoint_marker_keys = HashSet::new();
    for entity in sketch_entities {
        let [start, end] = entity.endpoint_refs.as_slice() else {
            continue;
        };
        for (marker, point) in [(start, CurvePoint::Start), (end, CurvePoint::End)] {
            let place = (entity.id(), Some(point));
            if !markers_by_id.contains_key(marker.as_str()) {
                continue;
            }
            let qualified = qualified_point_markers.contains(marker.as_str());
            for qualified_key in [false, true] {
                if qualified_key && !qualified {
                    continue;
                }
                let key = if qualified_key {
                    format!("{marker}:qualified-point")
                } else {
                    marker.clone()
                };
                endpoint_marker_keys.insert(key.clone());
                let loci = result.entry(key).or_default();
                if !loci.iter().any(|locus| locus.place() == place) {
                    loci.push(SketchLocus::from(place));
                }
            }
        }
    }
    for marker in endpoint_marker_keys {
        if let Some(loci) = result.get_mut(&marker) {
            canonicalize_physical_loci(loci, &entities_by_id, QUANTUM);
        }
    }
    for lane in lanes {
        let mut markers_by_feature = HashMap::<&str, Vec<&SketchInputEntity>>::new();
        for marker in &lane.sketch_entities {
            let Some(feature) = marker.feature_ref.as_deref() else {
                continue;
            };
            if marker.coordinates_m.is_some() && sketches_by_feature.contains_key(feature) {
                let group = markers_by_feature.entry(feature).or_default();
                group.push(marker);
            }
        }
        for (feature, markers) in markers_by_feature {
            let Some(sketch) = sketches_by_feature.get(feature) else {
                continue;
            };
            let Some(loci) = profile_loci.get(sketch) else {
                continue;
            };
            let transforms = transforms
                .get(feature)
                .map(Vec::as_slice)
                .unwrap_or_default();
            let mut loci_by_point = HashMap::<GridPoint, Vec<SketchLocus>>::new();
            for (point, locus) in loci {
                let point = quantize(*point, QUANTUM);
                let bucket = loci_by_point.entry(point).or_default();
                bucket.push(locus.clone());
            }
            for marker in markers {
                let qualified_point = qualified_point_markers.contains(marker.id());
                let result_key = if qualified_point {
                    format!("{}:qualified-point", marker.id())
                } else {
                    marker.id().to_string()
                };
                if result.contains_key(&result_key) {
                    continue;
                }
                if qualified_point && sketch.as_str().contains("sketch#compact:") {
                    continue;
                }
                let Some([u, v]) = marker
                    .coordinates_m
                    .map(cadmpeg_ir::units::FiniteVector::get)
                else {
                    continue;
                };
                let primary_geometry_locus = usize::try_from(marker.offset())
                    .ok()
                    .is_some_and(|offset| marker_is_geometry_locus(&lane.native_payload, offset));
                let point = quantize(Point2::new(u * NATIVE_TO_IR, v * NATIVE_TO_IR), QUANTUM);
                let translated_points = transforms
                    .iter()
                    .filter_map(|transform| transform.apply(point))
                    .collect::<HashSet<_>>();
                let mut marker_loci = Vec::new();
                for translated in translated_points {
                    let mut translated_loci = Vec::new();
                    for locus in loci_by_point
                        .get(&GridPoint::from(translated))
                        .into_iter()
                        .flatten()
                    {
                        if !entities_by_id.get(locus.entity()).is_some_and(|entity| {
                            marker_accepts_locus(marker.kind(), &entity.geometry)
                        }) {
                            continue;
                        }
                        let curve = !qualified_point
                            && matches!(
                                marker.kind(),
                                SketchInputKind::LineOrCircle | SketchInputKind::Arc
                            );
                        translated_loci.push(if curve {
                            SketchLocus::Entity(locus.entity().clone())
                        } else {
                            locus.clone()
                        });
                    }
                    if translated_loci.is_empty() && marker.kind() == SketchInputKind::LineOrCircle
                    {
                        for (point, locus) in line_midpoints.get(sketch).into_iter().flatten() {
                            if quantize(*point, QUANTUM) == translated {
                                translated_loci.push(locus.clone());
                            }
                        }
                    }
                    if translated_loci.is_empty()
                        && primary_geometry_locus
                        && marker.kind() == SketchInputKind::LineOrCircle
                    {
                        for entity in sketch_entities {
                            if entity.sketch != **sketch {
                                continue;
                            }
                            let SketchGeometryDefinition::Line { start, end } =
                                entity.geometry.definition()
                            else {
                                continue;
                            };
                            if point_on_quantized_segment(
                                translated,
                                quantize(start.get(), QUANTUM),
                                quantize(end.get(), QUANTUM),
                            ) {
                                translated_loci.push(SketchLocus::Entity(entity.id().clone()));
                            }
                        }
                    }
                    sort_profile_loci(&mut translated_loci);
                    if qualified_point {
                        canonicalize_physical_loci(&mut translated_loci, &entities_by_id, QUANTUM);
                    }
                    if !translated_loci.is_empty() {
                        marker_loci.push(translated_loci);
                    }
                }
                let Some(first) = marker_loci.first() else {
                    continue;
                };
                if marker_loci.iter().all(|candidate| candidate == first) {
                    if let Some(loci) = marker_loci.into_iter().next() {
                        result.insert(result_key, loci);
                    }
                }
            }
        }
    }

    for marker in markers_by_id.values().copied() {
        if marker.kind() != SketchInputKind::LineOrCircle {
            continue;
        }
        if result.contains_key(marker.id()) {
            continue;
        }
        let endpoints = line_endpoint_markers(marker, &markers_by_id);
        let (Some(feature), [first, second]) =
            (marker.feature_ref.as_deref(), endpoints.as_slice())
        else {
            continue;
        };
        let (Some(sketch_id), Some(first), Some(second)) = (
            sketches_by_feature.get(feature),
            first.coordinates_m,
            second.coordinates_m,
        ) else {
            continue;
        };
        let first_native = quantize(
            Point2::new(first[0] * NATIVE_TO_IR, first[1] * NATIVE_TO_IR),
            QUANTUM,
        );
        let second_native = quantize(
            Point2::new(second[0] * NATIVE_TO_IR, second[1] * NATIVE_TO_IR),
            QUANTUM,
        );
        let candidates = transforms
            .get(feature)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let endpoint_pairs = candidates
            .iter()
            .filter_map(|transform| {
                Some((
                    transform.apply(first_native)?,
                    transform.apply(second_native)?,
                ))
            })
            .collect::<HashSet<_>>();
        if endpoint_pairs.is_empty() {
            continue;
        }
        let mut selected: Option<&SketchEntityId> = None;
        let mut complete = true;
        for (start, end) in endpoint_pairs {
            let mut candidate = None;
            for entity in sketch_entities {
                if entity.sketch != **sketch_id {
                    continue;
                }
                let SketchGeometryDefinition::Line {
                    start: candidate_start,
                    end: candidate_end,
                } = entity.geometry.definition()
                else {
                    continue;
                };
                let candidate_start = quantize(candidate_start.get(), QUANTUM);
                let candidate_end = quantize(candidate_end.get(), QUANTUM);
                if (candidate_start == start && candidate_end == end)
                    || (candidate_start == end && candidate_end == start)
                {
                    if candidate.is_some() {
                        complete = false;
                        break;
                    }
                    candidate = Some(entity.id());
                }
            }
            let Some(candidate) = candidate else {
                complete = false;
                break;
            };
            if !complete {
                break;
            }
            if let Some(previous) = selected {
                if previous != candidate {
                    complete = false;
                    break;
                }
            } else {
                selected = Some(candidate);
            }
        }
        if complete {
            if let Some(entity) = selected {
                let key = marker.id().to_string();
                let loci = vec![SketchLocus::Entity(entity.clone())];
                result.insert(key, loci);
            }
        }
    }
    let entities_by_id = sketch_entities
        .iter()
        .map(|entity| (entity.id(), entity))
        .collect::<HashMap<_, _>>();
    loop {
        let mut additions = Vec::new();
        let mut linked = HashMap::new();
        for marker in markers_by_id.values() {
            if marker.coordinates_m.is_some()
                || !matches!(
                    marker.kind(),
                    SketchInputKind::Point | SketchInputKind::ConstrainedPoint
                )
                || result.contains_key(marker.id())
            {
                continue;
            }
            let Some(locus) = unique_linked_endpoint_locus(
                ctx,
                marker,
                &markers_by_id,
                &result,
                &entities_by_id,
                QUANTUM,
                &mut linked,
            )?
            else {
                continue;
            };
            additions.push((marker.id().to_string(), vec![locus]));
        }
        if additions.is_empty() {
            break;
        }
        for (key, loci) in additions {
            result.insert(key, loci);
        }
    }
    Ok(result)
}

/// The unique endpoint locus a coordinate-less point marker shares with every
/// linked marker's entities. `linked` holds the entities each linked marker
/// resolves to under the same `loci_by_marker`.
pub(super) fn unique_linked_endpoint_locus(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    marker: &SketchInputEntity,
    markers_by_id: &HashMap<&str, &SketchInputEntity>,
    loci_by_marker: &HashMap<String, Vec<SketchLocus>>,
    entities_by_id: &HashMap<&SketchEntityId, &SketchEntity>,
    quantum: f64,
    linked: &mut HashMap<String, Vec<SketchEntityId>>,
) -> Result<Option<SketchLocus>, CodecError> {
    if marker.links().len() < 2 {
        return Ok(None);
    }
    let mut groups = Vec::<HashMap<GridPoint, Vec<Place<'_, SketchEntityId>>>>::new();
    let mut sketch: Option<&cadmpeg_ir::design::ids::SketchId> = None;
    for link in marker.links() {
        let entities = match linked.get(link.entity_ref.as_str()) {
            Some(entities) => entities.clone(),
            None => {
                let entities = marker_entities(
                    ctx,
                    &link.entity_ref,
                    markers_by_id,
                    loci_by_marker,
                    MarkerEntityFilter::All,
                )?;
                linked.insert(link.entity_ref.clone(), entities.clone());
                entities
            }
        };
        if entities.is_empty() {
            return Ok(None);
        }
        let mut endpoints = HashMap::<GridPoint, Vec<Place<'_, SketchEntityId>>>::new();
        for entity_id in entities {
            let Some(entity) = entities_by_id.get(&entity_id) else {
                return Ok(None);
            };
            if let Some(previous) = sketch {
                if previous != &entity.sketch {
                    return Ok(None);
                }
            } else {
                sketch = Some(&entity.sketch);
            }
            for (point, role) in sketch_entity_locus_points(entity).into_iter().flatten() {
                if role == Some(CurvePoint::Center) {
                    continue;
                }
                let point = quantize(point, quantum);
                let loci = endpoints.entry(point).or_default();
                loci.push((entity.id(), role));
            }
        }
        if endpoints.is_empty() {
            return Ok(None);
        }
        groups.push(endpoints);
    }
    let Some(first) = groups.first() else {
        return Ok(None);
    };
    let mut shared = first
        .keys()
        .filter(|point| groups[1..].iter().all(|group| group.contains_key(point)));
    let Some(point) = shared.next() else {
        return Ok(None);
    };
    if shared.next().is_some() {
        return Ok(None);
    }
    let selected = groups
        .iter()
        .filter_map(|group| group.get(point))
        .flatten()
        .min();
    Ok(selected.map(|place| SketchLocus::from(*place)))
}

fn point_on_quantized_segment(point: (i64, i64), start: GridPoint, end: GridPoint) -> bool {
    let (Some(start), Some(end)) = (start.cells(), end.cells()) else {
        return false;
    };
    let ab = (
        i128::from(end.0) - i128::from(start.0),
        i128::from(end.1) - i128::from(start.1),
    );
    let ap = (
        i128::from(point.0) - i128::from(start.0),
        i128::from(point.1) - i128::from(start.1),
    );
    let Some(cross) =
        ab.0.checked_mul(ap.1)
            .and_then(|left| left.checked_sub(ab.1.checked_mul(ap.0)?))
    else {
        return false;
    };
    let Some(projection) =
        ab.0.checked_mul(ap.0)
            .and_then(|left| left.checked_add(ab.1.checked_mul(ap.1)?))
    else {
        return false;
    };
    let Some(squared_length) =
        ab.0.checked_mul(ab.0)
            .and_then(|left| left.checked_add(ab.1.checked_mul(ab.1)?))
    else {
        return false;
    };
    squared_length != 0 && cross == 0 && (0..=squared_length).contains(&projection)
}

pub(super) fn marker_transform_candidates_by_feature<'a>(
    nodes: &'a [Node],
    sketches: &[crate::design_read::sketches::Sketch],
    sketch_entities: &[SketchEntity],
    lanes: &[FeatureInputLane],
) -> HashMap<&'a str, Vec<MarkerTransform>> {
    const NATIVE_TO_IR: f64 = 1000.0;
    const QUANTUM: f64 = RELATION_GEOMETRY_QUANTUM_MM;

    let mut entities_by_sketch =
        HashMap::<&SketchId, Vec<&SketchEntity>, FastBuildHasher>::default();
    let mut entities_by_native =
        HashMap::<(&SketchId, &str), Vec<&SketchEntity>, FastBuildHasher>::default();
    // A relation point drawn for a marker that only a list-read record
    // reaches is no evidence for the transform that places main's geometry.
    for entity in sketch_entities
        .iter()
        .filter(|entity| !super::relation_geometry::is_listed_relation_point(entity))
    {
        entities_by_sketch
            .entry(&entity.sketch)
            .or_default()
            .push(entity);
        if let Some(reference) = entity.native_ref.as_deref() {
            entities_by_native
                .entry((&entity.sketch, reference))
                .or_default()
                .push(entity);
        }
    }
    let mut sketches_by_feature = HashMap::<&str, &SketchId, FastBuildHasher>::default();
    for node in nodes {
        let Some(sketch) = node.sketch() else {
            continue;
        };
        let native_ref = node.native_ref.as_str();
        sketches_by_feature.insert(native_ref, sketch);
    }
    let mut result = HashMap::<&str, Vec<MarkerTransform>>::new();
    for lane in lanes {
        let mut markers_by_feature =
            HashMap::<&str, Vec<&SketchInputEntity>, FastBuildHasher>::default();
        for marker in &lane.sketch_entities {
            let Some(feature) = marker.feature_ref.as_deref() else {
                continue;
            };
            if marker.coordinates_m.is_some() && sketches_by_feature.contains_key(feature) {
                let markers = markers_by_feature.entry(feature).or_default();
                markers.push(marker);
            }
        }
        for (feature, markers) in markers_by_feature {
            let Some((canonical_feature, sketch)) = sketches_by_feature.get_key_value(feature)
            else {
                continue;
            };
            let Some(sketch_entities) = entities_by_sketch.get(*sketch) else {
                continue;
            };
            let mut directly_bound = HashMap::<
                GridPoint,
                HashSet<GridPoint, FastBuildHasher>,
                FastBuildHasher,
            >::default();
            for marker in &markers {
                let Some([u, v]) = marker
                    .coordinates_m
                    .map(cadmpeg_ir::units::FiniteVector::get)
                else {
                    continue;
                };
                let native = quantize(Point2::new(u * NATIVE_TO_IR, v * NATIVE_TO_IR), QUANTUM);
                for entity in entities_by_native
                    .get(&(*sketch, marker.id()))
                    .into_iter()
                    .flatten()
                {
                    let anchors = match *entity.geometry.definition() {
                        SketchGeometryDefinition::Point { position } => vec![position.get()],
                        _ => marker_geometry_anchors(marker.kind(), &entity.geometry),
                    };
                    for anchor in anchors {
                        insert_compatible_locus(
                            &mut directly_bound,
                            native,
                            quantize(anchor, QUANTUM),
                        );
                    }
                }
            }
            let compatible = |primary_only: bool| -> HashMap<
                GridPoint,
                HashSet<GridPoint, FastBuildHasher>,
                FastBuildHasher,
            > {
                let mut points = HashMap::<
                    GridPoint,
                    HashSet<GridPoint, FastBuildHasher>,
                    FastBuildHasher,
                >::default();
                // Precompute per-entity quantized loci/anchors once per sketch
                // instead of recomputing them for every marker.
                let primary_loci = primary_only.then(|| {
                    sketch_entities
                        .iter()
                        .map(|entity| {
                            let quantized = sketch_entity_locus_points(entity)
                                .into_iter()
                                .flatten()
                                .map(|(point, _)| quantize(point, QUANTUM))
                                .collect::<Vec<_>>();
                            (&entity.geometry, quantized)
                        })
                        .filter(|(_, quantized)| !quantized.is_empty())
                        .collect::<Vec<_>>()
                });
                let anchors_by_kind = (!primary_only).then(|| {
                    [
                        SketchInputKind::Point,
                        SketchInputKind::LineOrCircle,
                        SketchInputKind::Arc,
                        SketchInputKind::ConstrainedPoint,
                    ]
                    .map(|kind| {
                        let mut loci = Vec::new();
                        for entity in sketch_entities {
                            for point in marker_geometry_anchors(kind, &entity.geometry) {
                                loci.push(quantize(point, QUANTUM));
                            }
                        }
                        loci
                    })
                });
                for marker in &markers {
                    let kind_index = match marker.kind() {
                        SketchInputKind::Point => 0,
                        SketchInputKind::LineOrCircle => 1,
                        SketchInputKind::Arc => 2,
                        SketchInputKind::ConstrainedPoint => 3,
                        _ => continue,
                    };
                    let Some([u, v]) = marker
                        .coordinates_m
                        .map(cadmpeg_ir::units::FiniteVector::get)
                    else {
                        continue;
                    };
                    if primary_only
                        && index_from_u64(marker.offset()).is_none_or(|offset| {
                            !marker_is_geometry_locus(&lane.native_payload, offset)
                        })
                    {
                        continue;
                    }
                    let marker_point =
                        quantize(Point2::new(u * NATIVE_TO_IR, v * NATIVE_TO_IR), QUANTUM);
                    if let Some(primary_loci) = &primary_loci {
                        for (geometry, quantized) in primary_loci {
                            if marker_accepts_locus(marker.kind(), geometry) {
                                points
                                    .entry(marker_point)
                                    .or_default()
                                    .extend(quantized.iter().copied());
                            }
                        }
                    } else if let Some(loci) =
                        anchors_by_kind.as_ref().map(|buckets| &buckets[kind_index])
                    {
                        if !loci.is_empty() {
                            points
                                .entry(marker_point)
                                .or_default()
                                .extend(loci.iter().copied());
                        }
                    }
                }
                points
            };
            let direct = compatible_marker_transform_candidates(&directly_bound);
            let candidates = if direct.len() == 1 {
                direct
            } else {
                let primary_points = compatible(true);
                let primary = compatible_marker_transform_candidates(&primary_points);
                if primary.len() == 1 {
                    primary
                } else {
                    let fallback_points = compatible(false);
                    let fallback = compatible_marker_transform_candidates(&fallback_points);
                    if fallback.is_empty() {
                        primary
                    } else {
                        fallback
                    }
                }
            };
            let candidates =
                if let Some(sketch) = sketches.iter().find(|candidate| candidate.id == **sketch) {
                    marker_transforms_with_frame_fallback(candidates, sketch, QUANTUM)
                } else {
                    candidates
                };
            if !candidates.is_empty() {
                result.insert(*canonical_feature, candidates);
            }
        }
    }
    result
}

fn insert_compatible_locus(
    points: &mut HashMap<GridPoint, HashSet<GridPoint, FastBuildHasher>, FastBuildHasher>,
    marker: GridPoint,
    locus: GridPoint,
) {
    points.entry(marker).or_default().insert(locus);
}

fn marker_geometry_anchors(kind: SketchInputKind, geometry: &SketchGeometry) -> Vec<Point2> {
    match (kind, geometry.definition()) {
        (
            SketchInputKind::Point | SketchInputKind::ConstrainedPoint,
            SketchGeometryDefinition::Point { position },
        ) => vec![position.get()],
        (
            SketchInputKind::Point | SketchInputKind::ConstrainedPoint,
            SketchGeometryDefinition::Line { start, end },
        ) => vec![start.get(), end.get()],
        (
            SketchInputKind::Point | SketchInputKind::ConstrainedPoint,
            SketchGeometryDefinition::Circle { center, .. }
            | SketchGeometryDefinition::Arc { center, .. }
            | SketchGeometryDefinition::Ellipse { center, .. },
        ) => vec![center.get()],
        (SketchInputKind::LineOrCircle, SketchGeometryDefinition::Line { start, end }) => {
            vec![
                start.get(),
                end.get(),
                Point2::new((start.u + end.u) * 0.5, (start.v + end.v) * 0.5),
            ]
        }
        (
            SketchInputKind::LineOrCircle,
            SketchGeometryDefinition::Circle { center, .. }
            | SketchGeometryDefinition::Ellipse { center, .. },
        )
        | (SketchInputKind::Arc, SketchGeometryDefinition::Arc { center, .. }) => {
            vec![center.get()]
        }
        _ => Vec::new(),
    }
}

pub(super) fn marker_accepts_locus(kind: SketchInputKind, geometry: &SketchGeometry) -> bool {
    match kind {
        SketchInputKind::Arc => {
            matches!(geometry.definition(), SketchGeometryDefinition::Arc { .. })
        }
        SketchInputKind::LineOrCircle => matches!(
            geometry.definition(),
            SketchGeometryDefinition::Line { .. }
                | SketchGeometryDefinition::Circle { .. }
                | SketchGeometryDefinition::Ellipse { .. }
        ),
        SketchInputKind::Point
        | SketchInputKind::ConstrainedPoint
        | SketchInputKind::Relation(_)
        | SketchInputKind::Native(_)
        | SketchInputKind::NativeHandle(_) => true,
    }
}

#[cfg(test)]
mod relation_loci_tests;
