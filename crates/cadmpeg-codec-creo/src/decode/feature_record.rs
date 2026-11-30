// SPDX-License-Identifier: Apache-2.0
//! A feature of the model, as the decoder reads it from the rows.

use std::collections::BTreeMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::features::evaluation::FeatureEvaluation;
use cadmpeg_ir::features::selections::DistinctMembers;
use cadmpeg_ir::features::{Feature, FeatureContent, FeatureId};
use cadmpeg_ir::ids::BodyId;

use super::feature_history::outputs::insert_feature_source_property;
use super::operation::Operation;

/// A value a feature's rows store.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum RowValue {
    Blank,
    Integer(u32),
    Integers(Vec<u32>),
    Reals(Vec<f64>),
    Entity { id: u32, terminated: bool },
    Text(String),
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
    /// The values of the rows that name the feature, in row order.
    pub(super) parameters: Vec<RowParameter>,
    /// The features the rows state that the feature builds on.
    pub(super) dependencies: Vec<FeatureId>,
    /// The bodies of the current geometry that the feature leaves.
    pub(super) outputs: Vec<BodyId>,
    pub(super) native_ref: Option<String>,
    pub(super) copy: ArenaCopy,
}

/// What the feature arena holds of a feature beside what its record states.
/// Conversion reads it; `design` does not.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct ArenaCopy {
    /// The label of a feature whose rows store no name.
    pub(super) label: Option<String>,
    pub(super) ordinal: u64,
    /// Values the decoder computes beside those the rows store.
    pub(super) computed: Vec<RowParameter>,
    pub(super) source_properties: BTreeMap<String, String>,
    pub(super) source_tag: Option<String>,
    pub(super) source_text: Option<String>,
    pub(super) source_content: FeatureContent,
}

impl FeatureRecord {
    /// A feature with an operation and nothing else.
    pub(super) fn new(id: FeatureId, operation: Operation) -> Self {
        Self {
            id,
            name: None,
            operation,
            parameters: Vec::new(),
            dependencies: Vec::new(),
            outputs: Vec::new(),
            native_ref: None,
            copy: ArenaCopy::default(),
        }
    }

    /// The copy of the record that the feature arena holds.
    pub(super) fn arena(&self) -> Result<Feature, CodecError> {
        let copy = &self.copy;
        let parameters = parameter_texts(self.parameters.iter().chain(&copy.computed));
        let mut source_properties = copy.source_properties.clone();
        if !matches!(self.operation, Operation::Native { .. }) {
            for (name, value) in &parameters {
                insert_feature_source_property(
                    &mut source_properties,
                    format_args!("native_parameter.{name}"),
                    value,
                );
            }
        }
        let distinct = |error| CodecError::from(error);
        Ok(Feature {
            product_definition: None,
            id: self.id.clone(),
            ordinal: copy.ordinal,
            name: self.name.clone().or_else(|| copy.label.clone()),
            suppressed: Some(false),
            dependencies: DistinctMembers::try_from(self.dependencies.clone()).map_err(distinct)?,
            source_properties: cadmpeg_core::text::named_entries(
                self.id.as_str(),
                source_properties,
            )?,
            source_tag: copy.source_tag.clone(),
            source_text: copy.source_text.clone(),
            source_content: copy.source_content.clone(),
            evaluation: FeatureEvaluation::new(
                self.operation.arena(&self.id, parameters)?,
                DistinctMembers::try_from(self.outputs.clone()).map_err(distinct)?,
            ),
            native_ref: self.native_ref.clone(),
        })
    }
}

/// The texts of row values by name. A repeated name takes the number of its
/// occurrence.
fn parameter_texts<'a>(
    parameters: impl IntoIterator<Item = &'a RowParameter>,
) -> BTreeMap<String, String> {
    let mut texts = BTreeMap::new();
    for RowParameter { name, value } in parameters {
        let mut key = name.clone();
        let mut occurrence = 2usize;
        while texts.contains_key(&key) {
            key = format!("{name}#{occurrence}");
            occurrence += 1;
        }
        texts.insert(key, value.to_string());
    }
    texts
}
