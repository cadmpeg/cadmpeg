// SPDX-License-Identifier: Apache-2.0
//! Constructions: how a point, direction, axis, plane, frame, or curve is
//! built from references.
//!
//! Each input constrains one subject of the result by one relation to its
//! reference, with an optional value. The steps of `after` act on the result
//! after the inputs, in the source's order.

use std::collections::BTreeMap;
use std::fmt::Debug;

use cadmpeg_derive::DeserializeName;
#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::dimension::Dimension;
use super::names::{CodecId, CodecName, NativeNameValue};
use super::options::NativeOptions;
use super::selection::{OrderedSelection, PickTarget, Picks, PrincipalEntity};
use crate::design::ids::{ConfigurationId, ContainerId};
use crate::math::portable::Portable;
use crate::math::{Point2, Point3, Vector3};
use crate::scalar::UnitVector3;
use crate::scalar::{Angle, FiniteReal, Length, PositiveLength};
use crate::scalar::{FinitePoint3, FiniteVector3};
use crate::transform::Transform;
use crate::units::Tolerances;

mod sealed {
    pub trait Sealed {}
}

/// The kind of element that a construction builds. Its `Value` is the
/// construction's resolved value.
pub trait ConstructionKind: sealed::Sealed + Sized {
    /// The value that a construction of this kind resolves to.
    type Value: Debug + Clone + PartialEq + Serialize + DeserializeOwned;

    /// The kind, as a value.
    const KIND: Kind;

    /// The construction, by its kind.
    fn view(construction: &Construction<Self>) -> ConstructionView<'_>;
}

/// The kind of element a construction builds, as a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A point.
    Point,
    /// A direction.
    Direction,
    /// An axis.
    Axis,
    /// A plane.
    Plane,
    /// A coordinate frame.
    Frame,
    /// A curve.
    Curve,
}

impl Kind {
    #[doc(hidden)]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Point => "point",
            Self::Direction => "direction",
            Self::Axis => "axis",
            Self::Plane => "plane",
            Self::Frame => "frame",
            Self::Curve => "curve",
        }
    }
}

/// A borrowed construction, by its kind.
#[derive(Debug, Clone, Copy)]
pub enum ConstructionView<'a> {
    /// A point construction.
    Point(&'a Construction<kinds::Point>),
    /// A direction construction.
    Direction(&'a Construction<kinds::Direction>),
    /// An axis construction.
    Axis(&'a Construction<kinds::Axis>),
    /// A plane construction.
    Plane(&'a Construction<kinds::Plane>),
    /// A frame construction.
    Frame(&'a Construction<kinds::Frame>),
    /// A curve construction.
    Curve(&'a Construction<kinds::Curve>),
}

macro_rules! each_kind {
    ($view:expr, $construction:ident => $body:expr) => {
        match $view {
            ConstructionView::Point($construction) => $body,
            ConstructionView::Direction($construction) => $body,
            ConstructionView::Axis($construction) => $body,
            ConstructionView::Plane($construction) => $body,
            ConstructionView::Frame($construction) => $body,
            ConstructionView::Curve($construction) => $body,
        }
    };
}

impl<'a> ConstructionView<'a> {
    #[doc(hidden)]
    pub const fn kind(self) -> Kind {
        match self {
            Self::Point(_) => Kind::Point,
            Self::Direction(_) => Kind::Direction,
            Self::Axis(_) => Kind::Axis,
            Self::Plane(_) => Kind::Plane,
            Self::Frame(_) => Kind::Frame,
            Self::Curve(_) => Kind::Curve,
        }
    }

    #[doc(hidden)]
    pub fn inputs(self) -> &'a [ConstructionInput] {
        each_kind!(self, construction => &construction.inputs)
    }

    #[doc(hidden)]
    pub fn after(self) -> &'a [PostStep] {
        each_kind!(self, construction => &construction.after)
    }

    #[doc(hidden)]
    pub fn solution(self) -> Option<u32> {
        each_kind!(self, construction => construction.solution)
    }

    #[doc(hidden)]
    pub fn has_resolved(self) -> bool {
        each_kind!(self, construction => construction.resolved.is_some())
    }

    #[doc(hidden)]
    pub fn resolved_in(self) -> Vec<&'a ConfigurationId> {
        each_kind!(self, construction => construction.resolved_in.keys().collect())
    }
}

/// The construction kinds: marker types, distinct from the geometry records
/// of the same names.
pub mod kinds {
    #[cfg(feature = "schema")]
    use schemars::JsonSchema;

    use super::{
        AxisValue, Construction, ConstructionKind, ConstructionView, CurveValue, FrameValue, Kind,
        PlaneValue,
    };
    use crate::scalar::FinitePoint3;
    use crate::scalar::UnitVector3;

    macro_rules! kinds {
        ($($(#[$meta:meta])* $name:ident => $value:ty),* $(,)?) => {$(
            $(#[$meta])*
            #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
            #[cfg_attr(feature = "schema", derive(JsonSchema))]
            pub struct $name;
            impl crate::one_zero::OneZero for $name { fn one_zero(&mut self) {} }

            impl super::sealed::Sealed for $name {}
            impl ConstructionKind for $name {
                type Value = $value;

                const KIND: Kind = Kind::$name;

                fn view(construction: &Construction<Self>) -> ConstructionView<'_> {
                    ConstructionView::$name(construction)
                }
            }
        )*};
    }

    kinds!(
        /// A point, which resolves to a `FinitePoint3`.
        Point => FinitePoint3,
        /// A direction, which resolves to a `UnitVector3`.
        Direction => UnitVector3,
        /// An axis, which resolves to an [`AxisValue`].
        Axis => AxisValue,
        /// A plane, which resolves to a [`PlaneValue`].
        Plane => PlaneValue,
        /// A coordinate frame, which resolves to a [`FrameValue`].
        Frame => FrameValue,
        /// A curve, which resolves to a [`CurveValue`].
        Curve => CurveValue,
    );
}

/// How an element is built from references. A construction inside an
/// operand has no identity, and its references anchor where the operand's
/// do.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "{K}Construction"))]
#[cfg_attr(
    feature = "schema",
    schemars(
        bound = "K: JsonSchema, K::Value: JsonSchema",
        with = "ConstructionWire<K>"
    )
)]
#[serde(
    bound = "",
    rename(serialize = "ConstructionWire"),
    from = "ConstructionWire<K>"
)]
pub struct Construction<K: ConstructionKind> {
    /// The constraints the source stores, in the source's priority order.
    pub inputs: Vec<ConstructionInput>,
    /// The source's own steps on the result after the inputs, in the
    /// source's order.
    pub after: Vec<PostStep>,
    /// The selector the source stores for its choice among the solutions
    /// that the inputs admit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub solution: Option<u32>,
    /// The source's name for its construction method, with the method
    /// options the source stores beside it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<SourceMode>,
    /// The construction's value in its anchored state, for the active
    /// configuration, after the steps of `after`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolved: Option<K::Value>,
    /// The construction's value in each other configuration for which the
    /// source stores one.
    pub resolved_in: BTreeMap<ConfigurationId, K::Value>,
}

impl<K: ConstructionKind> Construction<K> {
    /// A construction from `inputs` to `resolved`, with no later step,
    /// selector, method or other configuration.
    #[must_use]
    pub fn new(inputs: Vec<ConstructionInput>, resolved: Option<K::Value>) -> Self {
        Self {
            inputs,
            after: Vec::new(),
            solution: None,
            mode: None,
            resolved,
            resolved_in: BTreeMap::new(),
        }
    }

    /// The value a writer builds the construction from: its resolved value,
    /// where it states no input, or one whose role the decoder did not
    /// determine (`cadir-v11.md` §5.9, Unread roles).
    #[must_use]
    pub fn built_from_value(&self) -> Option<&K::Value> {
        let fixed = self.after.is_empty()
            && self.solution.is_none()
            && self.mode.is_none()
            && self.resolved_in.is_empty()
            && matches!(
                self.inputs.as_slice(),
                [] | [ConstructionInput { role: None, .. }]
            );
        self.resolved.as_ref().filter(|_| fixed)
    }

    /// The names of the elements that the inputs refer to, for a report that
    /// a writer does not write the links to them.
    #[must_use]
    pub fn link_names(&self) -> Vec<String> {
        link_names(&self.inputs)
    }

    /// The construction that takes its value `resolved` from the elements
    /// that `selection` picks, by `relation` where the source states it.
    #[must_use]
    pub fn on_pick(
        relation: Option<Relation>,
        selection: OrderedSelection,
        resolved: Option<K::Value>,
    ) -> Self {
        Self::new(
            vec![ConstructionInput::whole(relation, selection)],
            resolved,
        )
    }
}

impl Construction<kinds::Direction> {
    /// The construction with its result reversed by a source flag. `flip` is
    /// true in the active configuration.
    #[must_use]
    pub fn flipped(mut self, flip: Dimension<bool>) -> Self {
        self.resolved = self.resolved.map(UnitVector3::reversed);
        self.after.push(PostStep::Flip(flip));
        self
    }
}

impl Construction<kinds::Axis> {
    /// The construction with its result's direction reversed by a source
    /// flag. `flip` is true in the active configuration.
    #[must_use]
    pub fn flipped(mut self, flip: Dimension<bool>) -> Self {
        self.resolved = self.resolved.map(|axis| AxisValue {
            origin: axis.origin,
            direction: axis.direction.reversed(),
        });
        self.after.push(PostStep::Flip(flip));
        self
    }
}

fn link_names(inputs: &[ConstructionInput]) -> Vec<String> {
    let mut names = Vec::new();
    for input in inputs {
        match &input.reference {
            Some(InputReference::Picks(selection)) => match &selection.picks {
                Picks::Named(picks) if picks.as_slice().is_empty() => {
                    names.push("empty selection".to_owned());
                }
                Picks::Named(picks) => {
                    names.extend(picks.as_slice().iter().map(|pick| pick.target.link_name()));
                }
                Picks::Rule { .. } => names.push("selection rule".to_owned()),
                Picks::Unread => names.push("selection that was not read".to_owned()),
            },
            Some(InputReference::Built(built)) => {
                let nested = link_names(built.view().inputs());
                if nested.is_empty() {
                    names.push("nested construction".to_owned());
                }
                names.extend(nested);
            }
            None => names.push("input without a reference".to_owned()),
        }
    }
    names
}

impl<K: ConstructionKind> Default for Construction<K> {
    fn default() -> Self {
        Self::new(Vec::new(), None)
    }
}

/// The wire form of [`Construction`].
#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(
    feature = "schema",
    schemars(bound = "K: JsonSchema, K::Value: JsonSchema")
)]
#[serde(deny_unknown_fields, bound = "")]
struct ConstructionWire<K: ConstructionKind> {
    /// The constraints the source stores, in the source's priority order.
    inputs: Vec<ConstructionInput>,
    /// The source's own steps on the result after the inputs, in the
    /// source's order.
    after: Vec<PostStep>,
    /// The selector the source stores for its choice among the solutions
    /// that the inputs admit.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_solution"
    )]
    solution: Option<u32>,
    /// The source's name for its construction method, with the method
    /// options the source stores beside it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_mode"
    )]
    mode: Option<SourceMode>,
    /// The construction's value in its anchored state, for the active
    /// configuration, after the steps of `after`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_resolved"
    )]
    resolved: Option<K::Value>,
    /// The construction's value in each other configuration for which the
    /// source stores one.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    resolved_in: BTreeMap<ConfigurationId, K::Value>,
}

impl<K: ConstructionKind> From<ConstructionWire<K>> for Construction<K> {
    fn from(wire: ConstructionWire<K>) -> Self {
        let ConstructionWire {
            inputs,
            after,
            solution,
            mode,
            resolved,
            resolved_in,
        } = wire;
        Self {
            inputs,
            after,
            solution,
            mode,
            resolved,
            resolved_in,
        }
    }
}

/// One constraint of a construction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct ConstructionInput {
    /// The subject and the relation. `None` states a reference or value
    /// whose role the decoder did not determine.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_role"
    )]
    pub role: Option<InputRole>,
    /// The reference.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_reference"
    )]
    pub reference: Option<InputReference>,
    /// The value.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_value"
    )]
    pub value: Option<ScalarDimension>,
    /// Whether the subject points opposite to the reference's direction, or
    /// an `AtParameter` value is measured from the curve's end.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_reversed"
    )]
    pub reversed: Option<bool>,
}

/// The index of the sole `Whole + Coincident` input when it names one planar
/// reference and carries neither `value` nor `reversed`.
#[doc(hidden)]
#[must_use]
pub fn sole_planar_whole_coincident(
    inputs: &[ConstructionInput],
    picks_plane: impl Fn(&super::selection::Picked) -> bool,
) -> Option<usize> {
    let mut whole_coincident = inputs.iter().enumerate().filter(|(_, input)| {
        matches!(
            input.role,
            Some(InputRole {
                subject: Subject::Whole,
                relation: Relation::Coincident,
            })
        )
    });
    let (Some((at, input)), None) = (whole_coincident.next(), whole_coincident.next()) else {
        return None;
    };
    let planar = match &input.reference {
        Some(InputReference::Picks(selection)) => matches!(
            &selection.picks,
            super::selection::Picks::Named(picks)
                if matches!(picks.as_slice(), [one] if picks_plane(one))
        ),
        Some(InputReference::Built(built)) => matches!(built.as_ref(), AnyConstruction::Plane(_)),
        None => false,
    };
    (planar && input.value.is_none() && input.reversed.is_none()).then_some(at)
}

impl ConstructionInput {
    /// The picks that the whole subject is coincident with.
    #[must_use]
    pub fn coincident(reference: OrderedSelection) -> Self {
        Self::whole(Some(Relation::Coincident), reference)
    }

    fn whole(relation: Option<Relation>, reference: OrderedSelection) -> Self {
        Self {
            role: relation.map(|relation| InputRole {
                subject: Subject::Whole,
                relation,
            }),
            reference: Some(InputReference::Picks(reference)),
            value: None,
            reversed: None,
        }
    }

    /// The one principal element that the input picks, and the container
    /// whose origin it belongs to. `None` where the input picks several
    /// elements or another kind of element, a part of the element, or an
    /// element of another definition or occurrence.
    ///
    /// The state of the selection does not count: a principal element is the
    /// same in every state.
    #[must_use]
    pub fn principal(&self) -> Option<(PrincipalEntity, Option<&ContainerId>)> {
        let Some(InputReference::Picks(selection)) = &self.reference else {
            return None;
        };
        let Picks::Named(picks) = &selection.picks else {
            return None;
        };
        match picks.as_slice() {
            [pick] if pick.context.is_none() && pick.domain.is_none() => match &pick.target {
                PickTarget::Principal { entity, container } => Some((*entity, container.as_ref())),
                _ => None,
            },
            _ => None,
        }
    }
}

/// The reference of a construction input.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
#[derive(cadmpeg_derive::Identities)]
pub enum InputReference {
    /// A selection.
    Picks(OrderedSelection),
    /// A nested construction. It occurs only with a relation that takes one
    /// pick.
    Built(Box<AnyConstruction>),
}

/// A construction of any kind.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub enum AnyConstruction {
    /// A point construction.
    Point(Construction<kinds::Point>),
    /// A direction construction.
    Direction(Construction<kinds::Direction>),
    /// An axis construction.
    Axis(Construction<kinds::Axis>),
    /// A plane construction.
    Plane(Construction<kinds::Plane>),
    /// A frame construction.
    Frame(Construction<kinds::Frame>),
    /// A curve construction.
    Curve(Construction<kinds::Curve>),
}

impl AnyConstruction {
    #[doc(hidden)]
    pub const fn view(&self) -> ConstructionView<'_> {
        match self {
            Self::Point(construction) => ConstructionView::Point(construction),
            Self::Direction(construction) => ConstructionView::Direction(construction),
            Self::Axis(construction) => ConstructionView::Axis(construction),
            Self::Plane(construction) => ConstructionView::Plane(construction),
            Self::Frame(construction) => ConstructionView::Frame(construction),
            Self::Curve(construction) => ConstructionView::Curve(construction),
        }
    }
}

/// The subject and the relation of a construction input.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
#[identities(none)]
#[derive(cadmpeg_derive::OneZero)]
pub struct InputRole {
    /// The part of the result that the input constrains.
    pub subject: Subject,
    /// How the input constrains it.
    pub relation: Relation,
}

/// The part of a construction's result that an input constrains.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub enum Subject {
    /// The result itself; for a frame, the frame's XY plane.
    Whole,
    /// The origin of a plane's or frame's local frame.
    Origin,
    /// The X axis of a plane's or frame's local frame.
    XAxis,
    /// The Y axis of a plane's or frame's local frame.
    YAxis,
    /// The Z axis of a frame.
    ZAxis,
}

/// How an input constrains its subject.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
#[derive(cadmpeg_derive::OneZero)]
pub enum Relation {
    /// Incidence: the lower-dimensional of subject and reference lies in the
    /// other.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Coincident,
    /// The subject's direction is parallel to the reference's.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Parallel,
    /// The subject's direction is perpendicular to the reference's.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Perpendicular,
    /// The subject touches the reference tangentially.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Tangent,
    /// The subject lies at a signed distance from the reference; positive is along
    /// a reference plane's normal or a face's outward normal.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Offset,
    /// The subject makes an angle with the reference.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Angle,
    /// The subject lies midway between the references, or at the midpoint
    /// of one curve.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Midway,
    /// The subject contains the reference's point at the value.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    AtParameter,
    /// The subject's coordinates in the reference frame.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Coordinates,
    /// At the center of the reference.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Center,
    /// At the centroid of the references.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Centroid,
    /// Incident with the axis of a surface of revolution or circle.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    AxisOf,
    /// The reference projected onto the element the other inputs fix.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Projection,
    /// Along the reference curve's principal normal.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    PrincipalNormal,
    /// Along the reference curve's binormal.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Binormal,
    /// The subject, a circle or arc, has the radius of the value, or passes
    /// through the reference.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Radius,
    /// One end of the subject curve.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Limit,
    /// A frame on a strip of a sheet folded along two lines.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Fold,
    /// A source relation whose meaning is not established, written
    /// `codec:relation`.
    Native(CodecName),
}

/// The value of a construction input.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
#[derive(cadmpeg_derive::Identities)]
pub enum ScalarDimension {
    /// A length.
    Length(Dimension<Length>),
    /// An angle.
    Angle(Dimension<Angle>),
    /// A fraction of a curve's arc length, or a ratio between references.
    Ratio(Dimension<FiniteReal>),
    /// A position on a face.
    Uv {
        /// The u parameter.
        u: Dimension<FiniteReal>,
        /// The v parameter.
        v: Dimension<FiniteReal>,
    },
    /// The coordinates of a point or origin.
    Position {
        /// The x coordinate.
        x: Dimension<Length>,
        /// The y coordinate.
        y: Dimension<Length>,
        /// The z coordinate.
        z: Dimension<Length>,
    },
    /// The components of a direction or axis.
    Components {
        /// The x component.
        x: Dimension<FiniteReal>,
        /// The y component.
        y: Dimension<FiniteReal>,
        /// The z component.
        z: Dimension<FiniteReal>,
    },
    /// The coefficients of a x + b y + c z = d, as the source binds them.
    PlaneEquation {
        /// The coefficient of x.
        a: Dimension<FiniteReal>,
        /// The coefficient of y.
        b: Dimension<FiniteReal>,
        /// The coefficient of z.
        c: Dimension<FiniteReal>,
        /// The constant term.
        d: Dimension<Length>,
    },
    /// A fraction of a curve's own parameter range.
    ParameterRatio(Dimension<FiniteReal>),
}

/// A step on a construction's result after the inputs. Each step acts in the
/// result's frame as the earlier steps leave it.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
#[derive(cadmpeg_derive::Identities)]
pub enum PostStep {
    /// A half turn about the frame's Y axis where the value is true.
    Flip(Dimension<bool>),
    /// A displacement along one of the frame's axes.
    Translate {
        /// The axis.
        axis: FrameAxis,
        /// The distance.
        distance: Dimension<Length>,
    },
    /// A rotation about one of the frame's axes.
    Rotate {
        /// The axis.
        axis: FrameAxis,
        /// The angle.
        angle: Dimension<Angle>,
    },
    /// A turn counterclockwise about the axis through the frame's origin
    /// with the stated components.
    AxisRotate {
        /// The axis components in the frame, not all zero.
        axis: [Dimension<FiniteReal>; 3],
        /// The angle.
        angle: Dimension<Angle>,
    },
    /// A matrix that the source stores.
    Fixed(Transform),
}

/// An axis of a frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub enum FrameAxis {
    /// The X axis.
    X,
    /// The Y axis.
    Y,
    /// The Z axis.
    Z,
}

/// The source's name for its construction method, tagged with its codec,
/// with the method options the source stores beside it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct SourceMode {
    /// The codec.
    pub codec: CodecId,
    /// The method.
    pub method: NativeNameValue,
    /// Options whose effect is not established.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    pub native_options: NativeOptions,
    /// Options that select how the source computes a value that the inputs
    /// and `resolved` state.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    pub source_settings: NativeOptions,
}

/// An axis: a point on the line and its direction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
#[identities(none)]
#[derive(cadmpeg_derive::OneZero)]
pub struct AxisValue {
    /// A point on the line.
    pub origin: FinitePoint3,
    /// The direction.
    pub direction: UnitVector3,
}

/// A plane: a point, the normal, and an in-plane x axis perpendicular to the
/// normal.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
#[identities(none)]
#[derive(cadmpeg_derive::OneZero)]
pub struct PlaneValue {
    /// A point on the plane.
    pub origin: FinitePoint3,
    /// The normal.
    pub normal: UnitVector3,
    /// The in-plane x axis.
    pub x_axis: UnitVector3,
}

impl PlaneValue {
    /// Whether the x axis is perpendicular to the normal within the angular
    /// tolerance. A construction resolves to no plane that fails this; a
    /// decoder that reads one leaves the resolved value out.
    #[must_use]
    pub fn is_orthonormal(&self, tolerances: &Tolerances) -> bool {
        Vector3::from(self.x_axis)
            .dot(Vector3::from(self.normal))
            .abs()
            <= tolerances.angular.get().portable_sin()
    }
}

/// A right-handed orthonormal frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::StructuralOrd)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
#[identities(none)]
#[derive(cadmpeg_derive::OneZero)]
pub struct FrameValue {
    /// The origin.
    pub origin: FinitePoint3,
    /// The x axis.
    pub x_axis: UnitVector3,
    /// The y axis.
    pub y_axis: UnitVector3,
    /// The z axis.
    pub z_axis: UnitVector3,
}

impl FrameValue {
    /// Whether the frame is at the origin with the model axes.
    #[must_use]
    pub fn is_identity(&self) -> bool {
        let origin = self.origin.get();
        origin.x == 0.0
            && origin.y == 0.0
            && origin.z == 0.0
            && self.x_axis == UnitVector3::X_AXIS
            && self.y_axis == UnitVector3::Y_AXIS
            && self.z_axis == UnitVector3::Z_AXIS
    }

    /// The point of the model at the coordinates `point` along the x and the y
    /// axis of the frame.
    #[must_use]
    pub fn model_point(&self, point: Point2) -> Point3 {
        let offset =
            Vector3::from(self.x_axis).scale(point.u) + Vector3::from(self.y_axis).scale(point.v);
        self.origin.get().translated(offset, 1.0)
    }

    /// The frame of an affine transform: its translation and its columns, or
    /// `None` where a column has no unit direction.
    #[must_use]
    pub fn from_transform(transform: &Transform) -> Option<Self> {
        let [x, y, z] = transform.affine_rows();
        let column =
            |index: usize| UnitVector3::normalized(Vector3::new(x[index], y[index], z[index]));
        Some(Self {
            origin: FinitePoint3::new(Point3::new(x[3], y[3], z[3]))?,
            x_axis: column(0)?,
            y_axis: column(1)?,
            z_axis: column(2)?,
        })
    }

    /// The affine map the frame states: its axes as columns, then its
    /// origin.
    #[must_use]
    pub fn to_transform(&self) -> Transform {
        let [x, y, z] = [self.x_axis, self.y_axis, self.z_axis]
            .map(|axis| FiniteVector3::from(axis).components());
        let origin = self.origin.coordinates();
        Transform::from_finite_rows([0, 1, 2].map(|row| [x[row], y[row], z[row], origin[row]]))
    }

    /// The right-handed frame whose z axis is `normal` and whose x axis is
    /// `u_axis`, or `None` where an axis has no unit direction.
    #[must_use]
    pub fn from_normal_and_u_axis(
        origin: FinitePoint3,
        normal: FiniteVector3,
        u_axis: FiniteVector3,
    ) -> Option<Self> {
        Self::from_axes(
            origin,
            UnitVector3::normalized_nonzero(normal)?,
            UnitVector3::normalized_nonzero(u_axis)?,
        )
    }

    /// The right-handed frame of a z axis and an x axis perpendicular to it,
    /// or `None` where the two are parallel. The y axis is computed; the
    /// given axes keep their components.
    #[must_use]
    pub fn from_axes(
        origin: FinitePoint3,
        z_axis: UnitVector3,
        x_axis: UnitVector3,
    ) -> Option<Self> {
        let y_axis = UnitVector3::normalized(z_axis.as_raw().cross(*x_axis.as_raw()))?;
        Some(Self {
            origin,
            x_axis,
            y_axis,
            z_axis,
        })
    }

    /// Whether the axes are perpendicular and right-handed within the angular
    /// tolerance. A construction resolves to no frame that fails this; a
    /// decoder that reads one leaves the resolved value out.
    #[must_use]
    pub fn is_orthonormal(&self, tolerances: &Tolerances) -> bool {
        let tolerance = tolerances.angular.get().portable_sin();
        crate::transform::Transform::from_columns([
            Vector3::from(self.x_axis),
            Vector3::from(self.y_axis),
            Vector3::from(self.z_axis),
        ])
        .is_some_and(|frame| frame.rigid_mirrored(tolerance) == Some(false))
    }
}

/// A curve that a construction resolves to.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
#[identities(none)]
#[derive(cadmpeg_derive::OneZero)]
pub enum CurveValue {
    /// A line segment.
    Segment {
        /// The start point.
        start: FinitePoint3,
        /// The end point.
        end: FinitePoint3,
    },
    /// An arc that runs counterclockwise about `normal` from `start` to
    /// `end`.
    Arc {
        /// The center.
        center: FinitePoint3,
        /// The normal.
        normal: UnitVector3,
        /// The radius.
        radius: PositiveLength,
        /// The start point.
        start: FinitePoint3,
        /// The end point.
        end: FinitePoint3,
    },
    /// A circle.
    Circle {
        /// The center.
        center: FinitePoint3,
        /// The normal.
        normal: UnitVector3,
        /// The radius.
        radius: PositiveLength,
    },
}

cadmpeg_core::named_optional_field!(deserialize_mode, SourceMode, "mode");
cadmpeg_core::named_optional_field!(deserialize_reference, InputReference, "reference");
cadmpeg_core::named_optional_field!(deserialize_resolved<V>, V, "resolved");
cadmpeg_core::named_optional_field!(deserialize_reversed, bool, "reversed");
cadmpeg_core::named_optional_field!(deserialize_role, InputRole, "role");
cadmpeg_core::named_optional_field!(deserialize_solution, u32, "solution");
cadmpeg_core::named_optional_field!(deserialize_value, ScalarDimension, "value");

#[cfg(test)]
mod tests;
