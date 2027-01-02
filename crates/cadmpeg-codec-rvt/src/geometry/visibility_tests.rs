// SPDX-License-Identifier: Apache-2.0
//! Byte-level unit tests for visibility filters, face regions, loop losses,
//! and left-handed cone conversion in the Revit exact-geometry decoder.

use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::topology::BodyKind;
use cadmpeg_ir::{CadIr, ExternalDocument};

use crate::geometry::surfaces::RevitSurface;
use crate::geometry::traversal::collect_model_items;
use crate::geometry::{decode_element_geometry, ElementGeomCtx, GeometryStats};
use crate::ids::{self, DocKey};
use crate::loss::RvtLossCode;
use crate::reader::ObjectGraph;
use crate::space::FEET_TO_MM;

fn push_ptr(buf: &mut Vec<u8>, tok: u32, tag: u16) {
    buf.extend_from_slice(&tok.to_le_bytes());
    if tok != 0 {
        buf.extend_from_slice(&tag.to_le_bytes());
    }
}

fn push_backref(buf: &mut Vec<u8>, tok: u32) {
    buf.extend_from_slice(&tok.to_le_bytes());
}

fn push_f64s(buf: &mut Vec<u8>, vals: &[f64]) {
    for v in vals {
        buf.extend_from_slice(&v.to_le_bytes());
    }
}

fn decode_synthetic_graph(schema_bytes: &[u8], body: &[u8]) -> ObjectGraph {
    let schema = crate::schema::parse(None, schema_bytes)
        .expect("no codec error")
        .expect("schema parses");
    let limits = crate::reader::GraphLimits {
        objects: 4096,
        values: 65536,
        depth: 64,
    };
    let graph = crate::reader::decode_graph(None, body, &schema, None, &limits)
        .expect("no codec error")
        .expect("graph decodes");
    assert!(
        graph.is_complete(),
        "unconsumed bytes: {} of {}",
        graph.consumed_bytes,
        graph.total_bytes
    );
    graph
}

#[test]
fn byte_level_gcondition_int_comparison_codes() {
    use crate::test_support::{desc, SchemaBuilder};

    let mut sb = SchemaBuilder::new(true);
    let g_elem = sb.add_class("GElement", 0, &[("m_subNodes", desc(14, 0x51), None)]);
    let g_filter = sb.add_class(
        "GFilter",
        0,
        &[
            ("m_oConditions", desc(14, 0x51), None),
            ("m_subNodes", desc(14, 0x51), None),
        ],
    );
    let g_cond_int = sb.add_class(
        "GConditionInt",
        0,
        &[
            ("m_comp", desc(4, 0), None),
            ("m_param", desc(4, 0), None),
            ("m_value", desc(4, 0), None),
        ],
    );
    let g_face = sb.add_class("Face", 0, &[]);
    let g_geom = sb.add_class("Geometry", 0, &[("m_pFaces", desc(14, 0x51), None)]);
    let schema_bytes = sb.finish();

    // Eight conditional branches: (param, comp, value, expected_kept).
    let cases: [(i32, i32, i32, bool); 8] = [
        (3, 3, 3, true),  // detail == Fine
        (3, 0, 1, true),  // detail != Coarse
        (3, 3, 1, false), // detail == Coarse
        (3, 3, 2, false), // detail == Medium
        (3, 0, 3, false), // detail != Fine
        (1, 3, 3, false), // viewType == 3 (non-3D)
        (1, 0, 4, false), // viewType != 4 (excludes 3D)
        (1, 0, 1, true),  // viewType != 1
    ];

    let mut body = Vec::new();
    let mut next_tok = 1_u32;
    let mut filter_toks = Vec::new();
    let mut cond_toks = Vec::new();
    let mut geom_toks = Vec::new();
    let mut face_toks = Vec::new();
    for _ in cases {
        filter_toks.push(next_tok);
        next_tok += 1;
    }
    for _ in cases {
        cond_toks.push(next_tok);
        next_tok += 1;
    }
    for _ in cases {
        geom_toks.push(next_tok);
        next_tok += 1;
    }
    for _ in cases {
        face_toks.push(next_tok);
        next_tok += 1;
    }

    // Root GElement
    body.extend_from_slice(&g_elem.to_le_bytes());
    body.extend_from_slice(&u32::try_from(cases.len()).unwrap().to_le_bytes());
    for &ft in &filter_toks {
        push_ptr(&mut body, ft, g_filter);
    }
    // Queued GFilter objects
    for i in 0..cases.len() {
        body.extend_from_slice(&1_u32.to_le_bytes());
        push_ptr(&mut body, cond_toks[i], g_cond_int);
        body.extend_from_slice(&1_u32.to_le_bytes());
        push_ptr(&mut body, geom_toks[i], g_geom);
    }
    // Queued GConditionInt and Geometry objects (FIFO order matches GFilter emissions)
    for (i, &(param, comp, value, _)) in cases.iter().enumerate() {
        body.extend_from_slice(&comp.to_le_bytes());
        body.extend_from_slice(&param.to_le_bytes());
        body.extend_from_slice(&value.to_le_bytes());
        body.extend_from_slice(&1_u32.to_le_bytes());
        push_ptr(&mut body, face_toks[i], g_face);
    }

    let graph = decode_synthetic_graph(&schema_bytes, &body);
    let collected = collect_model_items(&graph);
    let kept_tokens: Vec<u32> = collected
        .solids
        .iter()
        .map(|&idx| graph.objects[idx].token)
        .collect();
    let expected_tokens: Vec<u32> = cases
        .iter()
        .zip(geom_toks.iter())
        .filter_map(|(&(_, _, _, keep), &tok)| keep.then_some(tok))
        .collect();
    assert_eq!(kept_tokens, expected_tokens);
    assert_eq!(collected.skipped_detail_branches, 3);
    assert_eq!(collected.skipped_view_branches, 2);
}

#[test]
fn byte_level_hidden_geometry_flags_excluded() {
    use crate::test_support::{desc, SchemaBuilder};

    let mut sb = SchemaBuilder::new(true);
    let g_elem = sb.add_class("GElement", 0, &[("m_subNodes", desc(14, 0x51), None)]);
    let g_info = sb.add_class("GInfo", 0, &[("m_flags", desc(4, 0), None)]);
    let g_face = sb.add_class("Face", 0, &[]);
    let g_geom = sb.add_class(
        "Geometry",
        0,
        &[
            ("m_GInfo", desc(14, 0), Some(g_info)),
            ("m_pFaces", desc(14, 0x51), None),
        ],
    );
    let schema_bytes = sb.finish();

    let flags_cases: [(i32, bool); 5] = [
        (0x8_c004, true),
        (0x8_8004, true),
        (0x8_c020, true),
        (0x8_c0e4, false),
        (0x8_80e4, false),
    ];

    let mut body = Vec::new();
    body.extend_from_slice(&g_elem.to_le_bytes());
    body.extend_from_slice(&u32::try_from(flags_cases.len()).unwrap().to_le_bytes());
    for i in 0..flags_cases.len() {
        push_ptr(&mut body, u32::try_from(i + 1).unwrap(), g_geom);
    }
    for (i, &(flags, _)) in flags_cases.iter().enumerate() {
        body.extend_from_slice(&flags.to_le_bytes());
        body.extend_from_slice(&1_u32.to_le_bytes());
        push_ptr(&mut body, u32::try_from(100 + i).unwrap(), g_face);
    }

    let graph = decode_synthetic_graph(&schema_bytes, &body);
    let collected = collect_model_items(&graph);
    let kept_tokens: Vec<u32> = collected
        .solids
        .iter()
        .map(|&idx| graph.objects[idx].token)
        .collect();
    let expected_tokens: Vec<u32> = flags_cases
        .iter()
        .enumerate()
        .filter_map(|(i, &(_, keep))| keep.then_some(u32::try_from(i + 1).unwrap()))
        .collect();
    assert_eq!(kept_tokens, expected_tokens);
    assert_eq!(collected.skipped_helper_nodes, 2);
}

#[test]
fn byte_level_face_regions_take_over_edges_and_fallback_on_gap() {
    use crate::test_support::{desc, SchemaBuilder};

    fn add_box_with_regions(split_regions: bool, gap_region: bool) -> (Vec<u8>, Vec<u8>) {
        type BoxFaceDef = ([f64; 3], [f64; 3], [f64; 3], [usize; 4]);
        type RegEdge = (
            u32,
            u32,
            u32,
            u32,
            u32,
            [f64; 2],
            [f64; 2],
            [f64; 2],
            [f64; 2],
        );
        struct RegSpec {
            parent_fi: usize,
            style_id: i64,
            face_tok: u32,
            surf_tok: u32,
            loop_tok: u32,
            edges: Vec<RegEdge>,
        }
        let mut sb = SchemaBuilder::new(true);
        let g_elem = sb.add_class("GElement", 0, &[("m_subNodes", desc(14, 0x51), None)]);
        let g_geom = sb.add_class(
            "Geometry",
            0,
            &[
                ("m_pFaces", desc(14, 0x51), None),
                ("m_pEdges", desc(14, 0x51), None),
            ],
        );
        let g_face = sb.add_class(
            "Face",
            0,
            &[
                ("m_faceFlags_v9", desc(4, 0), None),
                ("m_renderStyleId", desc(11, 0), None),
                ("m_pSurf", desc(14, 0x01), None),
                ("m_pFirstLoop", desc(14, 0x01), None),
                ("m_faceRegions", desc(14, 0x51), None),
            ],
        );
        let g_plane = sb.add_class_fixed_fields(
            "Plane",
            0,
            &[
                ("m_orientFlag", desc(1, 0), None, None),
                ("m_origin", desc(7, 0x10), Some(3), None),
                ("m_xVec", desc(7, 0x10), Some(3), None),
                ("m_yVec", desc(7, 0x10), Some(3), None),
            ],
        );
        let g_loop = sb.add_class_fixed_fields(
            "EdgeLoop",
            0,
            &[
                ("m_next", desc(14, 0x03), None, None),
                ("m_nextLoop", desc(14, 0x03), None, None),
                ("m_pFace", desc(14, 0x03), None, None),
            ],
        );
        let g_uv = sb.add_class_nested_f64_2x2("UVPair", "uv");
        let g_edge_real = sb.add_class_fixed_fields(
            "Edge",
            0,
            &[
                ("m_pFace", desc(14, 0x13), Some(2), None),
                ("m_next", desc(14, 0x13), Some(2), None),
                (
                    "m_firstAndLastEdgePnts",
                    desc(14, 0x10),
                    Some(2),
                    Some(g_uv),
                ),
            ],
        );
        let raw_schema = sb.finish();
        let _ = (g_geom, g_face, g_plane, g_loop);

        let verts: [[f64; 3]; 8] = [
            [0.0, 0.0, 0.0],
            [2.0, 0.0, 0.0],
            [2.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            [2.0, 0.0, 1.0],
            [2.0, 1.0, 1.0],
            [0.0, 1.0, 1.0],
        ];
        // Six outward-oriented planes: z=0, z=1, y=0, x=2, y=1, x=0.
        let face_defs: [BoxFaceDef; 6] = [
            (
                [0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [1.0, 0.0, 0.0],
                [0, 3, 2, 1],
            ),
            (
                [0.0, 0.0, 1.0],
                [1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [4, 5, 6, 7],
            ),
            (
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0],
                [0, 1, 5, 4],
            ),
            (
                [2.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [0.0, 0.0, 1.0],
                [1, 2, 6, 5],
            ),
            (
                [2.0, 1.0, 0.0],
                [-1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0],
                [2, 3, 7, 6],
            ),
            (
                [0.0, 1.0, 0.0],
                [0.0, -1.0, 0.0],
                [0.0, 0.0, 1.0],
                [3, 0, 4, 7],
            ),
        ];
        let proj = |orig: [f64; 3], xv: [f64; 3], yv: [f64; 3], p: [f64; 3]| -> [f64; 2] {
            let d = [p[0] - orig[0], p[1] - orig[1], p[2] - orig[2]];
            [
                d[0] * xv[0] + d[1] * xv[1] + d[2] * xv[2],
                d[0] * yv[0] + d[1] * yv[1] + d[2] * yv[2],
            ]
        };

        // Token allocation: 1=geom, 10..15=faces, 20..25=planes, 30..35=loops, 40..51=edges.
        let mut edge_by_verts = std::collections::BTreeMap::<(usize, usize), usize>::new();
        let mut p_edges: Vec<(usize, usize, usize, usize, usize, usize)> = Vec::new();
        let mut face_edge_slots: Vec<Vec<(usize, usize)>> = vec![Vec::new(); 6];
        for (fi, &(_, _, _, cs)) in face_defs.iter().enumerate() {
            for k in 0..4 {
                let a = cs[k];
                let b = cs[(k + 1) % 4];
                let key = (a.min(b), a.max(b));
                if let Some(&ei) = edge_by_verts.get(&key) {
                    p_edges[ei].3 = fi;
                    face_edge_slots[fi].push((ei, 1));
                } else {
                    let ei = p_edges.len();
                    edge_by_verts.insert(key, ei);
                    p_edges.push((a, b, fi, usize::MAX, 40 + ei, 0));
                    face_edge_slots[fi].push((ei, 0));
                }
            }
        }
        let mut next_tok = 100_u32;
        let mut reg_specs: Vec<RegSpec> = Vec::new();

        let mut add_split_pair = |parent_fi: usize, split_z: f64, s0: i64, s1: i64, top_z: f64| {
            let (orig, xv, yv, cs) = face_defs[parent_fi];
            let p0 = verts[cs[0]];
            let p1 = verts[cs[1]];
            let p0m = [p0[0], p0[1], split_z];
            let p1m = [p1[0], p1[1], split_z];
            let p0t = [p0[0], p0[1], top_z];
            let p1t = [p1[0], p1[1], top_z];
            let q0 = [p0, p1, p1m, p0m];
            let q1 = [p0m, p1m, p1t, p0t];
            let f0t = next_tok;
            next_tok += 1;
            let f1t = next_tok;
            next_tok += 1;
            let sf0t = next_tok;
            next_tok += 1;
            let sf1t = next_tok;
            next_tok += 1;
            let l0t = next_tok;
            next_tok += 1;
            let l1t = next_tok;
            next_tok += 1;
            // Shared internal seam edge between f0 and f1.
            let seam_tok = next_tok;
            next_tok += 1;
            let mut e_r0 = [0_u32; 4];
            let mut e_r1 = [0_u32; 4];
            for k in 0..4 {
                e_r0[k] = if k == 2 {
                    seam_tok
                } else {
                    let t = next_tok;
                    next_tok += 1;
                    t
                };
                e_r1[k] = if k == 0 {
                    seam_tok
                } else {
                    let t = next_tok;
                    next_tok += 1;
                    t
                };
            }
            let mut r0_edges = Vec::new();
            for k in 0..4 {
                let a = proj(orig, xv, yv, q0[k]);
                let b = proj(orig, xv, yv, q0[(k + 1) % 4]);
                let nxt0 = if k < 3 { e_r0[k + 1] } else { l0t };
                let (other_f, nxt1, ua, ub) = if k == 2 {
                    (f1t, e_r1[1], a, b)
                } else {
                    (0, 0, [0.0, 0.0], [0.0, 0.0])
                };
                r0_edges.push((e_r0[k], f0t, other_f, nxt0, nxt1, a, b, ua, ub));
            }
            let mut r1_edges = Vec::new();
            for k in 1..4 {
                let a = proj(orig, xv, yv, q1[k]);
                let b = proj(orig, xv, yv, q1[(k + 1) % 4]);
                let nxt0 = if k < 3 { e_r1[k + 1] } else { l1t };
                r1_edges.push((e_r1[k], f1t, 0, nxt0, 0, a, b, [0.0, 0.0], [0.0, 0.0]));
            }
            reg_specs.push(RegSpec {
                parent_fi,
                style_id: s0,
                face_tok: f0t,
                surf_tok: sf0t,
                loop_tok: l0t,
                edges: r0_edges,
            });
            reg_specs.push(RegSpec {
                parent_fi,
                style_id: s1,
                face_tok: f1t,
                surf_tok: sf1t,
                loop_tok: l1t,
                edges: r1_edges,
            });
        };

        if split_regions {
            // Split face 2 (y=0) at z=0.3 and adjacent face 3 (x=2) at z=0.7
            // so their shared vertical edge has two distinct split positions.
            add_split_pair(2, 0.3, 501, 502, 1.0);
            add_split_pair(3, 0.7, 503, 504, 1.0);
        } else if gap_region {
            // Top region ends at z=0.8 instead of z=1.0, leaving a coverage gap.
            add_split_pair(2, 0.3, 501, 502, 0.8);
        }

        // Write FIFO binary stream for GElement -> Geometry -> (Faces, Edges).
        let mut body = Vec::new();
        body.extend_from_slice(&g_elem.to_le_bytes());
        body.extend_from_slice(&1_u32.to_le_bytes());
        push_ptr(&mut body, 1, g_geom);

        // Geometry
        body.extend_from_slice(&6_u32.to_le_bytes());
        for fi in 0..6_u32 {
            push_ptr(&mut body, 10 + fi, g_face);
        }
        let all_region_edges: usize = reg_specs.iter().flat_map(|r| r.edges.iter()).count();
        let _ = all_region_edges;
        // Collect unique extra edges with explicit (tok, f0, f1, next0, next1, uv0_0, uv0_1, uv1_0, uv1_1).
        let mut seam_fix = std::collections::HashMap::<u32, (u32, u32)>::new();
        for pair in reg_specs.chunks(2) {
            if pair.len() == 2 {
                let seam_tok = pair[0].edges[2].0;
                // Side 1 belongs to pair[1] (r1): its seam edge is first in r1's loop, next is pair[1].edges[0].0.
                seam_fix.insert(seam_tok, (pair[1].face_tok, pair[1].edges[0].0));
            }
        }
        let mut uniq_extra = Vec::new();
        let mut seen_extra = std::collections::HashSet::new();
        for r in &reg_specs {
            for e in &r.edges {
                if seen_extra.insert(e.0) {
                    let (f1, n1) = seam_fix.get(&e.0).copied().unwrap_or((e.2, e.4));
                    uniq_extra.push((e.0, e.1, f1, e.3, n1, e.5, e.6, e.7, e.8));
                }
            }
        }
        body.extend_from_slice(
            &u32::try_from(p_edges.len() + uniq_extra.len())
                .unwrap()
                .to_le_bytes(),
        );
        for e in &p_edges {
            push_ptr(&mut body, u32::try_from(e.4).unwrap(), g_edge_real);
        }
        for e in &uniq_extra {
            push_ptr(&mut body, e.0, g_edge_real);
        }

        // Queued level 2: 6 parent Face objects, then 12 parent Edge objects, then extra Edge objects.
        for fi in 0..6_usize {
            let regs_for_fi: Vec<&RegSpec> =
                reg_specs.iter().filter(|r| r.parent_fi == fi).collect();
            body.extend_from_slice(&4_i32.to_le_bytes());
            body.extend_from_slice(&i64::try_from(200 + fi).unwrap().to_le_bytes());
            push_ptr(&mut body, u32::try_from(20 + fi).unwrap(), g_plane);
            push_ptr(&mut body, u32::try_from(30 + fi).unwrap(), g_loop);
            body.extend_from_slice(&u32::try_from(regs_for_fi.len()).unwrap().to_le_bytes());
            for r in regs_for_fi {
                push_ptr(&mut body, r.face_tok, g_face);
            }
        }
        // Build next pointers for parent edges.
        let mut p_next = vec![[0_u32; 2]; p_edges.len()];
        for (fi, list) in face_edge_slots.iter().enumerate() {
            let l_tok = u32::try_from(30 + fi).unwrap();
            for pos in 0..list.len() {
                let (ei, side) = list[pos];
                let nxt = if pos + 1 < list.len() {
                    u32::try_from(p_edges[list[pos + 1].0].4).unwrap()
                } else {
                    l_tok
                };
                p_next[ei][side] = nxt;
            }
        }
        for (ei, &(a, b, f0, f1, _, _)) in p_edges.iter().enumerate() {
            push_backref(&mut body, u32::try_from(10 + f0).unwrap());
            push_backref(&mut body, u32::try_from(10 + f1).unwrap());
            push_backref(&mut body, p_next[ei][0]);
            push_backref(&mut body, p_next[ei][1]);
            let (o0, x0, y0, _) = face_defs[f0];
            let (o1, x1, y1, _) = face_defs[f1];
            let ua0 = proj(o0, x0, y0, verts[a]);
            let ua1 = proj(o1, x1, y1, verts[a]);
            let ub0 = proj(o0, x0, y0, verts[b]);
            let ub1 = proj(o1, x1, y1, verts[b]);
            push_f64s(
                &mut body,
                &[
                    ua0[0], ua0[1], ua1[0], ua1[1], ub0[0], ub0[1], ub1[0], ub1[1],
                ],
            );
        }
        for e in &uniq_extra {
            push_backref(&mut body, e.1);
            push_backref(&mut body, e.2);
            push_backref(&mut body, e.3);
            push_backref(&mut body, e.4);
            let uv00 = e.5;
            let uv01 = e.7;
            let uv10 = e.6;
            let uv11 = e.8;
            push_f64s(
                &mut body,
                &[
                    uv00[0], uv00[1], uv01[0], uv01[1], uv10[0], uv10[1], uv11[0], uv11[1],
                ],
            );
        }

        // Queued level 3: for each parent Face: Plane, EdgeLoop, and any region Faces (in FIFO order).
        for fi in 0..6_usize {
            let (orig, xv, yv, _) = face_defs[fi];
            body.push(1); // orientFlag
            push_f64s(&mut body, &orig);
            push_f64s(&mut body, &xv);
            push_f64s(&mut body, &yv);
            // EdgeLoop
            push_backref(
                &mut body,
                u32::try_from(p_edges[face_edge_slots[fi][0].0].4).unwrap(),
            );
            push_backref(&mut body, 0);
            push_backref(&mut body, u32::try_from(10 + fi).unwrap());
            // Region Faces owned by this parent face
            for r in reg_specs.iter().filter(|r| r.parent_fi == fi) {
                body.extend_from_slice(&5_i32.to_le_bytes());
                body.extend_from_slice(&r.style_id.to_le_bytes());
                push_ptr(&mut body, r.surf_tok, g_plane);
                push_ptr(&mut body, r.loop_tok, g_loop);
                body.extend_from_slice(&0_u32.to_le_bytes());
            }
        }
        // Queued level 4: for each region Face: Plane, EdgeLoop.
        for pair in reg_specs.chunks(2) {
            if pair.len() != 2 {
                continue;
            }
            for (k, r) in pair.iter().enumerate() {
                let (orig, xv, yv, _) = face_defs[r.parent_fi];
                body.push(1);
                push_f64s(&mut body, &orig);
                push_f64s(&mut body, &xv);
                push_f64s(&mut body, &yv);
                // First edge of r0 is r0.edges[0].0; first edge of r1 is the shared seam pair[0].edges[2].0.
                let first_e = if k == 0 {
                    r.edges[0].0
                } else {
                    pair[0].edges[2].0
                };
                push_backref(&mut body, first_e);
                push_backref(&mut body, 0);
                push_backref(&mut body, r.face_tok);
            }
        }

        let _ = g_geom;
        (raw_schema, body)
    }

    // Case A: conformal split regions across adjacent faces with different split heights.
    let (schema_a, body_a) = add_box_with_regions(true, false);
    let graph_a = decode_synthetic_graph(&schema_a, &body_a);
    let mut ir_a = CadIr::empty();
    let mut stats_a = GeometryStats::default();
    let mut losses_a = Vec::new();
    let def_a = ids::inplace_definition_id(DocKey::Main, 7001);
    let out_a = decode_element_geometry(
        &ElementGeomCtx {
            doc: DocKey::Main,
            elem_id: 7001,
            owner_class: "FamilySymbol",
            owner_def: &def_a,
            gstyle_categories: None,
        },
        &graph_a,
        &mut ir_a,
        &mut stats_a,
        &mut losses_a,
    );
    assert!(losses_a.is_empty(), "unexpected losses: {losses_a:?}");
    assert_eq!(out_a.bodies.len(), 1);
    assert_eq!(ir_a.geometry.bodies[0].kind, BodyKind::Solid);
    assert_eq!(stats_a.laminar_edges, 0);
    assert_eq!(stats_a.faces, 8);
    assert_eq!(stats_a.edges, 18);
    let styles: Vec<Option<i64>> = out_a
        .face_materials
        .iter()
        .map(|(_, m)| m.render_style_id)
        .collect();
    assert!(styles.contains(&Some(501)) && styles.contains(&Some(502)));
    assert!(styles.contains(&Some(503)) && styles.contains(&Some(504)));
    let root_id = ids::root_definition_id();
    let occ_a = ids::occurrence_id(DocKey::Main, 7001, 0);
    let mut root_a = ProductDefinition::root(root_id.clone(), ExternalDocument::default());
    root_a.kind = Some(ProductDefinitionKind::Assembly);
    root_a.occurrences.push(occ_a.clone());
    let mut pd_a = ProductDefinition::new(def_a.clone(), Storage::Embedded);
    pd_a.kind = Some(ProductDefinitionKind::Part);
    pd_a.bodies.push(out_a.bodies[0].clone());
    ir_a.model.product_definitions.push(root_a);
    ir_a.model.product_definitions.push(pd_a);
    ir_a.model
        .occurrences
        .push(Occurrence::new(occ_a, def_a, None));
    crate::decode::sort_and_dedup_ir(&mut ir_a);
    let rep_a = cadmpeg_check::validate::validate_neutral(&ir_a).expect("validate");
    assert!(rep_a.findings.is_empty(), "findings: {:?}", rep_a.findings);

    // Case B: incomplete regions leave a coverage gap -> keep whole parent face and report loss.
    let (schema_b, body_b) = add_box_with_regions(false, true);
    let graph_b = decode_synthetic_graph(&schema_b, &body_b);
    let mut ir_b = CadIr::empty();
    let mut stats_b = GeometryStats::default();
    let mut losses_b = Vec::new();
    let def_b = ids::inplace_definition_id(DocKey::Main, 7002);
    let out_b = decode_element_geometry(
        &ElementGeomCtx {
            doc: DocKey::Main,
            elem_id: 7002,
            owner_class: "FamilySymbol",
            owner_def: &def_b,
            gstyle_categories: None,
        },
        &graph_b,
        &mut ir_b,
        &mut stats_b,
        &mut losses_b,
    );
    assert_eq!(out_b.bodies.len(), 1);
    assert_eq!(ir_b.geometry.bodies[0].kind, BodyKind::Solid);
    assert_eq!(stats_b.laminar_edges, 0);
    assert_eq!(stats_b.faces, 6);
    assert!(losses_b
        .iter()
        .any(|l| RvtLossCode::FaceRegionsDropped.matches(l)));
}

#[test]
fn left_handed_cone_surf_preserves_point_map() {
    let cone_rvt = RevitSurface::Cone {
        center_ft: [1.5, 0.0, 0.0],
        x_vec: [0.0, 1.0, 0.0],
        y_vec: [0.0, 0.0, 1.0],
        z_vec: [-1.0, 0.0, 0.0],
        half_angle: 0.2,
        orient_flag: true,
    };
    let converted = cone_rvt.to_cadir().expect("left-handed cone converts");
    assert!(converted.flip_normal);
    let SolvedSurfaceGeometry::Cone(cone) = &converted.geometry else {
        panic!("expected Cone surface");
    };
    for uv in [[-1.0, 1.4], [0.0, 1.6], [1.2, 1.5]] {
        let p_ft = cone_rvt.eval_ft(uv).expect("rvt eval");
        let p_mm = [
            p_ft[0] * FEET_TO_MM,
            p_ft[1] * FEET_TO_MM,
            p_ft[2] * FEET_TO_MM,
        ];
        let [u_c, v_c] = converted.param_map.map_uv(uv);
        let r = cone.radius().get() + v_c * cone.half_angle().get().tan();
        let (su, cu) = libm::sincos(u_c);
        let ax = cone.frame().axis().as_raw();
        let rx = cone.frame().reference().as_raw();
        let ry = ax.cross(*rx);
        let orig = cone.origin().get();
        let q = [
            orig.x + v_c * ax.x + r * (cu * rx.x + su * ry.x),
            orig.y + v_c * ax.y + r * (cu * rx.y + su * ry.y),
            orig.z + v_c * ax.z + r * (cu * rx.z + su * ry.z),
        ];
        let err =
            ((q[0] - p_mm[0]).powi(2) + (q[1] - p_mm[1]).powi(2) + (q[2] - p_mm[2]).powi(2)).sqrt();
        assert!(err < 1.0e-9, "uv={uv:?} err={err} p={p_mm:?} q={q:?}");
    }
}

#[test]
fn byte_level_empty_and_unchainable_loops_report_loss_and_open_solid() {
    use crate::test_support::{desc, SchemaBuilder};

    // Case A: Face with non-null m_pFirstLoop pointing to an EdgeLoop with null m_next.
    {
        let mut sb = SchemaBuilder::new(true);
        let g_elem = sb.add_class("GElement", 0, &[("m_subNodes", desc(14, 0x51), None)]);
        let g_geom = sb.add_class(
            "Geometry",
            0,
            &[
                ("m_pFaces", desc(14, 0x51), None),
                ("m_pEdges", desc(14, 0x51), None),
            ],
        );
        let g_face = sb.add_class(
            "Face",
            0,
            &[
                ("m_faceFlags_v9", desc(4, 0), None),
                ("m_renderStyleId", desc(11, 0), None),
                ("m_pSurf", desc(14, 0x01), None),
                ("m_pFirstLoop", desc(14, 0x01), None),
            ],
        );
        let g_plane = sb.add_class_fixed_fields(
            "Plane",
            0,
            &[
                ("m_orientFlag", desc(1, 0), None, None),
                ("m_origin", desc(7, 0x10), Some(3), None),
                ("m_xVec", desc(7, 0x10), Some(3), None),
                ("m_yVec", desc(7, 0x10), Some(3), None),
            ],
        );
        let g_loop = sb.add_class_fixed_fields(
            "EdgeLoop",
            0,
            &[
                ("m_next", desc(14, 0x03), None, None),
                ("m_nextLoop", desc(14, 0x03), None, None),
                ("m_pFace", desc(14, 0x03), None, None),
            ],
        );
        let schema_bytes = sb.finish();

        let mut body = Vec::new();
        body.extend_from_slice(&g_elem.to_le_bytes());
        body.extend_from_slice(&1_u32.to_le_bytes());
        push_ptr(&mut body, 1, g_geom);
        // Geometry
        body.extend_from_slice(&1_u32.to_le_bytes());
        push_ptr(&mut body, 10, g_face);
        body.extend_from_slice(&0_u32.to_le_bytes());
        // Face
        body.extend_from_slice(&4_i32.to_le_bytes());
        body.extend_from_slice(&(-1_i64).to_le_bytes());
        push_ptr(&mut body, 20, g_plane);
        push_ptr(&mut body, 30, g_loop);
        // Plane
        body.push(1);
        push_f64s(&mut body, &[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
        // EdgeLoop with null m_next
        push_backref(&mut body, 0);
        push_backref(&mut body, 0);
        push_backref(&mut body, 10);

        let graph = decode_synthetic_graph(&schema_bytes, &body);
        let mut ir = CadIr::empty();
        let mut stats = GeometryStats::default();
        let mut losses = Vec::new();
        let def = ids::inplace_definition_id(DocKey::Main, 7101);
        let out = decode_element_geometry(
            &ElementGeomCtx {
                doc: DocKey::Main,
                elem_id: 7101,
                owner_class: "FamilySymbol",
                owner_def: &def,
                gstyle_categories: None,
            },
            &graph,
            &mut ir,
            &mut stats,
            &mut losses,
        );
        assert!(out.bodies.is_empty());
        assert!(
            losses
                .iter()
                .any(|l| RvtLossCode::FaceBoundaryUnstated.matches(l)),
            "expected FaceBoundaryUnstated, got {losses:?}"
        );
    }

    // Case B: Closed 4-face tetrahedron where face 0 has an extra unchainable 2-edge loop.
    // Must report SolidMalformed and emit BodyKind::Sheet (never BodyKind::Solid).
    {
        type TriFaceDef = ([f64; 3], [f64; 3], [f64; 3], [usize; 3]);
        let mut sb = SchemaBuilder::new(true);
        let g_elem = sb.add_class("GElement", 0, &[("m_subNodes", desc(14, 0x51), None)]);
        let g_geom = sb.add_class(
            "Geometry",
            0,
            &[
                ("m_pFaces", desc(14, 0x51), None),
                ("m_pEdges", desc(14, 0x51), None),
            ],
        );
        let g_face = sb.add_class(
            "Face",
            0,
            &[
                ("m_faceFlags_v9", desc(4, 0), None),
                ("m_renderStyleId", desc(11, 0), None),
                ("m_pSurf", desc(14, 0x01), None),
                ("m_pFirstLoop", desc(14, 0x01), None),
            ],
        );
        let g_plane = sb.add_class_fixed_fields(
            "Plane",
            0,
            &[
                ("m_orientFlag", desc(1, 0), None, None),
                ("m_origin", desc(7, 0x10), Some(3), None),
                ("m_xVec", desc(7, 0x10), Some(3), None),
                ("m_yVec", desc(7, 0x10), Some(3), None),
            ],
        );
        let g_loop = sb.add_class_fixed_fields(
            "EdgeLoop",
            0,
            &[
                ("m_next", desc(14, 0x03), None, None),
                ("m_nextLoop", desc(14, 0x01), None, None),
                ("m_pFace", desc(14, 0x03), None, None),
            ],
        );
        let g_uv = sb.add_class_nested_f64_2x2("UVPair", "uv");
        let g_edge = sb.add_class_fixed_fields(
            "Edge",
            0,
            &[
                ("m_pFace", desc(14, 0x13), Some(2), None),
                ("m_next", desc(14, 0x13), Some(2), None),
                ("m_firstAndLastEdgePnts", desc(14, 0x50), None, Some(g_uv)),
            ],
        );
        let schema_bytes = sb.finish();

        let verts: [[f64; 3]; 4] = [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
        ];
        let inv_s2 = std::f64::consts::FRAC_1_SQRT_2;
        let inv_s6 = 1.0 / 6.0_f64.sqrt();
        let face_defs: [TriFaceDef; 4] = [
            ([0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0], [0, 2, 1]),
            ([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0, 1, 3]),
            ([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0], [0, 3, 2]),
            (
                [1.0, 0.0, 0.0],
                [-inv_s2, inv_s2, 0.0],
                [-inv_s6, -inv_s6, 2.0 * inv_s6],
                [1, 2, 3],
            ),
        ];
        let proj = |orig: [f64; 3], xv: [f64; 3], yv: [f64; 3], p: [f64; 3]| -> [f64; 2] {
            let d = [p[0] - orig[0], p[1] - orig[1], p[2] - orig[2]];
            [
                d[0] * xv[0] + d[1] * xv[1] + d[2] * xv[2],
                d[0] * yv[0] + d[1] * yv[1] + d[2] * yv[2],
            ]
        };

        let mut edge_by_verts = std::collections::BTreeMap::<(usize, usize), usize>::new();
        let mut p_edges: Vec<(usize, usize, usize, usize, u32)> = Vec::new();
        let mut face_edge_slots: Vec<Vec<(usize, usize)>> = vec![Vec::new(); 4];
        for (fi, &(_, _, _, cs)) in face_defs.iter().enumerate() {
            for k in 0..3 {
                let a = cs[k];
                let b = cs[(k + 1) % 3];
                let key = (a.min(b), a.max(b));
                if let Some(&ei) = edge_by_verts.get(&key) {
                    p_edges[ei].3 = fi;
                    face_edge_slots[fi].push((ei, 1));
                } else {
                    let ei = p_edges.len();
                    edge_by_verts.insert(key, ei);
                    p_edges.push((a, b, fi, usize::MAX, 40 + u32::try_from(ei).unwrap()));
                    face_edge_slots[fi].push((ei, 0));
                }
            }
        }
        let mut p_next = vec![[0_u32; 2]; p_edges.len()];
        for (fi, list) in face_edge_slots.iter().enumerate() {
            let l_tok = 30 + u32::try_from(fi).unwrap();
            for pos in 0..list.len() {
                let (ei, side) = list[pos];
                let nxt = if pos + 1 < list.len() {
                    p_edges[list[pos + 1].0].4
                } else {
                    l_tok
                };
                p_next[ei][side] = nxt;
            }
        }

        let mut body = Vec::new();
        body.extend_from_slice(&g_elem.to_le_bytes());
        body.extend_from_slice(&1_u32.to_le_bytes());
        push_ptr(&mut body, 1, g_geom);
        // Geometry: 4 faces, 6 shared edges + 1 unreadable-UV bad-loop edge
        body.extend_from_slice(&4_u32.to_le_bytes());
        for fi in 0..4_u32 {
            push_ptr(&mut body, 10 + fi, g_face);
        }
        body.extend_from_slice(&7_u32.to_le_bytes());
        for e in &p_edges {
            push_ptr(&mut body, e.4, g_edge);
        }
        push_ptr(&mut body, 50, g_edge);
        // 4 Faces
        for fi in 0..4_u32 {
            body.extend_from_slice(&4_i32.to_le_bytes());
            body.extend_from_slice(&(-1_i64).to_le_bytes());
            push_ptr(&mut body, 20 + fi, g_plane);
            push_ptr(&mut body, 30 + fi, g_loop);
        }
        // 6 shared Edges
        for (ei, &(a, b, f0, f1, _)) in p_edges.iter().enumerate() {
            push_backref(&mut body, 10 + u32::try_from(f0).unwrap());
            push_backref(&mut body, 10 + u32::try_from(f1).unwrap());
            push_backref(&mut body, p_next[ei][0]);
            push_backref(&mut body, p_next[ei][1]);
            let (o0, x0, y0, _) = face_defs[f0];
            let (o1, x1, y1, _) = face_defs[f1];
            let ua0 = proj(o0, x0, y0, verts[a]);
            let ua1 = proj(o1, x1, y1, verts[a]);
            let ub0 = proj(o0, x0, y0, verts[b]);
            let ub1 = proj(o1, x1, y1, verts[b]);
            body.extend_from_slice(&2_u32.to_le_bytes());
            push_f64s(
                &mut body,
                &[
                    ua0[0], ua0[1], ua1[0], ua1[1], ub0[0], ub0[1], ub1[0], ub1[1],
                ],
            );
        }
        // 1 edge on face 0 with an empty UV endpoint array so expand_face produces an empty loop
        push_backref(&mut body, 10);
        push_backref(&mut body, 0);
        push_backref(&mut body, 34);
        push_backref(&mut body, 0);
        body.extend_from_slice(&0_u32.to_le_bytes());
        // 4 (Plane, EdgeLoop) pairs
        for fi in 0..4_usize {
            let (orig, xv, yv, _) = face_defs[fi];
            body.push(1);
            push_f64s(&mut body, &orig);
            push_f64s(&mut body, &xv);
            push_f64s(&mut body, &yv);
            push_backref(&mut body, p_edges[face_edge_slots[fi][0].0].4);
            if fi == 0 {
                push_ptr(&mut body, 34, g_loop);
            } else {
                push_ptr(&mut body, 0, g_loop);
            }
            push_backref(&mut body, 10 + u32::try_from(fi).unwrap());
        }
        // Extra unchainable EdgeLoop (tok 34) on face 0
        push_backref(&mut body, 50);
        push_ptr(&mut body, 0, g_loop);
        push_backref(&mut body, 10);

        let graph = decode_synthetic_graph(&schema_bytes, &body);
        let mut ir = CadIr::empty();
        let mut stats = GeometryStats::default();
        let mut losses = Vec::new();
        let def = ids::inplace_definition_id(DocKey::Main, 7102);
        let out = decode_element_geometry(
            &ElementGeomCtx {
                doc: DocKey::Main,
                elem_id: 7102,
                owner_class: "FamilySymbol",
                owner_def: &def,
                gstyle_categories: None,
            },
            &graph,
            &mut ir,
            &mut stats,
            &mut losses,
        );
        assert_eq!(out.bodies.len(), 1);
        assert_eq!(stats.laminar_edges, 0);
        assert_eq!(
            ir.geometry.bodies[0].kind,
            BodyKind::Sheet,
            "solid must not count as closed when a loop was dropped"
        );
        assert!(
            losses
                .iter()
                .any(|l| RvtLossCode::SolidMalformed.matches(l)),
            "expected SolidMalformed, got {losses:?}"
        );
    }
}

fn decode_closed_box(
    elem_id: u64,
    empty_edge0_uvs: bool,
    edge0_shift_ft: f64,
    lone_face: bool,
) -> (
    CadIr,
    GeometryStats,
    Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    use crate::test_support::{desc, SchemaBuilder};

    type BoxFaceDef = ([f64; 3], [f64; 3], [f64; 3], [usize; 4]);
    let mut sb = SchemaBuilder::new(true);
    let g_elem = sb.add_class("GElement", 0, &[("m_subNodes", desc(14, 0x51), None)]);
    let g_geom = sb.add_class(
        "Geometry",
        0,
        &[
            ("m_pFaces", desc(14, 0x51), None),
            ("m_pEdges", desc(14, 0x51), None),
        ],
    );
    let g_face = sb.add_class(
        "Face",
        0,
        &[
            ("m_faceFlags_v9", desc(4, 0), None),
            ("m_renderStyleId", desc(11, 0), None),
            ("m_pSurf", desc(14, 0x01), None),
            ("m_pFirstLoop", desc(14, 0x01), None),
        ],
    );
    let g_plane = sb.add_class_fixed_fields(
        "Plane",
        0,
        &[
            ("m_orientFlag", desc(1, 0), None, None),
            ("m_origin", desc(7, 0x10), Some(3), None),
            ("m_xVec", desc(7, 0x10), Some(3), None),
            ("m_yVec", desc(7, 0x10), Some(3), None),
        ],
    );
    let g_loop = sb.add_class_fixed_fields(
        "EdgeLoop",
        0,
        &[
            ("m_next", desc(14, 0x03), None, None),
            ("m_nextLoop", desc(14, 0x03), None, None),
            ("m_pFace", desc(14, 0x03), None, None),
        ],
    );
    let g_uv = sb.add_class_nested_f64_2x2("UVPair", "uv");
    let g_edge = sb.add_class_fixed_fields(
        "Edge",
        0,
        &[
            ("m_pFace", desc(14, 0x13), Some(2), None),
            ("m_next", desc(14, 0x13), Some(2), None),
            ("m_firstAndLastEdgePnts", desc(14, 0x50), None, Some(g_uv)),
        ],
    );
    let schema_bytes = sb.finish();

    let mut verts: Vec<[f64; 3]> = vec![
        [0.0, 0.0, 0.0],
        [2.0, 0.0, 0.0],
        [2.0, 1.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
        [2.0, 0.0, 1.0],
        [2.0, 1.0, 1.0],
        [0.0, 1.0, 1.0],
    ];
    let mut face_defs: Vec<BoxFaceDef> = vec![
        (
            [0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [1.0, 0.0, 0.0],
            [0, 3, 2, 1],
        ),
        (
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [4, 5, 6, 7],
        ),
        (
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            [0, 1, 5, 4],
        ),
        (
            [2.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            [1, 2, 6, 5],
        ),
        (
            [2.0, 1.0, 0.0],
            [-1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            [2, 3, 7, 6],
        ),
        (
            [0.0, 1.0, 0.0],
            [0.0, -1.0, 0.0],
            [0.0, 0.0, 1.0],
            [3, 0, 4, 7],
        ),
    ];
    if lone_face {
        // A square apart from the box, which no other face meets.
        verts.extend([
            [5.0, 0.0, 0.0],
            [6.0, 0.0, 0.0],
            [6.0, 1.0, 0.0],
            [5.0, 1.0, 0.0],
        ]);
        face_defs.push((
            [5.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [8, 9, 10, 11],
        ));
    }
    let faces = u32::try_from(face_defs.len()).unwrap();
    let proj = |orig: [f64; 3], xv: [f64; 3], yv: [f64; 3], p: [f64; 3]| -> [f64; 2] {
        let d = [p[0] - orig[0], p[1] - orig[1], p[2] - orig[2]];
        [
            d[0] * xv[0] + d[1] * xv[1] + d[2] * xv[2],
            d[0] * yv[0] + d[1] * yv[1] + d[2] * yv[2],
        ]
    };

    let mut edge_by_verts = std::collections::BTreeMap::<(usize, usize), usize>::new();
    let mut p_edges: Vec<(usize, usize, usize, usize, u32)> = Vec::new();
    let mut face_edge_slots: Vec<Vec<(usize, usize)>> = vec![Vec::new(); face_defs.len()];
    for (fi, &(_, _, _, cs)) in face_defs.iter().enumerate() {
        for k in 0..4 {
            let a = cs[k];
            let b = cs[(k + 1) % 4];
            let key = (a.min(b), a.max(b));
            if let Some(&ei) = edge_by_verts.get(&key) {
                p_edges[ei].3 = fi;
                face_edge_slots[fi].push((ei, 1));
            } else {
                let ei = p_edges.len();
                edge_by_verts.insert(key, ei);
                p_edges.push((a, b, fi, usize::MAX, 40 + u32::try_from(ei).unwrap()));
                face_edge_slots[fi].push((ei, 0));
            }
        }
    }
    let mut p_next = vec![[0_u32; 2]; p_edges.len()];
    for (fi, list) in face_edge_slots.iter().enumerate() {
        let l_tok = 30 + u32::try_from(fi).unwrap();
        for pos in 0..list.len() {
            let (ei, side) = list[pos];
            let nxt = if pos + 1 < list.len() {
                p_edges[list[pos + 1].0].4
            } else {
                l_tok
            };
            p_next[ei][side] = nxt;
        }
    }

    let mut body = Vec::new();
    body.extend_from_slice(&g_elem.to_le_bytes());
    body.extend_from_slice(&1_u32.to_le_bytes());
    push_ptr(&mut body, 1, g_geom);
    body.extend_from_slice(&faces.to_le_bytes());
    for fi in 0..faces {
        push_ptr(&mut body, 10 + fi, g_face);
    }
    body.extend_from_slice(&u32::try_from(p_edges.len()).unwrap().to_le_bytes());
    for e in &p_edges {
        push_ptr(&mut body, e.4, g_edge);
    }
    for fi in 0..faces {
        body.extend_from_slice(&4_i32.to_le_bytes());
        body.extend_from_slice(&(-1_i64).to_le_bytes());
        push_ptr(&mut body, 20 + fi, g_plane);
        push_ptr(&mut body, 30 + fi, g_loop);
    }
    for (ei, &(a, b, f0, f1, _)) in p_edges.iter().enumerate() {
        push_backref(&mut body, 10 + u32::try_from(f0).unwrap());
        // An edge of one face names no second face.
        let second = u32::try_from(f1).map_or(0, |f1| 10 + f1);
        push_backref(&mut body, second);
        push_backref(&mut body, p_next[ei][0]);
        push_backref(&mut body, p_next[ei][1]);
        if ei == 0 && empty_edge0_uvs {
            body.extend_from_slice(&0_u32.to_le_bytes());
            continue;
        }
        let mut pa = verts[a];
        let mut pb = verts[b];
        if ei == 0 && edge0_shift_ft != 0.0 {
            pa[1] += edge0_shift_ft;
            pb[1] += edge0_shift_ft;
        }
        let (o0, x0, y0, _) = face_defs[f0];
        let (o1, x1, y1, _) = face_defs[if f1 == usize::MAX { f0 } else { f1 }];
        let ua0 = proj(o0, x0, y0, pa);
        let ua1 = proj(o1, x1, y1, pa);
        let ub0 = proj(o0, x0, y0, pb);
        let ub1 = proj(o1, x1, y1, pb);
        body.extend_from_slice(&2_u32.to_le_bytes());
        push_f64s(
            &mut body,
            &[
                ua0[0], ua0[1], ua1[0], ua1[1], ub0[0], ub0[1], ub1[0], ub1[1],
            ],
        );
    }
    for fi in 0..face_defs.len() {
        let (orig, xv, yv, _) = face_defs[fi];
        body.push(1);
        push_f64s(&mut body, &orig);
        push_f64s(&mut body, &xv);
        push_f64s(&mut body, &yv);
        push_backref(&mut body, p_edges[face_edge_slots[fi][0].0].4);
        push_backref(&mut body, 0);
        push_backref(&mut body, 10 + u32::try_from(fi).unwrap());
    }

    let graph = decode_synthetic_graph(&schema_bytes, &body);
    let mut ir = CadIr::empty();
    let mut stats = GeometryStats::default();
    let mut losses = Vec::new();
    let def = ids::inplace_definition_id(DocKey::Main, elem_id);
    let out = decode_element_geometry(
        &ElementGeomCtx {
            doc: DocKey::Main,
            elem_id,
            owner_class: "FamilySymbol",
            owner_def: &def,
            gstyle_categories: None,
        },
        &graph,
        &mut ir,
        &mut stats,
        &mut losses,
    );
    assert_eq!(out.bodies.len(), 1);
    let root_id = ids::root_definition_id();
    let occ_id = ids::occurrence_id(DocKey::Main, elem_id, 0);
    let mut root = ProductDefinition::root(root_id, ExternalDocument::default());
    root.kind = Some(ProductDefinitionKind::Assembly);
    root.occurrences.push(occ_id.clone());
    let mut pd = ProductDefinition::new(def.clone(), Storage::Embedded);
    pd.kind = Some(ProductDefinitionKind::Part);
    pd.bodies.push(out.bodies[0].clone());
    ir.model.product_definitions.push(root);
    ir.model.product_definitions.push(pd);
    ir.model
        .occurrences
        .push(Occurrence::new(occ_id, def, None));
    crate::decode::sort_and_dedup_ir(&mut ir);
    let rep = cadmpeg_check::validate::validate_neutral(&ir).expect("validate");
    assert!(rep.findings.is_empty(), "findings: {:?}", rep.findings);
    (ir, stats, losses)
}

#[test]
fn byte_level_unreadable_shared_edge_fails_loops_and_opens_solid() {
    let (ok_ir, ok_stats, ok_losses) = decode_closed_box(7200, false, 0.0, false);
    assert_eq!(ok_ir.geometry.bodies[0].kind, BodyKind::Solid);
    assert_eq!(ok_stats.faces, 6);
    assert_eq!(ok_stats.edges, 12);
    assert_eq!(ok_stats.laminar_edges, 0);
    assert!(ok_losses.is_empty(), "unexpected losses: {ok_losses:?}");

    let (bad_ir, bad_stats, bad_losses) = decode_closed_box(7201, true, 0.0, false);
    assert_eq!(
        bad_ir.geometry.bodies[0].kind,
        BodyKind::Sheet,
        "box with unreadable shared edge must not count as closed"
    );
    assert_eq!(bad_stats.faces, 4);
    assert!(bad_stats.laminar_edges > 0);
    assert!(
        bad_losses
            .iter()
            .any(|l| RvtLossCode::SolidMalformed.matches(l)),
        "expected SolidMalformed, got {bad_losses:?}"
    );
}

#[test]
fn byte_level_loop_with_gap_reports_loss_and_opens_solid() {
    // Shift one shared edge identically on both incident faces by 0.01 ft
    // (~3 mm) so its edges remain paired yet neither incident loop closes.
    let (ir, stats, losses) = decode_closed_box(7202, false, 0.01, false);
    assert_eq!(
        ir.geometry.bodies[0].kind,
        BodyKind::Sheet,
        "box with open loop gap must not count as closed"
    );
    assert_eq!(stats.faces, 4);
    assert!(stats.laminar_edges > 0);
    assert!(
        losses
            .iter()
            .any(|l| RvtLossCode::SolidMalformed.matches(l)),
        "expected SolidMalformed, got {losses:?}"
    );
}

#[test]
fn byte_level_open_face_beside_a_closed_box_makes_a_general_body() {
    let (ir, stats, _) = decode_closed_box(7203, false, 0.0, true);
    assert_eq!(ir.geometry.shells.len(), 2);
    assert_eq!(stats.faces, 7);
    assert_eq!(ir.geometry.bodies[0].kind, BodyKind::General);
}
