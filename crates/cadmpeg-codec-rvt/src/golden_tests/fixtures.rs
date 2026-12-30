// SPDX-License-Identifier: Apache-2.0
//! Synthetic Revit container builders for golden inspect and decode snapshots.

use crate::test_support::{
    build_basic_file_info_v1, build_basic_file_info_v10, build_basic_file_info_v14,
    build_basic_file_info_v6, build_cfb, build_part_atom_xml, build_project_information_zip,
    build_revit_preview_stream, build_transmission_data, desc, encode_u16str, gzip_encode,
    insert_page_gaps, minimal_png, push_len_utf16, CfbNode, SchemaBuilder,
};

struct GeomTags {
    g_element: u16,
    geometry: u16,
    face: u16,
    plane: u16,
    edge_loop: u16,
    edge: u16,
}

fn add_brep_tags(sb: &mut SchemaBuilder, elem_id: u16, xyz: u16) -> GeomTags {
    let g_info = sb.add_class(
        "GInfo",
        0,
        &[
            ("m_flags", desc(5, 0), None),
            ("m_categoryId", desc(14, 0), Some(elem_id)),
        ],
    );
    let plane = sb.add_class(
        "Plane",
        0,
        &[
            ("m_orientFlag", desc(1, 0), None),
            ("m_origin", desc(14, 0), Some(xyz)),
            ("m_xVec", desc(14, 0), Some(xyz)),
            ("m_yVec", desc(14, 0), Some(xyz)),
        ],
    );
    let edge_pnt = sb.add_class_nested_f64_2x2("EdgePnt", "uv");
    let edge_loop = sb.add_class(
        "EdgeLoop",
        0,
        &[
            ("m_next", desc(14, 0x03), None),
            ("m_nextLoop", desc(14, 0x01), None),
        ],
    );
    let edge = sb.add_class_fixed_fields(
        "Edge",
        0,
        &[
            ("m_pFace", desc(14, 0x13), Some(2), None),
            ("m_next", desc(14, 0x13), Some(2), None),
            ("m_prev", desc(14, 0x13), Some(2), None),
            (
                "m_firstAndLastEdgePnts",
                desc(14, 0x10),
                Some(2),
                Some(edge_pnt),
            ),
        ],
    );
    let face = sb.add_class(
        "Face",
        0,
        &[
            ("m_pSurf", desc(14, 0x01), None),
            ("m_pFirstLoop", desc(14, 0x01), None),
            ("m_faceFlags_v9", desc(4, 0), None),
            ("m_renderStyleId", desc(14, 0), Some(elem_id)),
            ("m_GInfo", desc(14, 0), Some(g_info)),
        ],
    );
    let geometry = sb.add_class(
        "Geometry",
        0,
        &[
            ("m_pFaces", desc(14, 0x51), None),
            ("m_pEdges", desc(14, 0x51), None),
        ],
    );
    let g_element = sb.add_class("GElement", 0, &[("m_subNodes", desc(14, 0x51), None)]);
    GeomTags {
        g_element,
        geometry,
        face,
        plane,
        edge_loop,
        edge,
    }
}

fn push_xyz(out: &mut Vec<u8>, p: [f64; 3]) {
    for c in p {
        out.extend_from_slice(&c.to_le_bytes());
    }
}

fn push_id_w(out: &mut Vec<u8>, id64: bool, v: i64) {
    if id64 {
        out.extend_from_slice(&v.to_le_bytes());
    } else {
        out.extend_from_slice(&i32::try_from(v).unwrap_or(0).to_le_bytes());
    }
}

fn push_ptr(out: &mut Vec<u8>, token: u32, tag: u16) {
    out.extend_from_slice(&token.to_le_bytes());
    if token != 0 {
        out.extend_from_slice(&tag.to_le_bytes());
    }
}

fn push_token_only(out: &mut Vec<u8>, token: u32) {
    out.extend_from_slice(&token.to_le_bytes());
}

fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn sub3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// Encodes a closed manifold 6-face rectangular box in channel-103 `GElement`
/// format (coordinates in feet) with exact planar frames, shared edges, and
/// token-only loop/edge backreferences.
fn build_brep_box_body(
    tags: &GeomTags,
    id64: bool,
    lo: [f64; 3],
    hi: [f64; 3],
    mat_id: i64,
) -> Vec<u8> {
    struct EdgeInfo {
        v0: usize,
        v1: usize,
        sides: Vec<(usize, usize)>, // (face_idx, slot_in_face)
    }
    type BoxFaceDef = ([f64; 3], [f64; 3], [f64; 3], [usize; 4]);

    let [x0, y0, z0] = lo;
    let [x1, y1, z1] = hi;
    let verts = [
        [x0, y0, z0],
        [x1, y0, z0],
        [x1, y1, z0],
        [x0, y1, z0],
        [x0, y0, z1],
        [x1, y0, z1],
        [x1, y1, z1],
        [x0, y1, z1],
    ];
    // Each face specifies origin, x_vec, y_vec (cross = outward normal) and 4 CCW vertex indices.
    let faces: [BoxFaceDef; 6] = [
        ([x0, y0, z0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0], [0, 3, 2, 1]),
        ([x0, y0, z1], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [4, 5, 6, 7]),
        ([x0, y0, z0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0, 1, 5, 4]),
        ([x0, y1, z0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [3, 7, 6, 2]),
        ([x0, y0, z0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0], [0, 4, 7, 3]),
        ([x1, y0, z0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1, 2, 6, 5]),
    ];

    let mut edge_list: Vec<EdgeInfo> = Vec::new();
    let mut face_edge_ids = [[0_usize; 4]; 6];
    for (fi, &(_, _, _, ring)) in faces.iter().enumerate() {
        for slot in 0..4 {
            let a = ring[slot];
            let b = ring[(slot + 1) % 4];
            let (v0, v1) = if a < b { (a, b) } else { (b, a) };
            let ei = match edge_list.iter().position(|e| e.v0 == v0 && e.v1 == v1) {
                Some(idx) => idx,
                None => {
                    let idx = edge_list.len();
                    edge_list.push(EdgeInfo {
                        v0,
                        v1,
                        sides: Vec::new(),
                    });
                    idx
                }
            };
            edge_list[ei].sides.push((fi, slot));
            face_edge_ids[fi][slot] = ei;
        }
    }
    assert_eq!(edge_list.len(), 12);

    // Token assignments matching FIFO queue order.
    let geom_tok = 1_u32;
    let face_tok = |fi: usize| 2_u32 + u32::try_from(fi).unwrap();
    let edge_tok = |ei: usize| 8_u32 + u32::try_from(ei).unwrap();
    let plane_tok = |fi: usize| 20_u32 + u32::try_from(fi).unwrap();
    let loop_tok = |fi: usize| 26_u32 + u32::try_from(fi).unwrap();

    let mut out = Vec::new();
    // Root: GElement
    out.extend_from_slice(&tags.g_element.to_le_bytes());
    out.extend_from_slice(&1_u32.to_le_bytes());
    push_ptr(&mut out, geom_tok, tags.geometry);

    // Geometry (tok 1)
    out.extend_from_slice(&6_u32.to_le_bytes());
    for fi in 0..6 {
        push_ptr(&mut out, face_tok(fi), tags.face);
    }
    out.extend_from_slice(&12_u32.to_le_bytes());
    for ei in 0..12 {
        push_ptr(&mut out, edge_tok(ei), tags.edge);
    }

    // Faces (tok 2..=7); each queues Plane(fi) then EdgeLoop(fi).
    for fi in 0..6 {
        push_ptr(&mut out, plane_tok(fi), tags.plane);
        push_ptr(&mut out, loop_tok(fi), tags.edge_loop);
        out.extend_from_slice(&0_i32.to_le_bytes()); // m_faceFlags_v9
        push_id_w(&mut out, id64, mat_id); // m_renderStyleId
        out.extend_from_slice(&0_u32.to_le_bytes()); // GInfo.m_flags
        push_id_w(&mut out, id64, -1); // GInfo.m_categoryId
    }

    // Edges (tok 8..=19); token-only backrefs enqueue nothing.
    for ei in &edge_list {
        assert_eq!(ei.sides.len(), 2);
        let s0 = ei.sides[0];
        let s1 = ei.sides[1];
        push_token_only(&mut out, face_tok(s0.0));
        push_token_only(&mut out, face_tok(s1.0));
        for &(fi, slot) in &[s0, s1] {
            let nxt = if slot == 3 {
                loop_tok(fi)
            } else {
                edge_tok(face_edge_ids[fi][slot + 1])
            };
            push_token_only(&mut out, nxt);
        }
        for &(fi, slot) in &[s0, s1] {
            let prv = if slot == 0 {
                loop_tok(fi)
            } else {
                edge_tok(face_edge_ids[fi][slot - 1])
            };
            push_token_only(&mut out, prv);
        }
        for &vi in &[ei.v0, ei.v1] {
            let p = verts[vi];
            for &(fi, _) in &[s0, s1] {
                let (orig, xv, yv, _) = faces[fi];
                let d = sub3(p, orig);
                out.extend_from_slice(&dot3(d, xv).to_le_bytes());
                out.extend_from_slice(&dot3(d, yv).to_le_bytes());
            }
        }
    }

    // Interleaved Plane(fi), EdgeLoop(fi) matching Face queue order.
    for (fi, &(orig, xv, yv, _)) in faces.iter().enumerate() {
        out.push(1); // m_orientFlag = true
        push_xyz(&mut out, orig);
        push_xyz(&mut out, xv);
        push_xyz(&mut out, yv);
        // EdgeLoop(fi)
        push_token_only(&mut out, edge_tok(face_edge_ids[fi][0]));
        push_ptr(&mut out, 0, tags.edge_loop);
    }
    out
}

fn push_trf(out: &mut Vec<u8>, rows: [[f64; 3]; 3], origin: [f64; 3]) {
    for row in rows {
        push_xyz(out, row);
    }
    push_xyz(out, origin);
}

fn wrap_tagged_segment(
    part: &mut Vec<u8>,
    seg_tag: u16,
    check_tag: u16,
    channel: u64,
    id64: bool,
    records: &[(u64, Vec<u8>)],
) {
    let mut group_buf = Vec::new();
    let mut body_sum = 0_u32;
    for (rid, body) in records {
        if id64 {
            group_buf.extend_from_slice(&rid.to_le_bytes());
        } else {
            group_buf.extend_from_slice(&u32::try_from(*rid).unwrap_or(0).to_le_bytes());
        }
        group_buf.extend_from_slice(&0_u32.to_le_bytes());
        let blen = u32::try_from(body.len()).unwrap();
        group_buf.extend_from_slice(&blen.to_le_bytes());
        group_buf.extend_from_slice(body);
        group_buf.extend_from_slice(&blen.to_le_bytes());
        body_sum += blen;
    }
    let comp = gzip_encode(&group_buf);
    let seg_sz = u32::try_from(8 + comp.len()).unwrap();
    part.extend_from_slice(&seg_tag.to_le_bytes());
    part.extend_from_slice(&(1_u32 << 2).to_le_bytes());
    part.extend_from_slice(&u32::try_from(records.len()).unwrap().to_le_bytes());
    part.extend_from_slice(&seg_sz.to_le_bytes());
    part.extend_from_slice(&body_sum.to_le_bytes());
    part.extend_from_slice(&channel.to_le_bytes());
    part.extend_from_slice(&comp);
    part.extend_from_slice(&check_tag.to_le_bytes());
    part.extend_from_slice(&seg_sz.to_le_bytes());
}

fn build_global_tables(
    hist_tag: u16,
    et_tag: u16,
    inc_tag: u16,
    id64: bool,
    ids: &[i64],
) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    let proj_guid = [1_u8, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16];
    let mut hist = Vec::new();
    hist.extend_from_slice(&hist_tag.to_le_bytes()); // 0..2
    hist.extend_from_slice(&0_u32.to_le_bytes()); // 2..6 empty m_oEpisodes
    hist.extend_from_slice(&0_u32.to_le_bytes()); // 6..10 m_hdrA
    hist.extend_from_slice(&0_u32.to_le_bytes()); // 10..14 m_hdrB
    hist.extend_from_slice(&1_u32.to_le_bytes()); // 14..18 (0x0e) header episode count
    hist.extend_from_slice(&0_u32.to_le_bytes()); // 18..22 m_hdrC
    for _ in 0..5 {
        hist.extend_from_slice(&proj_guid); // 0x16, 0x26, 0x36, 0x46, 0x56
    }
    hist.extend_from_slice(&0_u32.to_le_bytes()); // 0x66..0x6a m_upgradeVersions count
    hist.extend_from_slice(&1_u32.to_le_bytes()); // 0x6a..0x6e 1 counted episode
    hist.extend_from_slice(&proj_guid); // m_eGUID
    hist.push(0x1e); // m_strength / entry terminator
    hist.extend_from_slice(&[0_u8; 4]);
    let mut history_stream = vec![0_u8; 8];
    history_stream.extend_from_slice(&gzip_encode(&hist));

    let mut et = Vec::new();
    et.extend_from_slice(&et_tag.to_le_bytes());
    et.extend_from_slice(&u32::try_from(ids.len()).unwrap().to_le_bytes());
    for &id in ids {
        push_id_w(&mut et, id64, id);
        push_id_w(&mut et, id64, id);
        push_id_w(&mut et, id64, 0);
        push_id_w(&mut et, id64, 0);
        push_id_w(&mut et, id64, 0);
        push_id_w(&mut et, id64, -1);
        et.extend_from_slice(&0_i32.to_le_bytes());
    }
    et.extend_from_slice(&0_u32.to_le_bytes());
    let mut elem_table_stream = vec![0_u8; 8];
    elem_table_stream.extend_from_slice(&gzip_encode(&et));

    let count_u32 = u32::try_from(ids.len()).unwrap();
    let mut inc = Vec::new();
    inc.extend_from_slice(&inc_tag.to_le_bytes());
    for _ in 0..2 {
        inc.extend_from_slice(&1_u32.to_le_bytes());
        inc.extend_from_slice(&0_i32.to_le_bytes()); // m_greatest (EpisodeId)
        inc.extend_from_slice(&1_u32.to_le_bytes());
        inc.extend_from_slice(&count_u32.to_le_bytes());
        inc.extend_from_slice(&1_u32.to_le_bytes());
        inc.extend_from_slice(&(-1_i32).to_le_bytes());
        inc.extend_from_slice(&count_u32.to_le_bytes());
    }
    inc.extend_from_slice(&[0_u8; 4]);
    let mut inc_stream = vec![0_u8; 8];
    inc_stream.extend_from_slice(&gzip_encode(&inc));

    (history_stream, elem_table_stream, inc_stream)
}

fn add_global_schema_classes(sb: &mut SchemaBuilder, elem_id: u16) -> (u16, u16, u16) {
    let guid_wrap = sb.add_class("GuidWrap", 0, &[("m_guid", desc(9, 0), None)]);
    sb.add_class(
        "Episode",
        0,
        &[
            ("m_eGUID", desc(14, 0), Some(guid_wrap)),
            ("m_strength", desc(2, 0), None),
        ],
    );
    let episode_list = sb.add_class("EpisodeList", 0, &[("m_oEpisodes", desc(14, 0x51), None)]);
    let history = sb.add_class(
        "DocumentHistory",
        0,
        &[
            ("m_episodeList", desc(14, 0), Some(episode_list)),
            ("m_hdrA", desc(4, 0), None),
            ("m_hdrB", desc(4, 0), None),
            ("m_hdrEpisodeCount", desc(4, 0), None),
            ("m_hdrC", desc(4, 0), None),
            ("m_creationGUID", desc(14, 0), Some(guid_wrap)),
            ("m_detachGUID", desc(14, 0), Some(guid_wrap)),
            ("m_upgradeGUID", desc(14, 0), Some(guid_wrap)),
            ("m_previousUpgradeGUID", desc(14, 0), Some(guid_wrap)),
            ("m_saveAsGUID", desc(14, 0), Some(guid_wrap)),
            ("m_upgradeVersions", desc(4, 0x50), None),
        ],
    );
    let elem_hist = sb.add_class(
        "ElemHistory",
        0,
        &[
            ("m_originalElementId", desc(14, 0), Some(elem_id)),
            ("m_creationDate", desc(14, 0), Some(elem_id)),
            ("m_lastModificationDate", desc(14, 0), Some(elem_id)),
            ("m_lastUserModificationDate", desc(14, 0), Some(elem_id)),
        ],
    );
    let part_id = sb.add_class("PartitionId", 0, &[("m_id", desc(4, 0), None)]);
    let elem_rec = sb.add_class(
        "ElemRec",
        0,
        &[
            ("m_id", desc(14, 0), Some(elem_id)),
            ("m_history", desc(14, 0), Some(elem_hist)),
            ("m_OwningElementId", desc(14, 0), Some(elem_id)),
            ("m_partitionId", desc(14, 0), Some(part_id)),
        ],
    );
    let elem_table = sb.add_class(
        "ElemTable",
        0,
        &[("m_elemArr", desc(14, 0x50), Some(elem_rec))],
    );
    let inc_ver = sb.add_class(
        "IncVersion",
        0,
        &[
            ("m_causedByIncrementNumber", desc(4, 0), None),
            ("m_totalElements", desc(5, 0), None),
        ],
    );
    let ep_id = sb.add_class("EpisodeId", 0, &[("m_id", desc(4, 0), None)]);
    let inc_row = sb.add_class(
        "IncRow",
        0,
        &[
            ("m_greatest", desc(14, 0), Some(ep_id)),
            ("m_totalEpisodes", desc(5, 0), None),
            ("m_totalElements", desc(5, 0), None),
            ("m_incrementVersions", desc(14, 0x50), Some(inc_ver)),
        ],
    );
    let inc_table = sb.add_class(
        "DocumentIncrementTable",
        0,
        &[
            ("m_increments", desc(14, 0x50), Some(inc_row)),
            ("m_localIncrements", desc(14, 0x50), Some(inc_row)),
        ],
    );
    (history, elem_table, inc_table)
}

/// Builds a synthetic 32-bit Revit 2018 project containing two levels, a
/// `Concrete` material, a `BasicWallType` with compound layer, an `SWall` with
/// saved closed B-rep geometry and a door cutout step, a door `FamilyInstance`
/// hosted on the wall, and a standalone placed column `FamilyInstance`.
pub(crate) fn synthetic_project_32bit_wall_door_family_material() -> Vec<u8> {
    let id64 = false;
    let mut sb = SchemaBuilder::new(true);
    let id_inner = sb.add_class("ElemId32Inner", 0, &[("m_id", desc(4, 0), None)]);
    let elem_id = sb.add_class("ElementId", 0, &[("m_id", desc(14, 0), Some(id_inner))]);
    let xyz = sb.add_class_fixed_array("XYZ", 0, "m_xyz", 7, 3);
    let trf = sb.add_class_fixed_fields(
        "Trf",
        0,
        &[
            ("m_3x3", desc(14, 0x10), Some(3), Some(xyz)),
            ("m_or", desc(14, 0), None, Some(xyz)),
        ],
    );
    let gtags = add_brep_tags(&mut sb, elem_id, xyz);
    let elem_base = sb.add_class(
        "Element",
        0,
        &[
            ("m_id", desc(14, 0), Some(elem_id)),
            ("m_assocLevelId", desc(14, 0), Some(elem_id)),
            ("m_famId", desc(14, 0), Some(elem_id)),
            ("m_createdPhaseId", desc(14, 0), Some(elem_id)),
            ("m_demolishedPhaseId", desc(14, 0), Some(elem_id)),
            ("m_designOptionId", desc(14, 0), Some(elem_id)),
            ("m_categoryId", desc(14, 0), Some(elem_id)),
        ],
    );
    let level = sb.add_class(
        "Level",
        elem_base,
        &[
            ("m_text", desc(8, 0x60), None),
            ("m_isBuildingStory", desc(1, 0), None),
            ("m_pSurface", desc(14, 1), None),
        ],
    );
    let sym_info = sb.add_class("SymbolInfo", 0, &[("m_name", desc(8, 0x60), None)]);
    let family = sb.add_class("Family", elem_base, &[("m_name", desc(8, 0x60), None)]);
    let family_symbol = sb.add_class(
        "FamilySymbol",
        elem_base,
        &[
            ("m_familyId", desc(14, 0), Some(elem_id)),
            ("m_symbolInfo", desc(14, 1), None),
        ],
    );
    let inst_info = sb.add_class(
        "InstanceInfo",
        0,
        &[
            ("m_symbolId", desc(14, 0), Some(elem_id)),
            ("m_Trf", desc(14, 0), Some(trf)),
        ],
    );
    let family_instance = sb.add_class(
        "FamilyInstance",
        elem_base,
        &[
            ("m_masterSymbolId", desc(14, 0), Some(elem_id)),
            ("m_hostId", desc(14, 0), Some(elem_id)),
            ("m_pInstanceInfo", desc(14, 1), None),
        ],
    );
    let mat_inner = sb.add_class(
        "Material",
        0,
        &[
            ("m_name", desc(8, 0x60), None),
            ("m_color", desc(5, 0), None),
        ],
    );
    let material_elem = sb.add_class(
        "MaterialElem",
        elem_base,
        &[("m_pMaterial", desc(14, 1), None)],
    );
    let cs_layer = sb.add_class(
        "CompoundStructureLayer",
        0,
        &[
            ("m_layerWidth", desc(7, 0), None),
            ("m_layerFunction", desc(4, 0), None),
            ("m_materialId", desc(14, 0), Some(elem_id)),
        ],
    );
    let cs = sb.add_class(
        "CompoundStructure",
        0,
        &[("m_layers", desc(14, 0x50), Some(cs_layer))],
    );
    let basic_wall_type = sb.add_class(
        "BasicWallType",
        elem_base,
        &[
            ("m_function", desc(4, 0), None),
            ("m_symbolInfo", desc(14, 1), None),
            ("m_pCompound", desc(14, 1), None),
        ],
    );
    let gline = sb.add_class_fixed_fields(
        "GLine",
        0,
        &[
            ("m_origin", desc(14, 0), None, Some(xyz)),
            ("m_dirVec", desc(14, 0), None, Some(xyz)),
            ("m_endParams", desc(7, 0x10), Some(2), None),
        ],
    );
    let vwall_driver = sb.add_class("VWallDriver", 0, &[("m_pCrv", desc(14, 1), None)]);
    let cut_step = sb.add_class(
        "WallCutoutGStep",
        0,
        &[
            ("m_instId", desc(14, 0), Some(elem_id)),
            ("m_bCutSomething", desc(1, 0), None),
        ],
    );
    let pvs_d_entry = sb.add_class(
        "ParamDoubleEntry",
        0,
        &[
            ("m_paramId", desc(14, 0), Some(elem_id)),
            ("m_value", desc(7, 0), None),
        ],
    );
    let pvs_d = sb.add_class(
        "ParamValueSetDouble",
        0,
        &[("m_paramSet", desc(14, 0x50), Some(pvs_d_entry))],
    );
    let swall = sb.add_class(
        "SWall",
        elem_base,
        &[
            ("m_WallAttributesId", desc(14, 0), Some(elem_id)),
            ("m_upToLevelId", desc(14, 0), Some(elem_id)),
            ("m_wallKeyRef", desc(4, 0), None),
            ("m_isFlipped", desc(1, 0), None),
            ("m_isStructuralSignificant", desc(1, 0), None),
            ("m_pDriver", desc(14, 1), None),
            ("m_pCutStep", desc(14, 1), None),
            ("m_pParamDbl", desc(14, 1), None),
        ],
    );
    let content_marker = sb.add_class("ContentMarker", 0, &[]);
    let _content_key = sb.add_class("ContentKey", 0, &[]);
    let seg_marker = sb.add_class("SegmentMarker", 0, &[]);
    let seg_check = sb.add_class("SegmentCheckback", 0, &[]);
    let (hist_tag, et_tag, inc_tag) = add_global_schema_classes(&mut sb, elem_id);

    let formats = insert_page_gaps(&gzip_encode(&sb.finish()));
    let all_ids = [10_i64, 11, 20, 21, 22, 23, 30, 40, 50, 70, 71];
    let (history, elem_table, inc) = build_global_tables(hist_tag, et_tag, inc_tag, id64, &all_ids);

    let push_base = |out: &mut Vec<u8>, id: i64, lvl: i64, fam: i64, cat: i64| {
        push_id_w(out, id64, id);
        push_id_w(out, id64, lvl);
        push_id_w(out, id64, fam);
        push_id_w(out, id64, -1);
        push_id_w(out, id64, -1);
        push_id_w(out, id64, -1);
        push_id_w(out, id64, cat);
    };
    let make_level = |id: i64, name: &str, elev_ft: f64| {
        let mut b = Vec::new();
        b.extend_from_slice(&level.to_le_bytes());
        push_base(&mut b, id, -1, -1, -2_000_240);
        b.extend_from_slice(&encode_u16str(name));
        b.push(1);
        push_ptr(&mut b, 1, gtags.plane);
        b.push(1);
        push_xyz(&mut b, [0.0, 0.0, elev_ft]);
        push_xyz(&mut b, [1.0, 0.0, 0.0]);
        push_xyz(&mut b, [0.0, 1.0, 0.0]);
        (u64::try_from(id).unwrap(), b)
    };
    let make_fam = |id: i64, name: &str, cat: i64| {
        let mut b = Vec::new();
        b.extend_from_slice(&family.to_le_bytes());
        push_base(&mut b, id, -1, -1, cat);
        b.extend_from_slice(&encode_u16str(name));
        (u64::try_from(id).unwrap(), b)
    };
    let make_sym = |id: i64, fam_id: i64, name: &str, cat: i64| {
        let mut b = Vec::new();
        b.extend_from_slice(&family_symbol.to_le_bytes());
        push_base(&mut b, id, -1, fam_id, cat);
        push_id_w(&mut b, id64, fam_id);
        push_ptr(&mut b, 1, sym_info);
        b.extend_from_slice(&encode_u16str(name));
        (u64::try_from(id).unwrap(), b)
    };
    let make_inst = |id: i64, sym_id: i64, host_id: i64, cat: i64, pos_ft: [f64; 3]| {
        let mut b = Vec::new();
        b.extend_from_slice(&family_instance.to_le_bytes());
        push_base(&mut b, id, 10, -1, cat);
        push_id_w(&mut b, id64, sym_id);
        push_id_w(&mut b, id64, host_id);
        push_ptr(&mut b, 1, inst_info);
        push_id_w(&mut b, id64, sym_id);
        push_trf(
            &mut b,
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            pos_ft,
        );
        (u64::try_from(id).unwrap(), b)
    };

    let mut mat_b = Vec::new();
    mat_b.extend_from_slice(&material_elem.to_le_bytes());
    push_base(&mut mat_b, 30, -1, -1, -2_000_700);
    push_ptr(&mut mat_b, 1, mat_inner);
    mat_b.extend_from_slice(&encode_u16str("Concrete"));
    mat_b.extend_from_slice(&0x0080_6040_u32.to_le_bytes());

    let wall_half_ft = (100.0_f64) / 304.8;
    let mut wt_b = Vec::new();
    wt_b.extend_from_slice(&basic_wall_type.to_le_bytes());
    push_base(&mut wt_b, 40, -1, -1, -2_000_011);
    wt_b.extend_from_slice(&1_i32.to_le_bytes()); // exterior
    push_ptr(&mut wt_b, 1, sym_info);
    push_ptr(&mut wt_b, 2, cs);
    wt_b.extend_from_slice(&encode_u16str("Concrete 200mm"));
    wt_b.extend_from_slice(&1_u32.to_le_bytes());
    wt_b.extend_from_slice(&(200.0_f64 / 304.8).to_le_bytes());
    wt_b.extend_from_slice(&1_i32.to_le_bytes()); // structure
    push_id_w(&mut wt_b, id64, 30);

    let mut wall_b = Vec::new();
    wall_b.extend_from_slice(&swall.to_le_bytes());
    push_base(&mut wall_b, 50, 10, -1, -2_000_011);
    push_id_w(&mut wall_b, id64, 40);
    push_id_w(&mut wall_b, id64, 11);
    wall_b.extend_from_slice(&0_i32.to_le_bytes()); // wall centerline
    wall_b.push(0); // isFlipped
    wall_b.push(1); // isStructuralSignificant
    push_ptr(&mut wall_b, 1, vwall_driver);
    push_ptr(&mut wall_b, 2, cut_step);
    push_ptr(&mut wall_b, 3, pvs_d);
    // VWallDriver -> GLine
    push_ptr(&mut wall_b, 4, gline);
    // WallCutoutGStep (door 70)
    push_id_w(&mut wall_b, id64, 70);
    wall_b.push(1);
    // ParamValueSetDouble (-1001105 = 10.0 ft)
    wall_b.extend_from_slice(&1_u32.to_le_bytes());
    push_id_w(&mut wall_b, id64, -1_001_105);
    wall_b.extend_from_slice(&10.0_f64.to_le_bytes());
    // GLine (0,0,0) -> (10,0,0)
    push_xyz(&mut wall_b, [0.0, 0.0, 0.0]);
    push_xyz(&mut wall_b, [1.0, 0.0, 0.0]);
    wall_b.extend_from_slice(&0.0_f64.to_le_bytes());
    wall_b.extend_from_slice(&10.0_f64.to_le_bytes());

    let ch102 = vec![
        make_level(10, "Level 1", 0.0),
        make_level(11, "Level 2", 10.0),
        make_fam(20, "DoorFamily", -2_000_023),
        make_sym(21, 20, "900x2100", -2_000_023),
        make_fam(22, "ColumnFamily", -2_001_330),
        make_sym(23, 22, "Col300", -2_001_330),
        (30, mat_b),
        (40, wt_b),
        (50, wall_b),
        make_inst(70, 21, 50, -2_000_023, [5.0, 0.0, 0.0]),
        make_inst(71, 23, -1, -2_001_330, [12.0, 4.0, 0.0]),
    ];
    let ch103 = vec![
        (
            21,
            build_brep_box_body(&gtags, id64, [-1.5, -0.2, 0.0], [1.5, 0.2, 6.9], 30),
        ),
        (
            23,
            build_brep_box_body(&gtags, id64, [-0.5, -0.5, 0.0], [0.5, 0.5, 10.0], 30),
        ),
        (
            50,
            build_brep_box_body(
                &gtags,
                id64,
                [0.0, -wall_half_ft, 0.0],
                [10.0, wall_half_ft, 10.0],
                30,
            ),
        ),
    ];

    let mut part = vec![0x09, 0, 0, 0, 0, 0, 0, 0];
    wrap_tagged_segment(&mut part, seg_marker, seg_check, 102, id64, &ch102);
    wrap_tagged_segment(&mut part, seg_marker, seg_check, 103, id64, &ch103);
    part.extend_from_slice(&content_marker.to_le_bytes());
    part.extend_from_slice(&0_u32.to_le_bytes());
    part.extend_from_slice(&u32::MAX.to_le_bytes());

    let bfi = build_basic_file_info_v10(
        "Autodesk Revit 2018 (Build: 20180329_1100(x64))",
        "project_32bit.rvt",
        "ENU",
        "5062665a-0adc-4989-9c79-ce906cd5b5d7",
        "1",
    );
    let proj_info = build_project_information_zip(
        "Wall And Door Project",
        "2018",
        "Wall And Door Project",
        "001",
    );
    let transmission = build_transmission_data(
        "5",
        false,
        &[("100", "Keynote Table", "keynotes.txt", "Loaded")],
    );
    let preview = build_revit_preview_stream(&minimal_png(16, 16));

    build_cfb(&[
        CfbNode::storage("Formats", vec![CfbNode::stream("Latest", &formats)]),
        CfbNode::storage(
            "Global",
            vec![
                CfbNode::stream("History", &history),
                CfbNode::stream("ElemTable", &elem_table),
                CfbNode::stream("DocumentIncrementTable", &inc),
            ],
        ),
        CfbNode::storage("Partitions", vec![CfbNode::stream("0", &part)]),
        CfbNode::stream("BasicFileInfo", &bfi),
        CfbNode::stream("RevitPreview4.0", &preview),
        CfbNode::stream("TransmissionData", &transmission),
        CfbNode::stream("ProjectInformation", &proj_info),
    ])
}

/// Builds a synthetic 64-bit Revit 2024 `.rfa` family carrying two named types,
/// a length parameter (`Width`), a planar sketch loop of four lines, an
/// `ExtrusionElem` bound to `Width`, and a matching closed B-rep solid in
/// channel 103.
pub(crate) fn synthetic_family_extrusion_param() -> Vec<u8> {
    let id64 = true;
    let mut sb = SchemaBuilder::new(true);
    let id_inner = sb.add_class("ElemId64Inner", 0, &[("m_id64", desc(11, 0), None)]);
    let elem_id = sb.add_class("ElementId", 0, &[("m_id", desc(14, 0), Some(id_inner))]);
    let xyz = sb.add_class_fixed_array("XYZ", 0, "m_xyz", 7, 3);
    let trf = sb.add_class_fixed_fields(
        "Trf",
        0,
        &[
            ("m_3x3", desc(14, 0x10), Some(3), Some(xyz)),
            ("m_or", desc(14, 0), None, Some(xyz)),
        ],
    );
    let gtags = add_brep_tags(&mut sb, elem_id, xyz);
    let forge_id = sb.add_class("ForgeTypeId", 0, &[("m_typeId", desc(8, 0x60), None)]);
    let elem_base = sb.add_class(
        "Element",
        0,
        &[
            ("m_id", desc(14, 0), Some(elem_id)),
            ("m_assocLevelId", desc(14, 0), Some(elem_id)),
            ("m_famId", desc(14, 0), Some(elem_id)),
            ("m_createdPhaseId", desc(14, 0), Some(elem_id)),
            ("m_demolishedPhaseId", desc(14, 0), Some(elem_id)),
            ("m_designOptionId", desc(14, 0), Some(elem_id)),
            ("m_categoryId", desc(14, 0), Some(elem_id)),
        ],
    );
    let param_slot = sb.add_class(
        "FamilyParamSlot",
        0,
        &[
            ("m_paramId", desc(14, 0), Some(elem_id)),
            ("m_value", desc(7, 0), None),
            ("m_int", desc(4, 0), None),
            ("m_str", desc(8, 0x60), None),
            ("m_elemId", desc(14, 0), Some(elem_id)),
            ("m_instance", desc(1, 0), None),
            ("m_reporting", desc(1, 0), None),
            ("m_oExpression", desc(14, 1), None),
        ],
    );
    let family_params = sb.add_class(
        "FamilyParams",
        0,
        &[("m_params", desc(14, 0x50), Some(param_slot))],
    );
    let type_pair = sb.add_class(
        "FamilyTypePair",
        0,
        &[
            ("name", desc(8, 0x60), None),
            ("params", desc(14, 0), Some(family_params)),
        ],
    );
    let type_table = sb.add_class(
        "FamilyTypeTable",
        0,
        &[
            ("m_idx", desc(4, 0), None),
            ("m_pairs", desc(14, 0x50), Some(type_pair)),
        ],
    );
    let family = sb.add_class(
        "Family",
        elem_base,
        &[
            ("m_name", desc(8, 0x60), None),
            ("m_pTypeTable", desc(14, 1), None),
        ],
    );
    let pdef_val = sb.add_class(
        "ParamDefValue",
        0,
        &[
            ("m_caption", desc(8, 0x60), None),
            ("m_specTypeId", desc(14, 0), Some(forge_id)),
        ],
    );
    let param_elem = sb.add_class(
        "ParamElemFamily",
        elem_base,
        &[
            ("m_instanceParam", desc(1, 0), None),
            ("m_pParamDef", desc(14, 1), None),
        ],
    );
    let sketch_plane = sb.add_class(
        "SketchPlane",
        elem_base,
        &[("m_flipZ", desc(1, 0), None), ("m_pTrf", desc(14, 1), None)],
    );
    let var_sketch = sb.add_class(
        "VarSketch",
        elem_base,
        &[("m_sketchPlaneId", desc(14, 0), Some(elem_id))],
    );
    let sketch_mem = sb.add_class(
        "SketchMembership",
        0,
        &[("m_groupId", desc(14, 0), Some(elem_id))],
    );
    let gline = sb.add_class_fixed_fields(
        "GLine",
        0,
        &[
            ("m_origin", desc(14, 0), None, Some(xyz)),
            ("m_dirVec", desc(14, 0), None, Some(xyz)),
            ("m_endParams", desc(7, 0x10), Some(2), None),
        ],
    );
    let crv_drv = sb.add_class("CurveElemDriver", 0, &[("m_pCrv", desc(14, 1), None)]);
    let curve_elem = sb.add_class(
        "CurveElem",
        elem_base,
        &[
            ("m_sketchPlaneId", desc(14, 0), Some(elem_id)),
            ("m_isReferenceLine", desc(1, 0), None),
            ("m_pMembership", desc(14, 1), None),
            ("m_pDriver", desc(14, 1), None),
        ],
    );
    let ext_helper = sb.add_class(
        "ExtrusionElemExtrusionHelper",
        0,
        &[("m_sketchId", desc(14, 0), Some(elem_id))],
    );
    let pvs_d_entry = sb.add_class(
        "ParamDoubleEntry",
        0,
        &[
            ("m_paramId", desc(14, 0), Some(elem_id)),
            ("m_value", desc(7, 0), None),
        ],
    );
    let pvs_d = sb.add_class(
        "ParamValueSetDouble",
        0,
        &[("m_paramSet", desc(14, 0x50), Some(pvs_d_entry))],
    );
    let bind_entry = sb.add_class(
        "FamParamBindEntry",
        0,
        &[
            ("m_elemPropId", desc(14, 0), Some(elem_id)),
            ("m_famParamId", desc(14, 0), Some(elem_id)),
        ],
    );
    let fam_bind = sb.add_class(
        "FamilyParametrizedElemParamsCell",
        0,
        &[("m_paramDrivenData", desc(14, 0x50), Some(bind_entry))],
    );
    let extrusion = sb.add_class(
        "ExtrusionElem",
        elem_base,
        &[
            ("m_cutting", desc(1, 0), None),
            ("m_alwaysRefPlaneNorm", desc(1, 0), None),
            ("m_pHelper", desc(14, 1), None),
            ("m_pParamDbl", desc(14, 1), None),
            ("m_pBind", desc(14, 1), None),
        ],
    );
    let content_marker = sb.add_class("ContentMarker", 0, &[]);
    let _content_key = sb.add_class("ContentKey", 0, &[]);
    let seg_marker = sb.add_class("SegmentMarker", 0, &[]);
    let seg_check = sb.add_class("SegmentCheckback", 0, &[]);
    let (hist_tag, et_tag, inc_tag) = add_global_schema_classes(&mut sb, elem_id);

    let formats = insert_page_gaps(&gzip_encode(&sb.finish()));
    let all_ids = [1_i64, 10, 20, 21, 22, 23, 24, 25, 30];
    let (history, elem_table, inc) = build_global_tables(hist_tag, et_tag, inc_tag, id64, &all_ids);

    let push_base = |out: &mut Vec<u8>, id: i64| {
        push_id_w(out, id64, id);
        push_id_w(out, id64, -1);
        push_id_w(out, id64, -1);
        push_id_w(out, id64, -1);
        push_id_w(out, id64, -1);
        push_id_w(out, id64, -1);
        push_id_w(out, id64, -2_000_151); // Generic Models
    };
    let push_slot = |out: &mut Vec<u8>, pid: i64, val_ft: f64| {
        push_id_w(out, id64, pid);
        out.extend_from_slice(&val_ft.to_le_bytes());
        out.extend_from_slice(&0_i32.to_le_bytes());
        out.extend_from_slice(&encode_u16str(""));
        push_id_w(out, id64, -1);
        out.push(0);
        out.push(0);
        push_ptr(out, 0, gline);
    };

    let mut fam_b = Vec::new();
    fam_b.extend_from_slice(&family.to_le_bytes());
    push_base(&mut fam_b, 1);
    fam_b.extend_from_slice(&encode_u16str(""));
    push_ptr(&mut fam_b, 1, type_table);
    fam_b.extend_from_slice(&0_i32.to_le_bytes()); // active index 0
    fam_b.extend_from_slice(&2_u32.to_le_bytes()); // 2 types
    fam_b.extend_from_slice(&encode_u16str("Small"));
    fam_b.extend_from_slice(&1_u32.to_le_bytes());
    push_slot(&mut fam_b, 10, 2.0);
    fam_b.extend_from_slice(&encode_u16str("Large"));
    fam_b.extend_from_slice(&1_u32.to_le_bytes());
    push_slot(&mut fam_b, 10, 4.0);

    let mut param_b = Vec::new();
    param_b.extend_from_slice(&param_elem.to_le_bytes());
    push_base(&mut param_b, 10);
    param_b.push(0); // type parameter
    push_ptr(&mut param_b, 1, pdef_val);
    param_b.extend_from_slice(&encode_u16str("Width"));
    param_b.extend_from_slice(&encode_u16str("autodesk.spec.aec:length-2.0.0"));

    let mut plane_b = Vec::new();
    plane_b.extend_from_slice(&sketch_plane.to_le_bytes());
    push_base(&mut plane_b, 20);
    plane_b.push(0);
    push_ptr(&mut plane_b, 1, trf);
    push_trf(
        &mut plane_b,
        [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        [0.0, 0.0, 0.0],
    );

    let mut sketch_b = Vec::new();
    sketch_b.extend_from_slice(&var_sketch.to_le_bytes());
    push_base(&mut sketch_b, 21);
    push_id_w(&mut sketch_b, id64, 20);

    let make_curve = |id: i64, orig: [f64; 3], dir: [f64; 3], t1: f64| {
        let mut b = Vec::new();
        b.extend_from_slice(&curve_elem.to_le_bytes());
        push_base(&mut b, id);
        push_id_w(&mut b, id64, 20);
        b.push(0);
        push_ptr(&mut b, 1, sketch_mem);
        push_ptr(&mut b, 2, crv_drv);
        // SketchMembership
        push_id_w(&mut b, id64, 21);
        // CurveElemDriver -> GLine
        push_ptr(&mut b, 3, gline);
        // GLine
        push_xyz(&mut b, orig);
        push_xyz(&mut b, dir);
        b.extend_from_slice(&0.0_f64.to_le_bytes());
        b.extend_from_slice(&t1.to_le_bytes());
        (u64::try_from(id).unwrap(), b)
    };

    let mut ext_b = Vec::new();
    ext_b.extend_from_slice(&extrusion.to_le_bytes());
    push_base(&mut ext_b, 30);
    ext_b.push(0); // solid
    ext_b.push(1); // alwaysRefPlaneNorm
    push_ptr(&mut ext_b, 1, ext_helper);
    push_ptr(&mut ext_b, 2, pvs_d);
    push_ptr(&mut ext_b, 3, fam_bind);
    // Helper
    push_id_w(&mut ext_b, id64, 21);
    // ParamValueSetDouble (-1001800 = 0.0, -1001801 = 2.0)
    ext_b.extend_from_slice(&2_u32.to_le_bytes());
    push_id_w(&mut ext_b, id64, -1_001_800);
    ext_b.extend_from_slice(&0.0_f64.to_le_bytes());
    push_id_w(&mut ext_b, id64, -1_001_801);
    ext_b.extend_from_slice(&2.0_f64.to_le_bytes());
    // FamilyParametrizedElemParamsCell (-1001801 -> param 10)
    ext_b.extend_from_slice(&1_u32.to_le_bytes());
    push_id_w(&mut ext_b, id64, -1_001_801);
    push_id_w(&mut ext_b, id64, 10);

    let ch102 = vec![
        (1, fam_b),
        (10, param_b),
        (20, plane_b),
        (21, sketch_b),
        make_curve(22, [0.0, 0.0, 0.0], [1.0, 0.0, 0.0], 2.0),
        make_curve(23, [2.0, 0.0, 0.0], [0.0, 1.0, 0.0], 1.0),
        make_curve(24, [2.0, 1.0, 0.0], [-1.0, 0.0, 0.0], 2.0),
        make_curve(25, [0.0, 1.0, 0.0], [0.0, -1.0, 0.0], 1.0),
        (30, ext_b),
    ];
    let ch103 = vec![(
        30,
        build_brep_box_body(&gtags, id64, [0.0, 0.0, 0.0], [2.0, 1.0, 2.0], -1),
    )];

    let mut part = vec![0x09, 0, 0, 0, 0, 0, 0, 0];
    wrap_tagged_segment(&mut part, seg_marker, seg_check, 102, id64, &ch102);
    wrap_tagged_segment(&mut part, seg_marker, seg_check, 103, id64, &ch103);
    part.extend_from_slice(&content_marker.to_le_bytes());
    part.extend_from_slice(&0_u32.to_le_bytes());
    part.extend_from_slice(&u32::MAX.to_le_bytes());

    let bfi = build_basic_file_info_v14(crate::test_support::BasicFileInfoV14 {
        format_year: "2024",
        build: "20230501_1200(x64)",
        last_save_path: "box_family.rfa",
        locale: "ENU",
        doc_guid: "dddf3e0e-b92e-4c55-8121-a336004c953a",
        doc_inc: "1",
        author: "Autodesk Revit",
        client_app: "RevitApplication",
    });
    let part_atom = build_part_atom_xml("BoxFamily", "Generic Models", "2024", Some(2));
    let preview = build_revit_preview_stream(&minimal_png(16, 16));

    build_cfb(&[
        CfbNode::storage("Formats", vec![CfbNode::stream("Latest", &formats)]),
        CfbNode::storage(
            "Global",
            vec![
                CfbNode::stream("History", &history),
                CfbNode::stream("ElemTable", &elem_table),
                CfbNode::stream("DocumentIncrementTable", &inc),
            ],
        ),
        CfbNode::storage("Partitions", vec![CfbNode::stream("0", &part)]),
        CfbNode::stream("BasicFileInfo", &bfi),
        CfbNode::stream("RevitPreview4.0", &preview),
        CfbNode::stream("PartAtom", &part_atom),
    ])
}

/// Builds a synthetic legacy Revit 2008 project (`BasicFileInfo` v1,
/// pre-2014 schema without GUID lists, no `SegmentMarker`, `h0 = 4`
/// single-member partition with positional channel-102/103 records).
pub(crate) fn synthetic_project_legacy_2008() -> Vec<u8> {
    let mut sb = SchemaBuilder::new(false);
    let id_inner = sb.add_class("ElemId32Inner", 0, &[("m_id", desc(4, 0), None)]);
    let elem_id = sb.add_class("ElementId", 0, &[("m_id", desc(14, 0), Some(id_inner))]);
    let xyz = sb.add_class_fixed_array("XYZ", 0, "m_xyz", 7, 3);
    let plane_surf = sb.add_class("Plane", 0, &[("m_origin", desc(14, 0), Some(xyz))]);
    let elem_base = sb.add_class(
        "Element",
        0,
        &[
            ("m_id", desc(14, 0), Some(elem_id)),
            ("m_assocLevelId", desc(14, 0), Some(elem_id)),
            ("m_famId", desc(14, 0), Some(elem_id)),
            ("m_createdPhaseId", desc(14, 0), Some(elem_id)),
            ("m_demolishedPhaseId", desc(14, 0), Some(elem_id)),
            ("m_designOptionId", desc(14, 0), Some(elem_id)),
        ],
    );
    let level = sb.add_class(
        "Level",
        elem_base,
        &[
            ("m_text", desc(8, 0x60), None),
            ("m_isBuildingStory", desc(1, 0), None),
            ("m_pSurface", desc(14, 1), None),
        ],
    );
    let formats = gzip_encode(&sb.finish());

    let mut level_b = Vec::new();
    level_b.extend_from_slice(&level.to_le_bytes());
    for v in [10_i32, -1, -1, -1, -1, -1] {
        level_b.extend_from_slice(&v.to_le_bytes());
    }
    level_b.extend_from_slice(&encode_u16str("Legacy Level 1"));
    level_b.push(1);
    push_ptr(&mut level_b, 1, plane_surf);
    push_xyz(&mut level_b, [0.0, 0.0, 0.0]);

    // Single-member h0 = 4: channel 101 (with id + u32::MAX sentinel), 102 (no id + word), 103 (no id + word).
    let mut member = Vec::new();
    // Channel 101: record id 10, empty body; sentinel u32::MAX, len 0, trailing len 0.
    member.extend_from_slice(&10_u32.to_le_bytes());
    member.extend_from_slice(&0_u32.to_le_bytes());
    member.extend_from_slice(&0_u32.to_le_bytes());
    member.extend_from_slice(&u32::MAX.to_le_bytes());
    member.extend_from_slice(&0_u32.to_le_bytes());
    member.extend_from_slice(&0_u32.to_le_bytes());
    // Channel 102: word, len, body, len; closing record len 0, trailing len 0.
    let blen = u32::try_from(level_b.len()).unwrap();
    member.extend_from_slice(&0_u32.to_le_bytes());
    member.extend_from_slice(&blen.to_le_bytes());
    member.extend_from_slice(&level_b);
    member.extend_from_slice(&blen.to_le_bytes());
    member.extend_from_slice(&0_u32.to_le_bytes());
    member.extend_from_slice(&0_u32.to_le_bytes());
    member.extend_from_slice(&0_u32.to_le_bytes());
    // Channel 103: word, len 0, trailing len 0; closing record.
    member.extend_from_slice(&0_u32.to_le_bytes());
    member.extend_from_slice(&0_u32.to_le_bytes());
    member.extend_from_slice(&0_u32.to_le_bytes());
    member.extend_from_slice(&0_u32.to_le_bytes());
    member.extend_from_slice(&0_u32.to_le_bytes());
    member.extend_from_slice(&0_u32.to_le_bytes());

    let mut part = vec![4_u8, 0, 0, 0, 0, 0, 0, 0];
    part.extend_from_slice(&gzip_encode(&member));

    let bfi = build_basic_file_info_v1("20070321_1900", "legacy_2008.rvt");
    let proj_info = build_project_information_zip("Legacy Project", "2008", "Legacy Project", "08");

    build_cfb(&[
        CfbNode::storage("Formats", vec![CfbNode::stream("Latest", &formats)]),
        CfbNode::storage("Partitions", vec![CfbNode::stream("0", &part)]),
        CfbNode::stream("BasicFileInfo", &bfi),
        CfbNode::stream("ProjectInformation", &proj_info),
    ])
}

/// Builds a synthetic legacy Revit 2013 `.rfa` family (`BasicFileInfo` v6
/// odd-aligned, pre-2014 schema without GUID lists, `h0 = 7`, archive `0x18`
/// `Contents`, `Global/History`, and `Global/PartitionTable`).
pub(crate) fn synthetic_family_legacy_2013() -> Vec<u8> {
    let mut sb = SchemaBuilder::new(false);
    let elem_id = sb.add_class("ElementId", 0, &[("m_value", desc(4, 0), None)]);
    let elem_rec = sb.add_class(
        "ElemRec",
        0,
        &[
            ("m_id", desc(14, 0), Some(elem_id)),
            ("m_OwningElementId", desc(14, 0), Some(elem_id)),
            ("m_partitionId", desc(4, 0), None),
        ],
    );
    let _elem_table = sb.add_class(
        "ElemTable",
        0,
        &[("m_elemArr", desc(14, 0x50), Some(elem_rec))],
    );
    let guid_wrap = sb.add_class("GuidWrap", 0, &[("m_guid", desc(9, 0), None)]);
    sb.add_class(
        "Episode",
        0,
        &[
            ("m_eGUID", desc(14, 0), Some(guid_wrap)),
            ("m_strength", desc(2, 0), None),
        ],
    );
    let episode_list = sb.add_class("EpisodeList", 0, &[("m_oEpisodes", desc(14, 0x51), None)]);
    let hist_tag = sb.add_class(
        "DocumentHistory",
        0,
        &[
            ("m_episodeList", desc(14, 0), Some(episode_list)),
            ("m_hdrA", desc(4, 0), None),
            ("m_hdrB", desc(4, 0), None),
            ("m_hdrEpisodeCount", desc(4, 0), None),
            ("m_hdrC", desc(4, 0), None),
            ("m_creationGUID", desc(14, 0), Some(guid_wrap)),
            ("m_detachGUID", desc(14, 0), Some(guid_wrap)),
            ("m_upgradeGUID", desc(14, 0), Some(guid_wrap)),
            ("m_previousUpgradeGUID", desc(14, 0), Some(guid_wrap)),
            ("m_saveAsGUID", desc(14, 0), Some(guid_wrap)),
            ("m_upgradeVersions", desc(4, 0x50), None),
        ],
    );
    let _element = sb.add_class("Element", 0, &[]);
    let _content_marker = sb.add_class("ContentMarker", 0, &[]);
    let _content_key = sb.add_class("ContentKey", 0, &[]);
    let _seg_marker = sb.add_class("SegmentMarker", 0, &[]);
    let _seg_check = sb.add_class("SegmentCheckback", 0, &[]);
    let formats = gzip_encode(&sb.finish());

    let proj_guid = [
        0xaa, 0xbb, 0xcc, 0xdd, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0x00, 0xee,
        0xff,
    ];
    let mut hist_raw = vec![0_u8; 0x6a + 4 + 17 + 4];
    hist_raw[0..2].copy_from_slice(&hist_tag.to_le_bytes());
    hist_raw[0x0e..0x12].copy_from_slice(&1_u32.to_le_bytes());
    for off in [0x16_usize, 0x26, 0x36, 0x46, 0x56] {
        hist_raw[off..off + 16].copy_from_slice(&proj_guid);
    }
    hist_raw[0x6a..0x6e].copy_from_slice(&1_u32.to_le_bytes());
    hist_raw[0x6e..0x7e].copy_from_slice(&proj_guid);
    hist_raw[0x7e] = 0x1e;
    let mut history = vec![0_u8; 8];
    history.extend_from_slice(&gzip_encode(&hist_raw));

    let mut pt_raw = Vec::new();
    pt_raw.extend_from_slice(&200_u16.to_le_bytes());
    pt_raw.extend_from_slice(&1_u32.to_le_bytes());
    pt_raw.extend_from_slice(&1_u32.to_le_bytes());
    pt_raw.extend_from_slice(&[0x11_u8; 16]);
    pt_raw.extend_from_slice(&[0_u8; 21]);
    push_len_utf16(&mut pt_raw, "Workset1");
    pt_raw.extend_from_slice(&[0_u8; 20]);
    let mut part_table = vec![0_u8; 8];
    part_table.extend_from_slice(&gzip_encode(&pt_raw));

    let mut contents = Vec::new();
    contents.extend_from_slice(&crate::release::archive::ARCHIVE_MAGIC.to_le_bytes());
    contents.extend_from_slice(&0x18_u32.to_le_bytes());
    contents.extend_from_slice(&1_u32.to_le_bytes());
    contents.extend_from_slice(&0_u32.to_le_bytes());
    contents.extend_from_slice(&[0_u8; 66]);
    contents.extend_from_slice(&crate::release::archive::ARCHIVE_MAGIC.to_le_bytes());
    contents.extend_from_slice(&0_u32.to_le_bytes());
    contents.extend_from_slice(&gzip_encode(b"\x59\x05\x00\x00\x00\x00"));

    let bfi =
        build_basic_file_info_v6("Autodesk Revit Architecture 2013", "legacy_door.rfa", "ENU");
    let part_atom = build_part_atom_xml("Legacy Door", "Doors", "2013", Some(1));
    let part = [7_u8, 0, 0, 0, 0, 0, 0, 0];

    build_cfb(&[
        CfbNode::storage("Formats", vec![CfbNode::stream("Latest", &formats)]),
        CfbNode::storage(
            "Global",
            vec![
                CfbNode::stream("History", &history),
                CfbNode::stream("PartitionTable", &part_table),
            ],
        ),
        CfbNode::storage("Partitions", vec![CfbNode::stream("0", &part)]),
        CfbNode::stream("BasicFileInfo", &bfi),
        CfbNode::stream("Contents", &contents),
        CfbNode::stream("PartAtom", &part_atom),
    ])
}
