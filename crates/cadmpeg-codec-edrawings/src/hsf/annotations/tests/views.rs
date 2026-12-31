// SPDX-License-Identifier: Apache-2.0
//! Unit tests for projecting HOOPS camera records (`}`/`>`) and annotation
//! view segments (`annotviews/anvw_*` + `pzmatrix`) into neutral CADIR views.

use super::{push_f32s, push_pstr, run_annotations, side_text_at};
use crate::loss::EdrawingsLossCode;
use crate::test_support::hsf::Stream;
use cadmpeg_check::validate::validate_neutral;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::drawings::{DrawingDefinition, ScaleFrom};
use cadmpeg_ir::pmi::{PmiDefinition, PmiTarget};

fn named_camera(
    out: &mut Stream,
    projection: u8,
    pos: [f32; 3],
    target: [f32; 3],
    up: [f32; 3],
    field: [f32; 2],
    name: &str,
) {
    out.raw(&[b'}', projection]);
    push_f32s(out, &pos);
    push_f32s(out, &target);
    push_f32s(out, &up);
    push_f32s(out, &field);
    push_pstr(out, name);
}

fn unnamed_camera(
    out: &mut Stream,
    projection: u8,
    pos: [f32; 3],
    target: [f32; 3],
    up: [f32; 3],
    field: [f32; 2],
) {
    out.raw(&[b'>', projection]);
    push_f32s(out, &pos);
    push_f32s(out, &target);
    push_f32s(out, &up);
    push_f32s(out, &field);
}

fn length_setting(settings: &cadmpeg_ir::design::options::NativeOptions, key: &str) -> Option<f64> {
    let name = CodecName::try_from(key.to_owned()).ok()?;
    match settings.get(&name)? {
        NativeOption::Length(Dimension::Literal(len)) => Some(len.get()),
        _ => None,
    }
}

fn bool_setting(settings: &cadmpeg_ir::design::options::NativeOptions, key: &str) -> Option<bool> {
    let name = CodecName::try_from(key.to_owned()).ok()?;
    match settings.get(&name)? {
        NativeOption::Bool(Dimension::Literal(v)) => Some(*v),
        _ => None,
    }
}

fn text_setting<'a>(
    settings: &'a cadmpeg_ir::design::options::NativeOptions,
    key: &str,
) -> Option<&'a str> {
    let name = CodecName::try_from(key.to_owned()).ok()?;
    match settings.get(&name)? {
        NativeOption::Text(Dimension::Literal(v)) => Some(v.as_str()),
        _ => None,
    }
}

#[test]
fn projects_orthographic_named_camera_with_right_handed_frame_and_unit_scaling() {
    let mut s = Stream::new();
    s.header(0).user_option("model_units=500");
    named_camera(
        &mut s,
        0x00,
        [1.0, 2.0, -3.0],
        [1.0, 2.0, 1.0],
        [0.0, 1.0, 0.0],
        [0.4, 0.3],
        "default",
    );
    s.trailer_and_end();

    let (ir, losses) = run_annotations(s, true);
    let report = validate_neutral(&ir).unwrap();
    assert!(report.is_ok(), "{:#?}", report.findings);
    assert!(!losses
        .iter()
        .any(|l| l.code == EdrawingsLossCode::CamerasDropped.kind()));

    assert_eq!(ir.model.drawings.len(), 1);
    let d = &ir.model.drawings[0];
    assert_eq!(d.name.as_deref(), Some("default"));
    assert!(
        (length_setting(&d.source_settings, "edrawings:field_width").unwrap() - 200.0).abs() < 1e-4
    );
    assert!(
        (length_setting(&d.source_settings, "edrawings:field_height").unwrap() - 150.0).abs()
            < 1e-4
    );

    let DrawingDefinition::View(view) = &d.definition else {
        panic!("expected View");
    };
    let [dx, dy, dz] = *view.direction.as_ref().expect("direction").as_raw();
    let [xx, xy, xz] = *view.x_direction.as_ref().expect("x_direction").as_raw();
    let origin = view.origin.expect("origin").get();
    // Looking from (1,2,-3) toward (1,2,1): model->viewer is (0,0,-1); up=(0,1,0) => right=(-1,0,0).
    assert!((dz + 1.0).abs() < 1e-9 && dx.abs() < 1e-9 && dy.abs() < 1e-9);
    assert!((xx + 1.0).abs() < 1e-9 && xy.abs() < 1e-9 && xz.abs() < 1e-9);
    assert!((origin.x - 500.0).abs() < 1e-6);
    assert!((origin.y - 1000.0).abs() < 1e-6);
    assert!((origin.z - 500.0).abs() < 1e-6);
    assert!(view.perspective.is_none());
}

#[test]
fn projects_unnamed_orthographic_camera() {
    let mut s = Stream::new();
    s.header(0);
    unnamed_camera(
        &mut s,
        0x00,
        [0.0, 2.0, 0.0],
        [0.0, 0.0, 0.0],
        [0.0, 0.0, -1.0],
        [0.1, 0.2],
    );
    s.trailer_and_end();

    let (ir, losses) = run_annotations(s, true);
    let report = validate_neutral(&ir).unwrap();
    assert!(report.is_ok(), "{:#?}", report.findings);
    assert!(!losses
        .iter()
        .any(|l| l.code == EdrawingsLossCode::CamerasDropped.kind()));
    assert_eq!(ir.model.drawings.len(), 1);
    let d = &ir.model.drawings[0];
    assert!(d.name.is_none());
    let DrawingDefinition::View(view) = &d.definition else {
        panic!("expected View");
    };
    let [_, dy, _] = *view.direction.as_ref().expect("direction").as_raw();
    let [xx, _, _] = *view.x_direction.as_ref().expect("x_direction").as_raw();
    // Looking from +Y with -Z up => right is +X.
    assert!((dy - 1.0).abs() < 1e-9);
    assert!((xx - 1.0).abs() < 1e-9);
}

#[test]
fn rejects_degenerate_non_ortho_and_invalid_cameras() {
    let cases = [
        (
            "perspective",
            0x01,
            [0.0, 0.0, 1.0],
            [0.0; 3],
            [0.0, 1.0, 0.0],
            [1.0, 1.0],
        ),
        (
            "eye_eq_target",
            0x00,
            [1.0, 2.0, 3.0],
            [1.0, 2.0, 3.0],
            [0.0, 1.0, 0.0],
            [1.0, 1.0],
        ),
        (
            "collinear_up",
            0x00,
            [0.0, 1.0, 0.0],
            [0.0; 3],
            [0.0, 1.0, 0.0],
            [1.0, 1.0],
        ),
        (
            "zero_field",
            0x00,
            [0.0, 0.0, 1.0],
            [0.0; 3],
            [0.0, 1.0, 0.0],
            [0.0, 1.0],
        ),
        (
            "nan_pos",
            0x00,
            [f32::NAN, 0.0, 1.0],
            [0.0; 3],
            [0.0, 1.0, 0.0],
            [1.0, 1.0],
        ),
    ];
    for (label, proj, pos, tgt, up, field) in cases {
        let mut s = Stream::new();
        s.header(0);
        named_camera(&mut s, proj, pos, tgt, up, field, label);
        s.trailer_and_end();
        let (ir, losses) = run_annotations(s, true);
        assert!(ir.model.drawings.is_empty(), "{label} should not project");
        assert!(
            losses
                .iter()
                .any(|l| l.code == EdrawingsLossCode::CamerasDropped.kind()),
            "{label} should charge CamerasDropped"
        );
    }
}

#[test]
fn projects_annot_views_with_pzmatrix_and_links_dim_annot_pmi() {
    let mut s = Stream::new();
    s.header(0).user_option("length=3,angle=0");
    s.open("config0");

    // Emit one dim_annot dimension linked to annot_view_id=202.
    s.open("dim_annot")
        .open("dim1")
        .user_option("annot_view_id=202,entitytype=0:,annotdimcategory=2:,n=1 0 0")
        .open("textseg0")
        .v_text()
        .close()
        .slot()
        .close()
        .close();

    // Right view: normal=(1,0,0), col0=(0,0,-1), col1=(0,1,0), col2=(1,0,0), origin=(0.01,0.02,0.03)m.
    s.open("annotviews")
        .open("anvw_0")
        .user_option("annot_view_id=202,visible=0,current=0,notesarea=0,comppath=,normalx=1.0,normaly=0.0,normalz=0.0")
        .wide_user_option("name=`Right`")
        .modelling_matrix(&[
            0.0, 0.0, 1.0,
            0.0, 1.0, 0.0,
            -1.0, 0.0, 0.0,
            0.01, 0.02, 0.03,
        ])
        .open("pzmatrix")
        .user_option("templatewidth=0.2794,templateheight=0.2159")
        .modelling_matrix(&[
            0.8, 0.0, 0.0,
            0.0, 0.8, 0.0,
            0.0, 0.0, 0.8,
            0.0, 0.0, 0.0,
        ])
        .close()
        .close()
        // Include a child sectionplanedata to prove non-pzmatrix children are still visited.
        .open("anvw_1")
        .user_option("annot_view_id=203,visible=1,current=1,notesarea=1,normalx=0.0,normaly=0.0,normalz=1.0")
        .wide_user_option("name=`Notes Area`")
        .open("sectionplanedata")
        .close()
        .close()
        .close()
        .close();

    s.separator();
    side_text_at(&mut s, 0, [0.0, 0.0, 0.0], "25.0");
    s.separator().trailer_and_end();

    let (ir, losses) = run_annotations(s, true);
    let report = validate_neutral(&ir).unwrap();
    assert!(report.is_ok(), "{:#?}", report.findings);
    assert!(
        !losses
            .iter()
            .any(|l| l.code == EdrawingsLossCode::SavedViewsDropped.kind()),
        "unexpected SavedViewsDropped: {losses:#?}"
    );
    assert!(losses
        .iter()
        .any(|l| l.code == EdrawingsLossCode::SectionPlanesDropped.kind()));

    let right = ir
        .model
        .drawings
        .iter()
        .find(|d| d.name.as_deref() == Some("Right"))
        .expect("Right view");
    assert_eq!(right.visible, Some(false));
    assert_eq!(
        text_setting(&right.source_settings, "edrawings:annot_view_id"),
        Some("202")
    );
    assert_eq!(
        bool_setting(&right.source_settings, "edrawings:current"),
        Some(false)
    );
    assert_eq!(
        bool_setting(&right.source_settings, "edrawings:notesarea"),
        Some(false)
    );
    assert!(
        (length_setting(&right.source_settings, "edrawings:template_width").unwrap() - 279.4).abs()
            < 1e-4
    );
    assert!(
        (length_setting(&right.source_settings, "edrawings:template_height").unwrap() - 215.9)
            .abs()
            < 1e-4
    );

    let DrawingDefinition::View(view) = &right.definition else {
        panic!("expected View");
    };
    let [dx, _, _] = *view.direction.as_ref().expect("dir").as_raw();
    let [_, _, xz] = *view.x_direction.as_ref().expect("x").as_raw();
    let origin = view.origin.expect("origin").get();
    assert!((dx - 1.0).abs() < 1e-9);
    assert!((xz + 1.0).abs() < 1e-9);
    assert!((origin.x - 10.0).abs() < 1e-4);
    assert!((origin.y - 20.0).abs() < 1e-4);
    assert!((origin.z - 30.0).abs() < 1e-4);
    assert_eq!(view.scale_from, Some(ScaleFrom::Own));
    assert!((view.scale.expect("scale").get() - 0.8).abs() < 1e-6);

    // Every emitted dim_annot PMI for view 202 (dimension + presentation) must appear in view.shows.
    let expected_pmi_count = ir
        .model
        .pmi
        .iter()
        .filter(|ann| {
            matches!(
                ann.definition,
                PmiDefinition::Dimension(_) | PmiDefinition::Presentation(_)
            )
        })
        .count();
    assert_eq!(expected_pmi_count, 2);
    assert_eq!(view.shows.len(), 2);
    assert!(view
        .shows
        .iter()
        .all(|t| matches!(t.entity, PmiTarget::Annotation { .. })));

    let notes = ir
        .model
        .drawings
        .iter()
        .find(|d| d.name.as_deref() == Some("Notes Area"))
        .expect("Notes Area view");
    assert_eq!(notes.visible, Some(true));
    assert_eq!(
        bool_setting(&notes.source_settings, "edrawings:current"),
        Some(true)
    );
    assert_eq!(
        bool_setting(&notes.source_settings, "edrawings:notesarea"),
        Some(true)
    );
}

#[test]
fn rejects_inconsistent_or_non_rigid_annot_views_and_bad_pzmatrix() {
    let mut s = Stream::new();
    s.header(0)
        .open("config0")
        .open("annotviews")
        // Disagreeing normal vs matrix col2.
        .open("anvw_0")
        .user_option("annot_view_id=1,normalx=0.0,normaly=1.0,normalz=0.0")
        .modelling_matrix(&[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0])
        .close()
        // Mirror matrix (negative determinant).
        .open("anvw_1")
        .user_option("annot_view_id=2")
        .modelling_matrix(&[-1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0])
        .close()
        // Valid view with non-uniform pzmatrix -> view projects, pzmatrix remains dropped.
        .open("anvw_2")
        .user_option("annot_view_id=3,normalx=0.0,normaly=0.0,normalz=1.0")
        .open("pzmatrix")
        .modelling_matrix(&[1.0, 0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0])
        .close()
        .close()
        .close()
        .close()
        .trailer_and_end();

    let (ir, losses) = run_annotations(s, true);
    let report = validate_neutral(&ir).unwrap();
    assert!(report.is_ok(), "{:#?}", report.findings);
    assert_eq!(ir.model.drawings.len(), 1);
    let DrawingDefinition::View(view) = &ir.model.drawings[0].definition else {
        panic!("expected View");
    };
    assert!(view.scale.is_none());
    let saved_loss = losses
        .iter()
        .find(|l| l.code == EdrawingsLossCode::SavedViewsDropped.kind())
        .expect("SavedViewsDropped");
    assert!(
        saved_loss.message.contains("2 annotation views")
            && saved_loss.message.contains("1 zoom matrices"),
        "unexpected message: {}",
        saved_loss.message
    );
}

#[test]
fn skips_annot_view_and_camera_in_inactive_configuration() {
    let mut s = Stream::new();
    s.header(0)
        .open("config1")
        .raw(&[b'V', 0xff, 0x00, 0xff, 0xff, 0x00, 0x00, 0x03, 0x00]);
    named_camera(
        &mut s,
        0x00,
        [0.0, 0.0, 1.0],
        [0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [1.0, 1.0],
        "inactive-cam",
    );
    s.open("annotviews")
        .open("anvw_0")
        .user_option("annot_view_id=9,normalx=0.0,normaly=0.0,normalz=1.0")
        .close()
        .close()
        .close()
        .open("config0")
        .close()
        .trailer_and_end();

    let (ir, losses) = run_annotations(s, true);
    assert!(ir.model.drawings.is_empty());
    assert!(losses
        .iter()
        .any(|l| l.code == EdrawingsLossCode::CamerasDropped.kind()));
    assert!(losses
        .iter()
        .any(|l| l.code == EdrawingsLossCode::SavedViewsDropped.kind()));
}

#[test]
fn projects_root_level_annotviews_sibling_of_active_config() {
    let mut s = Stream::new();
    s.header(0)
        .open("config0")
        .close()
        .open("annotviews")
        .open("anvw_0")
        .user_option(
            "annot_view_id=199,visible=1,current=1,notesarea=0,normalx=0.0,normaly=0.0,normalz=1.0",
        )
        .wide_user_option("name=`Unassigned Items`")
        .modelling_matrix(&[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0])
        .open("pzmatrix")
        .user_option("templatewidth=0.2794,templateheight=0.2159")
        .modelling_matrix(&[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0])
        .close()
        .close()
        .close()
        .trailer_and_end();

    let (ir, losses) = run_annotations(s, true);
    let report = validate_neutral(&ir).unwrap();
    assert!(report.is_ok(), "{:#?}", report.findings);
    assert!(
        !losses
            .iter()
            .any(|l| l.code == EdrawingsLossCode::SavedViewsDropped.kind()),
        "unexpected SavedViewsDropped: {losses:#?}"
    );
    assert_eq!(ir.model.drawings.len(), 1);
    let d = &ir.model.drawings[0];
    assert_eq!(d.name.as_deref(), Some("Unassigned Items"));
    assert_eq!(d.visible, Some(true));
    let DrawingDefinition::View(view) = &d.definition else {
        panic!("expected View");
    };
    assert_eq!(view.scale_from, Some(ScaleFrom::Own));
    assert!((view.scale.expect("scale").get() - 1.0).abs() < 1e-6);
}
