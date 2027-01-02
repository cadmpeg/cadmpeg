// SPDX-License-Identifier: Apache-2.0
//! What a relation record of a sketch states, on the places that it names,
//! and the neutral relations that state it.
//!
//! A codec reads its record into one [`StatedRelation`] and gives the places
//! of its sketch through [`SketchPlaces`]. A relation whose places or value do
//! not allow a typed relation becomes a native one with the same places.

use std::collections::HashSet;
use std::hash::Hash;

use cadmpeg_core::text::{CodecId, NonBlankString};

use super::construction::ScalarDimension;
use super::dimension::Dimension;
use super::ids::{ParameterId, SketchEntityId};
use super::names::{CodecName, NativeName, NativeNameValue};
use super::ops::sketch::{
    AngleOperands, Contact, DefiningRole, DistanceAxis, Operand, Planar, PlanarCurve,
    RadialMeasure, SketchConstraint, SketchRelation, SketchSpace, SpatialCurve,
};
use super::options::{NativeOption, NativeOptions};
use super::selection::{Anchor, Members, PickTarget, Picked, Picks, PrincipalEntity, Selection};
use super::units::Quantity;
use crate::ids::{Identity, IdentityKeyTail};
use crate::scalar::{Angle, FiniteReal, Length};

/// A point of a curve, in the order of its roles on the curve.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum CurvePoint {
    /// The start of a bounded curve.
    Start,
    /// The end of a bounded curve.
    End,
    /// The center of a circle, an ellipse, or an arc of one.
    Center,
}

impl CurvePoint {
    /// Each point that a curve can have.
    pub const ALL: [Self; 3] = [Self::Start, Self::End, Self::Center];

    /// The word for the point.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::End => "end",
            Self::Center => "center",
        }
    }

    /// The role that a point entity at this point of a curve holds on it.
    #[must_use]
    pub const fn role(self) -> DefiningRole {
        match self {
            Self::Start => DefiningRole::Start,
            Self::End => DefiningRole::End,
            Self::Center => DefiningRole::Center,
        }
    }

    /// The point at which a point entity with `role` stands on its curve.
    #[must_use]
    pub fn of_role(role: &DefiningRole) -> Option<Self> {
        Self::ALL.into_iter().find(|point| point.role() == *role)
    }
}

/// An entity of a planar sketch, or a point of one.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SketchLocus {
    /// The entity.
    Entity(SketchEntityId),
    /// The start of a bounded curve.
    Start(SketchEntityId),
    /// The end of a bounded curve.
    End(SketchEntityId),
    /// The center of a circle, an ellipse, or an arc of one.
    Center(SketchEntityId),
}

impl SketchLocus {
    /// The point `point` of `curve`.
    #[must_use]
    pub fn point(curve: SketchEntityId, point: CurvePoint) -> Self {
        match point {
            CurvePoint::Start => Self::Start(curve),
            CurvePoint::End => Self::End(curve),
            CurvePoint::Center => Self::Center(curve),
        }
    }

    /// The entity, or the curve whose point the locus is.
    #[must_use]
    pub const fn entity(&self) -> &SketchEntityId {
        match self {
            Self::Entity(entity)
            | Self::Start(entity)
            | Self::End(entity)
            | Self::Center(entity) => entity,
        }
    }

    /// The locus as a relation names it.
    #[must_use]
    pub const fn place(&self) -> Place<'_, SketchEntityId> {
        match self {
            Self::Entity(entity) => (entity, None),
            Self::Start(curve) => (curve, Some(CurvePoint::Start)),
            Self::End(curve) => (curve, Some(CurvePoint::End)),
            Self::Center(curve) => (curve, Some(CurvePoint::Center)),
        }
    }
}

/// What a relation names: an entity, or a point of a curve.
pub type Place<'a, E> = (&'a E, Option<CurvePoint>);

/// The places that name the whole `entities`.
pub fn whole_places<E>(entities: &[E]) -> Vec<Place<'_, E>> {
    entities.iter().map(|entity| (entity, None)).collect()
}

/// The places that name the whole of two entities.
pub const fn whole_pair<'a, E>(first: &'a E, second: &'a E) -> [Place<'a, E>; 2] {
    [(first, None), (second, None)]
}

/// The coordinate that two loci of a planar sketch share.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FixedCoordinate {
    /// The first coordinate: one locus lies above the other.
    U,
    /// The second coordinate: the loci have one height.
    V,
}

/// Two distinct loci that share one coordinate.
#[derive(Debug, Clone, PartialEq)]
pub struct SameCoordinate {
    first: SketchLocus,
    second: SketchLocus,
    fixed: FixedCoordinate,
}

impl SameCoordinate {
    /// The relation of `first` and `second`.
    ///
    /// # Errors
    ///
    /// The two loci are one.
    pub fn try_new(
        first: SketchLocus,
        second: SketchLocus,
        fixed: FixedCoordinate,
    ) -> Result<Self, &'static str> {
        if first == second {
            return Err("a shared coordinate requires distinct loci");
        }
        Ok(Self {
            first,
            second,
            fixed,
        })
    }

    /// The coordinate that the loci share.
    #[must_use]
    pub const fn fixed(&self) -> FixedCoordinate {
        self.fixed
    }

    /// What the relation states.
    #[must_use]
    pub fn stated(&self) -> StatedRelation<'_, Planar> {
        let (first, second) = (self.first.place(), Some(self.second.place()));
        match self.fixed {
            FixedCoordinate::U => StatedRelation::Vertical(first, second),
            FixedCoordinate::V => StatedRelation::Horizontal(first, second),
        }
    }
}

impl From<Place<'_, SketchEntityId>> for SketchLocus {
    fn from((entity, point): Place<'_, SketchEntityId>) -> Self {
        let entity = entity.clone();
        match point {
            None => Self::Entity(entity),
            Some(CurvePoint::Start) => Self::Start(entity),
            Some(CurvePoint::End) => Self::End(entity),
            Some(CurvePoint::Center) => Self::Center(entity),
        }
    }
}

/// The class of an entity, as far as a relation restricts its operands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntityClass {
    /// A point.
    Point,
    /// A line, with or without ends.
    Line,
    /// A circle or a circular arc.
    Circle,
    /// An ellipse or an elliptic arc.
    Ellipse,
    /// Another curve.
    Curve,
}

impl EntityClass {
    /// Whether this class is a point.
    #[must_use]
    pub const fn suits_point(self) -> bool {
        matches!(self, Self::Point)
    }

    /// Whether this class is a line.
    #[must_use]
    pub const fn suits_line(self) -> bool {
        matches!(self, Self::Line)
    }

    /// Whether this class is a circle or circular arc.
    #[must_use]
    pub const fn suits_circle(self) -> bool {
        matches!(self, Self::Circle)
    }

    /// Whether this class is a curve (not a point).
    #[must_use]
    pub const fn suits_curve(self) -> bool {
        !matches!(self, Self::Point)
    }

    /// Whether this class is circular or elliptic.
    #[must_use]
    pub const fn suits_concentric(self) -> bool {
        matches!(self, Self::Circle | Self::Ellipse)
    }

    /// Whether this class accepts a radial constraint with `measure`.
    #[must_use]
    pub const fn suits_radial(self, measure: RadialMeasure) -> bool {
        match measure {
            RadialMeasure::Radius | RadialMeasure::Diameter => self.suits_concentric(),
            RadialMeasure::MajorRadius | RadialMeasure::MinorRadius => {
                matches!(self, Self::Ellipse)
            }
        }
    }

    /// Whether this class and boundedness accept a midpoint curve operand.
    #[must_use]
    pub const fn suits_midpoint(self, bounded: bool) -> bool {
        bounded && self.suits_curve()
    }

    /// Whether this class and boundedness accept an angle sweep operand.
    #[must_use]
    pub const fn suits_sweep(self, bounded: bool) -> bool {
        bounded && self.suits_concentric()
    }
}

impl From<&PlanarCurve> for EntityClass {
    fn from(curve: &PlanarCurve) -> Self {
        match curve {
            PlanarCurve::Point(_) | PlanarCurve::Spatial(SpatialCurve::Point(_)) => Self::Point,
            PlanarCurve::Line { .. } | PlanarCurve::InfiniteLine { .. } => Self::Line,
            PlanarCurve::Circle { .. } | PlanarCurve::Arc { .. } => Self::Circle,
            PlanarCurve::Ellipse { .. } => Self::Ellipse,
            PlanarCurve::Parabola { .. }
            | PlanarCurve::Hyperbola { .. }
            | PlanarCurve::Nurbs(_)
            | PlanarCurve::Spatial(SpatialCurve::Bounded(_)) => Self::Curve,
        }
    }
}

/// The entities of one sketch, for the relations that name them.
pub trait SketchPlaces<S: SketchSpace> {
    /// `entity` as an operand.
    fn entity(&self, entity: &S::Entity) -> Operand<S>;

    /// The point entity that stands at `point` of `curve`, where the curve has
    /// such a point.
    fn point(&mut self, curve: &S::Entity, point: CurvePoint) -> Option<Operand<S>>;

    /// The coordinates of a point in the plane of the sketch.
    fn position(&mut self, place: Place<'_, S::Entity>) -> Option<[f64; 2]>;

    /// The class of `entity`, `None` where its curve is not read.
    fn class(&self, entity: &S::Entity) -> Option<EntityClass>;

    /// Whether `entity` is bounded (an arc rather than a full circle, or an
    /// elliptic arc rather than a full ellipse). `None` where unknown.
    fn bounded(&self, entity: &S::Entity) -> Option<bool>;
}

/// What a relation record states on the places that it names.
#[derive(Debug, Clone, PartialEq)]
pub enum StatedRelation<'a, S: SketchSpace> {
    /// The points have one position, and each curve goes through it.
    Coincident(Vec<Place<'a, S::Entity>>),
    /// The curves have one center.
    Concentric([Place<'a, S::Entity>; 2]),
    /// The circles have one center and one radius.
    Coradial([Place<'a, S::Entity>; 2]),
    /// The lines lie on one line.
    Collinear([Place<'a, S::Entity>; 2]),
    /// The lines are parallel.
    Parallel([Place<'a, S::Entity>; 2]),
    /// The lines are perpendicular.
    Perpendicular([Place<'a, S::Entity>; 2]),
    /// The curves are tangent: at the ends that the places name, or anywhere
    /// where they name the curves.
    Tangent([Place<'a, S::Entity>; 2]),
    /// The curves have one curvature, at the places of a tangency.
    Curvature([Place<'a, S::Entity>; 2]),
    /// The line is horizontal, or the two points have one height.
    Horizontal(Place<'a, S::Entity>, Option<Place<'a, S::Entity>>),
    /// The line is vertical, or one of the two points lies above the other.
    Vertical(Place<'a, S::Entity>, Option<Place<'a, S::Entity>>),
    /// The point lies at the middle of the curve.
    Midpoint {
        /// The point.
        point: Place<'a, S::Entity>,
        /// The curve.
        of: &'a S::Entity,
    },
    /// The two places are mirror images.
    Symmetric {
        /// The two places.
        members: [Place<'a, S::Entity>; 2],
        /// The mirror line or the mirror point.
        about: Place<'a, S::Entity>,
    },
    /// The lines have one length, or the circles one radius.
    Equal([Place<'a, S::Entity>; 2]),
    /// The places of each pair have one distance.
    EqualDistance([[Place<'a, S::Entity>; 2]; 2]),
    /// The place does not move.
    Fixed(Place<'a, S::Entity>),
    /// The distance of the two places.
    Distance {
        /// The two places.
        between: [Place<'a, S::Entity>; 2],
        /// The direction of the distance.
        along: DistanceAxis<S>,
        /// The value is twice the distance.
        doubled: bool,
        /// The value has the sign of the coordinate difference from the first
        /// place to the second. An unsigned value is a magnitude.
        signed: bool,
    },
    /// The length of the curve. The neutral form of the length of a line is
    /// the distance of its ends.
    Length(&'a S::Entity),
    /// The radius or the diameter that each of the curves has. The neutral
    /// form is the dimension of the first and the equality of the curves.
    Radial {
        /// The curves.
        of: Vec<&'a S::Entity>,
        /// What the value measures.
        measure: RadialMeasure,
    },
    /// The angle between two lines.
    Angle([Place<'a, S::Entity>; 2]),
    /// The angle between a line and an axis of the sketch.
    AngleToAxis(Place<'a, S::Entity>, PrincipalEntity),
    /// The angle that an arc sweeps.
    Sweep(&'a S::Entity),
    /// A relation that the neutral vocabulary does not have, or that the codec
    /// states itself, on the places that it names.
    Other(Vec<Place<'a, S::Entity>>),
}

/// The neutral statement of a relation record.
#[derive(Debug, Clone, PartialEq)]
pub enum Statement<S: SketchSpace> {
    /// All places are one point, which states the relation.
    OnePoint,
    /// The relation that has the id of the record, and each further relation
    /// with the end of its id.
    Relations(SketchRelation<S>, Vec<(String, SketchRelation<S>)>),
}

impl<S: SketchSpace> Statement<S>
where
    S::Constraint: Clone + From<Identity>,
    Identity: From<S::Constraint>,
{
    /// The constraints of `sketch` that state the relation of the record
    /// `native_ref`: the first has `id` and what the record stores beside it.
    /// A relation whose places are one point has none.
    #[must_use]
    pub fn constraints(
        self,
        id: S::Constraint,
        sketch: &S::Sketch,
        native_options: NativeOptions,
        native_ref: Option<&Identity>,
    ) -> Vec<SketchConstraint<S>> {
        let Self::Relations(first, further) = self else {
            return Vec::new();
        };
        let constraint = |id, relation, native_options| SketchConstraint {
            native_options,
            native_ref: native_ref.cloned(),
            ..SketchConstraint::new(id, sketch.clone(), relation)
        };
        let further = further.into_iter().map(|(tail, relation)| {
            let id =
                Identity::from(id.clone()).with_key_tail(&IdentityKeyTail::percent_encode(&tail));
            constraint(S::Constraint::from(id), relation, NativeOptions::new())
        });
        let further = further.collect::<Vec<_>>();
        std::iter::once(constraint(id, first, native_options))
            .chain(further)
            .collect()
    }
}

impl<'a, S: SketchSpace + Clone> StatedRelation<'a, S>
where
    S::Entity: Eq + Hash,
{
    /// The unsigned distance of the two places.
    #[must_use]
    pub const fn unsigned_distance(
        between: [Place<'a, S::Entity>; 2],
        along: DistanceAxis<S>,
    ) -> Self {
        Self::Distance {
            between,
            along,
            doubled: false,
            signed: false,
        }
    }

    /// The radius or the diameter of each of the curves.
    pub fn radial(of: impl IntoIterator<Item = &'a S::Entity>, measure: RadialMeasure) -> Self {
        Self::Radial {
            of: of.into_iter().collect(),
            measure,
        }
    }

    /// The word for the relation, for a codec that has no word of its own.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self {
            Self::Coincident(_) => "coincident",
            Self::Concentric(_) => "concentric",
            Self::Coradial(_) => "coradial",
            Self::Collinear(_) => "collinear",
            Self::Parallel(_) => "parallel",
            Self::Perpendicular(_) => "perpendicular",
            Self::Tangent(_) => "tangent",
            Self::Curvature(_) => "curvature",
            Self::Horizontal(..) => "horizontal",
            Self::Vertical(..) => "vertical",
            Self::Midpoint { .. } => "midpoint",
            Self::Symmetric { .. } => "symmetric",
            Self::Equal(_) => "equal",
            Self::EqualDistance(_) => "equal_distance",
            Self::Fixed(_) => "fixed",
            Self::Distance { along, .. } => match along {
                DistanceAxis::Horizontal => "horizontal_distance",
                DistanceAxis::Vertical => "vertical_distance",
                DistanceAxis::Aligned | DistanceAxis::Along(_) => "distance",
            },
            Self::Length(_) => "length",
            Self::Radial { measure, .. } => match measure {
                RadialMeasure::Radius => "radius",
                RadialMeasure::Diameter => "diameter",
                RadialMeasure::MajorRadius => "major_radius",
                RadialMeasure::MinorRadius => "minor_radius",
            },
            Self::Angle(_) | Self::AngleToAxis(..) => "angle",
            Self::Sweep(_) => "sweep",
            Self::Other(_) => "other",
        }
    }

    /// The relation with its word.
    #[must_use]
    pub const fn named(self) -> (&'static str, Self) {
        (self.name(), self)
    }

    /// The quantity that the relation measures, where it is a dimension.
    #[must_use]
    pub const fn quantity(&self) -> Option<Quantity> {
        match self {
            Self::Distance { .. } | Self::Length(_) | Self::Radial { .. } => Some(Quantity::LENGTH),
            Self::Angle(_) | Self::AngleToAxis(..) | Self::Sweep(_) => Some(Quantity::ANGLE),
            Self::Coincident(_)
            | Self::Concentric(_)
            | Self::Coradial(_)
            | Self::Collinear(_)
            | Self::Parallel(_)
            | Self::Perpendicular(_)
            | Self::Tangent(_)
            | Self::Curvature(_)
            | Self::Horizontal(..)
            | Self::Vertical(..)
            | Self::Midpoint { .. }
            | Self::Symmetric { .. }
            | Self::Equal(_)
            | Self::EqualDistance(_)
            | Self::Fixed(_)
            | Self::Other(_) => None,
        }
    }

    /// The places that the relation names, in their order.
    #[must_use]
    pub fn places(&self) -> Vec<Place<'a, S::Entity>> {
        match self {
            Self::Coincident(places) | Self::Other(places) => places.clone(),
            Self::Concentric(pair)
            | Self::Coradial(pair)
            | Self::Collinear(pair)
            | Self::Parallel(pair)
            | Self::Perpendicular(pair)
            | Self::Tangent(pair)
            | Self::Curvature(pair)
            | Self::Equal(pair)
            | Self::Distance { between: pair, .. }
            | Self::Angle(pair) => pair.to_vec(),
            Self::Horizontal(first, second) | Self::Vertical(first, second) => {
                std::iter::once(*first).chain(*second).collect()
            }
            Self::Midpoint { point, of } => vec![*point, (*of, None)],
            Self::Symmetric {
                members: [first, second],
                about,
            } => vec![*first, *second, *about],
            Self::EqualDistance(pairs) => pairs.concat(),
            Self::Fixed(place) | Self::AngleToAxis(place, _) => vec![*place],
            Self::Length(of) | Self::Sweep(of) => vec![(*of, None)],
            Self::Radial { of, .. } => of.iter().map(|of| (*of, None)).collect(),
        }
    }

    /// The typed relations that state the relation with `value`, `None` where
    /// a place has no operand, an operand is not of the class that the
    /// relation takes, or a dimension has no value of its quantity. A `driven`
    /// dimension only measures: on several curves it has no typed relations,
    /// because their equality would constrain the curves.
    pub fn typed(
        &self,
        places: &mut impl SketchPlaces<S>,
        value: Option<&ScalarDimension>,
        driven: bool,
    ) -> Option<Statement<S>> {
        let relation = match self {
            Self::Coincident(members) => return coincident(members, places),
            Self::Radial { of, measure } => {
                let takes = |class: EntityClass| class.suits_radial(*measure);
                if !of.iter().all(|of| places.class(of).is_none_or(takes)) {
                    return None;
                }
                let radial = SketchRelation::Radial {
                    of: S::Entity::clone(of.first()?),
                    measure: *measure,
                    value: length(value)?,
                };
                let mut further = Vec::new();
                if of.len() > 1 {
                    if driven {
                        return None;
                    }
                    equal(of, places)?;
                    let members = of.iter().map(|of| places.entity(of)).collect();
                    further.push(("/equal".to_owned(), SketchRelation::Equal { members }));
                }
                return Some(Statement::Relations(radial, further));
            }
            Self::Length(of) => {
                let value = length(value)?;
                let line = places.class(of).is_some_and(EntityClass::suits_line);
                let ends = [CurvePoint::Start, CurvePoint::End].map(|end| (*of, Some(end)));
                let ends = line.then(|| operands(ends, places)).flatten();
                curve_length(*of, ends, DistanceAxis::Aligned, value)
            }
            Self::Concentric(pair) => {
                let [a, b] = classed(*pair, places, EntityClass::suits_concentric)?;
                SketchRelation::Concentric { a, b }
            }
            Self::Coradial(pair) => {
                let [a, b] = classed(*pair, places, EntityClass::suits_circle)?;
                let equal = SketchRelation::Equal {
                    members: vec![a.clone(), b.clone()],
                };
                let concentric = SketchRelation::Concentric { a, b };
                return Some(Statement::Relations(
                    concentric,
                    vec![("/equal".to_owned(), equal)],
                ));
            }
            Self::Collinear(pair) => {
                let [a, b] = operands(*pair, places)?;
                SketchRelation::Collinear { a, b }
            }
            Self::Parallel(pair) => {
                let [a, b] = operands(*pair, places)?;
                SketchRelation::Parallel { a, b }
            }
            Self::Perpendicular(pair) => {
                let [a, b] = operands(*pair, places)?;
                SketchRelation::Perpendicular { a, b }
            }
            Self::Tangent(pair) => {
                let ([a, b], contact) = touching(*pair, places)?;
                SketchRelation::Tangent { a, b, contact }
            }
            Self::Curvature(pair) => {
                let ([a, b], contact) = touching(*pair, places)?;
                SketchRelation::Curvature { a, b, contact }
            }
            Self::Horizontal(first, second) => {
                let (a, b) = level(*first, *second, places)?;
                SketchRelation::Horizontal { a, b }
            }
            Self::Vertical(first, second) => {
                let (a, b) = level(*first, *second, places)?;
                SketchRelation::Vertical { a, b }
            }
            Self::Midpoint { point, of } => {
                let [point] = classed([*point], places, EntityClass::suits_point)?;
                let Operand::Entity(point) = point else {
                    return None;
                };
                if places
                    .class(of)
                    .is_some_and(|class| !class.suits_midpoint(places.bounded(of).unwrap_or(true)))
                {
                    return None;
                }
                let of = places.entity(of);
                SketchRelation::Midpoint { point, of }
            }
            Self::Symmetric { members, about } => {
                let [a, b] = operands(*members, places)?;
                let about = operand(*about, places)?;
                SketchRelation::Symmetric { a, b, about }
            }
            Self::Equal(pair) => {
                equal(&pair.map(|(entity, _)| entity), places)?;
                SketchRelation::Equal {
                    members: operands(*pair, places)?.into(),
                }
            }
            Self::EqualDistance([first, second]) => SketchRelation::EqualDistance {
                first: operands(*first, places)?,
                second: operands(*second, places)?,
            },
            Self::Fixed(place) => SketchRelation::Fixed {
                of: operand(*place, places)?,
            },
            Self::Distance {
                between,
                along,
                doubled,
                signed,
            } => {
                let value = length(value)?;
                let between = if *signed {
                    *between
                } else {
                    ordered(*between, along, places)?
                };
                let [a, b] = operands(between, places)?;
                SketchRelation::Distance {
                    a,
                    b,
                    along: Some(along.clone()),
                    doubled: doubled.then_some(true),
                    sides: None,
                    value,
                }
            }
            Self::Angle(pair) => SketchRelation::Angle {
                between: AngleOperands::Between(classed(*pair, places, EntityClass::suits_line)?),
                sector: None,
                value: angle(value)?,
            },
            Self::AngleToAxis(line, axis) => {
                let [line] = classed([*line], places, EntityClass::suits_line)?;
                SketchRelation::Angle {
                    between: AngleOperands::Between([Operand::Frame(*axis), line]),
                    sector: None,
                    value: angle(value)?,
                }
            }
            Self::Sweep(of) => {
                if places
                    .class(of)
                    .is_some_and(|class| !class.suits_sweep(places.bounded(of).unwrap_or(true)))
                {
                    return None;
                }
                SketchRelation::Angle {
                    between: AngleOperands::Sweep(S::Entity::clone(of)),
                    sector: None,
                    value: angle(value)?,
                }
            }
            Self::Other(_) => return None,
        };
        Some(Statement::Relations(relation, Vec::new()))
    }

    /// The relation by its native `kind` with `values`, on the operands
    /// `stored` that its record holds and then on each place that none of
    /// them is. A point that its curve does not have is stated as the curve.
    pub fn native(
        &self,
        kind: NonBlankString,
        stored: Vec<Operand<S>>,
        places: &mut impl SketchPlaces<S>,
        values: Vec<ScalarDimension>,
    ) -> SketchRelation<S> {
        let mut operands = stored;
        for place in self.places() {
            let operand = operand(place, places).unwrap_or_else(|| places.entity(place.0));
            if !operands.contains(&operand) {
                operands.push(operand);
            }
        }
        SketchRelation::Native {
            kind,
            operands,
            values,
        }
    }
}

/// The relation that states the length `value` of the curve `of`. The neutral
/// form of the length of a line is the distance of its `ends` along `along`; a
/// curve without ends keeps the length.
pub fn curve_length<S: SketchSpace>(
    of: &S::Entity,
    ends: Option<[Operand<S>; 2]>,
    along: DistanceAxis<S>,
    value: Dimension<Length>,
) -> SketchRelation<S>
where
    S::Entity: Clone,
{
    match ends {
        Some([a, b]) => SketchRelation::Distance {
            a,
            b,
            along: Some(along),
            doubled: None,
            sides: None,
            value,
        },
        None => SketchRelation::Length {
            of: vec![of.clone()],
            value,
        },
    }
}

fn operand<S: SketchSpace>(
    (entity, point): Place<'_, S::Entity>,
    places: &mut impl SketchPlaces<S>,
) -> Option<Operand<S>> {
    match point {
        None => Some(places.entity(entity)),
        Some(point) => places.point(entity, point),
    }
}

fn operands<S: SketchSpace>(
    [a, b]: [Place<'_, S::Entity>; 2],
    places: &mut impl SketchPlaces<S>,
) -> Option<[Operand<S>; 2]> {
    Some([operand(a, places)?, operand(b, places)?])
}

fn class<S: SketchSpace>(
    (entity, point): Place<'_, S::Entity>,
    places: &impl SketchPlaces<S>,
) -> Option<EntityClass> {
    match point {
        Some(_) => Some(EntityClass::Point),
        None => places.class(entity),
    }
}

fn classed<S: SketchSpace, const N: usize>(
    members: [Place<'_, S::Entity>; N],
    places: &mut impl SketchPlaces<S>,
    takes: impl Fn(EntityClass) -> bool,
) -> Option<[Operand<S>; N]> {
    let mut found = Vec::with_capacity(N);
    for place in members {
        if class(place, places).is_some_and(|class| !takes(class)) {
            return None;
        }
        found.push(operand(place, places)?);
    }
    found.try_into().ok()
}

fn level<S: SketchSpace>(
    first: Place<'_, S::Entity>,
    second: Option<Place<'_, S::Entity>>,
    places: &mut impl SketchPlaces<S>,
) -> Option<(Operand<S>, Option<Operand<S>>)> {
    let Some(second) = second else {
        let [line] = classed([first], places, EntityClass::suits_line)?;
        return Some((line, None));
    };
    let [a, b] = classed([first, second], places, EntityClass::suits_point)?;
    Some((a, Some(b)))
}

type Touching<S> = ([Operand<S>; 2], Option<Contact<S>>);

fn touching<S: SketchSpace>(
    pair: [Place<'_, S::Entity>; 2],
    places: &mut impl SketchPlaces<S>,
) -> Option<Touching<S>> {
    let end = |point| matches!(point, Some(CurvePoint::Start | CurvePoint::End));
    let contact = match pair.map(|(_, point)| point) {
        [None, None] => None,
        [first, second] if end(first) && end(second) => match operands(pair, places)? {
            [Operand::Entity(first), Operand::Entity(second)] => {
                Some(Contact::Ends([first, second]))
            }
            _ => return None,
        },
        _ => return None,
    };
    let curves = pair.map(|(entity, _)| (entity, None));
    let curves = classed(curves, places, EntityClass::suits_curve)?;
    Some((curves, contact))
}

fn ordered<'a, S: SketchSpace>(
    [first, second]: [Place<'a, S::Entity>; 2],
    along: &DistanceAxis<S>,
    places: &mut impl SketchPlaces<S>,
) -> Option<[Place<'a, S::Entity>; 2]> {
    let axis = match along {
        DistanceAxis::Horizontal => 0,
        DistanceAxis::Vertical => 1,
        DistanceAxis::Aligned | DistanceAxis::Along(_) => return Some([first, second]),
    };
    let (from, to) = (places.position(first)?, places.position(second)?);
    Some(ascending([first, second], [from[axis], to[axis]]))
}

/// `pair` in the order of a signed distance: from the smaller coordinate to
/// the larger one. Equal coordinates keep the order.
pub fn ascending<T>([first, second]: [T; 2], [from, to]: [f64; 2]) -> [T; 2] {
    if to >= from {
        [first, second]
    } else {
        [second, first]
    }
}

fn equal<S: SketchSpace>(entities: &[&S::Entity], places: &impl SketchPlaces<S>) -> Option<()> {
    let all = |takes: fn(EntityClass) -> bool| {
        entities
            .iter()
            .all(|entity| places.class(entity).is_none_or(takes))
    };
    (all(EntityClass::suits_line) || all(EntityClass::suits_circle)).then_some(())
}

fn coincident<S: SketchSpace + Clone>(
    members: &[Place<'_, S::Entity>],
    places: &mut impl SketchPlaces<S>,
) -> Option<Statement<S>>
where
    S::Entity: Eq + Hash,
{
    let mut resolved = Vec::with_capacity(members.len());
    for place in members {
        resolved.push((operand(*place, places)?, class(*place, places)));
    }
    let mut seen = HashSet::new();
    let mut distinct = Vec::with_capacity(resolved.len());
    for (operand, class) in &resolved {
        let key = match operand {
            Operand::Entity(entity) => Ok(entity),
            Operand::Frame(part) => Err(*part),
            Operand::Model(_) => return None,
        };
        if seen.insert(key) {
            distinct.push((operand, *class));
        }
    }
    let pairs = match distinct.as_slice() {
        [_] => return Some(Statement::OnePoint),
        [(a, _), (b, _)] => vec![(*a, *b)],
        distinct => {
            let points = distinct
                .iter()
                .map(|(_, class)| Some((*class)? == EntityClass::Point))
                .collect::<Option<Vec<_>>>()?;
            let anchor = points.iter().position(|point| *point)?;
            if points.iter().all(|point| *point) {
                let next = distinct.iter().skip(1);
                distinct.iter().zip(next).map(|(a, b)| (a.0, b.0)).collect()
            } else {
                let mut on = distinct
                    .iter()
                    .map(|(member, _)| *member)
                    .collect::<Vec<_>>();
                let point = on.remove(anchor);
                on.into_iter().map(|member| (point, member)).collect()
            }
        }
    };
    let mut relations = pairs
        .into_iter()
        .enumerate()
        .map(|(index, (a, b))| {
            let (a, b) = (a.clone(), b.clone());
            (
                format!("/coincident/{index}"),
                SketchRelation::Coincident { a, b },
            )
        })
        .collect::<Vec<_>>()
        .into_iter();
    let (_, first) = relations.next()?;
    Some(Statement::Relations(first, relations.collect()))
}

fn length(value: Option<&ScalarDimension>) -> Option<Dimension<Length>> {
    match value? {
        ScalarDimension::Length(value) => Some(value.clone()),
        _ => None,
    }
}

fn angle(value: Option<&ScalarDimension>) -> Option<Dimension<Angle>> {
    match value? {
        ScalarDimension::Angle(value) => Some(value.clone()),
        _ => None,
    }
}

impl ScalarDimension {
    /// The dimension that binds `parameter`, `None` where its `quantity` is no
    /// length, angle, or plain number.
    #[must_use]
    pub fn bound(parameter: ParameterId, quantity: Quantity) -> Option<Self> {
        match quantity {
            Quantity::LENGTH => Some(Self::Length(Dimension::Parameter(parameter))),
            Quantity::ANGLE => Some(Self::Angle(Dimension::Parameter(parameter))),
            Quantity::REAL => Some(Self::Ratio(Dimension::Parameter(parameter))),
            _ => None,
        }
    }

    /// The dimension of the canonical `value`, `None` where its `quantity` is
    /// no length, angle, or plain number.
    #[must_use]
    pub fn literal(value: FiniteReal, quantity: Quantity) -> Option<Self> {
        match quantity {
            Quantity::LENGTH => {
                Length::new(value.get()).map(|value| Self::Length(Dimension::Literal(value)))
            }
            Quantity::ANGLE => {
                Angle::new(value.get()).map(|value| Self::Angle(Dimension::Literal(value)))
            }
            Quantity::REAL => Some(Self::Ratio(Dimension::Literal(value))),
            _ => None,
        }
    }
}

/// An operand as the record of a native relation stores it.
#[derive(Debug, Clone, Copy, cadmpeg_derive::New)]
pub struct StoredOperand<'a> {
    /// The source's kind of the operand.
    pub kind: &'a NonBlankString,
    /// The field of the record that holds the operand.
    pub field: Option<&'a NonBlankString>,
    /// The role that the field states.
    pub role: Option<u32>,
    /// The object index of the operand.
    pub index: Option<u32>,
    /// The id of the record that the operand names.
    pub record: Option<&'a str>,
}

impl StoredOperand<'_> {
    /// The name of the property `name` of the operand at `position`.
    #[must_use]
    pub fn property(position: usize, name: &str) -> String {
        format!("operand.{position}.{name}")
    }

    /// The operands of a native relation, in the order of its record: what
    /// `entity` finds for an operand, else a pick at `at` that carries what the
    /// record stores of it.
    pub fn operands<S: SketchSpace>(
        codec: &CodecId,
        at: &Anchor,
        operands: impl IntoIterator<Item = Self>,
        entity: impl Fn(&Self) -> Option<Operand<S>>,
    ) -> Vec<Operand<S>> {
        operands
            .into_iter()
            .map(|operand| {
                entity(&operand).unwrap_or_else(|| operand.unresolved(codec.clone(), at))
            })
            .collect()
    }

    /// The operand where no entity of its sketch states it: a pick that
    /// carries the record, else the object index, else the kind. The pick
    /// names no `within`: the sketch of the relation holds it, and no sketch
    /// depends on itself (§5.3).
    pub fn unresolved<S: SketchSpace>(&self, codec: CodecId, at: &Anchor) -> Operand<S> {
        let value = match (self.record.and_then(NonBlankString::new), self.index) {
            (Some(record), _) => NativeNameValue::Text(record),
            (None, Some(index)) => NativeNameValue::Integers(vec![i64::from(index)]),
            (None, None) => NativeNameValue::Text(self.kind.clone()),
        };
        let pick = Picked {
            native: Some(NativeName { codec, value }),
            ..Picked::new(PickTarget::Native { within: None })
        };
        Operand::Model(Box::new(Selection::new(
            at.clone(),
            Members::new(vec![pick]).map_or(Picks::Unread, Picks::Named),
        )))
    }

    /// What the record of a native relation stores beside its code and the
    /// records that it names: `texts`, the `words` that it has, and what
    /// `operands` store, each under its position.
    pub fn options<'t>(
        codec: &CodecId,
        operands: impl IntoIterator<Item = Self>,
        words: impl IntoIterator<Item = (&'static str, Option<u64>)>,
        texts: impl IntoIterator<Item = (&'t String, &'t String)>,
    ) -> NativeOptions {
        let named =
            |name: &str, value: Option<NativeOption>| CodecName::new(codec, name).zip(value);
        let texts = texts
            .into_iter()
            .filter_map(|(name, value)| named(name, Some(NativeOption::text(value))));
        let words = words
            .into_iter()
            .filter_map(|(name, value)| named(name, value.map(NativeOption::unsigned)));
        let operands = operands
            .into_iter()
            .enumerate()
            .flat_map(|(position, operand)| {
                let text =
                    |text: &NonBlankString| NativeOption::Text(Dimension::Literal(text.clone()));
                let integer = |value| NativeOption::Integer(Dimension::Literal(i64::from(value)));
                [
                    ("kind", Some(text(operand.kind))),
                    ("field", operand.field.map(text)),
                    ("role", operand.role.map(integer)),
                    ("index", operand.index.map(integer)),
                ]
                .into_iter()
                .filter_map(|(name, value)| named(&Self::property(position, name), value))
                .collect::<Vec<_>>()
            });
        texts.chain(words).chain(operands).collect()
    }
}

#[cfg(test)]
mod tests;
