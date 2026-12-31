// SPDX-License-Identifier: Apache-2.0
//! Clean-room synthetic tests for Wave 301 FBX lowering (`FBX-01`, `FBX-02`, `FBX-04`).

use std::io::{Cursor, Write};

use cadmpeg_ir::appearance::{AppearanceTarget, TextureAssetId};
use cadmpeg_ir::assets::{AssetContent, PNG_MAGIC};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::tessellation::{ColorAddressing, TessellationMesh, TextureCoordinateAddressing};
use cadmpeg_ir::topology::BodyKind;
use flate2::write::ZlibEncoder;
use flate2::Compression;

use crate::detect::FBX_BINARY_MAGIC;
use crate::loss::FbxLossCode;
use crate::FbxCodec;

// Minimal binary FBX writer (kept local so every test file stays concise & independent).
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
    decoded
}

fn apply_affine(rows: [[f64; 4]; 3], p: [f64; 3]) -> [f64; 3] {
    [
        rows[0][0] * p[0] + rows[0][1] * p[1] + rows[0][2] * p[2] + rows[0][3],
        rows[1][0] * p[0] + rows[1][1] * p[1] + rows[1][2] * p[2] + rows[1][3],
        rows[2][0] * p[0] + rows[2][1] * p[1] + rows[2][2] * p[2] + rows[2][3],
    ]
}

fn approx(a: f64, b: f64, eps: f64) -> bool {
    (a - b).abs() <= eps
}

/// Minimal valid 1x1 RGBA PNG header + IHDR/IDAT/IEND magic fixture.
fn synthetic_png_bytes() -> Vec<u8> {
    let mut png = Vec::new();
    png.extend_from_slice(&PNG_MAGIC);
    // Minimal IHDR chunk (length 13, 1x1 RGBA 8-bit)
    png.extend_from_slice(&13_u32.to_be_bytes());
    png.extend_from_slice(b"IHDR");
    png.extend_from_slice(&1_u32.to_be_bytes());
    png.extend_from_slice(&1_u32.to_be_bytes());
    png.extend_from_slice(&[8, 6, 0, 0, 0]);
    png.extend_from_slice(&[0, 0, 0, 0]);
    // IEND chunk
    png.extend_from_slice(&0_u32.to_be_bytes());
    png.extend_from_slice(b"IEND");
    png.extend_from_slice(&[0xAE, 0x42, 0x60, 0x82]);
    png
}

#[test]
fn fbx01_full_pivot_chain_and_non_inherited_geometric_offset_binary_and_ascii() {
    // UnitScaleFactor = 0.1 cm -> 1.0 mm so FBX coordinates equal mm directly.
    // Parent transform:
    //   T = (10, 0, 0)
    //   Roff = (0, 5, 0)
    //   Rp = (2, 0, 0), LclRotation = (0, 0, 90)
    //   Soff = (0, 0, 3)
    //   Sp = (1, 0, 0), LclScaling = (2, 1, 1)
    // For point p = (3, 0, 0):
    //   Sp^-1 -> (2, 0, 0)
    //   S     -> (4, 0, 0)
    //   Sp    -> (5, 0, 0)
    //   Soff  -> (5, 0, 3)
    //   Rp^-1 -> (3, 0, 3)
    //   Rz(90)-> (0, 3, 3)
    //   Rp    -> (2, 3, 3)
    //   Roff  -> (2, 8, 3)
    //   T     -> (12, 8, 3)
    // Parent geometric offset: GT = (100, 0, 0), GR = (0, 0, 90).
    // Child local translation: (0, 0, 0) — MUST NOT inherit parent's GT/GR!
    let globals = Node::new("GlobalSettings")
        .child(Node::new("Properties70").child(p70_d("UnitScaleFactor", 0.1)));
    let geom = Node::new("Geometry")
        .prop(Prop::L(10))
        .prop(Prop::S("Tri\0\x01Geometry".to_owned()))
        .prop(Prop::S("Mesh".to_owned()))
        .child(Node::new("Vertices").prop(Prop::F64Arr {
            values: vec![0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
            compress: false,
        }))
        .child(Node::new("PolygonVertexIndex").prop(Prop::I32Arr {
            values: vec![0, 1, -3],
            compress: false,
        }));
    let parent = Node::new("Model")
        .prop(Prop::L(20))
        .prop(Prop::S("Parent\0\x01Model".to_owned()))
        .prop(Prop::S("Mesh".to_owned()))
        .child(
            Node::new("Properties70")
                .child(p70_v3("Lcl Translation", [10.0, 0.0, 0.0]))
                .child(p70_v3("RotationOffset", [0.0, 5.0, 0.0]))
                .child(p70_v3("RotationPivot", [2.0, 0.0, 0.0]))
                .child(p70_v3("Lcl Rotation", [0.0, 0.0, 90.0]))
                .child(p70_i("RotationOrder", 0))
                .child(p70_v3("ScalingOffset", [0.0, 0.0, 3.0]))
                .child(p70_v3("ScalingPivot", [1.0, 0.0, 0.0]))
                .child(p70_v3("Lcl Scaling", [2.0, 1.0, 1.0]))
                .child(p70_v3("GeometricTranslation", [100.0, 0.0, 0.0]))
                .child(p70_v3("GeometricRotation", [0.0, 0.0, 90.0])),
        );
    let child = Node::new("Model")
        .prop(Prop::L(30))
        .prop(Prop::S("Child\0\x01Model".to_owned()))
        .prop(Prop::S("Null".to_owned()))
        .child(Node::new("Properties70").child(p70_v3("Lcl Translation", [5.0, 0.0, 0.0])));
    let bytes = build_bin74(&[
        globals,
        Node::new("Objects").child(geom).child(parent).child(child),
        Node::new("Connections")
            .child(conn_oo(10, 20))
            .child(conn_oo(20, 0))
            .child(conn_oo(30, 20)),
    ]);

    let decoded = decode_checked(&bytes);
    assert!(decoded.report().losses.is_empty());
    let ir = decoded.ir();

    let parent_occ = ir
        .model
        .occurrences
        .iter()
        .find(|o| o.name.as_deref() == Some("Parent"))
        .expect("parent occ");
    let rows = parent_occ
        .transform
        .expect("parent transform")
        .affine_rows();
    let mapped = apply_affine(rows, [3.0, 0.0, 0.0]);
    assert!(approx(mapped[0], 12.0, 1e-9), "got {mapped:?}");
    assert!(approx(mapped[1], 8.0, 1e-9), "got {mapped:?}");
    assert!(approx(mapped[2], 3.0, 1e-9), "got {mapped:?}");

    // Child transform is strictly its own local translation (5, 0, 0), NOT offset by parent's GT/GR.
    let child_occ = ir
        .model
        .occurrences
        .iter()
        .find(|o| o.name.as_deref() == Some("Child"))
        .expect("child occ");
    let crows = child_occ.transform.expect("child transform").affine_rows();
    let cmapped = apply_affine(crows, [0.0, 0.0, 0.0]);
    assert!(approx(cmapped[0], 5.0, 1e-9), "got {cmapped:?}");
    assert!(approx(cmapped[1], 0.0, 1e-9), "got {cmapped:?}");
    assert!(approx(cmapped[2], 0.0, 1e-9), "got {cmapped:?}");

    // Parent's own mesh vertex (1, 0, 0) received GR=90deg Z + GT=(100,0,0) -> (100, 1, 0).
    let verts = ir.model.tessellations[0].mesh().vertices();
    assert!(approx(verts[1].get().x, 100.0, 1e-9));
    assert!(approx(verts[1].get().y, 1.0, 1e-9));
    assert!(approx(verts[1].get().z, 0.0, 1e-9));

    // Verify identical behavior in ASCII FBX.
    let ascii = br#"; FBX 7.4.0 project file
GlobalSettings: {
	Properties70: {
		P: "UnitScaleFactor", "double", "Number", "", 0.1
	}
}
Objects: {
	Geometry: 10, "Geometry::Tri", "Mesh" {
		Vertices: *9 { a: 0,0,0, 1,0,0, 0,1,0 }
		PolygonVertexIndex: *3 { a: 0,1,-3 }
	}
	Model: 20, "Model::Parent", "Mesh" {
		Properties70: {
			P: "Lcl Translation", "Lcl Translation", "", "A", 10, 0, 0
			P: "RotationOffset", "RotationOffset", "", "A", 0, 5, 0
			P: "RotationPivot", "RotationPivot", "", "A", 2, 0, 0
			P: "Lcl Rotation", "Lcl Rotation", "", "A", 0, 0, 90
			P: "ScalingOffset", "ScalingOffset", "", "A", 0, 0, 3
			P: "ScalingPivot", "ScalingPivot", "", "A", 1, 0, 0
			P: "Lcl Scaling", "Lcl Scaling", "", "A", 2, 1, 1
			P: "GeometricTranslation", "GeometricTranslation", "", "A", 100, 0, 0
			P: "GeometricRotation", "GeometricRotation", "", "A", 0, 0, 90
		}
	}
	Model: 30, "Model::Child", "Null" {
		Properties70: {
			P: "Lcl Translation", "Lcl Translation", "", "A", 5, 0, 0
		}
	}
}
Connections: {
	C: "OO", 10, 20
	C: "OO", 20, 0
	C: "OO", 30, 20
}
"#;
    let asc = decode_checked(ascii);
    assert!(asc.report().losses.is_empty());
    let ap = asc
        .ir()
        .model
        .occurrences
        .iter()
        .find(|o| o.name.as_deref() == Some("Parent"))
        .expect("ascii parent")
        .transform
        .expect("xform")
        .affine_rows();
    let am = apply_affine(ap, [3.0, 0.0, 0.0]);
    assert!(approx(am[0], 12.0, 1e-9) && approx(am[1], 8.0, 1e-9) && approx(am[2], 3.0, 1e-9));
    let av = asc.ir().model.tessellations[0].mesh().vertices();
    assert!(approx(av[1].get().x, 100.0, 1e-9) && approx(av[1].get().y, 1.0, 1e-9));
}

#[test]
fn fbx02_ngon_layers_materials_and_embedded_png_lower_cleanly() {
    let png = synthetic_png_bytes();

    // Quad (poly 0, corners 0..4: v0,v1,v2,v3) -> tris [v0,v1,v2], [v0,v2,v3]
    // Pentagon (poly 1, corners 4..9: v0,v3,v4,v5,v6) -> tris [v0,v3,v4], [v0,v4,v5], [v0,v5,v6]
    let geom = Node::new("Geometry")
        .prop(Prop::L(100))
        .prop(Prop::S("NGon\0\x01Geometry".to_owned()))
        .prop(Prop::S("Mesh".to_owned()))
        .child(Node::new("Vertices").prop(Prop::F64Arr {
            values: vec![
                0.0, 0.0, 0.0, // v0
                1.0, 0.0, 0.0, // v1
                1.0, 1.0, 0.0, // v2
                0.0, 1.0, 0.0, // v3
                -1.0, 1.5, 0.0, // v4
                -1.5, 0.5, 0.0, // v5
                -0.8, -0.5, 0.0, // v6
            ],
            compress: false,
        }))
        .child(Node::new("PolygonVertexIndex").prop(Prop::I32Arr {
            values: vec![0, 1, 2, -4, 0, 3, 4, 5, -7],
            compress: false,
        }))
        .child(
            Node::new("LayerElementNormal")
                .prop(Prop::I(0))
                .child(
                    Node::new("MappingInformationType").prop(Prop::S("ByPolygonVertex".to_owned())),
                )
                .child(
                    Node::new("ReferenceInformationType").prop(Prop::S("IndexToDirect".to_owned())),
                )
                .child(Node::new("Normals").prop(Prop::F64Arr {
                    values: vec![0.0, 0.0, 2.0, 0.0, 2.0, 0.0], // unnormalized on purpose
                    compress: false,
                }))
                .child(Node::new("NormalsIndex").prop(Prop::I32Arr {
                    values: vec![0, 0, 0, 0, 1, 1, 1, 1, 1],
                    compress: false,
                })),
        )
        .child(
            Node::new("LayerElementUV")
                .prop(Prop::I(0))
                .child(
                    Node::new("MappingInformationType").prop(Prop::S("ByPolygonVertex".to_owned())),
                )
                .child(
                    Node::new("ReferenceInformationType").prop(Prop::S("IndexToDirect".to_owned())),
                )
                .child(Node::new("UV").prop(Prop::F64Arr {
                    values: vec![
                        0.0, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0, 1.0, 0.2, 0.2, 0.8, 0.2, 0.9, 0.6, 0.5,
                        0.9, 0.1, 0.6,
                    ],
                    compress: false,
                }))
                .child(Node::new("UVIndex").prop(Prop::I32Arr {
                    values: vec![0, 1, 2, 3, 4, 5, 6, 7, 8],
                    compress: false,
                })),
        )
        .child(
            Node::new("LayerElementColor")
                .prop(Prop::I(0))
                .child(Node::new("MappingInformationType").prop(Prop::S("ByVertice".to_owned())))
                .child(Node::new("ReferenceInformationType").prop(Prop::S("Direct".to_owned())))
                .child(Node::new("Colors").prop(Prop::F64Arr {
                    values: vec![
                        1.0, 0.0, 0.0, 1.0, // v0
                        0.0, 1.0, 0.0, 1.0, // v1
                        0.0, 0.0, 1.0, 1.0, // v2
                        1.0, 1.0, 0.0, 1.0, // v3
                        1.0, 0.0, 1.0, 1.0, // v4
                        0.0, 1.0, 1.0, 1.0, // v5
                        1.0, 1.0, 1.0, 1.0, // v6
                    ],
                    compress: false,
                })),
        )
        .child(
            Node::new("LayerElementMaterial")
                .prop(Prop::I(0))
                .child(Node::new("MappingInformationType").prop(Prop::S("ByPolygon".to_owned())))
                .child(
                    Node::new("ReferenceInformationType").prop(Prop::S("IndexToDirect".to_owned())),
                )
                .child(Node::new("Materials").prop(Prop::I32Arr {
                    values: vec![0, 1],
                    compress: false,
                })),
        );

    let model = Node::new("Model")
        .prop(Prop::L(200))
        .prop(Prop::S("Panel\0\x01Model".to_owned()))
        .prop(Prop::S("Mesh".to_owned()));

    let mat0 = Node::new("Material")
        .prop(Prop::L(300))
        .prop(Prop::S("PaintedMetal\0\x01Material".to_owned()))
        .child(Node::new("ShadingModel").prop(Prop::S("Phong".to_owned())))
        .child(
            Node::new("Properties70")
                .child(p70_v3("DiffuseColor", [0.8, 0.2, 0.1]))
                .child(p70_d("DiffuseFactor", 1.0))
                .child(p70_v3("SpecularColor", [0.9, 0.9, 0.9]))
                .child(p70_d("ShininessExponent", 32.0))
                .child(p70_d("TransparencyFactor", 0.25)),
        );

    let mat1 = Node::new("Material")
        .prop(Prop::L(301))
        .prop(Prop::S("PbrSlate\0\x01Material".to_owned()))
        .child(
            Node::new("Properties70")
                .child(p70_v3("BaseColor", [0.2, 0.3, 0.4]))
                .child(p70_d("Metallic", 0.5))
                .child(p70_d("Roughness", 0.35)),
        );

    let tex = Node::new("Texture")
        .prop(Prop::L(400))
        .prop(Prop::S("AlbedoTex\0\x01Texture".to_owned()))
        .child(Node::new("RelativeFilename").prop(Prop::S("albedo.png".to_owned())));

    let video = Node::new("Video")
        .prop(Prop::L(500))
        .prop(Prop::S("AlbedoPng\0\x01Video".to_owned()))
        .child(Node::new("Filename").prop(Prop::S("albedo.png".to_owned())))
        .child(Node::new("Content").prop(Prop::R(png.clone())));

    let bytes = build_bin74(&[
        Node::new("Objects")
            .child(geom)
            .child(model)
            .child(mat0)
            .child(mat1)
            .child(tex)
            .child(video),
        Node::new("Connections")
            .child(conn_oo(100, 200))
            .child(conn_oo(200, 0))
            .child(conn_oo(300, 200))
            .child(conn_oo(301, 200))
            .child(conn_op(400, 300, "DiffuseColor"))
            .child(conn_oo(500, 400)),
    ]);

    let decoded = decode_checked(&bytes);
    assert!(
        decoded.report().losses.is_empty(),
        "unexpected losses: {:?}",
        decoded.report().losses
    );
    let ir = decoded.ir();
    assert_eq!(ir.model.tessellations.len(), 1);
    let tess = &ir.model.tessellations[0];
    assert_eq!(tess.triangle_count(), 5);

    // Corner normals preserved and unit-normalized: poly 0 -> +Z, poly 1 -> +Y.
    let TessellationMesh::CornerShadedList { triangles, .. } = tess.mesh() else {
        panic!("expected CornerShadedList");
    };
    assert!(approx(triangles[0].normals[0].get().z, 1.0, 1e-12));
    assert!(approx(triangles[1].normals[2].get().z, 1.0, 1e-12));
    assert!(approx(triangles[2].normals[0].get().y, 1.0, 1e-12));
    assert!(approx(triangles[4].normals[2].get().y, 1.0, 1e-12));

    // UV0 corner alignment across fan-triangulated pentagon (tri 4 = corners 4, 7, 8).
    let uv0 = &tess.texture_coordinates()[0];
    assert_eq!(uv0.name.as_str(), "uv0");
    assert_eq!(uv0.addressing, TextureCoordinateAddressing::Corner);
    assert_eq!(uv0.values.len(), 15);
    assert!(approx(uv0.values[12].get().u, 0.2, 1e-12));
    assert!(approx(uv0.values[13].get().u, 0.5, 1e-12));
    assert!(approx(uv0.values[14].get().u, 0.1, 1e-12));

    // Vertex colors lowered on all 7 vertices.
    let colors = tess.colors().expect("colors present");
    assert_eq!(colors.addressing, ColorAddressing::Vertex);
    assert_eq!(colors.values.len(), 7);
    assert!(approx(colors.values[0].r.get(), 1.0, 1e-12));
    assert!(approx(colors.values[1].g.get(), 1.0, 1e-12));

    // Two material triangle groups: mat-0 covers tris [0, 1], mat-1 covers tris [2, 3, 4].
    assert_eq!(tess.triangle_groups().len(), 2);
    assert_eq!(
        tess.triangle_groups()[0].source_id.as_deref(),
        Some("mat-0")
    );
    assert_eq!(tess.triangle_groups()[0].triangles, vec![0, 1]);
    assert_eq!(
        tess.triangle_groups()[1].source_id.as_deref(),
        Some("mat-1")
    );
    assert_eq!(tess.triangle_groups()[1].triangles, vec![2, 3, 4]);

    // Materials + embedded PNG asset + TextureRef + TriangleGroup bindings.
    assert_eq!(ir.model.appearances.len(), 2);
    assert_eq!(ir.model.assets.len(), 1);
    assert_eq!(
        ir.model.assets[0]
            .media_type
            .as_ref()
            .map(cadmpeg_core::text::NonBlankString::as_str),
        Some("image/png")
    );
    let AssetContent::Embedded { data } = &ir.model.assets[0].content else {
        panic!("expected embedded PNG asset");
    };
    assert_eq!(data.as_bytes(), png.as_slice());

    let app0 = ir
        .model
        .appearances
        .iter()
        .find(|a| a.name.as_deref() == Some("PaintedMetal"))
        .expect("app0");
    assert!(approx(app0.base_color.expect("bc").a.get(), 0.75, 1e-12));
    assert_eq!(app0.textures.len(), 1);
    assert_eq!(
        app0.textures[0].asset_guid,
        TextureAssetId::Asset(ir.model.assets[0].id.clone())
    );
    assert_eq!(
        app0.textures[0]
            .mapping
            .coordinates
            .as_ref()
            .map(cadmpeg_core::text::NonBlankString::as_str),
        Some("uv0")
    );
    assert_eq!(ir.model.appearance_bindings.len(), 2);
    assert!(matches!(
        &ir.model.appearance_bindings[0].target.entity,
        AppearanceTarget::TriangleGroup { .. }
    ));
}

#[test]
fn fbx04_nurbs_curve_and_surface_lower_cleanly_binary_and_ascii() {
    let globals = Node::new("GlobalSettings")
        .child(Node::new("Properties70").child(p70_d("UnitScaleFactor", 1.0))); // 1 cm = 10 mm

    let curve = Node::new("Geometry")
        .prop(Prop::L(10))
        .prop(Prop::S("ArcCurve\0\x01Geometry".to_owned()))
        .prop(Prop::S("NurbsCurve".to_owned()))
        .child(Node::new("Order").prop(Prop::I(3))) // degree 2
        .child(Node::new("Form").prop(Prop::S("Open".to_owned())))
        .child(Node::new("KnotVector").prop(Prop::F64Arr {
            values: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            compress: false,
        }))
        .child(Node::new("Points").prop(Prop::F64Arr {
            values: vec![
                1.0,
                0.0,
                0.0,
                1.0, // p0
                1.0,
                1.0,
                0.0,
                std::f64::consts::FRAC_1_SQRT_2, // p1 weighted
                0.0,
                1.0,
                0.0,
                1.0, // p2
            ],
            compress: false,
        }));

    // 3x2 grid in U-fastest order (v * nu + u) with nu=3, nv=2, order_u=3 (deg 2), order_v=2 (deg 1)
    let surface = Node::new("Geometry")
        .prop(Prop::L(11))
        .prop(Prop::S("PatchSurf\0\x01Geometry".to_owned()))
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
                // v = 0: u = 0, 1, 2
                0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.5, 1.0, 2.0, 0.0, 0.0, 1.0,
                // v = 1: u = 0, 1, 2
                0.0, 1.0, 0.0, 1.0, 1.0, 1.0, 0.5, 1.0, 2.0, 1.0, 0.0, 1.0,
            ],
            compress: false,
        }));

    let model = Node::new("Model")
        .prop(Prop::L(20))
        .prop(Prop::S("NurbsHolder\0\x01Model".to_owned()))
        .prop(Prop::S("Null".to_owned()));

    let bytes = build_bin74(&[
        globals,
        Node::new("Objects")
            .child(curve)
            .child(surface)
            .child(model),
        Node::new("Connections")
            .child(conn_oo(10, 20))
            .child(conn_oo(11, 20))
            .child(conn_oo(20, 0)),
    ]);

    let decoded = decode_checked(&bytes);
    assert!(
        decoded.report().losses.is_empty(),
        "unexpected losses: {:?}",
        decoded.report().losses
    );
    let ir = decoded.ir();
    assert_eq!(ir.geometry.bodies.len(), 2);
    assert!(ir.geometry.bodies.iter().any(|b| b.kind == BodyKind::Wire));
    assert!(ir.geometry.bodies.iter().any(|b| b.kind == BodyKind::Sheet));

    // Verify curve coordinates scaled from cm -> mm (1.0 -> 10.0 mm).
    let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nc)) = &ir.geometry.curves[0].geometry
    else {
        panic!("expected NURBS curve");
    };
    assert_eq!(nc.degree(), 2);
    assert!(approx(
        nc.pole_rows().point_at(0).expect("p0").get().x,
        10.0,
        1e-9
    ));

    // Verify surface grid transpose (nu=3, nv=2): grid[u=2][v=0] = (20, 0, 0) mm.
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(ns)) =
        &ir.geometry.surfaces[0].geometry
    else {
        panic!("expected NURBS surface");
    };
    assert_eq!(ns.u_degree(), 2);
    assert_eq!(ns.v_degree(), 1);
    let grid = ns.control_grid();
    assert_eq!(grid.len(), 3);
    assert_eq!(grid[0].len(), 2);
    assert!(approx(grid[2][0].get().x, 20.0, 1e-9));
    assert!(approx(grid[0][1].get().y, 10.0, 1e-9));

    // Also test ASCII FBX NurbsCurve & NurbsSurface.
    let ascii = br#"; FBX 7.4.0 project file
GlobalSettings: {
	Properties70: {
		P: "UnitScaleFactor", "double", "Number", "", 0.1
	}
}
Objects: {
	Geometry: 10, "Geometry::LineNurbs", "NurbsCurve" {
		Order: 2
		Form: "Open"
		KnotVector: *4 { a: 0, 0, 1, 1 }
		Points: *8 { a: 0,0,0,1, 5,0,0,1 }
	}
	Geometry: 11, "Geometry::QuadPatch", "NurbsSurface" {
		OrderU: 2
		OrderV: 2
		FormU: "Open"
		FormV: "Open"
		KnotVectorU: *4 { a: 0, 0, 1, 1 }
		KnotVectorV: *4 { a: 0, 0, 1, 1 }
		Points: *16 { a: 0,0,0,1, 4,0,0,1, 0,3,0,1, 4,3,0,1 }
	}
	Model: 20, "Model::Holder", "Null" {}
}
Connections: {
	C: "OO", 10, 20
	C: "OO", 11, 20
	C: "OO", 20, 0
}
"#;
    let asc = decode_checked(ascii);
    assert!(
        asc.report().losses.is_empty(),
        "unexpected ascii losses: {:?}",
        asc.report().losses
    );
    assert_eq!(asc.ir().geometry.bodies.len(), 2);
}

#[test]
fn honest_losses_for_external_texture_corrupt_png_and_unsupported_geometry() {
    let mat = Node::new("Material")
        .prop(Prop::L(1))
        .prop(Prop::S("Mat\0\x01Material".to_owned()));
    let tex_ext = Node::new("Texture")
        .prop(Prop::L(2))
        .prop(Prop::S("ExtTex\0\x01Texture".to_owned()))
        .child(Node::new("Filename").prop(Prop::S("missing.png".to_owned())));
    let tex_bad = Node::new("Texture")
        .prop(Prop::L(3))
        .prop(Prop::S("BadTex\0\x01Texture".to_owned()));
    let vid_bad = Node::new("Video")
        .prop(Prop::L(4))
        .prop(Prop::S("BadPng\0\x01Video".to_owned()))
        .child(Node::new("Content").prop(Prop::R(b"NOT_A_PNG".to_vec())));
    let subdiv = Node::new("Geometry")
        .prop(Prop::L(5))
        .prop(Prop::S("Sub\0\x01Geometry".to_owned()))
        .prop(Prop::S("SubDiv".to_owned()));
    let trim = Node::new("Geometry")
        .prop(Prop::L(6))
        .prop(Prop::S("Trim\0\x01Geometry".to_owned()))
        .prop(Prop::S("TrimNurbsSurface".to_owned()));
    let periodic = Node::new("Geometry")
        .prop(Prop::L(7))
        .prop(Prop::S("Per\0\x01Geometry".to_owned()))
        .prop(Prop::S("NurbsCurve".to_owned()))
        .child(Node::new("Order").prop(Prop::I(3)))
        .child(Node::new("Form").prop(Prop::S("Periodic".to_owned())))
        .child(Node::new("KnotVector").prop(Prop::F64Arr {
            values: vec![0.0, 1.0, 2.0, 3.0, 4.0, 5.0],
            compress: false,
        }))
        .child(Node::new("Points").prop(Prop::F64Arr {
            values: vec![0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0, 1.0, 1.0, 0.0, 1.0],
            compress: false,
        }));

    let bytes = build_bin74(&[
        Node::new("Objects")
            .child(mat)
            .child(tex_ext)
            .child(tex_bad)
            .child(vid_bad)
            .child(subdiv)
            .child(trim)
            .child(periodic),
        Node::new("Connections")
            .child(conn_op(2, 1, "DiffuseColor"))
            .child(conn_op(3, 1, "NormalMap"))
            .child(conn_oo(4, 3)),
    ]);

    let decoded = decode_checked(&bytes);
    let losses = &decoded.report().losses;
    assert!(
        losses
            .iter()
            .any(|l| FbxLossCode::MaterialTextureNotTransferred.matches(l)),
        "expected MaterialTextureNotTransferred, got {losses:?}"
    );
    assert!(
        losses
            .iter()
            .any(|l| FbxLossCode::NurbsSubdNotTransferred.matches(l)),
        "expected NurbsSubdNotTransferred, got {losses:?}"
    );
    assert!(decoded.ir().model.assets.is_empty());
}
