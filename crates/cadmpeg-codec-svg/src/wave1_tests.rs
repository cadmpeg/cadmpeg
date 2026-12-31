// SPDX-License-Identifier: Apache-2.0
//! Wave 1 tests covering SV-1 (CSS `<style>` cascade, colors, appearances,
//! Inkscape layers), SV-2 (`<text>` / `<tspan>` lowering and `<textPath>` loss),
//! SV-3 (compound `<path>` `fill-rule` outer/hole classification), and hostile
//! `<style>` bounds.

use std::fmt::Write as _;

use cadmpeg_core::decode::DecodeDepth;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::appearance::{Appearance, AppearanceTarget};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ops::sketch::{
    DefiningRole, EntityDefinition, EntityForm, PlanarCurve, SketchLoop, TextAlign,
    TextHorizontalBox,
};
use cadmpeg_ir::design::selection::BoundaryUse;
use cadmpeg_ir::presentation::PresentationItem;
use cadmpeg_ir::scalar::Length;
use cadmpeg_ir::topology::{Color, ShellMember};
use cadmpeg_ir::CadIr;

use crate::css::{parse_css_color, Paint, Rgba};
use crate::loops::{loop_segments, signed_area, LoopEdge, LoopRole, LoweredCurve, LoweredLoop};
use crate::loss::SvgLossCode;
use crate::test_support::{assert_valid_neutral, decode_bytes, svg_doc};

const EPS: f64 = 1e-5;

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

fn loop_signed_area_mm(ir: &CadIr, loop_index: usize) -> f64 {
    let sketch = &ir.design.sketches[0];
    let SketchLoop::Boundary(uses) = &sketch.loops[loop_index] else {
        panic!("expected SketchLoop::Boundary at {loop_index}");
    };
    let mut curves = Vec::new();
    let mut edges = Vec::new();
    for (i, bu) in uses.iter().enumerate() {
        let Some(curve) = entity_to_lowered(ir, bu) else {
            continue;
        };
        curves.push(curve);
        edges.push(LoopEdge {
            curve_index: i,
            reversed: bu.reversed.unwrap_or(false),
        });
    }
    let lp = LoweredLoop {
        edges,
        role: LoopRole::Outer,
    };
    signed_area(&loop_segments(&curves, &lp))
}

fn entity_to_lowered(ir: &CadIr, bu: &BoundaryUse) -> Option<LoweredCurve> {
    let ent = ir
        .design
        .sketch_entities
        .iter()
        .find(|e| e.id == bu.entity)?;
    let EntityDefinition::Free(curve) = &ent.definition else {
        return None;
    };
    match curve {
        PlanarCurve::Line { start, end } => Some(LoweredCurve::Line {
            start: [start.get().u, start.get().v],
            end: [end.get().u, end.get().v],
        }),
        PlanarCurve::Circle { center, radius } => Some(LoweredCurve::Circle {
            center: [center.get().u, center.get().v],
            radius: radius.get(),
        }),
        PlanarCurve::Arc {
            center,
            radius,
            start,
            end,
        } => Some(LoweredCurve::Arc {
            center: [center.get().u, center.get().v],
            radius: radius.get(),
            start: start.get(),
            end: end.get(),
        }),
        PlanarCurve::Ellipse {
            center,
            major,
            radii,
            range,
        } => Some(LoweredCurve::Ellipse {
            center: [center.get().u, center.get().v],
            major: major.get(),
            radii: [radii[0].get(), radii[1].get()],
            range: range.map(|[a, b]| [a.get(), b.get()]),
        }),
        _ => None,
    }
}

#[test]
fn css_cascade_respects_inheritance_specificity_inline_and_important() {
    let bytes = svg_doc(
        "width=\"100mm\" height=\"100mm\" viewBox=\"0 0 100 100\"",
        concat!(
            "<style>",
            "  /* element, class, compound, id, comma selector, ignored at-rule */",
            "  @media screen { line { stroke: white; } }",
            "  line { stroke: #0000ff; }",
            "  .cls { stroke: #008000; }",
            "  line.cls { stroke: #ff0000; }",
            "  #special { stroke: #ffff00; }",
            "  .imp { stroke: #00ffff !important; }",
            "  .grp1, .grp2 { stroke: #ff00ff; }",
            "</style>",
            // 0: inherited stroke from <g>
            "<g stroke=\"navy\">",
            "  <line x1=\"0\" y1=\"0\" x2=\"10\" y2=\"0\"/>",
            "</g>",
            // 1: presentation attr overrides inherited
            // 2: tag rule overrides presentation attr
            // 3: .cls overrides tag
            // 4: line.cls (0,1,1) overrides .cls (0,1,0)
            // 5: #special (1,0,0) overrides line.cls
            // 6: inline style overrides #special
            // 7: <style> !important overrides inline normal
            // 8: inline !important overrides <style> !important
            // 9: comma selector
            "<g>",
            "  <line x1=\"0\" y1=\"10\" x2=\"10\" y2=\"10\" stroke=\"orange\"/>",
            "  <line class=\"cls\" x1=\"0\" y1=\"20\" x2=\"10\" y2=\"20\" stroke=\"orange\"/>",
            "  <line id=\"special\" class=\"cls\" x1=\"0\" y1=\"30\" x2=\"10\" y2=\"30\" stroke=\"orange\"/>",
            "  <line id=\"special\" class=\"cls\" style=\"stroke: #112233\" x1=\"0\" y1=\"40\" x2=\"10\" y2=\"40\"/>",
            "  <line class=\"imp\" style=\"stroke: #445566\" x1=\"0\" y1=\"50\" x2=\"10\" y2=\"50\"/>",
            "  <line class=\"imp\" style=\"stroke: #778899 !important\" x1=\"0\" y1=\"60\" x2=\"10\" y2=\"60\"/>",
            "  <line class=\"grp2\" x1=\"0\" y1=\"70\" x2=\"10\" y2=\"70\"/>",
            "</g>",
        ),
    );
    let decoded = decode_bytes(&bytes, DecodeDepth::Design);
    assert_valid_neutral(&decoded);
    let ir = decoded.ir();
    assert_eq!(ir.geometry.edges.len(), 8);

    // Body 0 has edge 0 (`line` rule overrides inherited navy -> blue #0000ff)
    assert_eq!(
        appearance_rgba_for_edge(ir, 0),
        Some([0x00, 0x00, 0xff, 0xff])
    );
    // Edge 1: tag `line` rule beats presentation attr `orange` -> blue
    assert_eq!(
        appearance_rgba_for_edge(ir, 1),
        Some([0x00, 0x00, 0xff, 0xff])
    );
    // Edge 2: compound `line.cls` (0,1,1) beats `.cls` (0,1,0) -> red
    assert_eq!(
        appearance_rgba_for_edge(ir, 2),
        Some([0xff, 0x00, 0x00, 0xff])
    );
    // Edge 3: `#special` (1,0,0) beats `line.cls` -> yellow
    assert_eq!(
        appearance_rgba_for_edge(ir, 3),
        Some([0xff, 0xff, 0x00, 0xff])
    );
    // Edge 4: inline style beats `#special` -> #112233
    assert_eq!(
        appearance_rgba_for_edge(ir, 4),
        Some([0x11, 0x22, 0x33, 0xff])
    );
    // Edge 5: `<style> !important` beats inline normal -> cyan
    assert_eq!(
        appearance_rgba_for_edge(ir, 5),
        Some([0x00, 0xff, 0xff, 0xff])
    );
    // Edge 6: inline `!important` beats `<style> !important` -> #778899
    assert_eq!(
        appearance_rgba_for_edge(ir, 6),
        Some([0x77, 0x88, 0x99, 0xff])
    );
    // Edge 7: comma selector `.grp2` -> magenta
    assert_eq!(
        appearance_rgba_for_edge(ir, 7),
        Some([0xff, 0x00, 0xff, 0xff])
    );

    // `@media` at-rule was ignored safely and reported via StyleNotTransferred.
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|n| SvgLossCode::StyleNotTransferred.matches(n)));
}

#[test]
fn parses_numeric_colors_core_keywords_and_reports_unknown_paint() {
    assert_eq!(
        parse_css_color("#f0a"),
        Paint::Color(Rgba {
            r: 255,
            g: 0,
            b: 170,
            a: 255
        })
    );
    assert_eq!(
        parse_css_color("#0f08"),
        Paint::Color(Rgba {
            r: 0,
            g: 255,
            b: 0,
            a: 136
        })
    );
    assert_eq!(
        parse_css_color("#123456"),
        Paint::Color(Rgba {
            r: 0x12,
            g: 0x34,
            b: 0x56,
            a: 255
        })
    );
    assert_eq!(
        parse_css_color("#12345680"),
        Paint::Color(Rgba {
            r: 0x12,
            g: 0x34,
            b: 0x56,
            a: 0x80
        })
    );
    assert_eq!(
        parse_css_color("rgb(100%, 0%, 50%)"),
        Paint::Color(Rgba {
            r: 255,
            g: 0,
            b: 128,
            a: 255
        })
    );
    assert_eq!(
        parse_css_color("rgba(10, 20, 30, 0.5)"),
        Paint::Color(Rgba {
            r: 10,
            g: 20,
            b: 30,
            a: 128
        })
    );
    assert_eq!(
        parse_css_color("rgb(10 20 30 / 50%)"),
        Paint::Color(Rgba {
            r: 10,
            g: 20,
            b: 30,
            a: 128
        })
    );
    assert_eq!(parse_css_color("none"), Paint::None);
    assert_eq!(parse_css_color("currentColor"), Paint::CurrentColor);
    assert_eq!(
        parse_css_color("transparent"),
        Paint::Color(Rgba {
            r: 0,
            g: 0,
            b: 0,
            a: 0
        })
    );
    assert_eq!(parse_css_color("url(#grad)"), Paint::Server);
    assert_eq!(parse_css_color("rebeccapurple"), Paint::Unknown);
    assert_eq!(
        parse_css_color("teal"),
        Paint::Color(Rgba {
            r: 0,
            g: 128,
            b: 128,
            a: 255
        })
    );

    // Unrecognized paint keyword + url(#...) paint server report honest losses,
    // and identical resolved colors deduplicate to a single Appearance asset.
    let bytes = svg_doc(
        "width=\"100mm\" height=\"100mm\" viewBox=\"0 0 100 100\"",
        concat!(
            "<g color=\"red\" opacity=\"0.5\">",
            "  <line x1=\"0\" y1=\"0\" x2=\"10\" y2=\"0\" stroke=\"currentColor\"/>",
            "  <line x1=\"0\" y1=\"10\" x2=\"10\" y2=\"10\" stroke=\"#ff0000\"/>",
            "</g>",
            "<rect x=\"20\" y=\"20\" width=\"10\" height=\"10\" fill=\"rebeccapurple\" stroke=\"url(#g1)\"/>",
        ),
    );
    let decoded = decode_bytes(&bytes, DecodeDepth::Design);
    assert_valid_neutral(&decoded);
    let ir = decoded.ir();
    assert_eq!(ir.model.appearances.len(), 1);
    assert_eq!(
        ir.model.appearances[0]
            .base_color
            .expect("color")
            .to_rgba8(),
        [255, 0, 0, 128]
    );
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|n| SvgLossCode::StyleNotTransferred.matches(n)));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|n| SvgLossCode::PaintServerNotTransferred.matches(n)));
}

#[test]
fn projects_inkscape_layers_and_respects_display_none_and_visibility_hidden() {
    let bytes = svg_doc(
        "xmlns:inkscape=\"http://www.inkscape.org/namespaces/inkscape\" width=\"100mm\" height=\"100mm\" viewBox=\"0 0 100 100\"",
        concat!(
            "<g id=\"layer1\" inkscape:groupmode=\"layer\" inkscape:label=\"Cuts\">",
            "  <line x1=\"0\" y1=\"0\" x2=\"20\" y2=\"0\" stroke=\"red\"/>",
            "  <g id=\"sub_hidden\" inkscape:label=\"HiddenSub\" style=\"visibility: hidden\">",
            "    <line x1=\"0\" y1=\"10\" x2=\"20\" y2=\"10\" stroke=\"blue\"/>",
            "  </g>",
            "</g>",
            "<g id=\"layer2\" inkscape:groupmode=\"layer\" inkscape:label=\"Suppressed\" style=\"display: none\">",
            "  <circle cx=\"50\" cy=\"50\" r=\"10\" stroke=\"green\"/>",
            "</g>",
        ),
    );
    let decoded = decode_bytes(&bytes, DecodeDepth::Design);
    assert_valid_neutral(&decoded);
    let ir = decoded.ir();

    // Suppressed `display: none` layer emits zero geometry edges!
    assert_eq!(ir.geometry.edges.len(), 2);

    // Three layers: HiddenSub (child of Cuts), Cuts, Suppressed.
    let cuts = ir
        .model
        .presentation_layers
        .iter()
        .find(|l| l.name == "Cuts")
        .expect("Cuts layer");
    let hidden_sub = ir
        .model
        .presentation_layers
        .iter()
        .find(|l| l.name == "HiddenSub")
        .expect("HiddenSub layer");
    let suppressed = ir
        .model
        .presentation_layers
        .iter()
        .find(|l| l.name == "Suppressed")
        .expect("Suppressed layer");

    assert_eq!(cuts.visible, Some(true));
    assert!(!cuts.items.is_empty());
    assert!(cuts
        .items
        .iter()
        .all(|item| matches!(item.entity, PresentationItem::Body { .. })));

    assert_eq!(hidden_sub.parent.as_ref(), Some(&cuts.id));
    assert_eq!(hidden_sub.visible, Some(false));
    assert!(!hidden_sub.items.is_empty());

    assert_eq!(suppressed.visible, Some(false));
    assert!(suppressed.items.is_empty());

    // Binding on visibility:hidden edge records visible = Some(false).
    let hidden_binding = ir
        .model
        .appearance_bindings
        .iter()
        .find(|b| b.visible == Some(false));
    assert!(
        hidden_binding.is_some(),
        "expected hidden appearance binding"
    );
}

#[test]
fn lowers_text_and_nested_tspan_and_keeps_loss_for_text_path() {
    let bytes = svg_doc(
        "width=\"100mm\" height=\"100mm\" viewBox=\"0 0 100 100\"",
        concat!(
            "<style>.label { font-family: 'Helvetica', sans-serif; font-size: 10; text-anchor: middle; }</style>",
            "<g transform=\"translate(10, 20)\">",
            "  <text class=\"label\" x=\"5\" y=\"5\" dx=\"2\" dy=\"3\" rotate=\"0\">Part <tspan font-size=\"0.8em\">A1</tspan></text>",
            "</g>",
            "<defs><path id=\"arc\" d=\"M0 0 L50 0\"/></defs>",
            "<text><textPath href=\"#arc\">Along curve</textPath></text>",
            "<text><textPath href=\"#missing\">Missing curve</textPath></text>",
        ),
    );
    let decoded = decode_bytes(&bytes, DecodeDepth::Design);
    assert_valid_neutral(&decoded);
    let ir = decoded.ir();

    // Find the lowered "Part A1" SketchText entity and its Anchor entity.
    let (text_ent, sketch_text) = ir
        .design
        .sketch_entities
        .iter()
        .find_map(|ent| match &ent.definition {
            EntityDefinition::Defined { form, .. } => match form.as_ref() {
                EntityForm::Text(t) if t.text.content.as_str() == "Part A1" => {
                    Some((ent, t.as_ref()))
                }
                _ => None,
            },
            EntityDefinition::Free(_) => None,
        })
        .expect("lowered Part A1 SketchText entity");

    assert_eq!(sketch_text.text.content.as_str(), "Part A1");
    assert_eq!(
        sketch_text.text.font.as_ref().map(NonBlankString::as_str),
        Some("Helvetica")
    );
    let height = sketch_text
        .text
        .height
        .as_ref()
        .expect("font height")
        .literal()
        .expect("literal height")
        .get();
    assert!((height - 10.0).abs() < EPS, "height={height}");
    assert_eq!(sketch_text.text.horizontal, Some(TextAlign::Center));
    assert_eq!(
        sketch_text.text.horizontal_box,
        Some(TextHorizontalBox::Pen)
    );

    let anchor_ent = ir
        .design
        .sketch_entities
        .iter()
        .find(|e| {
            e.roles
                .iter()
                .any(|r| r.of == text_ent.id && r.role == DefiningRole::Anchor)
        })
        .expect("anchor entity");
    assert_eq!(anchor_ent.construction, Some(true));
    let EntityDefinition::Free(PlanarCurve::Point(pt)) = &anchor_ent.definition else {
        panic!("expected anchor point");
    };
    // SVG (10+5+2, 20+5+3) = (17, 28) -> CAD XY flipped (17, -28)
    assert!((pt.get().u - 17.0).abs() < EPS, "u={}", pt.get().u);
    assert!((pt.get().v + 28.0).abs() < EPS, "v={}", pt.get().v);

    // Unresolved `<textPath href="#missing">` still emits honest TextNotTransferred loss.
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|n| SvgLossCode::TextNotTransferred.matches(n)));

    // Plain `<text>`/`<tspan>` without `<textPath>` must NOT emit TextNotTransferred,
    // and physical `font-size="10mm"` without viewBox converts directly to 10.0 mm.
    let plain_text = svg_doc(
        "width=\"100mm\" height=\"100mm\"",
        "<text x=\"10\" y=\"10\" font-size=\"10mm\">Only <tspan>plain</tspan> text</text>",
    );
    let plain_decoded = decode_bytes(&plain_text, DecodeDepth::Design);
    assert_valid_neutral(&plain_decoded);
    let plain_height = plain_decoded
        .ir()
        .design
        .sketch_entities
        .iter()
        .find_map(|ent| match &ent.definition {
            EntityDefinition::Defined { form, .. } => match form.as_ref() {
                EntityForm::Text(t) => t
                    .text
                    .height
                    .as_ref()
                    .and_then(Dimension::literal)
                    .map(Length::get),
                _ => None,
            },
            EntityDefinition::Free(_) => None,
        })
        .expect("plain text height");
    assert!(
        (plain_height - 10.0).abs() < EPS,
        "plain_height={plain_height}"
    );
    assert!(
        !plain_decoded
            .report()
            .losses
            .iter()
            .any(|n| SvgLossCode::TextNotTransferred.matches(n)),
        "unexpected text loss for lowered text/tspan: {:?}",
        plain_decoded.report().losses
    );
}

#[test]
fn classifies_compound_path_loops_under_evenodd_and_nonzero_fill_rules() {
    // Same-winding concentric squares:
    // outer: (0,0)->(100,0)->(100,100)->(0,100)->Z
    // inner: (20,20)->(80,20)->(80,80)->(20,80)->Z
    let same_winding_d = "M0 0 L100 0 L100 100 L0 100 Z M20 20 L80 20 L80 80 L20 80 Z";
    // Opposite-winding concentric squares:
    let opp_winding_d = "M0 0 L100 0 L100 100 L0 100 Z M20 20 L20 80 L80 80 L80 20 Z";

    // evenodd with same winding: outer = Outer (CCW, +area), inner = Hole (CW, -area).
    let eo_svg = svg_doc(
        "width=\"100mm\" height=\"100mm\" viewBox=\"0 0 100 100\"",
        &format!("<path fill-rule=\"evenodd\" d=\"{same_winding_d}\"/>"),
    );
    let eo = decode_bytes(&eo_svg, DecodeDepth::Design);
    assert_valid_neutral(&eo);
    assert_eq!(eo.ir().design.sketches[0].loops.len(), 2);
    assert!(loop_signed_area_mm(eo.ir(), 0) > 0.0, "outer must be CCW");
    assert!(
        loop_signed_area_mm(eo.ir(), 1) < 0.0,
        "inner must be CW hole"
    );
    assert_eq!(
        eo.ir()
            .source
            .as_ref()
            .unwrap()
            .attributes
            .get(&cadmpeg_core::nonblank_const!("svg.hole_loop_count"))
            .map(String::as_str),
        Some("1")
    );

    // nonzero with same winding: inner does NOT cancel outer -> both Outer (CCW, +area).
    let nz_same_svg = svg_doc(
        "width=\"100mm\" height=\"100mm\" viewBox=\"0 0 100 100\"",
        &format!("<path fill-rule=\"nonzero\" d=\"{same_winding_d}\"/>"),
    );
    let nz_same = decode_bytes(&nz_same_svg, DecodeDepth::Design);
    assert_valid_neutral(&nz_same);
    assert_eq!(nz_same.ir().design.sketches[0].loops.len(), 2);
    assert!(loop_signed_area_mm(nz_same.ir(), 0) > 0.0);
    assert!(loop_signed_area_mm(nz_same.ir(), 1) > 0.0);
    assert!(!nz_same
        .ir()
        .source
        .as_ref()
        .unwrap()
        .attributes
        .contains_key(&cadmpeg_core::nonblank_const!("svg.hole_loop_count")));

    // nonzero with opposite winding: inner cancels outer -> outer CCW, inner CW hole.
    let nz_opp_svg = svg_doc(
        "width=\"100mm\" height=\"100mm\" viewBox=\"0 0 100 100\"",
        &format!(
            "<defs><clipPath id=\"cp\"><rect width=\"50\" height=\"50\"/></clipPath></defs><path fill-rule=\"nonzero\" clip-path=\"url(#cp)\" d=\"{opp_winding_d}\"/>"
        ),
    );
    let nz_opp = decode_bytes(&nz_opp_svg, DecodeDepth::Design);
    assert_valid_neutral(&nz_opp);
    assert_eq!(nz_opp.ir().design.sketches[0].loops.len(), 2);
    assert!(loop_signed_area_mm(nz_opp.ir(), 0) > 0.0);
    assert!(loop_signed_area_mm(nz_opp.ir(), 1) < 0.0);
    assert_eq!(
        nz_opp
            .ir()
            .source
            .as_ref()
            .unwrap()
            .attributes
            .get(&cadmpeg_core::nonblank_const!("svg.hole_loop_count"))
            .map(String::as_str),
        Some("1")
    );
    // `<clipPath>` / `clip-path` still reports FilterNotTransferred.
    assert!(nz_opp
        .report()
        .losses
        .iter()
        .any(|n| SvgLossCode::FilterNotTransferred.matches(n)));
}

#[test]
fn hostile_and_oversized_style_blocks_are_bounded_safely() {
    let mut big_css = String::new();
    for i in 0..5_000 {
        write!(big_css, ".c{i}{{stroke:#010203;}}").unwrap();
    }
    let nested_at = format!(
        "{}@media all {{ line {{ stroke: red; }} }}{}",
        "@supports (display: grid) { ".repeat(32),
        "}".repeat(32)
    );
    let body = format!(
        "<style>{big_css}</style><style>{nested_at} /* unterminated comment</style><rect x=\"0\" y=\"0\" width=\"10\" height=\"10\" style=\"fill:red;\"/>"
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
}

#[test]
fn a_hole_that_nearly_fills_a_circle_is_a_hole_of_it() {
    use std::fmt::Write as _;

    let mut hole = String::new();
    for step in 0..64_u32 {
        let (sin, cos) = (f64::from(step) / 64.0 * std::f64::consts::TAU).sin_cos();
        let command = if step == 0 { 'M' } else { 'L' };
        write!(
            hole,
            "{command}{} {} ",
            10.0 + 0.998 * cos,
            10.0 + 0.998 * sin
        )
        .expect("a string takes text");
    }
    let circle = "M11 10 A1 1 0 1 1 9 10 A1 1 0 1 1 11 10 Z";
    let svg = svg_doc(
        "width=\"100mm\" height=\"100mm\" viewBox=\"0 0 100 100\"",
        &format!("<path fill-rule=\"evenodd\" d=\"{circle} {hole}Z\"/>"),
    );
    let decoded = decode_bytes(&svg, DecodeDepth::Design);
    assert_valid_neutral(&decoded);
    assert_eq!(decoded.ir().design.sketches[0].loops.len(), 2);
    let outer = loop_signed_area_mm(decoded.ir(), 0);
    let inner = loop_signed_area_mm(decoded.ir(), 1);
    assert!(outer > 0.0, "the circle bounds material: {outer}");
    assert!(inner < 0.0, "the polygon is its hole: {inner}");
}
