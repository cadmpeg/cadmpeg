// SPDX-License-Identifier: Apache-2.0
//! The relations and the dimensions of a planar sketch (§6.1).

use std::collections::HashSet;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::construction::ScalarDimension;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::names::InstanceIndex;
use cadmpeg_ir::design::names::{CodecName, NativeName, NativeNameValue};
use cadmpeg_ir::design::ops::shared::Spacing;
use cadmpeg_ir::design::ops::sketch::{
    AngleOperands, DistanceAxis, Operand, Planar, PlanarCurve, RadialMeasure, SketchOffset,
    SketchPattern, SketchPatternAxis, SketchPatternDirection, SketchPatternInstance,
    SketchPatternLayout, SketchPolygon, SketchRelation, SketchSpace,
};
use cadmpeg_ir::design::options::{BlankText, NativeOption, NativeOptions};
use cadmpeg_ir::design::selection::{Anchor, PickTarget, Picked, Selection};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length};

use super::points::{named, Named, Points};
use crate::design::constraints::scalar_close;
use crate::design::sketches::{
    SketchAxis, SketchCircularPattern, SketchConstraintDefinition as Kind,
    SketchDistanceMeasurement, SketchLocus, SketchNativeOperand, SketchOffsetPair,
    SketchPatternDirection as Direction, SketchPatternDistance, SketchRectangularPattern,
};
use crate::design_v11::selections;

/// The value of a dimension, of the quantity that it measures: the design
/// parameter that it binds, or the value that its parameter record stores.
pub(super) enum Value {
    Parameter(ParameterId),
    Stored(FiniteReal),
}

impl Value {
    fn dimension<T>(&self, of: impl FnOnce(f64) -> Option<T>) -> Option<Dimension<T>> {
        Some(match self {
            Self::Parameter(parameter) => Dimension::Parameter(parameter.clone()),
            Self::Stored(value) => Dimension::Literal(of(value.get())?),
        })
    }

    pub(super) fn length(&self) -> Option<Dimension<Length>> {
        self.dimension(Length::new)
    }

    fn angle(&self) -> Option<Dimension<Angle>> {
        self.dimension(Angle::new)
    }

    pub(super) fn scalar(&self, quantity: Quantity) -> Option<ScalarDimension> {
        match quantity {
            Quantity::ANGLE => self.angle().map(ScalarDimension::Angle),
            Quantity::REAL => self.dimension(FiniteReal::new).map(ScalarDimension::Ratio),
            _ => self.length().map(ScalarDimension::Length),
        }
    }
}

/// What a relation measures.
pub(super) enum Measure<'a> {
    Nothing,
    /// A quantity that the design reads no parameter of.
    Unread,
    /// The parameter of a dimension and its quantity.
    Parameter(&'a ParameterId, Quantity),
}

/// What `kind` measures. `native` gives the quantity of the parameter that a
/// native relation names.
pub(super) fn measure(
    kind: &Kind,
    native: impl FnOnce(&ParameterId) -> Option<Quantity>,
) -> Measure<'_> {
    match kind {
        Kind::Distance { parameter, .. }
        | Kind::LinearDiameter { parameter, .. }
        | Kind::DistanceLoci { parameter, .. }
        | Kind::HorizontalDistance { parameter, .. }
        | Kind::VerticalDistance { parameter, .. }
        | Kind::Radius { parameter, .. }
        | Kind::Diameter { parameter, .. }
        | Kind::MajorRadius { parameter, .. }
        | Kind::MinorRadius { parameter, .. } => Measure::Parameter(parameter, Quantity::LENGTH),
        Kind::RepeatedRadius { parameter, .. } | Kind::RepeatedDiameter { parameter, .. } => {
            Measure::Parameter(parameter, Quantity::LENGTH)
        }
        Kind::Angle { parameter, .. } => Measure::Parameter(parameter, Quantity::ANGLE),
        Kind::Offset {
            parameter: Some(parameter),
            ..
        } => Measure::Parameter(&parameter.id, Quantity::LENGTH),
        Kind::Native {
            parameter: Some(parameter),
            ..
        } => native(parameter).map_or(Measure::Unread, |quantity| {
            Measure::Parameter(parameter, quantity)
        }),
        Kind::Offset { .. }
        | Kind::RepeatedDistance { .. }
        | Kind::RepeatedLength { .. }
        | Kind::ParallelLineSetDistance { .. }
        | Kind::AngleToAxis { .. } => Measure::Unread,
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
        | Kind::TextPath { .. }
        | Kind::Native {
            parameter: None, ..
        } => Measure::Nothing,
    }
}

/// The decoded name of `kind` and the operands that it names, in their order.
pub(super) fn operands(kind: &Kind) -> (&str, Vec<Named<'_>>) {
    fn entities(ids: &[SketchEntityId]) -> Vec<Named<'_>> {
        ids.iter().map(|id| (id, None)).collect()
    }
    fn pair<'a>(first: &'a SketchLocus, second: &'a SketchLocus) -> Vec<Named<'a>> {
        vec![named(first), named(second)]
    }
    match kind {
        Kind::Coincident { entities: ids } => ("coincident", entities(ids)),
        Kind::CoincidentLoci { loci } => ("coincident_loci", loci.iter().map(named).collect()),
        Kind::Midpoint { point, entity } => ("midpoint", vec![named(point), (entity, None)]),
        Kind::Concentric { first, second } => ("concentric", vec![(first, None), (second, None)]),
        Kind::Coradial { first, second } => ("coradial", vec![(first, None), (second, None)]),
        Kind::Collinear { first, second } => ("collinear", vec![(first, None), (second, None)]),
        Kind::Symmetric {
            first,
            second,
            axis,
        } => ("symmetric", vec![named(first), named(second), (axis, None)]),
        Kind::Horizontal { entity } => ("horizontal", vec![(entity, None)]),
        Kind::Vertical { entity } => ("vertical", vec![(entity, None)]),
        Kind::Fixed { entity } => ("fixed", vec![(entity, None)]),
        Kind::SameCoordinate {
            first,
            second,
            axis,
        } => {
            let name = match axis {
                SketchAxis::Horizontal => "horizontal",
                SketchAxis::Vertical => "vertical",
            };
            (name, pair(first, second))
        }
        Kind::Parallel { first, second } => ("parallel", vec![(first, None), (second, None)]),
        Kind::Perpendicular { first, second } => {
            ("perpendicular", vec![(first, None), (second, None)])
        }
        Kind::Tangent { first, second } => ("tangent", vec![(first, None), (second, None)]),
        Kind::Curvature { first, second } => ("curvature", vec![(first, None), (second, None)]),
        Kind::Equal { first, second } => ("equal", vec![(first, None), (second, None)]),
        Kind::Polygon { entities: ids } => ("polygon", entities(ids)),
        Kind::SplineGroup { entities: ids } => ("spline_group", entities(ids)),
        Kind::RectangularPattern { pattern } => (
            "rectangular_pattern",
            pattern
                .rows
                .iter()
                .flatten()
                .flat_map(|instance| entities(instance))
                .collect(),
        ),
        Kind::CircularPattern { pattern } => (
            "circular_pattern",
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
        Kind::TextFrame { text, frame } => (
            "text_frame",
            std::iter::once((text, None))
                .chain(entities(frame))
                .collect(),
        ),
        Kind::TextPath { text, path, .. } => ("text_path", vec![(text, None), (path, None)]),
        Kind::Offset { pairs, .. } => (
            "offset",
            pairs
                .iter()
                .flat_map(|pair| [(&pair.source, None), (&pair.result, None)])
                .collect(),
        ),
        Kind::Distance { entities: ids, .. } => ("distance", entities(ids)),
        Kind::LinearDiameter { entities: ids, .. } => ("linear_diameter", entities(ids)),
        Kind::DistanceLoci { first, second, .. } => ("distance_loci", pair(first, second)),
        Kind::HorizontalDistance { first, second, .. } => {
            ("horizontal_distance", pair(first, second))
        }
        Kind::VerticalDistance { first, second, .. } => ("vertical_distance", pair(first, second)),
        Kind::RepeatedDistance { measurements, .. } => (
            "repeated_distance",
            measurements
                .iter()
                .flat_map(SketchDistanceMeasurement::loci)
                .map(named)
                .collect(),
        ),
        Kind::RepeatedLength { entities: ids, .. } => ("repeated_length", entities(ids)),
        Kind::ParallelLineSetDistance { first, second, .. } => (
            "parallel_line_set_distance",
            entities(first)
                .into_iter()
                .chain(entities(second))
                .collect(),
        ),
        Kind::Angle { first, second, .. } => ("angle", vec![(first, None), (second, None)]),
        Kind::AngleToAxis { entity, .. } => ("angle_to_axis", vec![(entity, None)]),
        Kind::Radius { entity, .. } => ("radius", vec![(entity, None)]),
        Kind::RepeatedRadius { entities: ids, .. } => ("repeated_radius", entities(ids)),
        Kind::Diameter { entity, .. } => ("diameter", vec![(entity, None)]),
        Kind::MajorRadius { entity, .. } => ("major_radius", vec![(entity, None)]),
        Kind::MinorRadius { entity, .. } => ("minor_radius", vec![(entity, None)]),
        Kind::RepeatedDiameter { entities: ids, .. } => ("repeated_diameter", entities(ids)),
        Kind::Native {
            native_kind,
            entities: ids,
            ..
        } => (native_kind.as_str(), entities(ids)),
    }
}

/// A point group forms a chain. In a mixed group the first point lies on
/// every curve. A curve-only group has no distinguished point of incidence.
pub(super) fn coincidences(
    kind: &Kind,
    points: &Points<'_>,
) -> Option<Vec<SketchRelation<Planar>>> {
    match kind {
        Kind::Coincident { entities } if entities.len() > 2 => {}
        Kind::CoincidentLoci { loci } if loci.len() > 2 => {}
        _ => return None,
    }
    let mut members = Vec::new();
    let mut seen = HashSet::new();
    let mut anchor = None;
    let mut all_points = true;
    for (id, locus) in operands(kind).1 {
        let curve = points.curve(id)?;
        let operand = points.operand((id, locus))?;
        let key = match &operand {
            Operand::Entity(id) => Some(id.clone()),
            Operand::Frame(_) => None,
            Operand::Model(_) => return None,
        };
        if !seen.insert(key) {
            continue;
        }
        if locus.is_some() || matches!(curve, PlanarCurve::Point(_)) {
            anchor.get_or_insert(members.len());
        } else {
            all_points = false;
        }
        members.push(operand);
    }
    let anchor = anchor?;
    let mut pairs = Vec::new();
    for (index, member) in members.iter().enumerate() {
        if index != anchor {
            pairs.push(SketchRelation::Coincident {
                a: members[if all_points { index - 1 } else { anchor }].clone(),
                b: member.clone(),
            });
        }
    }
    Some(pairs)
}

/// The geometric relation that `kind` states, where its operands are entities
/// or points that its curves have.
pub(super) fn geometric(kind: &Kind, points: &Points<'_>) -> Option<SketchRelation<Planar>> {
    let entity = |id: &SketchEntityId| points.entity(id);
    let at = |locus: &SketchLocus| points.operand(named(locus));
    Some(match kind {
        Kind::Coincident { entities } => {
            let [a, b] = entities.as_slice() else {
                return None;
            };
            SketchRelation::Coincident {
                a: entity(a),
                b: entity(b),
            }
        }
        Kind::CoincidentLoci { loci } => {
            let [a, b] = loci.as_slice() else {
                return None;
            };
            SketchRelation::Coincident {
                a: at(a)?,
                b: at(b)?,
            }
        }
        Kind::Midpoint { point, entity: of } => match at(point)? {
            Operand::Entity(point) => SketchRelation::Midpoint {
                point,
                of: entity(of),
            },
            _ => return None,
        },
        Kind::Concentric { first, second } => SketchRelation::Concentric {
            a: entity(first),
            b: entity(second),
        },
        Kind::Collinear { first, second } => SketchRelation::Collinear {
            a: entity(first),
            b: entity(second),
        },
        Kind::Parallel { first, second } => SketchRelation::Parallel {
            a: entity(first),
            b: entity(second),
        },
        Kind::Perpendicular { first, second } => SketchRelation::Perpendicular {
            a: entity(first),
            b: entity(second),
        },
        Kind::Tangent { first, second } => SketchRelation::Tangent {
            a: entity(first),
            b: entity(second),
            contact: None,
        },
        Kind::Curvature { first, second } => SketchRelation::Curvature {
            a: entity(first),
            b: entity(second),
            contact: None,
        },
        Kind::SameCoordinate {
            first,
            second,
            axis,
        } => {
            let (a, b) = (at(first)?, Some(at(second)?));
            match axis {
                SketchAxis::Horizontal => SketchRelation::Horizontal { a, b },
                SketchAxis::Vertical => SketchRelation::Vertical { a, b },
            }
        }
        Kind::Horizontal { entity: of } => SketchRelation::Horizontal {
            a: entity(of),
            b: None,
        },
        Kind::Vertical { entity: of } => SketchRelation::Vertical {
            a: entity(of),
            b: None,
        },
        Kind::Fixed { entity: of } => SketchRelation::Fixed { of: entity(of) },
        Kind::Equal { first, second } => SketchRelation::Equal {
            members: vec![entity(first), entity(second)],
        },
        Kind::Symmetric {
            first,
            second,
            axis,
        } => SketchRelation::Symmetric {
            a: at(first)?,
            b: at(second)?,
            about: entity(axis),
        },
        Kind::Polygon { entities } => polygon(entities, points)?,
        Kind::Offset {
            pairs,
            distance,
            parameter: None,
        } => offset(pairs, Dimension::Literal(*distance), false)?,
        _ => return None,
    })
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

/// The dimension that states `kind` with `value`. A horizontal or a vertical
/// distance orders its points so that its value is not negative (§6.1).
pub(super) fn dimension(
    kind: &Kind,
    value: &Value,
    points: &Points<'_>,
) -> Option<SketchRelation<Planar>> {
    let distance = |a, b, along| {
        Some(SketchRelation::Distance {
            a,
            b,
            along: Some(along),
            doubled: None,
            value: value.length()?,
        })
    };
    let at = |locus: &SketchLocus| points.operand(named(locus));
    let place = |locus: &SketchLocus| points.position(named(locus));
    let radial = |of: &SketchEntityId, measure| {
        Some(SketchRelation::Radial {
            of: of.clone(),
            measure,
            value: value.length()?,
        })
    };
    match kind {
        Kind::Distance { entities, .. } => {
            let [a, b] = entities.as_slice() else {
                return None;
            };
            distance(points.entity(a), points.entity(b), DistanceAxis::Aligned)
        }
        Kind::LinearDiameter {
            entities: [a, b], ..
        } => Some(SketchRelation::Distance {
            a: points.entity(a),
            b: points.entity(b),
            along: Some(DistanceAxis::Aligned),
            doubled: Some(true),
            value: value.length()?,
        }),
        Kind::DistanceLoci { first, second, .. } => {
            distance(at(first)?, at(second)?, DistanceAxis::Aligned)
        }
        Kind::HorizontalDistance { first, second, .. } => {
            let (a, b) = if place(second)?.u >= place(first)?.u {
                (first, second)
            } else {
                (second, first)
            };
            distance(at(a)?, at(b)?, DistanceAxis::Horizontal)
        }
        Kind::VerticalDistance { first, second, .. } => {
            let (a, b) = if place(second)?.v >= place(first)?.v {
                (first, second)
            } else {
                (second, first)
            };
            distance(at(a)?, at(b)?, DistanceAxis::Vertical)
        }
        Kind::Radius { entity, .. } => radial(entity, RadialMeasure::Radius),
        Kind::Diameter { entity, .. } => radial(entity, RadialMeasure::Diameter),
        Kind::MajorRadius { entity, .. } => radial(entity, RadialMeasure::MajorRadius),
        Kind::MinorRadius { entity, .. } => radial(entity, RadialMeasure::MinorRadius),
        Kind::RepeatedRadius { entities, .. } => radial(entities.first()?, RadialMeasure::Radius),
        Kind::RepeatedDiameter { entities, .. } => {
            radial(entities.first()?, RadialMeasure::Diameter)
        }
        Kind::Angle { first, second, .. } => Some(SketchRelation::Angle {
            between: AngleOperands::Between([points.entity(first), points.entity(second)]),
            sector: None,
            value: value.angle()?,
        }),
        Kind::Offset {
            pairs,
            parameter: Some(parameter),
            ..
        } => offset(pairs, value.length()?, parameter.negated),
        _ => None,
    }
}

/// The offset of `pairs` at `distance`, which is against the offset where
/// `negated`. The neutral distance is signed along the left normal of the
/// unreversed source, so the pairs reverse their sources alike.
fn offset(
    pairs: &[SketchOffsetPair],
    distance: Dimension<Length>,
    negated: bool,
) -> Option<SketchRelation<Planar>> {
    let first = pairs.first()?;
    let distance = if first.source_reversed == negated {
        distance
    } else {
        match distance {
            Dimension::Literal(length) => Dimension::Literal(length.negated()),
            Dimension::Parameter(parameter) => Dimension::Negated(parameter),
            Dimension::Negated(parameter) => Dimension::Parameter(parameter),
        }
    };
    Some(SketchRelation::Offset(SketchOffset {
        pairs: pairs
            .iter()
            .filter(|pair| pair.source_reversed == first.source_reversed)
            .map(|pair| [pair.source.clone(), pair.result.clone()])
            .collect(),
        distance,
    }))
}

/// The other source direction of an offset, driven by the opposite distance.
pub(super) fn offset_companion(
    kind: &Kind,
    relation: &SketchRelation<Planar>,
) -> Option<SketchRelation<Planar>> {
    let Kind::Offset { pairs, .. } = kind else {
        return None;
    };
    let SketchRelation::Offset(offset) = relation else {
        return None;
    };
    let first = pairs.first()?;
    let pairs = pairs
        .iter()
        .filter(|pair| pair.source_reversed != first.source_reversed)
        .map(|pair| [pair.source.clone(), pair.result.clone()])
        .collect::<Vec<_>>();
    if pairs.is_empty() {
        return None;
    }
    let distance = match &offset.distance {
        Dimension::Literal(length) => Dimension::Literal(length.negated()),
        Dimension::Parameter(parameter) => Dimension::Negated(parameter.clone()),
        Dimension::Negated(parameter) => Dimension::Parameter(parameter.clone()),
    };
    Some(SketchRelation::Offset(SketchOffset { pairs, distance }))
}

/// The relation that a dimension of `kind` states beside its own: a repeated
/// radius or diameter measures its first entity, and its entities are equal.
pub(super) fn companion(kind: &Kind, points: &Points<'_>) -> Option<SketchRelation<Planar>> {
    match kind {
        Kind::RepeatedRadius { entities, .. } | Kind::RepeatedDiameter { entities, .. } => {
            Some(SketchRelation::Equal {
                members: entities
                    .iter()
                    .map(|entity| points.entity(entity))
                    .collect(),
            })
        }
        _ => None,
    }
}

/// The relation that states `kind` by its name, on `operands` and with
/// `values`. A native relation states the operands that its record stores,
/// then each entity that no such operand names.
pub(super) fn native(
    kind: &Kind,
    values: Vec<ScalarDimension>,
    points: &Points<'_>,
    at: &Anchor,
) -> SketchRelation<Planar> {
    let (name, named) = operands(kind);
    let stored = match kind {
        Kind::Native { operands, .. } => operands.as_slice(),
        _ => &[],
    };
    let mut operands = native_operands(stored, at, |native| points.record(native));
    for (entity, point) in named {
        let operand = points
            .operand((entity, point))
            .unwrap_or_else(|| points.entity(entity));
        if !operands.contains(&operand) {
            operands.push(operand);
        }
    }
    SketchRelation::Native {
        kind: qualified(name),
        operands,
        values,
    }
}

/// `name` in the namespace of the codec.
pub(super) fn qualified(name: &str) -> NonBlankString {
    cadmpeg_core::nonblank_literal!("f3d:").with_suffix(name.strip_prefix("f3d:").unwrap_or(name))
}

/// The operands that the record of a native relation stores. One whose record
/// states an entity, which `entity` gives, is that entity. Another is a pick
/// named by its record, else by its object index, else by its kind. The pick
/// names no `within`: the sketch of the relation holds it, and no sketch
/// depend-orders before itself (§5.3).
pub(super) fn native_operands<S: SketchSpace>(
    stored: &[SketchNativeOperand],
    at: &Anchor,
    entity: impl Fn(&str) -> Option<Operand<S>>,
) -> Vec<Operand<S>> {
    stored
        .iter()
        .map(|operand| {
            if let Some(entity) = operand.native_ref.as_deref().and_then(&entity) {
                return entity;
            }
            let native = operand.native_ref.clone().and_then(NonBlankString::new);
            let value = match (native, operand.object_index) {
                (Some(native), _) => NativeNameValue::Text(native),
                (None, Some(index)) => NativeNameValue::Integers(vec![i64::from(index)]),
                (None, None) => NativeNameValue::Text(operand.native_kind.clone()),
            };
            let pick = Picked {
                native: Some(NativeName {
                    codec: cadmpeg_ir::codec_id!("f3d"),
                    value,
                }),
                ..selections::picked(PickTarget::Native { within: None })
            };
            Operand::Model(Box::new(Selection {
                at: at.clone(),
                ..selections::selection(vec![pick]).unwrap_or_else(|_| selections::unread())
            }))
        })
        .collect()
}

/// What the record of `kind` stores beside the relation: the state and the
/// properties of a native relation, a blank property as a blank text, and the
/// kind, the field, its role and the object index of each operand.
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
            let value = match NonBlankString::new(value.clone()) {
                Some(text) => Some(NativeOption::Text(Dimension::Literal(text))),
                None => BlankText::new(value.clone()).map(NativeOption::Blank),
            };
            insert(&mut options, name, value);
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
    let text = |text: NonBlankString| NativeOption::Text(Dimension::Literal(text));
    let integer = |value: u32| NativeOption::Integer(Dimension::Literal(i64::from(value)));
    for (position, operand) in operands.iter().enumerate() {
        let field = operand.field.as_ref();
        for (name, value) in [
            ("kind", Some(text(operand.native_kind.clone()))),
            ("field", field.map(|field| text(field.name.clone()))),
            ("role", field.and_then(|field| field.role).map(integer)),
            ("index", operand.object_index.map(integer)),
        ] {
            insert(options, &format!("operand.{position}.{name}"), value);
        }
    }
    let state = state.and_then(|state| match i64::try_from(state) {
        Ok(state) => Some(NativeOption::Integer(Dimension::Literal(state))),
        Err(_) => NonBlankString::new(state.to_string()).map(text),
    });
    insert(options, "native_state", state);
}

fn insert(options: &mut NativeOptions, name: &str, value: Option<NativeOption>) {
    if let (Some(name), Some(value)) = (CodecName::new(&cadmpeg_ir::codec_id!("f3d"), name), value)
    {
        options.insert(name, value);
    }
}
