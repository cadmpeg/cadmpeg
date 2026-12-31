// SPDX-License-Identifier: Apache-2.0
//! The relations and the dimensions of a planar sketch (§6.1).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::construction::ScalarDimension;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::names::{CodecName, InstanceIndex};
use cadmpeg_ir::design::ops::shared::Spacing;
use cadmpeg_ir::design::ops::sketch::{
    AngleSector, DistanceAxis, Operand, Planar, RadialMeasure, SketchOffset, SketchPattern,
    SketchPatternAxis, SketchPatternDirection, SketchPatternInstance, SketchPatternLayout,
    SketchPolygon, SketchRelation,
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
    CircularStep, SketchAxis, SketchCircularPattern, SketchConstraintDefinition as Kind,
    SketchDistanceMeasurement, SketchNativeOperand, SketchOffsetPair,
    SketchPatternDirection as Direction, SketchPatternDistance, SketchRectangularPattern,
};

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
    fn distance(
        between: [Place<'_, SketchEntityId>; 2],
        along: DistanceAxis<Planar>,
    ) -> StatedRelation<'_, Planar> {
        StatedRelation::Distance {
            between,
            along,
            doubled: false,
            signed: false,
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
                signed: false,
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
            ("repeated_length", Stated::Other(entities(ids)))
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

/// Give the angle of `statement` the sector that `kind` states.
pub(super) fn state_sector(statement: &mut Statement<Planar>, kind: &Kind) {
    let Kind::Angle {
        sweep: Some(sweep), ..
    } = kind
    else {
        return;
    };
    if let Statement::Relations(SketchRelation::Angle { sector, .. }, _) = statement {
        *sector = Some(AngleSector::Directed {
            second_reversed: sweep.second_reversed,
            clockwise: sweep.clockwise,
        });
    }
}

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

pub(super) type Bind<'b> = dyn Fn(&ParameterId, ValueKind, f64) -> Option<bool> + 'b;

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

type Dimensioned<'d> =
    dyn FnMut(Option<&ParameterId>, ValueKind, f64) -> Option<(ParameterId, bool)> + 'd;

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
    let runs = pattern.instances.len().checked_add(1)?;
    let full = scalar_close(total.abs(), Angle::FULL_TURN.get());
    if pattern.step == CircularStep::PerInstance && !full {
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
    let spacing = if pattern.step == CircularStep::PerInstance || !full {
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
        instances: pattern
            .instances
            .iter()
            .zip(1..)
            .map(|(instance, index)| SketchPatternInstance {
                entities: instance.entities.clone(),
                suppressed: instance.entities.is_empty().then_some(true),
                ..SketchPatternInstance::new(InstanceIndex(vec![index]))
            })
            .collect(),
        ..SketchPattern::new(SketchPatternLayout::Circular {
            center: points.entity(&pattern.center),
            spacing,
            sides: None,
        })
    })
}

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
                    entities: entities.clone(),
                    suppressed: entities.is_empty().then_some(true),
                    ..SketchPatternInstance::new(InstanceIndex(vec![i, j]))
                });
            }
        }
    }
    Some(SketchPattern {
        seeds: seeds?,
        instances,
        ..SketchPattern::new(SketchPatternLayout::Linear { directions })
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
            Angle::new(f64::rem_euclid(
                v.atan2(u) + against,
                Angle::FULL_TURN.get(),
            ))?,
        ))),
        ..SketchPatternAxis::new(spacing)
    })
}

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
        edges,
        ..SketchPolygon::new(members[center].clone())
    }))
}

fn offset(
    pairs: &[SketchOffsetPair],
    distance: Dimension<Length>,
    negated: bool,
) -> Option<Statement<Planar>> {
    let reversed = pairs.first()?.source_reversed;
    let opposite = distance.clone().opposite(Length::negated);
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
        (!pairs.is_empty()).then_some(SketchRelation::Offset(SketchOffset {
            pairs,
            ..SketchOffset::new(distance)
        }))
    };
    Some(Statement::Relations(
        directed(reversed, distance)?,
        directed(!reversed, opposite)
            .map(|relation| ("/opposite-offset".to_owned(), relation))
            .into_iter()
            .collect(),
    ))
}

pub(super) fn stored(kind: &Kind, points: &Points<'_>, at: &Anchor) -> Vec<Operand<Planar>> {
    match kind {
        Kind::Native { operands, .. } => {
            let operands = operands.iter().map(StoredOperand::from);
            StoredOperand::operands(&cadmpeg_ir::codec_id!("f3d"), at, operands, |operand| {
                points.record(operand.record?)
            })
        }
        _ => Vec::new(),
    }
}

pub(super) fn qualified(name: &str) -> NonBlankString {
    cadmpeg_core::nonblank_literal!("f3d:").with_suffix(name.strip_prefix("f3d:").unwrap_or(name))
}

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
            insert(&mut options, name, Some(NativeOption::text(value)));
        }
        stored_options(*native_state, operands, &mut options);
    }
    options
}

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
