// SPDX-License-Identifier: Apache-2.0
//! Indexed visualization-point tables and the trim chains they declare.

use cadmpeg_core::decode::{index_from_u32, View, WorkBudget};

use crate::families::standard::point_run::parse_count;
use crate::families::standard::trim_packet::{trim_sequence, TRIM_KINDS};
use crate::layout::indexed_visualization_point_row as point_row;
use crate::layout::surfacic_face_mesh_marker as mesh_marker;

/// `ff ff 02 00 01`. The following counts use `count()`.
pub(crate) const TOKEN: [u8; 5] = [0xff, 0xff, 0x02, 0x00, 0x01];
/// A token whose entry count is stored as a `u32`.
const WIDE_MARKER: [u8; 6] = [0xff, 0xff, 0x02, 0x00, 0x01, 0xff];
const ATTRIBUTE_PREFIX: [u8; 3] = [0x01, 0x00, 0x01];
const CHAIN_MARKER: [u8; 2] = [0x02, 0x0a];

/// Table rows and packet items that one table set may read per input byte.
// resource-cap: MAX_TABLE_ITEMS_PER_INPUT_BYTE = 4
const MAX_TABLE_ITEMS_PER_INPUT_BYTE: usize = 16;

/// The trim packets that one `00 <form> 02 0a` marker declares.
pub(crate) struct TrimChain {
    /// Triangles of each packet. An empty packet keeps its place.
    pub(crate) packets: Vec<Vec<[u32; 3]>>,
    /// The chordal deflection before the marker, when those bytes hold one.
    pub(crate) sag: Option<f32>,
    /// First byte after the last packet.
    pub(crate) end: usize,
}

/// One closed table.
pub(crate) struct VisualizationTable {
    pub(crate) rows: Vec<[f32; 3]>,
    /// The offset of the token.
    pub(crate) at: usize,
    /// First byte after the table.
    end: usize,
    /// Whether every count of the table has the `u32` form of the fixed header.
    fixed_header: bool,
    /// Whether a chain marker with a packet follows before the next table.
    pub(crate) declares_chain: bool,
    /// The declared chains that close, in source order.
    pub(crate) chains: Vec<TrimChain>,
}

impl VisualizationTable {
    #[cfg(test)]
    pub(crate) fn of_row_bits(rows: &[[u32; 3]]) -> Self {
        Self {
            rows: rows.iter().map(|row| row.map(f32::from_bits)).collect(),
            at: 0,
            end: 0,
            fixed_header: false,
            declares_chain: false,
            chains: Vec::new(),
        }
    }

    /// The binary32 bits of the row that `handle` selects.
    pub(crate) fn row_bits(&self, handle: u32) -> Option<[u32; 3]> {
        let row = self.rows.get(usize::try_from(handle).ok()?)?;
        Some(row.map(f32::to_bits))
    }

    pub(crate) fn same_rows(&self, other: &Self) -> bool {
        let bits = |table: &Self| {
            table
                .rows
                .iter()
                .map(|row| row.map(f32::to_bits))
                .collect::<Vec<_>>()
        };
        self.rows.len() == other.rows.len() && bits(self) == bits(other)
    }
}

/// The position that `handle` selects in a coordinate table.
pub(crate) fn coordinate(rows: &[[f32; 3]], handle: u32) -> Option<[f64; 3]> {
    rows.get(index_from_u32(handle))
        .map(|row| row.map(f64::from))
}

/// The coordinate tables that the handles of a face run can select.
pub(crate) enum CoordinateTables<'a> {
    Absent,
    One(&'a VisualizationTable),
    /// Complete tables that store different points.
    Several(&'a [VisualizationTable]),
}

/// The closed tables of one part, in source order and without overlap.
#[derive(Default)]
pub(crate) struct VisualizationTables {
    tables: Vec<VisualizationTable>,
    /// Index of the table behind the only fixed-header marker.
    fixed: Option<usize>,
    from_main: bool,
    exhausted: bool,
}

impl VisualizationTables {
    /// The tables of the main data stream, or of the file image when that
    /// stream holds none.
    pub(crate) fn select(file: &[u8], main: Option<&[u8]>) -> Self {
        if let Some(main) = main {
            let tables = Self::read(main);
            if tables.exhausted || !tables.tables.is_empty() {
                return Self {
                    from_main: true,
                    ..tables
                };
            }
        }
        Self::read(file)
    }

    /// The tables of `source`.
    pub(crate) fn read(source: &[u8]) -> Self {
        let budget = WorkBudget::new(
            source
                .len()
                .checked_mul(MAX_TABLE_ITEMS_PER_INPUT_BYTE)
                .unwrap_or(source.len()),
        );
        let mut tables = Vec::<VisualizationTable>::new();
        for at in memchr::memmem::find_iter(source, &TOKEN) {
            if tables.last().is_some_and(|previous| at < previous.end) {
                continue;
            }
            tables.extend(closed_table(source, at, &budget));
            if budget.exhausted() {
                return Self {
                    exhausted: true,
                    ..Self::default()
                };
            }
        }
        let limits: Vec<usize> = tables
            .iter()
            .skip(1)
            .map(|next| next.at)
            .chain([source.len()])
            .collect();
        for (table, limit) in tables.iter_mut().zip(limits) {
            read_chains(source, table, limit, &budget);
        }
        let mut markers = memchr::memmem::find_iter(source, &WIDE_MARKER);
        let fixed = match (markers.next(), markers.next()) {
            (Some(at), None) => tables
                .iter()
                .position(|table| table.at == at && table.fixed_header),
            _ => None,
        };
        Self {
            tables,
            fixed,
            from_main: false,
            exhausted: budget.exhausted(),
        }
    }

    pub(crate) fn tables(&self) -> &[VisualizationTable] {
        &self.tables
    }

    /// The table behind the only fixed-header marker.
    pub(crate) fn fixed(&self) -> Option<&VisualizationTable> {
        self.tables.get(self.fixed?)
    }

    /// Whether the main data stream supplied the tables.
    pub(crate) fn is_from_main(&self) -> bool {
        self.from_main
    }

    /// Whether the work limit ended the search.
    pub(crate) fn exhausted(&self) -> bool {
        self.exhausted
    }

    pub(crate) fn coordinates(&self) -> CoordinateTables<'_> {
        if let Some(table) = self.fixed() {
            return CoordinateTables::One(table);
        }
        match self.tables.as_slice() {
            [] => CoordinateTables::Absent,
            [first, rest @ ..] if rest.iter().all(|table| table.same_rows(first)) => {
                CoordinateTables::One(first)
            }
            tables => CoordinateTables::Several(tables),
        }
    }
}

/// Reads every chain that a marker declares between `table` and `limit`.
fn read_chains(source: &[u8], table: &mut VisualizationTable, limit: usize, budget: &WorkBudget) {
    let Some(window) = source.get(..limit) else {
        return;
    };
    let Some(after) = window.get(table.end..) else {
        return;
    };
    for found in memchr::memmem::find_iter(after, &CHAIN_MARKER) {
        let Some((marker, packet, count)) = chain_header(window, table.end, found) else {
            continue;
        };
        table.declares_chain = true;
        if count == 0 {
            continue;
        }
        let Some((records, end)) = trim_sequence(window, packet, count, table.rows.len(), budget)
        else {
            if budget.exhausted() {
                return;
            }
            continue;
        };
        let packets = records
            .iter()
            .map(|record| distinct_corners(record.packet.triangles()))
            .collect();
        table.chains.push(TrimChain {
            packets,
            sag: sag_before(window, table.end, marker),
            end,
        });
    }
}

/// The marker offset, the first packet offset, and the packet count of the
/// `02 0a` that is `found` bytes after `start`.
fn chain_header(window: &[u8], start: usize, found: usize) -> Option<(usize, usize, usize)> {
    let marker = start.checked_add(found.checked_sub(mesh_marker::MARKER)?)?;
    if window.get(marker) != Some(&0x00) {
        return None;
    }
    let mut packet = marker.checked_add(mesh_marker::LEN)?;
    let count = parse_count(window, &mut packet)?;
    let kind = window.get(packet.checked_add(1)?)?;
    (window.get(packet) == Some(&0x01) && TRIM_KINDS.contains(kind))
        .then_some((marker, packet, count))
}

/// The nonnegative binary32 value directly before `marker`, when its bytes
/// follow the table that ends at `table_end`.
fn sag_before(window: &[u8], table_end: usize, marker: usize) -> Option<f32> {
    let at = marker.checked_sub(4).filter(|at| *at >= table_end)?;
    View::f32_le_at(window, at).filter(|sag| sag.is_finite() && *sag >= 0.0)
}

fn distinct_corners(triangles: &[[u32; 3]]) -> Vec<[u32; 3]> {
    triangles
        .iter()
        .copied()
        .filter(|[a, b, c]| a != b && b != c && a != c)
        .collect()
}

/// The table at `token`, or `None` when its walk does not close.
///
/// After the two counts, either `00 00 00 mode` or the attribute prefix
/// `01 00 01 k` (`k` is 1 or 2), `entry_count * k` finite binary32 words, and
/// the mode byte. Those words are not coordinates. A token whose walk does not
/// close is ordinary data.
fn closed_table(source: &[u8], token: usize, budget: &WorkBudget) -> Option<VisualizationTable> {
    if !budget.charge() {
        return None;
    }
    let mut position = token.checked_add(TOKEN.len())?;
    let wide_count = source.get(position) == Some(&0xff);
    let count = parse_count(source, &mut position)?;
    let wide_secondary = source.get(position) == Some(&0xff);
    let secondary = parse_count(source, &mut position)?;
    let unread = source.len().checked_sub(position)?;
    let control_bytes = count.checked_add(3)? / 4;
    if count == 0 || secondary > count || control_bytes > unread {
        return None;
    }
    let attributes = has_prefix(source, position, &ATTRIBUTE_PREFIX);
    let mode = if attributes {
        let width = *source.get(position.checked_add(3)?)?;
        if width != 1 && width != 2 {
            return None;
        }
        let words = count.checked_mul(usize::from(width))?;
        let values = position.checked_add(4)?;
        let mode_at = values.checked_add(words.checked_mul(4)?)?;
        let mode = *source.get(mode_at)?;
        let mut at = values;
        for _ in 0..words {
            if !budget.charge() || !View::f32_le_at(source, at)?.is_finite() {
                return None;
            }
            at = at.checked_add(4)?;
        }
        position = mode_at.checked_add(1)?;
        mode
    } else if has_prefix(source, position, &[0, 0, 0]) {
        let mode = *source.get(position.checked_add(3)?)?;
        position = position.checked_add(4)?;
        mode
    } else {
        return None;
    };
    let (rows, fixed_lane) = match mode {
        0 => {
            let scalar_count = position.checked_add(control_bytes)?;
            let wide_scalars = source.get(scalar_count) == Some(&0xff);
            let rows = compressed_rows(source, &mut position, count, budget)?;
            (rows, wide_scalars)
        }
        // A fixed mode-1 header counts one row per entry, or one more.
        1 => (
            raw_rows(source, &mut position, count, budget)?,
            count.checked_sub(secondary)? <= 1,
        ),
        _ => return None,
    };
    Some(VisualizationTable {
        rows,
        at: token,
        end: position,
        fixed_header: wide_count && wide_secondary && !attributes && fixed_lane,
        declares_chain: false,
        chains: Vec::new(),
    })
}

fn has_prefix(bytes: &[u8], position: usize, prefix: &[u8]) -> bool {
    position
        .checked_add(prefix.len())
        .and_then(|end| bytes.get(position..end))
        == Some(prefix)
}

fn raw_rows(
    source: &[u8],
    position: &mut usize,
    count: usize,
    budget: &WorkBudget,
) -> Option<Vec<[f32; 3]>> {
    let mut rows = Vec::new();
    for _ in 0..count {
        let row = [
            View::f32_le_at(source, *position)?,
            View::f32_le_at(source, position.checked_add(point_row::Y)?)?,
            View::f32_le_at(source, position.checked_add(point_row::Z)?)?,
        ];
        if !budget.charge() || !row.iter().all(|value| value.is_finite()) {
            return None;
        }
        rows.push(row);
        *position = position.checked_add(point_row::LEN)?;
    }
    Some(rows)
}

fn compressed_rows(
    source: &[u8],
    position: &mut usize,
    count: usize,
    budget: &WorkBudget,
) -> Option<Vec<[f32; 3]>> {
    let controls = *position;
    *position = position.checked_add(count.checked_add(3)? / 4)?;
    let scalar_count = parse_count(source, position)?;
    let scalars = *position;
    let mut rows = Vec::new();
    let mut previous = [0.0f32; 3];
    let mut used = 0usize;
    for index in 0..count {
        if !budget.charge() {
            return None;
        }
        let packed = *source.get(controls.checked_add(index / 4)?)?;
        let code = (packed >> (2 * (index % 4))) & 3;
        let mut read_scalar = || -> Option<f32> {
            if used >= scalar_count {
                return None;
            }
            let at = scalars.checked_add(used.checked_mul(4)?)?;
            used = used.checked_add(1)?;
            View::f32_le_at(source, at).filter(|value| value.is_finite())
        };
        let row = match code {
            0 => [read_scalar()?, read_scalar()?, read_scalar()?],
            1 => previous,
            2 => [previous[0], previous[1], read_scalar()?],
            3 => [previous[0], read_scalar()?, read_scalar()?],
            _ => return None,
        };
        previous = row;
        rows.push(row);
    }
    if used != scalar_count {
        return None;
    }
    *position = scalars.checked_add(scalar_count.checked_mul(4)?)?;
    Some(rows)
}

#[cfg(test)]
mod tests {
    use super::{CoordinateTables, VisualizationTables};

    #[test]
    fn the_byte_after_the_attribute_words_is_the_coordinate_mode() {
        let mut bytes = vec![0xff, 0xff, 0x02, 0x00, 0x01, 2, 2, 0x01, 0x00, 0x01, 0x02];
        for value in [0.5f32, 0.25, 0.75, 1.0] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        let mode = bytes.len();
        bytes.push(0x01);
        let rows = [[1.0f32, 2.0, 3.0], [4.0, 5.0, 6.0]];
        for value in rows.iter().flatten() {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        let tables = VisualizationTables::read(&bytes);
        let [table] = tables.tables() else {
            panic!("raw coordinate rows");
        };
        assert_eq!(table.rows, rows);
        assert_eq!(table.end, bytes.len());

        bytes[mode] = 0x02;
        assert!(VisualizationTables::read(&bytes).tables().is_empty());
    }

    /// A 65,535-row table and `packets` packets of two-byte handles.
    fn chained(packets: usize, tail: [u8; 9]) -> Vec<u8> {
        let entries = 65_535u32;
        let mut bytes = vec![0xff, 0xff, 0x02, 0x00, 0x01, 0xff];
        bytes.extend_from_slice(&entries.to_le_bytes());
        bytes.extend_from_slice(&[0, 0, 0, 0, 0]);
        bytes.resize(bytes.len() + 16_384, 0b0101_0101);
        bytes.push(0);
        bytes.extend_from_slice(&0.2f32.to_le_bytes());
        bytes.extend_from_slice(&[0x00, 0x03, 0x02, 0x0a, 0xff]);
        bytes.extend_from_slice(&u32::try_from(packets).expect("small count").to_le_bytes());
        for _ in 0..packets {
            bytes.extend_from_slice(&[0x01, 0x41, 0x03, 0xff, 9, 0, 0, 0]);
            bytes.extend_from_slice(&[0, 1, 0, 2, 0, 3, 0, 4, 0]);
            bytes.extend_from_slice(&tail);
        }
        bytes
    }

    #[test]
    fn nested_chain_headers_stop_at_the_work_limit() {
        let plain = VisualizationTables::read(&chained(4_000, [5, 0, 6, 0, 7, 0, 8, 0, 9]));
        assert!(!plain.exhausted());
        assert_eq!(plain.tables()[0].chains.len(), 1);
        assert_eq!(plain.tables()[0].chains[0].packets.len(), 4_000);

        // Each handle lane ends with a header that declares 200,000 packets.
        let nested = VisualizationTables::read(&chained(
            4_000,
            [0, 3, 0x02, 0x0a, 0xff, 0x40, 0x0d, 0x03, 0x00],
        ));
        assert!(nested.exhausted());
        assert!(nested.tables()[0].declares_chain);
    }

    #[test]
    fn the_main_stream_supplies_the_tables_when_it_holds_one() {
        let table = |x: f32| {
            let mut bytes = vec![0xff, 0xff, 0x02, 0x00, 0x01, 1, 1, 0, 0, 0, 1];
            for value in [x, 0.0, 0.0] {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
            bytes
        };
        let file = [table(1.0), table(2.0)].concat();
        let main = VisualizationTables::select(&file, Some(&table(2.0)));
        assert!(main.is_from_main());
        assert_eq!(main.tables().len(), 1);
        assert_eq!(main.tables()[0].rows, [[2.0f32, 0.0, 0.0]]);
        let outer = VisualizationTables::select(&file, Some(&[0; 16]));
        assert!(!outer.is_from_main());
        assert_eq!(outer.tables().len(), 2);
        assert!(matches!(outer.coordinates(), CoordinateTables::Several(_)));
    }
}
