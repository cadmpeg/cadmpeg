// SPDX-License-Identifier: Apache-2.0
//! Flanges (`docs/formats/solidedge.md` §15.3): a `JMMultiFlangeFunction`
//! feature states one edge, a length, an angle, an extent, a bend radius and a
//! bend relief.
//!
//! A slot that does not read adds `sheet-metal.flange-field-unread` and leaves
//! its field unstated; the flange is still stated. Stored lengths are metres;
//! the design states millimetres.

use std::collections::BTreeSet;

use cadmpeg_core::decode::View;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::sheet_metal::{
    BendPosition, BendSpec, Flange, FlangeHeight, FlangeWidth, HeightDatum, RadiusSide, Relief,
    ReliefShape, SheetMetal, SheetMetalKind,
};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::selection::{Anchor, Members, OrderedSelection, Picks, Selection};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, FiniteReal, NonNegativeLength, PositiveLength};

use super::{
    code_of, millimetres, option_key, positive, METHOD_BEND_ALLOWANCE, METHOD_BEND_DEDUCTION,
    METHOD_NEUTRAL_FACTOR,
};
use crate::extents::{is, named, named_of_class, slot, FeatureSlots, ScalarSlot, MM_PER_M};
use crate::features::{feature_id, feature_indices, part_functions, Listed};
use crate::layout::{
    flange_centred_extension, flange_offset_extension, flange_slots, standard_relation,
};
use crate::loss::SolidEdgeLossCode;
use crate::proxy::{edge_line, sheet_edges, PROXY_CLASS, UNREAD_EDGE_RECORD};
use crate::psm::{Cluster, Object, TypeTable};

const FUNCTION: &str = "JMMultiFlangeFunction";
const RELATION_CLASS: &str = "Assoc subsystem Standard Relation implementation";

/// Rounding tolerance of the setback from the end an offset and a width leave
/// free, in millimetres.
const EPS_SETBACK: f64 = 1e-9;

/// List header words preceding the edge-proxy list at `end + 60` (§15.3).
const EDGE_LIST_TAG: u32 = 0x8000_0010;
const EDGE_LIST_MARK: u32 = 0x8000_0000;
const EDGE_SLOT_STRIDE: usize = 20;
// resource-cap: MAX_FLANGE_EDGES = 1
const MAX_FLANGE_EDGES: usize = 256;

const EXTENT_FULL: f64 = 134.0;
const EXTENT_CENTRED: f64 = 135.0;
const EXTENT_OFFSET_FROM_START: f64 = 138.0;
const EXTENT_OFFSET_FROM_END: f64 = 139.0;
const EXTENT_FROM_ENDS: f64 = 140.0;
const SIDE_TOWARDS_NORMAL: f64 = 2.0;
const SIDE_AGAINST_NORMAL: f64 = 1.0;
const MATERIAL_INSIDE: f64 = 1.0;
const MATERIAL_OUTSIDE: f64 = 2.0;
const MATERIAL_BEND_OUTSIDE: f64 = 9.0;
const RELIEF_NONE: f64 = 53.0;
const RELIEF_SQUARE: f64 = 51.0;
const RELIEF_ROUND: f64 = 52.0;

struct Losses<'a> {
    notes: &'a mut Vec<LossNote>,
    dropped: bool,
}

fn take<T>(losses: &mut Losses<'_>, object: u32, result: Result<T, String>) -> Option<T> {
    match result {
        Ok(value) => Some(value),
        Err(reason) => {
            unread(losses, object, &reason);
            None
        }
    }
}

fn unread(losses: &mut Losses<'_>, object: u32, reason: &str) {
    losses.dropped = true;
    reported(losses, object, reason);
}

fn reported(losses: &mut Losses<'_>, object: u32, reason: &str) {
    losses
        .notes
        .push(SolidEdgeLossCode::SheetMetalFlangeFieldUnread.note(format!(
            "the flange of feature object {object:#x} does not state a field: {reason}"
        )));
}

fn bound_objects(cluster: &Cluster<'_>, types: &TypeTable) -> BTreeSet<u32> {
    cluster
        .objects()
        .filter(|object| {
            object.bytes.len() == standard_relation::LEN
                && types.class_name(object.form, object.flags) == Some(RELATION_CLASS)
        })
        .filter(|object| {
            View::u32_le_at(object.bytes, standard_relation::VARIABLE_OBJECT)
                .is_some_and(|variable| variable != 0)
        })
        .filter_map(|object| View::u32_le_at(object.bytes, standard_relation::OWN_OBJECT))
        .collect()
}

fn positive_length(metres: f64, what: &str) -> Result<Dimension<PositiveLength>, String> {
    positive(metres).ok_or_else(|| format!("the {what} {metres} is not positive"))
}

fn bend_radius(metres: f64) -> Result<Dimension<NonNegativeLength>, String> {
    PositiveLength::new(metres * MM_PER_M)
        .map(|radius| Dimension::Literal(NonNegativeLength::from(radius)))
        .ok_or_else(|| format!("the bend radius {metres} is not positive"))
}

fn setback(metres: f64, what: &str) -> Result<Dimension<NonNegativeLength>, String> {
    NonNegativeLength::new(metres * MM_PER_M)
        .map(Dimension::Literal)
        .ok_or_else(|| format!("the {what} {metres} is negative"))
}

fn turn(entered: f64) -> Result<Dimension<Angle>, String> {
    if entered <= 0.0 || entered >= std::f64::consts::PI {
        return Err(format!("the entered angle {entered} is not in (0, pi)"));
    }
    Angle::new(std::f64::consts::PI - entered)
        .map(Dimension::Literal)
        .ok_or_else(|| "the flange angle is not finite".to_owned())
}

struct Slots<'a, 'b> {
    cluster: &'a Cluster<'b>,
    types: &'a TypeTable,
    object: &'a Object<'b>,
    end: usize,
    edge_count: usize,
    edge_shift: usize,
}

impl<'a, 'b> Slots<'a, 'b> {
    fn new(
        cluster: &'a Cluster<'b>,
        types: &'a TypeTable,
        object: &'a Object<'b>,
        end: usize,
    ) -> Self {
        let edge_count = Self::detect_edge_count(object.bytes, end);
        let edge_shift = (edge_count - 1) * EDGE_SLOT_STRIDE;
        Self {
            cluster,
            types,
            object,
            end,
            edge_count,
            edge_shift,
        }
    }

    fn detect_edge_count(bytes: &[u8], end: usize) -> usize {
        let Some(header_at) = end.checked_add(flange_slots::EDGE - 12) else {
            return 1;
        };
        let (Some(tag), Some(count), Some(mark)) = (
            View::u32_le_at(bytes, header_at),
            View::u32_le_at(bytes, header_at + 4).and_then(|c| usize::try_from(c).ok()),
            View::u32_le_at(bytes, header_at + 8),
        ) else {
            return 1;
        };
        if tag == EDGE_LIST_TAG
            && mark == EDGE_LIST_MARK
            && (2..=MAX_FLANGE_EDGES).contains(&count)
            && end
                .checked_add(flange_slots::EDGE)
                .and_then(|start| start.checked_add(count.checked_mul(EDGE_SLOT_STRIDE)?))
                .is_some_and(|list_end| list_end <= bytes.len())
        {
            count
        } else {
            1
        }
    }

    fn shifted(&self, after: usize) -> usize {
        after + self.edge_shift
    }

    fn raw_slot(&self, after: usize) -> Result<u32, String> {
        slot(self.object, self.end, self.shifted(after))
    }

    fn slots(&self) -> FeatureSlots<'a, 'b> {
        FeatureSlots::new(self.cluster, self.types, self.object, self.end)
    }

    fn scalar(&self, after: usize, what: &str, kind: ScalarSlot) -> Result<f64, String> {
        self.slots().scalar(self.shifted(after), what, kind)
    }

    fn bound(&self, after: usize, bound: &BTreeSet<u32>) -> Result<bool, String> {
        Ok(bound.contains(&self.raw_slot(after)?))
    }

    fn edges(&self) -> Result<(OrderedSelection, bool), String> {
        if self.edge_count == 1 {
            let id = slot(self.object, self.end, flange_slots::EDGE)?;
            let proxy = named_of_class(self.cluster, self.types, id, "edge", PROXY_CLASS)?;
            return sheet_edges(&proxy);
        }
        let mut combined = Vec::new();
        let mut all_stated = true;
        for index in 0..self.edge_count {
            let id = slot(
                self.object,
                self.end,
                flange_slots::EDGE + index * EDGE_SLOT_STRIDE,
            )?;
            let proxy = named_of_class(self.cluster, self.types, id, "edge", PROXY_CLASS)?;
            let (selection, stated) =
                sheet_edges::<cadmpeg_ir::design::selection::Ordered>(&proxy)?;
            all_stated &= stated;
            if let Picks::Named(members) = selection.picks {
                combined.extend(members.into_vec());
            }
        }
        let members = Members::new(combined)
            .map_err(|_| "the flange edge proxies hold no stated edges".to_owned())?;
        Ok((
            Selection {
                at: Anchor::Input,
                picks: Picks::Named(members),
                native: None,
            },
            all_stated,
        ))
    }

    fn edge_length(&self) -> Result<f64, String> {
        if self.edge_count != 1 {
            return Err("offset width is not defined across multiple flange edges".to_owned());
        }
        let id = slot(self.object, self.end, flange_slots::EDGE)?;
        let (proxy, _) = named(self.cluster, self.types, id, "edge")?;
        if crate::proxy::selects_several_edges(&proxy) {
            return Err("offset width is not defined across multiple flange edges".to_owned());
        }
        edge_line(proxy.bytes)
            .map(|line| line.length)
            .ok_or_else(|| "the edge object does not store a straight edge".to_owned())
    }
}

fn unread_edges() -> OrderedSelection {
    cadmpeg_ir::design::selection::Selection {
        at: cadmpeg_ir::design::selection::Anchor::Input,
        picks: cadmpeg_ir::design::selection::Picks::Unread,
        native: None,
    }
}

fn relief(
    slots: &Slots<'_, '_>,
    shift: usize,
    object: u32,
    overrides: &mut Vec<&'static str>,
    bound: &BTreeSet<u32>,
    governed: bool,
    losses: &mut Losses<'_>,
) -> Option<(Relief, Vec<&'static str>)> {
    let after = flange_slots::RELIEF_TYPE + shift;
    let code = match slots.scalar(after, "relief type", ScalarSlot::Double) {
        Ok(code) => code,
        Err(reason) => {
            unread(losses, object, &reason);
            return None;
        }
    };
    let shape = if is(code, RELIEF_NONE) {
        return None;
    } else if is(code, RELIEF_ROUND) {
        Some(ReliefShape::Obround)
    } else if is(code, RELIEF_SQUARE) {
        NonBlankString::new("square".to_owned()).map(ReliefShape::Native)
    } else {
        unread(
            losses,
            object,
            &format!("the relief type {code} is not 51, 52 or 53"),
        );
        None
    };
    let mut zeros = Vec::new();
    let mut length = |after: usize, what: &str, name: &'static str| {
        // A value bound to a document variable follows the rule (§15.3).
        if governed && matches!(slots.bound(after, bound), Ok(true)) {
            return None;
        }
        let metres = match slots.scalar(after, what, ScalarSlot::Double) {
            Ok(metres) => metres,
            Err(reason) => {
                unread(losses, object, &reason);
                return None;
            }
        };
        if governed && matches!(slots.bound(after, bound), Ok(false)) {
            overrides.push(name);
        }
        if metres < 0.0 {
            unread(losses, object, &format!("the {what} {metres} is negative"));
            return None;
        }
        if metres == 0.0 {
            zeros.push(name);
            reported(
                losses,
                object,
                &format!(
                    "the {what} is zero, which the relief cannot hold; it stays a native option"
                ),
            );
            return None;
        }
        positive(metres)
    };
    let width = length(flange_slots::RELIEF_WIDTH, "relief width", "relief_width");
    let depth = length(
        flange_slots::RELIEF_LENGTH,
        "relief length",
        "relief_length",
    );
    let relief = Relief {
        shape,
        width,
        width_ratio: None,
        depth,
    };
    Some((relief, zeros))
}

/// The bend method of the flange and the value it selects, as native options
/// (§15.3). A flange whose method and value follow the document variables of a
/// stated rule adds no option.
fn bend_method(
    slots: &Slots<'_, '_>,
    shift: usize,
    object: u32,
    bound: &BTreeSet<u32>,
    governed: bool,
    options: &mut NativeOptions,
    losses: &mut Losses<'_>,
) {
    let method_at = flange_slots::BEND_METHOD + shift;
    let deduction_at = flange_slots::BEND_DEDUCTION + shift;
    let allowance_at = flange_slots::BEND_ALLOWANCE + shift;
    // Older/neutral-factor-only documents leave all three bend-method slots
    // null (0) and store only `NEUTRAL_FACTOR` (§15.1, §15.3).
    if slots.raw_slot(method_at) == Ok(0)
        && slots.raw_slot(deduction_at) == Ok(0)
        && slots.raw_slot(allowance_at) == Ok(0)
    {
        let follows_nf = matches!(slots.bound(flange_slots::NEUTRAL_FACTOR, bound), Ok(true));
        if governed && follows_nf {
            return;
        }
        if let Some(value) = take(
            losses,
            object,
            slots.scalar(
                flange_slots::NEUTRAL_FACTOR,
                "neutral factor",
                ScalarSlot::Double,
            ),
        )
        .and_then(|value| FiniteReal::new(value).map(|v| NativeOption::Real(Dimension::Literal(v))))
        {
            if let Some(key) = option_key("neutral_factor") {
                options.insert(key, value);
            }
            let source = if follows_nf {
                "the document states no rule for the bend method of the flange"
            } else {
                "the flange sets its own neutral factor, which governs in place of the rule allowance"
            };
            losses
                .notes
                .push(SolidEdgeLossCode::SheetMetalBendValueUnstated.note(format!(
                    "{source}; feature object {object:#x} states the neutral factor only as a native option"
                )));
        }
        return;
    }
    let Some(code) = take(
        losses,
        object,
        slots.scalar(method_at, "bend method", ScalarSlot::Double),
    ) else {
        return;
    };
    let (name, what, value_at) = if is(code, METHOD_NEUTRAL_FACTOR) {
        (
            "neutral_factor",
            "neutral factor",
            flange_slots::NEUTRAL_FACTOR,
        )
    } else if is(code, METHOD_BEND_DEDUCTION) {
        (
            "bend_deduction",
            "bend deduction",
            flange_slots::BEND_DEDUCTION + shift,
        )
    } else if is(code, METHOD_BEND_ALLOWANCE) {
        (
            "bend_allowance",
            "bend allowance",
            flange_slots::BEND_ALLOWANCE + shift,
        )
    } else {
        unread(
            losses,
            object,
            &format!("the bend method {code} is not a method of §15.1"),
        );
        return;
    };
    let follows = |after: usize| matches!(slots.bound(after, bound), Ok(true));
    let own = !follows(method_at) || !follows(value_at);
    if governed && !own {
        return;
    }
    if let (Some(key), Some(code)) = (option_key("bend_method"), code_of(code)) {
        options.insert(key, NativeOption::Integer(Dimension::Literal(code)));
    }
    let value = take(
        losses,
        object,
        slots.scalar(value_at, what, ScalarSlot::Double),
    )
    .and_then(|value| {
        if value_at == flange_slots::NEUTRAL_FACTOR {
            FiniteReal::new(value).map(|value| NativeOption::Real(Dimension::Literal(value)))
        } else {
            millimetres(value).map(|value| NativeOption::Length(Dimension::Literal(value)))
        }
    });
    if let (Some(key), Some(value)) = (option_key(name), value) {
        options.insert(key, value);
    }
    let source = if own {
        "the flange sets its own bend method or value, which governs in place of the rule allowance"
    } else {
        "the document states no rule for the bend method of the flange"
    };
    losses
        .notes
        .push(SolidEdgeLossCode::SheetMetalBendValueUnstated.note(format!(
            "{source}; feature object {object:#x} states the {what} method only as native options"
        )));
}

/// The setbacks of an offset and a width along the edge (§15.3): the offset
/// counts from the start of the edge, or from its end where `from_end`, and the
/// setback from the other end is the edge length less the offset and the width.
fn offset_width(
    slots: &Slots<'_, '_>,
    from_end: bool,
    object: u32,
    losses: &mut Losses<'_>,
) -> Option<FlangeWidth> {
    let offset = take(
        losses,
        object,
        slots.scalar(flange_slots::PARTIAL_WIDTH, "offset", ScalarSlot::Dimension),
    )?;
    let width = take(
        losses,
        object,
        slots
            .scalar(flange_slots::WIDTH, "width", ScalarSlot::Dimension)
            .and_then(|metres| positive_length(metres, "width").map(|_| metres)),
    )?;
    let length = take(losses, object, slots.edge_length())?;
    let mut rest = length - (offset + width) * MM_PER_M;
    if (-EPS_SETBACK..0.0).contains(&rest) {
        rest = 0.0;
    }
    let (first, second) = if from_end {
        (rest, offset * MM_PER_M)
    } else {
        (offset * MM_PER_M, rest)
    };
    let setbacks = NonNegativeLength::new(first)
        .zip(NonNegativeLength::new(second))
        .map(|(first, second)| FlangeWidth::FromEnds {
            first: Some(Dimension::Literal(first)),
            second: Some(Dimension::Literal(second)),
        });
    if setbacks.is_none() {
        unread(
            losses,
            object,
            "the offset and the width do not fit inside the edge",
        );
    }
    setbacks
}

fn flange(
    slots: &Slots<'_, '_>,
    object: u32,
    ir: &CadIr,
    bound: &BTreeSet<u32>,
    losses: &mut Losses<'_>,
) -> SheetMetal {
    let edges = match slots.edges() {
        Ok((edges, stated)) => {
            if !stated {
                reported(losses, object, UNREAD_EDGE_RECORD);
            }
            edges
        }
        Err(reason) => {
            reported(losses, object, &reason);
            unread_edges()
        }
    };
    let height_datum = take(
        losses,
        object,
        slots.scalar(
            flange_slots::DIMENSION_SIDE,
            "dimension side",
            ScalarSlot::Double,
        ),
    )
    .and_then(|code| {
        if is(code, 97.0) {
            Some(HeightDatum::InnerSharp)
        } else if is(code, 98.0) {
            Some(HeightDatum::OuterSharp)
        } else {
            unread(
                losses,
                object,
                &format!("the dimension side {code} is not 97 or 98"),
            );
            None
        }
    });
    let height = take(
        losses,
        object,
        slots
            .scalar(flange_slots::LENGTH, "length", ScalarSlot::Dimension)
            .and_then(|metres| positive_length(metres, "flange length")),
    )
    .map(FlangeHeight::Distance);
    let angle = take(
        losses,
        object,
        slots
            .scalar(flange_slots::ANGLE, "angle", ScalarSlot::Dimension)
            .and_then(turn),
    );
    // A value bound to a document variable follows the rule (§15.3), which
    // the feature states as `None`.
    let governed = !ir.design.sheet_metal_rules.is_empty();
    let radius_bound = slots.bound(flange_slots::RADIUS, bound);
    let radius = if governed && matches!(radius_bound, Ok(true)) {
        None
    } else {
        take(
            losses,
            object,
            slots
                .scalar(flange_slots::RADIUS, "bend radius", ScalarSlot::Double)
                .and_then(bend_radius),
        )
    };
    let mut overrides = Vec::new();
    if governed && radius.is_some() && matches!(radius_bound, Ok(false)) {
        overrides.push("bend_radius");
    }
    let side = take(
        losses,
        object,
        slots.scalar(flange_slots::SIDE, "side", ScalarSlot::Double),
    );
    match side {
        Some(side) if is(side, SIDE_TOWARDS_NORMAL) => {}
        Some(side) if is(side, SIDE_AGAINST_NORMAL) => unread(
            losses,
            object,
            "the side value 1 turns the flange against the base face normal, which the flange does not state",
        ),
        Some(side) => unread(
            losses,
            object,
            &format!("the side value {side} is not 1 or 2"),
        ),
        None => {}
    }
    let position = take(
        losses,
        object,
        slots.scalar(
            flange_slots::MATERIAL_SIDE,
            "material side",
            ScalarSlot::Double,
        ),
    )
    .and_then(|code| {
        if is(code, MATERIAL_INSIDE) {
            Some(BendPosition::MaterialInside)
        } else if is(code, MATERIAL_OUTSIDE) {
            Some(BendPosition::MaterialOutside)
        } else {
            let what = if is(code, MATERIAL_BEND_OUTSIDE) {
                "the material side 9 (bend outside) has no stated bend position".to_owned()
            } else {
                format!("the material side {code} is not 1, 2 or 9")
            };
            unread(losses, object, &what);
            None
        }
    });
    let extent = take(
        losses,
        object,
        slots.scalar(flange_slots::EXTENT, "extent kind", ScalarSlot::Double),
    );
    let shift = match extent {
        Some(kind) if is(kind, EXTENT_CENTRED) => Some(flange_centred_extension::LEN),
        Some(kind)
            if is(kind, EXTENT_OFFSET_FROM_START)
                || is(kind, EXTENT_OFFSET_FROM_END)
                || is(kind, EXTENT_FROM_ENDS) =>
        {
            Some(flange_offset_extension::LEN)
        }
        Some(kind) if is(kind, EXTENT_FULL) => Some(0),
        _ => None,
    };
    let width = match extent {
        Some(kind) if is(kind, EXTENT_FULL) => Some(FlangeWidth::Full),
        Some(kind) if is(kind, EXTENT_CENTRED) => take(
            losses,
            object,
            slots
                .scalar(
                    flange_slots::PARTIAL_WIDTH,
                    "partial width",
                    ScalarSlot::Dimension,
                )
                .and_then(|metres| positive_length(metres, "partial width")),
        )
        .map(|width| FlangeWidth::Centered { width: Some(width) }),
        Some(kind) if is(kind, EXTENT_OFFSET_FROM_START) || is(kind, EXTENT_OFFSET_FROM_END) => {
            offset_width(slots, is(kind, EXTENT_OFFSET_FROM_END), object, losses)
        }
        Some(kind) if is(kind, EXTENT_FROM_ENDS) => {
            let first = take(
                losses,
                object,
                slots
                    .scalar(
                        flange_slots::PARTIAL_WIDTH,
                        "start setback",
                        ScalarSlot::Dimension,
                    )
                    .and_then(|metres| setback(metres, "start setback")),
            );
            let second = take(
                losses,
                object,
                slots
                    .scalar(flange_slots::WIDTH, "end setback", ScalarSlot::Dimension)
                    .and_then(|metres| setback(metres, "end setback")),
            );
            first
                .zip(second)
                .map(|(first, second)| FlangeWidth::FromEnds {
                    first: Some(first),
                    second: Some(second),
                })
        }
        Some(kind) => {
            unread(
                losses,
                object,
                &format!("the extent kind {kind} is not 134, 135, 138, 139 or 140"),
            );
            None
        }
        None => None,
    };
    let (relief, zeros) = if let Some(shift) = shift {
        relief(
            slots,
            shift,
            object,
            &mut overrides,
            bound,
            governed,
            losses,
        )
    } else {
        None
    }
    .unzip();
    let mut native_options = NativeOptions::new();
    let mut options = vec![
        (flange_slots::RELIEF_EXTENSION, "relief_extension", 44.0),
        (flange_slots::OPTION_MASK, "flange_options", 0.0),
    ];
    if let Some(shift) = shift {
        options.push((flange_slots::CORNER_RELIEF + shift, "corner_relief", 56.0));
    }
    for (after, name, default) in options {
        let Some(value) = take(
            losses,
            object,
            slots.scalar(after, name, ScalarSlot::Double),
        ) else {
            continue;
        };
        if is(value, default) {
            continue;
        }
        let Some(value) = FiniteReal::new(value) else {
            unread(losses, object, &format!("the {name} is not finite"));
            continue;
        };
        if let Some(key) = option_key(name) {
            native_options.insert(key, NativeOption::Real(Dimension::Literal(value)));
        }
    }
    for name in zeros.into_iter().flatten() {
        if let (Some(key), Some(zero)) = (option_key(name), millimetres(0.0)) {
            native_options.insert(key, NativeOption::Length(Dimension::Literal(zero)));
        }
    }
    if let Some(shift) = shift {
        bend_method(
            slots,
            shift,
            object,
            bound,
            governed,
            &mut native_options,
            losses,
        );
    } else {
        unread(
            losses,
            object,
            "the bend method is at an offset that the extent kind selects, and the extent kind does not read",
        );
    }
    for name in overrides {
        if let Some(key) = option_key(&format!("{name}_overrides_rule")) {
            native_options.insert(key, NativeOption::Bool(Dimension::Literal(true)));
        }
    }
    SheetMetal {
        kind: SheetMetalKind::Flange(Flange {
            edges,
            height,
            angle,
            width,
            bend: BendSpec {
                radius,
                radius_side: Some(RadiusSide::Inside),
                relief,
            },
            rule: ir
                .design
                .sheet_metal_rules
                .first()
                .map(|rule| rule.id.clone()),
            height_datum,
            position,
            corner: None,
            outline: None,
        }),
        allowance: None,
        native_options,
        source_settings: NativeOptions::new(),
    }
}

pub(crate) fn project(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    let feature_indices = feature_indices(&ir.design.features);
    let mut bound = None;
    for (object_id, _, object, end) in
        part_functions(cluster, types, listed, |function| function == FUNCTION)
    {
        let bound = bound.get_or_insert_with(|| bound_objects(cluster, types));
        let slots = Slots::new(cluster, types, &object, end);
        let mut found = Losses {
            notes: losses,
            dropped: false,
        };
        let operation = FeatureOperation::SheetMetal(Box::new(flange(
            &slots, object_id, ir, bound, &mut found,
        )));
        let dropped = found.dropped;
        let id = feature_id(object_id);
        if let Some(feature) = feature_indices
            .get(&id)
            .and_then(|&index| ir.design.features.get_mut(index))
        {
            feature.definition.operation = operation;
            if dropped {
                feature.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
            }
        }
    }
}

#[cfg(test)]
mod tests;
