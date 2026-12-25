// SPDX-License-Identifier: Apache-2.0
//! The parameters of attribute tables: a definition (Type 322) and the
//! instances (Type 422) that state rows of its values.

use std::ops::Range;

use crate::parameter::ParameterRecord;

/// The parameter that states how many attributes a definition has.
const ATTRIBUTE_COUNT: usize = 3;

/// One attribute of a definition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Attribute {
    /// The parameter that states its type. The type of its values, their
    /// count, and the values of the definition follow.
    pub(crate) at: usize,
    /// How many values it has in a row, `None` where the record states no
    /// usable count.
    pub(crate) count: Option<usize>,
}

impl Attribute {
    /// The parameters of the values that a definition of `form` states for
    /// it. A display template follows each value in Form 2.
    pub(crate) fn values(self, form: i64) -> impl Iterator<Item = usize> {
        let width = value_width(form).unwrap_or(0);
        let count = if width == 0 { None } else { self.count };
        (0..count.unwrap_or(0)).map(move |value| self.at + 3 + value * width)
    }
}

/// The parameters that each value takes in a definition of `form`.
const fn value_width(form: i64) -> Option<usize> {
    match form {
        0 => Some(0),
        1 => Some(1),
        2 => Some(2),
        _ => None,
    }
}

/// The attributes of the definition `record` of `form`, whose parameters end
/// at `end`, and the parameter after them. `None` where the record does not
/// hold them all. The end of the record defaults the last value count and the
/// last display template.
pub(crate) fn attributes(
    record: &ParameterRecord,
    form: i64,
    end: usize,
) -> Option<(Vec<Attribute>, usize)> {
    let width = value_width(form)?;
    let attribute_count = usize::try_from(record.integer(ATTRIBUTE_COUNT)?).ok()?;
    let mut attributes = Vec::new();
    let mut at = ATTRIBUTE_COUNT + 1;
    for _ in 0..attribute_count {
        let count = at + 2;
        if count > end {
            return None;
        }
        let attribute = Attribute {
            at,
            count: record
                .integer_or(count, 1)
                .and_then(|count| usize::try_from(count).ok()),
        };
        at = count + 1;
        if width > 0 {
            let values = attribute.count?.checked_mul(width)?;
            at = at.checked_add(values)?;
            let held = if values == 0 { at } else { at - (width - 1) };
            if held > end {
                return None;
            }
        }
        attributes.push(attribute);
    }
    Some((attributes, at))
}

/// Why an instance states no readable rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UnstatableAttributeTable {
    /// The definition record does not hold the attributes it declares.
    AttributeCount,
    /// The definition record does not state a usable value count for one
    /// attribute: the count field lies past the record's parameter end, or the
    /// record states it as a negative integer, a real or a string.
    ValueCount { attribute: usize },
    /// The per-attribute value counts sum past what `usize` can state.
    ValueTotal,
    /// The instance record does not state a row count.
    RowCount,
    /// The instance record's primary parameters do not hold the rows it
    /// declares.
    RowsNotHeld { declared: usize, available: usize },
}

impl UnstatableAttributeTable {
    /// The clause naming this refusal in the instance's loss message.
    pub(crate) fn reason(self) -> String {
        match self {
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
        }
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
    let available = end.checked_sub(start).unwrap_or_default();
    declared
        .checked_mul(values_per_row)
        .filter(|values| *values <= available)
        .map(|values| start..start + values)
        .ok_or(UnstatableAttributeTable::RowsNotHeld {
            declared,
            available,
        })
}

#[cfg(test)]
mod tests;
