// SPDX-License-Identifier: Apache-2.0
use super::*;

use cadmpeg_asm::kernel_header::RefWidth;
use cadmpeg_core::decode::{DecodeArena, DecodePolicy};
use std::collections::BTreeMap;

fn put_ref(out: &mut Vec<u8>, width: RefWidth, tag: u8, value: i64) {
    out.push(tag);
    match width {
        RefWidth::Four => out.extend_from_slice(
            &i32::try_from(value)
                .expect("fixture value fits i32")
                .to_le_bytes(),
        ),
        RefWidth::Eight => out.extend_from_slice(&value.to_le_bytes()),
    }
}

fn put_name(out: &mut Vec<u8>, name: &str) {
    let parts: Vec<&str> = name.split('-').collect();
    for (index, part) in parts.iter().enumerate() {
        out.push(if index + 1 == parts.len() { 0x0d } else { 0x0e });
        out.push(u8::try_from(part.len()).expect("fixture name fits a byte"));
        out.extend_from_slice(part.as_bytes());
    }
}

/// A record whose payload is references and integers: `(tag, value)` pairs.
fn put_plain(out: &mut Vec<u8>, width: RefWidth, name: &str, fields: &[(u8, i64)]) {
    put_fields(out, width, name, fields);
    out.push(0x11);
}

/// The name and fields of a record, before its terminator.
fn put_fields(out: &mut Vec<u8>, width: RefWidth, name: &str, fields: &[(u8, i64)]) {
    put_name(out, name);
    for &(tag, value) in fields {
        put_ref(out, width, tag, value);
    }
}

const REF: u8 = 0x0c;
const INT: u8 = 0x04;

fn put_header(out: &mut Vec<u8>, width: RefWidth) {
    let (magic, len): (&[u8], usize) = match width {
        RefWidth::Four => (b"ASM BinaryFile4", 31),
        RefWidth::Eight => (b"ASM BinaryFile8", 47),
    };
    out.extend_from_slice(magic);
    out.extend_from_slice(&23_200_u32.to_le_bytes());
    out.resize(len, 0);
    for _ in 0..3 {
        out.extend_from_slice(&[0x07, 0]);
    }
    for _ in 0..3 {
        out.push(0x06);
        out.extend_from_slice(&1.0f64.to_le_bytes());
    }
}

/// The records of a sphere solid below a body, from slot `body + 1` on:
/// lump, shell, face, sphere surface. `body` is the slot of the body record.
fn put_sphere_solid(
    out: &mut Vec<u8>,
    width: RefWidth,
    body: i64,
    key: i64,
    refer: i64,
    center: [f64; 3],
) {
    let (lump, shell, face, surface) = (body + 1, body + 2, body + 3, body + 4);
    put_plain(
        out,
        width,
        "body",
        &[
            (REF, -1),
            (INT, key),
            (REF, refer),
            (REF, lump),
            (REF, -1),
            (REF, -1),
        ],
    );
    put_plain(
        out,
        width,
        "lump",
        &[
            (REF, -1),
            (INT, -1),
            (REF, -1),
            (REF, -1),
            (REF, shell),
            (REF, body),
        ],
    );
    put_plain(
        out,
        width,
        "shell",
        &[
            (REF, -1),
            (INT, -1),
            (REF, -1),
            (REF, -1),
            (REF, -1),
            (REF, face),
            (REF, -1),
            (REF, lump),
        ],
    );
    put_fields(
        out,
        width,
        "face",
        &[
            (REF, -1),
            (INT, -1),
            (REF, -1),
            (REF, -1),
            (REF, -1),
            (REF, shell),
            (REF, -1),
            (REF, surface),
        ],
    );
    out.extend_from_slice(&[0x0b, 0x0b, 0x11]);
    put_surface(out, width, center);
}

fn put_surface(out: &mut Vec<u8>, width: RefWidth, center: [f64; 3]) {
    put_name(out, "sphere-surface");
    put_ref(out, width, REF, -1);
    put_ref(out, width, INT, -1);
    put_ref(out, width, REF, -1);
    out.push(0x13);
    for value in center {
        out.extend_from_slice(&value.to_le_bytes());
    }
    out.push(0x06);
    out.extend_from_slice(&2.5f64.to_le_bytes());
    for triple in [[1.0f64, 0.0, 0.0], [0.0, 0.0, 1.0]] {
        out.push(0x14);
        for value in triple {
            out.extend_from_slice(&value.to_le_bytes());
        }
    }
    out.extend_from_slice(&[0x0b; 5]);
    out.push(0x11);
}

/// A `delta_state` record with one board of `(old, new)` changes.
fn put_state(
    out: &mut Vec<u8>,
    width: RefWidth,
    ids: (i64, i64, i64, i64),
    changes: &[(i64, i64)],
) {
    let (id, previous, next, node) = ids;
    put_name(out, "delta_state");
    for value in [id, 1, 0] {
        put_ref(out, width, INT, value);
    }
    for value in [previous, next, node, -1, -1] {
        put_ref(out, width, REF, value);
    }
    out.push(0x0b);
    put_ref(out, width, INT, 1);
    put_ref(out, width, REF, node);
    put_ref(out, width, INT, 1);
    for &(old, new) in changes {
        put_ref(out, width, INT, 1);
        put_ref(out, width, REF, old);
        put_ref(out, width, REF, new);
    }
    put_ref(out, width, INT, 0);
    put_ref(out, width, INT, 0);
    out.push(0x11);
}

fn carrier_bytes(width: RefWidth) -> Vec<u8> {
    let mut out = Vec::new();
    put_header(&mut out, width);
    put_plain(&mut out, width, "asmheader", &[]);
    put_sphere_solid(&mut out, width, 1, 7, -1, [10.0, 0.0, 0.0]);
    put_state(&mut out, width, (13, -1, 1, 0), &[(6, 1), (7, 5)]);
    put_plain(
        &mut out,
        width,
        "body",
        &[
            (REF, -1),
            (INT, 7),
            (REF, -1),
            (REF, 2),
            (REF, -1),
            (REF, -1),
        ],
    );
    put_surface(&mut out, width, [0.0, 0.0, 0.0]);
    put_state(
        &mut out,
        width,
        (12, 0, -1, 1),
        &[(-1, 1), (-1, 2), (-1, 3), (-1, 4), (-1, 5)],
    );
    out
}

/// [`read_kinds`] for `count` wants of the body of slot 1 at `state`, with a
/// work cap of `work`.
fn run(
    bytes: &[u8],
    width: RefWidth,
    state: i64,
    (count, work): (usize, usize),
) -> (
    Vec<(FeatureId, BodyKind)>,
    Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    let wants = (0..count)
        .map(|scope| want(scope, 0, state, 1))
        .collect::<Vec<_>>();
    let (kinds, losses) = run_wants(bytes, width, &wants, &WorkBudget::new(work));
    let kinds = kinds
        .into_iter()
        .map(|(position, kind)| (wants[position].feature.clone(), kind))
        .collect();
    (kinds, losses)
}

fn want(scope: usize, source: usize, state: i64, slot: i64) -> Want {
    Want {
        scope,
        feature: FeatureId::mint("f3d:model:feature#base").unwrap(),
        source,
        state,
        slot,
    }
}

fn decode_history(ctx: &DecodeContext<'_>, bytes: &[u8], width: RefWidth) -> AsmHistory {
    let mut allowance = u64::MAX;
    let mut history = super::super::decode(
        ctx,
        bytes,
        "test",
        width,
        &mut allowance,
        &WorkBudget::new(1 << 20),
    )
    .unwrap()
    .unwrap();
    history.retain_state_headers();
    history
}

/// [`read_kinds`] for `wants` of two sources that both hold the history of
/// `bytes`.
fn run_wants(
    bytes: &[u8],
    width: RefWidth,
    wants: &[Want],
    work: &WorkBudget,
) -> (
    Vec<(usize, BodyKind)>,
    Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::default()).unwrap();
    let history = decode_history(&ctx, bytes, width);
    let mut losses = Vec::new();
    let kinds = read_kinds(
        &ctx,
        &[&history, &history],
        |_| Ok(cadmpeg_asm::asm_header::parse(bytes).map(|header| (header.metadata, bytes.len()))),
        wants,
        work,
        &mut losses,
    )
    .unwrap();
    (kinds, losses)
}

fn solid() -> (FeatureId, BodyKind) {
    (
        FeatureId::mint("f3d:model:feature#base").unwrap(),
        BodyKind::Solid,
    )
}

#[test]
fn a_body_reads_at_an_earlier_state_and_at_the_last_one() {
    for width in [RefWidth::Four, RefWidth::Eight] {
        let bytes = carrier_bytes(width);
        for state in [12, 13] {
            let (kinds, losses) = run(&bytes, width, state, (1, MAX_HISTORY_BODY_WORK));
            assert!(losses.is_empty(), "{losses:?}");
            assert_eq!(kinds, [solid()], "state {state}");
        }
    }
}

#[test]
fn wants_of_interleaved_histories_and_states_read_in_feature_order() {
    let bytes = carrier_bytes(RefWidth::Four);
    // Slot 99 holds no body, state 99 does not exist, and the walk reaches
    // state 13 before state 12.
    let wants = [
        (0, 12, 1),
        (1, 12, 99),
        (0, 13, 99),
        (1, 99, 1),
        (1, 13, 1),
        (0, 12, 99),
        (0, 13, 1),
    ]
    .into_iter()
    .enumerate()
    .map(|(scope, (source, state, slot))| Want {
        feature: FeatureId::mint(format!("f3d:model:feature#{scope}")).unwrap(),
        ..want(scope, source, state, slot)
    })
    .collect::<Vec<_>>();
    let (kinds, losses) = run_wants(
        &bytes,
        RefWidth::Four,
        &wants,
        &WorkBudget::new(MAX_HISTORY_BODY_WORK),
    );
    assert_eq!(kinds, [0, 4, 6].map(|position| (position, BodyKind::Solid)));
    let expected = [(1, 12), (2, 13), (5, 12)].map(|(scope, state)| {
        F3dLossCode::FeatureHistoryBodyUndecoded.note(format!(
            "f3d:model:feature#{scope} body slot 99 state {state} has an incomplete or invalid geometry closure"
        ))
    });
    assert_eq!(losses, expected);
}

#[test]
fn the_body_cap_skips_the_last_feature_of_interleaved_histories() {
    let bytes = carrier_bytes(RefWidth::Four);
    let wants = (0..=MAX_HISTORY_BODIES)
        .map(|scope| Want {
            feature: FeatureId::mint(format!("f3d:model:feature#{scope}")).unwrap(),
            ..want(scope, scope % 2, 12, 1)
        })
        .collect::<Vec<_>>();
    let (kinds, losses) = run_wants(
        &bytes,
        RefWidth::Four,
        &wants,
        &WorkBudget::new(MAX_HISTORY_BODY_WORK),
    );
    let read = kinds
        .iter()
        .map(|(position, _)| *position)
        .collect::<Vec<_>>();
    assert_eq!(read, (0..MAX_HISTORY_BODIES).collect::<Vec<_>>());
    assert_eq!(
        losses,
        [F3dLossCode::FeatureHistoryBodyBounded.note(format!(
            "f3d:model:feature#{MAX_HISTORY_BODIES} body slot 1 state 12 exceeds the history body cap"
        ))]
    );
}

#[test]
fn the_work_cap_pays_for_features_in_order_and_for_an_archive_once() {
    let bytes = carrier_bytes(RefWidth::Four);
    let read = |states: &[i64], limit: usize| {
        let wants = states
            .iter()
            .enumerate()
            .map(|(scope, &state)| want(scope, 0, state, 1))
            .collect::<Vec<_>>();
        let work = WorkBudget::new(limit);
        let (kinds, losses) = run_wants(&bytes, RefWidth::Four, &wants, &work);
        (kinds, losses, limit - work.remaining())
    };
    let cost = |states: &[i64]| read(states, MAX_HISTORY_BODY_WORK).2;
    let again = cost(&[12, 12]) - cost(&[12]);
    assert!(0 < again && again < cost(&[12]));
    assert_eq!(cost(&[12, 12, 12]), cost(&[12, 12]) + again);
    assert_eq!(cost(&[12, 13]), cost(&[13]) + again);
    assert_eq!(cost(&[13, 12]), cost(&[12, 13]));
    for states in [[12, 13], [13, 12]] {
        let (kinds, losses, _) = read(&states, cost(&states) - 1);
        assert_eq!(kinds, [(0, BodyKind::Solid)], "states {states:?}");
        assert_eq!(
            losses,
            [F3dLossCode::FeatureHistoryBodyBounded.note(format!(
                "f3d:model:feature#base body slot 1 state {} exceeds the history body cap",
                states[1]
            ))]
        );
    }
}

#[test]
fn one_walk_holds_the_states_of_later_wants_until_their_last_read() {
    let bytes = carrier_bytes(RefWidth::Four);
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default()).unwrap();
    let history = decode_history(&ctx, &bytes, RefWidth::Four);
    let cached = history.cached_record_archive().unwrap();
    let wants = [12, 13, 12].map(|state| want(0, 0, state, 1));
    let mut tables = StateTables::new(&wants);
    for (position, held) in [vec![12, 13], vec![12], vec![]].into_iter().enumerate() {
        assert!(tables
            .at(position, &wants[position], &history, cached)
            .is_some());
        tables.release(position, &wants[position]);
        let mut states = tables.held.keys().map(|key| key.1).collect::<Vec<_>>();
        states.sort_unstable();
        assert_eq!(states, held, "after want {position}");
    }
    assert_eq!(tables.rows, 0);
}

#[test]
fn an_incomplete_body_closure_reports_the_undecoded_body() {
    for width in [RefWidth::Four, RefWidth::Eight] {
        let mut bytes = Vec::new();
        put_header(&mut bytes, width);
        put_plain(&mut bytes, width, "asmheader", &[]);
        put_sphere_solid(&mut bytes, width, 1, 7, -1, [10.0, 0.0, 0.0]);
        put_plain(&mut bytes, width, "lump", &[]);
        put_state(&mut bytes, width, (13, -1, 1, 0), &[(7, 1), (-1, 6)]);
        put_plain(
            &mut bytes,
            width,
            "body",
            &[
                (REF, -1),
                (INT, 7),
                (REF, -1),
                (REF, 6),
                (REF, -1),
                (REF, -1),
            ],
        );
        put_state(
            &mut bytes,
            width,
            (12, 0, -1, 1),
            &[(-1, 1), (-1, 2), (-1, 3), (-1, 4), (-1, 5)],
        );
        let (kinds, losses) = run(&bytes, width, 12, (1, MAX_HISTORY_BODY_WORK));
        assert!(kinds.is_empty());
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code,
            F3dLossCode::FeatureHistoryBodyUndecoded
                .note("incomplete")
                .code
        );
    }
}

#[test]
fn invalid_body_topology_reports_the_undecoded_body() {
    for width in [RefWidth::Four, RefWidth::Eight] {
        let mut bytes = Vec::new();
        put_header(&mut bytes, width);
        put_plain(&mut bytes, width, "asmheader", &[]);
        put_sphere_solid(&mut bytes, width, 1, 7, -1, [10.0, 0.0, 0.0]);
        put_plain(
            &mut bytes,
            width,
            "shell",
            &[
                (REF, -1),
                (INT, -1),
                (REF, -1),
                (REF, -1),
                (REF, -1),
                (REF, -1),
                (REF, 8),
                (REF, 2),
            ],
        );
        for owner in [3, 6] {
            put_plain(
                &mut bytes,
                width,
                "wire",
                &[
                    (REF, -1),
                    (INT, -1),
                    (REF, -1),
                    (REF, -1),
                    (REF, -1),
                    (REF, owner),
                    (REF, 9),
                ],
            );
        }
        put_plain(
            &mut bytes,
            width,
            "vertex",
            &[
                (REF, -1),
                (INT, -1),
                (REF, -1),
                (REF, -1),
                (INT, 0),
                (REF, 10),
            ],
        );
        put_fields(
            &mut bytes,
            width,
            "point",
            &[(REF, -1), (INT, -1), (REF, -1)],
        );
        bytes.push(0x13);
        for value in [0.0_f64, 0.0, 0.0] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.push(0x11);
        put_state(&mut bytes, width, (13, -1, 1, 0), &[(11, 1), (12, 3)]);
        put_plain(
            &mut bytes,
            width,
            "body",
            &[
                (REF, -1),
                (INT, 7),
                (REF, -1),
                (REF, 2),
                (REF, -1),
                (REF, -1),
            ],
        );
        put_plain(
            &mut bytes,
            width,
            "shell",
            &[
                (REF, -1),
                (INT, -1),
                (REF, -1),
                (REF, 6),
                (REF, -1),
                (REF, 4),
                (REF, 7),
                (REF, 2),
            ],
        );
        let inserted = (1..=10).map(|slot| (-1, slot)).collect::<Vec<_>>();
        put_state(&mut bytes, width, (12, 0, -1, 1), &inserted);
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default()).unwrap();
        let header = cadmpeg_asm::asm_header::parse(&bytes).unwrap();
        let mut allowance = u64::MAX;
        let history = super::super::decode(
            &ctx,
            &bytes,
            "test",
            width,
            &mut allowance,
            &WorkBudget::new(1 << 20),
        )
        .unwrap()
        .unwrap();
        let archive = super::super::decode_record_archive(&ctx, history.states(), &bytes, width)
            .unwrap()
            .unwrap();
        let mut versions = (0..=10)
            .map(|slot| (slot, slot))
            .collect::<BTreeMap<_, _>>();
        versions.insert(1, 11);
        versions.insert(3, 12);
        let table = cadmpeg_asm::history::materialize_record_table(&versions, |revision| {
            archive.get(revision)
        })
        .expect("complete historical record table");
        let subtypes = archive_subtypes(&archive, header.metadata.save_format_version);
        let brep = cadmpeg_asm::brep::decode_with_table(
            &ctx,
            &table,
            &bytes,
            (Some(&header.metadata), &subtypes),
            "f3d:history",
            crate::ids::ID_FORMAT,
            cadmpeg_asm::brep::DecodePurpose::Model,
        )
        .unwrap();
        let mut scratch = cadmpeg_ir::document::CadIr::empty();
        cadmpeg_asm::brep::transfer::transfer_into_ir(
            &ctx,
            &mut scratch,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            brep,
        )
        .unwrap();
        let body = &scratch.geometry.bodies[0];
        let Extract::Nest(topology) = extract(&ctx, &scratch.geometry, body.id.as_str()).unwrap()
        else {
            panic!("reference-closed historical nest")
        };
        assert_eq!(topology.shells.len(), 2);
        assert_eq!(topology.vertices.len(), 1);
        for shell in &topology.shells {
            assert_eq!(
                shell.free_vertices().collect::<Vec<_>>(),
                [&topology.vertices[0].id]
            );
        }
        assert!(!cadmpeg_ir::admit_closed_topology(&ctx, *topology).unwrap());
        let (kinds, losses) = run(&bytes, width, 12, (1, MAX_HISTORY_BODY_WORK));
        assert!(kinds.is_empty());
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code,
            F3dLossCode::FeatureHistoryBodyUndecoded
                .note("invalid")
                .code
        );
    }
}

#[test]
fn history_body_caps_report_the_skipped_body() {
    for (count, work, expected) in [
        (1, 0, 0),
        (
            MAX_HISTORY_BODIES + 1,
            MAX_HISTORY_BODY_WORK,
            MAX_HISTORY_BODIES,
        ),
    ] {
        let bytes = carrier_bytes(RefWidth::Eight);
        let (kinds, losses) = run(&bytes, RefWidth::Eight, 12, (count, work));
        assert_eq!(kinds.len(), expected);
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code,
            F3dLossCode::FeatureHistoryBodyBounded.note("bounded").code
        );
    }
}

#[test]
fn the_output_blob_disambiguates_equal_state_identifiers() {
    let histories = ["a", "b"].map(|source| {
        AsmHistory::new(
            format!("f3d:Breps.BlobParts/BREP.{source}:asm-history#0"),
            0,
            None,
            false,
            Vec::new(),
        )
    });
    assert_eq!(
        output_history(["f3d:brep/a/entity#1"].into_iter(), &histories, None),
        Some(histories[0].id.as_str())
    );
    assert_eq!(
        output_history(
            ["f3d:brep:entity#1"].into_iter(),
            &histories,
            Some("Breps.BlobParts/BREP.b")
        ),
        Some(histories[1].id.as_str())
    );
    assert_eq!(
        output_history(
            ["f3d:brep/a/entity#1", "f3d:brep/b/entity#2"].into_iter(),
            &histories,
            None
        ),
        None
    );
}

#[test]
fn subtype_references_follow_archive_byte_order_across_revisions() {
    use cadmpeg_asm::sab::{Record, Token};
    fn definition(index: usize, offset: usize, z: f64) -> Record {
        let mut tokens = vec![
            Token::SubtypeOpen,
            Token::Ident("exact_spl_sur".into()),
            Token::Ident("nubs".into()),
            Token::Long(1),
            Token::Long(1),
        ];
        tokens.extend([
            Token::Enum(0),
            Token::Enum(0),
            Token::Enum(0),
            Token::Enum(0),
            Token::Long(2),
            Token::Long(2),
        ]);
        for _ in 0..2 {
            tokens.extend([
                Token::Double(0.0),
                Token::Long(1),
                Token::Double(1.0),
                Token::Long(1),
            ]);
        }
        for point in [[0.0, 0.0, z], [1.0, 0.0, z], [0.0, 1.0, z], [1.0, 1.0, z]] {
            tokens.extend(point.map(Token::Double));
        }
        tokens.push(Token::SubtypeClose);
        Record {
            index,
            offset,
            len: 0,
            name: "spline-surface".into(),
            tokens: tokens.into(),
        }
    }
    let archive = crate::history_records::archive::HistoricalRecordArchive::from([
        (20, definition(9, 100, 0.0)),
        (10, definition(1, 200, 1.0)),
    ]);
    let table = archive_subtypes(&archive, None);
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    for (reference, expected_z) in [(0, 0.0), (1, 10.0)] {
        let tokens = [
            Token::SubtypeOpen,
            Token::Ident("ref".into()),
            Token::Long(reference),
            Token::SubtypeClose,
        ];
        let surface = cadmpeg_asm::nurbs::core::surface_cache_resolving_refs(&ctx, &tokens, &table)
            .unwrap()
            .unwrap();
        assert_eq!(surface.pole(0, 0).unwrap().get().z, expected_z);
    }
}

fn cube() -> Topology {
    let geometry = cadmpeg_ir::examples::unit_cube().expect("cube").geometry;
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let Extract::Nest(topology) =
        extract(&ctx, &geometry, geometry.bodies[0].id.as_str()).expect("extract cube")
    else {
        panic!("closed cube")
    };
    *topology
}

fn admitted(topology: Topology) -> bool {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    assert!(!escapes(&ctx, &topology).expect("references"));
    cadmpeg_ir::admit_closed_topology(&ctx, topology).expect("admission")
}

#[test]
fn admission_takes_valid_topology_in_any_record_order() {
    let mut cube = cube();
    assert!(admitted(cube.clone()));
    cube.faces.reverse();
    assert!(admitted(cube));
}

#[test]
fn admission_rejects_a_radial_ring_crossing_edges() {
    let mut cube = cube();
    let first_edge = cube.coedges[0].edge.clone();
    let other = cube
        .coedges
        .iter()
        .find(|coedge| coedge.edge != first_edge)
        .expect("another edge")
        .id
        .clone();
    cube.coedges[0].radial_next = other;
    assert!(!admitted(cube));
}

#[test]
fn admission_rejects_a_repeated_record() {
    let mut cube = cube();
    cube.points.push(cube.points[0].clone());
    assert!(!admitted(cube));
}

#[test]
fn admission_rejects_a_shell_of_unconnected_faces() {
    let mut cube = cube();
    let mut sides = cube.shells[0].clone();
    sides.id = cadmpeg_ir::ids::ShellId::mint("test:brep:shell#sides").expect("shell id");
    for face in &mut cube.faces {
        let id = face.id.as_str();
        if !id.ends_with("#bottom") && !id.ends_with("#top") {
            face.shell = sides.id.clone();
        }
    }
    cube.shells.push(sides);
    assert!(!admitted(cube));
}

#[test]
fn a_read_kind_serializes_no_native_record() {
    use cadmpeg_core::decode::{test_support::charged_at, ResourceDimension};

    let bytes = carrier_bytes(RefWidth::Eight);
    let ((kinds, _), serialized) = charged_at(
        ResourceDimension::RetainedBytes,
        "serialize native record",
        || run(&bytes, RefWidth::Eight, 12, (1, MAX_HISTORY_BODY_WORK)),
    );
    assert_eq!(kinds, [solid()]);
    assert_eq!(serialized, 0);
}

#[test]
fn admission_rejects_displaced_endpoints() {
    let mut cube = cube();
    cube.points[0].set_position(
        cadmpeg_ir::units::FinitePoint3::new(cadmpeg_ir::math::Point3::new(10.0, 10.0, 10.0))
            .expect("finite position"),
    );
    assert!(!admitted(cube));
}

#[test]
fn a_body_with_a_wrapped_surface_record_reads_its_kind() {
    for width in [RefWidth::Four, RefWidth::Eight] {
        let mut bytes = Vec::new();
        put_header(&mut bytes, width);
        put_plain(&mut bytes, width, "asmheader", &[]);
        put_sphere_solid(&mut bytes, width, 1, 7, -1, [10.0, 0.0, 0.0]);
        put_state(&mut bytes, width, (13, -1, 1, 0), &[(7, 1), (6, 5)]);
        put_name(&mut bytes, "End-of-ASM-History-Section");
        put_surface(&mut bytes, width, [0.0, 0.0, 0.0]);
        put_plain(
            &mut bytes,
            width,
            "body",
            &[
                (REF, -1),
                (INT, 7),
                (REF, -1),
                (REF, 2),
                (REF, -1),
                (REF, -1),
            ],
        );
        put_state(
            &mut bytes,
            width,
            (12, 0, -1, 1),
            &[(-1, 1), (-1, 2), (-1, 3), (-1, 4), (-1, 5)],
        );
        let (kinds, losses) = run(&bytes, width, 12, (1, MAX_HISTORY_BODY_WORK));
        assert!(losses.is_empty(), "{losses:?}");
        assert_eq!(kinds, [solid()]);
    }
}
