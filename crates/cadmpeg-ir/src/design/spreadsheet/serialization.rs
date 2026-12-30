// SPDX-License-Identifier: Apache-2.0
//! Write cell addresses and the names of rows and columns as text.

use super::{CellAddress, SpreadsheetDimension};
use serde::{Serialize, Serializer};

struct ColumnLabel(u32);

impl std::fmt::Display for ColumnLabel {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut column = self.0;
        let mut digits = [b'A'; 7];
        let mut start = digits.len();
        while column > 0 {
            column -= 1;
            start = start.checked_sub(1).ok_or(std::fmt::Error)?;
            digits[start] =
                b"ABCDEFGHIJKLMNOPQRSTUVWXYZ"[cadmpeg_core::decode::index_from_u32(column % 26)];
            column /= 26;
        }
        formatter.write_str(std::str::from_utf8(&digits[start..]).map_err(|_| std::fmt::Error)?)
    }
}

impl std::fmt::Display for CellAddress {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}{}", ColumnLabel(self.col), self.row)
    }
}

impl Serialize for CellAddress {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

pub(super) fn columns<S: Serializer>(
    dimensions: &[SpreadsheetDimension],
    serializer: S,
) -> Result<S::Ok, S::Error> {
    named(dimensions, true, serializer)
}

pub(super) fn rows<S: Serializer>(
    dimensions: &[SpreadsheetDimension],
    serializer: S,
) -> Result<S::Ok, S::Error> {
    named(dimensions, false, serializer)
}

struct DimensionName {
    index: u32,
    column: bool,
}

impl std::fmt::Display for DimensionName {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.column {
            std::fmt::Display::fmt(&ColumnLabel(self.index), formatter)
        } else {
            std::fmt::Display::fmt(&self.index, formatter)
        }
    }
}

impl Serialize for DimensionName {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

fn named<S: Serializer>(
    dimensions: &[SpreadsheetDimension],
    column: bool,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    #[derive(Serialize)]
    struct Wire {
        name: DimensionName,
        pixels: u32,
    }
    serializer.collect_seq(dimensions.iter().map(|dimension| Wire {
        name: DimensionName {
            index: dimension.index.get(),
            column,
        },
        pixels: dimension.pixels,
    }))
}
