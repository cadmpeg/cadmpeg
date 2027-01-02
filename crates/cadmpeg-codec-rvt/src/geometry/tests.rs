// SPDX-License-Identifier: Apache-2.0
//! Synthetic unit tests for the Revit exact-geometry decoder.

use std::sync::Arc;

use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::tessellation::TessellationMesh;
use cadmpeg_ir::topology::BodyKind;
use cadmpeg_ir::{CadIr, ExternalDocument};

use crate::geometry::curves::{self, RevitCurve};
use crate::geometry::surfaces::{self, RevitSurface};
use crate::geometry::traversal::{collect_model_items, has_own_model_geometry};
use crate::geometry::{decode_element_geometry, ElementGeomCtx, GeometryStats};
use crate::ids::{self, DocKey};
use crate::loss::RvtLossCode;
use crate::reader::{GraphEdge, GraphObject, ObjectGraph};
use crate::space::FEET_TO_MM;
use crate::value::{FieldValue, ObjData, PtrRef};

fn obj_data(mut pairs: Vec<(&str, FieldValue)>) -> ObjData {
    pairs.sort_by(|a, b| a.0.cmp(b.0));
    let keys: Arc<[Arc<str>]> = pairs.iter().map(|(k, _)| Arc::from(*k)).collect();
    let values: Box<[FieldValue]> = pairs.into_iter().map(|(_, v)| v).collect();
    ObjData { keys, values }
}

fn node(class_name: &str, token: u32, pairs: Vec<(&str, FieldValue)>) -> GraphObject {
    GraphObject {
        class_tag: 12,
        class_name: Arc::from(class_name),
        token,
        fields: obj_data(pairs),
    }
}

fn f_arr(vals: &[f64]) -> FieldValue {
    FieldValue::Array(vals.iter().map(|&v| FieldValue::F64(v)).collect())
}

fn i_arr(vals: &[i32]) -> FieldValue {
    FieldValue::Array(vals.iter().map(|&v| FieldValue::I32(v)).collect())
}

fn pt3(p: [f64; 3]) -> FieldValue {
    f_arr(&p)
}

fn pt2(p: [f64; 2]) -> FieldValue {
    f_arr(&p)
}

fn elem_id_val(id: i64) -> FieldValue {
    FieldValue::Object(Box::new(obj_data(vec![(
        "m_id",
        FieldValue::Object(Box::new(obj_data(vec![("m_id64", FieldValue::I64(id))]))),
    )])))
}

struct GraphBuilder {
    objects: Vec<GraphObject>,
    edges: Vec<GraphEdge>,
    next_off: usize,
}

impl GraphBuilder {
    fn new() -> Self {
        Self {
            objects: Vec::new(),
            edges: Vec::new(),
            next_off: 1,
        }
    }

    fn push(&mut self, obj: GraphObject) -> usize {
        let idx = self.objects.len();
        self.objects.push(obj);
        idx
    }

    fn fwd_ptr(&mut self, src: usize, target: usize) -> FieldValue {
        let off = self.next_off;
        self.next_off += 4;
        let tok = self.objects[target].token;
        let tag = self.objects[target].class_tag;
        self.edges.push(GraphEdge {
            source: src,
            pointer_offset: off,
            pointer_token: tok,
            target,
            target_class_tag: tag,
        });
        FieldValue::Pointer(PtrRef {
            token: tok,
            class_tag: Some(tag),
            offset: off,
        })
    }

    fn backref_ptr(&mut self, target_token: u32) -> FieldValue {
        let off = self.next_off;
        self.next_off += 4;
        FieldValue::Pointer(PtrRef {
            token: target_token,
            class_tag: None,
            offset: off,
        })
    }

    fn null_ptr(&mut self) -> FieldValue {
        let off = self.next_off;
        self.next_off += 4;
        FieldValue::Pointer(PtrRef {
            token: 0,
            class_tag: None,
            offset: off,
        })
    }

    fn set_field(&mut self, idx: usize, key: &str, val: FieldValue) {
        let obj = &mut self.objects[idx];
        let mut pairs: Vec<(Arc<str>, FieldValue)> = obj
            .fields
            .keys
            .iter()
            .cloned()
            .zip(obj.fields.values.iter().cloned())
            .filter(|(k, _)| k.as_ref() != key)
            .collect();
        pairs.push((Arc::from(key), val));
        pairs.sort_by(|a, b| a.0.as_ref().cmp(b.0.as_ref()));
        obj.fields.keys = pairs.iter().map(|(k, _)| Arc::clone(k)).collect();
        obj.fields.values = pairs.into_iter().map(|(_, v)| v).collect();
    }

    fn build(self) -> ObjectGraph {
        ObjectGraph::from_test_parts(self.objects, self.edges)
    }
}

fn uv_pair(u0: [f64; 2], u1: [f64; 2]) -> FieldValue {
    FieldValue::Object(Box::new(obj_data(vec![(
        "uv",
        FieldValue::Array(vec![pt2(u0), pt2(u1)].into()),
    )])))
}

type BoxFaceDef = ([f64; 3], [f64; 3], [f64; 3], i64, [usize; 4]);

/// Builds a closed 2 x 3 x 4 ft axis-aligned box with token-only backreference
/// pointers (`class_tag == None`) and circular `Edge -> EdgeLoop` rings.
fn build_box_graph(width: f64, depth: f64, height: f64) -> ObjectGraph {
    build_box_graph_with(width, depth, height, |_, vertex| vertex)
}

/// As [`build_box_graph`], where a face states the parameters of the vertex
/// `stated(face, vertex)` for `vertex`.
fn build_box_graph_with(
    width: f64,
    depth: f64,
    height: f64,
    stated: impl Fn(usize, usize) -> usize,
) -> ObjectGraph {
    let mut builder = GraphBuilder::new();
    let root = builder.push(node("GElement", 0, vec![]));
    let geom = builder.push(node("Geometry", 1, vec![]));
    let gp = builder.fwd_ptr(root, geom);
    builder.set_field(root, "m_subNodes", FieldValue::Array(vec![gp].into()));

    // 8 vertices.
    let verts = [
        [0.0, 0.0, 0.0],
        [width, 0.0, 0.0],
        [width, depth, 0.0],
        [0.0, depth, 0.0],
        [0.0, 0.0, height],
        [width, 0.0, height],
        [width, depth, height],
        [0.0, depth, height],
    ];
    // 6 faces: (origin, x_vec, y_vec, render_style, ordered vertex indices CCW outward).
    let face_defs: [BoxFaceDef; 6] = [
        (
            [0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [1.0, 0.0, 0.0],
            101,
            [0, 3, 2, 1],
        ), // -Z
        (
            [0.0, 0.0, height],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            102,
            [4, 5, 6, 7],
        ), // +Z
        (
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            103,
            [0, 1, 5, 4],
        ), // -Y
        (
            [0.0, depth, 0.0],
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0],
            104,
            [3, 7, 6, 2],
        ), // +Y
        (
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            [0.0, 1.0, 0.0],
            105,
            [0, 4, 7, 3],
        ), // -X
        (
            [width, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            106,
            [1, 2, 6, 5],
        ), // +X
    ];

    let mut face_idxs = Vec::new();
    let mut loop_idxs = Vec::new();
    let mut tok = 10_u32;
    for (fi, &(orig, xv, yv, rstyle, _)) in face_defs.iter().enumerate() {
        let f_tok = tok;
        tok += 1;
        let f_idx = builder.push(node(
            "Face",
            f_tok,
            vec![
                ("m_faceFlags_v9", FieldValue::I64(4)),
                ("m_renderStyleId", elem_id_val(rstyle)),
            ],
        ));
        let s_idx = builder.push(node(
            "Plane",
            tok,
            vec![
                ("m_orientFlag", FieldValue::Bool(true)),
                ("m_origin", pt3(orig)),
                ("m_xVec", pt3(xv)),
                ("m_yVec", pt3(yv)),
            ],
        ));
        tok += 1;
        let l_idx = builder.push(node(
            "EdgeLoop",
            tok,
            vec![("m_open", FieldValue::Bool(false))],
        ));
        tok += 1;
        let sp = builder.fwd_ptr(f_idx, s_idx);
        let lp = builder.fwd_ptr(f_idx, l_idx);
        let nl = builder.null_ptr();
        let pf = builder.backref_ptr(f_tok);
        builder.set_field(f_idx, "m_pSurf", sp);
        builder.set_field(f_idx, "m_pFirstLoop", lp);
        builder.set_field(l_idx, "m_nextLoop", nl);
        builder.set_field(l_idx, "m_pFace", pf);
        face_idxs.push(f_idx);
        loop_idxs.push(l_idx);
        let _ = fi;
    }

    let proj_uv = |fi: usize, p: [f64; 3]| -> [f64; 2] {
        let (orig, xv, yv, _, _) = face_defs[fi];
        let dv = [p[0] - orig[0], p[1] - orig[1], p[2] - orig[2]];
        [
            dv[0] * xv[0] + dv[1] * xv[1] + dv[2] * xv[2],
            dv[0] * yv[0] + dv[1] * yv[1] + dv[2] * yv[2],
        ]
    };

    // Build 12 unique undirected edges shared by 2 faces each.
    let mut edge_map =
        std::collections::BTreeMap::<(usize, usize), (usize, u32, usize, usize)>::new();
    let mut face_edges: Vec<Vec<(usize, usize)>> = vec![Vec::new(); 6];
    for (fi, &(_, _, _, _, corner_idxs)) in face_defs.iter().enumerate() {
        for k in 0..4 {
            let a = corner_idxs[k];
            let c = corner_idxs[(k + 1) % 4];
            let key = (a.min(c), a.max(c));
            if let Some(&(e_idx, _, f0, _)) = edge_map.get(&key) {
                edge_map.insert(key, (e_idx, builder.objects[e_idx].token, f0, fi));
                face_edges[fi].push((e_idx, 1));
            } else {
                let e_tok = tok;
                tok += 1;
                let e_idx = builder.push(node(
                    "Edge",
                    e_tok,
                    vec![("m_interiorEdgePnts", FieldValue::Array(vec![].into()))],
                ));
                edge_map.insert(key, (e_idx, e_tok, fi, usize::MAX));
                face_edges[fi].push((e_idx, 0));
            }
        }
    }

    // Wire m_pFace[2], m_firstAndLastEdgePnts[2], and circular m_next[2] rings.
    for (&(a, c), &(e_idx, _, f0, f1)) in &edge_map {
        let f0_tok = builder.objects[face_idxs[f0]].token;
        let f1_tok = builder.objects[face_idxs[f1]].token;
        let p0 = builder.backref_ptr(f0_tok);
        let p1 = builder.backref_ptr(f1_tok);
        builder.set_field(e_idx, "m_pFace", FieldValue::Array(vec![p0, p1].into()));
        let ends = FieldValue::Array(
            vec![
                uv_pair(
                    proj_uv(f0, verts[stated(f0, a)]),
                    proj_uv(f1, verts[stated(f1, a)]),
                ),
                uv_pair(
                    proj_uv(f0, verts[stated(f0, c)]),
                    proj_uv(f1, verts[stated(f1, c)]),
                ),
            ]
            .into(),
        );
        builder.set_field(e_idx, "m_firstAndLastEdgePnts", ends);
        let n0 = builder.null_ptr();
        let n1 = builder.null_ptr();
        builder.set_field(e_idx, "m_next", FieldValue::Array(vec![n0, n1].into()));
    }

    for (fi, list) in face_edges.iter().enumerate() {
        let l_idx = loop_idxs[fi];
        let l_tok = builder.objects[l_idx].token;
        let first_ptr = builder.backref_ptr(builder.objects[list[0].0].token);
        builder.set_field(l_idx, "m_next", first_ptr);
        for pos in 0..list.len() {
            let (e_idx, side) = list[pos];
            let next_tok = if pos + 1 < list.len() {
                builder.objects[list[pos + 1].0].token
            } else {
                l_tok
            };
            let nxt_ptr = builder.backref_ptr(next_tok);
            let mut nexts = builder.objects[e_idx]
                .field("m_next")
                .and_then(FieldValue::as_array)
                .unwrap()
                .to_vec();
            nexts[side] = nxt_ptr;
            builder.set_field(e_idx, "m_next", FieldValue::Array(nexts.into()));
        }
    }

    let face_ptrs: Vec<FieldValue> = face_idxs
        .iter()
        .map(|&fi| builder.fwd_ptr(geom, fi))
        .collect();
    builder.set_field(geom, "m_pFaces", FieldValue::Array(face_ptrs.into()));
    builder.build()
}

#[test]
fn plane_box_solid_is_closed_and_validates() {
    let graph = build_box_graph(2.0, 3.0, 4.0);
    let mut ir = CadIr::empty();
    let root_id = ids::root_definition_id();
    let def_id = ids::inplace_definition_id(DocKey::Main, 1001);
    let occ_id = ids::occurrence_id(DocKey::Main, 1001, 0);

    let mut stats = GeometryStats::default();
    let mut losses = Vec::new();
    let out = decode_element_geometry(
        &ElementGeomCtx {
            doc: DocKey::Main,
            elem_id: 1001,
            owner_class: "SWall",
            owner_def: &def_id,
            gstyle_categories: None,
        },
        &graph,
        &mut ir,
        &mut stats,
        &mut losses,
    );

    assert!(losses.is_empty(), "unexpected losses: {losses:?}");
    assert_eq!(out.bodies.len(), 1);
    assert_eq!(stats.solid_bodies, 1);
    assert_eq!(stats.sheet_bodies, 0);
    assert_eq!(stats.faces, 6);
    assert_eq!(stats.edges, 12);
    assert_eq!(stats.laminar_edges, 0);
    assert_eq!(ir.geometry.vertices.len(), 8);
    assert_eq!(ir.geometry.bodies[0].kind, BodyKind::Solid);
    assert_eq!(out.face_materials.len(), 6);
    let style_ids: Vec<Option<i64>> = out
        .face_materials
        .iter()
        .map(|(_, m)| m.render_style_id)
        .collect();
    assert_eq!(
        style_ids,
        vec![
            Some(101),
            Some(102),
            Some(103),
            Some(104),
            Some(105),
            Some(106)
        ]
    );

    let mut root_def = ProductDefinition::root(root_id, ExternalDocument::default());
    root_def.kind = Some(ProductDefinitionKind::Assembly);
    root_def.occurrences.push(occ_id.clone());
    let mut part_def = ProductDefinition::new(def_id.clone(), Storage::Embedded);
    part_def.kind = Some(ProductDefinitionKind::Part);
    part_def.bodies = out.bodies;
    ir.model
        .occurrences
        .push(Occurrence::new(occ_id, def_id, None));
    ir.model.product_definitions.push(root_def);
    ir.model.product_definitions.push(part_def);
    crate::decode::sort_and_dedup_ir(&mut ir);

    let report = cadmpeg_check::validate::validate_neutral(&ir).expect("validate_neutral");
    let errors: Vec<_> = report
        .findings
        .iter()
        .filter(|i| i.severity == cadmpeg_ir::report::Severity::Error)
        .collect();
    assert!(errors.is_empty(), "validation errors: {errors:#?}");
}

#[test]
fn a_trim_loop_that_crosses_itself_is_reported() {
    // The last face states two of its corners for each other.
    let graph = build_box_graph_with(2.0, 3.0, 4.0, |face, vertex| match (face, vertex) {
        (5, 1) => 2,
        (5, 2) => 1,
        _ => vertex,
    });
    let mut ir = CadIr::empty();
    let def_id = ids::inplace_definition_id(DocKey::Main, 1001);
    let mut losses = Vec::new();
    decode_element_geometry(
        &ElementGeomCtx {
            doc: DocKey::Main,
            elem_id: 1001,
            owner_class: "SWall",
            owner_def: &def_id,
            gstyle_categories: None,
        },
        &graph,
        &mut ir,
        &mut GeometryStats::default(),
        &mut losses,
    );

    assert!(
        losses
            .iter()
            .any(|loss| loss.message.contains("trim loops of a face cross")),
        "{losses:?}"
    );
}

#[test]
fn surface_conversions_exact() {
    // Left-handed cylinder flips v_scale and flip_normal.
    let lh_cyl = RevitSurface::Cyl {
        center_ft: [0.0, 0.0, 0.0],
        x_vec: [1.0, 0.0, 0.0],
        y_vec: [0.0, -1.0, 0.0],
        z_vec: [0.0, 0.0, 1.0],
        radius_ft: 2.0,
        orient_flag: true,
    };
    let c = lh_cyl.to_cadir().expect("lh cyl");
    assert!(c.flip_normal);
    assert!(matches!(c.geometry, SolvedSurfaceGeometry::Cylinder(_)));
    let uv = c.param_map.map_uv([0.5, 3.0]);
    assert!((uv[0] - 0.5).abs() < 1.0e-12);
    assert!((uv[1] + 3.0 * FEET_TO_MM).abs() < 1.0e-9);

    // ConeSurf slant length scales by cos(half_angle).
    let alpha = 0.4_f64;
    let cone = RevitSurface::Cone {
        center_ft: [0.0, 0.0, 0.0],
        x_vec: [1.0, 0.0, 0.0],
        y_vec: [0.0, 1.0, 0.0],
        z_vec: [0.0, 0.0, 1.0],
        half_angle: alpha,
        orient_flag: true,
    };
    let cc = cone.to_cadir().expect("cone");
    assert!(matches!(cc.geometry, SolvedSurfaceGeometry::Cone(_)));
    assert!((cc.param_map.map_uv([0.0, 5.0])[1] - 5.0 * alpha.cos() * FEET_TO_MM).abs() < 1.0e-9);

    // SurfRev + GArc on axis -> SphereSurface.
    let sphere_rev = RevitSurface::SurfRev {
        center_ft: [0.0, 0.0, 0.0],
        x_vec: [1.0, 0.0, 0.0],
        y_vec: [0.0, 1.0, 0.0],
        z_vec: [0.0, 0.0, 1.0],
        profile: RevitCurve::Arc {
            center_ft: [0.0, 0.0, 1.0],
            x_vec: [1.0, 0.0, 0.0],
            y_vec: [0.0, 0.0, 1.0],
            radius_ft: 2.0,
            end_params: [-1.0, 1.0],
        },
        orient_flag: true,
        envelope: None,
    };
    assert!(matches!(
        sphere_rev.to_cadir().expect("sphere").geometry,
        SolvedSurfaceGeometry::Sphere(_)
    ));

    // SurfRev + GArc off axis -> TorusSurface.
    let torus_rev = RevitSurface::SurfRev {
        center_ft: [0.0, 0.0, 0.0],
        x_vec: [1.0, 0.0, 0.0],
        y_vec: [0.0, 1.0, 0.0],
        z_vec: [0.0, 0.0, 1.0],
        profile: RevitCurve::Arc {
            center_ft: [5.0, 0.0, 0.0],
            x_vec: [1.0, 0.0, 0.0],
            y_vec: [0.0, 0.0, 1.0],
            radius_ft: 1.0,
            end_params: [0.0, std::f64::consts::TAU],
        },
        orient_flag: true,
        envelope: None,
    };
    assert!(matches!(
        torus_rev.to_cadir().expect("torus").geometry,
        SolvedSurfaceGeometry::Torus(_)
    ));

    // SurfRev + oblique GLine -> ConeSurface.
    let cone_rev = RevitSurface::SurfRev {
        center_ft: [0.0, 0.0, 0.0],
        x_vec: [1.0, 0.0, 0.0],
        y_vec: [0.0, 1.0, 0.0],
        z_vec: [0.0, 0.0, 1.0],
        profile: RevitCurve::Line {
            origin_ft: [1.0, 0.0, 0.0],
            dir: [1.0, 0.0, 2.0],
            end_params: [0.0, 3.0],
        },
        orient_flag: true,
        envelope: None,
    };
    assert!(matches!(
        cone_rev.to_cadir().expect("cone rev").geometry,
        SolvedSurfaceGeometry::Cone(_)
    ));

    // RuledSurf with null fallback point -> NurbsSurface.
    let ruled = RevitSurface::Ruled {
        curve1: Some(RevitCurve::Arc {
            center_ft: [0.0, 0.0, 0.0],
            x_vec: [1.0, 0.0, 0.0],
            y_vec: [0.0, 1.0, 0.0],
            radius_ft: 2.0,
            end_params: [0.0, 1.5],
        }),
        curve2: None,
        point1_ft: None,
        point2_ft: Some([0.0, 0.0, 4.0]),
        orient_flag: true,
        envelope: None,
    };
    assert!(matches!(
        ruled.to_cadir().expect("ruled").geometry,
        SolvedSurfaceGeometry::Nurbs(_)
    ));

    // HermiteSurf with envelope slightly past v_params -> NurbsSurface.
    let hermite = RevitSurface::Hermite {
        u_params: vec![0.0, 1.0],
        v_params: vec![0.0, 1.0],
        points_ft: vec![
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.1],
            [0.0, 1.0, 0.2],
            [1.0, 1.0, 0.3],
        ],
        du_ft: vec![[1.0, 0.0, 0.0]; 4],
        dv_ft: vec![[0.0, 1.0, 0.0]; 4],
        duv_ft: vec![[0.0, 0.0, 0.0]; 4],
        orient_flag: true,
        envelope: Some([[0.0, -0.05], [1.0, 1.05]]),
    };
    assert!(matches!(
        hermite.to_cadir().expect("hermite").geometry,
        SolvedSurfaceGeometry::Nurbs(_)
    ));

    // TempImportNurbsSurf emits explicit SurfaceDrop.
    let mut b = GraphBuilder::new();
    let s = b.push(node("TempImportNurbsSurf", 1, vec![]));
    let g = b.build();
    assert!(surfaces::parse_surface(&g, s).is_err());
}

#[test]
fn curve_conversions_exact() {
    let mut b = GraphBuilder::new();
    let ln = b.push(node(
        "GLine",
        1,
        vec![
            ("m_origin", pt3([0.0, 0.0, 0.0])),
            ("m_dirVec", pt3([1.0, 0.0, 0.0])),
            ("m_endParams", f_arr(&[0.0, 5.0])),
        ],
    ));
    let ell = b.push(node(
        "GEllipse",
        2,
        vec![
            ("m_center", pt3([0.0, 0.0, 0.0])),
            ("m_xVec", pt3([1.0, 0.0, 0.0])),
            ("m_yVec", pt3([0.0, 1.0, 0.0])),
            ("m_xLen", FieldValue::F64(1.0)),
            ("m_yLen", FieldValue::F64(3.0)),
            ("m_endParams", f_arr(&[0.0, 1.0])),
        ],
    ));
    let hel = b.push(node(
        "GCylindricalHelix",
        3,
        vec![
            ("m_basePnt", pt3([0.0, 0.0, 0.0])),
            ("m_xVec", pt3([1.0, 0.0, 0.0])),
            ("m_yVec", pt3([0.0, 1.0, 0.0])),
            ("m_zVec", pt3([0.0, 0.0, 1.0])),
            ("m_radius", FieldValue::F64(2.0)),
            ("m_pitchOver2PI", FieldValue::F64(0.5)),
            ("m_endParams", f_arr(&[0.0, std::f64::consts::TAU])),
        ],
    ));
    let off = b.push(node("GOffsetCurve", 4, vec![]));
    let g = b.build();

    let cl = curves::parse_curve(&g.objects[ln])
        .expect("line")
        .to_cadir()
        .expect("conv");
    assert!(matches!(
        cl,
        curves::ConvertedCurve::Solved {
            geometry: SolvedCurveGeometry::Line(_),
            ..
        }
    ));
    let ce = curves::parse_curve(&g.objects[ell])
        .expect("ellipse")
        .to_cadir()
        .expect("conv");
    assert!(matches!(
        ce,
        curves::ConvertedCurve::Solved {
            geometry: SolvedCurveGeometry::Ellipse(_),
            ..
        }
    ));
    let ch = curves::parse_curve(&g.objects[hel])
        .expect("helix")
        .to_cadir()
        .expect("conv");
    assert!(matches!(ch, curves::ConvertedCurve::Procedural(_)));
    assert!(curves::parse_curve(&g.objects[off]).is_err());

    // GHermiteSpline converts to exact cubic NurbsCurve matching eval_ft.
    let herm = RevitCurve::Hermite {
        params: vec![0.0, 2.0],
        points_ft: vec![[0.0, 0.0, 0.0], [2.0, 1.0, 0.0]],
        tangents_ft: vec![[1.0, 0.0, 0.0], [1.0, 1.0, 0.0]],
        end_params: [0.0, 2.0],
    };
    let n = herm.to_nurbs_mm_raw().expect("hermite nurbs");
    assert_eq!(n.degree(), 3);
    assert_eq!(n.pole_count(), 4);
}

#[test]
fn mesh_bindings_and_normals() {
    for (flag, expect_corner) in [(0_i64, false), (1, false), (2, true)] {
        let mut b = GraphBuilder::new();
        let root = b.push(node("GElement", 0, vec![]));
        let pm = b.push(node(
            "GPolyMesh",
            1,
            vec![
                ("m_materialID", elem_id_val(500)),
                ("m_interiorGStyleID", elem_id_val(623)),
            ],
        ));
        let (pts, facets, norms, topo_cls) = match flag {
            0 => (
                vec![
                    pt3([0.0, 0.0, 0.0]),
                    pt3([1.0, 0.0, 0.0]),
                    pt3([0.0, 1.0, 0.0]),
                ],
                vec![i_arr(&[0, 1, 2])],
                vec![pt3([0.0, 0.0, 3.0]); 3],
                "FacetedTopology0",
            ),
            1 => (
                vec![
                    pt3([0.0, 0.0, 0.0]),
                    pt3([1.0, 0.0, 0.0]),
                    pt3([0.0, 1.0, 0.0]),
                ],
                vec![i_arr(&[0, 1, 2])],
                Vec::new(),
                "FacetedTopology0",
            ),
            _ => (
                vec![
                    pt3([0.0, 0.0, 0.0]),
                    pt3([1.0, 0.0, 0.0]),
                    pt3([0.0, 1.0, 0.0]),
                    pt3([1.0, 1.0, 0.0]),
                ],
                vec![i_arr(&[0, 1, 3, 2])],
                vec![pt3([0.0, 0.0, 5.0])],
                "FacetedTopology8",
            ),
        };
        let ft = b.push(node(
            topo_cls,
            2,
            vec![
                ("m_normalsFlag", FieldValue::I64(flag)),
                ("m_commonNormal", pt3([0.0, 0.0, 2.0])),
                ("m_pointsArr", FieldValue::Array(pts.into())),
                ("m_facetsArr", FieldValue::Array(facets.into())),
                ("m_normalsArr", FieldValue::Array(norms.into())),
            ],
        ));
        let pmp = b.fwd_ptr(root, pm);
        let ftp = b.fwd_ptr(pm, ft);
        b.set_field(root, "m_subNodes", FieldValue::Array(vec![pmp].into()));
        b.set_field(pm, "m_pFacetedTopology", ftp);
        let graph = b.build();

        let mut ir = CadIr::empty();
        let mut stats = GeometryStats::default();
        let mut losses = Vec::new();
        let elem_id = 2000 + flag.cast_unsigned();
        let owner_def = ids::inplace_definition_id(DocKey::Main, elem_id);
        let out = decode_element_geometry(
            &ElementGeomCtx {
                doc: DocKey::Main,
                elem_id,
                owner_class: "SiteSurface",
                owner_def: &owner_def,
                gstyle_categories: None,
            },
            &graph,
            &mut ir,
            &mut stats,
            &mut losses,
        );
        assert!(losses.is_empty());
        assert_eq!(out.tessellations.len(), 1);
        assert_eq!(out.mesh_materials[0].1.material, Some(500));
        assert_eq!(out.mesh_materials[0].1.interior_gstyle, Some(623));
        let mesh = ir.model.tessellations[0].mesh();
        if expect_corner {
            match mesh {
                TessellationMesh::CornerShadedList { triangles, .. } => {
                    assert_eq!(triangles.len(), 2);
                    assert!((triangles[0].normals[0].z - 1.0).abs() < 1.0e-12);
                    assert!((triangles[1].normals[2].z - 1.0).abs() < 1.0e-12);
                }
                other => panic!("expected CornerShadedList, got {other:?}"),
            }
        } else {
            match mesh {
                TessellationMesh::ShadedList { vertices, .. } => {
                    assert!((vertices[0].normal.z - 1.0).abs() < 1.0e-12);
                }
                other => panic!("expected ShadedList, got {other:?}"),
            }
        }
    }
}

#[test]
fn filters_wires_openings_and_sharing_rule() {
    let mut b = GraphBuilder::new();
    let root = b.push(node("GElement", 0, vec![]));
    let f_keep = b.push(node("GFilter", 1, vec![]));
    let c_dir_3d = b.push(node(
        "GConditionDir",
        2,
        vec![
            ("m_comp", FieldValue::I64(8)),
            ("m_negateDirCondition", FieldValue::Bool(true)),
        ],
    ));
    let c_cut_uncut = b.push(node(
        "GConditionCut",
        3,
        vec![
            ("m_comp", FieldValue::I64(6)),
            ("m_negateDirCondition", FieldValue::Bool(true)),
        ],
    ));
    let c_fine = b.push(node(
        "GConditionInt",
        4,
        vec![
            ("m_param", FieldValue::I64(3)),
            ("m_value", FieldValue::I64(3)),
            ("m_comp", FieldValue::I64(3)),
        ],
    ));
    let cp1 = b.fwd_ptr(f_keep, c_dir_3d);
    let cp2 = b.fwd_ptr(f_keep, c_cut_uncut);
    let cp3 = b.fwd_ptr(f_keep, c_fine);
    b.set_field(
        f_keep,
        "m_oConditions",
        FieldValue::Array(vec![cp1, cp2, cp3].into()),
    );

    let wire_line = b.push(node(
        "GLine",
        5,
        vec![
            ("m_origin", pt3([0.0, 0.0, 0.0])),
            ("m_dirVec", pt3([1.0, 0.0, 0.0])),
            ("m_endParams", f_arr(&[0.0, 2.0])),
        ],
    ));
    let wire_pt = b.push(node("GPoint", 6, vec![("m_coord", pt3([0.0, 1.0, 0.0]))]));
    let flip = b.push(node("GBiFlipControl", 7, vec![]));
    let kp1 = b.fwd_ptr(f_keep, wire_line);
    let kp2 = b.fwd_ptr(f_keep, wire_pt);
    let kp3 = b.fwd_ptr(f_keep, flip);
    b.set_field(
        f_keep,
        "m_subNodes",
        FieldValue::Array(vec![kp1, kp2, kp3].into()),
    );

    let f_cut = b.push(node("GFilter", 8, vec![]));
    let c_cut = b.push(node(
        "GConditionCut",
        9,
        vec![
            ("m_comp", FieldValue::I64(6)),
            ("m_negateDirCondition", FieldValue::Bool(false)),
        ],
    ));
    let ccp = b.fwd_ptr(f_cut, c_cut);
    let dup_line = b.push(node(
        "GLine",
        10,
        vec![
            ("m_origin", pt3([0.0, 0.0, 0.0])),
            ("m_dirVec", pt3([0.0, 1.0, 0.0])),
            ("m_endParams", f_arr(&[0.0, 1.0])),
        ],
    ));
    let dlp = b.fwd_ptr(f_cut, dup_line);
    b.set_field(f_cut, "m_oConditions", FieldValue::Array(vec![ccp].into()));
    b.set_field(f_cut, "m_subNodes", FieldValue::Array(vec![dlp].into()));

    let rp1 = b.fwd_ptr(root, f_keep);
    let rp2 = b.fwd_ptr(root, f_cut);
    b.set_field(root, "m_subNodes", FieldValue::Array(vec![rp1, rp2].into()));
    let graph = b.build();

    let collected = collect_model_items(&graph);
    assert_eq!(collected.curves.len(), 1);
    assert_eq!(collected.points.len(), 1);
    assert_eq!(collected.skipped_cut_branches, 1);
    assert_eq!(collected.skipped_helper_nodes, 1);
    assert!(!has_own_model_geometry(&graph));

    let mut ir = CadIr::empty();
    let mut stats = GeometryStats::default();
    let mut losses = Vec::new();
    let def_3001 = ids::inplace_definition_id(DocKey::Main, 3001);
    let out = decode_element_geometry(
        &ElementGeomCtx {
            doc: DocKey::Main,
            elem_id: 3001,
            owner_class: "CurveElem",
            owner_def: &def_3001,
            gstyle_categories: None,
        },
        &graph,
        &mut ir,
        &mut stats,
        &mut losses,
    );
    assert_eq!(out.bodies.len(), 1);
    assert_eq!(ir.geometry.bodies[0].kind, BodyKind::Wire);
    assert!(matches!(
        ir.geometry.curves[0].geometry,
        CurveGeometry::Solved(SolvedCurveGeometry::Line(_))
    ));

    // Opening elements skip their Geometry.
    let box_graph = build_box_graph(1.0, 1.0, 1.0);
    assert!(has_own_model_geometry(&box_graph));
    let mut ir2 = CadIr::empty();
    let mut stats2 = GeometryStats::default();
    let mut losses2 = Vec::new();
    let def_3002 = ids::inplace_definition_id(DocKey::Main, 3002);
    let out2 = decode_element_geometry(
        &ElementGeomCtx {
            doc: DocKey::Main,
            elem_id: 3002,
            owner_class: "SWallRectOpening",
            owner_def: &def_3002,
            gstyle_categories: None,
        },
        &box_graph,
        &mut ir2,
        &mut stats2,
        &mut losses2,
    );
    assert!(out2.bodies.is_empty());
    assert_eq!(stats2.openings_skipped, 1);

    // Physical element with empty GElement emits GeometryMissing.
    let mut b3 = GraphBuilder::new();
    let _ = b3.push(node("GElement", 0, vec![]));
    let empty = b3.build();
    let mut ir3 = CadIr::empty();
    let mut stats3 = GeometryStats::default();
    let mut losses3 = Vec::new();
    let def_3003 = ids::inplace_definition_id(DocKey::Main, 3003);
    let _ = decode_element_geometry(
        &ElementGeomCtx {
            doc: DocKey::Main,
            elem_id: 3003,
            owner_class: "SWall",
            owner_def: &def_3003,
            gstyle_categories: None,
        },
        &empty,
        &mut ir3,
        &mut stats3,
        &mut losses3,
    );
    assert!(losses3
        .iter()
        .any(|l| RvtLossCode::GeometryMissing.matches(l)));
}

#[test]
fn wall_ref_plane_ggroup_skipped_when_gstyle_resolves() {
    use crate::geometry::traversal::collect_model_items_with_categories;
    use std::collections::BTreeMap;

    let mut b = GraphBuilder::new();
    let root = b.push(node("GElement", 0, vec![]));
    let ref_group = b.push(node(
        "GGroup",
        1,
        vec![(
            "m_GInfo",
            FieldValue::Object(Box::new(obj_data(vec![("m_categoryId", elem_id_val(617))]))),
        )],
    ));
    let ref_geom = b.push(node(
        "Geometry",
        2,
        vec![(
            "m_pFaces",
            FieldValue::Array(vec![FieldValue::I64(0)].into()),
        )],
    ));
    let solid_geom = b.push(node(
        "Geometry",
        3,
        vec![(
            "m_pFaces",
            FieldValue::Array(vec![FieldValue::I64(0)].into()),
        )],
    ));
    let rgp = b.fwd_ptr(ref_group, ref_geom);
    b.set_field(ref_group, "m_subNodes", FieldValue::Array(vec![rgp].into()));
    let rp1 = b.fwd_ptr(root, ref_group);
    let rp2 = b.fwd_ptr(root, solid_geom);
    b.set_field(root, "m_subNodes", FieldValue::Array(vec![rp1, rp2].into()));
    let graph = b.build();

    let mut gstyle_categories = BTreeMap::new();
    gstyle_categories.insert(617_u64, -2_000_896_i64);

    let collected = collect_model_items_with_categories(&graph, Some(&gstyle_categories));
    assert_eq!(collected.solids, vec![solid_geom]);
    assert_eq!(collected.skipped_helper_nodes, 1);

    // Without the category mapping, both nodes are kept.
    let unmapped = collect_model_items(&graph);
    assert_eq!(unmapped.solids.len(), 2);
}

#[test]
fn helper_curve_elem_distinguished_by_record() {
    use crate::geometry::traversal::{is_excluded_helper_class, is_helper_curve_elem};

    assert!(is_excluded_helper_class("VarSketch"));
    assert!(is_excluded_helper_class("CurtainGridLine"));
    assert!(is_excluded_helper_class("BasePoint"));
    assert!(is_excluded_helper_class("AnalyticalModelWall"));
    assert!(is_excluded_helper_class("SegmentCenterLine"));
    assert!(is_excluded_helper_class("PipeFittingCenterLine"));
    assert!(!is_excluded_helper_class("CurveElem"));
    assert!(!is_excluded_helper_class("Rebar"));

    // Sketch curve (SketchMembership cell) -> helper.
    let mut b_sk = GraphBuilder::new();
    let _ = b_sk.push(node(
        "CurveElem",
        0,
        vec![
            ("m_detail", FieldValue::Bool(false)),
            ("m_ownerDBViewId", elem_id_val(-1)),
            ("m_famId", elem_id_val(-1)),
        ],
    ));
    let _ = b_sk.push(node("SketchMembership", 1, vec![]));
    assert!(is_helper_curve_elem(&b_sk.build()));

    // Area separation curve -> helper.
    let mut b_area = GraphBuilder::new();
    let _ = b_area.push(node(
        "CurveElem",
        0,
        vec![
            ("m_areaSeparation", FieldValue::Bool(true)),
            ("m_detail", FieldValue::Bool(false)),
            ("m_ownerDBViewId", elem_id_val(-1)),
            ("m_famId", elem_id_val(-1)),
        ],
    ));
    assert!(is_helper_curve_elem(&b_area.build()));

    // Project 2D view-specific detail line -> helper for 3D model bodies.
    let mut b_det = GraphBuilder::new();
    let _ = b_det.push(node(
        "CurveElem",
        0,
        vec![
            ("m_detail", FieldValue::Bool(true)),
            ("m_ownerDBViewId", elem_id_val(42)),
            ("m_famId", elem_id_val(-1)),
        ],
    ));
    assert!(is_helper_curve_elem(&b_det.build()));

    // Standalone user-drawn model line -> kept.
    let mut b_model = GraphBuilder::new();
    let _ = b_model.push(node(
        "CurveElem",
        0,
        vec![
            ("m_detail", FieldValue::Bool(false)),
            ("m_ownerDBViewId", elem_id_val(-1)),
            ("m_famId", elem_id_val(-1)),
        ],
    ));
    assert!(!is_helper_curve_elem(&b_model.build()));

    // Standalone family symbolic line (no SketchMembership) -> kept.
    let mut b_sym = GraphBuilder::new();
    let _ = b_sym.push(node(
        "CurveElem",
        0,
        vec![
            ("m_detail", FieldValue::Bool(true)),
            ("m_ownerDBViewId", elem_id_val(5710)),
            ("m_famId", elem_id_val(5701)),
        ],
    ));
    assert!(!is_helper_curve_elem(&b_sym.build()));
}

#[test]
fn ruled_surf_with_helix_rails_emits_exact_procedural_surface() {
    use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use cadmpeg_ir::geometry::SurfaceGeometry;

    let mut b = GraphBuilder::new();
    let root = b.push(node("GElement", 0, vec![]));
    let geom = b.push(node("Geometry", 1, vec![]));
    let face = b.push(node(
        "Face",
        2,
        vec![("m_faceFlags_v9", FieldValue::I64(4))],
    ));
    let surf = b.push(node(
        "RuledSurf",
        3,
        vec![("m_orientFlag", FieldValue::Bool(true))],
    ));
    let h1 = b.push(node(
        "GCylindricalHelix",
        4,
        vec![
            ("m_basePnt", pt3([0.0, 0.0, 0.0])),
            ("m_xVec", pt3([1.0, 0.0, 0.0])),
            ("m_yVec", pt3([0.0, 1.0, 0.0])),
            ("m_zVec", pt3([0.0, 0.0, 1.0])),
            ("m_radius", FieldValue::F64(1.0)),
            ("m_pitchOver2PI", FieldValue::F64(0.5)),
            ("m_endParams", f_arr(&[0.0, std::f64::consts::PI])),
        ],
    ));
    let h2 = b.push(node(
        "GCylindricalHelix",
        5,
        vec![
            ("m_basePnt", pt3([0.0, 0.0, 0.0])),
            ("m_xVec", pt3([1.0, 0.0, 0.0])),
            ("m_yVec", pt3([0.0, 1.0, 0.0])),
            ("m_zVec", pt3([0.0, 0.0, 1.0])),
            ("m_radius", FieldValue::F64(4.0)),
            ("m_pitchOver2PI", FieldValue::F64(0.5)),
            ("m_endParams", f_arr(&[0.0, std::f64::consts::PI])),
        ],
    ));
    let p_h1 = b.fwd_ptr(surf, h1);
    let p_h2 = b.fwd_ptr(surf, h2);
    b.set_field(surf, "m_pProfileCurve1", p_h1);
    b.set_field(surf, "m_pProfileCurve2", p_h2);
    let p_surf = b.fwd_ptr(face, surf);
    b.set_field(face, "m_pSurf", p_surf);

    let el = b.push(node("EdgeLoop", 6, vec![]));
    let e_indices = [7_u32, 8, 9, 10];
    let uv_quad: [([f64; 2], [f64; 2]); 4] = [
        ([0.0, 0.0], [1.0, 0.0]),
        ([1.0, 0.0], [1.0, 1.0]),
        ([1.0, 1.0], [0.0, 1.0]),
        ([0.0, 1.0], [0.0, 0.0]),
    ];
    let mut edges = Vec::new();
    for (k, (uv0, uv1)) in uv_quad.iter().enumerate() {
        let end_arr = FieldValue::Array(vec![uv_pair(*uv0, *uv0), uv_pair(*uv1, *uv1)].into());
        let f_back = b.backref_ptr(2);
        let f_null = b.null_ptr();
        edges.push(b.push(node(
            "Edge",
            e_indices[k],
            vec![
                ("m_firstAndLastEdgePnts", end_arr),
                ("m_pFace", FieldValue::Array(vec![f_back, f_null].into())),
            ],
        )));
    }
    let next0 = b.fwd_ptr(el, edges[0]);
    b.set_field(el, "m_next", next0);
    for k in 0..4 {
        let nxt = if k < 3 {
            b.fwd_ptr(edges[k], edges[k + 1])
        } else {
            b.backref_ptr(6)
        };
        let n_null = b.null_ptr();
        b.set_field(
            edges[k],
            "m_next",
            FieldValue::Array(vec![nxt, n_null].into()),
        );
    }
    let p_el = b.fwd_ptr(face, el);
    b.set_field(face, "m_pFirstLoop", p_el);
    let p_face = b.fwd_ptr(geom, face);
    b.set_field(geom, "m_pFaces", FieldValue::Array(vec![p_face].into()));
    let p_geom = b.fwd_ptr(root, geom);
    b.set_field(root, "m_subNodes", FieldValue::Array(vec![p_geom].into()));
    let graph = b.build();

    let mut ir = CadIr::empty();
    let mut stats = GeometryStats::default();
    let mut losses = Vec::new();
    let def_id = ids::inplace_definition_id(DocKey::Main, 9001);
    let out = decode_element_geometry(
        &ElementGeomCtx {
            doc: DocKey::Main,
            elem_id: 9001,
            owner_class: "StairsRun",
            owner_def: &def_id,
            gstyle_categories: None,
        },
        &graph,
        &mut ir,
        &mut stats,
        &mut losses,
    );
    assert!(losses.is_empty(), "unexpected losses: {losses:?}");
    assert_eq!(out.bodies.len(), 1);
    assert_eq!(ir.geometry.procedural_surfaces.len(), 1);
    assert_eq!(ir.geometry.procedural_curves.len(), 2);
    assert!(matches!(
        ir.geometry.surfaces[0].geometry,
        SurfaceGeometry::Procedural { cache: None, .. }
    ));
    assert!(matches!(
        ir.geometry.procedural_surfaces[0].definition(),
        ProceduralSurfaceDefinition::Ruled { cache: None, .. }
    ));
    assert!(ir
        .geometry
        .procedural_curves
        .iter()
        .all(|pc| matches!(pc.definition(), ProceduralCurveDefinition::Helix(_))));

    // Attach to root assembly and validate neutral IR.
    let root_id = ids::root_definition_id();
    let mut root_def = ProductDefinition::root(root_id.clone(), ExternalDocument::default());
    root_def.kind = Some(ProductDefinitionKind::Assembly);
    let occ_id = ids::occurrence_id(DocKey::Main, 9001, 0);
    root_def.occurrences.push(occ_id.clone());
    let mut pd = ProductDefinition::new(def_id.clone(), Storage::Embedded);
    pd.kind = Some(ProductDefinitionKind::Part);
    pd.bodies.push(out.bodies[0].clone());
    ir.model.product_definitions.push(root_def);
    ir.model.product_definitions.push(pd);
    ir.model
        .occurrences
        .push(Occurrence::new(occ_id, def_id, None));
    crate::decode::sort_and_dedup_ir(&mut ir);
    let report = cadmpeg_check::validate::validate_neutral(&ir).expect("validate");
    assert!(
        report.findings.is_empty(),
        "unexpected findings: {:?}",
        report.findings
    );
}

#[test]
fn surfrev_pole_large_uv_terminates_without_looping() {
    let sphere_rev = RevitSurface::SurfRev {
        center_ft: [0.0, 0.0, 0.0],
        x_vec: [1.0, 0.0, 0.0],
        y_vec: [0.0, 1.0, 0.0],
        z_vec: [0.0, 0.0, 1.0],
        profile: RevitCurve::Arc {
            center_ft: [0.0, 0.0, 0.0],
            x_vec: [1.0, 0.0, 0.0],
            y_vec: [0.0, 0.0, 1.0],
            radius_ft: 2.0,
            end_params: [-std::f64::consts::FRAC_PI_2, std::f64::consts::FRAC_PI_2],
        },
        orient_flag: true,
        envelope: None,
    };
    let converted = sphere_rev.to_cadir().expect("sphere");
    // At the north pole (`v = pi/2`), `cos(v) == 0`, so `map_uv_polyline` uses
    // raw `uv[0]` from the file. A huge `uv[0]` must shift in O(1) without hanging.
    let out = converted.param_map.map_uv_polyline(
        &sphere_rev,
        &converted.geometry,
        &[[0.0, 0.0], [1.0e20, std::f64::consts::FRAC_PI_2]],
    );
    assert_eq!(out.len(), 2);
    assert!(out[0][0].is_finite() && out[1][0].is_finite());
}
