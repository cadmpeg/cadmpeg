// SPDX-License-Identifier: Apache-2.0
//! Source-native attributes attached to IR entities.

use std::collections::BTreeMap;

#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::design::ids::SketchId;
use crate::design::ids::{ConfigurationId, FeatureId, ParameterId};
use crate::design::units::Quantity;
use crate::drawings::DrawingId;
use crate::ids::{
    AttributeId, BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, OccurrenceId, PmiId, PointId,
    ProductDefinitionId, RegionId, ShellId, SurfaceId, VertexId,
};
use crate::references::InstanceTarget;
use crate::scalar::FiniteReal;
use cadmpeg_core::text::NonBlankString;

/// An entity which owns a source attribute.
#[derive(
    Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, cadmpeg_derive::DeserializeTagged,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub enum AttributeTarget {
    /// Attribute is owned by the document as a whole, not a specific entity.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Document,
    /// Attribute is owned by a body.
    Body(BodyId),
    /// Attribute is owned by a face.
    Face(FaceId),
    /// Attribute is owned by a shell.
    Shell(ShellId),
    /// Attribute is owned by a loop.
    Loop(LoopId),
    /// Attribute is owned by a coedge.
    Coedge(CoedgeId),
    /// Attribute is owned by an edge.
    Edge(EdgeId),
    /// Attribute is owned by a vertex.
    Vertex(VertexId),
    /// Attribute is owned by a region.
    Region(RegionId),
    /// Attribute is owned by a surface carrier.
    Surface(SurfaceId),
    /// Attribute is owned by a curve carrier.
    Curve(CurveId),
    /// Attribute is owned by a point carrier.
    Point(PointId),
    /// Attribute is owned by a feature of the design.
    Feature(FeatureId),
    /// Attribute is owned by a sketch of the design.
    Sketch(SketchId),
    /// Attribute is owned by a design parameter.
    Parameter(ParameterId),
    /// Attribute is owned by a product definition.
    ProductDefinition(ProductDefinitionId),
    /// Attribute is owned by an occurrence.
    Occurrence(OccurrenceId),
    /// Attribute is owned by a tessellation, by its id.
    Tessellation(crate::tessellation::TessellationId),
    /// Attribute is owned by a PMI annotation.
    Pmi(PmiId),
    /// Attribute is owned by a drawing record.
    Drawing(DrawingId),
    /// A configuration's own value of the like-named attribute of its
    /// scope's definition.
    Configuration(ConfigurationId),
    /// Attribute is owned by a neutral record that no other arm names: the
    /// field name of its arena in the model, the design, or the topology, and
    /// its id.
    Record {
        /// The arena's field name.
        arena: NonBlankString,
        /// The record's id.
        id: crate::ids::Identity,
    },
}

/// One ordered typed value from a source attribute record.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub enum AttributeValue {
    /// A signed integer value.
    Integer(i64),
    /// A floating-point value.
    Float(#[cfg_attr(feature = "schema", schemars(with = "f64"))] FiniteReal),
    /// A number with a dimension.
    Quantity {
        /// The number, in the canonical unit of `quantity`.
        #[cfg_attr(feature = "schema", schemars(with = "f64"))]
        value: FiniteReal,
        /// The exponents of the number's dimension.
        quantity: Quantity,
    },
    /// A text value.
    String(String),
    /// A boolean value.
    Boolean(bool),
    /// A link to a local object, by the source's object name.
    Reference(String),
    /// The design parameter that a property is where the source states its
    /// value by an expression.
    Parameter(ParameterId),
    /// A fixed- or variable-length numeric vector value.
    Vector(#[cfg_attr(feature = "schema", schemars(with = "Vec<f64>"))] Vec<FiniteReal>),
    /// A link to sub-elements of a local object.
    SubReference {
        /// The source's object name, or `None` for the attribute's own
        /// object.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_object"
        )]
        object: Option<String>,
        /// The source's sub-element names, in source order.
        subelements: Vec<String>,
    },
    /// A link to an object of another document.
    ExternalReference {
        /// The other document.
        document: String,
        /// The source's object name in that document, or `None` for the
        /// document itself.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_object"
        )]
        object: Option<String>,
        /// The source's sub-element names, in source order.
        subelements: Vec<String>,
    },
    /// An empty link slot.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    EmptyReference,
}

/// A typed JSON value.
///
/// Its nesting has no ceiling of its own: the JSON depth limit bounds it.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub enum AttributeJson {
    /// `null`.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Null,
    /// A Boolean.
    Boolean(bool),
    /// A signed integer.
    Integer(i64),
    /// An unsigned integer.
    Unsigned(u64),
    /// A finite number.
    Float(#[cfg_attr(feature = "schema", schemars(with = "f64"))] FiniteReal),
    /// A text.
    String(String),
    /// An array.
    Array(Vec<AttributeJson>),
    /// An object, each key once.
    Object(
        #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
        BTreeMap<String, AttributeJson>,
    ),
}

impl AttributeValue {
    /// A float value, or `None` when `value` is not finite.
    #[must_use]
    pub fn float(value: f64) -> Option<Self> {
        FiniteReal::new(value).map(Self::Float)
    }

    /// A value in the canonical unit of `quantity`: a float where `quantity`
    /// has no dimension, and `None` when `value` is not finite.
    #[must_use]
    pub fn quantity(value: f64, quantity: Quantity) -> Option<Self> {
        let value = FiniteReal::new(value)?;
        Some(if quantity == Quantity::REAL {
            Self::Float(value)
        } else {
            Self::Quantity { value, quantity }
        })
    }

    /// A vector value, or `None` when a component is not finite.
    pub fn vector(values: impl IntoIterator<Item = f64>) -> Option<Self> {
        values
            .into_iter()
            .map(FiniteReal::new)
            .collect::<Option<Vec<_>>>()
            .map(Self::Vector)
    }
}

/// A linked source attribute record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct SourceAttribute {
    /// Stable id of this attribute record.
    pub id: AttributeId,
    /// The entity this attribute is attached to, in the placed instance and
    /// the state that hold it.
    pub target: InstanceTarget<AttributeTarget>,
    /// Source attribute name, as recorded in the native attribute table.
    pub name: String,
    /// Ordered typed values carried by this attribute; length and types are
    /// source-defined and vary per attribute name. `None` where the source
    /// states no value at that position.
    pub values: Vec<Option<AttributeValue>>,
}

entity_schema!(SourceAttribute, SourceAttribute);

#[cfg(test)]
mod tests {
    use super::AttributeTarget;
    use cadmpeg_core::serde_erase::json;

    #[test]
    fn a_configuration_target_and_a_parameter_value_are_adjacently_tagged() {
        let target = AttributeTarget::Configuration(
            crate::design::ids::ConfigurationId::mint("test:design:configuration#large").unwrap(),
        );
        let wire = cadmpeg_core::json!({"kind": "configuration", "value": "test:design:configuration#large"});
        assert_eq!(json::to_value(&target).unwrap(), wire);
        assert_eq!(json::from_value::<AttributeTarget>(wire).unwrap(), target);
        let value = super::AttributeValue::Parameter(
            crate::design::ids::ParameterId::mint("test:design:parameter#mass").unwrap(),
        );
        let wire =
            cadmpeg_core::json!({"kind": "parameter", "value": "test:design:parameter#mass"});
        assert_eq!(json::to_value(&value).unwrap(), wire);
        assert_eq!(
            json::from_value::<super::AttributeValue>(wire).unwrap(),
            value
        );
    }

    #[test]
    fn a_quantity_states_its_number_and_exponents_and_a_plain_number_is_a_float() {
        use super::AttributeValue;
        use crate::design::units::Quantity;

        let value = AttributeValue::quantity(1.0e-6, Quantity::of(-3, 1, 0, 0)).unwrap();
        let wire = cadmpeg_core::json!({
            "kind": "quantity",
            "value": {
                "value": 1.0e-6,
                "quantity": {"length": -3, "mass": 1, "angle": 0, "time": 0},
            },
        });
        assert_eq!(json::to_value(&value).unwrap(), wire);
        assert_eq!(json::from_value::<AttributeValue>(wire).unwrap(), value);
        assert_eq!(
            AttributeValue::quantity(0.5, Quantity::REAL),
            AttributeValue::float(0.5)
        );
        assert_eq!(
            AttributeValue::quantity(f64::INFINITY, Quantity::LENGTH),
            None
        );
    }

    #[test]
    fn a_configuration_target_and_a_parameter_value_name_design_records() {
        use crate::report::check::Check;

        let mut ir = crate::document::CadIr::empty();
        ir.model.attributes.push(super::SourceAttribute {
            id: crate::ids::AttributeId::mint("test:model:attribute#part-number").unwrap(),
            target: AttributeTarget::Configuration(
                crate::design::ids::ConfigurationId::mint("test:design:configuration#large")
                    .unwrap(),
            )
            .into(),
            name: "Part Number".into(),
            values: vec![Some(super::AttributeValue::Parameter(
                crate::design::ids::ParameterId::mint("test:design:parameter#mass").unwrap(),
            ))],
        });
        let report = crate::validate::validate_neutral(&ir).unwrap();
        let missing = report
            .findings
            .iter()
            .filter(|finding| finding.check == Check::ReferentialIntegrity)
            .map(|finding| finding.message.as_str())
            .collect::<Vec<_>>();
        assert!(
            missing
                .iter()
                .any(|message| message.contains("configuration")),
            "{missing:?}"
        );
        assert!(
            missing.iter().any(|message| message.contains("parameter")),
            "{missing:?}"
        );
    }
}

#[cfg(test)]
mod wire_forms;

cadmpeg_core::named_optional_field!(deserialize_object, String, "object");

mod identity_rewrite;
