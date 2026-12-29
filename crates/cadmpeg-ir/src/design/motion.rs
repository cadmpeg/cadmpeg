// SPDX-License-Identifier: Apache-2.0
//! Motion studies, the curves that points trace, and contact between moving
//! parts.

use cadmpeg_core::text::NonBlankString;
#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::expr::Expression;
use super::ids::{ContactSetId, FeatureId, MotionStudyId, MotionTraceId, ParameterId, SketchId};
use super::ops::shared::{DriveAxis, JointConnector};
use super::options::NativeOptions;
use super::refs::ConfigurationRef;
use super::selection::{OccurrencePath, SetSelection};
use crate::ids::{Identity, ProductDefinitionId};
use crate::scalar::FinitePoint3;
use crate::scalar::{FiniteReal, PositiveReal};

/// A timeline along which joints, configurations, and parameters follow keys.
/// The timeline runs over real steps from 0 to `steps`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct MotionStudy {
    /// The study's identity.
    pub id: MotionStudyId,
    /// The product definition whose scope holds the study.
    pub scope: ProductDefinitionId,
    /// The study's name.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_name"
    )]
    pub name: Option<NonBlankString>,
    /// The last step of the timeline.
    pub steps: u32,
    /// The duration of one step in seconds. `None` where the source states
    /// no time.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_step_duration"
    )]
    pub step_duration: Option<PositiveReal>,
    /// The keyed joint coordinates.
    pub joints: Vec<JointTrack>,
    /// The configurations put in force, by step.
    pub configurations: Vec<ConfigurationKey>,
    /// The parameter values put in force, by step.
    pub parameters: Vec<ParameterKey>,
    /// Source options whose effect is not established.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    pub native_options: NativeOptions,
    /// The source's own reference to the record.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_native_ref"
    )]
    pub native_ref: Option<Identity>,
}

arena_record!(MotionStudy, DesignMotionStudy, id);

/// The course of one joint coordinate. Before the first key and after the
/// last the coordinate keeps the value of that key.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct JointTrack {
    /// The joint.
    pub joint: FeatureId,
    /// The joint's freedom.
    pub axis: DriveAxis,
    /// The keys, by increasing step. Two keys at one step are a jump.
    pub keys: Vec<MotionKey>,
    /// How the coordinate runs between each two consecutive keys: one entry
    /// per pair, or none where every segment is linear.
    pub segments: Vec<MotionSegment>,
}

/// The value of a joint coordinate at one step.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct MotionKey {
    /// The step.
    pub step: FiniteReal,
    /// The coordinate, in radians or millimetres.
    pub value: FiniteReal,
    /// The expression that gives the value.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_expression"
    )]
    pub expression: Option<Expression>,
}

/// How a joint coordinate runs between two keys, over the fraction t of the
/// segment from 0 to 1.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub enum MotionSegment {
    /// The fraction of the change is t.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    Linear,
    /// The fraction of the change is t².
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    EaseIn,
    /// The fraction of the change is 1 − (1 − t)².
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    EaseOut,
    /// The fraction of the change is t²(3 − 2t).
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    EaseInOut,
    /// The coordinate keeps the first key's value up to the second key.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    Hold,
    /// The source's formula of the coordinate over the segment.
    Formula {
        /// The text of the formula.
        text: NonBlankString,
        /// The easing that the source stores beside the formula and does not
        /// use.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_easing"
        )]
        easing: Option<NonBlankString>,
    },
    /// A source course whose meaning is not established.
    Native {
        /// The source's name for it.
        name: NonBlankString,
    },
}

/// A configuration put in force from one step on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct ConfigurationKey {
    /// The step.
    pub step: u32,
    /// The configuration.
    pub configuration: ConfigurationRef,
}

/// A parameter value put in force from one step on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct ParameterKey {
    /// The step.
    pub step: u32,
    /// The parameter.
    pub parameter: ParameterId,
    /// The value.
    pub value: Expression,
}

/// The path of a point of a placed part under a motion, held as an entity of
/// a sketch.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct MotionTrace {
    /// The trace's identity.
    pub id: MotionTraceId,
    /// The product definition whose scope holds the trace.
    pub scope: ProductDefinitionId,
    /// The sketch that holds the traced curve.
    pub sketch: SketchId,
    /// The source's name for the curve in the sketch.
    pub curve: NonBlankString,
    /// The placed part that carries the point, outermost occurrence first.
    /// Empty for the scope's own definition.
    pub path: OccurrencePath,
    /// The traced point.
    pub point: JointConnector,
    /// The motion.
    pub motion: TracedMotion,
    /// The number of positions sampled along the motion.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_samples"
    )]
    pub samples: Option<u32>,
    /// The points that the source cached along the curve, in the coordinates
    /// of the scope's definition. The curve is the smooth curve through them.
    pub positions: Vec<FinitePoint3>,
    /// Source options whose effect is not established.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    pub native_options: NativeOptions,
    /// The source's own reference to the record.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_native_ref"
    )]
    pub native_ref: Option<Identity>,
}

arena_record!(MotionTrace, DesignMotionTrace, id);

/// The motion that a trace follows.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub enum TracedMotion {
    /// One joint coordinate run from one value to another.
    Joint {
        /// The joint.
        joint: FeatureId,
        /// The joint's freedom.
        axis: DriveAxis,
        /// The first value, in radians or millimetres.
        from: FiniteReal,
        /// The last value, in radians or millimetres.
        to: FiniteReal,
    },
    /// A motion study.
    Study {
        /// The study.
        study: MotionStudyId,
    },
}

/// Parts whose contact the source treats apart from that of all others.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct ContactSet {
    /// The contact set's identity.
    pub id: ContactSetId,
    /// The product definition whose scope holds the contact set.
    pub scope: ProductDefinitionId,
    /// The contact set's name.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_name"
    )]
    pub name: Option<NonBlankString>,
    /// What the contact means.
    pub purpose: ContactPurpose,
    /// The parts.
    pub members: ContactMembers,
    /// Whether the source applies the set.
    pub active: bool,
    /// Why the parts are in contact, in the user's words.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_reason"
    )]
    pub reason: Option<NonBlankString>,
    /// Source options whose effect is not established.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    pub native_options: NativeOptions,
    /// The source's own reference to the record.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_native_ref"
    )]
    pub native_ref: Option<Identity>,
}

arena_record!(ContactSet, DesignContactSet, id);

/// What a contact set means.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub enum ContactPurpose {
    /// The parts stop one another where they touch as joints move.
    Stop,
    /// The parts touch or overlap by design, so an interference check does
    /// not report them.
    Intended,
}

/// The parts of a contact set.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub enum ContactMembers {
    /// Every part of the scope's definition.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    All,
    /// The picked parts and bodies.
    Selected(SetSelection),
}

cadmpeg_core::named_optional_field!(deserialize_easing<T>, T, "easing");
cadmpeg_core::named_optional_field!(deserialize_expression<T>, T, "expression");
cadmpeg_core::named_optional_field!(deserialize_name<T>, T, "name");
cadmpeg_core::named_optional_field!(deserialize_native_ref<T>, T, "native_ref");
cadmpeg_core::named_optional_field!(deserialize_reason<T>, T, "reason");
cadmpeg_core::named_optional_field!(deserialize_samples<T>, T, "samples");
cadmpeg_core::named_optional_field!(deserialize_step_duration<T>, T, "step_duration");
