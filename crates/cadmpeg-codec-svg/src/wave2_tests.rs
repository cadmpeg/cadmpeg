// SPDX-License-Identifier: Apache-2.0
//! Wave 2 clean-room synthetic tests covering:
//! - SV-1: descendant/child/universal/attribute CSS selectors, specificity,
//!   `currentColor` inheritance, `hsl()`/`hsla()`, and CSS Color 4 syntax
//! - SV-2: `<textPath>` lowering to CADIR `TextLayout::Path` (including
//!   `startOffset`, `side`, nested `<tspan>`, inline reuse, and unresolved fallback)
//! - `<symbol>` + `<use>` `viewBox`/`preserveAspectRatio` scaling, nested
//!   `<svg>` viewports, percentage unit context, and cycle guards
//! - SV-3: honest `svg/filter.not-transferred` reporting for `<clipPath>`,
//!   `<mask>`, and `<filter>`

use cadmpeg_core::decode::DecodeDepth;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::appearance::{Appearance, AppearanceTarget};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ops::sketch::{
    DefiningRole, EntityDefinition, EntityForm, PlanarCurve, TextAlign, TextLayout,
};
use cadmpeg_ir::scalar::Length;
use cadmpeg_ir::topology::{Color, ShellMember};
use cadmpeg_ir::CadIr;

use crate::css::{parse_css_color, Paint, Rgba};
use crate::loss::SvgLossCode;
use crate::test_support::{assert_valid_neutral, decode_bytes, svg_doc};

const EPS: f64 = 1e-4;

fn appearance_rgba_for_edge(ir: &CadIr, edge_index: usize) -> Option<[u8; 4]> {
    let edge_id = &ir.geometry.edges[edge_index].id;
    let body_id = ir
        .geometry
        .shells
        .iter()
        .find(|s| {
            s.members
                .iter()
                .any(|m| matches!(m, ShellMember::WireEdge { id } if id == edge_id))
        })
        .and_then(|s| ir.geometry.regions.iter().find(|r| r.id == s.region))
        .map(|r| &r.body);
    let binding = ir
        .model
        .appearance_bindings
        .iter()
        .find(|b| matches!(&b.target.entity, AppearanceTarget::Edge(id) if id == edge_id))
        .or_else(|| {
            let bid = body_id?;
            ir.model
                .appearance_bindings
                .iter()
                .find(|b| matches!(&b.target.entity, AppearanceTarget::Body(id) if id == bid))
        })?;
    let app: &Appearance = ir
        .model
        .appearances
        .iter()
        .find(|a| a.id == binding.appearance)?;
    app.base_color.map(Color::to_rgba8)
}

#[test]
fn css_extended_selectors_combinators_attributes_and_specificity() {
    let bytes = svg_doc(
        "width=\"100mm\" height=\"100mm\" viewBox=\"0 0 100 100\"",
        concat!(
            "<style>",
            "  * { stroke: #111111; }",
            "  line { stroke: #222222; }",
            "  g line { stroke: #0000ff; }",
            "  g.outer > line { stroke: #00ff00; }",
            "  g.outer > line[data-kind] { stroke: #ff0000; }",
            "  g.outer line[data-kind=\"cut\"] { stroke: #ffff00; }",
            "  g line[data-tags~=\"fast\"] { stroke: #00ffff; }",
            "  line[data-tags~=\"slow\"][data-kind=\"engrave\"] { stroke: #ff00ff; }",
            "  g.quoted > line[data-note=\"a,b > c\"], circle.extra { stroke: #336699; }",
            "  #winner line { stroke: #abcdef; }",
            "  g > line.tie { stroke: #123456; }",
            "  g line.tie { stroke: #654321; }",
            "</style>",
            "<g class=\"outer\">",
            // 0: g.outer > line (0,1,2) beats g line (0,0,2) -> #00ff00
            "  <line x1=\"0\" y1=\"0\" x2=\"10\" y2=\"0\"/>",
            // 1: g.outer > line[data-kind] (0,2,2) -> #ff0000
            "  <line data-kind=\"score\" x1=\"0\" y1=\"10\" x2=\"10\" y2=\"10\"/>",
            // 2: g.outer line[data-kind=\"cut\"] (0,2,2) later order -> #ffff00
            "  <line data-kind=\"cut\" x1=\"0\" y1=\"15\" x2=\"10\" y2=\"15\"/>",
            // 3: g line[data-tags~=\"fast\"] (0,1,2) ties g.outer > line (0,1,2) -> later order #00ffff
            "  <line data-tags=\"lead fast end\" x1=\"0\" y1=\"20\" x2=\"10\" y2=\"20\"/>",
            // 4: nested inside inner <g>: emitted after outer group's own edges;
            //    only g line (0,0,2) matches, NOT g.outer > line -> #0000ff
            "  <g><line x1=\"0\" y1=\"5\" x2=\"10\" y2=\"5\"/></g>",
            "</g>",
            "<g>",
            "  <line data-tags=\"a slow\" data-kind=\"engrave\" x1=\"0\" y1=\"25\" x2=\"10\" y2=\"25\"/>",
            "</g>",
            // 6: quoted comma & angle bracket inside attr value -> #336699
            "<g class=\"quoted\">",
            "  <line data-note=\"a,b > c\" x1=\"0\" y1=\"30\" x2=\"10\" y2=\"30\"/>",
            "</g>",
            // 7: #winner line (1,0,1) beats g.outer line[data-kind=\"cut\"] (0,2,2) -> #abcdef
            "<g id=\"winner\" class=\"outer\">",
            "  <line data-kind=\"cut\" x1=\"0\" y1=\"35\" x2=\"10\" y2=\"35\"/>",
            "</g>",
            // 8: tie specificity (0,1,2) -> later source order `g line.tie` wins -> #654321
            "<g>",
            "  <line class=\"tie\" x1=\"0\" y1=\"40\" x2=\"10\" y2=\"40\"/>",
            "</g>",
        ),
    );

    let decoded = decode_bytes(&bytes, DecodeDepth::Design);
    assert_valid_neutral(&decoded);
    assert!(
        !decoded
            .report()
            .losses
            .iter()
            .any(|n| SvgLossCode::StyleNotTransferred.matches(n)),
        "unexpected style loss for supported Wave 2 selectors: {:?}",
        decoded.report().losses
    );

    let ir = decoded.ir();
    assert_eq!(ir.geometry.edges.len(), 9);
    let expected = [
        [0x00, 0xff, 0x00, 0xff],
        [0xff, 0x00, 0x00, 0xff],
        [0xff, 0xff, 0x00, 0xff],
        [0x00, 0xff, 0xff, 0xff],
        [0x00, 0x00, 0xff, 0xff],
        [0xff, 0x00, 0xff, 0xff],
        [0x33, 0x66, 0x99, 0xff],
        [0xab, 0xcd, 0xef, 0xff],
        [0x65, 0x43, 0x21, 0xff],
    ];
    for (idx, exp) in expected.into_iter().enumerate() {
        assert_eq!(
            appearance_rgba_for_edge(ir, idx),
            Some(exp),
            "edge {idx} color mismatch"
        );
    }
}

#[test]
fn css_hsl_hsla_color4_syntax_and_current_color_inheritance() {
    // Legacy and CSS Color 4 HSL/HSLA forms.
    assert_eq!(
        parse_css_color("hsl(0, 100%, 50%)"),
        Paint::Color(Rgba {
            r: 255,
            g: 0,
            b: 0,
            a: 255
        })
    );
    assert_eq!(
        parse_css_color("hsl(120deg 100% 50%)"),
        Paint::Color(Rgba {
            r: 0,
            g: 255,
            b: 0,
            a: 255
        })
    );
    assert_eq!(
        parse_css_color("hsl(-120, 100%, 50%)"),
        Paint::Color(Rgba {
            r: 0,
            g: 0,
            b: 255,
            a: 255
        })
    );
    assert_eq!(
        parse_css_color("hsl(0.5turn 100% 50% / 50%)"),
        Paint::Color(Rgba {
            r: 0,
            g: 255,
            b: 255,
            a: 128
        })
    );
    assert_eq!(
        parse_css_color("hsla(200grad, 100%, 50%, 0.5)"),
        Paint::Color(Rgba {
            r: 0,
            g: 255,
            b: 255,
            a: 128
        })
    );
    assert_eq!(
        parse_css_color("hsl(6.283185307179586rad 100% 50%)"),
        Paint::Color(Rgba {
            r: 255,
            g: 0,
            b: 0,
            a: 255
        })
    );
    // CSS Color 4 space-separated rgb() with slash alpha.
    assert_eq!(
        parse_css_color("rgb(255 128 0 / 0.5)"),
        Paint::Color(Rgba {
            r: 255,
            g: 128,
            b: 0,
            a: 128
        })
    );
    assert_eq!(
        parse_css_color("rgb(50% 0% 100%)"),
        Paint::Color(Rgba {
            r: 128,
            g: 0,
            b: 255,
            a: 255
        })
    );

    // Inherit `color: hsl(...)` across nested `<g>` and resolve `currentColor`.
    let bytes = svg_doc(
        "width=\"100mm\" height=\"100mm\" viewBox=\"0 0 100 100\"",
        concat!(
            "<style>g.accent { color: hsl(120 100% 50% / 50%); }</style>",
            "<g class=\"accent\">",
            "  <g>",
            "    <line x1=\"0\" y1=\"0\" x2=\"10\" y2=\"0\" stroke=\"currentColor\"/>",
            "    <line x1=\"0\" y1=\"10\" x2=\"10\" y2=\"10\" style=\"color: rgb(255 0 0 / 100%); stroke: currentColor\"/>",
            "  </g>",
            "</g>",
        ),
    );
    let decoded = decode_bytes(&bytes, DecodeDepth::Design);
    assert_valid_neutral(&decoded);
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|n| SvgLossCode::StyleNotTransferred.matches(n)));
    assert_eq!(
        appearance_rgba_for_edge(decoded.ir(), 0),
        Some([0, 255, 0, 128])
    );
    assert_eq!(
        appearance_rgba_for_edge(decoded.ir(), 1),
        Some([255, 0, 0, 255])
    );
}

#[test]
fn lowers_textpath_to_cadir_text_layout_path_and_reuses_inline_curves() {
    let bytes = svg_doc(
        "xmlns:xlink=\"http://www.w3.org/1999/xlink\" width=\"100mm\" height=\"100mm\" viewBox=\"0 0 100 100\"",
        concat!(
            "<defs>",
            "  <path id=\"guide\" d=\"M10 20 L90 20\"/>",
            "</defs>",
            "<text font-family=\"Sans\" font-size=\"8\">",
            "  <textPath href=\"#guide\" startOffset=\"25%\" side=\"right\" text-anchor=\"middle\">",
            "    Top <tspan font-size=\"1em\">Label</tspan>",
            "  </textPath>",
            "</text>",
            "<g>",
            "  <path id=\"inline\" d=\"M0 50 L40 50\"/>",
            "  <text font-size=\"6\"><textPath xlink:href=\"#inline\" startOffset=\"10\">Inline</textPath></text>",
            "</g>",
        ),
    );
    let decoded = decode_bytes(&bytes, DecodeDepth::Design);
    assert_valid_neutral(&decoded);
    assert!(
        !decoded
            .report()
            .losses
            .iter()
            .any(|n| SvgLossCode::TextNotTransferred.matches(n)),
        "resolved <textPath> must clear TextNotTransferred: {:?}",
        decoded.report().losses
    );

    let ir = decoded.ir();
    let texts: Vec<_> = ir
        .design
        .sketch_entities
        .iter()
        .filter_map(|ent| match &ent.definition {
            EntityDefinition::Defined { form, .. } => match form.as_ref() {
                EntityForm::Text(t) => Some((ent, t.as_ref())),
                _ => None,
            },
            EntityDefinition::Free(_) => None,
        })
        .collect();
    assert_eq!(texts.len(), 2);

    // First textPath references <defs><path id="guide"> with construction curve in same sketch.
    let (tp1_ent, tp1) = texts
        .iter()
        .find(|(_, t)| t.text.content.as_str() == "Top Label")
        .expect("Top Label textPath");
    assert_eq!(
        tp1.text.font.as_ref().map(NonBlankString::as_str),
        Some("Sans")
    );
    let h1 = tp1
        .text
        .height
        .as_ref()
        .and_then(Dimension::literal)
        .map(Length::get)
        .expect("height");
    assert!((h1 - 8.0).abs() < EPS);
    assert_eq!(tp1.text.horizontal, Some(TextAlign::Center));
    let Some(TextLayout::Path { curve, reversed }) = &tp1.layout else {
        panic!("expected TextLayout::Path, got {:?}", tp1.layout);
    };
    assert_eq!(*reversed, Some(true));
    let guide_ent = ir
        .design
        .sketch_entities
        .iter()
        .find(|e| &e.id == curve)
        .expect("guide curve entity");
    assert_eq!(guide_ent.sketch, tp1_ent.sketch);
    assert_eq!(guide_ent.construction, Some(true));
    // Anchor at 25% of (10,20)->(90,20) = SVG (30, 20) -> CAD XY (30, -20).
    let anchor1 = ir
        .design
        .sketch_entities
        .iter()
        .find(|e| {
            e.roles
                .iter()
                .any(|r| r.of == tp1_ent.id && r.role == DefiningRole::Anchor)
        })
        .expect("anchor 1");
    let EntityDefinition::Free(PlanarCurve::Point(p1)) = &anchor1.definition else {
        panic!("expected anchor point");
    };
    assert!((p1.get().u - 30.0).abs() < EPS, "u={}", p1.get().u);
    assert!((p1.get().v + 20.0).abs() < EPS, "v={}", p1.get().v);

    // Second textPath reuses the existing inline non-construction curve entity.
    let (tp2_ent, tp2) = texts
        .iter()
        .find(|(_, t)| t.text.content.as_str() == "Inline")
        .expect("Inline textPath");
    let Some(TextLayout::Path {
        curve: inline_curve_id,
        reversed: rev2,
    }) = &tp2.layout
    else {
        panic!("expected TextLayout::Path for inline");
    };
    assert_eq!(*rev2, None);
    let inline_ent = ir
        .design
        .sketch_entities
        .iter()
        .find(|e| &e.id == inline_curve_id)
        .expect("inline curve entity");
    assert_eq!(inline_ent.sketch, tp2_ent.sketch);
    assert_ne!(inline_ent.construction, Some(true));
    // Anchor at startOffset=10 along (0,50)->(40,50) -> CAD XY (10, -50).
    let anchor2 = ir
        .design
        .sketch_entities
        .iter()
        .find(|e| {
            e.roles
                .iter()
                .any(|r| r.of == tp2_ent.id && r.role == DefiningRole::Anchor)
        })
        .expect("anchor 2");
    let EntityDefinition::Free(PlanarCurve::Point(p2)) = &anchor2.definition else {
        panic!("expected anchor point");
    };
    assert!((p2.get().u - 10.0).abs() < EPS, "u={}", p2.get().u);
    assert!((p2.get().v + 50.0).abs() < EPS, "v={}", p2.get().v);
}

#[test]
fn unresolved_and_non_path_textpath_keep_text_not_transferred_loss() {
    let bytes = svg_doc(
        "width=\"100mm\" height=\"100mm\" viewBox=\"0 0 100 100\"",
        concat!(
            "<defs><rect id=\"not-a-path\" width=\"50\" height=\"20\"/></defs>",
            "<text><textPath href=\"#missing\">Missing</textPath></text>",
            "<text><textPath href=\"#not-a-path\">Wrong tag</textPath></text>",
            "<text><textPath href=\"https://example.com/p.svg#p\">External</textPath></text>",
        ),
    );
    let decoded = decode_bytes(&bytes, DecodeDepth::Design);
    assert_valid_neutral(&decoded);
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|n| SvgLossCode::TextNotTransferred.matches(n)));
    assert!(decoded
        .ir()
        .design
        .sketch_entities
        .iter()
        .all(|e| !matches!(
            &e.definition,
            EntityDefinition::Defined { form, .. } if matches!(form.as_ref(), EntityForm::Text(_))
        )));
}

#[test]
fn symbol_use_viewbox_preserve_aspect_ratio_and_nested_svg_viewports() {
    let bytes = svg_doc(
        "width=\"200mm\" height=\"100mm\" viewBox=\"0 0 200 100\"",
        concat!(
            "<defs>",
            // Symbol with viewBox 0..10 x 0..10, xMaxYMin meet
            "  <symbol id=\"sym-meet\" viewBox=\"0 0 10 10\" preserveAspectRatio=\"xMaxYMin meet\">",
            "    <line x1=\"0\" y1=\"0\" x2=\"100%\" y2=\"0\"/>",
            "  </symbol>",
            // Symbol with preserveAspectRatio="none"
            "  <symbol id=\"sym-none\" viewBox=\"0 0 10 10\" preserveAspectRatio=\"none\">",
            "    <line x1=\"0\" y1=\"0\" x2=\"10\" y2=\"10\"/>",
            "  </symbol>",
            // Nested svg targeted by <use> overriding width/height
            "  <svg id=\"icon\" viewBox=\"0 0 10 10\" width=\"10\" height=\"10\">",
            "    <line x1=\"0\" y1=\"0\" x2=\"10\" y2=\"0\"/>",
            "  </svg>",
            // Mutual cycle
            "  <g id=\"cyc-a\"><use href=\"#cyc-b\"/></g>",
            "  <g id=\"cyc-b\"><use href=\"#cyc-a\"/></g>",
            "</defs>",
            // Placed at (10, 20), box 40x20: meet scale = 2.0, extra_x = 20 -> x in [30, 50], y = 20 -> CAD y = -20.
            "<use href=\"#sym-meet\" x=\"10\" y=\"20\" width=\"40\" height=\"20\"/>",
            // Placed at (0, 0), box 40x20: none -> (0,0) to (40,20) -> CAD (0,0) to (40,-20).
            "<use href=\"#sym-none\" x=\"0\" y=\"0\" width=\"40\" height=\"20\"/>",
            // <use> overrides icon width/height to 50x50 -> (100,0) to (150,0).
            "<use href=\"#icon\" x=\"100\" y=\"0\" width=\"50\" height=\"50\"/>",
            // Nested <svg> with explicit x, y, width, height, viewBox.
            "<svg x=\"50\" y=\"10\" width=\"40\" height=\"20\" viewBox=\"0 0 20 10\">",
            "  <line x1=\"0\" y1=\"0\" x2=\"100%\" y2=\"100%\"/>",
            "</svg>",
            // Nested <svg> omitting width/height inherits parent viewport (200x100) with viewBox 0 0 100 50 -> scale 2.0.
            "<svg x=\"0\" y=\"0\" viewBox=\"0 0 100 50\">",
            "  <line x1=\"10\" y1=\"5\" x2=\"20\" y2=\"5\"/>",
            "</svg>",
            // Trigger cycle guard.
            "<use href=\"#cyc-a\"/>",
        ),
    );
    let decoded = decode_bytes(&bytes, DecodeDepth::Design);
    assert_valid_neutral(&decoded);
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|n| SvgLossCode::UseCycleDetected.matches(n)));

    let lines: Vec<([f64; 2], [f64; 2])> = decoded
        .ir()
        .design
        .sketch_entities
        .iter()
        .filter_map(|e| match &e.definition {
            EntityDefinition::Free(PlanarCurve::Line { start, end }) => {
                Some(([start.get().u, start.get().v], [end.get().u, end.get().v]))
            }
            _ => None,
        })
        .collect();
    assert_eq!(lines.len(), 5, "got lines: {lines:?}");

    let near = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).abs() < EPS && (a[1] - b[1]).abs() < EPS;
    assert!(lines
        .iter()
        .any(|&(s, e)| near(s, [30.0, -20.0]) && near(e, [50.0, -20.0])));
    assert!(lines
        .iter()
        .any(|&(s, e)| near(s, [0.0, 0.0]) && near(e, [40.0, -20.0])));
    assert!(lines
        .iter()
        .any(|&(s, e)| near(s, [100.0, 0.0]) && near(e, [150.0, 0.0])));
    assert!(lines
        .iter()
        .any(|&(s, e)| near(s, [50.0, -10.0]) && near(e, [90.0, -30.0])));
    assert!(lines
        .iter()
        .any(|&(s, e)| near(s, [20.0, -10.0]) && near(e, [40.0, -10.0])));
}

#[test]
fn unsupported_css_selectors_and_clip_mask_filter_report_honest_losses() {
    let deep_sel = vec!["g"; 40].join(" > ");
    let body = format!(
        concat!(
            "<style>",
            "  {deep} {{ stroke: red; }}",
            "  line + line {{ stroke: blue; }}",
            "  line:hover {{ stroke: green; }}",
            "  line[data-a^=\"x\"] {{ stroke: yellow; }}",
            "  line[unclosed {{ stroke: cyan; }}",
            "</style>",
            "<defs>",
            "  <clipPath id=\"cp\"><rect width=\"50\" height=\"50\"/></clipPath>",
            "  <mask id=\"mk\"><rect width=\"50\" height=\"50\"/></mask>",
            "  <filter id=\"fl\"/>",
            "</defs>",
            "<rect width=\"20\" height=\"20\" clip-path=\"url(#cp)\"/>",
            "<rect width=\"20\" height=\"20\" mask=\"url(#mk)\"/>",
            "<rect width=\"20\" height=\"20\" filter=\"url(#fl)\"/>",
        ),
        deep = deep_sel
    );
    let bytes = svg_doc(
        "width=\"100mm\" height=\"100mm\" viewBox=\"0 0 100 100\"",
        &body,
    );
    let decoded = decode_bytes(&bytes, DecodeDepth::Design);
    assert_valid_neutral(&decoded);
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|n| SvgLossCode::StyleNotTransferred.matches(n)));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|n| SvgLossCode::FilterNotTransferred.matches(n)));
}
