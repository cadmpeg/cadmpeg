// SPDX-License-Identifier: Apache-2.0
//! Family identity, metadata, parameter definitions, formula AST translation,
//! type tables (`FamilyTypeTable`), and family dimension constraint manager
//! (`FamDimConstrMgrImpl`).

use std::collections::BTreeSet;

use cadmpeg_ir::design::dimension::{ParameterRef, RefTarget};
use cadmpeg_ir::design::expr::{
    AddOp, BinaryOp, Expression, ExpressionDialect, Function, MulOp, Node, UnaryOp,
};
use cadmpeg_ir::design::units::{Quantity, Unit, UnitSymbol, ValueKind};
use cadmpeg_ir::scalar::FiniteReal;

use crate::ids::{self, DocKey};
use crate::reader::{GraphObject, ObjectGraph};
use crate::space;
use crate::value::FieldValue;

/// Built-in parameter id for a form's stored visibility (`IS_VISIBLE_PARAM`).
pub(super) const BUILTIN_VISIBLE_PARAM: i64 = -1_006_205;

/// Built-in parameter ids for extrusion extent bounds along the sketch normal.
pub(super) const BUILTIN_EXTRUSION_START: i64 = -1_001_800;
pub(super) const BUILTIN_EXTRUSION_END: i64 = -1_001_801;

/// Built-in parameter ids for revolution start and end angles (radians).
pub(super) const BUILTIN_REVOLUTION_START_ANGLE: i64 = -1_001_802;
pub(super) const BUILTIN_REVOLUTION_END_ANGLE: i64 = -1_001_803;

/// Built-in parameter ids for blend profile offsets along sketch plane normals.
pub(super) const BUILTIN_BLEND_FIRST_OFFSET: i64 = -1_001_804;
pub(super) const BUILTIN_BLEND_SECOND_OFFSET: i64 = -1_001_805;

/// Known value kinds for built-in family parameter IDs lacking a `ParamDef`.
pub(super) fn builtin_param_kind(id: i64) -> Option<ValueKind> {
    match id {
        -1_001_300 | -1_001_301 | -1_001_302 | -1_001_304 | -1_001_305 | -1_001_800
        | -1_001_801 | -1_001_804 | -1_001_805 => Some(ValueKind::Quantity(Quantity::LENGTH)),
        -1_001_802 | -1_001_803 => Some(ValueKind::Quantity(Quantity::ANGLE)),
        -1_006_205 => Some(ValueKind::Boolean),
        -1_001_206 | -1_001_207 | -1_001_211 | -1_001_006 | -1_001_390 | -1_010_108 => {
            Some(ValueKind::Text)
        }
        _ => None,
    }
}

/// Built-in parameter ids commonly referenced in family types and formulas.
pub(super) fn builtin_param_name(id: i64) -> Option<&'static str> {
    match id {
        BUILTIN_EXTRUSION_START => Some("ExtrusionStart"),
        BUILTIN_EXTRUSION_END => Some("ExtrusionEnd"),
        BUILTIN_REVOLUTION_START_ANGLE => Some("RevolutionStartAngle"),
        BUILTIN_REVOLUTION_END_ANGLE => Some("RevolutionEndAngle"),
        BUILTIN_BLEND_FIRST_OFFSET => Some("BlendFirstOffset"),
        BUILTIN_BLEND_SECOND_OFFSET => Some("BlendSecondOffset"),
        BUILTIN_VISIBLE_PARAM => Some("Visible"),
        -1_001_300 => Some("Height"),
        -1_001_301 => Some("Width"),
        -1_001_302 => Some("Thickness"),
        -1_001_304 => Some("RoughHeight"),
        -1_001_305 => Some("RoughWidth"),
        -1_001_206 => Some("FireRating"),
        -1_001_207 => Some("AssemblyCode"),
        -1_001_211 => Some("Description"),
        -1_001_006 => Some("TypeComments"),
        -1_001_390 => Some("Keynote"),
        -1_010_108 => Some("Manufacturer"),
        _ => None,
    }
}

/// Host-behavior classification derived from a family's serialized flags.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum FamilyHosting {
    #[default]
    Unhosted,
    CurtainPanel,
    HostBased,
    WorkPlaneBased,
}

/// Family-level metadata parsed from the document's owning `Family` record.
#[derive(Debug, Clone, Default)]
pub(crate) struct FamilyMetadata {
    pub(crate) element_id: u64,
    pub(crate) name: Option<String>,
    pub(crate) omni_class_code: Option<String>,
    pub(crate) is_in_place: bool,
    pub(crate) is_shared: bool,
    pub(crate) hosting: FamilyHosting,
    pub(crate) has_types_from_catalog: bool,
    pub(crate) family_params: Vec<FamilyParamSlot>,
    pub(crate) current_type_index: Option<i64>,
    pub(crate) types: Vec<FamilyTypeRecord>,
}

impl FamilyMetadata {
    /// Returns a compact host-behavior label derived from the family flags.
    pub(crate) const fn hosting_label(&self) -> &'static str {
        match self.hosting {
            FamilyHosting::WorkPlaneBased => "work_plane_based",
            FamilyHosting::HostBased => "host_based",
            FamilyHosting::CurtainPanel => "curtain_panel",
            FamilyHosting::Unhosted => "unhosted",
        }
    }
}

/// One parameter definition (`ParamElemFamily` or `SharedParameterElement`).
#[derive(Debug, Clone, Default)]
pub(crate) struct FamilyParamDef {
    pub(crate) id: i64,
    pub(crate) caption: Option<String>,
    pub(crate) def_class: String,
    pub(crate) spec_type_id: Option<String>,
    pub(crate) legacy_unit_type: Option<i64>,
    pub(crate) shared_guid: Option<[u8; 16]>,
    pub(crate) is_instance: bool,
    pub(crate) is_shared: bool,
    pub(crate) storage_type: ParamStorageType,
}

/// Storage slot type for a family parameter value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum ParamStorageType {
    Double,
    Integer,
    Boolean,
    String,
    ElementId,
    #[default]
    Unknown,
}

impl FamilyParamDef {
    /// Returns `true` when `spec` names a Revit length-dimensioned Forge spec.
    fn is_length_spec(spec: &str) -> bool {
        spec.contains(":length-")
            || spec.contains(":pipeSize-")
            || spec.contains(":ductSize-")
            || spec.contains(":conduitSize-")
            || spec.contains(":cableTraySize-")
            || spec.contains(":barDiameter-")
            || spec.contains(":reinforcementLength-")
            || spec.contains(":sectionDimension-")
            || spec.contains(":distance-")
            || spec.contains(":thickness-")
    }

    /// Maps the parameter definition to a CADIR [`ValueKind`], when established.
    pub(crate) fn value_kind(&self) -> Option<ValueKind> {
        if let Some(spec) = self.spec_type_id.as_deref() {
            if Self::is_length_spec(spec) {
                return Some(ValueKind::Quantity(Quantity::LENGTH));
            }
            if spec.contains(":angle-") {
                return Some(ValueKind::Quantity(Quantity::ANGLE));
            }
            if spec.contains(":area-") {
                return Some(ValueKind::Quantity(Quantity::AREA));
            }
            if spec.contains(":number-") {
                return Some(ValueKind::Quantity(Quantity::REAL));
            }
            if spec.contains(":yesNo-")
                || spec.contains(":boolean-")
                || spec.contains(":spec.bool-")
            {
                return Some(ValueKind::Boolean);
            }
            if spec.contains(":int-") || spec.contains(":integer-") || spec.contains(":spec.int64-")
            {
                return Some(ValueKind::Integer);
            }
            if spec.contains(":string")
                || spec.contains(":text")
                || spec.contains(":url")
                || spec.contains(":spec.string-")
            {
                return Some(ValueKind::Text);
            }
        }
        match self.storage_type {
            ParamStorageType::Double => {
                if self.spec_type_id.is_none() && self.legacy_unit_type == Some(0) {
                    Some(ValueKind::Quantity(Quantity::LENGTH))
                } else {
                    Some(ValueKind::Quantity(Quantity::REAL))
                }
            }
            ParamStorageType::Integer => Some(ValueKind::Integer),
            ParamStorageType::Boolean => Some(ValueKind::Boolean),
            ParamStorageType::String | ParamStorageType::ElementId => Some(ValueKind::Text),
            ParamStorageType::Unknown => None,
        }
    }

    /// Returns `true` when double values for this parameter are stored in feet.
    pub(crate) fn is_length(&self) -> bool {
        if let Some(spec) = self.spec_type_id.as_deref() {
            return Self::is_length_spec(spec);
        }
        self.def_class == "ParamDefValue" && self.legacy_unit_type == Some(0)
    }

    /// Returns `true` when double values for this parameter are stored in square feet.
    pub(crate) fn is_area(&self) -> bool {
        self.spec_type_id
            .as_deref()
            .is_some_and(|s| s.contains(":area-"))
    }
}

/// Decoded typed value inside a `FamilyParams` slot.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SlotValue {
    Double(f64),
    Integer(i64),
    Boolean(bool),
    Text(String),
    ElementId(i64),
    Unresolved,
}

/// Decoded Revit formula AST stored under `FamilyParams.m_oExpression`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum FormulaAst {
    Number {
        value: f64,
        spec_type_id: Option<String>,
    },
    Text(String),
    Param(i64),
    CalculatedParam {
        param_id: i64,
        calc_param_id: i64,
    },
    Paren(Box<FormulaAst>),
    Unary {
        op: i64,
        operand: Box<FormulaAst>,
    },
    Binary {
        op: i64,
        left: Box<FormulaAst>,
        right: Box<FormulaAst>,
    },
    Function {
        code: i64,
        args: Vec<FormulaAst>,
    },
    Unsupported(String),
}

impl FormulaAst {
    /// Translates a verified Revit formula AST into a CADIR [`Expression`].
    ///
    /// Verified operator codes:
    /// - Binary: `1` (`+`), `2` (`-`), `3` (`*`), `4` (`/`), `5` (`^`),
    ///   `6` (`=`), `7` (`>`), `8` (`<`).
    /// - Unary: `1` (negate).
    /// - Functions: `1` (`sin`), `2` (`cos`), `3` (`tan`), `9` (`sqrt`),
    ///   `10` (`if`), `12` (`and`), `13` (`not`), `14` (`abs`).
    ///
    /// Returns `Expression::Source` for constructs with no neutral equivalent
    /// (for example `size_lookup`, code `21`) or unknown codes.
    pub(crate) fn to_cadir_expression(&self, doc: DocKey, has_unknown_fn: &mut bool) -> Expression {
        let mut refs = BTreeSet::new();
        match self.to_node(doc, &mut refs) {
            Some(node) => Expression::Neutral(cadmpeg_ir::design::expr::Neutral(node)),
            None => {
                *has_unknown_fn = true;
                let text = self.to_source_text();
                let unplaced: Vec<ParameterRef> =
                    refs.into_iter().map(|id| param_ref(doc, id)).collect();
                Expression::source(
                    ExpressionDialect::Native(cadmpeg_core::nonblank_const!("rvt")),
                    &text,
                    Vec::new(),
                    unplaced,
                )
            }
        }
    }

    fn to_node(
        &self,
        doc: DocKey,
        refs: &mut BTreeSet<i64>,
    ) -> Option<Node<cadmpeg_ir::design::dimension::ParameterRef>> {
        match self {
            Self::Number {
                value,
                spec_type_id,
            } => {
                if !value.is_finite() {
                    return None;
                }
                let (scaled, unit) = match spec_type_id.as_deref() {
                    Some(spec) if spec.contains(":length-") => {
                        (space::feet_to_mm(*value), Unit::from(UnitSymbol::Mm))
                    }
                    Some(spec) if spec.contains(":angle-") => (*value, Unit::from(UnitSymbol::Rad)),
                    _ => (*value, Unit::default()),
                };
                Node::literal(scaled, unit)
            }
            Self::Text(text) => Some(Node::Text(text.clone())),
            Self::Param(id) => {
                refs.insert(*id);
                Some(Node::Reference(param_ref(doc, *id)))
            }
            Self::CalculatedParam { .. } | Self::Unsupported(_) => None,
            Self::Paren(inner) => inner.to_node(doc, refs),
            Self::Unary { op, operand } => {
                let child = operand.to_node(doc, refs)?;
                match op {
                    1 => Some(Node::Unary {
                        op: UnaryOp::Negate,
                        operand: Box::new(child),
                    }),
                    _ => None,
                }
            }
            Self::Binary { op, left, right } => {
                let lhs = left.to_node(doc, refs)?;
                let rhs = right.to_node(doc, refs)?;
                match op {
                    1 => Some(Node::add(lhs, AddOp::Add, rhs)),
                    2 => Some(Node::add(lhs, AddOp::Subtract, rhs)),
                    3 => Some(Node::mul(lhs, MulOp::Multiply, rhs)),
                    4 => Some(Node::mul(lhs, MulOp::Divide, rhs)),
                    5 => Some(Node::binary(BinaryOp::Power, lhs, rhs)),
                    6 => Some(Node::binary(BinaryOp::Equal, lhs, rhs)),
                    7 => Some(Node::binary(BinaryOp::Greater, lhs, rhs)),
                    8 => Some(Node::binary(BinaryOp::Less, lhs, rhs)),
                    _ => None,
                }
            }
            Self::Function { code, args } => match (code, args.as_slice()) {
                (1, [a]) => Some(Node::Call {
                    function: Function::Sin,
                    args: vec![a.to_node(doc, refs)?],
                }),
                (2, [a]) => Some(Node::Call {
                    function: Function::Cos,
                    args: vec![a.to_node(doc, refs)?],
                }),
                (3, [a]) => Some(Node::Call {
                    function: Function::Tan,
                    args: vec![a.to_node(doc, refs)?],
                }),
                (9, [a]) => Some(Node::Call {
                    function: Function::Sqrt,
                    args: vec![a.to_node(doc, refs)?],
                }),
                (10, [cond, then_expr, else_expr]) => Some(Node::branch(
                    cond.to_node(doc, refs)?,
                    then_expr.to_node(doc, refs)?,
                    else_expr.to_node(doc, refs)?,
                )),
                (12, items) if items.len() >= 2 => {
                    let mut iter = items.iter();
                    let mut acc = iter.next()?.to_node(doc, refs)?;
                    for item in iter {
                        acc = Node::and(acc, item.to_node(doc, refs)?);
                    }
                    Some(acc)
                }
                (13, [a]) => Some(Node::Unary {
                    op: UnaryOp::Not,
                    operand: Box::new(a.to_node(doc, refs)?),
                }),
                (14, [a]) => Some(Node::Call {
                    function: Function::Abs,
                    args: vec![a.to_node(doc, refs)?],
                }),
                _ => {
                    for arg in args {
                        // discarded-value: walk arguments solely to populate referenced parameter ids in `refs`
                        let _ = arg.to_node(doc, refs);
                    }
                    None
                }
            },
        }
    }

    pub(crate) fn to_source_text(&self) -> String {
        match self {
            Self::Number { value, .. } => format!("{value}"),
            Self::Text(text) => format!("\"{}\"", text.replace('"', "\\\"")),
            Self::Param(id) => format!("p({id})"),
            Self::CalculatedParam {
                param_id,
                calc_param_id,
            } => format!("calc({param_id},{calc_param_id})"),
            Self::Paren(inner) => format!("({})", inner.to_source_text()),
            Self::Unary { op, operand } => format!("un{op}({})", operand.to_source_text()),
            Self::Binary { op, left, right } => {
                let sym = match op {
                    1 => "+",
                    2 => "-",
                    3 => "*",
                    4 => "/",
                    5 => "^",
                    6 => "=",
                    7 => ">",
                    8 => "<",
                    other => {
                        return format!(
                            "op{other}({}, {})",
                            left.to_source_text(),
                            right.to_source_text()
                        )
                    }
                };
                format!(
                    "({} {sym} {})",
                    left.to_source_text(),
                    right.to_source_text()
                )
            }
            Self::Function { code, args } => {
                let name = match code {
                    1 => "sin",
                    2 => "cos",
                    3 => "tan",
                    9 => "sqrt",
                    10 => "if",
                    12 => "and",
                    13 => "not",
                    14 => "abs",
                    21 => "size_lookup",
                    other => {
                        return format!(
                            "fn{other}({})",
                            args.iter()
                                .map(Self::to_source_text)
                                .collect::<Vec<_>>()
                                .join(", ")
                        )
                    }
                };
                format!(
                    "{name}({})",
                    args.iter()
                        .map(Self::to_source_text)
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }
            Self::Unsupported(cls) => format!("<{cls}>"),
        }
    }
}

/// One parameter slot in `FamilyParams` or a `FamilyTypeTable` row.
#[derive(Debug, Clone)]
pub(crate) struct FamilyParamSlot {
    pub(crate) param_id: i64,
    pub(crate) raw_double: Option<f64>,
    pub(crate) raw_int: Option<i64>,
    pub(crate) raw_str: Option<String>,
    pub(crate) raw_elem_id: Option<i64>,
    pub(crate) is_instance: bool,
    pub(crate) is_reporting: bool,
    pub(crate) formula: Option<FormulaAst>,
}

impl FamilyParamSlot {
    /// Resolves this slot's value using its definition when known.
    pub(crate) fn resolved_value(&self, def: Option<&FamilyParamDef>) -> SlotValue {
        match def.map(|d| d.storage_type) {
            Some(ParamStorageType::Double) => self
                .raw_double
                .filter(|v| v.is_finite())
                .map_or(SlotValue::Unresolved, SlotValue::Double),
            Some(ParamStorageType::Integer) => self
                .raw_int
                .map_or(SlotValue::Unresolved, SlotValue::Integer),
            Some(ParamStorageType::Boolean) => self
                .raw_int
                .map(|v| v != 0)
                .map_or(SlotValue::Unresolved, SlotValue::Boolean),
            Some(ParamStorageType::String) => self
                .raw_str
                .clone()
                .map_or(SlotValue::Unresolved, SlotValue::Text),
            Some(ParamStorageType::ElementId) => self
                .raw_elem_id
                .map_or(SlotValue::Unresolved, SlotValue::ElementId),
            Some(ParamStorageType::Unknown) | None => {
                if let Some(s) = &self.raw_str {
                    if !s.is_empty() {
                        return SlotValue::Text(s.clone());
                    }
                }
                if let Some(v) = self.raw_double.filter(|v| v.is_finite() && *v != 0.0) {
                    return SlotValue::Double(v);
                }
                if let Some(i) = self.raw_int.filter(|&i| i != 0) {
                    return SlotValue::Integer(i);
                }
                if let Some(eid) = self.raw_elem_id.filter(|&id| id != -1) {
                    return SlotValue::ElementId(eid);
                }
                SlotValue::Unresolved
            }
        }
    }

    /// Converts a resolved double value into canonical units (mm or rad or real).
    pub(crate) fn canonical_number(&self, def: Option<&FamilyParamDef>) -> Option<FiniteReal> {
        let v = self.raw_double.filter(|v| v.is_finite())?;
        let is_len = def.is_some_and(FamilyParamDef::is_length)
            || (def.is_none()
                && builtin_param_kind(self.param_id)
                    == Some(ValueKind::Quantity(Quantity::LENGTH)));
        let scaled = if is_len {
            space::feet_to_mm(v)
        } else if def.is_some_and(FamilyParamDef::is_area) {
            v * space::FEET_TO_MM * space::FEET_TO_MM
        } else {
            v
        };
        FiniteReal::new(scaled)
    }
}

/// One type row from `FamilyTypeTable.m_pairs`.
#[derive(Debug, Clone)]
pub(crate) struct FamilyTypeRecord {
    /// `None` for the lone blank entry of a family with no named types.
    pub(crate) name: Option<String>,
    pub(crate) is_current: bool,
    pub(crate) slots: Vec<FamilyParamSlot>,
}

fn param_ref(doc: DocKey, id: i64) -> ParameterRef {
    ParameterRef::new(RefTarget::Parameter(ids::family_parameter_id(doc, id)))
}

/// Parses a `ParamElemFamily` or `SharedParameterElement` graph.
pub(super) fn parse_param_def(elem_id: u64, graph: &ObjectGraph) -> Option<FamilyParamDef> {
    let root = graph.root()?;
    let def_pair = graph.follow_field(0, "m_pParamDef");
    let def_obj = def_pair.map_or(root, |(_, o)| o);
    let def_class = def_obj.class_name.as_ref().to_owned();
    let storage_type = storage_type_for_class(&def_class);
    let caption = def_obj
        .fields
        .str_field("m_caption")
        .or_else(|| def_obj.fields.str_field("m_name"))
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let spec_type_id = def_obj
        .field("m_specTypeId")
        .and_then(|v| v.get("m_typeId"))
        .and_then(FieldValue::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let legacy_unit_type = def_obj.fields.i64_field("m_unitType");
    let shared_guid = root
        .field("m_guid")
        .or_else(|| def_obj.field("m_guid"))
        .or_else(|| root.field("m_eGUID"))
        .and_then(FieldValue::as_guid_deep);
    let is_shared = root.class_name.as_ref() == "SharedParameterElement"
        || def_class.contains("Shared")
        || shared_guid.is_some();
    Some(FamilyParamDef {
        id: i64::try_from(elem_id).ok()?,
        caption,
        def_class,
        spec_type_id,
        legacy_unit_type,
        shared_guid,
        is_instance: root.fields.bool_field("m_instanceParam").unwrap_or(false),
        is_shared,
        storage_type,
    })
}

fn storage_type_for_class(def_class: &str) -> ParamStorageType {
    match def_class {
        "ParamDefValue" | "ParamDefLength" | "ParamDefDouble" | "ParamDefCurrency"
        | "ParamDefSlope" | "ParamDefAngle" | "ParamDefArea" | "ParamDefVolume" => {
            ParamStorageType::Double
        }
        "ParamDefYesNo" | "ParamDefBool" => ParamStorageType::Boolean,
        "ParamDefInt" | "ParamDefInteger" | "ParamDefEnum" => ParamStorageType::Integer,
        "ParamDefString" | "ParamDefText" | "ParamDefMultilineText" | "ParamDefUrl" => {
            ParamStorageType::String
        }
        "ParamDefElemId"
        | "ParamDefMaterial"
        | "ParamDefFamilyType"
        | "ParamDefFillPattern"
        | "ParamDefImage" => ParamStorageType::ElementId,
        _ => {
            if def_class.contains("YesNo") || def_class.contains("Bool") {
                ParamStorageType::Boolean
            } else if def_class.contains("Int") {
                ParamStorageType::Integer
            } else if def_class.contains("String") || def_class.contains("Text") {
                ParamStorageType::String
            } else if def_class.contains("ElemId")
                || def_class.contains("Material")
                || def_class.contains("FamilyType")
            {
                ParamStorageType::ElementId
            } else if def_class.contains("Value") {
                ParamStorageType::Double
            } else {
                ParamStorageType::Unknown
            }
        }
    }
}

/// Parses the owning `Family` record (metadata, `FamilyTypeTable`, formulas,
/// and `FamDimConstrMgrImpl`).
pub(super) fn parse_family_record(elem_id: u64, graph: &ObjectGraph) -> Option<FamilyMetadata> {
    let root = graph.root()?;
    if root.class_name.as_ref() != "Family" {
        return None;
    }
    let name = root
        .fields
        .str_field("m_name")
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let omni_class_code = root
        .fields
        .str_field("m_omniClassCode")
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    let hosting = if root
        .fields
        .bool_field("m_isWorkPlaneBased")
        .unwrap_or(false)
    {
        FamilyHosting::WorkPlaneBased
    } else if root.fields.bool_field("m_bIsHostBased").unwrap_or(false) {
        FamilyHosting::HostBased
    } else if root.fields.bool_field("m_isCurtainPanel").unwrap_or(false) {
        FamilyHosting::CurtainPanel
    } else {
        FamilyHosting::Unhosted
    };
    let mut meta = FamilyMetadata {
        element_id: elem_id,
        name,
        omni_class_code,
        is_in_place: root.fields.bool_field("m_inPlace").unwrap_or(false),
        is_shared: root.fields.bool_field("m_bShared").unwrap_or(false),
        hosting,
        has_types_from_catalog: root
            .fields
            .bool_field("m_bHasTypesFromCatalog")
            .unwrap_or(false),
        ..FamilyMetadata::default()
    };

    if let Some((fp_idx, fp_obj)) = graph.objects_of_class("FamilyParams").next() {
        meta.family_params = parse_param_slots(graph, fp_idx, fp_obj);
    }

    if let Some((ftt_idx, ftt_obj)) = graph.objects_of_class("FamilyTypeTable").next() {
        let current_idx = ftt_obj.fields.i64_field("m_idx");
        meta.current_type_index = current_idx;
        if let Some(pairs) = ftt_obj.fields.array_field("m_pairs") {
            let has_named = pairs.iter().any(|pair| {
                pair.get("name")
                    .and_then(FieldValue::as_str)
                    .is_some_and(|s| !s.trim().is_empty())
            });
            for (idx, pair) in pairs.iter().enumerate() {
                let raw_name = pair.get("name").and_then(FieldValue::as_str).unwrap_or("");
                let is_named = !raw_name.trim().is_empty();
                if !is_named && has_named {
                    continue;
                }
                let slots = pair
                    .get("params")
                    .and_then(|p| p.get("m_params"))
                    .and_then(FieldValue::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|v| parse_one_slot(graph, ftt_idx, v))
                            .collect()
                    })
                    .unwrap_or_default();
                let is_current = !has_named
                    || current_idx
                        .and_then(|c| usize::try_from(c).ok())
                        .is_some_and(|c| c == idx);
                meta.types.push(FamilyTypeRecord {
                    name: is_named.then(|| raw_name.to_owned()),
                    is_current,
                    slots,
                });
            }
        }
    }

    Some(meta)
}

fn parse_param_slots(
    graph: &ObjectGraph,
    owner_idx: usize,
    obj: &GraphObject,
) -> Vec<FamilyParamSlot> {
    let Some(arr) = obj.fields.array_field("m_params") else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|v| parse_one_slot(graph, owner_idx, v))
        .collect()
}

fn parse_one_slot(
    graph: &ObjectGraph,
    owner_idx: usize,
    val: &FieldValue,
) -> Option<FamilyParamSlot> {
    let obj = val.as_obj()?;
    let param_id = obj.elem_id("m_paramId")?;
    let formula = obj
        .ptr_field("m_oExpression")
        .and_then(|ptr| graph.follow(owner_idx, ptr))
        .and_then(|idx| decode_formula_ast(graph, idx, 0));
    Some(FamilyParamSlot {
        param_id,
        raw_double: obj.f64_field("m_value"),
        raw_int: obj.i64_field("m_int"),
        raw_str: obj.str_field("m_str").map(str::to_owned),
        raw_elem_id: obj.elem_id("m_elemId"),
        is_instance: obj.bool_field("m_instance").unwrap_or(false),
        is_reporting: obj.bool_field("m_reporting").unwrap_or(false),
        formula,
    })
}

// resource-cap: MAX_FORMULA_DEPTH = 2
const MAX_FORMULA_DEPTH: usize = 32;

/// Recursively decodes a Revit formula expression AST object.
pub(super) fn decode_formula_ast(
    graph: &ObjectGraph,
    idx: usize,
    depth: usize,
) -> Option<FormulaAst> {
    if depth > MAX_FORMULA_DEPTH {
        return Some(FormulaAst::Unsupported("depth_limit".to_owned()));
    }
    let obj = graph.objects.get(idx)?;
    match obj.class_name.as_ref() {
        "NumberConstantExpression" => {
            let value = obj.fields.f64_field("m_value")?;
            let spec_type_id = obj
                .field("m_specTypeId")
                .and_then(|v| v.get("m_typeId"))
                .and_then(FieldValue::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            Some(FormulaAst::Number {
                value,
                spec_type_id,
            })
        }
        "StringConstantExpression" => {
            let text = obj.fields.str_field("m_value").unwrap_or("").to_owned();
            Some(FormulaAst::Text(text))
        }
        "ParameterExpression" => {
            let pid = obj.fields.elem_id("m_paramId")?;
            Some(FormulaAst::Param(pid))
        }
        "CalculatedParameterExpression" => {
            let param_id = obj.fields.elem_id("m_paramId")?;
            let calc_param_id = obj.fields.elem_id("m_calcParamId").unwrap_or(-1);
            Some(FormulaAst::CalculatedParam {
                param_id,
                calc_param_id,
            })
        }
        "ParenExpression" => {
            let sub = obj
                .fields
                .ptr_field("m_pSubexpression")
                .and_then(|ptr| graph.follow(idx, ptr))
                .and_then(|tgt| decode_formula_ast(graph, tgt, depth + 1))?;
            Some(FormulaAst::Paren(Box::new(sub)))
        }
        "UnaryOperatorExpression" => {
            let op = obj.fields.i64_field("m_unaryOperator")?;
            let sub = obj
                .fields
                .ptr_field("m_pSubexpression")
                .and_then(|ptr| graph.follow(idx, ptr))
                .and_then(|tgt| decode_formula_ast(graph, tgt, depth + 1))?;
            Some(FormulaAst::Unary {
                op,
                operand: Box::new(sub),
            })
        }
        "BinaryOperatorExpression" => {
            let op = obj.fields.i64_field("m_binaryOperator")?;
            let left = obj
                .fields
                .ptr_field("m_pLeftSubexpression")
                .and_then(|ptr| graph.follow(idx, ptr))
                .and_then(|tgt| decode_formula_ast(graph, tgt, depth + 1))?;
            let right = obj
                .fields
                .ptr_field("m_pRightSubexpression")
                .and_then(|ptr| graph.follow(idx, ptr))
                .and_then(|tgt| decode_formula_ast(graph, tgt, depth + 1))?;
            Some(FormulaAst::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
            })
        }
        "FunctionExpression" => {
            let code = obj.fields.i64_field("m_function")?;
            let mut args = Vec::new();
            if let Some(arr) = obj.fields.array_field("m_subexpressions") {
                for item in arr {
                    if let Some(tgt) = item.as_ptr().and_then(|ptr| graph.follow(idx, ptr)) {
                        if let Some(arg) = decode_formula_ast(graph, tgt, depth + 1) {
                            args.push(arg);
                        }
                    }
                }
            }
            Some(FormulaAst::Function { code, args })
        }
        other => Some(FormulaAst::Unsupported(other.to_owned())),
    }
}
