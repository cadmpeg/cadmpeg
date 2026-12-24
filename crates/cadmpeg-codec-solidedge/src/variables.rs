// SPDX-License-Identifier: Apache-2.0
//! Document variables, named dimensions, and formula relations
//! (`docs/formats/solidedge.md` §17).
//!
//! Cluster 0 stores variable names and ownership in the `Name Manager object`
//! (`CLSID_JNameMgr`), values in `Double Value Object` (`CLSID_JDoubleValue`)
//! and `CLSID_JDim` (`JDim Object`), and equations in `Assoc subsystem
//! Standard Relation implementation`.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::{Dimension, ParameterRef, RefTarget};
use cadmpeg_ir::design::expr::{
    AddOp, Expression, ExpressionDialect, ExpressionToken, MulOp, Neutral, Node, UnaryOp,
};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::sketch::SketchRelation;
use cadmpeg_ir::design::options::SymmetricMeasure;
use cadmpeg_ir::design::parameter::{
    DesignParameter, ParameterDefinition, ParameterOwner, ParameterValue,
};
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::design::units::{Quantity, Unit, UnitFactor, UnitSymbol, ValueKind};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{Identity, ProductDefinitionId};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FiniteReal, NonNegativeReal};
use cadmpeg_ir::topology::Unstated;

use crate::container::DocStreams;
use crate::extents::MM_PER_M;
use crate::features::{feature_id, function_span};
use crate::layout::{
    assoc_relation_header, assoc_relation_port, double_value_object, extent_slots,
    jdim_kind_header, name_manager_header,
};
use crate::loss::SolidEdgeLossCode;
use crate::psm::{self, Cluster, TypeTable};
use crate::sketches::{constraint_id, extrusion_profiles, sketch_profile_id, LOFT_SECTION_STRIDE};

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
const NM_FINITE_DEPTH_KEY: (u32, u32) = (2, 3);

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
const EPS_LINK_LENGTH: f64 = 1e-9;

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
// resource-cap: MAX_EXPR_DEPTH = 1
const MAX_EXPR_DEPTH: usize = 64;

/// Ownership tag of a `Name Manager object` entry.
#[derive(Debug, Clone, PartialEq, Eq)]
enum OwnerTag {
    None,
    Group { group: u32 },
    Feature { refs: Vec<u32>, x: u32, y: u32 },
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

/// Canonicalized numeric value and quantity read from a variable object.
#[derive(Debug, Clone)]
struct ReadValue {
    kind: Option<ValueKind>,
    unit: Option<Unit>,
    value: f64,
    comment: Option<String>,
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
pub(crate) fn project<'a>(
    ctx: &DecodeContext<'a>,
    snapshot: &DocStreams<'_, 'a>,
    cluster_view: View<'a>,
    definition: &ProductDefinitionId,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let Some(types_entry) = snapshot.stream(psm::TYPE_TABLE_STREAM) else {
        return Ok(());
    };
    let Ok(maps) = psm::open_cluster_maps(
        |path| snapshot.stream(path),
        |entry| snapshot.open(ctx, entry),
    )?
    else {
        return Ok(());
    };
    let types_view = match snapshot.open(ctx, types_entry) {
        Ok(types) => types,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(_) => return Ok(()),
    };
    let Some(types) = psm::TypeTable::parse(types_view.window()) else {
        return Ok(());
    };
    let Some(cluster) = Cluster::parse_many(cluster_view.window(), &maps) else {
        return Ok(());
    };
    project_from_cluster(ctx, &cluster, &types, definition, ir, losses)
}

fn project_from_cluster(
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
    let formulas = collect_formulas(ctx, cluster, types, losses);
    let kept = filter_entries(ctx, cluster, types, entries, losses);
    if kept.is_empty() {
        return Ok(());
    }

    let existing_features = features_in_scope(ir, definition);
    let by_oid: BTreeMap<u32, (ParameterId, Option<Quantity>)> = kept
        .iter()
        .map(|item| {
            let quantity = item.read.as_ref().and_then(|read| match &read.kind {
                Some(ValueKind::Quantity(q)) => Some(*q),
                _ => None,
            });
            (item.entry.object_id, (item.id.clone(), quantity))
        })
        .collect();

    let Some(dialect) = NonBlankString::new("solidedge").map(ExpressionDialect::Native) else {
        return Ok(());
    };
    let mut depth_links = Vec::new();
    let mut dim_links = BTreeMap::new();
    let mut emitted = false;
    for item in kept {
        ctx.charge_entities(1, "project Solid Edge parameter")?;
        let owner = feature_owner(&item.entry.owner, &existing_features);
        let (kind, unit, value) = match &item.read {
            Some(read) => (
                read.kind.clone(),
                read.unit.clone(),
                FiniteReal::new(read.value).map(ParameterValue::Number),
            ),
            None => (None, None, None),
        };
        let target_quantity = match &kind {
            Some(ValueKind::Quantity(q)) => Some(*q),
            _ => None,
        };
        let expression = match formulas.get(&item.entry.object_id) {
            Some(formula) => {
                build_formula_expression(formula, &by_oid, target_quantity, &dialect, losses)
            }
            None => build_literal_expression(item.read.as_ref(), &dialect),
        };
        if let (
            Some(ParameterOwner::Feature(ref fid)),
            OwnerTag::Feature { refs, x, y },
            Some(read),
        ) = (&owner, &item.entry.owner, &item.read)
        {
            if (*x, *y) == NM_FINITE_DEPTH_KEY
                && refs.len() == 1
                && matches!(read.kind, Some(ValueKind::Quantity(Quantity::LENGTH)))
                && read.value > 0.0
            {
                depth_links.push((
                    refs[0],
                    fid.clone(),
                    item.entry.object_id,
                    item.id.clone(),
                    read.value,
                ));
            }
        }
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
            unit,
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
        ensure_scope(ir, definition);
        link_extrude_depths(cluster, types, &existing_features, &depth_links, ir);
        link_sketch_dimensions(&existing_features, &dim_links, ir);
    }
    Ok(())
}

fn features_in_scope(ir: &CadIr, definition: &ProductDefinitionId) -> BTreeSet<FeatureId> {
    let mut stack = Vec::new();
    for scope in &ir.design.scopes {
        if scope.definition == *definition {
            stack.extend(scope.roots.iter().cloned());
        }
    }
    let mut seen = BTreeSet::new();
    let mut features = BTreeSet::new();
    while let Some(container_id) = stack.pop() {
        if !seen.insert(container_id.clone()) {
            continue;
        }
        let Some(container) = ir
            .design
            .containers
            .iter()
            .find(|c| c.id() == &container_id)
        else {
            continue;
        };
        for member in container.members() {
            match member {
                Member::Feature(id) => {
                    features.insert(id.clone());
                }
                Member::Container(nested) => stack.push(nested.clone()),
            }
        }
    }
    features
}

fn ensure_scope(ir: &mut CadIr, definition: &ProductDefinitionId) {
    if ir
        .design
        .scopes
        .iter()
        .all(|scope| scope.definition != *definition)
    {
        ir.design.scopes.push(DesignScope {
            definition: definition.clone(),
            roots: Vec::new(),
            active_configuration: None,
            active_arrangements: BTreeSet::new(),
            occurrences: BTreeMap::new(),
            current: Vec::new(),
            unproduced: BTreeSet::new(),
            unstated: Some(Unstated::Members),
        });
    }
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
            continue;
        };
        let Some(class) = types.class_name(object.form, object.flags) else {
            continue;
        };
        let is_double = DOUBLE_CLASSES.contains(&class);
        let is_dim = DIMENSION_CLASSES.contains(&class);
        if !is_double && !is_dim {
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
            continue;
        }
        let read = if is_double {
            read_double_value(object.bytes)
        } else {
            read_dimension_value(ctx, object.bytes)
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

fn simple_unit(symbol: UnitSymbol, power: i8) -> Option<Unit> {
    Some(Unit(vec![UnitFactor {
        symbol,
        power: std::num::NonZeroI8::new(power)?,
    }]))
}

fn read_double_value(bytes: &[u8]) -> Option<ReadValue> {
    let raw = View::f64_le_at(bytes, double_value_object::VALUE).filter(|v| v.is_finite())?;
    let unit_code = View::u16_le_at(bytes, double_value_object::UNIT)?;
    let (kind, unit, value) = match unit_code {
        1 => (
            Some(ValueKind::Quantity(Quantity::LENGTH)),
            simple_unit(UnitSymbol::Mm, 1),
            raw * MM_PER_M,
        ),
        2 => (
            Some(ValueKind::Quantity(Quantity::ANGLE)),
            simple_unit(UnitSymbol::Rad, 1),
            raw,
        ),
        3 => (
            Some(ValueKind::Quantity(Quantity::of(0, 1, 0, 0))),
            simple_unit(UnitSymbol::Kg, 1),
            raw,
        ),
        13 => (
            Some(ValueKind::Quantity(Quantity::AREA)),
            simple_unit(UnitSymbol::Mm, 2),
            raw * M2_TO_MM2,
        ),
        56 => (
            Some(ValueKind::Quantity(Quantity::of(3, 0, 0, 0))),
            simple_unit(UnitSymbol::Mm, 3),
            raw * M3_TO_MM3,
        ),
        58 => (
            Some(ValueKind::Quantity(Quantity::REAL)),
            Some(Unit::default()),
            raw,
        ),
        _ => (None, None, raw),
    };
    Some(ReadValue {
        kind,
        unit,
        value,
        comment: None,
    })
}

fn read_dimension_value(ctx: &DecodeContext<'_>, bytes: &[u8]) -> Option<ReadValue> {
    let kind_byte = *bytes.get(jdim_kind_header::KIND)?;
    let primary = crate::dimension::value(bytes);
    let tail = parse_jdim_tail(ctx, bytes);
    let raw = match kind_byte {
        4 | 5 => tail.as_ref().map(|(value, _)| *value).or(primary)?,
        _ => primary.or_else(|| tail.as_ref().map(|(value, _)| *value))?,
    };
    if !raw.is_finite() {
        return None;
    }
    let comment = tail.and_then(|(_, comment)| comment);
    let (kind, unit, value) = match kind_byte {
        1 | 2 | 4 | 5 => (
            Some(ValueKind::Quantity(Quantity::LENGTH)),
            simple_unit(UnitSymbol::Mm, 1),
            raw * MM_PER_M,
        ),
        3 | 7 => (
            Some(ValueKind::Quantity(Quantity::ANGLE)),
            simple_unit(UnitSymbol::Rad, 1),
            raw,
        ),
        _ => (None, None, raw),
    };
    Some(ReadValue {
        kind,
        unit,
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
                let x = View::u32_le_at(bytes, at)
                    .ok_or_else(|| format!("entry {ordinal} tag-2 x is truncated"))?;
                let y = View::u32_le_at(bytes, at + 4)
                    .ok_or_else(|| format!("entry {ordinal} tag-2 y is truncated"))?;
                if at + 9 > bytes.len() {
                    return Err(format!("entry {ordinal} tag-2 flag is truncated"));
                }
                at += 9;
                OwnerTag::Feature { refs, x, y }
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
) -> BTreeMap<u32, RelationFormula> {
    let mut out = BTreeMap::new();
    for object in cluster.objects() {
        if types.class_name(object.form, object.flags) != Some(ASSOC_RELATION_CLASS) {
            continue;
        }
        match parse_assoc_relation(ctx, object.bytes) {
            Ok(Some(formula)) => {
                out.entry(formula.output).or_insert(formula);
            }
            Ok(None) => {}
            Err(()) => {
                losses.push(SolidEdgeLossCode::ParameterExpressionUnread.note(format!(
                    "the relation object {:#x} does not read",
                    object.id
                )));
            }
        }
    }
    out
}

fn parse_assoc_relation(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
) -> Result<Option<RelationFormula>, ()> {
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
    let text = ctx
        .utf16le_text(raw, units, false, "Solid Edge relation formula")
        .map_err(|_| ())?;
    if text.starts_with("0M") {
        return Ok(None);
    }
    if !text.starts_with("0E") && !text.starts_with("1E") {
        return Err(());
    }
    Ok(Some(RelationFormula {
        output: output.ok_or(())?,
        inputs,
        text,
    }))
}

fn build_literal_expression(read: Option<&ReadValue>, dialect: &ExpressionDialect) -> Expression {
    if let Some(read) = read {
        if let (Some(ValueKind::Quantity(_)), Some(unit)) = (&read.kind, &read.unit) {
            if let Some(node) = number_node(read.value, unit.clone()) {
                return Expression::Neutral(Neutral(node));
            }
        }
    }
    Expression::Source {
        dialect: dialect.clone(),
        tokens: Vec::new(),
        unplaced: Vec::new(),
    }
}

fn number_node(value: f64, unit: Unit) -> Option<Node<ParameterRef>> {
    if !value.is_finite() {
        return None;
    }
    if value < 0.0 {
        let abs = NonNegativeReal::new(-value)?;
        Some(Node::Unary {
            op: UnaryOp::Negate,
            operand: Box::new(Node::Number { value: abs, unit }),
        })
    } else {
        Some(Node::Number {
            value: NonNegativeReal::new(value)?,
            unit,
        })
    }
}

fn build_formula_expression(
    formula: &RelationFormula,
    by_oid: &BTreeMap<u32, (ParameterId, Option<Quantity>)>,
    target_quantity: Option<Quantity>,
    dialect: &ExpressionDialect,
    losses: &mut Vec<LossNote>,
) -> Expression {
    if let (Some(body), Some(target_q)) = (formula.text.strip_prefix("0E"), target_quantity) {
        let trimmed = body.trim().strip_prefix('=').unwrap_or(body).trim();
        if let Some((node, q)) = parse_arithmetic(trimmed, &formula.inputs, by_oid) {
            if q == target_q {
                return Expression::Neutral(Neutral(node));
            }
        }
    }
    losses.push(SolidEdgeLossCode::ParameterExpressionUnread.note(format!(
        "the formula for variable object {:#x} stays a native source expression",
        formula.output
    )));
    Expression::Source {
        dialect: dialect.clone(),
        tokens: source_tokens(&formula.text, &formula.inputs, by_oid),
        unplaced: Vec::new(),
    }
}

fn source_tokens(
    text: &str,
    inputs: &[u32],
    by_oid: &BTreeMap<u32, (ParameterId, Option<Quantity>)>,
) -> Vec<ExpressionToken<ParameterRef>> {
    let mut tokens = Vec::new();
    let mut buf = String::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'$' {
            let mut j = i + 1;
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                j += 1;
            }
            if j > i + 1 {
                if let Ok(one_based) = text[i + 1..j].parse::<usize>() {
                    if let Some((id, _)) = one_based
                        .checked_sub(1)
                        .and_then(|idx| inputs.get(idx))
                        .and_then(|oid| by_oid.get(oid))
                    {
                        if !buf.is_empty() {
                            tokens.push(ExpressionToken::Text(std::mem::take(&mut buf)));
                        }
                        tokens.push(ExpressionToken::Reference(ParameterRef {
                            target: RefTarget::Parameter(id.clone()),
                            through: None,
                        }));
                        i = j;
                        continue;
                    }
                }
            }
        }
        let ch = text[i..].chars().next().unwrap_or('\0');
        buf.push(ch);
        i += ch.len_utf8();
    }
    if !buf.is_empty() || tokens.is_empty() {
        tokens.push(ExpressionToken::Text(buf));
    }
    tokens
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Plus,
    Minus,
    Star,
    Slash,
    LParen,
    RParen,
    Ref(usize),
    Num(f64),
}

fn tokenize(text: &str) -> Option<Vec<Tok>> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b' ' | b'\t' => i += 1,
            b'+' => {
                out.push(Tok::Plus);
                i += 1;
            }
            b'-' => {
                out.push(Tok::Minus);
                i += 1;
            }
            b'*' => {
                out.push(Tok::Star);
                i += 1;
            }
            b'/' => {
                out.push(Tok::Slash);
                i += 1;
            }
            b'(' => {
                out.push(Tok::LParen);
                i += 1;
            }
            b')' => {
                out.push(Tok::RParen);
                i += 1;
            }
            b'$' => {
                let start = i + 1;
                let mut j = start;
                while j < bytes.len() && bytes[j].is_ascii_digit() {
                    j += 1;
                }
                if j == start {
                    return None;
                }
                let index = text[start..j].parse::<usize>().ok()?;
                if index == 0 {
                    return None;
                }
                out.push(Tok::Ref(index));
                i = j;
            }
            b'0'..=b'9' | b'.' => {
                let start = i;
                let mut has_digit = false;
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    has_digit = true;
                    i += 1;
                }
                if i < bytes.len() && bytes[i] == b'.' {
                    i += 1;
                    while i < bytes.len() && bytes[i].is_ascii_digit() {
                        has_digit = true;
                        i += 1;
                    }
                }
                if !has_digit {
                    return None;
                }
                if i < bytes.len() && matches!(bytes[i], b'e' | b'E') {
                    i += 1;
                    if i < bytes.len() && matches!(bytes[i], b'+' | b'-') {
                        i += 1;
                    }
                    let exp_start = i;
                    while i < bytes.len() && bytes[i].is_ascii_digit() {
                        i += 1;
                    }
                    if i == exp_start {
                        return None;
                    }
                }
                let value = text[start..i].parse::<f64>().ok()?;
                if !value.is_finite() || value < 0.0 {
                    return None;
                }
                out.push(Tok::Num(value));
            }
            _ => return None,
        }
    }
    (!out.is_empty()).then_some(out)
}

fn parse_arithmetic(
    text: &str,
    inputs: &[u32],
    by_oid: &BTreeMap<u32, (ParameterId, Option<Quantity>)>,
) -> Option<(Node<ParameterRef>, Quantity)> {
    let tokens = tokenize(text)?;
    let mut parser = Parser {
        tokens: &tokens,
        pos: 0,
        inputs,
        by_oid,
    };
    let result = parser.expr(0)?;
    (parser.pos == tokens.len()).then_some(result)
}

struct Parser<'a> {
    tokens: &'a [Tok],
    pos: usize,
    inputs: &'a [u32],
    by_oid: &'a BTreeMap<u32, (ParameterId, Option<Quantity>)>,
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Tok> {
        self.tokens.get(self.pos)
    }

    fn expr(&mut self, depth: usize) -> Option<(Node<ParameterRef>, Quantity)> {
        if depth > MAX_EXPR_DEPTH {
            return None;
        }
        let (mut node, qty) = self.term(depth + 1)?;
        while let Some(op) = match self.peek() {
            Some(Tok::Plus) => Some(AddOp::Add),
            Some(Tok::Minus) => Some(AddOp::Subtract),
            _ => None,
        } {
            self.pos += 1;
            let (rhs, rhs_q) = self.term(depth + 1)?;
            if rhs_q != qty {
                return None;
            }
            node = Node::add(node, op, rhs);
        }
        Some((node, qty))
    }

    fn term(&mut self, depth: usize) -> Option<(Node<ParameterRef>, Quantity)> {
        if depth > MAX_EXPR_DEPTH {
            return None;
        }
        let (mut node, mut qty) = self.unary(depth + 1)?;
        while let Some((op, sign)) = match self.peek() {
            Some(Tok::Star) => Some((MulOp::Multiply, 1_i8)),
            Some(Tok::Slash) => Some((MulOp::Divide, -1_i8)),
            _ => None,
        } {
            self.pos += 1;
            let (rhs, rhs_q) = self.unary(depth + 1)?;
            qty = qty.combined(rhs_q, sign)?;
            node = Node::mul(node, op, rhs);
        }
        Some((node, qty))
    }

    fn unary(&mut self, depth: usize) -> Option<(Node<ParameterRef>, Quantity)> {
        if depth > MAX_EXPR_DEPTH {
            return None;
        }
        match self.peek() {
            Some(Tok::Plus) => {
                self.pos += 1;
                self.unary(depth + 1)
            }
            Some(Tok::Minus) => {
                self.pos += 1;
                let (operand, qty) = self.unary(depth + 1)?;
                Some((
                    Node::Unary {
                        op: UnaryOp::Negate,
                        operand: Box::new(operand),
                    },
                    qty,
                ))
            }
            _ => self.primary(depth + 1),
        }
    }

    fn primary(&mut self, depth: usize) -> Option<(Node<ParameterRef>, Quantity)> {
        if depth > MAX_EXPR_DEPTH {
            return None;
        }
        match self.peek()?.clone() {
            Tok::Num(value) => {
                self.pos += 1;
                Some((
                    Node::Number {
                        value: NonNegativeReal::new(value)?,
                        unit: Unit::default(),
                    },
                    Quantity::REAL,
                ))
            }
            Tok::Ref(one_based) => {
                self.pos += 1;
                let oid = *self.inputs.get(one_based.checked_sub(1)?)?;
                let (id, qty) = self.by_oid.get(&oid)?;
                Some((
                    Node::Reference(ParameterRef {
                        target: RefTarget::Parameter(id.clone()),
                        through: None,
                    }),
                    (*qty)?,
                ))
            }
            Tok::LParen => {
                self.pos += 1;
                let inner = self.expr(depth + 1)?;
                if !matches!(self.peek(), Some(Tok::RParen)) {
                    return None;
                }
                self.pos += 1;
                Some(inner)
            }
            _ => None,
        }
    }
}

/// Binds each `tag == 2, (2, 3)` finite-depth parameter onto the span of its
/// owning `Extrude` feature when the feature's depth slot names the parameter
/// object and its literal matches the parameter value.
fn link_extrude_depths(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    scope_features: &BTreeSet<FeatureId>,
    links: &[(u32, FeatureId, u32, ParameterId, f64)],
    ir: &mut CadIr,
) {
    for &(feature_oid, ref fid, param_oid, ref param_id, value_mm) in links {
        if !scope_features.contains(fid) {
            continue;
        }
        let Some(object) = cluster.object(feature_oid) else {
            continue;
        };
        let Some((function, end)) = function_span(&object) else {
            continue;
        };
        if function != "JMProtrusionFunction" && function != "JMCutoutFunction" {
            continue;
        }
        let Ok(profiles) = extrusion_profiles(cluster, types, &object, end) else {
            continue;
        };
        if depth_slot_object(object.bytes, end, profiles.len()) != Some(param_oid) {
            continue;
        }
        let Some(feature) = ir
            .design
            .features
            .iter_mut()
            .find(|feature| feature.id == *fid)
        else {
            continue;
        };
        let FeatureOperation::Extrude(extrude) = &mut feature.definition.operation else {
            continue;
        };
        let tol = EPS_LINK_LENGTH * value_mm.max(1.0);
        match &mut extrude.span {
            Some(Span::Between { start, end }) if matches!(**start, Limit::AtOrigin) => {
                if let Limit::Amount(Dimension::Literal(len)) = **end {
                    if (len.get() - value_mm).abs() <= tol {
                        **end = Limit::Amount(Dimension::Parameter(param_id.clone()));
                    }
                }
            }
            Some(Span::Symmetric {
                amount: Some(amount @ Dimension::Literal(_)),
                measure: Some(SymmetricMeasure::Total),
                limit: None,
            }) => {
                if let Dimension::Literal(len) = *amount {
                    if (len.get() - value_mm).abs() <= tol {
                        *amount = Dimension::Parameter(param_id.clone());
                    }
                }
            }
            _ => {}
        }
    }
}

/// Binds each sketch dimension constraint whose member object identifier
/// matches a named `CLSID_JDim` parameter in the same scope when its literal
/// quantity and value agree.
fn link_sketch_dimensions(
    scope_features: &BTreeSet<FeatureId>,
    links: &BTreeMap<u32, (ParameterId, Quantity, f64)>,
    ir: &mut CadIr,
) {
    if links.is_empty() {
        return;
    }
    let scope_sketches: BTreeMap<_, u32> = ir
        .design
        .sketches
        .iter()
        .filter(|sketch| scope_features.contains(&sketch.owner))
        .filter_map(|sketch| sketch_profile_id(&sketch.id).map(|oid| (sketch.id.clone(), oid)))
        .collect();
    if scope_sketches.is_empty() {
        return;
    }
    for constraint in &mut ir.design.sketch_constraints {
        if constraint.name.is_some() {
            continue;
        }
        let Some(&profile) = scope_sketches.get(&constraint.sketch) else {
            continue;
        };
        let Some((_, key)) = constraint.id.as_str().rsplit_once('#') else {
            continue;
        };
        let Some((profile_s, member_s)) = key.split_once('-') else {
            continue;
        };
        let (Ok(id_profile), Ok(member)) = (profile_s.parse::<u32>(), member_s.parse::<u32>())
        else {
            continue;
        };
        if id_profile != profile || constraint.id != constraint_id(profile, member) {
            continue;
        }
        let Some((param_id, qty, param_val)) = links.get(&member) else {
            continue;
        };
        let tol = EPS_LINK_LENGTH * param_val.abs().max(1.0);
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
                    if (len.get() - param_val).abs() <= tol {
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
                    if (ang.get() - param_val).abs() <= tol {
                        *value = Dimension::Parameter(param_id.clone());
                    }
                }
            }
            _ => {}
        }
    }
}

fn depth_slot_object(bytes: &[u8], end: usize, profile_count: usize) -> Option<u32> {
    let shift = profile_count
        .checked_sub(1)?
        .checked_mul(LOFT_SECTION_STRIDE)?;
    let at = end.checked_add(shift)?.checked_add(extent_slots::DEPTH)?;
    View::u32_le_at(bytes, at)
}

#[cfg(test)]
mod tests;
