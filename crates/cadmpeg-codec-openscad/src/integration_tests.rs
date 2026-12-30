// SPDX-License-Identifier: Apache-2.0
//! Integration tests for the `OpenSCAD` (`.csg`, `.scad`) codec facade.

use std::io::Cursor;

use cadmpeg_check::validate::validate_neutral;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, InspectOptions};
use cadmpeg_core::CodecError;
use cadmpeg_ir::assets::AssetContent;
use cadmpeg_ir::codec::{Codec, Confidence, DecodeOptions};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::swept::PrimitiveShape;
use cadmpeg_ir::design::options::BooleanOp;
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::tessellation::Meshed;

use crate::loss::OpenScadLossCode;
use crate::test_support;
use crate::OpenScadCodec;

fn assert_neutral_valid(ir: &cadmpeg_ir::CadIr) {
    let report = validate_neutral(ir).expect("validate_neutral");
    let errors: Vec<_> = report
        .findings
        .iter()
        .filter(|f| f.severity == cadmpeg_ir::report::Severity::Error)
        .collect();
    assert!(
        errors.is_empty(),
        "expected valid neutral CADIR, got validation errors: {errors:#?}"
    );
}

#[test]
fn detects_csg_and_scad_and_rejects_unrelated_formats() {
    let codec = OpenScadCodec;
    let arena = DecodeArena::new();

    for bytes in [
        test_support::csg_evaluated_bracket(),
        test_support::csg_polyhedron_box(),
        test_support::scad_parametric_assembly(),
        b"\xef\xbb\xbfcube([10, 20, 30]);\n".to_vec(),
        b"$fn = 32;\n".to_vec(),
        b"include <BOSL2/std.scad>\n".to_vec(),
        b"module flange(d = 20) { cylinder(h = 4, d = d); }\n".to_vec(),
        b"function area(r) = PI * r * r;\n".to_vec(),
    ] {
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
            .expect("root bytes");
        assert_eq!(codec.detect(&ctx, root).expect("detect"), Confidence::High);
        ctx.finish_session().expect("finish session");
    }

    // Medium confidence for standalone import(...)
    {
        let bytes = br#"import("part.stl");"#;
        let (ctx, root) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::service())
            .expect("root bytes");
        assert_eq!(
            codec.detect(&ctx, root).expect("detect"),
            Confidence::Medium
        );
        ctx.finish_session().expect("finish session");
    }

    // Unrelated text and binary formats must be rejected cleanly.
    let iges_line = format!("{:<72}S      1\n", "IGES start section");
    let vda_line = format!("{:<80}\n", "PART1 = HEADER / 1");
    let rejected: &[&[u8]] = &[
        b"",
        b"   \n\t\r\n",
        b"\x00\x01\x02cube(10);",
        b"ISO-10303-21;\nHEADER;\nFILE_SCHEMA(('AP214'));\nENDSEC;\n",
        b"ISO-10303-21;\nHEADER;\nFILE_SCHEMA(('IFC4'));\nENDSEC;\n",
        iges_line.as_bytes(),
        vda_line.as_bytes(),
        b"0\nSECTION\n2\nHEADER\n0\nENDSEC\n0\nEOF\n",
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><rect width=\"10\" height=\"10\"/></svg>",
        b"<?xml version=\"1.0\"?><root><cube/></root>",
        b"{\"format\": \"solidcraft/87\", \"cube\": [10, 10, 10]}",
        b".HEADER\nBOARD_FILE 3.0\n.END_HEADER\n",
        b"#usda 1.0\ndef Cube \"Box\" {}\n",
        b"%PDF-1.7\n%cube(10);\n",
        b"CASCADE Topology V1, (c) Matra-Datavision\n",
        b"solid box\nfacet normal 0 0 1\nendsolid box\n",
        b"v 0 0 0\nv 1 0 0\nf 1 2 3\n",
        b"ply\nformat ascii 1.0\n",
        b"#include <stdio.h>\nint main() { return 0; }\n",
        b"function cube(x) { return x * x; }\n",
        b"import os\nprint(os.name)\n",
        b"pub fn cube(x: f64) -> f64 { x }\n",
        b"a = 10;\nb = 20;\n",
    ];
    for sample in rejected {
        let (ctx, root) = DecodeContext::from_root_bytes(sample, &arena, &DecodePolicy::service())
            .expect("root bytes");
        assert_eq!(
            codec.detect(&ctx, root).expect("detect"),
            Confidence::No,
            "expected Confidence::No for {:?}",
            String::from_utf8_lossy(sample)
        );
        ctx.finish_session().expect("finish session");
    }

    let err = codec
        .inspect(
            &mut Cursor::new(b"{\"not\": \"openscad\"}"),
            &InspectOptions::default(),
        )
        .expect_err("wrong format");
    assert!(matches!(err, CodecError::WrongFormat(_)));
}

#[test]
fn inspects_csg_and_scad_dialects_and_external_refs() {
    let codec = OpenScadCodec;

    let csg_summary = codec
        .inspect(
            &mut Cursor::new(test_support::csg_evaluated_bracket()),
            &InspectOptions::default(),
        )
        .expect("inspect csg");
    assert_eq!(
        csg_summary
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "openscad:csg"
    );
    assert!(csg_summary
        .entries
        .iter()
        .any(|e| e.name.as_str() == "csg-tree"));

    let scad_summary = codec
        .inspect(
            &mut Cursor::new(test_support::scad_parametric_assembly()),
            &InspectOptions::default(),
        )
        .expect("inspect scad");
    assert_eq!(
        scad_summary
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "openscad:scad"
    );
    let names: Vec<&str> = scad_summary
        .entries
        .iter()
        .map(|e| e.name.as_str())
        .collect();
    assert!(names.contains(&"scad-script"));
    assert!(names.contains(&"parameters"));
    assert!(names.contains(&"modules"));
    assert!(names.contains(&"functions"));
    assert!(names.contains(&"lib/standards.scad"));
    assert!(names.contains(&"lib/fasteners.scad"));
    assert!(names.contains(&"external/mesh.stl"));
}

#[test]
fn decodes_csg_primitives_transforms_and_booleans_into_valid_cadir() {
    let codec = OpenScadCodec;
    let options = DecodeOptions {
        demand: DecodeDepth::Design.into(),
        policy: DecodePolicy::service(),
        ..DecodeOptions::default()
    };
    let result = codec
        .decode(
            &mut Cursor::new(test_support::csg_evaluated_bracket()),
            &options,
        )
        .expect("decode csg");
    let ir = result.ir();
    assert_neutral_valid(ir);

    let source = ir.source.as_ref().expect("source meta");
    assert_eq!(
        source
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "openscad:csg"
    );

    assert_eq!(ir.model.product_definitions.len(), 1);
    assert_eq!(ir.design.scopes.len(), 1);
    assert_eq!(ir.design.containers.len(), 1);
    // 4 primitives (cube, cylinder, sphere, cone) + 2 combines (difference, union) = 6 features
    assert_eq!(ir.design.features.len(), 6);

    // Check centered + multmatrix cube placement: origin = [10,20,0] + [-15,-10,-5] = [-5,10,-5]
    let FeatureOperation::Primitive(cube_prim) = &ir.design.features[0].definition.operation else {
        panic!("expected cube primitive");
    };
    assert!(matches!(cube_prim.shape, PrimitiveShape::Box { .. }));
    let origin = cube_prim
        .placement
        .as_ref()
        .and_then(|c| c.resolved.as_ref())
        .expect("cube placement")
        .origin
        .get();
    assert!((origin.x - (-5.0)).abs() < 1e-12);
    assert!((origin.y - 10.0).abs() < 1e-12);
    assert!((origin.z - (-5.0)).abs() < 1e-12);

    // Check difference combine
    let FeatureOperation::Combine(diff) = &ir.design.features[2].definition.operation else {
        panic!("expected difference combine");
    };
    assert_eq!(diff.op, Some(BooleanOp::Cut));
    assert!(diff.target.is_some());

    // Check tapered cylinder lowered to Cone
    let FeatureOperation::Primitive(cone_prim) = &ir.design.features[4].definition.operation else {
        panic!("expected cone primitive");
    };
    assert!(matches!(cone_prim.shape, PrimitiveShape::Cone { .. }));

    // Check union combine
    let FeatureOperation::Combine(uni) = &ir.design.features[5].definition.operation else {
        panic!("expected union combine");
    };
    assert_eq!(uni.op, Some(BooleanOp::Join));

    // Units assumption loss must be charged
    assert!(result
        .report()
        .losses
        .iter()
        .any(|note| OpenScadLossCode::UnitsAssumed.matches(note)));
}

#[test]
fn decodes_polyhedron_into_transformed_tessellation_and_stored_feature() {
    let codec = OpenScadCodec;
    let options = DecodeOptions {
        demand: DecodeDepth::Design.into(),
        policy: DecodePolicy::service(),
        ..DecodeOptions::default()
    };
    let result = codec
        .decode(
            &mut Cursor::new(test_support::csg_polyhedron_box()),
            &options,
        )
        .expect("decode polyhedron");
    let ir = result.ir();
    assert_neutral_valid(ir);

    assert_eq!(ir.model.tessellations.len(), 1);
    let tess = &ir.model.tessellations[0];
    assert_eq!(tess.mesh().vertex_count(), 8);
    // 6 quad faces fan-triangulated into 12 triangles
    assert_eq!(tess.mesh().triangle_count(), 12);
    // Verify multmatrix translation (+5 along X) applied to vertex 0
    let v0 = tess.mesh().vertices()[0].get();
    assert!((v0.x - 5.0).abs() < 1e-12);
    assert!((v0.y - 0.0).abs() < 1e-12);
    assert!((v0.z - 0.0).abs() < 1e-12);

    // Verify color carried on Meshed::Definition
    let Meshed::Definition { color, .. } = &tess.of else {
        panic!("expected Meshed::Definition");
    };
    let c = color.as_ref().expect("color");
    assert!((c.r.get() - 0.2).abs() < 1e-12);
    assert!((c.g.get() - 0.6).abs() < 1e-12);
    assert!((c.b.get() - 0.8).abs() < 1e-12);

    assert_eq!(ir.design.features.len(), 1);
    assert!(matches!(
        ir.design.features[0].definition.operation,
        FeatureOperation::Stored { .. }
    ));
}

#[test]
fn decodes_parametric_scad_parameters_native_records_assets_and_losses() {
    let codec = OpenScadCodec;
    let options = DecodeOptions {
        demand: DecodeDepth::Design.into(),
        policy: DecodePolicy::service(),
        ..DecodeOptions::default()
    };
    let result = codec
        .decode(
            &mut Cursor::new(test_support::scad_parametric_assembly()),
            &options,
        )
        .expect("decode scad");
    let ir = result.ir();
    assert_neutral_valid(ir);

    let source = ir.source.as_ref().expect("source meta");
    assert_eq!(
        source
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "openscad:scad"
    );

    // Parameters: $fn, width (shadowed -> 50), depth (50/2 + sin(90) = 26), height, label, hollow, dims
    assert_eq!(ir.design.parameters.len(), 7);
    let find_param = |name: &str| {
        ir.design
            .parameters
            .iter()
            .find(|p| {
                p.name
                    .as_ref()
                    .map(cadmpeg_core::text::NonBlankString::as_str)
                    == Some(name)
            })
            .expect("parameter present")
    };
    let width = find_param("width");
    let Some(ParameterValue::Number(w)) = width.value else {
        panic!("expected numeric width");
    };
    assert!((w.get() - 50.0).abs() < 1e-12);

    let depth = find_param("depth");
    let Some(ParameterValue::Number(d)) = depth.value else {
        panic!("expected numeric depth");
    };
    assert!((d.get() - 26.0).abs() < 1e-12);

    assert_eq!(
        find_param("label").value,
        Some(ParameterValue::Text("bracket".to_owned()))
    );
    assert_eq!(
        find_param("hollow").value,
        Some(ParameterValue::Boolean(true))
    );

    // External assets: lib/standards.scad, lib/fasteners.scad, external/mesh.stl
    assert_eq!(ir.model.assets.len(), 3);
    assert!(ir
        .model
        .assets
        .iter()
        .all(|a| matches!(a.content, AssetContent::External { .. })));

    // Mirrored tetrahedron lowered as tessellation with flipped winding (negative X)
    assert_eq!(ir.model.tessellations.len(), 1);
    let mir_verts = ir.model.tessellations[0].mesh().vertices();
    assert!((mir_verts[1].get().x - (-4.0)).abs() < 1e-12);

    // Native records populated for modules, functions, includes, controls
    let ns = ir
        .native
        .namespace_any("openscad")
        .expect("openscad native namespace");
    assert_eq!(ns.arenas().get("modules").map(Vec::len), Some(1));
    assert_eq!(ns.arenas().get("functions").map(Vec::len), Some(1));
    assert_eq!(ns.arenas().get("includes").map(Vec::len), Some(2));
    assert_eq!(ns.arenas().get("controls").map(Vec::len), Some(1));

    // Expected losses reported honestly
    let losses = &result.report().losses;
    assert!(losses
        .iter()
        .any(|n| OpenScadLossCode::UnitsAssumed.matches(n)));
    assert!(losses
        .iter()
        .any(|n| OpenScadLossCode::ExternalUnresolved.matches(n)));
    assert!(losses
        .iter()
        .any(|n| OpenScadLossCode::ProceduralUnevaluated.matches(n)));
    assert!(losses
        .iter()
        .any(|n| OpenScadLossCode::OperationPending.matches(n)));
}

#[test]
fn handles_container_only_malformed_and_deep_nesting_safely() {
    let codec = OpenScadCodec;

    // Container-only decode populates SourceMeta without model/design arenas.
    let container_opts = DecodeOptions {
        demand: DecodeDepth::Container.into(),
        policy: DecodePolicy::service(),
        ..DecodeOptions::default()
    };
    let container_res = codec
        .decode(
            &mut Cursor::new(test_support::scad_parametric_assembly()),
            &container_opts,
        )
        .expect("container decode");
    assert!(container_res.ir().model.product_definitions.is_empty());
    assert!(container_res.ir().design.parameters.is_empty());
    assert!(container_res.ir().source.is_some());

    // Malformed syntax + degenerate polyhedron
    let design_opts = DecodeOptions {
        demand: DecodeDepth::Design.into(),
        policy: DecodePolicy::service(),
        ..DecodeOptions::default()
    };
    let malformed = codec
        .decode(
            &mut Cursor::new(test_support::scad_malformed_and_degenerate()),
            &design_opts,
        )
        .expect("malformed decode");
    assert_neutral_valid(malformed.ir());
    assert!(malformed.ir().model.tessellations.is_empty());
    assert!(malformed
        .report()
        .losses
        .iter()
        .any(|n| OpenScadLossCode::ContainerNoncanonical.matches(n)));
    assert!(malformed
        .report()
        .losses
        .iter()
        .any(|n| OpenScadLossCode::MeshNoncanonical.matches(n)));

    // Deeply nested blocks hit MAX_NESTING_DEPTH without stack overflow.
    let mut deep = String::new();
    for _ in 0..100 {
        deep.push_str("group() { ");
    }
    deep.push_str("cube(1);");
    for _ in 0..100 {
        deep.push_str(" }");
    }
    let deep_res = codec
        .decode(&mut Cursor::new(deep.as_bytes()), &design_opts)
        .expect("deep decode");
    assert_neutral_valid(deep_res.ir());
    assert!(deep_res
        .report()
        .losses
        .iter()
        .any(|n| OpenScadLossCode::BodyScanCapped.matches(n)));
}

#[test]
fn decodes_intersection_modifiers_and_fuzz_seed() {
    let codec = OpenScadCodec;
    let options = DecodeOptions {
        demand: DecodeDepth::Design.into(),
        policy: DecodePolicy::service(),
        ..DecodeOptions::default()
    };

    let src = br"
intersection() {
  #cube([10, 10, 10], center = true);
  sphere(r = 7);
  *cube([1, 1, 1]);
}
";
    let res = codec
        .decode(&mut Cursor::new(&src[..]), &options)
        .expect("decode intersection");
    assert_neutral_valid(res.ir());
    // Disabled `*cube` is skipped: 2 primitives + 1 Combine(Intersect) = 3 features
    assert_eq!(res.ir().design.features.len(), 3);
    let FeatureOperation::Combine(inter) = &res.ir().design.features[2].definition.operation else {
        panic!("expected intersection combine");
    };
    assert_eq!(inter.op, Some(BooleanOp::Intersect));

    // Verify minimal seed grammar decodes cleanly with tessellation and parameters
    let seed = br"$fn = 24;
w = 10;
difference() {
  cube([w, 8, 4], center = true);
  translate([0, 0, -3]) cylinder(h = 6, r = 2);
}
polyhedron(points = [[0,0,0],[2,0,0],[0,2,0],[0,0,2]], faces = [[0,2,1],[0,1,3],[1,2,3],[2,0,3]]);
";
    let seed_res = codec
        .decode(&mut Cursor::new(&seed[..]), &options)
        .expect("decode seed");
    assert_neutral_valid(seed_res.ir());
    assert_eq!(seed_res.ir().model.tessellations.len(), 1);
    assert_eq!(seed_res.ir().design.parameters.len(), 2);
}

#[test]
fn concave_l_shape_polyhedron_face_is_ear_cut_with_correct_area() {
    let codec = OpenScadCodec;
    let options = DecodeOptions::default();
    let src = br"polyhedron(
  points = [[0,0,0],[4,0,0],[4,1,0],[1,1,0],[1,4,0],[0,4,0]],
  faces = [[0,1,2,3,4,5]]
);
";
    let res = codec
        .decode(&mut Cursor::new(&src[..]), &options)
        .expect("decode concave polyhedron");
    let mesh = res
        .ir()
        .model
        .tessellations
        .first()
        .and_then(|t| t.mesh())
        .expect("mesh");
    assert_eq!(mesh.triangles().len(), 4);
    let verts = mesh.vertices();
    let mut area = 0.0_f64;
    for &[a, b, c] in mesh.triangles() {
        let pa = verts[usize::try_from(a).unwrap()].get();
        let pb = verts[usize::try_from(b).unwrap()].get();
        let pc = verts[usize::try_from(c).unwrap()].get();
        let cross = pb.vector_from(pa).cross(pc.vector_from(pa));
        assert!(cross.z > 0.0, "inverted concave triangle: {cross:?}");
        area += 0.5 * cross.z;
    }
    assert!((area - 7.0).abs() < 1.0e-12, "area={area}");
}
