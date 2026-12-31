// SPDX-License-Identifier: Apache-2.0
//! Assembly operations (§6.7).
//!
//! An assembly operation is a feature of the scope that holds an assembly's
//! design: the scope of the assembly definition, or a Fusion root scope with
//! `Feature.component` naming the component. It may name an occurrence owned
//! by any definition its scope spans. The operations place, connect, repeat,
//! and mirror occurrences: [`Place`], [`PlaceSet`], [`Joint`],
//! [`ComponentPattern`], and [`MirrorComponents`]. A [`RigidGroup`] holds
//! occurrences in their relative placement. An assembly feature is a feature
//! whose definition states an [`AssemblyContext`]: it runs its operation over
//! participants, each keyed by the [`ContextEffect`] that states what the
//! feature changes for it.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_derive::DeserializeName;
#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::body::ScaleFactors;
use super::shared::{Joint, PatternLayout};
use crate::design::construction::{kinds, Construction, PlaneValue};
use crate::design::feature::{Feature, FeatureOperation};
use crate::design::ids::FeatureId;
use crate::design::names::InstanceIndex;
use crate::design::options::{NativeOption, NativeOptions};
use crate::design::selection::{OccurrencePath, OrderedSelection, SetSelection};
use crate::ids::OccurrenceId;
use crate::math::Vector3;
use crate::scalar::{FiniteVector3, UnitVector3};
use crate::transform::Transform;

#[cfg(test)]
mod tests;

#[doc(hidden)]
/// How a feature names an occurrence, in the order that decides which of the
/// features that name it creates it (§6.7, Existence).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Namer {
    Combine,
    Placement,
    Creator,
}

pub(crate) fn named_occurrences(
    operation: &FeatureOperation,
) -> Option<(Namer, Vec<&OccurrenceId>)> {
    match operation {
        FeatureOperation::Combine(combine) => {
            let new = combine.new_component.as_ref()?;
            Some((Namer::Combine, vec![&new.occurrence]))
        }
        FeatureOperation::Place(place) => Some((Namer::Placement, vec![&place.occurrence])),
        FeatureOperation::PlaceSet(set) => {
            Some((Namer::Placement, set.occurrences.iter().collect()))
        }
        FeatureOperation::ComponentPattern(pattern) => {
            let instances = pattern.instances.iter();
            let occurrences = instances.flat_map(|instance| &instance.occurrences);
            Some((Namer::Creator, occurrences.collect()))
        }
        FeatureOperation::MirrorComponents(mirror) => {
            let results = mirror.results.iter();
            Some((
                Namer::Creator,
                results.map(|result| &result.occurrence).collect(),
            ))
        }
        _ => None,
    }
}

/// The occurrence that the operation moves, where the occurrence exists before
/// it: a Fusion cut-and-paste, which its item kind names (§6.7).
fn moved_occurrence(operation: &FeatureOperation) -> Option<&OccurrenceId> {
    let FeatureOperation::Place(place) = operation else {
        return None;
    };
    place.is_cut_paste().then_some(&place.occurrence)
}

/// The features that create each occurrence (§6.7, Existence): of the
/// features that name it, those of the first [`Namer`], in arena order, with
/// that [`Namer`]. The first `Placement`
/// in order creates the occurrence, so it exists where any of them is built.
/// A cut-and-paste creates nothing. An occurrence that no other feature names
/// is absent.
#[doc(hidden)]
pub fn creating_features(
    features: &[Feature],
) -> BTreeMap<&OccurrenceId, (Namer, Vec<&FeatureId>)> {
    let mut named: BTreeMap<&OccurrenceId, (Namer, Vec<&FeatureId>)> = BTreeMap::new();
    for feature in features {
        let operation = &feature.definition.operation;
        if moved_occurrence(operation).is_some() {
            continue;
        }
        let Some((namer, occurrences)) = named_occurrences(operation) else {
            continue;
        };
        for occurrence in occurrences {
            let (creating, ids) = named
                .entry(occurrence)
                .or_insert_with(|| (namer, Vec::new()));
            if namer < *creating {
                *creating = namer;
                ids.clear();
            }
            if namer == *creating {
                ids.push(&feature.id);
            }
        }
    }
    named
}

/// The placement of one occurrence, where the source orders a component's
/// placement with its features: a Creo component feature, a Fusion new
/// component, Component Insert, `CopyPaste`, `CutPaste`, or `DerivedInstance`
/// item, or an `App::Link`. The occurrence is a member of the `occurrences`
/// of a definition the scope spans.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct Place {
    /// The occurrence the feature places.
    pub occurrence: OccurrenceId,
    /// The occurrence's base placement where the source stores a placement
    /// that can be bound, as a construction whose steps can be bound. `None`,
    /// with `base: None`, where the source stores no such placement; the value
    /// is then `Occurrence.transform` alone.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_placement"
    )]
    pub placement: Option<Construction<kinds::Frame>>,
    /// The scale the source composes with `placement` on the occurrence,
    /// applied in the placed definition's own axes before `placement`, with
    /// factors an expression can bind. A `PerAxis` scale states no `frame`.
    /// `None` where the source stores no scale, or a scale of one on every
    /// axis.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_scale"
    )]
    pub scale: Option<ScaleFactors>,
    /// What `placement` is relative to.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_base"
    )]
    pub base: Option<PlacementBase>,
    /// The constraints the source stores inside the component's own record.
    /// Each has at least one connector that picks into the placed occurrence.
    pub constraints: Vec<Joint>,
    /// Whether the source positions the occurrence by transform alone and
    /// leaves it free to move.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_packaged"
    )]
    pub packaged: Option<bool>,
    /// Source options whose meaning is not established, and the values of
    /// typed facts whose carrier is unread.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    pub native_options: NativeOptions,
    /// Source options with no design meaning.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    pub source_settings: NativeOptions,
}

impl Place {
    /// Whether this placement is a Fusion `CutPaste` move, which transfers an
    /// existing occurrence to another owner rather than creating one.
    #[must_use]
    pub fn is_cut_paste(&self) -> bool {
        self.source_settings
            .get(&crate::codec_name!("f3d:item_kind"))
            .and_then(NativeOption::literal_text)
            == Some("CutPaste")
    }
}

/// What a `Place` feature's `placement` is relative to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub enum PlacementBase {
    /// The occurrence's placement in its parent's frame.
    Parent,
    /// A placement composed after the transform of the placed definition's
    /// own occurrence in the scope, so the occurrence's base placement is
    /// `placement` · that transform and follows an edit of it.
    OwnOccurrence,
}

/// Several occurrences placed in one feature, each as a `Place` with no
/// `placement`, `base`, or `constraints` would place it: a Fusion Component
/// Insert or `DerivedInstance` item that inserts more than one occurrence.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct PlaceSet {
    /// The occurrences, in source order, each once. Each is a member of the
    /// `occurrences` of a definition the scope spans, and
    /// `Occurrence.transform` holds its placement.
    pub occurrences: Vec<OccurrenceId>,
    /// Source options whose meaning is not established, and the values of
    /// typed facts whose carrier is unread.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    pub native_options: NativeOptions,
    /// Source options with no design meaning.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    pub source_settings: NativeOptions,
}

/// Occurrences held in the placement they have relative to one another, so
/// that they move as one. The group states no pose: a member's pose in the
/// group is its `Occurrence.transform`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct RigidGroup {
    /// The members, as paths from the definition that owns the group; the
    /// empty path is that definition's own origin.
    #[serde(with = "cadmpeg_core::distinct_keys::set")]
    #[cfg_attr(feature = "schema", schemars(with = "BTreeSet<OccurrencePath>"))]
    pub members: BTreeSet<OccurrencePath>,
    /// Source options whose meaning is not established, and the values of
    /// typed facts whose carrier is unread.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    pub native_options: NativeOptions,
    /// Source options with no design meaning.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    pub source_settings: NativeOptions,
}

/// Components repeated along a part-level layout.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct ComponentPattern {
    /// The seeds, each a `Component` pick.
    pub seeds: OrderedSelection,
    /// The layout. A component pattern that follows a pattern is `Follow`.
    pub layout: PatternLayout,
    /// The occurrences the pattern creates. The seed position is not an
    /// instance, and an index the layout counts and `instances` omits is a
    /// skipped instance.
    pub instances: Vec<ComponentInstance>,
    /// Source options whose meaning is not established, and the values of
    /// typed facts whose carrier is unread.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    pub native_options: NativeOptions,
    /// Source options with no design meaning.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    pub source_settings: NativeOptions,
}

/// One instance of a component pattern.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct ComponentInstance {
    /// The instance coordinates.
    pub index: InstanceIndex,
    /// The occurrences of the instance: `occurrences[k]` is the copy of
    /// `seeds[k]`.
    pub occurrences: Vec<OccurrenceId>,
}

/// Components mirrored across a plane.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct MirrorComponents {
    /// The seeds, each a `Component` pick.
    pub seeds: OrderedSelection,
    /// The mirror plane.
    pub plane: Construction<kinds::Plane>,
    /// The results: `results[k]` is the mirror of `seeds[k]`.
    pub results: Vec<MirrorResult>,
    /// Source options whose meaning is not established, and the values of
    /// typed facts whose carrier is unread.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    pub native_options: NativeOptions,
    /// Source options with no design meaning.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    pub source_settings: NativeOptions,
}

/// The mirror of one seed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct MirrorResult {
    /// The resulting occurrence.
    pub occurrence: OccurrenceId,
    /// The result's orientation. `None` is the opposite-hand result, the
    /// seed's placement reflected across the plane.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_orientation"
    )]
    pub orientation: Option<MirrorOrientation>,
}

/// The orientation of a mirror result that is a copy of its seed.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
#[derive(cadmpeg_derive::OneZero)]
pub enum MirrorOrientation {
    /// A copy of the seed, not its mirror image: the seed's placement
    /// reflected across the plane, then the seed reversed along `reversed`, an
    /// axis of the seed's own frame, through the point `about` names.
    SeedAxes {
        /// The reversed axis, or all three.
        reversed: MirrorReversal,
        /// The point the reversal is through. `None`, not stated.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_about"
        )]
        about: Option<MirrorPivot>,
    },
    /// A mode the design does not construct, with the result's stored
    /// placement.
    Native(NonBlankString),
}

/// The axis of the seed's own frame a mirror copy reverses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub enum MirrorReversal {
    /// The X axis.
    X,
    /// The Y axis.
    Y,
    /// The Z axis.
    Z,
    /// All three axes.
    All,
}

/// The point a mirror copy's reversal is through.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub enum MirrorPivot {
    /// The centre of the seed model's box in the seed's own frame.
    ExtentCentre,
    /// The seed's centre of mass.
    CentreOfMass,
    /// The seed's origin.
    Origin,
}

/// The placement of a result with `orientation`, where `seed` places the seed
/// that is mirrored across `plane`.
///
/// The point a reversal is through moves the result along the reversed axis,
/// and for all three axes in any direction. Where that point is not the
/// seed's origin, the placement is the one nearest to `stored`.
///
/// `None` is a `Native` orientation, or arithmetic that leaves the finite
/// range.
#[must_use]
pub fn mirrored_placement(
    plane: &PlaneValue,
    orientation: Option<&MirrorOrientation>,
    seed: Transform,
    stored: Transform,
) -> Option<Transform> {
    let reflected = reflection(plane)?.compose(seed).ok()?;
    let (reversed, about) = match orientation {
        None => return Some(reflected),
        Some(MirrorOrientation::SeedAxes { reversed, about }) => (*reversed, *about),
        Some(MirrorOrientation::Native(_)) => return None,
    };
    let copy = reflected.compose(reversal(reversed)?).ok()?;
    if about == Some(MirrorPivot::Origin) {
        return Some(copy);
    }
    let [x, y, z] = copy.linear_columns();
    let axis = match reversed {
        MirrorReversal::X => x,
        MirrorReversal::Y => y,
        MirrorReversal::Z => z,
        MirrorReversal::All => return Some(copy.with_translation(stored.translation())),
    };
    let axis = Vector3::from(UnitVector3::normalized(axis.get())?);
    let origin = copy.translation().get();
    let along = (stored.translation().get() - origin).dot(axis);
    Some(copy.with_translation(FiniteVector3::new(origin + axis.scale(along))?))
}

fn reflection(plane: &PlaneValue) -> Option<Transform> {
    let n = Vector3::from(plane.normal);
    let origin = plane.origin.get();
    let offset = 2.0 * (origin.x * n.x + origin.y * n.y + origin.z * n.z);
    let component = |i: usize| [n.x, n.y, n.z][i];
    let mut rows = [[0.0; 4]; 3];
    for (row, values) in rows.iter_mut().enumerate() {
        for (column, value) in values.iter_mut().take(3).enumerate() {
            let identity = if row == column { 1.0 } else { 0.0 };
            *value = identity - 2.0 * component(row) * component(column);
        }
        values[3] = offset * component(row);
    }
    Transform::affine(rows)
}

fn reversal(reversed: MirrorReversal) -> Option<Transform> {
    let [x, y, z] = match reversed {
        MirrorReversal::X => [-1.0, 1.0, 1.0],
        MirrorReversal::Y => [1.0, -1.0, 1.0],
        MirrorReversal::Z => [1.0, 1.0, -1.0],
        MirrorReversal::All => [-1.0, -1.0, -1.0],
    };
    Transform::affine([[x, 0.0, 0.0, 0.0], [0.0, y, 0.0, 0.0], [0.0, 0.0, z, 0.0]])
}

/// The context of an assembly feature: the occurrences, or bodies through
/// occurrence contexts, that the feature's operation changes, keyed by what it
/// changes for them. `None` keys the participants whose effect the source does
/// not state. On the wire it is an array of `[effect, selection]` pairs in key
/// order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct AssemblyContext {
    /// The participants, one selection per effect.
    #[serde(with = "cadmpeg_core::distinct_keys::pairs")]
    #[cfg_attr(
        feature = "schema",
        schemars(with = "BTreeSet<(Option<ContextEffect>, SetSelection)>")
    )]
    pub participants: BTreeMap<Option<ContextEffect>, SetSelection>,
}

/// What an assembly feature changes for the participants under it.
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
#[derive(cadmpeg_derive::OneZero)]
pub enum ContextEffect {
    /// Only the participating instances: the result is `instance_bodies` of
    /// the assembly definition at each participant's path.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Instances,
    /// The participants' definitions: each changed definition's scope holds a
    /// resulting feature with `driven_by` naming the feature whose definition
    /// states the context.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Definitions,
    /// An effect whose meaning is not established.
    Native(NonBlankString),
}

cadmpeg_core::named_optional_field!(deserialize_about<T>, T, "about");
cadmpeg_core::named_optional_field!(deserialize_base<T>, T, "base");
cadmpeg_core::named_optional_field!(deserialize_orientation<T>, T, "orientation");
cadmpeg_core::named_optional_field!(deserialize_packaged<T>, T, "packaged");
cadmpeg_core::named_optional_field!(deserialize_placement<T>, T, "placement");
cadmpeg_core::named_optional_field!(deserialize_scale<T>, T, "scale");
