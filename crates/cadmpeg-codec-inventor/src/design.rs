// SPDX-License-Identifier: Apache-2.0
//! Typed `PmDc` parameters, expression nodes, and unit records.

use cadmpeg_core::decode::unique_index;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap, HashMap, HashSet};

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length};
use serde::{Deserialize, Serialize};

use crate::loss::InventorLossCode;
use crate::pmdc::{
    content_header, inventor_id, Cursor, PmDcContentHeader, PmDcPairedReferenceList, PmDcReference,
};
use crate::record_identity::{push_identity, push_record, Located, RecordPayload};
use crate::record_issue::{RecordIssue, RecordIssueFamily};
use crate::rse::{RecordFrameState, RseInventory, SegmentBulkState, SegmentKind, SegmentMetaState};

pub(crate) mod scope;

use scope::{BrepSegmentName, BrepSegmentRole, ParameterScope, ParameterScopes};

const EXPRESSION_FUNCTION_TYPE: [u8; 16] = expression_id(0xf8a7_7a03);
const EXPRESSION_VALUE_TYPE: [u8; 16] = expression_id(0xf8a7_7a04);
const EXPRESSION_REFERENCE_TYPE: [u8; 16] = expression_id(0xf8a7_7a05);
const EXPRESSION_ADD_TYPE: [u8; 16] = expression_id(0xf8a7_7a06);
const EXPRESSION_SUBTRACT_TYPE: [u8; 16] = expression_id(0xf8a7_7a07);
const EXPRESSION_MULTIPLY_TYPE: [u8; 16] = expression_id(0xf8a7_7a08);
const EXPRESSION_DIVIDE_TYPE: [u8; 16] = expression_id(0xf8a7_7a09);
const EXPRESSION_MODULO_TYPE: [u8; 16] = expression_id(0xf8a7_7a0a);
const EXPRESSION_POWER_TYPE: [u8; 16] = expression_id(0xf8a7_7a0b);
const EXPRESSION_NEGATE_TYPE: [u8; 16] = expression_id(0xf8a7_7a0c);
const EXPRESSION_PARENTHESES_TYPE: [u8; 16] = expression_id(0xf8a7_7a0d);
const UNIT_TYPE: [u8; 16] = expression_id(0xf8a7_79fd);

/// Builds an expression or unit type identifier from the `time_low` field of
/// its GUID.
///
/// The remaining 12 identifier bytes are `d2118f09c0005a9a2378d04f`, where
/// [`inventor_id`] builds `d011f8d10008cabc0663dc09`.
const fn expression_id(time_low: u32) -> [u8; 16] {
    let first = time_low.to_le_bytes();
    [
        first[0], first[1], first[2], first[3], 0xd2, 0x11, 0x8f, 0x09, 0xc0, 0x00, 0x5a, 0x9a,
        0x23, 0x78, 0xd0, 0x4f,
    ]
}

pub(crate) const PARAMETER_FULL_TYPE: [u8; 16] = inventor_id(0x9087_4d26);
/// A parameter whose value is a text rather than a number.
pub(crate) const TEXT_PARAMETER_TYPE: [u8; 16] = inventor_id(0x8367_b125);
/// The browser root node of an assembly's `AmDc` segment. Its feature label
/// lists the top level of the assembly's browser tree.
pub(crate) const ASSEMBLY_ROOT_TYPE: [u8; 16] = inventor_id(0x9087_4d46);
/// The end marker of an assembly's browser tree. Participants of the root
/// label after it are below the end marker.
pub(crate) const ASSEMBLY_END_MARKER_TYPE: [u8; 16] = [
    0xc9, 0x96, 0x1c, 0xae, 0x4a, 0x48, 0xb5, 0x66, 0x35, 0x12, 0x80, 0xae, 0xd1, 0x97, 0xa3, 0xd9,
];
/// A feature item of an assembly's browser tree. Its holder owns the feature
/// nodes of the occurrences the feature changes.
pub(crate) const ASSEMBLY_FEATURE_ITEM_TYPE: [u8; 16] = [
    0xd9, 0xc0, 0x19, 0x6b, 0xd5, 0x11, 0x6a, 0xcd, 0x10, 0x00, 0x1d, 0x97, 0x99, 0x49, 0x09, 0xb5,
];
const MILLIMETRE_TYPE: [u8; 16] = [
    0xbc, 0x20, 0x41, 0x62, 0xd2, 0x11, 0x9b, 0x0b, 0x60, 0x00, 0x6a, 0xb7, 0x60, 0xfe, 0xc3, 0xb0,
];
const METRE_TYPE: [u8; 16] = expression_id(0xf8a7_79f5);
const INCH_TYPE: [u8; 16] = expression_id(0xf8a7_79f6);
const FOOT_TYPE: [u8; 16] = expression_id(0xf8a7_79f7);
const RADIAN_TYPE: [u8; 16] = [
    0xf2, 0xcd, 0x30, 0x5c, 0xd2, 0x11, 0x3f, 0x0d, 0x60, 0x00, 0x6a, 0xb7, 0x60, 0xfe, 0xc3, 0xb0,
];
const DEGREE_TYPE: [u8; 16] = [
    0xf0, 0xcd, 0x30, 0x5c, 0xd2, 0x11, 0x3f, 0x0d, 0x60, 0x00, 0x6a, 0xb7, 0x60, 0xfe, 0xc3, 0xb0,
];
/// The second degree type; the degree has two record types.
const SECOND_DEGREE_TYPE: [u8; 16] = [
    0xf6, 0xcd, 0x30, 0x5c, 0xd2, 0x11, 0x3f, 0x0d, 0x60, 0x00, 0x6a, 0xb7, 0x60, 0xfe, 0xc3, 0xb0,
];
const DIMENSIONLESS_TYPE: [u8; 16] = [
    0x23, 0x00, 0x9d, 0x5f, 0xd2, 0x11, 0x8e, 0x09, 0xc0, 0x00, 0x5a, 0x9a, 0x23, 0x78, 0xd0, 0x4f,
];
const UNITLESS_TYPE: [u8; 16] = [
    0x22, 0x00, 0x9d, 0x5f, 0xd2, 0x11, 0x8e, 0x09, 0xc0, 0x00, 0x5a, 0x9a, 0x23, 0x78, 0xd0, 0x4f,
];

/// Base-unit type whose dimension and display scale are not defined.
const UNDEFINED_BASE_UNIT_TYPE: [u8; 16] = [
    0x70, 0x5e, 0xfe, 0x5d, 0x42, 0x4e, 0x6e, 0x12, 0x69, 0x2a, 0x3e, 0xb4, 0x19, 0xb8, 0x8a, 0x89,
];

/// A display unit a document states for its length or angle values.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct DisplayUnit {
    /// The symbol written after a displayed value.
    pub(crate) symbol: &'static str,
    /// Internal units (centimetres for a length, radians for an angle) in one
    /// displayed unit.
    pub(crate) scale_to_internal: f64,
    /// Whether the unit code that states this unit is settled.
    pub(crate) settled: bool,
}

/// The display units a document states for its length and angle values, from
/// the unit codes of its model-information property set.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct DocumentDisplayUnits {
    pub(crate) length: Option<DisplayUnit>,
    pub(crate) angle: Option<DisplayUnit>,
}

impl DocumentDisplayUnits {
    /// The display units the length and angle unit codes state. A code no rule
    /// maps states no display unit.
    pub(crate) fn from_codes(length: Option<i64>, angle: Option<i64>) -> Self {
        Self {
            length: length.and_then(length_display_unit),
            angle: angle.and_then(angle_display_unit),
        }
    }

    /// The display unit the document states for `dimension`, if any.
    fn of(&self, dimension: PmDcUnitDimension) -> Option<DisplayUnit> {
        match dimension {
            PmDcUnitDimension::Length => self.length,
            PmDcUnitDimension::Angle => self.angle,
            PmDcUnitDimension::Dimensionless => None,
        }
    }
}

/// The display unit a length unit code states.
fn length_display_unit(code: i64) -> Option<DisplayUnit> {
    let (symbol, scale_to_internal, settled) = match code {
        11268 => ("cm", 1.0, false),
        11269 => ("mm", 0.1, true),
        11272 => ("in", 2.54, true),
        _ => return None,
    };
    Some(DisplayUnit {
        symbol,
        scale_to_internal,
        settled,
    })
}

/// The display unit an angle unit code states.
fn angle_display_unit(code: i64) -> Option<DisplayUnit> {
    let (symbol, scale_to_internal) = match code {
        11278 => ("rad", 1.0),
        11279 => ("deg", std::f64::consts::PI / 180.0),
        _ => return None,
    };
    Some(DisplayUnit {
        symbol,
        scale_to_internal,
        settled: true,
    })
}

/// How a value's displayed unit was chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DisplayUse {
    /// The document states the unit and no unit record states another.
    Document,
    /// The document states the unit against a unit record that states another.
    Conflict,
    /// No settled document statement gives the unit.
    Assumed,
    /// The dimension takes no display unit.
    Native,
}

/// The displayed unit of a value whose own unit record reads `own`, under the
/// document's stated display units: the document's unit for the dimension,
/// against a record that states another unit, or the record's own unit when
/// no settled document statement gives one.
fn choose_display<'a>(
    own: &ResolvedUnit<'a>,
    display: &DocumentDisplayUnits,
) -> (&'a str, f64, DisplayUse) {
    if own.dimension == PmDcUnitDimension::Dimensionless {
        return (own.symbol, own.scale_to_internal.get(), DisplayUse::Native);
    }
    let Some(unit) = display.of(own.dimension) else {
        return (own.symbol, own.scale_to_internal.get(), DisplayUse::Assumed);
    };
    if own.states_display && own.symbol != unit.symbol {
        return (unit.symbol, unit.scale_to_internal, DisplayUse::Conflict);
    }
    if !unit.settled {
        return (unit.symbol, unit.scale_to_internal, DisplayUse::Assumed);
    }
    (unit.symbol, unit.scale_to_internal, DisplayUse::Document)
}

#[derive(Debug)]
pub(crate) struct DesignInventory {
    pub(crate) parameters: Vec<PmDcParameter>,
    pub(crate) text_parameters: Vec<PmDcTextParameter>,
    pub(crate) expressions: Vec<PmDcExpression>,
    pub(crate) units: Vec<PmDcUnit>,
    pub(crate) parameter_tables: Vec<scope::PmDcParameterTable>,
    pub(crate) model_roots: Vec<scope::PmDcModelRoot>,
    pub(crate) brep_segments: Vec<BrepSegmentName>,
    pub(crate) issues: Vec<RecordIssue>,
    /// Records of an unrecognised type whose payload has the base-unit field
    /// layout with magnitude 1 and factor 1, keyed by segment token and
    /// ordinal, with the record type.
    pub(crate) opaque_base_units: HashMap<(String, u32), [u8; 16]>,
    /// The design records of an assembly's own `AmDc` segment.
    pub(crate) assembly: AssemblyDesignRecords,
    /// The display units the document states for its length and angle values.
    pub(crate) display_units: DocumentDisplayUnits,
}

/// The design records of an assembly's own `AmDc` segment, read with the
/// grammars of the part segment. The browser root node and the end marker are
/// read as identities only; the feature items are counted, not parsed.
#[derive(Debug, Default)]
pub(crate) struct AssemblyDesignRecords {
    /// The feature labels of the segment, among them the label of the browser
    /// root node.
    pub(crate) labels: Vec<crate::feature::PmDcFeatureLabel>,
    /// The work-plane records of the segment.
    pub(crate) work_planes: Vec<crate::feature::PmDcWorkPlane>,
    /// The work-axis records of the segment, as feature properties.
    pub(crate) work_axes: Vec<crate::feature::PmDcFeatureProperty>,
    /// The work-point records of the segment, as feature properties.
    pub(crate) work_points: Vec<crate::feature::PmDcFeatureProperty>,
    /// The browser root nodes of the segment.
    pub(crate) roots: Vec<crate::record_identity::RecordIdentity>,
    /// The end markers of the segment.
    pub(crate) end_markers: Vec<crate::record_identity::RecordIdentity>,
    /// The parameter-table nodes of the segment. Their context names the
    /// browser root node, not a model root.
    pub(crate) tables: Vec<scope::PmDcParameterTable>,
    /// The feature items of the browser tree, counted.
    pub(crate) feature_items: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct PmDcParameterPayload {
    pub(crate) save_version_major: u8,
    #[serde(flatten)]
    pub(crate) header: PmDcContentHeader,
    pub(crate) name: String,
    pub(crate) name_value: u32,
    pub(crate) unit: PmDcReference,
    pub(crate) formula: PmDcReference,
    pub(crate) nominal_value: cadmpeg_ir::scalar::FiniteReal,
    pub(crate) model_value: cadmpeg_ir::scalar::FiniteReal,
    pub(crate) tolerance: u16,
    pub(crate) terminal_value: i16,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct PmDcTextParameterPayload {
    pub(crate) save_version_major: u8,
    #[serde(flatten)]
    pub(crate) header: PmDcContentHeader,
    pub(crate) name: String,
    /// The word between the name and the text, retained uninterpreted.
    pub(crate) flag: u32,
    pub(crate) text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct PmDcExpressionPayload {
    save_version_major: u8,
    header_value: u32,
    header_id: u16,
    pub(crate) unit: PmDcReference,
    pub(crate) kind: PmDcExpressionKind,
}

#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "form", rename_all = "snake_case")]
pub(crate) enum PmDcExpressionKind {
    Value {
        value: FiniteReal,
        value_type: u16,
        state: u32,
    },
    ParameterReference {
        operand: PmDcReference,
    },
    Unary {
        operation: PmDcUnaryOperation,
        operand: PmDcReference,
    },
    Binary {
        operation: PmDcBinaryOperation,
        left: PmDcReference,
        right: PmDcReference,
    },
    /// A function call: `function` names the function and `arguments` lists
    /// its argument expressions in order.
    Function {
        function: u32,
        arguments: crate::pmdc::PmDcReferenceList,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PmDcUnaryOperation {
    Negate,
    /// An explicit parenthesized group; its value is its operand's value.
    Parentheses,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PmDcBinaryOperation {
    Add,
    Subtract,
    Multiply,
    Divide,
    Modulo,
    Power,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct PmDcUnitPayload {
    save_version_major: u8,
    header_value: u32,
    header_id: u16,
    pub(crate) kind: PmDcUnitKind,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(try_from = "PmDcUnitKindWire")]
pub(crate) enum PmDcUnitKind {
    Definition {
        numerators: PmDcPairedReferenceList<[u16; 2]>,
        denominators: PmDcPairedReferenceList<[u16; 2]>,
        visible: bool,
        derived: PmDcReference,
    },
    Base {
        dimension: PmDcUnitDimension,
        symbol: String,
        scale_to_internal: FiniteReal,
        magnitude: FiniteReal,
        factor: FiniteReal,
    },
}

#[derive(Serialize)]
#[serde(tag = "form", rename_all = "snake_case")]
enum PmDcUnitKindRef<'a> {
    Definition {
        numerators: &'a [PmDcReference],
        numerator_metadata: Option<[u16; 2]>,
        denominators: &'a [PmDcReference],
        denominator_metadata: Option<[u16; 2]>,
        visible: bool,
        derived: PmDcReference,
    },
    Base {
        dimension: &'a PmDcUnitDimension,
        symbol: &'a str,
        scale_to_internal: &'a FiniteReal,
        magnitude: &'a FiniteReal,
        factor: &'a FiniteReal,
    },
}

impl Serialize for PmDcUnitKind {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let wire = match self {
            Self::Definition {
                numerators,
                denominators,
                visible,
                derived,
            } => PmDcUnitKindRef::Definition {
                numerators: numerators.references(),
                numerator_metadata: numerators.metadata().copied(),
                denominators: denominators.references(),
                denominator_metadata: denominators.metadata().copied(),
                visible: *visible,
                derived: *derived,
            },
            Self::Base {
                dimension,
                symbol,
                scale_to_internal,
                magnitude,
                factor,
            } => PmDcUnitKindRef::Base {
                dimension,
                symbol,
                scale_to_internal,
                magnitude,
                factor,
            },
        };
        wire.serialize(serializer)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "form", rename_all = "snake_case")]
enum PmDcUnitKindWire {
    Definition {
        numerators: Vec<PmDcReference>,
        numerator_metadata: Option<[u16; 2]>,
        denominators: Vec<PmDcReference>,
        denominator_metadata: Option<[u16; 2]>,
        visible: bool,
        derived: PmDcReference,
    },
    Base {
        dimension: PmDcUnitDimension,
        symbol: String,
        scale_to_internal: FiniteReal,
        magnitude: FiniteReal,
        factor: FiniteReal,
    },
}

impl From<PmDcUnitKind> for PmDcUnitKindWire {
    fn from(value: PmDcUnitKind) -> Self {
        match value {
            PmDcUnitKind::Definition {
                numerators,
                denominators,
                visible,
                derived,
            } => Self::Definition {
                numerator_metadata: numerators.metadata().copied(),
                denominator_metadata: denominators.metadata().copied(),
                numerators: numerators.into_references(),
                denominators: denominators.into_references(),
                visible,
                derived,
            },
            PmDcUnitKind::Base {
                dimension,
                symbol,
                scale_to_internal,
                magnitude,
                factor,
            } => Self::Base {
                dimension,
                symbol,
                scale_to_internal,
                magnitude,
                factor,
            },
        }
    }
}
impl TryFrom<PmDcUnitKindWire> for PmDcUnitKind {
    type Error = String;
    fn try_from(value: PmDcUnitKindWire) -> Result<Self, Self::Error> {
        Ok(match value {
            PmDcUnitKindWire::Definition {
                numerators,
                numerator_metadata,
                denominators,
                denominator_metadata,
                visible,
                derived,
            } => Self::Definition {
                numerators: PmDcPairedReferenceList::new(numerator_metadata, numerators)
                    .ok_or("unit numerator metadata disagrees with length")?,
                denominators: PmDcPairedReferenceList::new(denominator_metadata, denominators)
                    .ok_or("unit denominator metadata disagrees with length")?,
                visible,
                derived,
            },
            PmDcUnitKindWire::Base {
                dimension,
                symbol,
                scale_to_internal,
                magnitude,
                factor,
            } => Self::Base {
                dimension,
                symbol,
                scale_to_internal,
                magnitude,
                factor,
            },
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PmDcUnitDimension {
    Length,
    Angle,
    Dimensionless,
}

pub(crate) fn inventory(
    ctx: &DecodeContext<'_>,
    document: &RseInventory<'_>,
) -> Result<DesignInventory, CodecError> {
    let mut inventory = DesignInventory {
        parameters: Vec::new(),
        text_parameters: Vec::new(),
        expressions: Vec::new(),
        units: Vec::new(),
        parameter_tables: Vec::new(),
        model_roots: Vec::new(),
        brep_segments: Vec::new(),
        issues: Vec::new(),
        opaque_base_units: std::collections::HashMap::default(),
        assembly: AssemblyDesignRecords::default(),
        display_units: DocumentDisplayUnits::default(),
    };
    for segment in &document.segments {
        let role = match segment.kind {
            SegmentKind::PmBRep => BrepSegmentRole::Document,
            SegmentKind::MbBRep => BrepSegmentRole::FlatPattern,
            _ => continue,
        };
        let SegmentMetaState::Parsed(meta) = &segment.meta else {
            continue;
        };
        inventory.brep_segments.push(BrepSegmentName {
            display_name: meta.display_name.clone(),
            role,
        });
    }
    for segment in &document.segments {
        if !matches!(segment.kind, SegmentKind::PmDc | SegmentKind::AmDc) {
            continue;
        }
        let Some(version) = segment.registry.map(|join| join.version_major) else {
            continue;
        };
        if !crate::pmdc::record_version_supported(version) {
            continue;
        }
        // The class-offset words of segment major versions 10 and 13 are
        // removed from `PmDc` records only; an `AmDc` segment of those
        // versions keeps its stored bytes and is not read.
        if segment.kind == SegmentKind::AmDc
            && crate::pmdc::class_offsets::stores_class_offsets(version)
        {
            continue;
        }
        let SegmentBulkState::Framed(bulk) = &segment.bulk else {
            continue;
        };
        let RecordFrameState::Framed(table) = &bulk.records else {
            continue;
        };
        for record in &table.records {
            let result = if record.type_id == PARAMETER_FULL_TYPE {
                parse_parameter(ctx, record.payload, version).and_then(|value| {
                    push_record(
                        ctx,
                        &mut inventory.parameters,
                        value,
                        record.type_id,
                        segment.pair.token.key(),
                        record.ordinal,
                        "admit Inventor PmDc parameter record",
                    )
                })
            } else if record.type_id == TEXT_PARAMETER_TYPE {
                parse_text_parameter(ctx, record.payload, version).and_then(|value| {
                    push_record(
                        ctx,
                        &mut inventory.text_parameters,
                        value,
                        record.type_id,
                        segment.pair.token.key(),
                        record.ordinal,
                        "admit Inventor PmDc text parameter record",
                    )
                })
            } else if let Some(operation) = binary_operation(record.type_id) {
                parse_binary_expression(record.payload, version, operation).and_then(|value| {
                    push_record(
                        ctx,
                        &mut inventory.expressions,
                        value,
                        record.type_id,
                        segment.pair.token.key(),
                        record.ordinal,
                        "admit Inventor PmDc expression record",
                    )
                })
            } else if record.type_id == EXPRESSION_FUNCTION_TYPE {
                parse_function_expression(record.payload, version).and_then(|value| {
                    push_record(
                        ctx,
                        &mut inventory.expressions,
                        value,
                        record.type_id,
                        segment.pair.token.key(),
                        record.ordinal,
                        "admit Inventor PmDc expression record",
                    )
                })
            } else if let Some(operation) = unary_operation(record.type_id) {
                parse_unary_expression(record.payload, version, operation).and_then(|value| {
                    push_record(
                        ctx,
                        &mut inventory.expressions,
                        value,
                        record.type_id,
                        segment.pair.token.key(),
                        record.ordinal,
                        "admit Inventor PmDc expression record",
                    )
                })
            } else if record.type_id == scope::PARAMETER_TABLE_TYPE
                && segment.kind == SegmentKind::PmDc
            {
                scope::parse_parameter_table(ctx, record.payload, version).and_then(|value| {
                    push_record(
                        ctx,
                        &mut inventory.parameter_tables,
                        value,
                        record.type_id,
                        segment.pair.token.key(),
                        record.ordinal,
                        "admit Inventor PmDc parameter table record",
                    )
                })
            } else if record.type_id == scope::MODEL_ROOT_TYPE && segment.kind == SegmentKind::PmDc
            {
                scope::parse_model_root(ctx, record.payload, version).and_then(|value| {
                    push_record(
                        ctx,
                        &mut inventory.model_roots,
                        value,
                        record.type_id,
                        segment.pair.token.key(),
                        record.ordinal,
                        "admit Inventor PmDc model root record",
                    )
                })
            } else if segment.kind == SegmentKind::AmDc
                && record.type_id == crate::feature::FEATURE_LABEL_TYPE
            {
                crate::feature::parse_label(ctx, record.payload, version).and_then(|value| {
                    push_record(
                        ctx,
                        &mut inventory.assembly.labels,
                        value,
                        record.type_id,
                        segment.pair.token.key(),
                        record.ordinal,
                        "admit Inventor AmDc feature label record",
                    )
                })
            } else if segment.kind == SegmentKind::AmDc
                && record.type_id == crate::feature::WORK_PLANE_TYPE
            {
                crate::feature::parse_work_plane(record.payload, version).and_then(|value| {
                    push_record(
                        ctx,
                        &mut inventory.assembly.work_planes,
                        value,
                        record.type_id,
                        segment.pair.token.key(),
                        record.ordinal,
                        "admit Inventor AmDc work plane record",
                    )
                })
            } else if segment.kind == SegmentKind::AmDc
                && record.type_id == crate::feature::WORK_AXIS_TYPE
            {
                crate::feature::parse_work_axis(ctx, record.payload, version).and_then(|value| {
                    push_record(
                        ctx,
                        &mut inventory.assembly.work_axes,
                        value,
                        record.type_id,
                        segment.pair.token.key(),
                        record.ordinal,
                        "admit Inventor AmDc work axis record",
                    )
                })
            } else if segment.kind == SegmentKind::AmDc
                && record.type_id == crate::feature::WORK_POINT_TYPE
            {
                crate::feature::parse_work_point(ctx, record.payload, version).and_then(|value| {
                    push_record(
                        ctx,
                        &mut inventory.assembly.work_points,
                        value,
                        record.type_id,
                        segment.pair.token.key(),
                        record.ordinal,
                        "admit Inventor AmDc work point record",
                    )
                })
            } else if segment.kind == SegmentKind::AmDc && record.type_id == ASSEMBLY_ROOT_TYPE {
                push_identity(
                    ctx,
                    &mut inventory.assembly.roots,
                    record.type_id,
                    segment.pair.token.key(),
                    record.ordinal,
                    "admit Inventor AmDc browser root record",
                )
            } else if segment.kind == SegmentKind::AmDc
                && record.type_id == ASSEMBLY_END_MARKER_TYPE
            {
                push_identity(
                    ctx,
                    &mut inventory.assembly.end_markers,
                    record.type_id,
                    segment.pair.token.key(),
                    record.ordinal,
                    "admit Inventor AmDc end marker record",
                )
            } else if segment.kind == SegmentKind::AmDc
                && record.type_id == ASSEMBLY_FEATURE_ITEM_TYPE
            {
                ctx.charge_entities(1, "admit Inventor AmDc feature item record")?;
                inventory.assembly.feature_items += 1;
                Ok(())
            } else if segment.kind == SegmentKind::AmDc
                && record.type_id == scope::PARAMETER_TABLE_TYPE
            {
                scope::parse_parameter_table(ctx, record.payload, version).and_then(|value| {
                    push_record(
                        ctx,
                        &mut inventory.assembly.tables,
                        value,
                        record.type_id,
                        segment.pair.token.key(),
                        record.ordinal,
                        "admit Inventor AmDc parameter table node record",
                    )
                })
            } else if record.type_id == EXPRESSION_VALUE_TYPE {
                parse_value_expression(record.payload, version).and_then(|value| {
                    push_record(
                        ctx,
                        &mut inventory.expressions,
                        value,
                        record.type_id,
                        segment.pair.token.key(),
                        record.ordinal,
                        "admit Inventor PmDc expression record",
                    )
                })
            } else if record.type_id == EXPRESSION_REFERENCE_TYPE {
                parse_reference_expression(record.payload, version).and_then(|value| {
                    push_record(
                        ctx,
                        &mut inventory.expressions,
                        value,
                        record.type_id,
                        segment.pair.token.key(),
                        record.ordinal,
                        "admit Inventor PmDc expression record",
                    )
                })
            } else if record.type_id == UNIT_TYPE {
                parse_unit_definition(record.payload, version).and_then(|value| {
                    push_record(
                        ctx,
                        &mut inventory.units,
                        value,
                        record.type_id,
                        segment.pair.token.key(),
                        record.ordinal,
                        "admit Inventor PmDc unit record",
                    )
                })
            } else if let Some((dimension, scale)) = base_unit(record.type_id) {
                parse_base_unit(record.payload, version, dimension, scale).and_then(|value| {
                    push_record(
                        ctx,
                        &mut inventory.units,
                        value,
                        record.type_id,
                        segment.pair.token.key(),
                        record.ordinal,
                        "admit Inventor PmDc unit record",
                    )
                })
            } else {
                if has_unscaled_base_unit_layout(record.payload) {
                    inventory.opaque_base_units.insert(
                        (segment.pair.token.key().to_string(), record.ordinal),
                        record.type_id,
                    );
                }
                continue;
            };
            if let Err(error) = result {
                if matches!(error, CodecError::ResourceLimit(_)) {
                    return Err(error);
                }
                ctx.charge_entities(1, "admit Inventor PmDc design issue")?;
                inventory.issues.push(RecordIssue {
                    family: RecordIssueFamily::Design {
                        type_id: crate::record_identity::RecordTypeId::from_bytes(record.type_id),
                    },
                    segment_token: segment.pair.token.key().clone(),
                    record_ordinal: record.ordinal,
                    detail: error.to_string(),
                });
            }
        }
    }
    Ok(inventory)
}

/// A cached parameter value in the dimension of its unit.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ParameterValue {
    Length(Length),
    Angle(Angle),
    Real(FiniteReal),
}

/// One parameter read from its `PmDc` record, its unit, and its expression.
///
/// The design parameter is filled from this read.
#[derive(Clone)]
pub(crate) struct ReadParameter {
    pub(crate) id: ParameterId,
    pub(crate) owner: Option<cadmpeg_ir::design::ids::FeatureId>,
    /// Source order. Graph closure uses it as the heap key.
    pub(crate) source_ordinal: u32,
    /// Evaluation order assigned by graph closure.
    pub(crate) closure_ordinal: u32,
    pub(crate) name: String,
    pub(crate) expression: String,
    pub(crate) dependencies: Vec<ParameterId>,
    pub(crate) dimension: PmDcUnitDimension,
    /// The cached number: a length in millimetres, an angle in radians, or
    /// the dimensionless value. `None` is an absent cache.
    pub(crate) number: Option<FiniteReal>,
    /// The unit symbol the parameter displays in: the document's stated
    /// display unit for its dimension, or its unit record's own symbol when
    /// no settled document statement gives one. `None` when the read carries
    /// no unit record. An empty symbol is the record's own.
    pub(crate) symbol: Option<String>,
    pub(crate) native_ref: String,
}

impl ReadParameter {
    /// The cached value in the dimension of the unit.
    pub(crate) fn value(&self) -> Option<ParameterValue> {
        let number = self.number?;
        match self.dimension {
            PmDcUnitDimension::Length => Length::new(number.get()).map(ParameterValue::Length),
            PmDcUnitDimension::Angle => {
                Some(ParameterValue::Angle(Angle::from_assigned_real(number)))
            }
            PmDcUnitDimension::Dimensionless => Some(ParameterValue::Real(number)),
        }
    }
}

/// One text parameter read from its `PmDc` record.
#[derive(Clone)]
pub(crate) struct ReadTextParameter {
    pub(crate) id: ParameterId,
    pub(crate) owner: Option<cadmpeg_ir::design::ids::FeatureId>,
    pub(crate) name: String,
    pub(crate) text: String,
    pub(crate) native_ref: String,
}

/// Text parameters projected from one design inventory and the records left
/// out.
pub(crate) struct TextParameterProjection {
    pub(crate) reads: Vec<ReadTextParameter>,
    /// Records whose parameter table has no established owner, or whose
    /// segment and ordinal another record shares.
    pub(crate) unresolved_scopes: usize,
}

/// States the part's text parameters from `inventory`, each read from its
/// `PmDc` record and placed under the owner its parameter table establishes.
pub(crate) fn project_text_parameters(
    ctx: &DecodeContext<'_>,
    inventory: &DesignInventory,
    scopes: &ParameterScopes,
    admitted_entities: &mut u64,
) -> Result<TextParameterProjection, CodecError> {
    let unique = unique_index(inventory.text_parameters.iter().map(|parameter| {
        (
            (
                parameter.identity.segment_token.as_str(),
                parameter.identity.record_ordinal,
            ),
            parameter,
        )
    }));
    let mut reads = Vec::new();
    let mut unresolved_scopes = 0usize;
    for parameter in &inventory.text_parameters {
        let token = parameter.identity.segment_token.as_str();
        if unique
            .get(&(token, parameter.identity.record_ordinal))
            .and_then(Option::as_ref)
            .is_none()
        {
            unresolved_scopes += 1;
            continue;
        }
        let owner = match scopes.of(
            token,
            parameter.header.context,
            parameter.identity.record_ordinal,
            &parameter.name,
        ) {
            Some(ParameterScope::Document) => None,
            Some(ParameterScope::FlatPattern(feature)) => Some(feature.clone()),
            None => {
                unresolved_scopes += 1;
                continue;
            }
        };
        ctx.admit_entities(
            cadmpeg_core::decode::u64_from_index(reads.len()) + 1,
            admitted_entities,
            "project Inventor text parameter",
        )?;
        reads.push(ReadTextParameter {
            id: parameter_id(parameter)?,
            owner,
            name: parameter.name.clone(),
            text: parameter.text.clone(),
            native_ref: parameter.id(),
        });
    }
    Ok(TextParameterProjection {
        reads,
        unresolved_scopes,
    })
}

/// Parameters projected from one design inventory and the records left out.
pub(crate) struct ParameterProjection {
    pub(crate) reads: Vec<ReadParameter>,
    /// Records whose unit, value or expression graph is not closed.
    pub(crate) unresolved: usize,
    /// Records whose expression renders past [`MAX_EXPRESSION_TEXT_BYTES`].
    pub(crate) bounded: usize,
    /// Records whose parameter table has no established owner.
    pub(crate) unresolved_scopes: usize,
    /// Projected records whose root literal has the undefined base-unit type;
    /// they carry their value and no expression text.
    pub(crate) value_only: usize,
    /// Projected records whose root literal has another base-unit type
    /// recognised by record layout only, counted by type; they carry their
    /// value and no expression text.
    pub(crate) layout_assumed: BTreeMap<[u8; 16], usize>,
    /// Projected records whose stored formula does not reproduce their stored
    /// value; they carry that value as a literal expression.
    pub(crate) formula_mismatches: usize,
    /// Parameters and expression literals rendered in a display unit no
    /// settled document statement gives, as (parameters, literal uses).
    pub(crate) display_assumed: (usize, usize),
    /// Parameters and expression literals rendered in the document's stated
    /// display unit against a unit record that states another, as
    /// (parameters, literal uses).
    pub(crate) display_conflicts: (usize, usize),
}

/// The loss for parameter records whose root literal unit is a base-unit
/// type read by record layout only, when there are any. Each type is named
/// once, with its count.
pub(crate) fn layout_assumed_loss(assumed: &BTreeMap<[u8; 16], usize>) -> Option<LossNote> {
    if assumed.is_empty() {
        return None;
    }
    let total: usize = assumed.values().sum();
    let types = assumed
        .iter()
        .map(|(type_id, count)| format!("{} ({count})", crate::pmdc::type_id_string(*type_id)))
        .collect::<Vec<_>>()
        .join(", ");
    Some(InventorLossCode::ParameterUnitLayoutAssumed.note(format!(
        "Transferred {total} Inventor parameter(s) with their exact value and no expression text: the unit record of the root literal has base-unit type {types}, and the base-unit reading rests on the record layout only; its dimension and scale are not defined."
    )))
}
/// The loss for parameter records whose expression renders past
/// [`MAX_EXPRESSION_TEXT_BYTES`], when there are any.
pub(crate) fn bounded_expression_loss(bounded: usize) -> Option<LossNote> {
    (bounded != 0).then(|| {
        InventorLossCode::ParameterExpressionBounded.note(format!(
            "Retained {bounded} Inventor parameter record(s) whose expression text would pass the {MAX_EXPRESSION_TEXT_BYTES}-byte expression text cap."
        ))
    })
}

/// Resolves the owner of every parameter table in the inventory.
pub(crate) fn parameter_scopes(inventory: &DesignInventory) -> Result<ParameterScopes, CodecError> {
    let mut scopes = scope::resolve_scopes(
        &inventory.model_roots,
        &inventory.parameter_tables,
        &inventory.brep_segments,
    )?;
    scope::resolve_assembly_scopes(
        &inventory.assembly.roots,
        &inventory.assembly.tables,
        &mut scopes,
    );
    Ok(scopes)
}

pub(crate) fn project_parameters(
    ctx: &DecodeContext<'_>,
    inventory: &DesignInventory,
    scopes: &ParameterScopes,
    display: &DocumentDisplayUnits,
    admitted_entities: &mut u64,
) -> Result<ParameterProjection, CodecError> {
    let expressions = unique_index(inventory.expressions.iter().map(|record| {
        (
            (
                record.identity.segment_token.as_str(),
                record.identity.record_ordinal,
            ),
            record,
        )
    }));
    let units = unique_index(inventory.units.iter().map(|record| {
        (
            (
                record.identity.segment_token.as_str(),
                record.identity.record_ordinal,
            ),
            record,
        )
    }));
    let parameters = unique_index(inventory.parameters.iter().map(|record| {
        (
            (
                record.identity.segment_token.as_str(),
                record.identity.record_ordinal,
            ),
            record,
        )
    }));
    let mut renderer = ExpressionRenderer::new(ctx, &expressions, &units, &parameters, display);
    let mut evaluator = ExpressionEvaluator::new(ctx, &expressions, &parameters);
    let mut projected: Vec<ReadParameter> = Vec::new();
    let mut unresolved = 0usize;
    let mut bounded = 0usize;
    let mut unresolved_scopes = 0usize;
    let mut value_only = 0usize;
    let mut formula_mismatches = 0usize;
    let mut display_assumed_parameters = 0usize;
    let mut display_conflict_parameters = 0usize;
    let mut layout_assumed = BTreeMap::<[u8; 16], usize>::new();
    for parameter in &inventory.parameters {
        let token = parameter.identity.segment_token.as_str();
        if parameters
            .get(&(token, parameter.identity.record_ordinal))
            .and_then(Option::as_ref)
            .is_none()
        {
            unresolved += 1;
            continue;
        }
        let owner = match scopes.of(
            token,
            parameter.header.context,
            parameter.identity.record_ordinal,
            &parameter.name,
        ) {
            Some(ParameterScope::Document) => None,
            Some(ParameterScope::FlatPattern(feature)) => Some(feature.clone()),
            None => {
                unresolved_scopes += 1;
                continue;
            }
        };
        let Some(unit) = resolve_unit(token, parameter.unit.index(), &units) else {
            unresolved += 1;
            continue;
        };
        let (symbol, scale_to_internal, display_use) = choose_display(&unit, display);
        match display_use {
            DisplayUse::Conflict => display_conflict_parameters += 1,
            DisplayUse::Assumed => display_assumed_parameters += 1,
            DisplayUse::Document | DisplayUse::Native => {}
        }
        let opaque_unit = opaque_literal_formula(
            token,
            parameter.formula.index(),
            &expressions,
            &units,
            &inventory.opaque_base_units,
        );
        let expression_length = match renderer.shape(token, parameter.formula.index())? {
            ExpressionShape::Text(length) => length,
            ExpressionShape::Open if opaque_unit.is_some() => 0,
            ExpressionShape::Open => {
                unresolved += 1;
                continue;
            }
            ExpressionShape::Bounded => {
                bounded += 1;
                continue;
            }
        };
        let value = match unit.dimension {
            PmDcUnitDimension::Length => {
                Length::new(parameter.model_value.get() * 10.0).map(ParameterValue::Length)
            }
            PmDcUnitDimension::Angle => Some(ParameterValue::Angle(Angle::from_assigned_real(
                parameter.model_value,
            ))),
            PmDcUnitDimension::Dimensionless => Some(ParameterValue::Real(parameter.model_value)),
        };
        let Some(value) = value else {
            unresolved += 1;
            continue;
        };
        let number = match &value {
            ParameterValue::Length(value) => FiniteReal::new(value.get()),
            ParameterValue::Angle(value) => FiniteReal::new(value.get()),
            ParameterValue::Real(value) => Some(*value),
        };
        let Some(number) = number else {
            unresolved += 1;
            continue;
        };
        ctx.admit_entities(
            cadmpeg_core::decode::u64_from_index(projected.len()) + 1,
            admitted_entities,
            "project Inventor parameter",
        )?;
        let id = parameter_id(parameter)?;
        let (expression, dependencies) = if let (Some(unit_type), ExpressionShape::Open) = (
            opaque_unit,
            renderer.shape(token, parameter.formula.index())?,
        ) {
            if unit_type == UNDEFINED_BASE_UNIT_TYPE {
                value_only += 1;
            } else {
                *layout_assumed.entry(unit_type).or_insert(0) += 1;
            }
            (String::new(), Vec::new())
        } else {
            let (text, dependencies) =
                renderer.emit(token, parameter.formula.index(), expression_length)?;
            match evaluator.evaluate(token, parameter.formula.index())? {
                Some(evaluated) if !formula_reproduces(evaluated, parameter.model_value.get()) => {
                    formula_mismatches += 1;
                    match literal_text(parameter.model_value.get(), symbol, scale_to_internal) {
                        Some(literal) => (literal, Vec::new()),
                        None => (text, dependencies),
                    }
                }
                _ => (text, dependencies),
            }
        };
        projected.push(ReadParameter {
            id,
            owner,
            source_ordinal: parameter.header.source_index,
            closure_ordinal: 0,
            name: parameter.name.clone(),
            expression,
            dependencies,
            dimension: unit.dimension,
            number: Some(number),
            symbol: Some(symbol.to_owned()),
            native_ref: parameter.id(),
        });
    }
    let (projected, graph_rejections) = close_parameter_graph(ctx, projected)?;
    *admitted_entities = cadmpeg_core::decode::u64_from_index(projected.len());
    Ok(ParameterProjection {
        reads: projected,
        unresolved: unresolved + graph_rejections,
        bounded,
        unresolved_scopes,
        value_only,
        layout_assumed,
        formula_mismatches,
        display_assumed: (display_assumed_parameters, renderer.literal_assumed.get()),
        display_conflicts: (
            display_conflict_parameters,
            renderer.literal_conflicts.get(),
        ),
    })
}

/// The record type of the base unit when a parameter formula is one value
/// literal whose unit definition has one numerator naming a record of the
/// base-unit layout and an unrecognised type. Such a literal has an exact
/// internal value and no known display symbol.
fn opaque_literal_formula(
    token: &str,
    formula: u32,
    expressions: &HashMap<(&str, u32), Option<&PmDcExpression>>,
    units: &HashMap<(&str, u32), Option<&PmDcUnit>>,
    opaque: &HashMap<(String, u32), [u8; 16]>,
) -> Option<[u8; 16]> {
    let ordinal = formula.checked_sub(1)?;
    let expression = expressions.get(&(token, ordinal)).copied().flatten()?;
    if !matches!(expression.kind, PmDcExpressionKind::Value { .. }) {
        return None;
    }
    let unit_ordinal = expression.unit.index().checked_sub(1)?;
    let definition = units.get(&(token, unit_ordinal)).copied().flatten()?;
    let PmDcUnitKind::Definition {
        numerators,
        denominators,
        derived,
        ..
    } = &definition.kind
    else {
        return None;
    };
    let [base] = numerators.references() else {
        return None;
    };
    if !denominators.references().is_empty() || derived.index() != 0 {
        return None;
    }
    let base_ordinal = base.index().checked_sub(1)?;
    opaque.get(&(token.to_owned(), base_ordinal)).copied()
}

/// Whether a payload has the 22-byte base-unit layout with magnitude 1 and
/// factor 1.
fn has_unscaled_base_unit_layout(source: View<'_>) -> bool {
    let mut cursor = Cursor::new(source);
    let parsed = (|| {
        cursor.u32("base-unit header value")?;
        cursor.u16("base-unit header id")?;
        let magnitude = cursor.f64("base-unit magnitude")?;
        let factor = cursor.f64("base-unit factor")?;
        cursor.finish("base unit")?;
        Ok::<_, CodecError>(
            magnitude.get().to_bits() == 1.0_f64.to_bits()
                && factor.get().to_bits() == 1.0_f64.to_bits(),
        )
    })();
    parsed.unwrap_or(false)
}

fn close_parameter_graph(
    ctx: &DecodeContext<'_>,
    parameters: Vec<ReadParameter>,
) -> Result<(Vec<ReadParameter>, usize), CodecError> {
    let count = parameters.len();
    let indices = parameters
        .iter()
        .enumerate()
        .map(|(index, parameter)| (&parameter.id, index))
        .collect::<HashMap<_, _>>();
    let mut remaining = ctx.alloc_filled(count, 0usize, "admit Inventor parameter indegrees")?;
    let mut dependents = ctx.alloc_filled(
        count,
        Vec::<usize>::new(),
        "admit Inventor parameter adjacency",
    )?;
    // Ready parameters leave in source order, so the evaluation order keeps
    // the source order wherever no dependency forbids it.
    let mut ready = BinaryHeap::new();
    for (index, parameter) in parameters.iter().enumerate() {
        for dependency in &parameter.dependencies {
            if let Some(&source) = indices.get(dependency) {
                remaining[index] += 1;
                dependents[source].push(index);
            } else {
                remaining[index] += 1;
            }
        }
        if remaining[index] == 0 {
            ready.push(Reverse((parameter.source_ordinal, index)));
        }
    }
    let mut position = ctx.alloc_filled(count, None::<u32>, "admit Inventor parameter closure")?;
    let mut scope_lengths = HashMap::<Option<&str>, u32>::new();
    while let Some(Reverse((_, source))) = ready.pop() {
        let scope = parameters[source]
            .owner
            .as_ref()
            .map(cadmpeg_ir::design::ids::FeatureId::as_str);
        let length = scope_lengths.entry(scope).or_default();
        position[source] = Some(*length);
        *length = length
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("Inventor parameter scope length overflows"))?;
        for &dependent in &dependents[source] {
            remaining[dependent] -= 1;
            if remaining[dependent] == 0 {
                ready.push(Reverse((parameters[dependent].source_ordinal, dependent)));
            }
        }
    }
    let accepted = position.iter().filter(|value| value.is_some()).count();
    Ok((
        parameters
            .into_iter()
            .zip(position)
            .filter_map(|(mut parameter, position)| {
                parameter.closure_ordinal = position?;
                Some(parameter)
            })
            .collect(),
        count - accepted,
    ))
}

fn parameter_id<T: RecordPayload>(parameter: &Located<T>) -> Result<ParameterId, CodecError> {
    Ok(ParameterId::compose(
        &cadmpeg_ir::identity_namespace!("inventor", "design", "parameter"),
        parameter.identity.key()?,
    ))
}

struct ResolvedUnit<'a> {
    dimension: PmDcUnitDimension,
    symbol: &'a str,
    scale_to_internal: FiniteReal,
    /// Whether the base-unit record states a display unit rather than only
    /// the dimension of the value.
    states_display: bool,
}

/// Whether a base-unit record type states a display unit rather than only the
/// dimension of the values that name it.
fn states_display_unit(type_id: &crate::record_identity::RecordTypeId) -> bool {
    [
        METRE_TYPE,
        INCH_TYPE,
        FOOT_TYPE,
        RADIAN_TYPE,
        SECOND_DEGREE_TYPE,
    ]
    .iter()
    .any(|stated| *type_id == crate::record_identity::RecordTypeId::from_bytes(*stated))
}

fn resolve_unit<'a>(
    token: &str,
    reference: u32,
    units: &HashMap<(&str, u32), Option<&'a PmDcUnit>>,
) -> Option<ResolvedUnit<'a>> {
    let ordinal = reference.checked_sub(1)?;
    let definition = units.get(&(token, ordinal)).and_then(Option::as_ref)?;
    let PmDcUnitKind::Definition {
        numerators,
        denominators,
        derived,
        ..
    } = &definition.kind
    else {
        return None;
    };
    if numerators.references().len() != 1
        || !denominators.references().is_empty()
        || derived.index() != 0
    {
        return None;
    }
    let base_ordinal = numerators.references()[0].index().checked_sub(1)?;
    let base = units.get(&(token, base_ordinal)).and_then(Option::as_ref)?;
    let PmDcUnitKind::Base {
        dimension,
        symbol,
        scale_to_internal,
        magnitude: _,
        factor: _,
    } = &base.kind
    else {
        return None;
    };
    Some(ResolvedUnit {
        dimension: *dimension,
        symbol,
        scale_to_internal: *scale_to_internal,
        states_display: states_display_unit(&base.identity.type_id),
    })
}

/// Bytes one rendered parameter expression may span. Each use of a shared
/// operand is rendered in full, so text can double with every graph level.
// resource-cap: MAX_EXPRESSION_TEXT_BYTES = 4
pub(crate) const MAX_EXPRESSION_TEXT_BYTES: usize = 1 << 16;

/// What an expression renders to, decided before any text is built.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExpressionShape {
    /// The expression renders to this many bytes.
    Text(usize),
    /// A node it reaches does not resolve.
    Open,
    /// Its text would pass [`MAX_EXPRESSION_TEXT_BYTES`].
    Bounded,
}

impl ExpressionShape {
    fn of_length(length: Option<usize>) -> Self {
        length
            .filter(|length| *length <= MAX_EXPRESSION_TEXT_BYTES)
            .map_or(Self::Bounded, Self::Text)
    }
}

/// One measured node and the nesting depth its walk reached, itself included.
#[derive(Clone, Copy)]
struct MeasuredExpression {
    height: usize,
    shape: ExpressionShape,
}

impl MeasuredExpression {
    const UNRESOLVED_LEAF: Self = Self {
        height: 1,
        shape: ExpressionShape::Open,
    };

    fn leaf(length: Option<usize>) -> Self {
        length.map_or(Self::UNRESOLVED_LEAF, |length| Self {
            height: 1,
            shape: ExpressionShape::of_length(Some(length)),
        })
    }
}

enum ExpressionPiece {
    Node(u32),
    Literal(&'static str),
}

/// Renders parameter formulas over one inventory's expression graph.
///
/// Every node is measured once for all parameters. Text is built only for a
/// formula whose measured length fits [`MAX_EXPRESSION_TEXT_BYTES`].
struct ExpressionRenderer<'a, 'b> {
    ctx: &'b DecodeContext<'b>,
    expressions: &'b HashMap<(&'a str, u32), Option<&'a PmDcExpression>>,
    units: &'b HashMap<(&'a str, u32), Option<&'a PmDcUnit>>,
    parameters: &'b HashMap<(&'a str, u32), Option<&'a PmDcParameter>>,
    display: &'b DocumentDisplayUnits,
    measured: HashMap<(&'a str, u32), MeasuredExpression>,
    visiting: HashSet<(&'a str, u32)>,
    /// Literal uses rendered in the document's unit against a record that
    /// states another.
    literal_conflicts: std::cell::Cell<usize>,
    /// Literal uses rendered in a unit no settled document statement gives.
    literal_assumed: std::cell::Cell<usize>,
}

impl<'a, 'b> ExpressionRenderer<'a, 'b> {
    fn new(
        ctx: &'b DecodeContext<'b>,
        expressions: &'b HashMap<(&'a str, u32), Option<&'a PmDcExpression>>,
        units: &'b HashMap<(&'a str, u32), Option<&'a PmDcUnit>>,
        parameters: &'b HashMap<(&'a str, u32), Option<&'a PmDcParameter>>,
        display: &'b DocumentDisplayUnits,
    ) -> Self {
        Self {
            ctx,
            expressions,
            units,
            parameters,
            display,
            measured: HashMap::new(),
            visiting: HashSet::new(),
            literal_conflicts: std::cell::Cell::new(0),
            literal_assumed: std::cell::Cell::new(0),
        }
    }

    /// The shape of the expression `reference` names in segment `token`.
    fn shape(&mut self, token: &'a str, reference: u32) -> Result<ExpressionShape, CodecError> {
        Ok(self.measure(token, reference)?.shape)
    }

    fn measure(
        &mut self,
        token: &'a str,
        reference: u32,
    ) -> Result<MeasuredExpression, CodecError> {
        let _depth = self.ctx.enter_nested("walk Inventor expression graph")?;
        let Some(ordinal) = reference.checked_sub(1) else {
            return Ok(MeasuredExpression::UNRESOLVED_LEAF);
        };
        let key = (token, ordinal);
        if self.visiting.contains(&key) {
            return Err(CodecError::Malformed(
                "Inventor expression graph contains a cycle".into(),
            ));
        }
        if let Some(measured) = self.measured.get(&key).copied() {
            admit_cached_expression_depth(self.ctx, measured.height - 1)?;
            return Ok(measured);
        }
        let Some(expression) = self.expressions.get(&key).copied().flatten() else {
            return Ok(MeasuredExpression::UNRESOLVED_LEAF);
        };
        self.visiting.insert(key);
        let measured = self.measure_node(token, expression)?;
        self.visiting.remove(&key);
        self.measured.insert(key, measured);
        Ok(measured)
    }

    fn measure_node(
        &mut self,
        token: &'a str,
        expression: &'a PmDcExpression,
    ) -> Result<MeasuredExpression, CodecError> {
        Ok(match &expression.kind {
            PmDcExpressionKind::Value { .. } => MeasuredExpression::leaf(
                value_text(token, expression, self.units, self.display).map(|(text, _)| text.len()),
            ),
            PmDcExpressionKind::ParameterReference { operand } => MeasuredExpression::leaf(
                self.reference_target(token, operand.index())
                    .map(|target| target.name.len()),
            ),
            PmDcExpressionKind::Unary { operation, operand } => {
                let operand = self.measure(token, operand.index())?;
                let shape = match operand.shape {
                    ExpressionShape::Text(length) => ExpressionShape::of_length(
                        length.checked_add(unary_prefix(*operation).len() + ")".len()),
                    ),
                    unrendered => unrendered,
                };
                MeasuredExpression {
                    height: operand.height + 1,
                    shape,
                }
            }
            PmDcExpressionKind::Function {
                function,
                arguments,
            } => {
                let ([argument], Some(name)) = (arguments.references(), function_name(*function))
                else {
                    return Ok(MeasuredExpression::UNRESOLVED_LEAF);
                };
                let argument = self.measure(token, argument.index())?;
                MeasuredExpression {
                    height: argument.height + 1,
                    shape: match argument.shape {
                        ExpressionShape::Text(length) => {
                            ExpressionShape::of_length(length.checked_add(name.len() + "()".len()))
                        }
                        unrendered => unrendered,
                    },
                }
            }
            PmDcExpressionKind::Binary {
                operation,
                left,
                right,
            } => {
                let left = self.measure(token, left.index())?;
                let ExpressionShape::Text(left_length) = left.shape else {
                    return Ok(MeasuredExpression {
                        height: left.height + 1,
                        shape: left.shape,
                    });
                };
                let right = self.measure(token, right.index())?;
                let shape = match right.shape {
                    ExpressionShape::Text(right_length) => ExpressionShape::of_length(
                        left_length
                            .checked_add(right_length)
                            .and_then(|length| length.checked_add("() ".len()))
                            .and_then(|length| length.checked_add(binary_symbol(*operation).len()))
                            .and_then(|length| length.checked_add(" ()".len())),
                    ),
                    unrendered => unrendered,
                };
                MeasuredExpression {
                    height: left.height.max(right.height) + 1,
                    shape,
                }
            }
        })
    }

    /// The text of a formula measured at `length` bytes, charged as retained
    /// output, and the parameters it references in first-use order.
    fn emit(
        &self,
        token: &'a str,
        reference: u32,
        length: usize,
    ) -> Result<(String, Vec<ParameterId>), CodecError> {
        self.ctx.retain_bytes(
            cadmpeg_core::decode::u64_from_index(length),
            "retain Inventor parameter expression text",
        )?;
        let mut text = String::with_capacity(length);
        let mut dependencies = Vec::new();
        let mut referenced = HashSet::new();
        let mut pending = vec![ExpressionPiece::Node(reference)];
        while let Some(piece) = pending.pop() {
            let reference = match piece {
                ExpressionPiece::Literal(literal) => {
                    text.push_str(literal);
                    continue;
                }
                ExpressionPiece::Node(reference) => reference,
            };
            let expression = reference
                .checked_sub(1)
                .and_then(|ordinal| self.expressions.get(&(token, ordinal)).copied().flatten())
                .ok_or_else(expression_changed_after_measure)?;
            match &expression.kind {
                PmDcExpressionKind::Value { .. } => {
                    let (literal, use_) = value_text(token, expression, self.units, self.display)
                        .ok_or_else(expression_changed_after_measure)?;
                    match use_ {
                        DisplayUse::Conflict => {
                            self.literal_conflicts.set(self.literal_conflicts.get() + 1);
                        }
                        DisplayUse::Assumed => {
                            self.literal_assumed.set(self.literal_assumed.get() + 1);
                        }
                        DisplayUse::Document | DisplayUse::Native => {}
                    }
                    text.push_str(&literal);
                }
                PmDcExpressionKind::ParameterReference { operand } => {
                    let target = self
                        .reference_target(token, operand.index())
                        .ok_or_else(expression_changed_after_measure)?;
                    if referenced.insert(operand.index()) {
                        dependencies.push(parameter_id(target)?);
                    }
                    text.push_str(&target.name);
                }
                PmDcExpressionKind::Function {
                    function,
                    arguments,
                } => {
                    let ([argument], Some(name)) =
                        (arguments.references(), function_name(*function))
                    else {
                        return Err(expression_changed_after_measure());
                    };
                    pending.extend([
                        ExpressionPiece::Literal(")"),
                        ExpressionPiece::Node(argument.index()),
                        ExpressionPiece::Literal("("),
                        ExpressionPiece::Literal(name),
                    ]);
                }
                PmDcExpressionKind::Unary { operation, operand } => pending.extend([
                    ExpressionPiece::Literal(")"),
                    ExpressionPiece::Node(operand.index()),
                    ExpressionPiece::Literal(unary_prefix(*operation)),
                ]),
                PmDcExpressionKind::Binary {
                    operation,
                    left,
                    right,
                } => pending.extend([
                    ExpressionPiece::Literal(")"),
                    ExpressionPiece::Node(right.index()),
                    ExpressionPiece::Literal(" ("),
                    ExpressionPiece::Literal(binary_symbol(*operation)),
                    ExpressionPiece::Literal(") "),
                    ExpressionPiece::Node(left.index()),
                    ExpressionPiece::Literal("("),
                ]),
            }
        }
        Ok((text, dependencies))
    }

    /// The parameter a reference expression names, when it resolves uniquely.
    fn reference_target(&self, token: &'a str, reference: u32) -> Option<&'a PmDcParameter> {
        let ordinal = reference.checked_sub(1)?;
        self.parameters.get(&(token, ordinal)).copied().flatten()
    }
}

/// Evaluates expression graphs in internal units: centimetres, radians, and
/// plain numbers. A node's unit record sets its displayed text only, so the
/// evaluation ignores it.
struct ExpressionEvaluator<'a, 'b> {
    ctx: &'b DecodeContext<'b>,
    expressions: &'b HashMap<(&'a str, u32), Option<&'a PmDcExpression>>,
    parameters: &'b HashMap<(&'a str, u32), Option<&'a PmDcParameter>>,
    evaluated: HashMap<(&'a str, u32), Option<f64>>,
    visiting: HashSet<(&'a str, u32)>,
}

impl<'a, 'b> ExpressionEvaluator<'a, 'b> {
    fn new(
        ctx: &'b DecodeContext<'b>,
        expressions: &'b HashMap<(&'a str, u32), Option<&'a PmDcExpression>>,
        parameters: &'b HashMap<(&'a str, u32), Option<&'a PmDcParameter>>,
    ) -> Self {
        Self {
            ctx,
            expressions,
            parameters,
            evaluated: HashMap::new(),
            visiting: HashSet::new(),
        }
    }

    /// The value of the expression `reference` names in segment `token`, or
    /// `None` when a node of its graph does not resolve. A resolved value may
    /// be non-finite.
    fn evaluate(&mut self, token: &'a str, reference: u32) -> Result<Option<f64>, CodecError> {
        let _depth = self.ctx.enter_nested("walk Inventor expression graph")?;
        let Some(ordinal) = reference.checked_sub(1) else {
            return Ok(None);
        };
        let key = (token, ordinal);
        if self.visiting.contains(&key) {
            return Ok(None);
        }
        if let Some(value) = self.evaluated.get(&key) {
            return Ok(*value);
        }
        let Some(expression) = self.expressions.get(&key).copied().flatten() else {
            return Ok(None);
        };
        self.visiting.insert(key);
        let value = self.evaluate_node(token, expression)?;
        self.visiting.remove(&key);
        self.evaluated.insert(key, value);
        Ok(value)
    }

    fn evaluate_node(
        &mut self,
        token: &'a str,
        expression: &'a PmDcExpression,
    ) -> Result<Option<f64>, CodecError> {
        let value = match &expression.kind {
            PmDcExpressionKind::Value { value, .. } => Some(value.get()),
            PmDcExpressionKind::ParameterReference { operand } => {
                match operand.index().checked_sub(1) {
                    Some(ordinal) => self
                        .parameters
                        .get(&(token, ordinal))
                        .copied()
                        .flatten()
                        .map(|parameter| parameter.model_value.get()),
                    None => None,
                }
            }
            PmDcExpressionKind::Unary { operation, operand } => self
                .evaluate(token, operand.index())?
                .map(|value| match operation {
                    PmDcUnaryOperation::Negate => -value,
                    PmDcUnaryOperation::Parentheses => value,
                }),
            PmDcExpressionKind::Binary {
                operation,
                left,
                right,
            } => {
                let left = self.evaluate(token, left.index())?;
                let right = self.evaluate(token, right.index())?;
                match (left, right) {
                    (Some(left), Some(right)) => Some(match operation {
                        PmDcBinaryOperation::Add => left + right,
                        PmDcBinaryOperation::Subtract => left - right,
                        PmDcBinaryOperation::Multiply => left * right,
                        PmDcBinaryOperation::Divide => left / right,
                        PmDcBinaryOperation::Modulo => left % right,
                        PmDcBinaryOperation::Power => left.powf(right),
                    }),
                    _ => None,
                }
            }
            PmDcExpressionKind::Function {
                function,
                arguments,
            } => {
                let [argument] = arguments.references() else {
                    return Ok(None);
                };
                match (*function, self.evaluate(token, argument.index())?) {
                    (1, Some(value)) => Some(value.cos()),
                    (2, Some(value)) => Some(value.sin()),
                    (3, Some(value)) => Some(value.tan()),
                    _ => None,
                }
            }
        };
        Ok(value)
    }
}

/// The relative tolerance within which a worked-out formula reproduces the
/// stored model value.
const FORMULA_VALUE_RELATIVE_TOLERANCE: f64 = 1e-9;
/// The absolute floor in internal units for a stored value at zero.
const FORMULA_VALUE_ABSOLUTE_FLOOR: f64 = 1e-12;

/// Whether an evaluated formula reproduces the stored model value: within
/// [`FORMULA_VALUE_RELATIVE_TOLERANCE`] relative, with an absolute floor of
/// [`FORMULA_VALUE_ABSOLUTE_FLOOR`] in internal units for a stored value at
/// zero.
fn formula_reproduces(evaluated: f64, stored: f64) -> bool {
    evaluated.is_finite() && {
        let difference = (evaluated - stored).abs();
        difference <= FORMULA_VALUE_RELATIVE_TOLERANCE * stored.abs()
            || difference <= FORMULA_VALUE_ABSOLUTE_FLOOR
    }
}

/// The text of a value expression, or `None` when its unit or its value in
/// that unit does not resolve. With the text, how its displayed unit was
/// chosen.
fn value_text(
    token: &str,
    expression: &PmDcExpression,
    units: &HashMap<(&str, u32), Option<&PmDcUnit>>,
    display: &DocumentDisplayUnits,
) -> Option<(String, DisplayUse)> {
    let PmDcExpressionKind::Value { value, .. } = &expression.kind else {
        return None;
    };
    let unit = resolve_unit(token, expression.unit.index(), units)?;
    let (symbol, scale_to_internal, use_) = choose_display(&unit, display);
    literal_text(value.get(), symbol, scale_to_internal).map(|text| (text, use_))
}

/// The text of an internal value as a literal in the unit `symbol` names at
/// `scale_to_internal` internal units per displayed unit.
fn literal_text(value: f64, symbol: &str, scale_to_internal: f64) -> Option<String> {
    let mut text = displayed_value(value, scale_to_internal)?;
    if !symbol.is_empty() {
        text.push(' ');
        text.push_str(symbol);
    }
    Some(text)
}

/// The decimal counts a displayed value tries before it falls back to the
/// shortest decimal of its quotient.
// resource-cap: MAX_DISPLAYED_DECIMALS = N
const MAX_DISPLAYED_DECIMALS: usize = 15;

/// The value in its display unit at the shortest decimal count that converts
/// back to `value` under `scale`. A value without such a count keeps its
/// shortest decimal.
fn displayed_value(value: f64, scale: f64) -> Option<String> {
    let scalar = FiniteReal::new(value / scale)?;
    if scalar.get() == 0.0 {
        return Some("0".to_owned());
    }
    let shown = scalar.get();
    let shortest = (0..=MAX_DISPLAYED_DECIMALS)
        .map(|decimals| format!("{shown:.decimals$}"))
        .find(|text| {
            text.parse::<f64>()
                .is_ok_and(|parsed| parsed * scale == value)
        });
    Some(shortest.unwrap_or_else(|| shown.to_string()))
}

const fn binary_symbol(operation: PmDcBinaryOperation) -> &'static str {
    match operation {
        PmDcBinaryOperation::Add => "+",
        PmDcBinaryOperation::Subtract => "-",
        PmDcBinaryOperation::Multiply => "*",
        PmDcBinaryOperation::Divide => "/",
        PmDcBinaryOperation::Modulo => "%",
        PmDcBinaryOperation::Power => "^",
    }
}

fn expression_changed_after_measure() -> CodecError {
    CodecError::Malformed("Inventor expression changed between measure and render".into())
}

fn admit_cached_expression_depth(
    ctx: &DecodeContext<'_>,
    remaining: usize,
) -> Result<(), CodecError> {
    if remaining == 0 {
        return Ok(());
    }
    let _depth = ctx.enter_nested("walk cached Inventor expression depth")?;
    admit_cached_expression_depth(ctx, remaining - 1)
}

fn parse_parameter(
    ctx: &DecodeContext<'_>,
    source: View<'_>,
    version: u8,
) -> Result<PmDcParameterPayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header = content_header(&mut cursor, version)?;
    let name = cursor.utf16(ctx, "parameter name")?;
    // Segment major versions with class-offset words store no name value.
    let name_value = if crate::pmdc::class_offsets::stores_class_offsets(version) {
        0
    } else {
        cursor.u32("parameter name value")?
    };
    let unit = cursor.reference("parameter unit reference")?;
    let formula = cursor.reference("parameter formula reference")?;
    let nominal_value = cursor.f64("parameter nominal value")?;
    let model_value = cursor.f64("parameter model value")?;
    let tolerance = cursor.u16("parameter tolerance")?;
    let terminal_value = cursor.i16("parameter terminal value")?;
    cursor.finish("parameter")?;
    Ok(PmDcParameterPayload {
        save_version_major: version,
        header,
        name,
        name_value,
        unit,
        formula,
        nominal_value,
        model_value,
        tolerance,
        terminal_value,
    })
}

fn parse_text_parameter(
    ctx: &DecodeContext<'_>,
    source: View<'_>,
    version: u8,
) -> Result<PmDcTextParameterPayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header = content_header(&mut cursor, version)?;
    let name = cursor.utf16(ctx, "text parameter name")?;
    let flag = cursor.u32("text parameter flag")?;
    let text = cursor.utf16(ctx, "text parameter text")?;
    cursor.finish("text parameter")?;
    Ok(PmDcTextParameterPayload {
        save_version_major: version,
        header,
        name,
        flag,
        text,
    })
}

fn expression_header(
    source: View<'_>,
) -> Result<(Cursor<'_>, u32, u16, PmDcReference), CodecError> {
    let mut cursor = Cursor::new(source);
    let header_value = cursor.u32("expression header value")?;
    let header_id = cursor.u16("expression header id")?;
    let unit = cursor.reference("expression unit reference")?;
    Ok((cursor, header_value, header_id, unit))
}

fn parse_value_expression(
    source: View<'_>,
    version: u8,
) -> Result<PmDcExpressionPayload, CodecError> {
    let (mut cursor, header_value, header_id, unit) = expression_header(source)?;
    let value = cursor.f64("literal expression value")?;
    let value_type = cursor.u16("literal expression value type")?;
    // Segment major versions with class-offset words store no value state.
    let state = if crate::pmdc::class_offsets::stores_class_offsets(version) {
        0
    } else {
        cursor.u32("literal expression state")?
    };
    cursor.finish("literal expression")?;
    Ok(PmDcExpressionPayload {
        save_version_major: version,
        header_value,
        header_id,
        unit,
        kind: PmDcExpressionKind::Value {
            value,
            value_type,
            state,
        },
    })
}

fn parse_reference_expression(
    source: View<'_>,
    version: u8,
) -> Result<PmDcExpressionPayload, CodecError> {
    let (mut cursor, header_value, header_id, unit) = expression_header(source)?;
    let operand = cursor.reference("parameter-reference expression operand")?;
    cursor.finish("parameter-reference expression")?;
    Ok(PmDcExpressionPayload {
        save_version_major: version,
        header_value,
        header_id,
        unit,
        kind: PmDcExpressionKind::ParameterReference { operand },
    })
}

fn parse_unary_expression(
    source: View<'_>,
    version: u8,
    operation: PmDcUnaryOperation,
) -> Result<PmDcExpressionPayload, CodecError> {
    let (mut cursor, header_value, header_id, unit) = expression_header(source)?;
    let operand = cursor.reference("unary expression operand")?;
    cursor.finish("unary expression")?;
    Ok(PmDcExpressionPayload {
        save_version_major: version,
        header_value,
        header_id,
        unit,
        kind: PmDcExpressionKind::Unary { operation, operand },
    })
}

fn parse_function_expression(
    source: View<'_>,
    version: u8,
) -> Result<PmDcExpressionPayload, CodecError> {
    let (mut cursor, header_value, header_id, unit) = expression_header(source)?;
    let arguments = crate::pmdc::reference_list(&mut cursor, 2, "function expression arguments")?;
    let function = cursor.u32("function expression function")?;
    cursor.finish("function expression")?;
    Ok(PmDcExpressionPayload {
        save_version_major: version,
        header_value,
        header_id,
        unit,
        kind: PmDcExpressionKind::Function {
            function,
            arguments,
        },
    })
}

/// The display name of a one-argument function code.
const fn function_name(function: u32) -> Option<&'static str> {
    match function {
        1 => Some("cos"),
        2 => Some("sin"),
        3 => Some("tan"),
        _ => None,
    }
}

fn parse_binary_expression(
    source: View<'_>,
    version: u8,
    operation: PmDcBinaryOperation,
) -> Result<PmDcExpressionPayload, CodecError> {
    let (mut cursor, header_value, header_id, unit) = expression_header(source)?;
    let left = cursor.reference("binary expression left operand")?;
    let right = cursor.reference("binary expression right operand")?;
    cursor.finish("binary expression")?;
    Ok(PmDcExpressionPayload {
        save_version_major: version,
        header_value,
        header_id,
        unit,
        kind: PmDcExpressionKind::Binary {
            operation,
            left,
            right,
        },
    })
}

fn parse_unit_definition(source: View<'_>, version: u8) -> Result<PmDcUnitPayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header_value = cursor.u32("unit header value")?;
    let header_id = cursor.u16("unit header id")?;
    let numerators = cursor.reference_array("unit numerators")?;
    let denominators = cursor.reference_array("unit denominators")?;
    let visible = cursor.u8("unit visibility")? != 0;
    let derived = cursor.reference("unit derived reference")?;
    cursor.finish("unit")?;
    Ok(PmDcUnitPayload {
        save_version_major: version,
        header_value,
        header_id,
        kind: PmDcUnitKind::Definition {
            numerators,
            denominators,
            visible,
            derived,
        },
    })
}

fn parse_base_unit(
    source: View<'_>,
    version: u8,
    dimension: PmDcUnitDimension,
    scale: BaseUnitScale,
) -> Result<PmDcUnitPayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header_value = cursor.u32("base-unit header value")?;
    let header_id = cursor.u16("base-unit header id")?;
    let magnitude = cursor.f64("base-unit magnitude")?;
    let factor = cursor.f64("base-unit factor")?;
    cursor.finish("base unit")?;
    let (symbol, scale_to_internal) = match scale {
        BaseUnitScale::TypeId(symbol, scale) => (symbol, scale),
        BaseUnitScale::Magnitude => metre_unit(magnitude.get()).ok_or_else(|| {
            CodecError::Malformed(format!(
                "Inventor PmDc metre base unit states magnitude {}",
                magnitude.get()
            ))
        })?,
    };
    Ok(PmDcUnitPayload {
        save_version_major: version,
        header_value,
        header_id,
        kind: PmDcUnitKind::Base {
            dimension,
            symbol: symbol.into(),
            scale_to_internal: FiniteReal::new(scale_to_internal).ok_or_else(|| {
                CodecError::Malformed("Inventor PmDc base-unit scale is not finite".into())
            })?,
            magnitude,
            factor,
        },
    })
}

/// Where a base-unit record states the internal value of one displayed unit.
#[derive(Debug, Clone, Copy, PartialEq)]
enum BaseUnitScale {
    /// The record type states the symbol and the scale.
    TypeId(&'static str, f64),
    /// The record's `magnitude` states its size in metres.
    Magnitude,
}

fn base_unit(type_id: [u8; 16]) -> Option<(PmDcUnitDimension, BaseUnitScale)> {
    match type_id {
        MILLIMETRE_TYPE => Some((PmDcUnitDimension::Length, BaseUnitScale::TypeId("mm", 0.1))),
        METRE_TYPE => Some((PmDcUnitDimension::Length, BaseUnitScale::Magnitude)),
        INCH_TYPE => Some((PmDcUnitDimension::Length, BaseUnitScale::TypeId("in", 2.54))),
        FOOT_TYPE => Some((
            PmDcUnitDimension::Length,
            BaseUnitScale::TypeId("ft", 30.48),
        )),
        RADIAN_TYPE => Some((PmDcUnitDimension::Angle, BaseUnitScale::TypeId("rad", 1.0))),
        DEGREE_TYPE | SECOND_DEGREE_TYPE => Some((
            PmDcUnitDimension::Angle,
            BaseUnitScale::TypeId("deg", std::f64::consts::PI / 180.0),
        )),
        DIMENSIONLESS_TYPE => Some((
            PmDcUnitDimension::Dimensionless,
            BaseUnitScale::TypeId("", 1.0),
        )),
        UNITLESS_TYPE => Some((
            PmDcUnitDimension::Dimensionless,
            BaseUnitScale::TypeId("ul", 1.0),
        )),
        _ => None,
    }
}

/// How near a metre magnitude must come to a display unit's size in metres to
/// name that unit.
const METRE_MAGNITUDE_TOLERANCE: f64 = 1e-9;

/// The symbol and internal value of one displayed unit of a metre base-unit
/// record, from the magnitude that states the unit in metres.
fn metre_unit(magnitude: f64) -> Option<(&'static str, f64)> {
    [(0.001, "mm", 0.1), (0.01, "cm", 1.0), (1.0, "m", 100.0)]
        .into_iter()
        .find(|(metres, _, _)| (magnitude / metres - 1.0).abs() < METRE_MAGNITUDE_TOLERANCE)
        .map(|(_, symbol, scale)| (symbol, scale))
}

/// The text that opens a unary node; `)` closes it.
const fn unary_prefix(operation: PmDcUnaryOperation) -> &'static str {
    match operation {
        PmDcUnaryOperation::Negate => "-(",
        PmDcUnaryOperation::Parentheses => "(",
    }
}

fn unary_operation(type_id: [u8; 16]) -> Option<PmDcUnaryOperation> {
    match type_id {
        EXPRESSION_NEGATE_TYPE => Some(PmDcUnaryOperation::Negate),
        EXPRESSION_PARENTHESES_TYPE => Some(PmDcUnaryOperation::Parentheses),
        _ => None,
    }
}

fn binary_operation(type_id: [u8; 16]) -> Option<PmDcBinaryOperation> {
    match type_id {
        EXPRESSION_ADD_TYPE => Some(PmDcBinaryOperation::Add),
        EXPRESSION_SUBTRACT_TYPE => Some(PmDcBinaryOperation::Subtract),
        EXPRESSION_MULTIPLY_TYPE => Some(PmDcBinaryOperation::Multiply),
        EXPRESSION_DIVIDE_TYPE => Some(PmDcBinaryOperation::Divide),
        EXPRESSION_MODULO_TYPE => Some(PmDcBinaryOperation::Modulo),
        EXPRESSION_POWER_TYPE => Some(PmDcBinaryOperation::Power),
        _ => None,
    }
}

impl Cursor<'_> {
    fn reference_array(
        &mut self,
        field: &str,
    ) -> Result<PmDcPairedReferenceList<[u16; 2]>, CodecError> {
        let marker = [
            self.u16("reference-array marker 0")?,
            self.u16("reference-array marker 1")?,
        ];
        if marker != [3, 0x3000] {
            return Err(CodecError::malformed(format_args!(
                "Inventor PmDc {field} marker is {marker:?}"
            )));
        }
        let count = usize::try_from(self.u32("reference-array count")?).map_err(|_| {
            CodecError::Malformed("Inventor numeric value exceeds target range".into())
        })?;
        let metadata = if count == 0 {
            None
        } else {
            Some([
                self.u16("reference-array metadata 0")?,
                self.u16("reference-array metadata 1")?,
            ])
        };
        let mut references = Vec::new();
        for _ in 0..count {
            references.push(self.reference("reference-array entry")?);
        }
        PmDcPairedReferenceList::new(metadata, references).ok_or_else(|| {
            CodecError::Malformed(
                "Inventor PmDc unit reference list metadata disagrees with length".into(),
            )
        })
    }
}

pub(crate) type PmDcParameter = Located<PmDcParameterPayload>;

impl RecordPayload for PmDcParameterPayload {
    const KIND: &'static str = "parameter";
}

pub(crate) type PmDcTextParameter = Located<PmDcTextParameterPayload>;

impl RecordPayload for PmDcTextParameterPayload {
    const KIND: &'static str = "text-parameter";
}

pub(crate) type PmDcExpression = Located<PmDcExpressionPayload>;

impl RecordPayload for PmDcExpressionPayload {
    const KIND: &'static str = "expression";
}

pub(crate) type PmDcUnit = Located<PmDcUnitPayload>;

impl RecordPayload for PmDcUnitPayload {
    const KIND: &'static str = "unit";
}

/// The `(type id, payload)` records of one dimensionless document parameter
/// `ratio = 1` at record ordinals 0 through 5: base unit, unit definition,
/// literal formula, parameter, the document model root naming the fixture
/// `PmBRepSegment`, and the parameter table that model root owns.
#[cfg(test)]
pub(crate) fn ratio_parameter_records() -> [([u8; 16], Vec<u8>); 6] {
    value_parameter_records(DIMENSIONLESS_TYPE, 1.0, 1.0)
}

/// The [`ratio_parameter_records`] records for a parameter named `ratio` whose
/// literal, nominal, and model value is `number`, and whose base-unit record
/// of type `base_type` carries `magnitude`.
#[cfg(test)]
pub(crate) fn value_parameter_records(
    base_type: [u8; 16],
    magnitude: f64,
    number: f64,
) -> [([u8; 16], Vec<u8>); 6] {
    use crate::test_support::test_fixtures::{push_u16, push_u32, push_utf16};

    let header = |bytes: &mut Vec<u8>| {
        push_u32(bytes, 0);
        push_u16(bytes, 0);
    };
    let mut base = Vec::new();
    header(&mut base);
    base.extend_from_slice(&magnitude.to_le_bytes());
    base.extend_from_slice(&1.0_f64.to_le_bytes());

    let mut unit = Vec::new();
    header(&mut unit);
    for (metadata, references) in [(Some([0_u16, 0]), [1_u32].as_slice()), (None, &[])] {
        push_u16(&mut unit, 3);
        push_u16(&mut unit, 0x3000);
        push_u32(
            &mut unit,
            u32::try_from(references.len()).expect("fixture value fits u32"),
        );
        for value in metadata.into_iter().flatten() {
            push_u16(&mut unit, value);
        }
        for reference in references {
            push_u32(&mut unit, *reference);
        }
    }
    unit.push(1);
    push_u32(&mut unit, 0);

    let mut literal = Vec::new();
    header(&mut literal);
    push_u32(&mut literal, 2);
    literal.extend_from_slice(&number.to_le_bytes());
    push_u16(&mut literal, 0);
    push_u32(&mut literal, 0);

    // One-based qualified references to the parameter, model root and table.
    let (parameter_reference, root_reference, table_reference) =
        (0x8000_0004, 0x8000_0005, 0x8000_0006);
    let mut parameter = Vec::new();
    header(&mut parameter);
    for value in [0, 0, table_reference, 0] {
        push_u32(&mut parameter, value);
    }
    push_utf16(&mut parameter, "ratio");
    for value in [0, 2, 3] {
        push_u32(&mut parameter, value);
    }
    parameter.extend_from_slice(&number.to_le_bytes());
    parameter.extend_from_slice(&number.to_le_bytes());
    push_u16(&mut parameter, 0);
    parameter.extend_from_slice(&(-1_i16).to_le_bytes());

    let mut root = Vec::new();
    header(&mut root);
    push_u32(&mut root, 0);
    push_u32(&mut root, 0);
    root.extend_from_slice(&[0x11; 16]);
    push_utf16(&mut root, "Part");
    for value in [2, 0x3000] {
        push_u16(&mut root, value);
    }
    push_u32(&mut root, 0);
    for index in 0..15 {
        push_u32(&mut root, if index == 3 { table_reference } else { 0 });
    }
    push_utf16(&mut root, "PmBRepSegment");
    root.extend_from_slice(&1.0_f64.to_le_bytes());
    push_u32(&mut root, 0);

    let mut table = Vec::new();
    header(&mut table);
    push_u32(&mut table, 0);
    push_u32(&mut table, 0);
    push_u32(&mut table, root_reference);
    for value in [2, 0x3000] {
        push_u16(&mut table, value);
    }
    for value in [1, 0, 0, parameter_reference] {
        push_u32(&mut table, value);
    }
    for value in [6, 0x3000] {
        push_u16(&mut table, value);
    }
    for value in [1, 0, 0] {
        push_u32(&mut table, value);
    }
    push_utf16(&mut table, "ratio");
    push_u32(&mut table, parameter_reference);

    [
        (base_type, base),
        (UNIT_TYPE, unit),
        (EXPRESSION_VALUE_TYPE, literal),
        (PARAMETER_FULL_TYPE, parameter),
        (scope::MODEL_ROOT_TYPE, root),
        (scope::PARAMETER_TABLE_TYPE, table),
    ]
}

/// The [`ratio_parameter_records`] records for a parameter whose base unit is
/// the metre type stating `magnitude` metres and whose value is `number`.
#[cfg(test)]
pub(crate) fn metre_parameter_records(magnitude: f64, number: f64) -> [([u8; 16], Vec<u8>); 6] {
    value_parameter_records(METRE_TYPE, magnitude, number)
}

/// The [`ratio_parameter_records`] records for a parameter whose base unit is
/// the millimetre and whose value is `number` centimetres.
#[cfg(test)]
pub(crate) fn millimetre_parameter_records(number: f64) -> [([u8; 16], Vec<u8>); 6] {
    value_parameter_records(MILLIMETRE_TYPE, 1.0, number)
}

/// The [`ratio_parameter_records`] records for a parameter whose base unit is
/// the degree and whose value is `number` radians.
#[cfg(test)]
pub(crate) fn degree_parameter_records(number: f64) -> [([u8; 16], Vec<u8>); 6] {
    value_parameter_records(DEGREE_TYPE, 1.0, number)
}

#[cfg(test)]
mod tests {
    use super::ParameterValue;
    use super::{
        base_unit, bounded_expression_loss, close_parameter_graph, inventory, metre_unit,
        parse_binary_expression, parse_function_expression, parse_parameter, parse_text_parameter,
        parse_unary_expression, parse_unit_definition, parse_value_expression, project_parameters,
        project_text_parameters, ratio_parameter_records, scope, BaseUnitScale, DesignInventory,
        DocumentDisplayUnits, ExpressionRenderer, ExpressionShape, PmDcBinaryOperation,
        PmDcExpressionKind, PmDcExpressionPayload, PmDcParameterPayload, PmDcTextParameterPayload,
        PmDcUnaryOperation, PmDcUnitDimension, PmDcUnitKind, PmDcUnitPayload, ReadParameter,
        DEGREE_TYPE, DIMENSIONLESS_TYPE, EXPRESSION_ADD_TYPE, EXPRESSION_NEGATE_TYPE,
        EXPRESSION_REFERENCE_TYPE, EXPRESSION_VALUE_TYPE, MAX_EXPRESSION_TEXT_BYTES,
        PARAMETER_FULL_TYPE, SECOND_DEGREE_TYPE, TEXT_PARAMETER_TYPE, UNIT_TYPE,
    };
    use crate::container::InventorContainer;
    use crate::loss::InventorLossCode;
    use crate::pmdc::{PmDcContentHeader, PmDcPairedReferenceList, PmDcReference};
    use crate::record_identity::Located;
    use crate::rse::{RecordFrameState, SegmentBulkState, SegmentKind};
    use crate::test_support::test_fixtures::{
        acis_sphere_kernel_stream, primary_envelope_fixture_with,
        primary_envelope_fixture_with_design_version, EnvelopeDeclarations,
    };
    use cadmpeg_core::decode::{DecodeArena, DecodePolicy, ResourceDimension};
    use cadmpeg_core::decode::{DecodeContext, View};
    use cadmpeg_core::serde_erase::json;
    use cadmpeg_core::CodecError;
    use cadmpeg_ir::design::ids::ParameterId;
    use cadmpeg_ir::scalar::{FiniteReal, Length};
    use std::collections::HashMap;

    fn reference(index: u32, qualified: bool) -> PmDcReference {
        PmDcReference::new(index, qualified).expect("test reference index fits 31 bits")
    }

    fn real(value: f64) -> FiniteReal {
        FiniteReal::new(value).expect("finite test scalar")
    }

    #[test]
    fn pmdc_expression_record_is_admitted() {
        let payload = [0_u8; 14];
        let admitted =
            inventory_with_record(EXPRESSION_REFERENCE_TYPE, &payload, DecodePolicy::service())
                .expect("expression is admitted");
        assert_eq!(admitted.expressions.len(), 1);
        assert!(admitted.issues.is_empty());
    }

    fn inventory_with_record(
        type_id: [u8; 16],
        payload: &[u8],
        policy: DecodePolicy,
    ) -> Result<DesignInventory, CodecError> {
        inventory_with_record_in_segment(
            SegmentKind::PmDc,
            type_id,
            payload,
            policy,
            EnvelopeDeclarations::default(),
        )
    }

    fn inventory_with_record_in_segment(
        kind: SegmentKind,
        type_id: [u8; 16],
        payload: &[u8],
        policy: DecodePolicy,
        declarations: EnvelopeDeclarations,
    ) -> Result<DesignInventory, CodecError> {
        let bytes = primary_envelope_fixture_with(declarations);
        let payload = payload.to_vec();
        let arena = DecodeArena::new();
        let (setup_ctx, source) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
                .expect("envelope view");
        let mut container = InventorContainer::open(&setup_ctx, source).expect("framed envelope");
        let segment = &mut container.rse.segments[0];
        segment.kind = kind;
        let SegmentBulkState::Framed(bulk) = &mut segment.bulk else {
            panic!("framed bulk fixture");
        };
        let RecordFrameState::Framed(table) = &mut bulk.records else {
            panic!("framed record fixture");
        };
        table.records[0].type_id = type_id;
        table.records[0].payload = View::over_retained(&payload);
        let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).expect("input view");
        inventory(&ctx, &container.rse)
    }

    #[test]
    fn pmdc_parameter_record_is_admitted() {
        let payload = [0_u8; 58];
        assert_eq!(
            inventory_with_record(PARAMETER_FULL_TYPE, &payload, DecodePolicy::service())
                .expect("parameter is admitted")
                .parameters
                .len(),
            1
        );
    }

    #[test]
    fn amdc_parameter_record_is_admitted() {
        let payload = [0_u8; 58];
        let admitted = inventory_with_record_in_segment(
            SegmentKind::AmDc,
            PARAMETER_FULL_TYPE,
            &payload,
            DecodePolicy::service(),
            EnvelopeDeclarations::default(),
        )
        .expect("assembly parameter is admitted");
        assert_eq!(admitted.parameters.len(), 1);
        assert!(admitted.issues.is_empty());
    }

    #[test]
    fn amdc_segment_reads_at_its_registry_major() {
        let bytes = primary_envelope_fixture_with_design_version(
            &acis_sphere_kernel_stream(21_800),
            &[(PARAMETER_FULL_TYPE, vec![0_u8; 58])],
            15,
        );
        let arena = DecodeArena::new();
        let (setup_ctx, source) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
                .expect("envelope view");
        let mut container = InventorContainer::open(&setup_ctx, source).expect("framed envelope");
        let segment = container
            .rse
            .segments
            .iter_mut()
            .find(|segment| segment.kind == SegmentKind::PmDc)
            .expect("design segment");
        segment.kind = SegmentKind::AmDc;
        let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
            .expect("input view");
        let admitted = inventory(&ctx, &container.rse).expect("inventory");
        assert_eq!(admitted.parameters.len(), 1);
        assert!(admitted.issues.is_empty());
    }

    #[test]
    fn amdc_segment_reads_its_table_nodes_and_no_model_root() {
        let records = ratio_parameter_records();
        let table = &records[5];
        assert_eq!(table.0, scope::PARAMETER_TABLE_TYPE);
        let root = &records[4];
        assert_eq!(root.0, scope::MODEL_ROOT_TYPE);
        let amdc = inventory_with_record_in_segment(
            SegmentKind::AmDc,
            table.0,
            &table.1,
            DecodePolicy::service(),
            EnvelopeDeclarations::default(),
        )
        .expect("assembly segment reads its table node");
        assert_eq!(amdc.assembly.tables.len(), 1);
        assert!(amdc.parameter_tables.is_empty());
        assert!(amdc.model_roots.is_empty());
        assert!(amdc.issues.is_empty());
        let amdc = inventory_with_record_in_segment(
            SegmentKind::AmDc,
            root.0,
            &root.1,
            DecodePolicy::service(),
            EnvelopeDeclarations::default(),
        )
        .expect("assembly segment skips the model-root record");
        assert!(amdc.assembly.tables.is_empty());
        assert!(amdc.assembly.roots.is_empty());
        assert!(amdc.parameter_tables.is_empty());
        assert!(amdc.model_roots.is_empty());
        assert!(amdc.issues.is_empty());
        let pmdc = inventory_with_record_in_segment(
            SegmentKind::PmDc,
            table.0,
            &table.1,
            DecodePolicy::service(),
            EnvelopeDeclarations::default(),
        )
        .expect("part segment reads the record");
        assert!(!pmdc.parameter_tables.is_empty());
        assert!(pmdc.assembly.tables.is_empty());
        assert!(pmdc.issues.is_empty());
    }

    #[test]
    fn pmdc_expression_forms_are_admitted() {
        for (type_id, len) in [
            (EXPRESSION_REFERENCE_TYPE, 14),
            (EXPRESSION_NEGATE_TYPE, 14),
            (EXPRESSION_ADD_TYPE, 18),
            (EXPRESSION_VALUE_TYPE, 24),
        ] {
            let payload = vec![0_u8; len];
            assert_eq!(
                inventory_with_record(type_id, &payload, DecodePolicy::service())
                    .expect("expression is admitted")
                    .expressions
                    .len(),
                1
            );
        }
    }

    #[test]
    fn pmdc_unit_forms_are_admitted() {
        let mut definition = [0_u8; 27];
        definition[6..10].copy_from_slice(&[3, 0, 0, 0x30]);
        definition[14..18].copy_from_slice(&[3, 0, 0, 0x30]);
        for (type_id, payload) in [
            (UNIT_TYPE, definition.as_slice()),
            (DIMENSIONLESS_TYPE, &[0_u8; 22]),
        ] {
            assert_eq!(
                inventory_with_record(type_id, payload, DecodePolicy::service())
                    .expect("unit is admitted")
                    .units
                    .len(),
                1
            );
        }
    }

    #[test]
    fn pmdc_issue_is_recorded() {
        let payload = [];
        let admitted =
            inventory_with_record(EXPRESSION_REFERENCE_TYPE, &payload, DecodePolicy::service())
                .expect("invalid expression becomes an issue");
        assert_eq!(admitted.issues.len(), 1);
    }

    #[test]
    fn pmdc_design_issue_refuses_entity_limit_before_push() {
        let mut policy = DecodePolicy::service();
        policy.limits.max_entities = 0;
        assert!(matches!(
            inventory_with_record(EXPRESSION_REFERENCE_TYPE, &[], policy),
            Err(CodecError::ResourceLimit(limit))
                if limit.dimension == ResourceDimension::Entities
                    && limit.operation == "admit Inventor PmDc design issue"
        ));
        assert_eq!(
            inventory_with_record(EXPRESSION_REFERENCE_TYPE, &[], DecodePolicy::service())
                .expect("build the record inventory")
                .issues
                .len(),
            1
        );
    }

    #[test]
    fn pmdc_named_parameter_is_admitted() {
        let mut payload = [0_u8; 60];
        payload[22..26].copy_from_slice(&1_u32.to_le_bytes());
        payload[26..28].copy_from_slice(&97_u16.to_le_bytes());
        assert_eq!(
            inventory_with_record(PARAMETER_FULL_TYPE, &payload, DecodePolicy::service())
                .expect("named parameter is admitted")
                .parameters
                .len(),
            1
        );
    }

    #[test]
    fn pmdc_unit_reference_arrays_are_admitted() {
        let mut numerator = [0_u8; 35];
        numerator[6..10].copy_from_slice(&[3, 0, 0, 0x30]);
        numerator[10..14].copy_from_slice(&1_u32.to_le_bytes());
        numerator[22..26].copy_from_slice(&[3, 0, 0, 0x30]);
        let mut denominator = [0_u8; 35];
        denominator[6..10].copy_from_slice(&[3, 0, 0, 0x30]);
        denominator[14..18].copy_from_slice(&[3, 0, 0, 0x30]);
        denominator[18..22].copy_from_slice(&1_u32.to_le_bytes());
        for payload in [&numerator, &denominator] {
            assert_eq!(
                inventory_with_record(UNIT_TYPE, payload, DecodePolicy::service())
                    .expect("unit reference list is admitted")
                    .units
                    .len(),
                1
            );
        }
    }

    #[test]
    fn both_degree_types_are_the_degree() {
        for type_id in [DEGREE_TYPE, SECOND_DEGREE_TYPE] {
            assert_eq!(
                base_unit(type_id),
                Some((
                    PmDcUnitDimension::Angle,
                    BaseUnitScale::TypeId("deg", std::f64::consts::PI / 180.0)
                ))
            );
        }
    }

    #[test]
    fn metre_base_units_take_their_unit_from_the_stated_magnitude() {
        assert_eq!(metre_unit(0.001), Some(("mm", 0.1)));
        assert_eq!(metre_unit(0.01), Some(("cm", 1.0)));
        assert_eq!(metre_unit(1.0), Some(("m", 100.0)));
        assert_eq!(metre_unit(0.0254), None);
        assert_eq!(metre_unit(f64::NAN), None);
    }

    #[test]
    fn unitless_units_are_dimensionless_with_the_ul_symbol() {
        assert_eq!(
            base_unit(super::UNITLESS_TYPE),
            Some((
                PmDcUnitDimension::Dimensionless,
                BaseUnitScale::TypeId("ul", 1.0)
            ))
        );
    }

    #[test]
    fn displayed_value_states_the_shortest_decimal_that_converts_back() {
        assert_eq!(
            super::displayed_value(std::f64::consts::FRAC_PI_2, std::f64::consts::PI / 180.0)
                .as_deref(),
            Some("90")
        );
        assert_eq!(
            super::displayed_value(0.000_508, 2.54).as_deref(),
            Some("0.0002")
        );
        assert_eq!(super::displayed_value(0.5, 0.1).as_deref(), Some("5"));
        assert_eq!(super::displayed_value(0.0, 0.1).as_deref(), Some("0"));
        let third = super::displayed_value(1.0 / 3.0, 1.0).expect("text");
        assert_eq!(third.parse::<f64>(), Ok(1.0 / 3.0));
    }

    #[test]
    fn overflowing_unit_quotient_is_not_rendered_as_an_expression() {
        let token = cadmpeg_ir::identity_key!("segment");
        let unit = Located::new(
            PmDcUnitPayload {
                save_version_major: 22,
                header_value: 0,
                header_id: 0,
                kind: PmDcUnitKind::Base {
                    dimension: PmDcUnitDimension::Length,
                    symbol: "mm".into(),
                    scale_to_internal: real(1.0e-308),
                    magnitude: real(1.0),
                    factor: real(1.0),
                },
            },
            crate::record_identity::RecordTypeId::from_bytes([0; 16]),
            token.clone(),
            0,
        );
        let expression = Located::new(
            PmDcExpressionPayload {
                save_version_major: 22,
                header_value: 0,
                header_id: 0,
                unit: reference(1, false),
                kind: PmDcExpressionKind::Value {
                    value: real(1.0e308),
                    value_type: 0,
                    state: 0,
                },
            },
            crate::record_identity::RecordTypeId::from_bytes([0; 16]),
            token.clone(),
            0,
        );
        let expressions = HashMap::from([((token.as_str(), 0), Some(&expression))]);
        let units = HashMap::from([((token.as_str(), 0), Some(&unit))]);
        let parameters = HashMap::new();
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
            .expect("empty fixture view");
        let display = DocumentDisplayUnits::default();
        let mut renderer =
            ExpressionRenderer::new(&ctx, &expressions, &units, &parameters, &display);
        assert_eq!(
            renderer
                .shape(token.as_str(), 1)
                .expect("invalid scalar remains unresolved"),
            ExpressionShape::Open
        );
    }

    #[test]
    fn unit_definition_rejects_detached_reference_metadata() {
        let unit = PmDcUnitKind::Definition {
            numerators: PmDcPairedReferenceList::new(Some([3, 7]), vec![reference(1, false)])
                .expect("valid test fixture"),
            denominators: PmDcPairedReferenceList::new(None, Vec::new())
                .expect("valid test fixture"),
            visible: true,
            derived: reference(0, false),
        };
        let wire = json::to_value(&unit).expect("valid test fixture");
        assert_eq!(wire["numerator_metadata"], cadmpeg_core::json!([3, 7]));
        assert_eq!(
            json::from_value::<PmDcUnitKind>(wire.clone()).expect("valid test fixture"),
            unit
        );
        let mut missing_metadata = wire.clone();
        missing_metadata["numerator_metadata"] = serde_json::Value::Null;
        assert!(json::from_value::<PmDcUnitKind>(missing_metadata).is_err());
        let mut orphan_metadata = wire;
        orphan_metadata["denominator_metadata"] = cadmpeg_core::json!([3, 7]);
        assert!(json::from_value::<PmDcUnitKind>(orphan_metadata).is_err());
    }

    #[test]
    fn parses_generated_parameter_record() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&42u16.to_le_bytes());
        bytes.extend_from_slice(&0x8000_0002u32.to_le_bytes());
        bytes.extend_from_slice(&0x0603_4200u32.to_le_bytes());
        bytes.extend_from_slice(&0x8000_0000u32.to_le_bytes());
        bytes.extend_from_slice(&13u32.to_le_bytes());
        bytes.extend_from_slice(&6u32.to_le_bytes());
        for unit in "length".encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&3u32.to_le_bytes());
        bytes.extend_from_slice(&4u32.to_le_bytes());
        bytes.extend_from_slice(&60.96f64.to_le_bytes());
        bytes.extend_from_slice(&60.96f64.to_le_bytes());
        bytes.extend_from_slice(&0u16.to_le_bytes());
        bytes.extend_from_slice(&(-1i16).to_le_bytes());
        let arena = DecodeArena::new();
        let (ctx, source) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
                .expect("fixture view");
        let parameter = parse_parameter(&ctx, source, 22).expect("generated parameter parses");
        assert_eq!(parameter.name, "length");
        assert_eq!(parameter.model_value.get(), 60.96);
        assert_eq!(parameter.formula, reference(4, false));
    }

    #[test]
    fn class_offset_versions_read_parameters_and_literals_without_absent_fields() {
        let mut parameter = Vec::new();
        parameter.extend_from_slice(&0u32.to_le_bytes());
        parameter.extend_from_slice(&42u16.to_le_bytes());
        parameter.extend_from_slice(&0u32.to_le_bytes());
        parameter.extend_from_slice(&0x0302_0000u32.to_le_bytes());
        parameter.extend_from_slice(&0x8000_0003u32.to_le_bytes());
        parameter.extend_from_slice(&17u32.to_le_bytes());
        parameter.extend_from_slice(&2u32.to_le_bytes());
        for unit in "d0".encode_utf16() {
            parameter.extend_from_slice(&unit.to_le_bytes());
        }
        parameter.extend_from_slice(&5u32.to_le_bytes());
        parameter.extend_from_slice(&6u32.to_le_bytes());
        parameter.extend_from_slice(&2.5f64.to_le_bytes());
        parameter.extend_from_slice(&2.5f64.to_le_bytes());
        parameter.extend_from_slice(&0u16.to_le_bytes());
        parameter.extend_from_slice(&(-1i16).to_le_bytes());
        let arena = DecodeArena::new();
        let (ctx, source) =
            DecodeContext::from_root_bytes(&parameter, &arena, &DecodePolicy::default())
                .expect("parameter view");
        for version in [10, 12, 13] {
            let parsed = parse_parameter(&ctx, source, version).expect("older parameter parses");
            assert_eq!(parsed.name, "d0");
            assert_eq!(parsed.name_value, 0);
            assert_eq!(parsed.unit, reference(5, false));
            assert_eq!(parsed.formula, reference(6, false));
            assert_eq!(parsed.model_value.get(), 2.5);
        }
        assert!(parse_parameter(&ctx, source, 15).is_err());

        let mut literal = Vec::new();
        literal.extend_from_slice(&0u32.to_le_bytes());
        literal.extend_from_slice(&9u16.to_le_bytes());
        literal.extend_from_slice(&3u32.to_le_bytes());
        literal.extend_from_slice(&1.5f64.to_le_bytes());
        literal.extend_from_slice(&0u16.to_le_bytes());
        let (_, source) =
            DecodeContext::from_root_bytes(&literal, &arena, &DecodePolicy::default())
                .expect("literal view");
        for version in [10, 12, 13] {
            let parsed = parse_value_expression(source, version).expect("older literal parses");
            assert!(matches!(
                parsed.kind,
                PmDcExpressionKind::Value { value, state: 0, .. } if value.get() == 1.5
            ));
        }
        assert!(parse_value_expression(source, 15).is_err());
    }

    #[test]
    fn parses_generated_expression_grammar() {
        fn header(unit: u32) -> Vec<u8> {
            let mut bytes = Vec::new();
            bytes.extend_from_slice(&7u32.to_le_bytes());
            bytes.extend_from_slice(&9u16.to_le_bytes());
            bytes.extend_from_slice(&unit.to_le_bytes());
            bytes
        }
        let arena = DecodeArena::new();
        let mut literal = header(3);
        literal.extend_from_slice(&25.4f64.to_le_bytes());
        literal.extend_from_slice(&2u16.to_le_bytes());
        literal.extend_from_slice(&0u32.to_le_bytes());
        let (_, source) =
            DecodeContext::from_root_bytes(&literal, &arena, &DecodePolicy::default())
                .expect("literal view");
        let parsed = parse_value_expression(source, 22).expect("literal expression parses");
        assert!(matches!(
            parsed.kind,
            PmDcExpressionKind::Value {
                value,
                state: 0,
                ..
            } if value.get() == 25.4
        ));

        for operation in [
            PmDcBinaryOperation::Add,
            PmDcBinaryOperation::Subtract,
            PmDcBinaryOperation::Multiply,
            PmDcBinaryOperation::Divide,
            PmDcBinaryOperation::Modulo,
            PmDcBinaryOperation::Power,
        ] {
            let mut bytes = header(3);
            bytes.extend_from_slice(&0x8000_0004u32.to_le_bytes());
            bytes.extend_from_slice(&5u32.to_le_bytes());
            let arena = DecodeArena::new();
            let (_, source) =
                DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
                    .expect("binary view");
            let parsed =
                parse_binary_expression(source, 22, operation).expect("binary expression parses");
            assert!(matches!(
                parsed.kind,
                PmDcExpressionKind::Binary {
                    left,
                    right,
                    ..
                } if left.index() == 4 && left.qualified() && right.index() == 5 && !right.qualified()
            ));
        }

        for operation in [PmDcUnaryOperation::Negate, PmDcUnaryOperation::Parentheses] {
            let mut bytes = header(3);
            bytes.extend_from_slice(&0x8000_0004u32.to_le_bytes());
            let arena = DecodeArena::new();
            let (_, source) =
                DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
                    .expect("unary view");
            let parsed =
                parse_unary_expression(source, 22, operation).expect("unary expression parses");
            assert!(matches!(
                parsed.kind,
                PmDcExpressionKind::Unary {
                    operand,
                    ..
                } if operand.index() == 4 && operand.qualified()
            ));
        }
    }

    #[test]
    fn parses_generated_unit_definition() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&11u16.to_le_bytes());
        bytes.extend_from_slice(&3u16.to_le_bytes());
        bytes.extend_from_slice(&0x3000u16.to_le_bytes());
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&[0u8; 4]);
        bytes.extend_from_slice(&0x8000_0007u32.to_le_bytes());
        bytes.extend_from_slice(&3u16.to_le_bytes());
        bytes.extend_from_slice(&0x3000u16.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.push(1);
        bytes.extend_from_slice(&0u32.to_le_bytes());
        let arena = DecodeArena::new();
        let (_, source) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("unit view");
        let unit = parse_unit_definition(source, 22).expect("unit definition parses");
        assert!(
            matches!(unit.kind, PmDcUnitKind::Definition { ref numerators, visible: true, .. } if numerators.references() == [reference(7, true)])
        );
    }

    #[test]
    fn parameter_dependencies_render_and_resolve() {
        let token = cadmpeg_ir::identity_key!("segment");
        let base = Located::new(
            PmDcUnitPayload {
                save_version_major: 22,
                header_value: 0,
                header_id: 0,
                kind: PmDcUnitKind::Base {
                    dimension: PmDcUnitDimension::Length,
                    symbol: "in".into(),
                    scale_to_internal: real(2.54),
                    magnitude: real(1.0),
                    factor: real(1.0),
                },
            },
            crate::record_identity::RecordTypeId::from_bytes([0; 16]),
            token.clone(),
            0,
        );
        let unit = Located::new(
            PmDcUnitPayload {
                save_version_major: 22,
                header_value: 0,
                header_id: 0,
                kind: PmDcUnitKind::Definition {
                    numerators: PmDcPairedReferenceList::new(
                        Some([0, 0]),
                        vec![reference(1, false)],
                    )
                    .expect("valid test fixture"),
                    denominators: PmDcPairedReferenceList::new(None, Vec::new())
                        .expect("valid test fixture"),
                    visible: true,
                    derived: reference(0, false),
                },
            },
            crate::record_identity::RecordTypeId::from_bytes([0; 16]),
            token.clone(),
            1,
        );
        let literal = Located::new(
            PmDcExpressionPayload {
                save_version_major: 22,
                header_value: 0,
                header_id: 0,
                unit: reference(2, false),
                kind: PmDcExpressionKind::Value {
                    value: real(60.96),
                    value_type: 0,
                    state: 0,
                },
            },
            crate::record_identity::RecordTypeId::from_bytes([0; 16]),
            token.clone(),
            2,
        );
        let first = Located::new(
            PmDcParameterPayload {
                save_version_major: 22,
                header: PmDcContentHeader {
                    header_value: 0,
                    header_id: 0,
                    next: reference(0, false),
                    flags: 0,
                    flags_extension: None,
                    context: reference(DOCUMENT_TABLE_INDEX, true),
                    source_index: 0,
                    stamps: Vec::new(),
                },
                name: "width".into(),
                name_value: 0,
                unit: reference(2, false),
                formula: reference(3, false),
                nominal_value: real(60.96),
                model_value: real(60.96),
                tolerance: 0,
                terminal_value: -1,
            },
            crate::record_identity::RecordTypeId::from_bytes([0; 16]),
            token.clone(),
            3,
        );
        let reference_expression = Located::new(
            PmDcExpressionPayload {
                save_version_major: 22,
                header_value: 0,
                header_id: 0,
                unit: reference(2, false),
                kind: PmDcExpressionKind::ParameterReference {
                    operand: reference(4, true),
                },
            },
            crate::record_identity::RecordTypeId::from_bytes([0; 16]),
            token.clone(),
            4,
        );
        let second = Located::new(
            PmDcParameterPayload {
                save_version_major: 22,
                header: PmDcContentHeader {
                    header_value: 0,
                    header_id: 0,
                    next: reference(0, false),
                    flags: 0,
                    flags_extension: None,
                    context: reference(DOCUMENT_TABLE_INDEX, true),
                    source_index: 1,
                    stamps: Vec::new(),
                },
                name: "height".into(),
                name_value: 0,
                unit: reference(2, false),
                formula: reference(5, false),
                nominal_value: real(60.96),
                model_value: real(60.96),
                tolerance: 0,
                terminal_value: -1,
            },
            crate::record_identity::RecordTypeId::from_bytes([0; 16]),
            token.clone(),
            5,
        );
        let inventory = DesignInventory {
            parameters: vec![first, second],
            text_parameters: Vec::new(),
            expressions: vec![literal, reference_expression],
            units: vec![base, unit],
            parameter_tables: Vec::new(),
            model_roots: Vec::new(),
            brep_segments: Vec::new(),
            issues: Vec::new(),
            opaque_base_units: std::collections::HashMap::default(),
            assembly: crate::design::AssemblyDesignRecords::default(),
            display_units: DocumentDisplayUnits::default(),
        };
        let scopes = document_scopes(&[("width", 3), ("height", 5)]);
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
            .expect("empty fixture view");
        let mut admitted_entities = 0;
        let projection = project_parameters(
            &ctx,
            &inventory,
            &scopes,
            &DocumentDisplayUnits::default(),
            &mut admitted_entities,
        )
        .expect("parameter projection");
        assert_eq!(
            (
                projection.unresolved,
                projection.bounded,
                projection.unresolved_scopes
            ),
            (0, 0, 0)
        );
        let parameters = projection.reads;
        assert_eq!(parameters[0].expression, "24 in");
        assert_eq!(parameters[1].expression, "width");
        assert_eq!(
            parameters[1].dependencies.as_slice(),
            vec![parameters[0].id.clone()]
        );
        assert_eq!(
            parameters[0].value(),
            Some(ParameterValue::Length(
                Length::new(609.6).expect("finite length fixture")
            ))
        );
    }

    fn single_parameter_inventory() -> DesignInventory {
        let token = cadmpeg_ir::identity_key!("segment");
        let base = Located::new(
            PmDcUnitPayload {
                save_version_major: 22,
                header_value: 0,
                header_id: 0,
                kind: PmDcUnitKind::Base {
                    dimension: PmDcUnitDimension::Dimensionless,
                    symbol: String::new(),
                    scale_to_internal: real(1.0),
                    magnitude: real(1.0),
                    factor: real(1.0),
                },
            },
            crate::record_identity::RecordTypeId::from_bytes([0; 16]),
            token.clone(),
            0,
        );
        let unit = Located::new(
            PmDcUnitPayload {
                save_version_major: 22,
                header_value: 0,
                header_id: 0,
                kind: PmDcUnitKind::Definition {
                    numerators: PmDcPairedReferenceList::new(
                        Some([0, 0]),
                        vec![reference(1, false)],
                    )
                    .expect("valid test fixture"),
                    denominators: PmDcPairedReferenceList::new(None, Vec::new())
                        .expect("valid test fixture"),
                    visible: true,
                    derived: reference(0, false),
                },
            },
            crate::record_identity::RecordTypeId::from_bytes([0; 16]),
            token.clone(),
            1,
        );
        let literal = Located::new(
            PmDcExpressionPayload {
                save_version_major: 22,
                header_value: 0,
                header_id: 0,
                unit: reference(2, false),
                kind: PmDcExpressionKind::Value {
                    value: real(1.0),
                    value_type: 0,
                    state: 0,
                },
            },
            crate::record_identity::RecordTypeId::from_bytes([0; 16]),
            token.clone(),
            2,
        );
        let parameter = Located::new(
            PmDcParameterPayload {
                save_version_major: 22,
                header: PmDcContentHeader {
                    header_value: 0,
                    header_id: 0,
                    next: reference(0, false),
                    flags: 0,
                    flags_extension: None,
                    context: reference(DOCUMENT_TABLE_INDEX, true),
                    source_index: 0,
                    stamps: Vec::new(),
                },
                name: "ratio".into(),
                name_value: 0,
                unit: reference(2, false),
                formula: reference(3, false),
                nominal_value: real(1.0),
                model_value: real(1.0),
                tolerance: 0,
                terminal_value: -1,
            },
            crate::record_identity::RecordTypeId::from_bytes([0; 16]),
            token.clone(),
            3,
        );
        DesignInventory {
            parameters: vec![parameter],
            text_parameters: Vec::new(),
            expressions: vec![literal],
            units: vec![base, unit],
            parameter_tables: Vec::new(),
            model_roots: Vec::new(),
            brep_segments: Vec::new(),
            issues: Vec::new(),
            opaque_base_units: std::collections::HashMap::default(),
            assembly: crate::design::AssemblyDesignRecords::default(),
            display_units: DocumentDisplayUnits::default(),
        }
    }

    /// The single-parameter fixture with a length parameter unit and a root
    /// literal whose unit definition names a record that no admitted unit
    /// record covers. `opaque` is the type of that record when it is held among
    /// the unit-layout records of unrecognised type.
    fn opaque_literal_inventory(opaque: Option<[u8; 16]>, numerators: usize) -> DesignInventory {
        let mut inventory = single_parameter_inventory();
        inventory.units[0].edit(|unit| {
            if let PmDcUnitKind::Base { dimension, .. } = &mut unit.kind {
                *dimension = PmDcUnitDimension::Length;
            }
        });
        inventory.parameters[0].edit(|parameter| parameter.model_value = real(2.0));
        let mut definition = inventory.units[1].clone();
        definition.identity.record_ordinal = 4;
        definition.edit(|unit| {
            if let PmDcUnitKind::Definition {
                numerators: list, ..
            } = &mut unit.kind
            {
                *list = PmDcPairedReferenceList::new(
                    Some([0, 0]),
                    (0..numerators).map(|_| reference(6, false)).collect(),
                )
                .expect("valid test fixture");
            }
        });
        inventory.units.push(definition);
        inventory.expressions[0].edit(|expression| expression.unit = reference(5, false));
        if let Some(type_id) = opaque {
            inventory
                .opaque_base_units
                .insert(("segment".to_owned(), 5), type_id);
        }
        inventory
    }

    fn project_inventory(inventory: &DesignInventory) -> super::ParameterProjection {
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
            .expect("empty fixture view");
        let mut admitted_entities = 0;
        project_parameters(
            &ctx,
            inventory,
            &document_scopes(&[("ratio", 3)]),
            &DocumentDisplayUnits::default(),
            &mut admitted_entities,
        )
        .expect("fixture projects")
    }

    #[test]
    fn literal_with_unrecognised_unit_type_keeps_value_without_expression() {
        let projection = project_inventory(&opaque_literal_inventory(
            Some(super::UNDEFINED_BASE_UNIT_TYPE),
            1,
        ));
        assert_eq!(
            (
                projection.unresolved,
                projection.bounded,
                projection.value_only
            ),
            (0, 0, 1)
        );
        let parameters = projection.reads;
        let [parameter] = parameters.as_slice() else {
            panic!("one parameter");
        };
        assert_eq!(parameter.expression, "");
        assert!(parameter.dependencies.as_slice().is_empty());
        assert_eq!(
            parameter.value(),
            Some(ParameterValue::Length(
                Length::new(20.0).expect("finite length fixture")
            ))
        );
    }

    /// A 22-byte base-unit payload with magnitude 1 and factor 1.
    fn unscaled_base_unit_payload() -> Vec<u8> {
        let mut payload = Vec::new();
        payload.extend_from_slice(&0_u32.to_le_bytes());
        payload.extend_from_slice(&0_u16.to_le_bytes());
        payload.extend_from_slice(&1.0_f64.to_le_bytes());
        payload.extend_from_slice(&1.0_f64.to_le_bytes());
        payload
    }

    #[test]
    fn layout_matched_base_unit_records_are_held_with_their_type() {
        let payload = unscaled_base_unit_payload();
        for type_id in [super::UNDEFINED_BASE_UNIT_TYPE, [1; 16]] {
            let admitted = inventory_with_record(type_id, &payload, DecodePolicy::service())
                .expect("layout-matched base unit is held");
            assert_eq!(
                admitted
                    .opaque_base_units
                    .values()
                    .copied()
                    .collect::<Vec<_>>(),
                vec![type_id]
            );
        }
        let mut scaled = payload.clone();
        scaled[6..14].copy_from_slice(&2.0_f64.to_le_bytes());
        let admitted = inventory_with_record([1; 16], &scaled, DecodePolicy::service())
            .expect("unknown record is skipped");
        assert!(admitted.opaque_base_units.is_empty());
    }

    #[test]
    fn literal_with_other_layout_matched_unit_type_reports_layout_assumed() {
        let other = [1; 16];
        let projection = project_inventory(&opaque_literal_inventory(Some(other), 1));
        assert_eq!(
            (
                projection.unresolved,
                projection.bounded,
                projection.value_only
            ),
            (0, 0, 0)
        );
        assert_eq!(projection.layout_assumed.get(&other), Some(&1));
        let parameters = projection.reads;
        let [parameter] = parameters.as_slice() else {
            panic!("one parameter");
        };
        assert_eq!(parameter.expression, "");
        assert_eq!(
            parameter.value(),
            Some(ParameterValue::Length(
                Length::new(20.0).expect("finite length fixture")
            ))
        );
        let note = super::layout_assumed_loss(&projection.layout_assumed).expect("loss");
        assert_eq!(
            note.code,
            InventorLossCode::ParameterUnitLayoutAssumed.kind()
        );
        assert!(note.message.contains(&crate::pmdc::type_id_string(other)));
        assert!(note.message.contains("record layout only"));
    }

    #[test]
    fn literal_unit_naming_an_unclassified_record_stays_unresolved() {
        let projection = project_inventory(&opaque_literal_inventory(None, 1));
        assert!(projection.reads.is_empty());
        assert_eq!((projection.unresolved, projection.value_only), (1, 0));
    }

    #[test]
    fn literal_unit_with_two_numerators_stays_unresolved() {
        let projection = project_inventory(&opaque_literal_inventory(
            Some(super::UNDEFINED_BASE_UNIT_TYPE),
            2,
        ));
        assert!(projection.reads.is_empty());
        assert_eq!((projection.unresolved, projection.value_only), (1, 0));
    }

    #[test]
    fn literal_with_recognised_unit_still_renders_its_text() {
        let projection = project_inventory(&single_parameter_inventory());
        assert_eq!(projection.value_only, 0);
        assert_eq!(projection.reads[0].expression, "1");
    }

    /// The one-based reference of the fixture document parameter table.
    const DOCUMENT_TABLE_INDEX: u32 = 9;

    /// Document scopes whose table names the fixture parameters by their
    /// record ordinals.
    fn document_scopes(parameters: &[(&str, u32)]) -> super::ParameterScopes {
        let named = parameters
            .iter()
            .map(|(name, ordinal)| super::scope::PmDcNamedReference {
                name: (*name).into(),
                reference: reference(ordinal + 1, true),
            })
            .collect::<Vec<_>>();
        super::ParameterScopes::document_table("segment", DOCUMENT_TABLE_INDEX - 1, &named)
    }

    fn project_single_parameter(policy: DecodePolicy) -> Result<Vec<ReadParameter>, CodecError> {
        let inventory = single_parameter_inventory();
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&[], &arena, &policy).expect("empty fixture view");
        let mut admitted_entities = 0;
        project_parameters(
            &ctx,
            &inventory,
            &document_scopes(&[("ratio", 3)]),
            &DocumentDisplayUnits::default(),
            &mut admitted_entities,
        )
        .map(|projection| projection.reads)
    }

    #[test]
    fn parameter_projection_refuses_entity_limit_before_output_creation() {
        let mut policy = DecodePolicy::service();
        policy.limits.max_entities = 0;
        assert!(matches!(
            project_single_parameter(policy),
            Err(CodecError::ResourceLimit(limit))
                if limit.dimension == ResourceDimension::Entities
                    && limit.operation == "project Inventor parameter"
                    && limit.used == 0
        ));
    }

    #[test]
    fn duplicated_parameter_keys_are_unresolved_and_not_projected() {
        let mut inventory = single_parameter_inventory();
        inventory.parameters.push(inventory.parameters[0].clone());

        let projection =
            project(&DecodePolicy::service(), &inventory).expect("parameter projection");

        assert!(projection.reads.is_empty());
        assert_eq!((projection.unresolved, projection.bounded), (2, 0));
    }

    #[test]
    fn parameter_projection_identity_strings() {
        let admitted = project_single_parameter(DecodePolicy::service())
            .expect("parameter is admitted under service limits");
        assert_eq!(admitted.len(), 1);
        let parameter = &admitted[0];
        assert_eq!(parameter.id.as_str(), "inventor:design:parameter#segment-3");
        assert_eq!(parameter.native_ref, "inventor:pmdc:parameter#segment-3");
    }

    #[test]
    fn rejects_parameter_cycles_and_their_dependents() {
        let make = |name: &str, dependencies: Vec<ParameterId>| ReadParameter {
            id: ParameterId::mint(format!("synthetic:test:id#{name}")).expect("identity grammar"),
            owner: None,
            source_ordinal: 0,
            closure_ordinal: 0,
            name: name.into(),
            expression: name.into(),
            dependencies,
            dimension: PmDcUnitDimension::Dimensionless,
            number: Some(real(1.0)),
            symbol: None,
            native_ref: String::new(),
        };
        let parameters = vec![
            make(
                "a",
                vec![ParameterId::mint("synthetic:test:id#b").expect("identity grammar")],
            ),
            make(
                "b",
                vec![ParameterId::mint("synthetic:test:id#a").expect("identity grammar")],
            ),
            make(
                "c",
                vec![ParameterId::mint("synthetic:test:id#a").expect("identity grammar")],
            ),
            make("d", Vec::new()),
        ];
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
            .expect("empty fixture view");
        let (closed, rejected) = close_parameter_graph(&ctx, parameters).expect("closure");
        assert_eq!(rejected, 3);
        assert_eq!(
            closed
                .into_iter()
                .map(|parameter| cadmpeg_ir::ids::Identity::from(parameter.id)
                    .as_str()
                    .to_owned())
                .collect::<Vec<_>>(),
            ["synthetic:test:id#d"]
        );
    }

    #[test]
    fn closed_parameters_take_dependency_ordered_positions_in_their_scope() {
        let id = |name: &str| {
            ParameterId::mint(format!("synthetic:test:id#{name}")).expect("identity grammar")
        };
        let owner = cadmpeg_ir::design::ids::FeatureId::mint("synthetic:test:feature#flat")
            .expect("identity grammar");
        let make =
            |name: &str, ordinal: u32, dependency: Option<&str>, owned: bool| ReadParameter {
                id: id(name),
                owner: owned.then(|| owner.clone()),
                source_ordinal: ordinal,
                closure_ordinal: 0,
                name: name.into(),
                expression: name.into(),
                dependencies: dependency.into_iter().map(id).collect(),
                dimension: PmDcUnitDimension::Dimensionless,
                number: None,
                symbol: None,
                native_ref: String::new(),
            };
        let parameters = vec![
            make("c", 0, Some("b"), false),
            make("b", 1, Some("a"), false),
            make("a", 2, None, false),
            make("d", 3, None, false),
            make("flat", 9, Some("a"), true),
        ];
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
            .expect("empty fixture view");
        let (closed, rejected) = close_parameter_graph(&ctx, parameters).expect("closure");
        assert_eq!(rejected, 0);
        assert_eq!(
            closed
                .iter()
                .map(|parameter| (parameter.name.as_str(), parameter.closure_ordinal))
                .collect::<Vec<_>>(),
            [("c", 2), ("b", 1), ("a", 0), ("d", 3), ("flat", 0)]
        );
    }

    fn render_graph(
        policy: &DecodePolicy,
        kinds: Vec<PmDcExpressionKind>,
        root: u32,
    ) -> Result<Option<(String, Vec<ParameterId>)>, CodecError> {
        let token = cadmpeg_ir::identity_key!("segment");
        let parameter = Located::new(
            PmDcParameterPayload {
                save_version_major: 22,
                header: PmDcContentHeader {
                    header_value: 0,
                    header_id: 0,
                    next: reference(0, false),
                    flags: 0,
                    flags_extension: None,
                    context: reference(0, false),
                    source_index: 0,
                    stamps: Vec::new(),
                },
                name: "x".into(),
                name_value: 0,
                unit: reference(0, false),
                formula: reference(0, false),
                nominal_value: real(0.0),
                model_value: real(0.0),
                tolerance: 0,
                terminal_value: 0,
            },
            crate::record_identity::RecordTypeId::from_bytes([0; 16]),
            token.clone(),
            0,
        );
        let nodes = kinds
            .into_iter()
            .enumerate()
            .map(|(ordinal, kind)| {
                Located::new(
                    PmDcExpressionPayload {
                        save_version_major: 22,
                        header_value: 0,
                        header_id: 0,
                        unit: reference(0, false),
                        kind,
                    },
                    crate::record_identity::RecordTypeId::from_bytes([0; 16]),
                    token.clone(),
                    u32::try_from(ordinal).expect("small fixture"),
                )
            })
            .collect::<Vec<_>>();
        let expressions = nodes
            .iter()
            .map(|node| ((token.as_str(), node.identity.record_ordinal), Some(node)))
            .collect::<HashMap<_, _>>();
        let parameters = HashMap::from([((token.as_str(), 0), Some(&parameter))]);
        let units = HashMap::new();
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, policy)?;
        let display = DocumentDisplayUnits::default();
        let mut renderer =
            ExpressionRenderer::new(&ctx, &expressions, &units, &parameters, &display);
        match renderer.shape(token.as_str(), root)? {
            ExpressionShape::Text(length) => renderer.emit(token.as_str(), root, length).map(Some),
            ExpressionShape::Open | ExpressionShape::Bounded => Ok(None),
        }
    }

    fn reference_leaf() -> PmDcExpressionKind {
        PmDcExpressionKind::ParameterReference {
            operand: reference(1, false),
        }
    }

    fn shared_add(previous: u32) -> PmDcExpressionKind {
        PmDcExpressionKind::Binary {
            operation: PmDcBinaryOperation::Add,
            left: reference(previous, false),
            right: reference(previous, false),
        }
    }

    #[test]
    fn shared_expression_dag_renders_once_per_node_with_original_text_and_dependencies() {
        let result = render_graph(
            &DecodePolicy::service(),
            vec![reference_leaf(), shared_add(1)],
            2,
        )
        .expect("admitted graph")
        .expect("closed graph");
        assert_eq!(result.0, "(x) + (x)");
        assert_eq!(result.1.len(), 1);
    }

    #[test]
    fn a_parenthesized_group_renders_its_operand_in_parentheses() {
        let kinds = vec![
            reference_leaf(),
            shared_add(1),
            PmDcExpressionKind::Unary {
                operation: PmDcUnaryOperation::Parentheses,
                operand: reference(2, false),
            },
            PmDcExpressionKind::Unary {
                operation: PmDcUnaryOperation::Negate,
                operand: reference(3, false),
            },
        ];
        let result = render_graph(&DecodePolicy::service(), kinds, 4)
            .expect("admitted graph")
            .expect("closed graph");
        assert_eq!(result.0, "-(((x) + (x)))");
    }

    fn function_call(function: u32, argument: u32) -> PmDcExpressionKind {
        PmDcExpressionKind::Function {
            function,
            arguments: crate::pmdc::PmDcReferenceList::new(
                2,
                Some(crate::pmdc::PmDcListMetadata::U32([1, 0])),
                vec![reference(argument, false)],
            )
            .expect("one-argument list"),
        }
    }

    #[test]
    fn a_known_function_call_renders_with_its_name() {
        for (function, name) in [(1, "cos"), (2, "sin"), (3, "tan")] {
            let result = render_graph(
                &DecodePolicy::service(),
                vec![reference_leaf(), function_call(function, 1)],
                2,
            )
            .expect("admitted graph")
            .expect("closed graph");
            assert_eq!(result.0, format!("{name}(x)"));
        }
        // An unknown function leaves the formula native.
        assert!(render_graph(
            &DecodePolicy::service(),
            vec![reference_leaf(), function_call(9, 1)],
            2,
        )
        .expect("admitted graph")
        .is_none());
    }

    #[test]
    fn parses_generated_function_expression() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&0x0597u16.to_le_bytes());
        bytes.extend_from_slice(&0x376u32.to_le_bytes());
        bytes.extend_from_slice(&2u16.to_le_bytes());
        bytes.extend_from_slice(&0x3000u16.to_le_bytes());
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&0x377u32.to_le_bytes());
        bytes.extend_from_slice(&1u32.to_le_bytes());
        assert_eq!(bytes.len(), 34);
        let arena = DecodeArena::new();
        let (_, source) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("function view");
        let parsed = parse_function_expression(source, 19).expect("function expression parses");
        assert!(matches!(
            parsed.kind,
            PmDcExpressionKind::Function { function: 1, ref arguments }
                if arguments.references().len() == 1 && arguments.references()[0].index() == 0x377
        ));
    }

    #[test]
    fn expression_cycle_is_malformed_at_the_expression_aggregate() {
        let kinds = vec![
            PmDcExpressionKind::Unary {
                operation: PmDcUnaryOperation::Negate,
                operand: reference(2, false),
            },
            PmDcExpressionKind::Unary {
                operation: PmDcUnaryOperation::Negate,
                operand: reference(1, false),
            },
        ];
        assert!(matches!(
            render_graph(&DecodePolicy::service(), kinds, 1),
            Err(CodecError::Malformed(message)) if message.contains("expression graph contains a cycle")
        ));
    }

    #[test]
    fn expression_chain_refuses_recursion_depth_before_render() {
        let kinds = vec![
            reference_leaf(),
            PmDcExpressionKind::Unary {
                operation: PmDcUnaryOperation::Negate,
                operand: reference(1, false),
            },
            PmDcExpressionKind::Unary {
                operation: PmDcUnaryOperation::Negate,
                operand: reference(2, false),
            },
        ];
        let mut policy = DecodePolicy::service();
        policy.limits.max_recursion_depth = 2;
        assert!(matches!(
            render_graph(&policy, kinds, 3),
            Err(CodecError::ResourceLimit(limit))
                if limit.dimension == ResourceDimension::RecursionDepth
                    && limit.operation == "walk Inventor expression graph"
        ));
    }

    #[test]
    fn cached_expression_subtree_refuses_deeper_reuse() {
        let kinds = vec![
            reference_leaf(),
            PmDcExpressionKind::Unary {
                operation: PmDcUnaryOperation::Negate,
                operand: reference(1, false),
            },
            PmDcExpressionKind::Unary {
                operation: PmDcUnaryOperation::Negate,
                operand: reference(2, false),
            },
            PmDcExpressionKind::Binary {
                operation: PmDcBinaryOperation::Add,
                left: reference(2, false),
                right: reference(3, false),
            },
        ];
        let mut policy = DecodePolicy::service();
        policy.limits.max_recursion_depth = 3;
        assert!(matches!(
            render_graph(&policy, kinds, 4),
            Err(CodecError::ResourceLimit(limit))
                if limit.dimension == ResourceDimension::RecursionDepth
                    && limit.operation == "walk cached Inventor expression depth"
        ));
    }

    #[test]
    fn expression_dependency_id_is_collected() {
        let admitted = render_graph(&DecodePolicy::service(), vec![reference_leaf()], 1)
            .expect("graph is admitted")
            .expect("graph is closed");
        assert_eq!(admitted.0, "x");
        assert_eq!(admitted.1.len(), 1);
    }

    fn value_one() -> PmDcExpressionKind {
        PmDcExpressionKind::Value {
            value: real(1.0),
            value_type: 0,
            state: 0,
        }
    }

    /// The reference to the `index`th expression of a [`formula_inventory`].
    fn formula_node(index: u32) -> PmDcReference {
        reference(3 + index, false)
    }

    /// The value each expression of `kinds` works out to in internal units,
    /// evaluated like the decoder's evaluator; `None` where a node does not
    /// resolve. Expression `n` sits at record ordinal `n + 2`.
    fn expression_values(kinds: &[PmDcExpressionKind]) -> Vec<Option<f64>> {
        fn resolve(
            kinds: &[PmDcExpressionKind],
            reference: u32,
            values: &mut [Option<f64>],
            done: &mut [bool],
        ) -> Option<f64> {
            let index = usize::try_from(reference.checked_sub(3)?).ok()?;
            if done[index] {
                return values[index];
            }
            done[index] = true;
            let value = match &kinds[index] {
                PmDcExpressionKind::Value { value, .. } => Some(value.get()),
                PmDcExpressionKind::ParameterReference { .. } => None,
                PmDcExpressionKind::Unary { operation, operand } => {
                    resolve(kinds, operand.index(), values, done).map(|value| match operation {
                        PmDcUnaryOperation::Negate => -value,
                        PmDcUnaryOperation::Parentheses => value,
                    })
                }
                PmDcExpressionKind::Binary {
                    operation,
                    left,
                    right,
                } => match (
                    resolve(kinds, left.index(), values, done),
                    resolve(kinds, right.index(), values, done),
                ) {
                    (Some(left), Some(right)) => Some(match operation {
                        PmDcBinaryOperation::Add => left + right,
                        PmDcBinaryOperation::Subtract => left - right,
                        PmDcBinaryOperation::Multiply => left * right,
                        PmDcBinaryOperation::Divide => left / right,
                        PmDcBinaryOperation::Modulo => left % right,
                        PmDcBinaryOperation::Power => left.powf(right),
                    }),
                    _ => None,
                },
                PmDcExpressionKind::Function {
                    function,
                    arguments,
                } => {
                    let [argument] = arguments.references() else {
                        return None;
                    };
                    match (*function, resolve(kinds, argument.index(), values, done)) {
                        (1, Some(value)) => Some(value.cos()),
                        (2, Some(value)) => Some(value.sin()),
                        (3, Some(value)) => Some(value.tan()),
                        _ => None,
                    }
                }
            };
            values[index] = value;
            value
        }
        let mut values = vec![None; kinds.len()];
        let mut done = vec![false; kinds.len()];
        for index in 0..kinds.len() {
            resolve(
                kinds,
                u32::try_from(index + 3).expect("small fixture"),
                &mut values,
                &mut done,
            );
        }
        values
    }

    /// One segment with a symbol-free dimensionless unit, `kinds` as its
    /// expressions, and one parameter per formula reference. Each parameter's
    /// stored value is the value its formula works out to, so the formula is
    /// kept.
    fn formula_inventory(
        kinds: Vec<PmDcExpressionKind>,
        formulas: &[PmDcReference],
    ) -> DesignInventory {
        let values = expression_values(&kinds);
        let token = cadmpeg_ir::identity_key!("segment");
        let type_id = || crate::record_identity::RecordTypeId::from_bytes([0; 16]);
        let base = Located::new(
            PmDcUnitPayload {
                save_version_major: 22,
                header_value: 0,
                header_id: 0,
                kind: PmDcUnitKind::Base {
                    dimension: PmDcUnitDimension::Dimensionless,
                    symbol: String::new(),
                    scale_to_internal: real(1.0),
                    magnitude: real(1.0),
                    factor: real(1.0),
                },
            },
            type_id(),
            token.clone(),
            0,
        );
        let unit = Located::new(
            PmDcUnitPayload {
                save_version_major: 22,
                header_value: 0,
                header_id: 0,
                kind: PmDcUnitKind::Definition {
                    numerators: PmDcPairedReferenceList::new(
                        Some([0, 0]),
                        vec![reference(1, false)],
                    )
                    .expect("valid test fixture"),
                    denominators: PmDcPairedReferenceList::new(None, Vec::new())
                        .expect("valid test fixture"),
                    visible: true,
                    derived: reference(0, false),
                },
            },
            type_id(),
            token.clone(),
            1,
        );
        let first_parameter = 2 + u32::try_from(kinds.len()).expect("small fixture");
        let expressions = kinds
            .into_iter()
            .zip(2..)
            .map(|(kind, ordinal)| {
                Located::new(
                    PmDcExpressionPayload {
                        save_version_major: 22,
                        header_value: 0,
                        header_id: 0,
                        unit: reference(2, false),
                        kind,
                    },
                    type_id(),
                    token.clone(),
                    ordinal,
                )
            })
            .collect();
        let parameters = formulas
            .iter()
            .zip(0..)
            .map(|(formula, index)| {
                let stored = formula
                    .index()
                    .checked_sub(3)
                    .and_then(|node| usize::try_from(node).ok())
                    .and_then(|node| values.get(node))
                    .copied()
                    .flatten()
                    .filter(|value| value.is_finite())
                    .unwrap_or(1.0);
                Located::new(
                    PmDcParameterPayload {
                        save_version_major: 22,
                        header: PmDcContentHeader {
                            header_value: 0,
                            header_id: 0,
                            next: reference(0, false),
                            flags: 0,
                            flags_extension: None,
                            context: reference(DOCUMENT_TABLE_INDEX, true),
                            source_index: index,
                            stamps: Vec::new(),
                        },
                        name: format!("p{index}"),
                        name_value: 0,
                        unit: reference(2, false),
                        formula: *formula,
                        nominal_value: real(stored),
                        model_value: real(stored),
                        tolerance: 0,
                        terminal_value: -1,
                    },
                    type_id(),
                    token.clone(),
                    first_parameter + index,
                )
            })
            .collect();
        DesignInventory {
            parameters,
            text_parameters: Vec::new(),
            expressions,
            units: vec![base, unit],
            parameter_tables: Vec::new(),
            model_roots: Vec::new(),
            brep_segments: Vec::new(),
            issues: Vec::new(),
            opaque_base_units: std::collections::HashMap::default(),
            assembly: crate::design::AssemblyDesignRecords::default(),
            display_units: DocumentDisplayUnits::default(),
        }
    }

    /// A literal `1` and `levels` additions of the previous node to itself.
    /// Level `n` renders to `8 * 2^n - 7` bytes.
    fn doubling_chain(levels: u32) -> Vec<PmDcExpressionKind> {
        std::iter::once(value_one())
            .chain((0..levels).map(|level| PmDcExpressionKind::Binary {
                operation: PmDcBinaryOperation::Add,
                left: formula_node(level),
                right: formula_node(level),
            }))
            .collect()
    }

    fn project(
        policy: &DecodePolicy,
        inventory: &DesignInventory,
    ) -> Result<super::ParameterProjection, CodecError> {
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, policy)?;
        let named = inventory
            .parameters
            .iter()
            .map(|parameter| (parameter.name.as_str(), parameter.identity.record_ordinal))
            .collect::<Vec<_>>();
        project_parameters(
            &ctx,
            inventory,
            &document_scopes(&named),
            &DocumentDisplayUnits::default(),
            &mut 0,
        )
    }

    #[test]
    fn expression_past_the_text_cap_is_skipped_and_reported() {
        let inventory =
            formula_inventory(doubling_chain(14), &[formula_node(13), formula_node(14)]);

        let projection =
            project(&DecodePolicy::service(), &inventory).expect("one parameter is projected");

        assert_eq!((projection.unresolved, projection.bounded), (0, 1));
        assert_eq!(projection.reads.len(), 1);
        assert_eq!(projection.reads[0].name, "p0");
        let widest = (0..13).fold("1".to_owned(), |text, _| format!("({text}) + ({text})"));
        assert_eq!(projection.reads[0].expression, widest);
        assert!(widest.len() <= MAX_EXPRESSION_TEXT_BYTES);
        assert!(2 * widest.len() + "() + ()".len() > MAX_EXPRESSION_TEXT_BYTES);
        assert!(bounded_expression_loss(0).is_none());
        let loss =
            bounded_expression_loss(projection.bounded).expect("a bounded record is reported");
        assert_eq!(
            loss.code,
            InventorLossCode::ParameterExpressionBounded.kind()
        );
        assert!(loss
            .message
            .starts_with("Retained 1 Inventor parameter record(s)"));
        assert!(loss.message.contains("65536-byte expression text cap"));
    }

    #[test]
    fn parameters_sharing_a_formula_measure_it_once_and_render_the_same_text() {
        const LEAVES: u32 = 1 << 11;
        const OPEN_SHARERS: usize = 1 << 12;
        const CLOSED_SHARERS: usize = 8;
        let mut kinds = doubling_chain(12);
        let closed_root = formula_node(12);
        let first_leaf = u32::try_from(kinds.len()).expect("small fixture");
        kinds.extend((1..LEAVES).map(|_| value_one()));
        kinds.push(PmDcExpressionKind::ParameterReference {
            operand: reference(0, false),
        });
        let mut level = (first_leaf..first_leaf + LEAVES).collect::<Vec<_>>();
        while level.len() > 1 {
            level = level
                .chunks(2)
                .map(|pair| {
                    kinds.push(PmDcExpressionKind::Binary {
                        operation: PmDcBinaryOperation::Add,
                        left: formula_node(pair[0]),
                        right: formula_node(pair[1]),
                    });
                    u32::try_from(kinds.len() - 1).expect("small fixture")
                })
                .collect();
        }
        let open_root = formula_node(level[0]);
        let formulas = std::iter::repeat_n(open_root, OPEN_SHARERS)
            .chain(std::iter::repeat_n(closed_root, CLOSED_SHARERS))
            .collect::<Vec<_>>();
        let inventory = formula_inventory(kinds, &formulas);

        let projection =
            project(&DecodePolicy::service(), &inventory).expect("shared formulas are projected");

        assert_eq!(
            (projection.unresolved, projection.bounded),
            (OPEN_SHARERS, 0)
        );
        assert_eq!(projection.reads.len(), CLOSED_SHARERS);
        let expected = (0..12).fold("1".to_owned(), |text, _| format!("({text}) + ({text})"));
        assert_eq!(expected.len(), (8 << 12) - 7);
        assert!(projection.reads.iter().all(|parameter| {
            parameter.expression == expected && parameter.dependencies.as_slice().is_empty()
        }));
    }

    #[test]
    fn expression_text_is_charged_as_retained_bytes() {
        let inventory = formula_inventory(doubling_chain(13), &[formula_node(13)]);
        let mut policy = DecodePolicy::service();
        policy.limits.max_retained_bytes = 1 << 12;

        assert!(matches!(
            project(&policy, &inventory),
            Err(CodecError::ResourceLimit(limit))
                if limit.dimension == ResourceDimension::RetainedBytes
                    && limit.operation == "retain Inventor parameter expression text"
        ));
    }

    /// One parameter whose formula is `formula` over `kinds`, with the stored
    /// value `stored` whatever the formula works out to.
    fn stored_formula_inventory(
        kinds: Vec<PmDcExpressionKind>,
        formula: PmDcReference,
        stored: f64,
    ) -> DesignInventory {
        let mut inventory = formula_inventory(kinds, &[formula]);
        inventory.parameters[0].edit(|parameter| {
            parameter.nominal_value = real(stored);
            parameter.model_value = real(stored);
        });
        inventory
    }

    fn leaf(value: f64) -> PmDcExpressionKind {
        PmDcExpressionKind::Value {
            value: real(value),
            value_type: 0,
            state: 0,
        }
    }

    #[test]
    fn each_binary_operator_reproduces_its_value() {
        for (operation, expected) in [
            (PmDcBinaryOperation::Add, 9.0),
            (PmDcBinaryOperation::Subtract, 3.0),
            (PmDcBinaryOperation::Multiply, 18.0),
            (PmDcBinaryOperation::Divide, 2.0),
            (PmDcBinaryOperation::Modulo, 0.0),
            (PmDcBinaryOperation::Power, 216.0),
        ] {
            let kinds = vec![
                leaf(6.0),
                leaf(3.0),
                PmDcExpressionKind::Binary {
                    operation,
                    left: formula_node(0),
                    right: formula_node(1),
                },
            ];
            let inventory = stored_formula_inventory(kinds, formula_node(2), expected);
            let projection = project(&DecodePolicy::service(), &inventory).expect("projection");
            assert_eq!(projection.formula_mismatches, 0, "{operation:?}");
            assert_eq!(projection.reads.len(), 1, "{operation:?}");
        }
    }

    #[test]
    fn each_unary_operator_and_function_reproduces_its_value() {
        for (operation, expected) in [
            (PmDcUnaryOperation::Negate, -6.0),
            (PmDcUnaryOperation::Parentheses, 6.0),
        ] {
            let kinds = vec![
                leaf(6.0),
                PmDcExpressionKind::Unary {
                    operation,
                    operand: formula_node(0),
                },
            ];
            let inventory = stored_formula_inventory(kinds, formula_node(1), expected);
            let projection = project(&DecodePolicy::service(), &inventory).expect("projection");
            assert_eq!(projection.formula_mismatches, 0, "{operation:?}");
            assert_eq!(projection.reads.len(), 1, "{operation:?}");
        }
        let angle = std::f64::consts::PI / 3.0;
        for (function, expected) in [
            (1_u32, angle.cos()),
            (2_u32, angle.sin()),
            (3_u32, angle.tan()),
        ] {
            let kinds = vec![
                leaf(angle),
                PmDcExpressionKind::Function {
                    function,
                    arguments: crate::test_support::sheet_metal::list(&[3]),
                },
            ];
            let inventory = stored_formula_inventory(kinds, formula_node(1), expected);
            let projection = project(&DecodePolicy::service(), &inventory).expect("projection");
            assert_eq!(projection.formula_mismatches, 0, "function {function}");
            assert_eq!(projection.reads.len(), 1, "function {function}");
        }
    }

    #[test]
    fn a_parameter_reference_reproduces_its_target_value() {
        let mut inventory = formula_inventory(
            vec![
                leaf(6.0),
                PmDcExpressionKind::ParameterReference {
                    operand: reference(5, true),
                },
            ],
            &[formula_node(0), formula_node(1)],
        );
        // The second parameter's formula names the first parameter, whose
        // record ordinal is 4 (one-based reference 5).
        inventory.parameters[1].edit(|parameter| {
            parameter.nominal_value = real(6.0);
            parameter.model_value = real(6.0);
        });
        let projection = project(&DecodePolicy::service(), &inventory).expect("projection");
        assert_eq!(projection.formula_mismatches, 0);
        assert_eq!(projection.reads.len(), 2);
        assert_eq!(projection.reads[1].expression, "p0");
        assert_eq!(
            projection.reads[1].dependencies.as_slice(),
            vec![projection.reads[0].id.clone()]
        );
    }

    #[test]
    fn a_formula_that_fails_to_reproduce_becomes_the_stored_literal() {
        let kinds = vec![
            leaf(6.0),
            leaf(3.0),
            PmDcExpressionKind::Binary {
                operation: PmDcBinaryOperation::Add,
                left: formula_node(0),
                right: formula_node(1),
            },
        ];
        let inventory = stored_formula_inventory(kinds, formula_node(2), 4.0);
        let projection = project(&DecodePolicy::service(), &inventory).expect("projection");
        assert_eq!(projection.formula_mismatches, 1);
        assert_eq!(projection.reads.len(), 1);
        assert_eq!(projection.reads[0].expression, "4");
        assert!(projection.reads[0].dependencies.is_empty());
        assert_eq!(projection.reads[0].number, Some(real(4.0)));
    }

    #[test]
    fn a_non_finite_evaluation_becomes_the_stored_literal() {
        let kinds = vec![
            leaf(1.0),
            leaf(0.0),
            PmDcExpressionKind::Binary {
                operation: PmDcBinaryOperation::Divide,
                left: formula_node(0),
                right: formula_node(1),
            },
        ];
        let inventory = stored_formula_inventory(kinds, formula_node(2), 2.0);
        let projection = project(&DecodePolicy::service(), &inventory).expect("projection");
        assert_eq!(projection.formula_mismatches, 1);
        assert_eq!(projection.reads[0].expression, "2");
    }

    #[test]
    fn a_stored_value_at_zero_admits_an_evaluated_zero() {
        let kinds = vec![
            leaf(6.0),
            leaf(6.0),
            PmDcExpressionKind::Binary {
                operation: PmDcBinaryOperation::Subtract,
                left: formula_node(0),
                right: formula_node(1),
            },
        ];
        let inventory = stored_formula_inventory(kinds, formula_node(2), 0.0);
        let projection = project(&DecodePolicy::service(), &inventory).expect("projection");
        assert_eq!(projection.formula_mismatches, 0);
        assert_eq!(projection.reads[0].expression, "(6) - (6)");
    }

    #[test]
    fn parses_generated_text_parameter_record() {
        use crate::test_support::test_fixtures::{push_u16, push_u32, push_utf16};
        let mut payload = Vec::new();
        push_u32(&mut payload, 0);
        push_u16(&mut payload, 0);
        push_u32(&mut payload, 0);
        push_u32(&mut payload, 0);
        push_u32(&mut payload, 0);
        push_u32(&mut payload, 0);
        push_utf16(&mut payload, "job_number");
        push_u32(&mut payload, 1);
        push_utf16(&mut payload, "A-102");
        let arena = DecodeArena::new();
        let (ctx, source) =
            DecodeContext::from_root_bytes(&payload, &arena, &DecodePolicy::service())
                .expect("text parameter view");
        let parsed = parse_text_parameter(&ctx, source, 22).expect("text parameter parses");
        assert_eq!(parsed.name, "job_number");
        assert_eq!(parsed.flag, 1);
        assert_eq!(parsed.text, "A-102");
    }

    #[test]
    fn a_text_parameter_projects_under_its_table_owner() {
        let mut inventory = single_parameter_inventory();
        inventory.text_parameters.push(Located::new(
            PmDcTextParameterPayload {
                save_version_major: 22,
                header: PmDcContentHeader {
                    header_value: 0,
                    header_id: 0,
                    next: reference(0, false),
                    flags: 0,
                    flags_extension: None,
                    context: reference(DOCUMENT_TABLE_INDEX, true),
                    source_index: 1,
                    stamps: Vec::new(),
                },
                name: "job_number".into(),
                flag: 0,
                text: "A-102".into(),
            },
            crate::record_identity::RecordTypeId::from_bytes(TEXT_PARAMETER_TYPE),
            cadmpeg_ir::identity_key!("segment"),
            6,
        ));
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
            .expect("empty fixture view");
        let scopes = document_scopes(&[("ratio", 3), ("job_number", 6)]);
        let projection =
            project_text_parameters(&ctx, &inventory, &scopes, &mut 0).expect("projection");
        assert_eq!(projection.unresolved_scopes, 0);
        assert_eq!(projection.reads.len(), 1);
        assert_eq!(projection.reads[0].name, "job_number");
        assert_eq!(projection.reads[0].text, "A-102");
        assert_eq!(
            projection.reads[0].id.as_str(),
            "inventor:design:parameter#segment-6"
        );
        let missing = document_scopes(&[("ratio", 3)]);
        let projection =
            project_text_parameters(&ctx, &inventory, &missing, &mut 0).expect("projection");
        assert_eq!(projection.unresolved_scopes, 1);
        assert!(projection.reads.is_empty());
    }

    mod display_units;
    mod serialization;
}
