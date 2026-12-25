// SPDX-License-Identifier: Apache-2.0
//! Design tables that bind parameters, and their rows (`catia.md` §7.3.5).

use std::collections::{BTreeMap, HashMap};

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::configuration::ParameterOverride;
use cadmpeg_ir::design::edit::{cache_value, evaluate, kind_value, Value};
use cadmpeg_ir::design::expr::{Expression, ExpressionDialect, Neutral, Node};
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::parameter::{ParameterDefinition, ParameterValue};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::scalar::FiniteReal;

use super::expression::{self, Reading};
use super::knowledge::{count_external, relation_name, Drivers, Knowledge, OPTION_TEXT_OPERATION};
use super::record::{Row, Table};
use super::FormulaTransfer;
use super::{agree, native_integer, native_text, Candidates};
use crate::native::named_records::NamedRecord;

const TABLE: &str = "DesignTable";
const CELL_TEXT_OPERATION: &str = "read CATIA design table cell text";

/// A column of a table and the parameter that it binds.
struct Column<'a> {
    name: &'a str,
    parameter: ParameterId,
}

/// The cells that a sheet stores, a header row first.
struct Sheet<'a> {
    cells: Vec<&'a str>,
    width: usize,
}

impl<'a> Knowledge<'_, '_, '_, 'a> {
    /// Reads each active table that binds a parameter. The rows of the one
    /// table of the part configure it.
    pub(super) fn tables(
        &self,
        candidates: &mut Candidates,
        drivers: &Drivers<'_>,
        transfer: &mut FormulaTransfer,
    ) -> Result<(), CodecError> {
        let mut bound = 0_usize;
        let mut read = Vec::new();
        for record in self.records().filter(|it| it.class() == TABLE) {
            let Some(names) = record.properties().texts("associations") else {
                continue;
            };
            if !self.is_active(record) {
                transfer.unstated_table_count += 1;
                continue;
            }
            bound += 1;
            count_external(record, transfer);
            let row = record.properties().integer("configrow");
            let columns = self.columns(record, &names, row, candidates, drivers)?;
            let (Some(columns), Some(sheet)) = (columns, self.sheet(record)) else {
                continue;
            };
            self.ctx.charge_entities(
                u64_from_index(sheet.cells.len()),
                "read CATIA design table cells",
            )?;
            let row = row.and_then(|row| usize::try_from(row).ok());
            if let Some(row) = row {
                read.extend(table(self.ctx, record, &sheet, &columns, row, candidates)?);
            }
        }
        // Several tables are several selectors, and no row of one of them is a
        // configuration of the part.
        transfer.table = read.pop().filter(|_| bound == 1);
        if transfer.table.is_none() {
            transfer.unstated_table_count += bound;
        }
        Ok(())
    }

    /// The columns of `record`, where each one binds a parameter that only the
    /// table drives. Each bound parameter names its column.
    fn columns(
        &self,
        record: &NamedRecord<'_>,
        names: &[&'a str],
        row: Option<i32>,
        candidates: &mut Candidates,
        drivers: &Drivers<'_>,
    ) -> Result<Option<Vec<Column<'a>>>, CodecError> {
        let outputs = self.members(record, "paramout")?;
        if outputs.len() != names.len() {
            return Ok(None);
        }
        let table = relation_name(record);
        let mut columns = Vec::with_capacity(names.len());
        for (output, name) in outputs.into_iter().zip(names.iter().copied()) {
            let Some(output) = output else { continue };
            let Some(candidate) = candidates.user(self.ctx, output.entity, output.catalog)? else {
                continue;
            };
            let parameter = &mut candidate.parameter;
            let text = name.len() + table.as_ref().map_or(0, |table| table.as_str().len());
            self.ctx
                .retain_bytes(u64_from_index(text), OPTION_TEXT_OPERATION)?;
            parameter
                .options
                .extend(native_text("design_table_column", name));
            if let Some(table) = &table {
                parameter
                    .options
                    .extend(native_text("design_table", table.as_str()));
            }
            if let Some(row) = row {
                parameter
                    .options
                    .extend(native_integer("design_table_row", row));
            }
            let free = !drivers
                .output_counts
                .contains_key(output.entity.id.as_str());
            if free && matches!(parameter.definition, ParameterDefinition::Expression(_)) {
                columns.push(Column {
                    name,
                    parameter: parameter.id.clone(),
                });
            }
        }
        Ok((columns.len() == names.len()).then_some(columns))
    }

    /// The sheet of `record`, where it stores its cells.
    fn sheet(&self, record: &NamedRecord<'_>) -> Option<Sheet<'a>> {
        let sheet = self.named.target(record, "sheet")?;
        let properties = sheet.properties();
        let cells = properties.texts("sheetCopy")?;
        let count = |name| usize::try_from(properties.integer(name)?).ok();
        let (width, height) = (count("columnsNb")?, count("rowsNb")?);
        (width > 0 && height > 1 && width.checked_mul(height)? == cells.len())
            .then_some(Sheet { cells, width })
    }
}

/// The rows of `sheet`. `None` where a column has no header cell, or where a
/// cell of the row in force, counted from one below the header, is not the
/// stored value of its parameter. Several columns can read one sheet column.
fn table(
    ctx: &DecodeContext<'_>,
    record: &NamedRecord<'_>,
    sheet: &Sheet<'_>,
    columns: &[Column<'_>],
    row: usize,
    candidates: &Candidates,
) -> Result<Option<Table>, CodecError> {
    let mut lines = sheet.cells.chunks_exact(sheet.width);
    let headers = lines.next().unwrap_or_default();
    ctx.retain_bytes(text_length(headers.iter()), CELL_TEXT_OPERATION)?;
    let mut places = HashMap::new();
    for (at, header) in headers.iter().enumerate() {
        let (name, unit) = header_parts(header);
        places.entry(*header).or_insert((at, unit));
        places.entry(name).or_insert((at, unit));
    }
    let columns = columns
        .iter()
        .map(|column| {
            let (at, unit) = *places.get(column.name)?;
            let parameter = &candidates.0.get(&column.parameter)?.parameter;
            Some((at, unit, parameter))
        })
        .collect::<Option<Vec<_>>>();
    let Some(columns) = columns else {
        return Ok(None);
    };
    for cells in lines.clone() {
        ctx.charge_entities(
            u64_from_index(columns.len()),
            "read CATIA design table rows",
        )?;
        let stated = columns.iter().filter_map(|(at, _, _)| cells.get(*at));
        ctx.retain_bytes(text_length(stated), CELL_TEXT_OPERATION)?;
    }
    let rows = lines
        .map(|cells| {
            let stated = columns
                .iter()
                .filter_map(|(at, unit, parameter)| {
                    let read = cell(cells.get(*at)?, *unit, &parameter.kind)?;
                    Some((parameter.id.clone(), read))
                })
                .collect::<BTreeMap<_, _>>();
            Row {
                complete: stated.len() == columns.len(),
                cells: stated,
            }
        })
        .collect::<Vec<_>>();
    let in_force = row
        .checked_sub(1)
        .and_then(|active| Some((active, rows.get(active)?)));
    let Some((active, in_force)) = in_force else {
        return Ok(None);
    };
    let agrees = columns.iter().all(|(_, _, parameter)| {
        let read = in_force
            .cells
            .get(&parameter.id)
            .and_then(|cell| cell.value.as_ref());
        let value = |value: &_| match (&parameter.kind, value) {
            (ValueKind::Native(_), ParameterValue::Number(value)) => Some(Value::Number {
                value: *value,
                quantity: Quantity::REAL,
            }),
            (kind, value) => cache_value(kind, value),
        };
        let read = read.and_then(value);
        let stored = parameter.value.as_ref().and_then(value);
        read.zip(stored)
            .is_some_and(|(read, stored)| agree(&stored, &read))
    });
    Ok(agrees.then(|| Table {
        native_ref: record.entity.id.clone(),
        active,
        rows,
    }))
}

fn text_length<'t>(texts: impl Iterator<Item = &'t &'t str>) -> u64 {
    texts.map(|text| u64_from_index(text.len())).sum()
}

/// The name and the unit of the header `<name> (<unit>)`.
fn header_parts(header: &str) -> (&str, Option<&str>) {
    header
        .strip_suffix(')')
        .and_then(|header| header.rsplit_once(" ("))
        .map_or((header, None), |(name, unit)| (name, Some(unit)))
}

/// The value of a cell as a value of `kind`. A number can have a decimal comma
/// and a unit. The unit of a number without one is that of its column, or the
/// millimetre or the degree.
fn cell(text: &str, unit: Option<&str>, kind: &ValueKind) -> Option<ParameterOverride> {
    let (expression, value) = match kind {
        ValueKind::Text => (
            Expression::Neutral(Neutral(Node::Text(text.to_owned()))),
            ParameterValue::Text(text.to_owned()),
        ),
        ValueKind::Native(_) => {
            let number = decimal(text).parse::<f64>().ok()?;
            (
                Expression::source(ExpressionDialect::Catia, text, [], []),
                ParameterValue::Number(FiniteReal::new(number)?),
            )
        }
        ValueKind::Quantity(_) | ValueKind::Integer | ValueKind::Boolean => {
            let mut number = decimal(text);
            if number.ends_with(|last: char| last.is_ascii_digit() || last == '.') {
                number.push_str(match (unit, kind) {
                    (Some(unit), _) => unit,
                    (None, ValueKind::Quantity(Quantity::LENGTH)) => "mm",
                    (None, ValueKind::Quantity(Quantity::ANGLE)) => "deg",
                    (None, _) => "",
                });
            }
            let Reading::Tree { tree, .. } = expression::read(&number, &HashMap::new(), kind)?
            else {
                return None;
            };
            let value = evaluate(&tree, &mut |_| None::<Value>).ok()?;
            let value = kind_value(kind, value).ok()?;
            (Expression::Neutral(Neutral(tree)), value)
        }
    };
    Some(ParameterOverride {
        expression: Some(expression),
        value: Some(value),
    })
}

/// `text` with its decimal comma as a point.
fn decimal(text: &str) -> String {
    text.trim().replacen(',', ".", 1)
}

#[cfg(test)]
mod tests;
