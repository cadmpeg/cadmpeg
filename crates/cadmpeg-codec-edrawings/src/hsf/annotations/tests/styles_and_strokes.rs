// SPDX-License-Identifier: Apache-2.0
//! Tests for 3D annotation text styles, poly-polyline strokes, and active-view
//! layer curves.

use super::{
    font_record, push_f32s, run_annotations, side_line, side_marker, side_polygon, side_text_at,
};
use crate::dialect::Grammar;
use crate::hsf::structure::Structure;
use crate::hsf::tree::{ClaimedSide, SegmentTree};
use crate::loss::EdrawingsLossCode;
use crate::test_support::hsf::Stream;
use cadmpeg_check::validate::validate_neutral;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::pmi::{HorizontalAnchor, PmiDefinition, TextAnchor, VerticalAnchor};
use cadmpeg_ir::products::{ProductDefinition, ProductDefinitionKind};
use cadmpeg_ir::ExternalDocument;

fn side_poly_polyline(out: &mut Stream, id: u32, flags: u16, parts: &[&[[f32; 3]]]) {
    let total_points: u32 = parts.iter().map(|p| u32::try_from(p.len()).unwrap()).sum();
    let part_count = u32::try_from(parts.len()).unwrap();
    out.raw(b"s");
    out.raw(&id.to_le_bytes());
    out.raw(&[0x10]);
    out.raw(&flags.to_le_bytes());
    out.raw(&total_points.to_le_bytes());
    if flags & 0x02 != 0 {
        out.raw(&part_count.to_le_bytes());
    }
    for part in parts {
        out.raw(&u32::try_from(part.len()).unwrap().to_le_bytes());
    }
    for part in parts {
        for pt in *part {
            push_f32s(out, pt);
        }
    }
    out.close();
}

#[test]
fn dim_annot_transfers_text_alignment_and_text_colour() {
    let mut s = Stream::new();
    s.header(2).camera("").user_option("length=3,angle=0");
    s.open("config0")
        .open("sheet0")
        .open("view0")
        .open("2dmodel")
        .open("dim_annot")
        .open("dim1")
        .user_option("annot_view_id=200,entitytype=0:,annotdimcategory=2:,n=0 0 1")
        .open("layer-1")
        .open("text0");
    font_record(&mut s, "`Sans`", 0.002);
    // Alignment 0xa5 = left-baseline; colour mask 0x08 = text slot, RGB (12, 34, 56).
    s.raw(&[b'*', 0xa5, b'~', 0x08, 12, 34, 56]);
    s.open("textseg0")
        // Face-only colour mask 0x01 must not override text colour.
        .raw(&[b'~', 0x01, 250, 250, 250])
        .v_text()
        .close()
        .slot()
        .close()
        .close()
        .close()
        .close()
        .close()
        .close()
        .close()
        .close();
    s.separator();
    side_text_at(&mut s, 0, [0.005, 0.002, 0.0], "12.5");
    s.separator().trailer_and_end();

    let (ir, _losses) = run_annotations(s, true);
    let report = validate_neutral(&ir).unwrap();
    assert!(report.is_ok(), "{:#?}", report.findings);
    let (pres_id, pres) = ir
        .model
        .pmi
        .iter()
        .find_map(|ann| match &ann.definition {
            PmiDefinition::Presentation(p) => Some((&ann.id, p)),
            _ => None,
        })
        .expect("presentation");
    assert_eq!(
        pres.anchor,
        Some(TextAnchor {
            horizontal: HorizontalAnchor::Left,
            vertical: VerticalAnchor::Baseline,
        })
    );
    let colour_attr = ir
        .model
        .attributes
        .iter()
        .find(|attr| {
            attr.name == "edrawings.text_colour"
                && attr.target.entity == AttributeTarget::Pmi(pres_id.clone())
        })
        .expect("text colour attribute");
    assert_eq!(
        colour_attr.values,
        vec![Some(AttributeValue::String("#0c2238".to_owned()))]
    );
}

#[test]
fn dim_annot_poly_polyline_transfers_3d_strokes_and_leaves_mixed_unclaimed() {
    let mut s = Stream::new();
    s.header(0)
        .user_option("model_units=1000")
        .open("dim_annot")
        .open("dim1")
        .user_option("annot_view_id=200,entitytype=0:,annotdimcategory=2:,n=0 0 1")
        .open("layer-1")
        .open("sub0")
        .close()
        .slot()
        .open("sub1")
        .close()
        .slot()
        .close()
        .close()
        .close()
        .separator();
    // 0: valid 2-part 3D PolyPolyline (flags=0x02 = explicit primitive count).
    side_poly_polyline(
        &mut s,
        0,
        0x02,
        &[
            &[[0.0, 0.0, 0.001], [0.01, 0.0, 0.002]],
            &[
                [0.0, 0.01, 0.003],
                [0.005, 0.015, 0.004],
                [0.01, 0.01, 0.005],
            ],
        ],
    );
    // 1: PolyPolyline mixed with unsupported Ellipse -> stays unclaimed.
    s.raw(b"s");
    s.raw(&1_u32.to_le_bytes());
    s.raw(&[0x10, 0x00, 0x00]);
    s.raw(&2_u32.to_le_bytes());
    s.raw(&2_u32.to_le_bytes());
    push_f32s(&mut s, &[0.0, 0.0, 0.0, 0.01, 0.0, 0.0]);
    s.raw(b"E");
    push_f32s(&mut s, &[0.0, 0.0, 0.0, 0.01, 0.0, 0.0, 0.0, 0.01, 0.0]);
    s.close();
    s.separator().trailer_and_end();

    let bytes = s.into_bytes();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, view) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let tree = SegmentTree::collect(&ctx, view, Grammar::new(19, 10)).unwrap();
    let structure = Structure::from_tree_with_header(&ctx, &tree, None, None).unwrap();
    let mut ir = CadIr::empty();
    let mut root = ProductDefinition::root(crate::ids::definition(0), ExternalDocument::default());
    root.kind = Some(ProductDefinitionKind::Part);
    ir.model.product_definitions.push(root);
    let mut claimed = ClaimedSide::default();
    let mut losses = Vec::new();
    super::super::apply(&ctx, &tree, &structure, &mut ir, &mut claimed, &mut losses).unwrap();
    ir.finalize();

    assert_eq!(ir.geometry.curves.len(), 2);
    assert_eq!(tree.annotation_object_count(&claimed.objects), 1);
    let report = validate_neutral(&ir).unwrap();
    assert!(report.is_ok(), "{:#?}", report.findings);
    let CurveGeometry::Solved(SolvedCurveGeometry::Polyline(first)) =
        &ir.geometry.curves[0].geometry
    else {
        panic!("expected polyline");
    };
    let pts: Vec<[f64; 3]> = first
        .points()
        .map(|p| [p.get().x, p.get().y, p.get().z])
        .collect();
    assert_eq!(pts.len(), 2);
    assert!((pts[0][2] - 1.0).abs() < 1e-4);
    assert!((pts[1][0] - 10.0).abs() < 1e-4);
    assert!((pts[1][2] - 2.0).abs() < 1e-4);
}

#[test]
fn active_config_view_2dmodel_layer_projects_strokes_and_markers() {
    let mut s = Stream::new();
    s.header(0)
        .open("config0")
        .open("sheet0")
        .open("view0")
        .open("2dmodel")
        .open("layer-1")
        .open("sub3")
        .open("star")
        .close()
        .slot()
        .close()
        .open("sub1")
        .open("filled")
        .close()
        .slot()
        .close()
        .slot()
        .open("text0")
        .open("textseg0")
        .v_text()
        .close()
        .slot()
        .close()
        .close()
        .close()
        .close()
        .close()
        .close()
        .separator();
    // 0: marker at origin -> projects to Point in layer-1.
    side_marker(&mut s, 0, [0.0, 0.0, 0.0]);
    // 1: axis arrowhead polygon.
    side_polygon(
        &mut s,
        1,
        &[[0.01, 0.0, 0.0], [0.005, -0.001, 0.0], [0.005, 0.001, 0.0]],
    );
    // 2: axis line.
    side_line(&mut s, 2, [0.0, 0.0, 0.0], [0.01, 0.0, 0.0]);
    // 3: text inside layer* must not be silently claimed by curve/point traversal.
    side_text_at(&mut s, 3, [0.0, 0.0, 0.0], "leave-unclaimed");
    s.separator().trailer_and_end();

    let bytes = s.into_bytes();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, view) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let tree = SegmentTree::collect(&ctx, view, Grammar::new(19, 10)).unwrap();
    let structure = Structure::from_tree_with_header(&ctx, &tree, None, None).unwrap();
    let mut ir = CadIr::empty();
    let mut root = ProductDefinition::root(crate::ids::definition(0), ExternalDocument::default());
    root.kind = Some(ProductDefinitionKind::Part);
    ir.model.product_definitions.push(root);
    let mut claimed = ClaimedSide::default();
    let mut losses = Vec::new();
    super::super::apply(&ctx, &tree, &structure, &mut ir, &mut claimed, &mut losses).unwrap();
    ir.finalize();

    assert_eq!(ir.geometry.curves.len(), 2);
    assert_eq!(ir.geometry.points.len(), 1);
    assert!(
        ir.model.pmi.is_empty(),
        "view/2dmodel layer items must not emit a Presentation note"
    );
    let pt = ir.geometry.points[0].position().get();
    assert_eq!([pt.x, pt.y, pt.z], [0.0, 0.0, 0.0]);
    assert_eq!(tree.annotation_object_count(&claimed.objects), 0);
    assert!(!claimed.texts.contains(&3));
    let layer = ir
        .model
        .presentation_layers
        .iter()
        .find(|l| l.name == "layer-1")
        .expect("layer-1");
    assert_eq!(layer.items.len(), 3);
    assert!(layer.items.iter().any(|item| matches!(
        item.entity,
        cadmpeg_ir::presentation::PresentationItem::Point { .. }
    )));
    let report = validate_neutral(&ir).unwrap();
    assert!(report.is_ok(), "{:#?}", report.findings);
}

#[test]
fn dim_annot_marker_transforms_and_refuses_bad_scopes() {
    let mut s = Stream::new();
    s.header(0)
        .user_option("model_units=1000")
        .open("dim_annot")
        .open("dim1")
        .open("layer-1");
    // Translate by (0.002, 0.003, 0.004) in stream metres -> (2, 3, 4) mm.
    s.modelling_matrix(&[
        1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.002, 0.003, 0.004,
    ]);
    s.open("ok").close().slot();
    s.open("nan").close().slot();
    s.open("mixed").close().slot();
    s.close();
    // Outside layer*: must stay unclaimed.
    s.open("unlayered").close().slot();
    s.close().close().separator();
    // 0: valid marker at (0.001, -0.001, 0.005) -> (3, 2, 9) mm.
    side_marker(&mut s, 0, [0.001, -0.001, 0.005]);
    // 1: non-finite marker -> stays unclaimed.
    side_marker(&mut s, 1, [f32::NAN, 0.0, 0.0]);
    // 2: marker mixed with unsupported Ellipse -> stays unclaimed.
    s.raw(b"s");
    s.raw(&2_u32.to_le_bytes());
    s.raw(b"X");
    push_f32s(&mut s, &[0.0, 0.0, 0.0]);
    s.raw(b"E");
    push_f32s(&mut s, &[0.0, 0.0, 0.0, 0.01, 0.0, 0.0, 0.0, 0.01, 0.0]);
    s.close();
    // 3: marker outside any layer* segment -> stays unclaimed.
    side_marker(&mut s, 3, [0.0, 0.0, 0.0]);
    s.separator().trailer_and_end();

    let bytes = s.into_bytes();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, view) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let tree = SegmentTree::collect(&ctx, view, Grammar::new(19, 10)).unwrap();
    let structure = Structure::from_tree_with_header(&ctx, &tree, None, None).unwrap();
    let mut ir = CadIr::empty();
    let mut root = ProductDefinition::root(crate::ids::definition(0), ExternalDocument::default());
    root.kind = Some(ProductDefinitionKind::Part);
    ir.model.product_definitions.push(root);
    let mut claimed = ClaimedSide::default();
    let mut losses = Vec::new();
    super::super::apply(&ctx, &tree, &structure, &mut ir, &mut claimed, &mut losses).unwrap();
    ir.finalize();

    assert_eq!(ir.geometry.points.len(), 1);
    assert!(
        ir.model.pmi.is_empty(),
        "marker-only dim_annot child must not emit an empty Presentation note"
    );
    let pt = ir.geometry.points[0].position().get();
    assert!((pt.x - 3.0).abs() < 1e-4, "x={}", pt.x);
    assert!((pt.y - 2.0).abs() < 1e-4, "y={}", pt.y);
    assert!((pt.z - 9.0).abs() < 1e-4, "z={}", pt.z);
    assert!(claimed.objects.contains(&0));
    assert!(!claimed.objects.contains(&1));
    assert!(!claimed.objects.contains(&2));
    assert!(!claimed.objects.contains(&3));
    assert_eq!(tree.annotation_object_count(&claimed.objects), 3);
    let report = validate_neutral(&ir).unwrap();
    assert!(report.is_ok(), "{:#?}", report.findings);
}

#[test]
fn resolves_layername_on_annotation_layers_and_charges_narrow_encoding() {
    let mut s = Stream::new();
    let narrow = b"layername=Caf\xe9";
    let mut narrow_rec = vec![b'U'];
    narrow_rec.extend_from_slice(&u16::try_from(narrow.len()).unwrap().to_le_bytes());
    narrow_rec.extend_from_slice(narrow);
    s.header(0)
        .open("dim_annot")
        .open("dim1")
        .user_option("annot_view_id=200,entitytype=0:,annotdimcategory=2:,n=0 0 1")
        .open("layer77")
        .wide_user_option("layername=`ANNOT_DIM`")
        .open("sub0")
        .close()
        .slot()
        .close()
        .open("layer88")
        .raw(&narrow_rec)
        .open("sub1")
        .close()
        .slot()
        .close()
        .close()
        .close()
        .separator();
    side_line(&mut s, 0, [0.0, 0.0, 0.0], [0.01, 0.0, 0.0]);
    side_line(&mut s, 1, [0.0, 0.01, 0.0], [0.02, 0.01, 0.0]);
    s.separator().trailer_and_end();

    let bytes = s.into_bytes();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, view) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let tree = SegmentTree::collect(&ctx, view, Grammar::new(19, 10)).unwrap();
    let structure = Structure::from_tree_with_header(&ctx, &tree, None, None).unwrap();
    let mut ir = CadIr::empty();
    let mut root = ProductDefinition::root(crate::ids::definition(0), ExternalDocument::default());
    root.kind = Some(ProductDefinitionKind::Part);
    ir.model.product_definitions.push(root);
    let mut claimed = ClaimedSide::default();
    let mut losses = Vec::new();
    super::super::apply(&ctx, &tree, &structure, &mut ir, &mut claimed, &mut losses).unwrap();
    ir.finalize();

    let mut names: Vec<&str> = ir
        .model
        .presentation_layers
        .iter()
        .map(|l| l.name.as_str())
        .collect();
    names.sort_unstable();
    assert_eq!(names, vec!["ANNOT_DIM", "Caf\u{00e9}"]);
    let enc_loss = losses
        .iter()
        .find(|l| l.code == EdrawingsLossCode::PropertyEncodingAssumed.kind())
        .expect("expected assumed encoding loss for narrow layername");
    assert!(enc_loss.message.starts_with("1 "), "{}", enc_loss.message);
}

#[test]
fn dim_annot_colour_by_index_missing_or_oob_palette_reports_loss() {
    for (with_map, mask, index, expect_loss) in [
        (false, 0x08_u8, 0_u8, true),
        (true, 0x08_u8, 5_u8, true),
        (false, 0x01_u8, 0_u8, false),
    ] {
        let mut s = Stream::new();
        s.header(0)
            .open("dim_annot")
            .open("dim1")
            .user_option("annot_view_id=200,entitytype=0:,annotdimcategory=2:,n=0 0 1");
        if with_map {
            s.raw(&[0x0c, 0, 1, 0, 0, 0, 255, 0, 0]);
        }
        s.raw(&[8, mask, index]);
        s.close().close().separator().trailer_and_end();

        let bytes = s.into_bytes();
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, view) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
        let tree = SegmentTree::collect(&ctx, view, Grammar::new(19, 10)).unwrap();
        let structure = Structure::from_tree_with_header(&ctx, &tree, None, None).unwrap();
        let mut ir = CadIr::empty();
        let mut root =
            ProductDefinition::root(crate::ids::definition(0), ExternalDocument::default());
        root.kind = Some(ProductDefinitionKind::Part);
        ir.model.product_definitions.push(root);
        let mut claimed = ClaimedSide::default();
        let mut losses = Vec::new();
        super::super::apply(&ctx, &tree, &structure, &mut ir, &mut claimed, &mut losses).unwrap();
        let has_loss = losses.iter().any(|l| {
            l.code.namespace() == "edrawings"
                && l.code.local_code() == "annotation.colour-unresolved"
        });
        assert_eq!(
            has_loss, expect_loss,
            "with_map={with_map} mask={mask:#x} index={index}, losses={losses:?}"
        );
    }
}
