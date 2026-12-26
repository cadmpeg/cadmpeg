// SPDX-License-Identifier: Apache-2.0
//! Torture & shadow-oracle test suite (`T5–T12`, `T21`, `T22`, `T24`) comparing
//! [`AsmIncrementalEngine`] directly against baseline `decode_graph_with_workers`.

use std::sync::Arc;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::AttributeValue;
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::topology::{BodyKind, Unstated};

use super::*;
use crate::brep::{decode_graph_with_workers, AsmBrep, Purpose};
use crate::ids::{BrepIdScope, IdFormat};
use crate::kernel_header::KernelHeader;
use crate::nurbs::toks::SubtypeTable;
use crate::sab::{Record, Token};
use crate::test_support::sab::record as mk_rec;

const FORMAT: IdFormat = crate::asm_format!("f3d");

fn default_ctx(arena: &DecodeArena) -> DecodeContext<'_> {
    let policy = DecodePolicy::default();
    DecodeContext::from_root_bytes(&[], arena, &policy)
        .expect("default ctx")
        .0
}

fn limited_ctx<'a>(arena: &'a DecodeArena, policy: &DecodePolicy) -> DecodeContext<'a> {
    DecodeContext::from_root_bytes(&[], arena, policy)
        .expect("limited ctx")
        .0
}

fn rec_with_span(
    index: usize,
    name: &str,
    tokens: Vec<Token>,
    offset: usize,
    len: usize,
) -> Record {
    let mut r = mk_rec(index, name, tokens);
    r.offset = offset;
    r.len = len;
    r
}

fn upsert(r: &Record) -> AsmSlotChange {
    AsmSlotChange::Upsert {
        slot: i64::try_from(r.index).expect("slot fits i64"),
        record: SlotRecord::from_record(Arc::new(r.clone())),
    }
}

fn upserts(records: &[Record]) -> Vec<AsmSlotChange> {
    records.iter().map(upsert).collect()
}

fn baseline_unit(
    ctx: &DecodeContext<'_>,
    records: &[Record],
    bytes: &[u8],
    header: Option<&KernelHeader>,
    table: &SubtypeTable,
    stream: &str,
) -> Result<AsmBrep, CodecError> {
    let mut out = decode_graph_with_workers(
        ctx,
        records,
        (header, table),
        stream,
        FORMAT,
        Purpose::Unit(bytes),
        (None, 1),
    )?;
    out.order = None;
    Ok(out)
}

fn assert_asm_brep_eq(actual: &AsmBrep, expected: &AsmBrep, label: &str) {
    let a = cadmpeg_core::serde_erase::json::to_value(actual).expect("serialize actual");
    let e = cadmpeg_core::serde_erase::json::to_value(expected).expect("serialize expected");
    assert_eq!(a, e, "{label}: serialized AsmBrep mismatch");
    assert_eq!(
        actual.unbounded_faces, expected.unbounded_faces,
        "{label}: unbounded_faces mismatch"
    );
    assert_eq!(
        actual.undecoded_procedural_curve_edges, expected.undecoded_procedural_curve_edges,
        "{label}: undecoded_procedural_curve_edges mismatch"
    );
    assert_eq!(
        actual.approximated_procedural_curve_edges, expected.approximated_procedural_curve_edges,
        "{label}: approximated_procedural_curve_edges mismatch"
    );
    assert_eq!(
        actual.chain_order.body_regions, expected.chain_order.body_regions,
        "{label}: chain_order.body_regions mismatch"
    );
    assert_eq!(
        actual.chain_order.shell_faces, expected.chain_order.shell_faces,
        "{label}: chain_order.shell_faces mismatch"
    );
}

fn run_step_and_assert_oracle(
    engine: &mut AsmIncrementalEngine,
    all_live_records: &[Record],
    changes: Vec<AsmSlotChange>,
    bytes: &[u8],
    header: Option<&KernelHeader>,
    stream: &str,
    label: &str,
) -> AsmStepOutput {
    let mut sorted = all_live_records.to_vec();
    sorted.sort_by_key(|r| r.index);
    let table = SubtypeTable::from_records(&sorted);
    let arena_inc = DecodeArena::new();
    let ctx_inc = default_ctx(&arena_inc);
    let input = AsmStepInput {
        changes,
        bulletin_duplicates: Vec::new(),
        bytes,
        header,
        token_table: &table,
        shared: None,
        stream,
        subtype_defs_mutated: false,
        force_whole_decode: None,
    };
    let output = engine
        .apply_step(&ctx_inc, &input, 1)
        .unwrap_or_else(|err| panic!("{label}: incremental step failed: {err}"));

    let arena_base = DecodeArena::new();
    let ctx_base = default_ctx(&arena_base);
    let expected = baseline_unit(&ctx_base, &sorted, bytes, header, &table, stream)
        .unwrap_or_else(|err| panic!("{label}: baseline failed: {err}"));
    let actual = output.to_asm_brep_for_oracle();
    assert_asm_brep_eq(&actual, &expected, label);
    output
}

// ---------------------------------------------------------------------------
// Synthetic SAB record builders for clean, self-contained fixtures
// ---------------------------------------------------------------------------

fn body_rec(idx: usize, key: i64, region: i64, transform: i64, attr: i64) -> Record {
    rec_with_span(
        idx,
        "body",
        vec![
            Token::Ref(attr),
            Token::Long(key),
            Token::Ref(-1),
            Token::Ref(region),
            Token::Ref(-1),
            Token::Ref(transform),
        ],
        0,
        8,
    )
}

fn region_rec(idx: usize, next_reg: i64, shell: i64, body: i64) -> Record {
    rec_with_span(
        idx,
        "lump",
        vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            Token::Ref(next_reg),
            Token::Ref(shell),
            Token::Ref(body),
        ],
        0,
        8,
    )
}

fn shell_rec(idx: usize, next_sh: i64, subshell: i64, face: i64, wire: i64, region: i64) -> Record {
    rec_with_span(
        idx,
        "shell",
        vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            Token::Ref(next_sh),
            Token::Ref(subshell),
            Token::Ref(face),
            Token::Ref(wire),
            Token::Ref(region),
        ],
        idx * 16,
        16,
    )
}

fn subshell_rec(idx: usize, parent: i64, next: i64, child: i64, face: i64, wire: i64) -> Record {
    rec_with_span(
        idx,
        "subshell",
        vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            Token::Ref(parent),
            Token::Ref(next),
            Token::Ref(child),
            Token::Ref(face),
            Token::Ref(wire),
        ],
        0,
        8,
    )
}

fn face_rec(
    idx: usize,
    attr: i64,
    next_face: i64,
    first_loop: i64,
    owner: i64,
    surface: i64,
    reversed: bool,
) -> Record {
    rec_with_span(
        idx,
        "face",
        vec![
            Token::Ref(attr),
            Token::Long(-1),
            Token::Ref(-1),
            Token::Ref(next_face),
            Token::Ref(first_loop),
            Token::Ref(owner),
            Token::Ref(-1),
            Token::Ref(surface),
            if reversed { Token::True } else { Token::False },
            Token::False,
            Token::False,
        ],
        0,
        8,
    )
}

fn double_sided_face_rec(idx: usize, owner: i64, surface: i64) -> Record {
    rec_with_span(
        idx,
        "face",
        vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            Token::Ref(-1),
            Token::Ref(-1),
            Token::Ref(owner),
            Token::Ref(-1),
            Token::Ref(surface),
            Token::False,
            Token::True,
            Token::True,
        ],
        0,
        8,
    )
}

fn loop_rec(idx: usize, next_loop: i64, first_coedge: i64, face: i64) -> Record {
    rec_with_span(
        idx,
        "loop",
        vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            Token::Ref(next_loop),
            Token::Ref(first_coedge),
            Token::Ref(face),
        ],
        0,
        8,
    )
}

#[allow(clippy::too_many_arguments)]
fn coedge_rec(
    idx: usize,
    next: i64,
    prev: i64,
    partner: i64,
    edge: i64,
    reversed: bool,
    owner_loop: i64,
    pcurve: i64,
) -> Record {
    rec_with_span(
        idx,
        "coedge",
        vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            Token::Ref(next),
            Token::Ref(prev),
            Token::Ref(partner),
            Token::Ref(edge),
            if reversed { Token::True } else { Token::False },
            Token::Ref(owner_loop),
            Token::Ref(pcurve),
        ],
        0,
        8,
    )
}

#[allow(clippy::too_many_arguments)]
fn tcoedge_rec(
    idx: usize,
    next: i64,
    prev: i64,
    partner: i64,
    edge: i64,
    reversed: bool,
    owner_loop: i64,
    pcurve: i64,
    interval: [f64; 2],
) -> Record {
    rec_with_span(
        idx,
        "tcoedge",
        vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            Token::Ref(next),
            Token::Ref(prev),
            Token::Ref(partner),
            Token::Ref(edge),
            if reversed { Token::True } else { Token::False },
            Token::Ref(owner_loop),
            Token::Ref(pcurve),
            Token::Double(interval[0]),
            Token::Double(interval[1]),
        ],
        0,
        8,
    )
}

#[allow(clippy::too_many_arguments)]
fn edge_rec(
    idx: usize,
    start_v: i64,
    t0: f64,
    end_v: i64,
    t1: f64,
    curve: i64,
    reversed: bool,
    attr: i64,
) -> Record {
    rec_with_span(
        idx,
        "edge",
        vec![
            Token::Ref(attr),
            Token::Long(-1),
            Token::Ref(-1),
            Token::Ref(start_v),
            Token::Double(t0),
            Token::Ref(end_v),
            Token::Double(t1),
            Token::Ref(-1),
            Token::Ref(curve),
            if reversed { Token::True } else { Token::False },
        ],
        0,
        8,
    )
}

fn vertex_rec(idx: usize, point: i64) -> Record {
    rec_with_span(
        idx,
        "vertex",
        vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            Token::Ref(-1),
            Token::Ref(point),
        ],
        0,
        8,
    )
}

fn point_rec(idx: usize, pos: [f64; 3]) -> Record {
    rec_with_span(
        idx,
        "point",
        vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            Token::Position(pos),
        ],
        0,
        8,
    )
}

fn plane_rec(idx: usize, origin: [f64; 3], normal: [f64; 3], u_dir: [f64; 3]) -> Record {
    rec_with_span(
        idx,
        "plane",
        vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            Token::Position(origin),
            Token::Vector3(normal),
            Token::Vector3(u_dir),
            Token::False,
        ],
        0,
        8,
    )
}

fn sphere_rec(idx: usize, center: [f64; 3], radius: f64) -> Record {
    rec_with_span(
        idx,
        "sphere",
        vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            Token::Position(center),
            Token::Double(radius),
            Token::Vector3([1.0, 0.0, 0.0]),
            Token::Vector3([0.0, 0.0, 1.0]),
            Token::False,
        ],
        0,
        8,
    )
}

fn straight_rec(idx: usize, origin: [f64; 3], dir: [f64; 3]) -> Record {
    rec_with_span(
        idx,
        "straight",
        vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            Token::Position(origin),
            Token::Vector3(dir),
            Token::Double(1.0),
        ],
        0,
        8,
    )
}

fn transform_rec(idx: usize, tx: f64, scale: f64) -> Record {
    rec_with_span(
        idx,
        "transform",
        vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            Token::Vector3([1.0, 0.0, 0.0]),
            Token::Vector3([0.0, 1.0, 0.0]),
            Token::Vector3([0.0, 0.0, 1.0]),
            Token::Position([tx, 0.0, 0.0]),
            Token::Double(scale),
            Token::False,
            Token::False,
            Token::False,
        ],
        0,
        8,
    )
}

fn name_attrib_rec(idx: usize, next: i64, owner: i64, text: &str) -> Record {
    rec_with_span(
        idx,
        "string_attrib-name_attrib-gen-attrib",
        vec![
            Token::Ref(-1),
            Token::Long(0),
            Token::Ref(next),
            Token::Ref(-1),
            Token::Ref(owner),
            Token::Str("name".into()),
            Token::Str(text.into()),
        ],
        0,
        8,
    )
}

fn color_attrib_rec(idx: usize, next: i64, owner: i64, rgb: [f64; 3]) -> Record {
    rec_with_span(
        idx,
        "rgb_color-st-attrib",
        vec![
            Token::Ref(-1),
            Token::Long(0),
            Token::Ref(next),
            Token::Ref(-1),
            Token::Ref(owner),
            Token::Double(rgb[0]),
            Token::Double(rgb[1]),
            Token::Double(rgb[2]),
        ],
        0,
        8,
    )
}

fn custom_attrib_rec(idx: usize, next: i64, owner: i64, ref_val: i64) -> Record {
    rec_with_span(
        idx,
        "tag-attrib",
        vec![
            Token::Ref(-1),
            Token::Long(0),
            Token::Ref(next),
            Token::Ref(-1),
            Token::Ref(owner),
            Token::Ref(ref_val),
        ],
        0,
        8,
    )
}

/// Inline explicit degree-1 line pcurve along `(u0,v0) -> (u1,v1)` over knot span `[k0, k1]`.
fn inline_line_pcurve_rec(
    idx: usize,
    wrapper_reversed: bool,
    k0: f64,
    k1: f64,
    p0: [f64; 2],
    p1: [f64; 2],
) -> Record {
    rec_with_span(
        idx,
        "pcurve",
        vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            Token::Long(0),
            if wrapper_reversed {
                Token::True
            } else {
                Token::False
            },
            Token::SubtypeOpen,
            Token::Ident("exp_par_cur".into()),
            Token::Ident("nubs".into()),
            Token::Long(1), // degree
            Token::Enum(0), // open
            Token::Long(2), // distinct knots
            Token::Double(k0),
            Token::Long(1),
            Token::Double(k1),
            Token::Long(1),
            Token::Double(p0[0]),
            Token::Double(p0[1]),
            Token::Double(p1[0]),
            Token::Double(p1[1]),
            Token::SubtypeClose,
        ],
        0,
        8,
    )
}

fn wire_rec(idx: usize, next_wire: i64, first_coedge: i64, owner: i64, free_vertex: i64) -> Record {
    rec_with_span(
        idx,
        "wire",
        vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            Token::Ref(next_wire),
            Token::Ref(first_coedge),
            Token::Ref(owner),
            Token::Ref(free_vertex),
            Token::False,
        ],
        0,
        8,
    )
}

/// Minimal 2-face closed bi-gon solid (two faces on parallel planes sharing 2 edges
/// with opposite coedge senses -> `BodyKind::Solid` when opposite, `Sheet` when same).
fn two_face_records(ce2_reversed: bool) -> Vec<Record> {
    vec![
        body_rec(0, 10, 1, -1, -1),
        region_rec(1, -1, 2, 0),
        shell_rec(2, -1, -1, 3, -1, 1),
        face_rec(3, -1, 4, 5, 2, 14, false),
        face_rec(4, -1, -1, 6, 2, 15, true),
        loop_rec(5, -1, 7, 3),
        loop_rec(6, -1, 9, 4),
        coedge_rec(7, 8, 8, 9, 11, false, 5, -1),
        coedge_rec(8, 7, 7, 10, 12, false, 5, -1),
        coedge_rec(9, 10, 10, 7, 11, ce2_reversed, 6, -1),
        coedge_rec(10, 9, 9, 8, 12, true, 6, -1),
        edge_rec(11, 16, 0.0, 17, 10.0, 13, false, -1),
        edge_rec(12, 17, 0.0, 16, 10.0, 20, false, -1),
        straight_rec(13, [0.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
        plane_rec(14, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        plane_rec(15, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        vertex_rec(16, 18),
        vertex_rec(17, 19),
        point_rec(18, [0.0, 0.0, 0.0]),
        point_rec(19, [10.0, 0.0, 0.0]),
        straight_rec(20, [10.0, 0.0, 0.0], [-1.0, 0.0, 0.0]),
    ]
}

mod regressions;
mod torture;
