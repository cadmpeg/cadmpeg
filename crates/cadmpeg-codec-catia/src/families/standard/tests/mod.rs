//! Behavioral tests for the standard spine parsers.

use crate::families::standard::fbb::{
    parse_edge_tables, parse_trim_chain, parse_vertex_table, rows_cover_trims,
    selected_standard_run, EdgeTables,
};
use crate::families::standard::topology::TrimRecord;
use crate::families::standard::trim_packet::{chain_budget, trim_record};

/// The trim packet at the start of `bytes` and the first byte after it.
fn trim_record_at(bytes: &[u8], width: usize) -> Option<(TrimRecord, usize)> {
    trim_record(bytes, 0, width, false, &chain_budget(bytes.len()))
}

/// The counted parts of one spine.
struct Spine {
    tables: EdgeTables,
    trims: Vec<TrimRecord>,
    vertices: usize,
    /// Whether the edge rows cover each trim boundary once.
    covered: bool,
}

impl Spine {
    fn read(bytes: &[u8]) -> Option<Self> {
        crate::test_support::with_service_context(|ctx| {
            let run = selected_standard_run(ctx, bytes).expect("bounded run selection")?;
            let tables = parse_edge_tables(bytes, run.after_faces())?;
            let vertices = parse_vertex_table(bytes, tables.vertex_table)?.len();
            let trims = parse_trim_chain(
                bytes,
                run.face_start(),
                run.face_count(),
                tables.handle_width,
            )?;
            let covered = rows_cover_trims(ctx, &tables.rows, &trims).expect("bounded coverage");
            Some(Self {
                tables,
                trims,
                vertices,
                covered,
            })
        })
    }
}

fn triangle_packet(handles: [u16; 3]) -> Vec<u8> {
    let mut bytes = vec![0x01, 0x41, 0x01, 0xff, 0x03, 0x00, 0x00, 0x00];
    for handle in handles {
        bytes.extend_from_slice(&handle.to_be_bytes());
    }
    bytes
}

mod edge_tables;
mod record_decoders;
mod strict_roster;
mod surface_roster;
mod trim;
