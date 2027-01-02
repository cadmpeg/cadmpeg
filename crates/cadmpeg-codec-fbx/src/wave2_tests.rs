// SPDX-License-Identifier: Apache-2.0
//! Clean-room synthetic tests for Wave 313 FBX lowering (`FBX-02`, `FBX-04`, and `Camera` `SavedView`).

use std::io::{Cursor, Write};

use cadmpeg_ir::assets::PNG_MAGIC;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::tessellation::{TessellationMesh, TextureCoordinateAddressing};
use cadmpeg_ir::topology::{BodyKind, FaceLoops, Sense};
use cadmpeg_ir::views::ViewProjection;
use flate2::write::ZlibEncoder;
use flate2::Compression;

use crate::detect::FBX_BINARY_MAGIC;
use crate::loss::FbxLossCode;
use crate::FbxCodec;

enum Prop {
    I(i32),
    D(f64),
    L(i64),
    S(String),
    R(Vec<u8>),
    F64Arr { values: Vec<f64>, compress: bool },
    I32Arr { values: Vec<i32>, compress: bool },
}

struct Node {
    name: String,
    props: Vec<Prop>,
    children: Vec<Node>,
}

impl Node {
    fn new(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            props: Vec::new(),
            children: Vec::new(),
        }
    }

    fn prop(mut self, p: Prop) -> Self {
        self.props.push(p);
        self
    }

    fn child(mut self, c: Node) -> Self {
        self.children.push(c);
        self
    }
}

fn write_array(out: &mut Vec<u8>, code: u8, count: u32, raw: &[u8], compress: bool) {
    out.push(code);
    out.extend_from_slice(&count.to_le_bytes());
    if compress {
        out.extend_from_slice(&1_u32.to_le_bytes());
        let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
        enc.write_all(raw).expect("zlib write");
        let z = enc.finish().expect("zlib finish");
        out.extend_from_slice(&u32::try_from(z.len()).expect("len").to_le_bytes());
        out.extend_from_slice(&z);
    } else {
        out.extend_from_slice(&0_u32.to_le_bytes());
        out.extend_from_slice(&u32::try_from(raw.len()).expect("len").to_le_bytes());
        out.extend_from_slice(raw);
    }
}

fn write_prop(out: &mut Vec<u8>, p: &Prop) {
    match p {
        Prop::I(v) => {
            out.push(b'I');
            out.extend_from_slice(&v.to_le_bytes());
        }
        Prop::D(v) => {
            out.push(b'D');
            out.extend_from_slice(&v.to_le_bytes());
        }
        Prop::L(v) => {
            out.push(b'L');
            out.extend_from_slice(&v.to_le_bytes());
        }
        Prop::S(s) => {
            out.push(b'S');
            out.extend_from_slice(&u32::try_from(s.len()).expect("len").to_le_bytes());
            out.extend_from_slice(s.as_bytes());
        }
        Prop::R(bytes) => {
            out.push(b'R');
            out.extend_from_slice(&u32::try_from(bytes.len()).expect("len").to_le_bytes());
            out.extend_from_slice(bytes);
        }
        Prop::F64Arr { values, compress } => {
            let mut raw = Vec::with_capacity(values.len() * 8);
            for v in values {
                raw.extend_from_slice(&v.to_le_bytes());
            }
            write_array(
                out,
                b'd',
                u32::try_from(values.len()).expect("len"),
                &raw,
                *compress,
            );
        }
        Prop::I32Arr { values, compress } => {
            let mut raw = Vec::with_capacity(values.len() * 4);
            for v in values {
                raw.extend_from_slice(&v.to_le_bytes());
            }
            write_array(
                out,
                b'i',
                u32::try_from(values.len()).expect("len"),
                &raw,
                *compress,
            );
        }
    }
}

fn write_node(out: &mut Vec<u8>, node: &Node) {
    let hdr = out.len();
    out.resize(hdr + 13, 0);
    out.extend_from_slice(node.name.as_bytes());
    let ps = out.len();
    for p in &node.props {
        write_prop(out, p);
    }
    let plen = out.len() - ps;
    if !node.children.is_empty() {
        for c in &node.children {
            write_node(out, c);
        }
        out.resize(out.len() + 13, 0);
    }
    let end = out.len();
    out[hdr..hdr + 4].copy_from_slice(&u32::try_from(end).expect("end").to_le_bytes());
    out[hdr + 4..hdr + 8].copy_from_slice(
        &u32::try_from(node.props.len())
            .expect("props")
            .to_le_bytes(),
    );
    out[hdr + 8..hdr + 12].copy_from_slice(&u32::try_from(plen).expect("plen").to_le_bytes());
    out[hdr + 12] = u8::try_from(node.name.len()).expect("nlen");
}

fn build_bin74(nodes: &[Node]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(FBX_BINARY_MAGIC);
    out.extend_from_slice(&7400_u32.to_le_bytes());
    for n in nodes {
        write_node(&mut out, n);
    }
    out.resize(out.len() + 13, 0);
    out
}

fn p70_d(name: &str, v: f64) -> Node {
    Node::new("P")
        .prop(Prop::S(name.to_owned()))
        .prop(Prop::S("double".to_owned()))
        .prop(Prop::S("Number".to_owned()))
        .prop(Prop::S(String::new()))
        .prop(Prop::D(v))
}

fn p70_i(name: &str, v: i32) -> Node {
    Node::new("P")
        .prop(Prop::S(name.to_owned()))
        .prop(Prop::S("int".to_owned()))
        .prop(Prop::S("Integer".to_owned()))
        .prop(Prop::S(String::new()))
        .prop(Prop::I(v))
}

fn p70_v3(name: &str, v: [f64; 3]) -> Node {
    Node::new("P")
        .prop(Prop::S(name.to_owned()))
        .prop(Prop::S(name.to_owned()))
        .prop(Prop::S(String::new()))
        .prop(Prop::S("A".to_owned()))
        .prop(Prop::D(v[0]))
        .prop(Prop::D(v[1]))
        .prop(Prop::D(v[2]))
}

fn conn_oo(child: i64, parent: i64) -> Node {
    Node::new("C")
        .prop(Prop::S("OO".to_owned()))
        .prop(Prop::L(child))
        .prop(Prop::L(parent))
}

fn conn_op(child: i64, parent: i64, prop: &str) -> Node {
    Node::new("C")
        .prop(Prop::S("OP".to_owned()))
        .prop(Prop::L(child))
        .prop(Prop::L(parent))
        .prop(Prop::S(prop.to_owned()))
}

fn decode_checked(bytes: &[u8]) -> cadmpeg_ir::codec::DecodeResult {
    let decoded = FbxCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode succeeds");
    let report = cadmpeg_check::validate::validate_neutral(decoded.ir()).expect("validate_neutral");
    assert!(report.is_ok(), "CADIR check failed: {report:#?}");
    assert!(
        report.findings.is_empty(),
        "expected 0 findings (0 errors, 0 warnings), got: {report:#?}"
    );
    decoded
}

fn approx(a: f64, b: f64, eps: f64) -> bool {
    (a - b).abs() <= eps
}

fn synthetic_png_bytes() -> Vec<u8> {
    let mut png = Vec::new();
    png.extend_from_slice(&PNG_MAGIC);
    png.extend_from_slice(&13_u32.to_be_bytes());
    png.extend_from_slice(b"IHDR");
    png.extend_from_slice(&1_u32.to_be_bytes());
    png.extend_from_slice(&1_u32.to_be_bytes());
    png.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
    png.extend_from_slice(&0_u32.to_be_bytes());
    png.extend_from_slice(b"IEND");
    png.extend_from_slice(&[0xAE, 0x42, 0x60, 0x82]);
    png
}

fn uv_line_node(id: i64, name: &str, a: [f64; 2], b: [f64; 2]) -> Node {
    Node::new("Geometry")
        .prop(Prop::L(id))
        .prop(Prop::S(format!("{name}\0\x01Geometry")))
        .prop(Prop::S("NurbsCurve".to_owned()))
        .child(Node::new("Order").prop(Prop::I(2)))
        .child(Node::new("Form").prop(Prop::S("Open".to_owned())))
        .child(Node::new("KnotVector").prop(Prop::F64Arr {
            values: vec![0.0, 0.0, 1.0, 1.0],
            compress: false,
        }))
        .child(Node::new("Points").prop(Prop::F64Arr {
            values: vec![a[0], a[1], 0.0, 1.0, b[0], b[1], 0.0, 1.0],
            compress: false,
        }))
}

#[test]
fn trim_nurbs_surface_with_outer_and_hole_loops_binary_and_ascii() {
    // Bilinear unit square surface (0..10, 0..10, 0) in cm -> (0..100, 0..100, 0) mm.
    let base_surf = Node::new("Geometry")
        .prop(Prop::L(10))
        .prop(Prop::S("BaseSurf\0\x01Geometry".to_owned()))
        .prop(Prop::S("NurbsSurface".to_owned()))
        .child(Node::new("OrderU").prop(Prop::I(2)))
        .child(Node::new("OrderV").prop(Prop::I(2)))
        .child(Node::new("FormU").prop(Prop::S("Open".to_owned())))
        .child(Node::new("FormV").prop(Prop::S("Open".to_owned())))
        .child(Node::new("KnotVectorU").prop(Prop::F64Arr {
            values: vec![0.0, 0.0, 1.0, 1.0],
            compress: false,
        }))
        .child(Node::new("KnotVectorV").prop(Prop::F64Arr {
            values: vec![0.0, 0.0, 1.0, 1.0],
            compress: false,
        }))
        .child(Node::new("Points").prop(Prop::F64Arr {
            values: vec![
                0.0, 0.0, 0.0, 1.0, // (u=0,v=0)
                10.0, 0.0, 0.0, 1.0, // (u=1,v=0)
                0.0, 10.0, 0.0, 1.0, // (u=0,v=1)
                10.0, 10.0, 0.0, 1.0, // (u=1,v=1)
            ],
            compress: false,
        }));

    let trim = Node::new("Geometry")
        .prop(Prop::L(11))
        .prop(Prop::S("TrimmedPanel\0\x01Geometry".to_owned()))
        .prop(Prop::S("TrimNurbsSurface".to_owned()))
        .child(Node::new("FlipNormals").prop(Prop::I(1)));

    let b_outer = Node::new("Geometry")
        .prop(Prop::L(20))
        .prop(Prop::S("Outer\0\x01Geometry".to_owned()))
        .prop(Prop::S("Boundary".to_owned()));
    let o0 = uv_line_node(21, "O0", [0.0, 0.0], [1.0, 0.0]);
    let o1 = uv_line_node(22, "O1", [1.0, 0.0], [1.0, 1.0]);
    let o2 = uv_line_node(23, "O2", [1.0, 1.0], [0.0, 1.0]);
    let o3 = uv_line_node(24, "O3", [0.0, 1.0], [0.0, 0.0]);

    let b_hole = Node::new("Geometry")
        .prop(Prop::L(30))
        .prop(Prop::S("Hole\0\x01Geometry".to_owned()))
        .prop(Prop::S("Boundary".to_owned()));
    let h0 = uv_line_node(31, "H0", [0.25, 0.25], [0.75, 0.25]);
    let h1 = uv_line_node(32, "H1", [0.75, 0.25], [0.75, 0.75]);
    let h2 = uv_line_node(33, "H2", [0.75, 0.75], [0.25, 0.75]);
    let h3 = uv_line_node(34, "H3", [0.25, 0.75], [0.25, 0.25]);

    let model = Node::new("Model")
        .prop(Prop::L(100))
        .prop(Prop::S("Panel\0\x01Model".to_owned()))
        .prop(Prop::S("NurbsSurface".to_owned()));

    let bytes = build_bin74(&[
        Node::new("Objects")
            .child(base_surf)
            .child(trim)
            .child(b_outer)
            .child(o0)
            .child(o1)
            .child(o2)
            .child(o3)
            .child(b_hole)
            .child(h0)
            .child(h1)
            .child(h2)
            .child(h3)
            .child(model),
        Node::new("Connections")
            .child(conn_oo(100, 0))
            .child(conn_oo(11, 100))
            .child(conn_oo(10, 11))
            .child(conn_oo(20, 11))
            .child(conn_oo(21, 20))
            .child(conn_oo(22, 20))
            .child(conn_oo(23, 20))
            .child(conn_oo(24, 20))
            .child(conn_oo(30, 11))
            .child(conn_oo(31, 30))
            .child(conn_oo(32, 30))
            .child(conn_oo(33, 30))
            .child(conn_oo(34, 30)),
    ]);

    let decoded = decode_checked(&bytes);
    assert!(
        decoded.report().losses.is_empty(),
        "expected 0 losses, got {:?}",
        decoded.report().losses
    );
    let ir = decoded.ir();
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.geometry.bodies[0].kind, BodyKind::Sheet);
    assert_eq!(ir.geometry.faces.len(), 1);
    let face = &ir.geometry.faces[0];
    assert_eq!(face.sense, Sense::Reversed);
    match &face.loops {
        FaceLoops::Classified { inner, .. } => assert_eq!(inner.len(), 1),
        other => panic!("expected classified loops with 1 hole, got {other:?}"),
    }
    assert_eq!(ir.geometry.loops.len(), 2);
    assert_eq!(ir.geometry.edges.len(), 8);
    assert_eq!(ir.geometry.pcurves.len(), 8);
    assert!(ir
        .geometry
        .pcurves
        .iter()
        .all(|pc| matches!(pc.geometry, PcurveGeometry::Nurbs { .. })));
    assert!(matches!(
        ir.geometry.surfaces[0].geometry,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_))
    ));
    assert!(ir.geometry.curves.iter().all(|c| matches!(
        c.geometry,
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(_))
    )));

    // Also test ASCII TrimNurbsSurface with a curved closed loop.
    let ascii = r#"; FBX 7.4.0 project file
Objects: {
    Geometry: 10, "Geometry::Surf", "NurbsSurface" {
        OrderU: 2
        OrderV: 2
        FormU: "Open"
        FormV: "Open"
        KnotVectorU: *4 { a: 0, 0, 1, 1 }
        KnotVectorV: *4 { a: 0, 0, 1, 1 }
        Points: *16 { a: 0,0,0,1, 1,0,0,1, 0,1,0,1, 1,1,0,1 }
    }
    Geometry: 11, "Geometry::Trim", "TrimNurbsSurface" {
        FlipNormals: 0
    }
    Geometry: 20, "Geometry::B0", "Boundary" { }
    Geometry: 21, "Geometry::C0", "NurbsCurve" {
        Order: 2
        Form: "Closed"
        KnotVector: *6 { a: 0, 0, 0.25, 0.5, 0.75, 1, 1 }
        Points: *20 { a: 0.1,0.1,0,1, 0.9,0.1,0,1, 0.9,0.9,0,1, 0.1,0.9,0,1, 0.1,0.1,0,1 }
    }
}
Connections: {
    C: "OO", 10, 11
    C: "OO", 20, 11
    C: "OO", 21, 20
}
"#;
    let ascii_dec = decode_checked(ascii.as_bytes());
    assert!(ascii_dec.report().losses.is_empty());
    assert_eq!(ascii_dec.ir().geometry.bodies.len(), 1);
    assert_eq!(ascii_dec.ir().geometry.faces[0].sense, Sense::Forward);
}

#[test]
fn periodic_and_unclamped_nurbs_curve_and_surface_clamp_exactly() {
    // Unclamped uniform cubic B-spline curve: order 4 (deg 3), 5 control points, knots [0..9].
    // Active interval is [3.0, 5.0].
    let curve = Node::new("Geometry")
        .prop(Prop::L(1))
        .prop(Prop::S("UnclampedCurve\0\x01Geometry".to_owned()))
        .prop(Prop::S("NurbsCurve".to_owned()))
        .child(Node::new("Order").prop(Prop::I(4)))
        .child(Node::new("Form").prop(Prop::S("Periodic".to_owned())))
        .child(Node::new("KnotVector").prop(Prop::F64Arr {
            values: vec![0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0],
            compress: false,
        }))
        .child(Node::new("Points").prop(Prop::F64Arr {
            values: vec![
                0.0, 0.0, 0.0, 1.0, // P0
                1.0, 2.0, 0.0, 1.0, // P1
                3.0, 2.0, 0.0, 1.0, // P2
                4.0, 0.0, 0.0, 1.0, // P3
                2.0, -1.0, 0.0, 1.0, // P4
            ],
            compress: false,
        }));

    // Unclamped cubic surface in U, linear in V.
    let surf = Node::new("Geometry")
        .prop(Prop::L(2))
        .prop(Prop::S("PeriodicSurf\0\x01Geometry".to_owned()))
        .prop(Prop::S("NurbsSurface".to_owned()))
        .child(Node::new("OrderU").prop(Prop::I(4)))
        .child(Node::new("OrderV").prop(Prop::I(2)))
        .child(Node::new("FormU").prop(Prop::S("Periodic".to_owned())))
        .child(Node::new("FormV").prop(Prop::S("Open".to_owned())))
        .child(Node::new("KnotVectorU").prop(Prop::F64Arr {
            values: vec![0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0],
            compress: false,
        }))
        .child(Node::new("KnotVectorV").prop(Prop::F64Arr {
            values: vec![0.0, 0.0, 1.0, 1.0],
            compress: false,
        }))
        .child(Node::new("Points").prop(Prop::F64Arr {
            values: vec![
                0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 0.0, 1.0, 2.0, 1.0, 0.0, 1.0, 3.0, 0.0, 0.0, 1.0,
                0.0, 0.0, 2.0, 1.0, 1.0, 1.0, 2.0, 1.0, 2.0, 1.0, 2.0, 1.0, 3.0, 0.0, 2.0, 1.0,
            ],
            compress: false,
        }));

    let bytes = build_bin74(&[
        Node::new("GlobalSettings")
            .child(Node::new("Properties70").child(p70_d("UnitScaleFactor", 0.1))),
        Node::new("Objects").child(curve).child(surf),
    ]);

    let decoded = decode_checked(&bytes);
    assert!(
        decoded.report().losses.is_empty(),
        "expected 0 losses, got {:?}",
        decoded.report().losses
    );
    let ir = decoded.ir();
    assert_eq!(ir.geometry.bodies.len(), 2);
    assert_eq!(ir.geometry.bodies[0].kind, BodyKind::Wire);
    assert_eq!(ir.geometry.bodies[1].kind, BodyKind::Sheet);

    // Check clamped curve endpoints match exact uniform cubic B-spline formula:
    // C(3.0) = (P0 + 4*P1 + P2) / 6 = ((0 + 4 + 3)/6, (0 + 8 + 2)/6, 0) = (7/6, 10/6, 0).
    let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nc)) = &ir.geometry.curves[0].geometry
    else {
        panic!("expected NURBS curve");
    };
    let p_start = nc.pole_rows().point_at(0).expect("start pole").get();
    assert!(approx(p_start.x, 7.0 / 6.0, 1e-9));
    assert!(approx(p_start.y, 10.0 / 6.0, 1e-9));
    assert!(approx(nc.knots()[0], 3.0, 1e-9));
    assert!(approx(nc.knots()[3], 3.0, 1e-9));
    assert!(approx(*nc.knots().last().expect("last"), 5.0, 1e-9));
}

fn cube_cage_verts() -> Vec<f64> {
    vec![
        -1.0, -1.0, -1.0, 1.0, -1.0, -1.0, 1.0, 1.0, -1.0, -1.0, 1.0, -1.0, -1.0, -1.0, 1.0, 1.0,
        -1.0, 1.0, 1.0, 1.0, 1.0, -1.0, 1.0, 1.0,
    ]
}

fn cube_cage_quads() -> Vec<i32> {
    vec![
        0, 3, 2, !1, // bottom
        4, 5, 6, !7, // top
        0, 1, 5, !4, // front
        1, 2, 6, !5, // right
        2, 3, 7, !6, // back
        3, 0, 4, !7, // left
    ]
}

#[test]
fn subdiv_catmull_clark_levels_0_1_2_and_honest_crease_cap_losses() {
    let base_mesh = Node::new("Geometry")
        .prop(Prop::L(1))
        .prop(Prop::S("Cage\0\x01Geometry".to_owned()))
        .prop(Prop::S("Mesh".to_owned()))
        .child(Node::new("Vertices").prop(Prop::F64Arr {
            values: cube_cage_verts(),
            compress: false,
        }))
        .child(Node::new("PolygonVertexIndex").prop(Prop::I32Arr {
            values: cube_cage_quads(),
            compress: false,
        }))
        .child(
            Node::new("LayerElementMaterial")
                .prop(Prop::I(0))
                .child(Node::new("MappingInformationType").prop(Prop::S("AllSame".to_owned())))
                .child(Node::new("ReferenceInformationType").prop(Prop::S("Direct".to_owned())))
                .child(Node::new("Materials").prop(Prop::I32Arr {
                    values: vec![0],
                    compress: false,
                })),
        );

    let sd_l1 = Node::new("Geometry")
        .prop(Prop::L(2))
        .prop(Prop::S("SubCube\0\x01Geometry".to_owned()))
        .prop(Prop::S("SubDiv".to_owned()))
        .child(Node::new("DisplayLevels").prop(Prop::I(1)));

    let model = Node::new("Model")
        .prop(Prop::L(10))
        .prop(Prop::S("SmoothCube\0\x01Model".to_owned()))
        .prop(Prop::S("Mesh".to_owned()));

    let mat = Node::new("Material")
        .prop(Prop::L(20))
        .prop(Prop::S("Clay\0\x01Material".to_owned()));

    let bytes = build_bin74(&[
        Node::new("Objects")
            .child(base_mesh)
            .child(sd_l1)
            .child(model)
            .child(mat),
        Node::new("Connections")
            .child(conn_oo(10, 0))
            .child(conn_oo(1, 2))
            .child(conn_oo(2, 10))
            .child(conn_oo(20, 10)),
    ]);

    let decoded = decode_checked(&bytes);
    assert!(
        decoded.report().losses.is_empty(),
        "expected 0 losses, got {:?}",
        decoded.report().losses
    );
    assert_eq!(decoded.ir().model.tessellations.len(), 1);
    assert!(decoded.report().geometry_transferred());
    let tess = &decoded.ir().model.tessellations[0];
    // Cube has 6 quads -> level 1 produces 24 quads -> 48 triangles, 26 vertices.
    assert_eq!(tess.mesh().vertex_count(), 26);
    assert_eq!(tess.mesh().triangle_count(), 48);
    assert!(matches!(tess.mesh(), TessellationMesh::ShadedList { .. }));
    assert_eq!(decoded.ir().model.appearance_bindings.len(), 1);

    // Inline SubDiv level 2 with sharp Crease -> 96 quads -> 192 triangles + honest loss.
    let sd_l2 = Node::new("Geometry")
        .prop(Prop::L(3))
        .prop(Prop::S("CreasedCube\0\x01Geometry".to_owned()))
        .prop(Prop::S("SubDiv".to_owned()))
        .child(Node::new("DisplayLevels").prop(Prop::I(2)))
        .child(Node::new("Vertices").prop(Prop::F64Arr {
            values: cube_cage_verts(),
            compress: false,
        }))
        .child(Node::new("PolygonVertexIndex").prop(Prop::I32Arr {
            values: cube_cage_quads(),
            compress: false,
        }))
        .child(Node::new("Crease").prop(Prop::F64Arr {
            values: vec![2.0, 0.0, 0.0],
            compress: false,
        }));
    let bytes2 = build_bin74(&[Node::new("Objects").child(sd_l2)]);
    let dec2 = decode_checked(&bytes2);
    assert_eq!(
        dec2.ir().model.tessellations[0].mesh().triangle_count(),
        192
    );
    assert!(dec2
        .report()
        .losses
        .iter()
        .any(|l| FbxLossCode::NurbsSubdNotTransferred.matches(l)));

    // Level 0 returns the control cage unchanged with 0 losses.
    let sd_l0 = Node::new("Geometry")
        .prop(Prop::L(4))
        .prop(Prop::S("CageOnly\0\x01Geometry".to_owned()))
        .prop(Prop::S("SubDiv".to_owned()))
        .child(Node::new("DisplayLevels").prop(Prop::I(0)))
        .child(Node::new("Vertices").prop(Prop::F64Arr {
            values: cube_cage_verts(),
            compress: false,
        }))
        .child(Node::new("PolygonVertexIndex").prop(Prop::I32Arr {
            values: cube_cage_quads(),
            compress: false,
        }));
    let bytes0 = build_bin74(&[Node::new("Objects").child(sd_l0)]);
    let dec0 = decode_checked(&bytes0);
    assert!(dec0.report().losses.is_empty());
    assert_eq!(dec0.ir().model.tessellations[0].mesh().vertex_count(), 8);
    assert_eq!(dec0.ir().model.tessellations[0].mesh().triangle_count(), 12);
}

#[test]
fn cameras_perspective_and_orthographic_lower_to_saved_views() {
    let parent_rig = Node::new("Model")
        .prop(Prop::L(1))
        .prop(Prop::S("CameraRig\0\x01Model".to_owned()))
        .prop(Prop::S("Null".to_owned()))
        .child(Node::new("Properties70").child(p70_v3("Lcl Translation", [10.0, 20.0, 30.0])));

    let target_model = Node::new("Model")
        .prop(Prop::L(2))
        .prop(Prop::S("Target\0\x01Model".to_owned()))
        .prop(Prop::S("Null".to_owned()))
        .child(Node::new("Properties70").child(p70_v3("Lcl Translation", [10.0, 20.0, 0.0])));

    let persp_model = Node::new("Model")
        .prop(Prop::L(10))
        .prop(Prop::S("MainCam\0\x01Model".to_owned()))
        .prop(Prop::S("Camera".to_owned()));
    let persp_attr = Node::new("NodeAttribute")
        .prop(Prop::L(11))
        .prop(Prop::S("MainCam\0\x01NodeAttribute".to_owned()))
        .prop(Prop::S("Camera".to_owned()))
        .child(
            Node::new("Properties70")
                .child(p70_v3("Position", [0.0, 0.0, 0.0]))
                .child(p70_v3("UpVector", [0.0, 1.0, 0.0]))
                .child(p70_i("CameraProjectionType", 0))
                .child(p70_d("FieldOfView", 60.0))
                .child(p70_d("NearPlane", 0.1))
                .child(p70_d("FarPlane", 1000.0)),
        );

    let ortho_model = Node::new("Model")
        .prop(Prop::L(20))
        .prop(Prop::S("OrthoCam\0\x01Model".to_owned()))
        .prop(Prop::S("Camera".to_owned()));
    let ortho_attr = Node::new("NodeAttribute")
        .prop(Prop::L(21))
        .prop(Prop::S("OrthoCam\0\x01NodeAttribute".to_owned()))
        .prop(Prop::S("Camera".to_owned()))
        .child(
            Node::new("Properties70")
                .child(p70_v3("Position", [0.0, -50.0, 0.0]))
                .child(p70_v3("InterestPosition", [0.0, 0.0, 0.0]))
                // Intentionally tilted UpVector to verify orthonormalization.
                .child(p70_v3("UpVector", [0.0, 0.5, 1.0]))
                .child(p70_i("CameraProjectionType", 1))
                .child(p70_d("OrthoZoom", 80.0)),
        );

    let bytes = build_bin74(&[
        Node::new("GlobalSettings")
            .child(Node::new("Properties70").child(p70_d("UnitScaleFactor", 0.1))),
        Node::new("Objects")
            .child(parent_rig)
            .child(target_model)
            .child(persp_model)
            .child(persp_attr)
            .child(ortho_model)
            .child(ortho_attr),
        Node::new("Connections")
            .child(conn_oo(1, 0))
            .child(conn_oo(2, 0))
            .child(conn_oo(10, 1))
            .child(conn_oo(11, 10))
            .child(conn_op(2, 10, "LookAtProperty"))
            .child(conn_oo(20, 0))
            .child(conn_oo(21, 20)),
    ]);

    let decoded = decode_checked(&bytes);
    assert!(
        decoded.report().losses.is_empty(),
        "expected 0 losses, got {:?}",
        decoded.report().losses
    );
    let views = &decoded.ir().model.saved_views;
    assert_eq!(views.len(), 2);
    assert_eq!(views.iter().filter(|v| v.home).count(), 1);

    let v0 = &views[0];
    assert_eq!(v0.name.as_deref(), Some("MainCam"));
    let c0 = v0.camera.as_ref().expect("persp camera");
    assert!(approx(c0.eye.get().x, 10.0, 1e-9));
    assert!(approx(c0.eye.get().y, 20.0, 1e-9));
    assert!(approx(c0.eye.get().z, 30.0, 1e-9));
    assert!(approx(c0.target.get().z, 0.0, 1e-9));
    match &c0.projection {
        ViewProjection::Perspective { field_of_view } => {
            assert!(approx(field_of_view.get(), 60.0_f64.to_radians(), 1e-9));
        }
        other @ ViewProjection::Orthographic { .. } => {
            panic!("expected Perspective, got {other:?}")
        }
    }

    let v1 = &views[1];
    assert_eq!(v1.name.as_deref(), Some("OrthoCam"));
    let c1 = v1.camera.as_ref().expect("ortho camera");
    match &c1.projection {
        ViewProjection::Orthographic { height } => {
            assert!(approx(height.get(), 80.0, 1e-9));
        }
        other @ ViewProjection::Perspective { .. } => {
            panic!("expected Orthographic, got {other:?}")
        }
    }
}

#[test]
fn an_opacity_outside_the_unit_range_is_reported_and_read_as_opaque() {
    let model = Node::new("Model")
        .prop(Prop::L(10))
        .prop(Prop::S("Card\0\x01Model".to_owned()))
        .prop(Prop::S("Mesh".to_owned()));
    let material = Node::new("Material")
        .prop(Prop::L(20))
        .prop(Prop::S("Glass\0\x01Material".to_owned()))
        .child(Node::new("Properties70").child(p70_d("Opacity", 2.0)));
    let bytes = build_bin74(&[
        Node::new("Objects").child(model).child(material),
        Node::new("Connections")
            .child(conn_oo(10, 0))
            .child(conn_oo(20, 10)),
    ]);

    let decoded = FbxCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .expect("decode");
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| crate::loss::FbxLossCode::AppearanceOpacityUnread.matches_kind(&loss.code)));
}

#[test]
fn multi_uv_channels_and_extended_pbr_phong_materials() {
    let mesh = Node::new("Geometry")
        .prop(Prop::L(1))
        .prop(Prop::S("Quad\0\x01Geometry".to_owned()))
        .prop(Prop::S("Mesh".to_owned()))
        .child(Node::new("Vertices").prop(Prop::F64Arr {
            values: vec![0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0, 0.0],
            compress: false,
        }))
        .child(Node::new("PolygonVertexIndex").prop(Prop::I32Arr {
            values: vec![0, 1, 2, !3],
            compress: false,
        }))
        // Deliberately emit channel 1 before channel 0 to verify sorted ordering.
        .child(
            Node::new("LayerElementUV")
                .prop(Prop::I(1))
                .child(Node::new("MappingInformationType").prop(Prop::S("ByVertice".to_owned())))
                .child(Node::new("ReferenceInformationType").prop(Prop::S("Direct".to_owned())))
                .child(Node::new("UV").prop(Prop::F64Arr {
                    values: vec![0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8],
                    compress: false,
                })),
        )
        .child(
            Node::new("LayerElementUV")
                .prop(Prop::I(0))
                .child(Node::new("MappingInformationType").prop(Prop::S("ByVertice".to_owned())))
                .child(Node::new("ReferenceInformationType").prop(Prop::S("Direct".to_owned())))
                .child(Node::new("UV").prop(Prop::F64Arr {
                    values: vec![0.0, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0, 1.0],
                    compress: false,
                })),
        );

    let model = Node::new("Model")
        .prop(Prop::L(10))
        .prop(Prop::S("Card\0\x01Model".to_owned()))
        .prop(Prop::S("Mesh".to_owned()));

    let mat = Node::new("Material")
        .prop(Prop::L(20))
        .prop(Prop::S("PhongMat\0\x01Material".to_owned()))
        .child(Node::new("ShadingModel").prop(Prop::S("phong".to_owned())))
        .child(
            Node::new("Properties70")
                .child(p70_v3("DiffuseColor", [0.8, 0.4, 0.2]))
                .child(p70_v3("EmissiveColor", [1.0, 0.5, 0.0]))
                .child(p70_d("EmissiveFactor", 0.5))
                .child(p70_d("SpecularFactor", 0.7))
                .child(p70_d("ShininessExponent", 14.0))
                .child(p70_d("ReflectionFactor", 0.25))
                .child(p70_d("TransparencyFactor", 0.2))
                .child(p70_d("BumpFactor", 0.6)),
        );

    let tex_nrm = Node::new("Texture")
        .prop(Prop::L(30))
        .prop(Prop::S("NormTex\0\x01Texture".to_owned()));
    let tex_bmp = Node::new("Texture")
        .prop(Prop::L(31))
        .prop(Prop::S("BumpTex\0\x01Texture".to_owned()));
    let vid = Node::new("Video")
        .prop(Prop::L(40))
        .prop(Prop::S("TexImg\0\x01Video".to_owned()))
        .child(Node::new("Content").prop(Prop::R(synthetic_png_bytes())));

    let bytes = build_bin74(&[
        Node::new("Objects")
            .child(mesh)
            .child(model)
            .child(mat)
            .child(tex_nrm)
            .child(tex_bmp)
            .child(vid),
        Node::new("Connections")
            .child(conn_oo(10, 0))
            .child(conn_oo(1, 10))
            .child(conn_oo(20, 10))
            .child(conn_op(30, 20, "NormalMap"))
            .child(conn_op(31, 20, "Bump"))
            .child(conn_oo(40, 30))
            .child(conn_oo(40, 31)),
    ]);

    let decoded = decode_checked(&bytes);
    assert!(
        decoded.report().losses.is_empty(),
        "expected 0 losses, got {:?}",
        decoded.report().losses
    );

    let uvs = decoded.ir().model.tessellations[0].texture_coordinates();
    assert_eq!(uvs.len(), 2);
    assert_eq!(uvs[0].name.as_str(), "uv0");
    assert_eq!(uvs[1].name.as_str(), "uv1");
    assert_eq!(uvs[0].addressing, TextureCoordinateAddressing::Vertex);
    assert!(approx(uvs[1].values[0].get().u, 0.1, 1e-12));

    let app = &decoded.ir().model.appearances[0];
    assert!(approx(
        app.base_color.expect("base_color").a.get(),
        0.8,
        1e-12
    ));
    let get_prop = |k: &str| {
        app.properties
            .iter()
            .find(|(name, _)| name.as_str() == k)
            .map(|(_, v)| v.get())
    };
    assert!(approx(
        get_prop("emissive_r").expect("emissive_r"),
        0.5,
        1e-12
    ));
    assert!(approx(
        get_prop("emissive_g").expect("emissive_g"),
        0.25,
        1e-12
    ));
    assert!(approx(get_prop("metallic").expect("metallic"), 0.25, 1e-12));
    let expected_roughness = (2.0_f64 / 16.0_f64).sqrt();
    assert!(approx(
        get_prop("roughness").expect("roughness"),
        expected_roughness,
        1e-12
    ));
    assert_eq!(app.textures.len(), 2);
    let nrm_tex = app
        .textures
        .iter()
        .find(|t| t.slot == "normal_map")
        .expect("normal_map");
    assert_eq!(nrm_tex.bump.as_ref().and_then(|b| b.normal_map), Some(true));
    assert!(approx(
        nrm_tex
            .bump
            .as_ref()
            .and_then(|b| b.normal_scale)
            .expect("normal_scale")
            .get(),
        0.6,
        1e-12
    ));
    let bmp_tex = app
        .textures
        .iter()
        .find(|t| t.slot == "bump")
        .expect("bump");
    assert_eq!(
        bmp_tex.bump.as_ref().and_then(|b| b.normal_map),
        Some(false)
    );
    assert!(approx(
        bmp_tex
            .bump
            .as_ref()
            .and_then(|b| b.depth)
            .expect("depth")
            .get(),
        0.6,
        1e-12
    ));
}

#[test]
fn invalid_trim_patch_and_degenerate_camera_emit_honest_losses() {
    let bad_trim = Node::new("Geometry")
        .prop(Prop::L(1))
        .prop(Prop::S("BadTrim\0\x01Geometry".to_owned()))
        .prop(Prop::S("TrimNurbsSurface".to_owned()));
    let patch = Node::new("Geometry")
        .prop(Prop::L(2))
        .prop(Prop::S("BezierPatch\0\x01Geometry".to_owned()))
        .prop(Prop::S("Patch".to_owned()));
    let bad_cam = Node::new("NodeAttribute")
        .prop(Prop::L(3))
        .prop(Prop::S("DegCam\0\x01NodeAttribute".to_owned()))
        .prop(Prop::S("Camera".to_owned()))
        .child(
            Node::new("Properties70")
                .child(p70_v3("Position", [5.0, 5.0, 5.0]))
                .child(p70_v3("InterestPosition", [5.0, 5.0, 5.0])),
        );
    let bytes = build_bin74(&[Node::new("Objects")
        .child(bad_trim)
        .child(patch)
        .child(bad_cam)]);
    let decoded = decode_checked(&bytes);
    let losses = &decoded.report().losses;
    assert!(losses
        .iter()
        .any(|l| FbxLossCode::NurbsSubdNotTransferred.matches(l)));
    assert!(losses
        .iter()
        .any(|l| FbxLossCode::LightCameraNotTransferred.matches(l)));
    assert!(decoded.ir().model.saved_views.is_empty());
}

#[test]
fn curved_trim_nurbs_reversed_segment_and_rational_short_periodic_curve() {
    // Quadratic curved NurbsSurface (3x2 grid) with an interior curved loop whose
    // second segment is intentionally reversed to verify loop chaining & cubic fitting.
    let surf = Node::new("Geometry")
        .prop(Prop::L(10))
        .prop(Prop::S("CurvedSurf\0\x01Geometry".to_owned()))
        .prop(Prop::S("NurbsSurface".to_owned()))
        .child(Node::new("OrderU").prop(Prop::I(3)))
        .child(Node::new("OrderV").prop(Prop::I(2)))
        .child(Node::new("FormU").prop(Prop::S("Open".to_owned())))
        .child(Node::new("FormV").prop(Prop::S("Open".to_owned())))
        .child(Node::new("KnotVectorU").prop(Prop::F64Arr {
            values: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            compress: false,
        }))
        .child(Node::new("KnotVectorV").prop(Prop::F64Arr {
            values: vec![0.0, 0.0, 1.0, 1.0],
            compress: false,
        }))
        .child(Node::new("Points").prop(Prop::F64Arr {
            values: vec![
                0.0, 0.0, 0.0, 1.0, 5.0, 0.0, 4.0, 1.0, 10.0, 0.0, 0.0, 1.0, 0.0, 10.0, 0.0, 1.0,
                5.0, 10.0, 4.0, 1.0, 10.0, 10.0, 0.0, 1.0,
            ],
            compress: false,
        }));
    let trim = Node::new("Geometry")
        .prop(Prop::L(11))
        .prop(Prop::S("CurvedTrim\0\x01Geometry".to_owned()))
        .prop(Prop::S("TrimNurbsSurface".to_owned()));
    let boundary = Node::new("Geometry")
        .prop(Prop::L(20))
        .prop(Prop::S("B0\0\x01Geometry".to_owned()))
        .prop(Prop::S("Boundary".to_owned()));
    // Segment 0: quadratic UV arc from (0.1, 0.2) to (0.9, 0.2).
    let seg0 = Node::new("Geometry")
        .prop(Prop::L(21))
        .prop(Prop::S("Arc0\0\x01Geometry".to_owned()))
        .prop(Prop::S("NurbsCurve".to_owned()))
        .child(Node::new("Order").prop(Prop::I(3)))
        .child(Node::new("Form").prop(Prop::S("Open".to_owned())))
        .child(Node::new("KnotVector").prop(Prop::F64Arr {
            values: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            compress: false,
        }))
        .child(Node::new("Points").prop(Prop::F64Arr {
            values: vec![0.1, 0.2, 0.0, 1.0, 0.5, 0.05, 0.0, 1.0, 0.9, 0.2, 0.0, 1.0],
            compress: false,
        }));
    // Segment 1: intentionally reversed (starts at (0.1, 0.2) and ends at (0.9, 0.2)).
    let seg1 = Node::new("Geometry")
        .prop(Prop::L(22))
        .prop(Prop::S("Arc1Rev\0\x01Geometry".to_owned()))
        .prop(Prop::S("NurbsCurve".to_owned()))
        .child(Node::new("Order").prop(Prop::I(3)))
        .child(Node::new("Form").prop(Prop::S("Open".to_owned())))
        .child(Node::new("KnotVector").prop(Prop::F64Arr {
            values: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            compress: false,
        }))
        .child(Node::new("Points").prop(Prop::F64Arr {
            values: vec![0.1, 0.2, 0.0, 1.0, 0.5, 0.95, 0.0, 1.0, 0.9, 0.2, 0.0, 1.0],
            compress: false,
        }));

    // Short periodic rational quadratic curve: 4 unique points, order 3 -> 4 + 2*3 - 1 = 9 knots.
    let short_per = Node::new("Geometry")
        .prop(Prop::L(30))
        .prop(Prop::S("ShortPeriodic\0\x01Geometry".to_owned()))
        .prop(Prop::S("NurbsCurve".to_owned()))
        .child(Node::new("Order").prop(Prop::I(3)))
        .child(Node::new("Form").prop(Prop::S("Periodic".to_owned())))
        .child(Node::new("KnotVector").prop(Prop::F64Arr {
            values: vec![0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0],
            compress: false,
        }))
        .child(Node::new("Points").prop(Prop::F64Arr {
            values: vec![
                1.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.5, -1.0, 0.0, 0.0, 1.0, 0.0, -1.0, 0.0, 1.5,
            ],
            compress: false,
        }));

    let bytes = build_bin74(&[
        Node::new("Objects")
            .child(surf)
            .child(trim)
            .child(boundary)
            .child(seg0)
            .child(seg1)
            .child(short_per),
        Node::new("Connections")
            .child(conn_oo(10, 11))
            .child(conn_oo(20, 11))
            .child(conn_oo(21, 20))
            .child(conn_oo(22, 20)),
    ]);

    let decoded = decode_checked(&bytes);
    assert!(
        decoded.report().losses.is_empty(),
        "expected 0 losses, got {:?}",
        decoded.report().losses
    );
    assert_eq!(decoded.ir().geometry.bodies.len(), 2);
}

#[test]
fn camera_focal_length_and_subdiv_multi_uv_and_level_cap() {
    let cam_model = Node::new("Model")
        .prop(Prop::L(10))
        .prop(Prop::S("FocalCam\0\x01Model".to_owned()))
        .prop(Prop::S("Camera".to_owned()));
    let cam_attr = Node::new("NodeAttribute")
        .prop(Prop::L(11))
        .prop(Prop::S("FocalCam\0\x01NodeAttribute".to_owned()))
        .prop(Prop::S("Camera".to_owned()))
        .child(
            Node::new("Properties70")
                .child(p70_v3("Position", [0.0, 0.0, 100.0]))
                .child(p70_v3("InterestPosition", [0.0, 0.0, 0.0]))
                .child(p70_v3("UpVector", [0.0, 1.0, 0.0]))
                .child(p70_i("CameraProjectionType", 0))
                .child(p70_i("ApertureMode", 2))
                .child(p70_d("FocalLength", 36.0))
                .child(p70_d("FilmHeight", 1.0)), // 25.4 mm
        );

    let sd_capped = Node::new("Geometry")
        .prop(Prop::L(20))
        .prop(Prop::S("CappedCube\0\x01Geometry".to_owned()))
        .prop(Prop::S("SubDiv".to_owned()))
        .child(Node::new("DisplayLevels").prop(Prop::I(5)))
        .child(Node::new("Vertices").prop(Prop::F64Arr {
            values: cube_cage_verts(),
            compress: false,
        }))
        .child(Node::new("PolygonVertexIndex").prop(Prop::I32Arr {
            values: cube_cage_quads(),
            compress: false,
        }))
        .child(
            Node::new("LayerElementUV")
                .prop(Prop::I(0))
                .child(Node::new("MappingInformationType").prop(Prop::S("ByVertice".to_owned())))
                .child(Node::new("ReferenceInformationType").prop(Prop::S("Direct".to_owned())))
                .child(Node::new("UV").prop(Prop::F64Arr {
                    values: vec![
                        0.0, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0,
                        1.0,
                    ],
                    compress: false,
                })),
        )
        .child(
            Node::new("LayerElementMaterial")
                .prop(Prop::I(0))
                .child(Node::new("MappingInformationType").prop(Prop::S("ByPolygon".to_owned())))
                .child(Node::new("ReferenceInformationType").prop(Prop::S("Direct".to_owned())))
                .child(Node::new("Materials").prop(Prop::I32Arr {
                    values: vec![0, 0, 1, 1, 1, 1],
                    compress: false,
                })),
        );

    let bytes = build_bin74(&[
        Node::new("Objects")
            .child(cam_model)
            .child(cam_attr)
            .child(sd_capped),
        Node::new("Connections").child(conn_oo(11, 10)),
    ]);

    let decoded = decode_checked(&bytes);
    let views = &decoded.ir().model.saved_views;
    assert_eq!(views.len(), 1);
    let expected_fov = 2.0 * (25.4_f64 / 72.0_f64).atan();
    match &views[0].camera.as_ref().expect("cam").projection {
        ViewProjection::Perspective { field_of_view } => {
            assert!(approx(field_of_view.get(), expected_fov, 1e-9));
        }
        other @ ViewProjection::Orthographic { .. } => {
            panic!("expected Perspective, got {other:?}")
        }
    }

    // Level 5 capped at MAX_SUBDIV_LEVEL = 3: 6 * 4^3 = 384 quads -> 768 triangles.
    let tess = &decoded.ir().model.tessellations[0];
    assert_eq!(tess.mesh().triangle_count(), 768);
    assert_eq!(tess.texture_coordinates().len(), 1);
    assert_eq!(tess.triangle_groups().len(), 2);
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| FbxLossCode::NurbsSubdNotTransferred.matches(l)));
}
