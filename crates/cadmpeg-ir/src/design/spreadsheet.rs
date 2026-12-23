// SPDX-License-Identifier: Apache-2.0
//! Spreadsheets: the sheets that own some of a scope's parameters.
//!
//! A sheet is a feature whose operation is `Spreadsheet(s)`, naming its one
//! record `s` here. Each used cell holds its address and the parameter that
//! holds the cell's content as its expression.

#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::ser::SerializeStruct;
use serde::{Deserialize, Serialize, Serializer};

use std::collections::HashSet;
use std::num::NonZeroU32;

use crate::design::ids::{ParameterId, SpreadsheetId};
use crate::ids::Identity;
use serialization::Dimensions;

/// One sheet and its ordered cell and layout state. The feature whose
/// operation names the sheet owns it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(try_from = "SpreadsheetWire", into = "SpreadsheetWire")]
pub struct Spreadsheet {
    /// The sheet's identity.
    pub id: SpreadsheetId,
    cells: Vec<SpreadsheetCell>,
    column_widths: Vec<SpreadsheetDimension>,
    row_heights: Vec<SpreadsheetDimension>,
    merged_ranges: Vec<SpreadsheetRange>,
    /// The sheet's native record.
    pub native_ref: Option<Identity>,
}

impl Spreadsheet {
    /// Builds a sheet with distinct cells and dimensions and disjoint merged
    /// ranges, each starting at a cell.
    ///
    /// # Errors
    ///
    /// Names the repeated cell, address, or index, or the merged range that
    /// starts at no cell or overlaps another.
    pub fn new(
        id: SpreadsheetId,
        cells: Vec<SpreadsheetCell>,
        column_widths: Vec<SpreadsheetDimension>,
        row_heights: Vec<SpreadsheetDimension>,
        merged_ranges: Vec<SpreadsheetRange>,
        native_ref: Option<Identity>,
    ) -> Result<Self, String> {
        check_layout(&cells, &column_widths, &row_heights, &merged_ranges)?;
        Ok(Self {
            id,
            cells,
            column_widths,
            row_heights,
            merged_ranges,
            native_ref,
        })
    }

    /// The used cells, in persistence order.
    #[must_use]
    pub fn cells(&self) -> &[SpreadsheetCell] {
        &self.cells
    }

    /// The column widths that differ from the default.
    #[must_use]
    pub fn column_widths(&self) -> &[SpreadsheetDimension] {
        &self.column_widths
    }

    /// The row heights that differ from the default.
    #[must_use]
    pub fn row_heights(&self) -> &[SpreadsheetDimension] {
        &self.row_heights
    }

    /// The merged rectangular ranges.
    #[must_use]
    pub fn merged_ranges(&self) -> &[SpreadsheetRange] {
        &self.merged_ranges
    }
}

impl Serialize for Spreadsheet {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let length = 5 + usize::from(self.native_ref.is_some());
        let mut wire = serializer.serialize_struct("Spreadsheet", length)?;
        wire.serialize_field("id", &self.id)?;
        wire.serialize_field("cells", &self.cells)?;
        wire.serialize_field("column_widths", &Dimensions::columns(&self.column_widths))?;
        wire.serialize_field("row_heights", &Dimensions::rows(&self.row_heights))?;
        wire.serialize_field("merged_ranges", &self.merged_ranges)?;
        if let Some(native_ref) = &self.native_ref {
            wire.serialize_field("native_ref", native_ref)?;
        }
        wire.end()
    }
}

/// One sheet and its ordered cell and layout state. The feature whose
/// operation names the sheet owns it.
#[derive(Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "Spreadsheet"))]
#[serde(deny_unknown_fields)]
struct SpreadsheetWire {
    /// The sheet's identity.
    id: SpreadsheetId,
    /// The used cells, in persistence order.
    cells: Vec<SpreadsheetCell>,
    /// The column widths that differ from the default, each named by its
    /// column letters.
    column_widths: Vec<SpreadsheetDimensionWire>,
    /// The row heights that differ from the default, each named by its row
    /// number.
    row_heights: Vec<SpreadsheetDimensionWire>,
    /// The merged rectangular ranges.
    merged_ranges: Vec<SpreadsheetRange>,
    /// The sheet's native record.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_native_ref"
    )]
    native_ref: Option<Identity>,
}

impl TryFrom<SpreadsheetWire> for Spreadsheet {
    type Error = String;

    fn try_from(wire: SpreadsheetWire) -> Result<Self, Self::Error> {
        Self::new(
            wire.id,
            wire.cells,
            column_widths(wire.column_widths)?,
            row_heights(wire.row_heights)?,
            wire.merged_ranges,
            wire.native_ref,
        )
    }
}

#[cfg(feature = "schema")]
impl JsonSchema for Spreadsheet {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "Spreadsheet".into()
    }

    fn schema_id() -> std::borrow::Cow<'static, str> {
        concat!(module_path!(), "::Spreadsheet").into()
    }

    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        SpreadsheetWire::json_schema(generator)
    }
}

cadmpeg_core::named_optional_field!(deserialize_native_ref<T>, T, "native_ref");

/// One used spreadsheet cell and its A1 address.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(try_from = "SpreadsheetCellWire", into = "SpreadsheetCellWire")]
pub struct SpreadsheetCell {
    /// One-based row and column.
    pub address: CellAddress,
    /// Parameter that stores the cell expression and value.
    pub parameter: ParameterId,
}

#[derive(Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
struct SpreadsheetCellWire {
    /// One-based row and column.
    address: String,
    /// Parameter that stores the cell expression and value.
    parameter: ParameterId,
}

impl TryFrom<SpreadsheetCellWire> for SpreadsheetCell {
    type Error = String;

    fn try_from(wire: SpreadsheetCellWire) -> Result<Self, Self::Error> {
        let address = CellAddress::parse(&wire.address)
            .ok_or_else(|| format!("invalid cell address {}", wire.address))?;
        Ok(Self {
            address,
            parameter: wire.parameter,
        })
    }
}

/// One-based spreadsheet coordinate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
pub struct CellAddress {
    row: u32,
    col: u32,
}

impl CellAddress {
    /// Build a one-based address.
    #[must_use]
    pub fn new(row: u32, col: u32) -> Option<Self> {
        (row > 0 && col > 0).then_some(Self { row, col })
    }

    /// Parse an A1 address such as `B12`.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        let split = value.find(|character: char| character.is_ascii_digit())?;
        let col = column_index(&value[..split])?;
        let row = value[split..].parse::<u32>().ok()?;
        Self::new(row, col)
    }

    /// One-based row number.
    #[must_use]
    pub const fn row(self) -> u32 {
        self.row
    }

    /// One-based column number.
    #[must_use]
    pub const fn col(self) -> u32 {
        self.col
    }

    /// A1 spelling of this address.
    #[must_use]
    pub fn a1(self) -> String {
        self.to_string()
    }
}

/// Refuses repeated cells and dimension indices, a merged range whose start
/// has no cell, and overlapping merged ranges.
pub(crate) fn check_layout(
    cells: &[SpreadsheetCell],
    column_widths: &[SpreadsheetDimension],
    row_heights: &[SpreadsheetDimension],
    merged_ranges: &[SpreadsheetRange],
) -> Result<(), String> {
    let mut parameters = HashSet::new();
    let mut addresses = HashSet::new();
    for cell in cells {
        if !parameters.insert(&cell.parameter) {
            return Err("spreadsheet repeats a cell identity".into());
        }
        if !addresses.insert(cell.address) {
            return Err("spreadsheet cell address is repeated".into());
        }
    }
    for (name, dimensions) in [
        ("column_widths", column_widths),
        ("row_heights", row_heights),
    ] {
        let mut indices = HashSet::new();
        for dimension in dimensions {
            if !indices.insert(dimension.index) {
                return Err(format!("{name} repeats an index"));
            }
        }
    }
    let mut sorted: Vec<_> = merged_ranges.iter().collect();
    for range in &sorted {
        if !addresses.contains(&range.start()) {
            return Err("merged range start has no cell".into());
        }
    }
    sorted.sort_unstable_by_key(|range| range.start().row());
    for (index, range) in sorted.iter().enumerate() {
        if sorted[index + 1..]
            .iter()
            .take_while(|other| other.start().row() <= range.end().row())
            .any(|other| ranges_overlap(other, range))
        {
            return Err("merged ranges overlap".into());
        }
    }
    Ok(())
}

fn ranges_overlap(left: &SpreadsheetRange, right: &SpreadsheetRange) -> bool {
    left.start().row() <= right.end().row()
        && right.start().row() <= left.end().row()
        && left.start().col() <= right.end().col()
        && right.start().col() <= left.end().col()
}

/// Reads column widths, each named by its column letters.
pub(crate) fn column_widths(
    wires: Vec<SpreadsheetDimensionWire>,
) -> Result<Vec<SpreadsheetDimension>, String> {
    wires
        .into_iter()
        .map(|wire| {
            let index = column_index(&wire.name)
                .and_then(NonZeroU32::new)
                .ok_or_else(|| format!("column_widths name is invalid: {}", wire.name))?;
            Ok(SpreadsheetDimension {
                index,
                pixels: wire.pixels,
            })
        })
        .collect()
}

/// Reads row heights, each named by its row number.
pub(crate) fn row_heights(
    wires: Vec<SpreadsheetDimensionWire>,
) -> Result<Vec<SpreadsheetDimension>, String> {
    wires
        .into_iter()
        .map(|wire| {
            let index = wire
                .name
                .parse::<NonZeroU32>()
                .map_err(|_| format!("row_heights name is invalid: {}", wire.name))?;
            Ok(SpreadsheetDimension {
                index,
                pixels: wire.pixels,
            })
        })
        .collect()
}

/// One explicitly sized spreadsheet row or column.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
pub struct SpreadsheetDimension {
    /// One-based row or column index.
    pub index: NonZeroU32,
    /// Display size in source UI pixels.
    pub pixels: u32,
}

/// The wire form of a row height or column width: the row number or column
/// letters, and the size.
#[derive(Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "SpreadsheetDimension"))]
#[serde(deny_unknown_fields)]
pub(crate) struct SpreadsheetDimensionWire {
    /// Row number of a height, or column letters of a width.
    name: String,
    /// Display size in source UI pixels.
    pixels: u32,
}

/// Inclusive rectangular spreadsheet range.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(try_from = "SpreadsheetRangeWire", into = "SpreadsheetRangeWire")]
pub struct SpreadsheetRange {
    start: CellAddress,
    end: CellAddress,
}

#[derive(Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
struct SpreadsheetRangeWire {
    /// Top-left cell.
    start: String,
    /// Bottom-right cell.
    end: String,
}

impl SpreadsheetRange {
    /// Build a range whose start is strictly upper-left of end.
    pub fn new(start: CellAddress, end: CellAddress) -> Option<Self> {
        (start.row <= end.row && start.col <= end.col && start != end)
            .then_some(Self { start, end })
    }

    /// Top-left cell.
    #[must_use]
    pub const fn start(&self) -> CellAddress {
        self.start
    }

    /// Bottom-right cell.
    #[must_use]
    pub const fn end(&self) -> CellAddress {
        self.end
    }

    /// Whether `address` lies inside this inclusive range.
    #[must_use]
    pub fn contains(&self, address: CellAddress) -> bool {
        (self.start.row..=self.end.row).contains(&address.row)
            && (self.start.col..=self.end.col).contains(&address.col)
    }
}

impl TryFrom<SpreadsheetRangeWire> for SpreadsheetRange {
    type Error = String;

    fn try_from(wire: SpreadsheetRangeWire) -> Result<Self, Self::Error> {
        let start = CellAddress::parse(&wire.start)
            .ok_or_else(|| format!("invalid merged range start {}", wire.start))?;
        let end = CellAddress::parse(&wire.end)
            .ok_or_else(|| format!("invalid merged range end {}", wire.end))?;
        Self::new(start, end).ok_or_else(|| {
            format!(
                "merged range {}..{} is empty or reversed",
                wire.start, wire.end
            )
        })
    }
}

fn column_index(value: &str) -> Option<u32> {
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_uppercase()) {
        return None;
    }
    value.bytes().try_fold(0_u32, |index, byte| {
        index
            .checked_mul(26)?
            .checked_add(u32::from(byte - b'A' + 1))
    })
}

pub(crate) mod serialization;

#[cfg(test)]
mod tests {
    use cadmpeg_core::serde_erase::json;

    #[test]
    fn spreadsheet_wire_rejects_invalid_dimensions_without_dropping_them() {
        for (field, names) in [
            ("column_widths", vec!["", "0", "a", "A1", "ZZZZZZZZZZ"]),
            ("row_heights", vec!["", "0", "-1", "A", "4294967296"]),
        ] {
            for name in names {
                let mut value = cadmpeg_core::json!({"id": "synthetic:test:spreadsheet#sheet", "cells": [], "column_widths": [], "row_heights": [], "merged_ranges": []});
                value[field] = cadmpeg_core::json!([{"name": name, "pixels": 10}]);
                let error = json::from_value::<Spreadsheet>(value).expect_err("invalid dimension");
                assert!(error.to_string().contains(field));
            }
        }
        let value = cadmpeg_core::json!({"id": "synthetic:test:spreadsheet#sheet", "cells": [], "column_widths": [{"name": "AA", "pixels": 0}], "row_heights": [{"name": "4294967295", "pixels": 0}], "merged_ranges": []});
        let sheet: Spreadsheet = json::from_value(value.clone()).expect("valid dimensions");
        assert_eq!(sheet.column_widths()[0].index.get(), 27);
        assert_eq!(sheet.row_heights()[0].index.get(), u32::MAX);
        assert_eq!(json::to_value(sheet).expect("serialize dimensions"), value);
    }

    use super::{CellAddress, SpreadsheetCell, SpreadsheetId};
    use crate::design::ids::ParameterId;
    use crate::design::spreadsheet::Spreadsheet;

    #[test]
    fn spreadsheet_round_trip_preserves_b2_address() {
        let sheet = Spreadsheet::new(
            SpreadsheetId::mint("synthetic:test:spreadsheet#sheet").unwrap(),
            vec![SpreadsheetCell {
                address: CellAddress::new(2, 2).unwrap(),
                parameter: ParameterId::mint("synthetic:test:parameter#parameter").unwrap(),
            }],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            None,
        )
        .unwrap();
        let json = json::to_string(&sheet).unwrap();
        let decoded: Spreadsheet = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, sheet);
    }

    fn base_sheet() -> serde_json::Value {
        cadmpeg_core::json!({
            "id": "synthetic:test:spreadsheet#sheet",
            "cells": [
                {"address": "A1", "parameter": "synthetic:test:parameter#one"},
                {"address": "B1", "parameter": "synthetic:test:parameter#two"}
            ], "column_widths": [], "row_heights": [], "merged_ranges": []
        })
    }

    fn rejects(value: serde_json::Value, message: &str) {
        let error = json::from_value::<Spreadsheet>(value).expect_err(message);
        assert!(error.to_string().contains(message), "{error}");
    }

    #[test]
    fn spreadsheet_wire_rejects_duplicate_cell_identity() {
        let mut value = base_sheet();
        value["cells"][1]["parameter"] = value["cells"][0]["parameter"].clone();
        rejects(value, "spreadsheet repeats a cell identity");
    }

    #[test]
    fn spreadsheet_wire_rejects_duplicate_cell_address() {
        let mut value = base_sheet();
        value["cells"][1]["address"] = value["cells"][0]["address"].clone();
        rejects(value, "spreadsheet cell address is repeated");
    }

    #[test]
    fn spreadsheet_wire_rejects_duplicate_column_index() {
        let mut value = base_sheet();
        value["column_widths"] = cadmpeg_core::json!([
            {"name": "A", "pixels": 10}, {"name": "A", "pixels": 20}
        ]);
        rejects(value, "column_widths repeats an index");
    }

    #[test]
    fn spreadsheet_wire_rejects_duplicate_row_index() {
        let mut value = base_sheet();
        value["row_heights"] = cadmpeg_core::json!([
            {"name": "1", "pixels": 10}, {"name": "1", "pixels": 20}
        ]);
        rejects(value, "row_heights repeats an index");
    }

    #[test]
    fn spreadsheet_wire_rejects_missing_merge_start_cell() {
        let mut value = base_sheet();
        value["merged_ranges"] = cadmpeg_core::json!([
            {"start": "C1", "end": "D1"}
        ]);
        rejects(value, "merged range start has no cell");
    }

    #[test]
    fn spreadsheet_wire_rejects_overlapping_merges() {
        let mut value = base_sheet();
        value["merged_ranges"] = cadmpeg_core::json!([
            {"start": "A1", "end": "B2"},
            {"start": "B1", "end": "C2"}
        ]);
        rejects(value, "merged ranges overlap");
    }
}

one_zero_record!(Spreadsheet; {id, cells, column_widths, row_heights, merged_ranges, native_ref});
one_zero_record!(SpreadsheetCell; {address, parameter});
one_zero_record!(CellAddress; {row, col});
one_zero_record!(SpreadsheetDimension; {index, pixels});
one_zero_record!(SpreadsheetRange; {start, end});
