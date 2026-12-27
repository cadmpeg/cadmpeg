// SPDX-License-Identifier: Apache-2.0
//! Unit tests for `notes` camera, scene, annotation, datum, and scope mapping.

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
use cadmpeg_ir::appearance::Appearance;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::datum::DatumElement;
use cadmpeg_ir::drawings::DrawingDefinition;
use cadmpeg_ir::pmi::{PmiDefinition, PmiDimensionKind, PmiTarget, PresentationForm};
use cadmpeg_ir::presentation::PresentationLayer;
use cadmpeg_ir::products::{ExternalDocument, ProductDefinition, Storage};
use cadmpeg_ir::topology::{Body, BodyKind, Unstated};
use cadmpeg_ir::validate::validate_neutral;
use cadmpeg_ir::CadIr;

use super::*;
use crate::model::builder::ModelBuilder;
use crate::model::{
    ArcParams, Axes, Camera, CurveKind, DefinitionKind, DimConnection, Dimension, DimensionKind,
    DrawFlags, Font, GuidePoint, InstanceKind, Rgba, Scene, SkpFamily, SkpTransform, Style, Text,
};

fn with_ctx<R>(depth: DecodeDepth, f: impl FnOnce(&DecodeContext<'_>) -> R) -> R {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let bytes = [0_u8; 0];
    let (ctx, _view) =
        DecodeContext::from_root_bytes_at(&bytes, &arena, &policy, depth).expect("context");
    let out = f(&ctx);
    ctx.finish_session().expect("finish session");
    out
}

fn seed_model_ir(model: &SkpModel) -> CadIr {
    let mut ir = CadIr::empty();
    for (idx, def) in model.definitions.iter().enumerate() {
        let def_idx = DefIdx::from_usize(idx).expect("def idx");
        let dk = ids::definition_key(def_idx, def);
        let pd = if def_idx == DefIdx::ROOT {
            ProductDefinition::root(ids::root_definition_id(), ExternalDocument::default())
        } else {
            ProductDefinition::new(ids::definition_id(dk), Storage::Embedded)
        };
        ir.model.product_definitions.push(pd);
    }
    for mat in &model.materials {
        let app = Appearance::new(ids::appearance_id(mat.entity_id));
        ir.model.appearances.push(app);
    }
    for (idx, layer) in model.layers.iter().enumerate() {
        let key = if layer.entity_id != 0 {
            format!("t{}", layer.entity_id)
        } else {
            format!("ti{idx}")
        };
        let raw = Identity::compose(
            &cadmpeg_ir::identity_namespace!("skp", "tag", "layer"),
            IdentityKey::encode_key_text(&key),
        );
        let lid = cadmpeg_ir::ids::LayerId::mint(raw.as_str()).expect("valid layer id");
        let mut pl = PresentationLayer::new(lid, layer.name.clone());
        pl.visible = Some(layer.visible);
        ir.model.presentation_layers.push(pl);
    }
    ir.model.product_definitions.sort_by(|a, b| a.id.cmp(&b.id));
    ir.model.appearances.sort_by(|a, b| a.id.cmp(&b.id));
    ir.model.presentation_layers.sort_by(|a, b| a.id.cmp(&b.id));
    ir
}

fn assert_valid(ir: &CadIr) {
    let report = validate_neutral(ir).expect("validate_neutral succeeds");
    assert!(
        report.findings.is_empty(),
        "unexpected validation findings: {:?}",
        report.findings
    );
}

#[test]
fn maps_model_camera_and_scenes_with_unit_axes_and_skips_bad_camera() {
    let mut b = ModelBuilder::new(SkpFamily::Vff, "25.0.0");
    let layer_b = b.add_layer(10, "TagB", true, None);
    let style = b.add_style(Style {
        entity_id: 20,
        persistent_id: None,
        guid: None,
        name: "Simple".to_owned(),
        description: String::new(),
        path: None,
        member_path: None,
        xml: None,
        properties: BTreeMap::new(),
    });
    b.add_scene(Scene {
        entity_id: 30,
        persistent_id: None,
        name: "Front".to_owned(),
        description: "Front view\r\nline 2".to_owned(),
        flags: 0x03FF,
        camera: Some(Camera {
            eye: [0.0, -10.0, 0.0],
            target: [0.0, 0.0, 0.0],
            up: [0.0, 0.0, 1.0],
            perspective: false,
            fov_deg: None,
            height: Some(20.0),
            aspect_ratio: Some(0.0),
            fov_is_height: Some(true),
            clip_near: Some(1.0),
            clip_far: Some(1000.0),
            is_2d: false,
            scale_2d: None,
            center_2d: None,
            image_width: None,
            description: None,
        }),
        shadows: None,
        rendering_options: None,
        axes: None,
        style: Some(style),
        hidden_layer_ids: vec![10],
        hidden_entity_ids: vec![99],
        active_section_id: Some(77),
        include_in_animation: true,
        transition_time: Some(1.5),
        delay_time: Some(-1.0),
        attr_dicts: crate::model::Span::EMPTY,
    });
    b.add_scene(Scene {
        entity_id: 31,
        persistent_id: None,
        name: "BrokenCam".to_owned(),
        description: String::new(),
        flags: 0x0001,
        camera: Some(Camera {
            eye: [0.0, 0.0, 1.0],
            target: [0.0, 0.0, 0.0],
            up: [8.0e-320, f64::MAX, 0.0],
            perspective: true,
            fov_deg: Some(35.0),
            height: None,
            aspect_ratio: None,
            fov_is_height: None,
            clip_near: None,
            clip_far: None,
            is_2d: false,
            scale_2d: None,
            center_2d: None,
            image_width: None,
            description: None,
        }),
        shadows: None,
        rendering_options: None,
        axes: None,
        style: None,
        hidden_layer_ids: Vec::new(),
        hidden_entity_ids: Vec::new(),
        active_section_id: None,
        include_in_animation: false,
        transition_time: None,
        delay_time: None,
        attr_dicts: crate::model::Span::EMPTY,
    });
    let _ = layer_b;
    let mut model = b.build();
    model.camera = Some(Camera {
        eye: [10.0, 0.0, 0.0],
        target: [0.0, 0.0, 0.0],
        up: [0.0, 0.0, 1.0],
        perspective: true,
        fov_deg: Some(35.0),
        height: None,
        aspect_ratio: Some(0.0),
        fov_is_height: Some(true),
        clip_near: Some(1.0),
        clip_far: Some(1000.0),
        is_2d: false,
        scale_2d: None,
        center_2d: None,
        image_width: None,
        description: None,
    });

    let mut ir = seed_model_ir(&model);
    let mut losses = Vec::new();
    with_ctx(DecodeDepth::Design, |ctx| {
        emit_notes(ctx, &model, &mut ir, &mut losses).expect("emit_notes succeeds");
    });
    assert_valid(&ir);
    assert_eq!(ir.model.drawings.len(), 3);

    // Model camera: eye=(10,0,0), target=(0,0,0), up=(0,0,1) => unit z=(1,0,0), x=(0,1,0), y=(0,0,1).
    let model_cam = ir
        .model
        .drawings
        .iter()
        .find(|d| d.id == model_camera_drawing_id())
        .expect("model camera drawing");
    let DrawingDefinition::View(mcam) = &model_cam.definition else {
        panic!("expected view");
    };
    let dir_vec = Vector3::from(*mcam.direction.expect("direction").as_raw());
    assert!((dir_vec.norm() - 1.0).abs() < 1e-12);
    let axes = mcam.axes().expect("orthonormal axes");
    assert!((axes[0].dot(Vector3::new(0.0, 1.0, 0.0)) - 1.0).abs() < 1e-12);
    assert!((axes[1].dot(Vector3::new(0.0, 0.0, 1.0)) - 1.0).abs() < 1e-12);
    assert!((axes[2].dot(Vector3::new(1.0, 0.0, 0.0)) - 1.0).abs() < 1e-12);
    assert!((mcam.perspective.expect("perspective").get() - 254.0).abs() < 1e-9);

    let scene = ir
        .model
        .drawings
        .iter()
        .find(|d| d.id == ids::drawing_id(30))
        .expect("Front scene drawing");
    assert_eq!(scene.name.as_deref(), Some("Front"));
    let DrawingDefinition::View(scam) = &scene.definition else {
        panic!("expected view");
    };
    assert!(scam.perspective.is_none());
    let sdir = Vector3::from(*scam.direction.expect("scene direction").as_raw());
    assert!((sdir.norm() - 1.0).abs() < 1e-12);
    let saxes = scam.axes().expect("orthonormal axes");
    assert!((saxes[0].dot(Vector3::new(1.0, 0.0, 0.0)) - 1.0).abs() < 1e-12);
    assert!((saxes[1].dot(Vector3::new(0.0, 0.0, 1.0)) - 1.0).abs() < 1e-12);
    assert!((saxes[2].dot(Vector3::new(0.0, -1.0, 0.0)) - 1.0).abs() < 1e-12);
    assert!(scene
        .source_settings
        .contains_key(&skp_key("hidden_layer_names").expect("key")));
    assert!(scene
        .source_settings
        .contains_key(&skp_key("style_name").expect("key")));

    let bad_scene = ir
        .model
        .drawings
        .iter()
        .find(|d| d.id == ids::drawing_id(31))
        .expect("BrokenCam scene drawing");
    let DrawingDefinition::View(bad) = &bad_scene.definition else {
        panic!("expected view");
    };
    assert!(bad.direction.is_none());
    assert!(losses.iter().any(|l| SkpLossCode::CameraInvalid.matches(l)));
    let scene_losses: Vec<_> = losses
        .iter()
        .filter(|l| SkpLossCode::ScenePropertiesNative.matches(l))
        .collect();
    assert_eq!(scene_losses.len(), 1);
    assert_eq!(scene_losses[0].count, Some(2));
    assert_eq!(scene_losses[0].severity, cadmpeg_ir::report::Severity::Info);
}

#[test]
fn maps_texts_dimensions_and_component_ownership_once() {
    let mut b = ModelBuilder::new(SkpFamily::Classic, "17.0.1");
    let layer = b.add_layer(1, "Notes", true, None);
    let mat = b.add_material(
        2,
        "Red",
        Rgba {
            r: 220,
            g: 0,
            b: 0,
            a: 255,
        },
    );
    let f_world = b.add_font(Font {
        entity_id: 3,
        face_name: "Tahoma".to_owned(),
        italic: false,
        bold: false,
        point_size: Some(12),
        use_world_size: true,
        world_size: Some(2.0),
    });
    let f_pt = b.add_font(Font {
        entity_id: 4,
        face_name: "Arial".to_owned(),
        italic: false,
        bold: false,
        point_size: Some(18),
        use_world_size: false,
        world_size: None,
    });

    let comp = b.add_definition(50, DefinitionKind::Component, "Box");
    b.add_instance(
        DefIdx::ROOT,
        60,
        InstanceKind::Component,
        comp,
        SkpTransform::identity(),
        (None, None, None),
    );
    b.add_instance(
        DefIdx::ROOT,
        61,
        InstanceKind::Component,
        comp,
        SkpTransform {
            translation: [100.0, 0.0, 0.0],
            ..SkpTransform::identity()
        },
        (None, None, None),
    );

    b.add_text(
        DefIdx::ROOT,
        Text {
            entity_id: 100,
            persistent_id: None,
            body: "Screen\r\nnote".to_owned(),
            anchor: [0.0, 0.0, 0.0],
            vector: [0.0, 0.0, 0.0],
            up: None,
            attached_entity_id: None,
            font: Some(f_pt),
            arrow_type: Some(0),
            leader_type: Some(0),
            has_leader: false,
            screen_position: Some([0.25, 0.75]),
            material: Some(mat),
            layer: Some(layer),
            flags: DrawFlags::default(),
            attr_dicts: crate::model::Span::EMPTY,
        },
    );
    b.add_text(
        DefIdx::ROOT,
        Text {
            entity_id: 101,
            persistent_id: None,
            body: "Pushpin".to_owned(),
            anchor: [1.0, 2.0, 3.0],
            vector: [10.0, 0.0, 0.0],
            up: Some([0.0, 0.0, 1.0]),
            attached_entity_id: None,
            font: Some(f_world),
            arrow_type: Some(3),
            leader_type: Some(2),
            has_leader: true,
            screen_position: None,
            material: None,
            layer: Some(layer),
            flags: DrawFlags::from_bits(DrawFlags::HIDDEN),
            attr_dicts: crate::model::Span::EMPTY,
        },
    );
    b.add_text(
        DefIdx::ROOT,
        Text {
            entity_id: 102,
            persistent_id: None,
            body: "ViewTip".to_owned(),
            anchor: [0.0, 0.0, 0.0],
            vector: [4.0, 3.0, 0.0],
            up: Some([0.0, 0.0, 1.0]),
            attached_entity_id: None,
            font: None,
            arrow_type: Some(1),
            leader_type: Some(1),
            has_leader: true,
            screen_position: None,
            material: None,
            layer: None,
            flags: DrawFlags::default(),
            attr_dicts: crate::model::Span::EMPTY,
        },
    );
    b.add_text(
        comp,
        Text {
            entity_id: 103,
            persistent_id: None,
            body: "Once".to_owned(),
            anchor: [0.0, 0.0, 0.0],
            vector: [0.0, 0.0, 0.0],
            up: None,
            attached_entity_id: None,
            font: None,
            arrow_type: None,
            leader_type: Some(2),
            has_leader: false,
            screen_position: None,
            material: None,
            layer: None,
            flags: DrawFlags::default(),
            attr_dicts: crate::model::Span::EMPTY,
        },
    );

    b.add_dimension(
        DefIdx::ROOT,
        Dimension {
            entity_id: 200,
            persistent_id: None,
            kind: DimensionKind::Linear,
            start: DimConnection {
                point: [0.0, 0.0, 0.0],
                target_entity_id: None,
                vertex_entity_id: None,
                instance_path: Vec::new(),
            },
            end: Some(DimConnection {
                point: [10.0, 0.0, 0.0],
                target_entity_id: None,
                vertex_entity_id: None,
                instance_path: Vec::new(),
            }),
            normal: Some([0.0, 0.0, 1.0]),
            x_axis: Some([1.0, 0.0, 0.0]),
            offset: Some(2.0),
            radial_angle: None,
            text: Some("Custom 254".to_owned()),
            arrow_type: Some(3),
            align_mode: Some(1),
            font: Some(f_world),
            material: Some(mat),
            layer: Some(layer),
            flags: DrawFlags::default(),
            attr_dicts: crate::model::Span::EMPTY,
        },
    );
    b.add_dimension(
        comp,
        Dimension {
            entity_id: 201,
            persistent_id: None,
            kind: DimensionKind::Linear,
            start: DimConnection {
                point: [0.0, 0.0, 0.0],
                target_entity_id: None,
                vertex_entity_id: None,
                instance_path: Vec::new(),
            },
            end: Some(DimConnection {
                point: [0.0, 4.0, 0.0],
                target_entity_id: None,
                vertex_entity_id: None,
                instance_path: Vec::new(),
            }),
            normal: Some([0.0, 0.0, 1.0]),
            x_axis: Some([1.0, 0.0, 0.0]),
            offset: Some(1.0),
            radial_angle: None,
            text: None,
            arrow_type: Some(3),
            align_mode: Some(2),
            font: None,
            material: None,
            layer: None,
            flags: DrawFlags::default(),
            attr_dicts: crate::model::Span::EMPTY,
        },
    );

    let v0 = b.add_vertex(DefIdx::ROOT, 300, [5.0, 0.0, 0.0]);
    let v1 = b.add_vertex(DefIdx::ROOT, 301, [0.0, 5.0, 0.0]);
    let e0 = b.add_edge(DefIdx::ROOT, 302, v0, v1, DrawFlags::default(), None);
    b.add_curve(
        DefIdx::ROOT,
        303,
        CurveKind::Arc,
        &[e0],
        true,
        Some(ArcParams {
            center: [0.0, 0.0, 0.0],
            normal: [0.0, 0.0, 1.0],
            x_axis: [5.0, 0.0, 0.0],
            y_axis: [0.0, 5.0, 0.0],
            radius: 5.0,
            minor_radius: None,
            start_angle: 0.0,
            end_angle: 0.0,
            num_segments: 24,
        }),
    );
    b.add_dimension(
        DefIdx::ROOT,
        Dimension {
            entity_id: 202,
            persistent_id: None,
            kind: DimensionKind::Diameter,
            start: DimConnection {
                point: [0.0, 0.0, 0.0],
                target_entity_id: Some(302),
                vertex_entity_id: None,
                instance_path: Vec::new(),
            },
            end: None,
            normal: None,
            x_axis: None,
            offset: Some(1.5),
            radial_angle: Some(0.5),
            text: None,
            arrow_type: Some(1),
            align_mode: None,
            font: None,
            material: None,
            layer: None,
            flags: DrawFlags::default(),
            attr_dicts: crate::model::Span::EMPTY,
        },
    );

    let model = b.build();
    let mut ir = seed_model_ir(&model);
    // Seed both the edge and its parent circle curve so radial target preference is proven.
    ir.geometry.edges.push(cadmpeg_ir::topology::Edge::new(
        ids::edge_id(0, 302),
        cadmpeg_ir::topology::EdgeCarrier::unbounded(None),
    ));
    ir.geometry.curves.push(cadmpeg_ir::geometry::Curve::new(
        ids::curve_id(0, 303),
        cadmpeg_ir::geometry::CurveGeometry::Solved(
            cadmpeg_ir::geometry::SolvedCurveGeometry::Line(
                cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                    cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
                    cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
                )
                .unwrap(),
            ),
        ),
    ));
    let mut losses = Vec::new();
    with_ctx(DecodeDepth::Design, |ctx| {
        emit_notes(ctx, &model, &mut ir, &mut losses).expect("emit_notes succeeds");
    });
    assert!(validate_neutral(&ir)
        .unwrap()
        .findings
        .iter()
        .all(|f| f.check != cadmpeg_ir::report::check::Check::ArenaOrder));

    assert_eq!(ir.model.pmi.len(), 10);
    assert_eq!(ir.model.appearance_bindings.len(), 2);
    assert_eq!(ir.model.presentation_layers[0].items.len(), 3);

    let screen = ir
        .model
        .pmi
        .iter()
        .find(|p| p.id == ids::pmi_id("text", 0, 100))
        .expect("screen text");
    let PmiDefinition::Presentation(sp) = &screen.definition else {
        panic!("expected presentation");
    };
    assert_eq!(sp.text.as_deref(), Some("Screen\nnote"));
    assert!(sp.placement.is_none());

    let pin = ir
        .model
        .pmi
        .iter()
        .find(|p| p.id == ids::pmi_id("text", 0, 101))
        .expect("pushpin text");
    assert_eq!(pin.visible, Some(false));
    let PmiDefinition::Presentation(pp) = &pin.definition else {
        panic!("expected presentation");
    };
    assert!(matches!(
        &pp.form,
        Some(PresentationForm::Leader { path })
            if path.len() == 2 && (path[1].get()[0] - 254.0).abs() < 1e-9
    ));
    let ts = pp.text_style.as_ref().expect("world font style");
    assert!((ts.height.expect("height").get() - 50.8).abs() < 1e-9);

    let dim_sem = ir
        .model
        .pmi
        .iter()
        .find(|p| p.id == ids::pmi_id("dim-sem", 0, 200))
        .expect("dim sem");
    let PmiDefinition::Dimension(sem) = &dim_sem.definition else {
        panic!("expected dim");
    };
    assert!((sem.literal_nominal().expect("nominal").value.get() - 254.0).abs() < 1e-9);

    let dim_pres = ir
        .model
        .pmi
        .iter()
        .find(|p| p.id == ids::pmi_id("dim-pres", 0, 200))
        .expect("dim pres");
    let PmiDefinition::Presentation(dp) = &dim_pres.definition else {
        panic!("expected presentation");
    };
    assert_eq!(dp.text.as_deref(), Some("Custom 254"));
    let Some(PresentationForm::Dimension(disp)) = &dp.form else {
        panic!("expected dimension display");
    };
    let lat = disp.line_at.expect("line_at").get();
    assert!(lat[0].abs() < 1e-9 && (lat[1] - 50.8).abs() < 1e-9);

    let comp_dim_sem = ir
        .model
        .pmi
        .iter()
        .find(|p| p.id == ids::pmi_id("dim-sem", 50, 201))
        .expect("comp dim sem");
    let PmiDefinition::Dimension(csem) = &comp_dim_sem.definition else {
        panic!("expected dimension");
    };
    assert!((csem.literal_nominal().expect("nominal").value.get() - 101.6).abs() < 1e-9);
    assert!(matches!(
        csem.along,
        Some(cadmpeg_ir::pmi::MeasuredAlong::Direction(v)) if (v.as_raw()[1] - 1.0).abs() < 1e-9
    ));
    let comp_dim = ir
        .model
        .pmi
        .iter()
        .find(|p| p.id == ids::pmi_id("dim-pres", 50, 201))
        .expect("comp dim");
    let PmiDefinition::Presentation(cdp) = &comp_dim.definition else {
        panic!("expected presentation");
    };
    let Some(PresentationForm::Dimension(cdisp)) = &cdp.form else {
        panic!("expected dimension display");
    };
    let clat = cdisp.line_at.expect("line_at").get();
    assert!((clat[0] + 25.4).abs() < 1e-9 && clat[1].abs() < 1e-9);

    let dia = ir
        .model
        .pmi
        .iter()
        .find(|p| p.id == ids::pmi_id("dim-sem", 0, 202))
        .expect("dia dim");
    assert!(
        matches!(
            dia.targets.first().map(|t| &t.entity),
            Some(PmiTarget::Curve { curve }) if *curve == ids::curve_id(0, 303)
        ),
        "diameter dim must target the parent curve, got {:?}",
        dia.targets
    );
    let PmiDefinition::Dimension(dsem) = &dia.definition else {
        panic!("expected dim");
    };
    assert_eq!(dsem.dimension, PmiDimensionKind::Diameter);
    assert!((dsem.literal_nominal().expect("nominal").value.get() - 254.0).abs() < 1e-9);

    let dia_pres = ir
        .model
        .pmi
        .iter()
        .find(|p| p.id == ids::pmi_id("dim-pres", 0, 202))
        .expect("dia pres");
    assert!(matches!(
        dia_pres.source_settings.get(&skp_key("offset_mm").expect("key")),
        Some(cadmpeg_ir::design::options::NativeOption::Real(
            cadmpeg_ir::design::dimension::Dimension::Literal(r)
        )) if (r.get() - 38.1).abs() < 1e-9
    ));

    assert!(losses
        .iter()
        .any(|l| SkpLossCode::NoteScreenPlacement.matches(l)));
    assert!(losses
        .iter()
        .any(|l| SkpLossCode::NoteLeaderViewFrame.matches(l)));
    assert!(losses
        .iter()
        .any(|l| SkpLossCode::NoteFontSizeApproximated.matches(l)));
    assert!(losses
        .iter()
        .any(|l| SkpLossCode::DimensionTextOverride.matches(l)));
    assert!(losses
        .iter()
        .any(|l| SkpLossCode::DimensionPlacementUnresolved.matches(l)));
}

#[test]
fn maps_guides_sections_and_non_identity_axes_and_respects_design_scope() {
    let mut b = ModelBuilder::new(SkpFamily::Vff, "26.0.0");
    b.add_guide_line(
        DefIdx::ROOT,
        crate::model::GuideLine {
            entity_id: 400,
            persistent_id: None,
            point: [0.0, 0.0, 0.0],
            direction: [1.0, 0.0, 0.0],
            start_param: -1.0e30,
            end_param: 1.0e30,
            stipple: Some(0xFFFF),
            layer: None,
            flags: DrawFlags::default(),
            attr_dicts: crate::model::Span::EMPTY,
        },
    );
    b.add_guide_point(
        DefIdx::ROOT,
        crate::model::GuidePoint {
            entity_id: 401,
            persistent_id: None,
            position: [1.0, 2.0, 3.0],
            from_position: Some([1.0, 2.0, 0.0]),
            display_as_line: true,
            layer: None,
            flags: DrawFlags::default(),
            attr_dicts: crate::model::Span::EMPTY,
        },
    );
    b.add_section_plane(
        DefIdx::ROOT,
        crate::model::SectionPlane {
            entity_id: 402,
            persistent_id: None,
            plane: [0.0, 0.0, 1.0, -10.0],
            name: Some("Section A".to_owned()),
            symbol: Some("A".to_owned()),
            active: true,
            layer: None,
            flags: DrawFlags::default(),
            attr_dicts: crate::model::Span::EMPTY,
        },
    );
    let mut model = b.build();
    model.axes = Some(Axes {
        origin: [1.0, 0.0, 0.0],
        x: [0.0, 1.0, 0.0],
        y: [-1.0, 0.0, 0.0],
        z: [0.0, 0.0, 1.0],
    });

    let mut ir = seed_model_ir(&model);
    let mut losses = Vec::new();
    with_ctx(DecodeDepth::Design, |ctx| {
        emit_notes(ctx, &model, &mut ir, &mut losses).expect("emit_notes succeeds");
    });
    assert_valid(&ir);
    assert_eq!(ir.design.features.len(), 4);
    assert!(losses
        .iter()
        .any(|l| SkpLossCode::GuidePropertiesNative.matches(l)
            && l.severity == cadmpeg_ir::report::Severity::Info
            && l.count == Some(3)));
    assert!(!losses
        .iter()
        .any(|l| SkpLossCode::GuideUnresolved.matches(l)));
    let sec = ir
        .design
        .features
        .iter()
        .find(|f| f.name.as_deref() == Some("Section A"))
        .expect("section plane");
    let FeatureOperation::Datum(sec_datum) = &sec.definition.operation else {
        panic!("expected datum");
    };
    let DatumElement::Plane(plane) = &sec_datum.element else {
        panic!("expected plane");
    };
    let z = plane
        .resolved
        .as_ref()
        .expect("resolved plane")
        .origin
        .get()
        .z;
    assert!((z - 254.0).abs() < 1e-9);

    let mut model_only = seed_model_ir(&model);
    let mut losses2 = Vec::new();
    with_ctx(DecodeDepth::Geometry, |ctx| {
        emit_notes(ctx, &model, &mut model_only, &mut losses2).expect("emit_notes succeeds");
    });
    assert!(model_only.design.features.is_empty());
    assert!(losses2
        .iter()
        .any(|l| SkpLossCode::GuideDesignExcluded.matches(l)));
}

#[test]
fn resolves_instance_paths_vertex_anchors_and_isolates_bad_records() {
    let mut b = ModelBuilder::new(SkpFamily::Vff, "25.0.0");
    let comp = b.add_definition(10, DefinitionKind::Component, "Part");
    let _v_local = b.add_vertex(comp, 11, [2.0, 0.0, 0.0]);
    let _inst = b.add_instance(
        DefIdx::ROOT,
        12,
        InstanceKind::Component,
        comp,
        SkpTransform {
            translation: [8.0, 0.0, 0.0],
            ..SkpTransform::identity()
        },
        (None, None, None),
    );
    b.add_dimension(
        DefIdx::ROOT,
        Dimension {
            entity_id: 20,
            persistent_id: None,
            kind: DimensionKind::Linear,
            start: DimConnection {
                point: [0.0, 0.0, 0.0],
                target_entity_id: None,
                vertex_entity_id: None,
                instance_path: Vec::new(),
            },
            end: Some(DimConnection {
                point: [0.0, 0.0, 0.0],
                target_entity_id: None,
                vertex_entity_id: Some(11),
                instance_path: vec![12],
            }),
            normal: Some([0.0, 0.0, 1.0]),
            x_axis: Some([1.0, 0.0, 0.0]),
            offset: Some(1.0),
            radial_angle: None,
            text: None,
            arrow_type: None,
            align_mode: Some(0),
            font: None,
            material: None,
            layer: None,
            flags: DrawFlags::default(),
            attr_dicts: crate::model::Span::EMPTY,
        },
    );
    b.add_dimension(
        DefIdx::ROOT,
        Dimension {
            entity_id: 21,
            persistent_id: None,
            kind: DimensionKind::Unknown(99),
            start: DimConnection {
                point: [0.0, 0.0, 0.0],
                target_entity_id: None,
                vertex_entity_id: None,
                instance_path: Vec::new(),
            },
            end: None,
            normal: None,
            x_axis: None,
            offset: None,
            radial_angle: None,
            text: None,
            arrow_type: None,
            align_mode: None,
            font: None,
            material: None,
            layer: None,
            flags: DrawFlags::default(),
            attr_dicts: crate::model::Span::EMPTY,
        },
    );
    b.add_text(
        comp,
        Text {
            entity_id: 22,
            persistent_id: None,
            body: "AtVertex".to_owned(),
            anchor: [0.0, 0.0, 0.0],
            vector: [0.0, 0.0, 0.0],
            up: None,
            attached_entity_id: Some(11),
            font: None,
            arrow_type: None,
            leader_type: Some(2),
            has_leader: false,
            screen_position: None,
            material: None,
            layer: None,
            flags: DrawFlags::default(),
            attr_dicts: crate::model::Span::EMPTY,
        },
    );
    b.add_guide_line(
        DefIdx::ROOT,
        crate::model::GuideLine {
            entity_id: 30,
            persistent_id: None,
            point: [0.0, 0.0, 0.0],
            direction: [1.0, 0.0, 0.0],
            start_param: 0.0,
            end_param: 5.0,
            stipple: None,
            layer: None,
            flags: DrawFlags::default(),
            attr_dicts: crate::model::Span::EMPTY,
        },
    );
    b.add_guide_line(
        DefIdx::ROOT,
        crate::model::GuideLine {
            entity_id: 30,
            persistent_id: None,
            point: [0.0, 0.0, 0.0],
            direction: [0.0, 1.0, 0.0],
            start_param: 0.0,
            end_param: 5.0,
            stipple: None,
            layer: None,
            flags: DrawFlags::default(),
            attr_dicts: crate::model::Span::EMPTY,
        },
    );
    let mut model = b.build();
    model.axes = Some(Axes {
        origin: [0.0, 0.0, 0.0],
        x: [1.0, 0.0, 0.0],
        y: [0.0, -1.0, 0.0],
        z: [0.0, 0.0, 1.0],
    });

    let mut ir = seed_model_ir(&model);
    let mut losses = Vec::new();
    with_ctx(DecodeDepth::Design, |ctx| {
        emit_notes(ctx, &model, &mut ir, &mut losses).expect("emit_notes succeeds");
    });
    assert_valid(&ir);

    let sem = ir
        .model
        .pmi
        .iter()
        .find(|p| p.id == ids::pmi_id("dim-sem", 0, 20))
        .expect("dim 20 sem");
    let PmiDefinition::Dimension(d) = &sem.definition else {
        panic!("expected dimension");
    };
    assert!((d.literal_nominal().expect("nominal").value.get() - 254.0).abs() < 1e-9);
    assert!(losses
        .iter()
        .any(|l| SkpLossCode::DimensionOffsetUnresolved.matches(l)));
    assert!(losses
        .iter()
        .any(|l| SkpLossCode::DimensionUnsupported.matches(l)));
    assert!(losses
        .iter()
        .any(|l| SkpLossCode::NoteTargetUnresolved.matches(l)));
    assert!(losses
        .iter()
        .any(|l| SkpLossCode::GuideUnresolved.matches(l)));
    assert!(losses
        .iter()
        .any(|l| SkpLossCode::RecordMalformed.matches(l)));
    assert_eq!(ir.design.features.len(), 1);
}

#[test]
fn respects_entity_budget_limit() {
    let mut b = ModelBuilder::new(SkpFamily::Vff, "25.0.0");
    for i in 0..5_u64 {
        b.add_text(
            DefIdx::ROOT,
            Text {
                entity_id: 500 + i,
                persistent_id: None,
                body: "Budget".to_owned(),
                anchor: [0.0, 0.0, 0.0],
                vector: [0.0, 0.0, 0.0],
                up: None,
                attached_entity_id: None,
                font: None,
                arrow_type: None,
                leader_type: Some(2),
                has_leader: false,
                screen_position: None,
                material: None,
                layer: None,
                flags: DrawFlags::default(),
                attr_dicts: crate::model::Span::EMPTY,
            },
        );
    }
    let model = b.build();
    let mut ir = seed_model_ir(&model);
    let mut losses = Vec::new();
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_entities = 2;
    let bytes = [0_u8; 0];
    let (ctx, _view) =
        DecodeContext::from_root_bytes_at(&bytes, &arena, &policy, DecodeDepth::Design)
            .expect("context");
    let err = emit_notes(&ctx, &model, &mut ir, &mut losses).expect_err("budget exceeded");
    assert!(matches!(err, CodecError::ResourceLimit(_)));
}

#[test]
fn reconciles_multi_level_diamond_datum_scopes_and_single_owner_subtrees() {
    let mut b = ModelBuilder::new(SkpFamily::Vff, "25.0.0");
    let sib_a = b.add_definition(10, DefinitionKind::Component, "SibA");
    let sib_b = b.add_definition(20, DefinitionKind::Component, "SibB");
    let shared = b.add_definition(30, DefinitionKind::Component, "Shared");
    let leaf = b.add_definition(40, DefinitionKind::Component, "Leaf");
    let u_a = b.add_definition(50, DefinitionKind::Component, "UnscopedA");
    let u_b = b.add_definition(60, DefinitionKind::Component, "UnscopedB");
    let single_diamond = b.add_definition(70, DefinitionKind::Component, "SingleDiamond");
    for (owner, eid, proto) in [
        (DefIdx::ROOT, 100_u64, sib_a),
        (DefIdx::ROOT, 101, sib_b),
        (sib_a, 102, shared),
        (sib_b, 103, shared),
        (shared, 104, leaf),
        (DefIdx::ROOT, 105, u_a),
        (DefIdx::ROOT, 106, u_b),
        (u_a, 107, single_diamond),
        (u_b, 108, single_diamond),
    ] {
        b.add_instance(
            owner,
            eid,
            InstanceKind::Component,
            proto,
            SkpTransform::identity(),
            (None, None, None),
        );
    }
    for (def_idx, eid) in [(DefIdx::ROOT, 200_u64), (sib_a, 201), (sib_b, 202)] {
        b.add_guide_point(
            def_idx,
            GuidePoint {
                entity_id: eid,
                persistent_id: None,
                position: [0.0, 0.0, 0.0],
                from_position: None,
                display_as_line: false,
                layer: None,
                flags: DrawFlags::default(),
                attr_dicts: crate::model::Span::EMPTY,
            },
        );
    }
    let model = b.build();
    let mut ir = seed_model_ir(&model);
    for (owner_key, inst_eid, proto_key) in [
        (0_u64, 100_u64, 10_u64),
        (0, 101, 20),
        (10, 102, 30),
        (20, 103, 30),
        (30, 104, 40),
        (0, 105, 50),
        (0, 106, 60),
        (50, 107, 70),
        (60, 108, 70),
    ] {
        let oid = ids::occurrence_id(owner_key, inst_eid);
        let owner_id = if owner_key == 0 {
            ids::root_definition_id()
        } else {
            ids::definition_id(owner_key)
        };
        ir.model
            .occurrences
            .push(cadmpeg_ir::products::Occurrence::new(
                oid.clone(),
                ids::definition_id(proto_key),
                None,
            ));
        if let Some(pd) = ir
            .model
            .product_definitions
            .iter_mut()
            .find(|pd| pd.id == owner_id)
        {
            pd.occurrences.push(oid);
        }
    }
    for (def_key, part_key) in [(0_u64, 1_u64), (10, 2), (20, 3), (30, 4), (40, 5), (70, 6)] {
        let bid = ids::body_id(def_key, part_key);
        ir.geometry
            .bodies
            .push(Body::new(bid.clone(), BodyKind::Sheet));
        let target_id = if def_key == 0 {
            ids::root_definition_id()
        } else {
            ids::definition_id(def_key)
        };
        if let Some(pd) = ir
            .model
            .product_definitions
            .iter_mut()
            .find(|pd| pd.id == target_id)
        {
            pd.bodies.push(bid);
        }
    }
    let mut losses = Vec::new();
    with_ctx(DecodeDepth::Design, |ctx| {
        emit_notes(ctx, &model, &mut ir, &mut losses).expect("emit notes");
    });

    let root_scope = ir
        .design
        .scopes
        .iter()
        .find(|s| s.definition == ids::root_definition_id())
        .expect("root scope");
    assert_eq!(root_scope.unproduced.len(), 2);
    assert!(root_scope.unproduced.contains(&ids::body_id(0, 1)));
    assert!(root_scope.unproduced.contains(&ids::body_id(70, 6)));

    let shared_scope = ir
        .design
        .scopes
        .iter()
        .find(|s| s.definition == ids::definition_id(30))
        .expect("shared diamond child gets its own scope");
    assert_eq!(shared_scope.unproduced.len(), 2);
    assert!(shared_scope.unproduced.contains(&ids::body_id(30, 4)));
    assert!(shared_scope.unproduced.contains(&ids::body_id(40, 5)));
    assert_eq!(shared_scope.unstated, Some(Unstated::Members));

    assert!(
        !ir.design
            .scopes
            .iter()
            .any(|s| s.definition == ids::definition_id(40)),
        "leaf under promoted shared node stays in shared scope"
    );
    assert!(
        !ir.design
            .scopes
            .iter()
            .any(|s| s.definition == ids::definition_id(70)),
        "single-owner diamond node stays in root scope"
    );
}

#[test]
fn reports_scene_payload_flags_and_missing_non_root_datum_defs_and_sorts_descending_ids() {
    let mut b = ModelBuilder::new(SkpFamily::Vff, "25.0.0");
    let comp = b.add_definition(10, DefinitionKind::Component, "GuideOwner");
    b.add_guide_point(
        comp,
        GuidePoint {
            entity_id: 20,
            persistent_id: None,
            position: [0.0, 0.0, 0.0],
            from_position: None,
            display_as_line: false,
            layer: None,
            flags: DrawFlags::default(),
            attr_dicts: crate::model::Span::EMPTY,
        },
    );
    b.add_scene(Scene {
        entity_id: 99,
        persistent_id: None,
        name: "ShadowsOnly".to_owned(),
        description: String::new(),
        flags: 0x0004,
        camera: None,
        shadows: Some(crate::model::ShadowInfo::default()),
        rendering_options: None,
        axes: None,
        style: None,
        hidden_layer_ids: Vec::new(),
        hidden_entity_ids: Vec::new(),
        active_section_id: None,
        include_in_animation: true,
        transition_time: None,
        delay_time: None,
        attr_dicts: crate::model::Span::EMPTY,
    });
    b.add_scene(Scene {
        entity_id: 12,
        persistent_id: None,
        name: "Plain".to_owned(),
        description: String::new(),
        flags: 0x0000,
        camera: None,
        shadows: None,
        rendering_options: None,
        axes: None,
        style: None,
        hidden_layer_ids: Vec::new(),
        hidden_entity_ids: Vec::new(),
        active_section_id: None,
        include_in_animation: true,
        transition_time: None,
        delay_time: None,
        attr_dicts: crate::model::Span::EMPTY,
    });
    let model = b.build();

    let mut ir = CadIr::empty();
    ir.model.product_definitions.push(ProductDefinition::root(
        ids::root_definition_id(),
        ExternalDocument::default(),
    ));
    let mut losses = Vec::new();
    with_ctx(DecodeDepth::Design, |ctx| {
        emit_notes(ctx, &model, &mut ir, &mut losses).expect("emit notes");
    });

    assert!(ir.model.drawings[0].id < ir.model.drawings[1].id);
    assert!(losses
        .iter()
        .any(|l| SkpLossCode::ScenePropertiesNative.matches(l) && l.count == Some(1)));
    assert!(losses
        .iter()
        .any(|l| SkpLossCode::GuideUnresolved.matches(l) && l.count == Some(1)));
}
