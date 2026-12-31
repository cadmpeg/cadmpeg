// SPDX-License-Identifier: Apache-2.0
//! Local geometry from source-selected outer `DataBloc` fields.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::{index_from_u32, View};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::{IncreasingParameterInterval, OrthonormalFrame3};

use crate::checked::{is_unit_pair, ExactDeviation};
use crate::native::entity_record::{CatiaEntityRecord, CatiaEntityRecordBody};
use crate::native::properties::{value_after_name, Item, PropertyValue};
use crate::native::CatiaCatalog;
use crate::wire::tokens::{ordinal_entry, tag_entry};

pub(super) fn chart(
    entity: &CatiaEntityRecord,
    catalog: &CatiaCatalog,
    data_bloc_index: u32,
) -> Option<(Point3, OrthonormalFrame3, Vector3)> {
    let values = selected_values::<9>(entity, catalog, data_bloc_index, [0xe0, 0x07])?;
    crate::sketch::frame::chart_frame(&values)
}

pub(super) fn point(
    entity: &CatiaEntityRecord,
    catalog: &CatiaCatalog,
    data_bloc_index: u32,
) -> Option<Point2> {
    let values = selected_values::<2>(entity, catalog, data_bloc_index, [0xe4, 0x07])?;
    Some(Point2::new(values[0], values[1]))
}

/// The origin, the direction, and the two bounds in stored order. The line starts
/// at the first bound.
pub(super) fn line(
    entity: &CatiaEntityRecord,
    catalog: &CatiaCatalog,
    data_bloc_index: u32,
) -> Option<(Point2, Point2, [f64; 2])> {
    let values = selected_values::<7>(entity, catalog, data_bloc_index, [0xe4, 0x07])?;
    is_unit_pair::<ExactDeviation>([values[2], values[3]]).then_some(())?;
    let bounds = [values[4], values[5]];
    let ascending = match values[6] {
        1.0 => bounds,
        -1.0 => [bounds[1], bounds[0]],
        _ => return None,
    };
    IncreasingParameterInterval::new(ascending)?;
    Some((
        Point2::new(values[0], values[1]),
        Point2::new(values[2], values[3]),
        bounds,
    ))
}

pub(super) fn integer(
    entity: &CatiaEntityRecord,
    catalog: &CatiaCatalog,
    schema_index: u32,
) -> Option<i32> {
    selected(
        entity,
        catalog,
        schema_index,
        [0xc0, 0x1c],
        |value| match value {
            PropertyValue::One(Item::Integer(value)) => Some(value),
            _ => None,
        },
    )
    .ok()?
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct MalformedField;

pub(super) fn flags(
    entity: &CatiaEntityRecord,
    catalog: &CatiaCatalog,
    schema_index: u32,
) -> Result<Option<u8>, MalformedField> {
    selected(
        entity,
        catalog,
        schema_index,
        [0xe0, 0x0a],
        |value| match value {
            PropertyValue::Octets(&[value]) => Some(value),
            _ => None,
        },
    )
}

fn selected_values<const N: usize>(
    entity: &CatiaEntityRecord,
    catalog: &CatiaCatalog,
    data_bloc_index: u32,
    value_type: [u8; 2],
) -> Option<[f64; N]> {
    selected(entity, catalog, data_bloc_index, value_type, |value| {
        let PropertyValue::List(items) = value else {
            return None;
        };
        let items = <[Item<'_>; N]>::try_from(items).ok()?;
        let mut values = [0.0; N];
        for (value, item) in values.iter_mut().zip(items) {
            *value = match item {
                Item::Real(real) if real.is_finite() => real,
                _ => return None,
            };
        }
        Some(values)
    })
    .ok()?
}

fn selected<T>(
    entity: &CatiaEntityRecord,
    catalog: &CatiaCatalog,
    schema_index: u32,
    value_type: [u8; 2],
    parse: impl Fn(PropertyValue<'_>) -> Option<T>,
) -> Result<Option<T>, MalformedField> {
    let CatiaEntityRecordBody::Nested { value_payload, .. } = &entity.body else {
        return Err(MalformedField);
    };
    let mut payload = View::over_retained(value_payload);
    let mut field_start = true;
    let mut selected = None;
    while !payload.is_empty() {
        let code = payload.u8().ok_or(MalformedField)?;
        match code {
            0xe5 => {
                let count = payload.u32_le().ok_or(MalformedField)?;
                let count = payload
                    .counted(u64::from(count), 1)
                    .ok_or(MalformedField)?
                    .get();
                payload.skip(count).ok_or(MalformedField)?;
                field_start = false;
                continue;
            }
            0xe6 => {
                payload.skip(8).ok_or(MalformedField)?;
                field_start = false;
                continue;
            }
            0x8e => {
                let mut inline = payload;
                if let Some([size, 0x84]) = inline.array::<2>() {
                    if (0xe8..=0xef).contains(&size) {
                        inline
                            .skip(usize::from(size.checked_sub(0xe7).ok_or(MalformedField)?))
                            .ok_or(MalformedField)?;
                        payload = inline;
                        field_start = false;
                        continue;
                    }
                }
            }
            _ => {}
        }
        if field_start {
            let entry = if code == 0x32 {
                ordinal_entry(payload.u32_le().ok_or(MalformedField)?)
            } else {
                tag_entry(code)
            };
            if entry == Some(index_from_u32(schema_index)) {
                let (stored_type, value, length) =
                    value_after_name(payload.unread(), catalog).ok_or(MalformedField)?;
                let values = (stored_type == value_type)
                    .then(|| parse(value))
                    .flatten()
                    .ok_or(MalformedField)?;
                payload.skip(length).ok_or(MalformedField)?;
                if selected.replace(values).is_some() {
                    return Err(MalformedField);
                }
                field_start = true;
                continue;
            }
            if entry.is_some() {
                field_start = false;
                continue;
            }
        }
        match code {
            0x32 | 0x80 => payload.skip(4).ok_or(MalformedField)?,
            0xd1..=0xe4 => payload.skip(1).ok_or(MalformedField)?,
            _ => {}
        }
        field_start = code == 0xfe;
    }
    Ok(selected)
}

#[cfg(test)]
mod tests;
