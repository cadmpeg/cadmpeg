// SPDX-License-Identifier: Apache-2.0
//! Typed `PmDc` parameters, expression nodes, and unit records.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;

use cadmpeg_core::decode::{unique_index, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::{ParameterRef, RefTarget};
use cadmpeg_ir::design::expr::{
    self, shortest_decimal, AddOp, BinaryOp, Function, MulOp, Node, UnaryOp,
};
use cadmpeg_ir::design::expr_eval::Value;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::units::{Quantity, Unit};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length};
use cadmpeg_ir::units::Tolerances;
use serde::{Deserialize, Serialize};

use crate::loss::InventorLossCode;
use crate::pmdc::{
    content_header, inventor_id, PmDcContentHeader, PmDcPairedReferenceList, PmDcReference,
};
use crate::reader::Cursor;
use crate::record_identity::{record_index, Located, RecordPayload};
use crate::record_issue::RecordIssue;
use crate::units::MM_PER_CM;

pub(crate) mod scope;

use scope::{BrepSegmentName, ParameterScope, ParameterScopes};

pub(crate) const EXPRESSION_FUNCTION_TYPE: [u8; 16] = expression_id(0xf8a7_7a03);
pub(crate) const EXPRESSION_VALUE_TYPE: [u8; 16] = expression_id(0xf8a7_7a04);
pub(crate) const EXPRESSION_REFERENCE_TYPE: [u8; 16] = expression_id(0xf8a7_7a05);
const EXPRESSION_ADD_TYPE: [u8; 16] = expression_id(0xf8a7_7a06);
const EXPRESSION_SUBTRACT_TYPE: [u8; 16] = expression_id(0xf8a7_7a07);
const EXPRESSION_MULTIPLY_TYPE: [u8; 16] = expression_id(0xf8a7_7a08);
const EXPRESSION_DIVIDE_TYPE: [u8; 16] = expression_id(0xf8a7_7a09);
const EXPRESSION_MODULO_TYPE: [u8; 16] = expression_id(0xf8a7_7a0a);
const EXPRESSION_POWER_TYPE: [u8; 16] = expression_id(0xf8a7_7a0b);
const EXPRESSION_NEGATE_TYPE: [u8; 16] = expression_id(0xf8a7_7a0c);
const EXPRESSION_PARENTHESES_TYPE: [u8; 16] = expression_id(0xf8a7_7a0d);
pub(crate) const UNIT_TYPE: [u8; 16] = expression_id(0xf8a7_79fd);

/// Builds an expression or unit type identifier from the `time_low` field of
/// its GUID.
///
/// The remaining 12 identifier bytes are `d2118f09c0005a9a2378d04f`, where
/// [`inventor_id`] builds `d011f8d10008cabc0663dc09`.
const fn expression_id(time_low: u32) -> [u8; 16] {
    crate::pmdc::guid_with_tail(
        time_low,
        [
            0xd2, 0x11, 0x8f, 0x09, 0xc0, 0x00, 0x5a, 0x9a, 0x23, 0x78, 0xd0, 0x4f,
        ],
    )
}

pub(crate) const PARAMETER_FULL_TYPE: [u8; 16] = inventor_id(0x9087_4d26);
pub(crate) const ASSEMBLY_ROOT_TYPE: [u8; 16] = inventor_id(0x9087_4d46);
pub(crate) const ASSEMBLY_END_MARKER_TYPE: [u8; 16] = [
    0xc9, 0x96, 0x1c, 0xae, 0x4a, 0x48, 0xb5, 0x66, 0x35, 0x12, 0x80, 0xae, 0xd1, 0x97, 0xa3, 0xd9,
];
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
const SECOND_DEGREE_TYPE: [u8; 16] = [
    0xf6, 0xcd, 0x30, 0x5c, 0xd2, 0x11, 0x3f, 0x0d, 0x60, 0x00, 0x6a, 0xb7, 0x60, 0xfe, 0xc3, 0xb0,
];
const DIMENSIONLESS_TYPE: [u8; 16] = [
    0x23, 0x00, 0x9d, 0x5f, 0xd2, 0x11, 0x8e, 0x09, 0xc0, 0x00, 0x5a, 0x9a, 0x23, 0x78, 0xd0, 0x4f,
];
const UNITLESS_TYPE: [u8; 16] = [
    0x22, 0x00, 0x9d, 0x5f, 0xd2, 0x11, 0x8e, 0x09, 0xc0, 0x00, 0x5a, 0x9a, 0x23, 0x78, 0xd0, 0x4f,
];
const KILOGRAM_TYPE: [u8; 16] = expression_id(0xf8a7_79f1);
const SECOND_TYPE: [u8; 16] = [
    0x25, 0x00, 0x9d, 0x5f, 0xd2, 0x11, 0x8e, 0x09, 0xc0, 0x00, 0x5a, 0x9a, 0x23, 0x78, 0xd0, 0x4f,
];
const FORCE_ALIAS_TYPES: [[u8; 16]; 2] = [
    [
        0xa1, 0xeb, 0xaf, 0x40, 0xd2, 0x11, 0x72, 0x0f, 0x60, 0x00, 0x6a, 0xb7, 0x60, 0xfe, 0xc3,
        0xb0,
    ],
    [
        0xa3, 0xeb, 0xaf, 0x40, 0xd2, 0x11, 0x72, 0x0f, 0x60, 0x00, 0x6a, 0xb7, 0x60, 0xfe, 0xc3,
        0xb0,
    ],
];
const FORCE_SYMBOL: &str = "kg*m/s^2";
const FORCE_SCALE_TO_INTERNAL: f64 = 100.0;
pub(crate) const FORCE_QUANTITY: Quantity = Quantity::of(1, 1, 0, -2);
pub(crate) const MASS_QUANTITY: Quantity = Quantity::of(0, 1, 0, 0);
pub(crate) const TIME_QUANTITY: Quantity = Quantity::of(0, 0, 0, 1);

const UNDEFINED_BASE_UNIT_TYPE: [u8; 16] = [
    0x70, 0x5e, 0xfe, 0x5d, 0x42, 0x4e, 0x6e, 0x12, 0x69, 0x2a, 0x3e, 0xb4, 0x19, 0xb8, 0x8a, 0x89,
];

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct DisplayUnit {
    pub(crate) symbol: &'static str,
    pub(crate) scale_to_internal: f64,
    pub(crate) settled: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct DocumentDisplayUnits {
    pub(crate) length: Option<DisplayUnit>,
    pub(crate) angle: Option<DisplayUnit>,
}

impl DocumentDisplayUnits {
    pub(crate) fn from_codes(length: Option<i64>, angle: Option<i64>) -> Self {
        Self {
            length: length.and_then(|code| display_unit(PmDcUnitDimension::Length, code)),
            angle: angle.and_then(|code| display_unit(PmDcUnitDimension::Angle, code)),
        }
    }

    fn of(&self, dimension: PmDcUnitDimension) -> Option<DisplayUnit> {
        match dimension {
            PmDcUnitDimension::Length => self.length,
            PmDcUnitDimension::Angle => self.angle,
            PmDcUnitDimension::Dimensionless
            | PmDcUnitDimension::Mass
            | PmDcUnitDimension::Time
            | PmDcUnitDimension::Force => None,
        }
    }
}

fn display_unit(dimension: PmDcUnitDimension, code: i64) -> Option<DisplayUnit> {
    use cadmpeg_ir::design::units::UnitSymbol::{Cm, Deg, In, Mm, Rad};
    let cm = Cm.canonical().0;
    let (symbol, scale_to_internal, settled) = match (dimension, code) {
        (PmDcUnitDimension::Length, 11268) => ("cm", 1.0, false),
        (PmDcUnitDimension::Length, 11269) => ("mm", Mm.canonical().0 / cm, true),
        (PmDcUnitDimension::Length, 11272) => ("in", In.canonical().0 / cm, true),
        (PmDcUnitDimension::Angle, 11278) => ("rad", Rad.canonical().0, true),
        (PmDcUnitDimension::Angle, 11279) => ("deg", Deg.canonical().0, true),
        _ => return None,
    };
    Some(DisplayUnit {
        symbol,
        scale_to_internal,
        settled,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DisplayUse {
    Document,
    Conflict,
    Assumed,
    Native,
}

fn choose_display<'a>(
    own: &ResolvedUnit<'a>,
    display: &DocumentDisplayUnits,
) -> (&'a str, f64, DisplayUse) {
    if matches!(
        own.dimension,
        PmDcUnitDimension::Dimensionless
            | PmDcUnitDimension::Mass
            | PmDcUnitDimension::Time
            | PmDcUnitDimension::Force
    ) {
        return (own.symbol, own.scale_to_internal.get(), DisplayUse::Native);
    }
    let Some(unit) = display.of(own.dimension) else {
        return (own.symbol, own.scale_to_internal.get(), DisplayUse::Assumed);
    };
    if !unit.settled {
        return (own.symbol, own.scale_to_internal.get(), DisplayUse::Assumed);
    }
    if own.states_display && own.symbol != unit.symbol {
        return (unit.symbol, unit.scale_to_internal, DisplayUse::Conflict);
    }
    (unit.symbol, unit.scale_to_internal, DisplayUse::Document)
}

#[derive(Debug, Default)]
pub(crate) struct DesignInventory {
    pub(crate) parameters: Vec<PmDcParameter>,
    pub(crate) expressions: Vec<PmDcExpression>,
    pub(crate) units: Vec<PmDcUnit>,
    pub(crate) parameter_tables: Vec<scope::PmDcParameterTable>,
    pub(crate) model_roots: Vec<scope::PmDcModelRoot>,
    pub(crate) brep_segments: Vec<BrepSegmentName>,
    pub(crate) issues: Vec<RecordIssue>,
    pub(crate) opaque_base_units: HashMap<(String, u32), [u8; 16]>,
    pub(crate) display_units: DocumentDisplayUnits,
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
    Mass,
    Time,
    Force,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ParameterValue {
    Length(Length),
    Angle(Angle),
    Real(FiniteReal),
    Force(FiniteReal),
}

#[derive(Clone, Default)]
pub(crate) struct Formula {
    pub(crate) text: String,
    pub(crate) references: Vec<(Range<usize>, ParameterId)>,
    pub(crate) tree: Option<Node<ParameterRef>>,
}

#[derive(Clone)]
pub(crate) struct ReadParameter {
    pub(crate) id: ParameterId,
    pub(crate) owner: Option<cadmpeg_ir::design::ids::FeatureId>,
    pub(crate) name: String,
    pub(crate) formula: Formula,
    pub(crate) dimension: PmDcUnitDimension,
    pub(crate) number: Option<FiniteReal>,
    pub(crate) symbol: Option<String>,
    pub(crate) native_ref: String,
}

/// The read parameter that a stored reference selects.
pub(crate) struct ParameterIndex<'a> {
    records: HashMap<(&'a str, u32), Option<&'a PmDcParameter>>,
    reads: HashMap<&'a str, Option<&'a ReadParameter>>,
}

impl<'a> ParameterIndex<'a> {
    pub(crate) fn new(records: &'a [PmDcParameter], reads: &'a [ReadParameter]) -> Self {
        Self {
            records: record_index(records),
            reads: unique_index(
                reads
                    .iter()
                    .map(|parameter| (parameter.native_ref.as_str(), parameter)),
            ),
        }
    }

    pub(crate) fn at(&self, token: &str, ordinal: u32) -> Option<&'a ReadParameter> {
        self.read(&(*self.records.get(&(token, ordinal))?)?.id())
    }

    pub(crate) fn read(&self, native_ref: &str) -> Option<&'a ReadParameter> {
        *self.reads.get(native_ref)?
    }
}

impl ReadParameter {
    pub(crate) fn value(&self) -> Option<ParameterValue> {
        let number = self.number?;
        match self.dimension {
            PmDcUnitDimension::Length => Length::new(number.get()).map(ParameterValue::Length),
            PmDcUnitDimension::Angle => {
                Some(ParameterValue::Angle(Angle::from_assigned_real(number)))
            }
            PmDcUnitDimension::Dimensionless => Some(ParameterValue::Real(number)),
            PmDcUnitDimension::Force => Some(ParameterValue::Force(number)),
            PmDcUnitDimension::Mass | PmDcUnitDimension::Time => None,
        }
    }
}

pub(crate) struct ParameterProjection {
    pub(crate) reads: Vec<ReadParameter>,
    pub(crate) unresolved: usize,
    pub(crate) bounded: usize,
    pub(crate) unresolved_scopes: usize,
    pub(crate) value_only: usize,
    pub(crate) layout_assumed: BTreeMap<[u8; 16], usize>,
    pub(crate) formula_mismatches: usize,
    pub(crate) display_assumed: (usize, usize),
    pub(crate) display_conflicts: (usize, usize),
}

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
pub(crate) fn bounded_expression_loss(bounded: usize) -> Option<LossNote> {
    InventorLossCode::ParameterExpressionBounded.counted(bounded, |bounded| format!(
            "Transferred {bounded} Inventor parameter(s) with their exact value and no expression text: the text would pass the {MAX_EXPRESSION_TEXT_BYTES}-byte expression text cap, or the expression graph is deeper than the recursion limit."
        ))
}

pub(crate) fn parameter_scopes(
    inventory: &DesignInventory,
    assembly_roots: &[crate::record_identity::RecordIdentity],
    assembly_tables: &[scope::PmDcParameterTable],
) -> Result<ParameterScopes, CodecError> {
    let mut scopes = scope::resolve_scopes(
        &inventory.model_roots,
        &inventory.parameter_tables,
        &inventory.brep_segments,
    )?;
    scope::resolve_assembly_scopes(assembly_roots, assembly_tables, &mut scopes);
    Ok(scopes)
}

/// Parameter flag bit set on independent formula-owning parameters; clear on
/// dependent parameters and placeholder value records.
const PARAMETER_FLAG_INDEPENDENT: u32 = 0x10000;
/// Literal expression `value_type` sentinel marking an untyped value record
/// whose cached `value` need not track `model_value`.
const LITERAL_VALUE_TYPE_UNSET: u16 = u16::MAX;

fn is_secondary_placeholder_literal(
    parameter: &PmDcParameter,
    scopes: &ParameterScopes,
    expressions: &HashMap<(&str, u32), Option<&PmDcExpression>>,
) -> bool {
    let token = parameter.identity.segment_token.as_str();
    if parameter.header.flags & PARAMETER_FLAG_INDEPENDENT != 0
        || !scopes.is_delegated_secondary(
            token,
            parameter.header.context,
            parameter.identity.record_ordinal,
            &parameter.name,
        )
    {
        return false;
    }
    let Some(ordinal) = parameter.formula.index().checked_sub(1) else {
        return false;
    };
    matches!(
        expressions.get(&(token, ordinal)).and_then(Option::as_ref),
        Some(expression)
            if matches!(
                expression.kind,
                PmDcExpressionKind::Value {
                    value_type: LITERAL_VALUE_TYPE_UNSET,
                    ..
                }
            )
    )
}

fn bump_count(count: &mut usize, what: &str) -> Result<(), CodecError> {
    *count = count
        .checked_add(1)
        .ok_or_else(|| CodecError::malformed(format!("Inventor {what} count overflow")))?;
    Ok(())
}

pub(crate) fn project_parameters(
    ctx: &DecodeContext<'_>,
    inventory: &DesignInventory,
    scopes: &ParameterScopes,
    display: &DocumentDisplayUnits,
    tolerances: &Tolerances,
    admitted_entities: &mut u64,
) -> Result<ParameterProjection, CodecError> {
    let expressions = crate::record_identity::record_index(&inventory.expressions);
    let units = crate::record_identity::record_index(&inventory.units);
    let parameters = crate::record_identity::record_index(&inventory.parameters);
    let mut renderer = ExpressionRenderer::new(ctx, &expressions, &units, &parameters, display);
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
            bump_count(&mut unresolved, "unresolved parameter")?;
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
            Some(ParameterScope::AnnotationLayout) => continue,
            None => {
                bump_count(&mut unresolved_scopes, "unresolved parameter scope")?;
                continue;
            }
        };
        let Some(unit) = resolve_unit(token, parameter.unit.index(), &units) else {
            bump_count(&mut unresolved, "unresolved parameter")?;
            continue;
        };
        let (symbol, scale_to_internal, display_use) = choose_display(&unit, display);
        match display_use {
            DisplayUse::Conflict => {
                bump_count(
                    &mut display_conflict_parameters,
                    "display-conflict parameter",
                )?;
            }
            DisplayUse::Assumed => {
                bump_count(&mut display_assumed_parameters, "display-assumed parameter")?;
            }
            DisplayUse::Document | DisplayUse::Native => {}
        }
        let opaque_unit = opaque_literal_formula(
            token,
            parameter.formula.index(),
            &expressions,
            &units,
            &inventory.opaque_base_units,
        );
        let shape = match ctx.run_part(|| renderer.shape(token, parameter.formula.index()))? {
            Ok(shape) => shape,
            Err(error) => {
                renderer.visiting.clear();
                match error {
                    CodecError::ResourceLimit(_) => ExpressionShape::Bounded,
                    _ => ExpressionShape::Open,
                }
            }
        };
        let value = match unit.dimension {
            PmDcUnitDimension::Length => {
                Length::new(parameter.model_value.get() * MM_PER_CM).map(ParameterValue::Length)
            }
            PmDcUnitDimension::Angle => Some(ParameterValue::Angle(Angle::from_assigned_real(
                parameter.model_value,
            ))),
            PmDcUnitDimension::Dimensionless => Some(ParameterValue::Real(parameter.model_value)),
            PmDcUnitDimension::Force => {
                FiniteReal::new(parameter.model_value.get() * MM_PER_CM).map(ParameterValue::Force)
            }
            PmDcUnitDimension::Mass | PmDcUnitDimension::Time => None,
        };
        let Some(value) = value else {
            bump_count(&mut unresolved, "unresolved parameter")?;
            continue;
        };
        let number = match &value {
            ParameterValue::Length(value) => FiniteReal::new(value.get()),
            ParameterValue::Angle(value) => FiniteReal::new(value.get()),
            ParameterValue::Real(value) | ParameterValue::Force(value) => Some(*value),
        };
        let Some(number) = number else {
            bump_count(&mut unresolved, "unresolved parameter")?;
            continue;
        };
        ctx.admit_entities(
            cadmpeg_core::decode::u64_from_index(projected.len())
                .checked_add(1)
                .ok_or_else(|| {
                    CodecError::malformed("Inventor projected parameter count overflow")
                })?,
            admitted_entities,
            "project Inventor parameter",
        )?;
        let id = parameter_id(parameter)?;
        let formula = match shape {
            ExpressionShape::Text(length) => {
                let displayed = || {
                    let literal = DisplayedLiteral::of(
                        parameter.model_value.get(),
                        symbol,
                        scale_to_internal,
                    )?;
                    Some(Formula {
                        text: literal.text(),
                        references: Vec::new(),
                        tree: literal.tree(),
                    })
                };
                if is_secondary_placeholder_literal(parameter, scopes, &expressions) {
                    displayed().unwrap_or_default()
                } else {
                    let (formula, evaluated) =
                        renderer.emit(token, parameter.formula.index(), length)?;
                    if formula_reproduces(evaluated, unit.dimension, number, tolerances) {
                        formula
                    } else {
                        bump_count(&mut formula_mismatches, "formula mismatch")?;
                        displayed().unwrap_or(formula)
                    }
                }
            }
            ExpressionShape::Bounded => {
                bump_count(&mut bounded, "bounded parameter")?;
                Formula::default()
            }
            ExpressionShape::Open => {
                match opaque_unit {
                    None => bump_count(&mut unresolved, "unresolved parameter")?,
                    Some(UNDEFINED_BASE_UNIT_TYPE) => {
                        bump_count(&mut value_only, "value-only parameter")?;
                    }
                    Some(unit_type) => bump_count(
                        layout_assumed.entry(unit_type).or_insert(0_usize),
                        "layout-assumed parameter",
                    )?,
                }
                Formula::default()
            }
        };
        projected.push(ReadParameter {
            id,
            owner,
            name: parameter.name.clone(),
            formula,
            dimension: unit.dimension,
            number: Some(number),
            symbol: Some(symbol.to_owned()),
            native_ref: parameter.id(),
        });
    }
    *admitted_entities = cadmpeg_core::decode::u64_from_index(projected.len());
    Ok(ParameterProjection {
        reads: projected,
        unresolved,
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

pub(crate) fn has_unscaled_base_unit_layout(source: View<'_>) -> bool {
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
    states_display: bool,
}

fn states_display_unit(type_id: &crate::record_identity::RecordTypeId) -> bool {
    [
        METRE_TYPE,
        INCH_TYPE,
        FOOT_TYPE,
        RADIAN_TYPE,
        SECOND_DEGREE_TYPE,
        FORCE_ALIAS_TYPES[0],
        FORCE_ALIAS_TYPES[1],
    ]
    .iter()
    .any(|stated| *type_id == crate::record_identity::RecordTypeId::from_bytes(*stated))
}

fn is_force_alias(base: &PmDcUnit) -> bool {
    FORCE_ALIAS_TYPES
        .iter()
        .any(|id| base.identity.type_id == crate::record_identity::RecordTypeId::from_bytes(*id))
        && matches!(
            &base.kind,
            PmDcUnitKind::Base {
                dimension: PmDcUnitDimension::Force,
                magnitude,
                factor,
                ..
            } if magnitude.get().to_bits() == 1.0_f64.to_bits()
                && factor.get().to_bits() == 1.0_f64.to_bits()
        )
}

fn base_at<'a>(
    token: &str,
    reference: u32,
    units: &HashMap<(&str, u32), Option<&'a PmDcUnit>>,
) -> Option<&'a PmDcUnit> {
    let ordinal = reference.checked_sub(1)?;
    let base = units.get(&(token, ordinal)).and_then(Option::as_ref)?;
    matches!(base.kind, PmDcUnitKind::Base { .. }).then_some(base)
}

fn resolve_force_alias<'a>(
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
    let base = base_at(token, numerators.references()[0].index(), units)?;
    is_force_alias(base).then_some(ResolvedUnit {
        dimension: PmDcUnitDimension::Force,
        symbol: FORCE_SYMBOL,
        scale_to_internal: FiniteReal::new(FORCE_SCALE_TO_INTERNAL)?,
        states_display: true,
    })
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
    if numerators.references().len() == 2
        && denominators.references().len() == 2
        && derived.index() != 0
    {
        let n0 = base_at(token, numerators.references()[0].index(), units)?;
        let n1 = base_at(token, numerators.references()[1].index(), units)?;
        let d0 = base_at(token, denominators.references()[0].index(), units)?;
        let d1 = base_at(token, denominators.references()[1].index(), units)?;
        let is_kg = |u: &PmDcUnit| {
            u.identity.type_id == crate::record_identity::RecordTypeId::from_bytes(KILOGRAM_TYPE)
                && matches!(
                    &u.kind,
                    PmDcUnitKind::Base {
                        dimension: PmDcUnitDimension::Mass,
                        magnitude,
                        factor,
                        ..
                    } if magnitude.get().to_bits() == 1000.0_f64.to_bits()
                        && factor.get().to_bits() == 1.0_f64.to_bits()
                )
        };
        let is_m = |u: &PmDcUnit| {
            u.identity.type_id == crate::record_identity::RecordTypeId::from_bytes(METRE_TYPE)
                && matches!(
                    &u.kind,
                    PmDcUnitKind::Base {
                        dimension: PmDcUnitDimension::Length,
                        magnitude,
                        factor,
                        ..
                    } if magnitude.get().to_bits() == 1.0_f64.to_bits()
                        && factor.get().to_bits() == 1.0_f64.to_bits()
                )
        };
        let is_s = |u: &PmDcUnit| {
            u.identity.type_id == crate::record_identity::RecordTypeId::from_bytes(SECOND_TYPE)
                && matches!(
                    &u.kind,
                    PmDcUnitKind::Base {
                        dimension: PmDcUnitDimension::Time,
                        magnitude,
                        factor,
                        ..
                    } if magnitude.get().to_bits() == 1.0_f64.to_bits()
                        && factor.get().to_bits() == 1.0_f64.to_bits()
                )
        };
        if ((is_kg(n0) && is_m(n1)) || (is_m(n0) && is_kg(n1))) && is_s(d0) && is_s(d1) {
            return resolve_force_alias(token, derived.index(), units);
        }
        return None;
    }
    if numerators.references().len() != 1
        || !denominators.references().is_empty()
        || derived.index() != 0
    {
        return None;
    }
    let base = base_at(token, numerators.references()[0].index(), units)?;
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
    if matches!(dimension, PmDcUnitDimension::Mass | PmDcUnitDimension::Time) {
        return None;
    }
    if *dimension == PmDcUnitDimension::Force && !is_force_alias(base) {
        return None;
    }
    Some(ResolvedUnit {
        dimension: *dimension,
        symbol,
        scale_to_internal: *scale_to_internal,
        states_display: states_display_unit(&base.identity.type_id),
    })
}

// resource-cap: MAX_EXPRESSION_TEXT_BYTES = 4
pub(crate) const MAX_EXPRESSION_TEXT_BYTES: usize = 1 << 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExpressionShape {
    Text(usize),
    Open,
    Bounded,
}

impl ExpressionShape {
    fn of_length(length: Option<usize>) -> Self {
        length
            .filter(|length| *length <= MAX_EXPRESSION_TEXT_BYTES)
            .map_or(Self::Bounded, Self::Text)
    }
}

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
    Apply(ExpressionOperator),
}

enum ExpressionOperator {
    Unary(PmDcUnaryOperation),
    Binary(PmDcBinaryOperation),
    Function(Function),
}

struct ExpressionOperand {
    value: f64,
    tree: Option<Node<ParameterRef>>,
}

impl ExpressionOperator {
    fn apply(self, operands: &mut Vec<ExpressionOperand>) -> Option<ExpressionOperand> {
        let last = operands.pop()?;
        Some(match self {
            Self::Unary(PmDcUnaryOperation::Parentheses) => last,
            Self::Unary(PmDcUnaryOperation::Negate) => ExpressionOperand {
                value: -last.value,
                tree: last.tree.map(|operand| Node::Unary {
                    op: UnaryOp::Negate,
                    operand: Box::new(operand),
                }),
            },
            Self::Function(function) => ExpressionOperand {
                value: match function {
                    Function::Cos => last.value.cos(),
                    Function::Sin => last.value.sin(),
                    Function::Tan => last.value.tan(),
                    _ => return None,
                },
                tree: last.tree.map(|argument| Node::Call {
                    function,
                    args: vec![argument],
                }),
            },
            Self::Binary(operation) => {
                let left = operands.pop()?;
                ExpressionOperand {
                    value: match operation {
                        PmDcBinaryOperation::Add => left.value + last.value,
                        PmDcBinaryOperation::Subtract => left.value - last.value,
                        PmDcBinaryOperation::Multiply => left.value * last.value,
                        PmDcBinaryOperation::Divide => left.value / last.value,
                        PmDcBinaryOperation::Modulo => left.value % last.value,
                        PmDcBinaryOperation::Power => left.value.powf(last.value),
                    },
                    tree: left
                        .tree
                        .zip(last.tree)
                        .map(|(left, right)| binary_tree(operation, left, right)),
                }
            }
        })
    }
}

fn binary_tree(
    operation: PmDcBinaryOperation,
    left: Node<ParameterRef>,
    right: Node<ParameterRef>,
) -> Node<ParameterRef> {
    match operation {
        PmDcBinaryOperation::Add => Node::add(left, AddOp::Add, right),
        PmDcBinaryOperation::Subtract => Node::add(left, AddOp::Subtract, right),
        PmDcBinaryOperation::Multiply => Node::mul(left, MulOp::Multiply, right),
        PmDcBinaryOperation::Divide => Node::mul(left, MulOp::Divide, right),
        PmDcBinaryOperation::Modulo => Node::Call {
            function: Function::Mod,
            args: vec![left, right],
        },
        PmDcBinaryOperation::Power => Node::binary(BinaryOp::Power, left, right),
    }
}

struct ExpressionRenderer<'a, 'b> {
    ctx: &'b DecodeContext<'b>,
    expressions: &'b HashMap<(&'a str, u32), Option<&'a PmDcExpression>>,
    units: &'b HashMap<(&'a str, u32), Option<&'a PmDcUnit>>,
    parameters: &'b HashMap<(&'a str, u32), Option<&'a PmDcParameter>>,
    display: &'b DocumentDisplayUnits,
    measured: HashMap<(&'a str, u32), MeasuredExpression>,
    visiting: HashSet<(&'a str, u32)>,
    literal_conflicts: std::cell::Cell<usize>,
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
            let remaining = measured
                .height
                .checked_sub(1)
                .ok_or_else(expression_changed_after_measure)?;
            admit_cached_expression_depth(self.ctx, remaining)?;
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
                displayed_literal(token, expression, self.units, self.display)
                    .map(|(literal, _)| literal.text().len()),
            ),
            PmDcExpressionKind::ParameterReference { operand } => MeasuredExpression::leaf(
                self.reference_target(token, operand.index())
                    .map(|target| target.name.len()),
            ),
            PmDcExpressionKind::Unary { operation, operand } => {
                let operand = self.measure(token, operand.index())?;
                let shape = match operand.shape {
                    ExpressionShape::Text(length) => ExpressionShape::of_length(
                        length
                            .checked_add(unary_prefix(*operation).len())
                            .and_then(|length| length.checked_add(")".len())),
                    ),
                    unrendered => unrendered,
                };
                MeasuredExpression {
                    height: operand
                        .height
                        .checked_add(1)
                        .ok_or_else(expression_height_overflow)?,
                    shape,
                }
            }
            PmDcExpressionKind::Function {
                function,
                arguments,
            } => {
                let ([argument], Some(name)) = (
                    arguments.references(),
                    formula_function(*function).map(Function::name),
                ) else {
                    return Ok(MeasuredExpression::UNRESOLVED_LEAF);
                };
                let argument = self.measure(token, argument.index())?;
                MeasuredExpression {
                    height: argument
                        .height
                        .checked_add(1)
                        .ok_or_else(expression_height_overflow)?,
                    shape: match argument.shape {
                        ExpressionShape::Text(length) => ExpressionShape::of_length(
                            length
                                .checked_add(name.len())
                                .and_then(|length| length.checked_add("()".len())),
                        ),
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
                        height: left
                            .height
                            .checked_add(1)
                            .ok_or_else(expression_height_overflow)?,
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
                    height: left
                        .height
                        .max(right.height)
                        .checked_add(1)
                        .ok_or_else(expression_height_overflow)?,
                    shape,
                }
            }
        })
    }

    fn emit(
        &self,
        token: &'a str,
        reference: u32,
        length: usize,
    ) -> Result<(Formula, f64), CodecError> {
        self.ctx.retain_bytes(
            cadmpeg_core::decode::u64_from_index(length),
            "retain Inventor parameter expression text",
        )?;
        let mut text = String::with_capacity(length);
        let mut references = Vec::new();
        let mut targets = HashMap::<u32, ParameterId>::new();
        let mut operands = Vec::new();
        let mut pending = vec![ExpressionPiece::Node(reference)];
        while let Some(piece) = pending.pop() {
            let reference = match piece {
                ExpressionPiece::Literal(literal) => {
                    text.push_str(literal);
                    continue;
                }
                ExpressionPiece::Apply(operator) => {
                    let joined = operator
                        .apply(&mut operands)
                        .ok_or_else(expression_changed_after_measure)?;
                    operands.push(joined);
                    continue;
                }
                ExpressionPiece::Node(reference) => reference,
            };
            let expression = reference
                .checked_sub(1)
                .and_then(|ordinal| self.expressions.get(&(token, ordinal)).copied().flatten())
                .ok_or_else(expression_changed_after_measure)?;
            match &expression.kind {
                PmDcExpressionKind::Value { value, .. } => {
                    let (literal, use_) =
                        displayed_literal(token, expression, self.units, self.display)
                            .ok_or_else(expression_changed_after_measure)?;
                    match use_ {
                        DisplayUse::Conflict => {
                            let next =
                                self.literal_conflicts.get().checked_add(1).ok_or_else(|| {
                                    CodecError::malformed(
                                        "Inventor display-conflict literal count overflow",
                                    )
                                })?;
                            self.literal_conflicts.set(next);
                        }
                        DisplayUse::Assumed => {
                            let next =
                                self.literal_assumed.get().checked_add(1).ok_or_else(|| {
                                    CodecError::malformed(
                                        "Inventor display-assumed literal count overflow",
                                    )
                                })?;
                            self.literal_assumed.set(next);
                        }
                        DisplayUse::Document | DisplayUse::Native => {}
                    }
                    text.push_str(&literal.text());
                    operands.push(ExpressionOperand {
                        value: value.get(),
                        tree: literal.tree(),
                    });
                }
                PmDcExpressionKind::ParameterReference { operand } => {
                    let target = self
                        .reference_target(token, operand.index())
                        .ok_or_else(expression_changed_after_measure)?;
                    let id = match targets.entry(operand.index()) {
                        Entry::Occupied(id) => id.get().clone(),
                        Entry::Vacant(place) => place.insert(parameter_id(target)?).clone(),
                    };
                    let start = text.len();
                    text.push_str(&target.name);
                    references.push((start..text.len(), id.clone()));
                    operands.push(ExpressionOperand {
                        value: target.model_value.get(),
                        tree: Some(Node::Reference(ParameterRef::new(RefTarget::Parameter(id)))),
                    });
                }
                PmDcExpressionKind::Function {
                    function,
                    arguments,
                } => {
                    let ([argument], Some(function)) =
                        (arguments.references(), formula_function(*function))
                    else {
                        return Err(expression_changed_after_measure());
                    };
                    pending.extend([
                        ExpressionPiece::Apply(ExpressionOperator::Function(function)),
                        ExpressionPiece::Literal(")"),
                        ExpressionPiece::Node(argument.index()),
                        ExpressionPiece::Literal("("),
                        ExpressionPiece::Literal(function.name()),
                    ]);
                }
                PmDcExpressionKind::Unary { operation, operand } => pending.extend([
                    ExpressionPiece::Apply(ExpressionOperator::Unary(*operation)),
                    ExpressionPiece::Literal(")"),
                    ExpressionPiece::Node(operand.index()),
                    ExpressionPiece::Literal(unary_prefix(*operation)),
                ]),
                PmDcExpressionKind::Binary {
                    operation,
                    left,
                    right,
                } => pending.extend([
                    ExpressionPiece::Apply(ExpressionOperator::Binary(*operation)),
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
        let ExpressionOperand { value, tree } = operands
            .pop()
            .ok_or_else(expression_changed_after_measure)?;
        Ok((
            Formula {
                text,
                references,
                tree,
            },
            value,
        ))
    }

    fn reference_target(&self, token: &'a str, reference: u32) -> Option<&'a PmDcParameter> {
        let ordinal = reference.checked_sub(1)?;
        self.parameters.get(&(token, ordinal)).copied().flatten()
    }
}

fn formula_reproduces(
    evaluated: f64,
    dimension: PmDcUnitDimension,
    stored: FiniteReal,
    tolerances: &Tolerances,
) -> bool {
    let (scale, quantity) = match dimension {
        PmDcUnitDimension::Length => (MM_PER_CM, Quantity::LENGTH),
        PmDcUnitDimension::Angle => (1.0, Quantity::ANGLE),
        PmDcUnitDimension::Dimensionless => (1.0, Quantity::REAL),
        PmDcUnitDimension::Force => (MM_PER_CM, FORCE_QUANTITY),
        PmDcUnitDimension::Mass => (1.0, MASS_QUANTITY),
        PmDcUnitDimension::Time => (1.0, TIME_QUANTITY),
    };
    let value = |value| Value::Number { value, quantity };
    FiniteReal::new(evaluated * scale)
        .is_some_and(|evaluated| value(evaluated).agrees(&value(stored), tolerances, false))
}

fn displayed_literal<'a>(
    token: &str,
    expression: &PmDcExpression,
    units: &HashMap<(&str, u32), Option<&'a PmDcUnit>>,
    display: &DocumentDisplayUnits,
) -> Option<(DisplayedLiteral<'a>, DisplayUse)> {
    let PmDcExpressionKind::Value { value, .. } = &expression.kind else {
        return None;
    };
    let unit = resolve_unit(token, expression.unit.index(), units)?;
    let (symbol, scale_to_internal, use_) = literal_display(&unit, display);
    Some((
        DisplayedLiteral::of(value.get(), symbol, scale_to_internal)?,
        use_,
    ))
}

fn literal_display<'a>(
    own: &ResolvedUnit<'a>,
    display: &DocumentDisplayUnits,
) -> (&'a str, f64, DisplayUse) {
    if own.states_display {
        return (
            own.symbol,
            own.scale_to_internal.get(),
            DisplayUse::Document,
        );
    }
    choose_display(own, display)
}

struct DisplayedLiteral<'a> {
    number: f64,
    symbol: &'a str,
}

impl<'a> DisplayedLiteral<'a> {
    fn of(value: f64, symbol: &'a str, scale_to_internal: f64) -> Option<Self> {
        Some(Self {
            number: displayed_value(value, scale_to_internal)?,
            symbol,
        })
    }

    fn text(&self) -> String {
        if self.symbol.is_empty() {
            self.number.to_string()
        } else {
            format!("{} {}", self.number, self.symbol)
        }
    }

    fn tree(&self) -> Option<Node<ParameterRef>> {
        Node::literal(self.number, neutral_unit(self.symbol)?)
    }
}

pub(crate) fn neutral_unit(symbol: &str) -> Option<Unit> {
    if symbol.is_empty() || symbol == "ul" {
        return Some(Unit::default());
    }
    let one = expr::parse::<ParameterRef>(&format!("1[{symbol}]"), &[], &[]).ok()?;
    one.as_literal().map(|(_, unit)| unit.clone())
}

fn displayed_value(value: f64, scale: f64) -> Option<f64> {
    let shown = FiniteReal::new(value / scale)?.get();
    if shown == 0.0 {
        return Some(0.0);
    }
    Some(shortest_decimal(shown, value, |number| number * scale))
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

fn expression_height_overflow() -> CodecError {
    CodecError::Malformed("Inventor expression height overflow".into())
}

fn admit_cached_expression_depth(
    ctx: &DecodeContext<'_>,
    remaining: usize,
) -> Result<(), CodecError> {
    let Some(next) = remaining.checked_sub(1) else {
        return Ok(());
    };
    let _depth = ctx.enter_nested("walk cached Inventor expression depth")?;
    admit_cached_expression_depth(ctx, next)
}

pub(crate) fn parse_parameter(
    ctx: &DecodeContext<'_>,
    source: View<'_>,
    version: u8,
) -> Result<PmDcParameterPayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header = content_header(&mut cursor, version)?;
    let name = cursor.utf16(ctx, "parameter name")?;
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

fn parse_expression(
    source: View<'_>,
    version: u8,
    record: &str,
    kind: impl FnOnce(&mut Cursor<'_>) -> Result<PmDcExpressionKind, CodecError>,
) -> Result<PmDcExpressionPayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header_value = cursor.u32("expression header value")?;
    let header_id = cursor.u16("expression header id")?;
    let unit = cursor.reference("expression unit reference")?;
    let kind = kind(&mut cursor)?;
    cursor.finish(record)?;
    Ok(PmDcExpressionPayload {
        save_version_major: version,
        header_value,
        header_id,
        unit,
        kind,
    })
}

pub(crate) fn parse_expression_record(
    type_id: [u8; 16],
    source: View<'_>,
    version: u8,
) -> Option<Result<PmDcExpressionPayload, CodecError>> {
    if let Some(operation) = binary_operation(type_id) {
        return Some(parse_expression(
            source,
            version,
            "binary expression",
            |cursor| {
                let left = cursor.reference("binary expression left operand")?;
                let right = cursor.reference("binary expression right operand")?;
                Ok(PmDcExpressionKind::Binary {
                    operation,
                    left,
                    right,
                })
            },
        ));
    }
    if let Some(operation) = unary_operation(type_id) {
        return Some(parse_expression(
            source,
            version,
            "unary expression",
            |cursor| {
                let operand = cursor.reference("unary expression operand")?;
                Ok(PmDcExpressionKind::Unary { operation, operand })
            },
        ));
    }
    match type_id {
        EXPRESSION_VALUE_TYPE => Some(parse_expression(
            source,
            version,
            "literal expression",
            |cursor| {
                let value = cursor.f64("literal expression value")?;
                let value_type = cursor.u16("literal expression value type")?;
                let state = if crate::pmdc::class_offsets::stores_class_offsets(version) {
                    0
                } else {
                    cursor.u32("literal expression state")?
                };
                Ok(PmDcExpressionKind::Value {
                    value,
                    value_type,
                    state,
                })
            },
        )),
        EXPRESSION_REFERENCE_TYPE => Some(parse_expression(
            source,
            version,
            "parameter-reference expression",
            |cursor| {
                let operand = cursor.reference("parameter-reference expression operand")?;
                Ok(PmDcExpressionKind::ParameterReference { operand })
            },
        )),
        EXPRESSION_FUNCTION_TYPE => Some(parse_expression(
            source,
            version,
            "function expression",
            |cursor| {
                let arguments =
                    crate::pmdc::reference_list(cursor, 2, "function expression arguments")?;
                let function = cursor.u32("function expression function")?;
                Ok(PmDcExpressionKind::Function {
                    function,
                    arguments,
                })
            },
        )),
        _ => None,
    }
}

const fn formula_function(function: u32) -> Option<Function> {
    match function {
        1 => Some(Function::Cos),
        2 => Some(Function::Sin),
        3 => Some(Function::Tan),
        _ => None,
    }
}

pub(crate) fn parse_unit_definition(
    source: View<'_>,
    version: u8,
) -> Result<PmDcUnitPayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header_value = cursor.u32("unit header value")?;
    let header_id = cursor.u16("unit header id")?;
    let numerators = cursor.paired_reference_list(3, "unit numerators", Cursor::u16_array)?;
    let denominators = cursor.paired_reference_list(3, "unit denominators", Cursor::u16_array)?;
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

pub(crate) fn parse_base_unit(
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

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum BaseUnitScale {
    TypeId(&'static str, f64),
    Magnitude,
}

pub(crate) fn is_parameter_support_type(type_id: [u8; 16]) -> bool {
    matches!(
        type_id,
        UNIT_TYPE
            | EXPRESSION_FUNCTION_TYPE
            | EXPRESSION_VALUE_TYPE
            | EXPRESSION_REFERENCE_TYPE
            | UNDEFINED_BASE_UNIT_TYPE
    ) || binary_operation(type_id).is_some()
        || unary_operation(type_id).is_some()
        || base_unit(type_id).is_some()
}

pub(crate) fn base_unit(type_id: [u8; 16]) -> Option<(PmDcUnitDimension, BaseUnitScale)> {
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
        KILOGRAM_TYPE => Some((PmDcUnitDimension::Mass, BaseUnitScale::TypeId("kg", 1.0))),
        SECOND_TYPE => Some((PmDcUnitDimension::Time, BaseUnitScale::TypeId("s", 1.0))),
        t if FORCE_ALIAS_TYPES.contains(&t) => Some((
            PmDcUnitDimension::Force,
            BaseUnitScale::TypeId(FORCE_SYMBOL, FORCE_SCALE_TO_INTERNAL),
        )),
        _ => None,
    }
}

fn metre_unit(magnitude: f64) -> Option<(&'static str, f64)> {
    [(0.001, "mm", 0.1), (0.01, "cm", 1.0), (1.0, "m", 100.0)]
        .into_iter()
        .find(|(metres, _, _)| (magnitude / metres - 1.0).abs() < crate::units::EPS_EXACT)
        .map(|(_, symbol, scale)| (symbol, scale))
}

const fn unary_prefix(operation: PmDcUnaryOperation) -> &'static str {
    match operation {
        PmDcUnaryOperation::Negate => "-(",
        PmDcUnaryOperation::Parentheses => "(",
    }
}

pub(crate) fn unary_operation(type_id: [u8; 16]) -> Option<PmDcUnaryOperation> {
    match type_id {
        EXPRESSION_NEGATE_TYPE => Some(PmDcUnaryOperation::Negate),
        EXPRESSION_PARENTHESES_TYPE => Some(PmDcUnaryOperation::Parentheses),
        _ => None,
    }
}

pub(crate) fn binary_operation(type_id: [u8; 16]) -> Option<PmDcBinaryOperation> {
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

pub(crate) type PmDcParameter = Located<PmDcParameterPayload>;

impl RecordPayload for PmDcParameterPayload {
    const KIND: &'static str = "parameter";
}

pub(crate) type PmDcExpression = Located<PmDcExpressionPayload>;

impl RecordPayload for PmDcExpressionPayload {
    const KIND: &'static str = "expression";
}

pub(crate) type PmDcUnit = Located<PmDcUnitPayload>;

impl RecordPayload for PmDcUnitPayload {
    const KIND: &'static str = "unit";
}

#[cfg(test)]
pub(crate) fn ratio_parameter_records() -> [([u8; 16], Vec<u8>); 6] {
    value_parameter_records(DIMENSIONLESS_TYPE, 1.0, 1.0)
}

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

#[cfg(test)]
pub(crate) fn metre_parameter_records(magnitude: f64, number: f64) -> [([u8; 16], Vec<u8>); 6] {
    value_parameter_records(METRE_TYPE, magnitude, number)
}

#[cfg(test)]
mod tests {
    use super::ParameterValue;
    use super::Tolerances;
    use super::{
        bounded_expression_loss, metre_unit, project_parameters, DesignInventory,
        DocumentDisplayUnits, ExpressionRenderer, ExpressionShape, PmDcBinaryOperation,
        PmDcExpressionKind, PmDcExpressionPayload, PmDcParameterPayload, PmDcUnaryOperation,
        PmDcUnitDimension, PmDcUnitKind, PmDcUnitPayload, ReadParameter, MAX_EXPRESSION_TEXT_BYTES,
    };
    use crate::loss::InventorLossCode;
    use crate::pmdc::{PmDcContentHeader, PmDcPairedReferenceList, PmDcReference};
    use crate::record_identity::Located;
    use cadmpeg_core::decode::DecodeContext;
    use cadmpeg_core::decode::{DecodeArena, DecodePolicy, ResourceDimension};
    use cadmpeg_core::serde_erase::json;
    use cadmpeg_core::CodecError;
    use cadmpeg_ir::scalar::{FiniteReal, Length};
    use std::collections::HashMap;

    fn reference(index: u32, qualified: bool) -> PmDcReference {
        PmDcReference::new(index, qualified).expect("test reference index fits 31 bits")
    }

    fn real(value: f64) -> FiniteReal {
        FiniteReal::new(value).expect("finite test scalar")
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
    fn displayed_value_is_the_shortest_decimal_of_the_stored_value() {
        let displayed = |value, scale| {
            super::DisplayedLiteral::of(value, "", scale).map(|literal| literal.text())
        };
        assert_eq!(
            displayed(std::f64::consts::FRAC_PI_2, std::f64::consts::PI / 180.0),
            Some("90".to_owned())
        );
        assert_eq!(displayed(0.000_508, 2.54), Some("0.0002".to_owned()));
        assert_eq!(displayed(0.5, 0.1), Some("5".to_owned()));
        assert_eq!(displayed(0.0, 0.1), Some("0".to_owned()));
        assert_eq!(displayed(-0.0, 0.1), Some("0".to_owned()));
        assert_eq!(
            displayed(1.0 / 3.0, 1.0),
            Some("0.333333333333333".to_owned())
        );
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
            expressions: vec![literal, reference_expression],
            units: vec![base, unit],
            ..DesignInventory::default()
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
            &Tolerances::default(),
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
        assert_eq!(parameters[0].formula.text, "24 in");
        assert_eq!(parameters[1].formula.text, "width");
        assert_eq!(
            parameters[1].formula.references,
            vec![(0..5, parameters[0].id.clone())]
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
            expressions: vec![literal],
            units: vec![base, unit],
            ..DesignInventory::default()
        }
    }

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
        project_inventory_display(inventory, &DocumentDisplayUnits::default())
    }

    pub(super) fn project_inventory_display(
        inventory: &DesignInventory,
        display: &DocumentDisplayUnits,
    ) -> super::ParameterProjection {
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
            .expect("empty fixture view");
        let mut admitted_entities = 0;
        project_parameters(
            &ctx,
            inventory,
            &document_scopes(&[("ratio", 3)]),
            display,
            &Tolerances::default(),
            &mut admitted_entities,
        )
        .expect("fixture projects")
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
        assert_eq!(parameter.formula.text, "");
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

    const DOCUMENT_TABLE_INDEX: u32 = 9;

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
            &Tolerances::default(),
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

    fn render_graph(
        policy: &DecodePolicy,
        kinds: Vec<PmDcExpressionKind>,
        root: u32,
    ) -> Result<Option<super::Formula>, CodecError> {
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
            ExpressionShape::Text(length) => renderer
                .emit(token.as_str(), root, length)
                .map(|(formula, _)| Some(formula)),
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
        assert_eq!(result.text, "(x) + (x)");
        assert_eq!(result.references.len(), 2);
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

    fn value_one() -> PmDcExpressionKind {
        PmDcExpressionKind::Value {
            value: real(1.0),
            value_type: 0,
            state: 0,
        }
    }

    fn formula_node(index: u32) -> PmDcReference {
        reference(3 + index, false)
    }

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
            expressions,
            units: vec![base, unit],
            ..DesignInventory::default()
        }
    }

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
            &Tolerances::default(),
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
        assert_eq!(projection.reads.len(), 2);
        assert_eq!(projection.reads[0].name, "p0");
        assert_eq!(projection.reads[1].formula.text, "");
        let widest = (0..13).fold("1".to_owned(), |text, _| format!("({text}) + ({text})"));
        assert_eq!(projection.reads[0].formula.text, widest);
        assert!(widest.len() <= MAX_EXPRESSION_TEXT_BYTES);
        assert!(2 * widest.len() + "() + ()".len() > MAX_EXPRESSION_TEXT_BYTES);
        assert!(bounded_expression_loss(0).is_none());
        let loss =
            bounded_expression_loss(projection.bounded).expect("a bounded record is reported");
        assert_eq!(
            loss.code,
            InventorLossCode::ParameterExpressionBounded.kind()
        );
    }

    #[test]
    fn a_formula_without_text_keeps_the_stored_value_of_its_parameter() {
        let negate = |node| PmDcExpressionKind::Unary {
            operation: PmDcUnaryOperation::Negate,
            operand: formula_node(node),
        };
        let deep = std::iter::once(value_one())
            .chain((0..6).map(negate))
            .collect::<Vec<_>>();
        let open = vec![
            value_one(),
            PmDcExpressionKind::ParameterReference {
                operand: reference(0, false),
            },
        ];
        let cycle = vec![value_one(), negate(2), negate(1)];
        let wide = doubling_chain(14);
        let mut policy = DecodePolicy::service();
        policy.limits.max_recursion_depth = 5;
        for (name, policy, kinds, counts) in [
            ("deep", &policy, deep, (0, 1)),
            ("open", &policy, open, (1, 0)),
            ("cycle", &policy, cycle, (1, 0)),
            ("wide", &DecodePolicy::service(), wide, (0, 1)),
        ] {
            let last = u32::try_from(kinds.len() - 1).expect("small fixture");
            let mut inventory = formula_inventory(kinds, &[formula_node(0), formula_node(0)]);
            inventory.parameters[0].edit(|parameter| {
                parameter.formula = formula_node(last);
                parameter.model_value = real(2.5);
            });
            let projection = project(policy, &inventory).unwrap_or_else(|error| {
                panic!("the {name} formula stops the whole projection: {error}")
            });
            assert_eq!(
                (projection.unresolved, projection.bounded),
                counts,
                "{name}"
            );
            let [unread, read] = projection.reads.as_slice() else {
                panic!("{name}: {} parameter(s)", projection.reads.len());
            };
            assert_eq!(unread.name, "p0");
            assert_eq!(unread.formula.text, "");
            assert_eq!(unread.value(), Some(ParameterValue::Real(real(2.5))));
            assert_eq!(read.formula.text, "1");
        }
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
        assert_eq!(projection.reads.len(), OPEN_SHARERS + CLOSED_SHARERS);
        let expected = (0..12).fold("1".to_owned(), |text, _| format!("({text}) + ({text})"));
        assert_eq!(expected.len(), (8 << 12) - 7);
        let (open, closed) = projection.reads.split_at(OPEN_SHARERS);
        assert!(open
            .iter()
            .all(|parameter| parameter.formula.text.is_empty()));
        assert!(closed.iter().all(|parameter| {
            parameter.formula.text == expected && parameter.formula.references.is_empty()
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

    fn neutral_text(parameter: &super::ReadParameter) -> String {
        let tree = parameter.formula.tree.as_ref().expect("neutral tree");
        cadmpeg_ir::design::expr::print(tree)
            .expect("canonical text")
            .text
    }

    #[test]
    fn a_formula_binds_two_parameters_of_one_name_by_record() {
        let operand = |record| PmDcExpressionKind::ParameterReference {
            operand: reference(record, true),
        };
        let kinds = vec![
            leaf(6.0),
            operand(7),
            operand(8),
            PmDcExpressionKind::Binary {
                operation: PmDcBinaryOperation::Subtract,
                left: formula_node(1),
                right: formula_node(2),
            },
        ];
        let mut inventory =
            formula_inventory(kinds, &[formula_node(0), formula_node(0), formula_node(3)]);
        for parameter in &mut inventory.parameters[..2] {
            parameter.edit(|parameter| parameter.name = "width".into());
        }
        inventory.parameters[2].edit(|parameter| {
            parameter.nominal_value = real(0.0);
            parameter.model_value = real(0.0);
        });
        let projection = project(&DecodePolicy::service(), &inventory).expect("projection");
        let [first, second, formula] = projection.reads.as_slice() else {
            panic!("three parameters");
        };
        assert_eq!(formula.formula.text, "(width) - (width)");
        assert_eq!(
            formula.formula.references,
            [(1..6, first.id.clone()), (11..16, second.id.clone())]
        );
        assert_eq!(neutral_text(formula), "$0 - $1");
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
        assert_eq!(projection.reads[0].formula.text, "4");
        assert!(projection.reads[0].formula.references.is_empty());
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
        assert_eq!(projection.reads[0].formula.text, "2");
    }

    #[test]
    fn cyclic_expression_leaves_valid_parameter_projected() {
        let kinds = vec![
            leaf(6.0),
            PmDcExpressionKind::Unary {
                operation: PmDcUnaryOperation::Parentheses,
                operand: formula_node(1),
            },
        ];
        let inventory = formula_inventory(kinds, &[formula_node(0), formula_node(1)]);
        let projection = project(&DecodePolicy::service(), &inventory)
            .expect("one cyclic formula must not abort the entire decode");
        assert_eq!(projection.reads.len(), 2);
        assert_eq!(projection.reads[0].name, "p0");
        assert!(projection.reads[1].formula.text.is_empty());
        assert_eq!(projection.unresolved, 1);
    }

    fn placeholder_projection(
        delegated_secondary: bool,
        flags: u32,
        kinds: Vec<PmDcExpressionKind>,
        root: PmDcReference,
        stored: f64,
    ) -> super::ParameterProjection {
        let mut inventory = stored_formula_inventory(kinds, root, stored);
        inventory.parameters[0].edit(|parameter| {
            parameter.header.flags = flags;
        });
        let named = inventory
            .parameters
            .iter()
            .map(|parameter| super::scope::PmDcNamedReference {
                name: parameter.name.clone(),
                reference: reference(parameter.identity.record_ordinal + 1, true),
            })
            .collect::<Vec<_>>();
        let scopes = if delegated_secondary {
            super::ParameterScopes::delegated_secondary_table(
                "segment",
                DOCUMENT_TABLE_INDEX - 1,
                &named,
            )
        } else {
            super::ParameterScopes::document_table("segment", DOCUMENT_TABLE_INDEX - 1, &named)
        };
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
            .expect("synthetic context");
        let mut admitted_entities = 0;
        project_parameters(
            &ctx,
            &inventory,
            &scopes,
            &inventory.display_units,
            &Tolerances::default(),
            &mut admitted_entities,
        )
        .expect("projection")
    }

    #[test]
    fn secondary_placeholder_literal_uses_model_value_without_mismatch() {
        for cached in [0.0, 0.75] {
            let kinds = vec![PmDcExpressionKind::Value {
                value: real(cached),
                value_type: u16::MAX,
                state: 0,
            }];
            let projection = placeholder_projection(true, 0x24200, kinds, formula_node(0), 4.0);
            assert_eq!(projection.formula_mismatches, 0);
            assert_eq!(projection.reads.len(), 1);
            assert_eq!(projection.reads[0].formula.text, "4");
            assert!(projection.reads[0].formula.references.is_empty());
            assert_eq!(projection.reads[0].number, Some(real(4.0)));
        }
    }

    #[test]
    fn non_placeholder_literals_and_formulas_still_report_mismatch() {
        let untyped = || {
            vec![PmDcExpressionKind::Value {
                value: real(0.0),
                value_type: u16::MAX,
                state: 0,
            }]
        };
        let typed = vec![PmDcExpressionKind::Value {
            value: real(0.0),
            value_type: 0,
            state: 0,
        }];
        let compound = vec![
            PmDcExpressionKind::Value {
                value: real(1.0),
                value_type: u16::MAX,
                state: 0,
            },
            PmDcExpressionKind::Value {
                value: real(2.0),
                value_type: u16::MAX,
                state: 0,
            },
            PmDcExpressionKind::Binary {
                operation: PmDcBinaryOperation::Add,
                left: formula_node(0),
                right: formula_node(1),
            },
        ];

        // Primary table with untyped value.
        assert_eq!(
            placeholder_projection(false, 0x24200, untyped(), formula_node(0), 4.0)
                .formula_mismatches,
            1
        );
        // Delegated secondary table with independent flag set.
        assert_eq!(
            placeholder_projection(true, 0x34200, untyped(), formula_node(0), 4.0)
                .formula_mismatches,
            1
        );
        // Delegated secondary table with typed literal.
        assert_eq!(
            placeholder_projection(true, 0x24200, typed, formula_node(0), 4.0).formula_mismatches,
            1
        );
        // Delegated secondary table with compound expression.
        assert_eq!(
            placeholder_projection(true, 0x24200, compound, formula_node(2), 4.0)
                .formula_mismatches,
            1
        );
    }

    #[test]
    fn compound_force_unit_resolves_for_both_orders_and_aliases_and_rejects_bad_forms() {
        use super::{
            neutral_unit, record_index, resolve_unit, EXPRESSION_NEGATE_TYPE,
            EXPRESSION_VALUE_TYPE, FORCE_ALIAS_TYPES, FORCE_SCALE_TO_INTERNAL, FORCE_SYMBOL,
            KILOGRAM_TYPE, METRE_TYPE, PARAMETER_FULL_TYPE, SECOND_TYPE, UNIT_TYPE,
        };
        use cadmpeg_ir::ids::IdentityKey;
        let make_base = |ordinal: u32, type_id: [u8; 16], dim, sym: &str, scale, mag, fac| {
            Located::new(
                PmDcUnitPayload {
                    save_version_major: 17,
                    header_value: 0,
                    header_id: 0,
                    kind: PmDcUnitKind::Base {
                        dimension: dim,
                        symbol: sym.into(),
                        scale_to_internal: real(scale),
                        magnitude: real(mag),
                        factor: real(fac),
                    },
                },
                crate::record_identity::RecordTypeId::from_bytes(type_id),
                IdentityKey::try_new("segment").expect("token"),
                ordinal,
            )
        };
        let make_def =
            |ordinal: u32, nums: Vec<PmDcReference>, dens: Vec<PmDcReference>, derived| {
                Located::new(
                    PmDcUnitPayload {
                        save_version_major: 17,
                        header_value: 0,
                        header_id: 0,
                        kind: PmDcUnitKind::Definition {
                            numerators: PmDcPairedReferenceList::new(
                                (!nums.is_empty()).then_some([0, 0]),
                                nums,
                            )
                            .expect("nums"),
                            denominators: PmDcPairedReferenceList::new(
                                (!dens.is_empty()).then_some([0, 0]),
                                dens,
                            )
                            .expect("dens"),
                            visible: true,
                            derived,
                        },
                    },
                    crate::record_identity::RecordTypeId::from_bytes(UNIT_TYPE),
                    IdentityKey::try_new("segment").expect("token"),
                    ordinal,
                )
            };
        let token = IdentityKey::try_new("segment").expect("token");
        let build = |flip_num: bool,
                     alias: [u8; 16],
                     mags: [f64; 3],
                     has_derived: bool,
                     model_val: f64,
                     negate: bool| {
            let [kg_mag, m_mag, s_mag] = mags;
            let kg = make_base(
                0,
                KILOGRAM_TYPE,
                PmDcUnitDimension::Mass,
                "kg",
                1.0,
                kg_mag,
                1.0,
            );
            let m = make_base(
                1,
                METRE_TYPE,
                PmDcUnitDimension::Length,
                "m",
                100.0,
                m_mag,
                1.0,
            );
            let s0 = make_base(
                2,
                SECOND_TYPE,
                PmDcUnitDimension::Time,
                "s",
                1.0,
                s_mag,
                1.0,
            );
            let s1 = make_base(
                3,
                SECOND_TYPE,
                PmDcUnitDimension::Time,
                "s",
                1.0,
                s_mag,
                1.0,
            );
            let al = make_base(
                4,
                alias,
                PmDcUnitDimension::Force,
                FORCE_SYMBOL,
                FORCE_SCALE_TO_INTERNAL,
                1.0,
                1.0,
            );
            let der_def = make_def(5, vec![reference(5, false)], vec![], reference(0, false));
            let nums = if flip_num {
                vec![reference(2, false), reference(1, false)]
            } else {
                vec![reference(1, false), reference(2, false)]
            };
            let compound = make_def(
                6,
                nums,
                vec![reference(3, false), reference(4, false)],
                reference(if has_derived { 6 } else { 0 }, false),
            );
            let mut exprs = vec![Located::new(
                PmDcExpressionPayload {
                    save_version_major: 17,
                    header_value: 0,
                    header_id: 0,
                    unit: reference(6, false),
                    kind: PmDcExpressionKind::Value {
                        value: real(model_val.abs()),
                        value_type: 0,
                        state: 0,
                    },
                },
                crate::record_identity::RecordTypeId::from_bytes(EXPRESSION_VALUE_TYPE),
                token.clone(),
                0,
            )];
            let formula_ref = if negate {
                exprs.push(Located::new(
                    PmDcExpressionPayload {
                        save_version_major: 17,
                        header_value: 0,
                        header_id: 0,
                        unit: reference(6, false),
                        kind: PmDcExpressionKind::Unary {
                            operation: PmDcUnaryOperation::Negate,
                            operand: reference(1, false),
                        },
                    },
                    crate::record_identity::RecordTypeId::from_bytes(EXPRESSION_NEGATE_TYPE),
                    token.clone(),
                    1,
                ));
                reference(2, false)
            } else {
                reference(1, false)
            };
            let param = Located::new(
                PmDcParameterPayload {
                    save_version_major: 17,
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
                    name: "sa_0".into(),
                    name_value: 0,
                    unit: reference(7, false),
                    formula: formula_ref,
                    nominal_value: real(model_val),
                    model_value: real(model_val),
                    tolerance: 0,
                    terminal_value: -1,
                },
                crate::record_identity::RecordTypeId::from_bytes(PARAMETER_FULL_TYPE),
                token.clone(),
                0,
            );
            let arena = DecodeArena::new();
            let (ctx, _) =
                DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("ctx");
            let mut admitted = 0;
            let inv = DesignInventory {
                parameters: vec![param],
                expressions: exprs,
                units: vec![kg, m, s0, s1, al, der_def, compound],
                ..DesignInventory::default()
            };
            project_parameters(
                &ctx,
                &inv,
                &document_scopes(&[("sa_0", 0)]),
                &DocumentDisplayUnits::default(),
                &Tolerances::default(),
                &mut admitted,
            )
            .expect("project")
        };

        for flip in [false, true] {
            for alias in FORCE_ALIAS_TYPES {
                let p = build(flip, alias, [1000.0, 1.0, 1.0], true, -850_000.0, true);
                assert_eq!(p.unresolved, 0);
                assert_eq!(p.formula_mismatches, 0);
                assert_eq!(p.display_assumed, (0, 0));
                assert_eq!(p.reads.len(), 1);
                assert_eq!(p.reads[0].dimension, PmDcUnitDimension::Force);
                assert_eq!(p.reads[0].number, Some(real(-8_500_000.0)));
                assert_eq!(p.reads[0].symbol.as_deref(), Some(FORCE_SYMBOL));
                assert_eq!(p.reads[0].formula.text, "-(8500 kg*m/s^2)");
                assert!(neutral_unit(FORCE_SYMBOL).is_some());
            }
        }
        // Negative cases: wrong magnitudes, missing derived, unknown alias.
        assert_eq!(
            build(
                false,
                FORCE_ALIAS_TYPES[0],
                [1.0, 1.0, 1.0],
                true,
                100.0,
                false
            )
            .unresolved,
            1
        );
        assert_eq!(
            build(
                false,
                FORCE_ALIAS_TYPES[0],
                [1000.0, 0.001, 1.0],
                true,
                100.0,
                false
            )
            .unresolved,
            1
        );
        assert_eq!(
            build(
                false,
                FORCE_ALIAS_TYPES[0],
                [1000.0, 1.0, 60.0],
                true,
                100.0,
                false
            )
            .unresolved,
            1
        );
        assert_eq!(
            build(
                false,
                FORCE_ALIAS_TYPES[0],
                [1000.0, 1.0, 1.0],
                false,
                100.0,
                false
            )
            .unresolved,
            1
        );
        assert_eq!(
            build(false, [0x99; 16], [1000.0, 1.0, 1.0], true, 100.0, false).unresolved,
            1
        );
        // Standalone mass/time definitions must not resolve.
        let kg = make_base(
            0,
            KILOGRAM_TYPE,
            PmDcUnitDimension::Mass,
            "kg",
            1.0,
            1000.0,
            1.0,
        );
        let kg_def = make_def(1, vec![reference(1, false)], vec![], reference(0, false));
        let list = [kg, kg_def];
        let map = record_index(&list);
        assert!(resolve_unit("segment", 2, &map).is_none());
        let s = make_base(0, SECOND_TYPE, PmDcUnitDimension::Time, "s", 1.0, 1.0, 1.0);
        let s_def = make_def(1, vec![reference(1, false)], vec![], reference(0, false));
        let slist = [s, s_def];
        let smap = record_index(&slist);
        assert!(resolve_unit("segment", 2, &smap).is_none());
    }

    mod display_units;
}
