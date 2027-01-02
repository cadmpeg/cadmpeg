// SPDX-License-Identifier: Apache-2.0
//! Saved views of a model.

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::drawings::Drawing;
use cadmpeg_ir::topology::Unstated;

use super::{assert_unstated_ids, camera_source, definition, unstated, EYE_IN_FRONT};
use crate::loss::StepLossCode;
use crate::test_support::assert_valid;
use crate::test_support::exchange::decode_inline;

const CAMERA: &str = "CAMERA_MODEL_D3('Camera',#10,#6)";
const SECOND: &str = "#24=CAMERA_MODEL_D3('Second',#10,#6);\n";

/// The model and the camera #14 of `camera_source` with no sheet view.
fn model(camera: &str, projection: &str) -> String {
    let source = camera_source(camera, projection);
    let lines = source.lines().filter(|line| {
        !["#16=", "#17=", "#18="]
            .iter()
            .any(|id| line.starts_with(id))
    });
    lines.fold(String::new(), |text, line| text + line + "\n")
}

fn saved(records: &str) -> DecodeResult {
    read(&(model(CAMERA, ".PARALLEL.") + records))
}

fn read(source: &str) -> DecodeResult {
    let result = decode_inline(source);
    assert_valid(result.ir());
    result
}

#[track_caller]
fn only(result: &DecodeResult) -> &Drawing {
    let [view] = result.ir().model.drawings.as_slice() else {
        panic!("one view: {:#?}", result.ir().model.drawings);
    };
    view
}

fn count(result: &DecodeResult, code: StepLossCode) -> usize {
    let losses = result.report().losses.iter();
    losses.filter(|loss| loss.code == code.kind()).count()
}

#[test]
fn a_saved_view_is_named_by_its_record_then_its_camera_then_its_model() {
    for (view, camera, model_name, expected) in [
        ("", "", "unnamed view 1", Some("unnamed view 1")),
        ("View", "Camera", "Model", Some("View")),
        ("", "Camera", "Model", Some("Camera")),
        (" ", "Camera", "Model", Some("Camera")),
        ("", "", "Model", Some("Model")),
        ("", "origin assumed", "Model", Some("Model")),
        ("", "", "", None),
    ] {
        let source = model(&format!("CAMERA_MODEL_D3('{camera}',#10,#6)"), ".PARALLEL.");
        let result = read(&format!(
            "{source}#40=DRAUGHTING_MODEL('{model_name}',(#14),#903);
#41=MODEL_GEOMETRIC_VIEW('{view}','',#14,#40);"
        ));
        assert_eq!(only(&result).name.as_deref(), expected);
    }
}

#[test]
fn a_draughting_model_with_a_camera_is_a_saved_view_without_a_view_record() {
    let result = saved("#40=DRAUGHTING_MODEL('',(#14),#903);");
    let view = only(&result);
    assert_eq!(view.id.as_str(), "step:drawing:draughting_model#40");
    assert_eq!(view.name.as_deref(), Some("Camera"));
    assert_eq!(unstated(&result), Vec::<&str>::new());
}

#[test]
fn a_saved_view_states_the_frame_of_its_camera() {
    let records = "#40=DRAUGHTING_MODEL('',(#14),#903);
#41=MODEL_GEOMETRIC_VIEW('View','',#14,#40);";
    let result = saved(records);
    assert_eq!(
        definition(only(&result)),
        cadmpeg_core::json!({
            "kind": "view", "shows": [], "edge_classes": {}, "curves": [],
            "direction": [0.0, 1.0, 0.0],
            "x_direction": [-1.0, 0.0, 0.0],
            "origin": {"x": 1.0, "y": -98.0, "z": 3.0}
        })
    );
    assert_eq!(unstated(&result), Vec::<&str>::new());

    let central = read(&(model(CAMERA, ".CENTRAL.") + records));
    let central = definition(only(&central));
    assert_eq!(central["perspective"], cadmpeg_core::json!(100.0));

    let (stated, changed) = EYE_IN_FRONT;
    let source = model(CAMERA, ".PARALLEL.");
    assert!(source.contains(stated));
    let front = read(&(source.replace(stated, changed) + records));
    let front = definition(only(&front));
    assert_eq!(front["direction"], cadmpeg_core::json!([0.0, -1.0, 0.0]));
    assert_eq!(front["x_direction"], cadmpeg_core::json!([1.0, 0.0, 0.0]));
}

#[test]
fn a_saved_view_clipped_by_a_plane_is_a_section() {
    let camera = "CAMERA_MODEL_D3_MULTI_CLIPPING('',#10,#6,(#11))";
    let source = model(camera, ".PARALLEL.");
    let result = read(&(source + "#40=DRAUGHTING_MODEL('Cut',(#14),#903);"));
    assert_eq!(
        definition(only(&result))["derivation"],
        cadmpeg_core::json!({
            "kind": "section",
            "origin": {"x": 1.0, "y": 2.0, "z": 3.0},
            "normal": [0.0, -1.0, 0.0]
        })
    );
    assert_eq!(unstated(&result), Vec::<&str>::new());
}

#[test]
fn a_saved_view_without_one_camera_keeps_its_name_and_states_no_frame() {
    for (records, ids) in [
        (
            "#40=DRAUGHTING_MODEL('',(),#903);
#41=MODEL_GEOMETRIC_VIEW('View','',#10,#40);",
            &["#41", "#10"][..],
        ),
        (
            "#40=DRAUGHTING_MODEL('',(#14,#24),#903);
#41=MODEL_GEOMETRIC_VIEW('View','',$,#40);",
            &["#41", "#14", "#24"][..],
        ),
        (
            "#40=DRAUGHTING_MODEL('',(#24),#903);
#41=MODEL_GEOMETRIC_VIEW('View','',#14,#40);",
            &["#41", "#14", "#24"][..],
        ),
    ] {
        let result = saved(&format!("{SECOND}{records}"));
        let view = only(&result);
        assert_eq!(view.name.as_deref(), Some("View"));
        assert_eq!(view.unstated, Some(Unstated::Members));
        assert!(definition(view).get("direction").is_none());
        assert_unstated_ids(&result, &[ids]);
    }
}

#[test]
fn a_further_camera_of_a_saved_view_is_named() {
    let result = saved(&format!(
        "{SECOND}#40=DRAUGHTING_MODEL('',(#14,#24),#903);
#41=MODEL_GEOMETRIC_VIEW('','',#14,#40);"
    ));
    let view = only(&result);
    assert_eq!(view.name.as_deref(), Some("Camera"));
    assert!(definition(view).get("direction").is_some());
    assert_unstated_ids(&result, &[&["#41", "#24"]]);
}

#[test]
fn views_that_share_a_draughting_model_have_a_camera_each() {
    let result = saved(&format!(
        "{SECOND}#40=DRAUGHTING_MODEL('',(#14,#24),#903);
#41=MODEL_GEOMETRIC_VIEW('','',#14,#40);
#42=MODEL_GEOMETRIC_VIEW('','',#24,#40);"
    ));
    let drawings = result.ir().model.drawings.iter();
    let names = drawings.map(|view| view.name.as_deref());
    assert_eq!(names.collect::<Vec<_>>(), [Some("Camera"), Some("Second")]);
    assert_eq!(unstated(&result), Vec::<&str>::new());
}

#[test]
fn a_saved_view_with_an_origin_that_is_not_finite_keeps_its_axes() {
    let mut source = model(CAMERA, ".PARALLEL.");
    for (stated, changed) in [
        ("(1.,2.,3.)", "(1.,-1.E308,3.)"),
        ("#5,100.,", "#5,1.E308,"),
    ] {
        assert!(source.contains(stated), "{stated}");
        source = source.replace(stated, changed);
    }
    let result = read(&(source + "#40=DRAUGHTING_MODEL('',(#14),#903);"));
    let view = definition(only(&result));
    assert_eq!(view["direction"], cadmpeg_core::json!([0.0, 1.0, 0.0]));
    assert!(view.get("origin").is_none());
    assert_unstated_ids(&result, &[&["#40", "#14"]]);
}

#[test]
fn a_camera_of_a_sheet_view_makes_no_saved_view() {
    let source = camera_source(CAMERA, ".PARALLEL.");
    let result = read(&(source + "\n#40=DRAUGHTING_MODEL('cameras 1',(#14),#903);"));
    assert_eq!(only(&result).name.as_deref(), Some("View"));
}

#[test]
fn a_representation_mapped_onto_itself_shows_its_product() {
    let result = saved(
        "#60=REPRESENTATION_MAP(#10,#15);
#61=MAPPED_ITEM('',#60,#10);
#40=DRAUGHTING_MODEL('',(#14,#61),#903);",
    );
    let product = &result.ir().model.product_definitions[0].id;
    assert_eq!(
        definition(only(&result))["shows"],
        cadmpeg_core::json!([{"entity": {"kind": "product", "product": product.as_str()}}])
    );
    assert_eq!(unstated(&result), Vec::<&str>::new());
}

#[test]
fn a_representation_mapped_elsewhere_with_no_occurrence_is_named() {
    let result = saved(
        "#59=AXIS2_PLACEMENT_3D('',#19,#8,#9);
#60=REPRESENTATION_MAP(#10,#15);
#61=MAPPED_ITEM('',#60,#59);
#40=DRAUGHTING_MODEL('',(#14,#61),#903);",
    );
    assert_eq!(definition(only(&result))["shows"], cadmpeg_core::json!([]));
    assert_unstated_ids(&result, &[&["#40", "#61"]]);
}

#[test]
fn an_annotation_that_a_view_cannot_name_is_charged_once_for_each_view() {
    let result = saved(
        "#50=DRAUGHTING_CALLOUT('first',());
#51=DRAUGHTING_CALLOUT('second',());
#40=DRAUGHTING_MODEL('',(#14,#50,#51),#903);",
    );
    let view = only(&result);
    assert_eq!(view.unstated, Some(Unstated::Members));
    assert_eq!(count(&result, StepLossCode::ViewAnnotationsUnnamed), 1);
    assert_eq!(unstated(&result), Vec::<&str>::new());
}

#[test]
fn a_hidden_draughting_model_is_a_hidden_view() {
    let warnings = |records: &str| {
        let result = saved(records);
        let visible = only(&result).visible;
        (visible, count(&result, StepLossCode::DecodeWarning))
    };
    let (visible, shown) = warnings("#40=DRAUGHTING_MODEL('',(#14),#903);");
    assert_eq!(visible, None);
    let hidden = warnings(
        "#40=DRAUGHTING_MODEL('',(#14),#903);
#70=INVISIBILITY((#40));",
    );
    assert_eq!(hidden, (Some(false), shown));
}

#[test]
fn a_default_view_is_a_source_setting_and_is_charged() {
    let result = saved(
        "#40=DRAUGHTING_MODEL('',(#14),#903);
#41=DEFAULT_MODEL_GEOMETRIC_VIEW('View',$,#14,#40,'View',$,#36,*);",
    );
    let view = only(&result);
    let settings = view.source_settings.iter();
    let settings = settings.map(|(key, value)| (key.as_str(), value));
    assert_eq!(
        settings.collect::<Vec<_>>(),
        [(
            "step:default_view",
            &NativeOption::Bool(Dimension::Literal(true))
        )]
    );
    assert_eq!(count(&result, StepLossCode::DefaultViewUnstated), 1);
}

#[test]
fn a_stated_number_of_views_is_checked() {
    for (stated, charged) in [(1, 0), (3, 1)] {
        let result = saved(&format!(
            "#40=DRAUGHTING_MODEL('',(#14),#903);
#50=INTEGER_REPRESENTATION_ITEM('number of views',{stated});
#51=REPRESENTATION('',(#50),#903);
#52=PROPERTY_DEFINITION('','',#36);
#53=PROPERTY_DEFINITION_REPRESENTATION(#52,#51);"
        ));
        assert_eq!(count(&result, StepLossCode::ViewCountDiffers), charged);
    }
}

#[test]
fn the_elements_of_an_annotation_plane_in_a_select_wrapper_are_shown() {
    let records = |elements: &str| {
        format!(
            "#60=DRAUGHTING_CALLOUT('first',());
#50=ANNOTATION_PLANE('',(),#11,{elements});
#40=DRAUGHTING_MODEL('',(#14,#50),#903);"
        )
    };
    let plain = saved(&records("(#60)"));
    let wrapped = saved(&records("SELECT_WRAPPER((#60))"));

    assert_eq!(only(&wrapped), only(&plain));
    assert_eq!(unstated(&wrapped), Vec::<&str>::new());
    assert_eq!(count(&wrapped, StepLossCode::ViewAnnotationsUnnamed), 1);
}
