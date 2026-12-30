// SPDX-License-Identifier: Apache-2.0
//! The parameters of attribute tables: a definition (Type 322) and the
//! instances (Type 422) that state rows of its values.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::ops::Range;

use crate::parameter::ParameterRecord;

const ATTRIBUTE_COUNT: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Attribute {
    pub(crate) at: usize,
    pub(crate) count: Option<usize>,
}

impl Attribute {
    /// The parameters of the values that a definition of `form` states for
    /// it. A display template follows each value in Form 2.
    pub(crate) fn values(self, form: i64) -> impl Iterator<Item = usize> {
        let width = value_width(form).unwrap_or(0);
        let count = if width == 0 { None } else { self.count };
        (0..count.unwrap_or(0)).filter_map(move |value| {
            self.at
                .checked_add(3)?
                .checked_add(value.checked_mul(width)?)
        })
    }
}

const fn value_width(form: i64) -> Option<usize> {
    match form {
        0 => Some(0),
        1 => Some(1),
        2 => Some(2),
        _ => None,
    }
}

pub(crate) fn attributes(
    record: &ParameterRecord,
    form: i64,
    end: usize,
) -> Option<(Vec<Attribute>, usize)> {
    let width = value_width(form)?;
    let attribute_count = usize::try_from(record.integer(ATTRIBUTE_COUNT)?).ok()?;
    let mut attributes = Vec::new();
    let mut at = ATTRIBUTE_COUNT.checked_add(1)?;
    for _ in 0..attribute_count {
        let count = at.checked_add(2)?;
        if count > end {
            return None;
        }
        let attribute = Attribute {
            at,
            count: record
                .integer_or(count, 1)
                .and_then(|count| usize::try_from(count).ok()),
        };
        at = count.checked_add(1)?;
        if width > 0 {
            let values = attribute.count?.checked_mul(width)?;
            at = at.checked_add(values)?;
            let held = if values == 0 {
                at
            } else {
                at.checked_sub(width.checked_sub(1)?)?
            };
            if held > end {
                return None;
            }
        }
        attributes.push(attribute);
    }
    Some((attributes, at))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UnstatableAttributeTable {
    AttributeCount,
    ValueCount { attribute: usize },
    ValueTotal,
    RowCount,
    RowsNotHeld { declared: usize, available: usize },
}

impl UnstatableAttributeTable {
    /// What the decode report states about the instance at `sequence`.
    pub(crate) fn message(self, sequence: u32) -> String {
        let reason = match self {
            Self::AttributeCount => {
                "states no attribute count in its attribute-table definition".to_owned()
            }
            Self::ValueCount { attribute } => format!(
                "states no value count for attribute {attribute} in its attribute-table definition"
            ),
            Self::ValueTotal => {
                "states per-attribute value counts that sum past an addressable row".to_owned()
            }
            Self::RowCount => "states no row count".to_owned(),
            Self::RowsNotHeld {
                declared,
                available,
            } => format!(
                "declares {declared} attribute rows; its Parameter Data record holds {available} values"
            ),
        };
        format!("IGES attribute table instance D{sequence} {reason}, so no attribute row was read")
    }
}

/// The values that one row holds in the instances of the Form 0 definition
/// `record`, whose parameters end at `end`.
pub(crate) fn values_per_row(
    record: &ParameterRecord,
    end: usize,
) -> Result<usize, UnstatableAttributeTable> {
    let (attributes, _) =
        attributes(record, 0, end).ok_or(UnstatableAttributeTable::AttributeCount)?;
    let mut total = 0_usize;
    for (attribute, stated) in attributes.iter().enumerate() {
        let count = stated
            .count
            .ok_or(UnstatableAttributeTable::ValueCount { attribute })?;
        total = total
            .checked_add(count)
            .ok_or(UnstatableAttributeTable::ValueTotal)?;
    }
    Ok(total)
}

/// The parameters that hold the values of the instance `record` of `form`,
/// row by row, where its parameters end at `end`. A Form 0 instance states one
/// row and a Form 1 instance states its row count.
pub(crate) fn instance_values(
    record: &ParameterRecord,
    form: i64,
    values_per_row: usize,
    end: usize,
) -> Result<Range<usize>, UnstatableAttributeTable> {
    let (start, declared) = if form == 0 {
        (1, 1)
    } else {
        let declared = record
            .integer(1)
            .and_then(|count| usize::try_from(count).ok())
            .ok_or(UnstatableAttributeTable::RowCount)?;
        (2, declared)
    };
    let available = (start..end).len();
    declared
        .checked_mul(values_per_row)
        .filter(|values| *values <= available)
        .and_then(|values| Some(start..start.checked_add(values)?))
        .ok_or(UnstatableAttributeTable::RowsNotHeld {
            declared,
            available,
        })
}

#[cfg(test)]
mod tests;
