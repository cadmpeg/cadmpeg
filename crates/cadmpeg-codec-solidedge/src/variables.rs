// SPDX-License-Identifier: Apache-2.0
//! Document variables, named dimensions, and formula relations
//! (`docs/formats/solidedge.md` §17).
//!
//! Cluster 0 stores variable names and ownership in the `Name Manager object`
//! (`CLSID_JNameMgr`), values in `Double Value Object` (`CLSID_JDoubleValue`)
//! and `CLSID_JDim` (`JDim Object`), and equations in `Assoc subsystem
//! Standard Relation implementation`.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::text::{number_length, NonBlankString};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::{Dimension, ParameterRef, RefTarget};
use cadmpeg_ir::design::edit::parameter_expression_matches;
use cadmpeg_ir::design::expr::{CanonicalText, Expression, ExpressionDialect, Neutral, Node};
use cadmpeg_ir::design::ids::{FeatureId, ParameterId, SketchId};
use cadmpeg_ir::design::ops::sketch::{Planar, RadialMeasure, SketchConstraint, SketchRelation};
use cadmpeg_ir::design::parameter::{
    DesignParameter, ParameterDefinition, ParameterOwner, ParameterValue,
};
use cadmpeg_ir::design::timeline::Timelines;
use cadmpeg_ir::design::units::{Quantity, Unit, UnitFactor, UnitSymbol, UnitSystem, ValueKind};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{Identity, ProductDefinitionId};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;

use crate::extents::MM_PER_M;
use crate::features::feature_id;
use crate::layout::{
    assoc_relation_header, assoc_relation_port, double_value_object, jdim_kind_header,
    name_manager_header,
};
use crate::loss::SolidEdgeLossCode;
use crate::psm::{Cluster, TypeTable};
use crate::sketches::{constraint_id, sketch_profile_ids};

const NAME_MANAGER_CLASSES: [&str; 2] = ["Name Manager object", "CLSID_JNameMgr"];
const ASSOC_RELATION_CLASS: &str = "Assoc subsystem Standard Relation implementation";
const DOUBLE_CLASSES: [&str; 2] = ["Double Value Object", "CLSID_JDoubleValue"];
const DIMENSION_CLASSES: [&str; 2] = ["CLSID_JDim", "JDim Object"];

const NM_TAG_NONE: u32 = 0;
const NM_TAG_GROUP: u32 = 1;
const NM_TAG_FEATURE: u32 = 2;
const NM_TAG_FEATURE_SUB: u32 = 3;
/// System `Name Manager object` groups omitted from design parameters:
/// physical properties (3), weld-bead properties (5), mass/inertia properties
/// (7), and material thermal/mechanical properties (8).
const NM_SYSTEM_GROUPS: [u32; 4] = [3, 5, 7, 8];
const NM_SHEET_METAL_GROUP: u32 = 4;

/// `Double Value Object` flag marking a shadow copy mirroring a grouped system
/// variable when listed with `tag == 0`.
const DVO_FLAG_SHADOW: u16 = 0x0100;
/// `Double Value Object` flag marking a numeric sheet-metal quantity rather
/// than an internal option code.
const DVO_FLAG_SHEET_NUMERIC: u16 = 0x0200;

const JDIM_MARKER: [u8; 2] = [0x01, 0x00];
const JDIM_TAIL_KIND_PLAIN: u8 = 0x01;
const JDIM_TAIL_KIND_ALT: u8 = 0x0F;
const JDIM_TAIL_STR_ORDER: [u8; 5] = [0x10, 0x04, 0x02, 0x01, 0x08];
const JDIM_TAIL_COMMENT_BIT: u8 = 0x10;
const JDIM_TAIL_KNOWN_BITS: u8 = 0x1F;
const JDIM_TAIL_MAX_BACKSCAN: usize = 300;
const JDIM_TAIL_MIN_ZERO_LEN: usize = 36;
const JDIM_TAIL_MAX_ZERO_LEN: usize = 74;

const ASSOC_PORT_OUTPUT: u16 = 0x4000;
const ASSOC_PORT_INPUT: u16 = 0x8000;
const ASSOC_AFTER_SIG_LEN: usize = 10;
const ASSOC_PORT_COUNT_OFFSET: usize = 6;

const M2_TO_MM2: f64 = 1_000_000.0;
const M3_TO_MM3: f64 = 1_000_000_000.0;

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
// resource-cap: MAX_JDIM_STR_UNITS = 1
const MAX_JDIM_STR_UNITS: usize = 128;

/// The tolerance within which two stored numbers are one value.
const SAME_VALUE_TOLERANCE: f64 = 1e-9;

/// Ownership tag of a `Name Manager object` entry.
#[derive(Debug, Clone, PartialEq, Eq)]
enum OwnerTag {
    None,
    Group { group: u32 },
    Feature { refs: Vec<u32> },
    FeatureSub { refs: Vec<u32> },
}

/// One row of the `Name Manager object` variable table.
#[derive(Debug, Clone, PartialEq, Eq)]
struct NameEntry {
    object_id: u32,
    name: String,
    owner: OwnerTag,
}

/// One parsed `Assoc subsystem Standard Relation implementation` formula.
#[derive(Debug, Clone, PartialEq, Eq)]
struct RelationFormula {
    output: u32,
    inputs: Vec<u32>,
    text: String,
}

/// The value of a variable object, in the canonical unit of its quantity.
#[derive(Debug, Clone)]
struct ReadValue {
    kind: Option<ValueKind>,
    value: f64,
    comment: Option<String>,
}

/// Emitted parameter metadata used by formula translation and feature-slot
/// linking.
pub(super) struct BoundParam {
    pub(super) id: ParameterId,
    pub(super) kind: Option<ValueKind>,
    pub(super) value: Option<f64>,
}

impl BoundParam {
    fn reference(&self) -> ParameterRef {
        ParameterRef {
            target: RefTarget::Parameter(self.id.clone()),
            through: None,
        }
    }

    /// Whether the parameter holds the stored value `stored` of `quantity`.
    fn holds(&self, stored: f64, quantity: Quantity) -> bool {
        self.kind == Some(ValueKind::Quantity(quantity))
            && self.value.is_some_and(|value| same_value(stored, value))
    }
}

/// A variable entry retained for projection into `ir.design.parameters`.
struct KeptEntry {
    ordinal: u32,
    entry: NameEntry,
    id: ParameterId,
    read: Option<ReadValue>,
}

/// Projects named document variables, feature/sketch dimensions, and formula
/// relations from `cluster` into `ir.design.parameters`.
///
/// If the space map, type table, or cluster header fails to parse, returns
/// `Ok(())` without emitting a duplicate loss (`feature.storage-unread`
/// already reports unreadable cluster storage).
pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    cluster: &Cluster<'_>,
    types: &TypeTable,
    definition: &ProductDefinitionId,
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
    let entries = match parse_name_manager(ctx, manager.bytes) {
        Ok(entries) => entries,
        Err(reason) => {
            losses.push(SolidEdgeLossCode::ParametersUnread.note(format!(
                "the Name Manager object {:#x} does not read: {reason}; no parameters are \
                 transferred",
                manager.id
            )));
            return Ok(());
        }
    };
    let (formulas, external_links) = collect_formulas(ctx, cluster, types, losses);
    let existing_features = features_in_scope(ir, definition);
    let scope_sketches = sketch_profiles_in_scope(ir, &existing_features);
    let diameters = sketch_diameters(ir, &scope_sketches);
    let kept = filter_entries(ctx, cluster, types, entries, &diameters, losses);
    if kept.is_empty() {
        if !formulas.is_empty() || !external_links.is_empty() {
            link_sketch_dimensions(
                &scope_sketches,
                &BTreeMap::new(),
                &BTreeMap::new(),
                &formulas,
                &external_links,
                ir,
                losses,
            );
        }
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
    let mut dim_links = BTreeMap::new();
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
        if let Some(read) = &item.read {
            let is_jdim = cluster
                .object(item.entry.object_id)
                .and_then(|object| types.class_name(object.form, object.flags))
                .is_some_and(|class| DIMENSION_CLASSES.contains(&class));
            if is_jdim {
                if let Some(ValueKind::Quantity(qty @ (Quantity::LENGTH | Quantity::ANGLE))) =
                    read.kind
                {
                    dim_links.insert(item.entry.object_id, (item.id.clone(), qty, read.value));
                }
            }
        }
        ir.design.parameters.push(DesignParameter {
            id: item.id,
            scope: definition.clone(),
            owner,
            position: Some(item.ordinal),
            name: NonBlankString::new(item.entry.name),
            kind,
            unit: None,
            definition: ParameterDefinition::Expression(expression),
            value,
            display: None,
            tolerance: None,
            decimals: None,
            comment: item.read.and_then(|read| read.comment),
            native_options: BTreeMap::default(),
            source_settings: BTreeMap::default(),
            native_ref: None,
        });
        emitted = true;
    }
    if emitted {
        ir.design.parameters.sort_by(|a, b| a.id.cmp(&b.id));
        links::link_feature_inputs(cluster, types, &existing_features, &by_oid, ir, losses);
        link_sketch_dimensions(
            &scope_sketches,
            &dim_links,
            &by_oid,
            &formulas,
            &external_links,
            ir,
            losses,
        );
    }
    Ok(())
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
        OwnerTag::None | OwnerTag::Group { .. } => return None,
    };
    if refs.len() != 1 {
        return None;
    }
    let id = feature_id(refs[0]);
    existing_features
        .contains(&id)
        .then_some(ParameterOwner::Feature(id))
}

/// Applies the inclusion filter separating user variables and feature/sketch
/// dimensions from system-computed properties, shadow copies, enum codes, and
/// unnamed internal constants.
fn filter_entries(
    ctx: &DecodeContext<'_>,
    cluster: &Cluster<'_>,
    types: &TypeTable,
    entries: Vec<NameEntry>,
    diameters: &BTreeMap<u32, f64>,
    losses: &mut Vec<LossNote>,
) -> Vec<KeptEntry> {
    let mut seen_names = BTreeSet::new();
    let mut kept = Vec::new();
    for (index, entry) in entries.into_iter().enumerate() {
        let Ok(ordinal) = u32::try_from(index) else {
            break;
        };
        if let OwnerTag::Group { group, .. } = entry.owner {
            if NM_SYSTEM_GROUPS.contains(&group) {
                continue;
            }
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
            read_dimension_value(ctx, object.bytes, diameters.get(&entry.object_id))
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
    kept
}

fn read_double_value(bytes: &[u8]) -> Option<ReadValue> {
    let raw = View::f64_le_at(bytes, double_value_object::VALUE).filter(|v| v.is_finite())?;
    let unit_code = View::u16_le_at(bytes, double_value_object::UNIT)?;
    let (kind, value) = match unit_code {
        1 => (Some(ValueKind::Quantity(Quantity::LENGTH)), raw * MM_PER_M),
        2 => (Some(ValueKind::Quantity(Quantity::ANGLE)), raw),
        3 => (Some(ValueKind::Quantity(Quantity::of(0, 1, 0, 0))), raw),
        13 => (Some(ValueKind::Quantity(Quantity::AREA)), raw * M2_TO_MM2),
        56 => (
            Some(ValueKind::Quantity(Quantity::of(3, 0, 0, 0))),
            raw * M3_TO_MM3,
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

/// The value of a `CLSID_JDim` object. The header value of a diameter can be
/// the radius, so without a trailing value the object has the `diameter` in
/// millimetres that its sketch dimension agrees on with the circle, and only
/// without that one its header value.
fn read_dimension_value(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    diameter: Option<&f64>,
) -> Option<ReadValue> {
    let kind_byte = *bytes.get(jdim_kind_header::KIND)?;
    let primary = crate::dimension::value(bytes);
    let tail = parse_jdim_tail(ctx, bytes);
    let raw = match kind_byte {
        4 | 5 => tail
            .as_ref()
            .map(|(value, _)| *value)
            .or_else(|| diameter.map(|diameter| diameter / MM_PER_M))
            .or(primary)?,
        _ => primary.or_else(|| tail.as_ref().map(|(value, _)| *value))?,
    };
    if !raw.is_finite() {
        return None;
    }
    let comment = tail.and_then(|(_, comment)| comment);
    let (kind, value) = match kind_byte {
        1 | 2 | 4 | 5 => (Some(ValueKind::Quantity(Quantity::LENGTH)), raw * MM_PER_M),
        3 | 7 => (Some(ValueKind::Quantity(Quantity::ANGLE)), raw),
        _ => (None, raw),
    };
    Some(ReadValue {
        kind,
        value,
        comment,
    })
}

/// Reads the trailing `(f64 value, 0x01 0x00 <kind> <flags>, optional UTF-16LE
/// strings, zero tail)` block of a `CLSID_JDim` object.
pub(crate) fn parse_jdim_tail(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
) -> Option<(f64, Option<String>)> {
    let len = bytes.len();
    if len >= 12 {
        let mpos = len - 4;
        if bytes[mpos..mpos + 2] == JDIM_MARKER
            && matches!(bytes[mpos + 2], JDIM_TAIL_KIND_PLAIN | JDIM_TAIL_KIND_ALT)
            && bytes[mpos + 3] == 0
        {
            if let Some(value) = View::f64_le_at(bytes, mpos - 8).filter(|v| v.is_finite()) {
                return Some((value, None));
            }
        }
    }
    for tlen in (JDIM_TAIL_MIN_ZERO_LEN..=JDIM_TAIL_MAX_ZERO_LEN).step_by(2) {
        let Some(end) = len.checked_sub(tlen) else {
            break;
        };
        if end < 20 {
            break;
        }
        if bytes[end] > 3
            || bytes[end + 1..end + 4] != [0, 0, 0]
            || bytes[end + 4..].iter().any(|byte| *byte != 0)
        {
            continue;
        }
        let mpos = end - 4;
        if bytes[mpos..mpos + 2] == JDIM_MARKER
            && matches!(bytes[mpos + 2], JDIM_TAIL_KIND_PLAIN | JDIM_TAIL_KIND_ALT)
            && bytes[mpos + 3] == 0
        {
            if let Some(value) = View::f64_le_at(bytes, mpos - 8).filter(|v| v.is_finite()) {
                return Some((value, None));
            }
        }
        let floor = end
            .checked_sub(JDIM_TAIL_MAX_BACKSCAN)
            .unwrap_or(16)
            .max(16);
        let Some(mut scan) = end.checked_sub(6) else {
            continue;
        };
        while scan >= floor {
            if bytes[scan..scan + 2] == JDIM_MARKER
                && matches!(bytes[scan + 2], JDIM_TAIL_KIND_PLAIN | JDIM_TAIL_KIND_ALT)
            {
                let flags = bytes[scan + 3];
                if flags != 0 && (flags & !JDIM_TAIL_KNOWN_BITS) == 0 {
                    let mut comment = None;
                    if parse_jdim_tail_strings(ctx, bytes, scan + 4, end, flags, &mut comment) {
                        if let Some(value) =
                            View::f64_le_at(bytes, scan - 8).filter(|v| v.is_finite())
                        {
                            return Some((value, comment));
                        }
                    }
                }
            }
            if scan == 0 {
                break;
            }
            scan -= 1;
        }
    }
    None
}

fn parse_jdim_tail_strings(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    mut at: usize,
    end: usize,
    flags: u8,
    comment: &mut Option<String>,
) -> bool {
    *comment = None;
    for bit in JDIM_TAIL_STR_ORDER {
        if flags & bit == 0 {
            continue;
        }
        let Some(next) = at.checked_add(4) else {
            return false;
        };
        if next > end {
            return false;
        }
        let Some(units) = View::u32_le_at(bytes, at).and_then(|v| usize::try_from(v).ok()) else {
            return false;
        };
        at = next;
        if units == 0 || units > MAX_JDIM_STR_UNITS {
            return false;
        }
        let Some(width) = units.checked_mul(2) else {
            return false;
        };
        let Some(raw_end) = at.checked_add(width) else {
            return false;
        };
        if raw_end > end {
            return false;
        }
        let Some(raw) = bytes.get(at..raw_end) else {
            return false;
        };
        let Ok(text) = ctx.utf16le_text(raw, units, false, "Solid Edge dimension string") else {
            return false;
        };
        if bit == JDIM_TAIL_COMMENT_BIT && !text.is_empty() {
            *comment = Some(text);
        }
        at = raw_end;
    }
    at == end
}

fn parse_name_manager(ctx: &DecodeContext<'_>, bytes: &[u8]) -> Result<Vec<NameEntry>, String> {
    if bytes.len() < name_manager_header::LEN {
        return Err("the object is shorter than its 12-byte header".to_owned());
    }
    let count = usize::try_from(
        View::u32_le_at(bytes, name_manager_header::COUNT)
            .ok_or_else(|| "the entry count is missing".to_owned())?,
    )
    .map_err(|_| "the entry count overflows".to_owned())?;
    if count > MAX_NM_ENTRIES || count > (bytes.len() - name_manager_header::LEN) / 13 {
        return Err(format!("the entry count {count} exceeds the stream bounds"));
    }
    let mut at = name_manager_header::LEN;
    let mut entries = Vec::with_capacity(count);
    for ordinal in 0..count {
        let object_id = View::u32_le_at(bytes, at)
            .ok_or_else(|| format!("entry {ordinal} has no object id"))?;
        let name_units = usize::try_from(
            View::u32_le_at(bytes, at + 4)
                .ok_or_else(|| format!("entry {ordinal} has no name length"))?,
        )
        .map_err(|_| format!("entry {ordinal} name length overflows"))?;
        at += 8;
        if name_units > MAX_NM_NAME_UNITS {
            return Err(format!(
                "entry {ordinal} name exceeds {MAX_NM_NAME_UNITS} units"
            ));
        }
        let name_bytes = name_units
            .checked_mul(2)
            .ok_or_else(|| format!("entry {ordinal} name length overflows"))?;
        let raw_name = bytes
            .get(at..at.checked_add(name_bytes).ok_or("name offset overflow")?)
            .ok_or_else(|| format!("entry {ordinal} name is truncated"))?;
        let name = ctx
            .utf16le_text(raw_name, name_units, false, "Solid Edge variable name")
            .map_err(|_| format!("entry {ordinal} name is not valid UTF-16LE"))?;
        at += name_bytes;
        let tag = View::u32_le_at(bytes, at)
            .ok_or_else(|| format!("entry {ordinal} has no owner tag"))?;
        at += 4;
        let owner = match tag {
            NM_TAG_NONE => {
                if at >= bytes.len() {
                    return Err(format!("entry {ordinal} tag-0 flag is truncated"));
                }
                at += 1;
                OwnerTag::None
            }
            NM_TAG_GROUP => {
                let group = View::u32_le_at(bytes, at)
                    .ok_or_else(|| format!("entry {ordinal} tag-1 group is truncated"))?;
                let _slot = View::u32_le_at(bytes, at + 4)
                    .ok_or_else(|| format!("entry {ordinal} tag-1 slot is truncated"))?;
                if at + 9 > bytes.len() {
                    return Err(format!("entry {ordinal} tag-1 flag is truncated"));
                }
                at += 9;
                OwnerTag::Group { group }
            }
            NM_TAG_FEATURE => {
                let refs = read_u32_vec(bytes, &mut at, ordinal, "tag-2 refs")?;
                let _x = View::u32_le_at(bytes, at)
                    .ok_or_else(|| format!("entry {ordinal} tag-2 x is truncated"))?;
                let _y = View::u32_le_at(bytes, at + 4)
                    .ok_or_else(|| format!("entry {ordinal} tag-2 y is truncated"))?;
                if at + 9 > bytes.len() {
                    return Err(format!("entry {ordinal} tag-2 flag is truncated"));
                }
                at += 9;
                OwnerTag::Feature { refs }
            }
            NM_TAG_FEATURE_SUB => {
                let refs = read_u32_vec(bytes, &mut at, ordinal, "tag-3 refs")?;
                let _sub = read_u32_vec(bytes, &mut at, ordinal, "tag-3 sub")?;
                let _z = View::u32_le_at(bytes, at)
                    .ok_or_else(|| format!("entry {ordinal} tag-3 z is truncated"))?;
                if at + 5 > bytes.len() {
                    return Err(format!("entry {ordinal} tag-3 flag is truncated"));
                }
                at += 5;
                OwnerTag::FeatureSub { refs }
            }
            other => {
                return Err(format!("entry {ordinal} has unsupported owner tag {other}"));
            }
        };
        entries.push(NameEntry {
            object_id,
            name,
            owner,
        });
    }
    if at != bytes.len() {
        return Err(format!("{} trailing byte(s) remain", bytes.len() - at));
    }
    Ok(entries)
}

fn read_u32_vec(
    bytes: &[u8],
    at: &mut usize,
    ordinal: usize,
    label: &str,
) -> Result<Vec<u32>, String> {
    let count = usize::try_from(
        View::u32_le_at(bytes, *at)
            .ok_or_else(|| format!("entry {ordinal} {label} count missing"))?,
    )
    .map_err(|_| format!("entry {ordinal} {label} count overflows"))?;
    *at += 4;
    let remaining = bytes
        .len()
        .checked_sub(*at)
        .ok_or_else(|| format!("entry {ordinal} {label} offset out of bounds"))?;
    if count > MAX_NM_OWNER_REFS || count > remaining / 4 {
        return Err(format!(
            "entry {ordinal} {label} count {count} out of bounds"
        ));
    }
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let value = View::u32_le_at(bytes, *at)
            .ok_or_else(|| format!("entry {ordinal} {label} truncated"))?;
        out.push(value);
        *at += 4;
    }
    Ok(out)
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

fn parse_assoc_relation(ctx: &DecodeContext<'_>, bytes: &[u8]) -> Result<RelationFormula, ()> {
    let sig_len = View::u32_le_at(bytes, assoc_relation_header::SIG_LEN)
        .and_then(|v| usize::try_from(v).ok())
        .ok_or(())?;
    if !(2..=MAX_ASSOC_SIG_BYTES).contains(&sig_len) {
        return Err(());
    }
    let start = assoc_relation_header::LEN;
    let sig_end = start.checked_add(sig_len).ok_or(())?;
    let sig = bytes.get(start..sig_end).ok_or(())?;
    if !sig.is_ascii() || !sig.starts_with(b"%>") {
        return Err(());
    }
    let port_count = sig_end
        .checked_add(ASSOC_PORT_COUNT_OFFSET)
        .and_then(|off| View::u32_le_at(bytes, off))
        .and_then(|v| usize::try_from(v).ok())
        .ok_or(())?;
    if port_count == 0 || port_count > MAX_ASSOC_PORTS {
        return Err(());
    }
    let mut at = sig_end.checked_add(ASSOC_AFTER_SIG_LEN).ok_or(())?;
    let ports_bytes = port_count.checked_mul(assoc_relation_port::LEN).ok_or(())?;
    if at
        .checked_add(ports_bytes)
        .and_then(|off| off.checked_add(4))
        .ok_or(())?
        > bytes.len()
    {
        return Err(());
    }
    let mut output = None;
    let mut inputs = Vec::new();
    for index in 0..port_count {
        let flag = View::u16_le_at(bytes, at + assoc_relation_port::FLAG).ok_or(())?;
        let oid = View::u32_le_at(bytes, at + assoc_relation_port::OBJECT_ID).ok_or(())?;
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
        at += assoc_relation_port::LEN;
    }
    let text_units = View::u32_le_at(bytes, at)
        .and_then(|v| usize::try_from(v).ok())
        .ok_or(())?;
    at += 4;
    if text_units == 0 || text_units > MAX_ASSOC_TEXT_UNITS {
        return Err(());
    }
    let text_end = text_units
        .checked_mul(2)
        .and_then(|w| at.checked_add(w))
        .ok_or(())?;
    if text_end != bytes.len() {
        return Err(());
    }
    let raw = bytes.get(at..text_end).ok_or(())?;
    let units = if raw.ends_with(&[0, 0]) {
        text_units - 1
    } else {
        text_units
    };
    let text_bytes = raw.get(..units.checked_mul(2).ok_or(())?).ok_or(())?;
    let text = ctx
        .utf16le_text(text_bytes, units, false, "Solid Edge relation formula")
        .map_err(|_| ())?;
    if !text.starts_with("0E") && !text.starts_with("1E") && !text.starts_with("0M") {
        return Err(());
    }
    Ok(RelationFormula {
        output: output.ok_or(())?,
        inputs,
        text,
    })
}

/// The unit in which the literal of a stored value is written.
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

/// The input port, from 0, that `text` names as `$n` at its start, with the
/// length of the name.
fn port_name(text: &str) -> Option<(usize, usize)> {
    let digits = text.strip_prefix('$')?;
    let end = digits
        .find(|character: char| !character.is_ascii_digit())
        .unwrap_or(digits.len());
    Some((
        digits[..end].parse::<usize>().ok()?.checked_sub(1)?,
        1 + end,
    ))
}

/// The parameters that `text` names as input ports, each with its byte range.
fn placed_references(
    text: &str,
    inputs: &[u32],
    by_oid: &BTreeMap<u32, BoundParam>,
) -> Vec<(Range<usize>, ParameterRef)> {
    text.match_indices('$')
        .filter_map(|(at, _)| {
            let (port, length) = port_name(&text[at..])?;
            let parameter = by_oid.get(inputs.get(port)?)?;
            Some((at..at + length, parameter.reference()))
        })
        .collect()
}

/// The tree of `text` as arithmetic of numbers and input ports, where its
/// operands and its result have the quantities that a value of `kind` takes.
/// A number has no unit.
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
                canonical.number(rest[..length].parse().ok()?, None).ok()?;
                length
            }
        };
        rest = &rest[length..];
    }
    let tree = canonical.tree().ok()?;
    parameter_expression_matches(&tree, kind, &|reference| {
        kinds.get(reference.local()?).copied()
    })
    .then_some(tree)
}

mod links;

/// The input port, from 0, that a formula of one port name states.
fn single_port(text: &str) -> Option<usize> {
    let body = text.strip_prefix("0E")?.trim();
    let name = body.strip_prefix('=').unwrap_or(body).trim();
    let (port, length) = port_name(name)?;
    (length == name.len()).then_some(port)
}

/// Whether two stored numbers are one value: within a relative tolerance
/// above a magnitude of 1, and within the same absolute one below it.
fn same_value(left: f64, right: f64) -> bool {
    (left - right).abs() <= SAME_VALUE_TOLERANCE * left.abs().max(right.abs()).max(1.0)
}

fn apply_formula_to_dim<T>(
    value: &mut Dimension<T>,
    literal: f64,
    qty: Quantity,
    formula: &RelationFormula,
    by_oid: &BTreeMap<u32, BoundParam>,
    unread_formula_dims: &mut usize,
) {
    let matched = single_port(&formula.text)
        .and_then(|port| formula.inputs.get(port))
        .and_then(|oid| by_oid.get(oid))
        .filter(|param| param.holds(literal, qty))
        .map(|param| param.id.clone());
    if let Some(param_id) = matched {
        *value = Dimension::Parameter(param_id);
    } else {
        *unread_formula_dims += 1;
    }
}

/// The profile identifiers of each sketch that a feature of the scope owns.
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

/// The identifier of the member object that states `constraint`, a constraint
/// of one of `scope_sketches`.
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

/// The diameter in millimetres that each diameter dimension of
/// `scope_sketches` states, by its member object.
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

/// Binds each sketch dimension constraint whose member object identifier
/// matches a named `CLSID_JDim` parameter in the same scope when its literal
/// quantity and value agree.
///
/// For an emitted literal sketch dimension whose member object is not in the
/// `Name Manager object`, binds a direct `0E$1` reference to a kept parameter
/// when quantity and value agree; reports
/// other formulas and `0M` external links with one grouped
/// `parameters.expression-unread` loss per kind.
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
            match (&mut constraint.relation, *qty) {
                (
                    SketchRelation::Distance {
                        value: value @ Dimension::Literal(_),
                        ..
                    }
                    | SketchRelation::Radial {
                        value: value @ Dimension::Literal(_),
                        ..
                    },
                    Quantity::LENGTH,
                ) => {
                    if let Dimension::Literal(len) = *value {
                        if same_value(len.get(), *param_val) {
                            *value = Dimension::Parameter(param_id.clone());
                        }
                    }
                }
                (
                    SketchRelation::Angle {
                        value: value @ Dimension::Literal(_),
                        ..
                    },
                    Quantity::ANGLE,
                ) => {
                    if let Dimension::Literal(ang) = *value {
                        if same_value(ang.get(), *param_val) {
                            *value = Dimension::Parameter(param_id.clone());
                        }
                    }
                }
                _ => {}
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
                    unread_external_link_dims += 1;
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
                    unread_external_link_dims += 1;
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
