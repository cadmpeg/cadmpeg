// SPDX-License-Identifier: Apache-2.0
//! Document variables, named dimensions, and formula relations
//! (`docs/formats/solidedge.md` §17).
//!
//! Cluster 0 stores variable names and ownership in the `Name Manager object`
//! (`CLSID_JNameMgr`), values in `Double Value Object` (`CLSID_JDoubleValue`)
//! and `CLSID_JDim` (`JDim Object`), and equations in `Assoc subsystem
//! Standard Relation implementation`.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::text::{number_length, NonBlankString};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::{Dimension, ParameterRef, RefTarget};
use cadmpeg_ir::design::expr::{CanonicalText, Expression, ExpressionDialect, Neutral, Node};
use cadmpeg_ir::design::expr_eval::parameter_expression_matches;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId, SketchId};
use cadmpeg_ir::design::ops::sketch::{Planar, RadialMeasure, SketchConstraint, SketchRelation};
use cadmpeg_ir::design::parameter::{
    dimension_binding, DesignParameter, DimensionBinding, ParameterDefinition, ParameterOwner,
    ParameterValue,
};
use cadmpeg_ir::design::units::{Quantity, Unit, UnitFactor, UnitSymbol, UnitSystem, ValueKind};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{Identity, ProductDefinitionId};
use cadmpeg_ir::physics::{CUBIC_MM_PER_CUBIC_M, SQUARE_MM_PER_SQUARE_M};
use cadmpeg_ir::queries::timeline::Timelines;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;

use crate::dimension::{diameter, parse_jdim_tail};
use crate::feature_list::feature_id;
use crate::layout::{
    assoc_relation_header, assoc_relation_port, double_value_object, jdim_kind_header,
    name_manager_header,
};
use crate::loss::SolidEdgeLossCode;
use crate::psm::{Cluster, TypeTable};
use crate::sketches::{constraint_id, sketch_profile_ids};
use crate::slots::DOUBLE_CLASSES;
use crate::units::MM_PER_M;
use crate::{counted_rows, counted_span, counted_words};

const NAME_MANAGER_CLASSES: [&str; 2] = ["Name Manager object", "CLSID_JNameMgr"];
const ASSOC_RELATION_CLASS: &str = "Assoc subsystem Standard Relation implementation";
const DIMENSION_CLASSES: [&str; 2] = ["CLSID_JDim", "JDim Object"];

const NM_TAG_NONE: u32 = 0;
const NM_TAG_GROUP: u32 = 1;
const NM_TAG_FEATURE: u32 = 2;
const NM_TAG_FEATURE_SUB: u32 = 3;
const NM_TAG_PROFILE_PLANE: u32 = 5;
const NM_PROFILE_PLANE_WORDS: usize = 8;
const NM_MIN_ENTRY_LEN: usize = 8;
const NM_COPY_SUFFIX: char = '_';
const NM_PHYSICAL_PROPERTIES: [&str; 2] =
    ["PhysicalProperties_Density", "PhysicalProperties_Accuracy"];
const NM_SYSTEM_GROUPS: [u32; 4] = [3, 5, 7, 8];
const NM_SHEET_METAL_GROUP: u32 = 4;

const DVO_FLAG_SHADOW: u16 = 0x0100;
const DVO_FLAG_SHEET_NUMERIC: u16 = 0x0200;

const ASSOC_PORT_OUTPUT: u16 = 0x4000;
const ASSOC_PORT_INPUT: u16 = 0x8000;
const ASSOC_AFTER_SIG_LEN: usize = 10;
const ASSOC_PORT_COUNT_OFFSET: usize = 6;

// resource-cap: MAX_NM_ENTRIES = 1
const MAX_NM_ENTRIES: usize = 4096;
// resource-cap: MAX_NM_NAME_UNITS = 1
const MAX_NM_NAME_UNITS: usize = 512;
// resource-cap: MAX_NM_OWNER_REFS = 1
const MAX_NM_OWNER_REFS: usize = 256;
// resource-cap: MAX_ASSOC_PORTS = 1
const MAX_ASSOC_PORTS: usize = 64;
// resource-cap: MAX_ASSOC_SIG_BYTES = 1
const MAX_ASSOC_SIG_BYTES: usize = 256;
// resource-cap: MAX_ASSOC_TEXT_UNITS = 1
const MAX_ASSOC_TEXT_UNITS: usize = 4096;

const SAME_VALUE_TOLERANCE: f64 = 1e-9;

#[derive(Debug, Clone, PartialEq, Eq)]
enum OwnerTag {
    None,
    Unstated,
    Group { group: u32 },
    Feature { refs: Vec<u32> },
    FeatureSub { refs: Vec<u32> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct NameEntry {
    object_id: u32,
    name: String,
    owner: OwnerTag,
}

struct NameTable {
    entries: Vec<NameEntry>,
    unread: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RelationFormula {
    output: u32,
    inputs: Vec<u32>,
    text: String,
}

struct FormulaRecords {
    formulas: BTreeMap<u32, RelationFormula>,
    external_links: BTreeMap<u32, u32>,
}

#[derive(Debug, Clone)]
struct ReadValue {
    kind: Option<ValueKind>,
    value: f64,
    comment: Option<String>,
}

pub(super) struct BoundParam {
    pub(super) id: ParameterId,
    pub(super) kind: Option<ValueKind>,
    pub(super) value: Option<f64>,
}

impl BoundParam {
    fn reference(&self) -> ParameterRef {
        ParameterRef::new(RefTarget::Parameter(self.id.clone()))
    }

    fn holds(&self, stored: f64, quantity: Quantity) -> bool {
        dimension_binding(self.kind.as_ref(), quantity, false) == DimensionBinding::Parameter
            && self.value.is_some_and(|value| same_value(stored, value))
    }
}

struct KeptEntry {
    ordinal: u32,
    entry: NameEntry,
    id: ParameterId,
    read: Option<ReadValue>,
}

mod sketch_dimensions;

pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    cluster: &Cluster<'_>,
    types: &TypeTable,
    definition: &ProductDefinitionId,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let (formulas, external_links) = collect_formulas(ctx, cluster, types, losses);
    let records = FormulaRecords {
        formulas,
        external_links,
    };
    project_named(ctx, cluster, types, definition, &records, ir, losses)?;
    sketch_dimensions::project(ctx, cluster, types, definition, &records, ir, losses)?;
    let scope_sketches = sketch_profiles_in_scope(ir, &features_in_scope(ir, definition));
    let by_oid = bound_parameters(ir, definition);
    let dim_links = by_oid
        .iter()
        .filter_map(|(&member, parameter)| {
            cluster.object_of_classes(types, member, &DIMENSION_CLASSES)?;
            let Some(ValueKind::Quantity(quantity @ (Quantity::LENGTH | Quantity::ANGLE))) =
                parameter.kind
            else {
                return None;
            };
            Some((member, (parameter.id.clone(), quantity, parameter.value?)))
        })
        .collect();
    link_sketch_dimensions(
        &scope_sketches,
        &dim_links,
        &by_oid,
        &records.formulas,
        &records.external_links,
        ir,
        losses,
    );
    Ok(())
}

fn project_named(
    ctx: &DecodeContext<'_>,
    cluster: &Cluster<'_>,
    types: &TypeTable,
    definition: &ProductDefinitionId,
    records: &FormulaRecords,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let Some(manager) = cluster.objects().find(|object| {
        types
            .class_name(object.form, object.flags)
            .is_some_and(|class| NAME_MANAGER_CLASSES.contains(&class))
    }) else {
        return Ok(());
    };
    let NameTable { entries, unread } = parse_name_manager(manager.bytes);
    if let Some(reason) = unread {
        losses.push(SolidEdgeLossCode::ParametersUnread.note(format!(
            "the Name Manager object {:#x} does not read past its first {} entries: {reason}; the \
             later parameters are not transferred",
            manager.id,
            entries.len()
        )));
        if entries.is_empty() {
            return Ok(());
        }
    }
    let FormulaRecords {
        formulas,
        external_links,
    } = records;
    let existing_features = features_in_scope(ir, definition);
    let scope_sketches = sketch_profiles_in_scope(ir, &existing_features);
    let diameters = sketch_diameters(ir, &scope_sketches);
    let kept = filter_entries(ctx, cluster, types, entries, &diameters, losses);
    if kept.is_empty() {
        return Ok(());
    }
    let def_units = ir
        .model
        .product_definitions
        .iter()
        .find(|product| product.id == *definition)
        .and_then(|product| product.units.clone());
    let by_oid: BTreeMap<u32, BoundParam> = kept
        .iter()
        .map(|item| {
            let read = item.read.as_ref();
            let parameter = BoundParam {
                id: item.id.clone(),
                kind: read.and_then(|read| read.kind.clone()),
                value: read
                    .map(|read| read.value)
                    .filter(|value| value.is_finite()),
            };
            (item.entry.object_id, parameter)
        })
        .collect();

    let Some(dialect) = NonBlankString::new("solidedge").map(ExpressionDialect::Native) else {
        return Ok(());
    };
    let mut emitted = false;
    for item in kept {
        ctx.charge_entities(1, "project Solid Edge parameter")?;
        let owner = feature_owner(&item.entry.owner, &existing_features);
        let (kind, value) = match &item.read {
            Some(read) => (
                read.kind.clone(),
                FiniteReal::new(read.value).map(ParameterValue::Number),
            ),
            None => (None, None),
        };
        if let Some(&rel_id) = external_links.get(&item.entry.object_id) {
            losses.push(SolidEdgeLossCode::ParameterExpressionUnread.note(format!(
                "variable object {:#x} is driven by relation object {:#x} with a 0M external link; \
                 the link is not transferred",
                item.entry.object_id, rel_id
            )));
        }
        let expression = match formulas.get(&item.entry.object_id) {
            Some(formula) => {
                build_formula_expression(formula, &by_oid, kind.as_ref(), &dialect, losses)
            }
            None => build_literal_expression(item.read.as_ref(), def_units.as_ref(), &dialect),
        };
        ir.design.parameters.push(DesignParameter {
            owner,
            position: Some(item.ordinal),
            name: NonBlankString::new(item.entry.name),
            kind,
            value,
            comment: item.read.and_then(|read| read.comment),
            ..DesignParameter::new(
                item.id,
                definition.clone(),
                ParameterDefinition::Expression(expression),
            )
        });
        emitted = true;
    }
    if emitted {
        ir.design.parameters.sort_by(|a, b| a.id.cmp(&b.id));
        links::link_feature_inputs(cluster, types, &existing_features, &by_oid, ir, losses);
    }
    Ok(())
}

fn bound_parameters(ir: &CadIr, definition: &ProductDefinitionId) -> BTreeMap<u32, BoundParam> {
    ir.design
        .parameters
        .iter()
        .filter(|parameter| parameter.scope == *definition)
        .filter_map(|parameter| {
            let (_, key) = parameter.id.as_str().rsplit_once('#')?;
            let member = key.parse::<u32>().ok()?;
            if parameter.id != parameter_id(member) {
                return None;
            }
            Some((
                member,
                BoundParam {
                    id: parameter.id.clone(),
                    kind: parameter.kind.clone(),
                    value: match &parameter.value {
                        Some(ParameterValue::Number(value)) => Some(value.get()),
                        _ => None,
                    },
                },
            ))
        })
        .collect()
}

fn features_in_scope(ir: &CadIr, definition: &ProductDefinitionId) -> BTreeSet<FeatureId> {
    let timelines = Timelines::new(&ir.design);
    ir.design
        .scopes
        .iter()
        .filter(|scope| scope.definition == *definition)
        .flat_map(|scope| timelines.of(scope).features)
        .map(|at| at.feature.clone())
        .collect()
}

fn parameter_id(object_id: u32) -> ParameterId {
    ParameterId::from(Identity::compose(
        &cadmpeg_ir::identity_namespace!("solidedge", "design", "parameter"),
        object_id,
    ))
}

fn feature_owner(
    tag: &OwnerTag,
    existing_features: &BTreeSet<FeatureId>,
) -> Option<ParameterOwner> {
    let refs = match tag {
        OwnerTag::Feature { refs, .. } | OwnerTag::FeatureSub { refs, .. } => refs,
        OwnerTag::None | OwnerTag::Unstated | OwnerTag::Group { .. } => return None,
    };
    if refs.len() != 1 {
        return None;
    }
    let id = feature_id(refs[0]);
    existing_features
        .contains(&id)
        .then_some(ParameterOwner::Feature(id))
}

fn filter_entries(
    ctx: &DecodeContext<'_>,
    cluster: &Cluster<'_>,
    types: &TypeTable,
    entries: Vec<NameEntry>,
    diameters: &BTreeMap<u32, f64>,
    losses: &mut Vec<LossNote>,
) -> Vec<KeptEntry> {
    let copies = unstated_copies(cluster, &entries);
    let mut seen_names = BTreeSet::new();
    let mut kept = Vec::new();
    let mut assumed_diameters = Vec::new();
    let mut assumed_doubles = Vec::new();
    for (index, entry) in entries.into_iter().enumerate() {
        let Ok(ordinal) = u32::try_from(index) else {
            break;
        };
        if let OwnerTag::Group { group, .. } = entry.owner {
            if NM_SYSTEM_GROUPS.contains(&group) {
                continue;
            }
        }
        if copies.contains(&entry.object_id) {
            continue;
        }
        let Some(object) = cluster.object(entry.object_id) else {
            losses.push(SolidEdgeLossCode::ParametersUnread.note(format!(
                "variable object {:#x} is missing from cluster 0; it is not transferred",
                entry.object_id
            )));
            continue;
        };
        let Some(class) = types.class_name(object.form, object.flags) else {
            losses.push(SolidEdgeLossCode::ParametersUnread.note(format!(
                "variable object {:#x} has no class in the type table; it is not transferred",
                entry.object_id
            )));
            continue;
        };
        let is_double = DOUBLE_CLASSES.contains(&class);
        let is_dim = DIMENSION_CLASSES.contains(&class);
        if !is_double && !is_dim {
            losses.push(SolidEdgeLossCode::ParametersUnread.note(format!(
                "variable object {:#x} has unsupported class {class}; it is not transferred",
                entry.object_id
            )));
            continue;
        }
        let trimmed = entry.name.trim();
        if trimmed.is_empty() {
            continue;
        }
        if is_double {
            if object.bytes.len() < double_value_object::LEN {
                losses.push(SolidEdgeLossCode::ParameterValueUnread.note(format!(
                    "the Double Value Object {:#x} is shorter than {} bytes; its value is unread",
                    entry.object_id,
                    double_value_object::LEN
                )));
                if seen_names.insert(trimmed.to_owned()) {
                    kept.push(KeptEntry {
                        ordinal,
                        id: parameter_id(entry.object_id),
                        entry,
                        read: None,
                    });
                } else {
                    losses.push(SolidEdgeLossCode::ParametersUnread.note(format!(
                        "variable object {:#x} duplicates an earlier variable name; it is not \
                         transferred",
                        entry.object_id
                    )));
                }
                continue;
            }
            let unit_code = View::u16_le_at(object.bytes, double_value_object::UNIT).unwrap_or(0);
            let flags = View::u16_le_at(object.bytes, double_value_object::FLAGS).unwrap_or(0);
            if matches!(entry.owner, OwnerTag::None) && flags & DVO_FLAG_SHADOW != 0 {
                continue;
            }
            if matches!(
                entry.owner,
                OwnerTag::Group {
                    group: NM_SHEET_METAL_GROUP,
                    ..
                }
            ) && unit_code == 58
                && flags & DVO_FLAG_SHEET_NUMERIC == 0
            {
                continue;
            }
        }
        if !seen_names.insert(trimmed.to_owned()) {
            losses.push(SolidEdgeLossCode::ParametersUnread.note(format!(
                "variable object {:#x} duplicates an earlier variable name; it is not transferred",
                entry.object_id
            )));
            continue;
        }
        let read = if is_double {
            read_double_value(object.bytes)
        } else {
            let circle = diameters.get(&entry.object_id);
            read_dimension_value(ctx, object.bytes, circle).map(|(read, assumption)| {
                match assumption {
                    Some(Assumption::Diameter) => assumed_diameters.push(trimmed.to_owned()),
                    Some(Assumption::DoubledDistance) => assumed_doubles.push(trimmed.to_owned()),
                    None => {}
                }
                read
            })
        };
        if read.is_none() {
            losses.push(SolidEdgeLossCode::ParameterValueUnread.note(format!(
                "the value of variable object {:#x} ({class}) does not read",
                entry.object_id
            )));
        }
        kept.push(KeptEntry {
            ordinal,
            id: parameter_id(entry.object_id),
            entry,
            read,
        });
    }
    if !assumed_diameters.is_empty() {
        losses.push(SolidEdgeLossCode::ParameterDiameterAssumed.note(format!(
            "a diameter dimension without a trailing value and without a sketch circle is read \
             as its driving state gives it, which no other value confirms: {}",
            assumed_diameters.join(", ")
        )));
    }
    if !assumed_doubles.is_empty() {
        losses.push(
            SolidEdgeLossCode::ParameterDoubledDistanceAssumed.note(format!(
                "a dimension of kind 9 without a trailing value is read as twice its header \
                 value: {}",
                assumed_doubles.join(", ")
            )),
        );
    }
    kept
}

fn read_double_value(bytes: &[u8]) -> Option<ReadValue> {
    let raw = View::f64_le_at(bytes, double_value_object::VALUE).filter(|v| v.is_finite())?;
    let unit_code = View::u16_le_at(bytes, double_value_object::UNIT)?;
    let (kind, value) = match unit_code {
        1 => (Some(ValueKind::Quantity(Quantity::LENGTH)), raw * MM_PER_M),
        2 => (Some(ValueKind::Quantity(Quantity::ANGLE)), raw),
        3 => (Some(ValueKind::Quantity(Quantity::of(0, 1, 0, 0))), raw),
        13 => (
            Some(ValueKind::Quantity(Quantity::AREA)),
            raw * SQUARE_MM_PER_SQUARE_M,
        ),
        56 => (
            Some(ValueKind::Quantity(Quantity::of(3, 0, 0, 0))),
            raw * CUBIC_MM_PER_CUBIC_M,
        ),
        58 => (Some(ValueKind::Quantity(Quantity::REAL)), raw),
        _ => (None, raw),
    };
    Some(ReadValue {
        kind,
        value,
        comment: None,
    })
}

/// The part of a `CLSID_JDim` value that no other stored value confirms.
enum Assumption {
    /// The driving state tells whether the header value is a radius.
    Diameter,
    /// A header value of kind `9` is half of the stated distance.
    DoubledDistance,
}

/// The value of a `CLSID_JDim` object, where `circle` is the diameter in
/// millimetres that its sketch dimension states, and what it assumes.
fn read_dimension_value(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    circle: Option<&f64>,
) -> Option<(ReadValue, Option<Assumption>)> {
    let kind_byte = *bytes.get(jdim_kind_header::KIND)?;
    let primary = crate::dimension::value(bytes);
    let tail = parse_jdim_tail(ctx, bytes);
    let trailing = tail.as_ref().map(|(value, _)| *value);
    let (raw, assumption) = match kind_byte {
        4 | 5 => {
            let circle = circle.map(|circle| circle / MM_PER_M);
            let (value, by_form) = diameter(bytes, primary, trailing, circle)?;
            (value, by_form.then_some(Assumption::Diameter))
        }
        9 => match trailing.filter(|value| *value != 0.0) {
            Some(stored) => (stored, None),
            None => (2.0 * primary?, Some(Assumption::DoubledDistance)),
        },
        _ => (primary.or(trailing)?, None),
    };
    if !raw.is_finite() {
        return None;
    }
    let comment = tail.and_then(|(_, comment)| comment);
    let (kind, value) = match kind_byte {
        1 | 2 | 4 | 5 | 9 => (Some(ValueKind::Quantity(Quantity::LENGTH)), raw * MM_PER_M),
        3 | 7 => (Some(ValueKind::Quantity(Quantity::ANGLE)), raw),
        _ => (None, raw),
    };
    let read = ReadValue {
        kind,
        value,
        comment,
    };
    Some((read, assumption))
}

/// The objects of entries without an owner that hold a physical property or
/// the `_` copy of another entry with the same value and unit.
fn unstated_copies(cluster: &Cluster<'_>, entries: &[NameEntry]) -> BTreeSet<u32> {
    let stored = |id: u32| {
        cluster
            .object(id)?
            .bytes
            .get(double_value_object::VALUE..double_value_object::FLAGS)
    };
    let values: BTreeMap<&str, Option<&[u8]>> = entries
        .iter()
        .map(|entry| (entry.name.as_str(), stored(entry.object_id)))
        .collect();
    entries
        .iter()
        .filter(|entry| entry.owner == OwnerTag::Unstated)
        .filter(|entry| {
            let original = entry.name.strip_suffix(NM_COPY_SUFFIX);
            NM_PHYSICAL_PROPERTIES.contains(&original.unwrap_or(&entry.name))
                || original
                    .and_then(|original| values.get(original))
                    .is_some_and(|value| value.is_some() && *value == stored(entry.object_id))
        })
        .map(|entry| entry.object_id)
        .collect()
}

fn parse_name_manager(bytes: &[u8]) -> NameTable {
    let count = match name_entry_count(bytes) {
        Ok(count) => count,
        Err(reason) => {
            return NameTable {
                entries: Vec::new(),
                unread: Some(reason),
            }
        }
    };
    let owned = parse_name_entries(bytes, count, read_owner);
    if owned.unread.is_none() {
        return owned;
    }
    let unowned = parse_name_entries(bytes, count, |_, _, _| Ok(OwnerTag::Unstated));
    if unowned.unread.is_none() {
        return unowned;
    }
    owned
}

fn name_entry_count(bytes: &[u8]) -> Result<usize, String> {
    let body_len = bytes
        .len()
        .checked_sub(name_manager_header::LEN)
        .ok_or_else(|| "the object is shorter than its 12-byte header".to_owned())?;
    let count = View::u32_le_at(bytes, name_manager_header::COUNT)
        .and_then(|count| usize::try_from(count).ok())
        .ok_or_else(|| "the entry count is missing".to_owned())?;
    let max_entries = body_len
        .checked_div(NM_MIN_ENTRY_LEN)
        .ok_or_else(|| "the entry capacity overflows".to_owned())?;
    if count > MAX_NM_ENTRIES || count > max_entries {
        return Err(format!("the entry count {count} exceeds the stream bounds"));
    }
    Ok(count)
}

/// The entries up to the first one that does not read. A table that does not
/// end at the end of its object states a reason and keeps its entries.
fn parse_name_entries(
    bytes: &[u8],
    count: usize,
    owner: impl Fn(&[u8], &mut usize, usize) -> Result<OwnerTag, String>,
) -> NameTable {
    let mut at = name_manager_header::LEN;
    let mut entries = Vec::with_capacity(count);
    for ordinal in 0..count {
        let read = read_name(bytes, &mut at, ordinal)
            .and_then(|(object_id, name)| Ok((object_id, name, owner(bytes, &mut at, ordinal)?)));
        match read {
            Ok((object_id, name, owner)) => entries.push(NameEntry {
                object_id,
                name,
                owner,
            }),
            Err(reason) => {
                return NameTable {
                    entries,
                    unread: Some(reason),
                }
            }
        }
    }
    let unread = match bytes.len().checked_sub(at) {
        Some(0) => None,
        Some(trailing) => Some(format!("{trailing} trailing byte(s) remain")),
        None => Some("entry payload extends past the object".to_owned()),
    };
    NameTable { entries, unread }
}

fn read_name(bytes: &[u8], at: &mut usize, ordinal: usize) -> Result<(u32, String), String> {
    let object_id =
        View::u32_le_at(bytes, *at).ok_or_else(|| format!("entry {ordinal} has no object id"))?;
    let name_at = at
        .checked_add(4)
        .ok_or_else(|| format!("entry {ordinal} name offset overflows"))?;
    let (raw_name, name_end) = counted_span(bytes, name_at, 2)
        .filter(|(raw, _)| raw.chunks_exact(2).len() <= MAX_NM_NAME_UNITS)
        .ok_or_else(|| {
            format!("entry {ordinal} has no name of at most {MAX_NM_NAME_UNITS} units")
        })?;
    let name = cadmpeg_core::decode::utf16le_text(raw_name, raw_name.chunks_exact(2).len(), false)
        .map_err(|_| format!("entry {ordinal} name is not valid UTF-16LE"))?;
    *at = name_end;
    Ok((object_id, name))
}

fn read_owner(bytes: &[u8], at: &mut usize, ordinal: usize) -> Result<OwnerTag, String> {
    let tag =
        View::u32_le_at(bytes, *at).ok_or_else(|| format!("entry {ordinal} has no owner tag"))?;
    *at = at
        .checked_add(4)
        .ok_or_else(|| format!("entry {ordinal} owner offset overflows"))?;
    let (owner, words): (OwnerTag, usize) = match tag {
        NM_TAG_NONE => (OwnerTag::None, 0),
        NM_TAG_GROUP => {
            let group = View::u32_le_at(bytes, *at)
                .ok_or_else(|| format!("entry {ordinal} tag-1 group is truncated"))?;
            (OwnerTag::Group { group }, 2)
        }
        NM_TAG_FEATURE => {
            let refs = read_u32_vec(bytes, at, ordinal, "tag-2 refs")?;
            (OwnerTag::Feature { refs }, 2)
        }
        NM_TAG_FEATURE_SUB => {
            let refs = read_u32_vec(bytes, at, ordinal, "tag-3 refs")?;
            let _sub = read_u32_vec(bytes, at, ordinal, "tag-3 sub")?;
            (OwnerTag::FeatureSub { refs }, 1)
        }
        NM_TAG_PROFILE_PLANE => {
            let refs = read_u32_vec(bytes, at, ordinal, "tag-5 refs")?;
            (OwnerTag::Feature { refs }, NM_PROFILE_PLANE_WORDS)
        }
        other => {
            return Err(format!("entry {ordinal} has unsupported owner tag {other}"));
        }
    };
    let skip = words
        .checked_mul(4)
        .and_then(|len| len.checked_add(1))
        .ok_or_else(|| format!("entry {ordinal} tag-{tag} payload offset overflows"))?;
    *at = at
        .checked_add(skip)
        .ok_or_else(|| format!("entry {ordinal} tag-{tag} payload offset overflows"))?;
    if *at > bytes.len() {
        return Err(format!("entry {ordinal} tag-{tag} payload is truncated"));
    }
    Ok(owner)
}

fn read_u32_vec(
    bytes: &[u8],
    at: &mut usize,
    ordinal: usize,
    label: &str,
) -> Result<Vec<u32>, String> {
    let (words, end) = counted_words::<Vec<u32>>(bytes, *at)
        .filter(|(words, _)| words.len() <= MAX_NM_OWNER_REFS)
        .ok_or_else(|| {
            format!("entry {ordinal} has no {label} of at most {MAX_NM_OWNER_REFS} words")
        })?;
    *at = end;
    Ok(words)
}

fn collect_formulas(
    ctx: &DecodeContext<'_>,
    cluster: &Cluster<'_>,
    types: &TypeTable,
    losses: &mut Vec<LossNote>,
) -> (BTreeMap<u32, RelationFormula>, BTreeMap<u32, u32>) {
    let mut out = BTreeMap::new();
    let mut external_links = BTreeMap::new();
    for object in cluster.objects() {
        if types.class_name(object.form, object.flags) != Some(ASSOC_RELATION_CLASS) {
            continue;
        }
        match parse_assoc_relation(ctx, object.bytes) {
            Ok(formula) if formula.text.starts_with("0M") => {
                match external_links.entry(formula.output) {
                    Entry::Vacant(slot) => {
                        slot.insert(object.id);
                    }
                    Entry::Occupied(_) => {
                        losses.push(SolidEdgeLossCode::ParameterExpressionUnread.note(format!(
                            "relation object {:#x} duplicates an earlier 0M external link for \
                         variable object {:#x}; it is not transferred",
                            object.id, formula.output
                        )));
                    }
                }
            }
            Ok(formula) => match out.entry(formula.output) {
                Entry::Vacant(slot) => {
                    slot.insert(formula);
                }
                Entry::Occupied(_) => {
                    losses.push(SolidEdgeLossCode::ParameterExpressionUnread.note(format!(
                        "relation object {:#x} duplicates an earlier formula for variable object \
                         {:#x}; it is not transferred",
                        object.id, formula.output
                    )));
                }
            },
            Err(()) => {
                losses.push(SolidEdgeLossCode::ParameterExpressionUnread.note(format!(
                    "the relation object {:#x} does not read",
                    object.id
                )));
            }
        }
    }
    (out, external_links)
}

fn parse_assoc_relation(_ctx: &DecodeContext<'_>, bytes: &[u8]) -> Result<RelationFormula, ()> {
    let (sig, sig_end) = counted_rows(
        bytes,
        assoc_relation_header::SIG_LEN,
        assoc_relation_header::LEN,
        1,
    )
    .ok_or(())?;
    if !(2..=MAX_ASSOC_SIG_BYTES).contains(&sig.len()) {
        return Err(());
    }
    if !sig.is_ascii() || !sig.starts_with(b"%>") {
        return Err(());
    }
    let (ports, at) = counted_rows(
        bytes,
        sig_end.checked_add(ASSOC_PORT_COUNT_OFFSET).ok_or(())?,
        sig_end.checked_add(ASSOC_AFTER_SIG_LEN).ok_or(())?,
        assoc_relation_port::LEN,
    )
    .ok_or(())?;
    let port_count = ports.chunks_exact(assoc_relation_port::LEN).len();
    if port_count == 0 || port_count > MAX_ASSOC_PORTS {
        return Err(());
    }
    let mut output = None;
    let mut inputs = Vec::new();
    for (index, port) in ports.chunks_exact(assoc_relation_port::LEN).enumerate() {
        let flag = View::u16_le_at(port, assoc_relation_port::FLAG).ok_or(())?;
        let oid = View::u32_le_at(port, assoc_relation_port::OBJECT_ID).ok_or(())?;
        if index == 0 {
            if flag != ASSOC_PORT_OUTPUT {
                return Err(());
            }
            output = Some(oid);
        } else {
            if flag != ASSOC_PORT_INPUT {
                return Err(());
            }
            inputs.push(oid);
        }
    }
    let (raw, text_end) = counted_span(bytes, at, 2).ok_or(())?;
    let text_units = raw.chunks_exact(2).len();
    if text_units == 0 || text_units > MAX_ASSOC_TEXT_UNITS || text_end != bytes.len() {
        return Err(());
    }
    let units = if raw.ends_with(&[0, 0]) {
        text_units.checked_sub(1).ok_or(())?
    } else {
        text_units
    };
    let text_bytes = raw.get(..units.checked_mul(2).ok_or(())?).ok_or(())?;
    let text = cadmpeg_core::decode::utf16le_text(text_bytes, units, false).map_err(|_| ())?;
    if !text.starts_with("0E") && !text.starts_with("1E") && !text.starts_with("0M") {
        return Err(());
    }
    Ok(RelationFormula {
        output: output.ok_or(())?,
        inputs,
        text,
    })
}

fn literal_unit(quantity: Quantity, def_units: Option<&UnitSystem>) -> Option<Unit> {
    const MASS: Quantity = Quantity::of(0, 1, 0, 0);
    const VOLUME: Quantity = Quantity::of(3, 0, 0, 0);
    let metres = |power| {
        Some(Unit(vec![UnitFactor {
            symbol: UnitSymbol::M,
            power: std::num::NonZeroI8::new(power)?,
        }]))
    };
    match quantity {
        Quantity::LENGTH => Some(def_units.map_or(UnitSymbol::M, |units| units.length).into()),
        Quantity::ANGLE => {
            let stated = def_units.and_then(|units| units.angle);
            Some(stated.unwrap_or(UnitSymbol::Rad).into())
        }
        MASS => Some(UnitSymbol::Kg.into()),
        Quantity::AREA => metres(2),
        VOLUME => metres(3),
        Quantity::REAL => Some(Unit::default()),
        _ => None,
    }
}

fn build_literal_expression(
    read: Option<&ReadValue>,
    def_units: Option<&UnitSystem>,
    dialect: &ExpressionDialect,
) -> Expression {
    let literal = read.and_then(|read| {
        let Some(ValueKind::Quantity(quantity)) = read.kind else {
            return None;
        };
        Node::stored(read.value, literal_unit(quantity, def_units)?)
    });
    literal.map_or_else(
        || Expression::unread(dialect.clone()),
        |node| Expression::Neutral(Neutral(node)),
    )
}

fn build_formula_expression(
    formula: &RelationFormula,
    by_oid: &BTreeMap<u32, BoundParam>,
    kind: Option<&ValueKind>,
    dialect: &ExpressionDialect,
    losses: &mut Vec<LossNote>,
) -> Expression {
    if let (Some(body), Some(kind)) = (formula.text.strip_prefix("0E"), kind) {
        let trimmed = body.trim().strip_prefix('=').unwrap_or(body).trim();
        if let Some(node) = arithmetic(trimmed, &formula.inputs, by_oid, kind) {
            return Expression::Neutral(Neutral(node));
        }
    }
    losses.push(SolidEdgeLossCode::ParameterExpressionUnread.note(format!(
        "the formula for variable object {:#x} stays a native source expression",
        formula.output
    )));
    let placed = placed_references(&formula.text, &formula.inputs, by_oid);
    Expression::source(dialect.clone(), &formula.text, placed, [])
}

fn port_name(text: &str) -> Option<(usize, usize)> {
    let digits = text.strip_prefix('$')?;
    let end = digits
        .find(|character: char| !character.is_ascii_digit())
        .unwrap_or(digits.len());
    Some((
        digits.get(..end)?.parse::<usize>().ok()?.checked_sub(1)?,
        1_usize.checked_add(end)?,
    ))
}

fn placed_references(
    text: &str,
    inputs: &[u32],
    by_oid: &BTreeMap<u32, BoundParam>,
) -> Vec<(Range<usize>, ParameterRef)> {
    text.match_indices('$')
        .filter_map(|(at, _)| {
            let (port, length) = port_name(text.get(at..)?)?;
            let parameter = by_oid.get(inputs.get(port)?)?;
            let end = at.checked_add(length)?;
            Some((at..end, parameter.reference()))
        })
        .collect()
}

fn arithmetic(
    text: &str,
    inputs: &[u32],
    by_oid: &BTreeMap<u32, BoundParam>,
    kind: &ValueKind,
) -> Option<Node<ParameterRef>> {
    let mut canonical = CanonicalText::default();
    let mut kinds = BTreeMap::new();
    let mut rest = text;
    while let Some(first) = rest.chars().next() {
        let length = match first {
            ' ' | '\t' => 1,
            '+' | '-' | '*' | '/' | '(' | ')' => {
                canonical.mark(first);
                1
            }
            '$' => {
                let (port, length) = port_name(rest)?;
                let parameter = by_oid.get(inputs.get(port)?)?;
                kinds.insert(&parameter.id, parameter.kind.as_ref()?);
                canonical.reference(parameter.reference());
                length
            }
            _ => {
                let length = number_length(rest.as_bytes())?;
                canonical
                    .number(rest.get(..length)?.parse().ok()?, None)
                    .ok()?;
                length
            }
        };
        rest = rest.get(length..)?;
    }
    let tree = canonical.tree().ok()?;
    parameter_expression_matches(&tree, kind, &|reference| {
        kinds.get(reference.local()?).copied()
    })
    .then_some(tree)
}

mod links;

fn single_port(text: &str) -> Option<usize> {
    let body = text.strip_prefix("0E")?.trim();
    let name = body.strip_prefix('=').unwrap_or(body).trim();
    let (port, length) = port_name(name)?;
    (length == name.len()).then_some(port)
}

fn same_value(left: f64, right: f64) -> bool {
    (left - right).abs() <= SAME_VALUE_TOLERANCE * left.abs().max(right.abs()).max(1.0)
}

fn formula_parameter<'a>(
    formula: &RelationFormula,
    by_oid: &'a BTreeMap<u32, BoundParam>,
    literal: f64,
    quantity: Quantity,
) -> Option<&'a BoundParam> {
    let port = single_port(&formula.text)?;
    let parameter = by_oid.get(formula.inputs.get(port)?)?;
    parameter.holds(literal, quantity).then_some(parameter)
}

fn record_unread(count: &mut usize) {
    if let Some(next) = count.checked_add(1) {
        *count = next;
    }
}

fn apply_formula_to_dim<T>(
    value: &mut Dimension<T>,
    literal: f64,
    qty: Quantity,
    formula: &RelationFormula,
    by_oid: &BTreeMap<u32, BoundParam>,
    unread_formula_dims: &mut usize,
) {
    if let Some(parameter) = formula_parameter(formula, by_oid, literal, qty) {
        *value = Dimension::Parameter(parameter.id.clone());
    } else {
        record_unread(unread_formula_dims);
    }
}

fn sketch_profiles_in_scope(
    ir: &CadIr,
    scope_features: &BTreeSet<FeatureId>,
) -> BTreeMap<SketchId, BTreeSet<u32>> {
    ir.design
        .sketches
        .iter()
        .filter(|sketch| scope_features.contains(&sketch.owner))
        .map(|sketch| {
            (
                sketch.id.clone(),
                sketch_profile_ids(sketch).into_iter().collect(),
            )
        })
        .filter(|(_, profiles): &(_, BTreeSet<u32>)| !profiles.is_empty())
        .collect()
}

fn constraint_member(
    constraint: &SketchConstraint<Planar>,
    scope_sketches: &BTreeMap<SketchId, BTreeSet<u32>>,
) -> Option<u32> {
    let profiles = scope_sketches.get(&constraint.sketch)?;
    let (_, key) = constraint.id.as_str().rsplit_once('#')?;
    let (profile, member) = key.split_once('-')?;
    let (profile, member) = (profile.parse::<u32>().ok()?, member.parse::<u32>().ok()?);
    (profiles.contains(&profile) && constraint.id == constraint_id(profile, member))
        .then_some(member)
}

fn sketch_diameters(
    ir: &CadIr,
    scope_sketches: &BTreeMap<SketchId, BTreeSet<u32>>,
) -> BTreeMap<u32, f64> {
    ir.design
        .sketch_constraints
        .iter()
        .filter_map(|constraint| {
            let SketchRelation::Radial {
                measure: RadialMeasure::Diameter,
                value: Dimension::Literal(value),
                ..
            } = &constraint.relation
            else {
                return None;
            };
            Some((constraint_member(constraint, scope_sketches)?, value.get()))
        })
        .collect()
}

fn link_sketch_dimensions(
    scope_sketches: &BTreeMap<SketchId, BTreeSet<u32>>,
    dim_links: &BTreeMap<u32, (ParameterId, Quantity, f64)>,
    by_oid: &BTreeMap<u32, BoundParam>,
    formulas: &BTreeMap<u32, RelationFormula>,
    external_links: &BTreeMap<u32, u32>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    if dim_links.is_empty() && formulas.is_empty() && external_links.is_empty() {
        return;
    }
    if scope_sketches.is_empty() {
        return;
    }
    let mut unread_formula_dims = 0_usize;
    let mut unread_external_link_dims = 0_usize;
    for constraint in &mut ir.design.sketch_constraints {
        if constraint.name.is_some() {
            continue;
        }
        let Some(member) = constraint_member(constraint, scope_sketches) else {
            continue;
        };
        if let Some((param_id, qty, param_val)) = dim_links.get(&member) {
            let (stated, quantity) = match &constraint.relation {
                SketchRelation::Distance {
                    value: Dimension::Literal(length),
                    ..
                }
                | SketchRelation::Radial {
                    value: Dimension::Literal(length),
                    ..
                } => (length.get(), Quantity::LENGTH),
                SketchRelation::Angle {
                    value: Dimension::Literal(angle),
                    ..
                } => (angle.get(), Quantity::ANGLE),
                _ => continue,
            };
            let held = ValueKind::Quantity(*qty);
            let mismatch =
                if dimension_binding(Some(&held), quantity, false) != DimensionBinding::Parameter {
                    Some("has a different quantity from the sketch constraint".to_owned())
                } else if !same_value(stated, *param_val) {
                    Some(format!(
                        "holds {param_val} but the sketch constraint states {stated}"
                    ))
                } else {
                    match &mut constraint.relation {
                        SketchRelation::Distance { value, .. }
                        | SketchRelation::Radial { value, .. } => {
                            *value = Dimension::Parameter(param_id.clone());
                        }
                        SketchRelation::Angle { value, .. } => {
                            *value = Dimension::Parameter(param_id.clone());
                        }
                        _ => {}
                    }
                    None
                };
            if let Some(reason) = mismatch {
                losses.push(SolidEdgeLossCode::ParameterLinkMismatch.note(format!(
                    "sketch dimension object {member:#x}: parameter {} {reason}; the constraint \
                     keeps its literal value",
                    param_id.as_str()
                )));
            }
            continue;
        }
        if by_oid.contains_key(&member) {
            continue;
        }
        let formula = formulas.get(&member);
        let has_external_link = external_links.contains_key(&member);
        if formula.is_none() && !has_external_link {
            continue;
        }
        match &mut constraint.relation {
            SketchRelation::Distance {
                value: value @ Dimension::Literal(_),
                ..
            }
            | SketchRelation::Radial {
                value: value @ Dimension::Literal(_),
                ..
            } => {
                if let Some(formula) = formula {
                    if let Dimension::Literal(len) = *value {
                        apply_formula_to_dim(
                            value,
                            len.get(),
                            Quantity::LENGTH,
                            formula,
                            by_oid,
                            &mut unread_formula_dims,
                        );
                    }
                }
                if has_external_link {
                    record_unread(&mut unread_external_link_dims);
                }
            }
            SketchRelation::Angle {
                value: value @ Dimension::Literal(_),
                ..
            } => {
                if let Some(formula) = formula {
                    if let Dimension::Literal(ang) = *value {
                        apply_formula_to_dim(
                            value,
                            ang.get(),
                            Quantity::ANGLE,
                            formula,
                            by_oid,
                            &mut unread_formula_dims,
                        );
                    }
                }
                if has_external_link {
                    record_unread(&mut unread_external_link_dims);
                }
            }
            _ => {}
        }
    }
    if unread_formula_dims > 0 {
        losses.push(SolidEdgeLossCode::ParameterExpressionUnread.note(format!(
            "{unread_formula_dims} sketch dimension(s) carry a formula that is not transferred; \
             the literal value is kept"
        )));
    }
    if unread_external_link_dims > 0 {
        losses.push(SolidEdgeLossCode::ParameterExpressionUnread.note(format!(
            "{unread_external_link_dims} sketch dimension(s) carry a 0M external link that is not \
             transferred; the literal value is kept"
        )));
    }
}

#[cfg(test)]
mod tests;
