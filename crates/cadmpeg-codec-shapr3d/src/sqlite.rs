// SPDX-License-Identifier: Apache-2.0
//! Pure-Rust bounded `SQLite` 3 header, catalog, and `Settings` reader.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{index_from_u32, View, WorkBudget};
use cadmpeg_core::CodecError;

/// `SQLite` 3 database header magic.
pub(crate) const SQLITE_MAGIC: &[u8; 16] = b"SQLite format 3\0";
/// `SQLite` 3 database header byte length.
pub(crate) const SQLITE_HEADER_LEN: usize = 100;

/// Minimum valid `SQLite` 3 page size.
const MIN_PAGE_SIZE: usize = 512;
/// Maximum valid `SQLite` 3 page size (encoded on disk as `1`).
// resource-cap: MAX_PAGE_SIZE_VALUE = 1
const MAX_PAGE_SIZE_VALUE: usize = 65_536;
/// Minimum usable page size defined by the `SQLite` 3 file format.
const MIN_USABLE_PAGE_SIZE: usize = 480;

/// Table B-tree interior page flag.
const PAGE_TABLE_INTERIOR: u8 = 0x05;
/// Table B-tree leaf page flag.
const PAGE_TABLE_LEAF: u8 = 0x0d;

/// Maximum assembled record payload read from catalog or `Settings` cells.
// resource-cap: MAX_RECORD_BYTES = 2
const MAX_RECORD_BYTES: usize = 1 << 20;
/// Maximum columns decoded from a single catalog or `Settings` row.
// resource-cap: MAX_RECORD_COLUMNS = 2
const MAX_RECORD_COLUMNS: usize = 64;
/// Maximum B-tree traversal depth permitted for a `SQLite` table scan.
// resource-cap: MAX_BTREE_DEPTH = 1
const MAX_BTREE_DEPTH: usize = 32;
/// Local work cap for scanning `sqlite_master` and `Settings`.
// resource-cap: MAX_SCAN_WORK = 4
const MAX_SCAN_WORK: usize = 1 << 18;
/// Maximum overflow pages followed for a single record cell.
// resource-cap: MAX_OVERFLOW_PAGES = 2
const MAX_OVERFLOW_PAGES: usize = 256;

/// Validated `SQLite` 3 database file header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SqliteHeader {
    pub(crate) page_size: usize,
    pub(crate) usable_size: usize,
    pub(crate) declared_page_count: u32,
    pub(crate) text_encoding: u32,
    pub(crate) user_version: u32,
    pub(crate) application_id: u32,
}

/// Body-storage schema generation observed in a `Shapr3D` workspace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BodyStorageKind {
    /// Chunked/phased Parasolid partitions (`BodyRevisionBlocks` / `BodyRevisionDeltas`).
    RevisionBlocks,
    /// Single-blob Parasolid partitions (`BodyRevisionPartitions`).
    RevisionPartitions,
    /// Legacy bare Parasolid streams per shape (`Shapes`).
    Shapes,
    /// None of the known body tables are present.
    None,
}

impl BodyStorageKind {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::RevisionBlocks => "body-revision-blocks",
            Self::RevisionPartitions => "body-revision-partitions",
            Self::Shapes => "shapes",
            Self::None => "none",
        }
    }
}

/// Extracted metadata from a `Shapr3D` `workspace` `SQLite` database.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WorkspaceSummary {
    pub(crate) header: SqliteHeader,
    pub(crate) tables: BTreeMap<String, u32>,
    pub(crate) settings: BTreeMap<String, String>,
    pub(crate) body_storage: BodyStorageKind,
    pub(crate) has_history_tables: bool,
    pub(crate) has_sketch_tables: bool,
    pub(crate) scan_capped: bool,
}

/// `SQLite` record scalar value needed for `sqlite_master` and `Settings`.
#[derive(Debug, Clone, PartialEq)]
enum SqliteValue<'a> {
    Null,
    Int(i64),
    Float(f64),
    Text(String),
    Blob(&'a [u8]),
}

impl SqliteValue<'_> {
    fn as_text(&self) -> Option<String> {
        match self {
            Self::Text(text) => Some(text.clone()),
            Self::Blob(bytes) => std::str::from_utf8(bytes).ok().map(str::to_owned),
            Self::Int(value) => Some(value.to_string()),
            Self::Float(value) => Some(value.to_string()),
            Self::Null => None,
        }
    }

    fn as_u32(&self) -> Option<u32> {
        match self {
            Self::Int(value) => u32::try_from(*value).ok(),
            _ => None,
        }
    }
}

/// Returns whether `bytes` opens with a valid `SQLite` 3 database header prefix.
pub(crate) fn is_header_prefix(bytes: &[u8]) -> bool {
    parse_header(View::over_retained(bytes)).is_ok()
}

/// Parses and validates the 100-byte `SQLite` 3 database header.
pub(crate) fn parse_header(mut view: View<'_>) -> Result<SqliteHeader, CodecError> {
    let magic = view.req_take(SQLITE_MAGIC.len()).map_err(|_| {
        CodecError::WrongFormat("workspace does not open with a SQLite 3 header".into())
    })?;
    if magic != SQLITE_MAGIC {
        return Err(CodecError::WrongFormat(
            "workspace SQLite 3 magic is absent".into(),
        ));
    }
    let raw_page_size = view
        .u16_be()
        .ok_or_else(|| CodecError::malformed("truncated SQLite page size"))?;
    let page_size = if raw_page_size == 1 {
        MAX_PAGE_SIZE_VALUE
    } else {
        usize::from(raw_page_size)
    };
    if !(MIN_PAGE_SIZE..=MAX_PAGE_SIZE_VALUE).contains(&page_size) || !page_size.is_power_of_two() {
        return Err(CodecError::malformed("invalid SQLite page size"));
    }
    // Skip file format write/read version bytes (offsets 18..20).
    view.skip(2)
        .ok_or_else(|| CodecError::malformed("truncated SQLite format version bytes"))?;
    let reserved_space = view
        .req_u8()
        .map_err(|_| CodecError::malformed("truncated SQLite reserved space byte"))?;
    let usable_size = page_size
        .checked_sub(usize::from(reserved_space))
        .filter(|usable| *usable >= MIN_USABLE_PAGE_SIZE)
        .ok_or_else(|| CodecError::malformed("invalid SQLite usable page size"))?;

    // Validate the full 100-byte header is present.
    if view.remaining() < SQLITE_HEADER_LEN - 21 {
        return Err(CodecError::malformed("truncated SQLite 3 header"));
    }
    view.skip(7)
        .ok_or_else(|| CodecError::malformed("truncated SQLite header fields"))?;
    let declared_page_count = view
        .req_u32_be()
        .map_err(|_| CodecError::malformed("truncated SQLite page count"))?;
    // Advance from offset 32 to offset 56 (24 bytes).
    view.skip(24)
        .ok_or_else(|| CodecError::malformed("truncated SQLite header metadata"))?;
    let text_encoding = view
        .req_u32_be()
        .map_err(|_| CodecError::malformed("truncated SQLite text encoding"))?;
    let user_version = view
        .req_u32_be()
        .map_err(|_| CodecError::malformed("truncated SQLite user version"))?;
    // Advance from offset 64 to offset 68 (4 bytes).
    view.skip(4)
        .ok_or_else(|| CodecError::malformed("truncated SQLite incremental vacuum field"))?;
    let application_id = view
        .req_u32_be()
        .map_err(|_| CodecError::malformed("truncated SQLite application id"))?;

    Ok(SqliteHeader {
        page_size,
        usable_size,
        declared_page_count,
        text_encoding,
        user_version,
        application_id,
    })
}

/// Scans `sqlite_master` and `Settings` from an expanded `SQLite` 3 database view.
pub(crate) fn read_workspace(db: View<'_>) -> Result<WorkspaceSummary, CodecError> {
    let header = parse_header(db)?;
    let total_pages = u32::try_from(db.window().len() / header.page_size)
        .map_err(|_| CodecError::malformed("SQLite page count overflows u32"))?;
    if total_pages == 0 {
        return Err(CodecError::malformed(
            "SQLite database contains no complete pages",
        ));
    }
    let budget = WorkBudget::new(MAX_SCAN_WORK);
    let mut tables = BTreeMap::new();
    let mut scan_capped = false;

    let master_outcome = scan_table(db, &header, total_pages, 1, &budget, |payload| {
        let Some(values) = decode_record(payload) else {
            return;
        };
        let Some(kind) = values.first().and_then(SqliteValue::as_text) else {
            return;
        };
        if kind != "table" {
            return;
        }
        let Some(name) = values.get(1).and_then(SqliteValue::as_text) else {
            return;
        };
        let Some(root_page) = values.get(3).and_then(SqliteValue::as_u32) else {
            return;
        };
        tables.insert(name, root_page);
    });
    scan_capped |= master_outcome == ScanOutcome::Capped;

    let mut settings = BTreeMap::new();
    if let Some(&settings_root) = tables.get("Settings") {
        if settings_root >= 1 && settings_root <= total_pages {
            let outcome = scan_table(
                db,
                &header,
                total_pages,
                settings_root,
                &budget,
                |payload| {
                    let Some(values) = decode_record(payload) else {
                        return;
                    };
                    // SchemaVersion <= 220000: (SettingName, SettingValue).
                    // SchemaVersion >= 294000: (RowID, SettingName, SettingValue).
                    let pair = match values.as_slice() {
                        [key, value] => Some((key, value)),
                        [SqliteValue::Int(_) | SqliteValue::Null, key, value] => Some((key, value)),
                        _ => None,
                    };
                    if let Some((key, value)) = pair {
                        if let (Some(key), Some(value)) = (key.as_text(), value.as_text()) {
                            if !key.is_empty() && !value.is_empty() {
                                settings.insert(key, value);
                            }
                        }
                    }
                },
            );
            scan_capped |= outcome == ScanOutcome::Capped;
        }
    }

    let body_storage = if tables.contains_key("BodyRevisionBlocks") {
        BodyStorageKind::RevisionBlocks
    } else if tables.contains_key("BodyRevisionPartitions") {
        BodyStorageKind::RevisionPartitions
    } else if tables.contains_key("Shapes") {
        BodyStorageKind::Shapes
    } else {
        BodyStorageKind::None
    };

    let has_history_tables =
        tables.contains_key("HistoryTreeNodes") || tables.contains_key("PersistedCalls");
    let has_sketch_tables =
        tables.contains_key("SketchControllers") || tables.contains_key("SketchCurves");

    Ok(WorkspaceSummary {
        header,
        tables,
        settings,
        body_storage,
        has_history_tables,
        has_sketch_tables,
        scan_capped,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScanOutcome {
    Complete,
    Capped,
}

fn scan_table(
    db: View<'_>,
    header: &SqliteHeader,
    total_pages: u32,
    root_page: u32,
    budget: &WorkBudget,
    mut on_record: impl FnMut(&[u8]),
) -> ScanOutcome {
    let mut visited = BTreeSet::new();
    let mut stack = vec![(root_page, 0usize)];

    while let Some((page_no, depth)) = stack.pop() {
        if !budget.charge() {
            return ScanOutcome::Capped;
        }
        if depth > MAX_BTREE_DEPTH {
            return ScanOutcome::Capped;
        }
        if page_no == 0 || page_no > total_pages || !visited.insert(page_no) {
            continue;
        }
        let Some(page) = page_slice(db, header.page_size, page_no) else {
            continue;
        };
        let btree_offset = if page_no == 1 { SQLITE_HEADER_LEN } else { 0 };
        let mut hdr = page;
        if hdr.skip(btree_offset).is_none() {
            continue;
        }
        let Ok(page_type) = hdr.req_u8() else {
            continue;
        };
        // Skip first_freeblock (2 bytes).
        if hdr.skip(2).is_none() {
            continue;
        }
        let Some(cell_count) = hdr.u16_be() else {
            continue;
        };
        // Skip cell_content_start (2 bytes) and fragmented_free_bytes (1 byte).
        if hdr.skip(3).is_none() {
            continue;
        }

        match page_type {
            PAGE_TABLE_INTERIOR => {
                let Ok(right_child) = hdr.req_u32_be() else {
                    continue;
                };
                let Some(next_depth) = depth.checked_add(1) else {
                    return ScanOutcome::Capped;
                };
                // Push right-most child first so left children are visited first.
                stack.push((right_child, next_depth));
                let mut children = Vec::new();
                for _ in 0..usize::from(cell_count) {
                    if !budget.charge() {
                        return ScanOutcome::Capped;
                    }
                    let Some(cell_ptr) = hdr.u16_be() else {
                        break;
                    };
                    let mut cell = page;
                    if cell.skip(usize::from(cell_ptr)).is_none() {
                        continue;
                    }
                    if let Ok(left_child) = cell.req_u32_be() {
                        children.push(left_child);
                    }
                }
                for child in children.into_iter().rev() {
                    stack.push((child, next_depth));
                }
            }
            PAGE_TABLE_LEAF => {
                for _ in 0..usize::from(cell_count) {
                    if !budget.charge() {
                        return ScanOutcome::Capped;
                    }
                    let Some(cell_ptr) = hdr.u16_be() else {
                        break;
                    };
                    let mut cell = page;
                    if cell.skip(usize::from(cell_ptr)).is_none() {
                        continue;
                    }
                    if let Some(payload) =
                        read_leaf_cell_payload(db, header, total_pages, cell, budget)
                    {
                        on_record(&payload);
                    }
                }
            }
            _ => {}
        }
    }

    ScanOutcome::Complete
}

fn page_slice(mut db: View<'_>, page_size: usize, page_no: u32) -> Option<View<'_>> {
    let zero_based = index_from_u32(page_no.checked_sub(1)?);
    let offset = zero_based.checked_mul(page_size)?;
    db.skip(offset)?;
    db.req_take_child(page_size).ok()
}

fn read_leaf_cell_payload(
    db: View<'_>,
    header: &SqliteHeader,
    total_pages: u32,
    mut cell: View<'_>,
    budget: &WorkBudget,
) -> Option<Vec<u8>> {
    let payload_size = read_varint(&mut cell)?;
    read_varint(&mut cell)?;
    let payload_len = usize::try_from(payload_size).ok()?;
    if payload_len > MAX_RECORD_BYTES {
        return None;
    }

    let usable = header.usable_size;
    let max_inline = usable.checked_sub(35)?;
    let min_inline = usable
        .checked_sub(12)?
        .checked_mul(32)?
        .checked_div(255)?
        .checked_sub(23)?;
    let overflow_chunk = usable.checked_sub(4)?;
    if overflow_chunk == 0 {
        return None;
    }

    let inline_len = if payload_len <= max_inline {
        payload_len
    } else {
        let remainder = payload_len.checked_sub(min_inline)? % overflow_chunk;
        let candidate = min_inline.checked_add(remainder)?;
        if candidate <= max_inline {
            candidate
        } else {
            min_inline
        }
    };

    let inline = cell.take(inline_len)?;
    if inline_len == payload_len {
        return Some(inline.to_vec());
    }

    let mut out = inline.to_vec();
    let mut next_page = cell.u32_be()?;
    let mut visited = BTreeSet::new();
    let mut steps = 0usize;

    while out.len() < payload_len && next_page != 0 {
        if !budget.charge() || steps >= MAX_OVERFLOW_PAGES {
            return None;
        }
        steps = steps.checked_add(1)?;
        if next_page > total_pages || !visited.insert(next_page) {
            return None;
        }
        let mut overflow = page_slice(db, header.page_size, next_page)?;
        next_page = overflow.u32_be()?;
        let need = payload_len.checked_sub(out.len())?;
        let chunk_len = need.min(overflow_chunk);
        let chunk = overflow.take(chunk_len)?;
        out.extend_from_slice(chunk);
    }

    (out.len() == payload_len).then_some(out)
}

fn read_varint(view: &mut View<'_>) -> Option<u64> {
    let mut value = 0_u64;
    for index in 0..8 {
        let byte = view.u8()?;
        value = (value << 7) | u64::from(byte & 0x7f);
        if byte & 0x80 == 0 {
            return Some(value);
        }
        if index == 7 {
            let last = view.u8()?;
            value = (value << 8) | u64::from(last);
            return Some(value);
        }
    }
    None
}

fn decode_record(payload: &[u8]) -> Option<Vec<SqliteValue<'_>>> {
    let mut root = View::over_retained(payload);
    let header_size = usize::try_from(read_varint(&mut root)?).ok()?;
    let header_start = root.position();
    if header_size < header_start || header_size > payload.len() {
        return None;
    }

    let header_bytes = root.take(header_size.checked_sub(header_start)?)?;
    let mut header_view = View::over_retained(header_bytes);
    let mut serial_types = Vec::new();
    while !header_view.is_empty() {
        if serial_types.len() >= MAX_RECORD_COLUMNS {
            return None;
        }
        serial_types.push(read_varint(&mut header_view)?);
    }

    let mut values = Vec::new();
    for serial in serial_types {
        let value = match serial {
            0 => SqliteValue::Null,
            1 => {
                let raw = root.u8()?;
                SqliteValue::Int(sign_extend_u64(u64::from(raw), 8))
            }
            2 => SqliteValue::Int(i64::from(root.i16_be()?)),
            3 => {
                let raw = read_be_u64(&mut root, 3)?;
                SqliteValue::Int(sign_extend_u64(raw, 24))
            }
            4 => {
                let raw = u64::from(root.u32_be()?);
                SqliteValue::Int(sign_extend_u64(raw, 32))
            }
            5 => {
                let raw = read_be_u64(&mut root, 6)?;
                SqliteValue::Int(sign_extend_u64(raw, 48))
            }
            6 => {
                let hi = i64::from(root.i16_be()?);
                let lo = i64::try_from(read_be_u64(&mut root, 6)?).ok()?;
                SqliteValue::Int((hi << 48) | lo)
            }
            7 => SqliteValue::Float(root.f64_be()?),
            8 => SqliteValue::Int(0),
            9 => SqliteValue::Int(1),
            10 | 11 => return None,
            code if code % 2 == 0 => {
                let len = usize::try_from((code - 12) / 2).ok()?;
                SqliteValue::Blob(root.take(len)?)
            }
            code => {
                let len = usize::try_from((code - 13) / 2).ok()?;
                let bytes = root.take(len)?;
                let text = std::str::from_utf8(bytes).ok()?.to_owned();
                SqliteValue::Text(text)
            }
        };
        values.push(value);
    }

    Some(values)
}

fn read_be_u64(view: &mut View<'_>, count: usize) -> Option<u64> {
    let mut acc = 0_u64;
    for _ in 0..count {
        acc = (acc << 8) | u64::from(view.u8()?);
    }
    Some(acc)
}

fn sign_extend_u64(raw: u64, bits: u32) -> i64 {
    let sign_bit = 1_u64 << (bits - 1);
    let modulus = 1_u64 << bits;
    let Ok(signed) = i64::try_from(raw) else {
        return 0;
    };
    if raw & sign_bit == 0 {
        signed
    } else {
        let Ok(mod_signed) = i64::try_from(modulus) else {
            return 0;
        };
        signed - mod_signed
    }
}

#[cfg(test)]
mod tests {
    use super::{parse_header, read_workspace, BodyStorageKind};
    use crate::test_support::sqlite_db;
    use cadmpeg_core::decode::View;

    #[test]
    fn parses_header_and_settings_across_two_and_three_column_schemas() {
        let legacy = sqlite_db(
            &[
                (
                    "Settings",
                    "CREATE TABLE Settings(SettingName BLOB, SettingValue BLOB)",
                ),
                (
                    "Shapes",
                    "CREATE TABLE Shapes(ShapeID BLOB, ShapeData BLOB)",
                ),
                (
                    "SketchControllers",
                    "CREATE TABLE SketchControllers(SketchID BLOB)",
                ),
            ],
            &[("SchemaVersion", "34000"), ("Create_1", "5.101.0 (3021)")],
            false,
        );
        let summary = read_workspace(View::over_retained(&legacy)).unwrap();
        assert_eq!(summary.header.page_size, 4096);
        assert_eq!(summary.body_storage, BodyStorageKind::Shapes);
        assert!(!summary.has_history_tables);
        assert!(summary.has_sketch_tables);
        assert_eq!(
            summary.settings.get("SchemaVersion").map(String::as_str),
            Some("34000")
        );

        let modern = sqlite_db(
            &[
                ("Settings", "CREATE TABLE Settings(RowID INTEGER PRIMARY KEY, SettingName TEXT, SettingValue BLOB)"),
                ("BodyRevisionBlocks", "CREATE TABLE BodyRevisionBlocks(PartitionID INTEGER, Block BLOB)"),
                ("HistoryTreeNodes", "CREATE TABLE HistoryTreeNodes(NodeID INTEGER, Data BLOB)"),
                ("SketchControllers", "CREATE TABLE SketchControllers(SketchID INTEGER)"),
                ("Shapes", "CREATE TABLE Shapes(ShapeID BLOB)"),
            ],
            &[
                ("WorkspaceSchemaVersion", "270"),
                ("SchemaVersion", "308000"),
                ("HistoryVersion", "100"),
                ("Latest_ParasolidVersion", "38.1.207"),
            ],
            true,
        );
        let summary = read_workspace(View::over_retained(&modern)).unwrap();
        assert_eq!(summary.body_storage, BodyStorageKind::RevisionBlocks);
        assert!(summary.has_history_tables);
        assert!(summary.has_sketch_tables);
        assert_eq!(
            summary
                .settings
                .get("WorkspaceSchemaVersion")
                .map(String::as_str),
            Some("270")
        );
        assert_eq!(
            summary
                .settings
                .get("Latest_ParasolidVersion")
                .map(String::as_str),
            Some("38.1.207")
        );
    }

    #[test]
    fn rejects_invalid_sqlite_header_and_bad_page_size() {
        assert!(parse_header(View::over_retained(b"not sqlite")).is_err());
        let mut bad = [0_u8; 100];
        bad[..16].copy_from_slice(super::SQLITE_MAGIC);
        bad[16..18].copy_from_slice(&300_u16.to_be_bytes());
        assert!(parse_header(View::over_retained(&bad)).is_err());
    }
}
