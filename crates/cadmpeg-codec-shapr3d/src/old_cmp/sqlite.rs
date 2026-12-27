#![allow(warnings, clippy::all)]
// SPDX-License-Identifier: Apache-2.0
//! Pure-Rust streaming `SQLite` 3 header, schema, and row reader.

use std::borrow::Cow;
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{index_from_u32, DecodeContext, View, WorkBudget};
use cadmpeg_core::CodecError;

pub(crate) const SQLITE_MAGIC: &[u8; 16] = b"SQLite format 3\0";
pub(crate) const SQLITE_HEADER_LEN: usize = 100;

const MIN_PAGE_SIZE: usize = 512;
/// Maximum valid `SQLite` 3 page size (encoded on disk as `1`).
// resource-cap: MAX_PAGE_SIZE_VALUE = 1
const MAX_PAGE_SIZE_VALUE: usize = 65_536;
const MIN_USABLE_PAGE_SIZE: usize = 480;

const PAGE_INDEX_INTERIOR: u8 = 0x02;
const PAGE_TABLE_INTERIOR: u8 = 0x05;
const PAGE_INDEX_LEAF: u8 = 0x0a;
const PAGE_TABLE_LEAF: u8 = 0x0d;

// resource-cap: MAX_BTREE_DEPTH = 1
const MAX_BTREE_DEPTH: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SqliteHeader {
    pub(crate) page_size: usize,
    pub(crate) usable_size: usize,
    pub(crate) declared_page_count: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BodyStorageKind {
    RevisionBlocks,
    RevisionPartitions,
    Shapes,
    ImportedPrototypes,
    None,
}

impl BodyStorageKind {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::RevisionBlocks => "body-revision-blocks",
            Self::RevisionPartitions => "body-revision-partitions",
            Self::Shapes => "shapes",
            Self::ImportedPrototypes => "history-imported-prototypes",
            Self::None => "none",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WorkspaceSummary {
    pub(crate) tables: BTreeMap<String, u32>,
    pub(crate) settings: BTreeMap<String, String>,
    pub(crate) body_storage: BodyStorageKind,
    pub(crate) has_history_tables: bool,
    pub(crate) has_sketch_tables: bool,
    pub(crate) scan_capped: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScanOutcome {
    Missing,
    Complete,
    Capped,
}

struct OverflowState<'s> {
    db_len: usize,
    max_record_bytes: usize,
    visited: &'s mut BTreeSet<u32>,
    materialized: &'s mut usize,
}

enum ReadStep<T> {
    Value(T),
    Malformed,
    Capped,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SqliteDefault {
    Null,
    Int(i64),
    Float(f64),
    Text(String),
    Blob(Vec<u8>),
}

impl SqliteDefault {
    fn as_value(&self) -> SqliteValue<'_> {
        match self {
            Self::Null => SqliteValue::Null,
            Self::Int(v) => SqliteValue::Int(*v),
            Self::Float(v) => SqliteValue::Float(*v),
            Self::Text(v) => SqliteValue::Text(Cow::Borrowed(v.as_str())),
            Self::Blob(v) => SqliteValue::Blob(Cow::Borrowed(v.as_slice())),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ColumnDef {
    pub(crate) name: String,
    pub(crate) lower_name: String,
    pub(crate) default: SqliteDefault,
    pub(crate) is_rowid_alias: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TableSchema {
    pub(crate) name: String,
    pub(crate) root_page: u32,
    pub(crate) without_rowid: bool,
    pub(crate) columns: Vec<ColumnDef>,
    column_index: BTreeMap<String, usize>,
}

impl TableSchema {
    fn from_ddl(name: String, root_page: u32, sql: Option<&str>) -> Self {
        let (columns, without_rowid) = sql.map(parse_create_table).unwrap_or_default();
        let column_index = columns
            .iter()
            .enumerate()
            .map(|(idx, col)| (col.lower_name.clone(), idx))
            .collect();
        Self {
            name,
            root_page,
            without_rowid,
            columns,
            column_index,
        }
    }

    pub(crate) fn has_column(&self, name: &str) -> bool {
        self.column_index.contains_key(&name.to_ascii_lowercase())
    }

    fn column_pos(&self, name: &str) -> Option<usize> {
        self.column_index.get(&name.to_ascii_lowercase()).copied()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SqliteValue<'a> {
    Null,
    Int(i64),
    Float(f64),
    Text(Cow<'a, str>),
    Blob(Cow<'a, [u8]>),
}

impl SqliteValue<'_> {
    pub(crate) fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }

    pub(crate) fn as_i64(&self) -> Option<i64> {
        match self {
            Self::Int(value) => Some(*value),
            _ => None,
        }
    }

    pub(crate) fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Int(value) => Some(*value != 0),
            Self::Text(text) => match text.trim() {
                "0" | "false" | "FALSE" => Some(false),
                "1" | "true" | "TRUE" => Some(true),
                _ => None,
            },
            Self::Blob(bytes) => std::str::from_utf8(bytes)
                .ok()
                .and_then(|s| match s.trim() {
                    "0" | "false" | "FALSE" => Some(false),
                    "1" | "true" | "TRUE" => Some(true),
                    _ => None,
                }),
            Self::Float(_) | Self::Null => None,
        }
    }

    #[cfg(test)]
    pub(crate) fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            Self::Blob(bytes) => Some(bytes.as_ref()),
            Self::Text(text) => Some(text.as_bytes()),
            Self::Int(_) | Self::Float(_) | Self::Null => None,
        }
    }

    pub(crate) fn as_text(&self) -> Option<Cow<'_, str>> {
        match self {
            Self::Text(text) => Some(Cow::Borrowed(text.as_ref())),
            Self::Blob(bytes) => std::str::from_utf8(bytes.as_ref()).ok().map(Cow::Borrowed),
            Self::Int(value) => Some(Cow::Owned(value.to_string())),
            Self::Float(value) => Some(Cow::Owned(value.to_string())),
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

/// Borrowed view of one decoded table row.
///
/// Inline records borrow directly from the database view; overflowing records
/// borrow from a transient per-row buffer dropped when the callback returns.
pub(crate) struct Row<'r, 's> {
    schema: &'s TableSchema,
    rowid: Option<i64>,
    values: Vec<SqliteValue<'r>>,
}

impl Row<'_, '_> {
    pub(crate) fn rowid(&self) -> Option<i64> {
        self.rowid
    }

    pub(crate) fn len(&self) -> usize {
        self.values.len().max(self.schema.columns.len())
    }

    pub(crate) fn has_column(&self, name: &str) -> bool {
        self.schema.has_column(name)
    }

    #[cfg(test)]
    pub(crate) fn column_names(&self) -> impl Iterator<Item = &str> + '_ {
        self.schema.columns.iter().map(|col| col.name.as_str())
    }

    pub(crate) fn at(&self, index: usize) -> SqliteValue<'_> {
        if let Some(col) = self.schema.columns.get(index) {
            if col.is_rowid_alias && !self.schema.without_rowid {
                if let Some(raw) = self.values.get(index) {
                    if !raw.is_null() {
                        return borrow_value(raw);
                    }
                }
                if let Some(rowid) = self.rowid() {
                    return SqliteValue::Int(rowid);
                }
                return col.default.as_value();
            }
            return self
                .values
                .get(index)
                .map_or_else(|| col.default.as_value(), borrow_value);
        }
        self.values
            .get(index)
            .map_or(SqliteValue::Null, borrow_value)
    }

    pub(crate) fn get(&self, name: &str) -> SqliteValue<'_> {
        let Some(index) = self.schema.column_pos(name) else {
            return SqliteValue::Null;
        };
        self.at(index)
    }

    pub(crate) fn get_i64(&self, name: &str) -> Option<i64> {
        self.get(name).as_i64()
    }

    pub(crate) fn get_bool(&self, name: &str) -> Option<bool> {
        self.get(name).as_bool()
    }

    pub(crate) fn get_bytes(&self, name: &str) -> Option<&[u8]> {
        let index = self.schema.column_pos(name)?;
        match self.values.get(index) {
            Some(SqliteValue::Blob(bytes)) => Some(bytes.as_ref()),
            Some(SqliteValue::Text(text)) => Some(text.as_bytes()),
            Some(_) => None,
            None => match self.schema.columns.get(index)?.default {
                SqliteDefault::Blob(ref bytes) => Some(bytes.as_slice()),
                SqliteDefault::Text(ref text) => Some(text.as_bytes()),
                _ => None,
            },
        }
    }

    pub(crate) fn get_text(&self, name: &str) -> Option<String> {
        self.get(name).as_text().map(Cow::into_owned)
    }
}

fn borrow_value<'a>(value: &'a SqliteValue<'_>) -> SqliteValue<'a> {
    match value {
        SqliteValue::Null => SqliteValue::Null,
        SqliteValue::Int(v) => SqliteValue::Int(*v),
        SqliteValue::Float(v) => SqliteValue::Float(*v),
        SqliteValue::Text(v) => SqliteValue::Text(Cow::Borrowed(v.as_ref())),
        SqliteValue::Blob(v) => SqliteValue::Blob(Cow::Borrowed(v.as_ref())),
    }
}

/// Pure-Rust `SQLite` 3 database handle over a retained [`View`].
pub(crate) struct SqliteDb<'a> {
    db: View<'a>,
    header: SqliteHeader,
    total_pages: u32,
    tables: BTreeMap<String, TableSchema>,
    max_record_bytes: usize,
    budget: WorkBudget,
    any_capped: Cell<bool>,
}

impl<'a> SqliteDb<'a> {
    pub(crate) fn open(db: View<'a>, ctx: &DecodeContext<'_>) -> Result<Self, CodecError> {
        let header = parse_header(db)?;
        let db_len = db.window().len();
        let total_pages = u32::try_from(db_len / header.page_size)
            .map_err(|_| CodecError::malformed("SQLite page count overflows u32"))?;
        if total_pages == 0 {
            return Err(CodecError::malformed(
                "SQLite database contains no complete pages",
            ));
        }
        // Bound transient row buffers by both the database size and the decode context allowance.
        let max_record_bytes = usize::try_from(ctx.per_expand_allowance())
            .map_or(db_len, |allowance| db_len.min(allowance));
        // Scale traversal work linearly from page count and database bytes so dense
        // tables retain headroom without opening an unbounded traversal.
        let page_work = index_from_u32(total_pages)
            .checked_mul(128)
            .ok_or_else(|| CodecError::malformed("SQLite traversal budget overflows usize"))?
            .max(4096);
        let byte_work = (db_len / 8).max(4096);
        let budget = WorkBudget::new(page_work.max(byte_work));

        let master_schema = TableSchema::from_ddl("sqlite_master".to_owned(), 1, None);
        let mut tables = BTreeMap::new();
        let outcome = scan_btree(
            db,
            &header,
            total_pages,
            &master_schema,
            max_record_bytes,
            &budget,
            |row| {
                let kind = row.at(0).as_text().map(Cow::into_owned);
                if kind.as_deref() != Some("table") {
                    return Ok(());
                }
                let Some(name) = row.at(1).as_text().map(Cow::into_owned) else {
                    return Ok(());
                };
                let Some(root_page) = row.at(3).as_u32() else {
                    return Ok(());
                };
                let sql = row.at(4).as_text().map(Cow::into_owned);
                tables.insert(
                    name.clone(),
                    TableSchema::from_ddl(name, root_page, sql.as_deref()),
                );
                Ok(())
            },
        )?;

        Ok(Self {
            db,
            header,
            total_pages,
            tables,
            max_record_bytes,
            budget,
            any_capped: Cell::new(outcome == ScanOutcome::Capped),
        })
    }

    pub(crate) fn header(&self) -> SqliteHeader {
        self.header
    }

    pub(crate) fn scan_capped(&self) -> bool {
        self.any_capped.get()
    }

    pub(crate) fn has_table(&self, name: &str) -> bool {
        self.table(name).is_some()
    }

    pub(crate) fn table(&self, name: &str) -> Option<&TableSchema> {
        self.tables.get(name)
    }

    pub(crate) fn table_names(&self) -> impl Iterator<Item = &str> + '_ {
        self.tables.keys().map(String::as_str)
    }

    pub(crate) fn table_has_rows(&self, name: &str) -> Result<bool, CodecError> {
        let Some(schema) = self.tables.get(name) else {
            return Ok(false);
        };
        if schema.root_page == 0 || schema.root_page > self.total_pages {
            return Ok(false);
        }
        let mut found = false;
        let outcome = scan_btree_stop(
            self.db,
            &self.header,
            self.total_pages,
            schema,
            self.max_record_bytes,
            &self.budget,
            |_row| {
                found = true;
                Ok(false)
            },
        )?;
        if outcome == ScanOutcome::Capped {
            self.any_capped.set(true);
        }
        Ok(found)
    }

    pub(crate) fn scan_table(
        &self,
        name: &str,
        mut on_row: impl FnMut(Row<'_, '_>) -> Result<(), CodecError>,
    ) -> Result<ScanOutcome, CodecError> {
        let Some(schema) = self.tables.get(name) else {
            return Ok(ScanOutcome::Missing);
        };
        if schema.root_page == 0 || schema.root_page > self.total_pages {
            return Ok(ScanOutcome::Complete);
        }
        let outcome = scan_btree(
            self.db,
            &self.header,
            self.total_pages,
            schema,
            self.max_record_bytes,
            &self.budget,
            &mut on_row,
        )?;
        if outcome == ScanOutcome::Capped {
            self.any_capped.set(true);
        }
        Ok(outcome)
    }

    pub(crate) fn summarize(&self) -> Result<WorkspaceSummary, CodecError> {
        let mut settings = BTreeMap::new();
        if self.has_table("Settings") {
            self.scan_table("Settings", |row| {
                let pair = if row.has_column("SettingName") && row.has_column("SettingValue") {
                    (row.get_text("SettingName"), row.get_text("SettingValue"))
                } else {
                    match row.len() {
                        2 => (
                            row.at(0).as_text().map(Cow::into_owned),
                            row.at(1).as_text().map(Cow::into_owned),
                        ),
                        3 => (
                            row.at(1).as_text().map(Cow::into_owned),
                            row.at(2).as_text().map(Cow::into_owned),
                        ),
                        _ => (None, None),
                    }
                };
                if let (Some(key), Some(value)) = pair {
                    if !key.is_empty() && !value.is_empty() {
                        settings.insert(key, value);
                    }
                }
                Ok(())
            })?;
        }

        let body_storage = if self.table_has_rows("BodyRevisionBlocks")? {
            BodyStorageKind::RevisionBlocks
        } else if self.table_has_rows("BodyRevisionPartitions")? {
            BodyStorageKind::RevisionPartitions
        } else if self.table_has_rows("Shapes")? {
            BodyStorageKind::Shapes
        } else if self.table_has_rows("HistoryImportedPrototypes")?
            || self.table_has_rows("HistoryImportedBodies")?
        {
            BodyStorageKind::ImportedPrototypes
        } else if self.has_table("BodyRevisionBlocks") {
            BodyStorageKind::RevisionBlocks
        } else if self.has_table("BodyRevisionPartitions") {
            BodyStorageKind::RevisionPartitions
        } else if self.has_table("Shapes") {
            BodyStorageKind::Shapes
        } else if self.has_table("HistoryImportedPrototypes")
            || self.has_table("HistoryImportedBodies")
        {
            BodyStorageKind::ImportedPrototypes
        } else {
            BodyStorageKind::None
        };

        let tables = self
            .table_names()
            .filter_map(|name| {
                self.table(name)
                    .map(|schema| (name.to_owned(), schema.root_page))
            })
            .collect();
        let has_history_tables =
            self.has_table("HistoryTreeNodes") || self.has_table("PersistedCalls");
        let has_sketch_tables =
            self.has_table("SketchControllers") || self.has_table("SketchCurves");

        Ok(WorkspaceSummary {
            tables,
            settings,
            body_storage,
            has_history_tables,
            has_sketch_tables,
            scan_capped: self.scan_capped(),
        })
    }
}

pub(crate) fn is_header_prefix(bytes: &[u8]) -> bool {
    parse_header(View::over_retained(bytes)).is_ok()
}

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
    view.skip(2)
        .ok_or_else(|| CodecError::malformed("truncated SQLite format version bytes"))?;
    let reserved_space = view
        .req_u8()
        .map_err(|_| CodecError::malformed("truncated SQLite reserved space byte"))?;
    let usable_size = page_size
        .checked_sub(usize::from(reserved_space))
        .filter(|usable| *usable >= MIN_USABLE_PAGE_SIZE)
        .ok_or_else(|| CodecError::malformed("invalid SQLite usable page size"))?;

    if view.remaining() < SQLITE_HEADER_LEN - 21 {
        return Err(CodecError::malformed("truncated SQLite 3 header"));
    }
    view.skip(7)
        .ok_or_else(|| CodecError::malformed("truncated SQLite header fields"))?;
    let declared_page_count = view
        .req_u32_be()
        .map_err(|_| CodecError::malformed("truncated SQLite page count"))?;

    Ok(SqliteHeader {
        page_size,
        usable_size,
        declared_page_count,
    })
}

fn scan_btree(
    db: View<'_>,
    header: &SqliteHeader,
    total_pages: u32,
    schema: &TableSchema,
    max_record_bytes: usize,
    budget: &WorkBudget,
    mut on_row: impl FnMut(Row<'_, '_>) -> Result<(), CodecError>,
) -> Result<ScanOutcome, CodecError> {
    scan_btree_stop(
        db,
        header,
        total_pages,
        schema,
        max_record_bytes,
        budget,
        |row| {
            on_row(row)?;
            Ok(true)
        },
    )
}

fn scan_btree_stop(
    db: View<'_>,
    header: &SqliteHeader,
    total_pages: u32,
    schema: &TableSchema,
    max_record_bytes: usize,
    budget: &WorkBudget,
    mut on_row: impl FnMut(Row<'_, '_>) -> Result<bool, CodecError>,
) -> Result<ScanOutcome, CodecError> {
    let db_len = db.window().len();
    let mut visited = BTreeSet::new();
    let mut visited_overflow = BTreeSet::new();
    let mut materialized_bytes = 0_usize;
    let mut overflow = OverflowState {
        db_len,
        max_record_bytes,
        visited: &mut visited_overflow,
        materialized: &mut materialized_bytes,
    };
    let mut stack = vec![(schema.root_page, 0usize)];

    while let Some((page_no, depth)) = stack.pop() {
        if !budget.charge() {
            return Ok(ScanOutcome::Capped);
        }
        if depth > MAX_BTREE_DEPTH {
            return Ok(ScanOutcome::Capped);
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
        if hdr.skip(2).is_none() {
            continue;
        }
        let Some(cell_count) = hdr.u16_be() else {
            continue;
        };
        if hdr.skip(3).is_none() {
            continue;
        }
        let mut seen_ptrs = BTreeSet::new();

        match page_type {
            PAGE_TABLE_INTERIOR => {
                let Ok(right_child) = hdr.req_u32_be() else {
                    continue;
                };
                let Some(next_depth) = depth.checked_add(1) else {
                    return Ok(ScanOutcome::Capped);
                };
                stack.push((right_child, next_depth));
                let max_cells = usize::from(cell_count).min(hdr.remaining() / 2);
                let mut children = Vec::with_capacity(max_cells);
                for _ in 0..max_cells {
                    if !budget.charge() {
                        return Ok(ScanOutcome::Capped);
                    }
                    let Some(cell_ptr) = hdr.u16_be() else {
                        break;
                    };
                    if !seen_ptrs.insert(cell_ptr) {
                        continue;
                    }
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
                let max_cells = usize::from(cell_count).min(hdr.remaining() / 2);
                for _ in 0..max_cells {
                    if !budget.charge() {
                        return Ok(ScanOutcome::Capped);
                    }
                    let Some(cell_ptr) = hdr.u16_be() else {
                        break;
                    };
                    if !seen_ptrs.insert(cell_ptr) {
                        continue;
                    }
                    let mut cell = page;
                    if cell.skip(usize::from(cell_ptr)).is_none() {
                        continue;
                    }
                    let (rowid, payload) = match read_cell_payload(
                        db,
                        header,
                        total_pages,
                        cell,
                        true,
                        budget,
                        &mut overflow,
                    ) {
                        ReadStep::Value(v) => v,
                        ReadStep::Malformed => continue,
                        ReadStep::Capped => return Ok(ScanOutcome::Capped),
                    };
                    let values = match decode_record(&payload, budget) {
                        ReadStep::Value(v) => v,
                        ReadStep::Malformed => continue,
                        ReadStep::Capped => return Ok(ScanOutcome::Capped),
                    };
                    let row = Row {
                        schema,
                        rowid,
                        values,
                    };
                    if !on_row(row)? {
                        return Ok(ScanOutcome::Complete);
                    }
                }
            }
            PAGE_INDEX_INTERIOR => {
                let Ok(right_child) = hdr.req_u32_be() else {
                    continue;
                };
                let Some(next_depth) = depth.checked_add(1) else {
                    return Ok(ScanOutcome::Capped);
                };
                stack.push((right_child, next_depth));
                let max_cells = usize::from(cell_count).min(hdr.remaining() / 2);
                let mut children = Vec::with_capacity(max_cells);
                for _ in 0..max_cells {
                    if !budget.charge() {
                        return Ok(ScanOutcome::Capped);
                    }
                    let Some(cell_ptr) = hdr.u16_be() else {
                        break;
                    };
                    if !seen_ptrs.insert(cell_ptr) {
                        continue;
                    }
                    let mut cell = page;
                    if cell.skip(usize::from(cell_ptr)).is_none() {
                        continue;
                    }
                    let Ok(left_child) = cell.req_u32_be() else {
                        continue;
                    };
                    children.push(left_child);
                    if schema.without_rowid {
                        let (_, payload) = match read_cell_payload(
                            db,
                            header,
                            total_pages,
                            cell,
                            false,
                            budget,
                            &mut overflow,
                        ) {
                            ReadStep::Value(v) => v,
                            ReadStep::Malformed => continue,
                            ReadStep::Capped => return Ok(ScanOutcome::Capped),
                        };
                        let values = match decode_record(&payload, budget) {
                            ReadStep::Value(v) => v,
                            ReadStep::Malformed => continue,
                            ReadStep::Capped => return Ok(ScanOutcome::Capped),
                        };
                        let row = Row {
                            schema,
                            rowid: None,
                            values,
                        };
                        if !on_row(row)? {
                            return Ok(ScanOutcome::Complete);
                        }
                    }
                }
                for child in children.into_iter().rev() {
                    stack.push((child, next_depth));
                }
            }
            PAGE_INDEX_LEAF if schema.without_rowid => {
                let max_cells = usize::from(cell_count).min(hdr.remaining() / 2);
                for _ in 0..max_cells {
                    if !budget.charge() {
                        return Ok(ScanOutcome::Capped);
                    }
                    let Some(cell_ptr) = hdr.u16_be() else {
                        break;
                    };
                    if !seen_ptrs.insert(cell_ptr) {
                        continue;
                    }
                    let mut cell = page;
                    if cell.skip(usize::from(cell_ptr)).is_none() {
                        continue;
                    }
                    let (_, payload) = match read_cell_payload(
                        db,
                        header,
                        total_pages,
                        cell,
                        false,
                        budget,
                        &mut overflow,
                    ) {
                        ReadStep::Value(v) => v,
                        ReadStep::Malformed => continue,
                        ReadStep::Capped => return Ok(ScanOutcome::Capped),
                    };
                    let values = match decode_record(&payload, budget) {
                        ReadStep::Value(v) => v,
                        ReadStep::Malformed => continue,
                        ReadStep::Capped => return Ok(ScanOutcome::Capped),
                    };
                    let row = Row {
                        schema,
                        rowid: None,
                        values,
                    };
                    if !on_row(row)? {
                        return Ok(ScanOutcome::Complete);
                    }
                }
            }
            _ => {}
        }
    }

    Ok(ScanOutcome::Complete)
}

fn page_slice(mut db: View<'_>, page_size: usize, page_no: u32) -> Option<View<'_>> {
    let zero_based = index_from_u32(page_no.checked_sub(1)?);
    let offset = zero_based.checked_mul(page_size)?;
    db.skip(offset)?;
    db.req_take_child(page_size).ok()
}

fn read_cell_payload<'a>(
    db: View<'a>,
    header: &SqliteHeader,
    total_pages: u32,
    mut cell: View<'a>,
    is_table_leaf: bool,
    budget: &WorkBudget,
    overflow_state: &mut OverflowState<'_>,
) -> ReadStep<(Option<i64>, Cow<'a, [u8]>)> {
    let Some(payload_size) = read_varint(&mut cell) else {
        return ReadStep::Malformed;
    };
    let rowid = if is_table_leaf {
        let Some(raw) = read_varint(&mut cell) else {
            return ReadStep::Malformed;
        };
        let signed = if let Ok(pos) = i64::try_from(raw) {
            pos
        } else {
            let Some(neg) = i64::try_from(u64::MAX - raw).ok() else {
                return ReadStep::Malformed;
            };
            -1_i64 - neg
        };
        Some(signed)
    } else {
        None
    };
    let Ok(payload_len) = usize::try_from(payload_size) else {
        return ReadStep::Malformed;
    };
    if payload_len > overflow_state.db_len {
        return ReadStep::Malformed;
    }
    if payload_len > overflow_state.max_record_bytes {
        return ReadStep::Capped;
    }

    let usable = header.usable_size;
    let Some(max_inline) = (if is_table_leaf {
        usable.checked_sub(35)
    } else {
        usable
            .checked_sub(12)
            .and_then(|v| v.checked_mul(64))
            .and_then(|v| v.checked_div(255))
            .and_then(|v| v.checked_sub(23))
    }) else {
        return ReadStep::Malformed;
    };
    let Some(min_inline) = usable
        .checked_sub(12)
        .and_then(|v| v.checked_mul(32))
        .and_then(|v| v.checked_div(255))
        .and_then(|v| v.checked_sub(23))
    else {
        return ReadStep::Malformed;
    };
    let Some(overflow_chunk) = usable.checked_sub(4).filter(|&v| v > 0) else {
        return ReadStep::Malformed;
    };

    let inline_len = if payload_len <= max_inline {
        payload_len
    } else {
        let Some(remainder) = payload_len
            .checked_sub(min_inline)
            .map(|v| v % overflow_chunk)
        else {
            return ReadStep::Malformed;
        };
        let Some(candidate) = min_inline.checked_add(remainder) else {
            return ReadStep::Malformed;
        };
        if candidate <= max_inline {
            candidate
        } else {
            min_inline
        }
    };

    let Some(inline) = cell.take(inline_len) else {
        return ReadStep::Malformed;
    };
    if inline_len == payload_len {
        return ReadStep::Value((rowid, Cow::Borrowed(inline)));
    }

    let Some(mut next_page) = cell.u32_be() else {
        return ReadStep::Malformed;
    };
    if next_page == 0 || next_page > total_pages || overflow_state.visited.contains(&next_page) {
        return ReadStep::Malformed;
    }
    let Some(needed_overflow) = payload_len.checked_sub(inline_len) else {
        return ReadStep::Malformed;
    };
    let Some(max_overflow_pages) = total_pages
        .checked_sub(1)
        .map(index_from_u32)
        .and_then(|pages| pages.checked_sub(overflow_state.visited.len()))
    else {
        return ReadStep::Malformed;
    };
    if max_overflow_pages
        .checked_mul(overflow_chunk)
        .is_some_and(|max_bytes| needed_overflow > max_bytes)
    {
        return ReadStep::Malformed;
    }
    let Some(next_total) = overflow_state.materialized.checked_add(inline_len) else {
        return ReadStep::Capped;
    };
    if next_total > overflow_state.db_len {
        return ReadStep::Capped;
    }
    *overflow_state.materialized = next_total;

    let mut out = inline.to_vec();
    while out.len() < payload_len && next_page != 0 {
        if !budget.charge() {
            return ReadStep::Capped;
        }
        if next_page > total_pages || !overflow_state.visited.insert(next_page) {
            return ReadStep::Malformed;
        }
        let Some(mut overflow) = page_slice(db, header.page_size, next_page) else {
            return ReadStep::Malformed;
        };
        let Some(following_page) = overflow.u32_be() else {
            return ReadStep::Malformed;
        };
        next_page = following_page;
        let Some(need) = payload_len.checked_sub(out.len()) else {
            return ReadStep::Malformed;
        };
        let chunk_len = need.min(overflow_chunk);
        let Some(chunk) = overflow.take(chunk_len) else {
            return ReadStep::Malformed;
        };
        let Some(next_total) = overflow_state.materialized.checked_add(chunk_len) else {
            return ReadStep::Capped;
        };
        if next_total > overflow_state.db_len {
            return ReadStep::Capped;
        }
        *overflow_state.materialized = next_total;
        out.extend_from_slice(chunk);
    }

    if out.len() == payload_len {
        ReadStep::Value((rowid, Cow::Owned(out)))
    } else {
        ReadStep::Malformed
    }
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

fn decode_record<'a>(payload: &'a [u8], budget: &WorkBudget) -> ReadStep<Vec<SqliteValue<'a>>> {
    let mut root = View::over_retained(payload);
    let Some(header_size) = read_varint(&mut root).and_then(|v| usize::try_from(v).ok()) else {
        return ReadStep::Malformed;
    };
    let header_start = root.position();
    if header_size < header_start || header_size > payload.len() {
        return ReadStep::Malformed;
    }

    let Some(header_len) = header_size.checked_sub(header_start) else {
        return ReadStep::Malformed;
    };
    let Some(header_bytes) = root.take(header_len) else {
        return ReadStep::Malformed;
    };
    let mut header_view = View::over_retained(header_bytes);
    let mut serial_types = Vec::new();
    while !header_view.is_empty() {
        if !budget.charge() {
            return ReadStep::Capped;
        }
        let Some(serial) = read_varint(&mut header_view) else {
            return ReadStep::Malformed;
        };
        serial_types.push(serial);
    }

    let mut values = Vec::with_capacity(serial_types.len());
    for serial in serial_types {
        let value = match serial {
            0 => SqliteValue::Null,
            1 => {
                let Some(raw) = root.u8() else {
                    return ReadStep::Malformed;
                };
                let signed = if raw < 128 {
                    i64::from(raw)
                } else {
                    i64::from(raw) - 256
                };
                SqliteValue::Int(signed)
            }
            2 => {
                let Some(v) = root.i16_be() else {
                    return ReadStep::Malformed;
                };
                SqliteValue::Int(i64::from(v))
            }
            3 => {
                let Some(raw) = read_be_u64(&mut root, 3) else {
                    return ReadStep::Malformed;
                };
                SqliteValue::Int(sign_extend_u64(raw, 24))
            }
            4 => {
                let Some(raw) = root.u32_be() else {
                    return ReadStep::Malformed;
                };
                SqliteValue::Int(sign_extend_u64(u64::from(raw), 32))
            }
            5 => {
                let Some(raw) = read_be_u64(&mut root, 6) else {
                    return ReadStep::Malformed;
                };
                SqliteValue::Int(sign_extend_u64(raw, 48))
            }
            6 => {
                let Some(hi) = root.i16_be() else {
                    return ReadStep::Malformed;
                };
                let Some(lo) = read_be_u64(&mut root, 6).and_then(|v| i64::try_from(v).ok()) else {
                    return ReadStep::Malformed;
                };
                SqliteValue::Int((i64::from(hi) << 48) | lo)
            }
            7 => {
                let Some(v) = root.f64_be() else {
                    return ReadStep::Malformed;
                };
                SqliteValue::Float(v)
            }
            8 => SqliteValue::Int(0),
            9 => SqliteValue::Int(1),
            10 | 11 => return ReadStep::Malformed,
            code if code % 2 == 0 => {
                let Some(len) = usize::try_from((code - 12) / 2).ok() else {
                    return ReadStep::Malformed;
                };
                let Some(bytes) = root.take(len) else {
                    return ReadStep::Malformed;
                };
                SqliteValue::Blob(Cow::Borrowed(bytes))
            }
            code => {
                let Some(len) = usize::try_from((code - 13) / 2).ok() else {
                    return ReadStep::Malformed;
                };
                let Some(bytes) = root.take(len) else {
                    return ReadStep::Malformed;
                };
                match std::str::from_utf8(bytes) {
                    Ok(text) => SqliteValue::Text(Cow::Borrowed(text)),
                    Err(_) => SqliteValue::Blob(Cow::Borrowed(bytes)),
                }
            }
        };
        values.push(value);
    }

    ReadStep::Value(values)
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

/// Parses column definitions, defaults, rowid alias, and `WITHOUT ROWID` from a
/// `CREATE TABLE` DDL statement stored in `sqlite_master`.
fn parse_create_table(sql: &str) -> (Vec<ColumnDef>, bool) {
    let Some(open_paren) = find_top_level_char(sql, '(') else {
        return (Vec::new(), false);
    };
    let Some(close_rel) = find_matching_paren(&sql[open_paren..]) else {
        return (Vec::new(), false);
    };
    let close_paren = open_paren + close_rel;
    let body = &sql[open_paren + 1..close_paren];
    let tail = &sql[close_paren + 1..];
    let without_rowid = tail_has_without_rowid(tail);

    let mut columns = Vec::new();
    let mut single_integer_cols = BTreeSet::new();
    let mut table_pk_cols: Option<Vec<String>> = None;

    for raw_item in split_top_level_commas(body) {
        let item = raw_item.trim();
        if item.is_empty() {
            continue;
        }
        let tokens = tokenize_sql(item);
        if tokens.is_empty() {
            continue;
        }
        let first_upper = tokens[0].text.to_ascii_uppercase();
        if matches!(
            first_upper.as_str(),
            "PRIMARY" | "UNIQUE" | "CHECK" | "FOREIGN" | "CONSTRAINT"
        ) && !tokens[0].quoted
        {
            if first_upper == "PRIMARY"
                || (first_upper == "CONSTRAINT"
                    && tokens
                        .get(2)
                        .is_some_and(|t| !t.quoted && t.text.eq_ignore_ascii_case("PRIMARY")))
            {
                if let Some(cols) = extract_pk_columns(item) {
                    table_pk_cols = Some(cols);
                }
            }
            continue;
        }

        let name = tokens[0].text.clone();
        let lower_name = name.to_ascii_lowercase();
        let mut type_name = String::new();
        let mut type_token_count = 0usize;
        let mut idx = 1;
        if let Some(tok) = tokens.get(idx) {
            if is_type_token(tok) {
                type_name = tok.text.to_ascii_uppercase();
                type_token_count = 1;
                idx += 1;
                while let Some(next) = tokens.get(idx) {
                    if is_type_token(next) {
                        type_token_count += 1;
                        idx += 1;
                    } else {
                        break;
                    }
                }
            }
        }
        if type_name == "INTEGER" && type_token_count == 1 {
            single_integer_cols.insert(lower_name.clone());
        }

        let mut is_pk = false;
        let mut pk_desc = false;
        let mut default = SqliteDefault::Null;

        while idx < tokens.len() {
            let tok = &tokens[idx];
            if tok.quoted {
                idx += 1;
                continue;
            }
            if tok.text.eq_ignore_ascii_case("PRIMARY")
                && tokens
                    .get(idx + 1)
                    .is_some_and(|n| !n.quoted && n.text.eq_ignore_ascii_case("KEY"))
            {
                is_pk = true;
                idx += 2;
                if tokens
                    .get(idx)
                    .is_some_and(|n| !n.quoted && n.text.eq_ignore_ascii_case("DESC"))
                {
                    pk_desc = true;
                    idx += 1;
                } else if tokens
                    .get(idx)
                    .is_some_and(|n| !n.quoted && n.text.eq_ignore_ascii_case("ASC"))
                {
                    idx += 1;
                }
                continue;
            }
            if tok.text.eq_ignore_ascii_case("DEFAULT") {
                if let Some((parsed, next_idx)) = parse_default_value(&tokens, idx + 1) {
                    default = parsed;
                    idx = next_idx;
                    continue;
                }
            }
            idx += 1;
        }

        let is_rowid_alias =
            !without_rowid && type_name == "INTEGER" && type_token_count == 1 && is_pk && !pk_desc;
        columns.push(ColumnDef {
            name,
            lower_name,
            default,
            is_rowid_alias,
        });
    }

    if !without_rowid {
        if let Some(pk_cols) = table_pk_cols {
            if pk_cols.len() == 1 {
                let target = pk_cols[0].to_ascii_lowercase();
                if let Some(col) = columns.iter_mut().find(|c| c.lower_name == target) {
                    if single_integer_cols.contains(&col.lower_name) {
                        col.is_rowid_alias = true;
                    }
                }
            }
        }
    }

    (columns, without_rowid)
}

fn is_type_token(tok: &SqlToken) -> bool {
    if tok.quoted {
        return false;
    }
    tok.kind == TokenKind::Word && !is_column_constraint_keyword(&tok.text)
}

fn is_column_constraint_keyword(word: &str) -> bool {
    matches!(
        word.to_ascii_uppercase().as_str(),
        "CONSTRAINT"
            | "PRIMARY"
            | "NOT"
            | "NULL"
            | "UNIQUE"
            | "CHECK"
            | "DEFAULT"
            | "COLLATE"
            | "REFERENCES"
            | "GENERATED"
            | "AS"
            | "AUTOINCREMENT"
    )
}

fn extract_pk_columns(item: &str) -> Option<Vec<String>> {
    let open = find_top_level_char(item, '(')?;
    let close_rel = find_matching_paren(&item[open..])?;
    let inner = &item[open + 1..open + close_rel];
    let mut cols = Vec::new();
    for part in split_top_level_commas(inner) {
        let tokens = tokenize_sql(part.trim());
        if let Some(first) = tokens.first() {
            if tokens
                .iter()
                .any(|t| !t.quoted && t.text.eq_ignore_ascii_case("DESC"))
            {
                return None;
            }
            cols.push(first.text.clone());
        }
    }
    (!cols.is_empty()).then_some(cols)
}

fn parse_default_value(tokens: &[SqlToken], idx: usize) -> Option<(SqliteDefault, usize)> {
    let tok = tokens.get(idx)?;
    if !tok.quoted && (tok.text == "-" || tok.text == "+") {
        let neg = tok.text == "-";
        let num = tokens.get(idx + 1)?;
        return parse_numeric_default(&num.text, neg).map(|val| (val, idx + 2));
    }
    if tok.kind == TokenKind::String {
        return Some((SqliteDefault::Text(tok.text.clone()), idx + 1));
    }
    if tok.kind == TokenKind::Blob {
        return decode_hex_blob(&tok.text).map(|bytes| (SqliteDefault::Blob(bytes), idx + 1));
    }
    if tok.kind == TokenKind::Number {
        return parse_numeric_default(&tok.text, false).map(|val| (val, idx + 1));
    }
    if tok.kind == TokenKind::Word && !tok.quoted {
        let upper = tok.text.to_ascii_uppercase();
        return match upper.as_str() {
            "NULL" => Some((SqliteDefault::Null, idx + 1)),
            "TRUE" => Some((SqliteDefault::Int(1), idx + 1)),
            "FALSE" => Some((SqliteDefault::Int(0), idx + 1)),
            _ => None,
        };
    }
    None
}

fn parse_numeric_default(raw: &str, neg: bool) -> Option<SqliteDefault> {
    if raw.contains('.') || raw.contains('e') || raw.contains('E') {
        let mut value = raw.parse::<f64>().ok()?;
        if neg {
            value = -value;
        }
        return Some(SqliteDefault::Float(value));
    }
    if let Some(hex) = raw.strip_prefix("0x").or_else(|| raw.strip_prefix("0X")) {
        let unsigned = i64::from_str_radix(hex, 16).ok()?;
        return Some(SqliteDefault::Int(if neg {
            unsigned.checked_neg()?
        } else {
            unsigned
        }));
    }
    if neg && raw == "9223372036854775808" {
        return Some(SqliteDefault::Int(i64::MIN));
    }
    let unsigned = raw.parse::<i64>().ok()?;
    Some(SqliteDefault::Int(if neg {
        unsigned.checked_neg()?
    } else {
        unsigned
    }))
}

fn decode_hex_blob(hex: &str) -> Option<Vec<u8>> {
    if !hex.len().is_multiple_of(2) {
        return None;
    }
    let mut out = Vec::with_capacity(hex.len() / 2);
    let bytes = hex.as_bytes();
    for pair in bytes.chunks_exact(2) {
        let s = std::str::from_utf8(pair).ok()?;
        out.push(u8::from_str_radix(s, 16).ok()?);
    }
    Some(out)
}

fn tail_has_without_rowid(tail: &str) -> bool {
    let tokens = tokenize_sql(tail);
    tokens.windows(2).any(|pair| {
        !pair[0].quoted
            && !pair[1].quoted
            && pair[0].text.eq_ignore_ascii_case("WITHOUT")
            && pair[1].text.eq_ignore_ascii_case("ROWID")
    })
}

fn find_top_level_char(sql: &str, target: char) -> Option<usize> {
    let bytes = sql.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'"' | b'\'' | b'`' => {
                i = skip_quoted(bytes, i).0;
            }
            b'[' => {
                i = skip_bracket(bytes, i).0;
            }
            b'-' if bytes.get(i + 1) == Some(&b'-') => {
                i = skip_line_comment(bytes, i + 2);
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                i = skip_block_comment(bytes, i + 2);
            }
            ch if char::from(ch) == target => return Some(i),
            _ => i += 1,
        }
    }
    None
}

fn find_matching_paren(sql: &str) -> Option<usize> {
    let bytes = sql.as_bytes();
    let mut i = 0;
    let mut depth = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'"' | b'\'' | b'`' => i = skip_quoted(bytes, i).0,
            b'[' => i = skip_bracket(bytes, i).0,
            b'-' if bytes.get(i + 1) == Some(&b'-') => i = skip_line_comment(bytes, i + 2),
            b'/' if bytes.get(i + 1) == Some(&b'*') => i = skip_block_comment(bytes, i + 2),
            b'(' => {
                depth += 1;
                i += 1;
            }
            b')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(i);
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    None
}

fn split_top_level_commas(sql: &str) -> Vec<&str> {
    let bytes = sql.as_bytes();
    let mut parts = Vec::new();
    let mut start = 0;
    let mut i = 0;
    let mut depth = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'"' | b'\'' | b'`' => i = skip_quoted(bytes, i).0,
            b'[' => i = skip_bracket(bytes, i).0,
            b'-' if bytes.get(i + 1) == Some(&b'-') => i = skip_line_comment(bytes, i + 2),
            b'/' if bytes.get(i + 1) == Some(&b'*') => i = skip_block_comment(bytes, i + 2),
            b'(' => {
                depth += 1;
                i += 1;
            }
            b')' => {
                if let Some(next) = depth.checked_sub(1) {
                    depth = next;
                }
                i += 1;
            }
            b',' if depth == 0 => {
                parts.push(&sql[start..i]);
                start = i + 1;
                i += 1;
            }
            _ => i += 1,
        }
    }
    parts.push(&sql[start..]);
    parts
}

fn skip_quoted(bytes: &[u8], start: usize) -> (usize, bool) {
    let quote = bytes[start];
    let mut i = start + 1;
    while i < bytes.len() {
        if bytes[i] == quote {
            if bytes.get(i + 1) == Some(&quote) {
                i += 2;
                continue;
            }
            return (i + 1, true);
        }
        i += 1;
    }
    (bytes.len(), false)
}

fn skip_bracket(bytes: &[u8], start: usize) -> (usize, bool) {
    let mut i = start + 1;
    while i < bytes.len() {
        if bytes[i] == b']' {
            return (i + 1, true);
        }
        i += 1;
    }
    (bytes.len(), false)
}

fn skip_line_comment(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && bytes[i] != b'\n' {
        i += 1;
    }
    i
}

fn skip_block_comment(bytes: &[u8], mut i: usize) -> usize {
    while i + 1 < bytes.len() {
        if bytes[i] == b'*' && bytes[i + 1] == b'/' {
            return i + 2;
        }
        i += 1;
    }
    bytes.len()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TokenKind {
    Word,
    Number,
    String,
    Blob,
    Punct,
}

#[derive(Debug, Clone)]
struct SqlToken {
    kind: TokenKind,
    text: String,
    quoted: bool,
}

fn tokenize_sql(sql: &str) -> Vec<SqlToken> {
    let bytes = sql.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b == b'-' && bytes.get(i + 1) == Some(&b'-') {
            i = skip_line_comment(bytes, i + 2);
            continue;
        }
        if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            i = skip_block_comment(bytes, i + 2);
            continue;
        }
        if b == b'"' || b == b'`' {
            let (end, closed) = skip_quoted(bytes, i);
            let inner_end = if closed { end - 1 } else { end };
            let inner = &sql[i + 1..inner_end];
            let unescaped = inner.replace(
                if b == b'"' { "\"\"" } else { "``" },
                if b == b'"' { "\"" } else { "`" },
            );
            tokens.push(SqlToken {
                kind: TokenKind::Word,
                text: unescaped,
                quoted: true,
            });
            i = end;
            continue;
        }
        if b == b'[' {
            let (end, closed) = skip_bracket(bytes, i);
            let inner_end = if closed { end - 1 } else { end };
            let inner = &sql[i + 1..inner_end];
            tokens.push(SqlToken {
                kind: TokenKind::Word,
                text: inner.to_owned(),
                quoted: true,
            });
            i = end;
            continue;
        }
        if b == b'\'' {
            let (end, closed) = skip_quoted(bytes, i);
            let inner_end = if closed { end - 1 } else { end };
            let inner = &sql[i + 1..inner_end];
            tokens.push(SqlToken {
                kind: TokenKind::String,
                text: inner.replace("''", "'"),
                quoted: true,
            });
            i = end;
            continue;
        }
        if (b == b'x' || b == b'X') && bytes.get(i + 1) == Some(&b'\'') {
            let (end, closed) = skip_quoted(bytes, i + 1);
            let inner_end = if closed { end - 1 } else { end };
            let inner = &sql[i + 2..inner_end];
            tokens.push(SqlToken {
                kind: TokenKind::Blob,
                text: inner.to_owned(),
                quoted: true,
            });
            i = end;
            continue;
        }
        if b == b'(' {
            if let Some(rel) = find_matching_paren(&sql[i..]) {
                i += rel + 1;
                continue;
            }
            break;
        }
        if b.is_ascii_digit() {
            let start = i;
            i += 1;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'.' || bytes[i] == b'_')
            {
                if (bytes[i] == b'e' || bytes[i] == b'E')
                    && matches!(bytes.get(i + 1), Some(b'+' | b'-'))
                {
                    i += 2;
                    continue;
                }
                i += 1;
            }
            tokens.push(SqlToken {
                kind: TokenKind::Number,
                text: sql[start..i].to_owned(),
                quoted: false,
            });
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'_' || b >= 0x80 {
            let start = i;
            i += 1;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric()
                    || bytes[i] == b'_'
                    || bytes[i] == b'$'
                    || bytes[i] >= 0x80)
            {
                i += 1;
            }
            tokens.push(SqlToken {
                kind: TokenKind::Word,
                text: sql[start..i].to_owned(),
                quoted: false,
            });
            continue;
        }
        tokens.push(SqlToken {
            kind: TokenKind::Punct,
            text: char::from(b).to_string(),
            quoted: false,
        });
        i += 1;
    }
    tokens
}
