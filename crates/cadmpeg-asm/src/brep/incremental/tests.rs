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
    let a = serde_json::to_value(actual).expect("serialize actual");
    let e = serde_json::to_value(expected).expect("serialize expected");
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

#[test]
fn t10_attribute_edits_converging_first_claim_and_scoped_local_attr_refs() {
    let bytes = vec![b'X'; 4096];

    // Face 3 -> A30 -> C32; Face 4 -> B31 -> C32 (converging tail C32!)
    // Body 0 -> Name33 -> Color34
    // Face 3 also gets Name35 -> Color36 via chain!
    let mut recs = two_face_records(true);
    recs[0] = body_rec(0, 10, 1, -1, 33);
    recs[3] = face_rec(3, 30, 4, 5, 2, 14, false);
    recs[4] = face_rec(4, 31, -1, 6, 2, 15, true);
    recs.push(custom_attrib_rec(30, 32, 3, 14));
    recs.push(custom_attrib_rec(31, 32, 4, 15));
    recs.push(custom_attrib_rec(32, -1, -1, 11)); // shared tail!
    recs.push(name_attrib_rec(33, 34, 0, "BodyAlpha"));
    recs.push(color_attrib_rec(34, -1, 0, [1.0, 0.0, 0.0]));

    let mut engine = AsmIncrementalEngine::new(FORMAT, None);
    let out1 = run_step_and_assert_oracle(
        &mut engine,
        &recs,
        upserts(&recs),
        &bytes,
        None,
        "t10",
        "T10 initial converging chains",
    );
    let brep1 = out1.to_asm_brep_for_oracle();
    assert_eq!(brep1.bodies[0].name.as_deref(), Some("BodyAlpha"));
    let attr32 = brep1
        .attributes
        .iter()
        .find(|a| a.id.as_str().ends_with("#32"))
        .expect("attr 32");
    assert!(
        matches!(&attr32.target.entity, cadmpeg_ir::attributes::AttributeTarget::Face(id) if id.as_str().ends_with("#3")),
        "Face 3 claims #32 first"
    );

    // 1. Attribute-only edit: rename BodyAlpha -> BodyBeta and recolor red -> green!
    let name_beta = name_attrib_rec(33, 34, 0, "BodyBeta");
    let color_green = color_attrib_rec(34, -1, 0, [0.0, 1.0, 0.0]);
    let mut recs2 = recs.clone();
    recs2[24] = name_beta.clone();
    recs2[25] = color_green.clone();
    let out2 = run_step_and_assert_oracle(
        &mut engine,
        &recs2,
        vec![upsert(&name_beta), upsert(&color_green)],
        &bytes,
        None,
        "t10",
        "T10 attribute-only Body name & color edit",
    );
    assert!(matches!(out2.plan(), AsmStepPlan::Incremental { .. }));
    assert_eq!(
        out2.to_asm_brep_for_oracle().bodies[0].name.as_deref(),
        Some("BodyBeta")
    );

    // 2. Converging chain first-claim transfer: break A30 -> C32 link (A30.next = -1)
    //    so C32 transfers from Face 3 to Face 4 WITHOUT DecodeWhole!
    let a30_detached = custom_attrib_rec(30, -1, 3, 14);
    let mut recs3 = recs2.clone();
    recs3[21] = a30_detached.clone();
    let out3 = run_step_and_assert_oracle(
        &mut engine,
        &recs3,
        vec![upsert(&a30_detached)],
        &bytes,
        None,
        "t10",
        "T10 converging chain first-claim transfer Face3 -> Face4",
    );
    assert!(matches!(out3.plan(), AsmStepPlan::Incremental { .. }));
    let attr32_after = out3
        .to_asm_brep_for_oracle()
        .attributes
        .into_iter()
        .find(|a| a.id.as_str().ends_with("#32"))
        .expect("attr 32");
    assert!(
        matches!(&attr32_after.target.entity, cadmpeg_ir::attributes::AttributeTarget::Face(id) if id.as_str().ends_with("#4")),
        "Face 4 must claim #32 after Face 3 detaches"
    );

    // 3. Verify `BrepIdScope` namespace minting leaves `AttributeValue::Reference` strictly local!
    let scope = BrepIdScope::try_new(FORMAT, Some("blob-7")).expect("valid scope");
    let mut scoped_eng = AsmIncrementalEngine::new(FORMAT, Some(scope.clone()));
    let table3 = SubtypeTable::from_records(&recs3);
    let arena = DecodeArena::new();
    let ctx = default_ctx(&arena);
    let scoped_out = scoped_eng
        .apply_step(
            &ctx,
            &AsmStepInput {
                changes: upserts(&recs3),
                bulletin_duplicates: Vec::new(),
                bytes: &bytes,
                header: None,
                token_table: &table3,
                shared: None,
                stream: "t10-scoped",
                subtype_defs_mutated: false,
                force_whole_decode: None,
            },
            1,
        )
        .expect("scoped step");
    let scoped_brep = scoped_out.to_asm_brep_for_oracle();
    assert_eq!(
        scoped_brep.bodies[0].id.as_str(),
        "f3d:brep/blob-7/brep:entity#0"
    );
    assert_eq!(
        scoped_brep.body_native_keys[0].source_namespace.as_str(),
        "f3d:brep/blob-7/asm"
    );
    let scoped_attr32 = scoped_brep
        .attributes
        .iter()
        .find(|a| a.id.as_str() == "f3d:brep/blob-7/brep:attribute#32")
        .expect("scoped attr 32");
    assert!(
        matches!(&scoped_attr32.target.entity, cadmpeg_ir::attributes::AttributeTarget::Face(id) if id.as_str() == "f3d:brep/blob-7/brep:entity#4"),
        "expected scoped Face #4 target"
    );
    // Its `AttributeValue::Reference` MUST stay unqualified `f3d:brep:entity#11`!
    assert!(
        scoped_attr32
            .values
            .iter()
            .flatten()
            .any(|v| { matches!(v, AttributeValue::Reference(r) if r == "f3d:brep:entity#11") }),
        "AttributeValue::Reference must stay source-local, got {:?}",
        scoped_attr32.values
    );
    // And verify `decode_whole_unit_scoped` matches `scoped_brep` bit-for-bit!
    let whole_scoped = decode_whole_unit_scoped(
        &ctx,
        &recs3,
        &bytes,
        (None, &table3),
        None,
        "t10-scoped",
        &scope,
    )
    .expect("whole scoped");
    assert_asm_brep_eq(
        &scoped_brep,
        whole_scoped.as_brep(),
        "T10 scoped vs whole_scoped",
    );
}

// ---------------------------------------------------------------------------
// T11: Wire-only edge endpoint reachability & SavedEdgeUnit emission/reversion
// ---------------------------------------------------------------------------

#[test]
fn t11_wire_endpoint_reachability_and_saved_edge_unit_emission_and_reversion() {
    let bytes = vec![b'X'; 4096];
    let header = KernelHeader {
        save_format_version: None,
        entity_count: Some(20), // saved_entity_limit = 20 -> slots 1..20 eligible
        flags: None,
        product_family: None,
        product_version: None,
        save_date: None,
        scale: None,
        linear: None,
        angular: None,
    };

    // Start with two_face_records (edges 11 and 12 are face-reached, so NOT saved free edges).
    let mut recs = two_face_records(true);
    // Add an unattached edge 19? Slot 19 is point; let's use slot 50 for a wire-only edge
    // outside saved_entity_limit and test edge 12 losing its last face-reached coedge!
    recs.push(vertex_rec(51, 53));
    recs.push(vertex_rec(52, 54));
    recs.push(point_rec(53, [0.0, 5.0, 0.0]));
    recs.push(point_rec(54, [5.0, 5.0, 0.0]));
    recs.push(straight_rec(55, [0.0, 5.0, 0.0], [1.0, 0.0, 0.0]));
    recs.push(edge_rec(50, 51, 0.0, 52, 5.0, 55, false, -1));
    // Wire coedge 56 & wire 57 initially NOT attached to shell 2.
    recs.push(coedge_rec(56, 56, 56, -1, 50, false, -1, -1));
    recs.push(wire_rec(57, -1, 56, 2, -1));

    let mut engine = AsmIncrementalEngine::new(FORMAT, None);
    let out1 = run_step_and_assert_oracle(
        &mut engine,
        &recs,
        upserts(&recs),
        &bytes,
        Some(&header),
        "t11",
        "T11 initial (wire unattached, edges face-reached)",
    );
    assert!(
        !out1
            .to_asm_brep_for_oracle()
            .points
            .iter()
            .any(|p| p.id.as_str().ends_with("#53")),
        "unattached wire edge endpoint must not be emitted yet"
    );

    // 1. Attach wire 57 to shell 2 -> edge 50 becomes wire-only, reaching endpoints 51/52/53/54!
    let sh2_wired = shell_rec(2, -1, -1, 3, 57, 1);
    let mut recs2 = recs.clone();
    recs2[2] = sh2_wired.clone();
    let out2 = run_step_and_assert_oracle(
        &mut engine,
        &recs2,
        vec![upsert(&sh2_wired)],
        &bytes,
        Some(&header),
        "t11",
        "T11 wire-only edge introduces newly reached endpoints",
    );
    let brep2 = out2.to_asm_brep_for_oracle();
    assert!(brep2.points.iter().any(|p| p.id.as_str().ends_with("#53")));
    assert!(brep2
        .vertices
        .iter()
        .any(|v| v.id.as_str().ends_with("#51")));

    // 2. Detach edge 12 from BOTH face loops (coedges 7 and 9 self-loop on edge 11 only) ->
    //    edge 12 is in `1..20` with `face_reached_coedge_count == 0` -> emits synthetic
    //    `saved-edge-body#12`, `saved-edge-region#12`, `saved-edge-shell#12`!
    let ce7_solo = coedge_rec(7, 7, 7, 9, 11, false, 5, -1);
    let ce9_solo = coedge_rec(9, 9, 9, 7, 11, true, 6, -1);
    let mut recs3 = recs2.clone();
    recs3[7] = ce7_solo.clone();
    recs3[9] = ce9_solo.clone();
    let out3 = run_step_and_assert_oracle(
        &mut engine,
        &recs3,
        vec![upsert(&ce7_solo), upsert(&ce9_solo)],
        &bytes,
        Some(&header),
        "t11",
        "T11 SavedEdgeUnit emits synthetic saved-edge body/region/shell",
    );
    let brep3 = out3.to_asm_brep_for_oracle();
    assert!(
        brep3
            .bodies
            .iter()
            .any(|b| b.id.as_str().contains("saved-edge-body#12")),
        "edge 12 must emit saved-edge-body"
    );

    // 3. Reattach edge 12 to face loops -> reverts synthetic saved-edge cleanly!
    let ce7_orig = recs2[7].clone();
    let ce9_orig = recs2[9].clone();
    let out4 = run_step_and_assert_oracle(
        &mut engine,
        &recs2,
        vec![upsert(&ce7_orig), upsert(&ce9_orig)],
        &bytes,
        Some(&header),
        "t11",
        "T11 SavedEdgeUnit reverts on re-attachment",
    );
    assert!(!out4
        .to_asm_brep_for_oracle()
        .bodies
        .iter()
        .any(|b| b.id.as_str().contains("saved-edge-body#12")));
}

// ---------------------------------------------------------------------------
// T12: `:reversed` curve, payload-ident chunk(8) vs RAW_TOKEN8_NEG_REF,
//      negative ref with unequal vertices (NOT collapsed), point-only edit
//      regenerating point-edge carrier, lower-index keyed body shifting ordinals
// ---------------------------------------------------------------------------

#[test]
fn t12_reversed_curve_payload_ident_point_edge_and_body_ordinal_shift() {
    let bytes = vec![b'X'; 4096];

    // 1. Shared curve 13 used Forward by edge 11 and Reversed by edge 12 -> emits `:reversed`!
    let mut recs = two_face_records(true);
    recs[12] = edge_rec(12, 17, 0.0, 16, 10.0, 13, true, -1); // shares curve 13, reversed!

    // 2. Point-edge 25: RecordKind::Edge, raw token 8 is Ref(-1), start == end == vertex 16!
    //    And add a second edge 26 with payload identifier shifting logical chunk(8) vs raw token 8,
    //    AND edge 27 with Ref(-1) and UNEQUAL vertices (16 != 17 -> NOT collapsed!).
    let mut edge26_shifted = rec_with_span(
        26,
        "edge",
        vec![
            Token::Ident("payload_tag".into()), // shifts raw token indices by +1!
            Token::Ref(-1),                     // chunk 0
            Token::Long(-1),                    // chunk 1
            Token::Ref(-1),                     // chunk 2
            Token::Ref(16),                     // chunk 3 (start)
            Token::Double(0.0),                 // chunk 4
            Token::Ref(16),                     // chunk 5 (end == start)
            Token::Double(0.0),                 // chunk 6
            Token::Ref(-1),                     // chunk 7 (RAW token 8! -> RAW_TOKEN8_NEG_REF!)
            Token::Ref(13),                     // chunk 8 (logical curve = 13, NOT negative!)
            Token::False,                       // chunk 9
        ],
        0,
        8,
    );
    edge26_shifted.index = 26;
    let point_edge25 = edge_rec(25, 16, 0.0, 16, 0.0, -1, false, -1);
    let unequal_neg_edge27 = edge_rec(27, 16, 0.0, 17, 10.0, -1, false, -1);

    // Put edges 25, 26, 27 on face 3's loop so they are reached (`R_EDGE`)!
    recs[7] = coedge_rec(7, 8, 28, 9, 11, false, 5, -1);
    recs[8] = coedge_rec(8, 28, 7, 10, 12, false, 5, -1);
    recs.push(point_edge25);
    recs.push(edge26_shifted);
    recs.push(unequal_neg_edge27);
    recs.push(coedge_rec(28, 29, 8, -1, 25, false, 5, -1));
    recs.push(coedge_rec(29, 30, 28, -1, 26, false, 5, -1));
    recs.push(coedge_rec(30, 7, 29, -1, 27, false, 5, -1));

    // Shift body 0 to slot 100 (keyed body at slot 100 -> ordinal 0) so we can later
    // insert a lower-index keyed body at slot 50 -> shifts slot 100's ordinal from 0 to 1!
    recs[0] = body_rec(100, 1000, 1, -1, -1);
    recs[1] = region_rec(1, -1, 2, 100);

    let mut engine = AsmIncrementalEngine::new(FORMAT, None);
    let out1 = run_step_and_assert_oracle(
        &mut engine,
        &recs,
        upserts(&recs),
        &bytes,
        None,
        "t12",
        "T12 reversed curve + point-edge + payload-ident + unequal neg edge",
    );
    let brep1 = out1.to_asm_brep_for_oracle();
    assert!(brep1
        .curves
        .iter()
        .any(|c| c.id.as_str().ends_with("entity#13:reversed")));
    assert!(brep1
        .curves
        .iter()
        .any(|c| c.id.as_str().ends_with("point-edge-curve#25")));
    // Edge 26 has `edge.curve().is_some()` (logical chunk 8 is curve 13) so NO point-edge-curve#26!
    assert!(!brep1
        .curves
        .iter()
        .any(|c| c.id.as_str().ends_with("point-edge-curve#26")));
    assert_eq!(brep1.body_native_keys.len(), 1);
    assert_eq!(brep1.body_native_keys[0].body_ordinal, 0);

    // 3. Point-only edit moving Point 18 (vertex 16 of point-edge 25) from (0,0,0) -> (3,4,5) cm:
    //    MUST regenerate `point-edge-curve#25` at (30,40,50) mm!
    let pt18_moved = point_rec(18, [3.0, 4.0, 5.0]);
    let mut recs2 = recs.clone();
    recs2[18] = pt18_moved.clone();
    let out2 = run_step_and_assert_oracle(
        &mut engine,
        &recs2,
        vec![upsert(&pt18_moved)],
        &bytes,
        None,
        "t12",
        "T12 point-only edit regenerates point-edge carrier",
    );
    let pe_curve = out2
        .to_asm_brep_for_oracle()
        .curves
        .into_iter()
        .find(|c| c.id.as_str().ends_with("point-edge-curve#25"))
        .expect("point-edge-curve#25");
    let cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Degenerate(deg)) =
        pe_curve.geometry
    else {
        panic!("expected DegenerateCurve");
    };
    assert_eq!(deg.point().get().x, 30.0);
    assert_eq!(deg.point().get().y, 40.0);
    assert_eq!(deg.point().get().z, 50.0);

    // 4. Insert a lower-index keyed body at slot 50 -> shifts slot 100's ordinal from 0 to 1!
    let body50 = body_rec(50, 500, -1, -1, -1);
    let mut recs3 = recs2.clone();
    recs3.push(body50.clone());
    let out3 = run_step_and_assert_oracle(
        &mut engine,
        &recs3,
        vec![upsert(&body50)],
        &bytes,
        None,
        "t12",
        "T12 lower-index keyed body shifts ordinals",
    );
    let brep3 = out3.to_asm_brep_for_oracle();
    assert_eq!(brep3.body_native_keys.len(), 2);
    assert_eq!(brep3.body_native_keys[0].record_index, 50);
    assert_eq!(brep3.body_native_keys[0].body_ordinal, 0);
    assert_eq!(brep3.body_native_keys[1].record_index, 100);
    assert_eq!(brep3.body_native_keys[1].body_ordinal, 1);
}

// ---------------------------------------------------------------------------
// T21 / T22 / T24: Pure ASM wave execution, InputSource::PriorStepInWave,
//                  same-step subphase ordering, and cross-step 3b/4b/4c fold
// ---------------------------------------------------------------------------

#[test]
fn t21_t22_t24_wave_dependency_forwarding_subphase_ordering_and_fold_parity() {
    let bytes = vec![b'X'; 4096];

    // Base state: two-face solid + attributes A30 -> C32 (Face 3), B31 -> C32 (Face 4),
    // and cacheless intcurve 13 between planes 14 & 15!
    let mut base = two_face_records(true);
    base[3] = face_rec(3, 30, 4, 5, 2, 14, false);
    base[4] = face_rec(4, 31, -1, 6, 2, 15, true);
    base[13] = rec_with_span(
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
    base[11] = edge_rec(11, 16, 0.0, 17, 100.0, 13, false, -1);
    base[15] = plane_rec(15, [0.0, 0.0, 5.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]); // parallel (undecoded)
    base.push(custom_attrib_rec(30, 32, 3, 14));
    base.push(custom_attrib_rec(31, 32, 4, 15));
    base.push(custom_attrib_rec(32, -1, -1, 11));

    // Wave Step 0 (s_0):
    // - Modifies Face 4's surface (plane 15 -> Y=0 intersecting Z=0!) [T21 producer]
    // - Flips coedge 9 sense Solid -> Sheet [T24 4c]
    // - Detaches A30 -> C32 so C32 transfers Face 3 -> Face 4 [T24 4b]
    // - Adds lower-index keyed body at slot 100 -> shifts ordinals [T24 3b]
    let s0_plane15 = plane_rec(15, [0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]);
    let s0_ce9 = coedge_rec(9, 10, 10, 7, 11, false, 6, -1);
    let s0_a30 = custom_attrib_rec(30, -1, 3, 14);
    let s0_body100 = body_rec(100, 999, -1, -1, -1);
    let s0_changes = vec![
        upsert(&s0_plane15),
        upsert(&s0_ce9),
        upsert(&s0_a30),
        upsert(&s0_body100),
    ];

    let mut state1 = base.clone();
    state1[15] = s0_plane15.clone();
    state1[9] = s0_ce9.clone();
    state1[21] = s0_a30.clone();
    state1.push(s0_body100.clone());

    // Wave Step 1 (s_1):
    // - Modifies Edge 11 adjacent to Face 4 (reading s_0's updated plane 15 via
    //   `InputSource::PriorStepInWave { step: 0, subphase: Subphase1LeavesAndRawCarriers }`!) [T21]
    // - Edits Face 4's attribute chain (B31 -> new ref 12) [T24 4b]
    // - Restores coedge 9 sense Sheet -> Solid [T24 4c]
    let s1_edge11 = edge_rec(11, 16, 0.0, 17, 100.0, 13, false, -1);
    let s1_b31 = custom_attrib_rec(31, 32, 4, 12);
    let s1_ce9 = coedge_rec(9, 10, 10, 7, 11, true, 6, -1);
    let s1_changes = vec![upsert(&s1_edge11), upsert(&s1_b31), upsert(&s1_ce9)];

    let mut state2 = state1.clone();
    state2[11] = s1_edge11.clone();
    state2[22] = s1_b31.clone();
    state2[9] = s1_ce9.clone();

    let table0 = SubtypeTable::from_records(&base);
    let table1 = SubtypeTable::from_records(&state1);
    let table2 = SubtypeTable::from_records(&state2);

    // Run wave length 1 (serial step-by-step) as ground truth.
    let mut eng_serial = AsmIncrementalEngine::new(FORMAT, None);
    let _ = run_step_and_assert_oracle(
        &mut eng_serial,
        &base,
        upserts(&base),
        &bytes,
        None,
        "wave",
        "wave base",
    );
    let serial_s0 = run_step_and_assert_oracle(
        &mut eng_serial,
        &state1,
        s0_changes.clone(),
        &bytes,
        None,
        "wave",
        "serial s0",
    );
    let serial_s1 = run_step_and_assert_oracle(
        &mut eng_serial,
        &state2,
        s1_changes.clone(),
        &bytes,
        None,
        "wave",
        "serial s1",
    );

    // Now run wave length 2 across worker counts 1, 2, 4 and assert 0-diff vs serial AND baseline!
    for workers in [1_usize, 2, 4] {
        let mut eng_wave = AsmIncrementalEngine::new(FORMAT, None);
        let arena = DecodeArena::new();
        let ctx = default_ctx(&arena);
        eng_wave
            .apply_step(
                &ctx,
                &AsmStepInput {
                    changes: upserts(&base),
                    bulletin_duplicates: Vec::new(),
                    bytes: &bytes,
                    header: None,
                    token_table: &table0,
                    shared: None,
                    stream: "wave",
                    subtype_defs_mutated: false,
                    force_whole_decode: None,
                },
                workers,
            )
            .expect("init wave engine");

        let wave_inputs = vec![
            WaveStepInput {
                changes: s0_changes.clone(),
                bulletin_duplicates: Vec::new(),
                bytes: &bytes,
                header: None,
                token_table: &table1,
                shared: None,
                stream: "wave",
                subtype_defs_mutated: false,
                force_whole_decode: None,
            },
            WaveStepInput {
                changes: s1_changes.clone(),
                bulletin_duplicates: Vec::new(),
                bytes: &bytes,
                header: None,
                token_table: &table2,
                shared: None,
                stream: "wave",
                subtype_defs_mutated: false,
                force_whole_decode: None,
            },
        ];

        let wave_out = eng_wave
            .apply_wave(&ctx, &wave_inputs, workers)
            .expect("apply_wave");
        assert_eq!(wave_out.steps.len(), 2);

        // Verify T21 explicit `InputSource::PriorStepInWave` forwarding on step 1!
        assert_eq!(
            wave_out.steps[1]
                .output
                .dirty_manifest()
                .input_source(SubphaseId::Subphase2CurvesAndSavedEdges, 15),
            Some(InputSource::PriorStepInWave {
                step: 0,
                subphase: SubphaseId::Subphase1LeavesAndRawCarriers
            })
        );

        assert_asm_brep_eq(
            &wave_out.steps[0].output.to_asm_brep_for_oracle(),
            &serial_s0.to_asm_brep_for_oracle(),
            &format!("wave({workers}T) step 0 vs serial"),
        );
        assert_asm_brep_eq(
            &wave_out.steps[1].output.to_asm_brep_for_oracle(),
            &serial_s1.to_asm_brep_for_oracle(),
            &format!("wave({workers}T) step 1 vs serial"),
        );

        // Verify O(1) rewind checkpoints restore exact step 0 and wave_base states!
        eng_wave.rewind(&wave_out.steps[0].checkpoint);
        assert_asm_brep_eq(
            &eng_wave.to_asm_brep_for_oracle(),
            &serial_s0.to_asm_brep_for_oracle(),
            &format!("wave({workers}T) rewind to step 0"),
        );
        eng_wave.rewind(&wave_out.wave_base_checkpoint);
        let arena_b = DecodeArena::new();
        let ctx_b = default_ctx(&arena_b);
        let expected_base = baseline_unit(&ctx_b, &base, &bytes, None, &table0, "wave").unwrap();
        assert_asm_brep_eq(
            &eng_wave.to_asm_brep_for_oracle(),
            &expected_base,
            &format!("wave({workers}T) rewind to wave_base"),
        );
    }

    // T22: Same-step subphase ordering in a wave (simultaneously modifying tolerant
    // coedge interval + shared pcurve + un-ranged coedge veto + coedge sense flip).
    let pc_line = inline_line_pcurve_rec(21, false, 0.0, 1.0, [0.0, 0.0], [1.0, 0.0]);
    let mut t22_base = two_face_records(true);
    t22_base[19] = point_rec(19, [2.0, 0.0, 0.0]); // 20 mm
    t22_base[11] = edge_rec(11, 16, 0.0, 17, 1.0, 13, false, -1);
    t22_base[7] = tcoedge_rec(7, 8, 8, 9, 11, false, 5, 21, [0.0, 2.0]);
    t22_base.push(pc_line.clone());

    let mut t22_step1 = t22_base.clone();
    // Same step simultaneously:
    // (a) flips coedge 9 sense (Solid -> Sheet),
    // (b) adds un-ranged coedge 30 on a degenerate-surface face 31 referencing pcurve 21
    //     (vetoing outside expansion [0, 2] back to [0, 1]!),
    // (c) changes pcurve 21 span to [0, 1] (already [0, 1]).
    t22_step1[9] = coedge_rec(9, 10, 10, 7, 11, false, 6, -1);
    let f31 = face_rec(31, -1, -1, 32, 2, 33, false);
    let l32 = loop_rec(32, -1, 30, 31);
    let ce30 = coedge_rec(30, 30, 30, -1, 11, false, 32, 21);
    let bad_cone33 = rec_with_span(
        33,
        "cone",
        vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            Token::Position([0.0, 0.0, 0.0]),
            Token::Vector3([0.0, 0.0, 0.0]),
            Token::Vector3([0.0, 0.0, 0.0]),
            Token::Double(1.0),
        ],
        0,
        8,
    );
    t22_step1.push(f31.clone());
    t22_step1.push(l32.clone());
    t22_step1.push(ce30.clone());
    t22_step1.push(bad_cone33.clone());

    let mut eng_t22 = AsmIncrementalEngine::new(FORMAT, None);
    let _ = run_step_and_assert_oracle(
        &mut eng_t22,
        &t22_base,
        upserts(&t22_base),
        &bytes,
        None,
        "t22",
        "T22 base",
    );
    let out_t22 = run_step_and_assert_oracle(
        &mut eng_t22,
        &t22_step1,
        vec![
            upsert(&t22_step1[9]),
            upsert(&f31),
            upsert(&l32),
            upsert(&ce30),
            upsert(&bad_cone33),
        ],
        &bytes,
        None,
        "t22",
        "T22 simultaneous restate veto + sense flip",
    );
    let brep_t22 = out_t22.to_asm_brep_for_oracle();
    assert_eq!(brep_t22.bodies[0].kind, BodyKind::Sheet);
    let PcurveGeometry::Nurbs { nurbs } = &brep_t22.pcurves[0].geometry else {
        panic!("expected nurbs pcurve");
    };
    assert_eq!(nurbs.knots().as_slice(), &[0.0, 0.0, 1.0, 1.0]);
}

#[test]
fn t6_shared_pcurve_last_successful_use_chart_parity() {
    let bytes = vec![b'X'; 4096];
    // Two faces (Face 3 on plane u-scale 1, Face 4 on sphere with angular SupportChart!)
    // sharing ONE inline pcurve #11 -> last successful use in ascending face-slot order wins!
    let pc = inline_line_pcurve_rec(11, false, 0.0, 1.0, [0.0, 0.0], [1.0, 0.0]);
    let mut recs = vec![
        body_rec(0, 1, 1, -1, -1),
        region_rec(1, -1, 2, 0),
        shell_rec(2, -1, -1, 3, -1, 1),
        face_rec(3, -1, 4, 5, 2, 14, false),
        face_rec(4, -1, -1, 6, 2, 15, false),
        loop_rec(5, -1, 7, 3),
        loop_rec(6, -1, 8, 4),
        coedge_rec(7, 7, 7, -1, 9, false, 5, 11),
        coedge_rec(8, 8, 8, -1, 9, false, 6, 11),
        edge_rec(9, 16, 0.0, 17, 1.0, 13, false, -1),
        pc,
        straight_rec(13, [0.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
        plane_rec(14, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        // Surface 15: sphere (different SupportChart than plane 14!)
        sphere_rec(15, [0.0, 0.0, 0.0], 5.0),
        vertex_rec(16, 18),
        vertex_rec(17, 19),
        point_rec(18, [0.0, 0.0, 0.0]),
        point_rec(19, [1.0, 0.0, 0.0]),
    ];

    let mut engine = AsmIncrementalEngine::new(FORMAT, None);
    let _ = run_step_and_assert_oracle(
        &mut engine,
        &recs,
        upserts(&recs),
        &bytes,
        None,
        "t6-chart",
        "T6 shared pcurve last-use chart (sphere last)",
    );

    // Now swap Surface 15 to a plane incrementally -> last-use chart updates to plane!
    let plane15 = plane_rec(15, [0.0, 0.0, 1.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    recs[13] = plane15.clone();
    let out2 = run_step_and_assert_oracle(
        &mut engine,
        &recs,
        vec![upsert(&plane15)],
        &bytes,
        None,
        "t6-chart",
        "T6 shared pcurve last-use chart updated incrementally",
    );
    assert!(matches!(out2.plan(), AsmStepPlan::Incremental { .. }));
}

#[test]
fn t7_sticky_undecoded_carrier_when_face_pool_fails_and_wire_recovers() {
    let bytes = vec![b'X'; 4096];
    // Build a cacheless `intcurve` (#13) with TWO embedded intersecting planes (Z=0 and Y=0)
    // inside its `exact_int_cur` subtype scope:
    // - Face-reached edge #11 has endpoints at Z=50 (OFF the X-axis intersection) -> face pool FAILS
    //   and sets sticky `R_UNDECODED_CARRIER`!
    // - Wire-shell edge #40 references the SAME `intcurve` #13 with endpoints (0,0,0) -> (10,0,0) cm
    //   (ON the X-axis intersection, range [0, 100]) -> wire recovery SUCCEEDS!
    // Result: curve #13 IS emitted AND `R_UNDECODED_CARRIER` stays sticky (retaining #13 in unknowns)!
    let embedded_intcurve = rec_with_span(
        13,
        "intcurve",
        vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            Token::False,
            Token::SubtypeOpen,
            Token::Ident("off_int_cur".into()),
            // Embedded plane 0: Z = 0
            Token::Ident("plane".into()),
            Token::Position([0.0, 0.0, 0.0]),
            Token::Vector3([0.0, 0.0, 1.0]),
            Token::Vector3([1.0, 0.0, 0.0]),
            Token::False,
            // Embedded plane 1: Y = 0
            Token::Ident("plane".into()),
            Token::Position([0.0, 0.0, 0.0]),
            Token::Vector3([0.0, 1.0, 0.0]),
            Token::Vector3([1.0, 0.0, 0.0]),
            Token::False,
            // Two null pcurves + parameter range [0.0, 100.0]
            Token::Ident("nullbs".into()),
            Token::Ident("nullbs".into()),
            Token::Double(0.0),
            Token::Double(100.0),
            Token::SubtypeClose,
        ],
        64,
        32,
    );

    let mut recs = two_face_records(true);
    recs[13] = embedded_intcurve;
    // Put face-reached edge #11's vertices OFF the X axis so face pool fails!
    recs[18] = point_rec(18, [0.0, 0.0, 5.0]);
    recs[19] = point_rec(19, [10.0, 0.0, 5.0]);
    recs[11] = edge_rec(11, 16, 0.0, 17, 100.0, 13, false, -1);
    recs[15] = plane_rec(15, [0.0, 0.0, 5.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    // Wire-shell edge #40 on the X axis referencing the SAME intcurve #13!
    recs[2] = shell_rec(2, -1, -1, 3, 44, 1);
    recs.push(edge_rec(40, 41, 0.0, 42, 100.0, 13, false, -1));
    recs.push(vertex_rec(41, 45));
    recs.push(vertex_rec(42, 46));
    recs.push(coedge_rec(43, 43, 43, -1, 40, false, -1, -1));
    recs.push(wire_rec(44, -1, 43, 2, -1));
    recs.push(point_rec(45, [0.0, 0.0, 0.0]));
    recs.push(point_rec(46, [10.0, 0.0, 0.0]));

    let mut engine = AsmIncrementalEngine::new(FORMAT, None);
    let out = run_step_and_assert_oracle(
        &mut engine,
        &recs,
        upserts(&recs),
        &bytes,
        None,
        "t7-sticky",
        "T7 sticky R_UNDECODED_CARRIER across face fail + wire recover",
    );
    let brep = out.to_asm_brep_for_oracle();
    assert!(
        brep.curves.iter().any(|c| c.id.as_str().ends_with("#13")),
        "wire recovery must emit curve #13"
    );
    assert!(
        brep.unknowns
            .iter()
            .any(|u| u.id().as_str().ends_with("#13")),
        "sticky R_UNDECODED_CARRIER must still retain intcurve #13 in unknowns"
    );
}

#[test]
fn additive_trace_totals_add_remove_merge_and_replay_parity() {
    let mut totals = AdditiveTraceTotals::new();
    assert!(totals.is_empty());
    totals.add_charges([100, 50, 2], 4);
    totals.add_charges([200, 30, 3], 7);
    assert_eq!(totals.summary(), Some(([300, 80, 5], 7)));
    totals.remove_charges([200, 30, 3], 7);
    assert_eq!(totals.summary(), Some(([100, 50, 2], 4)));

    let mut other = AdditiveTraceTotals::new();
    other.add_depth_peak(40); // exercises overflow_peaks (>= 32)
    other.add_retained_bytes(20);
    totals.merge(&other);
    assert_eq!(totals.summary(), Some(([100, 70, 2], 40)));
    totals.remove_depth_peak(40);
    assert_eq!(totals.summary(), Some(([100, 70, 2], 4)));

    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::default();
    policy.limits.max_retained_bytes = 70;
    policy.limits.max_recursion_depth = 4;
    let ctx_ok = limited_ctx(&arena, &policy);
    assert!(totals.apply_to(&ctx_ok));

    let arena2 = DecodeArena::new();
    policy.limits.max_retained_bytes = 69;
    let ctx_tight = limited_ctx(&arena2, &policy);
    assert!(!totals.apply_to(&ctx_tight));
}

#[test]
fn regression_2000_face_shell_single_face_edit_is_o_delta() {
    // Construct a 2,000-face shell sharing 1 body, 1 region, 1 shell, 1 plane,
    // 1 straight curve, and 2 vertices/points — then flip ONE coedge's sense
    // and assert `O(Δ)` dirty manifest + 0-diff parity against baseline!
    const FACE_COUNT: usize = 2_000;
    let bytes = vec![b'X'; 4096];

    // Fixed slots: 0=body, 1=region, 2=shell, 3=plane, 4=straight, 5=v0, 6=v1, 7=p0, 8=p1
    // Per face `i` in `0..FACE_COUNT`:
    //   face  = 10 + 4*i
    //   loop  = 11 + 4*i
    //   coedge= 12 + 4*i
    //   edge  = 13 + 4*i
    let mut recs = Vec::with_capacity(10 + FACE_COUNT * 4);
    recs.push(body_rec(0, -1, 1, -1, -1));
    recs.push(region_rec(1, -1, 2, 0));
    recs.push(shell_rec(2, -1, -1, 10, -1, 1));
    recs.push(plane_rec(
        3,
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
    ));
    recs.push(straight_rec(4, [0.0, 0.0, 0.0], [1.0, 0.0, 0.0]));
    recs.push(vertex_rec(5, 7));
    recs.push(vertex_rec(6, 8));
    recs.push(point_rec(7, [0.0, 0.0, 0.0]));
    recs.push(point_rec(8, [10.0, 0.0, 0.0]));
    recs.push(rec_with_span(9, "text", vec![], 0, 4)); // filler so slot == vec idx

    for i in 0..FACE_COUNT {
        let f = 10 + 4 * i;
        let lp = f + 1;
        let ce = f + 2;
        let e = f + 3;
        let f_i64 = i64::try_from(f).expect("f fits");
        let lp_i64 = i64::try_from(lp).expect("lp fits");
        let ce_i64 = i64::try_from(ce).expect("ce fits");
        let e_i64 = i64::try_from(e).expect("e fits");
        let next_f = if i + 1 < FACE_COUNT { f_i64 + 4 } else { -1 };
        recs.push(face_rec(f, -1, next_f, lp_i64, 2, 3, false));
        recs.push(loop_rec(lp, -1, ce_i64, f_i64));
        recs.push(coedge_rec(ce, ce_i64, ce_i64, -1, e_i64, false, lp_i64, -1));
        recs.push(edge_rec(e, 5, 0.0, 6, 10.0, 4, false, -1));
    }

    let mut engine = AsmIncrementalEngine::new(FORMAT, None);
    let arena = DecodeArena::new();
    let ctx = default_ctx(&arena);
    let table = SubtypeTable::from_records(&recs);
    let step0 = engine
        .apply_step(
            &ctx,
            &AsmStepInput {
                changes: upserts(&recs),
                bulletin_duplicates: Vec::new(),
                bytes: &bytes,
                header: None,
                token_table: &table,
                shared: None,
                stream: "big-shell",
                subtype_defs_mutated: false,
                force_whole_decode: None,
            },
            4,
        )
        .expect("initial 2,000-face shell decode succeeds");
    assert_eq!(step0.arenas().faces().len(), 2_000);

    // Edit ONLY coedge of face #1000 (`ce = 10 + 4*1000 + 2 = 4012`): flip sense!
    let target_f = 10 + 4 * 1000;
    let target_lp = target_f + 1;
    let target_ce = target_f + 2;
    let target_e = target_f + 3;
    let target_lp_i64 = i64::try_from(target_lp).expect("lp fits");
    let target_ce_i64 = i64::try_from(target_ce).expect("ce fits");
    let target_e_i64 = i64::try_from(target_e).expect("e fits");
    let edited_ce = coedge_rec(
        target_ce,
        target_ce_i64,
        target_ce_i64,
        -1,
        target_e_i64,
        true,
        target_lp_i64,
        -1,
    );
    recs[target_ce] = edited_ce.clone();

    let step1 = engine
        .apply_step(
            &ctx,
            &AsmStepInput {
                changes: vec![upsert(&edited_ce)],
                bulletin_duplicates: Vec::new(),
                bytes: &bytes,
                header: None,
                token_table: &table,
                shared: None,
                stream: "big-shell",
                subtype_defs_mutated: false,
                force_whole_decode: None,
            },
            4,
        )
        .expect("single-coedge edit on 2,000-face shell succeeds");

    assert!(
        matches!(step1.plan(), AsmStepPlan::Incremental { .. }),
        "must take incremental plan"
    );
    let manifest = step1.dirty_manifest();
    assert_eq!(
        manifest
            .arena(ArenaKind::Surfaces)
            .map_or(0, |a| a.upserted().len()),
        0,
        "shared surface must NOT be re-decoded on coedge edit"
    );
    assert_eq!(
        manifest
            .arena(ArenaKind::Shells)
            .map_or(0, |a| a.upserted().len()),
        0,
        "2,000-face shell must NOT be re-walked when face chain is unchanged"
    );
    assert!(
        manifest
            .arena(ArenaKind::Faces)
            .map_or(0, |a| a.upserted().len())
            <= 1,
        "at most 1 face touched, got {:?}",
        manifest.arena(ArenaKind::Faces)
    );
    assert_eq!(
        manifest
            .arena(ArenaKind::Coedges)
            .map_or(0, |a| a.upserted().len()),
        1,
        "exactly 1 coedge updated"
    );

    // Verify 0-diff parity against baseline on the full 2,000-face model!
    let arena_b = DecodeArena::new();
    let ctx_b = default_ctx(&arena_b);
    let baseline = baseline_unit(&ctx_b, &recs, &bytes, None, &table, "big-shell")
        .expect("baseline 2,000-face decode");
    let inc = step1.to_asm_brep_for_oracle();
    assert_asm_brep_eq(&inc, &baseline, "2,000-face shell single-coedge edit");
}

#[test]
fn regression_coedge_reparent_between_bodies_updates_both_body_kinds() {
    let bytes = vec![b'B'; 2048];
    // Body 0 (Solid): closed 2-face shell on shared edges 11/12 (coedges 7/8 fwd, 9/10 rev).
    // Body 30 (Sheet): open 1-face shell on edge 36 (coedge 35 fwd).
    let mut recs = two_face_records(true); // slots 0..=20
    for s in 21..30 {
        recs.push(rec_with_span(s, "text", vec![], 0, 4));
    }
    recs.push(body_rec(30, -1, 31, -1, -1));
    recs.push(region_rec(31, -1, 32, 30));
    recs.push(shell_rec(32, -1, -1, 33, -1, 31));
    recs.push(face_rec(33, -1, -1, 34, 32, 15, false));
    recs.push(loop_rec(34, -1, 35, 33));
    recs.push(coedge_rec(35, 35, 35, -1, 36, false, 34, -1));
    recs.push(edge_rec(36, 16, 0.0, 17, 10.0, 13, false, -1));

    let mut engine = AsmIncrementalEngine::new(FORMAT, None);
    let out0 = run_step_and_assert_oracle(
        &mut engine,
        &recs,
        upserts(&recs),
        &bytes,
        None,
        "reparent-b",
        "two bodies initial (B0 Solid, B30 Sheet)",
    );
    let b0_init = out0
        .to_asm_brep_for_oracle()
        .bodies
        .iter()
        .find(|b| b.id.as_str().ends_with("#0"))
        .map(|b| b.kind);
    assert_eq!(b0_init, Some(BodyKind::Solid));

    // Reparent coedge 10 from Loop 6 (Body 0) into Loop 34 (Body 30) AND unlink from Loop 6!
    // Body 0 now has only coedge 9 (unbalanced -> Sheet)!
    let new_lp6 = loop_rec(6, -1, -1, 4);
    let new_ce35 = coedge_rec(35, 10, 10, -1, 36, false, 34, -1);
    let new_ce10 = coedge_rec(10, 35, 35, -1, 11, true, 34, -1);
    recs[6] = new_lp6.clone();
    recs[35] = new_ce35.clone();
    recs[10] = new_ce10.clone();

    let out1 = run_step_and_assert_oracle(
        &mut engine,
        &recs,
        vec![upsert(&new_lp6), upsert(&new_ce35), upsert(&new_ce10)],
        &bytes,
        None,
        "reparent-b",
        "coedge 10 reparented from Body 0 to Body 30",
    );
    let b0_after = out1
        .to_asm_brep_for_oracle()
        .bodies
        .iter()
        .find(|b| b.id.as_str().ends_with("#0"))
        .map(|b| b.kind);
    assert_eq!(
        b0_after,
        Some(BodyKind::Sheet),
        "Body 0 must transition Solid -> Sheet after coedge 10 leaves"
    );
}

#[test]
fn regression_malformed_analytic_curve_sets_sticky_undecoded_and_unknown() {
    let bytes = vec![b'M'; 1024];
    let mut recs = two_face_records(true);
    // Replace straight curve #13 with a malformed `straight` (zero direction vector -> `decode_curve` = None).
    recs[13] = rec_with_span(
        13,
        "straight",
        vec![
            Token::Ref(-1),
            Token::Position([0.0, 0.0, 0.0]),
            Token::Vector3([0.0, 0.0, 0.0]),
        ],
        64,
        24,
    );

    let mut engine = AsmIncrementalEngine::new(FORMAT, None);
    let out = run_step_and_assert_oracle(
        &mut engine,
        &recs,
        upserts(&recs),
        &bytes,
        None,
        "malformed-analytic",
        "malformed straight curve retains unknown + undecoded edge + stats",
    );
    let brep = out.to_asm_brep_for_oracle();
    assert!(
        brep.unknowns
            .iter()
            .any(|u| u.id().as_str().ends_with("#13")),
        "malformed analytic curve must be retained in Pass::Unknowns"
    );
    assert!(
        brep.undecoded_procedural_curve_edges
            .iter()
            .any(|e| e.edge.as_str().ends_with("#11")),
        "edge on malformed analytic curve must emit UndecodedProceduralCurveEdge"
    );
    assert_eq!(
        brep.stats.procedural_curve_kinds.get("straight").copied(),
        Some(1)
    );
}

#[test]
fn regression_forward_walk_uses_with_broken_back_pointers() {
    let bytes = vec![b'F'; 1024];
    let mut recs = two_face_records(true); // slots 0..=20
                                           // Add pcurve #21 referenced by coedge #9; break loop #5's face back-pointer (`ref 5 = -1`)
                                           // while keeping forward walk `face 3 -> loop 5 -> coedge 9 -> edge 11` intact!
    recs.push(inline_line_pcurve_rec(
        21,
        false,
        0.0,
        10.0,
        [0.0, 0.0],
        [10.0, 0.0],
    ));
    recs[5] = loop_rec(5, -1, 9, -1); // null face back-pointer!
    recs[9] = coedge_rec(9, 9, 9, 10, 11, false, 5, 21);

    let mut engine = AsmIncrementalEngine::new(FORMAT, None);
    let _out0 = run_step_and_assert_oracle(
        &mut engine,
        &recs,
        upserts(&recs),
        &bytes,
        None,
        "broken-backptr",
        "forward walk discovers pcurve/edge uses despite null loop.ref(5)",
    );

    // Incrementally edit loop #5 (unlink coedge #9):
    // `walked_loop_faces_rev` must still find face #3 without `loop.ref(5)`!
    let updated_lp5 = loop_rec(5, -1, -1, -1);
    recs[5] = updated_lp5.clone();
    let _out1 = run_step_and_assert_oracle(
        &mut engine,
        &recs,
        vec![upsert(&updated_lp5)],
        &bytes,
        None,
        "broken-backptr",
        "walked_loop_faces_rev invalidates face #3 when loop #5 changes",
    );
}

#[test]
fn regression_layer_a_bulletin_slot_ambiguity_and_ctx_tx_rollback() {
    // 1. Two distinct revision updates resolving to the SAME slot -> Ambiguous!
    let mut tracker = SlotAdmissionTracker::new();
    let table = SubtypeTable::from_records(&[]);
    let base_rec = point_rec(7, [0.0, 0.0, 0.0]);
    tracker.apply_record_changes(&[upsert(&base_rec)], &table);
    tracker.record_bulletin_changes(
        &[
            crate::history::EntityChange::Update { old: 300, new: 301 },
            crate::history::EntityChange::Update { old: 301, new: 302 },
        ],
        |rev| matches!(rev, 300..=302).then_some(7),
    );
    assert_eq!(
        tracker.validate(),
        Err(SlotAdmissionError::Ambiguous { slots: vec![7] })
    );

    // 2. Transactional rollback leaves BOTH engine AND `ctx` counters untouched
    //    and surfaces `CodecError::ResourceLimit` (never `Malformed`)!
    let bytes = vec![b'R'; 1024];
    let mut recs = two_face_records(true); // slots 0..=20
    recs.push(rec_with_span(
        21,
        "shell",
        vec![
            Token::Ref(-1),
            Token::Ref(-1),
            Token::Ref(-1),
            Token::Ref(-1),
            Token::Ref(-1),
            Token::Ref(-1),
            Token::Ref(-1),
            Token::Ref(-1),
        ],
        64,
        64,
    ));

    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::default();
    policy.limits.max_retained_bytes = 32; // too small for 64-byte shell unknown
    let ctx = limited_ctx(&arena, &policy);
    let avail_before = ctx.retained_bytes_available();
    let mut engine = AsmIncrementalEngine::new(FORMAT, None);
    let err = engine
        .apply_step(
            &ctx,
            &AsmStepInput {
                changes: upserts(&recs),
                bulletin_duplicates: Vec::new(),
                bytes: &bytes,
                header: None,
                token_table: &table,
                shared: None,
                stream: "tx-rollback",
                subtype_defs_mutated: false,
                force_whole_decode: None,
            },
            1,
        )
        .err()
        .expect("must refuse on tight retained budget");
    assert!(
        matches!(err, AsmStepError::Codec(CodecError::ResourceLimit(_))),
        "must surface exact CodecError::ResourceLimit, got {err:?}"
    );
    assert_eq!(
        ctx.retained_bytes_available(),
        avail_before,
        "rolled-back step must NOT leak charges onto DecodeContext"
    );

    // 3. Withheld face with valid children succeeds identically to baseline (`given_up.rs:161-164`).
    let mut withheld_recs = two_face_records(true); // slots 0..=20
    withheld_recs[3] = face_rec(3, -1, 4, 5, -1, 15, false); // ownerless -> withheld!
    withheld_recs.push(plane_rec(
        21,
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
    ));
    withheld_recs[4] = face_rec(4, -1, -1, 6, 2, 21, false);
    let mut eng3 = AsmIncrementalEngine::new(FORMAT, None);
    let _out3 = run_step_and_assert_oracle(
        &mut eng3,
        &withheld_recs,
        upserts(&withheld_recs),
        &bytes,
        None,
        "withheld-children",
        "withheld face with un-emitted children matches baseline",
    );
}

#[test]
fn regression_parallel_wave_multi_worker_scoped_parity_and_full_provenance() {
    let bytes = vec![b'W'; 2048];
    let base = two_face_records(true);
    let scope = BrepIdScope::try_new(FORMAT, Some("body-7")).expect("valid scope");
    let table = SubtypeTable::from_records(&base);
    let arena = DecodeArena::new();
    let ctx = default_ctx(&arena);

    let mut eng_1t = AsmIncrementalEngine::new(FORMAT, Some(scope.clone()));
    let mut eng_4t = AsmIncrementalEngine::new(FORMAT, Some(scope.clone()));
    let init_input = AsmStepInput {
        changes: upserts(&base),
        bulletin_duplicates: Vec::new(),
        bytes: &bytes,
        header: None,
        token_table: &table,
        shared: None,
        stream: "wave-scoped",
        subtype_defs_mutated: false,
        force_whole_decode: None,
    };
    eng_1t.apply_step(&ctx, &init_input, 1).expect("init 1t");
    eng_4t.apply_step(&ctx, &init_input, 4).expect("init 4t");

    // Step 0: edit plane #15.
    let s0_plane = plane_rec(15, [0.0, 0.0, 2.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    // Step 1: edit straight curve #13 + points #18/#19 (reads s0's plane #15!).
    let s1_curve = straight_rec(13, [0.0, 0.0, 2.0], [1.0, 0.0, 0.0]);
    let s1_p18 = point_rec(18, [0.0, 0.0, 2.0]);
    let s1_p19 = point_rec(19, [10.0, 0.0, 2.0]);
    // Step 2: edit coedge #10 sense (flips Solid -> Sheet).
    let s2_ce10 = coedge_rec(10, 10, 10, 9, 11, false, 6, -1);

    let wave_steps = vec![
        WaveStepInput {
            changes: vec![upsert(&s0_plane)],
            bulletin_duplicates: Vec::new(),
            bytes: &bytes,
            header: None,
            token_table: &table,
            shared: None,
            stream: "wave-scoped",
            subtype_defs_mutated: false,
            force_whole_decode: None,
        },
        WaveStepInput {
            changes: vec![upsert(&s1_curve), upsert(&s1_p18), upsert(&s1_p19)],
            bulletin_duplicates: Vec::new(),
            bytes: &bytes,
            header: None,
            token_table: &table,
            shared: None,
            stream: "wave-scoped",
            subtype_defs_mutated: false,
            force_whole_decode: None,
        },
        WaveStepInput {
            changes: vec![upsert(&s2_ce10)],
            bulletin_duplicates: Vec::new(),
            bytes: &bytes,
            header: None,
            token_table: &table,
            shared: None,
            stream: "wave-scoped",
            subtype_defs_mutated: false,
            force_whole_decode: None,
        },
    ];

    let wave_1t = eng_1t.apply_wave(&ctx, &wave_steps, 1).expect("wave 1t");
    let wave_4t = eng_4t.apply_wave(&ctx, &wave_steps, 4).expect("wave 4t");

    assert_eq!(wave_1t.steps.len(), 3);
    assert_eq!(wave_4t.steps.len(), 3);
    // Step 1's Subphase 2 must observe plane #15 produced by Step 0's Subphase 1!
    assert_eq!(
        wave_4t.steps[1]
            .output
            .dirty_manifest()
            .input_source(SubphaseId::Subphase2CurvesAndSavedEdges, 15),
        Some(InputSource::PriorStepInWave {
            step: 0,
            subphase: SubphaseId::Subphase1LeavesAndRawCarriers,
        })
    );
    // 1T wave == 4T wave bit-for-bit across all 3 steps!
    for i in 0..3 {
        assert_asm_brep_eq(
            &wave_4t.steps[i].output.to_asm_brep_for_oracle(),
            &wave_1t.steps[i].output.to_asm_brep_for_oracle(),
            "1T vs 4T scoped wave step",
        );
    }

    // Final step == `decode_whole_unit_scoped` bit-for-bit (and zero thread-local namespace)!
    let mut final_recs = base;
    final_recs[15] = s0_plane;
    final_recs[13] = s1_curve;
    final_recs[18] = s1_p18;
    final_recs[19] = s1_p19;
    final_recs[10] = s2_ce10;
    let whole_scoped = decode_whole_unit_scoped(
        &ctx,
        &final_recs,
        &bytes,
        (None, &table),
        None,
        "wave-scoped",
        &scope,
    )
    .expect("whole scoped decode");
    assert_asm_brep_eq(
        &wave_4t.steps[2].output.to_asm_brep_for_oracle(),
        whole_scoped.as_brep(),
        "4T scoped wave final vs decode_whole_unit_scoped",
    );
}
