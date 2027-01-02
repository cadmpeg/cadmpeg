// SPDX-License-Identifier: Apache-2.0

use super::{keep_faces_and_carriers, walk_reachable_topology, TopologyContext};
use crate::brep::dense::{
    DenseEmit, IdCache, ReachableBits, RecordTableView, VisitedMarks, R_COEDGE, R_FACE,
};
use crate::brep::records::WireMembers;
use crate::brep::{AsmBrep, Carriers, DecodePurpose, Reachable};
use crate::fast_hash::{FastMap, FastSet};
use crate::kernel_header::RefWidth;
use crate::nurbs;
use crate::nurbs::proc_surface::DecodedProceduralSurfaceDefinition;
use crate::sab::{Record, Token};
use crate::test_support::carrier::{
    push_bilinear_sum_spline, push_ref_spline, push_solid_on_surface, push_stub_spline,
};
use crate::test_support::sab::record;
use cadmpeg_ir::geometry::revision_forms::RevisionCacheForm;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};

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
        let shells = super::shell_chain(&records[1], &by_index, &FastSet::from_iter([2]), format);
        assert_eq!(shells.len(), 1, "a face record is not a shell");
        let missing = ref_record(5, "body", &[-1, -1, -1, 7]);
        assert!(super::region_chain(&missing, &by_index, format).is_empty());
    };
}

fn index_records(records: &[Record]) -> FastMap<i64, &Record> {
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
    const FACES: usize = 1 << 12;
    const COEDGES: usize = 1 << 12;
    let shared = FACES;
    let first_coedge = FACES + 1;
    let borrowed = FACES + COEDGES + 1;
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
    records.push(ref_record(
        borrowed,
        "loop",
        &[-1, -1, -1, -1, as_ref(first_coedge), 1],
    ));
    let by_index = index_records(&records);
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .expect("test decode context");
    let view = RecordTableView::new(Some(&ctx), &records).expect("record table builds");
    let table = nurbs::toks::SubtypeTable::from_records(&records);
    let mut reach = Reachable {
        faces: (0..FACES).map(as_ref).collect(),
        ..Reachable::default()
    };
    let format = crate::asm_format!("f3d");
    let mut reach_bits = ReachableBits::from_reachable(&view, &reach);
    super::walk_reachable_topology_dense(
        TopologyContext {
            ctx: &ctx,
            by_index: &by_index,
            token_table: &table,
            shared: None,
            predecoded: None,
            purpose: DecodePurpose::Model,
            format,
        },
        &mut AsmBrep::default(),
        &records,
        &view,
        &mut Carriers::default(),
        &mut reach_bits,
        1,
    )
    .expect("shared loop is within resource limits");
    reach_bits.sync_to_reachable(&view, &mut reach);
    assert_eq!(reach.loops, FastSet::from_iter([as_ref(shared)]));
    assert_eq!(reach.coedges.len(), COEDGES);

    let mut visited = VisitedMarks::new(&view);
    let mut id_cache = IdCache::new(format, &view);
    let owner = super::loop_chain_dense(
        0,
        &records[0],
        &records,
        &view,
        &reach_bits,
        &mut visited,
        &mut id_cache,
    );
    assert_eq!(owner.len(), 1);
    let listed = (1..FACES)
        .map(|face| {
            super::loop_chain_dense(
                face,
                &records[face],
                &records,
                &view,
                &reach_bits,
                &mut visited,
                &mut id_cache,
            )
            .len()
        })
        .sum::<usize>();
    assert_eq!(listed, 0, "a loop owned by another face ends the chain");
    let ring = super::ring_coedges_dense(
        shared,
        &records[shared],
        &records,
        &view,
        &reach_bits,
        &mut visited,
        &mut id_cache,
    );
    assert_eq!(ring.len(), COEDGES);
    let borrowed_pos = view
        .pos_of(as_ref(borrowed))
        .expect("borrowed loop is present in record table");
    let first_coedge_pos = view
        .pos_of(as_ref(first_coedge))
        .expect("first coedge is present in record table");
    assert!(reach_bits.has(first_coedge_pos, R_COEDGE));
    assert_eq!(records[borrowed_pos].ref_at(4), Some(as_ref(first_coedge)));
    assert_ne!(records[first_coedge_pos].ref_at(8), Some(as_ref(borrowed)));
    assert!(super::ring_coedges_dense(
        borrowed_pos,
        &records[borrowed_pos],
        &records,
        &view,
        &reach_bits,
        &mut visited,
        &mut id_cache,
    )
    .is_empty());
}

#[test]
fn shells_sharing_one_subshell_face_chain_list_it_once_in_linear_time() {
    const SHELLS: usize = 1 << 12;
    const SUBSHELLS: usize = 1 << 12;
    const FACES: usize = 1 << 12;
    let first_subshell = SHELLS;
    let first_face = first_subshell + SUBSHELLS;
    let mut records = (0..SHELLS)
        .map(|shell| ref_record(shell, "shell", &[-1, -1, -1, -1, as_ref(first_subshell)]))
        .collect::<Vec<_>>();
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
    let view = RecordTableView::new(None, &records).expect("record table builds");
    let subshells = super::subshell_ancestor_shells_dense(&records, &view);
    let mut reach = ReachableBits::new(&view, false);
    for face in first_face..first_face + FACES {
        if let Some(pos) = view.pos_of(as_ref(face)) {
            reach.insert(pos, R_FACE);
        }
    }
    let format = crate::asm_format!("f3d");
    let mut visited = VisitedMarks::new(&view);
    let mut id_cache = IdCache::new(format, &view);
    let mut dense = DenseEmit {
        view: &view,
        reach: &mut reach,
        visited: &mut visited,
        id_cache: &mut id_cache,
    };
    let listed = records[..SHELLS]
        .iter()
        .enumerate()
        .map(|(shell_pos, shell)| {
            super::shell_faces_dense(shell_pos, shell, &records, &subshells, &mut dense).len()
        })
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
            predecoded: None,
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
            push_bilinear_sum_spline(&mut bytes, width, tolerance);
            push_solid_on_surface(&mut bytes, width, 0);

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
                    predecoded: None,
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
                    reversed_curve_refs: &FastSet::default(),
                    forward_curve_refs: &FastSet::default(),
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

fn inspected_face(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    bytes: &[u8],
    records: &[Record],
    table: Option<&nurbs::toks::SubtypeTable>,
) -> SurfaceGeometry {
    let brep = ctx
        .scratch(bytes.len(), |scratch| {
            let format = crate::asm_format!("inventor");
            crate::brep::inspect(
                scratch,
                records,
                crate::brep::DecodeOptions {
                    header: None,
                    source_bytes: Some(bytes),
                    subtypes: match table {
                        Some(table) => crate::brep::SubtypeSource::Table(table),
                        None => crate::brep::SubtypeSource::Auto,
                    },
                    stream: "stream",
                    format,
                },
            )
        })
        .expect("the inspection runs")
        .expect("the inspection fits its allowance");
    let [surface] = brep.surfaces.as_slice() else {
        panic!("{} surfaces", brep.surfaces.len());
    };
    surface.geometry.clone()
}

fn is_nurbs(geometry: &SurfaceGeometry) -> bool {
    matches!(
        geometry,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_))
    )
}

#[test]
fn a_subset_resolves_a_subtype_ref_against_the_stream_table() {
    let asm_decode_arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &asm_decode_arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .expect("test decode context");
    for width in [RefWidth::Four, RefWidth::Eight] {
        let mut bytes = Vec::new();
        push_stub_spline(&mut bytes);
        push_bilinear_sum_spline(&mut bytes, width, 0.125);
        push_ref_spline(&mut bytes, width, 1);
        push_solid_on_surface(&mut bytes, width, 2);
        let records = crate::test_support::sab::frame(&bytes, 0, bytes.len(), width).unwrap();
        assert_eq!(records.len(), 7, "{width:?}");
        let stream = nurbs::toks::SubtypeTable::from_records(&records);
        let reordered = [
            records[1].clone(),
            records[0].clone(),
            records[2].clone(),
            records[3].clone(),
            records[4].clone(),
            records[5].clone(),
            records[6].clone(),
        ];
        let swapped = inspected_face(&ctx, &bytes, &reordered, None);
        assert!(
            !is_nurbs(&swapped),
            "{width:?} slot order yielded {swapped:?}"
        );
        let solved = inspected_face(&ctx, &bytes, &reordered, Some(&stream));
        assert!(
            is_nurbs(&solved),
            "{width:?} stream table yielded {solved:?}"
        );
        let mut dropped = records.clone();
        dropped.remove(1);
        let missing = inspected_face(&ctx, &bytes, &dropped, None);
        assert!(
            !is_nurbs(&missing),
            "{width:?} dropped definition yielded {missing:?}"
        );
        let recovered = inspected_face(&ctx, &bytes, &dropped, Some(&stream));
        assert!(
            is_nurbs(&recovered),
            "{width:?} stream table yielded {recovered:?}"
        );
    }
}

#[test]
fn a_history_decode_keeps_the_shape_that_a_spline_surface_stores() {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .expect("test decode context");
    let width = RefWidth::Eight;
    let surface_on = |spline: &[u8]| {
        let mut bytes = spline.to_vec();
        push_solid_on_surface(&mut bytes, width, 0);
        let records = crate::test_support::sab::frame(&bytes, 0, bytes.len(), width).unwrap();
        let table = nurbs::toks::SubtypeTable::from_records(&records);
        let format = crate::asm_format!("f3d");
        let brep =
            crate::brep::decode_history_with_subtypes(&ctx, &records, &bytes, format, &table)
                .expect("history decode");
        let [surface] = brep.surfaces.as_slice() else {
            panic!("{} surfaces", brep.surfaces.len());
        };
        surface.geometry.clone()
    };

    let mut stored = Vec::new();
    push_bilinear_sum_spline(&mut stored, width, 0.125);
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(shape)) = surface_on(&stored) else {
        panic!("a stored shape");
    };
    // The record states centimetres.
    let corner = shape.pole(1, 1).map(cadmpeg_ir::scalar::FinitePoint3::get);
    assert_eq!(corner, Some(cadmpeg_ir::math::Point3::new(10.0, 10.0, 0.0)));

    let mut stub = Vec::new();
    push_stub_spline(&mut stub);
    assert!(matches!(
        surface_on(&stub),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None })
    ));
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
        record(1, "loop", &[-1, -1, -1, -1, 2, 0]),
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
            predecoded: None,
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
            ctx: &cadmpeg_core::decode::test_support::service_decode_context(),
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
    edge.tokens.with_mut(|tokens| {
        tokens[4] = Token::Double(0.0);
        tokens[6] = Token::Double(std::f64::consts::TAU);
    });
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
        ref_record(1, "loop", &[-1, -1, -1, -1, 2, 0]),
        ref_record(2, "coedge", &[-1, -1, -1, 2, 2, 2, 3, -1, 1]),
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
            predecoded: None,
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
        edge.tokens.with_mut(|tokens| {
            tokens[4] = Token::Double(0.0);
            tokens[6] = Token::Double(std::f64::consts::FRAC_PI_4);
        });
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
            ref_record(1, "loop", &[-1, -1, -1, -1, 2, 0]),
            ref_record(2, "coedge", &[-1, -1, -1, 2, 2, 2, 3, -1, 1]),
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
                predecoded: None,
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
                predecoded: None,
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
        .collect::<FastMap<_, _>>();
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
            predecoded: None,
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
            record(6, "pcurve", pcurve_tokens.clone()),
            record(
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
        records.push(record(8, "pcurve", pcurve_tokens.clone()));
        for reference in [
            vec![Token::Long(0)],
            vec![Token::Ident("ref".into()), Token::Long(0)],
        ] {
            let mut wrapper = pcurve_tokens[..6].to_vec();
            wrapper.extend(reference);
            wrapper.push(Token::SubtypeClose);
            records[6] = record(6, "pcurve", wrapper);
            assert_eq!(walked_pcurve(&records, &[1], pcurve), later);
        }
    }
}

fn plane_record(index: usize, origin: [f64; 3], normal: [f64; 3], u_dir: [f64; 3]) -> Record {
    record(
        index,
        "plane",
        vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            Token::Position(origin),
            Token::Vector3(normal),
            Token::Vector3(u_dir),
            Token::False,
            Token::False,
            Token::False,
            Token::False,
            Token::False,
        ],
    )
}

fn cylinder_record(index: usize, origin: [f64; 3], axis: [f64; 3], major: [f64; 3]) -> Record {
    let radius = (major[0] * major[0] + major[1] * major[1] + major[2] * major[2]).sqrt();
    record(
        index,
        "cone",
        vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            Token::Position(origin),
            Token::Vector3(axis),
            Token::Vector3(major),
            Token::Double(1.0),
            Token::False,
            Token::False,
            Token::Double(0.0),
            Token::Double(1.0),
            Token::Double(radius),
            Token::False,
            Token::False,
            Token::False,
            Token::False,
            Token::False,
        ],
    )
}

fn edge_with_endpoints(index: usize, v0: i64, t0: f64, v1: i64, t1: f64, curve: i64) -> Record {
    record(
        index,
        "edge",
        vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            Token::Ref(v0),
            Token::Double(t0),
            Token::Ref(v1),
            Token::Double(t1),
            Token::Ref(-1),
            Token::Ref(curve),
            Token::False,
        ],
    )
}

fn vertex_and_point(v_idx: usize, p_idx: usize, owner_edge: i64, pos_cm: [f64; 3]) -> [Record; 2] {
    let v = record(
        v_idx,
        "vertex",
        vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            Token::Ref(owner_edge),
            Token::Long(0),
            Token::Ref(as_ref(p_idx)),
        ],
    );
    let p = record(
        p_idx,
        "point",
        vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            Token::Position(pos_cm),
        ],
    );
    [v, p]
}

fn cacheless_int_int_cur_record(index: usize, t0: f64, t1: f64) -> Record {
    record(
        index,
        "intcurve-curve",
        vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            Token::False,
            Token::SubtypeOpen,
            Token::Ident("int_int_cur".into()),
            Token::Long(22800),
            Token::Enum(2),
            Token::True,
            Token::Double(t0),
            Token::True,
            Token::Double(t1),
            Token::Enum(1),
            Token::Ident("null_surface".into()),
            Token::Ident("null_surface".into()),
            Token::Ident("nullbs".into()),
            Token::Ident("nullbs".into()),
            Token::False,
            Token::False,
            Token::Long(0),
            Token::Long(0),
            Token::Long(0),
            Token::Long(0),
            Token::SubtypeClose,
        ],
    )
}

fn two_face_shared_edge_walk(
    surf0: Record,
    surf1: Record,
    curve: Record,
    p0_cm: [f64; 3],
    p1_cm: [f64; 3],
    range: [f64; 2],
) -> (AsmBrep, Carriers, Reachable) {
    let [v0, p0] = vertex_and_point(10, 11, 6, p0_cm);
    let [v1, p1] = vertex_and_point(12, 13, 6, p1_cm);
    let records = [
        ref_record(0, "face", &[-1, -1, -1, -1, 2, 99, -1, 8]),
        ref_record(1, "face", &[-1, -1, -1, -1, 3, 99, -1, 9]),
        ref_record(2, "loop", &[-1, -1, -1, -1, 4, 0]),
        ref_record(3, "loop", &[-1, -1, -1, -1, 5, 1]),
        ref_record(4, "coedge", &[-1, -1, -1, 4, 4, 5, 6, -1, 2]),
        ref_record(5, "coedge", &[-1, -1, -1, 5, 5, 4, 6, -1, 3]),
        edge_with_endpoints(6, 10, range[0], 12, range[1], 7),
        curve,
        surf0,
        surf1,
        v0,
        p0,
        v1,
        p1,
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
    let mut out = AsmBrep::default();
    let (mut carriers, _) = super::decode_analytic_carriers(&records).unwrap();
    let mut reach = Reachable {
        faces: FastSet::from_iter([0, 1]),
        ..Default::default()
    };
    keep_faces_and_carriers(
        TopologyContext {
            ctx: &ctx,
            by_index: &by_index,
            token_table: &table,
            shared: None,
            predecoded: None,
            purpose: DecodePurpose::Model,
            format: crate::asm_format!("f3d"),
        },
        &mut out,
        &records,
        &mut carriers,
        &mut reach,
    )
    .unwrap();
    walk_reachable_topology(
        TopologyContext {
            ctx: &ctx,
            by_index: &by_index,
            token_table: &table,
            shared: None,
            predecoded: None,
            purpose: DecodePurpose::Model,
            format: crate::asm_format!("f3d"),
        },
        &mut out,
        &mut carriers,
        &mut reach,
    )
    .unwrap();
    super::super::emit::emit_edges(
        &mut out,
        &records,
        &by_index,
        &reach,
        super::super::emit::CurveSenseRefs {
            reversed_curve_refs: &FastSet::default(),
            forward_curve_refs: &FastSet::from_iter([7]),
        },
        crate::asm_format!("f3d"),
    )
    .unwrap();
    (out, carriers, reach)
}

#[test]
fn cacheless_plane_cylinder_intcurve_recovers_exact_circle_ellipse_and_line() {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .unwrap();
    let adm: cadmpeg_ir::eval::admission::EvaluationAdmission<'_, '_> = (&ctx).into();

    let (out, carriers, reach) = two_face_shared_edge_walk(
        plane_record(8, [0.0, 0.0, 2.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        cylinder_record(9, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        cacheless_int_int_cur_record(7, 0.0, std::f64::consts::FRAC_PI_2),
        [1.0, 0.0, 2.0],
        [0.0, 1.0, 2.0],
        [0.0, std::f64::consts::FRAC_PI_2],
    );
    assert!(reach.curves.contains(&7));
    assert!(reach.undecoded_carriers.is_empty());
    assert!(out.approximated_procedural_curve_edges.is_empty());
    assert_eq!(carriers.computed_shapes, FastSet::from_iter([7]));
    let cadmpeg_ir::geometry::CurveGeometry::Solved(solved) = carriers.curve_geo.get(&7).unwrap()
    else {
        panic!("expected solved NURBS curve for plane-cylinder circle");
    };
    let mid = cadmpeg_ir::eval::decode::curve_point(adm, solved, std::f64::consts::FRAC_PI_4)
        .unwrap()
        .get();
    let s = std::f64::consts::FRAC_1_SQRT_2 * 10.0;
    assert!((mid.x - s).abs() < 1e-6 && (mid.y - s).abs() < 1e-6 && (mid.z - 20.0).abs() < 1e-6);

    let inv_sqrt2 = std::f64::consts::FRAC_1_SQRT_2;
    let (out, carriers, reach) = two_face_shared_edge_walk(
        plane_record(
            8,
            [0.0, 0.0, 0.0],
            [0.0, inv_sqrt2, inv_sqrt2],
            [1.0, 0.0, 0.0],
        ),
        cylinder_record(9, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        cacheless_int_int_cur_record(7, 0.0, std::f64::consts::FRAC_PI_2),
        [1.0, 0.0, 0.0],
        [0.0, 1.0, -1.0],
        [0.0, std::f64::consts::FRAC_PI_2],
    );
    assert!(reach.curves.contains(&7));
    assert!(out.approximated_procedural_curve_edges.is_empty());
    let cadmpeg_ir::geometry::CurveGeometry::Solved(solved) = carriers.curve_geo.get(&7).unwrap()
    else {
        panic!("expected solved NURBS ellipse");
    };
    let mid = cadmpeg_ir::eval::decode::curve_point(adm, solved, std::f64::consts::FRAC_PI_4)
        .unwrap()
        .get();
    assert!((mid.x - s).abs() < 1e-6 && (mid.y - s).abs() < 1e-6 && (mid.z + s).abs() < 1e-6);

    let (out, carriers, reach) = two_face_shared_edge_walk(
        plane_record(8, [0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        cylinder_record(9, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        cacheless_int_int_cur_record(7, 0.0, 2.0),
        [0.0, 1.0, 0.0],
        [0.0, 1.0, 2.0],
        [0.0, 2.0],
    );
    assert!(reach.curves.contains(&7));
    assert!(out.approximated_procedural_curve_edges.is_empty());
    let cadmpeg_ir::geometry::CurveGeometry::Solved(solved) = carriers.curve_geo.get(&7).unwrap()
    else {
        panic!("expected solved NURBS ruling line");
    };
    let mid = cadmpeg_ir::eval::decode::curve_point(adm, solved, 1.0)
        .unwrap()
        .get();
    assert!((mid.x).abs() < 1e-6 && (mid.y - 10.0).abs() < 1e-6 && (mid.z - 10.0).abs() < 1e-6);
}

#[test]
fn cacheless_par_int_cur_on_analytic_cylinder_recovers_exact_isoline() {
    let (out, carriers, reach) = two_face_shared_edge_walk(
        plane_record(8, [0.0, 0.0, 2.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        plane_record(9, [0.0, 0.0, 2.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        crate::test_support::cacheless_par_int_cur_record(7),
        [1.0, 0.0, 2.0],
        [0.0, 1.0, 2.0],
        [0.0, std::f64::consts::FRAC_PI_2],
    );
    assert!(reach.curves.contains(&7));
    assert!(out.approximated_procedural_curve_edges.is_empty());
    assert_eq!(carriers.computed_shapes, FastSet::from_iter([7]));
    assert!(matches!(
        carriers.curve_geo.get(&7),
        Some(cadmpeg_ir::geometry::CurveGeometry::Solved(_))
    ));
}

#[test]
fn cacheless_two_cylinder_intcurve_fits_approximation_and_names_edge() {
    let quarter = |range: f64| {
        two_face_shared_edge_walk(
            cylinder_record(8, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
            cylinder_record(9, [0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 2.0, 0.0]),
            cacheless_int_int_cur_record(7, 0.0, range),
            [1.0, 0.0, 2.0],
            [0.0, 1.0, 3.0_f64.sqrt()],
            [0.0, range],
        )
    };
    let ways_assumed = |out: &AsmBrep| {
        out.losses()
            .iter()
            .filter_map(|loss| match loss {
                crate::brep::loss::AsmLoss::IntersectionWayAssumed { curves } => Some(*curves),
                _ => None,
            })
            .sum::<usize>()
    };
    let (out, _, reach) = quarter(1.0);
    assert!(reach.curves.contains(&7));
    assert_eq!(ways_assumed(&out), 1);

    let on = |step: u32| {
        let (sine, cosine) = (std::f64::consts::FRAC_PI_2 * f64::from(step) / 1000.0).sin_cos();
        cadmpeg_ir::math::Point3::new(cosine, sine, (4.0 - sine * sine).sqrt())
    };
    let length: f64 = (0..1000).map(|step| on(step).distance(on(step + 1))).sum();
    let (out, carriers, reach) = quarter(length);
    assert_eq!(ways_assumed(&out), 0);
    assert!(reach.curves.contains(&7));
    assert!(reach.undecoded_carriers.is_empty());
    assert_eq!(out.approximated_procedural_curve_edges.len(), 1);
    assert_eq!(
        out.approximated_procedural_curve_edges[0].edge,
        out.edges[0].id
    );
    assert!(out.approximated_procedural_curve_edges[0].max_residual < 1e-2);
    let cadmpeg_ir::geometry::CurveGeometry::Solved(solved) = carriers.curve_geo.get(&7).unwrap()
    else {
        panic!("expected fitted NURBS curve for cylinder-cylinder SSI");
    };
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .unwrap();
    let adm: cadmpeg_ir::eval::admission::EvaluationAdmission<'_, '_> = (&ctx).into();
    let mid = cadmpeg_ir::eval::decode::curve_point(adm, solved, 0.5 * length)
        .unwrap()
        .get();
    assert!(mid.x > 0.0 && mid.y > 0.0);
    let r1 = (mid.x * mid.x + mid.y * mid.y).sqrt();
    let r2 = (mid.y * mid.y + mid.z * mid.z).sqrt();
    assert!((r1 - 10.0).abs() < 1e-2 && (r2 - 20.0).abs() < 1e-2);
}

#[test]
fn a_fit_without_a_surface_pair_states_its_distance_from_the_parameter_curve() {
    const SEGMENTS: u16 = 256;
    let turn = std::f64::consts::PI;
    let mut tokens = vec![
        Token::Ref(-1),
        Token::Long(-1),
        Token::Ref(-1),
        Token::False,
        Token::SubtypeOpen,
        Token::Ident("par_int_cur".into()),
        Token::Long(22800),
        Token::Enum(2),
        Token::True,
        Token::Double(0.0),
        Token::True,
        Token::Double(turn),
        Token::Enum(1),
        Token::Ident("spline".into()),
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
    // A flat patch whose parameters are its own x and y.
    for bound in [-20.0, 20.0, -20.0, 20.0] {
        tokens.extend([Token::Double(bound), Token::Long(1)]);
    }
    for (y, x) in [(-20.0, -20.0), (-20.0, 20.0), (20.0, -20.0), (20.0, 20.0)] {
        tokens.extend([x, y, 0.0].map(Token::Double));
    }
    tokens.extend([
        Token::False,
        Token::False,
        Token::False,
        Token::False,
        Token::Ident("null_surface".into()),
        Token::Ident("nubs".into()),
        Token::Long(1),
        Token::Enum(0),
        Token::Long(i64::from(SEGMENTS) + 1),
    ]);
    let angles: Vec<f64> = (0..=SEGMENTS)
        .map(|index| turn * f64::from(index) / f64::from(SEGMENTS))
        .collect();
    for &angle in &angles {
        tokens.extend([Token::Double(angle), Token::Long(1)]);
    }
    for &angle in &angles {
        let (sin, cos) = angle.sin_cos();
        tokens.extend([Token::Double(10.0 * cos), Token::Double(10.0 * sin)]);
    }
    tokens.extend([
        Token::Ident("nullbs".into()),
        Token::False,
        Token::False,
        Token::Long(0),
        Token::Long(0),
        Token::Long(0),
        Token::Long(0),
        Token::True,
        Token::False,
        Token::SubtypeClose,
    ]);
    let (out, _, reach) = two_face_shared_edge_walk(
        ref_record(8, "unread", &[-1]),
        ref_record(9, "unread", &[-1]),
        record(7, "intcurve-curve", tokens),
        [10.0, 0.0, 0.0],
        [-10.0, 0.0, 0.0],
        [0.0, turn],
    );
    assert!(reach.curves.contains(&7));
    let [approximated] = out.approximated_procedural_curve_edges.as_slice() else {
        panic!("expected one fitted edge");
    };
    let segment = turn / f64::from(SEGMENTS);
    // Sampling every knot of the degree-1 polyline places the smooth fitted
    // curve on each vertex, so the midpoint residual is the chord sagitta.
    let distance = 100.0 * segment.powi(2) / 8.0;
    assert!(
        (approximated.max_residual - distance).abs() < 1e-5,
        "{} is not {distance}",
        approximated.max_residual
    );
}

#[test]
fn unrecoverable_cacheless_intcurve_records_edge_identity() {
    let (out, _carriers, reach) = two_face_shared_edge_walk(
        plane_record(8, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        plane_record(9, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        cacheless_int_int_cur_record(7, 0.0, 1.0),
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, 1.0],
    );
    assert!(reach.undecoded_carriers.contains(&7));
    assert_eq!(out.undecoded_procedural_curve_edges.len(), 1);
    assert_eq!(
        out.undecoded_procedural_curve_edges[0].edge,
        out.edges[0].id
    );
    assert_eq!(out.undecoded_procedural_curve_edges[0].kind, "intcurve");
}

#[test]
fn parallel_intcurve_recovery_matches_serial_results_and_refusals() {
    let mut records = vec![
        plane_record(0, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        plane_record(1, [0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]),
        plane_record(2, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
    ];
    let mut faces = Vec::new();
    let mut curve_ids = Vec::new();
    for (idx, (surf_a, surf_b, y, end_x)) in
        [(0, 1, 0.0, 10.0), (0, 1, 0.0, 20.0), (0, 2, 5.0, 10.0)]
            .into_iter()
            .enumerate()
    {
        let base = 10 + idx * 12;
        let i = |off: usize| i64::try_from(base + off).expect("test index fits");
        let [v0, p0] = vertex_and_point(base + 8, base + 9, i(6), [0.0, y, 0.0]);
        let [v1, p1] = vertex_and_point(base + 10, base + 11, i(6), [end_x, y, 0.0]);
        records.extend([
            ref_record(base, "face", &[-1, -1, -1, -1, i(2), 99, -1, surf_a]),
            ref_record(base + 1, "face", &[-1, -1, -1, -1, i(3), 99, -1, surf_b]),
            ref_record(base + 2, "loop", &[-1, -1, -1, -1, i(4), i(0)]),
            ref_record(base + 3, "loop", &[-1, -1, -1, -1, i(5), i(1)]),
            ref_record(
                base + 4,
                "coedge",
                &[-1, -1, -1, i(4), i(4), i(5), i(6), -1, i(2)],
            ),
            ref_record(
                base + 5,
                "coedge",
                &[-1, -1, -1, i(5), i(5), i(4), i(6), -1, i(3)],
            ),
            edge_with_endpoints(base + 6, i(8), 0.0, i(10), 1.0, i(7)),
            cacheless_int_int_cur_record(base + 7, 0.0, 1.0),
            v0,
            p0,
            v1,
            p1,
        ]);
        faces.extend([i(0), i(1)]);
        curve_ids.push(i(7));
    }

    let run = |workers: usize, max_depth: Option<u64>| {
        let by_index = index_records(&records);
        let view = RecordTableView::new(None, &records).unwrap();
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let mut policy = cadmpeg_core::decode::DecodePolicy::default();
        if let Some(limit) = max_depth {
            policy.limits.max_recursion_depth = limit;
        }
        let (ctx, _) =
            cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let table = nurbs::toks::SubtypeTable::from_records(&records);
        let mut out = AsmBrep::default();
        let (mut carriers, _) = super::decode_analytic_carriers(&records).unwrap();
        let mut reach = Reachable {
            faces: faces.iter().copied().collect(),
            ..Default::default()
        };
        let mut reach_bits = ReachableBits::from_reachable(&view, &reach);
        for surf in [0, 1, 2] {
            reach_bits.mark_surface(view.pos_of(surf).unwrap());
        }
        let inputs = TopologyContext {
            ctx: &ctx,
            by_index: &by_index,
            token_table: &table,
            shared: None,
            predecoded: None,
            purpose: DecodePurpose::Model,
            format: crate::asm_format!("sat"),
        };
        let walk = super::walk_reachable_topology_dense(
            inputs,
            &mut out,
            &records,
            &view,
            &mut carriers,
            &mut reach_bits,
            workers,
        );
        reach_bits.sync_to_reachable(&view, &mut reach);
        (walk, carriers, out.stats, reach)
    };

    let (ok1, c1, s1, r1) = run(1, None);
    let (ok4, c4, s4, r4) = run(4, None);
    ok1.unwrap();
    ok4.unwrap();
    assert!(r1.curves.contains(&curve_ids[0]));
    assert!(r1.curves.contains(&curve_ids[1]));
    assert!(r1.undecoded_carriers.contains(&curve_ids[2]));
    assert_eq!(r1.curves, r4.curves);
    assert_eq!(r1.undecoded_carriers, r4.undecoded_carriers);
    assert_eq!(c1.computed_shapes, c4.computed_shapes);
    assert_eq!(s1.nurbs_curves, s4.nurbs_curves);
    assert_eq!(s1.procedural_curve_kinds, s4.procedural_curve_kinds);
    for id in &curve_ids[..2] {
        assert_eq!(c1.curve_geo.get(id), c4.curve_geo.get(id));
    }

    let (err1, ..) = run(1, Some(0));
    let (err4, ..) = run(4, Some(0));
    assert_eq!(err1.unwrap_err().to_string(), err4.unwrap_err().to_string());
}
