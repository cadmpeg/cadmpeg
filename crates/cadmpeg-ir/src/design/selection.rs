// SPDX-License-Identifier: Apache-2.0
//! Selections: every operand that picks geometry or design entities.
//!
//! A selection states the state its picks resolve in (`at`), the picks or
//! the rule that gives them (`picks`), and the source's group-level
//! selection record (`native`).

use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::fmt;
use std::marker::PhantomData;

use cadmpeg_core::text::{write_separated, NonBlankString};
use cadmpeg_derive::DeserializeName;
#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize, Serializer};

use super::construction::FrameValue;
use super::dimension::Dimension;
use super::ids::{ContainerId, PublicationId};
use super::names::{CodecId, CodecName, NameKind, NativeName, NativeNameValue, TopoName};
use super::ops::sketch::{Planar, SketchEntity};
use super::refs::{ConfigurationRef, EntityRef, Position};
use crate::brep::Topology;
use crate::design::ids::FeatureId;
use crate::design::ids::{SketchEntityId, SketchId, SpatialSketchEntityId, SpatialSketchId};
use crate::geometry::{InlineCurve, InlineSurface};
use crate::ids::{OccurrenceId, ProductDefinitionId};
use crate::math::Point3;
use crate::members::BodySelectionError;
use crate::scalar::UnitVector3;
use crate::scalar::{Angle, FiniteReal, Length};
use crate::scalar::{FinitePoint2, FinitePoint3};
use crate::structural_order::StructuralOrd;
use crate::topology::parallel::planes;
use crate::topology::Sense;

mod sealed {
    pub trait Order {}
    pub trait Key {}
}

impl sealed::Order for Ordered {}
impl sealed::Order for Unordered {}
impl sealed::Key for Picked {}

/// The order marker of a [`Members`] list.
pub trait MemberOrder: sealed::Order {
    /// Whether the list is sorted by its members' identity keys.
    const SORTED: bool;
}

/// A member list that keeps source order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[derive(cadmpeg_derive::Identities)]
#[identities(none)]
pub struct Ordered;

/// A member list with no order, sorted by its members' identity keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[derive(cadmpeg_derive::Identities)]
#[identities(none)]
pub struct Unordered;

impl MemberOrder for Ordered {
    const SORTED: bool = false;
}

impl MemberOrder for Unordered {
    const SORTED: bool = true;
}

/// A member of a [`Members`] list, distinct from the list's other members by
/// its identity key.
pub trait Keyed: sealed::Key {
    /// The identity key, in the order of §2.5.
    type Key<'a>: Ord
    where
        Self: 'a;

    /// The member's identity key.
    fn key(&self) -> Self::Key<'_>;
}

/// A list of members that are distinct by identity. Distinctness and order
/// read only each member's identity key.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(
    try_from = "Vec<T>",
    bound(deserialize = "T: ::serde::de::DeserializeOwned + Keyed, O: MemberOrder")
)]
pub struct Members<T, O> {
    items: Vec<T>,
    order: PhantomData<O>,
}

impl<T: crate::one_zero::OneZero, O> crate::one_zero::OneZero for Members<T, O> {
    fn one_zero(&mut self) {
        crate::one_zero::OneZero::one_zero(&mut self.items);
    }
}

impl<T, O> Default for Members<T, O> {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            order: PhantomData,
        }
    }
}

impl<T: Keyed, O: MemberOrder> Members<T, O> {
    /// Admits a list of members that are distinct by identity. An
    /// `Unordered` list is sorted by identity key.
    ///
    /// # Errors
    ///
    /// Refuses a list that states a member twice.
    pub fn new(mut items: Vec<T>) -> Result<Self, &'static str> {
        let repeats = {
            let mut keys: Vec<T::Key<'_>> = Vec::with_capacity(items.len());
            for item in &items {
                keys.push(item.key());
            }
            keys.sort();
            keys.windows(2).any(|pair| pair[0] == pair[1])
        };
        if repeats {
            return Err("a member list states a member twice");
        }
        if O::SORTED {
            items.sort_by(|left, right| left.key().cmp(&right.key()));
        }
        Ok(Self {
            items,
            order: PhantomData,
        })
    }
}

impl<T, O> Members<T, O> {
    /// The list of one member.
    #[must_use]
    pub fn one(item: T) -> Self {
        Self {
            items: vec![item],
            order: PhantomData,
        }
    }

    /// The members, in list order.
    #[must_use]
    pub fn as_slice(&self) -> &[T] {
        &self.items
    }

    #[doc = "Consume the checked list in its stored order."]
    pub fn into_vec(self) -> Vec<T> {
        self.items
    }
}

impl<T: Serialize, O> Serialize for Members<T, O> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(&self.items)
    }
}

impl<T: Keyed, O: MemberOrder> TryFrom<Vec<T>> for Members<T, O> {
    type Error = &'static str;

    fn try_from(items: Vec<T>) -> Result<Self, Self::Error> {
        if O::SORTED
            && items.windows(2).any(|pair| pair[0].key() > pair[1].key())
            && !cadmpeg_core::read_session::repair(
                cadmpeg_core::read_session::Repair::Spelling,
                &|| "an unordered member list states its members out of identity-key order".into(),
            )
        {
            return Err("an unordered member list states its members out of identity-key order");
        }
        Self::new(items)
    }
}

#[cfg(feature = "schema")]
impl<T: JsonSchema, O: MemberOrder> JsonSchema for Members<T, O> {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        let order = if O::SORTED { "Unordered" } else { "Ordered" };
        format!("{order}Members_{}", T::schema_name()).into()
    }

    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        let description = if O::SORTED {
            "Members that are distinct by identity, sorted by identity key."
        } else {
            "Members that are distinct by identity, in source order."
        };
        schemars::json_schema!({
            "description": description,
            "type": "array",
            "items": generator.subschema_for::<T>(),
            "uniqueItems": true
        })
    }
}

/// An operand that picks geometry or design entities.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "{O}Selection"))]
#[serde(deny_unknown_fields, bound = "")]
#[derive(cadmpeg_derive::Identities)]
pub struct Selection<O: MemberOrder> {
    /// The state the picks resolve in.
    pub at: Anchor,
    /// The picks, or the rule that gives them.
    pub picks: Picks<O>,
    /// The source's group-level selection record, where it has one.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_native_selections"
    )]
    #[identities(literal)]
    pub native: Option<NativeSelections>,
}

impl<O: MemberOrder> Selection<O> {
    /// A selection of `pick` alone in the state `at`, with no group record.
    #[must_use]
    pub fn one(at: Anchor, pick: Picked) -> Self {
        Self {
            at,
            picks: Picks::Named(Members::one(pick)),
            native: None,
        }
    }

    /// A selection of the listed `picks` in the state `at`, with no group
    /// record.
    ///
    /// # Errors
    ///
    /// Refuses a list that states a pick twice.
    pub fn named(at: Anchor, picks: Vec<Picked>) -> Result<Self, &'static str> {
        Ok(Self {
            at,
            picks: Picks::Named(Members::new(picks)?),
            native: None,
        })
    }

    /// A selection in the state `at` whose members the decoder did not read,
    /// with the source's group record `source`.
    ///
    /// # Errors
    ///
    /// Refuses a blank record.
    pub fn unread_native(at: Anchor, source: impl Into<String>) -> Result<Self, &'static str> {
        let native = vec![source.into()]
            .try_into()
            .map_err(|_| "a native selection is blank")?;
        Ok(Self {
            at,
            picks: Picks::Unread,
            native: Some(native),
        })
    }

    /// The one sketch that every pick lies on: a pick of the sketch, of a
    /// region of it, or of one of its `entities`. `None` where the picks lie
    /// on several sketches, and where one is of another kind or names no
    /// record of `entities`.
    pub fn sketch<'a>(&'a self, entities: &'a [SketchEntity<Planar>]) -> Option<&'a SketchId> {
        let Picks::Named(picks) = &self.picks else {
            return None;
        };
        let mut sketches = BTreeSet::new();
        let mut picked = BTreeSet::new();
        for pick in picks.as_slice() {
            match &pick.target {
                PickTarget::Sketch(sketch)
                | PickTarget::SketchRegion { sketch, .. }
                | PickTarget::SketchLoopRegion { sketch, .. } => {
                    sketches.insert(sketch);
                }
                PickTarget::SketchEntity(entity) => {
                    picked.insert(entity);
                }
                _ => return None,
            }
        }
        if !picked.is_empty() {
            for entity in entities {
                if picked.remove(&entity.id) {
                    sketches.insert(&entity.sketch);
                }
            }
        }
        match sketches.pop_first() {
            Some(sketch) if picked.is_empty() && sketches.is_empty() => Some(sketch),
            _ => None,
        }
    }
}

/// A selection whose picks keep source order.
pub type OrderedSelection = Selection<Ordered>;

/// A selection whose picks carry no order.
pub type SetSelection = Selection<Unordered>;

impl OrderedSelection {
    /// One pick for each whole feature of `features`, in order, at the current
    /// state.
    ///
    /// # Errors
    ///
    /// Refuses a list that states a feature twice.
    pub fn features(features: impl IntoIterator<Item = FeatureId>) -> Result<Self, &'static str> {
        let picks = features
            .into_iter()
            .map(|feature| Picked::new(PickTarget::Feature(feature)))
            .collect();
        Self::named(Anchor::Current, picks)
    }
}

/// The state a selection's picks resolve in.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
#[derive(cadmpeg_derive::Identities)]
pub enum Anchor {
    /// The state entering the feature whose definition holds the selection.
    /// It follows edits that insert features before that feature.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Input,
    /// One fixed state.
    Pinned(Position),
    /// The current geometry of the scope the pick resolves in. It follows
    /// every edit.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Current,
    /// A state of a definition that has no scope in this document, by the
    /// source's own name for it.
    Native(NativeName),
}

/// The members of a selection.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "{O}Picks"))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields,
    bound = ""
)]
#[derive(cadmpeg_derive::Identities)]
pub enum Picks<O: MemberOrder> {
    /// The source holds a selection whose members the decoder did not read.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Unread,
    /// A list of picks.
    Named(Members<Picked, O>),
    /// A rule the source stores instead of a list.
    Rule {
        /// The terms whose results the selection unites.
        terms: Vec<RuleTerm<O>>,
        /// The terms whose results the selection removes.
        excluded: Vec<RuleTerm<O>>,
        /// The rule's result in the anchored state, only as the source cached
        /// it.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_resolved_members"
        )]
        resolved: Option<Members<Picked, O>>,
    },
}

/// One pick of a selection. Its identity key is
/// `(target, context, native, domain)`, and a `Native` pick that carries no
/// native name adds its witness. `resolved` is never part of it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields, from = "PickedWire")]
pub struct Picked {
    /// What the pick picks.
    pub target: PickTarget,
    /// Where the pick resolves, where it is not the definition of the
    /// selection's owner.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context: Option<PickContext>,
    /// The source's own name for the pick.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub native: Option<NativeName>,
    /// The part of the entity that the pick is restricted to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub domain: Option<PickDomain>,
    /// The pick's evaluated geometry as the source cached it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub witness: Option<Witness>,
    /// The entities the pick resolves to in its anchored state, as the source
    /// identifies them there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolved: Option<Vec<EntityRef>>,
    /// How the pick resolved in its anchored state, where it is an alias of
    /// another pick in the same selection or remained unresolved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolution: Option<PickResolution>,
}

/// How a pick resolved in its anchored state, where it is not a standalone
/// unique resolution.
#[derive(
    Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, cadmpeg_derive::DeserializeTagged,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum PickResolution {
    /// Another pick in the same selection resolved to the same entity, making
    /// this pick a proven alias of that selection.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    Alias,
    /// The pick failed to resolve uniquely in its anchored state.
    Unresolved(UnresolvedPick),
}

/// Why a pick remained unresolved against its anchored state.
#[derive(
    Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, cadmpeg_derive::New,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct UnresolvedPick {
    /// The cause of the unresolved outcome.
    pub reason: UnresolvedPickReason,
    /// Candidate entities in the anchored state matched by the pick's evidence,
    /// where candidates exist but do not identify a unique target.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_candidates"
    )]
    pub candidates: Option<Vec<EntityRef>>,
}

/// The reason a pick failed to resolve uniquely against its anchored state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case")]
#[derive(cadmpeg_derive::Identities)]
#[identities(none)]
pub enum UnresolvedPickReason {
    /// No entity in the anchored state matched the pick's operand or identity.
    NotFound,
    /// Two naming sources for the pick resolved to different entities.
    ConflictingIdentities,
    /// Multiple candidate entities in the anchored state matched the pick.
    MultipleCandidates,
    /// The pick's operand identity resolved in a different evaluation than its
    /// anchored state.
    DifferentEvaluation,
}

/// The identity key of a [`Picked`], `(target, context, native, domain)`, in
/// the order of §2.5. A `Native` pick that carries no native name adds its
/// witness, which is then the one statement of what it picks; the witness of
/// any other pick, and `resolved`, are not part of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct PickKey<'a> {
    target: &'a PickTarget,
    context: Option<&'a PickContext>,
    native: Option<&'a NativeName>,
    domain: Option<PickDomainKey<'a>>,
    witness: Option<WitnessKey<'a>>,
}

impl Keyed for Picked {
    type Key<'a> = PickKey<'a>;

    fn key(&self) -> PickKey<'_> {
        let witness = match (&self.target, &self.native) {
            (PickTarget::Native { .. }, None) => self.witness.as_ref().map(WitnessKey),
            _ => None,
        };
        PickKey {
            target: &self.target,
            context: self.context.as_ref(),
            native: self.native.as_ref(),
            domain: self.domain.as_ref().map(PickDomainKey),
            witness,
        }
    }
}

/// A witness in a pick's identity key, compared in the derived structural
/// order of §2.5.
#[derive(Debug, Clone, Copy)]
pub struct WitnessKey<'a>(&'a Witness);

impl PartialEq for WitnessKey<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for WitnessKey<'_> {}

impl PartialOrd for WitnessKey<'_> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for WitnessKey<'_> {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0.structural_cmp(other.0)
    }
}

/// The reading form of [`Picked`].
#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
struct PickedWire {
    /// What the pick picks.
    target: PickTarget,
    /// Where the pick resolves, where it is not the definition of the
    /// selection's owner.
    #[serde(default, deserialize_with = "deserialize_context")]
    context: Option<PickContext>,
    /// The source's own name for the pick.
    #[serde(default, deserialize_with = "deserialize_native_name")]
    native: Option<NativeName>,
    /// The part of the entity that the pick is restricted to.
    #[serde(default, deserialize_with = "deserialize_domain")]
    domain: Option<PickDomain>,
    /// The pick's evaluated geometry as the source cached it.
    #[serde(default, deserialize_with = "deserialize_witness")]
    witness: Option<Witness>,
    /// The entities the pick resolves to in its anchored state, as the source
    /// identifies them there.
    #[serde(default, deserialize_with = "deserialize_resolved_entities")]
    resolved: Option<Vec<EntityRef>>,
    /// How the pick resolved in its anchored state, where it is an alias or
    /// remained unresolved.
    #[serde(default, deserialize_with = "deserialize_pick_resolution")]
    resolution: Option<PickResolution>,
}

impl Picked {
    /// A pick of `target` in the definition of the selection's owner, with no
    /// native name, domain, or cached geometry.
    #[must_use]
    pub const fn new(target: PickTarget) -> Self {
        Self {
            target,
            context: None,
            native: None,
            domain: None,
            witness: None,
            resolved: None,
            resolution: None,
        }
    }

    /// A pick of `target` that the source names by `text`, or `None` where
    /// `text` is blank.
    #[must_use]
    pub fn native_text(
        target: PickTarget,
        codec: CodecId,
        text: impl Into<String>,
    ) -> Option<Self> {
        Some(Self {
            native: Some(NativeName::from_text(codec, text)?),
            ..Self::new(target)
        })
    }

    /// The integers of the source's name for the pick, where it is one.
    #[must_use]
    pub fn native_integers(&self) -> Option<&[i64]> {
        match &self.native.as_ref()?.value {
            NativeNameValue::Integers(values) => Some(values),
            NativeNameValue::Text(_) | NativeNameValue::Bytes(_) => None,
        }
    }

    /// The source's name for the pick, where it is one integer that is a
    /// record number.
    #[must_use]
    pub fn single_native_u32(&self) -> Option<u32> {
        match self.native_integers()? {
            [value] => u32::try_from(*value).ok(),
            _ => None,
        }
    }

    /// The whole occurrence that `path` reaches from the owner's definition.
    #[must_use]
    pub fn component(path: OccurrencePath) -> Self {
        Self {
            context: Some(PickContext::Occurrence(path)),
            ..Self::new(PickTarget::Component)
        }
    }
}

impl From<PickedWire> for Picked {
    fn from(wire: PickedWire) -> Self {
        let PickedWire {
            target,
            context,
            native,
            domain,
            witness,
            resolved,
            resolution,
        } = wire;
        Self {
            target,
            context,
            native,
            domain,
            witness,
            resolved,
            resolution,
        }
    }
}

/// What a pick picks.
#[derive(
    Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, cadmpeg_derive::DeserializeTagged,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
#[derive(cadmpeg_derive::Identities)]
pub enum PickTarget {
    /// A geometric entity, by its structured name.
    Entity(TopoName),
    /// A pick known only by its native name or its witness.
    Native {
        /// The sketch, feature, or container the pick lies in.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_within"
        )]
        within: Option<NativeOwner>,
    },
    /// A sketch.
    Sketch(SketchId),
    /// A sketch entity.
    SketchEntity(SketchEntityId),
    /// A spatial-sketch entity.
    SpatialSketchEntity(SpatialSketchEntityId),
    /// One region of a sketch, by its boundary.
    SketchRegion {
        /// The sketch.
        sketch: SketchId,
        /// The region.
        region: SketchRegion,
    },
    /// One region of a sketch, by the loops of the sketch's loop inventory
    /// that bound it.
    SketchLoopRegion {
        /// The sketch.
        sketch: SketchId,
        /// The index in the sketch's `loops` of the outer boundary.
        outer: u32,
        /// The index in the sketch's `loops` of the boundary of each hole, in
        /// source order.
        holes: Vec<u32>,
    },
    /// A sketch's plane, axes, normal, or origin.
    SketchFrame {
        /// The sketch.
        sketch: SketchId,
        /// The principal entity of the sketch's frame.
        entity: PrincipalEntity,
    },
    /// A datum feature, or one part of it.
    Datum {
        /// The datum feature.
        feature: FeatureId,
        /// The part of the datum.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_part"
        )]
        part: Option<DatumPart>,
    },
    /// An origin plane, axis, point, or frame of the definition the pick
    /// resolves in, or of an ordered container that carries its own origin.
    Principal {
        /// The principal entity.
        entity: PrincipalEntity,
        /// The container whose origin the pick picks.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_container"
        )]
        container: Option<ContainerId>,
    },
    /// A feature as an object.
    Feature(FeatureId),
    /// The whole geometric result of a feature.
    FeatureResult(FeatureId),
    /// The whole result of an ordered container, in the pick's anchored state.
    ContainerResult(ContainerId),
    /// An input of a template instance, from inside the features the
    /// instance generates.
    TemplateInput {
        /// The template instance.
        instance: FeatureId,
        /// The input.
        input: u32,
    },
    /// The occurrence that the pick's context names.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Component,
    /// A published entity.
    Publication(PublicationId),
}

/// The sketch, feature, or container a native pick lies in.
#[derive(
    Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, cadmpeg_derive::DeserializeTagged,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
#[derive(cadmpeg_derive::Identities)]
pub enum NativeOwner {
    /// A sketch.
    Sketch(SketchId),
    /// A spatial sketch.
    SpatialSketch(SpatialSketchId),
    /// A feature.
    Feature(FeatureId),
    /// An ordered container.
    Container(ContainerId),
}

/// Where a pick resolves.
#[derive(
    Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, cadmpeg_derive::DeserializeTagged,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
#[derive(cadmpeg_derive::Identities)]
pub enum PickContext {
    /// In the prototype that the path reaches from the owner's definition.
    Occurrence(OccurrencePath),
    /// In a definition, without a placement.
    Definition(DefinitionRef),
    /// Through an assembly that is not the owner's definition.
    InContext {
        /// The assembly.
        assembly: DefinitionRef,
        /// The owner's own place in the assembly.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_own"
        )]
        own: Option<OccurrencePath>,
        /// The path from the assembly to the target.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_target"
        )]
        target: Option<OccurrencePath>,
    },
}

/// A definition, in a configuration where the source states one.
#[derive(
    Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, cadmpeg_derive::New,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct DefinitionRef {
    /// The definition.
    pub definition: ProductDefinitionId,
    /// The configuration of the definition.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_configuration"
    )]
    pub configuration: Option<ConfigurationRef>,
}

/// A path of occurrences, outermost first.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(transparent)]
#[derive(cadmpeg_derive::Identities)]
pub struct OccurrencePath(pub Vec<PathStep>);

impl OccurrencePath {
    /// The steps below the instance that `occurrences` reaches, outermost
    /// first, where this path leads through that instance: none where it
    /// names the instance itself. The configuration of a step is not read.
    pub fn past<'a>(
        &self,
        occurrences: impl IntoIterator<Item = &'a OccurrenceId>,
    ) -> Option<&[PathStep]> {
        let mut steps = self.0.iter();
        for occurrence in occurrences {
            match &steps.next()?.occurrence {
                StepRef::Occurrence(step) if step == occurrence => {}
                _ => return None,
            }
        }
        Some(steps.as_slice())
    }

    /// Whether this path names the instance that `occurrences` reaches,
    /// outermost first.
    pub fn names<'a>(&self, occurrences: impl IntoIterator<Item = &'a OccurrenceId>) -> bool {
        self.past(occurrences).is_some_and(<[PathStep]>::is_empty)
    }

    /// The occurrence id of every step, or `None` if any step is `Native`.
    #[must_use]
    pub fn occurrence_ids(&self) -> Option<Vec<&OccurrenceId>> {
        self.0
            .iter()
            .map(|step| step.occurrence.occurrence_id())
            .collect()
    }

    /// The occurrence id of the first step, or `None` if the path is empty or
    /// its first step is `Native`.
    #[must_use]
    pub fn first_occurrence_id(&self) -> Option<&OccurrenceId> {
        self.0.first()?.occurrence.occurrence_id()
    }

    /// The occurrence id of the last step, or `None` if the path is empty or
    /// its last step is `Native`.
    #[must_use]
    pub fn last_occurrence_id(&self) -> Option<&OccurrenceId> {
        self.0.last()?.occurrence.occurrence_id()
    }
}

/// The path through occurrences of this document, outermost first, each read
/// in the configuration it uses.
impl FromIterator<OccurrenceId> for OccurrencePath {
    fn from_iter<I: IntoIterator<Item = OccurrenceId>>(path: I) -> Self {
        Self(path.into_iter().map(PathStep::from).collect())
    }
}

/// The steps joined by `/`: an occurrence by its id, a native step by the
/// source's value for it.
impl fmt::Display for OccurrencePath {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write_separated(formatter, &self.0, "/", |formatter, step| {
            match &step.occurrence {
                StepRef::Occurrence(id) => write!(formatter, "{id}"),
                StepRef::Native(name) => write!(formatter, "{:?}", name.value),
            }
        })
    }
}

/// A step through an occurrence of this document, read in the configuration it
/// uses.
impl From<OccurrenceId> for PathStep {
    fn from(occurrence: OccurrenceId) -> Self {
        Self::new(StepRef::Occurrence(occurrence))
    }
}

/// One step of an occurrence path.
#[derive(
    Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, cadmpeg_derive::New,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct PathStep {
    /// The occurrence.
    pub occurrence: StepRef,
    /// The configuration of the step's prototype that the path reads, where
    /// the source stores one with the path. `None` reads the configuration
    /// the occurrence uses.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_configuration"
    )]
    pub configuration: Option<ConfigurationRef>,
}

/// The occurrence of a path step.
#[derive(
    Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, cadmpeg_derive::DeserializeTagged,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
#[derive(cadmpeg_derive::Identities)]
pub enum StepRef {
    /// An occurrence of this document.
    Occurrence(OccurrenceId),
    /// The source's own key for an occurrence that the document does not
    /// hold. Every step after a `Native` step is `Native`.
    Native(NativeName),
}

impl StepRef {
    /// The occurrence id of this step, or `None` if it is `Native`.
    #[must_use]
    pub const fn occurrence_id(&self) -> Option<&OccurrenceId> {
        match self {
            Self::Occurrence(id) => Some(id),
            Self::Native(_) => None,
        }
    }
}

/// An origin plane, axis, point, or frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub enum PrincipalEntity {
    /// The XY plane.
    XyPlane,
    /// The XZ plane.
    XzPlane,
    /// The YZ plane.
    YzPlane,
    /// The X axis.
    XAxis,
    /// The Y axis.
    YAxis,
    /// The Z axis.
    ZAxis,
    /// The origin point.
    Origin,
    /// The frame.
    Frame,
}

impl PickTarget {
    /// Whether this target names a curve or edge, or a sketch entity.
    ///
    /// When `any_kind` is `true`, a multi-kind entity name matches if any of
    /// its kinds is [`NameKind::Curve`] or [`NameKind::Edge`]; otherwise only a
    /// sole `Curve` or `Edge` kind matches.
    #[must_use]
    pub fn picks_curve(&self, any_kind: bool) -> bool {
        match self {
            Self::Entity(name) if any_kind => {
                let kinds = name.kinds();
                kinds.contains(&NameKind::Curve) || kinds.contains(&NameKind::Edge)
            }
            Self::Entity(name) => matches!(name.kind(), Some(NameKind::Edge | NameKind::Curve)),
            Self::SketchEntity(_) | Self::SpatialSketchEntity(_) => true,
            _ => false,
        }
    }

    /// The name of the target in a report, with each identity that it states.
    #[must_use]
    pub fn link_name(&self) -> String {
        match self {
            Self::Entity(name) => {
                let kind = match name.kind() {
                    Some(NameKind::Body) => "body",
                    Some(NameKind::Surface) => "surface",
                    Some(NameKind::Face) => "face",
                    Some(NameKind::Curve) => "curve",
                    Some(NameKind::Edge) => "edge",
                    Some(NameKind::Vertex) => "vertex",
                    None => "model entity",
                };
                let features = name
                    .features()
                    .map(FeatureId::as_str)
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect::<Vec<_>>();
                if features.is_empty() {
                    kind.to_owned()
                } else {
                    format!("{kind} of {}", features.join(" and "))
                }
            }
            Self::Native { within } => match within {
                Some(NativeOwner::Sketch(id)) => format!("native pick in sketch {id}"),
                Some(NativeOwner::SpatialSketch(id)) => {
                    format!("native pick in spatial sketch {id}")
                }
                Some(NativeOwner::Feature(id)) => format!("native pick in feature {id}"),
                Some(NativeOwner::Container(id)) => format!("native pick in container {id}"),
                None => "native pick".to_owned(),
            },
            Self::Sketch(id) => format!("sketch {id}"),
            Self::SketchEntity(id) => format!("sketch entity {id}"),
            Self::SpatialSketchEntity(id) => format!("spatial sketch entity {id}"),
            Self::SketchRegion { sketch, .. } | Self::SketchLoopRegion { sketch, .. } => {
                format!("region of sketch {sketch}")
            }
            Self::SketchFrame { sketch, entity } => format!("{entity:?} of sketch {sketch}"),
            Self::Datum { feature, .. } => format!("datum {feature}"),
            Self::Principal {
                entity,
                container: Some(container),
            } => format!("{entity:?} of container {container}"),
            Self::Principal {
                entity,
                container: None,
            } => format!("{entity:?} of the origin"),
            Self::Feature(id) => format!("feature {id}"),
            Self::FeatureResult(id) => format!("result of feature {id}"),
            Self::ContainerResult(id) => format!("result of container {id}"),
            Self::TemplateInput { instance, input } => {
                format!("input {input} of template instance {instance}")
            }
            Self::Component => "component occurrence".to_owned(),
            Self::Publication(id) => format!("publication {id}"),
        }
    }
}

impl PrincipalEntity {
    /// The principal planes.
    pub const PLANES: [Self; 3] = [Self::XyPlane, Self::XzPlane, Self::YzPlane];

    /// The index in X, Y, Z of the axis that a principal plane does not hold.
    /// `None` for another element.
    #[must_use]
    pub const fn normal_axis(self) -> Option<usize> {
        match self {
            Self::XyPlane => Some(2),
            Self::XzPlane => Some(1),
            Self::YzPlane => Some(0),
            Self::XAxis | Self::YAxis | Self::ZAxis | Self::Origin | Self::Frame => None,
        }
    }

    /// The normal of a principal plane: the axis that the plane does not
    /// hold, in its positive sense. `None` for another element.
    #[must_use]
    pub const fn plane_normal(self) -> Option<UnitVector3> {
        match self.normal_axis() {
            Some(0) => Some(UnitVector3::X_AXIS),
            Some(1) => Some(UnitVector3::Y_AXIS),
            Some(_) => Some(UnitVector3::Z_AXIS),
            None => None,
        }
    }

    /// The sense of `normal` against the normal of this principal plane, and
    /// the signed distance of `origin` from it along that normal. `None`
    /// where the plane through `origin` is not parallel to it within `sine`,
    /// or where this element is no plane.
    #[must_use]
    pub fn plane_distance(
        self,
        origin: Point3,
        normal: UnitVector3,
        sine: f64,
    ) -> Option<(Sense, f64)> {
        let model_origin = Point3::new(0.0, 0.0, 0.0);
        planes((model_origin, self.plane_normal()?), (origin, normal), sine)
    }

    /// The principal plane that the plane through `origin` is parallel to
    /// within `sine`, with the sense and the distance of
    /// [`Self::plane_distance`].
    #[must_use]
    pub fn parallel_plane(
        origin: Point3,
        normal: UnitVector3,
        sine: f64,
    ) -> Option<(Self, Sense, f64)> {
        Self::PLANES.into_iter().find_map(|plane| {
            let (sense, distance) = plane.plane_distance(origin, normal, sine)?;
            Some((plane, sense, distance))
        })
    }
}

/// A part of a datum feature.
#[derive(
    Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, cadmpeg_derive::DeserializeTagged,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
#[derive(cadmpeg_derive::Identities)]
#[identities(none)]
#[derive(cadmpeg_derive::OneZero)]
pub enum DatumPart {
    /// One principal entity of a coordinate-frame datum.
    Principal(PrincipalEntity),
    /// One point of a multi-point datum.
    Point(u32),
}

/// A pick's evaluated geometry as the source cached it: a cache of the pick
/// in its anchored state.
#[derive(
    Debug,
    Clone,
    Default,
    PartialEq,
    Serialize,
    Deserialize,
    cadmpeg_derive::StructuralOrd,
    cadmpeg_derive::New,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct Witness {
    /// A point.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_point"
    )]
    pub point: Option<FinitePoint3>,
    /// A direction.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_direction"
    )]
    pub direction: Option<UnitVector3>,
    /// An edge sample: its two end points.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_endpoints"
    )]
    pub endpoints: Option<[FinitePoint3; 2]>,
    /// A frame.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_frame"
    )]
    pub frame: Option<FrameValue>,
    /// The chain curves.
    pub curves: Vec<InlineCurve>,
    /// A surface.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_surface"
    )]
    pub surface: Option<InlineSurface>,
    /// The face group or body that the source backs up for the pick.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_body"
    )]
    pub body: Option<Box<Topology>>,
}

/// The part of an entity that a pick is restricted to.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
#[derive(cadmpeg_derive::Identities)]
pub enum PickDomain {
    /// An interval in the parameter of the carrier of an edge or of a spatial-sketch curve.
    EdgeInterval {
        /// The start of the interval.
        start: FiniteReal,
        /// The end of the interval.
        end: FiniteReal,
    },
    /// An edge between two limiting elements.
    Limits {
        /// The element that limits the start.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_start"
        )]
        start: Option<Box<Picked>>,
        /// The element that limits the end.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_end"
        )]
        end: Option<Box<Picked>>,
    },
    /// One fragment of a sketch curve cut by its neighbours.
    Fragment(Fragment),
    /// The piece that contains a point.
    Containing(FinitePoint3),
}

impl PickDomain {
    const fn rank(&self) -> u8 {
        match self {
            Self::EdgeInterval { .. } => 0,
            Self::Limits { .. } => 1,
            Self::Fragment(_) => 2,
            Self::Containing(_) => 3,
        }
    }
}

fn by_value(left: f64, right: f64) -> Ordering {
    (left + 0.0).total_cmp(&(right + 0.0))
}

/// The identity key of a [`PickDomain`]: its value, with each limiting pick
/// compared by its own [`PickKey`].
#[derive(Debug, Clone, Copy)]
pub struct PickDomainKey<'a>(&'a PickDomain);

impl PartialEq for PickDomainKey<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for PickDomainKey<'_> {}

impl PartialOrd for PickDomainKey<'_> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for PickDomainKey<'_> {
    fn cmp(&self, other: &Self) -> Ordering {
        fn limit(pick: Option<&Picked>) -> Option<PickKey<'_>> {
            pick.map(Picked::key)
        }
        match (self.0, other.0) {
            (
                PickDomain::EdgeInterval { start, end },
                PickDomain::EdgeInterval {
                    start: other_start,
                    end: other_end,
                },
            ) => by_value(start.get(), other_start.get())
                .then_with(|| by_value(end.get(), other_end.get())),
            (
                PickDomain::Limits { start, end },
                PickDomain::Limits {
                    start: other_start,
                    end: other_end,
                },
            ) => (limit(start.as_deref()), limit(end.as_deref()))
                .cmp(&(limit(other_start.as_deref()), limit(other_end.as_deref()))),
            (PickDomain::Fragment(fragment), PickDomain::Fragment(other_fragment)) => {
                fragment.cmp(other_fragment)
            }
            (PickDomain::Containing(point), PickDomain::Containing(other_point)) => {
                by_value(point.x, other_point.x)
                    .then_with(|| by_value(point.y, other_point.y))
                    .then_with(|| by_value(point.z, other_point.z))
            }
            (left, right) => left.rank().cmp(&right.rank()),
        }
    }
}

/// One term of a rule selection: a rule applied to seeds, extended by a
/// propagation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "{O}RuleTerm"))]
#[serde(deny_unknown_fields, bound = "")]
#[derive(cadmpeg_derive::Identities)]
pub struct RuleTerm<O: MemberOrder> {
    /// The rule.
    pub rule: SelectionRule,
    /// The seeds the rule reads.
    pub seeds: Members<Picked, O>,
    /// The propagation that extends the rule's result. `None` means the
    /// source does not state it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_propagation"
    )]
    pub propagation: Option<Propagation>,
}

/// The rule of a rule term. The kind of a seed decides what a rule reads
/// from it.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
#[derive(cadmpeg_derive::Identities)]
pub enum SelectionRule {
    /// The seeds themselves.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Explicit,
    /// Every entity of a kind in the anchored state. It takes no seeds.
    All {
        /// The kind of entity.
        kind: NameKind,
    },
    /// The entities of a kind that contain or bound a seed, or that a seed
    /// feature or sketch produced.
    Of {
        /// The kind of entity.
        kind: NameKind,
    },
    /// The edges of a loop.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    LoopEdges,
    /// The edges that bound exactly one face of the seed faces, or of the
    /// seed bodies' faces.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Boundary,
    /// The edges or curves connected end to end from each seed.
    Chain {
        /// The pick the chain ends at. `None` is the end of the chain.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_end"
        )]
        end: Option<Box<Picked>>,
    },
    /// The faces reachable from the seed faces without crossing a boundary
    /// face, or the region that boundary curves enclose.
    Region {
        /// The boundary.
        boundary: Members<Picked, Unordered>,
    },
    /// The edges where the seeds' faces meet other faces.
    Intersection {
        /// The faces the seeds' faces meet.
        with: Members<Picked, Unordered>,
    },
    /// Every component instance below the owner's definition that exists in
    /// the anchored state and whose bodies differ when the operation of the
    /// selection's feature is applied to that instance alone. It takes no
    /// seeds and no propagation, and occurs only as a term of an assembly
    /// feature's participants.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Affected,
    /// A source rule whose meaning is not established, written
    /// `codec:rule`.
    Native(#[identities(literal)] CodecName),
}

/// How a rule term extends its result.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
#[derive(cadmpeg_derive::Identities)]
pub enum Propagation {
    /// The source holds propagation off.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Off,
    /// The operation continues past the seeds only where it cannot end
    /// otherwise.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Minimal,
    /// The result extends to the entities connected to it.
    Connected {
        /// The least continuity of a connection.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_connected_continuity"
        )]
        continuity: Option<Continuity>,
        /// The angle tolerance.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_angle"
        )]
        angle: Option<Dimension<Angle>>,
        /// The gap tolerance.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_gap"
        )]
        gap: Option<Dimension<Length>>,
    },
    /// A source propagation whose meaning is not established, written
    /// `codec:propagation`.
    Native(#[identities(literal)] CodecName),
}

/// The continuity of a connection.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
#[derive(cadmpeg_derive::Identities)]
#[identities(none)]
#[derive(cadmpeg_derive::OneZero)]
pub enum Continuity {
    /// Touching.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    G0,
    /// Tangent.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    G1,
    /// Curvature continuous.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    G2,
    /// G3 continuous.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    G3,
    /// A source continuity whose meaning is not established.
    Native(NonBlankString),
}

/// One region of a sketch, by its boundary.
#[derive(
    Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, cadmpeg_derive::New,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct SketchRegion {
    /// The outer boundary.
    pub outer: Vec<BoundaryUse>,
    /// The boundary of each hole.
    pub holes: Vec<Vec<BoundaryUse>>,
}

/// A use of a sketch entity in a region's boundary.
#[derive(
    Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, cadmpeg_derive::New,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct BoundaryUse {
    /// The sketch entity.
    pub entity: SketchEntityId,
    /// The fragment of the entity that the boundary uses.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_fragment"
    )]
    pub fragment: Option<Fragment>,
    /// Whether the ring runs the use against the entity's parameter
    /// direction. `None` means not stated.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_reversed"
    )]
    #[identities(literal)]
    pub reversed: Option<bool>,
}

impl BoundaryUse {
    /// A use of the whole entity, with no stated direction.
    #[must_use]
    pub const fn whole(entity: SketchEntityId) -> Self {
        Self {
            entity,
            fragment: None,
            reversed: None,
        }
    }
}

/// One fragment of a curve that its neighbours cut into pieces.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
#[identities(none)]
#[derive(cadmpeg_derive::OneZero)]
pub struct Fragment {
    /// The fragment, counted from 0.
    pub index: u32,
    /// The number of fragments.
    pub count: u32,
    /// The start and the end of the fragment, in sketch coordinates, in the
    /// curve's parameter direction. `None` means not stated.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_ends"
    )]
    pub ends: Option<[FinitePoint2; 2]>,
}

impl Fragment {
    /// The `index`-th of `count` fragments, with no stated ends.
    #[must_use]
    pub const fn of(index: u32, count: u32) -> Self {
        Self {
            index,
            count,
            ends: None,
        }
    }
}

impl Eq for Fragment {}

impl PartialOrd for Fragment {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Fragment {
    /// By its fields in declared order, the ends by value (§2.5).
    fn cmp(&self, other: &Self) -> Ordering {
        (self.index, self.count)
            .cmp(&(other.index, other.count))
            .then_with(|| self.ends.structural_cmp(&other.ends))
    }
}

cadmpeg_core::named_optional_field!(deserialize_angle, Dimension<Angle>, "angle");
cadmpeg_core::named_optional_field!(deserialize_body, Box<Topology>, "body");
cadmpeg_core::named_optional_field!(deserialize_candidates, Vec<EntityRef>, "candidates");
cadmpeg_core::named_optional_field!(deserialize_configuration, ConfigurationRef, "configuration");
cadmpeg_core::named_optional_field!(deserialize_container, ContainerId, "container");
cadmpeg_core::named_optional_field!(deserialize_context, PickContext, "context");
cadmpeg_core::named_optional_field!(deserialize_connected_continuity, Continuity, "continuity");
cadmpeg_core::named_optional_field!(deserialize_direction, UnitVector3, "direction");
cadmpeg_core::named_optional_field!(deserialize_domain, PickDomain, "domain");
cadmpeg_core::named_optional_field!(deserialize_end, Box<Picked>, "end");
cadmpeg_core::named_optional_field!(deserialize_endpoints, [FinitePoint3; 2], "endpoints");
cadmpeg_core::named_optional_field!(deserialize_ends, [FinitePoint2; 2], "ends");
cadmpeg_core::named_optional_field!(deserialize_fragment, Fragment, "fragment");
cadmpeg_core::named_optional_field!(deserialize_frame, FrameValue, "frame");
cadmpeg_core::named_optional_field!(deserialize_gap, Dimension<Length>, "gap");
cadmpeg_core::named_optional_field!(deserialize_native_name, NativeName, "native");
cadmpeg_core::named_optional_field!(deserialize_native_selections, NativeSelections, "native");
cadmpeg_core::named_optional_field!(deserialize_own, OccurrencePath, "own");
cadmpeg_core::named_optional_field!(deserialize_part, DatumPart, "part");
cadmpeg_core::named_optional_field!(deserialize_pick_resolution, PickResolution, "resolution");
cadmpeg_core::named_optional_field!(deserialize_point, FinitePoint3, "point");
cadmpeg_core::named_optional_field!(deserialize_propagation, Propagation, "propagation");
cadmpeg_core::named_optional_field!(deserialize_resolved_members<O>, Members<Picked, O>, "resolved");
cadmpeg_core::named_optional_field!(deserialize_resolved_entities, Vec<EntityRef>, "resolved");
cadmpeg_core::named_optional_field!(deserialize_reversed, bool, "reversed");
cadmpeg_core::named_optional_field!(deserialize_start, Box<Picked>, "start");
cadmpeg_core::named_optional_field!(deserialize_surface, InlineSurface, "surface");
cadmpeg_core::named_optional_field!(deserialize_target, OccurrencePath, "target");
cadmpeg_core::named_optional_field!(deserialize_within, NativeOwner, "within");
cadmpeg_core::named_optional_field!(deserialize_witness, Witness, "witness");

/// Nonempty distinct nonblank native selection names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(transparent)]
pub struct NativeSelections(pub(crate) Vec<String>);

one_zero_wrapper!(NativeSelections);

impl TryFrom<Vec<String>> for NativeSelections {
    type Error = BodySelectionError;
    fn try_from(value: Vec<String>) -> Result<Self, Self::Error> {
        if value.is_empty() {
            return Err(BodySelectionError::Empty);
        }
        if value.iter().any(|name| name.trim().is_empty()) {
            return Err(BodySelectionError::BlankNativeMember);
        }
        if !crate::members::distinct(&value, |_| true) {
            return Err(BodySelectionError::RepeatedNativeMember);
        }
        Ok(Self(value))
    }
}

impl NativeSelections {
    /// The native names in source order.
    pub fn as_slice(&self) -> &[String] {
        &self.0
    }
}

impl IntoIterator for NativeSelections {
    type Item = String;
    type IntoIter = std::vec::IntoIter<String>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

impl std::ops::Deref for NativeSelections {
    type Target = [String];
    fn deref(&self) -> &[String] {
        &self.0
    }
}

impl<'de> Deserialize<'de> for NativeSelections {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        cadmpeg_core::absent_key::deserialize_admitted(deserializer, |values: Vec<String>| {
            Self::try_from(values)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::PrincipalEntity;
    use crate::math::Point3;
    use crate::scalar::UnitVector3;
    use crate::topology::Sense;

    #[test]
    fn a_principal_plane_gives_the_sense_and_distance_of_a_parallel_plane() {
        let at = Point3::new(1.0, 2.0, 3.0);
        for (normal, plane, distance) in [
            (UnitVector3::Z_AXIS, PrincipalEntity::XyPlane, 3.0),
            (UnitVector3::Y_AXIS, PrincipalEntity::XzPlane, 2.0),
            (UnitVector3::X_AXIS, PrincipalEntity::YzPlane, 1.0),
        ] {
            assert_eq!(
                PrincipalEntity::parallel_plane(at, normal, 1e-9),
                Some((plane, Sense::Forward, distance))
            );
            assert_eq!(
                PrincipalEntity::parallel_plane(at, normal.negated(), 1e-9),
                Some((plane, Sense::Reversed, distance))
            );
        }
        assert_eq!(
            PrincipalEntity::XyPlane.plane_distance(at, UnitVector3::X_AXIS, 1e-9),
            None
        );
        assert_eq!(
            PrincipalEntity::Frame.plane_distance(at, UnitVector3::Z_AXIS, 1e-9),
            None
        );
    }
}
