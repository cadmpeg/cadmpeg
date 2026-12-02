// SPDX-License-Identifier: Apache-2.0
//! The parameters a file states, as the decoder reads them: the rows of
//! dimension tables and the assignments of curve relations.

use cadmpeg_core::CodecError;
use cadmpeg_ir::features::{FeatureId, ParameterId};
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length, PositiveReal};

use crate::curve::{CurveExpressionAssignment, CurveExpressionQuantity};
use crate::feature::definitions::FeatureDimension;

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
    use super::{Parameter, ParameterReading};
    use crate::feature::definitions::DimensionValue;
    use cadmpeg_core::CodecError;
    use cadmpeg_ir::scalar::{FiniteReal, Length, PositiveReal};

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
}
