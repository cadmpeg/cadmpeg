// SPDX-License-Identifier: Apache-2.0
//! Unit tests for `SketchUp` geometry conversion.

use std::f64::consts::TAU;

use cadmpeg_check::validate::validate_neutral;
use cadmpeg_core::decode::test_support::service_decode_context;
use cadmpeg_core::decode::{
    u64_from_index, DecodeArena, DecodeContext, DecodePolicy, ResourceDimension,
};
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::products::{ProductDefinition, Storage};
use cadmpeg_ir::topology::BodyKind;
use cadmpeg_ir::ExternalDocument;

use super::curves::order_curve_edges;
use super::emit;
use super::face::PreparedEdge;
use crate::ids;
use crate::loss::SkpLossCode;
use crate::model::builder::ModelBuilder;
use crate::model::{
    ArcParams, CurveKind, DefIdx, DefinitionKind, DrawFlags, EdgeIdx, SkpFamily, VertexIdx,
};

/// The bodies of each kind, the faces and the edges that `ir` holds.
struct Emitted {
    solids: usize,
    sheets: usize,
    wires: usize,
    faces: usize,
    edges: usize,
}

fn emitted(ir: &CadIr) -> Emitted {
    let bodies = |kind: BodyKind| {
        ir.geometry
            .bodies
            .iter()
            .filter(|body| body.kind == kind)
            .count()
    };
    Emitted {
        solids: bodies(BodyKind::Solid),
        sheets: bodies(BodyKind::Sheet),
        wires: bodies(BodyKind::Wire),
        faces: ir.geometry.faces.len(),
        edges: ir.geometry.edges.len(),
    }
}

fn attach_bodies(ir: &mut CadIr) {
    let body_ids: Vec<_> = ir.geometry.bodies.iter().map(|b| b.id.clone()).collect();
    for bid in body_ids {
        let def_key = ids::parse_body_def_key(&bid).unwrap_or(0);
        let def_id = ids::definition_id(def_key);
        let pos = if let Some(p) = ir
            .model
            .product_definitions
            .iter()
            .position(|d| d.id == def_id)
        {
            p
        } else {
            let def = if def_key == 0 {
                ProductDefinition::root(def_id, ExternalDocument::default())
            } else {
                ProductDefinition::new(def_id, Storage::Embedded)
            };
            ir.model.product_definitions.push(def);
            ir.model.product_definitions.len() - 1
        };
        ir.model.product_definitions[pos].bodies.push(bid);
    }
    if !ir
        .model
        .product_definitions
        .iter()
        .any(ProductDefinition::is_root)
    {
        ir.model.product_definitions.push(ProductDefinition::root(
            ids::root_definition_id(),
            ExternalDocument::default(),
        ));
    }
    crate::decode::sort_ir_arenas(ir);
}

type BoxFaceSpec = ([f64; 4], [(usize, bool); 4]);

fn add_box(b: &mut ModelBuilder, def: DefIdx, base_id: u64, size_in: f64, invert: bool) {
    let coords = [
        [0.0, 0.0, 0.0],
        [size_in, 0.0, 0.0],
        [size_in, size_in, 0.0],
        [0.0, size_in, 0.0],
        [0.0, 0.0, size_in],
        [size_in, 0.0, size_in],
        [size_in, size_in, size_in],
        [0.0, size_in, size_in],
    ];
    let v: Vec<VertexIdx> = coords
        .iter()
        .enumerate()
        .map(|(i, &p)| b.add_vertex(def, base_id + u64_from_index(i), p))
        .collect();
    let edge_pairs = [
        (0, 1),
        (1, 2),
        (2, 3),
        (3, 0),
        (4, 5),
        (5, 6),
        (6, 7),
        (7, 4),
        (0, 4),
        (1, 5),
        (2, 6),
        (3, 7),
    ];
    let e: Vec<EdgeIdx> = edge_pairs
        .iter()
        .enumerate()
        .map(|(i, &(a, c))| {
            b.add_edge(
                def,
                base_id + 100 + u64_from_index(i),
                v[a],
                v[c],
                DrawFlags::default(),
                None,
            )
        })
        .collect();
    let faces: [BoxFaceSpec; 6] = [
        (
            [0.0, 0.0, -1.0, 0.0],
            [(3, true), (2, true), (1, true), (0, true)],
        ),
        (
            [0.0, 0.0, 1.0, -size_in],
            [(4, false), (5, false), (6, false), (7, false)],
        ),
        (
            [0.0, -1.0, 0.0, 0.0],
            [(0, false), (9, false), (4, true), (8, true)],
        ),
        (
            [1.0, 0.0, 0.0, -size_in],
            [(1, false), (10, false), (5, true), (9, true)],
        ),
        (
            [0.0, 1.0, 0.0, -size_in],
            [(2, false), (11, false), (6, true), (10, true)],
        ),
        (
            [-1.0, 0.0, 0.0, 0.0],
            [(3, false), (8, false), (7, true), (11, true)],
        ),
    ];
    for (i, (plane, raw_loop)) in faces.iter().enumerate() {
        let mut loop_vec: Vec<(EdgeIdx, bool)> =
            raw_loop.iter().map(|&(ei, rev)| (e[ei], rev)).collect();
        let mut plane = *plane;
        if invert {
            loop_vec.reverse();
            for item in &mut loop_vec {
                item.1 = !item.1;
            }
            plane = plane.map(|c| -c);
        }
        b.add_face(
            def,
            base_id + 200 + u64_from_index(i),
            plane,
            &[&loop_vec],
            [None, None],
            None,
        );
    }
}

#[test]
fn box_decodes_as_exact_positive_solid_and_inverted_box_flips_outward() {
    let ctx = service_decode_context();
    let mut b = ModelBuilder::new(SkpFamily::Vff, "25.0.0");
    add_box(&mut b, DefIdx::ROOT, 1, 2.0, false);
    let model = b.build();
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    emit(&ctx, &model, &mut ir, &mut losses).expect("emit succeeds");
    attach_bodies(&mut ir);
    let out = emitted(&ir);
    assert_eq!(out.solids, 1);
    assert_eq!(out.faces, 6);
    assert_eq!(out.edges, 12);
    let report = validate_neutral(&ir).expect("validate runs");
    assert!(report.is_ok(), "{:?}", report.findings);

    let mut b2 = ModelBuilder::new(SkpFamily::Vff, "25.0.0");
    add_box(&mut b2, DefIdx::ROOT, 1, 2.0, true);
    let model2 = b2.build();
    let mut ir2 = CadIr::empty();
    let mut losses2 = Vec::new();
    emit(&ctx, &model2, &mut ir2, &mut losses2).expect("emit succeeds");
    attach_bodies(&mut ir2);
    let out2 = emitted(&ir2);
    assert_eq!(out2.solids, 1);
    assert!(losses2
        .iter()
        .any(|n| SkpLossCode::GeometrySolidInverted.matches(n)));
    let report2 = validate_neutral(&ir2).expect("validate runs");
    assert!(report2.is_ok(), "{:?}", report2.findings);
}

#[test]
fn hole_face_pinched_loop_nonmanifold_and_support_curves_validate() {
    let ctx = service_decode_context();
    let mut b = ModelBuilder::new(SkpFamily::Classic, "20.0.0");
    let outer = [
        b.add_vertex(DefIdx::ROOT, 1, [0.0, 0.0, 0.0]),
        b.add_vertex(DefIdx::ROOT, 2, [10.0, 0.0, 0.0]),
        b.add_vertex(DefIdx::ROOT, 3, [10.0, 10.0, 0.0]),
        b.add_vertex(DefIdx::ROOT, 4, [0.0, 10.0, 0.0]),
    ];
    let hole = [
        b.add_vertex(DefIdx::ROOT, 5, [3.0, 3.0, 0.0]),
        b.add_vertex(DefIdx::ROOT, 6, [3.0, 7.0, 0.0]),
        b.add_vertex(DefIdx::ROOT, 7, [7.0, 7.0, 0.0]),
        b.add_vertex(DefIdx::ROOT, 8, [7.0, 3.0, 0.0]),
    ];
    let eo: Vec<EdgeIdx> = (0..4)
        .map(|i| {
            b.add_edge(
                DefIdx::ROOT,
                10 + u64_from_index(i),
                outer[i],
                outer[(i + 1) % 4],
                DrawFlags::default(),
                None,
            )
        })
        .collect();
    let eh: Vec<EdgeIdx> = (0..4)
        .map(|i| {
            b.add_edge(
                DefIdx::ROOT,
                20 + u64_from_index(i),
                hole[i],
                hole[(i + 1) % 4],
                DrawFlags::default(),
                None,
            )
        })
        .collect();
    b.add_face(
        DefIdx::ROOT,
        30,
        [0.0, 0.0, 1.0, 0.0],
        &[
            &[
                (eo[0], false),
                (eo[1], false),
                (eo[2], false),
                (eo[3], false),
            ],
            &[
                (eh[0], false),
                (eh[1], false),
                (eh[2], false),
                (eh[3], false),
            ],
        ],
        [None, None],
        None,
    );
    let n = 8usize;
    let cv: Vec<VertexIdx> = (0..n)
        .map(|i| {
            let a = TAU * cadmpeg_core::convert::f64_from_index(i).expect("index fits f64")
                / cadmpeg_core::convert::f64_from_index(n).expect("len fits f64");
            b.add_vertex(
                DefIdx::ROOT,
                100 + u64_from_index(i),
                [20.0 + 2.0 * a.cos(), 2.0 * a.sin(), 0.0],
            )
        })
        .collect();
    let ce: Vec<EdgeIdx> = (0..n)
        .map(|i| {
            b.add_edge(
                DefIdx::ROOT,
                200 + u64_from_index(i),
                cv[i],
                cv[(i + 1) % n],
                DrawFlags::from_bits(DrawFlags::HIDDEN),
                None,
            )
        })
        .collect();
    b.add_curve(
        DefIdx::ROOT,
        300,
        CurveKind::Arc,
        &ce,
        true,
        Some(ArcParams {
            center: [20.0, 0.0, 0.0],
            normal: [0.0, 0.0, 1.0],
            x_axis: [2.0, 0.0, 0.0],
            y_axis: [0.0, 2.0, 0.0],
            radius: 2.0,
            minor_radius: None,
            start_angle: 0.0,
            end_angle: 0.0,
        }),
    );
    let def2 = b.add_definition(500, DefinitionKind::Component, "Tri");
    let tv0 = b.add_vertex(def2, 501, [0.0, 0.0, 0.0]);
    let tv1 = b.add_vertex(def2, 502, [1.0, 0.0, 0.0]);
    let tv2 = b.add_vertex(def2, 503, [0.0, 1.0, 0.0]);
    let te0 = b.add_edge(
        def2,
        510,
        tv0,
        tv1,
        DrawFlags::from_bits(DrawFlags::SOFT | DrawFlags::SMOOTH),
        None,
    );
    let te1 = b.add_edge(def2, 511, tv1, tv2, DrawFlags::default(), None);
    let te2 = b.add_edge(def2, 512, tv2, tv0, DrawFlags::default(), None);
    b.add_face(
        def2,
        520,
        [0.0, 0.0, 1.0, 0.0],
        &[&[(te0, false), (te1, false), (te2, false)]],
        [None, None],
        None,
    );

    let model = b.build();
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    emit(&ctx, &model, &mut ir, &mut losses).expect("emit succeeds");
    attach_bodies(&mut ir);
    let out = emitted(&ir);
    assert_eq!(out.sheets, 2);
    assert_eq!(out.wires, 1);
    let report = validate_neutral(&ir).expect("validate runs");
    assert!(report.is_ok(), "{:?}", report.findings);
    assert!(ir.geometry.curves.iter().any(|c| matches!(
        (&c.geometry, &c.source_object),
        (
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(_)),
            Some(_)
        )
    )));
}

#[test]
fn nonmanifold_same_sense_pinched_loop_and_fallbacks_validate() {
    let ctx = service_decode_context();
    let mut b = ModelBuilder::new(SkpFamily::Vff, "25.0.0");

    let v0 = b.add_vertex(DefIdx::ROOT, 1, [0.0, 0.0, 0.0]);
    let v1 = b.add_vertex(DefIdx::ROOT, 2, [4.0, 0.0, 0.0]);
    let v2 = b.add_vertex(DefIdx::ROOT, 3, [2.0, 4.0, 0.0]);
    let v3 = b.add_vertex(DefIdx::ROOT, 4, [2.0, -4.0, 0.0]);
    let v4 = b.add_vertex(DefIdx::ROOT, 5, [2.0, 0.0, 4.0]);
    let shared = b.add_edge(DefIdx::ROOT, 10, v0, v1, DrawFlags::default(), None);
    let e12 = b.add_edge(DefIdx::ROOT, 11, v1, v2, DrawFlags::default(), None);
    let e20 = b.add_edge(DefIdx::ROOT, 12, v2, v0, DrawFlags::default(), None);
    let e13 = b.add_edge(DefIdx::ROOT, 13, v1, v3, DrawFlags::default(), None);
    let e30 = b.add_edge(DefIdx::ROOT, 14, v3, v0, DrawFlags::default(), None);
    let e14 = b.add_edge(DefIdx::ROOT, 15, v1, v4, DrawFlags::default(), None);
    let e40 = b.add_edge(DefIdx::ROOT, 16, v4, v0, DrawFlags::default(), None);
    b.add_face(
        DefIdx::ROOT,
        20,
        [0.0, 0.0, 1.0, 0.0],
        &[&[(shared, false), (e12, false), (e20, false)]],
        [None, None],
        None,
    );
    b.add_face(
        DefIdx::ROOT,
        21,
        [0.0, 0.0, -1.0, 0.0],
        &[&[(shared, false), (e13, false), (e30, false)]],
        [None, None],
        None,
    );
    b.add_face(
        DefIdx::ROOT,
        22,
        [0.0, -1.0, 0.0, 0.0],
        &[&[(shared, false), (e14, false), (e40, false)]],
        [None, None],
        None,
    );

    let p0 = b.add_vertex(DefIdx::ROOT, 30, [10.0, 0.0, 0.0]);
    let p1 = b.add_vertex(DefIdx::ROOT, 31, [12.0, 0.0, 0.0]);
    let p2 = b.add_vertex(DefIdx::ROOT, 32, [12.0, 2.0, 0.0]);
    let p3 = b.add_vertex(DefIdx::ROOT, 33, [14.0, 2.0, 0.0]);
    let p4 = b.add_vertex(DefIdx::ROOT, 34, [14.0, 4.0, 0.0]);
    let p5 = b.add_vertex(DefIdx::ROOT, 35, [12.0, 4.0, 0.0]);
    let pe = [
        b.add_edge(DefIdx::ROOT, 40, p0, p1, DrawFlags::default(), None),
        b.add_edge(DefIdx::ROOT, 41, p1, p2, DrawFlags::default(), None),
        b.add_edge(DefIdx::ROOT, 42, p2, p3, DrawFlags::default(), None),
        b.add_edge(DefIdx::ROOT, 43, p3, p4, DrawFlags::default(), None),
        b.add_edge(DefIdx::ROOT, 44, p4, p5, DrawFlags::default(), None),
        b.add_edge(DefIdx::ROOT, 45, p5, p2, DrawFlags::default(), None),
        b.add_edge(DefIdx::ROOT, 46, p2, p0, DrawFlags::default(), None),
    ];
    b.add_face(
        DefIdx::ROOT,
        50,
        [0.0, 0.0, 1.0, 0.0],
        &[&pe.map(|e| (e, false))],
        [None, None],
        None,
    );

    let ev0 = b.add_vertex(DefIdx::ROOT, 60, [23.0, 0.0, 0.0]);
    let ev1 = b.add_vertex(DefIdx::ROOT, 61, [20.0, 1.5, 0.0]);
    let ev2 = b.add_vertex(DefIdx::ROOT, 62, [17.0, 0.0, 0.0]);
    let ee0 = b.add_edge(DefIdx::ROOT, 70, ev0, ev1, DrawFlags::default(), None);
    let ee1 = b.add_edge(DefIdx::ROOT, 71, ev1, ev2, DrawFlags::default(), None);
    b.add_curve(
        DefIdx::ROOT,
        80,
        CurveKind::Arc,
        &[ee0, ee1],
        false,
        Some(ArcParams {
            center: [20.0, 0.0, 0.0],
            normal: [0.0, 0.0, 1.0],
            x_axis: [3.0, 0.0, 0.0],
            y_axis: [0.0, 1.5, 0.0],
            radius: 3.0,
            minor_radius: Some(1.5),
            start_angle: 0.0,
            end_angle: std::f64::consts::PI,
        }),
    );
    let ov0 = b.add_vertex(DefIdx::ROOT, 90, [30.0, 0.0, 0.0]);
    let ov1 = b.add_vertex(DefIdx::ROOT, 91, [30.0, 5.0, 0.0]);
    let oe0 = b.add_edge(DefIdx::ROOT, 92, ov0, ov1, DrawFlags::default(), None);
    b.add_curve(
        DefIdx::ROOT,
        93,
        CurveKind::Arc,
        &[oe0],
        false,
        Some(ArcParams {
            center: [28.0, 0.0, 0.0],
            normal: [0.0, 0.0, 1.0],
            x_axis: [2.0, 0.0, 0.0],
            y_axis: [0.0, 2.0, 0.0],
            radius: 2.0,
            minor_radius: None,
            start_angle: 0.0,
            end_angle: std::f64::consts::FRAC_PI_2,
        }),
    );
    let lv0 = b.add_vertex(DefIdx::ROOT, 94, [60.0, 0.0, 0.0]);
    let lv1 = b.add_vertex(DefIdx::ROOT, 95, [62.0, 0.0, 0.0]);
    let lv2 = b.add_vertex(DefIdx::ROOT, 96, [62.0, 2.0, 0.0]);
    let le0 = b.add_edge(DefIdx::ROOT, 97, lv0, lv1, DrawFlags::default(), None);
    let le1 = b.add_edge(DefIdx::ROOT, 98, lv1, lv2, DrawFlags::default(), None);
    b.add_curve(DefIdx::ROOT, 99, CurveKind::Plain, &[le1, le0], false, None);

    let xv0 = b.add_vertex(DefIdx::ROOT, 100, [40.0, 0.0, 0.0]);
    let xv1 = b.add_vertex(DefIdx::ROOT, 101, [42.0, 0.0, 0.0]);
    let xv2 = b.add_vertex(DefIdx::ROOT, 102, [40.0, 2.0, 0.0]);
    let xe0 = b.add_edge(DefIdx::ROOT, 110, xv0, xv1, DrawFlags::default(), None);
    let xe1 = b.add_edge(DefIdx::ROOT, 111, xv1, xv2, DrawFlags::default(), None);
    let xe2 = b.add_edge(DefIdx::ROOT, 112, xv2, xv0, DrawFlags::default(), None);
    let xe_self = b.add_edge(DefIdx::ROOT, 113, xv0, xv0, DrawFlags::default(), None);
    b.add_face(
        DefIdx::ROOT,
        120,
        [0.0, 0.0, 1.0, 5.0],
        &[&[(xe0, false), (xe1, false), (xe2, false), (xe_self, false)]],
        [None, None],
        None,
    );
    b.add_face(
        DefIdx::ROOT,
        121,
        [0.0, 0.0, 0.0, 0.0],
        &[&[(xe0, false), (xe1, false)]],
        [None, None],
        None,
    );
    let dv0 = b.add_vertex(DefIdx::ROOT, 130, [50.0, 0.0, 0.0]);
    let dv1 = b.add_vertex(DefIdx::ROOT, 131, [52.0, 0.0, 0.0]);
    let dv2 = b.add_vertex(DefIdx::ROOT, 132, [50.0, 2.0, 0.0]);
    let de0 = b.add_edge(DefIdx::ROOT, 133, dv0, dv1, DrawFlags::default(), None);
    let de1 = b.add_edge(DefIdx::ROOT, 134, dv1, dv2, DrawFlags::default(), None);
    let de2 = b.add_edge(DefIdx::ROOT, 135, dv2, dv0, DrawFlags::default(), None);
    b.add_face(
        DefIdx::ROOT,
        136,
        [0.0, 0.0, 0.0, 0.0],
        &[&[(de0, false), (de1, false), (de2, false)]],
        [None, None],
        None,
    );

    let uv0 = b.add_vertex(DefIdx::ROOT, 140, [74.0, 0.0, 0.0]);
    let uv1 = b.add_vertex(DefIdx::ROOT, 141, [70.0, 2.0, 0.0]);
    let uv2 = b.add_vertex(DefIdx::ROOT, 142, [66.0, 0.0, 0.0]);
    let ue0 = b.add_edge(DefIdx::ROOT, 143, uv0, uv1, DrawFlags::default(), None);
    let ue1 = b.add_edge(DefIdx::ROOT, 144, uv1, uv2, DrawFlags::default(), None);
    b.add_curve(
        DefIdx::ROOT,
        145,
        CurveKind::Arc,
        &[ue0, ue1],
        false,
        Some(ArcParams {
            center: [70.0, 0.0, 0.0],
            normal: [0.0, 0.0, 1.0],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
            radius: 4.0,
            minor_radius: Some(2.0),
            start_angle: 0.0,
            end_angle: std::f64::consts::PI,
        }),
    );

    let model = b.build();
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    emit(&ctx, &model, &mut ir, &mut losses).expect("emit succeeds");
    attach_bodies(&mut ir);
    let report = validate_neutral(&ir).expect("validate runs");
    assert!(report.is_ok(), "{:?}", report.findings);
    assert_eq!(
        ir.geometry
            .curves
            .iter()
            .filter(|c| matches!(
                c.geometry,
                CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(_))
            ))
            .count(),
        2
    );
    assert!(losses
        .iter()
        .any(|n| SkpLossCode::GeometryArcFrameMismatch.matches(n)));
    assert!(losses
        .iter()
        .any(|n| SkpLossCode::GeometryFaceOffPlane.matches(n)));
    assert!(losses
        .iter()
        .any(|n| SkpLossCode::GeometryZeroLengthEdge.matches(n)));
    assert!(losses
        .iter()
        .any(|n| SkpLossCode::GeometryFaceDropped.matches(n)));
    assert!(losses
        .iter()
        .any(|n| SkpLossCode::GeometryPlaneDerived.matches(n)));
    assert!(ir.geometry.curves.iter().any(|c| matches!(
        c.geometry,
        CurveGeometry::Solved(SolvedCurveGeometry::Composite { .. })
    )));
}

#[test]
fn hidden_and_edge_display_attributes_follow_cadir_contract() {
    let ctx = service_decode_context();
    let mut b = ModelBuilder::new(SkpFamily::Vff, "25.0.0");
    let v0 = b.add_vertex(DefIdx::ROOT, 1, [0.0, 0.0, 0.0]);
    let v1 = b.add_vertex(DefIdx::ROOT, 2, [5.0, 0.0, 0.0]);
    let v2 = b.add_vertex(DefIdx::ROOT, 3, [0.0, 5.0, 0.0]);
    let v3 = b.add_vertex(DefIdx::ROOT, 4, [5.0, 5.0, 0.0]);
    let e0 = b.add_edge(
        DefIdx::ROOT,
        10,
        v0,
        v1,
        DrawFlags::from_bits(DrawFlags::SOFT | DrawFlags::SMOOTH | DrawFlags::CASTS_SHADOWS),
        None,
    );
    let e1 = b.add_edge(
        DefIdx::ROOT,
        11,
        v1,
        v2,
        DrawFlags::from_bits(DrawFlags::HIDDEN | DrawFlags::CASTS_SHADOWS),
        None,
    );
    let e2 = b.add_edge(
        DefIdx::ROOT,
        12,
        v2,
        v0,
        DrawFlags::from_bits(DrawFlags::CASTS_SHADOWS),
        None,
    );
    let e3 = b.add_edge(
        DefIdx::ROOT,
        13,
        v1,
        v3,
        DrawFlags::from_bits(DrawFlags::RECEIVES_SHADOWS),
        None,
    );
    let e4 = b.add_edge(
        DefIdx::ROOT,
        14,
        v3,
        v2,
        DrawFlags::from_bits(DrawFlags::CASTS_SHADOWS),
        None,
    );
    b.add_face(
        DefIdx::ROOT,
        20,
        [0.0, 0.0, 1.0, 0.0],
        &[&[(e0, false), (e1, false), (e2, false)]],
        [None, None],
        None,
    );
    let f_hidden = b.add_face(
        DefIdx::ROOT,
        21,
        [0.0, 0.0, 1.0, 0.0],
        &[&[(e1, true), (e3, false), (e4, false)]],
        [None, None],
        None,
    );
    let mut model = b.build();
    model.definitions[0].faces[f_hidden.index()].flags =
        DrawFlags::from_bits(DrawFlags::HIDDEN | DrawFlags::CASTS_SHADOWS);

    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    emit(&ctx, &model, &mut ir, &mut losses).expect("emit succeeds");
    attach_bodies(&mut ir);
    let report = validate_neutral(&ir).expect("validate runs");
    assert!(report.is_ok(), "{:?}", report.findings);

    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.geometry.bodies[0].visible, None);
    assert_eq!(ir.model.presentation_layers.len(), 1);
    let layer = &ir.model.presentation_layers[0];
    assert_eq!(layer.visible, Some(false));
    assert_eq!(layer.items.len(), 2);

    assert_eq!(ir.model.attributes.len(), 2);
    let display = cadmpeg_ir::display::DisplayIndex::of(&ir);
    assert!(!display.is_shown(&ids::face_id(0, 21)));
    assert!(!display.is_shown(&ids::edge_id(0, 11)));
    assert!(display.is_shown(&ids::face_id(0, 20)));
}

#[test]
fn many_disjoint_solids_partition_deterministically_within_budget() {
    let ctx = service_decode_context();
    let mut b = ModelBuilder::new(SkpFamily::Vff, "25.0.0");
    let box_count = 200usize;
    for i in 0..box_count {
        let def = b.add_definition(1000 + u64_from_index(i), DefinitionKind::Component, "B");
        add_box(&mut b, def, u64_from_index(i) * 1000 + 10_000, 1.0, false);
    }
    let model = b.build();
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    emit(&ctx, &model, &mut ir, &mut losses).expect("emit succeeds");
    attach_bodies(&mut ir);
    let out = emitted(&ir);
    assert_eq!(out.solids, box_count);
    assert_eq!(out.faces, box_count * 6);
    assert_eq!(out.edges, box_count * 12);
    let report = validate_neutral(&ir).expect("validate runs");
    assert!(report.is_ok(), "{:?}", report.findings);
}

#[test]
fn dropped_inner_loop_isolated_vertex_and_hidden_wire_validate() {
    let ctx = service_decode_context();
    let mut b = ModelBuilder::new(SkpFamily::Vff, "25.0.0");
    let v0 = b.add_vertex(DefIdx::ROOT, 1, [0.0, 0.0, 0.0]);
    let v1 = b.add_vertex(DefIdx::ROOT, 2, [4.0, 0.0, 0.0]);
    let v2 = b.add_vertex(DefIdx::ROOT, 3, [0.0, 4.0, 0.0]);
    let e0 = b.add_edge(DefIdx::ROOT, 10, v0, v1, DrawFlags::default(), None);
    let e1 = b.add_edge(DefIdx::ROOT, 11, v1, v2, DrawFlags::default(), None);
    let e2 = b.add_edge(DefIdx::ROOT, 12, v2, v0, DrawFlags::default(), None);
    b.add_face(
        DefIdx::ROOT,
        20,
        [0.0, 0.0, 1.0, 0.0],
        &[
            &[(e0, true), (e2, true), (e1, true)],
            &[(e0, false), (e1, false)],
        ],
        [None, None],
        None,
    );
    let _iso = b.add_vertex(DefIdx::ROOT, 30, [9.0, 9.0, 9.0]);
    let hv0 = b.add_vertex(DefIdx::ROOT, 40, [1.0, 1.0, 1.0]);
    let hv1 = b.add_vertex(DefIdx::ROOT, 41, [2.0, 1.0, 1.0]);
    let _he = b.add_edge(
        DefIdx::ROOT,
        42,
        hv0,
        hv1,
        DrawFlags::from_bits(DrawFlags::HIDDEN),
        None,
    );

    let model = b.build();
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    emit(&ctx, &model, &mut ir, &mut losses).expect("emit succeeds");
    attach_bodies(&mut ir);
    let out = emitted(&ir);
    let report = validate_neutral(&ir).expect("validate runs");
    assert!(report.is_ok(), "{:?}", report.findings);
    assert_eq!(out.sheets, 1);
    assert_eq!(out.wires, 2);
    assert!(losses
        .iter()
        .any(|n| SkpLossCode::GeometryLoopDropped.matches(n)));
    assert!(losses
        .iter()
        .any(|n| SkpLossCode::GeometryLoopUnclassified.matches(n)));
    assert!(ir
        .geometry
        .bodies
        .iter()
        .any(|bd| bd.id == ids::body_id(0, 42) && bd.visible == Some(false)));
    assert!(ir.model.presentation_layers.is_empty());
}

#[test]
fn tied_part_keys_emit_deterministic_body_order_across_runs() {
    let ctx = service_decode_context();
    let build_model = || {
        let mut b = ModelBuilder::new(SkpFamily::Vff, "25.0.0");
        // Two disjoint sheets whose faces both carry entity_id 0 (tied part_key before normalise).
        for offset in [0.0, 10.0] {
            let v0 = b.add_vertex(DefIdx::ROOT, 0, [offset, 0.0, 0.0]);
            let v1 = b.add_vertex(DefIdx::ROOT, 0, [offset + 2.0, 0.0, 0.0]);
            let v2 = b.add_vertex(DefIdx::ROOT, 0, [offset, 2.0, 0.0]);
            let e0 = b.add_edge(DefIdx::ROOT, 0, v0, v1, DrawFlags::default(), None);
            let e1 = b.add_edge(DefIdx::ROOT, 0, v1, v2, DrawFlags::default(), None);
            let e2 = b.add_edge(DefIdx::ROOT, 0, v2, v0, DrawFlags::default(), None);
            b.add_face(
                DefIdx::ROOT,
                0,
                [0.0, 0.0, 1.0, 0.0],
                &[&[(e0, false), (e1, false), (e2, false)]],
                [None, None],
                None,
            );
        }
        let mut model = b.build();
        let mut losses = Vec::new();
        crate::model::normalise::normalise_entity_ids(&ctx, &mut model, &mut losses)
            .expect("normalise succeeds");
        model
    };
    let mut ids_runs = Vec::new();
    for _ in 0..5 {
        let model = build_model();
        let mut ir = CadIr::empty();
        let mut losses = Vec::new();
        emit(&ctx, &model, &mut ir, &mut losses).expect("emit succeeds");
        ids_runs.push(
            ir.geometry
                .bodies
                .iter()
                .map(|b| b.id.as_str().to_owned())
                .collect::<Vec<_>>(),
        );
    }
    for run in &ids_runs[1..] {
        assert_eq!(run, &ids_runs[0]);
    }
    assert_eq!(ids_runs[0].len(), 2);
    assert_ne!(ids_runs[0][0], ids_runs[0][1]);
}

#[test]
fn order_curve_edges_handles_many_cycles_and_star_graph_linearly() {
    let dir = cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0);
    let mut prepared = Vec::new();
    let mut edge_ids = Vec::new();
    let mut next_v = 0u32;
    let mut push_edge = |a: u32, b: u32| {
        let idx = prepared.len();
        prepared.push(Some(PreparedEdge {
            start_v: VertexIdx(a),
            end_v: VertexIdx(b),
            len_mm: 1.0,
            dir,
        }));
        edge_ids.push(EdgeIdx::from_usize(idx).expect("edge idx fits"));
    };
    // 500 disjoint 2-edge closed loops, one self-loop, and one 2-edge open chain.
    for _ in 0..500 {
        let a = next_v;
        let b = next_v + 1;
        next_v += 2;
        push_edge(a, b);
        push_edge(b, a);
    }
    let self_v = next_v;
    next_v += 1;
    push_edge(self_v, self_v);
    let chain_start = next_v;
    push_edge(chain_start + 1, chain_start + 2);
    push_edge(chain_start, chain_start + 1);
    let ctx = service_decode_context();
    let ordered = order_curve_edges(&ctx, &edge_ids, &prepared).expect("order edges");
    assert_eq!(ordered.len(), edge_ids.len());
    // Open chain is walked first from one of its degree-1 endpoints; self-loop and cycles follow.
    let chain_head = &ordered[..2];
    assert!(chain_head[0].2);
    assert!(!chain_head[1].2);
    assert!(ordered.iter().any(|(e, _, _)| e.index() == 1000));

    // Star graph with 200 spokes at vertex 0 visits every edge once.
    let mut star_prepared = Vec::new();
    let mut star_edges = Vec::new();
    for i in 1..=200u32 {
        let idx = star_prepared.len();
        star_prepared.push(Some(PreparedEdge {
            start_v: VertexIdx(0),
            end_v: VertexIdx(i),
            len_mm: 1.0,
            dir,
        }));
        star_edges.push(EdgeIdx::from_usize(idx).expect("edge idx fits"));
    }
    let star_ordered =
        order_curve_edges(&ctx, &star_edges, &star_prepared).expect("order star edges");
    assert_eq!(star_ordered.len(), 200);
}

#[test]
fn negated_plane_offset_reports_distinct_message_with_exact_origin_and_normal() {
    let ctx = service_decode_context();
    let mut b = ModelBuilder::new(SkpFamily::Classic, "17.0.0");
    let v0 = b.add_vertex(DefIdx::ROOT, 1, [0.0, 0.0, 10.0]);
    let v1 = b.add_vertex(DefIdx::ROOT, 2, [4.0, 0.0, 10.0]);
    let v2 = b.add_vertex(DefIdx::ROOT, 3, [0.0, 4.0, 10.0]);
    let e0 = b.add_edge(DefIdx::ROOT, 10, v0, v1, DrawFlags::default(), None);
    let e1 = b.add_edge(DefIdx::ROOT, 11, v1, v2, DrawFlags::default(), None);
    let e2 = b.add_edge(DefIdx::ROOT, 12, v2, v0, DrawFlags::default(), None);
    // Stored plane uses n.p - d = 0 (d = +10) instead of n.p + d = 0 (d = -10).
    b.add_face(
        DefIdx::ROOT,
        20,
        [0.0, 0.0, 1.0, 10.0],
        &[&[(e0, false), (e1, false), (e2, false)]],
        [None, None],
        None,
    );
    let model = b.build();
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    emit(&ctx, &model, &mut ir, &mut losses).expect("emit succeeds");
    attach_bodies(&mut ir);
    let report = validate_neutral(&ir).expect("validate runs");
    assert!(report.is_ok(), "{:?}", report.findings);

    assert!(
        losses
            .iter()
            .all(|n| !SkpLossCode::GeometryFaceOffPlane.matches(n)),
        "negated plane offset with exact residual emits no warning: {losses:?}"
    );
    let cadmpeg_ir::geometry::SurfaceGeometry::Solved(
        cadmpeg_ir::geometry::SolvedSurfaceGeometry::Plane(plane),
    ) = &ir.geometry.surfaces[0].geometry
    else {
        panic!("expected plane surface");
    };
    assert!((plane.origin().get().z - 254.0).abs() < 1e-9);
    assert!((plane.frame().axis().as_raw().z - 1.0).abs() < 1e-12);
}

#[test]
fn geometry_emit_charges_tight_retained_byte_budget_before_allocating() {
    let mut b = ModelBuilder::new(SkpFamily::Vff, "25.0.0");
    add_box(&mut b, DefIdx::ROOT, 1, 2.0, false);
    let model = b.build();

    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_retained_bytes = 64;
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    let err = emit(&ctx, &model, &mut ir, &mut losses)
        .expect_err("tight retained-byte limit refuses geometry allocation");
    assert!(matches!(
        err,
        CodecError::ResourceLimit(limit)
            if limit.dimension == ResourceDimension::RetainedBytes
    ));
}
