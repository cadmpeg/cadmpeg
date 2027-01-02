// SPDX-License-Identifier: Apache-2.0
//! NURBS curves, surfaces, pole layouts, and knot invariants.

/// Quadratic circular, hyperbolic and parabolic arcs.
pub mod arc;
/// Homogeneous Bezier extraction and boundary certificates.
pub mod bezier;
mod border;
/// Rational control-polygon speed bounds.
pub mod bounds;
/// Crossings, direction, and area of planar curves.
pub mod crossings;
/// Exact cuts, degree elevation and joins on homogeneous poles.
pub mod homogeneous;
/// The surface between two curves.
pub mod ruled;
#[doc(hidden)]
pub mod sides;
/// The splines of the other solved curves.
pub mod solved;
/// Surfaces swept by a profile curve.
pub mod swept;

pub(super) mod admitted;

use crate::math::{Point2, Point3};
use crate::nodes::Go as _;
use crate::scalar::{FinitePoint2, FinitePoint3};
use crate::scalar::{FiniteReal, NonZeroReal};
use crate::scalar::{IncreasingParameterInterval, ParameterInterval};
use cadmpeg_derive::DeserializeName;
#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// The knots at index `degree` and at index `pole_count`, which bound the
/// domain of a NURBS carrier. `None` when the knot vector holds neither; the
/// pair is not checked to increase.
#[must_use]
pub fn nurbs_domain_knots(degree: u32, knots: &[f64], pole_count: usize) -> Option<[f64; 2]> {
    let degree = usize::try_from(degree).ok()?;
    Some([*knots.get(degree)?, *knots.get(pole_count)?])
}

/// Effective knot domain of a structurally evaluable NURBS curve.
pub fn nurbs_curve_parameter_domain(
    curve: &NurbsCurve,
) -> Option<crate::scalar::IncreasingParameterInterval> {
    nurbs_pcurve_parameter_domain(curve.degree(), curve.knots(), curve.pole_count())
}

/// Effective knot domain shared by model-space and parameter-space NURBS
/// carriers. The full knot vector contains multiplicity and extrapolation
/// knots; only the interval between the degree-th knot and the control-pole
/// count-th knot is evaluable.
pub fn nurbs_pcurve_parameter_domain(
    degree: u32,
    knots: &[f64],
    control_point_count: usize,
) -> Option<crate::scalar::IncreasingParameterInterval> {
    let degree = usize::try_from(degree).ok()?;
    if control_point_count <= degree
        || knots.len() < control_point_count.checked_add(degree)?.checked_add(1)?
    {
        return None;
    }
    let lower = *knots.get(degree)?;
    let upper = *knots.get(control_point_count)?;
    crate::scalar::IncreasingParameterInterval::new([lower, upper])
}

/// Non-empty knot spans `(offset, [start, end])` inside `knots[first..=last]`.
pub(crate) fn nonzero_knot_spans(
    knots: &[f64],
    first: usize,
    last: usize,
) -> Option<impl Iterator<Item = (usize, [f64; 2])> + '_> {
    Some(
        knots
            .get(first..=last)?
            .windows(2)
            .enumerate()
            .filter_map(|(offset, pair)| {
                (pair[0] < pair[1]).then_some((offset, [pair[0], pair[1]]))
            }),
    )
}

/// The knots of the spline of degree one that has its poles at `parameters`:
/// the parameters with both ends doubled.
#[must_use]
pub fn linear_knots(parameters: impl IntoIterator<Item = f64>) -> Vec<f64> {
    let parameters = parameters.into_iter();
    let mut knots = Vec::with_capacity(parameters.size_hint().0 + 2);
    for parameter in parameters {
        if knots.is_empty() {
            knots.push(parameter);
        }
        knots.push(parameter);
    }
    if let Some(&last) = knots.last() {
        knots.push(last);
    }
    knots
}

/// The [`linear_knots`] of `count` poles at their indexes.
#[must_use]
pub fn index_knots(count: usize) -> Vec<f64> {
    let next = |index: &f64| Some(index + 1.0);
    linear_knots(std::iter::successors(Some(0.0), next).take(count))
}

#[inline]
pub(super) fn is_negative_zero(value: f64) -> bool {
    value == 0.0 && value.is_sign_negative()
}

pub(super) fn knots_have_negative_zero(knots: &KnotVector) -> bool {
    knots.as_slice().iter().copied().any(is_negative_zero)
}

fn point3_has_negative_zero(point: FinitePoint3) -> bool {
    let p = point.get();
    is_negative_zero(p.x) || is_negative_zero(p.y) || is_negative_zero(p.z)
}

/// Knot values that are finite and non-decreasing.
///
/// A NURBS store admits its knots through [`Self::new`], so a reader holds
/// the guarantee and the raw values through [`Self::as_slice`] or deref.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::StructuralOrd)]
#[serde(transparent)]
#[derive(cadmpeg_derive::Identities)]
pub struct KnotVector(Vec<f64>);

impl KnotVector {
    /// Admit finite non-decreasing knot values.
    ///
    /// # Errors
    ///
    /// Refuses a non-finite knot, then a decreasing pair.
    pub fn new(knots: Vec<f64>) -> Result<Self, NurbsError> {
        build_raw_knots(knots, "")
    }

    /// Build a knot vector from finite values. Only their order is checked.
    pub fn from_finite_lanes(knots: Vec<FiniteReal>) -> Result<Self, NurbsError> {
        build_finite_knots(knots, "")
    }

    /// Move the admitted knot storage into its owner without copying it.
    pub fn into_values(self) -> Vec<f64> {
        self.0
    }

    /// Borrow the knot values.
    #[must_use]
    pub fn as_slice(&self) -> &[f64] {
        &self.0
    }

    pub(super) fn reverse_negated(&mut self) {
        crate::scalar::arithmetic::reverse_negated_knots(&mut self.0);
    }

    pub(super) fn reverse_reflected(&mut self, start: FiniteReal, end: FiniteReal) -> Option<()> {
        let reflect = |knot: f64| {
            FiniteReal::new(knot)
                .and_then(|knot| crate::scalar::reflect_parameter(knot, start, end))
                .map(FiniteReal::get)
        };
        for outer in [self.0.first(), self.0.last()].into_iter().flatten() {
            reflect(*outer)?;
        }
        self.0.reverse();
        for knot in &mut self.0 {
            *knot = reflect(*knot)?;
        }
        Some(())
    }

    /// The knot at `index`, absent past the last knot.
    #[must_use]
    pub fn finite_knot(&self, index: usize) -> Option<FiniteReal> {
        self.0.get(index).copied().and_then(FiniteReal::new)
    }

    /// The knots, in order.
    pub fn finite_knots(&self) -> impl DoubleEndedIterator<Item = FiniteReal> + '_ {
        self.0.iter().copied().filter_map(FiniteReal::new)
    }

    /// The interval between two knots, absent past the last knot or where
    /// `last` is before `first`.
    #[must_use]
    pub(crate) fn span(&self, first: usize, last: usize) -> Option<ParameterInterval> {
        (first <= last).then_some(())?;
        ParameterInterval::ordered(self.finite_knot(first)?, self.finite_knot(last)?)
    }

    /// The knot intervals of positive width between two knots.
    pub(crate) fn active_spans(
        &self,
        first: usize,
        last: usize,
    ) -> Option<Vec<IncreasingParameterInterval>> {
        Some(
            nonzero_knot_spans(&self.0, first, last)?
                .filter_map(|(_, pair)| IncreasingParameterInterval::new(pair))
                .collect(),
        )
    }
}

impl std::ops::Deref for KnotVector {
    type Target = [f64];
    fn deref(&self) -> &[f64] {
        &self.0
    }
}

impl<'a> IntoIterator for &'a KnotVector {
    type Item = &'a f64;
    type IntoIter = std::slice::Iter<'a, f64>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

mod knot_value_sealed {
    pub trait Sealed {}

    impl Sealed for Vec<f64> {}
    impl Sealed for Vec<crate::scalar::FiniteReal> {}
    impl Sealed for super::KnotVector {}
}

/// A raw or admitted knot lane passed into a NURBS constructor.
///
/// Only a raw vector or an admitted [`KnotVector`] can supply this lane.
pub trait KnotValue: knot_value_sealed::Sealed {
    /// Number of knots before cardinality validation.
    fn knot_count(&self) -> usize;
    /// Admit raw knots or keep an admitted knot vector.
    fn admit(self, prefix: &str) -> Result<KnotVector, NurbsError>;
}

impl KnotValue for Vec<f64> {
    fn knot_count(&self) -> usize {
        Vec::len(self)
    }

    fn admit(self, prefix: &str) -> Result<KnotVector, NurbsError> {
        build_raw_knots(self, prefix)
    }
}

impl KnotValue for Vec<FiniteReal> {
    fn knot_count(&self) -> usize {
        Vec::len(self)
    }

    fn admit(self, prefix: &str) -> Result<KnotVector, NurbsError> {
        build_finite_knots(self, prefix)
    }
}

impl KnotValue for KnotVector {
    fn knot_count(&self) -> usize {
        self.0.len()
    }

    fn admit(self, _prefix: &str) -> Result<KnotVector, NurbsError> {
        Ok(self)
    }
}

fn build_raw_knots(knots: Vec<f64>, prefix: &str) -> Result<KnotVector, NurbsError> {
    require_nondecreasing_knots(&knots, prefix)?;
    Ok(KnotVector(knots))
}

fn build_finite_knots(knots: Vec<FiniteReal>, prefix: &str) -> Result<KnotVector, NurbsError> {
    let values: Vec<f64> = knots.into_iter().map(FiniteReal::get).collect();
    require_knot_order(&values, prefix)?;
    Ok(KnotVector(values))
}

pub(super) fn admit_knots<K: KnotValue>(knots: K, prefix: &str) -> Result<KnotVector, NurbsError> {
    knots.admit(prefix)
}

/// Space metadata shared by 2D and 3D NURBS poles.
pub trait PoleSpace: Copy {
    /// Field name used in weight-lane refusal messages.
    const LANE_FIELD: &'static str;
    /// JSON Schema name for a weighted pole in this space.
    #[cfg(feature = "schema")]
    const WEIGHTED_SCHEMA_NAME: &'static str;
    /// JSON Schema description for a weighted pole in this space.
    #[cfg(feature = "schema")]
    const WEIGHTED_SCHEMA_DESCRIPTION: &'static str;
    /// JSON Schema description for a weighted pole position in this space.
    #[cfg(feature = "schema")]
    const WEIGHTED_POINT_DESCRIPTION: &'static str;
    /// JSON Schema name for a pole lane in this space.
    #[cfg(feature = "schema")]
    const POLES_SCHEMA_NAME: &'static str;
    /// JSON Schema description for a pole lane in this space.
    #[cfg(feature = "schema")]
    const POLES_SCHEMA_DESCRIPTION: &'static str;
    /// JSON Schema descriptions for the polynomial and rational arms.
    #[cfg(feature = "schema")]
    const POLES_ARM_DESCRIPTIONS: [&'static str; 2];
}

impl PoleSpace for Point3 {
    const LANE_FIELD: &'static str = "poles";
    #[cfg(feature = "schema")]
    const WEIGHTED_SCHEMA_NAME: &'static str = "WeightedPole3";
    #[cfg(feature = "schema")]
    const WEIGHTED_SCHEMA_DESCRIPTION: &'static str =
        "One rational pole in model space: its position and its weight.";
    #[cfg(feature = "schema")]
    const WEIGHTED_POINT_DESCRIPTION: &'static str = "Pole position in model space.";
    #[cfg(feature = "schema")]
    const POLES_SCHEMA_NAME: &'static str = "NurbsPoles3";
    #[cfg(feature = "schema")]
    const POLES_SCHEMA_DESCRIPTION: &'static str =
        "The poles of a NURBS curve, stating the curve's rational form.\n\nA rational pole carries its weight in its own row, so a weight list that\ndoes not cover the poles has no spelling, and \"the curve is polynomial\" has\nexactly one spelling.";
    #[cfg(feature = "schema")]
    const POLES_ARM_DESCRIPTIONS: [&'static str; 2] = [
        "A polynomial curve: its poles carry no weight.",
        "A rational curve: every pole carries its weight.",
    ];
}

impl PoleSpace for FinitePoint3 {
    const LANE_FIELD: &'static str = Point3::LANE_FIELD;
    #[cfg(feature = "schema")]
    const WEIGHTED_SCHEMA_NAME: &'static str = Point3::WEIGHTED_SCHEMA_NAME;
    #[cfg(feature = "schema")]
    const WEIGHTED_SCHEMA_DESCRIPTION: &'static str = Point3::WEIGHTED_SCHEMA_DESCRIPTION;
    #[cfg(feature = "schema")]
    const WEIGHTED_POINT_DESCRIPTION: &'static str = Point3::WEIGHTED_POINT_DESCRIPTION;
    #[cfg(feature = "schema")]
    const POLES_SCHEMA_NAME: &'static str = Point3::POLES_SCHEMA_NAME;
    #[cfg(feature = "schema")]
    const POLES_SCHEMA_DESCRIPTION: &'static str = Point3::POLES_SCHEMA_DESCRIPTION;
    #[cfg(feature = "schema")]
    const POLES_ARM_DESCRIPTIONS: [&'static str; 2] = Point3::POLES_ARM_DESCRIPTIONS;
}

impl PoleSpace for Point2 {
    const LANE_FIELD: &'static str = "pcurve poles";
    #[cfg(feature = "schema")]
    const WEIGHTED_SCHEMA_NAME: &'static str = "WeightedPole2";
    #[cfg(feature = "schema")]
    const WEIGHTED_SCHEMA_DESCRIPTION: &'static str =
        "One rational pole in parameter space: its position and its weight.";
    #[cfg(feature = "schema")]
    const WEIGHTED_POINT_DESCRIPTION: &'static str = "Pole position in parameter space.";
    #[cfg(feature = "schema")]
    const POLES_SCHEMA_NAME: &'static str = "PcurveNurbsPoles";
    #[cfg(feature = "schema")]
    const POLES_SCHEMA_DESCRIPTION: &'static str = "The poles of a parameter-space NURBS curve.";
    #[cfg(feature = "schema")]
    const POLES_ARM_DESCRIPTIONS: [&'static str; 2] = [
        "A polynomial pcurve: its poles carry no weight.",
        "A rational pcurve: every pole carries its weight.",
    ];
}

impl PoleSpace for FinitePoint2 {
    const LANE_FIELD: &'static str = Point2::LANE_FIELD;
    #[cfg(feature = "schema")]
    const WEIGHTED_SCHEMA_NAME: &'static str = Point2::WEIGHTED_SCHEMA_NAME;
    #[cfg(feature = "schema")]
    const WEIGHTED_SCHEMA_DESCRIPTION: &'static str = Point2::WEIGHTED_SCHEMA_DESCRIPTION;
    #[cfg(feature = "schema")]
    const WEIGHTED_POINT_DESCRIPTION: &'static str = Point2::WEIGHTED_POINT_DESCRIPTION;
    #[cfg(feature = "schema")]
    const POLES_SCHEMA_NAME: &'static str = Point2::POLES_SCHEMA_NAME;
    #[cfg(feature = "schema")]
    const POLES_SCHEMA_DESCRIPTION: &'static str = Point2::POLES_SCHEMA_DESCRIPTION;
    #[cfg(feature = "schema")]
    const POLES_ARM_DESCRIPTIONS: [&'static str; 2] = Point2::POLES_ARM_DESCRIPTIONS;
}

/// One rational pole: its position and its weight.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, cadmpeg_derive::StructuralOrd)]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct WeightedPole<P = Point3> {
    /// Pole position.
    pub point: P,
    /// Rational weight at this pole.
    pub weight: NonZeroReal,
}

#[cfg(feature = "schema")]
#[doc(hidden)]
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WeightedPoleSchema<P> {
    /// Pole position.
    pub point: P,
    /// Rational weight at this pole.
    pub weight: NonZeroReal,
}

#[cfg(feature = "schema")]
impl<P: PoleSpace + JsonSchema> JsonSchema for WeightedPole<P> {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        P::WEIGHTED_SCHEMA_NAME.into()
    }

    fn schema_id() -> std::borrow::Cow<'static, str> {
        format!("{}::{}", module_path!(), P::WEIGHTED_SCHEMA_NAME).into()
    }

    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        let mut schema = WeightedPoleSchema::<P>::json_schema(generator);
        schema.insert(
            "description".to_owned(),
            P::WEIGHTED_SCHEMA_DESCRIPTION.into(),
        );
        if let Some(point) = schema
            .get_mut("properties")
            .and_then(|props| props.get_mut("point"))
            .and_then(|field| field.as_object_mut())
        {
            point.insert(
                "description".to_owned(),
                P::WEIGHTED_POINT_DESCRIPTION.into(),
            );
        }
        schema
    }
}

/// One rational pole in model space: its position and its weight.
pub type WeightedPole3<P = Point3> = WeightedPole<P>;

/// The poles of a NURBS curve, stating the curve's rational form.
///
/// A rational pole carries its weight in its own row, so a weight list that
/// does not cover the poles has no spelling, and "the curve is polynomial" has
/// exactly one spelling.
#[derive(
    Debug,
    Clone,
    PartialEq,
    Serialize,
    cadmpeg_derive::DeserializeTagged,
    cadmpeg_derive::StructuralOrd,
)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub enum NurbsPoles<P = Point3> {
    /// A polynomial curve: its poles carry no weight.
    Polynomial {
        /// Poles in parameter order.
        points: Vec<P>,
    },
    /// A rational curve: every pole carries its weight.
    Rational {
        /// Pole rows in parameter order.
        points: Vec<WeightedPole<P>>,
    },
}

#[cfg(feature = "schema")]
#[doc(hidden)]
#[derive(JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum NurbsPolesSchema<P: PoleSpace + JsonSchema> {
    /// A polynomial curve: its poles carry no weight.
    Polynomial {
        /// Poles in parameter order.
        points: Vec<P>,
    },
    /// A rational curve: every pole carries its weight.
    Rational {
        /// Pole rows in parameter order.
        points: Vec<WeightedPole<P>>,
    },
}

#[cfg(feature = "schema")]
impl<P: PoleSpace + JsonSchema> JsonSchema for NurbsPoles<P> {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        P::POLES_SCHEMA_NAME.into()
    }

    fn schema_id() -> std::borrow::Cow<'static, str> {
        format!("{}::{}", module_path!(), P::POLES_SCHEMA_NAME).into()
    }

    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        let mut schema = NurbsPolesSchema::<P>::json_schema(generator);
        schema.insert("description".to_owned(), P::POLES_SCHEMA_DESCRIPTION.into());
        if let Some(arms) = schema.get_mut("oneOf").and_then(|v| v.as_array_mut()) {
            for (arm, desc) in arms.iter_mut().zip(P::POLES_ARM_DESCRIPTIONS) {
                if let Some(obj) = arm.as_object_mut() {
                    obj.insert("description".to_owned(), desc.into());
                }
            }
        }
        schema
    }
}

/// The poles of a model-space NURBS curve, stating the curve's rational form.
pub type NurbsPoles3<P = Point3> = NurbsPoles<P>;

pub(super) mod sealed {
    pub trait Sealed {}
    impl Sealed for super::Point3 {}
    impl Sealed for super::FinitePoint3 {}
    impl Sealed for crate::math::Point2 {}
    impl Sealed for crate::scalar::FinitePoint2 {}
    impl Sealed for f64 {}
    impl Sealed for crate::scalar::FiniteReal {}
    impl Sealed for crate::scalar::NonZeroReal {}
    impl<P: Sealed, S: Sealed> Sealed for (P, S) {}
}

/// A raw, finite, or admitted weight value passed into a NURBS lane builder.
pub trait WeightValue: sealed::Sealed + Copy {
    /// Admit a weight at `index` in `field`.
    fn admit(self, field: &str, index: usize) -> Result<NonZeroReal, NurbsError>;
}

fn check_weight(
    field: &str,
    index: usize,
    weight: f64,
    admitted: Option<NonZeroReal>,
) -> Result<NonZeroReal, NurbsError> {
    admitted.ok_or_else(|| NurbsError::UnusableWeight {
        field: field.to_owned(),
        index,
        weight,
    })
}

impl WeightValue for f64 {
    fn admit(self, field: &str, index: usize) -> Result<NonZeroReal, NurbsError> {
        check_weight(field, index, self, NonZeroReal::new(self))
    }
}

impl WeightValue for FiniteReal {
    fn admit(self, field: &str, index: usize) -> Result<NonZeroReal, NurbsError> {
        check_weight(field, index, self.get(), NonZeroReal::from_finite(self))
    }
}

impl WeightValue for NonZeroReal {
    fn admit(self, _field: &str, _index: usize) -> Result<NonZeroReal, NurbsError> {
        Ok(self)
    }
}

/// Generic container parameterized by its pole type.
pub trait PoleContainer<P> {
    /// The same container holding `Q` poles.
    type Mapped<Q>;

    /// Re-type an already admitted container without moving its elements.
    fn identity(self) -> Self::Mapped<P>;
}

impl<P> PoleContainer<P> for NurbsPoles<P> {
    type Mapped<Q> = NurbsPoles<Q>;

    fn identity(self) -> Self::Mapped<P> {
        self
    }
}

impl<P> PoleContainer<P> for NurbsPoleGrid<P> {
    type Mapped<Q> = NurbsPoleGrid<Q>;

    fn identity(self) -> Self::Mapped<P> {
        self
    }
}

/// A pole value a producer hands a NURBS store: a raw value, which the store
/// admits in its own refusal order, or an admitted value, which it keeps.
pub trait PoleValue<T>: sealed::Sealed + Copy {
    /// The admitted value, absent when a raw value is not finite.
    fn admit(self) -> Option<T>;

    /// Admit a pole container through its explicit conversion policy.
    /// An implementation may keep storage whose positions are already admitted.
    fn admit_poles<C: PoleContainer<Self>, E>(
        poles: C,
        convert: impl FnOnce(C) -> Result<C::Mapped<T>, E>,
    ) -> Result<C::Mapped<T>, E> {
        convert(poles)
    }
}

impl PoleValue<FinitePoint3> for Point3 {
    fn admit(self) -> Option<FinitePoint3> {
        FinitePoint3::new(self)
    }
}

impl PoleValue<FinitePoint3> for FinitePoint3 {
    fn admit(self) -> Option<FinitePoint3> {
        Some(self)
    }

    fn admit_poles<C: PoleContainer<Self>, E>(
        poles: C,
        _convert: impl FnOnce(C) -> Result<C::Mapped<FinitePoint3>, E>,
    ) -> Result<C::Mapped<FinitePoint3>, E> {
        Ok(poles.identity())
    }
}

impl PoleValue<FinitePoint2> for Point2 {
    fn admit(self) -> Option<FinitePoint2> {
        FinitePoint2::new(self)
    }
}

impl PoleValue<FinitePoint2> for FinitePoint2 {
    fn admit(self) -> Option<FinitePoint2> {
        Some(self)
    }

    fn admit_poles<C: PoleContainer<Self>, E>(
        poles: C,
        _convert: impl FnOnce(C) -> Result<C::Mapped<FinitePoint2>, E>,
    ) -> Result<C::Mapped<FinitePoint2>, E> {
        Ok(poles.identity())
    }
}

impl<P: PoleValue<FinitePoint2>, S: PoleValue<FiniteReal>> PoleValue<(FinitePoint2, FiniteReal)>
    for (P, S)
{
    fn admit(self) -> Option<(FinitePoint2, FiniteReal)> {
        self.0.admit().zip(self.1.admit())
    }
}

pub(super) fn map_pole_with<P: PoleValue<T>, T>(
    point: P,
    message: &'static str,
) -> Result<T, NurbsError> {
    point
        .admit()
        .ok_or_else(|| NurbsError::Structure(message.to_owned()))
}

pub(super) fn map_pole<P: PoleValue<T>, T>(point: P) -> Result<T, NurbsError> {
    map_pole_with(point, "control_points contains a non-finite point")
}

pub(super) fn pair_weights<P, W, T, E>(
    points: Vec<P>,
    weights: Vec<W>,
    mut row: impl FnMut(usize, P, W) -> Result<T, E>,
) -> Result<Vec<T>, E> {
    points
        .into_iter()
        .zip(weights)
        .enumerate()
        .map(|(index, (point, value))| row(index, point, value))
        .collect()
}

pub(super) fn pair_optional_weights<P, W: WeightValue, WP, Out>(
    items: Vec<P>,
    weights: Option<Vec<W>>,
    field: &str,
    polynomial: impl FnOnce(Vec<P>) -> Out,
    rational: impl FnOnce(Vec<WP>) -> Out,
    mut make_weighted: impl FnMut(P, NonZeroReal) -> WP,
) -> Result<Out, NurbsError> {
    let Some(weights) = weights else {
        return Ok(polynomial(items));
    };
    require_weight_lane(field, items.len(), weights.len())?;
    let paired = pair_weights(items, weights, |index, item, value| {
        Ok::<_, NurbsError>(make_weighted(item, value.admit(field, index)?))
    })?;
    Ok(rational(paired))
}

fn weighted_poles<P, W: WeightValue>(
    points: Vec<P>,
    weights: Vec<W>,
    field: &str,
) -> Result<Vec<WeightedPole<P>>, NurbsError> {
    pair_weights(points, weights, |index, point, value| {
        Ok(WeightedPole {
            point,
            weight: value.admit(field, index)?,
        })
    })
}

pub(super) trait PoleStorage<P> {
    fn for_each_point<E>(&self, map: impl FnMut(usize, P) -> Result<(), E>) -> Result<(), E>;
    fn for_each_point_mut<E>(
        &mut self,
        map: impl FnMut(usize, &mut P) -> Result<(), E>,
    ) -> Result<(), E>;
}

impl<P: Copy> PoleStorage<P> for NurbsPoles<P> {
    fn for_each_point<E>(&self, mut map: impl FnMut(usize, P) -> Result<(), E>) -> Result<(), E> {
        match self {
            Self::Polynomial { points } => points
                .iter()
                .copied()
                .enumerate()
                .try_for_each(|(i, p)| map(i, p)),
            Self::Rational { points } => points
                .iter()
                .enumerate()
                .try_for_each(|(i, pole)| map(i, pole.point)),
        }
    }

    fn for_each_point_mut<E>(
        &mut self,
        mut map: impl FnMut(usize, &mut P) -> Result<(), E>,
    ) -> Result<(), E> {
        self.points_mut()
            .enumerate()
            .try_for_each(|(i, p)| map(i, p))
    }
}

impl<P: Copy> PoleStorage<P> for NurbsPoleGrid<P> {
    fn for_each_point<E>(&self, mut map: impl FnMut(usize, P) -> Result<(), E>) -> Result<(), E> {
        match self {
            Self::Polynomial { rows } => rows
                .iter()
                .flatten()
                .copied()
                .enumerate()
                .try_for_each(|(i, p)| map(i, p)),
            Self::Rational { rows } => rows
                .iter()
                .flatten()
                .enumerate()
                .try_for_each(|(i, pole)| map(i, pole.point)),
        }
    }

    fn for_each_point_mut<E>(
        &mut self,
        mut map: impl FnMut(usize, &mut P) -> Result<(), E>,
    ) -> Result<(), E> {
        match self {
            Self::Polynomial { rows } => rows
                .iter_mut()
                .flatten()
                .enumerate()
                .try_for_each(|(i, p)| map(i, p)),
            Self::Rational { rows } => rows
                .iter_mut()
                .flatten()
                .enumerate()
                .try_for_each(|(i, pole)| map(i, &mut pole.point)),
        }
    }
}

fn map_weighted_poles<P, Q, E>(
    points: Vec<WeightedPole<P>>,
    point: &mut impl FnMut(P) -> Result<Q, E>,
) -> Result<Vec<WeightedPole<Q>>, E> {
    points
        .into_iter()
        .map(|pole| {
            Ok(WeightedPole {
                point: point(pole.point)?,
                weight: pole.weight,
            })
        })
        .collect()
}

impl<P: Copy> NurbsPoles<P> {
    fn to_raw_with<Q>(&self, map: impl FnMut(P) -> Q) -> NurbsPoles<Q> {
        let mut map = map;
        let Ok(raw) = self
            .clone()
            .try_map_points(|point| Ok::<_, std::convert::Infallible>(map(point)));
        raw
    }
}

impl NurbsPoles<FinitePoint3> {
    /// The poles with raw positions, for a reader that edits or writes them.
    #[must_use]
    pub fn to_raw(&self) -> NurbsPoles<Point3> {
        self.to_raw_with(FinitePoint3::get)
    }

    /// Raw pole positions in parameter order, for a reader that computes with
    /// or writes them.
    #[must_use]
    pub fn raw_points(&self) -> Vec<Point3> {
        self.points().into_iter().map(FinitePoint3::get).collect()
    }
}

impl NurbsPoles<FinitePoint2> {
    /// The poles with raw positions, for a reader that edits or writes them.
    #[must_use]
    pub fn to_raw(&self) -> NurbsPoles<Point2> {
        self.to_raw_with(FinitePoint2::get)
    }

    /// Raw pole positions in parameter order, for a reader that computes with
    /// or writes them.
    #[must_use]
    pub fn raw_points(&self) -> Vec<Point2> {
        self.points().into_iter().map(FinitePoint2::get).collect()
    }
}

impl<P> NurbsPoles<P> {
    pub(super) fn points_mut(&mut self) -> impl Iterator<Item = &mut P> {
        let (points, poles) = match self {
            Self::Polynomial { points } => (Some(points), None),
            Self::Rational { points } => (None, Some(points)),
        };
        let poles = poles.into_iter().flatten().map(|pole| &mut pole.point);
        points.into_iter().flatten().chain(poles)
    }

    fn pair_lanes<W: WeightValue>(
        points: Vec<P>,
        weights: Option<Vec<W>>,
        field: &str,
    ) -> Result<Self, NurbsError> {
        pair_optional_weights(
            points,
            weights,
            field,
            |points| Self::Polynomial { points },
            |points| Self::Rational { points },
            |point, weight| WeightedPole { point, weight },
        )
    }

    /// Count poles.
    #[must_use]
    pub fn count(&self) -> usize {
        match self {
            Self::Polynomial { points } => points.len(),
            Self::Rational { points } => points.len(),
        }
    }

    /// Rational weights in pole order, absent on a polynomial curve.
    #[must_use]
    pub(super) fn checked_weights(&self) -> Option<Vec<NonZeroReal>> {
        match self {
            Self::Polynomial { .. } => None,
            Self::Rational { points } => Some(points.iter().map(|pole| pole.weight).collect()),
        }
    }

    /// Rational weights in pole order, absent on a polynomial curve.
    #[must_use]
    pub fn weights(&self) -> Option<Vec<f64>> {
        self.checked_weights()
            .map(|weights| weights.into_iter().map(NonZeroReal::get).collect())
    }

    /// Reverse the pole order.
    pub fn reverse(&mut self) {
        match self {
            Self::Polynomial { points } => points.reverse(),
            Self::Rational { points } => points.reverse(),
        }
    }

    pub(super) fn try_map_points<Q, E>(
        self,
        mut point: impl FnMut(P) -> Result<Q, E>,
    ) -> Result<NurbsPoles<Q>, E> {
        Ok(match self {
            Self::Polynomial { points } => NurbsPoles::Polynomial {
                points: points.into_iter().map(point).collect::<Result<_, E>>()?,
            },
            Self::Rational { points } => NurbsPoles::Rational {
                points: map_weighted_poles(points, &mut point)?,
            },
        })
    }
}

impl<P: PoleSpace> NurbsPoles<P> {
    /// Pair a source's pole lane with its weight lane. A store admits the
    /// positions it is handed.
    ///
    /// A source that states poles and weights as two arrays pairs them here,
    /// once, at the decode boundary.
    ///
    /// # Errors
    ///
    /// Refuses a weight lane that does not cover the poles, naming both counts,
    /// and a weight that is zero or non-finite, naming its index.
    pub fn from_lanes(points: Vec<P>, weights: Option<Vec<f64>>) -> Result<Self, NurbsError> {
        Self::pair_lanes(points, weights, P::LANE_FIELD)
    }

    /// Pair poles with finite weights, checking only lane length and nonzero weights.
    pub fn from_finite_lanes(
        points: Vec<P>,
        weights: Option<Vec<FiniteReal>>,
    ) -> Result<Self, NurbsError> {
        Self::pair_lanes(points, weights, P::LANE_FIELD)
    }

    /// Pair a pole lane with an admitted weight lane. The weight type states
    /// the weight contract; a store admits the positions it is handed.
    ///
    /// # Errors
    ///
    /// Refuses a weight lane that does not cover the poles, naming both
    /// counts.
    pub fn from_checked_lanes(
        points: Vec<P>,
        weights: Option<Vec<NonZeroReal>>,
    ) -> Result<Self, NurbsError> {
        Self::pair_lanes(points, weights, P::LANE_FIELD)
    }
}

impl<P: Copy> NurbsPoles<P> {
    /// One borrowed pole position in parameter order.
    #[must_use]
    pub fn point_at(&self, index: usize) -> Option<P> {
        match self {
            Self::Polynomial { points } => points.get(index).copied(),
            Self::Rational { points } => points.get(index).map(|pole| pole.point),
        }
    }

    /// One rational weight, absent for a polynomial curve or invalid index.
    #[must_use]
    pub fn weight_at(&self, index: usize) -> Option<f64> {
        match self {
            Self::Polynomial { .. } => None,
            Self::Rational { points } => points.get(index).map(|pole| pole.weight.get()),
        }
    }

    /// Pole positions in parameter order.
    #[must_use]
    pub fn points(&self) -> Vec<P> {
        match self {
            Self::Polynomial { points } => points.clone(),
            Self::Rational { points } => points.iter().map(|pole| pole.point).collect(),
        }
    }
}

/// The control grid of a NURBS surface, stating the surface's rational form.
///
/// A rational pole carries its weight in its own row, so a weight grid that
/// does not cover the pole grid has no spelling.
///
/// Transposition requires admission as a [`NurbsSurface`].
///
/// ```compile_fail
/// use cadmpeg_ir::geometry::nurbs::NurbsPoleGrid;
/// let mut grid = NurbsPoleGrid::Polynomial { rows: Vec::new() };
/// grid.transpose();
/// ```
#[derive(
    Debug,
    Clone,
    PartialEq,
    Serialize,
    cadmpeg_derive::DeserializeTagged,
    cadmpeg_derive::StructuralOrd,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "schema", schemars(bound = "P: PoleSpace + JsonSchema"))]
#[serde(tag = "kind", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub enum NurbsPoleGrid<P = Point3> {
    /// A polynomial surface: its poles carry no weight.
    Polynomial {
        /// Control grid rows: `rows[i][j]` is pole `(i, j)`.
        rows: Vec<Vec<P>>,
    },
    /// A rational surface: every pole carries its weight.
    Rational {
        /// Control grid rows: `rows[i][j]` is pole `(i, j)`.
        rows: Vec<Vec<WeightedPole3<P>>>,
    },
}

pub(crate) fn pair_curve_lanes<P, W: WeightValue>(
    points: Vec<P>,
    weights: Option<Vec<W>>,
    field: &str,
) -> Result<NurbsPoles<P>, NurbsError> {
    NurbsPoles::pair_lanes(points, weights, field)
}

fn pair_grid_lanes<P, W: WeightValue>(
    rows: Vec<Vec<P>>,
    weights: Option<Vec<Vec<W>>>,
) -> Result<NurbsPoleGrid<P>, NurbsError> {
    let Some(weights) = weights else {
        return Ok(NurbsPoleGrid::Polynomial { rows });
    };
    require_weight_lane("pole grid", rows.len(), weights.len())?;
    let mut output = Vec::new();
    for (row, weights) in rows.into_iter().zip(weights) {
        require_weight_lane("pole grid row", row.len(), weights.len())?;
        output.push(weighted_poles(row, weights, "pole grid row")?);
    }
    Ok(NurbsPoleGrid::Rational { rows: output })
}

impl NurbsPoleGrid<FinitePoint3> {
    /// The grid with raw positions, for a reader that edits or writes them.
    #[must_use]
    pub fn to_raw(&self) -> NurbsPoleGrid {
        let Ok(raw) = self
            .clone()
            .try_map_points(|point| Ok::<_, std::convert::Infallible>(point.get()));
        raw
    }

    /// Raw pole positions as grid rows, for a reader that computes with or
    /// writes them.
    #[must_use]
    pub fn raw_points(&self) -> Vec<Vec<Point3>> {
        self.points()
            .into_iter()
            .map(|row| row.into_iter().map(FinitePoint3::get).collect())
            .collect()
    }
}

impl<P> NurbsPoleGrid<P> {
    fn from_weight_lanes<W: WeightValue>(
        rows: Vec<Vec<P>>,
        weights: Option<Vec<Vec<W>>>,
    ) -> Result<Self, NurbsError> {
        pair_grid_lanes(rows, weights)
    }

    /// Pair a source's pole grid with its weight grid. A store admits the
    /// positions it is handed.
    ///
    /// # Errors
    ///
    /// Refuses a weight grid that does not cover the pole grid, row count or
    /// row width, naming both counts, and a weight that is zero or non-finite,
    /// naming its index within its row.
    pub fn from_lanes(
        rows: Vec<Vec<P>>,
        weights: Option<Vec<Vec<f64>>>,
    ) -> Result<Self, NurbsError> {
        Self::from_weight_lanes(rows, weights)
    }

    /// Pair a pole grid with finite weights, checking grid shape and nonzero weights.
    pub fn from_finite_lanes(
        rows: Vec<Vec<P>>,
        weights: Option<Vec<Vec<FiniteReal>>>,
    ) -> Result<Self, NurbsError> {
        Self::from_weight_lanes(rows, weights)
    }

    /// Pair a pole grid with an admitted weight grid. The weight type states
    /// the weight contract; a store admits the positions it is handed.
    ///
    /// # Errors
    ///
    /// Refuses a weight grid that does not cover the pole grid, row count or
    /// row width, naming both counts.
    pub fn from_checked_lanes(
        rows: Vec<Vec<P>>,
        weights: Option<Vec<Vec<NonZeroReal>>>,
    ) -> Result<Self, NurbsError> {
        Self::from_weight_lanes(rows, weights)
    }

    /// Number of grid rows, the pole count along u.
    #[must_use]
    pub fn u_count(&self) -> usize {
        match self {
            Self::Polynomial { rows } => rows.len(),
            Self::Rational { rows } => rows.len(),
        }
    }

    /// Length of the first grid row, the pole count along v.
    #[must_use]
    pub fn v_count(&self) -> usize {
        match self {
            Self::Polynomial { rows } => rows.first().map_or(0, Vec::len),
            Self::Rational { rows } => rows.first().map_or(0, Vec::len),
        }
    }

    /// Rational weight rows, absent on a polynomial surface.
    #[must_use]
    pub fn weights(&self) -> Option<Vec<Vec<f64>>> {
        match self {
            Self::Polynomial { .. } => None,
            Self::Rational { rows } => Some(
                rows.iter()
                    .map(|row| row.iter().map(|pole| pole.weight.get()).collect())
                    .collect(),
            ),
        }
    }

    fn try_map_points<Q, E>(
        self,
        mut point: impl FnMut(P) -> Result<Q, E>,
    ) -> Result<NurbsPoleGrid<Q>, E> {
        Ok(match self {
            Self::Polynomial { rows } => NurbsPoleGrid::Polynomial {
                rows: rows
                    .into_iter()
                    .map(|row| row.into_iter().map(&mut point).collect())
                    .collect::<Result<_, E>>()?,
            },
            Self::Rational { rows } => NurbsPoleGrid::Rational {
                rows: rows
                    .into_iter()
                    .map(|row| map_weighted_poles(row, &mut point))
                    .collect::<Result<_, E>>()?,
            },
        })
    }
}

impl<P: Copy> NurbsPoleGrid<P> {
    /// Pole positions as grid rows.
    #[must_use]
    pub fn points(&self) -> Vec<Vec<P>> {
        match self {
            Self::Polynomial { rows } => rows.clone(),
            Self::Rational { rows } => rows
                .iter()
                .map(|row| row.iter().map(|pole| pole.point).collect())
                .collect(),
        }
    }
}

/// A tensor-product NURBS surface.
///
/// The control grid is stored as rows: the outer index is u, the inner index
/// is v, so the grid states both pole counts. `weights == None` denotes a
/// non-rational surface.
#[derive(Clone, cadmpeg_derive::StructuralOrd, cadmpeg_derive::Identities)]
#[identities(none)]
pub struct NurbsSurface {
    inner: Arc<NurbsSurfaceInner>,
}

/// A tensor-product NURBS surface.
///
/// The control grid is stored as rows: the outer index is u, the inner index
/// is v, so the grid states both pole counts. `weights == None` denotes a
/// non-rational surface.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::StructuralOrd)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
struct NurbsSurfaceInner {
    /// Degree in the u parametric direction.
    u_degree: u32,
    /// Degree in the v parametric direction.
    v_degree: u32,
    /// Full knot vector in u.
    #[cfg_attr(feature = "schema", schemars(with = "Vec<f64>"))]
    u_knots: KnotVector,
    /// Full knot vector in v.
    #[cfg_attr(feature = "schema", schemars(with = "Vec<f64>"))]
    v_knots: KnotVector,
    /// Control grid rows, with the surface's rational form.
    #[cfg_attr(feature = "schema", schemars(with = "NurbsPoleGrid"))]
    poles: NurbsPoleGrid<FinitePoint3>,
    /// Whether the carrier's oriented normal is opposite `Pu × Pv`.
    normal_reversed: bool,
    /// Whether the surface is periodic in u.
    u_periodic: bool,
    /// Whether the surface is periodic in v.
    v_periodic: bool,
    /// Fit tolerance of the source approximation cache, in model length units.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cache_fit_tolerance: Option<super::legacy_cache::FitTolerance>,
}

impl std::fmt::Debug for NurbsSurface {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NurbsSurface")
            .field("u_degree", &self.inner.u_degree)
            .field("v_degree", &self.inner.v_degree)
            .field("u_knots", &self.inner.u_knots)
            .field("v_knots", &self.inner.v_knots)
            .field("poles", &self.inner.poles)
            .field("normal_reversed", &self.inner.normal_reversed)
            .field("u_periodic", &self.inner.u_periodic)
            .field("v_periodic", &self.inner.v_periodic)
            .field("cache_fit_tolerance", &self.inner.cache_fit_tolerance)
            .finish()
    }
}

impl PartialEq for NurbsSurface {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner) || *self.inner == *other.inner
    }
}

impl Serialize for NurbsSurface {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        NurbsSurfaceInner::serialize(&self.inner, serializer)
    }
}

#[cfg(feature = "schema")]
impl JsonSchema for NurbsSurface {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "NurbsSurface".into()
    }

    fn schema_id() -> std::borrow::Cow<'static, str> {
        concat!(module_path!(), "::NurbsSurface").into()
    }

    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        NurbsSurfaceInner::json_schema(generator)
    }
}

impl NurbsSurfaceInner {
    fn has_negative_zero(&self) -> bool {
        knots_have_negative_zero(&self.u_knots)
            || knots_have_negative_zero(&self.v_knots)
            || self
                .cache_fit_tolerance
                .is_some_and(|tol| is_negative_zero(tol.get()))
            || match &self.poles {
                NurbsPoleGrid::Polynomial { rows } => {
                    rows.iter().flatten().copied().any(point3_has_negative_zero)
                }
                NurbsPoleGrid::Rational { rows } => rows.iter().flatten().any(|pole| {
                    point3_has_negative_zero(pole.point) || is_negative_zero(pole.weight.get())
                }),
            }
    }
}

impl crate::nodes::Nodes for NurbsSurface {
    fn fields<Visitor: crate::nodes::Visit>(&mut self, visit: &mut Visitor) {
        if self.inner.has_negative_zero() {
            let inner = Arc::make_mut(&mut self.inner);
            crate::nodes::Nodes::nodes(&mut inner.u_knots, visit);
            crate::nodes::Nodes::nodes(&mut inner.v_knots, visit);
            crate::nodes::Nodes::nodes(&mut inner.poles, visit);
            crate::nodes::Nodes::nodes(&mut inner.cache_fit_tolerance, visit);
        }
    }

    fn look_fields<Looker: crate::nodes::Look>(&self, look: &mut Looker) {
        crate::nodes::Nodes::look(&self.inner.u_knots, look);
        crate::nodes::Nodes::look(&self.inner.v_knots, look);
        crate::nodes::Nodes::look(&self.inner.poles, look);
        crate::nodes::Nodes::look(&self.inner.cache_fit_tolerance, look);
    }
}

/// Polynomial tensor-product B-spline surface with a rectangular control grid.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(try_from = "BsplineSurfaceWire")]
#[derive(cadmpeg_derive::Identities)]
pub struct BsplineSurface {
    u_degree: u32,
    v_degree: u32,
    #[cfg_attr(feature = "schema", schemars(with = "Vec<f64>"))]
    u_knots: KnotVector,
    #[cfg_attr(feature = "schema", schemars(with = "Vec<f64>"))]
    v_knots: KnotVector,
    #[cfg_attr(feature = "schema", schemars(with = "Vec<Vec<Point3>>"))]
    control_points: Vec<Vec<FinitePoint3>>,
}

#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
struct BsplineSurfaceWire {
    u_degree: u32,
    v_degree: u32,
    u_knots: Vec<f64>,
    v_knots: Vec<f64>,
    control_points: Vec<Vec<Point3>>,
}

impl TryFrom<BsplineSurfaceWire> for BsplineSurface {
    type Error = NurbsError;

    fn try_from(wire: BsplineSurfaceWire) -> Result<Self, Self::Error> {
        Self::new(
            wire.u_degree,
            wire.v_degree,
            wire.u_knots,
            wire.v_knots,
            wire.control_points,
        )
    }
}

impl BsplineSurface {
    /// Build a rectangular grid with full knot vectors for both parameters.
    pub fn new(
        u_degree: u32,
        v_degree: u32,
        u_knots: Vec<f64>,
        v_knots: Vec<f64>,
        control_points: Vec<Vec<Point3>>,
    ) -> Result<Self, NurbsError> {
        let u_count = control_points.len();
        let v_count = control_points.first().map_or(0, Vec::len);
        let u_knots = bspline_axis_knots("u", "u_knots", u_degree, u_count, u_knots)?;
        let v_knots = bspline_axis_knots("v", "v_knots", v_degree, v_count, v_knots)?;
        require_rectangular_grid("control_points", &control_points)?;
        let control_points = control_points
            .into_iter()
            .map(|row| {
                row.into_iter()
                    .map(map_pole)
                    .collect::<Result<Vec<_>, NurbsError>>()
            })
            .collect::<Result<Vec<_>, NurbsError>>()?;
        Ok(BsplineSurface {
            u_degree,
            v_degree,
            u_knots,
            v_knots,
            control_points,
        })
    }

    /// Degree in the first parameter.
    pub const fn u_degree(&self) -> u32 {
        self.u_degree
    }

    /// Degree in the second parameter.
    pub const fn v_degree(&self) -> u32 {
        self.v_degree
    }

    /// Map every pole position in row-major order, or change nothing.
    ///
    /// `map` receives each pole's row-major index and position. The first
    /// refusal returns before any pole changes; otherwise `map` runs again for
    /// every pole and the results are written in place. Nothing is allocated.
    pub fn try_map_control_points<E>(
        &mut self,
        map: impl Fn(usize, FinitePoint3) -> Result<FinitePoint3, E>,
    ) -> Result<(), E> {
        for (index, point) in self.control_points.iter().flatten().copied().enumerate() {
            map(index, point)?;
        }
        for (index, point) in self.control_points.iter_mut().flatten().enumerate() {
            *point = map(index, *point)?;
        }
        Ok(())
    }
}
fn bspline_axis_knots(
    axis: &str,
    knot_field: &str,
    degree: u32,
    count: usize,
    knots: Vec<f64>,
) -> Result<KnotVector, NurbsError> {
    if count <= cadmpeg_core::decode::index_from_u32(degree) {
        return Err(NurbsError::Structure(format!(
            "control_points {axis} count must exceed degree {degree}, found {count}"
        )));
    }
    require_length(
        knot_field,
        knots.len(),
        checked_knot_count(axis, count, degree)?,
    )?;
    build_raw_knots(knots, "")
}

/// Structural error in a NURBS knot or pole carrier.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum NurbsError {
    /// A source stated a weight lane that does not cover its pole lane.
    #[error("{field}: {poles} pole(s) against {weights} weight(s)")]
    WeightLaneLength {
        /// The carrier field the lanes belong to.
        field: String,
        /// Poles the source stated.
        poles: usize,
        /// Weights the source stated.
        weights: usize,
    },
    /// A source stated a weight no pole can carry.
    #[error("{field}: weight {weight} at index {index} is not a usable weight")]
    UnusableWeight {
        /// The carrier field the weight belongs to.
        field: String,
        /// Position of the weight in the lane the source stated.
        index: usize,
        /// The refused weight.
        weight: f64,
    },
    /// A source stated a pole coordinate that is not finite.
    #[error("{field}: pole {index} is not finite")]
    NonFinitePole {
        /// The carrier field the pole belongs to.
        field: String,
        /// Position of the pole in the lane the source stated.
        index: usize,
    },
    /// A knot vector, degree, grid or coordinate the carrier cannot state.
    #[error("{0}")]
    Structure(String),
    /// An edit closure refused the value it was given, stating its own reason.
    #[error("{0}")]
    EditRefused(String),
}

impl From<NurbsError> for cadmpeg_core::CodecError {
    fn from(error: NurbsError) -> Self {
        Self::Malformed(error.to_string())
    }
}

fn checked_knot_count(field: &str, pole_count: usize, degree: u32) -> Result<usize, NurbsError> {
    let Ok(degree) = usize::try_from(degree) else {
        return Err(NurbsError::Structure(format!(
            "{field} knot count overflows usize"
        )));
    };
    match pole_count
        .checked_add(degree)
        .and_then(|count| count.checked_add(1))
    {
        Some(count) => Ok(count),
        None => Err(NurbsError::Structure(format!(
            "{field} knot count overflows usize"
        ))),
    }
}

fn require_rectangular_grid<T>(field: &str, rows: &[Vec<T>]) -> Result<(), NurbsError> {
    let width = rows.first().map_or(0, Vec::len);
    for row in rows {
        if row.len() != width {
            return Err(NurbsError::Structure(format!(
                "{field} row must contain {width} values, found {}",
                row.len(),
            )));
        }
    }
    Ok(())
}

fn require_length(field: &str, actual: usize, expected: usize) -> Result<(), NurbsError> {
    if actual == expected {
        Ok(())
    } else {
        Err(NurbsError::Structure(format!(
            "{field} must contain {expected} values, found {actual}"
        )))
    }
}

pub(super) fn require_weight_lane(
    field: &str,
    poles: usize,
    weights: usize,
) -> Result<(), NurbsError> {
    if poles == weights {
        Ok(())
    } else {
        Err(NurbsError::WeightLaneLength {
            field: field.to_owned(),
            poles,
            weights,
        })
    }
}

pub(crate) fn admit_weight(
    field: &str,
    index: usize,
    weight: f64,
) -> Result<NonZeroReal, NurbsError> {
    WeightValue::admit(weight, field, index)
}

fn require_finite_scalars(prefix: &str, values: &[f64]) -> Result<(), NurbsError> {
    for value in values {
        if !value.is_finite() {
            return Err(NurbsError::Structure(format!(
                "{prefix}knots contains a non-finite value"
            )));
        }
    }
    Ok(())
}

fn require_knot_order(knots: &[f64], prefix: &str) -> Result<(), NurbsError> {
    if knots_ordered(knots, true) {
        Ok(())
    } else {
        Err(NurbsError::Structure(format!(
            "{prefix}knots must be non-decreasing"
        )))
    }
}

fn require_nondecreasing_knots(knots: &[f64], prefix: &str) -> Result<(), NurbsError> {
    require_finite_scalars(prefix, knots)?;
    require_knot_order(knots, prefix)
}

pub(super) fn require_curve_cardinality(
    degree: u32,
    knot_count: usize,
    pole_count: usize,
    point_field: &str,
) -> Result<(), NurbsError> {
    if u64::try_from(pole_count).is_ok_and(|count| count <= u64::from(degree)) {
        return Err(NurbsError::Structure(format!(
            "{point_field} must contain more than degree {degree} poles, found {pole_count}"
        )));
    }
    require_length(
        "knots",
        knot_count,
        checked_knot_count("curve", pole_count, degree)?,
    )
}

pub(super) fn validate_curve_header(
    degree: u32,
    knot_count: usize,
    pole_count: usize,
    point_field: &str,
    zero_degree_error: Option<&'static str>,
) -> Result<(), NurbsError> {
    require_curve_cardinality(degree, knot_count, pole_count, point_field)?;
    if degree == 0 {
        if let Some(message) = zero_degree_error {
            return Err(NurbsError::Structure(message.to_owned()));
        }
    }
    Ok(())
}

/// One parameter axis of a tensor-product NURBS surface.
///
/// A degree, its knot vector and its periodicity are one statement about one
/// axis: the knot count a source may state depends on the degree, and the
/// periodicity describes that same knot vector. They travel together.
#[derive(Debug, Clone, PartialEq)]
pub struct NurbsSurfaceAxis<K = Vec<f64>> {
    degree: u32,
    knots: K,
    periodic: bool,
}

impl<K> NurbsSurfaceAxis<K> {
    /// One axis of a surface: its degree, its knot vector and its periodicity.
    #[must_use]
    pub const fn new(degree: u32, knots: K, periodic: bool) -> Self {
        Self {
            degree,
            knots,
            periodic,
        }
    }
}

/// The pole grid and weight grid a source states for one NURBS surface.
///
/// A weight grid covers the pole grid it belongs to, so the two are one
/// statement and are paired once, at the decode boundary. A source states raw
/// lanes; a producer that holds admitted positions and weights states the
/// `FinitePoint3` and `NonZeroReal` lanes.
#[derive(Debug, Clone, PartialEq)]
pub struct NurbsSurfaceLanes<P = Point3, W = f64> {
    control_points: Vec<Vec<P>>,
    weights: Option<Vec<Vec<W>>>,
}

impl<P, W> NurbsSurfaceLanes<P, W> {
    /// The pole grid a source states, with its weight grid when it is
    /// rational.
    #[must_use]
    pub const fn new(control_points: Vec<Vec<P>>, weights: Option<Vec<Vec<W>>>) -> Self {
        Self {
            control_points,
            weights,
        }
    }
}
fn require_surface_shape<P>(
    u_degree: u32,
    u_knots: usize,
    v_degree: u32,
    v_knots: usize,
    poles: &NurbsPoleGrid<P>,
) -> Result<(), NurbsError> {
    let u_count = poles.u_count();
    let v_count = poles.v_count();
    if u64::try_from(u_count).is_ok_and(|count| count <= u64::from(u_degree)) {
        return Err(NurbsError::Structure(format!(
            "u_count must exceed u_degree {u_degree}, found {u_count}"
        )));
    }
    if u64::try_from(v_count).is_ok_and(|count| count <= u64::from(v_degree)) {
        return Err(NurbsError::Structure(format!(
            "v_count must exceed v_degree {v_degree}, found {v_count}"
        )));
    }
    require_length(
        "u_knots",
        u_knots,
        checked_knot_count("u", u_count, u_degree)?,
    )?;
    require_length(
        "v_knots",
        v_knots,
        checked_knot_count("v", v_count, v_degree)?,
    )?;
    match poles {
        NurbsPoleGrid::Polynomial { rows } => {
            require_rectangular_grid("control_points", rows)?;
        }
        NurbsPoleGrid::Rational { rows } => {
            require_rectangular_grid("control_points", rows)?;
        }
    }
    Ok(())
}

impl NurbsSurface {
    /// Build a tensor-product NURBS surface with consistent cardinalities.
    ///
    /// Raw pole positions are admitted; admitted positions are kept, so a
    /// producer that holds them tests only the grid's cross-field conditions.
    ///
    /// # Errors
    ///
    /// Refuses a pole count that does not exceed its degree, a knot count that
    /// does not follow from the degree and the pole count, a ragged grid, a
    /// non-finite raw pole coordinate and then a non-finite or decreasing
    /// knot.
    pub fn new<P: PoleValue<FinitePoint3>, U: KnotValue, V: KnotValue>(
        u: NurbsSurfaceAxis<U>,
        v: NurbsSurfaceAxis<V>,
        poles: NurbsPoleGrid<P>,
        normal_reversed: bool,
    ) -> Result<Self, NurbsError> {
        let NurbsSurfaceAxis {
            degree: u_degree,
            knots: u_knots,
            periodic: u_periodic,
        } = u;
        let NurbsSurfaceAxis {
            degree: v_degree,
            knots: v_knots,
            periodic: v_periodic,
        } = v;
        require_surface_shape(
            u_degree,
            u_knots.knot_count(),
            v_degree,
            v_knots.knot_count(),
            &poles,
        )?;
        let poles = P::admit_poles(poles, |poles| poles.try_map_points(map_pole))?;
        let u_knots = admit_knots(u_knots, "u_")?;
        let v_knots = admit_knots(v_knots, "v_")?;
        Ok(NurbsSurface {
            inner: Arc::new(NurbsSurfaceInner {
                u_degree,
                v_degree,
                u_knots,
                v_knots,
                poles,
                normal_reversed,
                u_periodic,
                v_periodic,
                cache_fit_tolerance: None,
            }),
        })
    }

    /// Fit tolerance of the source approximation cache.
    pub fn cache_fit_tolerance(&self) -> Option<super::legacy_cache::FitTolerance> {
        self.inner.cache_fit_tolerance
    }

    /// Retain the fit tolerance of the source approximation cache.
    pub fn set_cache_fit_tolerance(
        &mut self,
        tolerance: Option<super::legacy_cache::FitTolerance>,
    ) {
        if self.inner.cache_fit_tolerance != tolerance {
            Arc::make_mut(&mut self.inner).cache_fit_tolerance = tolerance;
        }
    }

    /// Degree in the u parametric direction.
    pub fn u_degree(&self) -> u32 {
        self.inner.u_degree
    }

    /// Degree in the v parametric direction.
    pub fn v_degree(&self) -> u32 {
        self.inner.v_degree
    }

    /// Full knot vector in u.
    pub fn u_knots(&self) -> &KnotVector {
        &self.inner.u_knots
    }

    /// Full knot vector in v.
    pub fn v_knots(&self) -> &KnotVector {
        &self.inner.v_knots
    }

    /// Number of control points along u, the number of grid rows.
    pub fn u_count(&self) -> usize {
        self.inner.poles.u_count()
    }

    /// Number of control points along v, the length of every grid row.
    pub fn v_count(&self) -> usize {
        self.inner.poles.v_count()
    }

    fn from_weight_lanes<P: PoleValue<FinitePoint3>, W: WeightValue, U: KnotValue, V: KnotValue>(
        u: NurbsSurfaceAxis<U>,
        v: NurbsSurfaceAxis<V>,
        lanes: NurbsSurfaceLanes<P, W>,
        normal_reversed: bool,
    ) -> Result<Self, NurbsError> {
        let poles = pair_grid_lanes(lanes.control_points, lanes.weights)?;
        NurbsSurface::new(u, v, poles, normal_reversed)
    }

    /// Pair raw pole and weight grids, then build the surface.
    pub fn from_lanes<P: PoleValue<FinitePoint3>, U: KnotValue, V: KnotValue>(
        u: NurbsSurfaceAxis<U>,
        v: NurbsSurfaceAxis<V>,
        lanes: NurbsSurfaceLanes<P>,
        normal_reversed: bool,
    ) -> Result<Self, NurbsError> {
        Self::from_weight_lanes(u, v, lanes, normal_reversed)
    }

    /// Build from finite knots, poles, and weights. Only relationships and
    /// the nonzero weight condition are checked.
    pub fn from_finite_lanes(
        u: NurbsSurfaceAxis<Vec<FiniteReal>>,
        v: NurbsSurfaceAxis<Vec<FiniteReal>>,
        lanes: NurbsSurfaceLanes<FinitePoint3, FiniteReal>,
        normal_reversed: bool,
    ) -> Result<Self, NurbsError> {
        Self::from_weight_lanes(u, v, lanes, normal_reversed)
    }

    /// Build a NURBS surface from knot axes, a pole grid and an admitted weight grid.
    /// Admitted knot vectors are kept; raw knots are admitted by [`Self::new`].
    ///
    /// # Errors
    ///
    /// Refuses a weight grid that does not cover its pole grid, invalid
    /// cardinalities, a non-finite raw pole coordinate, or a non-finite or
    /// decreasing raw knot.
    pub fn from_checked_lanes<P: PoleValue<FinitePoint3>, U: KnotValue, V: KnotValue>(
        u: NurbsSurfaceAxis<U>,
        v: NurbsSurfaceAxis<V>,
        lanes: NurbsSurfaceLanes<P, NonZeroReal>,
        normal_reversed: bool,
    ) -> Result<Self, NurbsError> {
        Self::from_weight_lanes(u, v, lanes, normal_reversed)
    }

    /// Control grid rows, with the surface's rational form and admitted
    /// positions.
    pub fn pole_grid(&self) -> &NurbsPoleGrid<FinitePoint3> {
        &self.inner.poles
    }

    /// Control-point rows, outer index u and inner index v.
    #[must_use]
    pub fn control_grid(&self) -> Vec<Vec<FinitePoint3>> {
        self.inner.poles.points()
    }

    /// Control points in u-major order.
    #[must_use]
    pub fn poles(&self) -> Vec<FinitePoint3> {
        self.control_grid().into_iter().flatten().collect()
    }

    /// Pole at grid position `(u, v)`.
    #[must_use]
    pub fn pole(&self, u: usize, v: usize) -> Option<FinitePoint3> {
        match &self.inner.poles {
            NurbsPoleGrid::Polynomial { rows } => rows.get(u)?.get(v).copied(),
            NurbsPoleGrid::Rational { rows } => rows.get(u)?.get(v).map(|pole| pole.point),
        }
    }

    /// The abscissae of the pole nearest `point`: along each direction, the mean of
    /// the knots inside the support of the pole. The surface stays close to its
    /// poles, so they are a start for a nearest-point search.
    #[must_use]
    pub fn nearest_pole_parameters(&self, point: Point3) -> Option<Point2> {
        let mut nearest: Option<(f64, [usize; 2])> = None;
        for u in 0..self.u_count() {
            for v in 0..self.v_count() {
                let distance = self.pole(u, v)?.get().distance(point);
                if nearest.is_none_or(|(least, _)| distance < least) {
                    nearest = Some((distance, [u, v]));
                }
            }
        }
        let [u, v] = nearest?.1;
        Some(Point2::new(
            pole_abscissa(self.u_knots(), self.u_degree(), u)?,
            pole_abscissa(self.v_knots(), self.v_degree(), v)?,
        ))
    }

    /// Rational weight at grid position `(u, v)`, absent when non-rational.
    pub fn weight(&self, u: usize, v: usize) -> Option<NonZeroReal> {
        match &self.inner.poles {
            NurbsPoleGrid::Polynomial { .. } => None,
            NurbsPoleGrid::Rational { rows } => rows.get(u)?.get(v).map(|pole| pole.weight),
        }
    }

    /// Map pole positions in row-major order after every result passes admission.
    /// The map must return the same result for the same index and position.
    /// Pole weights and knots stay in place.
    pub fn try_map_control_points<E>(
        &mut self,
        map: impl Fn(usize, FinitePoint3) -> Result<FinitePoint3, E>,
    ) -> Result<(), E> {
        self.inner
            .poles
            .for_each_point(|index, point| map(index, point).map(drop))?;
        Arc::make_mut(&mut self.inner)
            .poles
            .for_each_point_mut(|index, point| {
                *point = map(index, *point)?;
                Ok(())
            })
    }

    /// Rational weight rows in control-grid order.
    pub fn weights(&self) -> Option<Vec<Vec<NonZeroReal>>> {
        match &self.inner.poles {
            NurbsPoleGrid::Polynomial { .. } => None,
            NurbsPoleGrid::Rational { rows } => Some(
                rows.iter()
                    .map(|row| row.iter().map(|pole| pole.weight).collect())
                    .collect(),
            ),
        }
    }

    /// Rational weights in control-point order.
    pub fn pole_weights(&self) -> Option<Vec<NonZeroReal>> {
        Some(self.weights()?.into_iter().flatten().collect())
    }

    /// Whether the carrier's oriented normal is reversed.
    pub fn normal_reversed(&self) -> bool {
        self.inner.normal_reversed
    }

    /// Whether the surface is periodic in u.
    pub fn u_periodic(&self) -> bool {
        self.inner.u_periodic
    }

    /// Whether the surface is periodic in v.
    pub fn v_periodic(&self) -> bool {
        self.inner.v_periodic
    }

    /// Reverse the v parameter axis within its knot range. Each point keeps
    /// its u, and the oriented normal stays: `normal_reversed` changes with the
    /// natural normal. The surface stays unchanged when a reflected knot is not
    /// finite.
    pub fn reverse_v_parameterization(&mut self) -> Option<()> {
        let knots = &self.inner.v_knots;
        let start = knots.finite_knot(0)?;
        let end = knots.finite_knot(knots.as_slice().len().checked_sub(1)?)?;
        let inner = Arc::make_mut(&mut self.inner);
        inner.v_knots.reverse_reflected(start, end)?;
        match &mut inner.poles {
            NurbsPoleGrid::Polynomial { rows } => rows.iter_mut().for_each(|row| row.reverse()),
            NurbsPoleGrid::Rational { rows } => rows.iter_mut().for_each(|row| row.reverse()),
        }
        inner.normal_reversed = !inner.normal_reversed;
        Some(())
    }

    /// Exchange the u and v parameter axes and transpose pole storage.
    /// The natural normal changes sign; `normal_reversed` remains unchanged.
    pub fn transpose_parameter_axes(&mut self) {
        fn transpose<T: Copy>(rows: &[Vec<T>], width: usize) -> Vec<Vec<T>> {
            (0..width)
                .map(|column| rows.iter().map(|row| row[column]).collect())
                .collect()
        }

        let width = self.v_count();
        let inner = Arc::make_mut(&mut self.inner);
        match &mut inner.poles {
            NurbsPoleGrid::Polynomial { rows } => *rows = transpose(rows, width),
            NurbsPoleGrid::Rational { rows } => *rows = transpose(rows, width),
        }
        std::mem::swap(&mut inner.u_degree, &mut inner.v_degree);
        std::mem::swap(&mut inner.u_knots, &mut inner.v_knots);
        std::mem::swap(&mut inner.u_periodic, &mut inner.v_periodic);
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NurbsSurfaceWire {
    #[serde(default, deserialize_with = "deserialize_cache_fit_tolerance")]
    cache_fit_tolerance: Option<super::legacy_cache::FitTolerance>,
    u_degree: u32,
    v_degree: u32,
    u_knots: Vec<f64>,
    v_knots: Vec<f64>,
    poles: NurbsPoleGrid,
    normal_reversed: bool,
    u_periodic: bool,
    v_periodic: bool,
}

impl<'de> Deserialize<'de> for NurbsSurface {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        cadmpeg_core::absent_key::deserialize_admitted(deserializer, |wire: NurbsSurfaceWire| {
            NurbsSurface::new(
                NurbsSurfaceAxis::new(wire.u_degree, wire.u_knots, wire.u_periodic),
                NurbsSurfaceAxis::new(wire.v_degree, wire.v_knots, wire.v_periodic),
                wire.poles,
                wire.normal_reversed,
            )
            .map(|mut surface| {
                surface.set_cache_fit_tolerance(wire.cache_fit_tolerance);
                surface
            })
        })
    }
}

/// Fixed parameter axis used to extract an isoparametric surface curve.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum SurfaceParameterAxis {
    /// Hold the surface U parameter constant and vary V.
    U,
    /// Hold the surface V parameter constant and vary U.
    V,
}

/// Marker trait equal to `schemars::JsonSchema` when the `schema` feature is enabled.
#[cfg(feature = "schema")]
pub trait MaybeJsonSchema: JsonSchema {}
#[cfg(feature = "schema")]
impl<T: JsonSchema> MaybeJsonSchema for T {}
/// Marker trait equal to `schemars::JsonSchema` when the `schema` feature is enabled.
#[cfg(not(feature = "schema"))]
pub trait MaybeJsonSchema {}
#[cfg(not(feature = "schema"))]
impl<T> MaybeJsonSchema for T {}

/// Space-specific contract for a unified [`SplineCurve`].
pub trait CurvePole:
    PoleSpace
    + PoleValue<Self>
    + std::fmt::Debug
    + PartialEq
    + Serialize
    + crate::structural_order::StructuralOrd
    + 'static
{
    /// Raw coordinate type used on the wire.
    type Raw: PoleSpace + PoleValue<Self> + Serialize + MaybeJsonSchema;
    /// Name used in `Debug` and JSON Schema.
    const TYPE_NAME: &'static str;
    /// Refusal message when degree is zero, or `None` when degree zero is allowed.
    const ZERO_DEGREE_ERROR: Option<&'static str>;
    /// Module-qualified schema identifier.
    #[cfg(feature = "schema")]
    const SCHEMA_ID: &'static str;
    /// JSON Schema description for this curve type.
    #[cfg(feature = "schema")]
    const SCHEMA_DESCRIPTION: &'static str;
    /// JSON Schema field descriptions for `(degree, knots, poles, periodic)`.
    #[cfg(feature = "schema")]
    const FIELD_DESCRIPTIONS: [&'static str; 4];

    /// Convert an admitted pole to its raw wire coordinate.
    fn to_raw(self) -> Self::Raw;
    /// Whether any coordinate of this pole is `-0.0`.
    fn has_negative_zero(self) -> bool;
    /// Lift this pole into 3D model space for homogeneous spline operations.
    fn to_point3(self) -> Point3;
    /// Convert a [`homogeneous::HomogeneousSpline`] back into this curve type.
    fn from_homogeneous(
        spline: homogeneous::HomogeneousSpline,
    ) -> Result<SplineCurve<Self>, NurbsError>;
}

impl CurvePole for FinitePoint3 {
    type Raw = Point3;
    const TYPE_NAME: &'static str = "NurbsCurve";
    const ZERO_DEGREE_ERROR: Option<&'static str> = None;
    #[cfg(feature = "schema")]
    const SCHEMA_ID: &'static str = concat!(module_path!(), "::NurbsCurve");
    #[cfg(feature = "schema")]
    const SCHEMA_DESCRIPTION: &'static str = "A NURBS curve knot/pole payload.";
    #[cfg(feature = "schema")]
    const FIELD_DESCRIPTIONS: [&'static str; 4] = [
        "Curve degree.",
        "Full knot vector.",
        "Poles in parameter order, with the curve's rational form.",
        "Whether the curve is periodic.",
    ];

    fn to_raw(self) -> Point3 {
        self.get()
    }

    fn has_negative_zero(self) -> bool {
        point3_has_negative_zero(self)
    }

    fn to_point3(self) -> Point3 {
        self.get()
    }

    fn from_homogeneous(
        spline: homogeneous::HomogeneousSpline,
    ) -> Result<SplineCurve<Self>, NurbsError> {
        spline.into_curve().map(|curve| curve.0)
    }
}

impl CurvePole for FinitePoint2 {
    type Raw = Point2;
    const TYPE_NAME: &'static str = "PcurveNurbs";
    const ZERO_DEGREE_ERROR: Option<&'static str> = Some("pcurve NURBS degree must be positive");
    #[cfg(feature = "schema")]
    const SCHEMA_ID: &'static str = concat!(module_path!(), "::PcurveNurbs");
    #[cfg(feature = "schema")]
    const SCHEMA_DESCRIPTION: &'static str =
        "Checked two-dimensional NURBS payload for pcurves and sketch curves.";
    #[cfg(feature = "schema")]
    const FIELD_DESCRIPTIONS: [&'static str; 4] = [
        "Polynomial degree.",
        "Knots in parameter order, repeated by multiplicity.",
        "Poles in parameter order.",
        "Whether the NURBS parameterization is periodic.",
    ];

    fn to_raw(self) -> Point2 {
        self.get()
    }

    fn has_negative_zero(self) -> bool {
        let p = self.get();
        is_negative_zero(p.u) || is_negative_zero(p.v)
    }

    fn to_point3(self) -> Point3 {
        let p = self.get();
        Point3::new(p.u, p.v, 0.0)
    }

    fn from_homogeneous(
        spline: homogeneous::HomogeneousSpline,
    ) -> Result<SplineCurve<Self>, NurbsError> {
        spline.into_pcurve().map(|pcurve| pcurve.0)
    }
}

/// A NURBS curve knot/pole payload shared by model-space curves and pcurves.
#[derive(Clone)]
pub struct SplineCurve<P: CurvePole> {
    pub(super) inner: Arc<SplineCurveInner<P>>,
}

/// A NURBS curve knot/pole payload.
#[derive(
    Clone, PartialEq, Serialize, cadmpeg_derive::StructuralOrd, cadmpeg_derive::Identities,
)]
#[serde(transparent)]
#[identities(none)]
pub struct NurbsCurve(pub(super) SplineCurve<FinitePoint3>);

impl std::ops::Deref for NurbsCurve {
    type Target = SplineCurve<FinitePoint3>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for NurbsCurve {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl std::fmt::Debug for NurbsCurve {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(&self.0, f)
    }
}

walks!([] NurbsCurve, this, visit => {
    let Self(value) = this;
    value.go(visit);
});

#[cfg(feature = "schema")]
impl JsonSchema for NurbsCurve {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "NurbsCurve".into()
    }

    fn schema_id() -> std::borrow::Cow<'static, str> {
        concat!(module_path!(), "::NurbsCurve").into()
    }

    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        SplineCurve::<FinitePoint3>::json_schema(generator)
    }
}

impl<'de> Deserialize<'de> for NurbsCurve {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        cadmpeg_core::absent_key::deserialize_admitted(deserializer, |wire: SplineWire<Point3>| {
            SplineCurve::new(wire.degree, wire.knots, wire.poles, wire.periodic).map(Self)
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::StructuralOrd)]
pub(super) struct SplineCurveInner<P: CurvePole>
where
    P: Serialize + crate::structural_order::StructuralOrd,
{
    /// Curve degree.
    pub(super) degree: u32,
    /// Full knot vector.
    pub(super) knots: KnotVector,
    /// Poles in parameter order, with the curve's rational form.
    pub(super) poles: NurbsPoles<P>,
    /// Whether the curve is periodic.
    pub(super) periodic: bool,
}

#[cfg(feature = "schema")]
#[doc(hidden)]
#[derive(JsonSchema)]
pub struct SplineCurveSchema<R: PoleSpace + JsonSchema> {
    /// Curve degree.
    pub degree: u32,
    /// Full knot vector.
    pub knots: Vec<f64>,
    /// Poles in parameter order, with the curve's rational form.
    pub poles: NurbsPoles<R>,
    /// Whether the curve is periodic.
    pub periodic: bool,
}

impl<P: CurvePole> std::fmt::Debug for SplineCurve<P> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct(P::TYPE_NAME)
            .field("degree", &self.inner.degree)
            .field("knots", &self.inner.knots)
            .field("poles", &self.inner.poles)
            .field("periodic", &self.inner.periodic)
            .finish()
    }
}

impl<P: CurvePole> PartialEq for SplineCurve<P> {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner) || *self.inner == *other.inner
    }
}

impl<P: CurvePole> Serialize for SplineCurve<P>
where
    P: Serialize + crate::structural_order::StructuralOrd,
{
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        SplineCurveInner::serialize(&self.inner, serializer)
    }
}

impl<P: CurvePole> crate::structural_order::StructuralOrd for SplineCurve<P>
where
    P: Serialize + crate::structural_order::StructuralOrd,
{
    fn structural_cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.inner.structural_cmp(&other.inner)
    }
}

impl<P: CurvePole> crate::schema::rewrite::typed::RewriteIdentities for SplineCurve<P> {
    fn visit_identity_references(
        &self,
        _ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        _visitor: &mut dyn FnMut(&str) -> Result<(), cadmpeg_core::CodecError>,
    ) -> Result<(), cadmpeg_core::CodecError> {
        Ok(())
    }
    fn visit_typed_references(
        &self,
        _ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        _visitor: &mut dyn FnMut(
            &str,
            crate::schema::rewrite::typed::ReferenceKind,
        ) -> Result<(), cadmpeg_core::CodecError>,
    ) -> Result<(), cadmpeg_core::CodecError> {
        Ok(())
    }

    fn rewrite_identities(
        self,
        _ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        _map: &mut crate::schema::rewrite::typed::IdentityMap<'_>,
    ) -> Result<Self, cadmpeg_core::CodecError> {
        Ok(self)
    }
}

#[cfg(feature = "schema")]
impl<P: CurvePole> JsonSchema for SplineCurve<P>
where
    P: Serialize + crate::structural_order::StructuralOrd,
    P::Raw: JsonSchema,
{
    fn schema_name() -> std::borrow::Cow<'static, str> {
        P::TYPE_NAME.into()
    }

    fn schema_id() -> std::borrow::Cow<'static, str> {
        P::SCHEMA_ID.into()
    }

    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        let mut schema = SplineCurveSchema::<P::Raw>::json_schema(generator);
        schema.insert("description".to_owned(), P::SCHEMA_DESCRIPTION.into());
        if let Some(props) = schema.get_mut("properties").and_then(|v| v.as_object_mut()) {
            for (name, desc) in ["degree", "knots", "poles", "periodic"]
                .into_iter()
                .zip(P::FIELD_DESCRIPTIONS)
            {
                if let Some(field) = props.get_mut(name).and_then(|v| v.as_object_mut()) {
                    field.insert("description".to_owned(), desc.into());
                }
            }
        }
        schema
    }
}

impl<P: CurvePole> SplineCurveInner<P>
where
    P: Serialize + crate::structural_order::StructuralOrd,
{
    fn has_negative_zero(&self) -> bool {
        knots_have_negative_zero(&self.knots)
            || match &self.poles {
                NurbsPoles::Polynomial { points } => {
                    points.iter().copied().any(CurvePole::has_negative_zero)
                }
                NurbsPoles::Rational { points } => points.iter().any(|pole| {
                    pole.point.has_negative_zero() || is_negative_zero(pole.weight.get())
                }),
            }
    }
}

impl<P: CurvePole + crate::nodes::Nodes> crate::nodes::Nodes for SplineCurve<P> {
    fn fields<Visitor: crate::nodes::Visit>(&mut self, visit: &mut Visitor) {
        if self.inner.has_negative_zero() {
            let inner = Arc::make_mut(&mut self.inner);
            crate::nodes::Nodes::nodes(&mut inner.knots, visit);
            crate::nodes::Nodes::nodes(&mut inner.poles, visit);
        }
    }

    fn look_fields<Looker: crate::nodes::Look>(&self, look: &mut Looker) {
        crate::nodes::Nodes::look(&self.inner.knots, look);
        crate::nodes::Nodes::look(&self.inner.poles, look);
    }
}

impl<P: CurvePole> SplineCurve<P>
where
    P: Serialize + crate::structural_order::StructuralOrd,
{
    /// Build a NURBS curve with consistent knot, pole, and weight cardinalities.
    ///
    /// Raw pole positions are admitted; admitted positions are kept, so a
    /// producer that holds them tests only the cardinalities and the knots.
    ///
    /// # Errors
    ///
    /// Refuses a pole or knot count that does not follow from the degree, a
    /// zero degree where forbidden, a non-finite raw pole coordinate and then
    /// a non-finite or decreasing knot.
    pub fn new<Q: PoleValue<P>, K: KnotValue>(
        degree: u32,
        knots: K,
        poles: NurbsPoles<Q>,
        periodic: bool,
    ) -> Result<Self, NurbsError> {
        validate_curve_header(
            degree,
            knots.knot_count(),
            poles.count(),
            "control_points",
            P::ZERO_DEGREE_ERROR,
        )?;
        let poles = Q::admit_poles(poles, |poles| poles.try_map_points(map_pole))?;
        let knots = admit_knots(knots, "")?;
        Ok(Self {
            inner: Arc::new(SplineCurveInner {
                degree,
                knots,
                poles,
                periodic,
            }),
        })
    }

    fn from_weight_lanes<Q: PoleValue<P>, W: WeightValue, K: KnotValue>(
        degree: u32,
        knots: K,
        control_points: Vec<Q>,
        weights: Option<Vec<W>>,
        periodic: bool,
    ) -> Result<Self, NurbsError> {
        let poles = pair_curve_lanes(control_points, weights, P::LANE_FIELD)?;
        Self::new(degree, knots, poles, periodic)
    }

    /// Pair raw pole and weight lanes, then build the curve.
    pub fn from_lanes<Q: PoleValue<P>, K: KnotValue>(
        degree: u32,
        knots: K,
        control_points: Vec<Q>,
        weights: Option<Vec<f64>>,
        periodic: bool,
    ) -> Result<Self, NurbsError> {
        Self::from_weight_lanes(degree, knots, control_points, weights, periodic)
    }

    /// Build from finite knots, poles, and weights. Only relationships and
    /// the nonzero weight condition are checked.
    pub fn from_finite_lanes(
        degree: u32,
        knots: Vec<FiniteReal>,
        control_points: Vec<P>,
        weights: Option<Vec<FiniteReal>>,
        periodic: bool,
    ) -> Result<Self, NurbsError> {
        Self::from_weight_lanes(degree, knots, control_points, weights, periodic)
    }

    /// Build a NURBS curve from knots, a pole lane and an admitted weight lane.
    /// An admitted knot vector is kept; raw knots are admitted by [`Self::new`].
    ///
    /// # Errors
    ///
    /// Refuses a weight lane that does not cover the poles, a pole count
    /// inconsistent with the degree, or a non-finite or decreasing raw knot.
    pub fn from_checked_lanes<Q: PoleValue<P>, K: KnotValue>(
        degree: u32,
        knots: K,
        control_points: Vec<Q>,
        weights: Option<Vec<NonZeroReal>>,
        periodic: bool,
    ) -> Result<Self, NurbsError> {
        Self::from_weight_lanes(degree, knots, control_points, weights, periodic)
    }

    /// Curve degree.
    pub fn degree(&self) -> u32 {
        self.inner.degree
    }

    /// Full knot vector.
    pub fn knots(&self) -> &KnotVector {
        &self.inner.knots
    }

    /// Poles in parameter order, with the curve's rational form and admitted
    /// positions.
    pub fn pole_rows(&self) -> &NurbsPoles<P> {
        &self.inner.poles
    }

    /// Control points in parameter order.
    #[must_use]
    pub fn control_points(&self) -> Vec<P> {
        self.inner.poles.points()
    }

    /// Map pole positions in order after every result passes admission.
    /// The map must return the same result for the same index and position.
    /// Pole weights and knots stay in place.
    pub fn try_map_control_points<E>(
        &mut self,
        map: impl Fn(usize, P) -> Result<P, E>,
    ) -> Result<(), E> {
        self.inner
            .poles
            .for_each_point(|index, point| map(index, point).map(drop))?;
        Arc::make_mut(&mut self.inner)
            .poles
            .for_each_point_mut(|index, point| {
                *point = map(index, *point)?;
                Ok(())
            })
    }

    /// Rational weights in pole order.
    pub fn weights(&self) -> Option<Vec<NonZeroReal>> {
        self.inner.poles.checked_weights()
    }

    /// Whether the curve is periodic.
    pub fn periodic(&self) -> bool {
        self.inner.periodic
    }

    /// Reverse poles, weights, and the signed knot parameterization together.
    pub fn reverse_parameterization(&mut self) {
        let inner = Arc::make_mut(&mut self.inner);
        inner.knots.reverse_negated();
        inner.poles.reverse();
    }

    /// Reverse poles and reflect knots within an admitted parameter range.
    /// The curve stays unchanged when a reflected knot is not finite.
    pub fn reverse_parameterization_in_range(
        &mut self,
        start: FiniteReal,
        end: FiniteReal,
    ) -> Option<()> {
        let inner = Arc::make_mut(&mut self.inner);
        inner.knots.reverse_reflected(start, end)?;
        inner.poles.reverse();
        Some(())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[serde(bound(deserialize = "P: ::serde::de::DeserializeOwned"))]
pub(super) struct SplineWire<P = Point3> {
    pub(super) degree: u32,
    pub(super) knots: Vec<f64>,
    pub(super) poles: NurbsPoles<P>,
    pub(super) periodic: bool,
}

impl NurbsCurve {
    /// Build a NURBS curve with consistent knot, pole, and weight cardinalities.
    pub fn new<P: PoleValue<FinitePoint3>, K: KnotValue>(
        degree: u32,
        knots: K,
        poles: NurbsPoles<P>,
        periodic: bool,
    ) -> Result<Self, NurbsError> {
        SplineCurve::new(degree, knots, poles, periodic).map(Self)
    }

    /// Pair raw pole and weight lanes, then build the curve.
    pub fn from_lanes<Q: PoleValue<FinitePoint3>, K: KnotValue>(
        degree: u32,
        knots: K,
        control_points: Vec<Q>,
        weights: Option<Vec<f64>>,
        periodic: bool,
    ) -> Result<Self, NurbsError> {
        SplineCurve::from_lanes(degree, knots, control_points, weights, periodic).map(Self)
    }

    /// Build from finite knots, poles, and weights.
    pub fn from_finite_lanes(
        degree: u32,
        knots: Vec<FiniteReal>,
        control_points: Vec<FinitePoint3>,
        weights: Option<Vec<FiniteReal>>,
        periodic: bool,
    ) -> Result<Self, NurbsError> {
        SplineCurve::from_finite_lanes(degree, knots, control_points, weights, periodic).map(Self)
    }

    /// Build from knots, a pole lane, and an admitted weight lane.
    pub fn from_checked_lanes<Q: PoleValue<FinitePoint3>, K: KnotValue>(
        degree: u32,
        knots: K,
        control_points: Vec<Q>,
        weights: Option<Vec<NonZeroReal>>,
        periodic: bool,
    ) -> Result<Self, NurbsError> {
        SplineCurve::from_checked_lanes(degree, knots, control_points, weights, periodic).map(Self)
    }

    /// The clamped part of this curve over `range`.
    pub fn restricted(
        &self,
        range: [f64; 2],
        slack: f64,
    ) -> Result<Self, homogeneous::RestrictionError> {
        self.0.restricted(range, slack).map(Self)
    }

    /// The first and the last knot of the full knot vector.
    #[must_use]
    pub fn full_knot_endpoints(&self) -> [f64; 2] {
        let knots = self.knots();
        [knots[0], knots[knots.len() - 1]]
    }

    /// Copy the curve and map the copied pole positions. A non-finite result
    /// leaves the source untouched and returns no curve.
    pub fn map_control_points(&self, mut map: impl FnMut(Point3) -> Point3) -> Option<Self> {
        let mut mapped = (*self.0.inner).clone();
        for point in mapped.poles.points_mut() {
            *point = FinitePoint3::new(map(point.get()))?;
        }
        Some(NurbsCurve(SplineCurve {
            inner: Arc::new(mapped),
        }))
    }

    /// Move the curve lanes to a caller that will rebuild a checked curve.
    pub fn into_parts(self) -> (u32, KnotVector, NurbsPoles3<FinitePoint3>, bool) {
        let inner = Arc::unwrap_or_clone(self.0.inner);
        (inner.degree, inner.knots, inner.poles, inner.periodic)
    }

    /// Atomically edit knot values and preserve their invariants.
    pub fn edit_knots(&mut self, edit: impl FnOnce(&mut [f64])) -> Result<(), NurbsError> {
        let mut values = self.0.inner.knots.as_slice().to_vec();
        edit(&mut values);
        let knots = build_raw_knots(values, "")?;
        Arc::make_mut(&mut self.0.inner).knots = knots;
        Ok(())
    }

    /// Replace the knot vector of an owned curve without copying its poles.
    ///
    /// # Errors
    ///
    /// Refuses a knot count inconsistent with the degree and pole count, a
    /// non-finite knot, or a decreasing pair.
    pub fn with_knots(mut self, knots: Vec<f64>) -> Result<Self, NurbsError> {
        require_curve_cardinality(
            self.0.inner.degree,
            knots.len(),
            self.0.inner.poles.count(),
            "control_points",
        )?;
        Arc::make_mut(&mut self.0.inner).knots = build_raw_knots(knots, "")?;
        Ok(self)
    }

    /// Number of poles.
    pub fn pole_count(&self) -> usize {
        self.0.inner.poles.count()
    }

    /// Each pole with its weight, one on a polynomial curve, in parameter
    /// order.
    pub fn weighted_poles(&self) -> impl Iterator<Item = (Point3, f64)> + '_ {
        let poles = self.pole_rows();
        (0..poles.count()).filter_map(|index| {
            let weight = poles.weight_at(index).unwrap_or(1.0);
            Some((poles.point_at(index)?.get(), weight))
        })
    }
}

/// The Greville abscissa of a pole: the mean of the `degree` knots inside the
/// support of the pole, absent when it is not finite.
#[must_use]
pub fn pole_abscissa(knots: &[f64], degree: u32, pole: usize) -> Option<f64> {
    let first = pole.checked_add(1)?;
    let end = first.checked_add(usize::try_from(degree).ok()?)?;
    let mean = knots.get(first..end)?.iter().sum::<f64>() / f64::from(degree);
    mean.is_finite().then_some(mean)
}

/// Tests adjacent knot pairs.
/// A NaN pair fails this predicate.
pub fn knots_nondecreasing(knots: &[f64]) -> bool {
    knots_ordered(knots, true)
}

/// Tests strict adjacent knot order.
/// A repeated knot or NaN pair fails this predicate.
pub fn knots_strictly_increasing(knots: &[f64]) -> bool {
    knots_ordered(knots, false)
}

fn knots_ordered(knots: &[f64], repeats: bool) -> bool {
    for pair in knots.windows(2) {
        match pair[0].partial_cmp(&pair[1]) {
            Some(std::cmp::Ordering::Less) => {}
            Some(std::cmp::Ordering::Equal) if repeats => {}
            _ => return false,
        }
    }
    true
}

#[cfg(test)]
mod tests;

cadmpeg_core::named_optional_field!(
    deserialize_cache_fit_tolerance,
    super::legacy_cache::FitTolerance,
    "cache_fit_tolerance"
);
