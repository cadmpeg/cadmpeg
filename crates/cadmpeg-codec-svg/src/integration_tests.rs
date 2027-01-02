// SPDX-License-Identifier: Apache-2.0
//! Boundary integration tests for `SvgCodec` detection, inspection, dialect
//! classification, geometry/sketch lowering, `<defs>`/`<use>` guards, and
//! CADIR v11 neutral validation.

use std::fmt::Write as _;
use std::io::Cursor;

use cadmpeg_core::decode::{DecodeDepth, InspectOptions};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, Confidence, DecodeOptions};
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve, SketchLoop};
use cadmpeg_ir::topology::BodyKind;
use cadmpeg_ir::DecodeFailure;

use crate::loss::SvgLossCode;
use crate::test_support::{
    assert_valid_neutral, decode_bytes, detect_bytes, inspect_bytes, svg_doc,
};
use crate::SvgCodec;

const EPS: f64 = 1e-6;

#[test]
fn detects_svg_and_rejects_non_svg_xml_and_cad_formats() {
    assert_eq!(
        detect_bytes(&svg_doc(
            "version=\"1.1\" width=\"10mm\" height=\"10mm\"",
            ""
        )),
        Confidence::High
    );
    assert_eq!(
        detect_bytes(b"<svg:svg xmlns:svg=\"http://www.w3.org/2000/svg\"/>"),
        Confidence::High
    );
    assert_eq!(
        detect_bytes(b"<svg width=\"50\" height=\"50\"></svg>"),
        Confidence::Medium
    );

    for foreign in [
        b"<?xml version=\"1.0\"?><Model_3dxml xmlns=\"http://www.3ds.com/xsd/3DXML\"/>".as_slice(),
        b"<?xml version=\"1.0\"?><QIFDocument xmlns=\"http://qifstandards.org/xsd/qif3\"/>",
        b"<?xml version=\"1.0\"?><EDMDDataSet/>",
        b"<?xml version=\"1.0\"?><uos xmlns=\"http://www.iso.org/iso/10303/28/2\"/>",
        b"<?xml version=\"1.0\"?><ifcXML/>",
        b"<!DOCTYPE html><html><body><svg/></body></html>",
        b"<svg xmlns=\"http://example.com/other\"/>",
        b"ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\nENDSEC;\nEND-ISO-10303-21;\n",
        b"{\"ir_version\":11}",
    ] {
        assert_eq!(detect_bytes(foreign), Confidence::No);
    }
}

#[test]
fn classifies_versions_and_inspects_document_summary() {
    let cases = [
        (
            svg_doc("version=\"1.0\" width=\"20mm\" height=\"10mm\"", "<circle cx=\"5\" cy=\"5\" r=\"2\"/>"),
            "svg:1.0",
        ),
        (
            svg_doc("version=\"1.1\" baseProfile=\"full\" width=\"20mm\" height=\"10mm\"", "<line x1=\"0\" y1=\"0\" x2=\"10\" y2=\"0\"/>"),
            "svg:1.1",
        ),
        (
            svg_doc("version=\"1.2\" baseProfile=\"tiny\" width=\"20mm\" height=\"10mm\"", "<line x1=\"0\" y1=\"0\" x2=\"10\" y2=\"0\"/>"),
            "svg:1.2",
        ),
        (
            svg_doc("width=\"20mm\" height=\"10mm\" viewBox=\"0 0 20 10\"", "<rect width=\"10\" height=\"5\"/>"),
            "svg:2.0",
        ),
        (
            b"<?xml version=\"1.0\"?>\n<!DOCTYPE svg PUBLIC \"-//W3C//DTD SVG 1.1//EN\" \"http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd\">\n<svg width=\"10mm\" height=\"10mm\"/>".to_vec(),
            "svg:1.1",
        ),
    ];
    for (bytes, expected_dialect) in cases {
        let layers = SvgCodec
            .classify_dialects(&mut Cursor::new(&bytes), &InspectOptions::default())
            .expect("classify")
            .expect("some layers");
        assert_eq!(layers.primary().dialect().as_str(), expected_dialect);
        let summary = inspect_bytes(&bytes);
        assert_eq!(summary.format(), "svg");
        assert_eq!(
            summary
                .dialects()
                .expect("dialects")
                .primary()
                .dialect()
                .as_str(),
            expected_dialect
        );
    }

    let unknown_bytes = svg_doc("version=\"9.9\" width=\"10mm\" height=\"10mm\"", "");
    let decoded = decode_bytes(&unknown_bytes, DecodeDepth::Design);
    assert_eq!(
        decoded
            .ir()
            .source
            .as_ref()
            .expect("source")
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "svg:unknown"
    );
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|n| SvgLossCode::VersionUnknown.matches(n)));
}

#[test]
fn decodes_all_basic_primitives_and_validates_neutral_ir() {
    let bytes = svg_doc(
        "version=\"1.1\" width=\"200mm\" height=\"100mm\" viewBox=\"0 0 200 100\"",
        concat!(
            "<title>Bracket Profile</title>",
            "<line x1=\"0\" y1=\"0\" x2=\"50\" y2=\"0\"/>",
            "<rect x=\"10\" y=\"10\" width=\"40\" height=\"20\"/>",
            "<rect x=\"60\" y=\"10\" width=\"30\" height=\"20\" rx=\"5\" ry=\"5\"/>",
            "<rect x=\"100\" y=\"10\" width=\"20\" height=\"20\" rx=\"15\"/>",
            "<circle cx=\"150\" cy=\"20\" r=\"10\"/>",
            "<ellipse cx=\"150\" cy=\"60\" rx=\"20\" ry=\"10\"/>",
            "<polyline points=\"0,50 10,60 20,50\"/>",
            "<polygon points=\"30,50 50,50 40,70\"/>",
        ),
    );

    let decoded = decode_bytes(&bytes, DecodeDepth::Design);
    assert_valid_neutral(&decoded);
    let ir = decoded.ir();

    // Wire body + edges in ir.geometry
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.geometry.bodies[0].kind, BodyKind::Wire);
    // Expected curves:
    // line(1) + rect(4) + rounded rect(8) + clamped full-round rect(4 quarter arcs)
    // + circle(1) + ellipse(1) + polyline(2) + polygon(3) = 24
    assert_eq!(ir.geometry.edges.len(), 24);

    // Planar sketch + loops in ir.design
    assert_eq!(ir.design.sketches.len(), 1);
    assert_eq!(ir.design.sketch_entities.len(), 24);
    // Closed loops: rect, rounded rect, full-round rect, circle, ellipse, polygon = 6
    assert_eq!(ir.design.sketches[0].loops.len(), 6);
    for lp in &ir.design.sketches[0].loops {
        let SketchLoop::Boundary(uses) = lp else {
            panic!("expected SketchLoop::Boundary");
        };
        assert!(!uses.is_empty());
    }

    // Geometry depth must emit wire bodies and leave design arenas empty.
    let geom_only = decode_bytes(&bytes, DecodeDepth::Geometry);
    assert_valid_neutral(&geom_only);
    assert_eq!(geom_only.ir().geometry.bodies.len(), 1);
    assert!(geom_only.ir().design.sketches.is_empty());
    assert!(geom_only.ir().design.scopes.is_empty());

    // Container depth must leave both geometry and design empty.
    let container_only = decode_bytes(&bytes, DecodeDepth::Container);
    assert_valid_neutral(&container_only);
    assert!(container_only.ir().geometry.bodies.is_empty());
    assert!(container_only.ir().design.sketches.is_empty());
}

#[test]
fn decodes_full_path_grammar_and_validates_neutral_ir() {
    let bytes = svg_doc(
        "version=\"1.1\" width=\"120mm\" height=\"80mm\" viewBox=\"0 0 120 80\"",
        concat!(
            "<path d=\"M10 10 L30 10 H40 V25 h10 v10 ",
            "C55 35 60 20 70 20 S85 35 90 20 ",
            "Q95 10 100 20 T110 20 ",
            "A10 5 30 01100 40 ",
            "a15 15 0 1 0 -20 15 Z ",
            "m5,5 10,0 l0,10 z\"/>",
        ),
    );
    let decoded = decode_bytes(&bytes, DecodeDepth::Design);
    assert_valid_neutral(&decoded);
    assert!(
        !decoded
            .report()
            .losses
            .iter()
            .any(|n| SvgLossCode::PathMalformed.matches(n)),
        "unexpected path malformed loss: {:?}",
        decoded.report().losses
    );

    let ir = decoded.ir();
    assert_eq!(ir.design.sketches.len(), 1);
    assert_eq!(ir.design.sketches[0].loops.len(), 2);

    let mut has_line = false;
    let mut has_arc = false;
    let mut has_ellipse = false;
    let mut has_nurbs = false;
    for ent in &ir.design.sketch_entities {
        if let EntityDefinition::Free(curve) = &ent.definition {
            match curve {
                PlanarCurve::Line { .. } => has_line = true,
                PlanarCurve::Arc { .. } => has_arc = true,
                PlanarCurve::Ellipse { .. } => has_ellipse = true,
                PlanarCurve::Nurbs(_) => has_nurbs = true,
                _ => {}
            }
        }
    }
    assert!(has_line && has_arc && has_ellipse && has_nurbs);
}

#[test]
fn scales_physical_units_and_viewbox_accurately_to_millimeters() {
    // 1in x 1in mapped to viewBox 0 0 1 1 -> 1 user unit == 25.4 mm.
    let inch_svg = svg_doc(
        "width=\"2in\" height=\"1in\" viewBox=\"0 0 2 1\"",
        "<line x1=\"0\" y1=\"0\" x2=\"1\" y2=\"0\"/>",
    );
    let decoded = decode_bytes(&inch_svg, DecodeDepth::Design);
    assert_valid_neutral(&decoded);
    let EntityDefinition::Free(PlanarCurve::Line { start, end }) =
        &decoded.ir().design.sketch_entities[0].definition
    else {
        panic!("expected line");
    };
    assert!((start.get().u).abs() < EPS);
    assert!((end.get().u - 25.4).abs() < EPS);
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|n| SvgLossCode::UnitsAssumed.matches(n)));

    // Direct physical units on primitive without viewBox: cm, pt, pc, px @ 96 DPI.
    let direct_units = svg_doc(
        "width=\"10cm\" height=\"10cm\"",
        concat!(
            "<line x1=\"0\" y1=\"0\" x2=\"2cm\" y2=\"0\"/>",
            "<line x1=\"0\" y1=\"0\" x2=\"72pt\" y2=\"0\"/>",
            "<line x1=\"0\" y1=\"0\" x2=\"6pc\" y2=\"0\"/>",
            "<line x1=\"0\" y1=\"0\" x2=\"96px\" y2=\"0\"/>",
        ),
    );
    let decoded_direct = decode_bytes(&direct_units, DecodeDepth::Design);
    assert_valid_neutral(&decoded_direct);
    let expected_x = [20.0, 25.4, 25.4, 25.4];
    for (ent, want_x) in decoded_direct
        .ir()
        .design
        .sketch_entities
        .iter()
        .zip(expected_x)
    {
        let EntityDefinition::Free(PlanarCurve::Line { end, .. }) = &ent.definition else {
            panic!("expected line");
        };
        assert!(
            (end.get().u - want_x).abs() < EPS,
            "got {}, want {want_x}",
            end.get().u
        );
    }

    // Unresolved relative CSS unit emits UnitUnresolved; unitless viewBox emits UnitsAssumed.
    let rel_svg = svg_doc(
        "viewBox=\"0 0 100 100\"",
        "<line x1=\"0\" y1=\"0\" x2=\"10\" y2=\"0\"/><circle cx=\"5em\" cy=\"5\" r=\"2\"/>",
    );
    let decoded_rel = decode_bytes(&rel_svg, DecodeDepth::Design);
    assert_valid_neutral(&decoded_rel);
    assert!(decoded_rel
        .report()
        .losses
        .iter()
        .any(|n| SvgLossCode::UnitsAssumed.matches(n)));
    assert!(decoded_rel
        .report()
        .losses
        .iter()
        .any(|n| SvgLossCode::UnitUnresolved.matches(n)));
}

#[test]
fn composes_nested_group_transforms_and_preserves_group_hierarchy() {
    let bytes = svg_doc(
        "xmlns:inkscape=\"http://www.inkscape.org/namespaces/inkscape\" width=\"100mm\" height=\"100mm\" viewBox=\"0 0 100 100\"",
        concat!(
            "<g id=\"outer\" inkscape:label=\"OuterLayer\" transform=\"translate(10, 20)\">",
            "  <g id=\"inner\" transform=\"rotate(90) scale(2, 1)\">",
            "    <line x1=\"0\" y1=\"0\" x2=\"5\" y2=\"0\"/>",
            "  </g>",
            "  <g id=\"skewed\" transform=\"skewX(45) matrix(1 0 0 1 0 10)\">",
            "    <circle cx=\"0\" cy=\"0\" r=\"5\"/>",
            "  </g>",
            "</g>",
        ),
    );
    let decoded = decode_bytes(&bytes, DecodeDepth::Design);
    assert_valid_neutral(&decoded);
    let ir = decoded.ir();

    // Two geometry-bearing leaf groups -> 2 wire bodies and 2 planar sketches.
    assert_eq!(ir.geometry.bodies.len(), 2);
    assert_eq!(ir.design.sketches.len(), 2);
    assert_eq!(ir.design.features.len(), 2);

    // Check transformed line endpoint:
    // (5, 0) -> scale(2,1) -> (10, 0) -> rotate(90) -> (0, 10)
    // -> translate(10, 20) -> (10, 30) -> Y-flip -> (10, -30)
    let EntityDefinition::Free(PlanarCurve::Line { start, end }) =
        &ir.design.sketch_entities[0].definition
    else {
        panic!("expected line");
    };
    assert!((start.get().u - 10.0).abs() < EPS);
    assert!((start.get().v + 20.0).abs() < EPS);
    assert!((end.get().u - 10.0).abs() < EPS);
    assert!((end.get().v + 30.0).abs() < EPS);

    // Skewed circle must lower to an exact Ellipse.
    assert!(matches!(
        &ir.design.sketch_entities[1].definition,
        EntityDefinition::Free(PlanarCurve::Ellipse { range: None, .. })
    ));
}

#[test]
fn expands_defs_use_and_guards_against_cycles_and_exponential_bombs() {
    let valid_use = svg_doc(
        "xmlns:xlink=\"http://www.w3.org/1999/xlink\" width=\"100mm\" height=\"100mm\" viewBox=\"0 0 100 100\"",
        concat!(
            "<defs>",
            "  <circle id=\"hole\" cx=\"0\" cy=\"0\" r=\"3\"/>",
            "  <symbol id=\"slot\" viewBox=\"0 0 10 10\"><rect x=\"0\" y=\"0\" width=\"10\" height=\"10\"/></symbol>",
            "</defs>",
            "<use href=\"#hole\" x=\"10\" y=\"10\"/>",
            "<use xlink:href=\"#hole\" x=\"30\" y=\"10\" transform=\"translate(5, 0)\"/>",
            "<use href=\"#slot\" x=\"50\" y=\"10\" width=\"20\" height=\"20\"/>",
            "<use href=\"#missing\"/>",
            "<use href=\"https://example.com/ext.svg#part\"/>",
        ),
    );
    let decoded = decode_bytes(&valid_use, DecodeDepth::Design);
    assert_valid_neutral(&decoded);
    // 2 circles + 4 rect edges from symbol = 6 curves
    assert_eq!(decoded.ir().design.sketch_entities.len(), 6);
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|n| SvgLossCode::UseUnresolved.matches(n)));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|n| SvgLossCode::UseExternalRef.matches(n)));

    // Direct and mutual `<use>` cycles must terminate cleanly with UseCycleDetected.
    let cyclic = svg_doc(
        "width=\"100mm\" height=\"100mm\" viewBox=\"0 0 100 100\"",
        concat!(
            "<defs>",
            "  <g id=\"a\"><circle cx=\"5\" cy=\"5\" r=\"2\"/><use href=\"#b\"/></g>",
            "  <g id=\"b\"><use href=\"#a\"/></g>",
            "  <use id=\"self\" href=\"#self\"/>",
            "</defs>",
            "<use href=\"#a\"/>",
            "<use href=\"#self\"/>",
        ),
    );
    let decoded_cycle = decode_bytes(&cyclic, DecodeDepth::Design);
    assert_valid_neutral(&decoded_cycle);
    assert!(decoded_cycle
        .report()
        .losses
        .iter()
        .any(|n| SvgLossCode::UseCycleDetected.matches(n)));

    // Exponential `<use>` expansion bomb (4^10 = 1,048,576) must cap cleanly.
    let mut bomb_defs = String::from("<defs><line id=\"l0\" x1=\"0\" y1=\"0\" x2=\"1\" y2=\"0\"/>");
    for level in 1..=10 {
        let prev = level - 1;
        write!(
            bomb_defs,
            "<g id=\"l{level}\"><use href=\"#l{prev}\"/><use href=\"#l{prev}\"/><use href=\"#l{prev}\"/><use href=\"#l{prev}\"/></g>"
        )
        .expect("write");
    }
    bomb_defs.push_str("</defs><use href=\"#l10\"/>");
    let bomb = svg_doc(
        "width=\"100mm\" height=\"100mm\" viewBox=\"0 0 100 100\"",
        &bomb_defs,
    );
    let decoded_bomb = decode_bytes(&bomb, DecodeDepth::Design);
    assert!(decoded_bomb
        .report()
        .losses
        .iter()
        .any(|n| SvgLossCode::UseExpansionCapped.matches(n)));
}

#[test]
fn emits_explicit_typed_losses_for_non_geometric_svg_features() {
    let bytes = svg_doc(
        "version=\"1.1\" width=\"100mm\" height=\"100mm\" viewBox=\"0 0 100 100\" onload=\"init()\"",
        concat!(
            "<style>.c { stroke: red; stroke-dasharray: 4 2; }</style>",
            "<defs>",
            "  <linearGradient id=\"g1\"><stop offset=\"0%\" stop-color=\"red\"/></linearGradient>",
            "  <filter id=\"f1\"><feGaussianBlur stdDeviation=\"2\"/></filter>",
            "  <path id=\"tp\" d=\"M10 30 L80 30\"/>",
            "</defs>",
            "<rect class=\"c\" x=\"5\" y=\"5\" width=\"20\" height=\"10\" fill=\"url(#g1)\" filter=\"url(#f1)\"/>",
            "<text><textPath href=\"#tp\">Curved label</textPath></text>",
            "<text><textPath href=\"#missing-tp\">Missing label</textPath></text>",
            "<image x=\"0\" y=\"0\" width=\"10\" height=\"10\" href=\"data:image/png;base64,\"/>",
            "<script>console.log(1);</script>",
            "<path d=\"M0 0 L10 10 BAD_TOKEN\"/>",
            "<g transform=\"invalid_fn(1)\"><line x1=\"0\" y1=\"0\" x2=\"5\" y2=\"5\"/></g>",
        ),
    );
    let decoded = decode_bytes(&bytes, DecodeDepth::Design);
    assert_valid_neutral(&decoded);
    let losses = &decoded.report().losses;
    for expected in [
        SvgLossCode::StyleNotTransferred,
        SvgLossCode::PaintServerNotTransferred,
        SvgLossCode::FilterNotTransferred,
        SvgLossCode::TextNotTransferred,
        SvgLossCode::ImageNotTransferred,
        SvgLossCode::ScriptNotTransferred,
        SvgLossCode::PathMalformed,
        SvgLossCode::TransformMalformed,
    ] {
        assert!(
            losses.iter().any(|n| expected.matches(n)),
            "missing expected loss {expected:?} in {losses:#?}"
        );
    }
}

#[test]
fn rejects_malformed_xml_non_utf8_and_foreign_xml_cleanly() {
    let options = DecodeOptions::default();

    let err_utf8 = SvgCodec
        .decode(&mut Cursor::new(&[0xff, 0xfe, 0x00]), &options)
        .expect_err("invalid UTF-8 must fail");
    assert!(matches!(
        err_utf8,
        DecodeFailure::Codec(CodecError::Malformed(_))
    ));

    let err_xml = SvgCodec
        .decode(
            &mut Cursor::new(b"<svg xmlns=\"http://www.w3.org/2000/svg\"><rect"),
            &options,
        )
        .expect_err("truncated XML must fail");
    assert!(matches!(
        err_xml,
        DecodeFailure::Codec(CodecError::Malformed(_))
    ));

    let err_foreign = SvgCodec
        .decode(
            &mut Cursor::new(b"<?xml version=\"1.0\"?><QIFDocument/>"),
            &options,
        )
        .expect_err("foreign XML must return WrongFormat");
    assert!(matches!(
        err_foreign,
        DecodeFailure::Codec(CodecError::WrongFormat(_))
    ));
}

#[test]
fn reports_an_outline_that_crosses_itself() {
    let reported = |d: &str| {
        let svg = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"20mm\" height=\"20mm\"><path d=\"{d}\"/></svg>"
        );
        let decoded = SvgCodec
            .decode(&mut Cursor::new(svg.as_bytes()), &DecodeOptions::default())
            .expect("decode");
        assert!(!decoded.ir().geometry.curves.is_empty(), "{d}");
        let found = decoded
            .report()
            .losses
            .iter()
            .any(|note| SvgLossCode::OutlineCrossesItself.matches(note));
        found
    };
    assert!(reported("M0 0 L10 10 L10 0 L0 8 Z"));
    assert!(reported("M0 0 H8 V8 H0 Z M4 4 H12 V12 H4 Z"));
    // A hole close inside a round outline crosses nothing.
    assert!(!reported(
        "M0 10 A10 10 0 1 0 20 10 A10 10 0 1 0 0 10 Z M0.01 10 A9.99 9.99 0 1 0 19.99 10 A9.99 9.99 0 1 0 0.01 10 Z"
    ));
}

#[test]
fn recursion_depth_part_limit_gives_up_nested_element_and_preserves_siblings() {
    use cadmpeg_core::decode::{DecodePolicy, ResourceLimits};
    use cadmpeg_ir::unknown::part::Cause;

    // XML nesting stays shallow (depth <= 4) so `parse_xml` admits the tree,
    // while `<use>` expansion drives `DomWalker::enter_nested` past 4.
    let bytes = svg_doc(
        "version=\"1.1\" width=\"100mm\" height=\"100mm\" viewBox=\"0 0 100 100\"",
        concat!(
            "<defs>",
            "<g id=\"u1\"><circle cx=\"5\" cy=\"5\" r=\"2\"/></g>",
            "<g id=\"u2\"><use href=\"#u1\"/></g>",
            "<g id=\"u3\"><use href=\"#u2\"/></g>",
            "<g id=\"u4\"><use href=\"#u3\"/></g>",
            "</defs>",
            "<line x1=\"0\" y1=\"0\" x2=\"10\" y2=\"0\"/>",
            "<use href=\"#u4\"/>",
            "<rect x=\"20\" y=\"20\" width=\"10\" height=\"10\"/>",
        ),
    );
    let options = DecodeOptions {
        policy: DecodePolicy {
            limits: ResourceLimits {
                max_recursion_depth: 4,
                ..ResourceLimits::default()
            },
            ..DecodePolicy::default()
        },
        ..DecodeOptions::default()
    };
    let decoded = SvgCodec
        .decode(&mut Cursor::new(&bytes), &options)
        .expect("part-scoped recursion limit must isolate deep subtree");
    // Top-level sibling line (1) + rect (4 edges) survive!
    assert_eq!(decoded.ir().geometry.edges.len(), 5);
    assert!(decoded
        .ir()
        .native
        .namespace_any("svg")
        .and_then(|ns| ns.arenas().get("unknowns"))
        .is_some_and(|arena| !arena.is_empty()));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|note| note.code == Cause::Undecoded.kind()));
}

#[test]
fn session_limit_zero_still_refuses_svg_decode() {
    use cadmpeg_core::decode::{DecodePolicy, LimitScope, ResourceLimits};

    let bytes = svg_doc(
        "version=\"1.1\" width=\"100mm\" height=\"100mm\"",
        "<line x1=\"0\" y1=\"0\" x2=\"10\" y2=\"0\"/>",
    );
    let options = DecodeOptions {
        policy: DecodePolicy {
            limits: ResourceLimits {
                max_entities: 0,
                ..ResourceLimits::default()
            },
            ..DecodePolicy::default()
        },
        ..DecodeOptions::default()
    };
    let err = SvgCodec
        .decode(&mut Cursor::new(&bytes), &options)
        .expect_err("zero max_entities must refuse");
    assert!(matches!(
        err,
        DecodeFailure::Codec(CodecError::ResourceLimit(limit))
            if limit.scope == LimitScope::Session
    ));
}
