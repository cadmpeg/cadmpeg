// SPDX-License-Identifier: Apache-2.0
//! Sheet-metal rule and base tab (`docs/formats/solidedge.md` §15): the
//! document variable table states one rule, and a `JMBaseTabFunction`
//! feature states a flat wall of the rule's thickness over its profile.
//!
//! A table that does not read adds `sheet-metal.rule-unread`; a base tab that
//! does not read stays unresolved and adds `sheet-metal.base-tab-unread`.
//! Stored lengths are metres; the design states millimetres.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use crate::container::DocStreams;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::expr::{AddOp, BendVariable, Expression, MulOp, Neutral, Node};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::{FeatureId, SheetMetalRuleId};
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::sheet_metal::{
    k_factor_in_sheet, AngleRange, BendAllowance, BendEquations, BendQuantity, BendSpec,
    BendTableAngle, NormalSide, Relief, SheetMetal, SheetMetalKind, SheetMetalRule,
};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::units::{Unit, UnitSymbol};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FiniteReal, Length};

use crate::extents::{entity_pick_filter, nonnegative_length, positive_length, slot, FeatureSlots};
use crate::feature_list::{project_part_functions, Listed};
use crate::layout::{variable_record as record, variable_table_header as header};
use crate::loss::SolidEdgeLossCode;
use crate::psm::{Cluster, TypeTable};
use crate::sketches::{tab_profiles, BASE_TAB_FUNCTION, INSERT_BEND_FUNCTION, TAB_FUNCTION};
use crate::slots::ScalarSlot::{Double, Measure};
use crate::slots::{is, single_side};
use crate::units::MM_PER_M;
use cadmpeg_ir::design::ops::sheet_metal::RadiusSide;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::design::selection::{Anchor, Members, PickTarget, Picked, Picks, Selection};
use cadmpeg_ir::scalar::Angle;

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
const PHYS_DENSITY: usize = 1;
const PHYS_KEY_FIRST: usize = 1;
const PHYS_KEY_LAST: usize = 3;
/// The largest variable identifier stored in bits 24..31.
const KEY_ORDINAL_MAX: usize = 0xFF;
const SLOTS: usize = BEND_METHOD + 1;

/// The unit types of §15.1: length, density and unitless.
const UNIT_TYPES: [u16; 3] = [1, 16, 58];
const UNIT_DENSITY: u16 = 16;
const METHOD_CODE_MAX: i32 = 255;
/// The bend-method codes of §15.1.
const METHOD_NEUTRAL_FACTOR: f64 = 0.0;
const METHOD_BEND_DEDUCTION: f64 = 1.0;
const METHOD_BEND_ALLOWANCE: f64 = 2.0;

type Variables = [Option<f64>; SLOTS];
pub(crate) type VariableObjects = [Option<u32>; SLOTS];

fn rule_id() -> SheetMetalRuleId {
    SheetMetalRuleId::from(cadmpeg_ir::ids::Identity::compose(
        &cadmpeg_ir::identity_namespace!("solidedge", "design", "sheet-metal-rule"),
        cadmpeg_ir::identity_key!("root"),
    ))
}

/// The variable identified by a record's `key` field (§15.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TableKey {
    Physical(usize),
    SheetMetal(usize),
    Other,
}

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

struct Table {
    sheet_metal: Variables,
    objects: VariableObjects,
    /// The density and its unit type, or why its record does not read.
    density: Result<Option<(f64, u16)>, String>,
    /// Why each other record that does not read is left out.
    unread: Vec<String>,
}

fn read_table(bytes: &[u8]) -> Result<Table, String> {
    let version = View::u32_le_at(bytes, header::VERSION)
        .ok_or_else(|| "the table has no version".to_owned())?;
    if version != header::VERSION_VALUE {
        return Err(format!("the table version {version} is not 1"));
    }
    let count = View::u32_le_at(bytes, header::COUNT)
        .and_then(|count| usize::try_from(count).ok())
        .ok_or_else(|| "the table has no record count".to_owned())?;
    let tail = bytes
        .get(header::LEN..)
        .ok_or_else(|| "the table is shorter than its header".to_owned())?;
    let (rows, _) = tail.as_chunks::<{ record::LEN }>();
    let mut table = Table {
        sheet_metal: [None; SLOTS],
        objects: [None; SLOTS],
        density: Ok(None),
        unread: Vec::new(),
    };
    if count > rows.len() {
        table.unread.push(format!(
            "the table states {count} record(s) and holds {}",
            rows.len()
        ));
    }
    let mut seen_physical = BTreeSet::new();
    for (ordinal, row) in rows.iter().take(count).enumerate() {
        let key = View::u32_le_at(row, record::KEY).and_then(decode_key);
        let value = table_value(row).ok_or_else(|| format!("record {ordinal} does not read"));
        match (key, value) {
            (Some(TableKey::Physical(PHYS_DENSITY)), value) => {
                if seen_physical.insert(PHYS_DENSITY) {
                    table.density = value.map(Some);
                } else {
                    table.unread.push("the density is listed twice".to_owned());
                }
            }
            (_, Err(reason)) => table.unread.push(reason),
            (None, Ok(_)) => table
                .unread
                .push(format!("record {ordinal} has an unknown key")),
            (Some(TableKey::Physical(id)), Ok(_)) => {
                if !seen_physical.insert(id) {
                    table
                        .unread
                        .push(format!("the physical variable {id} is listed twice"));
                }
            }
            (Some(TableKey::SheetMetal(id)), Ok((value, _))) => match &mut table.sheet_metal[id] {
                Some(_) => table
                    .unread
                    .push(format!("the sheet-metal variable {id} is listed twice")),
                slot => {
                    *slot = Some(value);
                    table.objects[id] = View::u32_le_at(row, record::OBJECT);
                }
            },
            (Some(TableKey::Other), Ok(_)) => {}
        }
    }
    Ok(table)
}

/// The finite value and the unit type of a record with the stored layout.
fn table_value(row: &[u8]) -> Option<(f64, u16)> {
    let unit = View::u16_le_at(row, record::UNIT)?;
    let value = View::f64_le_at(row, record::VALUE)?;
    (View::u32_le_at(row, record::OBJECT)? != 0
        && UNIT_TYPES.contains(&unit)
        && View::u16_le_at(row, record::RESERVED)? == record::RESERVED_VALUE
        && value.is_finite())
    .then_some((value, unit))
}

pub(crate) fn density(bytes: &[u8]) -> Result<Option<f64>, String> {
    match read_table(bytes)?.density? {
        None => Ok(None),
        Some((density, UNIT_DENSITY)) => Ok(Some(density)),
        Some(_) => Err("the density record has another unit type".into()),
    }
}

fn millimetres(metres: f64) -> Option<Length> {
    Length::new(metres * MM_PER_M)
}

fn option_key(name: &str) -> Option<CodecName> {
    CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), name)
}

/// How the bend method `method` finds the flat length of a bend from the stored
/// `value` that it selects (§15.1). `None` for another method.
fn allowance(method: f64, value: f64) -> Option<BendAllowance> {
    if is(method, METHOD_NEUTRAL_FACTOR) {
        return FiniteReal::new(value)
            .filter(|factor| k_factor_in_sheet(factor.get()))
            .map(|factor| BendAllowance::KFactor(Dimension::Literal(factor)));
    }
    let length = Node::stored(value * MM_PER_M, UnitSymbol::Mm.into())?;
    let zone = if is(method, METHOD_BEND_DEDUCTION) {
        let sharp = Node::add(
            Node::Bend(BendVariable::InsideRadius),
            AddOp::Add,
            Node::Bend(BendVariable::Thickness),
        );
        let faces = Node::mul(Node::literal(2.0, Unit::default())?, MulOp::Multiply, sharp);
        Node::add(faces, AddOp::Subtract, length)
    } else if is(method, METHOD_BEND_ALLOWANCE) {
        length
    } else {
        return None;
    };
    let range = AngleRange {
        from: Angle::new(0.0)?,
        from_inclusive: false,
        to: Angle::new(std::f64::consts::TAU)?,
        to_inclusive: true,
        value: Expression::Neutral(Neutral(zone)),
    };
    Some(BendAllowance::Equations(BendEquations {
        ranges: vec![range],
        ..BendEquations::new(BendQuantity::Allowance, BendTableAngle::Deflection)
    }))
}

/// The rule that a feature without an own value follows.
fn governing_rule(ir: &CadIr) -> Option<&SheetMetalRule> {
    ir.design.sheet_metal_rules.first()
}

fn governing_rule_id(ir: &CadIr) -> Option<SheetMetalRuleId> {
    governing_rule(ir).map(|rule| rule.id.clone())
}

fn rule(
    values: &Variables,
    scope: &ProductDefinitionId,
    losses: &mut Vec<LossNote>,
) -> Result<Option<SheetMetalRule>, String> {
    let Some(thickness) = values[THICKNESS] else {
        return Ok(None);
    };
    let thickness = positive_length(thickness, "material thickness")?;
    let radius =
        values[BEND_RADIUS].and_then(|metres| nonnegative_length(metres, "bend radius").ok());
    let relief =
        |index: usize| values[index].and_then(|metres| positive_length(metres, "relief size").ok());
    let width = relief(RELIEF_WIDTH);
    let depth = relief(RELIEF_LENGTH);
    let mut unstated = Vec::new();
    if let (None, Some(value)) = (&radius, values[BEND_RADIUS]) {
        losses.push(SolidEdgeLossCode::SheetMetalBendValueUnstated.note(format!(
            "the bend radius {value} is not a non-negative length; it stays the native option \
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
        width,
        depth,
        ..Relief::new()
    });
    let method = values[BEND_METHOD];
    let selected = match method {
        // A table that lists only the neutral factor uses it.
        None if values[BEND_DEDUCTION].is_none() && values[BEND_ALLOWANCE].is_none() => {
            Some((METHOD_NEUTRAL_FACTOR, NEUTRAL_FACTOR))
        }
        None => None,
        Some(code) => [
            (METHOD_NEUTRAL_FACTOR, NEUTRAL_FACTOR),
            (METHOD_BEND_DEDUCTION, BEND_DEDUCTION),
            (METHOD_BEND_ALLOWANCE, BEND_ALLOWANCE),
        ]
        .into_iter()
        .find(|(known, _)| is(code, *known)),
    };
    let value = selected.and_then(|(_, index)| values[index]);
    let allowance = selected
        .zip(value)
        .and_then(|((method, _), value)| allowance(method, value));
    if allowance.is_none() {
        let (loss, reason) = match (method, selected, value) {
            (_, Some(_), Some(value)) => (
                SolidEdgeLossCode::SheetMetalBendValueUnstated,
                format!("the bend value {value} gives no bend allowance"),
            ),
            (Some(code), Some(_), None) => (
                SolidEdgeLossCode::SheetMetalBendMethodUnread,
                format!("the table lists no value of the bend method {code}"),
            ),
            (Some(code), None, _) => (
                SolidEdgeLossCode::SheetMetalBendMethodUnread,
                format!("the bend method {code} is not a method of §15.1"),
            ),
            (None, ..) => (
                SolidEdgeLossCode::SheetMetalBendMethodUnread,
                "the table lists no bend method".to_owned(),
            ),
        };
        losses.push(loss.note(format!("{reason}; the rule states no bend allowance")));
    }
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
        thickness: Some(thickness),
        allowance,
        native_options,
        source_settings,
        ..SheetMetalRule::new(
            rule_id(),
            scope.clone(),
            BendSpec {
                radius_side: radius.is_some().then_some(RadiusSide::Inside),
                radius,
                relief,
                ..BendSpec::new()
            },
        )
    }))
}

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
    let stream = match snapshot.open_bounded(ctx, entry)? {
        Ok(stream) => stream,
        Err(reason) => {
            losses.push(
                SolidEdgeLossCode::SheetMetalRuleUnread
                    .note(format!("{reason}; no sheet-metal rule is stated")),
            );
            return Ok(());
        }
    };
    let mut notes = Vec::new();
    let table = read_table(stream.window());
    if let Ok(Table { unread, .. }) = &table {
        if !unread.is_empty() {
            losses.push(SolidEdgeLossCode::SheetMetalRuleUnread.note(format!(
                "records of the {STREAM} stream are left out: {}",
                unread.join("; ")
            )));
        }
    }
    match table.and_then(|table| rule(&table.sheet_metal, definition, &mut notes)) {
        Ok(Some(mut rule)) => {
            ctx.charge_entities(1, "project Solid Edge sheet-metal rule")?;
            losses.extend(notes);
            losses.extend(
                cadmpeg_ir::design::ops::sheet_metal::refuse_k_factors_outside_sheet(
                    std::slice::from_mut(&mut rule),
                    &[],
                )
                .into_iter()
                .map(|refused| SolidEdgeLossCode::SheetMetalBendValueUnstated.note(refused)),
            );
            ir.design.sheet_metal_rules.push(rule);
        }
        Ok(None) => {}
        Err(reason) => losses.push(SolidEdgeLossCode::SheetMetalRuleUnread.note(format!(
            "the {STREAM} stream does not read: {reason}; no sheet-metal rule is stated"
        ))),
    }
    Ok(())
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
    let second_slot = tab
        .first_slot
        .checked_add(28)
        .ok_or_else(|| "the tab slot offset overflows".to_owned())?;
    let (thickness_after, side_after) = if is_tab {
        (second_slot, tab.first_slot)
    } else {
        (tab.first_slot, second_slot)
    };
    let slots = FeatureSlots::new(cluster, types, object, end);
    let thickness = slots.scalar(thickness_after, "thickness", Double)?;
    let thickness = positive_length(thickness, "thickness")?;
    let side_raw = slots.scalar(side_after, "side", Double)?;
    let mut native_options = BTreeMap::new();
    let side = if is_tab {
        if let (Some(key), Some(value)) = (option_key("tab_side_code"), FiniteReal::new(side_raw)) {
            native_options.insert(key, NativeOption::Real(Dimension::Literal(value)));
        }
        None
    } else {
        Some(if single_side(side_raw)? {
            NormalSide::Against
        } else {
            NormalSide::Along
        })
    };
    Ok(FeatureOperation::SheetMetal(Box::new(SheetMetal {
        native_options,
        ..SheetMetal::new(SheetMetalKind::Wall {
            profile: selection,
            thickness: Some(thickness),
            side,
            rule: governing_rule_id(ir),
        })
    })))
}

pub(crate) fn project_base_tabs(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    project_part_functions(
        cluster,
        types,
        listed,
        |function| function == BASE_TAB_FUNCTION,
        ir,
        losses,
        |feature, _, object, end, ir, _| {
            wall(cluster, types, object, end, ir, &feature.id, false)
                .map(|operation| (operation, false))
                .map_err(|reason| {
                    (
                        SolidEdgeLossCode::SheetMetalBaseTabUnread,
                        format!(
                            "the base tab of feature object {:#x} does not read: {reason}; the feature stays \
                             unresolved",
                            object.id
                        ),
                    )
                })
        },
    );
}

pub(crate) fn project_tabs(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    project_part_functions(
        cluster,
        types,
        listed,
        |function| function == TAB_FUNCTION,
        ir,
        losses,
        |feature, _, object, end, ir, losses| {
            let object_id = object.id;
            let operation =
                wall(cluster, types, object, end, ir, &feature.id, true).map_err(|reason| {
                    (
                        SolidEdgeLossCode::SheetMetalBaseTabUnread,
                        format!(
                            "the tab of feature object {object_id:#x} does not read: {reason}; the feature stays unresolved"
                        ),
                    )
                })?;
            losses.push(SolidEdgeLossCode::SheetMetalTabAssumed.note(format!(
                "feature object {object_id:#x}: the tab uses the profile and thickness slots swapped relative to a base tab; its side value is kept as native option solidedge:tab_side_code because the side meaning is not settled, and tab attachment options are not read"
            )));
            Ok((operation, false))
        },
    );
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
    let mut lines: Vec<_> = ir
        .design
        .sketch_entities
        .iter()
        .filter(|entity| {
            let in_profile = match &selected_ids {
                Some(ids) => ids.contains(&entity.id),
                None => entity.sketch == sketch,
            };
            in_profile
                && matches!(
                    entity.definition.solved_curve(),
                    Some(PlanarCurve::Line { .. })
                )
        })
        .collect();
    // The sketch reader marks a lone line as construction where no boundary curve joins it.
    if lines.len() > 1 {
        lines.retain(|entity| entity.construction != Some(true));
    }
    let line_entity = match lines.as_slice() {
        [line] => *line,
        [] => return Err("the insert-bend profile states no bend line".to_owned()),
        _ => return Err("the insert-bend profile states more than one line".to_owned()),
    };
    let slots = FeatureSlots::new(cluster, types, object, end);
    let radius = slots.scalar(
        crate::layout::insert_bend_slots::RADIUS,
        "bend radius",
        Double,
    )?;
    let radius = nonnegative_length(radius, "bend radius")?;
    let angle_rad = slots.scalar(
        crate::layout::insert_bend_slots::ANGLE,
        "bend angle",
        Measure,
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
        match slots.optional_scalar(after, name, Double) {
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
    let line = Selection::new(
        Anchor::Input,
        Picks::Named(
            Members::new(vec![Picked::new(PickTarget::SketchEntity(
                line_entity.id.clone(),
            ))])
            .map_err(|_| "the bend line selection is invalid".to_owned())?,
        ),
    );
    Ok((
        FeatureOperation::SheetMetal(Box::new(SheetMetal {
            native_options,
            ..SheetMetal::new(SheetMetalKind::Bend {
                line,
                angle: Some(angle),
                radius: Some(radius),
                radius_side: Some(RadiusSide::Inside),
                flat_length: None,
                zone: None,
                line_face: None,
                fixed_side: None,
            })
        })),
        unread_options,
    ))
}

pub(crate) fn project_insert_bends(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    project_part_functions(
        cluster,
        types,
        listed,
        |function| function == INSERT_BEND_FUNCTION,
        ir,
        losses,
        |feature, _, object, end, ir, losses| {
            let object_id = object.id;
            let (operation, unread_options) =
                insert_bend(cluster, types, object, end, ir, &feature.id).map_err(|reason| {
                    (
                        SolidEdgeLossCode::SheetMetalBendOperandUnread,
                        format!(
                            "the insert bend of feature object {object_id:#x} does not read: {reason}; the feature stays unresolved"
                        ),
                    )
                })?;
            losses.extend(unread_options.into_iter().map(|detail| {
                SolidEdgeLossCode::SheetMetalBendOperandUnread.note(format!(
                    "the insert bend of feature object {object_id:#x} does not read {detail}"
                ))
            }));
            losses.push(SolidEdgeLossCode::SheetMetalInsertBendAssumed.note(format!(
                "feature object {object_id:#x}: the inserted bend assumes inside radius at +208 and deflection angle at +236 over its single sketch line; fixed side, bend zone, line face, neutral factor, thickness, option codes, and the scalar at +284 stay unstated or native and could differ"
            )));
            Ok((operation, true))
        },
    );
}

fn code_of(value: f64) -> Option<i64> {
    const CODE_MAX: i32 = 1023;
    (0..=CODE_MAX)
        .find(|n| is(value, f64::from(*n)))
        .map(i64::from)
}

pub(crate) fn document_variables<'a>(
    ctx: &DecodeContext<'a>,
    snapshot: &DocStreams<'_, 'a>,
    losses: &mut Vec<LossNote>,
) -> Result<VariableObjects, CodecError> {
    let Some(entry) = snapshot.stream(STREAM) else {
        return Ok([None; SLOTS]);
    };
    let stream = match snapshot.open_bounded(ctx, entry)? {
        Ok(stream) => stream,
        Err(reason) => {
            losses.push(
                SolidEdgeLossCode::SheetMetalRuleUnread
                    .note(format!("{reason}; no document variable is read")),
            );
            return Ok([None; SLOTS]);
        }
    };
    Ok(read_table(stream.window()).map_or([None; SLOTS], |table| table.objects))
}

pub(crate) mod attached_contour;
pub(crate) mod contour;
mod contour_controls;
pub(crate) mod corner;
pub(crate) mod flange;
pub(crate) mod hem;
pub(crate) mod lofted;
pub(crate) mod unfold;

#[cfg(test)]
pub(crate) mod tests;

#[cfg(test)]
mod allowance_tests {
    use super::{allowance, METHOD_NEUTRAL_FACTOR};

    #[test]
    fn a_neutral_factor_outside_the_sheet_gives_no_allowance() {
        assert!(allowance(METHOD_NEUTRAL_FACTOR, 0.44).is_some());
        assert!(allowance(METHOD_NEUTRAL_FACTOR, 1.5).is_none());
    }
}
