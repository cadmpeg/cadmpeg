// SPDX-License-Identifier: Apache-2.0
//! STEP drawing-structure tests.

use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::drawings::Drawing;
use cadmpeg_ir::topology::Unstated;

use crate::loss::StepLossCode;
use crate::test_support::assert_valid;
use crate::test_support::exchange::decode_inline;
use crate::test_support::has_loss;
use crate::test_support::retains_record;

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

/// The messages of the losses that name what a drawing does not state.
fn unstated(result: &DecodeResult) -> Vec<&str> {
    cadmpeg_test_support::losses::charged_kind(
        &result.report().losses,
        &StepLossCode::DrawingFactUnstated.kind(),
    )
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
                {"sheet": drawing(&result, "Second").id.as_str(), "number": "2"},
                {"sheet": drawing(&result, "First").id.as_str(), "number": "1"}
            ]
        })
    );
    // A definition with no revision is a set that states none.
    assert_eq!(
        set("step:drawing:drawing_definition#3"),
        cadmpeg_core::json!({"kind": "set", "number": "D-200", "sheets": []})
    );
    for (name, revision) in [("Second", "B"), ("First", "A")] {
        assert_eq!(
            definition(drawing(&result, name)),
            cadmpeg_core::json!({"kind": "sheet", "revision": revision, "items": []})
        );
    }
    assert_eq!(result.ir().model.drawings.len(), 4);
    assert_eq!(unstated(&result), Vec::<&str>::new());
    assert_valid(result.ir());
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
    // The sheet is in no set, and states its revision.
    assert_eq!(sheet["revision"], "A");
    assert_eq!(unstated(&result), Vec::<&str>::new());
    assert!(!retains_record(result.ir(), "step:data:mapped_item#12"));
    assert!(!retains_record(
        result.ir(),
        "step:data:presentation_size#4"
    ));
    assert_valid(result.ir());
}

/// The position on a sheet of 297 by 210 mm, its corner at (100, 50), of a
/// view mapped to (110, 70).
fn placed_view(box_axis: &str, size: &str) -> (DecodeResult, serde_json::Value) {
    let result = decode_inline(&format!(
        "{UNITS}#1=CARTESIAN_POINT('',(100.,50.));
#2=DIRECTION('',{box_axis});
#3=AXIS2_PLACEMENT_2D('',#1,#2);
#4=PLANAR_BOX('',297.,210.,#3);
{size}
#6=CARTESIAN_POINT('',(0.,0.));
#7=AXIS2_PLACEMENT_2D('',#6,$);
#8=CARTESIAN_POINT('',(110.,70.));
#9=AXIS2_PLACEMENT_2D('',#8,$);
#10=PRESENTATION_VIEW('View',(),#903);
#11=REPRESENTATION_MAP(#7,#10);
#12=MAPPED_ITEM('',#11,#9);
#20=DRAWING_SHEET_REVISION('Sheet',(#12),#903,'');"
    ));
    let sheet = definition(drawing(&result, "Sheet"));
    assert_valid(result.ir());
    (result, sheet)
}

#[test]
fn a_position_is_from_the_corner_of_the_assigned_size() {
    let size = "#5=PRESENTATION_SIZE(#20,#4);";
    for axis in ["(1.,0.)", "(1.,1.2246E-16)"] {
        let (result, sheet) = placed_view(axis, size);
        assert_eq!(sheet["size"]["width"], cadmpeg_core::json!(297.0));
        assert_eq!(
            sheet["items"][0]["position"],
            cadmpeg_core::json!([10.0, 20.0])
        );
        assert_eq!(unstated(&result), Vec::<&str>::new());
    }
    // A box that is turned gives no corner, so nothing says where the view is.
    let (result, sheet) = placed_view("(0.,1.)", size);
    assert_eq!(sheet.get("size"), None);
    assert_eq!(sheet["items"][0].get("position"), None);
    assert_eq!(
        unstated(&result),
        ["STEP drawing #20 DRAWING_SHEET_REVISION does not state size #5, position of item #12"]
    );
    assert!(retains_record(result.ir(), "step:data:mapped_item#12"));
    // With no size the sheet's own origin is the corner.
    let (_, sheet) = placed_view("(1.,0.)", "");
    assert_eq!(
        sheet["items"][0]["position"],
        cadmpeg_core::json!([110.0, 70.0])
    );
}

#[test]
fn a_size_of_a_view_is_named() {
    let (result, _) = placed_view("(1.,0.)", "#5=PRESENTATION_SIZE(#10,#4);");
    assert_eq!(
        unstated(&result),
        ["STEP drawing #10 PRESENTATION_VIEW does not state size #5"]
    );
    assert!(retains_record(result.ir(), "step:data:presentation_size#5"));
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
        assert!(retains_record(result.ir(), id), "{id}");
    }
    assert_eq!(drawing(&result, "Sheet").unstated, Some(Unstated::Members));
    assert_eq!(
        definition(drawing(&result, "Unread")),
        cadmpeg_core::json!({"kind": "native", "native_type": "DRAWING_SHEET_REVISION"})
    );
    assert_valid(result.ir());
}

/// A view whose one camera is `camera`, at scale one to two, with the view
/// volume `projection`. The eye is at the origin of the view reference system
/// and looks along its z axis, and the window and the image are centred.
fn camera_source(camera: &str, projection: &str) -> String {
    format!(
        "{UNITS}#1=CARTESIAN_POINT('',(-5.,-2.5));
#2=AXIS2_PLACEMENT_2D('',#1,$);
#3=PLANAR_BOX('window',200.,100.,#20);
#4=PLANAR_BOX('image',10.,5.,#2);
#5=CARTESIAN_POINT('eye',(0.,0.,0.));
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
#19=CARTESIAN_POINT('',(-100.,-50.,100.));
#20=AXIS2_PLACEMENT_3D('',#19,#21,#22);
#21=DIRECTION('',(0.,0.,1.));
#22=DIRECTION('',(1.,0.,0.));
#30=APPLICATION_CONTEXT('');
#31=PRODUCT_CONTEXT('',#30,'');
#32=PRODUCT('part','part','',(#31));
#33=PRODUCT_DEFINITION_FORMATION('','',#32);
#34=PRODUCT_DEFINITION_CONTEXT('',#30,'');
#35=PRODUCT_DEFINITION('design','',#33,#34);
#36=PRODUCT_DEFINITION_SHAPE('','',#35);
#37=SHAPE_DEFINITION_REPRESENTATION(#36,#15);"
    )
}

fn camera_view(camera: &str, projection: &str) -> DecodeResult {
    decode_inline(&camera_source(camera, projection))
}

/// The view of a `CAMERA_MODEL_D3` with each text replaced by the other.
fn changed_camera_view(
    projection: &str,
    changes: &[(&str, &str)],
) -> (DecodeResult, serde_json::Value) {
    let mut source = camera_source("CAMERA_MODEL_D3('',#10,#6)", projection);
    for (stated, changed) in changes {
        assert!(source.contains(stated), "{stated}");
        source = source.replace(stated, changed);
    }
    let result = decode_inline(&source);
    let view = definition(drawing(&result, "View"));
    assert_valid(result.ir());
    (result, view)
}

/// An eye in front of the view plane, so that the z axis points to the viewer.
const EYE_IN_FRONT: (&str, &str) = ("'eye',(0.,0.,0.)", "'eye',(0.,0.,500.)");

#[test]
fn a_camera_states_the_projection_of_its_view() {
    let result = camera_view("CAMERA_MODEL_D3('',#10,#6)", ".PARALLEL.");
    assert_eq!(unstated(&result), Vec::<&str>::new());
    // The window is in millimetres and the image in centimetres. The z axis
    // points from the eye to the model, and the y axis is up.
    assert_eq!(
        definition(drawing(&result, "View")),
        cadmpeg_core::json!({
            "kind": "view",
            "shows": [{"entity": {
                "kind": "product",
                "product": result.ir().model.product_definitions[0].id.as_str()
            }}],
            "scale": 0.5,
            "direction": [-0.0, 1.0, -0.0],
            "x_direction": [-1.0, -0.0, -0.0],
            "origin": {"x": 1.0, "y": -98.0, "z": 3.0},
            "edge_classes": {},
            "curves": []
        })
    );
    for id in ["step:data:camera_image#17", "step:data:view_volume#6"] {
        assert!(retains_record(result.ir(), id), "{id}");
    }
    assert_valid(result.ir());
}

#[test]
fn a_camera_whose_eye_is_in_front_of_its_plane_looks_against_its_z_axis() {
    let (result, view) = changed_camera_view(".PARALLEL.", &[EYE_IN_FRONT]);
    assert_eq!(view["direction"], cadmpeg_core::json!([0.0, -1.0, 0.0]));
    assert_eq!(view["x_direction"], cadmpeg_core::json!([1.0, 0.0, 0.0]));
    assert_eq!(
        view["origin"],
        cadmpeg_core::json!({"x": 1.0, "y": -98.0, "z": 3.0})
    );
    assert_eq!(unstated(&result), Vec::<&str>::new());
}

#[test]
fn a_camera_whose_eye_is_on_neither_side_states_no_direction() {
    for change in [
        ("'eye',(0.,0.,0.)", "'eye',(0.,0.,100.)"),
        ("(.PARALLEL.,#5,", "(.PARALLEL.,$,"),
    ] {
        let (result, view) = changed_camera_view(".PARALLEL.", &[change]);
        for member in ["direction", "x_direction", "origin"] {
            assert_eq!(view.get(member), None, "{member}");
        }
        assert_eq!(view["scale"], cadmpeg_core::json!(0.5));
        assert_eq!(
            unstated(&result),
            ["STEP drawing #18 PRESENTATION_VIEW does not state camera #14"]
        );
    }
}

#[test]
fn the_origin_of_a_view_is_the_model_point_under_it() {
    // The image's lower-left corner is at the view's origin, so the window's
    // corner is: 100 mm left of and 50 mm below the window's centre. Left is
    // against the stated x direction.
    let corner = ("(-5.,-2.5)", "(0.,0.)");
    let (_, view) = changed_camera_view(".PARALLEL.", &[corner]);
    assert_eq!(
        view["origin"],
        cadmpeg_core::json!({"x": 101.0, "y": -98.0, "z": -47.0})
    );
    let (_, view) = changed_camera_view(".PARALLEL.", &[corner, EYE_IN_FRONT]);
    assert_eq!(
        view["origin"],
        cadmpeg_core::json!({"x": -99.0, "y": -98.0, "z": -47.0})
    );
    // A window placed on its plane by two axes reads as the other.
    let (_, view) = changed_camera_view(
        ".PARALLEL.",
        &[
            ("(-100.,-50.,100.)", "(-100.,-50.)"),
            (
                "AXIS2_PLACEMENT_3D('',#19,#21,#22)",
                "AXIS2_PLACEMENT_2D('',#19,$)",
            ),
        ],
    );
    assert_eq!(
        view["origin"],
        cadmpeg_core::json!({"x": 1.0, "y": -98.0, "z": 3.0})
    );
    // A turned window gives neither the frame's x axis nor its origin.
    let (result, view) = changed_camera_view(
        ".PARALLEL.",
        &[(
            "#22=DIRECTION('',(1.,0.,0.))",
            "#22=DIRECTION('',(0.,1.,0.))",
        )],
    );
    assert!(view.get("direction").is_some());
    assert_eq!(view.get("x_direction"), None);
    assert_eq!(view.get("origin"), None);
    assert_eq!(
        unstated(&result),
        ["STEP drawing #18 PRESENTATION_VIEW does not state camera #14"]
    );
}

#[test]
fn a_central_projection_states_the_distance_of_its_eye() {
    let (result, view) = changed_camera_view(".CENTRAL.", &[]);
    assert_eq!(view["perspective"], cadmpeg_core::json!(100.0));
    assert_eq!(unstated(&result), Vec::<&str>::new());
    let (_, view) = changed_camera_view(".CENTRAL.", &[EYE_IN_FRONT]);
    assert_eq!(view["perspective"], cadmpeg_core::json!(400.0));
}

#[test]
fn an_eye_off_the_axis_is_named() {
    let off = ("'eye',(0.,0.,0.)", "'eye',(90.,0.,0.)");
    // The eye is over the centre of the window, and that is not the view's
    // origin.
    let aside = ("(-5.,-2.5)", "(0.,0.)");
    for (projection, change) in [
        (".PARALLEL.", off),
        (".CENTRAL.", off),
        (".CENTRAL.", aside),
    ] {
        let (result, view) = changed_camera_view(projection, &[change]);
        assert_eq!(view.get("perspective"), None);
        assert!(view.get("direction").is_some());
        assert_eq!(
            unstated(&result),
            ["STEP drawing #18 PRESENTATION_VIEW does not state projection point of camera #14"]
        );
    }
}

#[test]
fn a_camera_shows_the_product_of_a_representation_joined_to_the_one_it_maps() {
    let used = "#37=SHAPE_DEFINITION_REPRESENTATION(#36,#15);";
    let (result, view) = changed_camera_view(
        ".PARALLEL.",
        &[(
            used,
            "#37=SHAPE_DEFINITION_REPRESENTATION(#36,#38);
#38=SHAPE_REPRESENTATION('',(#10),#903);
#39=SHAPE_REPRESENTATION_RELATIONSHIP('','',#38,#15);",
        )],
    );
    assert_eq!(
        view["shows"][0]["entity"]["product"],
        result.ir().model.product_definitions[0].id.as_str()
    );
    assert_eq!(unstated(&result), Vec::<&str>::new());
    // A transformation places the shape elsewhere.
    let (result, view) = changed_camera_view(
        ".PARALLEL.",
        &[(
            used,
            "#37=SHAPE_DEFINITION_REPRESENTATION(#36,#38);
#38=SHAPE_REPRESENTATION('',(#10),#903);
#39=(REPRESENTATION_RELATIONSHIP('','',#38,#15) REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#40) SHAPE_REPRESENTATION_RELATIONSHIP());
#40=ITEM_DEFINED_TRANSFORMATION('','',#10,#12);",
        )],
    );
    assert_eq!(view["shows"], cadmpeg_core::json!([]));
    assert_eq!(
        unstated(&result),
        ["STEP drawing #18 PRESENTATION_VIEW does not state shown representation #15"]
    );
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
    let section = |clipping: &str, axis: &str| {
        let camera = format!("CAMERA_MODEL_D3_MULTI_CLIPPING('',#10,#6,{clipping})");
        let source = camera_source(&camera, ".PARALLEL.");
        let stated = "#13=DIRECTION('',(0.,1.,0.))";
        assert!(source.contains(stated));
        let result = decode_inline(&source.replace(stated, &format!("#13=DIRECTION('',{axis})")));
        assert_valid(result.ir());
        result
    };
    // The clipping removes the side against the plane's axis, whether that
    // faces the viewer, faces away, or neither.
    for (axis, removed) in [
        ("(0.,1.,0.)", [0.0, -1.0, 0.0]),
        ("(0.,-1.,0.)", [0.0, 1.0, 0.0]),
        ("(1.,0.,0.)", [-1.0, 0.0, 0.0]),
    ] {
        let result = section("(#11)", axis);
        assert_eq!(
            definition(drawing(&result, "View"))["derivation"],
            cadmpeg_core::json!({
                "kind": "section",
                "origin": {"x": 1.0, "y": 2.0, "z": 3.0},
                "normal": removed
            })
        );
        assert_eq!(unstated(&result), Vec::<&str>::new());
    }
    let result = section("(#11,#10)", "(0.,1.,0.)");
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
    for image in ["CAMERA_IMAGE", "CAMERA_IMAGE_2D_WITH_SCALE"] {
        let source = camera_source("CAMERA_MODEL_D2('',#3,.F.)", ".PARALLEL.")
            .replace("CAMERA_IMAGE", image);
        let result = decode_inline(&source);
        let view = definition(drawing(&result, "View"));
        assert_eq!(view["scale"], cadmpeg_core::json!(0.5));
        assert_eq!(view["shows"].as_array().map(Vec::len), Some(1));
        assert!(view.get("direction").is_none());
        assert_eq!(unstated(&result), Vec::<&str>::new());
        assert_valid(result.ir());
    }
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
    let [line, circle, arc, segment, polyline] = curves.as_slice() else {
        panic!("five curves: {curves:?}")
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
        *polyline,
        cadmpeg_core::json!({"geometry": {
            "kind": "polyline", "points": [[0.0, 0.0], [10.0, 10.0], [0.0, 0.0]]
        }})
    );
    assert_eq!(unstated(&result), Vec::<&str>::new());
    assert!(!retains_record(result.ir(), "step:data:polyline#16"));
    assert_valid(result.ir());
}

#[test]
fn a_trim_of_one_turn_draws_the_complete_curve() {
    let result = decode_inline(&format!(
        "{UNITS}#1=CARTESIAN_POINT('',(0.,0.));
#2=AXIS2_PLACEMENT_2D('',#1,$);
#3=CIRCLE('',#2,4.);
#4=TRIMMED_CURVE('',#3,(PARAMETER_VALUE(0.)),(PARAMETER_VALUE(6.283185307179586)),.T.,.PARAMETER.);
#5=ANNOTATION_CURVE_OCCURRENCE('',(),#4);
#6=TRIMMED_CURVE('',#3,(PARAMETER_VALUE(6.2831853072)),(PARAMETER_VALUE(0.)),.F.,.PARAMETER.);
#7=ANNOTATION_CURVE_OCCURRENCE('',(),#6);
#8=ELLIPSE('',#2,4.,3.);
#9=CARTESIAN_POINT('',(4.,0.));
#10=TRIMMED_CURVE('',#8,(#9),(#9),.T.,.CARTESIAN.);
#11=ANNOTATION_CURVE_OCCURRENCE('',(),#10);
#12=PRESENTATION_VIEW('View',(#5,#7,#11),#904);"
    ));
    let view = definition(drawing(&result, "View"));
    let circle = cadmpeg_core::json!({"geometry": {
        "kind": "circle", "center": [0.0, 0.0], "radius": 40.0
    }});
    let ellipse = cadmpeg_core::json!({"geometry": {
        "kind": "ellipse", "center": [0.0, 0.0], "major": [1.0, 0.0], "radii": [40.0, 30.0]
    }});
    assert_eq!(
        view["curves"],
        cadmpeg_core::json!([circle.clone(), circle, ellipse])
    );
    assert_eq!(unstated(&result), Vec::<&str>::new());
}

#[test]
fn a_view_draws_ellipses_and_complete_nurbs_curves() {
    let result = decode_inline(&format!(
        "{UNITS}#1=CARTESIAN_POINT('',(1.,2.));
#2=AXIS2_PLACEMENT_2D('',#1,$);
#3=ELLIPSE('',#2,4.,3.);
#4=ANNOTATION_CURVE_OCCURRENCE('',(),#3);
#5=ELLIPSE('',#2,3.,4.);
#6=CARTESIAN_POINT('',(4.,2.));
#7=CARTESIAN_POINT('',(1.,6.));
#8=TRIMMED_CURVE('',#5,(#6),(#7),.T.,.CARTESIAN.);
#9=ANNOTATION_CURVE_OCCURRENCE('',(),#8);
#10=(BOUNDED_CURVE() B_SPLINE_CURVE(1,(#1,#6,#7),.UNSPECIFIED.,.F.,.F.) B_SPLINE_CURVE_WITH_KNOTS((2,1,2),(0.,1.,2.),.UNSPECIFIED.) CURVE() GEOMETRIC_REPRESENTATION_ITEM() RATIONAL_B_SPLINE_CURVE((1.,2.,1.)) REPRESENTATION_ITEM(''));
#11=ANNOTATION_CURVE_OCCURRENCE('',(),#10);
#12=B_SPLINE_CURVE_WITH_KNOTS('',1,(#1,#6),.UNSPECIFIED.,.F.,.F.,(2,2),(0.,1.),.UNSPECIFIED.);
#13=TRIMMED_CURVE('',#12,(PARAMETER_VALUE(0.)),(PARAMETER_VALUE(1.)),.T.,.PARAMETER.);
#14=ANNOTATION_CURVE_OCCURRENCE('',(),#13);
#15=B_SPLINE_CURVE_WITH_KNOTS('',1,(#1,#6),.UNSPECIFIED.,.F.,.F.,(2,2),(0.,1.),.UNSPECIFIED.);
#16=TRIMMED_CURVE('',#15,(PARAMETER_VALUE(0.)),(PARAMETER_VALUE(0.5)),.T.,.PARAMETER.);
#17=ANNOTATION_CURVE_OCCURRENCE('',(),#16);
#18=PRESENTATION_VIEW('View',(#4,#9,#11,#14,#17),#904);"
    ));
    let view = definition(drawing(&result, "View"));
    let curves = view["curves"].as_array().expect("curves");
    let [ellipse, arc, rational, whole] = curves.as_slice() else {
        panic!("four curves: {curves:?}")
    };
    assert_eq!(
        ellipse["geometry"],
        cadmpeg_core::json!({
            "kind": "ellipse", "center": [10.0, 20.0], "major": [1.0, 0.0], "radii": [40.0, 30.0]
        })
    );
    // The longer axis is the second, a quarter turn on.
    let quarter = std::f64::consts::FRAC_PI_2;
    assert_eq!(
        arc["geometry"],
        cadmpeg_core::json!({
            "kind": "ellipse",
            "center": [10.0, 20.0],
            "major": [-0.0, 1.0],
            "radii": [40.0, 30.0],
            "range": [-quarter, 0.0]
        })
    );
    assert_eq!(
        rational["geometry"],
        cadmpeg_core::json!({
            "kind": "nurbs",
            "degree": 1,
            "knots": [0.0, 0.0, 1.0, 2.0, 2.0],
            "poles": {"kind": "rational", "points": [
                {"point": {"u": 10.0, "v": 20.0}, "weight": 1.0},
                {"point": {"u": 40.0, "v": 20.0}, "weight": 2.0},
                {"point": {"u": 10.0, "v": 60.0}, "weight": 1.0}
            ]},
            "periodic": false
        })
    );
    assert_eq!(whole["geometry"]["kind"], "nurbs");
    assert_eq!(
        unstated(&result),
        ["STEP drawing #18 PRESENTATION_VIEW does not state curve #17"]
    );
    assert!(retains_record(result.ir(), "step:data:trimmed_curve#16"));
    assert_valid(result.ir());
}

#[test]
fn a_draughting_model_and_its_callouts_are_no_drawings() {
    let result = decode_inline(
        "#1=REPRESENTATION_CONTEXT('','');
#2=DRAUGHTING_MODEL('Model',(#3),#1);
#3=DRAUGHTING_CALLOUT('Callout',());
#4=ITEM('semantic');
#5=DRAUGHTING_MODEL_ITEM_ASSOCIATION('','',#4,#2,#3);
#6=INVISIBILITY((#3));",
    );
    assert!(result.ir().model.drawings.is_empty());
    assert_eq!(result.ir().model.pmi.len(), 1);
    for id in [
        "step:data:draughting_model#2",
        "step:data:draughting_model_item_association#5",
    ] {
        assert!(retains_record(result.ir(), id), "{id}");
    }
    assert_valid(result.ir());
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
            has_loss(
                &result.report().losses,
                cadmpeg_ir::unknown::part::record_unreadable_kind(),
                &[&text]
            ),
            "{id}"
        );
    }
}

#[test]
fn a_camera_in_complex_instances_states_the_same_projection() {
    let camera = "CAMERA_MODEL_D3('',#10,#6)";
    let simple = camera_view(camera, ".PARALLEL.");
    let source = camera_source(
        "(CAMERA_MODEL() CAMERA_MODEL_D3(#10,#6) CAMERA_MODEL_D3_MULTI_CLIPPING((#11)) CAMERA_MODEL_D3_WITH_HLHSR(.T.) GEOMETRIC_REPRESENTATION_ITEM() REPRESENTATION_ITEM(''))",
        ".PARALLEL.",
    );
    let result = decode_inline(&source.replace(
        "#17=CAMERA_IMAGE('',#16,#4)",
        "#17=(CAMERA_IMAGE() CAMERA_IMAGE_3D_WITH_SCALE() GEOMETRIC_REPRESENTATION_ITEM() MAPPED_ITEM(#16,#4) REPRESENTATION_ITEM(''))",
    ));
    let mut view = definition(drawing(&result, "View"));
    let derivation = view["derivation"].take();
    assert_eq!(derivation["kind"], "section");
    assert_eq!(view["edge_classes"]["hidden_hard"], false);
    let expected = definition(drawing(&simple, "View"));
    for member in ["shows", "scale", "direction", "x_direction", "origin"] {
        assert_eq!(view[member], expected[member], "{member}");
    }
    assert_eq!(unstated(&result), Vec::<&str>::new());
    assert_valid(result.ir());
}

#[test]
fn what_gives_a_frame_or_a_size_as_an_item_states_no_more() {
    let result = decode_inline(&format!(
        "{UNITS}#1=CARTESIAN_POINT('',(0.,0.));
#2=AXIS2_PLACEMENT_2D('',#1,$);
#3=PLANAR_BOX('',297.,210.,#2);
#4=PRESENTATION_SIZE(#20,#3);
#5=CARTESIAN_POINT('',(0.,10.));
#6=AXIS2_PLACEMENT_2D('',#5,$);
#7=PRESENTATION_VIEW('Mapped',(#6),#903);
#8=REPRESENTATION_MAP(#6,#7);
#9=MAPPED_ITEM('',#8,#2);
#10=PRESENTATION_VIEW('Axes',(#2),#903);
#11=PRESENTATION_VIEW('Moved',(#6),#903);
#20=DRAWING_SHEET_REVISION('Sheet',(#3,#9,#10,#11),#903,'A');"
    ));
    assert_eq!(
        unstated(&result),
        ["STEP drawing #11 PRESENTATION_VIEW does not state item #6"]
    );
    assert_valid(result.ir());
}

#[test]
fn a_relationship_lists_a_view_with_no_position() {
    let related = |name: &str, description: &str| {
        decode_inline(&format!(
            "{UNITS}#1=PRESENTATION_VIEW('View',(),#903);
#2=DRAWING_SHEET_REVISION('Sheet',(),#903,'A');
#3=REPRESENTATION_RELATIONSHIP({name},{description},#2,#1);"
        ))
    };
    for (name, description, states_more) in [
        ("''", "''", false),
        ("''", "$", false),
        ("'projection'", "''", true),
        ("''", "'from sheet 1'", true),
    ] {
        let result = related(name, description);
        assert_eq!(
            definition(drawing(&result, "Sheet"))["items"],
            cadmpeg_core::json!([{"drawing": drawing(&result, "View").id.as_str()}])
        );
        let record = "step:data:representation_relationship#3";
        assert_eq!(
            retains_record(result.ir(), record),
            states_more,
            "{name} {description}"
        );
        assert_valid(result.ir());
    }
}

#[test]
fn a_relationship_does_not_list_a_mapped_view_again() {
    let result = decode_inline(&format!(
        "{UNITS}#1=CARTESIAN_POINT('',(0.,0.));
#2=DIRECTION('',(0.,1.));
#3=AXIS2_PLACEMENT_2D('',#1,$);
#4=AXIS2_PLACEMENT_2D('',#1,#2);
#5=PRESENTATION_VIEW('View',(#3),#903);
#6=REPRESENTATION_MAP(#3,#5);
#7=MAPPED_ITEM('',#6,#4);
#8=DRAWING_SHEET_REVISION('Sheet',(#7),#903,'A');
#9=REPRESENTATION_RELATIONSHIP('','',#8,#5);"
    ));
    let sheet = definition(drawing(&result, "Sheet"));
    let items = sheet["items"].as_array().expect("items");
    let [view] = items.as_slice() else {
        panic!("{items:?}")
    };
    assert_eq!(view["position"], cadmpeg_core::json!([0.0, 0.0]));
    assert!(!retains_record(
        result.ir(),
        "step:data:representation_relationship#9"
    ));
    assert_valid(result.ir());
}

#[test]
fn a_camera_with_an_assumed_origin_states_none() {
    let named = "CAMERA_MODEL_D3('origin assumed',#10,#6)";
    let complex = "(CAMERA_MODEL() CAMERA_MODEL_D3(#10,#6) GEOMETRIC_REPRESENTATION_ITEM() REPRESENTATION_ITEM('origin assumed'))";
    for camera in [named, complex] {
        let result = camera_view(camera, ".PARALLEL.");
        let view = definition(drawing(&result, "View"));
        assert!(view.get("origin").is_none(), "{view}");
        assert!(view.get("direction").is_some(), "{view}");
        assert_eq!(unstated(&result), Vec::<&str>::new());
        assert_valid(result.ir());
    }
}

#[test]
fn a_view_draws_the_one_curve_of_a_set() {
    let result = decode_inline(&format!(
        "{UNITS}#1=CARTESIAN_POINT('',(0.,0.));
#2=CARTESIAN_POINT('',(1.,1.));
#3=POLYLINE('',(#1,#2));
#4=GEOMETRIC_CURVE_SET('',(#3));
#5=ANNOTATION_CURVE_OCCURRENCE('',(),#4);
#6=POLYLINE('',(#2,#1));
#7=POLYLINE('',(#1,#2,#1));
#8=GEOMETRIC_CURVE_SET('',(#6,#7));
#9=ANNOTATION_CURVE_OCCURRENCE('',(),#8);
#10=PRESENTATION_VIEW('View',(#5,#9),#903);"
    ));
    assert_eq!(
        definition(drawing(&result, "View"))["curves"],
        cadmpeg_core::json!([{"geometry": {
            "kind": "line", "start": [0.0, 0.0], "end": [1.0, 1.0]
        }}])
    );
    assert!(!retains_record(
        result.ir(),
        "step:data:geometric_curve_set#4"
    ));
    assert_eq!(
        unstated(&result),
        ["STEP drawing #10 PRESENTATION_VIEW does not state curve #9"]
    );
    assert_valid(result.ir());
}

#[test]
fn a_curve_of_a_view_is_a_presentation_where_it_states_more() {
    let result = decode_inline(&format!(
        "{UNITS}#1=CARTESIAN_POINT('',(0.,0.));
#2=CARTESIAN_POINT('',(1.,1.));
#3=POLYLINE('',(#1,#2));
#4=ANNOTATION_CURVE_OCCURRENCE('',(),#3);
#5=ANNOTATION_CURVE_OCCURRENCE('outline',(),#3);
#6=PRESENTATION_VIEW('View',(#4,#5),#903);"
    ));
    let view = drawing(&result, "View");
    let curves = definition(view)["curves"].as_array().map(Vec::len);
    assert_eq!(curves, Some(2));
    let [outline] = result.ir().model.pmi.as_slice() else {
        panic!("{:#?}", result.ir().model.pmi)
    };
    assert_eq!(outline.name.as_deref(), Some("outline"));
    assert_eq!(
        json::to_value(&outline.targets).expect("targets"),
        cadmpeg_core::json!([{"entity": {"kind": "view_element", "view": view.id.as_str(),
            "element": {"kind": "curve", "value": 1}}}])
    );
    assert_valid(result.ir());
}
