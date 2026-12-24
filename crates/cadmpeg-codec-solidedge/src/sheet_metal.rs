// SPDX-License-Identifier: Apache-2.0
//! Sheet-metal rule and base tab (`docs/formats/solidedge.md` §15): the
//! document variable table states one rule, and a `JMBaseTabFunction`
//! feature states a flat wall of the rule's thickness over its profile.
//!
//! A table that does not read adds `sheet-metal.rule-unread`; a base tab that
//! does not read stays unresolved and adds `sheet-metal.base-tab-unread`.
//! Stored lengths are metres; the design states millimetres.

use std::collections::{BTreeMap, BTreeSet};

use crate::container::DocStreams;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::{FeatureId, SheetMetalRuleId};
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::sheet_metal::{
    BendAllowance, BendSpec, NormalSide, Relief, SheetMetal, SheetMetalKind, SheetMetalRule,
};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FiniteReal, Length, NonNegativeLength, PositiveLength};

use crate::extents::{
    double_slot, entity_pick_filter, is, measure_slot, optional_double_slot, slot, MM_PER_M,
    SIDE_AGAINST, SIDE_ALONG,
};
use crate::features::{feature_id, feature_indices, part_functions, Listed};
use crate::layout::{variable_record as record, variable_table_header as header};
use crate::loss::SolidEdgeLossCode;
use crate::psm::{Cluster, TypeTable};
use crate::sketches::{tab_profiles, BASE_TAB_FUNCTION, INSERT_BEND_FUNCTION, TAB_FUNCTION};
use cadmpeg_ir::design::ops::sheet_metal::RadiusSide;
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve};
use cadmpeg_ir::design::selection::{Anchor, Members, PickTarget, Picked, Picks, Selection};
use cadmpeg_ir::scalar::Angle;
use cadmpeg_ir::topology::Unstated;

/// The stream that lists the document variables.
pub(crate) const STREAM: &str = "CustomPropertyVariableInfo";

/// The variable indices of §15.1.
const THICKNESS: usize = 4;
const BEND_RADIUS: usize = 5;
const RELIEF_WIDTH: usize = 6;
const RELIEF_LENGTH: usize = 7;
const NEUTRAL_FACTOR: usize = 8;
const MIN_ARC_LENGTH: usize = 9;
const DEVIATIONAL_TOLERANCE: usize = 10;
const BEND_DEDUCTION: usize = 11;
const BEND_ALLOWANCE: usize = 12;
const BEND_METHOD: usize = 13;
/// The key encodes `(variable_id << 24) | group`: group `2` names physical-
/// property records `1..=3`, and group `0` names sheet-metal rule records
/// `4..=13` (§15.1).
const KEY_GROUP_MASK: u32 = 0x00FF_FFFF;
const KEY_LOW_GROUP: u32 = 2;
const KEY_ORDINAL_SHIFT: u32 = 24;
/// Physical-property key ids stored in group [`KEY_LOW_GROUP`]: density (1),
/// accuracy (2), and weld-bead density (3).
const PHYS_DENSITY: usize = 1;
const PHYS_KEY_FIRST: usize = 1;
const PHYS_KEY_LAST: usize = 3;
/// The largest variable identifier stored in bits 24..31.
const KEY_ORDINAL_MAX: usize = 0xFF;
/// The number of index slots the reader keeps.
const SLOTS: usize = BEND_METHOD + 1;

/// The unit types of §15.1: length, density and unitless.
const UNIT_TYPES: [u16; 3] = [1, 16, 58];
/// The unit type of the density.
const UNIT_DENSITY: u16 = 16;
/// The integral bend-method codes the reader states as an integer.
const METHOD_CODE_MAX: i32 = 255;
/// The bend-method codes of §15.1.
const METHOD_NEUTRAL_FACTOR: f64 = 0.0;
const METHOD_BEND_DEDUCTION: f64 = 1.0;
const METHOD_BEND_ALLOWANCE: f64 = 2.0;

/// The stored value of each variable index.
type Variables = [Option<f64>; SLOTS];

fn rule_id() -> SheetMetalRuleId {
    SheetMetalRuleId::from(cadmpeg_ir::ids::Identity::compose(
        &cadmpeg_ir::identity_namespace!("solidedge", "design", "sheet-metal-rule"),
        cadmpeg_ir::identity_key!("root"),
    ))
}

/// The variable identified by a record's `key` field (§15.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TableKey {
    /// Physical-property record in group 2 (ids 1..=3).
    Physical(usize),
    /// Sheet-metal rule record in group 0 (ids 4..=13).
    SheetMetal(usize),
    /// Unrelated variable record in group 0 (id 1 or ids 14..=255).
    Other,
}

/// Decodes a record `key` independently of its row `index`.
fn decode_key(key: u32) -> Option<TableKey> {
    let group = key & KEY_GROUP_MASK;
    let id = usize::try_from(key >> KEY_ORDINAL_SHIFT).ok()?;
    if group == KEY_LOW_GROUP && (PHYS_KEY_FIRST..=PHYS_KEY_LAST).contains(&id) {
        Some(TableKey::Physical(id))
    } else if group == 0 && (THICKNESS..=BEND_METHOD).contains(&id) {
        Some(TableKey::SheetMetal(id))
    } else if group == 0 && (id == 1 || (SLOTS..=KEY_ORDINAL_MAX).contains(&id)) {
        Some(TableKey::Other)
    } else {
        None
    }
}

/// The decoded physical density and sheet-metal rule variables of the table.
struct Table {
    sheet_metal: Variables,
    density: Option<(f64, u16)>,
}

/// The values of the variable table `bytes`, keyed by variable key rather than
/// row index.
fn read_table(bytes: &[u8]) -> Result<Table, String> {
    let count = View::u32_le_at(bytes, header::COUNT)
        .ok_or_else(|| "the table has no record count".to_owned())?;
    let version = View::u32_le_at(bytes, header::VERSION)
        .ok_or_else(|| "the table has no version".to_owned())?;
    if version != header::VERSION_VALUE {
        return Err(format!("the table version {version} is not 1"));
    }
    let count = usize::try_from(count).map_err(|_| "the record count is too large".to_owned())?;
    let body = bytes
        .len()
        .checked_sub(header::LEN)
        .ok_or_else(|| "the table is shorter than its header".to_owned())?;
    if count > body / record::LEN {
        return Err(format!(
            "the table states {count} record(s) and holds {body} byte(s) of records"
        ));
    }
    let mut found: Variables = [None; SLOTS];
    let mut density = None;
    let mut seen_physical = 0_u32;
    for ordinal in 0..count {
        let at = header::LEN + ordinal * record::LEN;
        let _index = View::u32_le_at(bytes, at + record::INDEX)
            .ok_or_else(|| "a record is truncated".to_owned())?;
        let key = View::u32_le_at(bytes, at + record::KEY)
            .ok_or_else(|| "a record is truncated".to_owned())?;
        let object = View::u32_le_at(bytes, at + record::OBJECT)
            .ok_or_else(|| "a record is truncated".to_owned())?;
        let unit = View::u16_le_at(bytes, at + record::UNIT)
            .ok_or_else(|| "a record is truncated".to_owned())?;
        let reserved = View::u16_le_at(bytes, at + record::RESERVED)
            .ok_or_else(|| "a record is truncated".to_owned())?;
        let Some(decoded_key) = decode_key(key) else {
            return Err(format!("record {ordinal} does not match the record layout"));
        };
        if object == 0 || !UNIT_TYPES.contains(&unit) || reserved != record::RESERVED_VALUE {
            return Err(format!("record {ordinal} does not match the record layout"));
        }
        let value = View::f64_le_at(bytes, at + record::VALUE)
            .filter(|value| value.is_finite())
            .ok_or_else(|| format!("record {ordinal} does not hold a finite value"))?;
        match decoded_key {
            TableKey::Physical(id) => {
                let bit = 1_u32 << id;
                if seen_physical & bit != 0 {
                    return Err(format!("physical key {key:#x} is listed twice"));
                }
                seen_physical |= bit;
                if id == PHYS_DENSITY {
                    density = Some((value, unit));
                }
            }
            TableKey::SheetMetal(id) => {
                let Some(slot) = found.get_mut(id) else {
                    continue;
                };
                if slot.replace(value).is_some() {
                    return Err(format!("sheet-metal key {key:#x} is listed twice"));
                }
            }
            TableKey::Other => {}
        }
    }
    Ok(Table {
        sheet_metal: found,
        density,
    })
}

/// The values of the variable table `bytes`, by sheet-metal variable id.
fn variables(bytes: &[u8]) -> Result<Variables, String> {
    read_table(bytes).map(|table| table.sheet_metal)
}

/// The density that the variable table `bytes` lists, in kilograms per cubic
/// metre.
pub(crate) fn density(bytes: &[u8]) -> Result<Option<f64>, String> {
    match read_table(bytes)?.density {
        None => Ok(None),
        Some((density, UNIT_DENSITY)) => Ok(Some(density)),
        Some(_) => Err("the density record has another unit type".into()),
    }
}

fn millimetres(metres: f64) -> Option<Length> {
    Length::new(metres * MM_PER_M)
}

fn positive(metres: f64) -> Option<Dimension<PositiveLength>> {
    PositiveLength::new(metres * MM_PER_M).map(Dimension::Literal)
}

fn option_key(name: &str) -> Option<CodecName> {
    CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), name)
}

/// The rule the variables state, with a loss for a bend method it does not
/// read. `Err` where the thickness is not a positive length.
fn rule(
    values: &Variables,
    scope: &ProductDefinitionId,
    losses: &mut Vec<LossNote>,
) -> Result<Option<SheetMetalRule>, String> {
    let Some(thickness) = values[THICKNESS] else {
        return Ok(None);
    };
    let thickness = positive(thickness)
        .ok_or_else(|| format!("the material thickness {thickness} is not positive"))?;
    let radius = values[BEND_RADIUS]
        .filter(|v| *v > 0.0)
        .and_then(|metres| PositiveLength::new(metres * MM_PER_M))
        .map(|radius| Dimension::Literal(NonNegativeLength::from(radius)));
    let width = values[RELIEF_WIDTH].and_then(positive);
    let depth = values[RELIEF_LENGTH].and_then(positive);
    let mut unstated = Vec::new();
    if let (None, Some(value)) = (&radius, values[BEND_RADIUS]) {
        losses.push(SolidEdgeLossCode::SheetMetalBendValueUnstated.note(format!(
            "the bend radius {value} is not a positive length; it stays the native option \
             bend_radius and the rule states no bend radius"
        )));
        unstated.push(("bend_radius", BEND_RADIUS));
    }
    for (field, what, name, index) in [
        (&width, "relief width", "relief_width", RELIEF_WIDTH),
        (&depth, "relief length", "relief_length", RELIEF_LENGTH),
    ] {
        if let (None, Some(value)) = (field, values[index]) {
            losses.push(SolidEdgeLossCode::SheetMetalReliefUnstated.note(format!(
                "the {what} {value} is not a positive length, which the relief of the rule cannot \
                 hold; it stays the native option {name}"
            )));
            unstated.push((name, index));
        }
    }
    let relief = (width.is_some() || depth.is_some()).then_some(Relief {
        shape: None,
        width,
        width_ratio: None,
        depth,
    });
    let method = values[BEND_METHOD];
    let allowance = match (method, values[NEUTRAL_FACTOR]) {
        (Some(code), Some(factor)) if is(code, METHOD_NEUTRAL_FACTOR) => {
            FiniteReal::new(factor).map(|factor| BendAllowance::KFactor(Dimension::Literal(factor)))
        }
        (Some(code), None) if is(code, METHOD_NEUTRAL_FACTOR) => {
            losses.push(SolidEdgeLossCode::SheetMetalBendMethodUnread.note(
                "the bend method is the neutral factor and the table lists no neutral factor; the \
                 rule states no bend allowance",
            ));
            None
        }
        (Some(code), _) if is(code, METHOD_BEND_DEDUCTION) || is(code, METHOD_BEND_ALLOWANCE) => {
            let (method, option) = if is(code, METHOD_BEND_DEDUCTION) {
                ("bend deduction", "bend_deduction")
            } else {
                ("bend allowance", "bend_allowance")
            };
            losses.push(SolidEdgeLossCode::SheetMetalBendValueUnstated.note(format!(
                "the bend method is the {method}, which the rule states only as the native option \
                 {option}; the rule states no bend allowance"
            )));
            None
        }
        (Some(code), _) => {
            losses.push(SolidEdgeLossCode::SheetMetalBendMethodUnread.note(format!(
                "the bend method {code} is not a method of §15.1; the rule states no bend \
                 allowance"
            )));
            None
        }
        (None, _) => {
            losses.push(
                SolidEdgeLossCode::SheetMetalBendMethodUnread
                    .note("the table lists no bend method; the rule states no bend allowance"),
            );
            None
        }
    };
    let mut source_settings = NativeOptions::new();
    if let Some(code) = method
        .and_then(code_of)
        .filter(|&code| code <= i64::from(METHOD_CODE_MAX))
    {
        if let Some(key) = option_key("bend_method") {
            source_settings.insert(key, NativeOption::Integer(Dimension::Literal(code)));
        }
    }
    let mut native_options = NativeOptions::new();
    for (name, index) in [
        ("minimum_arc_length", MIN_ARC_LENGTH),
        ("deviational_tolerance", DEVIATIONAL_TOLERANCE),
        ("bend_deduction", BEND_DEDUCTION),
        ("bend_allowance", BEND_ALLOWANCE),
    ]
    .into_iter()
    .chain(unstated)
    {
        if let (Some(key), Some(length)) = (option_key(name), values[index].and_then(millimetres)) {
            native_options.insert(key, NativeOption::Length(Dimension::Literal(length)));
        }
    }
    Ok(Some(SheetMetalRule {
        id: rule_id(),
        scope: scope.clone(),
        name: None,
        thickness: Some(thickness),
        bend: BendSpec {
            radius,
            radius_side: None,
            relief,
        },
        allowance,
        native_options,
        source_settings,
        native_ref: None,
    }))
}

/// State the sheet-metal rule of the variable table, when it lists the
/// material thickness. A table that does not read adds
/// `sheet-metal.rule-unread`.
pub(crate) fn project_rule<'a>(
    ctx: &DecodeContext<'a>,
    snapshot: &DocStreams<'_, 'a>,
    definition: &ProductDefinitionId,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let Some(entry) = snapshot.stream(STREAM) else {
        return Ok(());
    };
    let stream = match snapshot.open(ctx, entry) {
        Ok(stream) => stream,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(error) => {
            losses.push(SolidEdgeLossCode::SheetMetalRuleUnread.note(format!(
                "the {STREAM} stream could not be read: {error}; no sheet-metal rule is stated"
            )));
            return Ok(());
        }
    };
    let mut notes = Vec::new();
    match variables(stream.window()).and_then(|values| rule(&values, definition, &mut notes)) {
        Ok(Some(rule)) => {
            ctx.charge_entities(1, "project Solid Edge sheet-metal rule")?;
            losses.extend(notes);
            ir.design.sheet_metal_rules.push(rule);
        }
        Ok(None) => {}
        Err(reason) => losses.push(SolidEdgeLossCode::SheetMetalRuleUnread.note(format!(
            "the {STREAM} stream does not read: {reason}; no sheet-metal rule is stated"
        ))),
    }
    Ok(())
}

/// State the design scope that a sheet-metal rule names, when no feature
/// timeline states it.
pub(crate) fn complete_scope(ir: &mut CadIr) {
    let design = &mut ir.design;
    for rule in &design.sheet_metal_rules {
        if design
            .scopes
            .iter()
            .all(|scope| scope.definition != rule.scope)
        {
            design.scopes.push(DesignScope {
                definition: rule.scope.clone(),
                roots: Vec::new(),
                active_configuration: None,
                active_arrangements: BTreeSet::new(),
                occurrences: BTreeMap::new(),
                current: Vec::new(),
                unproduced: BTreeSet::new(),
                unstated: Some(cadmpeg_ir::topology::Unstated::Members),
            });
        }
    }
}

fn wall(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &crate::psm::Object<'_>,
    end: usize,
    ir: &CadIr,
    id: &FeatureId,
    is_tab: bool,
) -> Result<FeatureOperation, String> {
    let tab = tab_profiles(object, end, types.has_legacy_feature_storage())?;
    let what = if is_tab { "tab" } else { "base tab" };
    if tab.profiles.is_empty() {
        return Err("the tab stores no profile".to_owned());
    }
    let selection =
        crate::sketches::profiles_selection(ir, cluster, types, id, &tab.profiles, false, what)?;
    let (thickness_after, side_after) = if is_tab {
        (tab.first_slot + 28, tab.first_slot)
    } else {
        (tab.first_slot, tab.first_slot + 28)
    };
    let thickness = double_slot(cluster, types, object, end, thickness_after, "thickness")?;
    let thickness =
        positive(thickness).ok_or_else(|| format!("the thickness {thickness} is not positive"))?;
    let side_raw = double_slot(cluster, types, object, end, side_after, "side")?;
    let mut native_options = BTreeMap::new();
    let side = if is_tab {
        if let (Some(key), Some(value)) = (option_key("tab_side_code"), FiniteReal::new(side_raw)) {
            native_options.insert(key, NativeOption::Real(Dimension::Literal(value)));
        }
        None
    } else if is(side_raw, SIDE_ALONG) {
        Some(NormalSide::Along)
    } else if is(side_raw, SIDE_AGAINST) {
        Some(NormalSide::Against)
    } else {
        return Err(format!("the side value {side_raw} is not 1 or 2"));
    };
    Ok(FeatureOperation::SheetMetal(Box::new(SheetMetal {
        kind: SheetMetalKind::Wall {
            profile: selection,
            thickness: Some(thickness),
            side,
            rule: ir
                .design
                .sheet_metal_rules
                .first()
                .map(|rule| rule.id.clone()),
        },
        allowance: None,
        native_options,
        source_settings: BTreeMap::new(),
    })))
}

/// State each base tab as a wall. A feature that does not read keeps its
/// unresolved operation and adds `sheet-metal.base-tab-unread`.
pub(crate) fn project_base_tabs(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    let feature_indices = feature_indices(&ir.design.features);
    for (object_id, _, object, end) in part_functions(cluster, types, listed, |function| {
        function == BASE_TAB_FUNCTION
    }) {
        let id = feature_id(object_id);
        match wall(cluster, types, &object, end, ir, &id, false) {
            Ok(operation) => {
                if let Some(feature) = feature_indices
                    .get(&id)
                    .and_then(|&index| ir.design.features.get_mut(index))
                {
                    feature.definition.operation = operation;
                }
            }
            Err(reason) => losses.push(SolidEdgeLossCode::SheetMetalBaseTabUnread.note(format!(
                "the base tab of feature object {object_id:#x} does not read: {reason}; the feature stays \
                 unresolved"
            ))),
        }
    }
}

/// State each `JMTabFunction` as a wall with `sheet-metal.tab-assumed`.
pub(crate) fn project_tabs(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    let feature_indices = feature_indices(&ir.design.features);
    for (object_id, _, object, end) in
        part_functions(cluster, types, listed, |function| function == TAB_FUNCTION)
    {
        let id = feature_id(object_id);
        match wall(cluster, types, &object, end, ir, &id, true) {
            Ok(operation) => {
                if let Some(feature) = feature_indices
                    .get(&id)
                    .and_then(|&index| ir.design.features.get_mut(index))
                {
                    feature.definition.operation = operation;
                }
                losses.push(SolidEdgeLossCode::SheetMetalTabAssumed.note(format!(
                    "feature object {object_id:#x}: the tab uses the profile and thickness slots swapped relative to a base tab; its side value is kept as native option solidedge:tab_side_code because the side meaning is not settled, and tab attachment options are not read"
                )));
            }
            Err(reason) => losses.push(SolidEdgeLossCode::SheetMetalBaseTabUnread.note(format!(
                "the tab of feature object {object_id:#x} does not read: {reason}; the feature stays unresolved"
            ))),
        }
    }
}

fn insert_bend(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &crate::psm::Object<'_>,
    end: usize,
    ir: &CadIr,
    id: &FeatureId,
) -> Result<(FeatureOperation, Vec<String>), String> {
    let profile = slot(object, end, crate::sketches::PROFILE_AFTER_NAME_SHORT)?;
    let selection = crate::sketches::profiles_selection(
        ir,
        cluster,
        types,
        id,
        &[profile],
        false,
        "insert bend",
    )?;
    let sketch = crate::sketches::stated_sketch(ir, id, profile, "insert bend")?;
    let selected_ids = entity_pick_filter(ir, &sketch, &selection);
    let mut lines = ir.design.sketch_entities.iter().filter(|entity| {
        let in_profile = match &selected_ids {
            Some(ids) => ids.contains(&entity.id),
            None => entity.sketch == sketch,
        };
        in_profile
            && matches!(
                entity.definition,
                EntityDefinition::Free(PlanarCurve::Line { .. })
            )
    });
    let line_entity = lines
        .next()
        .ok_or_else(|| "the insert-bend profile states no line".to_owned())?;
    if lines.next().is_some() {
        return Err("the insert-bend profile states more than one line".to_owned());
    }
    let radius_metres = double_slot(
        cluster,
        types,
        object,
        end,
        crate::layout::insert_bend_slots::RADIUS,
        "bend radius",
    )?;
    let radius = NonNegativeLength::new(radius_metres * MM_PER_M)
        .map(Dimension::Literal)
        .ok_or_else(|| format!("the bend radius {radius_metres} is not non-negative"))?;
    let angle_rad = measure_slot(
        cluster,
        types,
        object,
        end,
        crate::layout::insert_bend_slots::ANGLE,
        "bend angle",
    )?;
    let angle = Angle::new(angle_rad)
        .map(Dimension::Literal)
        .ok_or_else(|| format!("the bend angle {angle_rad} is not finite"))?;
    let mut native_options = NativeOptions::new();
    let mut unread_options = Vec::new();
    for (after, name, is_length) in [
        (
            crate::layout::insert_bend_slots::THICKNESS,
            "thickness",
            true,
        ),
        (
            crate::layout::insert_bend_slots::CODE_1,
            "bend_code_1",
            false,
        ),
        (
            crate::layout::insert_bend_slots::CODE_2,
            "bend_code_2",
            false,
        ),
        (
            crate::layout::insert_bend_slots::CODE_3,
            "bend_code_3",
            false,
        ),
        (
            crate::layout::insert_bend_slots::NEUTRAL_FACTOR,
            "neutral_factor",
            false,
        ),
    ] {
        match optional_double_slot(cluster, types, object, end, after, name) {
            Ok(None) => {}
            Ok(Some(value)) => {
                let option = if is_length {
                    millimetres(value).map(|v| NativeOption::Length(Dimension::Literal(v)))
                } else {
                    FiniteReal::new(value).map(|v| NativeOption::Real(Dimension::Literal(v)))
                };
                match option {
                    Some(option) => {
                        if let Some(key) = option_key(name) {
                            native_options.insert(key, option);
                        }
                    }
                    None => unread_options.push(format!("{name}: value {value} is not valid")),
                }
            }
            Err(reason) => unread_options.push(format!("{name}: {reason}")),
        }
    }
    let line = Selection {
        at: Anchor::Input,
        picks: Picks::Named(
            Members::new(vec![Picked {
                target: PickTarget::SketchEntity(line_entity.id.clone()),
                context: None,
                native: None,
                domain: None,
                witness: None,
                resolved: None,
                resolution: None,
            }])
            .map_err(|_| "the bend line selection is invalid".to_owned())?,
        ),
        native: None,
    };
    Ok((
        FeatureOperation::SheetMetal(Box::new(SheetMetal {
            kind: SheetMetalKind::Bend {
                line,
                angle: Some(angle),
                radius: Some(radius),
                radius_side: Some(RadiusSide::Inside),
                flat_length: None,
                zone: None,
                line_face: None,
                fixed_side: None,
            },
            allowance: None,
            native_options,
            source_settings: BTreeMap::new(),
        })),
        unread_options,
    ))
}

/// State each `JMInsertBendFunction` as a bend with
/// `sheet-metal.insert-bend-assumed`.
pub(crate) fn project_insert_bends(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    let feature_indices = feature_indices(&ir.design.features);
    for (object_id, _, object, end) in part_functions(cluster, types, listed, |function| {
        function == INSERT_BEND_FUNCTION
    }) {
        let id = feature_id(object_id);
        match insert_bend(cluster, types, &object, end, ir, &id) {
            Ok((operation, unread_options)) => {
                if let Some(feature) = feature_indices
                    .get(&id)
                    .and_then(|&index| ir.design.features.get_mut(index))
                {
                    feature.definition.operation = operation;
                    feature.unstated = Some(Unstated::Members);
                }
                for detail in unread_options {
                    losses.push(SolidEdgeLossCode::SheetMetalBendOperandUnread.note(format!(
                        "the insert bend of feature object {object_id:#x} does not read {detail}"
                    )));
                }
                losses.push(SolidEdgeLossCode::SheetMetalInsertBendAssumed.note(format!(
                    "feature object {object_id:#x}: the inserted bend assumes inside radius at +208 and deflection angle at +236 over its single sketch line; fixed side, bend zone, line face, neutral factor, thickness, option codes, and the scalar at +284 stay unstated or native and could differ"
                )));
            }
            Err(reason) => losses.push(SolidEdgeLossCode::SheetMetalBendOperandUnread.note(
                format!(
                    "the insert bend of feature object {object_id:#x} does not read: {reason}; the feature stays unresolved"
                ),
            )),
        }
    }
}

/// A whole-number code stored as an `f64`.
fn code_of(value: f64) -> Option<i64> {
    const CODE_MAX: i32 = 1023;
    (0..=CODE_MAX)
        .find(|n| is(value, f64::from(*n)))
        .map(i64::from)
}

pub(crate) mod contour;
pub(crate) mod corner;
pub(crate) mod flange;
pub(crate) mod hem;
pub(crate) mod unfold;

#[cfg(test)]
mod tests;
