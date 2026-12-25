// SPDX-License-Identifier: Apache-2.0
//! Synthetic `.shapr` archive and `SQLite` 3 database builders for tests.

use std::io::{Cursor, Write};

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

const PAGE_SIZE: usize = 4096;

/// Builds a minimal valid `SQLite` 3 database with `sqlite_master` on page 1 and
/// an optional `Settings` table on page 2.
pub(crate) fn sqlite_db(
    tables: &[(&str, &str)],
    settings: &[(&str, &str)],
    three_column_settings: bool,
) -> Vec<u8> {
    let has_settings = tables.iter().any(|(name, _)| *name == "Settings");
    let page_count: u32 = if has_settings { 2 } else { 1 };
    let mut db = vec![0_u8; PAGE_SIZE * usize::try_from(page_count).unwrap()];

    // SQLite 3 database header (bytes 0..100).
    db[..16].copy_from_slice(b"SQLite format 3\0");
    db[16..18].copy_from_slice(&u16::try_from(PAGE_SIZE).unwrap().to_be_bytes());
    db[18] = 1; // write version
    db[19] = 1; // read version
    db[20] = 0; // reserved space
    db[21] = 64; // max embedded payload fraction
    db[22] = 32; // min embedded payload fraction
    db[23] = 32; // leaf payload fraction
    db[28..32].copy_from_slice(&page_count.to_be_bytes());
    db[56..60].copy_from_slice(&1_u32.to_be_bytes()); // UTF-8 encoding

    // Populate sqlite_master on page 1 (offset 100).
    let mut master_records = Vec::new();
    for (idx, (name, sql)) in tables.iter().enumerate() {
        let root_page: i64 = if *name == "Settings" { 2 } else { 0 };
        let rowid = u64::try_from(idx + 1).unwrap();
        let record = encode_record(&[
            Field::Text("table"),
            Field::Text(name),
            Field::Text(name),
            Field::Int(root_page),
            Field::Text(sql),
        ]);
        master_records.push((rowid, record));
    }
    write_leaf_page(&mut db[..PAGE_SIZE], 100, &master_records);

    // Populate Settings on page 2 when present.
    if has_settings {
        let mut settings_records = Vec::new();
        for (idx, (key, value)) in settings.iter().enumerate() {
            let rowid = u64::try_from(idx + 1).unwrap();
            let record = if three_column_settings {
                encode_record(&[
                    Field::Int(i64::try_from(rowid).unwrap()),
                    Field::Text(key),
                    Field::Text(value),
                ])
            } else {
                encode_record(&[Field::Text(key), Field::Text(value)])
            };
            settings_records.push((rowid, record));
        }
        write_leaf_page(&mut db[PAGE_SIZE..PAGE_SIZE * 2], 0, &settings_records);
    }

    db
}

/// Builds a ZIP archive with the given `(name, bytes)` entries using Deflate or Stored.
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

/// Builds a synthetic modern `.shapr` archive with `workspace` and `.metadata`.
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

enum Field<'a> {
    Int(i64),
    Text(&'a str),
}

fn write_leaf_page(page: &mut [u8], header_offset: usize, records: &[(u64, Vec<u8>)]) {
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
    page[header_offset] = 0x0d; // leaf table B-tree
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
            Field::Int(0) => encode_varint(8, &mut header),
            Field::Int(1) => encode_varint(9, &mut header),
            Field::Int(value) => {
                encode_varint(6, &mut header);
                body.extend_from_slice(&value.to_be_bytes());
            }
            Field::Text(text) => {
                let serial = u64::try_from(text.len()).unwrap() * 2 + 13;
                encode_varint(serial, &mut header);
                body.extend_from_slice(text.as_bytes());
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
