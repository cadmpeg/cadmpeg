// SPDX-License-Identifier: Apache-2.0
//! The parameters a file states, as the decoder reads them: the rows of
//! dimension tables and the assignments of curve relations.

use std::collections::BTreeMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::features::parameters::{DesignParameter, DimensionDisplay, ParameterValue};
use cadmpeg_ir::features::selections::DistinctMembers;
use cadmpeg_ir::features::{FeatureId, ParameterId};
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length, PositiveReal};

use crate::curve::{CurveExpressionAssignment, CurveExpressionQuantity};
use crate::feature::definitions::FeatureDimension;

use super::feature_history::dimensions::dimension_measurement_value;

/// The value of a parameter.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum ParameterReading {
    Length(Length),
    Angle(Angle),
    Real(FiniteReal),
    Text(String),
    /// A relation value of a quantity that is no length, angle or real.
    Quantity(CurveExpressionQuantity),
}

/// The record that states a parameter.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum ParameterSource {
    /// A row of a section's dimension table.
    Dimension {
        definition: u32,
        row: usize,
        dimension: FeatureDimension,
    },
    /// An assignment of a curve relation.
    Assignment {
        ordinal: usize,
        assignment: CurveExpressionAssignment,
        /// The names the text reads that no assignment and no dimension has.
        external: Vec<String>,
        /// The names the text reads that more than one assignment has.
        ambiguous: Vec<String>,
        /// The names the text reads that close a cycle of the relation.
        cyclic: Vec<String>,
    },
}

/// One parameter of the file.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Parameter {
    pub(super) id: ParameterId,
    pub(super) owner: FeatureId,
    /// The parameter's place in the dependency order of its record.
    pub(super) ordinal: u32,
    pub(super) name: String,
    pub(super) reading: Option<ParameterReading>,
    pub(super) source: ParameterSource,
    /// The parameters the record reads, without those that close a cycle.
    pub(super) dependencies: Vec<ParameterId>,
    pub(super) native_ref: String,
}

impl Parameter {
    /// The parameter with its length in millimetres.
    pub(super) fn read(
        mut stored: Self,
        length_scale_mm: Option<PositiveReal>,
    ) -> Result<Self, CodecError> {
        if let (Some(scale), Some(ParameterReading::Length(length))) =
            (length_scale_mm, &mut stored.reading)
        {
            *length = Length::new(length.get() * scale.get()).ok_or_else(|| {
                CodecError::NotImplemented("Creo scaled length must be finite".into())
            })?;
        }
        Ok(stored)
    }

    /// The parameter arena's copy of the parameter.
    pub(super) fn arena(&self) -> Result<DesignParameter, CodecError> {
        Ok(DesignParameter {
            product_definition: None,
            id: self.id.clone(),
            owner: Some(self.owner.clone()),
            ordinal: self.ordinal,
            name: self.name.clone(),
            expression: match &self.source {
                ParameterSource::Dimension { dimension, .. } => {
                    dimension_measurement_value(dimension)
                        .map(|value| value.to_string())
                        .unwrap_or_default()
                }
                ParameterSource::Assignment { assignment, .. } => assignment.expression.clone(),
            },
            display: match &self.source {
                ParameterSource::Dimension { dimension, .. } => match dimension.dimension_type {
                    0x03 => Some(DimensionDisplay::Radius),
                    0x04 => Some(DimensionDisplay::Diameter),
                    _ => None,
                },
                ParameterSource::Assignment { .. } => None,
            },
            value: match &self.reading {
                Some(ParameterReading::Length(value)) => Some(ParameterValue::Length(*value)),
                Some(ParameterReading::Angle(value)) => Some(ParameterValue::Angle(*value)),
                Some(ParameterReading::Real(value)) => Some(ParameterValue::Real(*value)),
                Some(ParameterReading::Text(value)) => Some(ParameterValue::String(value.clone())),
                Some(ParameterReading::Quantity(_)) | None => None,
            },
            dependencies: DistinctMembers::try_from(self.dependencies.clone())?,
            properties: cadmpeg_core::text::named_entries(
                self.id.as_str(),
                self.arena_properties(),
            )?,
            pmi: None,
            native_ref: Some(self.native_ref.clone()),
        })
    }

    fn arena_properties(&self) -> BTreeMap<String, String> {
        let mut properties = BTreeMap::new();
        let mut insert = |name: &str, value: String| {
            properties.insert(name.to_owned(), value);
        };
        match &self.source {
            ParameterSource::Dimension {
                definition,
                row,
                dimension,
            } => {
                insert("definition_id", definition.to_string());
                insert("source_ordinal", row.to_string());
                insert("external_id", dimension.external_id.to_string());
                insert("dimension_type", dimension.dimension_type.to_string());
                insert("direction_byte", dimension.direction_byte.to_string());
                if let Some(auxiliary) = dimension.auxiliary_value {
                    insert("auxiliary_value", auxiliary.to_string());
                }
                if dimension_measurement_value(dimension).is_none() {
                    insert("value_state", "unresolved".to_owned());
                }
                let token = dimension.value.unresolved_token();
                let encoding = match token {
                    Some([0x00, _, _]) => Some("three_byte_placeholder"),
                    Some([0x01, _, _, _]) => Some("four_byte_placeholder"),
                    _ => None,
                };
                if let (Some(token), Some(encoding)) = (token, encoding) {
                    insert("value_encoding", encoding.to_owned());
                    insert(
                        "value_token",
                        token
                            .iter()
                            .flat_map(|byte| [byte >> 4, byte & 0x0f])
                            .filter_map(|nibble| char::from_digit(nibble.into(), 16))
                            .collect(),
                    );
                }
            }
            ParameterSource::Assignment {
                ordinal,
                assignment,
                external,
                ambiguous,
                cyclic,
            } => {
                let independent = assignment
                    .dependencies
                    .iter()
                    .filter(|name| name.eq_ignore_ascii_case("t"))
                    .cloned()
                    .collect::<Vec<_>>();
                for (name, names) in [
                    ("external_dependencies", external),
                    ("ambiguous_dependencies", ambiguous),
                    ("independent_variables", &independent),
                    ("cyclic_dependencies", cyclic),
                ] {
                    if !names.is_empty() {
                        insert(name, names.join(","));
                    }
                }
                insert("source_assignment_ordinal", ordinal.to_string());
                insert("activation", assignment.activation.token().to_owned());
                if let Some((source_name, declared_unit)) = assignment.parameter_target() {
                    if let Some(unit) = declared_unit {
                        insert("declared_unit", unit.to_owned());
                    }
                    if source_name != self.name {
                        insert("source_name", source_name.to_owned());
                    }
                }
                if let Some(ParameterReading::Quantity(quantity)) = &self.reading {
                    let [length, mass, time, angle, temperature] = quantity.powers();
                    insert("evaluated_canonical_value", quantity.value().to_string());
                    insert(
                        "evaluated_dimension",
                        format!(
                            "length:{length},mass:{mass},time:{time},angle:{angle},\
                             temperature:{temperature}"
                        ),
                    );
                }
            }
        }
        properties
    }
}

#[cfg(test)]
pub(super) mod test_support {
    use super::{Parameter, ParameterReading, ParameterSource};
    use crate::curve::{
        CurveExpressionActivation, CurveExpressionAssignment, CurveExpressionTarget,
    };
    use crate::feature::definitions::{DimensionValue, FeatureDimension};
    use cadmpeg_ir::features::{FeatureId, ParameterId};
    use cadmpeg_ir::scalar::Length;

    fn parameter(
        key: u32,
        name: String,
        reading: Option<ParameterReading>,
        source: ParameterSource,
    ) -> Parameter {
        Parameter {
            id: ParameterId::mint(format!("creo:featdefs:parameter#917:{key}"))
                .expect("identity grammar"),
            owner: FeatureId::mint("creo:model:feature#40").expect("identity grammar"),
            ordinal: 0,
            name,
            reading,
            source,
            dependencies: Vec::new(),
            native_ref: "creo:featdefs:sketch#917".to_owned(),
        }
    }

    /// A linear section dimension.
    pub(in crate::decode) fn dimension(key: u32, value: DimensionValue) -> Parameter {
        parameter(
            key,
            format!("d{key}"),
            value
                .resolved()
                .and_then(Length::new)
                .map(ParameterReading::Length),
            ParameterSource::Dimension {
                definition: 917,
                row: 0,
                dimension: FeatureDimension {
                    dimension_type: 1,
                    value,
                    value_body: Vec::new(),
                    direction_byte: 0,
                    auxiliary_value: None,
                    auxiliary_body: Vec::new(),
                    external_id: key,
                    references: None,
                    offset: 0,
                },
            },
        )
    }

    /// A relation assignment with no dependencies.
    pub(in crate::decode) fn assignment(
        key: u32,
        name: &str,
        expression: &str,
        reading: Option<ParameterReading>,
    ) -> Parameter {
        parameter(
            key,
            name.to_owned(),
            reading,
            ParameterSource::Assignment {
                ordinal: 0,
                assignment: CurveExpressionAssignment {
                    target: CurveExpressionTarget::Parameter {
                        name: name.to_owned(),
                        declared_unit: None,
                    },
                    expression: expression.to_owned(),
                    dependencies: Vec::new(),
                    value: None,
                    activation: CurveExpressionActivation::Active,
                    offset: 0,
                },
                external: Vec::new(),
                ambiguous: Vec::new(),
                cyclic: Vec::new(),
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::{assignment, dimension};
    use super::{Parameter, ParameterReading, ParameterSource};
    use crate::feature::definitions::DimensionValue;
    use cadmpeg_core::CodecError;
    use cadmpeg_ir::scalar::{FiniteReal, Length, PositiveReal};
    use std::collections::BTreeMap;

    fn properties(parameter: &Parameter) -> BTreeMap<String, String> {
        parameter
            .arena()
            .expect("arena parameter")
            .properties
            .into_iter()
            .map(|(name, value)| (name.as_str().to_owned(), value))
            .collect()
    }

    fn entries(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect()
    }

    #[test]
    fn only_a_length_is_in_millimetres_after_the_read() {
        let inch = PositiveReal::new(25.4);
        let length = dimension(1, DimensionValue::Resolved(2.0));
        assert_eq!(
            Parameter::read(length, inch).expect("length").reading,
            Length::new(50.8).map(ParameterReading::Length)
        );
        let real = assignment(
            2,
            "count",
            "2",
            FiniteReal::new(2.0).map(ParameterReading::Real),
        );
        assert_eq!(Parameter::read(real.clone(), inch).expect("real"), real);
    }

    #[test]
    fn a_length_outside_the_millimetre_range_refuses_the_parameter() {
        assert!(matches!(
            Parameter::read(
                dimension(1, DimensionValue::Resolved(f64::MAX)),
                PositiveReal::new(25.4)
            ),
            Err(CodecError::NotImplemented(_))
        ));
    }

    #[test]
    fn an_unread_dimension_keeps_its_token() {
        let unread = dimension(3, DimensionValue::UnresolvedToken(vec![0x00, 0x0a, 0xff]));
        assert_eq!(unread.arena().expect("arena parameter").expression, "");
        assert_eq!(
            properties(&unread),
            entries(&[
                ("definition_id", "917"),
                ("dimension_type", "1"),
                ("direction_byte", "0"),
                ("external_id", "3"),
                ("source_ordinal", "0"),
                ("value_encoding", "three_byte_placeholder"),
                ("value_state", "unresolved"),
                ("value_token", "000aff"),
            ])
        );
    }

    #[test]
    fn an_assignment_keeps_the_names_it_does_not_resolve() {
        let mut parameter = assignment(1, "x", "x2+t+a+b+c", None);
        parameter.name = "x#2".to_owned();
        if let ParameterSource::Assignment {
            ordinal,
            assignment,
            external,
            ambiguous,
            cyclic,
        } = &mut parameter.source
        {
            *ordinal = 4;
            assignment.dependencies = vec!["x2".to_owned(), "T".to_owned()];
            *external = vec!["a".to_owned(), "x2".to_owned()];
            *ambiguous = vec!["b".to_owned()];
            *cyclic = vec!["c".to_owned()];
        }
        assert_eq!(
            properties(&parameter),
            entries(&[
                ("activation", "active"),
                ("ambiguous_dependencies", "b"),
                ("cyclic_dependencies", "c"),
                ("external_dependencies", "a,x2"),
                ("independent_variables", "T"),
                ("source_assignment_ordinal", "4"),
                ("source_name", "x"),
            ])
        );
    }
}
