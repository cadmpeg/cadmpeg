use super::direction_frame::DesignDirectionFrame;
use crate::bytes::reference_fields::{ReadField, ReferenceFields};
use cadmpeg_ir::scalar::FiniteReal;
use serde::{Deserialize, Serialize};

pub type AxisReference = ReferenceFields<String, String>;

cadmpeg_core::named_optional_field!(deserialize_axis_entity, u32, "axis_entity");

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignWorkAxisConstruction {
    /// Record of the constructed axis entity that the scope references.
    #[serde(
        default,
        deserialize_with = "deserialize_axis_entity",
        skip_serializing_if = "Option::is_none"
    )]
    pub axis_entity: Option<u32>,
    pub scope_references: Vec<AxisReference>,
    pub candidates: Vec<DesignWorkAxisCandidate>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AxisCarrierPrefix {
    pub header_word: ReadField<u32>,
    pub name: ReadField<String>,
    pub leading_block: ReadField<u8>,
    pub property_presence: ReadField<u8>,
    pub property_count: ReadField<u32>,
    pub properties: Vec<AxisCarrierProperty>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AxisCarrierProperty {
    pub key: ReadField<String>,
    pub intrinsic_type: ReadField<String>,
    pub value: ReadField<AxisCarrierPropertyValue>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum AxisCarrierPropertyValue {
    Unsigned(u64),
    Real(FiniteReal),
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[serde(try_from = "AxisReferenceRunWire")]
pub struct AxisReferenceRun {
    pub declared: ReadField<u32>,
    pub references: Vec<AxisReference>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AxisReferenceRunWire {
    declared: ReadField<u32>,
    references: Vec<AxisReference>,
}
impl TryFrom<AxisReferenceRunWire> for AxisReferenceRun {
    type Error = &'static str;
    fn try_from(value: AxisReferenceRunWire) -> Result<Self, Self::Error> {
        let count = value.references.len();
        let declared = value
            .declared
            .value()
            .and_then(|v| usize::try_from(*v).ok());
        if declared.is_none() && count != 0
            || declared.is_some_and(|n| count > n)
            || value.references.iter().rev().skip(1).any(|v| !v.complete)
        {
            return Err(
                "WorkAxis reference prefix contradicts its declared count or occurrence order",
            );
        }
        Ok(Self {
            declared: value.declared,
            references: value.references,
        })
    }
}

impl AxisReferenceRun {
    pub fn complete(&self) -> bool {
        self.declared.value().is_some_and(|declared| {
            *declared > 0 && usize::try_from(*declared).ok() == Some(self.references.len())
        }) && self.references.iter().all(|reference| reference.complete)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignWorkAxisCandidate {
    pub record_index: Option<u32>,
    pub version: ReadField<u32>,
    pub prefix: AxisCarrierPrefix,
    pub origin: [ReadField<FiniteReal>; 3],
    pub displacement: [ReadField<FiniteReal>; 3],
    /// The frame of `origin` and `displacement`.
    #[serde(default, skip_serializing_if = "crate::history_records::is_default")]
    pub frame: DesignDirectionFrame,
    pub source: Option<DesignWorkAxisSource>,
    pub endpoints: Vec<AxisEndpoint>,
    pub complete: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum DesignWorkAxisSource {
    TwoPoint {
        value_count: ReadField<u32>,
        reserved: [ReadField<FiniteReal>; 2],
        inputs: AxisReferenceRun,
    },
    DirectCarrier {
        value_count: ReadField<u32>,
        reserved: [ReadField<FiniteReal>; 2],
        reference_count: ReadField<u32>,
        reference_preamble: ReadField<u32>,
        support_record_index: u32,
    },
    PointDirection {
        bounding_box_index: ReadField<u32>,
        point_parameters: [ReadField<FiniteReal>; 2],
        reference_type: ReadField<u32>,
        tangent_prefix: ReadField<u8>,
        tangent: [ReadField<FiniteReal>; 3],
        inputs: AxisReferenceRun,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AxisEndpoint {
    pub unique_frame: bool,
    pub record_index: u32,
    pub readings: Vec<AxisEndpointReading>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AxisEndpointReading {
    pub version: ReadField<u32>,
    pub prefix: AxisCarrierPrefix,
    pub bounding_box_index: ReadField<u32>,
    pub parameters: [ReadField<FiniteReal>; 2],
    pub pick_point_parameter: ReadField<AxisReference>,
    pub position: [ReadField<FiniteReal>; 3],
    /// The frame of `position`.
    #[serde(default, skip_serializing_if = "crate::history_records::is_default")]
    pub frame: DesignDirectionFrame,
    pub reference_type: ReadField<u32>,
    pub tangent: [ReadField<FiniteReal>; 3],
    pub inputs: AxisReferenceRun,
    pub complete: bool,
}
