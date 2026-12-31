// SPDX-License-Identifier: Apache-2.0
//! Settings that one physics solver states for a model record.
//!
//! A record holds the properties of one solver schema, such as a `PhysX` API
//! schema, on one target. A real value carries the quantity that converts
//! it between unit systems: it is stored in millimetres, kilograms, radians,
//! and seconds raised to the quantity's exponents.

use std::collections::BTreeMap;

#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::design::ids::FeatureId;
use crate::design::units::Quantity;
use crate::ids::{
    ArticulationId, BodyId, ColliderId, OccurrenceId, PhysicalMaterialId, PhysicsSceneId,
    ProductDefinitionId, SolverSettingsId,
};
use crate::references::InstanceTarget;
use crate::scalar::FiniteReal;

/// The model record that solver settings apply to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub enum SolverTarget {
    /// A physics scene.
    Scene {
        /// The scene.
        scene: PhysicsSceneId,
    },
    /// A placed occurrence.
    Occurrence {
        /// The occurrence.
        occurrence: OccurrenceId,
    },
    /// Every placement of a definition.
    Definition {
        /// The definition.
        definition: ProductDefinitionId,
    },
    /// A body.
    Body {
        /// The body.
        body: BodyId,
    },
    /// A collider.
    Collider {
        /// The collider.
        collider: ColliderId,
    },
    /// A design feature whose operation is a joint (§6.7).
    Joint {
        /// The joint feature.
        joint: FeatureId,
    },
    /// A physical material.
    PhysicalMaterial {
        /// The material.
        material: PhysicalMaterialId,
    },
    /// An articulation.
    Articulation {
        /// The articulation.
        articulation: ArticulationId,
    },
}

/// One solver property value.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub enum SolverValue {
    /// A switch.
    Bool {
        /// The value.
        value: bool,
    },
    /// An integer.
    Integer {
        /// The value.
        value: i64,
    },
    /// A real value in the canonical unit of its quantity.
    Real {
        /// The value.
        value: FiniteReal,
        /// The quantity of the value.
        dimension: Quantity,
    },
    /// An infinite real value: no bound.
    Unbounded {
        /// Whether the value is negative infinity.
        negative: bool,
    },
    /// Real values in the canonical unit of their quantity.
    Reals {
        /// The values.
        values: Vec<FiniteReal>,
        /// The quantity of every value.
        dimension: Quantity,
    },
    /// A token from the schema's vocabulary.
    Token {
        /// The token.
        value: String,
    },
    /// Tokens from the schema's vocabulary.
    Tokens {
        /// The tokens.
        values: Vec<String>,
    },
    /// Model records that the property names.
    Targets {
        /// The records.
        targets: Vec<InstanceTarget<SolverTarget>>,
    },
}

/// The properties that one solver schema states for one target.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct SolverSettings {
    /// Globally unique record identity.
    pub id: SolverSettingsId,
    /// The solver, such as `physx`.
    pub solver: String,
    /// The solver schema, with its instance name when the schema applies
    /// more than once, such as `PhysxLimitAPI:angular`.
    pub schema: String,
    /// The record the settings apply to.
    pub target: InstanceTarget<SolverTarget>,
    /// The properties by their schema names.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    pub values: BTreeMap<String, SolverValue>,
}

entity_schema!(SolverSettings, SolverSettings);

impl crate::nodes::Entity for SolverTarget {
    fn topology(&self) -> Option<(&str, &str)> {
        match self {
            Self::Body { body } => Some(("bodies", body.as_str())),
            Self::Scene { .. }
            | Self::Occurrence { .. }
            | Self::Definition { .. }
            | Self::Collider { .. }
            | Self::Joint { .. }
            | Self::PhysicalMaterial { .. }
            | Self::Articulation { .. } => None,
        }
    }
}

#[cfg(test)]
mod tests;
