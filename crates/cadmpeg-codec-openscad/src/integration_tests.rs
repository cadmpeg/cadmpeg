// SPDX-License-Identifier: Apache-2.0
//! Integration tests for the `OpenSCAD` (`.csg`, `.scad`) codec facade.

use std::io::Cursor;

use cadmpeg_check::validate::validate_neutral;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, InspectOptions};
use cadmpeg_core::CodecError;
use cadmpeg_ir::assets::AssetContent;
use cadmpeg_ir::codec::{Codec, Confidence, DecodeOptions};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::design::ops::swept::PrimitiveShape;
use cadmpeg_ir::design::options::{BooleanOp, SymmetricMeasure};
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::design::selection::PickTarget;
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

    // Native records populated for modules, functions, includes.
    // Procedural `if`/`for`/`boss` now evaluates cleanly without control fallback records.
    let ns = ir
        .native
        .namespace_any("openscad")
        .expect("openscad native namespace");
    assert_eq!(ns.arenas().get("modules").map(Vec::len), Some(1));
    assert_eq!(ns.arenas().get("functions").map(Vec::len), Some(1));
    assert_eq!(ns.arenas().get("includes").map(Vec::len), Some(2));
    assert!(ns.arenas().get("controls").is_none());

    // The rotate_extrude(angle = 180) with positive-X circle lowers to Sketch + Revolve.
    assert_eq!(ir.design.sketches.len(), 1);
    assert!(ir
        .design
        .features
        .iter()
        .any(|f| { matches!(f.definition.operation, FeatureOperation::Revolve(_)) }));

    // The evaluated `for (i = [0 : 2 : 6]) boss(r = 2, h = 4)` emits 4 cylinders.
    let boss_cylinders = ir
        .design
        .features
        .iter()
        .filter(|f| match &f.definition.operation {
            FeatureOperation::Primitive(p) => matches!(p.shape, PrimitiveShape::Cylinder { .. }),
            _ => false,
        })
        .count();
    assert!(boss_cylinders >= 4);

    // Expected losses reported honestly
    let losses = &result.report().losses;
    assert!(losses
        .iter()
        .any(|n| OpenScadLossCode::UnitsAssumed.matches(n)));
    assert!(losses
        .iter()
        .any(|n| OpenScadLossCode::ExternalUnresolved.matches(n)));
    assert!(!losses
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
  faces = [[1,2,3,4,5,0]]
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
        .map(cadmpeg_ir::tessellation::Tessellation::mesh)
        .expect("mesh");
    assert_eq!(mesh.triangles().len(), 4);
    let verts = mesh.vertices();
    let mut area = 0.0_f64;
    for [a, b, c] in mesh.triangles() {
        let pa = verts[usize::try_from(a).unwrap()].get();
        let pb = verts[usize::try_from(b).unwrap()].get();
        let pc = verts[usize::try_from(c).unwrap()].get();
        let cross = pb.vector_from(pa).cross(pc.vector_from(pa));
        assert!(cross.z > 0.0, "inverted concave triangle: {cross:?}");
        area += 0.5 * cross.z;
    }
    assert!((area - 7.0).abs() < 1.0e-12, "area={area}");
}

fn decode_design(src: &[u8]) -> cadmpeg_ir::codec::DecodeResult {
    let codec = OpenScadCodec;
    let options = DecodeOptions {
        demand: DecodeDepth::Design.into(),
        policy: DecodePolicy::service(),
        ..DecodeOptions::default()
    };
    codec
        .decode(&mut Cursor::new(src), &options)
        .expect("decode")
}

fn signed_area_from_loop(
    ir: &cadmpeg_ir::CadIr,
    sketch: &cadmpeg_ir::design::ops::sketch::Sketch,
    loop_idx: u32,
) -> f64 {
    let cadmpeg_ir::design::ops::sketch::SketchLoop::Boundary(uses) =
        &sketch.loops[usize::try_from(loop_idx).expect("loop index fits in usize")]
    else {
        panic!("expected boundary loop");
    };
    let mut sum = 0.0_f64;
    for b in uses {
        let ent = ir
            .design
            .sketch_entities
            .iter()
            .find(|e| e.id == b.entity)
            .expect("entity");
        let Some(PlanarCurve::Line { start, end }) = ent.definition.solved_curve() else {
            panic!("expected line entity");
        };
        let s = start.get();
        let e = end.get();
        sum += s.u * e.v - e.u * s.v;
    }
    sum * 0.5
}

#[test]
fn os002_lowers_linear_extrude_profiles_and_2d_transforms() {
    let src = br"
linear_extrude(height = 10, center = true) {
  polygon(
    points = [
      [0, 0], [0, 20], [20, 20], [20, 0],
      [5, 5], [15, 5], [15, 15], [5, 15]
    ],
    paths = [[0, 1, 2, 3], [4, 5, 6, 7]]
  );
  translate([30, 0]) rotate(45) scale([2, 1]) square([4, 4], center = false);
  translate([50, 0]) circle(r = 3);
}
";
    let res = decode_design(src);
    let ir = res.ir();
    assert_neutral_valid(ir);
    assert!(
        !res.report()
            .losses
            .iter()
            .any(|n| OpenScadLossCode::OperationPending.matches(n)),
        "unexpected pending loss: {:#?}",
        res.report().losses
    );

    assert_eq!(ir.design.sketches.len(), 1);
    let sketch = &ir.design.sketches[0];
    // 1 polygon outer + 1 polygon hole + 1 square + 1 circle = 4 loops
    assert_eq!(sketch.loops.len(), 4);

    let ext = ir
        .design
        .features
        .iter()
        .find_map(|f| match &f.definition.operation {
            FeatureOperation::Extrude(e) => Some(e),
            _ => None,
        })
        .expect("extrude feature");
    assert!(matches!(
        &ext.span,
        Some(Span::Symmetric {
            measure: Some(SymmetricMeasure::Total),
            ..
        })
    ));
    let cadmpeg_ir::design::selection::Picks::Named(members) = &ext.profile.picks else {
        panic!("expected named picks");
    };
    assert_eq!(members.as_slice().len(), 3);

    // Check outer loop is CCW (positive area) and hole loop is CW (negative area).
    let PickTarget::SketchLoopRegion { outer, holes, .. } = &members.as_slice()[0].target else {
        panic!("expected SketchLoopRegion");
    };
    assert_eq!(holes.len(), 1);
    assert!(signed_area_from_loop(ir, sketch, *outer) > 0.0);
    assert!(signed_area_from_loop(ir, sketch, holes[0]) < 0.0);
}

#[test]
fn os002_lowers_rotate_extrude_and_rejects_unsupported_2d_cases() {
    let ok_src = br"
rotate_extrude() {
  translate([10, 0]) square([4, 6], center = false);
}
rotate_extrude(angle = 180) {
  translate([12, 2]) circle(d = 4);
}
linear_extrude(height = 5) {
  for (i = [0 : 2]) {
    translate([i * 10, 0]) circle(r = 2);
  }
}
";
    let ok_res = decode_design(ok_src);
    assert_neutral_valid(ok_res.ir());
    assert!(
        !ok_res
            .report()
            .losses
            .iter()
            .any(|n| OpenScadLossCode::OperationPending.matches(n)),
        "unexpected pending loss: {:#?}",
        ok_res.report().losses
    );
    assert_eq!(ok_res.ir().design.sketches.len(), 3);
    let revolves: Vec<_> = ok_res
        .ir()
        .design
        .features
        .iter()
        .filter_map(|f| match &f.definition.operation {
            FeatureOperation::Revolve(r) => Some(r),
            _ => None,
        })
        .collect();
    assert_eq!(revolves.len(), 2);
    // Full 360° revolve angle check
    let Some(Span::Between { end, .. }) = &revolves[0].span else {
        panic!("expected span");
    };
    let Limit::Amount(ang0) = end.as_ref() else {
        panic!("expected amount angle");
    };
    assert!((ang0.literal().expect("lit").get() - std::f64::consts::TAU).abs() < 1e-9);
    // Partial 180° revolve angle check
    let Some(Span::Between { end: end1, .. }) = &revolves[1].span else {
        panic!("expected span");
    };
    let Limit::Amount(ang1) = end1.as_ref() else {
        panic!("expected amount angle");
    };
    assert!((ang1.literal().expect("lit").get() - std::f64::consts::PI).abs() < 1e-9);

    // Unsupported 2D cases must keep emitting OperationPending honestly.
    for pending_src in [
        &br"linear_extrude(height = 10, twist = 45) square([5, 5]);"[..],
        &br"linear_extrude(height = 10, scale = [2, 1]) square([5, 5]);"[..],
        &br"linear_extrude(height = 10) { square([5, 5]); translate([2, 2]) square([5, 5]); }"[..],
        &br"linear_extrude(height = 10) difference() { square(10); circle(2); }"[..],
        &br"linear_extrude(height = 10) scale([2, 1]) circle(r = 3);"[..],
        &br"rotate_extrude(angle = 360) translate([-1, 0]) square([4, 4]);"[..],
    ] {
        let res = decode_design(pending_src);
        assert_neutral_valid(res.ir());
        assert!(
            res.report()
                .losses
                .iter()
                .any(|n| OpenScadLossCode::OperationPending.matches(n)),
            "expected OperationPending for {}",
            String::from_utf8_lossy(pending_src)
        );
    }
}

#[test]
fn os001_evaluates_procedural_scad_cleanly_and_caps_runaway_recursion() {
    let src = br"
$gap = 10;

function fact(n) = n <= 1 ? 1 : n * fact(n - 1);
function sum_list(xs, i = 0) = i >= len(xs) ? 0 : xs[i] + sum_list(xs, i + 1);

coords = [for (i = [0 : 3]) if (i != 2) each [i * $gap]];
total = sum_list(coords);
f4 = fact(4);
v_cat = concat([1, 2], [3, 4]);
v_cross = cross([1, 0, 0], [0, 1, 0]);

module row(count = 2, step = $gap) {
  for (i = [0 : count - 1]) {
    translate([i * step, 0, 0]) children();
  }
}

let (h = f4 / 2) {
  row(count = 3, $gap = 20) {
    cylinder(h = h, r = 2);
  }
}
if (total == 40) {
  cube([v_cross[2], len(v_cat), 5]);
} else {
  sphere(r = 99);
}
";
    let res = decode_design(src);
    let ir = res.ir();
    assert_neutral_valid(ir);
    assert!(
        !res.report()
            .losses
            .iter()
            .any(|n| OpenScadLossCode::ProceduralUnevaluated.matches(n)),
        "unexpected procedural loss: {:#?}",
        res.report().losses
    );

    let find_num = |name: &str| {
        let p = ir
            .design
            .parameters
            .iter()
            .find(|p| {
                p.name
                    .as_ref()
                    .map(cadmpeg_core::text::NonBlankString::as_str)
                    == Some(name)
            })
            .expect("param");
        let Some(ParameterValue::Number(v)) = p.value else {
            panic!("expected number for {name}");
        };
        v.get()
    };
    assert!((find_num("total") - 40.0).abs() < 1e-12);
    assert!((find_num("f4") - 24.0).abs() < 1e-12);

    // 3 cylinders from row() + 1 cube from if (total == 40) = 4 primitives
    assert_eq!(ir.design.features.len(), 4);
    let cyl_xs: Vec<f64> = ir
        .design
        .features
        .iter()
        .filter_map(|f| match &f.definition.operation {
            FeatureOperation::Primitive(p)
                if matches!(p.shape, PrimitiveShape::Cylinder { .. }) =>
            {
                Some(
                    p.placement
                        .as_ref()
                        .and_then(|c| c.resolved.as_ref())
                        .map_or(0.0, |fr| fr.origin.get().x),
                )
            }
            _ => None,
        })
        .collect();
    assert_eq!(cyl_xs, vec![0.0, 20.0, 40.0]);

    // Unsupported or capped procedural constructs must emit ProceduralUnevaluated.
    for uneval_src in [
        &br"function boom(n) = boom(n + 1); x = boom(0); cube(1);"[..],
        &br"unknown_module(1, 2); cube(1);"[..],
        &br"intersection_for(i = [0 : 2]) cube(i + 1);"[..],
    ] {
        let bad = decode_design(uneval_src);
        assert_neutral_valid(bad.ir());
        assert!(
            bad.report()
                .losses
                .iter()
                .any(|n| OpenScadLossCode::ProceduralUnevaluated.matches(n)),
            "expected ProceduralUnevaluated for {}",
            String::from_utf8_lossy(uneval_src)
        );
    }
}

#[test]
fn os003_absorbs_exact_nonrigid_transforms_and_flags_shear_or_ellipsoid() {
    let exact_src = br"
scale([2, 3, 4]) cube([10, 5, 2], center = true);
scale([-2, 3, 4]) cube([1, 1, 1]);
scale([2, 2, 3]) cylinder(h = 10, r1 = 4, r2 = 2);
scale([3, 3, 3]) sphere(r = 2);
mirror([1, 0, 0]) cube([10, 20, 30]);
mirror([1, 1, 0]) cube([10, 20, 30]);
mirror([0, 0, 1]) cylinder(h = 8, r = 3);
mirror([0, 1, 0]) sphere(r = 5);
";
    let res = decode_design(exact_src);
    let ir = res.ir();
    assert_neutral_valid(ir);
    assert!(
        !res.report()
            .losses
            .iter()
            .any(|n| OpenScadLossCode::OperationPending.matches(n)),
        "unexpected pending loss: {:#?}",
        res.report().losses
    );
    assert_eq!(ir.design.features.len(), 8);

    // First feature: centered scaled box -> [20, 15, 8] at [-10, -7.5, -4]
    let FeatureOperation::Primitive(b0) = &ir.design.features[0].definition.operation else {
        panic!("expected box");
    };
    let PrimitiveShape::Box { size } = &b0.shape else {
        panic!("expected box shape");
    };
    let dims: Vec<f64> = size
        .iter()
        .map(|d| d.as_ref().expect("dim").literal().expect("lit").get())
        .collect();
    assert!((dims[0] - 20.0).abs() < 1e-12);
    assert!((dims[1] - 15.0).abs() < 1e-12);
    assert!((dims[2] - 8.0).abs() < 1e-12);
    let o0 = b0
        .placement
        .as_ref()
        .and_then(|c| c.resolved.as_ref())
        .expect("placement")
        .origin
        .get();
    assert!((o0.x - (-10.0)).abs() < 1e-12);
    assert!((o0.y - (-7.5)).abs() < 1e-12);
    assert!((o0.z - (-4.0)).abs() < 1e-12);

    // Non-representable non-rigid cases must emit OperationPending honestly.
    for pending_src in [
        &br"scale([2, 1, 1]) sphere(r = 5);"[..],
        &br"scale([2, 3, 1]) cylinder(h = 10, r = 4);"[..],
        &br"multmatrix([[1, 0.5, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0], [0, 0, 0, 1]]) cube([4, 4, 4]);"[..],
    ] {
        let bad = decode_design(pending_src);
        assert_neutral_valid(bad.ir());
        assert!(
            bad.report()
                .losses
                .iter()
                .any(|n| OpenScadLossCode::OperationPending.matches(n)),
            "expected OperationPending for {}",
            String::from_utf8_lossy(pending_src)
        );
    }
}

#[test]
fn survives_truncation_and_propagates_session_limit() {
    use cadmpeg_core::decode::LimitScope;
    use cadmpeg_ir::codec::DecodeFailure;

    let sample = b"cube([10, 20, 30]);";
    let len = sample.len();
    for cut in [0, 1, 8, len / 2, len - 1] {
        // discarded-value: panic-freedom sweep over truncated prefixes
        let _ = OpenScadCodec.inspect(&mut Cursor::new(&sample[..cut]), &InspectOptions::default());
        // discarded-value: panic-freedom sweep over truncated prefixes
        let _ = OpenScadCodec.decode(&mut Cursor::new(&sample[..cut]), &DecodeOptions::default());
    }

    let mut session_opts = DecodeOptions::default();
    session_opts.policy.limits.max_input_bytes = 0;
    let err = OpenScadCodec
        .decode(&mut Cursor::new(&sample[..]), &session_opts)
        .expect_err("max_input_bytes=0 must refuse");
    assert!(matches!(
        err,
        DecodeFailure::Codec(CodecError::ResourceLimit(limit))
            if limit.scope == LimitScope::Session
    ));
}
