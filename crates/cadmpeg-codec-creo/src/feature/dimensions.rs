// SPDX-License-Identifier: Apache-2.0
//! Dimension rows from the binary `FullMData` and `BasFullData` `dim_array`
//! and the round design-radius join shared with the legacy ASCII graph.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::psb::{
    self, array_header, complete_compact, consume_if, expect, framing, skip_class_ref,
};
use cadmpeg_core::bytes::{find_from, find_iter};
use cadmpeg_core::decode::View;
use cadmpeg_ir::scalar::PositiveReal;

const ROUND_DIMENSION_KIND: u32 = 3;
const CHAMFER_DISTANCE_DIMENSION_KIND: u32 = 9;
const SHELL_WALL_DIMENSION_KIND: u32 = 209;
const SWEEP_DEPTH_DIMENSION_KIND: u32 = 62;
pub(crate) const ANGULAR_DIMENSION_TYPE: u32 = 21;

pub(crate) fn sweep_depth(dimensions: &[ModelDimension], feature_id: u32) -> Option<PositiveReal> {
    sole_dimension_of_kind(dimensions, feature_id, SWEEP_DEPTH_DIMENSION_KIND)
}

const DIM_ARRAY_FIELD: &[u8] = b"\xe0\x00dim_array\x00";
const NAMED_ITEM_LABEL: &[u8] = b"\xe0\x00dtl_named_item\x00\xe2";
const ITEM_LABELS: &[u8] = b"\xe0\x00dtl_item\x00\xe2\xe0\x0aname\x00";
const TYPE_LABEL: &[u8] = b"\xe0\x01type\x00";
const NAMED_ITEM_FIELDS: &[u8] = b"\xe2\xe2\xe1";
const NULL_ELEMENT: u8 = 0xe1;
const NULL_NAME: u8 = 0xe1;
const COMPOUND_OPEN: u8 = 0xe3;
const CLASS_REFERENCE: u8 = 0xf7;
const DIMENSION_TYPE: u8 = 0x08;
const NULL_FEATURE: u8 = 0xf6;
const ATTRIBUTE_PREFIX: u8 = 0xf5;
const SYMBOL_OPEN: u8 = 0xe2;
const SYMBOL_LABEL: &[u8] = b"\xe0\x00symbol\x00";
const SYMBOL_TOKEN: &[u8] = b"\xf4\x04";
const SYMBOL_TYPE_LABEL: &[u8] = b"\xe2\xe0\x01type\x00";
const SYMBOL_INDEX_LABEL: &[u8] = b"\xe0\x01text(i_val)\x00";
const PROTOTYPE_SYMBOL_CLOSE: u8 = 0xf2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ElementForm {
    NamedItem,
    Bare,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum RoundDimensionRadius {
    NotPresent,
    Constant(PositiveReal),
    Ambiguous,
}

impl RoundDimensionRadius {
    pub(crate) fn from_values(values: impl IntoIterator<Item = Option<f64>>) -> Self {
        let mut state = Self::NotPresent;
        for value in values {
            let Some(value) = value.and_then(PositiveReal::new) else {
                return Self::Ambiguous;
            };
            match state {
                Self::Constant(first) if first.get().to_bits() != value.get().to_bits() => {
                    return Self::Ambiguous;
                }
                Self::Constant(_) => {}
                _ => state = Self::Constant(value),
            }
        }
        state
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ModelDimension {
    pub(crate) offset: usize,
    pub(crate) dim_type: u32,
    pub(crate) feature_id: Option<u32>,
    pub(crate) value: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ElementSpan {
    pub(crate) slot: usize,
    pub(crate) start: usize,
    pub(crate) end: usize,
}

pub(crate) fn dimensions_with_losses(
    payload: &[u8],
    base: usize,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Vec<ModelDimension> {
    let fields = find_iter(payload, DIM_ARRAY_FIELD);
    let Some(field) = cadmpeg_core::decode::exactly_one(fields) else {
        return Vec::new();
    };
    match slots_with_error(payload, field) {
        Ok(elements) => elements.into_iter().filter_map(|(_, row)| row).collect(),
        Err(slot) => {
            let position = base.checked_add(field).map_or_else(
                || format!("base {base} + {field}"),
                |offset| offset.to_string(),
            );
            losses.push(
                crate::loss::CreoLossCode::DimensionTableUnread.note(format!(
                    "dim_array at byte {position} stopped at slot {slot}; its rows are withheld"
                )),
            );
            Vec::new()
        }
    }
}

pub(crate) fn element_spans(payload: &[u8]) -> Option<Vec<ElementSpan>> {
    array_elements(payload).map(|elements| elements.into_iter().map(|(span, _)| span).collect())
}

pub(crate) fn array_elements(payload: &[u8]) -> Option<Vec<(ElementSpan, Option<ModelDimension>)>> {
    let fields = find_iter(payload, DIM_ARRAY_FIELD);
    let field = cadmpeg_core::decode::exactly_one(fields)?;
    slots_with_error(payload, field).ok()
}

pub(crate) fn round_radius(dimensions: &[ModelDimension], feature_id: u32) -> RoundDimensionRadius {
    RoundDimensionRadius::from_values(
        dimensions
            .iter()
            .filter(|row| {
                row.dim_type == ROUND_DIMENSION_KIND && row.feature_id == Some(feature_id)
            })
            .map(|row| row.value),
    )
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum ChamferDimensionSize {
    NotPresent,
    Constant(PositiveReal),
    Distances(PositiveReal, PositiveReal),
    DistanceAngle(PositiveReal, PositiveReal),
    Ambiguous,
}

pub(crate) fn chamfer_size(dimensions: &[ModelDimension], feature_id: u32) -> ChamferDimensionSize {
    use ChamferDimensionSize as Size;
    let mut owned = dimensions
        .iter()
        .filter(|row| row.feature_id == Some(feature_id))
        .map(|row| Some((row.dim_type, row.value.and_then(PositiveReal::new)?)));
    let (distance, second) = match (owned.next(), owned.next()) {
        (None, _) => return Size::NotPresent,
        (Some(Some((CHAMFER_DISTANCE_DIMENSION_KIND, distance))), second) => (distance, second),
        (Some(_), _) => return Size::Ambiguous,
    };
    let equal = |row: Option<(u32, PositiveReal)>| {
        row.is_some_and(|(kind, value)| {
            kind == CHAMFER_DISTANCE_DIMENSION_KIND
                && value.get().to_bits() == distance.get().to_bits()
        })
    };
    match second {
        None => Size::Constant(distance),
        Some(second) if equal(second) => {
            if owned.all(equal) {
                Size::Constant(distance)
            } else {
                Size::Ambiguous
            }
        }
        Some(Some((kind, value))) if owned.next().is_none() => match kind {
            CHAMFER_DISTANCE_DIMENSION_KIND => Size::Distances(distance, value),
            ANGULAR_DIMENSION_TYPE if value.get() < 180.0 => Size::DistanceAngle(distance, value),
            _ => Size::Ambiguous,
        },
        Some(_) => Size::Ambiguous,
    }
}

pub(crate) fn shell_thickness(
    dimensions: &[ModelDimension],
    feature_id: u32,
) -> Option<PositiveReal> {
    sole_dimension_of_kind(dimensions, feature_id, SHELL_WALL_DIMENSION_KIND)
}

fn sole_dimension_of_kind(
    dimensions: &[ModelDimension],
    feature_id: u32,
    kind: u32,
) -> Option<PositiveReal> {
    let owned = dimensions
        .iter()
        .filter(|row| row.feature_id == Some(feature_id) && row.dim_type == kind);
    let row = cadmpeg_core::decode::exactly_one(owned)?;
    PositiveReal::new(row.value?)
}

#[cfg(test)]
pub(crate) fn dimensions(payload: &[u8]) -> Vec<ModelDimension> {
    array_elements(payload)
        .map(|elements| elements.into_iter().filter_map(|(_, row)| row).collect())
        .unwrap_or_default()
}

fn slots_with_error(
    payload: &[u8],
    field: usize,
) -> Result<Vec<(ElementSpan, Option<ModelDimension>)>, usize> {
    let mut view = View::over_retained(payload);
    view.seek(field.checked_add(DIM_ARRAY_FIELD.len()).ok_or(0_usize)?)
        .ok_or(0_usize)?;
    optional_token(&mut view).ok_or(0_usize)?;
    let count = array_header(&mut view, complete_compact)
        .map_err(|_| 0_usize)?
        .count
        .get();
    let mut elements = Vec::new();
    let mut layout = None;
    for slot in 0..count {
        while view.unread().first() == Some(&CLASS_REFERENCE) {
            skip_class_ref(&mut view, complete_compact).ok_or(slot)?;
        }
        let start = view.position();
        match *view.unread().first().ok_or(slot)? {
            NULL_ELEMENT => view.skip(1).ok_or(slot)?,
            COMPOUND_OPEN => match layout {
                None => {
                    let (row, prototype_layout, end) =
                        prototype(payload, &mut view, slot).ok_or(slot)?;
                    elements.push((ElementSpan { slot, start, end }, Some(row)));
                    layout = Some(prototype_layout);
                }
                Some(layout) => {
                    let last = slot.checked_add(1).ok_or(slot)? == count;
                    let mut fields = later_element(payload, &mut view, slot, last).ok_or(slot)?;
                    let end = fields.window().len();
                    let row = positional_fields(&mut fields, layout);
                    elements.push((ElementSpan { slot, start, end }, row));
                }
            },
            _ => return Err(slot),
        }
    }
    Ok(elements)
}

#[derive(Debug, Clone, Copy)]
struct Layout {
    form: ElementForm,
    attributes: usize,
}

fn prototype(
    payload: &[u8],
    view: &mut View<'_>,
    slot: usize,
) -> Option<(ModelDimension, Layout, usize)> {
    let opener = view.position();
    let symbol = find_from(payload, SYMBOL_LABEL, opener)?;
    view.seek(symbol.checked_add(SYMBOL_LABEL.len())?)?;
    if view.unread().starts_with(SYMBOL_TOKEN) {
        view.skip(SYMBOL_TOKEN.len())?;
    }
    expect(view, SYMBOL_TYPE_LABEL)?;
    complete_compact(view)?;
    expect(view, SYMBOL_INDEX_LABEL)?;
    (usize::try_from(complete_compact(view)?).ok()? == slot).then_some(())?;
    expect(view, &[PROTOTYPE_SYMBOL_CLOSE])?;
    let mut fields = View::over_retained(payload.get(..symbol)?);
    fields.seek(opener)?;
    let (row, layout) = prototype_fields(&mut fields)?;
    Some((row, layout, symbol))
}

fn prototype_fields(view: &mut View<'_>) -> Option<(ModelDimension, Layout)> {
    expect(view, &[COMPOUND_OPEN])?;
    let offset = view.position();
    let form = if view.unread().starts_with(NAMED_ITEM_LABEL) {
        view.skip(NAMED_ITEM_LABEL.len())?;
        if view.unread().starts_with(ITEM_LABELS) {
            view.skip(ITEM_LABELS.len())?;
        } else {
            expect(view, &[CLASS_REFERENCE])?;
            complete_compact(view)?;
            expect(view, &[0xe2])?;
        }
        labeled_byte(view, NULL_NAME)?;
        ElementForm::NamedItem
    } else {
        ElementForm::Bare
    };
    expect(view, TYPE_LABEL)?;
    labeled_byte(view, DIMENSION_TYPE)?;
    expect(view, b"\xe0\x01dim_type\x00")?;
    framing(view)?;
    let dim_type = complete_compact(view)?;
    expect(view, b"\xe0\x01feat_id\x00")?;
    framing(view)?;
    let feature_id = if consume_if(view, NULL_FEATURE)? {
        None
    } else {
        Some(owner(view)?)
    };
    expect(view, b"\xe0\x01attr_arr\x00")?;
    framing(view)?;
    let attributes = crate::psb::array_count(view, complete_compact)?;
    let attributes = view.counted(u64::from(attributes), 1)?.get();
    attribute_values(view, attributes)?;
    expect(view, b"\xe0\x00dim_dat_ptr\x00")?;
    labeled_byte(view, COMPOUND_OPEN)?;
    expect(view, b"\xe0\x02value\x00")?;
    framing(view)?;
    let row = ModelDimension {
        offset,
        dim_type,
        feature_id,
        value: value(view),
    };
    Some((row, Layout { form, attributes }))
}

fn later_element<'a>(
    payload: &'a [u8],
    view: &mut View<'_>,
    slot: usize,
    last: bool,
) -> Option<View<'a>> {
    let opener = view.position();
    let (symbol, end) = later_symbol(payload, opener.checked_add(1)?, slot, last)?;
    view.seek(end)?;
    let mut fields = View::over_retained(payload.get(..symbol)?);
    fields.seek(opener)?;
    Some(fields)
}

fn later_symbol(payload: &[u8], from: usize, slot: usize, last: bool) -> Option<(usize, usize)> {
    let rest = payload.get(from..)?;
    find_iter(rest, &[SYMBOL_OPEN]).find_map(|relative| {
        let symbol = from.checked_add(relative)?;
        let mut view = View::over_retained(payload);
        view.seek(symbol.checked_add(1)?)?;
        complete_compact(&mut view)?;
        (usize::try_from(complete_compact(&mut view)?).ok()? == slot).then_some(())?;
        let next = view.unread().first();
        (last
            || matches!(
                next,
                Some(&(NULL_ELEMENT | COMPOUND_OPEN | CLASS_REFERENCE))
            ))
        .then_some((symbol, view.position()))
    })
}

fn positional_fields(view: &mut View<'_>, layout: Layout) -> Option<ModelDimension> {
    expect(view, &[COMPOUND_OPEN])?;
    skip_class_ref(view, complete_compact)?;
    let offset = view.position();
    if layout.form == ElementForm::NamedItem {
        expect(view, NAMED_ITEM_FIELDS)?;
    }
    expect(view, &[DIMENSION_TYPE])?;
    let dim_type = complete_compact(view)?;
    let feature_id = if consume_if(view, NULL_FEATURE)? {
        None
    } else {
        Some(owner(view)?)
    };
    attribute_values(view, layout.attributes)?;
    expect(view, &[COMPOUND_OPEN])?;
    Some(ModelDimension {
        offset,
        dim_type,
        feature_id,
        value: value(view),
    })
}

/// Read `count` integer elements of `attr_arr`: compact integers,
/// `c0..df XX YY`, `eb` with four bytes, and `e4` repeats, each after any
/// `f5` prefixes.
fn attribute_values(view: &mut View<'_>, count: usize) -> Option<()> {
    for _ in 0..count {
        while view.unread().first() == Some(&ATTRIBUTE_PREFIX) {
            view.skip(1)?;
        }
        match view.unread().first()? {
            0x00..=0xdf => {
                let (_, next) = crate::psb::packed_compact_int(view.window(), view.position())?;
                view.seek(next)?;
            }
            0xeb => view.skip(5)?,
            0xe4 => view.skip(1)?,
            _ => return None,
        }
    }
    Some(())
}

fn optional_token(view: &mut View<'_>) -> Option<()> {
    psb::skip_wrapper(view, &[0xf1, 0xf3], &[0x04])
}

fn value(view: &mut View<'_>) -> Option<f64> {
    let head = view.u8()?;
    match head {
        0x0d => Some(0.25),
        0x0e => Some(0.5),
        0x00..=0x02 if view.unread().first() == Some(&0x0e) => {
            crate::scalar::replaced_constant(head, view, |selector| {
                (selector == 0x0e).then_some(0.5)
            })
        }
        _ => crate::scalar::frame_scalar(head, view),
    }
}

fn owner(view: &mut View<'_>) -> Option<u32> {
    let start = view.position();
    let value = crate::psb::compact(view)?;
    let width = view.position().checked_sub(start)?;
    match width {
        1 | 2 => Some(value),
        3 if value >= 0x4000 => Some(value),
        _ => None,
    }
}

fn labeled_byte(view: &mut View<'_>, byte: u8) -> Option<()> {
    framing(view)?;
    expect(view, &[byte])
}

#[cfg(test)]
mod tests;
