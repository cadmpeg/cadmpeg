// SPDX-License-Identifier: Apache-2.0
//! Synthetic unit and boundary integration tests for [`FbxCodec`].

use std::io::{Cursor, Write};

use cadmpeg_core::decode::{
    DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, InspectOptions, WholeInput,
};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, Confidence, DecodeFailure, DecodeOptions};
use cadmpeg_ir::products::ProductDefinitionKind;
use cadmpeg_ir::tessellation::Meshed;
use cadmpeg_ir::ContainerKind;
use cadmpeg_test_support::detection::confidence;
use flate2::write::ZlibEncoder;
use flate2::Compression;

use crate::detect::FBX_BINARY_MAGIC;
use crate::loss::FbxLossCode;
use crate::FbxCodec;

// ---------------------------------------------------------------------------
// Synthetic FBX Binary Writer (test-only helper for v7400 32-bit & v7500 64-bit)
// ---------------------------------------------------------------------------

enum BinProp {
    Y(i16),
    C(u8),
    I(i32),
    F(f32),
    D(f64),
    L(i64),
    S(String),
    R(Vec<u8>),
    F32Arr { values: Vec<f32>, compress: bool },
    F64Arr { values: Vec<f64>, compress: bool },
    I32Arr { values: Vec<i32>, compress: bool },
    I64Arr { values: Vec<i64>, compress: bool },
    BoolArr { values: Vec<u8>, compress: bool },
    RawProp { code: u8, payload: Vec<u8> },
}

struct BinNode {
    name: String,
    props: Vec<BinProp>,
    children: Vec<BinNode>,
}

impl BinNode {
    fn new(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            props: Vec::new(),
            children: Vec::new(),
        }
    }

    fn prop(mut self, prop: BinProp) -> Self {
        self.props.push(prop);
        self
    }

    fn child(mut self, child: BinNode) -> Self {
        self.children.push(child);
        self
    }
}

fn encode_array_prop(out: &mut Vec<u8>, code: u8, count: u32, raw: &[u8], compress: bool) {
    out.push(code);
    out.extend_from_slice(&count.to_le_bytes());
    if compress {
        out.extend_from_slice(&1_u32.to_le_bytes());
        let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
        enc.write_all(raw).expect("zlib write");
        let compressed = enc.finish().expect("zlib finish");
        let comp_len = u32::try_from(compressed.len()).expect("len u32");
        out.extend_from_slice(&comp_len.to_le_bytes());
        out.extend_from_slice(&compressed);
    } else {
        out.extend_from_slice(&0_u32.to_le_bytes());
        let raw_len = u32::try_from(raw.len()).expect("len u32");
        out.extend_from_slice(&raw_len.to_le_bytes());
        out.extend_from_slice(raw);
    }
}

fn encode_prop(out: &mut Vec<u8>, prop: &BinProp) {
    match prop {
        BinProp::Y(v) => {
            out.push(b'Y');
            out.extend_from_slice(&v.to_le_bytes());
        }
        BinProp::C(v) => {
            out.push(b'C');
            out.push(*v);
        }
        BinProp::I(v) => {
            out.push(b'I');
            out.extend_from_slice(&v.to_le_bytes());
        }
        BinProp::F(v) => {
            out.push(b'F');
            out.extend_from_slice(&v.to_le_bytes());
        }
        BinProp::D(v) => {
            out.push(b'D');
            out.extend_from_slice(&v.to_le_bytes());
        }
        BinProp::L(v) => {
            out.push(b'L');
            out.extend_from_slice(&v.to_le_bytes());
        }
        BinProp::S(s) => {
            out.push(b'S');
            let len = u32::try_from(s.len()).expect("str len");
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(s.as_bytes());
        }
        BinProp::R(bytes) => {
            out.push(b'R');
            let len = u32::try_from(bytes.len()).expect("raw len");
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(bytes);
        }
        BinProp::F32Arr { values, compress } => {
            let mut raw = Vec::with_capacity(values.len() * 4);
            for v in values {
                raw.extend_from_slice(&v.to_le_bytes());
            }
            let count = u32::try_from(values.len()).expect("count");
            encode_array_prop(out, b'f', count, &raw, *compress);
        }
        BinProp::F64Arr { values, compress } => {
            let mut raw = Vec::with_capacity(values.len() * 8);
            for v in values {
                raw.extend_from_slice(&v.to_le_bytes());
            }
            let count = u32::try_from(values.len()).expect("count");
            encode_array_prop(out, b'd', count, &raw, *compress);
        }
        BinProp::I32Arr { values, compress } => {
            let mut raw = Vec::with_capacity(values.len() * 4);
            for v in values {
                raw.extend_from_slice(&v.to_le_bytes());
            }
            let count = u32::try_from(values.len()).expect("count");
            encode_array_prop(out, b'i', count, &raw, *compress);
        }
        BinProp::I64Arr { values, compress } => {
            let mut raw = Vec::with_capacity(values.len() * 8);
            for v in values {
                raw.extend_from_slice(&v.to_le_bytes());
            }
            let count = u32::try_from(values.len()).expect("count");
            encode_array_prop(out, b'l', count, &raw, *compress);
        }
        BinProp::BoolArr { values, compress } => {
            let count = u32::try_from(values.len()).expect("count");
            encode_array_prop(out, b'b', count, values, *compress);
        }
        BinProp::RawProp { code, payload } => {
            out.push(*code);
            out.extend_from_slice(payload);
        }
    }
}

fn write_bin_node(out: &mut Vec<u8>, node: &BinNode, is_64bit: bool) {
    let header_pos = out.len();
    let header_len = if is_64bit { 25 } else { 13 };
    out.resize(header_pos + header_len, 0);
    out.extend_from_slice(node.name.as_bytes());

    let props_start = out.len();
    for prop in &node.props {
        encode_prop(out, prop);
    }
    let props_len = out.len() - props_start;

    if !node.children.is_empty() {
        for child in &node.children {
            write_bin_node(out, child, is_64bit);
        }
        // Null-record sentinel terminating child list.
        out.resize(out.len() + header_len, 0);
    }

    let end_offset = out.len();
    let name_len = u8::try_from(node.name.len()).expect("name len u8");
    if is_64bit {
        let end_u64 = u64::try_from(end_offset).expect("end u64");
        let num_u64 = u64::try_from(node.props.len()).expect("num u64");
        let len_u64 = u64::try_from(props_len).expect("len u64");
        out[header_pos..header_pos + 8].copy_from_slice(&end_u64.to_le_bytes());
        out[header_pos + 8..header_pos + 16].copy_from_slice(&num_u64.to_le_bytes());
        out[header_pos + 16..header_pos + 24].copy_from_slice(&len_u64.to_le_bytes());
        out[header_pos + 24] = name_len;
    } else {
        let end_u32 = u32::try_from(end_offset).expect("end u32");
        let num_u32 = u32::try_from(node.props.len()).expect("num u32");
        let len_u32 = u32::try_from(props_len).expect("len u32");
        out[header_pos..header_pos + 4].copy_from_slice(&end_u32.to_le_bytes());
        out[header_pos + 4..header_pos + 8].copy_from_slice(&num_u32.to_le_bytes());
        out[header_pos + 8..header_pos + 12].copy_from_slice(&len_u32.to_le_bytes());
        out[header_pos + 12] = name_len;
    }
}

fn build_fbx_binary(version: u32, nodes: &[BinNode]) -> Vec<u8> {
    let is_64bit = version >= 7_500;
    let mut out = Vec::new();
    out.extend_from_slice(FBX_BINARY_MAGIC);
    out.extend_from_slice(&version.to_le_bytes());
    for node in nodes {
        write_bin_node(&mut out, node, is_64bit);
    }
    let sentinel_len = if is_64bit { 25 } else { 13 };
    out.resize(out.len() + sentinel_len, 0);
    out
}

fn p70_f64(name: &str, value: f64) -> BinNode {
    BinNode::new("P")
        .prop(BinProp::S(name.to_owned()))
        .prop(BinProp::S("double".to_owned()))
        .prop(BinProp::S("Number".to_owned()))
        .prop(BinProp::S(String::new()))
        .prop(BinProp::D(value))
}

fn p70_i32(name: &str, value: i32) -> BinNode {
    BinNode::new("P")
        .prop(BinProp::S(name.to_owned()))
        .prop(BinProp::S("int".to_owned()))
        .prop(BinProp::S("Integer".to_owned()))
        .prop(BinProp::S(String::new()))
        .prop(BinProp::I(value))
}

fn p70_vec3(name: &str, v: [f64; 3]) -> BinNode {
    BinNode::new("P")
        .prop(BinProp::S(name.to_owned()))
        .prop(BinProp::S(name.to_owned()))
        .prop(BinProp::S(String::new()))
        .prop(BinProp::S("A".to_owned()))
        .prop(BinProp::D(v[0]))
        .prop(BinProp::D(v[1]))
        .prop(BinProp::D(v[2]))
}

fn decode_default(bytes: &[u8]) -> cadmpeg_ir::codec::DecodeResult {
    FbxCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode succeeds")
}

fn decode_with_depth(bytes: &[u8], depth: DecodeDepth) -> cadmpeg_ir::codec::DecodeResult {
    let options = DecodeOptions {
        demand: depth.into(),
        ..DecodeOptions::default()
    };
    FbxCodec
        .decode(&mut Cursor::new(bytes), &options)
        .expect("decode succeeds")
}

fn detect_whole(bytes: &[u8]) -> Confidence {
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::default()).expect("root");
    let whole = WholeInput::of_source(root, &mut Cursor::new(bytes))
        .expect("length")
        .expect("whole input");
    let result = FbxCodec.detect_whole(&ctx, whole).expect("detect_whole");
    ctx.finish_session().expect("session");
    result
}

fn assert_cadir_valid(ir: &cadmpeg_ir::CadIr) {
    let report = cadmpeg_check::validate::validate_neutral(ir).expect("validate_neutral");
    assert!(report.is_ok(), "CADIR validation failed: {report:#?}");
}

const FBX_ASCII_SAMPLE: &[u8] = br#"; FBX 7.4.0 project file
; Synthetic cadmpeg ASCII FBX test fixture
FBXHeaderExtension:  {
	FBXHeaderVersion: 1003
	FBXVersion: 7400
	CreationTimeStamp:  {
		Version: 1000
		Year: 2026
		Month: 6
		Day: 15
		Hour: 12
		Minute: 30
		Second: 45
		Millisecond: 0
	}
	Creator: "cadmpeg synthetic ASCII fixture"
}
GlobalSettings:  {
	Version: 1000
	Properties70:  {
		P: "UpAxis", "int", "Integer", "",2
		P: "UpAxisSign", "int", "Integer", "",1
		P: "FrontAxis", "int", "Integer", "",1
		P: "FrontAxisSign", "int", "Integer", "",-1
		P: "CoordAxis", "int", "Integer", "",0
		P: "CoordAxisSign", "int", "Integer", "",1
		P: "UnitScaleFactor", "double", "Number", "",0.1
	}
}
Objects:  {
	Geometry: 1001, "Geometry::QuadAndTri", "Mesh" {
		Vertices: *15 {
			a: 0,0,0, 10,0,0, 10,10,0,
			0,10,0, 5,5,10
		}
		PolygonVertexIndex: *7 {
			a: 0,1,2,-4, 0,1,-5
		}
	}
	Model: 2001, "Model::RootAssembly", "Null" {
		Properties70:  {
			P: "Lcl Translation", "Lcl Translation", "", "A", 100, 0, 0
		}
	}
	Model: 2002, "Model::PartA", "Mesh" {
		Properties70:  {
			P: "Lcl Translation", "Lcl Translation", "", "A", 0, 20, 0
			P: "Lcl Rotation", "Lcl Rotation", "", "A", 0, 0, 90
			P: "Lcl Scaling", "Lcl Scaling", "", "A", 2, 2, 2
			P: "RotationOrder", "enum", "", "", 0
		}
	}
	Model: 2003, "Model::PartB", "Mesh" {
		Properties70:  {
			P: "Lcl Translation", "Lcl Translation", "", "A", 50, 0, 0
		}
	}
	Material: 3001, "Material::Steel", "" {
	}
}
Connections:  {
	C: "OO",2001,0
	C: "OO",2002,2001
	C: "OO",2003,2001
	C: "OO",1001,2002
	C: "OO",1001,2003
}
"#;

#[test]
fn detects_binary_and_ascii_and_rejects_unrelated_formats() {
    let bin74 = build_fbx_binary(7400, &[BinNode::new("FBXHeaderExtension")]);
    let bin75 = build_fbx_binary(7500, &[BinNode::new("FBXHeaderExtension")]);

    assert_eq!(confidence(&FbxCodec, &bin74), Confidence::High);
    assert_eq!(detect_whole(&bin74), Confidence::High);
    assert_eq!(confidence(&FbxCodec, &bin75), Confidence::High);
    assert_eq!(detect_whole(&bin75), Confidence::High);
    assert_eq!(confidence(&FbxCodec, FBX_ASCII_SAMPLE), Confidence::High);
    assert_eq!(detect_whole(FBX_ASCII_SAMPLE), Confidence::High);

    let foreign: &[(&str, &[u8])] = &[
        ("empty", b""),
        ("truncated-magic", b"Kaydara FBX Binary  "),
        ("xml", b"<?xml version=\"1.0\"?><Objects><Geometry/></Objects>"),
        ("json", b"{\"FBXHeaderExtension\": {}, \"Objects\": {}}"),
        (
            "step",
            b"ISO-10303-21;\nHEADER;\nFILE_SCHEMA(('AP214'));\nENDSEC;\nDATA;\nENDSEC;\nEND-ISO-10303-21;\n",
        ),
        (
            "usda",
            b"#usda 1.0\n(\n    metersPerUnit = 0.001\n)\ndef Xform \"Objects\" {}\n",
        ),
        ("obj", b"# Wavefront OBJ\nv 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n"),
        (
            "vda",
            b"H1      = HEADER / 1                                                    00000010\nVDA-FS 2.0                                                              00000020\nEND                                                                     00000030\n",
        ),
        ("random-text", b"Hello world\nObjects: not fbx\n"),
    ];
    for (name, bytes) in foreign {
        assert_eq!(
            confidence(&FbxCodec, bytes),
            Confidence::No,
            "false positive on {name}"
        );
        assert_eq!(
            detect_whole(bytes),
            Confidence::No,
            "whole false positive on {name}"
        );
        let inspect_err = FbxCodec
            .inspect(&mut Cursor::new(bytes), &InspectOptions::default())
            .expect_err("foreign inspect refuses");
        assert!(
            matches!(inspect_err, CodecError::WrongFormat(_)),
            "{name}: expected WrongFormat, got {inspect_err:?}"
        );
        let decode_err = FbxCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .expect_err("foreign decode refuses");
        assert!(
            matches!(decode_err, DecodeFailure::Codec(CodecError::WrongFormat(_))),
            "{name}: expected WrongFormat decode failure, got {decode_err:?}"
        );
    }
}

#[test]
fn decodes_binary_v7400_32bit_units_quad_triangulation_and_transform() {
    let header = BinNode::new("FBXHeaderExtension")
        .child(BinNode::new("FBXHeaderVersion").prop(BinProp::I(1003)))
        .child(BinNode::new("FBXVersion").prop(BinProp::I(7400)))
        .child(BinNode::new("Creator").prop(BinProp::S("cadmpeg binary 7400 test".to_owned())))
        .child(
            BinNode::new("CreationTimeStamp")
                .child(BinNode::new("Year").prop(BinProp::I(2026)))
                .child(BinNode::new("Month").prop(BinProp::I(4)))
                .child(BinNode::new("Day").prop(BinProp::I(10)))
                .child(BinNode::new("Hour").prop(BinProp::I(8)))
                .child(BinNode::new("Minute").prop(BinProp::I(15)))
                .child(BinNode::new("Second").prop(BinProp::I(0))),
        );

    let globals = BinNode::new("GlobalSettings").child(
        BinNode::new("Properties70")
            .child(p70_f64("UnitScaleFactor", 2.54)) // inches = 2.54 cm = 25.4 mm
            .child(p70_i32("UpAxis", 1))
            .child(p70_i32("UpAxisSign", 1))
            .child(p70_i32("FrontAxis", 2))
            .child(p70_i32("FrontAxisSign", 1))
            .child(p70_i32("CoordAxis", 0))
            .child(p70_i32("CoordAxisSign", 1)),
    );

    // 1 quad (0,1,2,3 -> -4) + 1 triangle (0,1,4 -> -5) = 3 triangles.
    let geom = BinNode::new("Geometry")
        .prop(BinProp::L(100))
        .prop(BinProp::S("Bracket\0\x01Geometry".to_owned()))
        .prop(BinProp::S("Mesh".to_owned()))
        .child(BinNode::new("Vertices").prop(BinProp::F64Arr {
            values: vec![
                0.0, 0.0, 0.0, // v0
                1.0, 0.0, 0.0, // v1 -> (25.4, 0, 0) mm
                1.0, 2.0, 0.0, // v2 -> (25.4, 50.8, 0) mm
                0.0, 2.0, 0.0, // v3 -> (0, 50.8, 0) mm
                0.5, 1.0, 1.0, // v4 -> (12.7, 25.4, 25.4) mm
            ],
            compress: false,
        }))
        .child(BinNode::new("PolygonVertexIndex").prop(BinProp::I32Arr {
            values: vec![0, 1, 2, -4, 0, 1, -5],
            compress: false,
        }));

    let model = BinNode::new("Model")
        .prop(BinProp::L(200))
        .prop(BinProp::S("BracketNode\0\x01Model".to_owned()))
        .prop(BinProp::S("Mesh".to_owned()))
        .child(
            BinNode::new("Properties70")
                .child(p70_vec3("Lcl Translation", [10.0, 0.0, 0.0]))
                .child(p70_vec3("Lcl Rotation", [0.0, 0.0, 90.0]))
                .child(p70_vec3("Lcl Scaling", [1.0, 1.0, 1.0]))
                .child(p70_i32("RotationOrder", 0)),
        );

    let objects = BinNode::new("Objects").child(geom).child(model);
    let conns = BinNode::new("Connections")
        .child(
            BinNode::new("C")
                .prop(BinProp::S("OO".to_owned()))
                .prop(BinProp::L(100))
                .prop(BinProp::L(200)),
        )
        .child(
            BinNode::new("C")
                .prop(BinProp::S("OO".to_owned()))
                .prop(BinProp::L(200))
                .prop(BinProp::L(0)),
        );

    let bytes = build_fbx_binary(7400, &[header, globals, objects, conns]);

    // Inspect check
    let summary = FbxCodec
        .inspect(&mut Cursor::new(&bytes), &InspectOptions::default())
        .expect("inspect");
    assert_eq!(summary.container_kind, ContainerKind::Binary);
    assert_eq!(
        summary
            .dialects()
            .expect("classified")
            .primary()
            .dialect()
            .as_str(),
        "fbx:binary-7100"
    );
    assert_eq!(summary.entries.len(), 4);

    // Container-only depth should report source holds Model without building tessellations
    let container_only = decode_with_depth(&bytes, DecodeDepth::Container);
    assert!(container_only.ir().model.tessellations.is_empty());
    assert!(container_only.ir().model.product_definitions.is_empty());

    // Full decode
    let decoded = decode_default(&bytes);
    let ir = decoded.ir();
    assert_cadir_valid(ir);
    assert!(
        decoded.report().losses.is_empty(),
        "unexpected losses: {:?}",
        decoded.report().losses
    );

    let source = ir.source.as_ref().expect("source meta");
    assert_eq!(
        source
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "fbx:binary-7100"
    );
    assert_eq!(
        source.attributes.get("fbx.creator").map(String::as_str),
        Some("cadmpeg binary 7400 test")
    );
    assert_eq!(
        source
            .attributes
            .get("fbx.creation_time")
            .map(String::as_str),
        Some("2026-04-10T08:15:00")
    );
    assert_eq!(
        source.attributes.get("fbx.up_axis").map(String::as_str),
        Some("+Y")
    );

    assert_eq!(ir.model.product_definitions.len(), 2); // root + BracketNode
    assert_eq!(ir.model.occurrences.len(), 1);
    let occ = &ir.model.occurrences[0];
    assert_eq!(occ.name.as_deref(), Some("BracketNode"));
    let xform = occ.transform.expect("transform present");
    let rows = xform.affine_rows();
    // 90 deg around Z: (1, 0, 0) -> (0, 1, 0), translation X = 10 inches = 254.0 mm
    assert!(rows[0][0].abs() < 1e-12);
    assert!((rows[0][1] + 1.0).abs() < 1e-12);
    assert!((rows[1][0] - 1.0).abs() < 1e-12);
    assert!((rows[0][3] - 254.0).abs() < 1e-9);

    assert_eq!(ir.model.tessellations.len(), 1);
    let tess = &ir.model.tessellations[0];
    assert_eq!(tess.mesh().vertex_count(), 5);
    assert_eq!(tess.mesh().triangle_count(), 3);
    let tris = tess.mesh().triangles();
    assert_eq!(tris, vec![[0, 1, 2], [0, 2, 3], [0, 1, 4]]);
    let verts = tess.mesh().vertices();
    assert!((verts[1].get().x - 25.4).abs() < 1e-9);
    assert!((verts[2].get().y - 50.8).abs() < 1e-9);
    assert!((verts[4].get().z - 25.4).abs() < 1e-9);
}

#[test]
fn decodes_binary_v7500_64bit_zlib_arrays_hierarchy_and_typed_losses() {
    let header = BinNode::new("FBXHeaderExtension")
        .child(BinNode::new("FBXVersion").prop(BinProp::I(7500)))
        // Exercise every primitive and array type (Y, C, I, F, D, L, S, R, f, l, b).
        .child(
            BinNode::new("PrimitiveExercise")
                .prop(BinProp::Y(-12))
                .prop(BinProp::C(1))
                .prop(BinProp::I(42))
                .prop(BinProp::F(1.5))
                .prop(BinProp::D(2.25))
                .prop(BinProp::L(9_000_000_000))
                .prop(BinProp::S("text".to_owned()))
                .prop(BinProp::R(vec![0xDE, 0xAD, 0xBE, 0xEF]))
                .prop(BinProp::F32Arr {
                    values: vec![1.0, 2.0, 3.0],
                    compress: true,
                })
                .prop(BinProp::I64Arr {
                    values: vec![10, 20],
                    compress: true,
                })
                .prop(BinProp::BoolArr {
                    values: vec![1, 0, 1],
                    compress: true,
                }),
        );

    let globals = BinNode::new("GlobalSettings")
        .child(BinNode::new("Properties70").child(p70_f64("UnitScaleFactor", 100.0))); // meters = 100 cm = 1000 mm

    let geom = BinNode::new("Geometry")
        .prop(BinProp::L(1000))
        .prop(BinProp::S("ZlibTri\0\x01Geometry".to_owned()))
        .prop(BinProp::S("Mesh".to_owned()))
        .child(BinNode::new("Vertices").prop(BinProp::F64Arr {
            values: vec![0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
            compress: true,
        }))
        .child(BinNode::new("PolygonVertexIndex").prop(BinProp::I32Arr {
            values: vec![0, 1, -3],
            compress: true,
        }));

    let nurbs = BinNode::new("Geometry")
        .prop(BinProp::L(1001))
        .prop(BinProp::S("Spline\0\x01Geometry".to_owned()))
        .prop(BinProp::S("NurbsSurface".to_owned()));

    let parent_model = BinNode::new("Model")
        .prop(BinProp::L(2000))
        .prop(BinProp::S("Assembly\0\x01Model".to_owned()))
        .prop(BinProp::S("Null".to_owned()));

    let child_model = BinNode::new("Model")
        .prop(BinProp::L(2001))
        .prop(BinProp::S("ChildPart\0\x01Model".to_owned()))
        .prop(BinProp::S("Mesh".to_owned()))
        .child(
            BinNode::new("Properties70")
                .child(p70_vec3("Lcl Translation", [0.0, 0.0, 2.0]))
                .child(p70_i32("RotationOrder", 5)), // ZYX
        );

    let light = BinNode::new("Model")
        .prop(BinProp::L(2002))
        .prop(BinProp::S("KeyLight\0\x01Model".to_owned()))
        .prop(BinProp::S("Light".to_owned()));

    let material = BinNode::new("Material")
        .prop(BinProp::L(3000))
        .prop(BinProp::S("Mat\0\x01Material".to_owned()));
    let deformer = BinNode::new("Deformer")
        .prop(BinProp::L(4000))
        .prop(BinProp::S("Skin\0\x01Deformer".to_owned()));
    let anim = BinNode::new("AnimationStack")
        .prop(BinProp::L(5000))
        .prop(BinProp::S("Take001\0\x01AnimStack".to_owned()));

    let objects = BinNode::new("Objects")
        .child(geom)
        .child(nurbs)
        .child(parent_model)
        .child(child_model)
        .child(light)
        .child(material)
        .child(deformer)
        .child(anim);

    let conns = BinNode::new("Connections")
        .child(
            BinNode::new("C")
                .prop(BinProp::S("OO".to_owned()))
                .prop(BinProp::L(2000))
                .prop(BinProp::L(0)),
        )
        .child(
            BinNode::new("C")
                .prop(BinProp::S("OO".to_owned()))
                .prop(BinProp::L(2001))
                .prop(BinProp::L(2000)),
        )
        .child(
            BinNode::new("C")
                .prop(BinProp::S("OO".to_owned()))
                .prop(BinProp::L(1000))
                .prop(BinProp::L(2001)),
        );

    let bytes = build_fbx_binary(7500, &[header, globals, objects, conns]);
    let decoded = decode_default(&bytes);
    let ir = decoded.ir();
    assert_cadir_valid(ir);

    let source = ir.source.as_ref().expect("source");
    assert_eq!(
        source
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "fbx:binary-7500"
    );

    // 3 ProductDefinitions: root, Assembly, ChildPart
    assert_eq!(ir.model.product_definitions.len(), 3);
    assert_eq!(ir.model.occurrences.len(), 2);
    assert_eq!(ir.model.tessellations.len(), 1);
    let verts = ir.model.tessellations[0].mesh().vertices();
    // 1.0 m -> 1000.0 mm
    assert!((verts[1].get().x - 1000.0).abs() < 1e-9);
    // Child translation Z = 2.0 m -> 2000.0 mm
    let child_occ = ir
        .model
        .occurrences
        .iter()
        .find(|o| o.name.as_deref() == Some("ChildPart"))
        .expect("child occ");
    assert!((child_occ.transform.expect("xform").affine_rows()[2][3] - 2000.0).abs() < 1e-9);

    // Every unlowered domain emits its explicit typed fbx/* loss; the bare
    // Material lowers cleanly into a CADIR Appearance.
    assert_eq!(ir.model.appearances.len(), 1);
    assert_eq!(ir.model.appearances[0].name.as_deref(), Some("Mat"));
    let losses = &decoded.report().losses;
    assert!(losses
        .iter()
        .any(|l| FbxLossCode::NurbsSubdNotTransferred.matches(l)));
    assert!(!losses
        .iter()
        .any(|l| FbxLossCode::MaterialTextureNotTransferred.matches(l)));
    assert!(losses
        .iter()
        .any(|l| FbxLossCode::DeformerNotTransferred.matches(l)));
    assert!(losses
        .iter()
        .any(|l| FbxLossCode::AnimationNotTransferred.matches(l)));
    assert!(losses
        .iter()
        .any(|l| FbxLossCode::LightCameraNotTransferred.matches(l)));
}

#[test]
fn decodes_ascii_fbx_with_instanced_geometry_and_hierarchy() {
    let summary = FbxCodec
        .inspect(
            &mut Cursor::new(FBX_ASCII_SAMPLE),
            &InspectOptions::default(),
        )
        .expect("inspect ascii");
    assert_eq!(summary.container_kind, ContainerKind::Flat);
    assert_eq!(
        summary
            .dialects()
            .expect("classified")
            .primary()
            .dialect()
            .as_str(),
        "fbx:ascii"
    );

    let decoded = decode_default(FBX_ASCII_SAMPLE);
    let ir = decoded.ir();
    assert_cadir_valid(ir);

    let source = ir.source.as_ref().expect("source");
    assert_eq!(
        source
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "fbx:ascii"
    );
    assert_eq!(
        source.attributes.get("fbx.up_axis").map(String::as_str),
        Some("+Z")
    );
    assert_eq!(
        source.attributes.get("fbx.front_axis").map(String::as_str),
        Some("-Y")
    );

    // Instanced geometry: root + RootAssembly + PartA + PartB + shared Geometry Part = 5 defs
    assert_eq!(ir.model.product_definitions.len(), 5);
    assert_eq!(ir.model.tessellations.len(), 1);
    let tess = &ir.model.tessellations[0];
    assert_eq!(tess.mesh().triangle_count(), 3);
    // UnitScaleFactor = 0.1 cm -> 1.0 mm, so vertex (10, 0, 0) stays (10.0, 0.0, 0.0) mm
    assert!((tess.mesh().vertices()[1].get().x - 10.0).abs() < 1e-9);
    assert!(matches!(tess.of, Meshed::Definition { .. }));

    let root_asm = ir
        .model
        .product_definitions
        .iter()
        .find(|d| d.source_name.as_deref() == Some("RootAssembly"))
        .expect("RootAssembly def");
    assert_eq!(root_asm.kind, Some(ProductDefinitionKind::Assembly));
    assert_eq!(root_asm.occurrences.len(), 2);

    assert_eq!(ir.model.appearances.len(), 1);
    assert_eq!(ir.model.appearances[0].name.as_deref(), Some("Steel"));
    assert!(
        decoded.report().losses.is_empty(),
        "unexpected losses: {:?}",
        decoded.report().losses
    );
}

#[test]
fn handles_malformed_corrupt_zlib_unknown_props_and_cycles_gracefully() {
    // 1. Corrupt zlib stream + unknown property type + unknown array encoding + invalid UnitScaleFactor
    let mut bad_zlib_payload = Vec::new();
    bad_zlib_payload.extend_from_slice(&9_u32.to_le_bytes()); // array_len = 9
    bad_zlib_payload.extend_from_slice(&1_u32.to_le_bytes()); // encoding = 1 (zlib)
    bad_zlib_payload.extend_from_slice(&4_u32.to_le_bytes()); // compressed_len = 4
    bad_zlib_payload.extend_from_slice(&[0x00, 0xFF, 0xAA, 0x55]); // garbage zlib

    let mut bad_enc_payload = Vec::new();
    bad_enc_payload.extend_from_slice(&3_u32.to_le_bytes());
    bad_enc_payload.extend_from_slice(&99_u32.to_le_bytes()); // unsupported encoding 99
    bad_enc_payload.extend_from_slice(&0_u32.to_le_bytes());

    let globals = BinNode::new("GlobalSettings")
        .child(BinNode::new("Properties70").child(p70_f64("UnitScaleFactor", -5.0)));

    let geom_bad = BinNode::new("Geometry")
        .prop(BinProp::L(10))
        .prop(BinProp::S("Corrupt\0\x01Geometry".to_owned()))
        .prop(BinProp::S("Mesh".to_owned()))
        .child(BinNode::new("Vertices").prop(BinProp::RawProp {
            code: b'd',
            payload: bad_zlib_payload,
        }))
        .child(BinNode::new("PolygonVertexIndex").prop(BinProp::RawProp {
            code: b'i',
            payload: bad_enc_payload,
        }));

    let geom_oob = BinNode::new("Geometry")
        .prop(BinProp::L(11))
        .prop(BinProp::S("OutOfBounds\0\x01Geometry".to_owned()))
        .prop(BinProp::S("Mesh".to_owned()))
        .child(BinNode::new("Vertices").prop(BinProp::F64Arr {
            values: vec![0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
            compress: false,
        }))
        .child(BinNode::new("PolygonVertexIndex").prop(BinProp::I32Arr {
            values: vec![0, 99, -3],
            compress: false,
        }));

    let unknown_prop_node = BinNode::new("UnknownPropTest").prop(BinProp::RawProp {
        code: b'Z',
        payload: vec![1, 2, 3, 4],
    });

    // Cyclic models A -> B -> A + unsupported rotation order 6
    let model_a = BinNode::new("Model")
        .prop(BinProp::L(20))
        .prop(BinProp::S("A\0\x01Model".to_owned()))
        .prop(BinProp::S("Null".to_owned()))
        .child(
            BinNode::new("Properties70")
                .child(p70_vec3("Lcl Rotation", [10.0, 20.0, 30.0]))
                .child(p70_i32("RotationOrder", 6)),
        );
    let model_b = BinNode::new("Model")
        .prop(BinProp::L(21))
        .prop(BinProp::S("B\0\x01Model".to_owned()))
        .prop(BinProp::S("Null".to_owned()));

    let bytes = build_fbx_binary(
        7400,
        &[
            globals,
            unknown_prop_node,
            BinNode::new("Objects")
                .child(geom_bad)
                .child(geom_oob)
                .child(model_a)
                .child(model_b),
            BinNode::new("Connections")
                .child(
                    BinNode::new("C")
                        .prop(BinProp::S("OO".to_owned()))
                        .prop(BinProp::L(20))
                        .prop(BinProp::L(21)),
                )
                .child(
                    BinNode::new("C")
                        .prop(BinProp::S("OO".to_owned()))
                        .prop(BinProp::L(21))
                        .prop(BinProp::L(20)),
                ),
        ],
    );

    let decoded = decode_default(&bytes);
    assert_cadir_valid(decoded.ir());
    let losses = &decoded.report().losses;
    assert!(losses.iter().any(|l| FbxLossCode::UnitsInvalid.matches(l)));
    assert!(losses
        .iter()
        .any(|l| FbxLossCode::ArrayDecompressionFailed.matches(l)));
    assert!(losses
        .iter()
        .any(|l| FbxLossCode::UnknownPropertyEncoding.matches(l)));
    assert!(losses
        .iter()
        .any(|l| FbxLossCode::UnknownPropertyType.matches(l)));
    assert!(losses
        .iter()
        .any(|l| FbxLossCode::GeometryInvalid.matches(l)));
    assert!(losses
        .iter()
        .any(|l| FbxLossCode::RotationOrderUnsupported.matches(l)));

    // 2. Truncated binary file right after header + partial node
    let truncated = &bytes[..35];
    let trunc_decoded = decode_default(truncated);
    assert_cadir_valid(trunc_decoded.ir());
    assert!(trunc_decoded
        .report()
        .losses
        .iter()
        .any(|l| FbxLossCode::SyntaxNoncanonical.matches(l)));

    // 3. Unclosed ASCII block
    let unclosed_ascii = b"; FBX 7.4.0 project file\nFBXHeaderExtension: {\n\tFBXVersion: 7400\n";
    let asc_decoded = decode_default(unclosed_ascii);
    assert_cadir_valid(asc_decoded.ir());
    assert!(asc_decoded
        .report()
        .losses
        .iter()
        .any(|l| FbxLossCode::SyntaxNoncanonical.matches(l)));
}

#[test]
fn unreadable_transform_and_material_color_properties_are_reported() {
    let fbx = br#"; FBX 7.4.0 project file
FBXHeaderExtension:  {
	FBXHeaderVersion: 1003
	FBXVersion: 7400
}
Objects:  {
	Model: 10, "Model::Arm", "Mesh" {
		Properties70:  {
			P: "Lcl Translation", "Lcl Translation", "", "A",1.0,2.0
		}
	}
	Material: 20, "Material::Paint", "" {
		Properties70:  {
			P: "DiffuseColor", "Color", "", "A","red"
		}
	}
}
"#;
    let decoded = decode_default(fbx);
    let losses = &decoded.report().losses;
    assert!(
        losses.iter().any(|l| {
            FbxLossCode::TransformInvalid.matches(l)
                && l.message.contains("Arm")
                && l.message.contains("Lcl Translation")
        }),
        "{losses:?}"
    );
    assert!(
        losses.iter().any(|l| {
            FbxLossCode::MaterialPropertyInvalid.matches(l)
                && l.message.contains("Paint")
                && l.message.contains("DiffuseColor")
        }),
        "{losses:?}"
    );
}

#[test]
fn unreadable_rotation_camera_texture_scalar_and_clamped_colors_are_reported() {
    let fbx = br#"; FBX 7.4.0 project file
FBXHeaderExtension:  {
	FBXHeaderVersion: 1003
	FBXVersion: 7400
}
Objects:  {
	Model: 10, "Model::Arm", "Mesh" {
		Properties70:  {
			P: "RotationOrder", "enum", "", "", "bad"
			P: "Lcl Scaling", "Lcl Scaling", "", "A",1.0,nan,1.0
		}
	}
	Material: 20, "Material::Paint", "" {
		Properties70:  {
			P: "BaseColor", "Color", "", "A",1.5,0.0,0.0
			P: "Roughness", "Number", "", "A","rough"
			P: "Opacity", "Number", "", "A",-0.4
		}
	}
	Texture: 30, "Texture::Tex", "" {
		Properties70:  {
			P: "Translation", "Vector3D", "Vector", "", "oops"
		}
	}
	NodeAttribute: 40, "NodeAttribute::Cam", "Camera" {
		Properties70:  {
			P: "Position", "Vector3D", "Vector", "", 1.0, 2.0
		}
	}
}
"#;
    let decoded = decode_default(fbx);
    let losses = &decoded.report().losses;
    assert!(
        losses.iter().any(
            |l| FbxLossCode::TransformInvalid.matches(l) && l.message.contains("RotationOrder")
        ),
        "{losses:?}"
    );
    assert!(
        losses
            .iter()
            .any(|l| FbxLossCode::TransformInvalid.matches(l) && l.message.contains("Lcl Scaling")),
        "{losses:?}"
    );
    assert!(
        losses
            .iter()
            .any(|l| FbxLossCode::TransformInvalid.matches(l)
                && l.message.contains("Cam")
                && l.message.contains("Position")),
        "{losses:?}"
    );
    assert!(
        losses
            .iter()
            .any(|l| FbxLossCode::MaterialPropertyInvalid.matches(l)
                && l.message.contains("Roughness")),
        "{losses:?}"
    );
    assert!(
        losses
            .iter()
            .any(|l| FbxLossCode::MaterialPropertyInvalid.matches(l)
                && l.message.contains("Opacity")),
        "{losses:?}"
    );
    assert!(
        losses
            .iter()
            .any(|l| FbxLossCode::MaterialPropertyInvalid.matches(l)
                && l.message.contains("base colour")),
        "{losses:?}"
    );
    assert!(
        losses
            .iter()
            .any(|l| FbxLossCode::MaterialPropertyInvalid.matches(l)
                && l.message.contains("Tex")
                && l.message.contains("Translation")),
        "{losses:?}"
    );
}

#[test]
fn absent_empty_and_near_unit_fbx_properties_stay_silent() {
    let fbx = br#"; FBX 7.4.0 project file
FBXHeaderExtension:  {
	FBXHeaderVersion: 1003
	FBXVersion: 7400
}
Objects:  {
	Model: 10, "Model::Plain", "Mesh" {
		Properties70:  {
			P: "RotationOrder", "enum", "", "", ""
		}
	}
	Material: 20, "Material::PlainMat", "" {
		Properties70:  {
			P: "BaseColor", "Color", "", "A",1.0000001,0.5,-0.0000001
			P: "Roughness", "Number", "", "A",""
			P: "Opacity", "Number", "", "A",1.0
		}
	}
}
"#;
    let decoded = decode_default(fbx);
    let losses = &decoded.report().losses;
    assert!(
        !losses
            .iter()
            .any(|l| FbxLossCode::TransformInvalid.matches(l)),
        "{losses:?}"
    );
    assert!(
        !losses
            .iter()
            .any(|l| FbxLossCode::MaterialPropertyInvalid.matches(l)),
        "{losses:?}"
    );
}

#[test]
fn isolates_part_limit_on_zlib_array_and_propagates_session_limit() {
    use cadmpeg_core::decode::LimitScope;
    use cadmpeg_ir::unknown::part::Cause;

    let mesh_zlib = BinNode::new("Geometry")
        .prop(BinProp::L(101))
        .prop(BinProp::S("ZlibMesh\0\x01Geometry".to_owned()))
        .prop(BinProp::S("Mesh".to_owned()))
        .child(BinNode::new("Vertices").prop(BinProp::F64Arr {
            values: vec![0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
            compress: true,
        }))
        .child(BinNode::new("PolygonVertexIndex").prop(BinProp::I32Arr {
            values: vec![0, 1, !2],
            compress: false,
        }));
    let mesh_ok = BinNode::new("Geometry")
        .prop(BinProp::L(102))
        .prop(BinProp::S("PlainMesh\0\x01Geometry".to_owned()))
        .prop(BinProp::S("Mesh".to_owned()))
        .child(BinNode::new("Vertices").prop(BinProp::F64Arr {
            values: vec![0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 2.0, 0.0],
            compress: false,
        }))
        .child(BinNode::new("PolygonVertexIndex").prop(BinProp::I32Arr {
            values: vec![0, 1, !2],
            compress: false,
        }));
    let bytes = build_fbx_binary(
        7400,
        &[BinNode::new("Objects").child(mesh_zlib).child(mesh_ok)],
    );

    // Tight per-expand ceiling isolates only the zlib array while decoding the second mesh.
    let mut part_opts = DecodeOptions::default();
    part_opts.policy.limits.max_decompressed_bytes_per_expand = 32;
    let decoded = FbxCodec
        .decode(&mut Cursor::new(&bytes), &part_opts)
        .expect("zlib per-expand cap must not abort file");
    assert_cadir_valid(decoded.ir());
    assert_eq!(decoded.ir().model.tessellations.len(), 1);
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| l.code == Cause::Undecoded.kind()));

    // Session-scoped limit propagates cleanly.
    let mut session_opts = DecodeOptions::default();
    session_opts.policy.limits.max_entities = 0;
    let err = FbxCodec
        .decode(&mut Cursor::new(&bytes), &session_opts)
        .expect_err("max_entities=0 must refuse");
    assert!(matches!(
        err,
        DecodeFailure::Codec(CodecError::ResourceLimit(limit))
            if limit.scope == LimitScope::Session
    ));
}

#[test]
fn survives_truncated_binary_huge_array_count_and_lossy_ascii_utf8() {
    let mut huge_arr = Vec::new();
    huge_arr.extend_from_slice(&u32::MAX.to_le_bytes()); // declared array_len = u32::MAX
    huge_arr.extend_from_slice(&0_u32.to_le_bytes()); // uncompressed
    huge_arr.extend_from_slice(&4_u32.to_le_bytes()); // short payload
    huge_arr.extend_from_slice(&[1, 2, 3, 4]);

    let geom = BinNode::new("Geometry")
        .prop(BinProp::L(201))
        .prop(BinProp::S("Huge\0\x01Geometry".to_owned()))
        .prop(BinProp::S("Mesh".to_owned()))
        .child(BinNode::new("Vertices").prop(BinProp::RawProp {
            code: b'd',
            payload: huge_arr,
        }));
    let bytes = build_fbx_binary(7400, &[BinNode::new("Objects").child(geom)]);
    let decoded = decode_default(&bytes);
    assert_cadir_valid(decoded.ir());
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| FbxLossCode::ScanCapped.matches(l) || FbxLossCode::SyntaxNoncanonical.matches(l)));

    // Truncated slices never panic.
    let len = bytes.len();
    for cut in [0, 1, 16, 27, len / 2, len - 1] {
        drop(FbxCodec.inspect(&mut Cursor::new(&bytes[..cut]), &InspectOptions::default()));
        drop(FbxCodec.decode(&mut Cursor::new(&bytes[..cut]), &DecodeOptions::default()));
    }

    // Forced ASCII parse with invalid UTF-8 byte after valid section recovers nodes.
    let mut ascii =
        b"; FBX 7.4.0 project file\nFBXHeaderExtension: {\n\tFBXVersion: 7400\n}\n; bad ".to_vec();
    ascii.extend_from_slice(&[0xFF, 0xFE, b'\n']);
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, view) = DecodeContext::from_root_bytes(&ascii, &arena, &policy).expect("ctx");
    let doc = crate::ascii::parse(&ctx, view.window()).expect("lossy ascii parse");
    ctx.finish_session().expect("finish session");
    assert_eq!(doc.binary_version, Some(7400));
    assert!(doc
        .losses
        .iter()
        .any(|l| FbxLossCode::SyntaxNoncanonical.matches(l)));
}
