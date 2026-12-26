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

// ---------------------------------------------------------------------------
// T5: Whole-table admission, subtype depth, passthrough unknowns, Pass::Shells
//     forward-chain unknowns at exact retained-byte limit, withheld `bytes_in`
// ---------------------------------------------------------------------------

#[test]
fn t5_whole_table_admission_subtype_depth_passthrough_shells_and_withheld_bytes_in() {
    let bytes = vec![b'X'; 4096];

    // 1. SlotAdmissionTracker: empty, dangling ref in unretained record,
    //    unresolved slot, slot/index mismatch, duplicate bulletin Ambiguous.
    let mut tracker = SlotAdmissionTracker::new();
    assert_eq!(tracker.validate(), Err(SlotAdmissionError::EmptyTable));

    let p0 = point_rec(0, [0.0, 0.0, 0.0]);
    let unretained_dangling = rec_with_span(1, "unretained", vec![Token::Ref(999)], 0, 8);
    let table = SubtypeTable::from_records(&[p0.clone(), unretained_dangling.clone()]);
    tracker.apply_record_changes(&[upsert(&p0), upsert(&unretained_dangling)], &table);
    assert_eq!(
        tracker.validate(),
        Err(SlotAdmissionError::DanglingReferences { count: 1 })
    );

    // Removing the dangling record restores clean admission.
    tracker.apply_record_changes(&[AsmSlotChange::Remove { slot: 1 }], &table);
    assert_eq!(tracker.validate(), Ok(0));

    // Unresolved slot rejects admission.
    tracker.apply_record_changes(&[AsmSlotChange::Unresolved { slot: 2 }], &table);
    assert_eq!(
        tracker.validate(),
        Err(SlotAdmissionError::UnresolvedSlots { slots: vec![2] })
    );
    tracker.apply_record_changes(&[AsmSlotChange::Remove { slot: 2 }], &table);

    // Slot/index mismatch rejects admission.
    let mismatched = point_rec(77, [1.0, 2.0, 3.0]);
    tracker.apply_record_changes(
        &[AsmSlotChange::Upsert {
            slot: 5,
            record: SlotRecord::from_record(Arc::new(mismatched)),
        }],
        &table,
    );
    assert_eq!(
        tracker.validate(),
        Err(SlotAdmissionError::SlotIndexMismatch { slots: vec![5] })
    );
    tracker.apply_record_changes(&[AsmSlotChange::Remove { slot: 5 }], &table);

    // Duplicate bulletin ambiguity takes precedence.
    tracker.mark_ambiguous(0);
    assert_eq!(
        tracker.validate(),
        Err(SlotAdmissionError::Ambiguous { slots: vec![0] })
    );
    tracker.clear_ambiguous();
    assert_eq!(tracker.validate(), Ok(0));

    // 2. Live UNREACHED record exceeding subtype depth!
    let def0 = rec_with_span(
        10,
        "dummy",
        vec![
            Token::SubtypeOpen,
            Token::Ident("d0".into()),
            Token::SubtypeOpen,
            Token::Ident("ref".into()),
            Token::Long(1),
            Token::SubtypeClose,
            Token::SubtypeClose,
        ],
        0,
        8,
    );
    let def1 = rec_with_span(
        11,
        "dummy",
        vec![
            Token::SubtypeOpen,
            Token::Ident("d1".into()),
            Token::SubtypeOpen,
            Token::Ident("ref".into()),
            Token::Long(2),
            Token::SubtypeClose,
            Token::SubtypeClose,
        ],
        0,
        8,
    );
    let def2 = rec_with_span(
        12,
        "dummy",
        vec![
            Token::SubtypeOpen,
            Token::Ident("d2".into()),
            Token::SubtypeClose,
        ],
        0,
        8,
    );
    let unreached_ref = rec_with_span(
        13,
        "unreached_holder",
        vec![
            Token::SubtypeOpen,
            Token::Ident("ref".into()),
            Token::Long(0),
            Token::SubtypeClose,
        ],
        0,
        8,
    );
    let sub_recs = vec![p0.clone(), def0, def1, def2, unreached_ref];
    let sub_table = SubtypeTable::from_records(&sub_recs);
    let mut engine_sub = AsmIncrementalEngine::new(FORMAT, None);
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::default();
    policy.limits.max_recursion_depth = 2; // depth is 3 (def0 -> def1 -> def2)
    let tight_ctx = limited_ctx(&arena, &policy);
    let err = engine_sub
        .apply_step(
            &tight_ctx,
            &AsmStepInput {
                changes: upserts(&sub_recs),
                bulletin_duplicates: Vec::new(),
                bytes: &bytes,
                header: None,
                token_table: &sub_table,
                shared: None,
                stream: "t5",
                subtype_defs_mutated: false,
                force_whole_decode: None,
            },
            1,
        )
        .err()
        .expect("live unreached record exceeding subtype depth must refuse");
    assert!(
        matches!(err, AsmStepError::Codec(CodecError::ResourceLimit(_))),
        "expected ResourceLimit, got {err:?}"
    );

    // 3. Unreached TVertex invalid tol, unreached TEdge invalid tol, unreached FLAG_EMPTY_HEAD,
    //    AND ownerless shell + disconnected forward-chain shell (`Pass::Shells`)!
    let mut recs = two_face_records(true);
    // Unreached tvertex with invalid tolerance (0.0 is neither -1.0 nor > 0).
    recs.push(rec_with_span(
        30,
        "tvertex",
        vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            Token::Ref(-1),
            Token::Ref(18),
            Token::Double(0.0),
        ],
        100,
        12,
    ));
    // Unreached tedge with invalid tolerance (negative -2.0).
    recs.push(rec_with_span(
        31,
        "tedge",
        vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            Token::Ref(16),
            Token::Double(0.0),
            Token::Ref(17),
            Token::Double(1.0),
            Token::Ref(-1),
            Token::Ref(-1),
            Token::False,
            Token::Double(-2.0),
        ],
        120,
        14,
    ));
    // Unreached FLAG_EMPTY_HEAD record.
    recs.push(rec_with_span(32, "", vec![Token::Long(0)], 140, 10));
    // Ownerless shell (`ref_at(7) == -1`) -> `Pass::Shells` unknown!
    recs.push(shell_rec(33, -1, -1, -1, -1, -1));

    let mut engine = AsmIncrementalEngine::new(FORMAT, None);
    let out1 = run_step_and_assert_oracle(
        &mut engine,
        &recs,
        upserts(&recs),
        &bytes,
        None,
        "t5",
        "T5 initial passthrough + ownerless shell",
    );
    assert_eq!(out1.arenas().unknowns().len(), 4);
    assert_eq!(engine.unknowns().shell_unknown_count(), 1);
    assert_eq!(engine.unknowns().passthrough_count(), 3);

    // Now disconnect shell 2's forward `shell_faces` chain (chunk 5 -> -1) while
    // faces 3 and 4 STILL point to shell 2 (`ref_at(5) == 2`, so they remain `R_FACE`!).
    let disconnected_shell2 = shell_rec(2, -1, -1, -1, -1, 1);
    let mut recs_disc = recs.clone();
    recs_disc[2] = disconnected_shell2.clone();
    let out2 = run_step_and_assert_oracle(
        &mut engine,
        &recs_disc,
        vec![upsert(&disconnected_shell2)],
        &bytes,
        None,
        "t5",
        "T5 disconnected forward shell_faces chain",
    );
    assert_eq!(engine.unknowns().shell_unknown_count(), 2);
    assert_eq!(out2.arenas().unknowns().len(), 5);

    // Verify exact retained-byte limit enforcement on `Pass::Shells` + `Pass::Unknowns`:
    // Total retained bytes = 16 (shell 2) + 16 (shell 33) + 12 (tv 30) + 14 (te 31) + 10 (empty 32) = 68.
    let exact_bytes: u64 = 16 + 16 + 12 + 14 + 10;
    let table_disc = SubtypeTable::from_records(&recs_disc);
    {
        let arena_ok = DecodeArena::new();
        let mut pol_ok = DecodePolicy::default();
        pol_ok.limits.max_retained_bytes = exact_bytes;
        let ctx_ok = limited_ctx(&arena_ok, &pol_ok);
        let mut eng_ok = AsmIncrementalEngine::new(FORMAT, None);
        eng_ok
            .apply_step(
                &ctx_ok,
                &AsmStepInput {
                    changes: upserts(&recs_disc),
                    bulletin_duplicates: Vec::new(),
                    bytes: &bytes,
                    header: None,
                    token_table: &table_disc,
                    shared: None,
                    stream: "t5",
                    subtype_defs_mutated: false,
                    force_whole_decode: None,
                },
                1,
            )
            .expect("exact retained-byte limit must succeed");
    }
    {
        let arena_fail = DecodeArena::new();
        let mut pol_fail = DecodePolicy::default();
        pol_fail.limits.max_retained_bytes = exact_bytes - 1;
        let ctx_fail = limited_ctx(&arena_fail, &pol_fail);
        let mut eng_fail = AsmIncrementalEngine::new(FORMAT, None);
        let err = eng_fail
            .apply_step(
                &ctx_fail,
                &AsmStepInput {
                    changes: upserts(&recs_disc),
                    bulletin_duplicates: Vec::new(),
                    bytes: &bytes,
                    header: None,
                    token_table: &table_disc,
                    shared: None,
                    stream: "t5",
                    subtype_defs_mutated: false,
                    force_whole_decode: None,
                },
                1,
            )
            .err()
            .expect("1 byte below retained-byte limit must refuse");
        assert!(matches!(
            err,
            AsmStepError::Codec(CodecError::ResourceLimit(_))
        ));
    }

    // 4. Withheld face sets `shell.unstated = Some(Unstated::Members)` AND
    //    validates `bytes_in` even when `keep == false`!
    let mut recs_withheld = two_face_records(true);
    // Face 40 owned by shell 2 (`ref_at(5) == 2`) with NO surface (`ref_at(7) == -1`) -> withheld!
    let bad_face_valid_span = rec_with_span(
        40,
        "face",
        vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            Token::Ref(-1),
            Token::Ref(-1),
            Token::Ref(2),
            Token::Ref(-1),
            Token::Ref(-1),
            Token::False,
        ],
        0,
        8,
    );
    recs_withheld.push(bad_face_valid_span);
    let mut eng_w = AsmIncrementalEngine::new(FORMAT, None);
    let out_w = run_step_and_assert_oracle(
        &mut eng_w,
        &recs_withheld,
        upserts(&recs_withheld),
        &bytes,
        None,
        "t5-withheld",
        "T5 withheld face marks shell unstated",
    );
    assert_eq!(
        out_w.to_asm_brep_for_oracle().shells[0].unstated,
        Some(Unstated::Members)
    );

    // Out-of-bounds `bytes_in` on withheld record MUST fail even when `keep == false`!
    let bad_face_oob = rec_with_span(
        40,
        "face",
        vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            Token::Ref(-1),
            Token::Ref(-1),
            Token::Ref(2),
            Token::Ref(-1),
            Token::Ref(-1),
            Token::False,
        ],
        bytes.len() + 100,
        8,
    );
    let arena_oob = DecodeArena::new();
    let ctx_oob = default_ctx(&arena_oob);
    let table_oob = SubtypeTable::from_records(&recs_withheld);
    let err_oob = eng_w
        .apply_step(
            &ctx_oob,
            &AsmStepInput {
                changes: vec![upsert(&bad_face_oob)],
                bulletin_duplicates: Vec::new(),
                bytes: &bytes,
                header: None,
                token_table: &table_oob,
                shared: None,
                stream: "t5-oob",
                subtype_defs_mutated: false,
                force_whole_decode: None,
            },
            1,
        )
        .err()
        .expect("withheld out-of-bounds bytes_in must fail even with keep == false");
    assert!(matches!(
        err_oob,
        AsmStepError::Codec(CodecError::Malformed(_))
    ));
}

// ---------------------------------------------------------------------------
// T6: PcurveEncountered vs PcurveDecoded, last-use chart, point-only revision
//     altering PcurveRestate (full reverse dep!), in-domain vs outside-domain veto
// ---------------------------------------------------------------------------

#[test]
fn t6_pcurve_decoded_and_pcurve_restate_point_only_reverse_dep_and_veto() {
    let bytes = vec![b'X'; 4096];

    // Build a face on Z=0 plane with a tolerant coedge whose raw line pcurve covers
    // [0, 1] along u = t*10 -> (0..10, 0, 0) in mm (ASM cm -> mm * 10), while edge has
    // param range [0, 1] and vertices at (0,0,0) and (2,0,0) cm (i.e. 0..20 mm)!
    // Raw pcurve interval [0, 1] maps to (0,0,0)..(10,0,0) mm, missing vertex 2 at (20,0,0) mm.
    // Tolerant coedge stated interval is [0, 2] -> outside [0, 1], maps to (0,0,0)..(20,0,0) mm!
    // When vertex 2's Point moves from (2,0,0) to (1,0,0) cm (10 mm), raw [0, 1] NOW meets
    // both vertices so restatement reverts to raw [0, 1] without changing edge/coedge/pcurve!
    let base_records = |pt1_x_cm: f64, pcurve_rec: Record, extra_unranged_coedge: bool| {
        let mut recs = vec![
            body_rec(0, 1, 1, -1, -1),
            region_rec(1, -1, 2, 0),
            shell_rec(2, -1, -1, 3, -1, 1),
            face_rec(3, -1, -1, 4, 2, 10, false),
            loop_rec(4, -1, 5, 3),
            // Tolerant coedge 5 referencing pcurve 11 with stated interval [0.0, 2.0].
            tcoedge_rec(
                5,
                if extra_unranged_coedge { 6 } else { 5 },
                if extra_unranged_coedge { 6 } else { 5 },
                -1,
                7,
                false,
                4,
                11,
                [0.0, 2.0],
            ),
            edge_rec(7, 8, 0.0, 9, 1.0, 12, false, -1),
            vertex_rec(8, 13),
            vertex_rec(9, 14),
            plane_rec(10, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
            pcurve_rec,
            straight_rec(12, [0.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
            point_rec(13, [0.0, 0.0, 0.0]),
            point_rec(14, [pt1_x_cm, 0.0, 0.0]),
        ];
        if extra_unranged_coedge {
            // Ordinary coedge 6 on the same pcurve 11 whose edge has NO param range ->
            // let's use a second edge 15 with NO param range? Wait: `coedge_pcurve_interval`
            // falls back to `whole` when edge has no range, so parameter_range is still Some!
            // Instead, to get an emitted coedge with `parameter_range: None`, coedge 6 uses
            // a face whose SupportChart fails, OR easier: put coedge 6 on Face 20 whose surface
            // is a plane with degenerate zero normal so SupportChart returns None while pcurve 11
            // STILL succeeded on Face 3 -> Coedge 6 has `PcurveUse { parameter_range: None }`!
            recs.push(face_rec(20, -1, -1, 21, 2, 22, false));
            recs.push(loop_rec(21, -1, 6, 20));
            // Update coedge 5 to self-loop and put coedge 6 on loop 21!
            recs[5] = tcoedge_rec(5, 5, 5, -1, 7, false, 4, 11, [0.0, 2.0]);
            recs.push(coedge_rec(6, 6, 6, -1, 7, false, 21, 11));
            // Surface 22: degenerate cylinder/cone whose SupportChart is None!
            recs.push(rec_with_span(
                22,
                "cone",
                vec![
                    Token::Ref(-1),
                    Token::Long(-1),
                    Token::Ref(-1),
                    Token::Position([0.0, 0.0, 0.0]),
                    Token::Vector3([0.0, 0.0, 0.0]), // zero axis -> SupportChart None
                    Token::Vector3([0.0, 0.0, 0.0]),
                    Token::Double(1.0),
                ],
                0,
                8,
            ));
        }
        recs
    };

    // Step 1: Point 14 at x=2.0 cm (20 mm) -> raw [0, 1] fails, stated [0, 2] ACCEPTED (outside)!
    let pc_valid = inline_line_pcurve_rec(11, false, 0.0, 1.0, [0.0, 0.0], [1.0, 0.0]);
    let recs1 = base_records(2.0, pc_valid.clone(), false);
    let mut engine = AsmIncrementalEngine::new(FORMAT, None);
    let out1 = run_step_and_assert_oracle(
        &mut engine,
        &recs1,
        upserts(&recs1),
        &bytes,
        None,
        "t6",
        "T6 step 1 outside restatement accepted",
    );
    let brep1 = out1.to_asm_brep_for_oracle();
    assert_eq!(brep1.pcurves.len(), 1);
    let PcurveGeometry::Nurbs { nurbs } = &brep1.pcurves[0].geometry else {
        panic!("expected nurbs pcurve");
    };
    assert_eq!(nurbs.knots().as_slice(), &[0.0, 0.0, 2.0, 2.0]);
    assert_eq!(
        brep1.coedges[0].pcurves[0]
            .parameter_range
            .expect("restated range")
            .endpoints(),
        [0.0, 2.0]
    );

    // Step 2: POINT-ONLY revision moving Point 14 from x=2.0 cm to x=1.0 cm!
    // Must invalidate PcurveRestate via `Point -> Vertex -> Edge -> Coedge` and revert
    // pcurve 11 back to [0, 1] and coedge 5 back to [0, 1]!
    let pt14_moved = point_rec(14, [1.0, 0.0, 0.0]);
    let mut recs2 = recs1.clone();
    recs2[13] = pt14_moved.clone();
    let out2 = run_step_and_assert_oracle(
        &mut engine,
        &recs2,
        vec![upsert(&pt14_moved)],
        &bytes,
        None,
        "t6",
        "T6 step 2 point-only revision reverts PcurveRestate",
    );
    assert!(matches!(out2.plan(), AsmStepPlan::Incremental { .. }));
    let brep2 = out2.to_asm_brep_for_oracle();
    let PcurveGeometry::Nurbs { nurbs } = &brep2.pcurves[0].geometry else {
        panic!("expected nurbs pcurve");
    };
    assert_eq!(nurbs.knots().as_slice(), &[0.0, 0.0, 1.0, 1.0]);

    // Step 3: Move Point 14 back to x=2.0 cm AND add un-ranged coedge 6 on the same pcurve 11 ->
    // `whole_domain` VETOES outside-domain expansion!
    let recs3 = base_records(2.0, pc_valid.clone(), true);
    let mut eng3 = AsmIncrementalEngine::new(FORMAT, None);
    let out3 = run_step_and_assert_oracle(
        &mut eng3,
        &recs3,
        upserts(&recs3),
        &bytes,
        None,
        "t6-veto",
        "T6 whole_domain vetoes outside expansion",
    );
    let brep3 = out3.to_asm_brep_for_oracle();
    let PcurveGeometry::Nurbs { nurbs } = &brep3.pcurves[0].geometry else {
        panic!("expected nurbs pcurve");
    };
    assert_eq!(nurbs.knots().as_slice(), &[0.0, 0.0, 1.0, 1.0]);

    // Step 4: Same `whole_domain` coedge 6, but pcurve 11 spans [0, 3], edge held [0, 1],
    // point 14 at x=2.0 cm -> stated [0, 2] is IN-DOMAIN (`!outside`) so NOT vetoed!
    let pc_wide = inline_line_pcurve_rec(11, false, 0.0, 3.0, [0.0, 0.0], [3.0, 0.0]);
    let recs4 = base_records(2.0, pc_wide.clone(), true);
    let out4 = run_step_and_assert_oracle(
        &mut eng3,
        &recs4,
        vec![upsert(&pc_wide)],
        &bytes,
        None,
        "t6-veto",
        "T6 whole_domain allows in-domain correction",
    );
    let brep4 = out4.to_asm_brep_for_oracle();
    let ce5 = brep4
        .coedges
        .iter()
        .find(|c| c.id.as_str().ends_with("#5"))
        .expect("coedge 5");
    assert_eq!(
        ce5.pcurves[0]
            .parameter_range
            .expect("in-domain corrected range")
            .endpoints(),
        [0.0, 2.0]
    );

    // Step 5: Pcurve selector changes to invalid selector `3` -> `PcurveDecoded` drops to false,
    // invalidating coedge 5 so `Coedge.pcurves` becomes empty!
    let pc_invalid = rec_with_span(
        11,
        "pcurve",
        vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            Token::Long(3),
            Token::Ref(-1),
        ],
        0,
        8,
    );
    let mut recs5 = recs2.clone();
    recs5[10] = pc_invalid.clone();
    let out5 = run_step_and_assert_oracle(
        &mut engine,
        &recs5,
        vec![upsert(&pc_invalid)],
        &bytes,
        None,
        "t6",
        "T6 selector 1->3 drops PcurveDecoded",
    );
    let brep5 = out5.to_asm_brep_for_oracle();
    assert!(brep5.pcurves.is_empty());
    assert!(brep5.coedges[0].pcurves.is_empty());
}

// ---------------------------------------------------------------------------
// T7: 6-stage cacheless intcurve recovery & sticky R_UNDECODED_CARRIER
// ---------------------------------------------------------------------------

#[test]
fn t7_cacheless_intcurve_recovery_and_sticky_undecoded_carrier() {
    let bytes = vec![b'X'; 4096];

    // Two planes intersecting along X axis: Z=0 (slot 14) and Y=0 (slot 15).
    // Edge 11 connects (0,0,0) -> (10,0,0) cm (0..100 mm) with param range [0, 100],
    // referencing a cacheless `intcurve` (slot 13) with NO embedded cache ->
    // Stage 4 `exact_analytic_ssi` (plane-plane) recovers exact line NURBS!
    let empty_intcurve = rec_with_span(
        13,
        "intcurve",
        vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            Token::False,
            Token::SubtypeOpen,
            Token::Ident("exact_int_cur".into()),
            Token::SubtypeClose,
        ],
        64,
        24,
    );

    let mut recs = two_face_records(true);
    // Make face 4 lie on Y=0 plane so planes 14 (Z=0) and 15 (Y=0) intersect along X axis!
    recs[15] = plane_rec(15, [0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]);
    recs[13] = empty_intcurve.clone();
    recs[11] = edge_rec(11, 16, 0.0, 17, 100.0, 13, false, -1);

    let mut engine = AsmIncrementalEngine::new(FORMAT, None);
    let out1 = run_step_and_assert_oracle(
        &mut engine,
        &recs,
        upserts(&recs),
        &bytes,
        None,
        "t7",
        "T7 exact analytic SSI plane-plane recovery",
    );
    let brep1 = out1.to_asm_brep_for_oracle();
    assert!(
        brep1.curves.iter().any(|c| c.id.as_str().ends_with("#13")),
        "plane-plane SSI should recover curve #13"
    );
    assert!(brep1.unknowns.is_empty());

    // Now move plane 15 to Z=5 (parallel to plane 14 Z=0, NO intersection!) ->
    // recovery fails -> sets sticky `R_UNDECODED_CARRIER`, emitting intcurve #13 in unknowns
    // and edge #11 in `undecoded_procedural_curve_edges`!
    let parallel_plane = plane_rec(15, [0.0, 0.0, 5.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let mut recs2 = recs.clone();
    recs2[15] = parallel_plane.clone();
    let out2 = run_step_and_assert_oracle(
        &mut engine,
        &recs2,
        vec![upsert(&parallel_plane)],
        &bytes,
        None,
        "t7",
        "T7 failed recovery sets R_UNDECODED_CARRIER",
    );
    let brep2 = out2.to_asm_brep_for_oracle();
    assert_eq!(brep2.unknowns.len(), 1);
    assert_eq!(brep2.undecoded_procedural_curve_edges.len(), 1);

    // Restore intersecting plane 15 -> incremental update clears R_UNDECODED_CARRIER and recovers!
    let orig_plane15 = plane_rec(15, [0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]);
    let mut recs3 = recs2.clone();
    recs3[15] = orig_plane15.clone();
    let out3 = run_step_and_assert_oracle(
        &mut engine,
        &recs3,
        vec![upsert(&orig_plane15)],
        &bytes,
        None,
        "t7",
        "T7 plane edit re-recovers curve incrementally",
    );
    assert!(matches!(out3.plan(), AsmStepPlan::Incremental { .. }));
    assert!(out3.to_asm_brep_for_oracle().unknowns.is_empty());
}

// ---------------------------------------------------------------------------
// T8: Cross-face radial_next flip to self, subshell ancestor edit,
//     transform-only revision updating Body.transform
// ---------------------------------------------------------------------------

#[test]
fn t8_radial_next_subshell_ancestry_and_transform_only_edits() {
    let bytes = vec![b'X'; 4096];

    // Setup: two-face solid + subshell 25 under shell 2 + transform 26 on body 0.
    let mut recs = two_face_records(true);
    recs[0] = body_rec(0, 10, 1, 26, -1);
    // Add subshell 25 under shell 2, owning face 4!
    recs[2] = shell_rec(2, -1, 25, 3, -1, 1);
    recs[3] = face_rec(3, -1, -1, 5, 2, 14, false);
    recs[4] = face_rec(4, -1, -1, 6, 25, 15, true);
    recs.push(subshell_rec(25, 2, -1, -1, 4, -1));
    recs.push(transform_rec(26, 5.0, 1.0));
    // Add a second shell 27 on region 1 (initially empty -> unknown).
    recs.push(shell_rec(27, -1, -1, -1, -1, 1));
    recs[2] = shell_rec(2, 27, 25, 3, -1, 1);

    let mut engine = AsmIncrementalEngine::new(FORMAT, None);
    let out1 = run_step_and_assert_oracle(
        &mut engine,
        &recs,
        upserts(&recs),
        &bytes,
        None,
        "t8",
        "T8 initial state",
    );
    let brep1 = out1.to_asm_brep_for_oracle();
    assert!(brep1.bodies[0].transform.is_some());
    let ce7 = brep1
        .coedges
        .iter()
        .find(|c| c.id.as_str().ends_with("#7"))
        .expect("ce7");
    assert!(ce7.radial_next.as_str().ends_with("#9"));

    // 1. Transform-only edit: translate body 0 from tx=5.0 -> tx=12.0, then invalid scale 0.0!
    let tr_moved = transform_rec(26, 12.0, 1.0);
    let mut recs2 = recs.clone();
    recs2[22] = tr_moved.clone();
    let out2 = run_step_and_assert_oracle(
        &mut engine,
        &recs2,
        vec![upsert(&tr_moved)],
        &bytes,
        None,
        "t8",
        "T8 transform-only edit",
    );
    assert!(matches!(out2.plan(), AsmStepPlan::Incremental { .. }));
    assert_eq!(
        out2.to_asm_brep_for_oracle().bodies[0]
            .transform
            .expect("transform")
            .affine_rows()[0][3],
        120.0 // 12 cm -> 120 mm
    );

    let tr_bad = transform_rec(26, 12.0, 0.0); // invalid scale -> None
    let mut recs2b = recs2.clone();
    recs2b[22] = tr_bad.clone();
    let out2b = run_step_and_assert_oracle(
        &mut engine,
        &recs2b,
        vec![upsert(&tr_bad)],
        &bytes,
        None,
        "t8",
        "T8 transform valid->undecodable",
    );
    assert!(out2b.to_asm_brep_for_oracle().bodies[0].transform.is_none());

    // 2. Subshell ancestor edit: reparent subshell 25 from shell 2 -> shell 27!
    //    Descendant Face 4 record is UNCHANGED, yet Face 4's `Face.shell` MUST update to #27!
    let sub_moved = subshell_rec(25, 27, -1, -1, 4, -1);
    let sh2_no_sub = shell_rec(2, 27, -1, 3, -1, 1);
    let sh27_with_sub = shell_rec(27, -1, 25, -1, -1, 1);
    let mut recs3 = recs2b.clone();
    recs3[2] = sh2_no_sub.clone();
    recs3[21] = sub_moved.clone();
    recs3[23] = sh27_with_sub.clone();
    let out3 = run_step_and_assert_oracle(
        &mut engine,
        &recs3,
        vec![
            upsert(&sh2_no_sub),
            upsert(&sub_moved),
            upsert(&sh27_with_sub),
        ],
        &bytes,
        None,
        "t8",
        "T8 subshell ancestor edit updates descendant Face.shell",
    );
    let f4 = out3
        .to_asm_brep_for_oracle()
        .faces
        .into_iter()
        .find(|f| f.id.as_str().ends_with("#4"))
        .expect("face 4");
    assert!(f4.shell.as_str().ends_with("#27"));

    // 3. Cross-face `radial_next` flip to self: drop Face 4's surface (making Face 4
    //    and its coedges 9, 10 unreachable) -> Face 3's UNCHANGED coedge 7 MUST flip
    //    `radial_next` from #9 to #7 (self)!
    let f4_no_surf = face_rec(4, -1, -1, 6, 25, -1, true);
    let mut recs4 = recs3.clone();
    recs4[4] = f4_no_surf.clone();
    let out4 = run_step_and_assert_oracle(
        &mut engine,
        &recs4,
        vec![upsert(&f4_no_surf)],
        &bytes,
        None,
        "t8",
        "T8 partner face unreachable flips radial_next to self",
    );
    let ce7_after = out4
        .to_asm_brep_for_oracle()
        .coedges
        .into_iter()
        .find(|c| c.id.as_str().ends_with("#7"))
        .expect("ce7");
    assert_eq!(ce7_after.radial_next, ce7_after.id);
}

// ---------------------------------------------------------------------------
// T9 (pure ASM half): Coedge sense flip Solid <-> Sheet + loopless
//     double-sided sphere under Purpose::Unit (Solid) vs Purpose::State (Sheet)
// ---------------------------------------------------------------------------

#[test]
fn t9_coedge_sense_flip_and_loopless_double_sided_sphere_purpose_unit_vs_state() {
    let bytes = vec![b'X'; 4096];

    // 1. Coedge sense flip: Solid -> Sheet -> Solid.
    let recs_solid = two_face_records(true);
    let mut engine = AsmIncrementalEngine::new(FORMAT, None);
    let out1 = run_step_and_assert_oracle(
        &mut engine,
        &recs_solid,
        upserts(&recs_solid),
        &bytes,
        None,
        "t9",
        "T9 initial solid",
    );
    assert_eq!(
        out1.to_asm_brep_for_oracle().bodies[0].kind,
        BodyKind::Solid
    );

    let ce9_flipped = coedge_rec(9, 10, 10, 7, 11, false, 6, -1);
    let mut recs_sheet = recs_solid.clone();
    recs_sheet[9] = ce9_flipped.clone();
    let out2 = run_step_and_assert_oracle(
        &mut engine,
        &recs_sheet,
        vec![upsert(&ce9_flipped)],
        &bytes,
        None,
        "t9",
        "T9 coedge sense flip Solid -> Sheet",
    );
    assert_eq!(
        out2.to_asm_brep_for_oracle().bodies[0].kind,
        BodyKind::Sheet
    );

    let ce9_restored = coedge_rec(9, 10, 10, 7, 11, true, 6, -1);
    let out3 = run_step_and_assert_oracle(
        &mut engine,
        &recs_solid,
        vec![upsert(&ce9_restored)],
        &bytes,
        None,
        "t9",
        "T9 coedge sense flip Sheet -> Solid",
    );
    assert_eq!(
        out3.to_asm_brep_for_oracle().bodies[0].kind,
        BodyKind::Solid
    );

    // 2. Loopless double-sided sphere (`double_sided = false` constantly in Purpose::Unit,
    //    including StepPlan::DecodeWhole; `Sheet` ONLY under Purpose::State fallback!).
    let sphere_recs = vec![
        body_rec(0, 1, 1, -1, -1),
        region_rec(1, -1, 2, 0),
        shell_rec(2, -1, -1, 3, -1, 1),
        double_sided_face_rec(3, 2, 4),
        sphere_rec(4, [0.0, 0.0, 0.0], 5.0),
    ];
    let table = SubtypeTable::from_records(&sphere_recs);
    let mut eng_sphere = AsmIncrementalEngine::new(FORMAT, None);
    let out_inc = run_step_and_assert_oracle(
        &mut eng_sphere,
        &sphere_recs,
        upserts(&sphere_recs),
        &bytes,
        None,
        "t9-sphere",
        "T9 loopless double-sided sphere Purpose::Unit",
    );
    assert_eq!(
        out_inc.to_asm_brep_for_oracle().bodies[0].kind,
        BodyKind::Solid
    );

    // Forced `DecodeWhole` MUST also stay `BodyKind::Solid`!
    let arena = DecodeArena::new();
    let ctx = default_ctx(&arena);
    let out_whole = eng_sphere
        .apply_step(
            &ctx,
            &AsmStepInput {
                changes: vec![upsert(&sphere_recs[3])],
                bulletin_duplicates: Vec::new(),
                bytes: &bytes,
                header: None,
                token_table: &table,
                shared: None,
                stream: "t9-sphere",
                subtype_defs_mutated: false,
                force_whole_decode: Some(WholeDecodeReason::DirtyRatioExceeded),
            },
            1,
        )
        .expect("whole unit decode");
    assert_eq!(
        out_whole.to_asm_brep_for_oracle().bodies[0].kind,
        BodyKind::Solid
    );

    // `decode_whole_unit_local` -> `Solid`; `decode_whole_state_local` -> `Sheet`!
    let unit_local = decode_whole_unit_local(
        &ctx,
        &sphere_recs,
        &bytes,
        (None, &table),
        None,
        "t9",
        FORMAT,
    )
    .expect("unit local");
    assert_eq!(unit_local.as_brep().bodies[0].kind, BodyKind::Solid);

    let state_local = decode_whole_state_local(
        &ctx,
        &sphere_recs,
        &bytes,
        (None, &table),
        None,
        "t9",
        FORMAT,
    )
    .expect("state local");
    assert_eq!(state_local.as_brep().bodies[0].kind, BodyKind::Sheet);
}

// ---------------------------------------------------------------------------
// T10: Attribute-only Body/Face name & color edits, converging host chain
//      first-claim transfer without DecodeWhole, & BrepIdScope local refs
// ---------------------------------------------------------------------------

mod part2;
