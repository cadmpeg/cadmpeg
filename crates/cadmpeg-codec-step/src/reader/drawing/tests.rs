// SPDX-License-Identifier: Apache-2.0
//! STEP drawing-structure tests.

use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::drawings::Drawing;
use cadmpeg_ir::topology::Unstated;

use crate::loss::StepLossCode;
use crate::test_support::exchange::decode_inline;

/// Millimetre and degree contexts of the sheet, the view, and the model.
const UNITS: &str = "#900=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));
#901=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.CENTI.,.METRE.));
#902=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));
#903=(GLOBAL_UNIT_ASSIGNED_CONTEXT((#900,#902)) REPRESENTATION_CONTEXT('',''));
#904=(GLOBAL_UNIT_ASSIGNED_CONTEXT((#901,#902)) REPRESENTATION_CONTEXT('',''));
";

fn drawing<'a>(result: &'a DecodeResult, name: &str) -> &'a Drawing {
    result
        .ir()
        .model
        .drawings
        .iter()
        .find(|drawing| drawing.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("{name}"))
}

fn definition(drawing: &Drawing) -> serde_json::Value {
    json::to_value(&drawing.definition).expect("definition")
}

fn retained(result: &DecodeResult, id: &str) -> bool {
    result
        .ir()
        .native_unknowns("step")
        .expect("STEP unknown arena")
        .iter()
        .any(|record| record.id.as_str() == id)
}

/// The messages of the losses that name what a drawing does not state.
fn unstated(result: &DecodeResult) -> Vec<&str> {
    result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == StepLossCode::DrawingFactUnstated.kind())
        .map(|loss| loss.message.as_str())
        .collect()
}

fn assert_valid(result: &DecodeResult) {
    let validation = cadmpeg_ir::validate_neutral(result.ir(), result.report().losses.clone())
        .expect("validate the neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

#[test]
fn a_drawing_revision_is_a_set_of_its_sheets() {
    let result = decode_inline(
        "#1=DRAWING_DEFINITION('D-100','detail');
#2=DRAWING_REVISION('A',#1,'1:2');
#3=DRAWING_DEFINITION('D-200','');
#4=REPRESENTATION_CONTEXT('','');
#5=DRAWING_SHEET_REVISION('Second',(),#4,'B');
#6=DRAWING_SHEET_REVISION('First',(),#4,'A');
#7=DRAWING_SHEET_REVISION_USAGE(#5,#2,'2');
#8=DRAWING_SHEET_REVISION_USAGE(#6,#2,'1');",
    );
    let set = |id: &str| {
        let drawings = &result.ir().model.drawings;
        definition(
            drawings
                .iter()
                .find(|drawing| drawing.id.as_str() == id)
                .unwrap_or_else(|| panic!("{id}")),
        )
    };
    assert_eq!(
        set("step:drawing:drawing_revision#2"),
        cadmpeg_core::json!({
            "kind": "set",
            "number": "D-100",
            "drawing_type": "detail",
            "revision": "A",
            "intended_scale": "1:2",
            "sheets": [
                {"sheet": drawing(&result, "Second").id.as_str(), "number": "2", "revision": "B"},
                {"sheet": drawing(&result, "First").id.as_str(), "number": "1", "revision": "A"}
            ]
        })
    );
    // A definition with no revision is a set that states none.
    assert_eq!(
        set("step:drawing:drawing_definition#3"),
        cadmpeg_core::json!({"kind": "set", "number": "D-200", "sheets": []})
    );
    assert_eq!(result.ir().model.drawings.len(), 4);
    assert_eq!(unstated(&result), Vec::<&str>::new());
    assert_valid(&result);
}

#[test]
fn a_sheet_places_its_views_from_the_lower_left_corner() {
    let result = decode_inline(&format!(
        "{UNITS}#1=CARTESIAN_POINT('',(1.,2.));
#2=AXIS2_PLACEMENT_2D('',#1,$);
#3=PLANAR_BOX('',29.7,21.,#2);
#4=PRESENTATION_SIZE(#20,#3);
#5=CARTESIAN_POINT('',(0.,10.));
#6=AXIS2_PLACEMENT_2D('',#5,$);
#7=CARTESIAN_POINT('',(11.,7.));
#8=DIRECTION('',(0.,1.));
#9=AXIS2_PLACEMENT_2D('',#7,#8);
#10=PRESENTATION_VIEW('Front',(),#903);
#11=REPRESENTATION_MAP(#6,#10);
#12=MAPPED_ITEM('',#11,#9);
#13=PRESENTATION_VIEW('Direct',(),#903);
#20=DRAWING_SHEET_REVISION('Sheet',(#13,#12),#904,'A');
#21=INVISIBILITY((#13));"
    ));
    let sheet = definition(drawing(&result, "Sheet"));
    assert_eq!(
        sheet["size"],
        cadmpeg_core::json!({"width": 297.0, "height": 210.0})
    );
    let items = sheet["items"].as_array().expect("items");
    let [front, direct] = items.as_slice() else {
        panic!("two views: {items:?}")
    };
    assert_eq!(front["drawing"], drawing(&result, "Front").id.as_str());
    // The sheet stores centimetres and the view millimetres: the target is
    // at (110, 70) mm, the view's origin lies 10 mm below the mapped point,
    // turned a quarter, and the sheet's corner is at (10, 20) mm.
    let position = front["position"].as_array().expect("position");
    for (value, expected) in position.iter().zip([110.0, 50.0]) {
        assert!(
            (value.as_f64().expect("coordinate") - expected).abs() < 1.0e-12,
            "{position:?}"
        );
    }
    assert!(
        (front["rotation"].as_f64().expect("rotation") - std::f64::consts::FRAC_PI_2).abs()
            < 1.0e-12
    );
    // A view the sheet lists itself has no position.
    assert_eq!(
        *direct,
        cadmpeg_core::json!({"drawing": drawing(&result, "Direct").id.as_str()})
    );
    assert_eq!(drawing(&result, "Direct").visible, Some(false));
    assert_eq!(drawing(&result, "Front").visible, None);
    // The sheet is in no set, so nothing holds its revision.
    assert_eq!(
        unstated(&result),
        ["STEP drawing #20 DRAWING_SHEET_REVISION does not state revision 'A' outside a set"]
    );
    assert!(!retained(&result, "step:data:mapped_item#12"));
    assert!(!retained(&result, "step:data:presentation_size#4"));
    assert_valid(&result);
}

#[test]
fn what_a_sheet_does_not_state_is_retained_and_named() {
    let result = decode_inline(
        "#1=REPRESENTATION_CONTEXT('','');
#2=CARTESIAN_POINT('',(0.,0.));
#3=AXIS2_PLACEMENT_2D('',#2,$);
#4=REPRESENTATION('symbol',(),#1);
#5=REPRESENTATION_MAP(#3,#4);
#6=MAPPED_ITEM('',#5,#3);
#7=ITEM('opaque');
#8=DRAWING_SHEET_REVISION('Sheet',(#6,#7),#1,'');
#9=DRAWING_SHEET_REVISION('Unread',$,#1,'');
#10=DRAWING_REVISION('A',#7,$);
#12=DRAWING_SHEET_REVISION_USAGE(#7,#10,'1');",
    );
    assert_eq!(
        unstated(&result),
        [
            "STEP drawing #8 DRAWING_SHEET_REVISION does not state item #6, item #7",
            "STEP drawing #10 DRAWING_REVISION does not state its drawing definition, sheet #7",
        ]
    );
    for id in [
        "step:data:mapped_item#6",
        "step:data:item#7",
        "step:data:drawing_sheet_revision#9",
        "step:data:drawing_sheet_revision_usage#12",
    ] {
        assert!(retained(&result, id), "{id}");
    }
    assert_eq!(drawing(&result, "Sheet").unstated, Some(Unstated::Members));
    assert_eq!(
        definition(drawing(&result, "Unread")),
        cadmpeg_core::json!({"kind": "native", "native_type": "DRAWING_SHEET_REVISION"})
    );
    assert_valid(&result);
}

/// A view whose one camera is `camera`, at scale one to two, with the view
/// volume `projection`.
fn camera_view(camera: &str, projection: &str) -> DecodeResult {
    decode_inline(&format!(
        "{UNITS}#1=CARTESIAN_POINT('',(0.,0.));
#2=AXIS2_PLACEMENT_2D('',#1,$);
#3=PLANAR_BOX('window',200.,100.,#2);
#4=PLANAR_BOX('image',10.,5.,#2);
#5=CARTESIAN_POINT('eye',(0.,0.,500.));
#6=VIEW_VOLUME({projection},#5,100.,0.,.F.,0.,.F.,.F.,#3);
#7=CARTESIAN_POINT('',(1.,2.,3.));
#8=DIRECTION('',(0.,-1.,0.));
#9=DIRECTION('',(1.,0.,0.));
#10=AXIS2_PLACEMENT_3D('',#7,#8,#9);
#11=PLANE('cut',#12);
#12=AXIS2_PLACEMENT_3D('',#7,#13,$);
#13=DIRECTION('',(0.,1.,0.));
#14={camera};
#15=SHAPE_REPRESENTATION('shown',(#10),#903);
#16=CAMERA_USAGE(#14,#15);
#17=CAMERA_IMAGE('',#16,#4);
#18=PRESENTATION_VIEW('View',(#17),#904);
#30=APPLICATION_CONTEXT('');
#31=PRODUCT_CONTEXT('',#30,'');
#32=PRODUCT('part','part','',(#31));
#33=PRODUCT_DEFINITION_FORMATION('','',#32);
#34=PRODUCT_DEFINITION_CONTEXT('',#30,'');
#35=PRODUCT_DEFINITION('design','',#33,#34);
#36=PRODUCT_DEFINITION_SHAPE('','',#35);
#37=SHAPE_DEFINITION_REPRESENTATION(#36,#15);"
    ))
}

#[test]
fn a_camera_states_the_projection_of_its_view() {
    let result = camera_view("CAMERA_MODEL_D3('',#10,#6)", ".PARALLEL.");
    assert_eq!(unstated(&result), Vec::<&str>::new());
    // The window is in millimetres and the image in centimetres.
    assert_eq!(
        definition(drawing(&result, "View")),
        cadmpeg_core::json!({
            "kind": "view",
            "shows": [{"entity": {
                "kind": "product",
                "product": result.ir().model.product_definitions[0].id.as_str()
            }}],
            "scale": 0.5,
            "direction": [0.0, -1.0, 0.0],
            "x_direction": [1.0, 0.0, 0.0],
            "edge_classes": {},
            "curves": []
        })
    );
    for id in ["step:data:camera_image#17", "step:data:view_volume#6"] {
        assert!(retained(&result, id), "{id}");
    }
    assert_valid(&result);
}

#[test]
fn a_central_projection_states_its_eye_on_the_sheet() {
    let result = camera_view("CAMERA_MODEL_D3('',#10,#6)", ".CENTRAL.");
    assert_eq!(
        definition(drawing(&result, "View"))["perspective"],
        cadmpeg_core::json!(200.0)
    );
    assert_valid(&result);
}

#[test]
fn a_camera_that_removes_hidden_lines_draws_no_hidden_class() {
    let view = |removed: &str| {
        definition(drawing(
            &camera_view(
                &format!("CAMERA_MODEL_D3_WITH_HLHSR('',#10,#6,{removed})"),
                ".PARALLEL.",
            ),
            "View",
        ))["edge_classes"]
            .clone()
    };
    assert_eq!(
        view(".T."),
        cadmpeg_core::json!({
            "hidden_hard": false,
            "hidden_smooth": false,
            "hidden_seam": false,
            "hidden_iso": false
        })
    );
    assert_eq!(view(".F."), cadmpeg_core::json!({}));
}

#[test]
fn a_camera_clipped_by_one_plane_is_a_section() {
    let result = camera_view(
        "CAMERA_MODEL_D3_MULTI_CLIPPING('',#10,#6,(#11))",
        ".PARALLEL.",
    );
    // The stored plane faces away from the viewer.
    assert_eq!(
        definition(drawing(&result, "View"))["derivation"],
        cadmpeg_core::json!({
            "kind": "section",
            "origin": {"x": 1.0, "y": 2.0, "z": 3.0},
            "normal": [0.0, -1.0, 0.0]
        })
    );
    assert_valid(&result);
    let result = camera_view(
        "CAMERA_MODEL_D3_MULTI_CLIPPING('',#10,#6,(#11,#10))",
        ".PARALLEL.",
    );
    assert_eq!(
        definition(drawing(&result, "View"))["derivation"],
        cadmpeg_core::json!({"kind": "section"})
    );
    assert_eq!(
        unstated(&result),
        ["STEP drawing #18 PRESENTATION_VIEW does not state clipping #11, clipping #10"]
    );
}

#[test]
fn a_two_dimensional_camera_states_the_scale_alone() {
    let result = camera_view("CAMERA_MODEL_D2('',#3,.F.)", ".PARALLEL.");
    let view = definition(drawing(&result, "View"));
    assert_eq!(view["scale"], cadmpeg_core::json!(0.5));
    assert!(view.get("direction").is_none());
    assert_valid(&result);
}

#[test]
fn cameras_that_disagree_state_no_projection() {
    let result = decode_inline(
        "#1=REPRESENTATION_CONTEXT('','');
#2=CAMERA_IMAGE('first',#1,#1);
#3=CAMERA_IMAGE('second',#1,#1);
#4=PRESENTATION_VIEW('View',(#3,#2),#1);",
    );
    assert_eq!(
        definition(drawing(&result, "View")),
        cadmpeg_core::json!({"kind": "view", "shows": [], "edge_classes": {}, "curves": []})
    );
    assert_eq!(
        unstated(&result),
        ["STEP drawing #4 PRESENTATION_VIEW does not state camera #2, camera #3"]
    );
}

#[test]
fn a_view_draws_segments_circles_and_arcs() {
    let result = decode_inline(&format!(
        "{UNITS}#1=CARTESIAN_POINT('',(0.,0.));
#2=DIRECTION('',(1.,0.));
#3=AXIS2_PLACEMENT_2D('',#1,#2);
#4=VECTOR('',#2,2.);
#5=LINE('',#1,#4);
#6=TRIMMED_CURVE('',#5,(PARAMETER_VALUE(0.)),(PARAMETER_VALUE(3.)),.T.,.PARAMETER.);
#7=ANNOTATION_CURVE_OCCURRENCE('',(),#6);
#8=CIRCLE('',#3,4.);
#9=ANNOTATION_CURVE_OCCURRENCE('',(),#8);
#10=CIRCLE('',#3,1.);
#11=TRIMMED_CURVE('',#10,(PARAMETER_VALUE(0.)),(PARAMETER_VALUE(3.141592653589793)),.F.,.PARAMETER.);
#12=ANNOTATION_CURVE_OCCURRENCE('',(),#11);
#13=CARTESIAN_POINT('',(1.,1.));
#14=POLYLINE('',(#1,#13));
#15=ANNOTATION_CURVE_OCCURRENCE('',(),#14);
#16=POLYLINE('',(#1,#13,#1));
#17=ANNOTATION_CURVE_OCCURRENCE('',(),#16);
#18=PRESENTATION_VIEW('View',(#17,#15,#12,#9,#7),#904);"
    ));
    let view = definition(drawing(&result, "View"));
    // A view with no camera stores its strokes as the sheet shows them.
    assert_eq!(view["scale"], cadmpeg_core::json!(1.0));
    let curves = view["curves"].as_array().expect("curves");
    let [line, circle, arc, segment] = curves.as_slice() else {
        panic!("four curves: {curves:?}")
    };
    assert_eq!(
        *line,
        cadmpeg_core::json!({"geometry": {
            "kind": "line", "start": [0.0, 0.0], "end": [60.0, 0.0]
        }})
    );
    assert_eq!(
        *circle,
        cadmpeg_core::json!({"geometry": {
            "kind": "circle", "center": [0.0, 0.0], "radius": 40.0
        }})
    );
    // The arc runs clockwise from angle zero, so its middle is below.
    let middle = &arc["geometry"]["middle"];
    assert!((middle[1].as_f64().expect("middle") + 10.0).abs() < 1.0e-12);
    assert_eq!(
        *segment,
        cadmpeg_core::json!({"geometry": {
            "kind": "line", "start": [0.0, 0.0], "end": [10.0, 10.0]
        }})
    );
    assert_eq!(
        unstated(&result),
        ["STEP drawing #18 PRESENTATION_VIEW does not state curve #17"]
    );
    assert!(retained(&result, "step:data:polyline#16"));
    assert_valid(&result);
}

#[test]
fn a_draughting_model_and_its_callouts_stay_opaque() {
    let result = decode_inline(
        "#1=REPRESENTATION_CONTEXT('','');
#2=DRAUGHTING_MODEL('Model',(#3),#1);
#3=DRAUGHTING_CALLOUT('Callout',());
#4=ITEM('semantic');
#5=DRAUGHTING_MODEL_ITEM_ASSOCIATION('','',#4,#2,#3);
#6=INVISIBILITY((#3));",
    );
    assert!(result.ir().model.drawings.is_empty());
    for id in [
        "step:data:draughting_model#2",
        "step:data:draughting_callout#3",
        "step:data:draughting_model_item_association#5",
        "step:data:invisibility#6",
    ] {
        assert!(retained(&result, id), "{id}");
    }
    assert_valid(&result);
}

#[test]
fn a_record_with_too_few_attributes_is_given_up() {
    let result = decode_inline(
        "#1=REPRESENTATION_CONTEXT('','');
#2=DRAWING_SHEET_REVISION('Sheet',(),#1);
#3=PRESENTATION_VIEW('View',());
#4=DRAWING_REVISION('A');",
    );
    assert!(result.ir().model.drawings.is_empty());
    for id in [2, 3, 4] {
        let text = format!("STEP drawing record #{id} has too few");
        assert!(
            result.report().losses.iter().any(|loss| {
                loss.code == cadmpeg_ir::unknown::part::record_unreadable_kind()
                    && loss.message.contains(&text)
            }),
            "{id}"
        );
    }
}
