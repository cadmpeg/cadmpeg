// SPDX-License-Identifier: Apache-2.0
//! Clean-room synthetic tests for BRL-CAD v5 analytic CSG primitives (`BRL-01`),
//! `ID_PNTS` point clouds (`BRL-03`), and non-union boolean guards (`BRL-02`).

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::products::ProductDefinitionKind;
use cadmpeg_ir::tessellation::{Meshed, TessellationMesh};
use cadmpeg_ir::topology::{BodyKind, Color};
use cadmpeg_ir::CadIr;

use crate::loss::BrlcadLossCode;
use crate::pnts::{PNT_FLAG_COLOR, PNT_FLAG_NORMAL, PNT_FLAG_SCALE};
use crate::test_support::{
    encode_avs, v5_comb_body, v5_global_record, v5_header_object, v5_object_record,
};
use crate::v5::{COMB_TOKEN_INTERSECT, COMB_TOKEN_LEAF, COMB_TOKEN_SUBTRACT, COMB_TOKEN_UNION};
use crate::BrlcadCodec;

fn decode_bytes(bytes: &[u8]) -> DecodeResult {
    BrlcadCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode")
}

fn assert_valid_neutral(ir: &CadIr) {
    let report = cadmpeg_check::validate::validate_neutral(ir).expect("validate_neutral");
    assert!(
        report.findings.is_empty(),
        "unexpected validation findings: {:?}",
        report.findings
    );
}

fn push_vec3(out: &mut Vec<u8>, v: [f64; 3]) {
    for c in v {
        out.extend_from_slice(&c.to_be_bytes());
    }
}

fn arb8_body(verts: [[f64; 3]; 8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(192);
    let v0 = verts[0];
    push_vec3(&mut out, v0);
    for v in &verts[1..] {
        push_vec3(&mut out, [v[0] - v0[0], v[1] - v0[1], v[2] - v0[2]]);
    }
    out
}

fn ell_body(center: [f64; 3], a: [f64; 3], b: [f64; 3], c: [f64; 3]) -> Vec<u8> {
    let mut out = Vec::with_capacity(96);
    push_vec3(&mut out, center);
    push_vec3(&mut out, a);
    push_vec3(&mut out, b);
    push_vec3(&mut out, c);
    out
}

fn tor_body(center: [f64; 3], normal: [f64; 3], major: f64, minor: f64) -> Vec<u8> {
    let mut out = Vec::with_capacity(64);
    push_vec3(&mut out, center);
    push_vec3(&mut out, normal);
    out.extend_from_slice(&major.to_be_bytes());
    out.extend_from_slice(&minor.to_be_bytes());
    out
}

fn tgc_body(
    base: [f64; 3],
    height: [f64; 3],
    a: [f64; 3],
    b: [f64; 3],
    c: [f64; 3],
    d: [f64; 3],
) -> Vec<u8> {
    let mut out = Vec::with_capacity(144);
    push_vec3(&mut out, base);
    push_vec3(&mut out, height);
    push_vec3(&mut out, a);
    push_vec3(&mut out, b);
    push_vec3(&mut out, c);
    push_vec3(&mut out, d);
    out
}

fn arbn_body(planes: &[[f64; 4]]) -> Vec<u8> {
    let mut out = Vec::with_capacity(4 + planes.len() * 32);
    out.extend_from_slice(&u32::try_from(planes.len()).expect("neqn").to_be_bytes());
    for &[nx, ny, nz, d] in planes {
        out.extend_from_slice(&nx.to_be_bytes());
        out.extend_from_slice(&ny.to_be_bytes());
        out.extend_from_slice(&nz.to_be_bytes());
        out.extend_from_slice(&d.to_be_bytes());
    }
    out
}

struct PntSample {
    pos: [f64; 3],
    color: Option<[f64; 3]>,
    scale: Option<f64>,
    normal: Option<[f64; 3]>,
}

fn pnts_body(point_type: u32, default_scale: f64, pts: &[PntSample]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&u32::try_from(pts.len()).expect("count").to_be_bytes());
    out.extend_from_slice(&point_type.to_be_bytes());
    out.extend_from_slice(&default_scale.to_be_bytes());
    for pt in pts {
        push_vec3(&mut out, pt.pos);
        if (point_type & PNT_FLAG_COLOR) != 0 {
            push_vec3(&mut out, pt.color.expect("color"));
        }
        if (point_type & PNT_FLAG_SCALE) != 0 {
            out.extend_from_slice(&pt.scale.expect("scale").to_be_bytes());
        }
        if (point_type & PNT_FLAG_NORMAL) != 0 {
            push_vec3(&mut out, pt.normal.expect("normal"));
        }
    }
    out
}

fn v5_scene(records: &[Vec<u8>]) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&v5_header_object());
    bytes.extend_from_slice(&v5_global_record(&[
        ("title", "CSG Verification"),
        ("units", "1.0"),
    ]));
    for rec in records {
        bytes.extend_from_slice(rec);
    }
    bytes
}

#[test]
fn arb8_box_and_arb6_wedge_lower_to_exact_planar_solids() {
    let box_verts = [
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [10.0, 20.0, 0.0],
        [0.0, 20.0, 0.0],
        [0.0, 0.0, 30.0],
        [10.0, 0.0, 30.0],
        [10.0, 20.0, 30.0],
        [0.0, 20.0, 30.0],
    ];
    // ARB6 triangular wedge: collapse top pairs (4==5, 6==7).
    let wedge_verts = [
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [10.0, 20.0, 0.0],
        [0.0, 20.0, 0.0],
        [5.0, 0.0, 15.0],
        [5.0, 0.0, 15.0],
        [5.0, 20.0, 15.0],
        [5.0, 20.0, 15.0],
    ];
    let rgb_attrs = encode_avs(&[("rgb", "10/120/240")]);
    let db = v5_scene(&[
        v5_object_record(
            0,
            1,
            4,
            Some("box.s"),
            Some(&rgb_attrs),
            Some(&arb8_body(box_verts)),
        ),
        v5_object_record(
            0,
            1,
            4,
            Some("wedge.s"),
            None,
            Some(&arb8_body(wedge_verts)),
        ),
    ]);

    let decoded = decode_bytes(&db);
    let ir = decoded.ir();
    assert_valid_neutral(ir);
    assert_eq!(ir.geometry.bodies.len(), 2);
    assert!(ir.geometry.bodies.iter().all(|b| b.kind == BodyKind::Solid));
    assert!(
        !decoded
            .report()
            .losses
            .iter()
            .any(|n| BrlcadLossCode::CsgPrimitivePending.matches(n)),
        "unexpected pending loss: {:?}",
        decoded.report().losses
    );

    let box_body = ir
        .geometry
        .bodies
        .iter()
        .find(|b| b.name.as_deref() == Some("box.s"))
        .expect("box body");
    assert_eq!(box_body.color, Some(Color::from_rgba8(10, 120, 240, 255)));

    // 6 faces for box + 5 faces for wedge = 11 planar faces.
    assert_eq!(ir.geometry.faces.len(), 11);
    assert_eq!(ir.geometry.vertices.len(), 8 + 6);
    assert_eq!(ir.geometry.edges.len(), 12 + 9);
}

#[test]
fn sphere_and_ellipsoid_lower_to_exact_sphere_and_watertight_mesh() {
    let sph = ell_body(
        [1.0, 2.0, 3.0],
        [10.0, 0.0, 0.0],
        [0.0, 10.0, 0.0],
        [0.0, 0.0, 10.0],
    );
    let ell = ell_body(
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [0.0, 6.0, 0.0],
        [0.0, 0.0, 4.0],
    );
    let db = v5_scene(&[
        v5_object_record(0, 1, 10, Some("ball.s"), None, Some(&sph)),
        v5_object_record(0, 1, 3, Some("egg.s"), None, Some(&ell)),
    ]);

    let decoded = decode_bytes(&db);
    let ir = decoded.ir();
    assert_valid_neutral(ir);
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.geometry.bodies[0].kind, BodyKind::Solid);
    assert!(ir
        .geometry
        .surfaces
        .iter()
        .any(|s| matches!(s.geometry.solved(), Some(SolvedSurfaceGeometry::Sphere(_)))));

    assert_eq!(ir.model.tessellations.len(), 1);
    let egg = &ir.model.tessellations[0];
    assert!(matches!(&egg.of, Meshed::Definition { name: Some(n), .. } if n.as_str() == "egg.s"));
    match egg.mesh() {
        TessellationMesh::CornerShadedList {
            vertices,
            triangles,
        } => {
            assert!(vertices.len() > 100);
            assert!(triangles.len() > 200);
        }
        other => panic!("expected CornerShadedList for ID_ELL, got {other:?}"),
    }
    assert!(
        !decoded
            .report()
            .losses
            .iter()
            .any(|n| BrlcadLossCode::CsgPrimitivePending.matches(n)),
        "unexpected pending loss: {:?}",
        decoded.report().losses
    );
}

#[test]
fn torus_lowers_to_exact_genus1_solid_brep() {
    let tor = tor_body([0.0, 0.0, 5.0], [0.0, 0.0, 1.0], 20.0, 5.0);
    let db = v5_scene(&[v5_object_record(0, 1, 1, Some("ring.s"), None, Some(&tor))]);

    let decoded = decode_bytes(&db);
    let ir = decoded.ir();
    assert_valid_neutral(ir);
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.geometry.bodies[0].kind, BodyKind::Solid);
    // 2x2 torus patch grid: V=4, E=8, F=4 (Euler = 0).
    assert_eq!(ir.geometry.vertices.len(), 4);
    assert_eq!(ir.geometry.edges.len(), 8);
    assert_eq!(ir.geometry.faces.len(), 4);
    assert!(ir
        .geometry
        .surfaces
        .iter()
        .any(|s| matches!(s.geometry.solved(), Some(SolvedSurfaceGeometry::Torus(_)))));
    assert!(
        !decoded
            .report()
            .losses
            .iter()
            .any(|n| BrlcadLossCode::CsgPrimitivePending.matches(n)),
        "unexpected pending loss: {:?}",
        decoded.report().losses
    );
}

#[test]
fn tgc_and_rec_cover_cylinder_frustum_cone_and_elliptical_solid() {
    let cyl = tgc_body(
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 20.0],
        [5.0, 0.0, 0.0],
        [0.0, 5.0, 0.0],
        [5.0, 0.0, 0.0],
        [0.0, 5.0, 0.0],
    );
    let frustum = tgc_body(
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 15.0],
        [8.0, 0.0, 0.0],
        [0.0, 8.0, 0.0],
        [4.0, 0.0, 0.0],
        [0.0, 4.0, 0.0],
    );
    let cone = tgc_body(
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 12.0],
        [6.0, 0.0, 0.0],
        [0.0, 6.0, 0.0],
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 0.0],
    );
    let ell_rec = tgc_body(
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 10.0],
        [6.0, 0.0, 0.0],
        [0.0, 3.0, 0.0],
        [6.0, 0.0, 0.0],
        [0.0, 3.0, 0.0],
    );
    let db = v5_scene(&[
        v5_object_record(0, 1, 7, Some("cyl.s"), None, Some(&cyl)),
        v5_object_record(0, 1, 2, Some("frustum.s"), None, Some(&frustum)),
        v5_object_record(0, 1, 2, Some("cone.s"), None, Some(&cone)),
        v5_object_record(0, 1, 7, Some("ell_rec.s"), None, Some(&ell_rec)),
    ]);

    let decoded = decode_bytes(&db);
    let ir = decoded.ir();
    assert_valid_neutral(ir);
    assert_eq!(ir.geometry.bodies.len(), 3);
    assert!(ir.geometry.bodies.iter().all(|b| b.kind == BodyKind::Solid));
    assert!(ir.geometry.surfaces.iter().any(|s| matches!(
        s.geometry.solved(),
        Some(SolvedSurfaceGeometry::Cylinder(_))
    )));
    assert_eq!(
        ir.geometry
            .surfaces
            .iter()
            .filter(|s| matches!(s.geometry.solved(), Some(SolvedSurfaceGeometry::Cone(_))))
            .count(),
        2
    );
    assert_eq!(ir.model.tessellations.len(), 1);
    assert!(
        !decoded
            .report()
            .losses
            .iter()
            .any(|n| BrlcadLossCode::CsgPrimitivePending.matches(n)),
        "unexpected pending loss: {:?}",
        decoded.report().losses
    );
}

#[test]
fn arbn_clipped_cube_and_unbounded_fallback() {
    // Unit cube clipped at corner (x + y + z <= 2.0) -> 7-face convex solid.
    let clipped_cube = arbn_body(&[
        [1.0, 0.0, 0.0, 1.0],
        [-1.0, 0.0, 0.0, 1.0],
        [0.0, 1.0, 0.0, 1.0],
        [0.0, -1.0, 0.0, 1.0],
        [0.0, 0.0, 1.0, 1.0],
        [0.0, 0.0, -1.0, 1.0],
        [1.0, 1.0, 1.0, 2.0],
    ]);
    // Open slab (only 4 planes bounding +/-X and +/-Y, unbounded along Z).
    let unbounded = arbn_body(&[
        [1.0, 0.0, 0.0, 1.0],
        [-1.0, 0.0, 0.0, 1.0],
        [0.0, 1.0, 0.0, 1.0],
        [0.0, -1.0, 0.0, 1.0],
    ]);
    let db = v5_scene(&[
        v5_object_record(0, 1, 14, Some("chamfer.s"), None, Some(&clipped_cube)),
        v5_object_record(0, 1, 14, Some("open.s"), None, Some(&unbounded)),
    ]);

    let decoded = decode_bytes(&db);
    let ir = decoded.ir();
    assert_valid_neutral(ir);
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.geometry.bodies[0].kind, BodyKind::Solid);
    assert_eq!(ir.geometry.faces.len(), 7);
    assert_eq!(ir.geometry.vertices.len(), 10);
    assert_eq!(ir.geometry.edges.len(), 15);
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|n| BrlcadLossCode::CsgPrimitivePending.matches(n)));
}

#[test]
fn pnts_point_cloud_lowers_attributes_and_clears_binary_pending_loss() {
    let body = pnts_body(
        PNT_FLAG_COLOR | PNT_FLAG_SCALE | PNT_FLAG_NORMAL,
        1.5,
        &[
            PntSample {
                pos: [0.0, 0.0, 0.0],
                color: Some([1.0, 0.0, 0.5]),
                scale: Some(2.0),
                normal: Some([0.0, 0.0, 1.0]),
            },
            PntSample {
                pos: [5.0, 10.0, 15.0],
                color: Some([0.0, 1.0, 0.0]),
                scale: Some(3.5),
                normal: Some([1.0, 0.0, 0.0]),
            },
        ],
    );
    let db = v5_scene(&[v5_object_record(
        0,
        1,
        41,
        Some("scan.pnts"),
        None,
        Some(&body),
    )]);

    let decoded = decode_bytes(&db);
    let ir = decoded.ir();
    assert_valid_neutral(ir);
    assert_eq!(ir.model.point_clouds.len(), 1);
    let cloud = &ir.model.point_clouds[0];
    assert_eq!(cloud.positions.len(), 2);
    assert_eq!(cloud.colors.len(), 2);
    assert_eq!(cloud.colors[0], Color::from_rgba8(255, 0, 128, 255));
    assert_eq!(cloud.colors[1], Color::from_rgba8(0, 255, 0, 255));
    assert_eq!(cloud.normals.len(), 2);
    assert_eq!(cloud.channels.len(), 1);
    assert_eq!(cloud.channels[0].name.as_str(), "scale");
    assert_eq!(cloud.channels[0].values[1].get(), 3.5);
    assert!(
        !decoded
            .report()
            .losses
            .iter()
            .any(|n| BrlcadLossCode::BinaryObjectPending.matches(n)),
        "unexpected binary pending loss: {:?}",
        decoded.report().losses
    );
}

#[test]
fn union_combination_places_csg_children_and_non_union_stays_guarded() {
    let box_v = [
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [10.0, 10.0, 0.0],
        [0.0, 10.0, 0.0],
        [0.0, 0.0, 10.0],
        [10.0, 0.0, 10.0],
        [10.0, 10.0, 10.0],
        [0.0, 10.0, 10.0],
    ];
    let sph = ell_body(
        [0.0, 0.0, 0.0],
        [4.0, 0.0, 0.0],
        [0.0, 4.0, 0.0],
        [0.0, 0.0, 4.0],
    );
    let tf: [f64; 16] = [
        1.0, 0.0, 0.0, 25.0, //
        0.0, 1.0, 0.0, 50.0, //
        0.0, 0.0, 1.0, 75.0, //
        0.0, 0.0, 0.0, 1.0,
    ];
    let asm_body = v5_comb_body(
        &[tf],
        &[("box.s", None), ("ball.s", Some(0))],
        &[COMB_TOKEN_LEAF, COMB_TOKEN_LEAF, COMB_TOKEN_UNION],
    );
    let cut_body = v5_comb_body(
        &[],
        &[("box.s", None), ("ball.s", None)],
        &[COMB_TOKEN_LEAF, COMB_TOKEN_LEAF, COMB_TOKEN_SUBTRACT],
    );
    let inter_body = v5_comb_body(
        &[],
        &[("box.s", None), ("ball.s", None)],
        &[COMB_TOKEN_LEAF, COMB_TOKEN_LEAF, COMB_TOKEN_INTERSECT],
    );
    let red = encode_avs(&[("region", "R"), ("rgb", "200/30/40")]);
    let db = v5_scene(&[
        v5_object_record(0, 1, 4, Some("box.s"), Some(&red), Some(&arb8_body(box_v))),
        v5_object_record(0, 1, 10, Some("ball.s"), None, Some(&sph)),
        v5_object_record(0, 1, 31, Some("asm.g"), None, Some(&asm_body)),
        v5_object_record(0, 1, 31, Some("cut.r"), None, Some(&cut_body)),
        v5_object_record(0, 1, 31, Some("inter.r"), None, Some(&inter_body)),
        // Unsupported primitive + binunif remain honestly pending.
        v5_object_record(0, 1, 15, Some("tube.pipe"), None, Some(&[0_u8; 8])),
        v5_object_record(0, 1, 32, Some("raw.bin"), None, Some(&[0_u8; 8])),
    ]);

    let decoded = decode_bytes(&db);
    let ir = decoded.ir();
    assert_valid_neutral(ir);

    let asm_def = ir
        .model
        .product_definitions
        .iter()
        .find(|d| d.source_name.as_deref() == Some("asm.g"))
        .expect("asm.g");
    assert_eq!(asm_def.kind, Some(ProductDefinitionKind::Assembly));
    assert_eq!(asm_def.occurrences.len(), 2);

    let cut_def = ir
        .model
        .product_definitions
        .iter()
        .find(|d| d.source_name.as_deref() == Some("cut.r"))
        .expect("cut.r");
    assert!(cut_def.occurrences.is_empty());

    let inter_def = ir
        .model
        .product_definitions
        .iter()
        .find(|d| d.source_name.as_deref() == Some("inter.r"))
        .expect("inter.r");
    assert!(inter_def.occurrences.is_empty());

    let losses = &decoded.report().losses;
    assert_eq!(
        losses
            .iter()
            .filter(|n| BrlcadLossCode::CsgBooleanUnlowered.matches(n))
            .count(),
        2
    );
    assert!(losses
        .iter()
        .any(|n| BrlcadLossCode::CsgPrimitivePending.matches(n)));
    assert!(losses
        .iter()
        .any(|n| BrlcadLossCode::BinaryObjectPending.matches(n)));
}
