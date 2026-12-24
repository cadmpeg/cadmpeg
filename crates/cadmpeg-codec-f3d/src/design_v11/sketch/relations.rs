// SPDX-License-Identifier: Apache-2.0
//! The relations and the dimensions of a planar sketch (§6.1).

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::construction::ScalarDimension;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::names::{CodecName, InstanceIndex};
use cadmpeg_ir::design::ops::shared::Spacing;
use cadmpeg_ir::design::ops::sketch::{
    DistanceAxis, Operand, Planar, RadialMeasure, SketchOffset, SketchPattern, SketchPatternAxis,
    SketchPatternDirection, SketchPatternInstance, SketchPatternLayout, SketchPolygon,
    SketchRelation, SketchSpace,
};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::selection::{Anchor, PrincipalEntity};
use cadmpeg_ir::design::stated_relation::{
    Place, SketchLocus, SketchPlaces, StatedRelation, Statement, StoredOperand,
};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::scalar::{Angle, Length};

use super::points::Points;
use crate::design::constraints::scalar_close;
use crate::design::sketches::{
    SketchAxis, SketchCircularPattern, SketchConstraintDefinition as Kind,
    SketchDistanceMeasurement, SketchNativeOperand, SketchOffsetPair,
    SketchPatternDirection as Direction, SketchPatternDistance, SketchRectangularPattern,
};

/// The decoded name of `kind`, and what it states.
pub(super) fn stated(kind: &Kind) -> (&str, StatedRelation<'_, Planar>) {
    use StatedRelation as Stated;
    fn entities(ids: &[SketchEntityId]) -> Vec<Place<'_, SketchEntityId>> {
        ids.iter().map(|id| (id, None)).collect()
    }
    fn pair<'a>(
        first: &'a SketchEntityId,
        second: &'a SketchEntityId,
    ) -> [Place<'a, SketchEntityId>; 2] {
        [(first, None), (second, None)]
    }
    fn distance<'a>(
        between: [Place<'a, SketchEntityId>; 2],
        along: DistanceAxis<Planar>,
    ) -> StatedRelation<'a, Planar> {
        StatedRelation::Distance {
            between,
            along,
            doubled: false,
        }
    }
    fn radial<'a>(
        of: impl IntoIterator<Item = &'a SketchEntityId>,
        measure: RadialMeasure,
    ) -> StatedRelation<'a, Planar> {
        StatedRelation::Radial {
            of: of.into_iter().collect(),
            measure,
        }
    }
    match kind {
        Kind::Coincident { entities: ids } => ("coincident", Stated::Coincident(entities(ids))),
        Kind::CoincidentLoci { loci } => (
            "coincident_loci",
            Stated::Coincident(loci.iter().map(SketchLocus::place).collect()),
        ),
        Kind::Midpoint { point, entity: of } => (
            "midpoint",
            Stated::Midpoint {
                point: point.place(),
                of,
            },
        ),
        Kind::Concentric { first, second } => {
            ("concentric", Stated::Concentric(pair(first, second)))
        }
        Kind::Coradial { first, second } => ("coradial", Stated::Coradial(pair(first, second))),
        Kind::Collinear { first, second } => ("collinear", Stated::Collinear(pair(first, second))),
        Kind::Symmetric {
            first,
            second,
            axis,
        } => (
            "symmetric",
            Stated::Symmetric {
                members: [first.place(), second.place()],
                about: (axis, None),
            },
        ),
        Kind::Horizontal { entity } => ("horizontal", Stated::Horizontal((entity, None), None)),
        Kind::Vertical { entity } => ("vertical", Stated::Vertical((entity, None), None)),
        Kind::Fixed { entity } => ("fixed", Stated::Fixed((entity, None))),
        Kind::SameCoordinate {
            first,
            second,
            axis,
        } => match axis {
            SketchAxis::Horizontal => (
                "horizontal",
                Stated::Horizontal(first.place(), Some(second.place())),
            ),
            SketchAxis::Vertical => (
                "vertical",
                Stated::Vertical(first.place(), Some(second.place())),
            ),
        },
        Kind::Parallel { first, second } => ("parallel", Stated::Parallel(pair(first, second))),
        Kind::Perpendicular { first, second } => {
            ("perpendicular", Stated::Perpendicular(pair(first, second)))
        }
        Kind::Tangent { first, second } => ("tangent", Stated::Tangent(pair(first, second))),
        Kind::Curvature { first, second } => ("curvature", Stated::Curvature(pair(first, second))),
        Kind::Equal { first, second } => ("equal", Stated::Equal(pair(first, second))),
        Kind::Polygon { entities: ids } => ("polygon", Stated::Other(entities(ids))),
        Kind::SplineGroup { entities: ids } => ("spline_group", Stated::Other(entities(ids))),
        Kind::RectangularPattern { pattern } => (
            "rectangular_pattern",
            Stated::Other(
                pattern
                    .rows
                    .iter()
                    .flatten()
                    .flat_map(|instance| entities(instance))
                    .collect(),
            ),
        ),
        Kind::CircularPattern { pattern } => (
            "circular_pattern",
            Stated::Other(
                std::iter::once((&pattern.center, None))
                    .chain(entities(&pattern.seed))
                    .chain(
                        pattern
                            .instances
                            .iter()
                            .flat_map(|instance| entities(&instance.entities)),
                    )
                    .collect(),
            ),
        ),
        Kind::TextFrame { text, frame } => (
            "text_frame",
            Stated::Other(
                std::iter::once((text, None))
                    .chain(entities(frame))
                    .collect(),
            ),
        ),
        Kind::TextPath { text, path, .. } => {
            ("text_path", Stated::Other(pair(text, path).to_vec()))
        }
        Kind::Offset { pairs, .. } => (
            "offset",
            Stated::Other(
                pairs
                    .iter()
                    .flat_map(|offset| pair(&offset.source, &offset.result))
                    .collect(),
            ),
        ),
        Kind::Distance { entities: ids, .. } => (
            "distance",
            match ids.as_slice() {
                [first, second] => distance(pair(first, second), DistanceAxis::Aligned),
                ids => Stated::Other(entities(ids)),
            },
        ),
        Kind::LinearDiameter {
            entities: [first, second],
            ..
        } => (
            "linear_diameter",
            Stated::Distance {
                between: pair(first, second),
                along: DistanceAxis::Aligned,
                doubled: true,
            },
        ),
        Kind::DistanceLoci { first, second, .. } => (
            "distance_loci",
            distance([first.place(), second.place()], DistanceAxis::Aligned),
        ),
        Kind::HorizontalDistance { first, second, .. } => (
            "horizontal_distance",
            distance([first.place(), second.place()], DistanceAxis::Horizontal),
        ),
        Kind::VerticalDistance { first, second, .. } => (
            "vertical_distance",
            distance([first.place(), second.place()], DistanceAxis::Vertical),
        ),
        Kind::RepeatedDistance { measurements, .. } => (
            "repeated_distance",
            Stated::Other(
                measurements
                    .iter()
                    .flat_map(SketchDistanceMeasurement::loci)
                    .map(SketchLocus::place)
                    .collect(),
            ),
        ),
        Kind::RepeatedLength { entities: ids, .. } => {
            ("repeated_length", Stated::Length(ids.iter().collect()))
        }
        Kind::ParallelLineSetDistance { first, second, .. } => (
            "parallel_line_set_distance",
            Stated::Other(first.iter().chain(second).map(|id| (id, None)).collect()),
        ),
        Kind::Angle { first, second, .. } => ("angle", Stated::Angle(pair(first, second))),
        Kind::AngleToAxis { entity, axis, .. } => (
            "angle_to_axis",
            Stated::AngleToAxis(
                (entity, None),
                match axis {
                    SketchAxis::Horizontal => PrincipalEntity::XAxis,
                    SketchAxis::Vertical => PrincipalEntity::YAxis,
                },
            ),
        ),
        Kind::Radius { entity, .. } => ("radius", radial([entity], RadialMeasure::Radius)),
        Kind::RepeatedRadius { entities: ids, .. } => {
            ("repeated_radius", radial(ids, RadialMeasure::Radius))
        }
        Kind::Diameter { entity, .. } => ("diameter", radial([entity], RadialMeasure::Diameter)),
        Kind::MajorRadius { entity, .. } => {
            ("major_radius", radial([entity], RadialMeasure::MajorRadius))
        }
        Kind::MinorRadius { entity, .. } => {
            ("minor_radius", radial([entity], RadialMeasure::MinorRadius))
        }
        Kind::RepeatedDiameter { entities: ids, .. } => {
            ("repeated_diameter", radial(ids, RadialMeasure::Diameter))
        }
        Kind::Native {
            native_kind,
            entities: ids,
            ..
        } => (native_kind.as_str(), Stated::Other(entities(ids))),
    }
}

/// The parameter of the dimension `kind`.
pub(super) fn parameter(kind: &Kind) -> Option<&ParameterId> {
    match kind {
        Kind::Distance { parameter, .. }
        | Kind::LinearDiameter { parameter, .. }
        | Kind::DistanceLoci { parameter, .. }
        | Kind::HorizontalDistance { parameter, .. }
        | Kind::VerticalDistance { parameter, .. }
        | Kind::RepeatedDistance { parameter, .. }
        | Kind::RepeatedLength { parameter, .. }
        | Kind::ParallelLineSetDistance { parameter, .. }
        | Kind::Angle { parameter, .. }
        | Kind::AngleToAxis { parameter, .. }
        | Kind::Radius { parameter, .. }
        | Kind::RepeatedRadius { parameter, .. }
        | Kind::Diameter { parameter, .. }
        | Kind::MajorRadius { parameter, .. }
        | Kind::MinorRadius { parameter, .. }
        | Kind::RepeatedDiameter { parameter, .. } => Some(parameter),
        Kind::Offset { parameter, .. } => parameter.as_ref().map(|parameter| &parameter.id),
        Kind::Native { parameter, .. } => parameter.as_ref(),
        Kind::Coincident { .. }
        | Kind::CoincidentLoci { .. }
        | Kind::Midpoint { .. }
        | Kind::Concentric { .. }
        | Kind::Coradial { .. }
        | Kind::Collinear { .. }
        | Kind::Symmetric { .. }
        | Kind::Horizontal { .. }
        | Kind::Vertical { .. }
        | Kind::Fixed { .. }
        | Kind::SameCoordinate { .. }
        | Kind::Parallel { .. }
        | Kind::Perpendicular { .. }
        | Kind::Tangent { .. }
        | Kind::Curvature { .. }
        | Kind::Equal { .. }
        | Kind::Polygon { .. }
        | Kind::SplineGroup { .. }
        | Kind::RectangularPattern { .. }
        | Kind::CircularPattern { .. }
        | Kind::TextFrame { .. }
        | Kind::TextPath { .. } => None,
    }
}

/// The polygon or the offset with `value` that states `kind`.
pub(super) fn compound(
    kind: &Kind,
    value: Option<&ScalarDimension>,
    points: &Points<'_>,
) -> Option<Statement<Planar>> {
    match (kind, value) {
        (Kind::Polygon { entities }, _) => {
            Some(Statement::Relations(polygon(entities, points)?, Vec::new()))
        }
        (
            Kind::Offset {
                pairs,
                distance,
                parameter: None,
            },
            _,
        ) => offset(pairs, Dimension::Literal(*distance), false),
        (
            Kind::Offset {
                pairs,
                parameter: Some(parameter),
                ..
            },
            Some(ScalarDimension::Length(value)),
        ) => offset(pairs, value.clone(), parameter.negated),
        _ => None,
    }
}

/// How the design binds the parameter of a pattern that has `value`: the
/// parameter where its record stores `value`, negated where its record
/// stores the opposite value, and none where the scope has no design
/// parameter of its id and kind.
pub(super) type Bind<'b> = dyn Fn(&ParameterId, ValueKind, f64) -> Option<bool> + 'b;

/// The pattern that states `kind`, and whether it binds no design parameter
/// for a parameter that the source names; a pattern states the value it
/// evaluates where it binds none.
pub(super) fn pattern(
    kind: &Kind,
    points: &Points<'_>,
    bind: &Bind<'_>,
) -> Option<(SketchRelation<Planar>, bool)> {
    let mut unbound = false;
    let mut dimension = |parameter: Option<&ParameterId>, kind: ValueKind, value: f64| {
        let parameter = parameter?;
        let negated = bind(parameter, kind, value);
        unbound |= negated.is_none();
        Some((parameter.clone(), negated?))
    };
    let pattern = match kind {
        Kind::CircularPattern { pattern } => circular(pattern, points, &mut dimension)?,
        Kind::RectangularPattern { pattern } => rectangular(pattern, &mut dimension)?,
        _ => return None,
    };
    Some((SketchRelation::Pattern(Box::new(pattern)), unbound))
}

/// The bound parameter of a value, and whether it is negated.
type Dimensioned<'d> =
    dyn FnMut(Option<&ParameterId>, ValueKind, f64) -> Option<(ParameterId, bool)> + 'd;

/// `value` as a dimension of `T`: its bound parameter, else the value.
fn quantity<T>(
    dimension: &mut Dimensioned<'_>,
    parameter: Option<&ParameterId>,
    kind: ValueKind,
    value: f64,
    of: impl Fn(f64) -> Option<T>,
) -> Option<Dimension<T>> {
    Some(match dimension(parameter, kind, value) {
        Some((parameter, false)) => Dimension::Parameter(parameter),
        Some((parameter, true)) => Dimension::Negated(parameter),
        None => Dimension::Literal(of(value)?),
    })
}

/// The count of a run of `count` instances, the seed included.
fn count(
    dimension: &mut Dimensioned<'_>,
    parameter: Option<&ParameterId>,
    count: usize,
) -> Option<Dimension<u32>> {
    let count = u32::try_from(count).ok()?;
    quantity(
        dimension,
        parameter,
        ValueKind::Integer,
        f64::from(count),
        |_| Some(count),
    )
}

/// A circular pattern turns its seed about its center through its angle, from
/// the seed to the last instance, or over a full turn that its instances
/// divide equally, which the span states without the rounding of its angle. A
/// full turn whose last instance lies on the seed states the step between its
/// instances, because a span of a full turn is periodic.
fn circular(
    pattern: &SketchCircularPattern,
    points: &Points<'_>,
    dimension: &mut Dimensioned<'_>,
) -> Option<SketchPattern<Planar>> {
    let total = pattern.angle.get();
    let first = pattern.instances.first()?.angle.get();
    let runs = pattern.instances.len() + 1;
    let divides = |steps: usize| {
        u32::try_from(steps).is_ok_and(|steps| scalar_close(first * f64::from(steps), total))
    };
    let full = scalar_close(total.abs(), Angle::FULL_TURN.get());
    let spans = full && divides(runs);
    if !spans && !divides(runs - 1) {
        return None;
    }
    let count = count(dimension, pattern.count_parameter.as_ref(), runs)?;
    let mut angle = |value: f64| {
        quantity(
            dimension,
            pattern.angle_parameter.as_ref(),
            ValueKind::Quantity(Quantity::ANGLE),
            value,
            Angle::new,
        )
    };
    let spacing = if spans || !full {
        Spacing::Span {
            count: Some(count),
            span: Some(angle(if full {
                Angle::FULL_TURN.get().copysign(total)
            } else {
                total
            })?),
        }
    } else {
        Spacing::Pitch {
            count: Some(count),
            pitch: Some(angle(first)?),
        }
    };
    Some(SketchPattern {
        seeds: pattern.seed.clone(),
        layout: SketchPatternLayout::Circular {
            center: points.entity(&pattern.center),
            spacing,
            sides: None,
        },
        instances: pattern
            .instances
            .iter()
            .zip(1..)
            .map(|(instance, index)| SketchPatternInstance {
                index: InstanceIndex(vec![index]),
                entities: instance.entities.clone(),
                suppressed: None,
            })
            .collect(),
    })
}

/// A rectangular pattern translates its seed along two directions; the
/// instance at `rows[i][j]` is `i` steps along the first and `j` along the
/// second. A direction whose spacing is negative runs the other way.
fn rectangular(
    pattern: &SketchRectangularPattern,
    dimension: &mut Dimensioned<'_>,
) -> Option<SketchPattern<Planar>> {
    let runs = [pattern.rows.len(), pattern.rows.first()?.len()];
    let mut directions = Vec::new();
    for (direction, runs) in pattern.directions.iter().zip(runs) {
        directions.push(axis(direction, runs, dimension)?);
    }
    let mut instances = Vec::new();
    let mut seeds = None;
    for (row, i) in pattern.rows.iter().zip(0..) {
        for (entities, j) in row.iter().zip(0..) {
            if (i, j) == (0, 0) {
                seeds = Some(entities.clone());
            } else {
                instances.push(SketchPatternInstance {
                    index: InstanceIndex(vec![i, j]),
                    entities: entities.clone(),
                    suppressed: None,
                });
            }
        }
    }
    Some(SketchPattern {
        seeds: seeds?,
        layout: SketchPatternLayout::Linear { directions },
        instances,
    })
}

fn axis(
    direction: &Direction,
    runs: usize,
    dimension: &mut Dimensioned<'_>,
) -> Option<SketchPatternAxis<Planar>> {
    let [u, v] = direction.direction.get();
    let spacing = direction.spacing.get();
    let against = if spacing < 0.0 {
        Angle::HALF_TURN.get()
    } else {
        0.0
    };
    let count = count(dimension, direction.count_parameter.as_ref(), runs)?;
    let length = ValueKind::Quantity(Quantity::LENGTH);
    let spacing = match &direction.distance {
        Some(SketchPatternDistance::Span { parameter }) => Spacing::Span {
            count: Some(count),
            span: Some(quantity(
                dimension,
                Some(parameter),
                length,
                spacing.abs() * f64::from(u32::try_from(runs.checked_sub(1)?).ok()?),
                Length::new,
            )?),
        },
        distance => Spacing::Pitch {
            count: Some(count),
            pitch: Some(quantity(
                dimension,
                distance.as_ref().map(SketchPatternDistance::parameter),
                length,
                spacing.abs(),
                Length::new,
            )?),
        },
    };
    Some(SketchPatternAxis {
        direction: Some(SketchPatternDirection::Angle(Dimension::Literal(
            Angle::new((v.atan2(u) + against).rem_euclid(Angle::FULL_TURN.get()))?,
        ))),
        spacing,
        sides: None,
    })
}

/// The polygon on `members`: its center is the one member without which the
/// other members, in member order, close a ring in which the line that joins
/// each two consecutive vertices is one edge.
fn polygon(members: &[SketchEntityId], points: &Points<'_>) -> Option<SketchRelation<Planar>> {
    let ring = |center: usize| {
        let vertices = members
            .iter()
            .enumerate()
            .filter(|(index, _)| *index != center)
            .map(|(_, member)| member)
            .collect::<Vec<_>>();
        if vertices.len() < 3 {
            return None;
        }
        vertices
            .iter()
            .zip(vertices.iter().cycle().skip(1))
            .map(|(a, b)| points.joining(a, b))
            .collect::<Option<Vec<_>>>()
    };
    let mut rings = (0..members.len()).filter_map(|center| Some((center, ring(center)?)));
    let (Some((center, edges)), None) = (rings.next(), rings.next()) else {
        return None;
    };
    Some(SketchRelation::Polygon(SketchPolygon {
        center: members[center].clone(),
        edges,
        circle: None,
        inscribed: None,
    }))
}

/// The offset of `pairs` at `distance`, which is against the offset where
/// `negated`. The neutral distance is signed along the left normal of the
/// unreversed source, so the pairs of the other source direction are a
/// further offset at the opposite distance.
fn offset(
    pairs: &[SketchOffsetPair],
    distance: Dimension<Length>,
    negated: bool,
) -> Option<Statement<Planar>> {
    let reversed = pairs.first()?.source_reversed;
    let opposite = match distance.clone() {
        Dimension::Literal(length) => Dimension::Literal(length.negated()),
        Dimension::Parameter(parameter) => Dimension::Negated(parameter),
        Dimension::Negated(parameter) => Dimension::Parameter(parameter),
    };
    let (distance, opposite) = if reversed == negated {
        (distance, opposite)
    } else {
        (opposite, distance)
    };
    let directed = |source_reversed, distance| {
        let pairs = pairs
            .iter()
            .filter(|pair| pair.source_reversed == source_reversed)
            .map(|pair| [pair.source.clone(), pair.result.clone()])
            .collect::<Vec<_>>();
        (!pairs.is_empty()).then_some(SketchRelation::Offset(SketchOffset { pairs, distance }))
    };
    Some(Statement::Relations(
        directed(reversed, distance)?,
        directed(!reversed, opposite)
            .map(|relation| ("/opposite-offset".to_owned(), relation))
            .into_iter()
            .collect(),
    ))
}

/// The operands that the record of the native relation `kind` stores.
pub(super) fn stored(kind: &Kind, points: &Points<'_>, at: &Anchor) -> Vec<Operand<Planar>> {
    match kind {
        Kind::Native { operands, .. } => {
            native_operands(operands, at, |native| points.record(native))
        }
        _ => Vec::new(),
    }
}

/// `name` in the namespace of the codec.
pub(super) fn qualified(name: &str) -> NonBlankString {
    cadmpeg_core::nonblank_literal!("f3d:").with_suffix(name.strip_prefix("f3d:").unwrap_or(name))
}

/// `stored` as operands: the entity that `entity` gives for its record, else
/// a pick that names the record.
pub(super) fn native_operands<S: SketchSpace>(
    stored: &[SketchNativeOperand],
    at: &Anchor,
    entity: impl Fn(&str) -> Option<Operand<S>>,
) -> Vec<Operand<S>> {
    stored
        .iter()
        .map(|operand| {
            let record = operand.native_ref.as_deref();
            record.and_then(&entity).unwrap_or_else(|| {
                StoredOperand::from(operand).unresolved(cadmpeg_ir::codec_id!("f3d"), at)
            })
        })
        .collect()
}

/// What the record of `kind` stores beside the relation: the properties of a
/// native relation, its state, and what it stores of its operands.
pub(super) fn native_options(kind: &Kind) -> NativeOptions {
    let mut options = NativeOptions::new();
    if let Kind::Native {
        native_state,
        native_properties,
        operands,
        ..
    } = kind
    {
        for (name, value) in native_properties {
            insert(&mut options, name, Some(NativeOption::stored_text(value)));
        }
        stored_options(*native_state, operands, &mut options);
    }
    options
}

/// Insert into `options` the state of a native relation and what its record
/// stores of `operands` beside the records that they name.
pub(super) fn stored_options(
    state: Option<u64>,
    operands: &[SketchNativeOperand],
    options: &mut NativeOptions,
) {
    options.extend(StoredOperand::options(
        &cadmpeg_ir::codec_id!("f3d"),
        operands.iter().map(StoredOperand::from),
    ));
    insert(options, "native_state", state.map(NativeOption::unsigned));
}

fn insert(options: &mut NativeOptions, name: &str, value: Option<NativeOption>) {
    if let (Some(name), Some(value)) = (CodecName::new(&cadmpeg_ir::codec_id!("f3d"), name), value)
    {
        options.insert(name, value);
    }
}
