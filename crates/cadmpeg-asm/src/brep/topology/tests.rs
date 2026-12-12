// SPDX-License-Identifier: Apache-2.0

use super::{keep_faces_and_carriers, walk_reachable_topology, TopologyContext};
use crate::brep::records::WireMembers;
use crate::brep::{AsmBrep, Carriers, DecodePurpose, FastMap, FastSet, Reachable};
use crate::kernel_header::RefWidth;
use crate::nurbs;
use crate::nurbs::proc_surface::DecodedProceduralSurfaceDefinition;
use crate::sab::{Record, Token};
use cadmpeg_ir::geometry::revision_forms::RevisionCacheForm;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use std::collections::HashSet;

fn ref_record(index: usize, name: &str, refs: &[i64]) -> Record {
    Record {
        index,
        name: name.into(),
        tokens: refs.iter().copied().map(Token::Ref).collect(),
        offset: 0,
        len: 0,
    }
}

#[test]
fn chains_list_only_children_that_are_emitted() {
    let records = [
        ref_record(0, "body", &[-1, -1, -1, 1]),
        ref_record(1, "lump", &[-1, -1, -1, 3, 2, 0]),
        ref_record(2, "shell", &[-1, -1, -1, 4, -1, -1, -1, 1]),
        ref_record(3, "lump", &[-1, -1, -1, -1, -1, 9]),
        ref_record(4, "face", &[-1, -1, -1, -1]),
    ];
    let by_index = records
        .iter()
        .map(|record| {
            (
                i64::try_from(record.index).expect("test value fits"),
                record,
            )
        })
        .collect();
    let format = crate::asm_format!("f3d");
    {
        let regions = super::region_chain(&records[0], &by_index, format);
        assert_eq!(
            regions.len(),
            1,
            "a lump owned by another body ends the chain"
        );
        let shells = super::shell_chain(
            &records[1],
            &by_index,
            &std::collections::HashSet::from([2]),
            format,
        );
        assert_eq!(shells.len(), 1, "a face record is not a shell");
        let missing = ref_record(5, "body", &[-1, -1, -1, 7]);
        assert!(super::region_chain(&missing, &by_index, format).is_empty());
    };
}

fn index_records(records: &[Record]) -> std::collections::HashMap<i64, &Record> {
    records
        .iter()
        .map(|record| {
            (
                i64::try_from(record.index).expect("test value fits"),
                record,
            )
        })
        .collect()
}

fn as_ref(index: usize) -> i64 {
    i64::try_from(index).expect("test value fits")
}

#[test]
fn faces_sharing_one_loop_walk_and_list_its_ring_once() {
    // Walking the ring once per face would take 2^24 steps.
    const FACES: usize = 1 << 12;
    const COEDGES: usize = 1 << 12;
    let shared = FACES;
    let first_coedge = FACES + 1;
    let mut records = (0..FACES)
        .map(|face| ref_record(face, "face", &[-1, -1, -1, -1, as_ref(shared), 7]))
        .collect::<Vec<_>>();
    records.push(ref_record(
        shared,
        "loop",
        &[-1, -1, -1, -1, as_ref(first_coedge), 0],
    ));
    records.extend((0..COEDGES).map(|coedge| {
        let next = first_coedge + (coedge + 1) % COEDGES;
        let fields = [-1, -1, -1, as_ref(next), -1, -1, -1, -1, as_ref(shared)];
        ref_record(first_coedge + coedge, "coedge", &fields)
    }));
    let by_index = index_records(&records);
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .expect("test decode context");
    let table = nurbs::toks::SubtypeTable::from_records(&records);
    let mut reach = Reachable {
        faces: (0..FACES).map(as_ref).collect(),
        ..Reachable::default()
    };
    let format = crate::asm_format!("f3d");
    walk_reachable_topology(
        TopologyContext {
            ctx: &ctx,
            by_index: &by_index,
            token_table: &table,
            shared: None,
            purpose: DecodePurpose::Model,
            format,
        },
        &mut AsmBrep::default(),
        &mut Carriers::default(),
        &mut reach,
    )
    .expect("shared loop is within resource limits");
    assert_eq!(reach.loops, FastSet::from_iter([as_ref(shared)]));
    assert_eq!(reach.coedges.len(), COEDGES);

    let owner = super::loop_chain(&records[0], &by_index, &reach.loops, format);
    assert_eq!(owner.len(), 1);
    let listed = (1..FACES)
        .map(|face| super::loop_chain(&records[face], &by_index, &reach.loops, format).len())
        .sum::<usize>();
    assert_eq!(listed, 0, "a loop owned by another face ends the chain");
    let ring = super::ring_coedges(&records[shared], &by_index, &reach.coedges, format);
    assert_eq!(ring.len(), COEDGES);
    let borrowed = ref_record(
        FACES + COEDGES + 1,
        "loop",
        &[-1, -1, -1, -1, as_ref(first_coedge), 1],
    );
    assert!(super::ring_coedges(&borrowed, &by_index, &reach.coedges, format).is_empty());
}

#[test]
fn a_face_chain_lists_only_the_faces_its_shell_owns() {
    let records = [
        ref_record(0, "shell", &[-1, -1, -1, -1, -1, 2]),
        ref_record(1, "shell", &[-1, -1, -1, -1, -1, 2]),
        ref_record(2, "face", &[-1, -1, -1, 3, -1, 0]),
        ref_record(3, "face", &[-1, -1, -1, -1, -1, 0]),
    ];
    let by_index = index_records(&records);
    let kept = FastSet::from_iter([2, 3]);
    let format = crate::asm_format!("f3d");
    let subshells = FastMap::default();
    assert_eq!(
        super::shell_faces(&records[0], &by_index, &subshells, &kept, format).len(),
        2
    );
    assert!(super::shell_faces(&records[1], &by_index, &subshells, &kept, format).is_empty());
}

#[test]
fn shells_sharing_one_subshell_face_chain_list_it_once_in_linear_time() {
    // Walking the shared tree once per shell would list 2^24 faces.
    const SHELLS: usize = 1 << 12;
    const SUBSHELLS: usize = 1 << 12;
    const FACES: usize = 1 << 12;
    let first_subshell = SHELLS;
    let first_face = first_subshell + SUBSHELLS;
    let mut records = (0..SHELLS)
        .map(|shell| ref_record(shell, "shell", &[-1, -1, -1, -1, as_ref(first_subshell)]))
        .collect::<Vec<_>>();
    // Every subshell is a child of shell 0 and points at the same face chain.
    records.extend((0..SUBSHELLS).map(|offset| {
        let subshell = first_subshell + offset;
        let next = if offset + 1 < SUBSHELLS {
            as_ref(subshell + 1)
        } else {
            -1
        };
        ref_record(
            subshell,
            "subshell",
            &[-1, -1, -1, 0, next, -1, as_ref(first_face)],
        )
    }));
    records.extend((0..FACES).map(|offset| {
        let face = first_face + offset;
        let next = if offset + 1 < FACES {
            as_ref(face + 1)
        } else {
            -1
        };
        ref_record(face, "face", &[-1, -1, -1, next, -1, 0])
    }));
    let by_index = index_records(&records);
    let subshells = super::subshell_ancestor_shells(&records, &by_index).unwrap();
    let kept = (first_face..first_face + FACES).map(as_ref).collect();
    let format = crate::asm_format!("f3d");
    let listed = records[..SHELLS]
        .iter()
        .map(|shell| super::shell_faces(shell, &by_index, &subshells, &kept, format).len())
        .collect::<Vec<_>>();
    assert_eq!(listed[0], FACES);
    assert!(listed[1..].iter().all(|&faces| faces == 0));
}

#[test]
fn nested_subshells_list_every_face_once() {
    let records = [
        ref_record(0, "shell", &[-1, -1, -1, -1, 1, 5]),
        ref_record(1, "subshell", &[-1, -1, -1, 0, 2, 3, 6]),
        ref_record(2, "subshell", &[-1, -1, -1, 0, -1, -1, 7]),
        ref_record(3, "subshell", &[-1, -1, -1, 1, 4, -1, 8]),
        ref_record(4, "subshell", &[-1, -1, -1, 1, -1, -1, 10]),
        ref_record(5, "face", &[-1, -1, -1, -1, -1, 0]),
        ref_record(6, "face", &[-1, -1, -1, -1, -1, 0, 1]),
        ref_record(7, "face", &[-1, -1, -1, -1, -1, 2, 2]),
        ref_record(8, "face", &[-1, -1, -1, 9, -1, 0, 3]),
        ref_record(9, "face", &[-1, -1, -1, -1, -1, 3, 3]),
        ref_record(10, "face", &[-1, -1, -1, -1, -1, 4, 4]),
    ];
    let by_index = index_records(&records);
    let subshells = super::subshell_ancestor_shells(&records, &by_index).unwrap();
    let kept = (5..=10).collect();
    let format = crate::asm_format!("f3d");
    assert_eq!(
        super::shell_faces(&records[0], &by_index, &subshells, &kept, format),
        [5, 6, 8, 9, 10, 7].map(|face| super::FaceId::from(crate::brep::id(format, face)))
    );
}

#[test]
fn deep_subshell_chains_resolve_their_shell_in_linear_time() {
    // Walking upward once per subshell would take 2^31 steps.
    const DEPTH: usize = 1 << 16;
    let mut records = vec![ref_record(0, "shell", &[-1; 8])];
    records.extend(
        (1..=DEPTH)
            .map(|subshell| ref_record(subshell, "subshell", &[-1, -1, -1, as_ref(subshell - 1)])),
    );
    let cycle = DEPTH + 1;
    records.push(ref_record(
        cycle,
        "subshell",
        &[-1, -1, -1, as_ref(cycle + 1)],
    ));
    records.push(ref_record(
        cycle + 1,
        "subshell",
        &[-1, -1, -1, as_ref(cycle)],
    ));
    records.push(ref_record(
        cycle + 2,
        "subshell",
        &[-1, -1, -1, as_ref(cycle)],
    ));
    let by_index = index_records(&records);
    let shells = super::subshell_ancestor_shells(&records, &by_index).unwrap();
    assert_eq!(shells.len(), DEPTH);
    assert!((1..=DEPTH).all(|subshell| shells.get(&as_ref(subshell)) == Some(&0)));
}

fn wire_record(index: usize, next: i64, first_coedge: i64, owner: i64) -> Record {
    let mut record = ref_record(index, "wire", &[-1, -1, -1, next, first_coedge, owner, -1]);
    record.tokens = record
        .tokens
        .iter()
        .cloned()
        .chain([Token::False])
        .collect();
    record
}

/// A ring of coedges from `first`, the `i`th naming edge `edges[i]`.
fn coedge_ring(first: usize, owner: usize, edges: &[usize]) -> Vec<Record> {
    (0..edges.len())
        .map(|offset| {
            let next = first + (offset + 1) % edges.len();
            let fields = [-1, -1, -1, as_ref(next), -1, -1, as_ref(edges[offset])];
            let mut fields = fields.to_vec();
            fields.extend([-1, as_ref(owner)]);
            ref_record(first + offset, "coedge", &fields)
        })
        .collect()
}

fn collect_wires(records: &[Record]) -> (AsmBrep, crate::brep::WireShellTopology) {
    let by_index = index_records(records);
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .expect("test decode context");
    let table = nurbs::toks::SubtypeTable::from_records(records);
    let mut out = AsmBrep::default();
    let wires = super::collect_wire_topology(
        TopologyContext {
            ctx: &ctx,
            by_index: &by_index,
            token_table: &table,
            shared: None,
            purpose: DecodePurpose::Model,
            format: crate::asm_format!("f3d"),
        },
        &mut out,
        records,
        None,
        &mut Carriers::default(),
        &mut Reachable::default(),
    )
    .expect("wire topology is within resource limits");
    (out, wires)
}

fn wire_edge_count(members: &WireMembers) -> usize {
    match members {
        WireMembers::Edges(edges) => edges.len(),
        WireMembers::Vertex(_) => 1,
    }
}

#[test]
fn shells_sharing_one_wire_chain_list_it_once_in_linear_time() {
    // Walking the shared chain once per shell and the ring once per wire would
    // take 2^40 steps; scanning the edge list per coedge would take 2^31.
    const SHELLS: usize = 1 << 12;
    const WIRES: usize = 1 << 12;
    const EDGES: usize = 1 << 16;
    let first_wire = SHELLS;
    let first_coedge = first_wire + WIRES;
    let first_edge = first_coedge + EDGES;
    let mut records = (0..SHELLS)
        .map(|shell| {
            ref_record(
                shell,
                "shell",
                &[-1, -1, -1, -1, -1, -1, as_ref(first_wire)],
            )
        })
        .collect::<Vec<_>>();
    // Every wire is owned by shell 0 and starts at the same coedge ring.
    records.extend((0..WIRES).map(|offset| {
        let next = if offset + 1 < WIRES {
            as_ref(first_wire + offset + 1)
        } else {
            -1
        };
        wire_record(first_wire + offset, next, as_ref(first_coedge), 0)
    }));
    let edges = (first_edge..first_edge + EDGES).collect::<Vec<_>>();
    records.extend(coedge_ring(first_coedge, first_wire, &edges));
    records.extend(edges.iter().map(|&edge| ref_record(edge, "edge", &[-1; 9])));

    let (out, wires) = collect_wires(&records);
    let expected = edges.iter().copied().map(as_ref).collect::<Vec<_>>();
    assert_eq!(wires.wire_edges_by_shell.len(), 1);
    assert_eq!(wires.wire_edges_by_shell.get(&0), Some(&expected));
    assert_eq!(out.wire_topologies.len(), WIRES);
    assert_eq!(wire_edge_count(&out.wire_topologies[0].members), EDGES);
    assert_eq!(
        out.wire_topologies
            .iter()
            .map(|wire| wire_edge_count(&wire.members))
            .sum::<usize>(),
        EDGES
    );
}

#[test]
fn nested_wires_list_every_edge_once() {
    let mut records = vec![
        ref_record(0, "shell", &[-1, -1, -1, -1, 2, -1, 5]),
        ref_record(1, "shell", &[-1, -1, -1, -1, 4, -1, 5]),
        ref_record(2, "subshell", &[-1, -1, -1, 0, -1, 3, -1, 6]),
        ref_record(3, "subshell", &[-1, -1, -1, 2, -1, -1, -1, 8]),
        ref_record(4, "subshell", &[-1, -1, -1, 1, -1, -1, -1, 9]),
        wire_record(5, -1, 10, 0),
        wire_record(6, 7, 12, 2),
        wire_record(7, -1, 14, 2),
        wire_record(8, -1, 15, 3),
        wire_record(9, -1, 17, 4),
    ];
    records.extend(coedge_ring(10, 5, &[20, 21]));
    records.extend(coedge_ring(12, 6, &[21, 22]));
    records.extend(coedge_ring(14, 7, &[23]));
    records.extend(coedge_ring(15, 8, &[24, 20]));
    records.extend(coedge_ring(17, 9, &[25]));
    records.extend((20..=25).map(|edge| ref_record(edge, "edge", &[-1; 9])));

    let (out, wires) = collect_wires(&records);
    assert_eq!(
        wires.wire_edges_by_shell.get(&0),
        Some(&vec![20, 21, 22, 23, 24])
    );
    assert_eq!(wires.wire_edges_by_shell.get(&1), Some(&vec![25]));
    let edges_of = |index: u32| {
        out.wire_topologies
            .iter()
            .find(|wire| wire.record_index == index)
            .map(|wire| wire_edge_count(&wire.members))
    };
    assert_eq!(
        [5, 6, 7, 8, 9].map(edges_of),
        [Some(2), Some(2), Some(1), Some(2), Some(1)]
    );
    assert_eq!(out.wire_topologies.len(), 5);
}

fn ident(bytes: &mut Vec<u8>, name: &str) {
    bytes.extend_from_slice(&[0x0d, u8::try_from(name.len()).unwrap()]);
    bytes.extend_from_slice(name.as_bytes());
}

fn integer(bytes: &mut Vec<u8>, tag: u8, value: i64, width: RefWidth) {
    bytes.push(tag);
    match width {
        RefWidth::Four => bytes.extend_from_slice(&i32::try_from(value).unwrap().to_le_bytes()),
        RefWidth::Eight => bytes.extend_from_slice(&value.to_le_bytes()),
    }
}

fn double(bytes: &mut Vec<u8>, value: f64) {
    bytes.push(0x06);
    bytes.extend_from_slice(&value.to_le_bytes());
}

fn triple(bytes: &mut Vec<u8>, tag: u8, values: [f64; 3]) {
    bytes.push(tag);
    for value in values {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
}

#[test]
fn revision_sum_solved_cache_remains_a_nurbs_face_carrier() {
    let asm_decode_arena = cadmpeg_core::decode::DecodeArena::new();
    let (asm_decode_ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &asm_decode_arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .expect("test decode context");
    for width in [RefWidth::Four, RefWidth::Eight] {
        for tolerance in [0.0, 0.125] {
            let mut bytes = Vec::new();
            ident(&mut bytes, "spline");
            bytes.extend_from_slice(&[0x0b, 0x0f]);
            ident(&mut bytes, "sum_spl_sur");
            integer(&mut bytes, 0x04, 23_100, width);
            for direction in [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]] {
                ident(&mut bytes, "straight");
                triple(&mut bytes, 0x13, [0.0; 3]);
                triple(&mut bytes, 0x14, direction);
                bytes.extend_from_slice(&[0x0b, 0x0b]);
            }
            triple(&mut bytes, 0x13, [0.0; 3]);
            integer(&mut bytes, 0x15, 0, width);
            ident(&mut bytes, "nubs");
            for _ in 0..2 {
                integer(&mut bytes, 0x04, 1, width);
            }
            for _ in 0..4 {
                integer(&mut bytes, 0x15, 0, width);
            }
            for _ in 0..2 {
                integer(&mut bytes, 0x04, 2, width);
            }
            for _ in 0..2 {
                for knot in [0.0, 1.0] {
                    double(&mut bytes, knot);
                    integer(&mut bytes, 0x04, 1, width);
                }
            }
            for pole in [
                [0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [1.0, 0.0, 0.0],
                [1.0, 1.0, 0.0],
            ] {
                for coordinate in pole {
                    double(&mut bytes, coordinate);
                }
            }
            double(&mut bytes, tolerance);
            for _ in 0..6 {
                integer(&mut bytes, 0x04, 0, width);
            }
            bytes.extend_from_slice(&[0x0b, 0x10, 0x0b, 0x0b, 0x0b, 0x0b, 0x11]);
            ident(&mut bytes, "face");
            for reference in [-1, -1, -1, -1, -1, 2, -1, 0] {
                integer(&mut bytes, 0x0c, reference, width);
            }
            bytes.push(0x11);
            for (name, references) in [
                ("shell", &[-1, -1, -1, -1, -1, 1, -1, 3][..]),
                ("lump", &[-1, -1, -1, -1, 2, 4][..]),
                ("body", &[-1, -1, -1, 3][..]),
            ] {
                ident(&mut bytes, name);
                for &reference in references {
                    integer(&mut bytes, 0x0c, reference, width);
                }
                bytes.push(0x11);
            }

            let records = crate::test_support::sab::frame(&bytes, 0, bytes.len(), width).unwrap();
            let by_index = records
                .iter()
                .map(|record| {
                    (
                        i64::try_from(record.index).expect("test value fits"),
                        record,
                    )
                })
                .collect();
            let table = nurbs::toks::SubtypeTable::from_records(&records);
            let decoded = nurbs::proc_surface::procedural_surface_resolving_refs(
                &asm_decode_ctx,
                &records[0].tokens,
                &table,
            )
            .transpose()
            .expect("decode the procedural surface")
            .unwrap();
            let DecodedProceduralSurfaceDefinition::Sum {
                revision_form: Some(form),
                ..
            } = decoded.definition()
            else {
                panic!("expected a revision Sum");
            };
            assert!(matches!(form.cache, RevisionCacheForm::SolvedCache { .. }));
            assert_eq!(
                form.cache
                    .fit_tolerance()
                    .map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get),
                Some(tolerance * 10.0)
            );
            assert_eq!(decoded.cache_fit_tolerance(), Some(tolerance * 10.0));
            assert_eq!(decoded.legacy_cache_fit_tolerance(), None);

            let mut out = AsmBrep::default();
            let mut carriers = Carriers::default();
            let mut reach = Reachable::default();
            let format = crate::asm_format!("f3d");
            keep_faces_and_carriers(
                TopologyContext {
                    ctx: &asm_decode_ctx,
                    by_index: &by_index,
                    token_table: &table,
                    shared: None,
                    purpose: DecodePurpose::Model,
                    format,
                },
                &mut out,
                &records,
                &mut carriers,
                &mut reach,
            )
            .expect("generated identities are valid");
            assert_eq!(out.stats.nurbs_surfaces, 1);
            crate::brep::emit::emit_carrier_records(
                &mut out,
                &records,
                &mut carriers,
                &reach,
                crate::brep::emit::CurveSenseRefs {
                    reversed_curve_refs: &HashSet::new(),
                    forward_curve_refs: &HashSet::new(),
                },
                format,
            )
            .expect("valid carrier fixture");
            assert_eq!(out.surfaces.len(), 1);
            assert!(matches!(
                out.surfaces[0].geometry,
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_))
            ));
        }
    }
}

#[test]
fn history_pcurve_use_has_no_invented_parameter_interval() {
    let asm_decode_arena = cadmpeg_core::decode::DecodeArena::new();
    let (asm_decode_ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &asm_decode_arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .expect("test decode context");
    let record = |index, name: &str, fields: &[i64]| Record {
        index,
        name: name.into(),
        tokens: fields.iter().copied().map(Token::Ref).collect(),
        offset: 0,
        len: 0,
    };
    let records = [
        record(0, "face", &[-1, -1, -1, -1, 1]),
        record(1, "loop", &[-1, -1, -1, -1, 2]),
        record(2, "coedge", &[-1, -1, -1, 2, 2, -1, 3, -1, 1, 4]),
        record(3, "edge", &[-1; 9]),
        record(4, "pcurve", &[]),
    ];
    let by_index = records
        .iter()
        .map(|r| (i64::try_from(r.index).expect("test value fits"), r))
        .collect();
    let table = nurbs::toks::SubtypeTable::from_records(&records);
    let mut carriers = Carriers::default();
    let mut reach = Reachable {
        faces: FastSet::from_iter([0]),
        ..Reachable::default()
    };
    let mut out = AsmBrep::default();
    walk_reachable_topology(
        TopologyContext {
            ctx: &asm_decode_ctx,
            by_index: &by_index,
            token_table: &table,
            shared: None,
            purpose: DecodePurpose::History,
            format: crate::asm_format!("f3d"),
        },
        &mut out,
        &mut carriers,
        &mut reach,
    )
    .expect("history topology is within resource limits");
    super::super::emit::emit_coedges(
        &mut out,
        &records,
        crate::brep::emit::CoedgeDecodeInputs {
            token_table: &table,
            save_format_major: None,
        },
        &carriers,
        &reach,
        crate::asm_format!("f3d"),
    )
    .unwrap();
    assert_eq!(out.coedges.len(), 1);
    assert_eq!(out.coedges[0].pcurves.len(), 1);
    assert_eq!(out.coedges[0].pcurves[0].parameter_range, None);
}

#[test]
fn history_reaches_cacheless_helix_constructions_from_face_and_wire_edges() {
    let mut edge = ref_record(3, "edge", &[-1, -1, -1, 5, 0, 6, 0, -1, 4]);
    std::sync::Arc::make_mut(&mut edge.tokens)[4] = Token::Double(0.0);
    std::sync::Arc::make_mut(&mut edge.tokens)[6] = Token::Double(std::f64::consts::TAU);
    let curve = Record {
        index: 4,
        name: "intcurve-curve".into(),
        tokens: vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            Token::False,
            Token::SubtypeOpen,
            Token::Ident("helix_int_cur".into()),
            Token::Double(0.0),
            Token::Double(std::f64::consts::TAU),
            Token::Position([0.0, 0.0, 0.0]),
            Token::Position([1.0, 0.0, 0.0]),
            Token::Position([0.0, 1.0, 0.0]),
            Token::Position([0.0, 0.0, 2.0]),
            Token::Double(0.0),
            Token::Vector3([0.0, 0.0, 1.0]),
            Token::SubtypeClose,
        ]
        .into(),
        offset: 0,
        len: 0,
    };
    let records = [
        ref_record(0, "face", &[-1, -1, -1, -1, 1]),
        ref_record(1, "loop", &[-1, -1, -1, -1, 2]),
        ref_record(2, "coedge", &[-1, -1, -1, 2, 2, 2, 3]),
        edge,
        curve,
    ];
    let by_index = index_records(&records);
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .unwrap();
    let table = nurbs::toks::SubtypeTable::from_records(&records);
    for wire in [false, true] {
        let inputs = TopologyContext {
            ctx: &ctx,
            by_index: &by_index,
            token_table: &table,
            shared: None,
            purpose: DecodePurpose::History,
            format: crate::asm_format!("f3d"),
        };
        let mut out = AsmBrep::default();
        let mut carriers = Carriers::default();
        let mut reach = Reachable {
            faces: FastSet::from_iter([0]),
            ..Default::default()
        };
        if wire {
            super::keep_wire_edge(inputs, &mut out, 3, &mut carriers, &mut reach).unwrap();
        } else {
            walk_reachable_topology(inputs, &mut out, &mut carriers, &mut reach).unwrap();
        }
        assert!(reach.curves.contains(&4));
        assert!(matches!(
            carriers.curve_geo.get(&4),
            Some(cadmpeg_ir::geometry::CurveGeometry::Procedural { cache: None, .. })
        ));
        let Some(crate::brep::ProceduralCurveSource::Cacheless(definition)) =
            carriers.procedural_curve_defs.get(&4)
        else {
            panic!("helix construction");
        };
        assert!(matches!(
            definition.as_ref(),
            cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Helix(_)
        ));
    }
}

#[test]
fn a_cacheless_helix_with_a_zero_axis_states_the_radial_plane_normal_and_counts_it() {
    for (stored_axis, reversed, stated_axis, stated_minor, assumed) in [
        ([0.0, 0.0, 0.0], false, [0.0, 1.0, 0.0], [0.0, 0.0, 5.0], 1),
        ([0.0, 0.0, 0.0], true, [0.0, 1.0, 0.0], [0.0, 0.0, -5.0], 1),
        (
            [0.0, -1.0, 0.0],
            false,
            [0.0, -1.0, 0.0],
            [0.0, 0.0, 5.0],
            0,
        ),
    ] {
        let mut edge = ref_record(3, "edge", &[-1, -1, -1, 5, 0, 6, 0, -1, 4]);
        std::sync::Arc::make_mut(&mut edge.tokens)[4] = Token::Double(0.0);
        std::sync::Arc::make_mut(&mut edge.tokens)[6] = Token::Double(std::f64::consts::FRAC_PI_4);
        let curve = Record {
            index: 4,
            name: "intcurve-curve".into(),
            tokens: vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Ref(-1),
                if reversed { Token::True } else { Token::False },
                Token::SubtypeOpen,
                Token::Ident("helix_int_cur".into()),
                Token::Long(22800),
                Token::True,
                Token::Double(0.0),
                Token::True,
                Token::Double(std::f64::consts::FRAC_PI_4),
                Token::Position([1.0, 2.0, 3.0]),
                Token::Vector3([-0.5, 0.0, 0.0]),
                Token::Vector3([0.0, 0.0, 0.5]),
                Token::Vector3([0.0, -1e-10, 0.0]),
                Token::Double(0.0),
                Token::Vector3(stored_axis),
                Token::SubtypeClose,
            ]
            .into(),
            offset: 0,
            len: 0,
        };
        let records = [
            ref_record(0, "face", &[-1, -1, -1, -1, 1]),
            ref_record(1, "loop", &[-1, -1, -1, -1, 2]),
            ref_record(2, "coedge", &[-1, -1, -1, 2, 2, 2, 3]),
            edge,
            curve,
        ];
        let by_index = index_records(&records);
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &[],
            &arena,
            &cadmpeg_core::decode::DecodePolicy::default(),
        )
        .unwrap();
        let table = nurbs::toks::SubtypeTable::from_records(&records);
        for wire in [false, true] {
            let inputs = TopologyContext {
                ctx: &ctx,
                by_index: &by_index,
                token_table: &table,
                shared: None,
                purpose: DecodePurpose::Model,
                format: crate::asm_format!("f3d"),
            };
            let mut out = AsmBrep::default();
            let mut carriers = Carriers::default();
            let mut reach = Reachable {
                faces: FastSet::from_iter([0]),
                ..Default::default()
            };
            if wire {
                super::keep_wire_edge(inputs, &mut out, 3, &mut carriers, &mut reach).unwrap();
            } else {
                walk_reachable_topology(inputs, &mut out, &mut carriers, &mut reach).unwrap();
            }
            let Some(crate::brep::ProceduralCurveSource::Cacheless(definition)) =
                carriers.procedural_curve_defs.get(&4)
            else {
                panic!("helix construction");
            };
            let cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Helix(helix) =
                definition.as_ref()
            else {
                panic!("helix definition");
            };
            assert_eq!(<[f64; 3]>::from(helix.axis().get()), stated_axis);
            assert_eq!(<[f64; 3]>::from(helix.major().get()), [-5.0, 0.0, 0.0]);
            assert_eq!(<[f64; 3]>::from(helix.minor().get()), stated_minor);
            assert_eq!(out.stats.helix_axes_assumed, assumed);
            assert!(out.stats.procedural_curve_kinds.is_empty());
        }
    }
}

#[test]
fn referenced_solved_surface_keeps_a_typed_face_carrier() {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .unwrap();
    let mut cache = vec![
        Token::SubtypeOpen,
        Token::Ident("spl_sur".into()),
        Token::Ident("nubs".into()),
        Token::Long(1),
        Token::Long(1),
        Token::Enum(0),
        Token::Enum(0),
        Token::Enum(0),
        Token::Enum(0),
        Token::Long(2),
        Token::Long(2),
    ];
    for _ in 0..2 {
        cache.extend([
            Token::Double(0.0),
            Token::Long(1),
            Token::Double(1.0),
            Token::Long(1),
        ]);
    }
    for point in [[0., 0., 0.], [1., 0., 0.], [0., 1., 0.], [1., 1., 0.]] {
        cache.extend(point.map(Token::Double));
    }
    cache.extend([Token::Double(0.025), Token::SubtypeClose]);
    for named in [false, true] {
        let mut reference = vec![Token::SubtypeOpen];
        if named {
            reference.push(Token::Ident("ref".into()));
        }
        reference.extend([Token::Long(0), Token::SubtypeClose]);
        let mut definition = ref_record(0, "spline", &[]);
        definition.tokens = cache.clone().into();
        let mut surface = ref_record(1, "spline", &[]);
        surface.tokens = reference.into();
        let records = [
            definition,
            surface,
            ref_record(2, "face", &[-1, -1, -1, -1, -1, 3, -1, 1]),
        ];
        let by_index = records
            .iter()
            .map(|record| (i64::try_from(record.index).expect("record index"), record))
            .collect();
        let table = nurbs::toks::SubtypeTable::from_records(&records);
        let mut out = AsmBrep::default();
        let mut carriers = Carriers::default();
        let mut reach = Reachable::default();
        keep_faces_and_carriers(
            TopologyContext {
                ctx: &ctx,
                by_index: &by_index,
                token_table: &table,
                shared: None,
                purpose: DecodePurpose::Model,
                format: crate::asm_format!("f3d"),
            },
            &mut out,
            &records,
            &mut carriers,
            &mut reach,
        )
        .unwrap();
        assert!(matches!(
            carriers.surface_geo.get(&1),
            Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_)))
        ));
        assert!(reach.surfaces.contains(&1));
        assert!(reach.unknown_surface_records.is_empty());
        assert_eq!(out.stats.nurbs_surfaces, 1);
        assert!(reach.cached_unknown_procedural_surfaces.contains_key(&1));
    }
}

fn token_record(index: usize, name: &str, tokens: Vec<Token>) -> Record {
    Record {
        index,
        name: name.into(),
        tokens: tokens.into(),
        offset: 0,
        len: 0,
    }
}

/// The pcurve of record `pcurve` that a walk of `faces` decodes.
fn walked_pcurve(
    records: &[Record],
    faces: &[i64],
    pcurve: i64,
) -> cadmpeg_ir::geometry::pcurve::PcurveGeometry {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .expect("test decode context");
    let by_index = records
        .iter()
        .map(|record| {
            (
                i64::try_from(record.index).expect("test value fits"),
                record,
            )
        })
        .collect::<std::collections::HashMap<_, _>>();
    let table = nurbs::toks::SubtypeTable::from_records(records);
    let mut carriers = Carriers::default();
    let mut reach = Reachable {
        faces: faces.iter().copied().collect::<FastSet<_>>(),
        ..Reachable::default()
    };
    walk_reachable_topology(
        TopologyContext {
            ctx: &ctx,
            by_index: &by_index,
            token_table: &table,
            shared: None,
            purpose: DecodePurpose::Model,
            format: crate::asm_format!("f3d"),
        },
        &mut AsmBrep::default(),
        &mut carriers,
        &mut reach,
    )
    .expect("generated topology is within resource limits");
    carriers
        .pcurve_geo
        .remove(&crate::brep::PcurveRecordIndex(pcurve))
        .expect("the shared pcurve decodes")
}

#[test]
fn a_pcurve_reached_from_two_faces_takes_the_chart_of_the_later_face() {
    // Faces 0 and 1 each hold one loop of one coedge; both coedges use
    // pcurve 6. Face 1 lies on a plane whose native lengths are twice the
    // neutral ones, so the two faces give the pcurve different poles.
    let (pcurve, plane) = (6, 7);
    let face = |index: usize, surface: i64| {
        let lp = i64::try_from(index).expect("test value fits") + 2;
        ref_record(index, "face", &[-1, -1, -1, -1, lp, -1, -1, surface])
    };
    let lp = |index: usize, face: i64| ref_record(index, "loop", &[-1, -1, -1, -1, face + 4, face]);
    let coedge = |index: usize, owner: i64| {
        let this = i64::try_from(index).expect("test value fits");
        ref_record(
            index,
            "coedge",
            &[-1, -1, -1, this, -1, -1, -1, -1, owner, pcurve],
        )
    };
    let mut pcurve_tokens = vec![
        Token::Ref(-1),
        Token::Long(-1),
        Token::Ref(-1),
        Token::Long(0),
        Token::True,
        Token::SubtypeOpen,
        Token::Ident("exp_par_cur".into()),
        Token::Ident("nubs".into()),
        Token::Long(1),
        Token::Enum(0),
        Token::Long(2),
        Token::Double(0.0),
        Token::Long(1),
        Token::Double(1.0),
        Token::Long(1),
    ];
    pcurve_tokens.extend([0.5, 0.25, 1.5, 0.75].map(Token::Double));
    pcurve_tokens.push(Token::SubtypeClose);
    for name in ["exp_par_cur", "exppc"] {
        pcurve_tokens[6] = Token::Ident(name.into());
        let mut records = vec![
            face(0, -1),
            face(1, plane),
            lp(2, 0),
            lp(3, 1),
            coedge(4, 2),
            coedge(5, 3),
            token_record(6, "pcurve", pcurve_tokens.clone()),
            token_record(
                7,
                "plane",
                vec![
                    Token::Ref(-1),
                    Token::Long(-1),
                    Token::Ref(-1),
                    Token::Position([0.0, 0.0, 0.0]),
                    Token::Vector3([0.0, 0.0, 1.0]),
                    Token::Vector3([2.0, 0.0, 0.0]),
                    Token::False,
                    Token::False,
                    Token::False,
                    Token::False,
                    Token::False,
                ],
            ),
        ];
        let later = walked_pcurve(&records, &[1], pcurve);
        assert_ne!(walked_pcurve(&records, &[0], pcurve), later);
        for _ in 0..16 {
            assert_eq!(walked_pcurve(&records, &[0, 1], pcurve), later);
        }
        records.push(token_record(8, "pcurve", pcurve_tokens.clone()));
        for reference in [
            vec![Token::Long(0)],
            vec![Token::Ident("ref".into()), Token::Long(0)],
        ] {
            let mut wrapper = pcurve_tokens[..6].to_vec();
            wrapper.extend(reference);
            wrapper.push(Token::SubtypeClose);
            records[6] = token_record(6, "pcurve", wrapper);
            assert_eq!(walked_pcurve(&records, &[1], pcurve), later);
        }
    }
}
