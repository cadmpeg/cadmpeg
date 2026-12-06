// SPDX-License-Identifier: Apache-2.0
//! A feature of the model, as the decoder reads it from the rows.

use std::collections::BTreeSet;

use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::ids::BodyId;

use super::operation::Operation;
use crate::feature::schema::SchemaClass;

/// A value a feature's rows store.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum RowValue {
    Blank,
    Integer(u32),
    Integers(Vec<u32>),
    Reals(Vec<f64>),
    Entity {
        id: u32,
        terminated: bool,
    },
    Text(String),
    /// A revolution through a full turn.
    FullTurn,
    /// The entities a table of the feature generates from its section.
    Generated(Vec<GeneratedEntity>),
}

/// An entity a feature generates from an entity of its section, with the
/// class of its table entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct GeneratedEntity {
    pub(super) entity: u32,
    pub(super) source: u32,
    pub(super) class: u32,
}

impl std::fmt::Display for RowValue {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        fn list<T: std::fmt::Display>(
            formatter: &mut std::fmt::Formatter<'_>,
            values: &[T],
        ) -> std::fmt::Result {
            for (index, value) in values.iter().enumerate() {
                if index > 0 {
                    formatter.write_str(",")?;
                }
                write!(formatter, "{value}")?;
            }
            Ok(())
        }
        match self {
            Self::Blank => formatter.write_str("empty"),
            Self::Integer(value) => write!(formatter, "{value}"),
            Self::Integers(values) => list(formatter, values),
            Self::Reals(values) => list(formatter, values),
            Self::Entity { id, terminated } => write!(
                formatter,
                "entity:{id}{}",
                if *terminated { ":terminated" } else { "" }
            ),
            Self::Text(text) => formatter.write_str(text),
            Self::FullTurn => formatter.write_str("full_turn"),
            Self::Generated(entities) => list(
                formatter,
                &entities
                    .iter()
                    .map(|generated| generated.entity)
                    .collect::<Vec<_>>(),
            ),
        }
    }
}

/// A value of a feature's rows under its stored name. A name may repeat.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct RowParameter {
    pub(super) name: String,
    pub(super) value: RowValue,
}

/// A feature of the model.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct FeatureRecord {
    pub(super) id: FeatureId,
    /// The name the file stores.
    pub(super) name: Option<String>,
    pub(super) operation: Operation,
    pub(super) class: Option<SchemaClass>,
    /// Schema classes stated by the feature's rows, independently of consensus.
    pub(super) row_classes: BTreeSet<SchemaClass>,
    /// The family in the display name the file stores for the operation.
    pub(super) family: Option<String>,
    /// Whether the rows hold choices of the feature, whose meaning the decoder
    /// does not read.
    pub(super) choices: bool,
    /// The values of the rows that name the feature, in row order.
    pub(super) parameters: Vec<RowParameter>,
    /// The admitted source recipe and its exact stored name.
    pub(super) recipe: Option<crate::feature::operations::FeatureRecipe>,
    /// The admitted recipe's parent feature, when that feature is present.
    pub(super) recipe_parent: Option<FeatureId>,
    /// The features the rows state that the feature builds on.
    pub(super) dependencies: Vec<FeatureId>,
    /// The bodies of the current geometry that the feature leaves.
    pub(super) outputs: Vec<BodyId>,
    pub(super) native_ref: Option<String>,
}

impl FeatureRecord {
    /// A feature with an operation and nothing else.
    pub(super) fn new(id: FeatureId, operation: Operation) -> Self {
        Self {
            id,
            name: None,
            operation,
            class: None,
            row_classes: BTreeSet::new(),
            family: None,
            choices: false,
            parameters: Vec::new(),
            recipe: None,
            recipe_parent: None,
            dependencies: Vec::new(),
            outputs: Vec::new(),
            native_ref: None,
        }
    }
}
