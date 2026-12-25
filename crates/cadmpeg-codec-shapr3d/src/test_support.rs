// SPDX-License-Identifier: Apache-2.0
//! Synthetic `.shapr` archive and `SQLite` 3 database builders for tests.

use std::io::{Cursor, Write};

use cadmpeg_parasolid::test_support::mesh::profile;
use cadmpeg_parasolid::xt::encode::write_transmit_stream;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

const PAGE_SIZE: usize = 4096;

#[derive(Clone, Copy)]
pub(crate) enum Field<'a> {
    Null,
    Int(i64),
    Float(f64),
    Text(&'a str),
    Blob(&'a [u8]),
}

pub(crate) struct TableData<'a> {
    pub(crate) name: &'a str,
    pub(crate) sql: &'a str,
    pub(crate) without_rowid: bool,
    pub(crate) rows: Vec<(u64, Vec<Field<'a>>)>,
}

pub(crate) fn cube_stream() -> Vec<u8> {
    let ir = cadmpeg_ir::examples::unit_cube().unwrap();
    write_transmit_stream(&ir, &profile()).unwrap()
}

pub(crate) fn msgpack_transform_matrix(m: [f64; 16]) -> Vec<u8> {
    let mut out = Vec::with_capacity(1 + 16 * 9);
    out.push(0xdc); // array 16
    out.extend_from_slice(&16_u16.to_be_bytes());
    for value in m {
        out.push(0xcb); // float 64
        out.extend_from_slice(&value.to_be_bytes());
    }
    out
}

pub(crate) fn sqlite_db(
    tables: &[(&str, &str)],
    settings: &[(&str, &str)],
    three_column_settings: bool,
) -> Vec<u8> {
    let mut table_defs = Vec::new();
    for (name, sql) in tables {
        let rows = if *name == "Settings" {
            settings
                .iter()
                .enumerate()
                .map(|(idx, (key, value))| {
                    let rowid = u64::try_from(idx + 1).unwrap();
                    let fields = if three_column_settings {
                        vec![
                            Field::Int(i64::try_from(rowid).unwrap()),
                            Field::Text(key),
                            Field::Text(value),
                        ]
                    } else {
                        vec![Field::Text(key), Field::Text(value)]
                    };
                    (rowid, fields)
                })
                .collect()
        } else {
            Vec::new()
        };
        table_defs.push(TableData {
            name,
            sql,
            without_rowid: false,
            rows,
        });
    }
    sqlite_db_with_options(PAGE_SIZE, 0, &table_defs)
}

pub(crate) fn sqlite_db_with_tables(tables: &[TableData<'_>]) -> Vec<u8> {
    sqlite_db_with_options(PAGE_SIZE, 0, tables)
}

pub(crate) fn sqlite_db_with_options(
    page_size: usize,
    reserved_space: u8,
    tables: &[TableData<'_>],
) -> Vec<u8> {
    let usable = page_size - usize::from(reserved_space);
    let mut pages: Vec<Vec<u8>> = vec![vec![0_u8; page_size]];

    let mut master_records = Vec::new();
    for (idx, table) in tables.iter().enumerate() {
        let root_page = if table.rows.is_empty() {
            0_u32
        } else {
            build_table_pages(&mut pages, page_size, usable, table)
        };
        let rowid = u64::try_from(idx + 1).unwrap();
        let record = encode_record(&[
            Field::Text("table"),
            Field::Text(table.name),
            Field::Text(table.name),
            Field::Int(i64::from(root_page)),
            Field::Text(table.sql),
        ]);
        master_records.push((rowid, record));
    }

    let page_count = u32::try_from(pages.len()).unwrap();
    let header_page = &mut pages[0];
    header_page[..16].copy_from_slice(b"SQLite format 3\0");
    let raw_page_size = if page_size == 65_536 {
        1_u16
    } else {
        u16::try_from(page_size).unwrap()
    };
    header_page[16..18].copy_from_slice(&raw_page_size.to_be_bytes());
    header_page[18] = 1; // write version
    header_page[19] = 1; // read version
    header_page[20] = reserved_space;
    header_page[21] = 64; // max embedded payload fraction
    header_page[22] = 32; // min embedded payload fraction
    header_page[23] = 32; // leaf payload fraction
    header_page[28..32].copy_from_slice(&page_count.to_be_bytes());
    header_page[56..60].copy_from_slice(&1_u32.to_be_bytes()); // UTF-8 encoding
    write_leaf_page(header_page, 100, 0x0d, &master_records);

    let mut out = Vec::with_capacity(pages.len() * page_size);
    for page in pages {
        out.extend_from_slice(&page);
    }
    out
}

fn build_table_pages(
    pages: &mut Vec<Vec<u8>>,
    page_size: usize,
    usable: usize,
    table: &TableData<'_>,
) -> u32 {
    let page_type = if table.without_rowid { 0x0a } else { 0x0d };
    let max_inline = if table.without_rowid {
        ((usable - 12) * 64 / 255) - 23
    } else {
        usable - 35
    };
    let min_inline = ((usable - 12) * 32 / 255) - 23;
    let overflow_chunk = usable - 4;

    let mut leaf_pages = Vec::new();
    let mut current_cells: Vec<(Option<u64>, Vec<u8>)> = Vec::new();
    let mut current_used = 8usize;

    for (rowid, fields) in &table.rows {
        let payload = encode_record(fields);
        let cell = build_cell(
            pages,
            page_size,
            overflow_chunk,
            max_inline,
            min_inline,
            if table.without_rowid {
                None
            } else {
                Some(*rowid)
            },
            &payload,
        );
        let needed = cell.len() + 2;
        if !current_cells.is_empty() && current_used + needed > usable {
            let page_no = push_raw_leaf_page(pages, page_size, page_type, &current_cells);
            leaf_pages.push(page_no);
            current_cells.clear();
            current_used = 8;
        }
        current_used += needed;
        current_cells.push(((!table.without_rowid).then_some(*rowid), cell));
    }
    if !current_cells.is_empty() {
        let page_no = push_raw_leaf_page(pages, page_size, page_type, &current_cells);
        leaf_pages.push(page_no);
    }

    if leaf_pages.len() == 1 {
        return leaf_pages[0];
    }

    // Wrap multiple leaf pages under a single interior page.
    let mut interior = vec![0_u8; page_size];
    let interior_type = if table.without_rowid { 0x02 } else { 0x05 };
    let last_child = *leaf_pages.last().unwrap();
    let mut cursor = page_size;
    let mut ptrs = Vec::new();
    for (idx, child) in leaf_pages[..leaf_pages.len() - 1].iter().enumerate() {
        let mut cell = Vec::new();
        cell.extend_from_slice(&child.to_be_bytes());
        if table.without_rowid {
            let dummy = encode_record(&[Field::Int(i64::try_from(idx + 1).unwrap())]);
            encode_varint(u64::try_from(dummy.len()).unwrap(), &mut cell);
            cell.extend_from_slice(&dummy);
        } else {
            encode_varint(u64::try_from(idx + 1).unwrap(), &mut cell);
        }
        cursor -= cell.len();
        interior[cursor..cursor + cell.len()].copy_from_slice(&cell);
        ptrs.push(u16::try_from(cursor).unwrap());
    }
    interior[0] = interior_type;
    interior[3..5].copy_from_slice(&u16::try_from(ptrs.len()).unwrap().to_be_bytes());
    interior[5..7].copy_from_slice(&u16::try_from(cursor).unwrap().to_be_bytes());
    interior[8..12].copy_from_slice(&last_child.to_be_bytes());
    for (idx, ptr) in ptrs.iter().enumerate() {
        let at = 12 + idx * 2;
        interior[at..at + 2].copy_from_slice(&ptr.to_be_bytes());
    }
    pages.push(interior);
    u32::try_from(pages.len()).unwrap()
}

fn push_raw_leaf_page(
    pages: &mut Vec<Vec<u8>>,
    page_size: usize,
    page_type: u8,
    cells: &[(Option<u64>, Vec<u8>)],
) -> u32 {
    let mut page = vec![0_u8; page_size];
    let mut cursor = page_size;
    let mut pointers = Vec::with_capacity(cells.len());
    for (_, cell) in cells {
        cursor -= cell.len();
        page[cursor..cursor + cell.len()].copy_from_slice(cell);
        pointers.push(u16::try_from(cursor).unwrap());
    }
    page[0] = page_type;
    page[3..5].copy_from_slice(&u16::try_from(cells.len()).unwrap().to_be_bytes());
    let start_field = if cursor == 65_536 {
        0_u16
    } else {
        u16::try_from(cursor).unwrap()
    };
    page[5..7].copy_from_slice(&start_field.to_be_bytes());
    for (idx, ptr) in pointers.iter().enumerate() {
        let at = 8 + idx * 2;
        page[at..at + 2].copy_from_slice(&ptr.to_be_bytes());
    }
    pages.push(page);
    u32::try_from(pages.len()).unwrap()
}

fn build_cell(
    pages: &mut Vec<Vec<u8>>,
    page_size: usize,
    overflow_chunk: usize,
    max_inline: usize,
    min_inline: usize,
    rowid: Option<u64>,
    payload: &[u8],
) -> Vec<u8> {
    let mut cell = Vec::new();
    encode_varint(u64::try_from(payload.len()).unwrap(), &mut cell);
    if let Some(rowid) = rowid {
        encode_varint(rowid, &mut cell);
    }
    if payload.len() <= max_inline {
        cell.extend_from_slice(payload);
        return cell;
    }

    let remainder = (payload.len() - min_inline) % overflow_chunk;
    let candidate = min_inline + remainder;
    let inline_len = if candidate <= max_inline {
        candidate
    } else {
        min_inline
    };
    cell.extend_from_slice(&payload[..inline_len]);

    let rest = &payload[inline_len..];
    let chunks: Vec<&[u8]> = rest.chunks(overflow_chunk).collect();
    let mut next_page = 0_u32;
    for chunk in chunks.into_iter().rev() {
        let mut ov = vec![0_u8; page_size];
        ov[..4].copy_from_slice(&next_page.to_be_bytes());
        ov[4..4 + chunk.len()].copy_from_slice(chunk);
        pages.push(ov);
        next_page = u32::try_from(pages.len()).unwrap();
    }
    cell.extend_from_slice(&next_page.to_be_bytes());
    cell
}

pub(crate) fn zip_archive(entries: &[(&str, &[u8])], deflate: bool) -> Vec<u8> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let method = if deflate {
        CompressionMethod::Deflated
    } else {
        CompressionMethod::Stored
    };
    let options = SimpleFileOptions::default().compression_method(method);
    for (name, bytes) in entries {
        writer.start_file(*name, options).unwrap();
        writer.write_all(bytes).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

pub(crate) fn synthetic_modern_shapr() -> Vec<u8> {
    let db = sqlite_db(
        &[
            (
                "Settings",
                "CREATE TABLE Settings(RowID INTEGER PRIMARY KEY, SettingName TEXT, SettingValue BLOB)",
            ),
            (
                "BodyRevisionBlocks",
                "CREATE TABLE BodyRevisionBlocks(PartitionID INTEGER, ChunkIndex INTEGER, Block BLOB)",
            ),
            (
                "HistoryTreeNodes",
                "CREATE TABLE HistoryTreeNodes(NodeID INTEGER, Type INTEGER, Data BLOB)",
            ),
            (
                "SketchControllers",
                "CREATE TABLE SketchControllers(SketchID INTEGER PRIMARY KEY)",
            ),
        ],
        &[
            ("WorkspaceSchemaVersion", "270"),
            ("SchemaVersion", "308000"),
            ("HistoryVersion", "100"),
            ("Latest_ParasolidVersion", "38.1.207"),
            ("Latest_DCMVersion", "79.0.0"),
        ],
        true,
    );
    let metadata =
        br#"{"remoteID":"00000000-0000-0000-0000-000000000001","revisionID":7,"changeSeqNo":42}"#;
    zip_archive(&[("workspace", &db), (".metadata", metadata)], true)
}

fn write_leaf_page(
    page: &mut [u8],
    header_offset: usize,
    page_type: u8,
    records: &[(u64, Vec<u8>)],
) {
    let cell_count = u16::try_from(records.len()).unwrap();
    let mut cursor = page.len();
    let mut pointers = Vec::new();
    for (rowid, payload) in records {
        let mut cell = Vec::new();
        encode_varint(u64::try_from(payload.len()).unwrap(), &mut cell);
        encode_varint(*rowid, &mut cell);
        cell.extend_from_slice(payload);
        cursor -= cell.len();
        page[cursor..cursor + cell.len()].copy_from_slice(&cell);
        pointers.push(u16::try_from(cursor).unwrap());
    }
    page[header_offset] = page_type;
    page[header_offset + 1..header_offset + 3].copy_from_slice(&0_u16.to_be_bytes());
    page[header_offset + 3..header_offset + 5].copy_from_slice(&cell_count.to_be_bytes());
    let start_field = if cursor == 65_536 {
        0_u16
    } else {
        u16::try_from(cursor).unwrap()
    };
    page[header_offset + 5..header_offset + 7].copy_from_slice(&start_field.to_be_bytes());
    page[header_offset + 7] = 0;
    let ptr_base = header_offset + 8;
    for (idx, ptr) in pointers.iter().enumerate() {
        let at = ptr_base + idx * 2;
        page[at..at + 2].copy_from_slice(&ptr.to_be_bytes());
    }
}

fn encode_record(fields: &[Field<'_>]) -> Vec<u8> {
    let mut header = Vec::new();
    let mut body = Vec::new();
    for field in fields {
        match field {
            Field::Null => encode_varint(0, &mut header),
            Field::Int(0) => encode_varint(8, &mut header),
            Field::Int(1) => encode_varint(9, &mut header),
            Field::Int(value) => {
                encode_varint(6, &mut header);
                body.extend_from_slice(&value.to_be_bytes());
            }
            Field::Float(value) => {
                encode_varint(7, &mut header);
                body.extend_from_slice(&value.to_be_bytes());
            }
            Field::Text(text) => {
                let serial = u64::try_from(text.len()).unwrap() * 2 + 13;
                encode_varint(serial, &mut header);
                body.extend_from_slice(text.as_bytes());
            }
            Field::Blob(bytes) => {
                let serial = u64::try_from(bytes.len()).unwrap() * 2 + 12;
                encode_varint(serial, &mut header);
                body.extend_from_slice(bytes);
            }
        }
    }
    let mut size_len = 1_usize;
    loop {
        let total = header.len() + size_len;
        let mut encoded = Vec::new();
        encode_varint(u64::try_from(total).unwrap(), &mut encoded);
        if encoded.len() == size_len {
            encoded.extend_from_slice(&header);
            encoded.extend_from_slice(&body);
            return encoded;
        }
        size_len = encoded.len();
    }
}

fn encode_varint(mut value: u64, out: &mut Vec<u8>) {
    if value < 0x80 {
        out.push(u8::try_from(value).unwrap());
        return;
    }
    let mut buf = [0_u8; 9];
    let mut len = 0;
    while value > 0 {
        buf[len] = u8::try_from(value & 0x7f).unwrap();
        value >>= 7;
        len += 1;
    }
    for idx in (0..len).rev() {
        let byte = if idx == 0 { buf[idx] } else { buf[idx] | 0x80 };
        out.push(byte);
    }
}
