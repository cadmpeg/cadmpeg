// SPDX-License-Identifier: Apache-2.0
//! Dimension rows from the binary `FullMData` and `BasFullData` `dim_array`
//! and the round design-radius join shared with the legacy ASCII graph.

use crate::psb::{array_header, complete_compact, consume_if, expect, framing};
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
    let mut fields = find_iter(payload, DIM_ARRAY_FIELD);
    let (Some(field), None) = (fields.next(), fields.next()) else {
        return Vec::new();
    };
    match slots_with_error(payload, field) {
        Ok(elements) => elements.into_iter().filter_map(|(_, row)| row).collect(),
        Err(slot) => {
            losses.push(
                crate::loss::CreoLossCode::DimensionTableUnread.note(format!(
                    "dim_array at byte {} stopped at slot {slot}; its rows are withheld",
                    base + field
                )),
            );
            Vec::new()
        }
    }
}

pub(crate) fn element_spans(payload: &[u8]) -> Option<Vec<ElementSpan>> {
    array_elements(payload).map(|elements| elements.into_iter().map(|(span, _)| span).collect())
}

fn array_elements(payload: &[u8]) -> Option<Vec<(ElementSpan, Option<ModelDimension>)>> {
    let mut fields = find_iter(payload, DIM_ARRAY_FIELD);
    let (Some(field), None) = (fields.next(), fields.next()) else {
        return None;
    };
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

pub(crate) fn chamfer_distance(
    dimensions: &[ModelDimension],
    feature_id: u32,
) -> Option<PositiveReal> {
    match chamfer_size(dimensions, feature_id) {
        RoundDimensionRadius::Constant(value) => Some(value),
        _ => None,
    }
}

pub(crate) fn chamfer_size(dimensions: &[ModelDimension], feature_id: u32) -> RoundDimensionRadius {
    RoundDimensionRadius::from_values(
        dimensions
            .iter()
            .filter(|row| row.feature_id == Some(feature_id))
            .map(|row| {
                (row.dim_type == CHAMFER_DISTANCE_DIMENSION_KIND)
                    .then_some(row.value)
                    .flatten()
            }),
    )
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
    let mut owned = dimensions
        .iter()
        .filter(|row| row.feature_id == Some(feature_id) && row.dim_type == kind);
    let row = owned.next()?;
    owned.next().is_none().then_some(())?;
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
            view.skip(1).ok_or(slot)?;
            complete_compact(&mut view).ok_or(slot)?;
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
    expect(view, &[0xf8])?;
    let attributes = view.counted(u64::from(complete_compact(view)?), 1)?.get();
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
    if view.unread().first() == Some(&CLASS_REFERENCE) {
        view.skip(1)?;
        complete_compact(view)?;
    }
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
    match view.unread() {
        [0xf1 | 0xf3, ..] => view.skip(1),
        [0xf4, 0x04, ..] => view.skip(2),
        _ => Some(()),
    }
}

fn value(view: &mut View<'_>) -> Option<f64> {
    let head = view.u8()?;
    match head {
        0x0d => Some(0.25),
        0x0e => Some(0.5),
        0x00..=0x02 if view.unread().first() == Some(&0x0e) => {
            view.skip(1)?;
            let mut raw = 0.5_f64.to_be_bytes();
            let low = usize::from(head).checked_add(1)?;
            raw.get_mut(8_usize.checked_sub(low)?..)?
                .copy_from_slice(view.take(low)?);
            // endian-exception: reconstructed-scalar
            Some(f64::from_be_bytes(raw))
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
