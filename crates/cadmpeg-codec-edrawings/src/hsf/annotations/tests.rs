// SPDX-License-Identifier: Apache-2.0
//! Unit tests for stream annotation, hole marker, mass property, property,
//! sketch picture, and unsupported-construct projection.

use cadmpeg_check::validate::validate_neutral;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue};
use cadmpeg_ir::declared_measures::{DeclaredQuantity, MeasureBasis};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::pmi::{
    MeasuredAlong, MeasuredIn, Placement, PmiDefinition, PmiDimensionKind, PmiQuantity, PmiTarget,
    PresentationForm,
};
use cadmpeg_ir::products::{ProductDefinition, ProductDefinitionKind};
use cadmpeg_ir::ExternalDocument;

use crate::dialect::Grammar;
use crate::hsf::structure::Structure;
use crate::hsf::tree::{ClaimedSide, SegmentTree};
use crate::loss::EdrawingsLossCode;
use crate::test_support::hsf::{translation, Stream, IDENTITY};

fn push_pstr(out: &mut Stream, text: &str) {
    let bytes = text.as_bytes();
    out.raw(&[u8::try_from(bytes.len()).expect("short pstr")]);
    out.raw(bytes);
}

fn push_f32s(out: &mut Stream, values: &[f32]) {
    for value in values {
        out.raw(&value.to_le_bytes());
    }
}

fn font_record(out: &mut Stream, family: &str, size_m: f32) {
    out.raw(&[b'F', 0x0f, 0x0f]);
    push_pstr(out, family);
    out.raw(&size_m.to_le_bytes());
    out.raw(&[6]);
    out.raw(&0.0_f32.to_le_bytes());
    out.raw(&[3, 1]);
}

fn side_text_at(out: &mut Stream, id: u32, anchor_m: [f32; 3], text: &str) {
    out.raw(b"s");
    out.raw(&id.to_le_bytes());
    out.raw(b"x");
    push_f32s(out, &anchor_m);
    out.raw(&[5]);
    let units: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    out.raw(&[u8::try_from(units.len()).expect("short utf16")]);
    out.raw(&units);
    out.raw(&[0]);
    out.close();
}

fn side_line(out: &mut Stream, id: u32, start_m: [f32; 3], end_m: [f32; 3]) {
    out.raw(b"s");
    out.raw(&id.to_le_bytes());
    out.raw(b"l");
    push_f32s(out, &start_m);
    push_f32s(out, &end_m);
    out.close();
}

fn side_marker(out: &mut Stream, id: u32, pt_m: [f32; 3]) {
    out.raw(b"s");
    out.raw(&id.to_le_bytes());
    out.raw(b"X");
    push_f32s(out, &pt_m);
    out.close();
}

fn side_image_jpeg(out: &mut Stream, id: u32, name: &str, jpeg: &[u8]) {
    out.raw(b"s");
    out.raw(&id.to_le_bytes());
    out.raw(b"i");
    push_f32s(out, &[0.0, 0.0, 0.0]);
    out.raw(&0x82_u32.to_le_bytes());
    push_pstr(out, name);
    out.raw(&1_u32.to_le_bytes());
    out.raw(&1_u32.to_le_bytes());
    out.raw(&[2]);
    out.raw(&u32::try_from(jpeg.len()).expect("len").to_le_bytes());
    out.raw(jpeg);
    out.close();
}

fn run_annotations(
    stream: Stream,
    with_root_def: bool,
) -> (CadIr, Vec<cadmpeg_ir::report::loss::LossNote>) {
    let bytes = stream.into_bytes();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, view) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let tree = SegmentTree::collect(&ctx, view, Grammar::new(19, 10)).unwrap();
    assert!(tree.stop.is_none(), "unexpected walk stop: {:?}", tree.stop);
    let structure = Structure::from_tree_with_header(&ctx, &tree, None, None).unwrap();
    let mut ir = CadIr::empty();
    if with_root_def {
        let mut root =
            ProductDefinition::root(crate::ids::definition(0), ExternalDocument::default());
        root.kind = Some(ProductDefinitionKind::Part);
        ir.model.product_definitions.push(root);
    }
    let mut claimed = ClaimedSide::default();
    let mut losses = Vec::new();
    super::apply(&ctx, &tree, &structure, &mut ir, &mut claimed, &mut losses).unwrap();
    ir.finalize();
    (ir, losses)
}

#[test]
fn projects_dimensions_notes_and_hole_markers_with_units() {
    let mut s = Stream::new();
    s.header(2).camera("").user_option("length=3,angle=0");
    s.open("config0")
        .open("sheet0")
        .open("view0")
        .open("2dmodel");

    s.open("dim_annot");
    for seg_name in ["dim1", "dim2", "dim3", "dim4"] {
        s.open(seg_name)
            .user_option(
                "annot_view_id=200,entitytype=0:,annotdimcategory=2:,annottextscalefactor=1.0,n=0 0 1",
            )
            .open("flip1")
            .open("r")
            .user_option("n=0 0 1,u=1 0 0")
            .open("layer-1")
            .open("text0");
        font_record(&mut s, "`Sans`", 0.002);
        s.open("textseg0")
            .v_text()
            .close()
            .slot()
            .close()
            .close()
            .close()
            .close()
            .close();
    }
    s.close();

    s.open("hole markers")
        .open("axis7")
        .user_option("diameter=0.008000")
        .open("star")
        .marker(9)
        .close()
        .slot()
        .close()
        .slot()
        .close()
        .close()
        .close()
        .close()
        .close();

    s.separator();
    side_text_at(&mut s, 0, [0.01, 0.02, 0.03], "20.00");
    side_text_at(&mut s, 1, [0.04, 0.0, 0.0], "R5.00");
    side_text_at(&mut s, 2, [0.0, 0.05, 0.0], "60\u{00b0}");
    side_text_at(&mut s, 3, [0.0, 0.0, 0.06], "Rev12");
    side_marker(&mut s, 4, [0.1, 0.2, 0.3]);
    side_line(&mut s, 5, [0.1, 0.2, 0.3], [0.1, 0.2, 0.4]);
    s.separator().trailer_and_end();

    let (ir, losses) = run_annotations(s, true);
    let report = validate_neutral(&ir).unwrap();
    assert!(report.is_ok(), "{:#?}", report.findings);

    let dims: Vec<_> = ir
        .model
        .pmi
        .iter()
        .filter_map(|ann| match &ann.definition {
            PmiDefinition::Dimension(dim) => Some((ann.name.as_deref(), dim)),
            _ => None,
        })
        .collect();
    assert_eq!(dims.len(), 4);
    assert!(dims.iter().any(|(name, d)| *name == Some("dim1")
        && d.dimension == PmiDimensionKind::Linear
        && d.literal_nominal().is_some_and(|v| {
            v.quantity == PmiQuantity::Length && (v.value.get() - 20.0).abs() < 1e-9
        })));
    assert!(dims.iter().any(|(name, d)| *name == Some("dim2")
        && d.dimension == PmiDimensionKind::Radius
        && d.literal_nominal()
            .is_some_and(|v| (v.value.get() - 5.0).abs() < 1e-9)));
    assert!(dims.iter().any(|(name, d)| *name == Some("dim3")
        && d.dimension == PmiDimensionKind::Angular
        && d.literal_nominal().is_some_and(|v| {
            v.quantity == PmiQuantity::Angle && (v.value.get() - 60.0_f64.to_radians()).abs() < 1e-9
        })));
    assert!(dims.iter().any(|(name, d)| *name == Some("axis7")
        && d.dimension == PmiDimensionKind::Diameter
        && d.measured == Some(MeasuredIn::Model)
        && matches!(d.along, Some(MeasuredAlong::Direction(_)))
        && d.literal_nominal()
            .is_some_and(|v| (v.value.get() - 8.0).abs() < 1e-9)));

    assert!(ir.model.pmi.iter().any(|ann| {
        ann.name.as_deref() == Some("dim4")
            && matches!(
                &ann.definition,
                PmiDefinition::Presentation(p)
                    if p.form == Some(PresentationForm::Note)
                        && p.text.as_deref() == Some("Rev12")
                        && p.text_style
                            .as_ref()
                            .is_some_and(|ts| ts.font_family.as_deref() == Some("Sans"))
            )
    }));

    assert!(ir.model.pmi.iter().any(|ann| {
        ann.name.as_deref() == Some("axis7")
            && matches!(
                &ann.definition,
                PmiDefinition::Presentation(p)
                    if matches!(p.form, Some(PresentationForm::CenterMark { radius: Some(_) }))
                        && matches!(p.placement, Some(Placement::Point(_)))
            )
    }));

    assert!(losses
        .iter()
        .any(|l| l.code == EdrawingsLossCode::CamerasDropped.kind()));
    assert!(!losses
        .iter()
        .any(|l| l.code == EdrawingsLossCode::TextNotTransferred.kind()));
}

#[test]
fn keeps_numeric_text_as_note_when_unit_is_unknown() {
    let mut s = Stream::new();
    s.header(2)
        .open("dim_annot")
        .open("dim1")
        .open("textseg0")
        .v_text()
        .close()
        .slot()
        .close()
        .close()
        .separator();
    side_text_at(&mut s, 0, [0.0, 0.0, 0.0], "42.50");
    s.separator().trailer_and_end();

    let (ir, _) = run_annotations(s, true);
    assert!(ir
        .model
        .pmi
        .iter()
        .all(|ann| !matches!(ann.definition, PmiDefinition::Dimension(_))));
    assert!(ir.model.pmi.iter().any(|ann| matches!(
        &ann.definition,
        PmiDefinition::Presentation(p)
            if p.form == Some(PresentationForm::Note) && p.text.as_deref() == Some("42.50")
    )));
}

#[test]
fn transfers_hole_marker_with_diameter_after_star_child() {
    let mut s = Stream::new();
    s.header(2)
        .open("hole markers")
        .open("axis3")
        .open("star")
        .close()
        .slot()
        .user_option("diameter=0.012700")
        .close()
        .close()
        .separator();
    side_marker(&mut s, 0, [0.0, 0.0, 0.0]);
    s.separator().trailer_and_end();

    let (ir, _) = run_annotations(s, true);
    assert!(ir.model.pmi.iter().any(|ann| match &ann.definition {
        PmiDefinition::Dimension(d) => {
            d.dimension == PmiDimensionKind::Diameter
                && d.literal_nominal()
                    .is_some_and(|v| (v.value.get() - 12.7).abs() < 1e-6)
        }
        _ => false,
    }));
}

#[test]
fn converts_massprops_si_units_and_records_extra_config_loss() {
    let mut s = Stream::new();
    let mut opt =
        b"mass=2.5,volume=0.001,area=0.06,grav_center_x=0.1,grav_center_y=-0.2,grav_center_z=0.3,\
         lx_x=1,lx_y=0,lx_z=0,px=0.002,ly_x=0,ly_y=1,ly_z=0,py=0.003,lz_x=0,lz_y=0,lz_z=1,pz=0.004,\
         material=\"Alloy\xe9\""
            .to_vec();
    s.header(2).open("config0").open("massprops");
    s.raw(b"U");
    s.raw(&u16::try_from(opt.len()).expect("len").to_le_bytes());
    s.raw(&std::mem::take(&mut opt));
    s.close()
        .close()
        .open("config1")
        .open("massprops")
        .user_option("mass=1.0,volume=0.001,area=0.06")
        .close()
        .close()
        .trailer_and_end();

    let (ir, losses) = run_annotations(s, true);
    assert!(validate_neutral(&ir).unwrap().is_ok());
    assert_eq!(ir.model.mass_properties.len(), 1);
    let mp = &ir.model.mass_properties[0];
    assert_eq!(
        mp.mass.map(cadmpeg_ir::scalar::PositiveReal::get),
        Some(2.5)
    );
    assert!(mp.density.is_none());
    let com = mp.center_of_mass.expect("center_of_mass").get();
    assert!((com.x - 100.0).abs() < 1e-9);
    assert!((com.y + 200.0).abs() < 1e-9);
    assert!((com.z - 300.0).abs() < 1e-9);
    let inertia = mp.inertia.as_ref().expect("inertia");
    assert!((inertia.moments[0].get() - 2000.0).abs() < 1e-9);
    assert!(inertia
        .axes
        .as_ref()
        .is_some_and(cadmpeg_ir::transform::Transform::is_proper_rigid));
    assert_eq!(ir.model.physical_materials.len(), 1);
    assert_eq!(
        ir.model.physical_materials[0].name.as_deref(),
        Some("Alloy\u{00e9}")
    );
    assert_eq!(ir.model.declared_measures.len(), 3);
    assert!(ir
        .model
        .declared_measures
        .iter()
        .all(|m| m.basis == Some(MeasureBasis::Cache)));
    assert!(ir.model.declared_measures.iter().any(|m| matches!(
        m.quantity,
        DeclaredQuantity::Volume { value } if (value.get() - 1.0e6).abs() < 1e-3
    )));
    assert!(ir.model.declared_measures.iter().any(|m| matches!(
        m.quantity,
        DeclaredQuantity::SolidArea { value } if (value.get() - 6.0e4).abs() < 1e-3
    )));
    assert!(losses
        .iter()
        .any(|l| l.code == EdrawingsLossCode::PropertyEncodingAssumed.kind()));
    assert!(losses
        .iter()
        .any(|l| l.code == EdrawingsLossCode::MassPropertiesConfigDropped.kind()));
}

#[test]
fn emits_stream_properties_and_sketch_bitmap_asset_without_bodies() {
    let mut s = Stream::new();
    let mut mat = IDENTITY;
    mat[9] = 0.05;
    s.header(2)
        .open("documentproperties")
        .wide_user_option("author_tag=`Example`")
        .close()
        .open("config0")
        .open("sheet0")
        .open("view0")
        .open("sketchbitmaps")
        .open("sketchbitmap0")
        .modelling_matrix(&mat)
        .open("")
        .raw(&[b'V', 0x40, 0x00, b't']);
    push_pstr(&mut s, "tex_sketch");
    push_pstr(&mut s, "img_sketch");
    s.raw(&[0x02, 0x40, 0x11])
        .close()
        .close()
        .close()
        .close()
        .close()
        .close()
        .separator();
    side_image_jpeg(&mut s, 0, "img_sketch", b"\xff\xd8\xff\xe0jpeg");
    s.separator().trailer_and_end();

    let (ir, losses) = run_annotations(s, true);
    assert!(ir.geometry.bodies.is_empty());
    assert_eq!(ir.model.assets.len(), 1);
    assert_eq!(
        ir.model.assets[0]
            .media_type
            .as_ref()
            .map(cadmpeg_core::text::NonBlankString::as_str),
        Some("image/jpeg")
    );
    assert!(ir.model.pmi.iter().any(|ann| matches!(
        &ann.definition,
        PmiDefinition::Presentation(p)
            if p.form == Some(PresentationForm::Image)
                && p.assets.len() == 1
                && matches!(p.placement, Some(Placement::Plane { .. }))
    )));
    assert!(ir.model.attributes.iter().any(|attr| {
        attr.target.entity == AttributeTarget::Document
            && attr.name == "author_tag"
            && attr.values == vec![Some(AttributeValue::String("Example".to_owned()))]
    }));
    assert!(!losses
        .iter()
        .any(|l| l.code == EdrawingsLossCode::SketchBitmapNotTransferred.kind()));
    assert!(!losses
        .iter()
        .any(|l| l.code == EdrawingsLossCode::AnnotationNotTransferred.kind()));
}

#[test]
fn reports_one_loss_per_unsupported_construct_kind() {
    let mut s = Stream::new();
    s.header(2)
        .open("namedviews")
        .open("nmvw_0")
        .wide_user_option("name=`Exploded View`")
        .open("sectionplanedata")
        .close()
        .open("pzmatrix")
        .close()
        .close()
        .close()
        .open("annotviews")
        .open("anvw_0")
        .close()
        .close()
        .open("reviews")
        .open("comment0")
        .close()
        .close()
        .open("config0")
        .open("animations")
        .open("animation0")
        .user_option("explviewname=`Expl1`")
        .close()
        .close()
        .close()
        .trailer_and_end();

    let (_ir, losses) = run_annotations(s, true);
    for expected in [
        EdrawingsLossCode::SavedViewsDropped,
        EdrawingsLossCode::SectionPlanesDropped,
        EdrawingsLossCode::MarkupsDropped,
        EdrawingsLossCode::ExplodedStatesDropped,
        EdrawingsLossCode::AnimationsDropped,
    ] {
        assert!(
            losses.iter().any(|l| l.code == expected.kind()),
            "missing loss {:?}",
            expected.code()
        );
    }
    assert!(losses
        .iter()
        .any(|l| l.code == EdrawingsLossCode::SavedViewsDropped.kind()
            && l.message.contains("1 named views")
            && l.message.contains("1 annotation views")
            && l.message.contains("1 zoom matrices")));
    assert!(!losses.iter().any(
        |l| l.code == EdrawingsLossCode::ExplodedStatesDropped.kind()
            && l.message.starts_with("2 ")
    ));
}

#[test]
fn uses_structure_node_numbering_and_active_config_over_prefix_order() {
    let mut s = Stream::new();
    s.header(2)
        .open("config1")
        .raw(&[b'V', 0xff, 0x00, 0xff, 0xff, 0x00, 0x00, 0x03, 0x00])
        .open("includes")
        .open("instance0")
        .close()
        .close()
        .open("massprops")
        .user_option("mass=9.0")
        .close()
        .close()
        .open("config0")
        .open("includes")
        .open("instance1")
        .user_option("axislineseg=7,componentdescription=`Active`")
        .close()
        .close()
        .open("massprops")
        .user_option("mass=2.0")
        .close()
        .open("hole markers")
        .open("axis7")
        .user_option("diameter=0.010")
        .close()
        .close()
        .close()
        .trailer_and_end();
    let bytes = s.into_bytes();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, view) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let tree = SegmentTree::collect(&ctx, view, Grammar::new(19, 10)).unwrap();
    assert!(tree.stop.is_none(), "unexpected walk stop: {:?}", tree.stop);
    let structure = Structure::from_tree_with_header(&ctx, &tree, None, None).unwrap();
    assert_eq!(structure.nodes.len(), 1);
    assert_eq!(structure.nodes[0].segment, "instance1");

    let mut ir = CadIr::empty();
    let root_id = crate::ids::definition(0);
    let mut root = ProductDefinition::root(root_id.clone(), ExternalDocument::default());
    root.kind = Some(ProductDefinitionKind::Group);
    ir.model.product_definitions.push(root);
    let part_id = crate::ids::definition(1);
    let mut part = ProductDefinition::new(part_id.clone(), cadmpeg_ir::products::Storage::Embedded);
    part.kind = Some(ProductDefinitionKind::Part);
    ir.model.product_definitions.push(part);
    let occ0 = crate::ids::occurrence(0);
    ir.model
        .occurrences
        .push(cadmpeg_ir::products::Occurrence::new(
            occ0.clone(),
            part_id,
            None,
        ));
    ir.model.product_definitions[0]
        .occurrences
        .push(occ0.clone());

    let mut claimed = ClaimedSide::default();
    let mut losses = Vec::new();
    super::apply(&ctx, &tree, &structure, &mut ir, &mut claimed, &mut losses).unwrap();
    assert_eq!(
        ir.model.mass_properties[0]
            .mass
            .map(cadmpeg_ir::scalar::PositiveReal::get),
        Some(2.0)
    );
    assert!(losses
        .iter()
        .any(|l| l.code == EdrawingsLossCode::MassPropertiesConfigDropped.kind()));
    assert!(ir.model.pmi.iter().any(|ann| matches!(
        ann.targets.first().map(|t| &t.entity),
        Some(PmiTarget::Occurrence { occurrence }) if occurrence == &occ0
    )));
    assert!(ir.model.attributes.iter().any(|attr| {
        attr.name == "componentdescription"
            && attr.target.entity == AttributeTarget::Occurrence(occ0.clone())
    }));
}

#[test]
fn does_not_attach_dropped_assembly_node_properties_to_root() {
    let mut s = Stream::new();
    s.header(2)
        .open("config0")
        .open("includes")
        .open("instance0")
        .user_option("componentdescription=`Orphan`")
        .close()
        .open("instance1")
        .user_option("componentdescription=`Present`")
        .close()
        .close()
        .close()
        .trailer_and_end();
    let bytes = s.into_bytes();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, view) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let tree = SegmentTree::collect(&ctx, view, Grammar::new(19, 10)).unwrap();
    assert!(tree.stop.is_none(), "unexpected walk stop: {:?}", tree.stop);
    let structure = Structure::from_tree_with_header(&ctx, &tree, None, None).unwrap();
    let mut ir = CadIr::empty();
    let mut root = ProductDefinition::root(crate::ids::definition(0), ExternalDocument::default());
    root.kind = Some(ProductDefinitionKind::Group);
    ir.model.product_definitions.push(root);
    let mut claimed = ClaimedSide::default();
    let mut losses = Vec::new();
    super::apply(&ctx, &tree, &structure, &mut ir, &mut claimed, &mut losses).unwrap();
    assert!(ir
        .model
        .attributes
        .iter()
        .all(|attr| attr.name != "componentdescription"));
    assert!(losses
        .iter()
        .any(|l| l.code == EdrawingsLossCode::PropertyNotTransferred.kind()));
}

#[test]
fn targets_product_definition_when_present() {
    let mut s = Stream::new();
    s.header(2)
        .user_option("length=8,angle=0")
        .open("dim_annot")
        .open("dim1")
        .user_option("entitytype=0:,annotdimcategory=2:")
        .open("textseg0")
        .v_text()
        .close()
        .slot()
        .close()
        .close()
        .separator();
    side_text_at(&mut s, 0, [0.0, 0.0, 0.0], "1.000");
    s.separator().trailer_and_end();

    let (ir, _) = run_annotations(s, true);
    let dim_ann = ir
        .model
        .pmi
        .iter()
        .find(|ann| matches!(ann.definition, PmiDefinition::Dimension(_)))
        .expect("dimension annotation");
    assert_eq!(
        dim_ann.targets[0].entity,
        PmiTarget::Product {
            product: crate::ids::definition(0)
        }
    );
    let PmiDefinition::Dimension(dim) = &dim_ann.definition else {
        panic!("expected dimension");
    };
    assert!(dim
        .literal_nominal()
        .is_some_and(|v| (v.value.get() - 25.4).abs() < 1e-9));
}

#[test]
fn reads_textseg_other_slot_and_creates_root_definition_for_massprops() {
    let mut s = Stream::new();
    s.header(2)
        .user_option("length=3,angle=0")
        .open("config0")
        .open("sheet0")
        .open("view0")
        .open("2dmodel")
        .open("dim_annot")
        .open("dim1")
        .user_option("entitytype=0:,annotdimcategory=2:")
        .open("flip1")
        .open("r")
        .user_option("n=0 0 1,u=1 0 0")
        .open("t")
        .open("layer-1")
        .open("text0")
        .v_text()
        .open("textseg0")
        .modelling_matrix(&IDENTITY)
        .slot()
        .close()
        .close()
        .close()
        .close()
        .close()
        .close()
        .close()
        .close()
        .open("massprops")
        .user_option("mass=2.0,volume=0.001,area=0.06,grav_center_x=0.01,grav_center_y=0.02,grav_center_z=0.03,material=\"Steel\"")
        .close()
        .close()
        .close()
        .close()
        .close()
        .separator();
    side_text_at(&mut s, 0, [0.01, 0.02, 0.03], "12.50");
    s.separator().trailer_and_end();

    let (ir, _) = run_annotations(s, false);
    assert_eq!(ir.model.product_definitions.len(), 1);
    assert!(ir.model.product_definitions[0].is_root());
    assert_eq!(ir.model.mass_properties.len(), 1);
    assert_eq!(ir.model.physical_materials.len(), 1);
    assert_eq!(
        ir.model.physical_materials[0].name.as_deref(),
        Some("Steel")
    );
    let dim_ann = ir
        .model
        .pmi
        .iter()
        .find(|ann| matches!(ann.definition, PmiDefinition::Dimension(_)))
        .expect("dimension annotation from textseg with SlotKind::Other");
    assert_eq!(
        dim_ann.targets[0].entity,
        PmiTarget::Product {
            product: crate::ids::definition(0)
        }
    );
    let PmiDefinition::Dimension(dim) = &dim_ann.definition else {
        panic!("expected dimension");
    };
    assert!(dim
        .literal_nominal()
        .is_some_and(|v| (v.value.get() - 12.5).abs() < 1e-9));
}

#[test]
fn keeps_unqualified_and_annot_numeric_text_as_note() {
    let mut s = Stream::new();
    s.header(2)
        .user_option("length=3,angle=0")
        .open("dim_annot")
        .open("annot1")
        .user_option("entitytype=0:5:,annotdimcategory=4:0:")
        .open("textseg0")
        .v_text()
        .close()
        .slot()
        .close()
        .open("dim1")
        .open("textseg1")
        .v_text()
        .close()
        .slot()
        .close()
        .open("dim2")
        .user_option("entitytype=0:,annotdimcategory=2:")
        .open("textseg2")
        .v_text()
        .close()
        .slot()
        .close()
        .close()
        .separator();
    side_text_at(&mut s, 0, [0.0, 0.0, 0.0], "3");
    side_text_at(&mut s, 1, [0.0, 0.0, 0.0], "R5");
    side_text_at(&mut s, 2, [0.0, 0.0, 0.0], "12.00");
    s.separator().trailer_and_end();

    let (ir, _) = run_annotations(s, true);
    let dims: Vec<_> = ir
        .model
        .pmi
        .iter()
        .filter(|ann| matches!(ann.definition, PmiDefinition::Dimension(_)))
        .collect();
    assert_eq!(dims.len(), 1);
    assert_eq!(dims[0].name.as_deref(), Some("dim2"));
    assert!(dims[0]
        .native_options
        .keys()
        .any(|k| k.as_str() == "edrawings:entitytype"));
    assert!(dims[0]
        .native_options
        .keys()
        .any(|k| k.as_str() == "edrawings:annotdimcategory"));
    assert!(ir.model.pmi.iter().any(|ann| {
        ann.name.as_deref() == Some("annot1")
            && matches!(&ann.definition, PmiDefinition::Presentation(p) if p.form == Some(PresentationForm::Note) && p.text.as_deref() == Some("3"))
    }));
    assert!(ir.model.pmi.iter().any(|ann| {
        ann.name.as_deref() == Some("dim1")
            && matches!(&ann.definition, PmiDefinition::Presentation(p) if p.form == Some(PresentationForm::Note) && p.text.as_deref() == Some("R5"))
    }));
}

#[test]
fn counts_undecodable_dim_and_reopened_texts_and_continues() {
    let mut s = Stream::new();
    s.header(2)
        .open("dim_annot")
        .open("dim1")
        .user_option("entitytype=0:,annotdimcategory=2:")
        .open("textseg0")
        .v_text()
        .close()
        .slot()
        .close()
        .open("dim2")
        .user_option("entitytype=0:,annotdimcategory=2:")
        .open("textseg1")
        .v_text()
        .close()
        .slot()
        .close()
        .close()
        .separator();
    s.raw(b"s");
    s.raw(&0_u32.to_le_bytes());
    s.raw(b"x");
    push_f32s(&mut s, &[0.0, 0.0, 0.0]);
    s.raw(&[10, 2, 0xff, 0xfe, 0]);
    s.raw(b"x");
    push_f32s(&mut s, &[0.0, 0.0, 0.0]);
    s.raw(&[10, 4]);
    s.raw(b"Note");
    s.raw(&[0]);
    s.close();
    s.raw(b"s");
    s.raw(&1_u32.to_le_bytes());
    s.raw(b"x");
    push_f32s(&mut s, &[0.0, 0.0, 0.0]);
    s.raw(&[10, 2, 0xff, 0xfe, 0]);
    s.close();
    s.raw(b"s");
    s.raw(&2_u32.to_le_bytes());
    s.raw(b"x");
    push_f32s(&mut s, &[0.0, 0.0, 0.0]);
    s.raw(&[10, 2, 0xff, 0xfe, 0]);
    s.close();
    s.separator().trailer_and_end();

    let (ir, losses) = run_annotations(s, true);
    assert!(ir.model.pmi.iter().any(|ann| {
        ann.name.as_deref() == Some("dim1")
            && matches!(&ann.definition, PmiDefinition::Presentation(p) if p.text.as_deref() == Some("Note"))
    }));
    let text_loss = losses
        .iter()
        .find(|l| l.code == EdrawingsLossCode::TextNotTransferred.kind())
        .expect("undecodable text loss");
    assert!(
        text_loss.message.starts_with("3 "),
        "unexpected text loss message: {}",
        text_loss.message
    );
}

#[test]
fn composes_full_dim_annot_matrix_onto_text_anchor() {
    let mut flip_mat = IDENTITY;
    flip_mat[9] = 0.010;
    let mut rt_mat = IDENTITY;
    rt_mat[9] = 0.005;
    let textseg_mat = [0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0];
    let mut s = Stream::new();
    s.header(2)
        .user_option("length=3,angle=0")
        .open("dim_annot")
        .open("dim1")
        .user_option("entitytype=0:,annotdimcategory=2:")
        .open("flip1")
        .modelling_matrix(&flip_mat)
        .open("r")
        .modelling_matrix(&rt_mat)
        .open("textseg0")
        .modelling_matrix(&textseg_mat)
        .v_text()
        .close()
        .slot()
        .close()
        .close()
        .close()
        .close()
        .separator();
    side_text_at(&mut s, 0, [0.002, 0.003, 0.004], "10.00");
    s.separator().trailer_and_end();

    let (ir, _) = run_annotations(s, true);
    let pres = ir
        .model
        .pmi
        .iter()
        .find_map(|ann| match &ann.definition {
            PmiDefinition::Presentation(p) => Some(p),
            _ => None,
        })
        .expect("presentation");
    let origin = match &pres.placement {
        Some(Placement::Plane { plane, .. }) => {
            let m = plane.rows();
            [m[0][3], m[1][3], m[2][3]]
        }
        Some(Placement::Point(pt)) => {
            let p = pt.get();
            [p.x, p.y, p.z]
        }
        other => panic!("unexpected placement: {other:?}"),
    };
    assert!(
        (origin[0] - 12.0).abs() < 1e-4
            && (origin[1] - 2.0).abs() < 1e-4
            && (origin[2] - 4.0).abs() < 1e-4,
        "unexpected origin: {origin:?}"
    );
}

#[test]
fn skips_inactive_config_hole_markers_and_sketch_bitmaps_and_counts_empty_annotations() {
    let mut s = Stream::new();
    s.header(2)
        .open("config0")
        .open("dim_annot")
        .open("dim1")
        .close()
        .close()
        .open("hole markers")
        .open("axis2")
        .close()
        .close()
        .close()
        .open("config1")
        .raw(&[b'V', 0xff, 0x00, 0xff, 0xff, 0x00, 0x00, 0x03, 0x00])
        .open("hole markers")
        .open("axis1")
        .user_option("diameter=0.010")
        .close()
        .close()
        .open("sketchbitmaps")
        .open("sketchbitmap0")
        .open("")
        .raw(&[b'V', 0x40, 0x00, b't']);
    push_pstr(&mut s, "tex_inactive");
    push_pstr(&mut s, "img_inactive");
    s.raw(&[0x02, 0x40, 0x11])
        .close()
        .close()
        .close()
        .close()
        .separator();
    side_image_jpeg(&mut s, 0, "img_inactive", b"\xff\xd8\xff\xe0jpeg");
    s.separator().trailer_and_end();

    let (ir, losses) = run_annotations(s, true);
    assert!(ir.model.assets.is_empty());
    assert!(ir.model.pmi.is_empty());
    assert!(losses
        .iter()
        .any(|l| l.code == EdrawingsLossCode::SketchBitmapNotTransferred.kind()));
    assert!(losses
        .iter()
        .any(|l| l.code == EdrawingsLossCode::AnnotationNotTransferred.kind()));
}

#[test]
fn does_not_guess_ambiguous_axis_to_node_link_and_uses_the_first_of_duplicate_images() {
    let mut s = Stream::new();
    s.header(2)
        .open("config0")
        .open("includes")
        .open("instance0")
        .user_option("axislineseg=7")
        .close()
        .open("instance1")
        .user_option("axislineseg=7")
        .close()
        .close()
        .open("hole markers")
        .open("axis7")
        .user_option("diameter=0.010")
        .close()
        .close()
        .open("sketchbitmaps")
        .open("sketchbitmap0")
        .open("")
        .raw(&[b'V', 0x40, 0x00, b't']);
    push_pstr(&mut s, "tex_dup");
    push_pstr(&mut s, "img_dup");
    s.raw(&[0x02, 0x40, 0x11])
        .close()
        .close()
        .close()
        .close()
        .separator();
    side_image_jpeg(&mut s, 0, "img_dup", b"\xff\xd8\xff\xe0aaa");
    side_image_jpeg(&mut s, 1, "img_dup", b"\xff\xd8\xff\xe0bbb");
    s.separator().trailer_and_end();

    let bytes = s.into_bytes();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, view) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let tree = SegmentTree::collect(&ctx, view, Grammar::new(19, 10)).unwrap();
    let structure = Structure::from_tree_with_header(&ctx, &tree, None, None).unwrap();
    let mut ir = CadIr::empty();
    let root_id = crate::ids::definition(0);
    let mut root = ProductDefinition::root(root_id, ExternalDocument::default());
    root.kind = Some(ProductDefinitionKind::Group);
    ir.model.product_definitions.push(root);
    for idx in 0..2 {
        let part_id = crate::ids::definition(idx + 1);
        ir.model.product_definitions.push(ProductDefinition::new(
            part_id.clone(),
            cadmpeg_ir::products::Storage::Embedded,
        ));
        let occ = crate::ids::occurrence(idx);
        ir.model
            .occurrences
            .push(cadmpeg_ir::products::Occurrence::new(
                occ.clone(),
                part_id,
                None,
            ));
        ir.model.product_definitions[0].occurrences.push(occ);
    }
    let mut claimed = ClaimedSide::default();
    let mut losses = Vec::new();
    super::apply(&ctx, &tree, &structure, &mut ir, &mut claimed, &mut losses).unwrap();

    let hole = ir
        .model
        .pmi
        .iter()
        .find(|ann| ann.name.as_deref() == Some("axis7"))
        .expect("hole marker");
    assert_eq!(
        hole.targets[0].entity,
        PmiTarget::Product {
            product: crate::ids::definition(0)
        }
    );
    assert!(losses
        .iter()
        .any(|l| l.code == EdrawingsLossCode::AnnotationNotTransferred.kind()));
    assert!(losses
        .iter()
        .all(|l| l.code != EdrawingsLossCode::SketchBitmapNotTransferred.kind()));
    let [picture] = ir.model.assets.as_slice() else {
        panic!("one picture: {:?}", ir.model.assets);
    };
    assert!(matches!(
        &picture.content,
        cadmpeg_ir::assets::AssetContent::Embedded { data }
            if data.as_bytes() == b"\xff\xd8\xff\xe0aaa"
    ));
}

#[test]
fn charges_assumed_encoding_for_used_narrow_dim_option() {
    let mut s = Stream::new();
    s.header(2).open("dim_annot").open("dim1").raw(b"U");
    let opt = b"entitytype=0:,annotdimcategory=2:,mbvname=Caf\xe9";
    s.raw(&u16::try_from(opt.len()).unwrap().to_le_bytes());
    s.raw(opt);
    s.close().close().trailer_and_end();

    let (_, losses) = run_annotations(s, true);
    let enc_loss = losses
        .iter()
        .find(|l| l.code == EdrawingsLossCode::PropertyEncodingAssumed.kind())
        .expect("expected encoding-assumed loss for used narrow mbvname");
    assert!(
        enc_loss.message.starts_with("1 "),
        "expected count 1, got: {}",
        enc_loss.message
    );
}

#[test]
fn charges_assumed_encoding_for_malformed_wide_dim_option() {
    let mut s = Stream::new();
    s.header(2).open("dim_annot").open("dim1").raw(&[0x16]);
    let mut units: Vec<u16> = "entitytype=0:,annotdimcategory=2:,mbvname="
        .encode_utf16()
        .collect();
    units.push(0xD800);
    s.raw(&u16::try_from(units.len()).unwrap().to_le_bytes());
    for unit in units {
        s.raw(&unit.to_le_bytes());
    }
    s.close().close().trailer_and_end();

    let (_, losses) = run_annotations(s, true);
    assert!(
        losses
            .iter()
            .any(|l| l.code == EdrawingsLossCode::PropertyEncodingAssumed.kind()),
        "expected encoding-assumed loss for malformed UTF-16 UserOptionWide, got {losses:?}"
    );
}

#[test]
fn does_not_charge_assumed_encoding_for_unused_narrow_options() {
    let mut s = Stream::new();
    s.header(2).open("animations").open("animation0").raw(b"U");
    let anim_opt = b"explviewname=Caf\xe9";
    s.raw(&u16::try_from(anim_opt.len()).unwrap().to_le_bytes());
    s.raw(anim_opt);
    s.close()
        .close()
        .open("dim_annot")
        .open("dim1")
        .user_option("entitytype=0:,annotdimcategory=2:")
        .open("r")
        .raw(b"U");
    let r_opt = b"label=\xe9,n=0 0 1,u=1 0 0";
    s.raw(&u16::try_from(r_opt.len()).unwrap().to_le_bytes());
    s.raw(r_opt);
    s.close()
        .close()
        .close()
        .open("hole markers")
        .open("axis0")
        .raw(b"U");
    let hm_opt = b"label=\xe9,diameter=0.010";
    s.raw(&u16::try_from(hm_opt.len()).unwrap().to_le_bytes());
    s.raw(hm_opt);
    s.close().close().trailer_and_end();

    let (_, losses) = run_annotations(s, true);
    assert!(
        losses
            .iter()
            .all(|l| l.code != EdrawingsLossCode::PropertyEncodingAssumed.kind()),
        "unexpected encoding-assumed loss: {losses:?}"
    );
}

#[test]
fn uses_first_matrix_per_segment_and_reports_extra_in_dim_annot() {
    let mut flip_first = IDENTITY;
    flip_first[9] = 0.010;
    let mut flip_second = IDENTITY;
    flip_second[9] = 0.005;
    let mut ts_first = IDENTITY;
    ts_first[9] = 0.002;
    let mut ts_second = IDENTITY;
    ts_second[9] = 0.007;
    let mut s = Stream::new();
    s.header(2)
        .user_option("length=3,angle=0")
        .open("dim_annot")
        .open("dim1")
        .user_option("entitytype=0:,annotdimcategory=2:")
        .open("flip1")
        .modelling_matrix(&flip_first)
        .modelling_matrix(&flip_second)
        .open("textseg0")
        .modelling_matrix(&ts_first)
        .modelling_matrix(&ts_second)
        .v_text()
        .close()
        .slot()
        .close()
        .close()
        .close()
        .separator();
    side_text_at(&mut s, 0, [0.001, 0.0, 0.0], "10.00");
    s.separator().trailer_and_end();

    let (ir, losses) = run_annotations(s, true);
    let pres = ir
        .model
        .pmi
        .iter()
        .find_map(|ann| match &ann.definition {
            PmiDefinition::Presentation(p) => Some(p),
            _ => None,
        })
        .expect("presentation");
    let origin = match &pres.placement {
        Some(Placement::Plane { plane, .. }) => {
            let m = plane.rows();
            [m[0][3], m[1][3], m[2][3]]
        }
        Some(Placement::Point(pt)) => {
            let p = pt.get();
            [p.x, p.y, p.z]
        }
        other => panic!("unexpected placement: {other:?}"),
    };
    assert!(
        (origin[0] - 13.0).abs() < 1e-4,
        "expected first-matrix origin x=13.0, got {origin:?}"
    );
    assert!(
        losses.iter().any(
            |l| l.code == EdrawingsLossCode::StructurePlacementIgnored.kind()
                && l.message.starts_with("2 ")
        ),
        "expected 2 ignored extra matrices, got: {losses:?}"
    );
}

#[test]
fn text_matrices_compose_past_f32_and_one_that_is_not_finite_is_ignored_and_reported() {
    for (inner_x, expected_x, ignored) in [(3.0e38, 6.0e41, false), (f32::NAN, 3.0e41, true)] {
        text_under_two_matrices(inner_x, expected_x, ignored);
    }
}

fn text_under_two_matrices(inner_x: f32, expected_x: f64, ignored: bool) {
    let mut far = IDENTITY;
    far[9] = 3.0e38;
    let mut inner = IDENTITY;
    inner[9] = inner_x;
    let mut s = Stream::new();
    s.header(2)
        .user_option("length=3,angle=0")
        .open("dim_annot")
        .open("dim1")
        .user_option("entitytype=0:,annotdimcategory=2:")
        .open("flip1")
        .modelling_matrix(&far)
        .open("textseg0")
        .modelling_matrix(&inner)
        .v_text()
        .close()
        .slot()
        .close()
        .close()
        .close()
        .separator();
    side_text_at(&mut s, 0, [0.001, 0.0, 0.0], "10.00");
    s.separator().trailer_and_end();

    let (ir, losses) = run_annotations(s, true);
    let x = ir
        .model
        .pmi
        .iter()
        .find_map(|ann| match &ann.definition {
            PmiDefinition::Presentation(p) => match &p.placement {
                Some(Placement::Plane { plane, .. }) => Some(plane.rows()[0][3]),
                Some(Placement::Point(point)) => Some(point.get().x),
                _ => None,
            },
            _ => None,
        })
        .expect("the text keeps the placement of the outer matrix");
    assert!((x / expected_x - 1.0).abs() < 1.0e-6, "got {x}");
    assert_eq!(
        losses
            .iter()
            .any(|l| l.code == EdrawingsLossCode::StructurePlacementIgnored.kind()),
        ignored
    );
}

/// The row-vector turn by 30 degrees about X after 45 degrees about Z, with
/// its rows times `scale`, in single precision.
fn turned_matrix(scale: f64) -> [f32; 12] {
    let (sz, cz) = std::f64::consts::FRAC_PI_4.sin_cos();
    let (sx, cx) = std::f64::consts::FRAC_PI_6.sin_cos();
    [
        cz * scale,
        sz * cx * scale,
        sz * sx * scale,
        -sz * scale,
        cz * cx * scale,
        cz * sx * scale,
        0.0,
        -sx * scale,
        cx * scale,
        0.05,
        0.0,
        0.0,
    ]
    .map(|value| cadmpeg_core::convert::f32_from_f64(value).unwrap())
}

fn only_presentation(ir: &CadIr) -> &cadmpeg_ir::pmi::Presentation {
    ir.model
        .pmi
        .iter()
        .find_map(|ann| match &ann.definition {
            PmiDefinition::Presentation(presentation) => Some(presentation),
            _ => None,
        })
        .expect("presentation")
}

#[test]
fn text_with_a_rounded_rotation_keeps_its_plane() {
    let mut s = Stream::new();
    s.header(2)
        .open("dim_annot")
        .open("annot1")
        .open("textseg0")
        .modelling_matrix(&turned_matrix(1.0))
        .v_text()
        .close()
        .slot()
        .close()
        .close()
        .separator();
    side_text_at(&mut s, 0, [0.0; 3], "NOTE");
    s.separator().trailer_and_end();

    let (ir, losses) = run_annotations(s, true);
    let Some(Placement::Plane { plane, .. }) = &only_presentation(&ir).placement else {
        panic!("the text has no plane");
    };
    assert!(plane.is_proper_rigid());
    assert!((plane.affine_rows()[2][1] - 0.5 * std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-6);
    assert!((plane.affine_rows()[0][3] - 50.0).abs() < 1e-4);
    assert!(!losses
        .iter()
        .any(|l| l.code == EdrawingsLossCode::AnnotationNotTransferred.kind()));
}

#[test]
fn sketch_picture_keeps_the_plane_of_a_rounded_rotation_and_reports_another_matrix() {
    let mut not_finite = turned_matrix(1.0);
    not_finite[0] = f32::NAN;
    for (matrix, rigid) in [
        (turned_matrix(1.0), true),
        (turned_matrix(2.0), false),
        (not_finite, false),
    ] {
        let mut s = Stream::new();
        s.header(2)
            .open("config0")
            .open("sheet0")
            .open("view0")
            .open("sketchbitmaps")
            .open("sketchbitmap0")
            .modelling_matrix(&matrix)
            .open("")
            .raw(&[b'V', 0x40, 0x00, b't']);
        push_pstr(&mut s, "tex_sketch");
        push_pstr(&mut s, "img_sketch");
        s.raw(&[0x02, 0x40, 0x11])
            .close()
            .close()
            .close()
            .close()
            .close()
            .close()
            .separator();
        side_image_jpeg(&mut s, 0, "img_sketch", b"\xff\xd8\xff\xe0jpeg");
        s.separator().trailer_and_end();

        let (ir, losses) = run_annotations(s, true);
        match &only_presentation(&ir).placement {
            Some(Placement::Plane { plane, .. }) => assert!(rigid && plane.is_proper_rigid()),
            Some(Placement::Point(point)) => {
                assert!(!rigid);
                assert!((point.get().x - 50.0).abs() < 1e-4);
            }
            other => panic!("unexpected placement: {other:?}"),
        }
        assert_eq!(
            losses
                .iter()
                .any(|l| l.code == EdrawingsLossCode::AnnotationNotTransferred.kind()),
            !rigid
        );
    }
}

#[test]
fn empty_boilerplate_review_segments_emit_no_markups_dropped() {
    let mut s = Stream::new();
    s.header(2)
        .open("reviews")
        .raw(&[b'H', 0x00, 0x80, 0x02, 0x00, 0x00, 0x00, 0x02, 0x00])
        .close()
        .open("sheetreviews")
        .raw(&[b'V', 0x80, 0x00, 0x00, 0x01, 0x00, 0x00])
        .close()
        .trailer_and_end();

    let (_ir, losses) = run_annotations(s, true);
    assert!(
        losses
            .iter()
            .all(|l| l.code != EdrawingsLossCode::MarkupsDropped.kind()),
        "empty review scaffolding must not report MarkupsDropped: {losses:?}"
    );
}

#[test]
fn node_text_slots_transfer_attributes_and_deduplicate_matching_name() {
    let mut s = Stream::new();
    s.header(2)
        .open("config0")
        .open("includes")
        .open("assempart0")
        .open("reference")
        .open("refname")
        .v_text()
        .close()
        .slot()
        .open("configname")
        .v_text()
        .close()
        .slot()
        .close()
        .open("name")
        .v_text()
        .close()
        .slot()
        .open("fulldescriptionname")
        .v_text()
        .close()
        .slot()
        .open("componentdescription")
        .v_text()
        .close()
        .slot()
        .close()
        .open("assempart1")
        .open("reference")
        .open("refname")
        .v_text()
        .close()
        .slot()
        .close()
        .open("name")
        .v_text()
        .close()
        .slot()
        .close()
        .close()
        .close()
        .separator();
    side_text_at(&mut s, 0, [0.0; 3], "Bracket-1");
    side_text_at(&mut s, 1, [0.0; 3], "CFG-A");
    side_text_at(&mut s, 2, [0.0; 3], "Bracket-1");
    side_text_at(&mut s, 3, [0.0; 3], "Bracket<1>");
    side_text_at(&mut s, 4, [0.0; 3], "Mounting bracket");
    side_text_at(&mut s, 5, [0.0; 3], "Pin-1");
    side_text_at(&mut s, 6, [0.0; 3], "Pin Display");
    s.separator().trailer_and_end();

    let bytes = s.into_bytes();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, view) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let tree = SegmentTree::collect(&ctx, view, Grammar::new(19, 10)).unwrap();
    let structure = Structure::from_tree_with_header(&ctx, &tree, None, None).unwrap();
    let mut ir = CadIr::empty();
    let root_id = crate::ids::definition(0);
    let mut root = ProductDefinition::root(root_id, ExternalDocument::default());
    root.kind = Some(ProductDefinitionKind::Group);
    ir.model.product_definitions.push(root);
    let mut claimed = ClaimedSide::default();
    for (idx, ref_slot) in [(0_usize, 0_u32), (1, 5)] {
        let part_id = crate::ids::definition(idx + 1);
        ir.model.product_definitions.push(ProductDefinition::new(
            part_id.clone(),
            cadmpeg_ir::products::Storage::Embedded,
        ));
        let occ = crate::ids::occurrence(idx);
        ir.model
            .occurrences
            .push(cadmpeg_ir::products::Occurrence::new(
                occ.clone(),
                part_id,
                None,
            ));
        ir.model.product_definitions[0].occurrences.push(occ);
        claimed.texts.insert(ref_slot);
    }
    let mut losses = Vec::new();
    super::apply(&ctx, &tree, &structure, &mut ir, &mut claimed, &mut losses).unwrap();
    assert!(validate_neutral(&ir).unwrap().is_ok());

    let has_attr = |occ_idx: usize, key: &str, val: &str| {
        ir.model.attributes.iter().any(|attr| {
            attr.target.entity == AttributeTarget::Occurrence(crate::ids::occurrence(occ_idx))
                && attr.name == key
                && attr.values == vec![Some(AttributeValue::String(val.to_owned()))]
        })
    };
    assert!(has_attr(0, "refconfigname", "CFG-A"));
    assert!(has_attr(0, "fulldescriptionname", "Bracket<1>"));
    assert!(has_attr(0, "componentdescription", "Mounting bracket"));
    assert!(!ir.model.attributes.iter().any(|attr| {
        attr.target.entity == AttributeTarget::Occurrence(crate::ids::occurrence(0))
            && attr.name == "display name"
    }));
    assert!(has_attr(1, "display name", "Pin Display"));
    assert!(
        losses
            .iter()
            .all(|l| l.code != EdrawingsLossCode::TextNotTransferred.kind()),
        "all node texts should be transferred or deduplicated: {losses:?}"
    );
}

#[test]
fn inactive_config_hole_marker_side_objects_are_claimed_once() {
    let mut s = Stream::new();
    s.header(2)
        .open("config0")
        .close()
        .open("config1")
        .raw(&[b'V', 0xff, 0x00, 0xff, 0xff, 0x00, 0x00, 0x03, 0x00])
        .open("hole markers")
        .open("axis0")
        .open("star")
        .marker(9)
        .close()
        .slot()
        .user_option("diameter=0.008")
        .close()
        .slot()
        .close()
        .close()
        .separator();
    side_marker(&mut s, 0, [0.0, 0.0, 0.0]);
    side_line(&mut s, 1, [0.0, 0.0, 0.0], [0.0, 0.0, 0.01]);
    s.separator().trailer_and_end();

    let bytes = s.into_bytes();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, view) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let tree = SegmentTree::collect(&ctx, view, Grammar::new(19, 10)).unwrap();
    let structure = Structure::from_tree_with_header(&ctx, &tree, None, None).unwrap();
    let mut ir = CadIr::empty();
    let mut claimed = ClaimedSide::default();
    let mut losses = Vec::new();
    super::apply(&ctx, &tree, &structure, &mut ir, &mut claimed, &mut losses).unwrap();
    assert_eq!(tree.annotation_object_count(&claimed.objects), 0);
    assert_eq!(
        losses
            .iter()
            .filter(|l| l.code == EdrawingsLossCode::AnnotationNotTransferred.kind())
            .count(),
        1
    );
}

#[test]
fn aggregates_structure_and_annotation_encoding_assumed_into_one_loss() {
    let mut s = Stream::new();
    s.header(2).open("config0").raw(b"U");
    let cfg_opt = b"config name=Caf\xe9";
    s.raw(&u16::try_from(cfg_opt.len()).unwrap().to_le_bytes());
    s.raw(cfg_opt);
    s.open("massprops").raw(b"U");
    let mat_opt = b"mass=1.0,material=\"Alloy\xe9\"";
    s.raw(&u16::try_from(mat_opt.len()).unwrap().to_le_bytes());
    s.raw(mat_opt);
    s.close().close().trailer_and_end();

    let (_ir, losses) = run_annotations(s, true);
    let enc_losses: Vec<_> = losses
        .iter()
        .filter(|l| l.code == EdrawingsLossCode::PropertyEncodingAssumed.kind())
        .collect();
    assert_eq!(enc_losses.len(), 1);
    assert!(
        enc_losses[0].message.starts_with("2 "),
        "expected combined count 2, got: {}",
        enc_losses[0].message
    );
}

fn side_polyline(out: &mut Stream, id: u32, pts_m: &[[f32; 3]]) {
    out.raw(b"s");
    out.raw(&id.to_le_bytes());
    out.raw(b"L");
    out.raw(&u32::try_from(pts_m.len()).unwrap().to_le_bytes());
    for pt in pts_m {
        push_f32s(out, pt);
    }
    out.close();
}

fn side_polygon(out: &mut Stream, id: u32, pts_m: &[[f32; 3]]) {
    out.raw(b"s");
    out.raw(&id.to_le_bytes());
    out.raw(b"G");
    out.raw(&u32::try_from(pts_m.len()).unwrap().to_le_bytes());
    for pt in pts_m {
        push_f32s(out, pt);
    }
    out.close();
}

#[test]
fn projects_dim_annot_strokes_into_presentation_curves_and_layer() {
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
        .open("sub0")
        .open("filled")
        .close()
        .slot()
        .close()
        .slot()
        .open("text0");
    font_record(&mut s, "`Sans`", 0.002);
    s.open("textseg0")
        .v_text()
        .close()
        .slot()
        .close()
        .close()
        .slot()
        .close()
        .close()
        .close()
        .close()
        .close()
        .close();
    s.separator();
    // 0: filled arrowhead polygon (closed triangle)
    side_polygon(
        &mut s,
        0,
        &[[0.0, 0.0, 0.0], [0.002, 0.001, 0.0], [0.002, -0.001, 0.0]],
    );
    // 1: extension line
    side_line(&mut s, 1, [0.0, 0.0, 0.0], [0.01, 0.0, 0.0]);
    // 2: text label
    side_text_at(&mut s, 2, [0.005, 0.002, 0.0], "10.00");
    // 3: polyline stroke
    side_polyline(
        &mut s,
        3,
        &[[0.0, 0.0, 0.0], [0.005, 0.005, 0.0], [0.01, 0.0, 0.0]],
    );
    s.separator().trailer_and_end();

    let (ir, losses) = run_annotations(s, true);
    let report = validate_neutral(&ir).unwrap();
    assert!(report.is_ok(), "{:#?}", report.findings);
    assert!(
        !losses
            .iter()
            .any(|l| l.code == EdrawingsLossCode::AnnotationNotTransferred.kind()),
        "{losses:#?}"
    );
    assert_eq!(ir.geometry.curves.len(), 3);
    let pres = ir
        .model
        .pmi
        .iter()
        .find_map(|ann| match &ann.definition {
            PmiDefinition::Presentation(p) => Some(p),
            _ => None,
        })
        .expect("presentation");
    assert_eq!(pres.curves.len(), 3);
    let layer = ir
        .model
        .presentation_layers
        .iter()
        .find(|l| l.name == "layer-1")
        .expect("layer-1");
    assert_eq!(layer.items.len(), 3);
}

#[test]
fn keeps_dim_annot_strokes_unclaimed_without_layer_or_with_ellipse() {
    let mut s = Stream::new();
    s.header(2).camera("").user_option("length=3,angle=0");
    s.open("config0")
        .open("sheet0")
        .open("view0")
        .open("2dmodel")
        .open("dim_annot")
        .open("dim1")
        .user_option("annot_view_id=200,entitytype=0:,annotdimcategory=2:,n=0 0 1")
        .open("sub0")
        .close()
        .slot()
        .open("layer-1")
        .open("sub1")
        .close()
        .slot()
        .close()
        .close()
        .close()
        .close()
        .close()
        .close()
        .close();
    s.separator();
    // 0: line without layer ancestor — left unclaimed
    side_line(&mut s, 0, [0.0, 0.0, 0.0], [0.01, 0.0, 0.0]);
    // 1: reopened object mixing a line and an unsupported ellipse — left unclaimed
    s.raw(b"s");
    s.raw(&1_u32.to_le_bytes());
    s.raw(b"l");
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
    super::apply(&ctx, &tree, &structure, &mut ir, &mut claimed, &mut losses).unwrap();
    ir.finalize();
    assert!(ir.geometry.curves.is_empty());
    assert_eq!(tree.annotation_object_count(&claimed.objects), 2);
}

#[test]
fn annotations_take_the_length_unit_of_the_stream() {
    let mut s = Stream::new();
    s.header(2)
        .user_option("model_units=25.4")
        .open("dim_annot")
        .open("annot1")
        .open("textseg0")
        .modelling_matrix(&translation([1.0, 0.0, 0.0]));
    font_record(&mut s, "Sans", 0.125);
    s.v_text()
        .close()
        .slot()
        .open("layer-1")
        .open("sub0")
        .close()
        .slot()
        .close()
        .close()
        .close()
        .open("hole markers")
        .open("axis3")
        .open("star")
        .close()
        .slot()
        .user_option("diameter=0.5")
        .close()
        .close()
        .separator();
    side_text_at(&mut s, 0, [1.0, 0.0, 0.0], "NOTE");
    side_line(&mut s, 1, [1.0, 0.0, 0.0], [1.0, 4.0, 0.0]);
    side_marker(&mut s, 2, [0.0, 3.0, 0.0]);
    s.separator().trailer_and_end();

    let (ir, _) = run_annotations(s, true);
    let origins: Vec<[f64; 3]> = ir
        .model
        .pmi
        .iter()
        .filter_map(|ann| match &ann.definition {
            PmiDefinition::Presentation(presentation) => presentation.placement.as_ref(),
            _ => None,
        })
        .map(|placement| match placement {
            Placement::Point(point) => {
                let p = point.get();
                [p.x, p.y, p.z]
            }
            Placement::Plane { plane, .. } => plane.affine_rows().map(|row| row[3]),
            other => panic!("placement in model space: {other:?}"),
        })
        .collect();
    assert_eq!(origins.len(), 2);
    for want in [[50.8, 0.0, 0.0], [0.0, 76.2, 0.0]] {
        assert!(
            origins
                .iter()
                .any(|got| got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-4)),
            "{want:?} in {origins:?}"
        );
    }
    let height = ir.model.pmi.iter().find_map(|ann| match &ann.definition {
        PmiDefinition::Presentation(p) => p.text_style.as_ref()?.height,
        _ => None,
    });
    assert!((height.unwrap().get() - 3.175).abs() < 1e-9, "{height:?}");
    let diameter = ir.model.pmi.iter().find_map(|ann| match &ann.definition {
        PmiDefinition::Dimension(d) => d.literal_nominal().map(|v| v.value.get()),
        _ => None,
    });
    assert!((diameter.unwrap() - 12.7).abs() < 1e-6, "{diameter:?}");
    let [curve] = ir.geometry.curves.as_slice() else {
        panic!("one stroke: {:?}", ir.geometry.curves);
    };
    let CurveGeometry::Solved(SolvedCurveGeometry::Polyline(stroke)) = &curve.geometry else {
        panic!("a polyline: {:?}", curve.geometry);
    };
    let ends: Vec<[f64; 3]> = stroke
        .points()
        .map(|point| {
            let p = point.get();
            [p.x, p.y, p.z]
        })
        .collect();
    assert_eq!(ends.len(), 2);
    for (got, want) in ends.iter().zip([[25.4, 0.0, 0.0], [25.4, 101.6, 0.0]]) {
        assert!(
            got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-4),
            "{ends:?}"
        );
    }
}

fn side_line_and_circle(out: &mut Stream, id: u32, line: [[f32; 3]; 2], circle: [[f32; 3]; 3]) {
    out.raw(b"s");
    out.raw(&id.to_le_bytes());
    out.raw(b"l");
    push_f32s(out, &line[0]);
    push_f32s(out, &line[1]);
    out.raw(b"C");
    for pt in circle {
        push_f32s(out, &pt);
    }
    out.raw(&[0]);
    out.close();
}

#[test]
fn dim_annot_circle_stroke_transfers_circle_and_line_in_stream_units() {
    let mut s = Stream::new();
    s.header(0)
        .user_option("model_units=25.4")
        .open("dim_annot")
        .open("dim1")
        .user_option("annot_view_id=200,entitytype=0:,annotdimcategory=2:,n=0 1 0")
        .open("layer-1")
        .open("sub0")
        .close()
        .slot()
        .close()
        .close()
        .close()
        .separator();
    // Circle centered at (1, 0.5, 2) with radius 0.25 in stream units (inches)
    // in the plane y = 0.5.
    side_line_and_circle(
        &mut s,
        0,
        [[0.0, 0.5, 2.0], [1.0, 0.5, 2.0]],
        [[1.25, 0.5, 2.0], [1.0, 0.5, 2.25], [0.75, 0.5, 2.0]],
    );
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
    super::apply(&ctx, &tree, &structure, &mut ir, &mut claimed, &mut losses).unwrap();
    ir.finalize();

    assert_eq!(tree.annotation_object_count(&claimed.objects), 0);
    assert_eq!(ir.geometry.curves.len(), 2);
    assert!(matches!(
        ir.geometry.curves[0].geometry,
        CurveGeometry::Solved(SolvedCurveGeometry::Polyline(_))
    ));
    let CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)) =
        &ir.geometry.curves[1].geometry
    else {
        panic!(
            "expected circle curve: {:?}",
            ir.geometry.curves[1].geometry
        );
    };
    let center = circle.center().get();
    for (got, want) in [center.x, center.y, center.z]
        .into_iter()
        .zip([25.4, 12.7, 50.8])
    {
        assert!((got - want).abs() < 1e-4, "center={center:?}, want={want}");
    }
    assert!(
        (circle.radius().get() - 6.35).abs() < 1e-4,
        "radius={}",
        circle.radius().get()
    );
    let axis = *circle.frame().axis().as_raw();
    assert!(axis.y.abs() > 0.999, "axis={axis:?}");
    assert_eq!(ir.model.presentation_layers.len(), 1);
    assert_eq!(ir.model.presentation_layers[0].items.len(), 2);
    let pres = ir
        .model
        .pmi
        .iter()
        .find_map(|ann| match &ann.definition {
            PmiDefinition::Presentation(p) => Some(p),
            _ => None,
        })
        .expect("presentation");
    assert_eq!(pres.curves.len(), 2);
    let report = validate_neutral(&ir).unwrap();
    assert!(report.is_ok(), "unexpected findings: {report:?}");
}

#[test]
fn dim_annot_collinear_circle_stays_unclaimed() {
    let mut s = Stream::new();
    s.header(0)
        .open("dim_annot")
        .open("dim1")
        .user_option("annot_view_id=200,entitytype=0:,annotdimcategory=2:,n=0 0 1")
        .open("layer-1")
        .open("sub0")
        .close()
        .slot()
        .close()
        .close()
        .close()
        .separator();
    side_line_and_circle(
        &mut s,
        0,
        [[0.0, 0.0, 0.0], [0.01, 0.0, 0.0]],
        [[0.0, 0.0, 0.0], [0.01, 0.0, 0.0], [0.02, 0.0, 0.0]],
    );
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
    super::apply(&ctx, &tree, &structure, &mut ir, &mut claimed, &mut losses).unwrap();
    ir.finalize();

    assert!(ir.geometry.curves.is_empty());
    assert_eq!(tree.annotation_object_count(&claimed.objects), 1);
}

#[test]
fn dim_annot_non_uniform_circle_stays_unclaimed() {
    let mut s = Stream::new();
    s.header(0)
        .open("dim_annot")
        .open("dim1")
        .user_option("annot_view_id=200,entitytype=0:,annotdimcategory=2:,n=0 0 1")
        .open("layer-1")
        .modelling_matrix(&[2.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0])
        .open("sub0")
        .close()
        .slot()
        .close()
        .close()
        .close()
        .separator();
    side_line_and_circle(
        &mut s,
        0,
        [[0.0, 0.0, 0.0], [0.01, 0.0, 0.0]],
        [[0.01, 0.0, 0.0], [0.0, 0.01, 0.0], [-0.01, 0.0, 0.0]],
    );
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
    super::apply(&ctx, &tree, &structure, &mut ir, &mut claimed, &mut losses).unwrap();
    ir.finalize();

    assert!(ir.geometry.curves.is_empty());
    assert_eq!(tree.annotation_object_count(&claimed.objects), 1);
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
        super::apply(&ctx, &tree, &structure, &mut ir, &mut claimed, &mut losses).unwrap();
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

mod perimeter_curves;
mod styles_and_strokes;
mod views;
