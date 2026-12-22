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
use cadmpeg_ir::design::selection::OrderedSelection;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, FiniteReal, NonNegativeLength, PositiveLength};

use super::{
    millimetres, option_key, positive, METHOD_BEND_ALLOWANCE, METHOD_BEND_DEDUCTION,
    METHOD_CODE_MAX, METHOD_NEUTRAL_FACTOR,
};
use crate::extents::{
    dimension_value, double_slot, is, named, slot, DIMENSION_CLASS, MM_PER_M, PART_CLASS,
};
use crate::features::{feature_id, function_span, Kind, Listed};
use crate::layout::{
    flange_centred_extension, flange_offset_extension, flange_slots, standard_relation,
};
use crate::loss::SolidEdgeLossCode;
use crate::proxy::{edge_line, sheet_edges, UNREAD_EDGE_RECORD};
use crate::psm::{Cluster, Object, TypeTable};

/// The function of a flange.
const FUNCTION: &str = "JMMultiFlangeFunction";
/// The class of an edge selection.
const PROXY_CLASS: &str = "CLSID_JMTopologyProxy";
/// The class of the object that binds a flange value to a document variable.
const RELATION_CLASS: &str = "Assoc subsystem Standard Relation implementation";

/// Rounding tolerance of the setback from the end an offset and a width leave
/// free, in millimetres.
const EPS_SETBACK: f64 = 1e-9;

/// The extent kinds.
const EXTENT_FULL: f64 = 134.0;
const EXTENT_CENTRED: f64 = 135.0;
const EXTENT_OFFSET_FROM_START: f64 = 138.0;
const EXTENT_OFFSET_FROM_END: f64 = 139.0;
const EXTENT_FROM_ENDS: f64 = 140.0;
/// The side value that turns the flange towards the base face normal.
const SIDE_TOWARDS_NORMAL: f64 = 2.0;
/// The side value that turns the flange against the base face normal.
const SIDE_AGAINST_NORMAL: f64 = 1.0;
/// The material side values.
const MATERIAL_INSIDE: f64 = 1.0;
const MATERIAL_OUTSIDE: f64 = 2.0;
const MATERIAL_BEND_OUTSIDE: f64 = 9.0;
/// The relief types.
const RELIEF_NONE: f64 = 53.0;
const RELIEF_SQUARE: f64 = 51.0;
const RELIEF_ROUND: f64 = 52.0;

/// The losses of one flange.
struct Losses<'a> {
    notes: &'a mut Vec<LossNote>,
    /// Whether the flange states a field that the feature does not.
    dropped: bool,
}

/// The value of `result`, or `None` and a loss for its reason.
fn take<T>(losses: &mut Losses<'_>, object: u32, result: Result<T, String>) -> Option<T> {
    match result {
        Ok(value) => Some(value),
        Err(reason) => {
            unread(losses, object, &reason);
            None
        }
    }
}

/// Report a stated field that the feature does not hold.
fn unread(losses: &mut Losses<'_>, object: u32, reason: &str) {
    losses.dropped = true;
    reported(losses, object, reason);
}

/// Report a stated field that the feature holds in another form.
fn reported(losses: &mut Losses<'_>, object: u32, reason: &str) {
    losses
        .notes
        .push(SolidEdgeLossCode::SheetMetalFlangeFieldUnread.note(format!(
            "the flange of feature object {object:#x} does not state a field: {reason}"
        )));
}

/// The flange object identifiers that a relation binds to a document
/// variable.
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

/// The value of the `CLSID_JDim` in the slot `after` bytes past the name.
fn jdim(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
    after: usize,
    what: &str,
) -> Result<f64, String> {
    let id = slot(object, end, after)?;
    let (found, class) = named(cluster, types, id, what)?;
    if class != DIMENSION_CLASS {
        return Err(format!("the {what} object is of class {class}"));
    }
    dimension_value(&found, what)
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

/// The angle the flange turns through from the plane of the face that bounds
/// its edge: the half turn less the entered angle.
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
}

impl Slots<'_, '_> {
    fn double(&self, after: usize, what: &str) -> Result<f64, String> {
        double_slot(self.cluster, self.types, self.object, self.end, after, what)
    }

    fn jdim(&self, after: usize, what: &str) -> Result<f64, String> {
        jdim(self.cluster, self.types, self.object, self.end, after, what)
    }

    /// Whether a relation binds the object in the slot to a document variable.
    fn bound(&self, after: usize, bound: &BTreeSet<u32>) -> Result<bool, String> {
        Ok(bound.contains(&slot(self.object, self.end, after)?))
    }

    fn edges(&self) -> Result<(OrderedSelection, bool), String> {
        let id = slot(self.object, self.end, flange_slots::EDGE)?;
        let (proxy, class) = named(self.cluster, self.types, id, "edge")?;
        if class != PROXY_CLASS {
            return Err(format!("the edge object is of class {class}"));
        }
        sheet_edges(&proxy)
    }

    /// The length of the stored edge, in millimetres.
    fn edge_length(&self) -> Result<f64, String> {
        let id = slot(self.object, self.end, flange_slots::EDGE)?;
        let (proxy, _) = named(self.cluster, self.types, id, "edge")?;
        edge_line(proxy.bytes)
            .map(|line| line.length)
            .ok_or_else(|| "the edge object does not store a straight edge".to_owned())
    }
}

/// The unread-edge selection: a flange states its edge as unread where the
/// proxy does not read.
fn unread_edges() -> OrderedSelection {
    cadmpeg_ir::design::selection::Selection {
        at: cadmpeg_ir::design::selection::Anchor::Input,
        picks: cadmpeg_ir::design::selection::Picks::Unread,
        native: None,
    }
}

/// The relief of a flange, and the names of its dimensions that store zero.
/// The IR holds only positive dimensions, so a zero stays a native option and
/// adds `sheet-metal.flange-field-unread`.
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
    let code = match slots.double(after, "relief type") {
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
        let metres = match slots.double(after, what) {
            Ok(metres) => metres,
            Err(reason) => {
                unread(losses, object, &reason);
                return None;
            }
        };
        if let Ok(false) = slots.bound(after, bound) {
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
    let Some(code) = take(losses, object, slots.double(method_at, "bend method")) else {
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
    if let (Some(key), Some(code)) = (
        option_key("bend_method"),
        (0..=METHOD_CODE_MAX).find(|n| is(code, f64::from(*n))),
    ) {
        options.insert(
            key,
            NativeOption::Integer(Dimension::Literal(i64::from(code))),
        );
    }
    let value = take(losses, object, slots.double(value_at, what)).and_then(|value| {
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
        slots.jdim(flange_slots::PARTIAL_WIDTH, "offset"),
    )?;
    let width = take(
        losses,
        object,
        slots
            .jdim(flange_slots::WIDTH, "width")
            .and_then(|metres| positive_length(metres, "width").map(|_| metres)),
    )?;
    let length = take(losses, object, slots.edge_length())?;
    let mut rest = length - (offset + width) * MM_PER_M;
    // A width that ends at the edge end leaves no setback, within rounding.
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
        slots.double(flange_slots::DIMENSION_SIDE, "dimension side"),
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
            .jdim(flange_slots::LENGTH, "length")
            .and_then(|metres| positive_length(metres, "flange length")),
    )
    .map(FlangeHeight::Distance);
    let angle = take(
        losses,
        object,
        slots.jdim(flange_slots::ANGLE, "angle").and_then(turn),
    );
    // A value bound to a document variable follows the rule (§15.3), which
    // the feature states as `None`.
    let governed = !ir.design.sheet_metal_rules.is_empty();
    let radius = if governed && matches!(slots.bound(flange_slots::RADIUS, bound), Ok(true)) {
        None
    } else {
        take(
            losses,
            object,
            slots
                .double(flange_slots::RADIUS, "bend radius")
                .and_then(bend_radius),
        )
    };
    let mut overrides = Vec::new();
    if radius.is_some() && matches!(slots.bound(flange_slots::RADIUS, bound), Ok(false)) {
        overrides.push("bend_radius");
    }
    let side = take(losses, object, slots.double(flange_slots::SIDE, "side"));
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
        slots.double(flange_slots::MATERIAL_SIDE, "material side"),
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
        slots.double(flange_slots::EXTENT, "extent kind"),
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
                .jdim(flange_slots::PARTIAL_WIDTH, "partial width")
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
                    .jdim(flange_slots::PARTIAL_WIDTH, "start setback")
                    .and_then(|metres| setback(metres, "start setback")),
            );
            let second = take(
                losses,
                object,
                slots
                    .jdim(flange_slots::WIDTH, "end setback")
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
        let Some(value) = take(losses, object, slots.double(after, name)) else {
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
            outline: None,
        }),
        native_options,
        source_settings: NativeOptions::new(),
    }
}

/// State each flange feature. A slot that does not read adds
/// `sheet-metal.flange-field-unread`. The feature is marked as incomplete
/// where it does not hold a stated field in any form.
pub(crate) fn project(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    let bound = bound_objects(cluster, types);
    for entry in listed {
        let Kind::Function(Some(function)) = &entry.kind else {
            continue;
        };
        if function != FUNCTION {
            continue;
        }
        let Some(object) = cluster.object(entry.object) else {
            continue;
        };
        if types.class_name(object.form, object.flags) != Some(PART_CLASS) {
            continue;
        }
        let Some((_, end)) = function_span(&object) else {
            continue;
        };
        let slots = Slots {
            cluster,
            types,
            object: &object,
            end,
        };
        let mut found = Losses {
            notes: losses,
            dropped: false,
        };
        let operation = FeatureOperation::SheetMetal(Box::new(flange(
            &slots,
            entry.object,
            ir,
            &bound,
            &mut found,
        )));
        let dropped = found.dropped;
        let id = feature_id(entry.object);
        if let Some(feature) = ir.design.features.iter_mut().find(|f| f.id == id) {
            feature.definition.operation = operation;
            if dropped {
                feature.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
            }
        }
    }
}

#[cfg(test)]
mod tests;
