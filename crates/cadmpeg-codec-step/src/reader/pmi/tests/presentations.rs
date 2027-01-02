// SPDX-License-Identifier: Apache-2.0

use std::fmt::Write as _;

use super::annotation;
use crate::loss::StepLossCode;
use crate::test_support::assert_valid;
use crate::test_support::exchange::decode_inline;
use crate::test_support::retains_record_number;
use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::pmi::{
    HorizontalAnchor, Placement, PmiDefinition, PmiTarget, Presentation, PresentationForm,
    VerticalAnchor,
};
use cadmpeg_ir::presentation::PresentationItem;

const MODEL: &str = "#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));
#2=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1)) REPRESENTATION_CONTEXT('model','3D'));
#3=PRODUCT_DEFINITION_SHAPE('','',#9);
#4=SHAPE_REPRESENTATION('',(#11),#2);
#5=DIRECTION('',(0.,0.,1.));
#6=DIRECTION('',(1.,0.,0.));
#7=SHAPE_ASPECT('','',#3,.T.);
#8=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#7,#4,#11);
#9=UNRESOLVED_PRODUCT();
#10=DIMENSIONAL_SIZE(#7,'diameter');
#11=CARTESIAN_POINT('',(1.,0.,0.));
#12=CARTESIAN_POINT('',(10.,20.,30.));
#13=CARTESIAN_POINT('',(13.,24.,30.));
#14=CARTESIAN_POINT('',(13.,24.,35.));
#15=CARTESIAN_POINT('',(40.,24.,30.));
#16=AXIS2_PLACEMENT_3D('',#12,#5,#6);
#17=AXIS2_PLACEMENT_3D('',#13,#5,#6);
#18=AXIS2_PLACEMENT_3D('',#14,#5,#6);
#19=PRE_DEFINED_TEXT_FONT('');
#20=TEXT_LITERAL('','dia 5',#17,'',.RIGHT.,#19);
#21=ANNOTATION_TEXT_OCCURRENCE('',(),#20);
#22=TEXT_LITERAL('','dia 6',#18,'',.RIGHT.,#23);
#23=DRAUGHTING_PRE_DEFINED_TEXT_FONT('ISO 3098 type B');
#24=ANNOTATION_TEXT_OCCURRENCE('',(),#22);
#30=PLANE('',#16);
#40=POLYLINE('',(#13,#15));
#41=GEOMETRIC_CURVE_SET('',(#40));
#42=ANNOTATION_CURVE_OCCURRENCE('',(),#41);
";

fn decode(records: &str) -> DecodeResult {
    let result = decode_inline(&format!("{MODEL}{records}"));
    assert_valid(result.ir());
    result
}

fn presentation(result: &DecodeResult, id: u64) -> &Presentation {
    match &annotation(result, id).definition {
        PmiDefinition::Presentation(presentation) => presentation,
        other => panic!("{other:?}"),
    }
}

fn presentations(result: &DecodeResult) -> usize {
    let annotations = result.ir().model.pmi.iter();
    annotations
        .filter(|annotation| matches!(annotation.definition, PmiDefinition::Presentation(_)))
        .count()
}

fn charged(result: &DecodeResult, code: StepLossCode) -> bool {
    let mut losses = result.report().losses.iter();
    losses.any(|loss| loss.code == code.kind())
}

fn origin(placement: &Placement) -> ([f64; 3], Option<[f64; 2]>) {
    match placement {
        Placement::Plane { plane, at, .. } => (
            plane.affine_rows().map(|row| row[3]),
            at.map(|at| *at.as_raw()),
        ),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_callout_is_one_presentation_of_its_contents_and_of_what_it_is_linked_to() {
    let result = decode(
        "#50=DRAUGHTING_CALLOUT('size',(#21,#42));
#51=ANNOTATION_PLANE('',(),#30,(#50));
#52=DRAUGHTING_MODEL('',(#50,#51),#2);
#53=DRAUGHTING_MODEL_ITEM_ASSOCIATION('','',#10,#52,#50);
#54=DRAUGHTING_MODEL_ITEM_ASSOCIATION('','',#7,#52,#50);",
    );
    assert_eq!(presentations(&result), 2);
    assert_eq!(annotation(&result, 50).name.as_deref(), Some("size"));
    let callout = presentation(&result, 50);
    assert_eq!(callout.text.as_deref(), Some("dia 5"));
    assert_eq!(callout.text_style, None);
    assert_eq!(callout.form, None);
    assert_eq!(callout.semantics.len(), 1);
    assert_eq!(callout.curves.len(), 1);
    assert!(callout.curves[0].as_str().ends_with("#40"));
    assert!(matches!(
        &annotation(&result, 50).targets[..],
        [target] if matches!(&target.entity, PmiTarget::Point { .. })
    ));
    assert_eq!(
        origin(callout.placement.as_ref().expect("placement")),
        ([10., 20., 30.], Some([3., 4.]))
    );
    for id in [20, 21, 41, 42, 50, 51, 52, 53, 54] {
        assert!(!retains_record_number(result.ir(), id), "#{id}");
    }
}

#[test]
fn an_association_of_an_occurrence_belongs_to_the_callout_of_the_occurrence() {
    let result = decode(
        "#50=DRAUGHTING_CALLOUT('',(#21,#42));
#52=DRAUGHTING_MODEL('',(#50),#2);
#53=DRAUGHTING_MODEL_ITEM_ASSOCIATION('','',#10,#52,#42);",
    );
    assert_eq!(presentation(&result, 50).semantics.len(), 1);
    assert_eq!(
        origin(
            presentation(&result, 50)
                .placement
                .as_ref()
                .expect("placement")
        ),
        ([13., 24., 30.], None)
    );
}

#[test]
fn an_annotation_plane_lies_at_the_height_of_its_text() {
    let result = decode(
        "#50=ANNOTATION_PLANE('',(),#30,(#24));
#51=DRAUGHTING_MODEL('',(#24,#50),#2);",
    );
    let note = presentation(&result, 24);
    assert_eq!(
        origin(note.placement.as_ref().expect("placement")),
        ([10., 20., 35.], Some([3., 4.]))
    );
    let style = note.text_style.as_ref().expect("font");
    assert_eq!(style.font_family.as_deref(), Some("ISO 3098 type B"));
    assert_eq!(style.height, None);
}

#[test]
fn an_annotation_plane_with_other_axes_does_not_place_its_text() {
    let result = decode(
        "#50=AXIS2_PLACEMENT_3D('',#12,#6,#5);
#51=PLANE('',#50);
#52=ANNOTATION_PLANE('',(),#51,(#24));
#53=DRAUGHTING_MODEL('',(#24,#52),#2);",
    );
    let note = presentation(&result, 24);
    assert_eq!(
        origin(note.placement.as_ref().expect("placement")),
        ([13., 24., 35.], None)
    );
}

#[test]
fn a_text_that_is_turned_in_its_annotation_plane_states_the_rotation() {
    let result = decode(
        "#50=DIRECTION('',(0.,1.,0.));
#51=AXIS2_PLACEMENT_3D('',#12,#5,#50);
#52=PLANE('',#51);
#53=ANNOTATION_PLANE('',(),#52,(#24));
#54=DRAUGHTING_MODEL('',(#24,#53),#2);",
    );
    let placement = presentation(&result, 24).placement.as_ref();
    let placement = placement.expect("placement");
    assert_eq!(origin(placement), ([10., 20., 35.], Some([4., -3.])));
    let Placement::Plane { rotation, .. } = placement else {
        panic!("{placement:?}");
    };
    let rotation = rotation.expect("rotation").get();
    assert!((rotation + std::f64::consts::FRAC_PI_2).abs() < 1.0e-12);
}

#[test]
fn a_plane_name_that_the_presentation_does_not_hold_stays_with_its_record() {
    let result = decode(
        "#50=ANNOTATION_PLANE('A1',(),#30,(#24));
#51=DRAUGHTING_MODEL('',(#24,#50),#2);",
    );
    assert!(presentation(&result, 24).placement.is_some());
    assert!(retains_record_number(result.ir(), 50));
}

#[test]
fn several_texts_of_a_callout_stay_apart() {
    let result = decode(
        "#50=DRAUGHTING_CALLOUT('',(#21,#24,#42));
#52=DRAUGHTING_MODEL('',(#50),#2);
#53=DRAUGHTING_MODEL_ITEM_ASSOCIATION('','',#10,#52,#50);",
    );
    assert!(charged(&result, StepLossCode::CalloutTextApart));
    assert_eq!(presentations(&result), 3);
    assert_eq!(presentation(&result, 50).text, None);
    assert_eq!(presentation(&result, 50).curves.len(), 1);
    for (id, text) in [(21, "dia 5"), (24, "dia 6")] {
        assert_eq!(presentation(&result, id).text.as_deref(), Some(text));
    }
    for id in [50, 21, 24] {
        assert_eq!(presentation(&result, id).semantics.len(), 1);
    }
}

#[test]
fn a_callout_subtype_gives_the_form() {
    let result = decode(
        "#50=LEADER_CURVE('',(),#40);
#51=LEADER_DIRECTED_CALLOUT('',(#21,#50));
#52=ANNOTATION_PLANE('',(),#30,(#51));
#53=DRAUGHTING_MODEL('',(#51,#52,#54),#2);
#54=LINEAR_DIMENSION('',(#42));",
    );
    let leader = presentation(&result, 51);
    let Some(PresentationForm::Leader { path }) = &leader.form else {
        panic!("{:?}", leader.form)
    };
    let path = path.iter().map(|point| *point.as_raw()).collect::<Vec<_>>();
    assert_eq!(path, [[3., 4.], [30., 4.]]);
    assert!(leader.curves.is_empty());
    let dimension = presentation(&result, 54);
    assert!(matches!(
        dimension.form,
        Some(PresentationForm::Dimension(_))
    ));
    assert_eq!(dimension.curves.len(), 1);
}

#[test]
fn a_leader_out_of_the_plane_stays_a_curve() {
    let result = decode(
        "#50=POLYLINE('',(#13,#14));
#51=LEADER_CURVE('',(),#50);
#52=LEADER_DIRECTED_CALLOUT('',(#21,#51));
#53=ANNOTATION_PLANE('',(),#30,(#52));
#54=DRAUGHTING_MODEL('',(#52,#53),#2);",
    );
    let leader = presentation(&result, 52);
    assert_eq!(
        leader.form,
        Some(PresentationForm::Leader { path: Vec::new() })
    );
    assert_eq!(leader.curves.len(), 1);
    assert!(charged(&result, StepLossCode::PmiLeaderPathUnplaced));
}

#[test]
fn a_callout_is_hidden_where_all_its_occurrences_are() {
    let hidden = decode(
        "#50=DRAUGHTING_CALLOUT('',(#21,#42));
#51=INVISIBILITY((#21,#42));",
    );
    assert_eq!(annotation(&hidden, 50).visible, Some(false));
    let mixed = decode(
        "#50=DRAUGHTING_CALLOUT('',(#21,#42));
#51=INVISIBILITY((#42));",
    );
    assert_eq!(annotation(&mixed, 50).visible, None);
    assert!(charged(&mixed, StepLossCode::CalloutVisibilityMixed));
}

#[test]
fn a_layer_lists_the_callout_of_its_occurrences_once() {
    let result = decode(
        "#50=DRAUGHTING_CALLOUT('',(#21,#42));
#51=PRESENTATION_LAYER_ASSIGNMENT('notes','',(#21,#42));",
    );
    let layers = &result.ir().model.presentation_layers;
    let items = layers[0].items.iter().collect::<Vec<_>>();
    assert!(matches!(
        &items[..],
        [item] if matches!(
            &item.entity,
            PresentationItem::Pmi { annotation } if annotation.as_str().ends_with("#50")
        )
    ));
}

#[test]
fn a_mapped_text_is_placed_by_its_target() {
    let result = decode(
        "#50=AXIS2_PLACEMENT_3D('',#11,#5,#6);
#51=TEXT_STRING_REPRESENTATION('',(#20),#2);
#52=REPRESENTATION_MAP(#16,#51);
#53=ANNOTATION_TEXT('',#52,#50);
#54=ANNOTATION_TEXT_OCCURRENCE('',(),#53);",
    );
    let note = presentation(&result, 54);
    assert_eq!(note.text.as_deref(), Some("dia 5"));
    assert_eq!(
        origin(note.placement.as_ref().expect("placement")),
        ([4., 4., 0.], None)
    );
}

#[test]
fn mapped_texts_at_different_places_state_no_placement() {
    let mapped = |second: &str| {
        decode(&format!(
            "#50=AXIS2_PLACEMENT_3D('',#11,#5,#6);
#51=TEXT_STRING_REPRESENTATION('',(#20,#55),#2);
#52=REPRESENTATION_MAP(#16,#51);
#53=ANNOTATION_TEXT('',#52,#50);
#54=ANNOTATION_TEXT_OCCURRENCE('',(),#53);
#55=TEXT_LITERAL('','dia 6',#56,'',.RIGHT.,#19);
#56=AXIS2_PLACEMENT_3D('',{second},#5,#6);"
        ))
    };
    let ambiguous = StepLossCode::PresentationAnnotationPlacementAmbiguous;
    let apart = mapped("#14");
    assert_eq!(presentation(&apart, 54).placement, None);
    assert!(charged(&apart, ambiguous));
    let together = mapped("#13");
    let placement = presentation(&together, 54).placement.as_ref();
    assert_eq!(origin(placement.expect("placement")), ([4., 4., 0.], None));
    assert!(!charged(&together, ambiguous));
}

#[test]
fn a_two_dimensional_text_is_placed_on_the_one_sheet_that_lists_it() {
    let sheet = "#50=CARTESIAN_POINT('',(30.,40.));
#51=DIRECTION('',(0.,1.));
#52=AXIS2_PLACEMENT_2D('',#50,#51);
#53=TEXT_LITERAL('','rev A',#52,'',.RIGHT.,#19);
#54=ANNOTATION_TEXT_OCCURRENCE('',(),#53);
#55=(GEOMETRIC_REPRESENTATION_CONTEXT(2) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1)) REPRESENTATION_CONTEXT('sheet','2D'));
#56=CARTESIAN_POINT('',(10.,10.));
#57=AXIS2_PLACEMENT_2D('',#56,$);
#58=PLANAR_BOX('',200.,100.,#57);
#59=PRESENTATION_SIZE(#60,#58);
";
    let placed = decode(&format!(
        "{sheet}#60=DRAWING_SHEET_REVISION('sheet',(#54),#55,'A');"
    ));
    let Some(Placement::Drawing { at, rotation, .. }) = &presentation(&placed, 54).placement else {
        panic!("{:?}", presentation(&placed, 54).placement)
    };
    assert_eq!(at.map(|at| *at.as_raw()), Some([20., 30.]));
    assert_eq!(
        rotation.map(cadmpeg_ir::scalar::Angle::get),
        Some(std::f64::consts::FRAC_PI_2)
    );
    assert!(!charged(&placed, StepLossCode::DrawingFactUnstated));
    assert_eq!(placed.ir().model.drawings[0].unstated, None);
    let used = decode(&format!(
        "{}#60=DRAWING_SHEET_REVISION('sheet',(#54),#55,'A');
#61=DRAWING_DEFINITION('D','');
#62=DRAWING_REVISION('A',#61,$);
#63=DRAWING_SHEET_REVISION_USAGE(#60,#62,'1');",
        sheet.replace("PRESENTATION_SIZE(#60,", "PRESENTATION_SIZE(#63,")
    ));
    assert_eq!(
        presentation(&used, 54).placement,
        presentation(&placed, 54).placement
    );
    let unlisted = decode(&format!(
        "{sheet}#60=DRAWING_SHEET_REVISION('sheet',(),#55,'A');"
    ));
    assert_eq!(presentation(&unlisted, 54).placement, None);
    assert!(charged(&unlisted, StepLossCode::PmiDrawingFrameUnstated));
}

#[test]
fn a_text_of_a_view_is_placed_along_the_axes_of_the_sheet() {
    let listed = |second: &str| {
        decode(&format!(
            "#50=CARTESIAN_POINT('',(10.,0.));
#51=AXIS2_PLACEMENT_2D('',#50,$);
#52=TEXT_LITERAL('','note',#51,'',.RIGHT.,#19);
#53=ANNOTATION_TEXT_OCCURRENCE('',(),#52);
#54=(GEOMETRIC_REPRESENTATION_CONTEXT(2) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1)) REPRESENTATION_CONTEXT('sheet','2D'));
#55=PRESENTATION_VIEW('view',(#53),#54);
#56=CARTESIAN_POINT('',(0.,0.));
#57=AXIS2_PLACEMENT_2D('',#56,$);
#58=REPRESENTATION_MAP(#57,#55);
#59=CARTESIAN_POINT('',(100.,50.));
#60=DIRECTION('',(0.,1.));
#61=AXIS2_PLACEMENT_2D('',#59,#60);
#62=MAPPED_ITEM('',#58,#61);
#63=MAPPED_ITEM('',#58,{second});
#64=DRAWING_SHEET_REVISION('sheet',(#62,#63),#54,'A');"
        ))
    };
    let turned = listed("#61");
    let Some(Placement::Drawing { at, rotation, .. }) = &presentation(&turned, 53).placement else {
        panic!("{:?}", presentation(&turned, 53).placement)
    };
    let [x, y] = *at.expect("point").as_raw();
    assert!(x.abs() < 1.0e-12 && (y - 10.0).abs() < 1.0e-12, "{x} {y}");
    let rotation = rotation.expect("rotation").get();
    assert!((rotation - std::f64::consts::FRAC_PI_2).abs() < 1.0e-12);

    let twice = listed("#57");
    let Some(Placement::Drawing { at, rotation, .. }) = &presentation(&twice, 53).placement else {
        panic!("{:?}", presentation(&twice, 53).placement)
    };
    assert_eq!((at, rotation), (&None, &None));
    assert!(charged(&twice, StepLossCode::PmiDrawingFrameUnstated));
}

#[test]
fn a_text_alignment_is_an_anchor_or_is_charged() {
    let aligned = |alignment: &str, path: &str| {
        let result = decode(&format!(
            "#50=TEXT_LITERAL('','dia 7',#17,'{alignment}',.{path}.,#19);
#51=ANNOTATION_TEXT_OCCURRENCE('',(),#50);"
        ));
        let anchor = presentation(&result, 51)
            .anchor
            .map(|anchor| (anchor.horizontal, anchor.vertical));
        (
            anchor,
            charged(&result, StepLossCode::PmiPresentationElementOmitted),
        )
    };
    let (left, center) = (HorizontalAnchor::Left, HorizontalAnchor::Center);
    let baseline = VerticalAnchor::Baseline;
    assert_eq!(
        aligned("baseline left", "RIGHT"),
        (Some((left, baseline)), false)
    );
    assert_eq!(
        aligned("middle centre", "RIGHT"),
        (Some((center, VerticalAnchor::Middle)), false)
    );
    assert_eq!(aligned("", "RIGHT"), (None, false));
    assert_eq!(aligned("left", "RIGHT"), (None, true));
    assert_eq!(
        aligned("baseline left", "UP"),
        (Some((left, baseline)), true)
    );
}

#[test]
fn a_plane_turned_from_the_text_is_not_read() {
    let result = decode(
        "#50=DIRECTION('',(0.,1.,0.));
#51=AXIS2_PLACEMENT_3D('',#13,#6,#50);
#52=PLANE('',#51);
#53=ANNOTATION_PLANE('',(),#52,(#21));",
    );
    let placement = presentation(&result, 21).placement.as_ref();
    assert_eq!(
        origin(placement.expect("placement")),
        ([13., 24., 30.], None)
    );
    assert!(retains_record_number(result.ir(), 53));
}

fn losses_of(result: &DecodeResult, code: StepLossCode) -> Vec<&str> {
    cadmpeg_test_support::losses::charged_kind(&result.report().losses, &code.kind())
}

#[test]
fn the_strokes_of_a_tessellated_occurrence_are_placed_curves_of_its_presentation() {
    let result = decode(
        "#50=COORDINATES_LIST('',3,((0.,0.,0.),(1.,0.,0.),(2.,0.,0.)));
#51=TESSELLATED_CURVE_SET('',#50,((1,2),(2,3)));
#52=(GEOMETRIC_REPRESENTATION_ITEM() REPOSITIONED_TESSELLATED_ITEM(#16) REPRESENTATION_ITEM('') TESSELLATED_GEOMETRIC_SET((#51)) TESSELLATED_ITEM());
#53=TESSELLATED_ANNOTATION_OCCURRENCE('',(),#52);
#54=DRAUGHTING_CALLOUT('n',(#53));",
    );
    let curves = &presentation(&result, 54).curves;
    assert_eq!(curves.len(), 2);
    let starts = curves.iter().map(|id| {
        let mut rows = result.ir().geometry.curves.iter();
        let curve = rows.find(|curve| curve.id == *id).expect("curve");
        match &curve.geometry {
            CurveGeometry::Solved(SolvedCurveGeometry::Polyline(polyline)) => {
                let point = polyline.points().next().expect("point").get();
                [point.x, point.y, point.z]
            }
            other => panic!("{other:?}"),
        }
    });
    assert_eq!(
        starts.collect::<Vec<_>>(),
        [[10., 20., 30.], [11., 20., 30.]]
    );
    assert!(!retains_record_number(result.ir(), 53));
    assert!(losses_of(&result, StepLossCode::PmiPresentationElementOmitted).is_empty());
}

#[test]
fn strokes_at_two_placements_have_one_loss() {
    let result = decode(
        "#50=COORDINATES_LIST('',2,((0.,0.,0.),(1.,0.,0.)));
#51=TESSELLATED_CURVE_SET('',#50,((1,2)));
#52=(GEOMETRIC_REPRESENTATION_ITEM() REPOSITIONED_TESSELLATED_ITEM(#16) REPRESENTATION_ITEM('') TESSELLATED_GEOMETRIC_SET((#51)) TESSELLATED_ITEM());
#53=TESSELLATED_ANNOTATION_OCCURRENCE('',(),#52);
#54=TESSELLATED_ANNOTATION_OCCURRENCE('',(),#51);",
    );
    assert!(presentation(&result, 53).curves.is_empty());
    assert!(presentation(&result, 54).curves.is_empty());
    let ambiguous = losses_of(&result, StepLossCode::TessellationPlacementAmbiguous);
    assert_eq!(ambiguous.len(), 1, "{ambiguous:?}");
    assert!(losses_of(&result, StepLossCode::PmiPresentationElementOmitted).is_empty());
}

#[test]
fn a_shared_set_of_strokes_is_followed_once() {
    let mut records = String::from(
        "#50=COORDINATES_LIST('',2,((0.,0.,0.),(1.,0.,0.)));
#100=TESSELLATED_CURVE_SET('',#50,((1,2)));\n",
    );
    for id in 101..=140 {
        let below = id - 1;
        writeln!(
            records,
            "#{id}=TESSELLATED_GEOMETRIC_SET('',(#{below},#{below}));"
        )
        .expect("write set");
    }
    records.push_str("#150=TESSELLATED_ANNOTATION_OCCURRENCE('',(),#140);");
    let result = decode(&records);
    assert_eq!(presentation(&result, 150).curves.len(), 1);
    assert!(!retains_record_number(result.ir(), 150));
}

#[test]
fn a_set_of_strokes_that_lists_itself_is_followed_once() {
    let result = decode(
        "#50=COORDINATES_LIST('',2,((0.,0.,0.),(1.,0.,0.)));
#51=TESSELLATED_CURVE_SET('',#50,((1,2)));
#52=TESSELLATED_GEOMETRIC_SET('',(#51,#52));
#53=TESSELLATED_ANNOTATION_OCCURRENCE('',(),#52);",
    );
    assert_eq!(presentation(&result, 53).curves.len(), 1);
}

#[test]
fn each_unheld_fact_of_an_occurrence_is_charged() {
    let result = decode(
        "#50=ANNOTATION_FILL_AREA('',(#40));
#51=ANNOTATION_FILL_AREA_OCCURRENCE('other',(),#50,#12);
#52=DRAUGHTING_CALLOUT('t',(#42,#51));",
    );
    let omitted = losses_of(&result, StepLossCode::PmiPresentationElementOmitted);
    for fact in ["fills an area", "is named \"other\""] {
        assert!(
            omitted
                .iter()
                .any(|loss| loss.contains("#51") && loss.contains(fact)),
            "{omitted:?}"
        );
    }
}

#[test]
fn a_terminator_does_not_place_the_presentation_of_its_curve() {
    let result = decode(
        "#50=LEADER_CURVE('',(),#40);
#51=SYMBOL_TARGET('',#16,1.,1.);
#52=PRE_DEFINED_TERMINATOR_SYMBOL('filled arrow');
#53=DEFINED_SYMBOL('',#52,#51);
#54=LEADER_TERMINATOR('',(),#53,#50);
#55=LEADER_DIRECTED_CALLOUT('',(#50,#54,#42));",
    );
    assert_eq!(presentation(&result, 55).placement, None);
}

#[test]
fn a_placeholder_does_not_show_a_hidden_callout() {
    let result = decode(
        "#50=GEOMETRIC_SET('',(#16));
#51=ANNOTATION_PLACEHOLDER_OCCURRENCE('',(),#50,.ANNOTATION_TEXT.,1.);
#52=DRAUGHTING_CALLOUT('',(#42,#51));
#53=INVISIBILITY((#42));",
    );
    assert_eq!(annotation(&result, 52).visible, Some(false));
    assert!(!charged(&result, StepLossCode::CalloutVisibilityMixed));
}

#[test]
fn each_record_with_a_statement_that_no_member_holds_is_charged() {
    let result = decode(
        "#50=GEOMETRIC_CURVE_SET('linear dimension',(#40));
#51=ANNOTATION_CURVE_OCCURRENCE('occurrence',(),#50);
#52=DRAUGHTING_CALLOUT('callout',(#51));
#53=ANNOTATION_FILL_AREA('',(#40));
#54=ANNOTATION_FILL_AREA_OCCURRENCE('',(),#53,#13);
#55=AXIS2_PLACEMENT_3D('',#12,#6,#5);
#56=PLANE('',#55);
#57=ANNOTATION_PLANE('',(),#56,(#21));",
    );
    assert_eq!(presentation(&result, 54).curves.len(), 1);
    let losses = losses_of(&result, StepLossCode::PmiPresentationElementOmitted);
    for id in ["#50", "#51", "#54", "#57"] {
        assert!(
            losses.iter().any(|loss| loss.contains(&format!(" {id} "))),
            "{id}: {losses:#?}"
        );
    }
    assert_eq!(losses.len(), 4, "{losses:#?}");
}

#[test]
fn the_text_of_a_symbol_is_the_text_of_its_presentation() {
    let result = decode(
        "#50=SYMBOL_REPRESENTATION('',(#20,#16),#2);
#51=SYMBOL_REPRESENTATION_MAP(#16,#50);
#52=SYMBOL_TARGET('',#18,1.,1.);
#53=ANNOTATION_SYMBOL('',#51,#52);
#54=ANNOTATION_SYMBOL_OCCURRENCE('',(),#53);",
    );
    let symbol = presentation(&result, 54);
    assert_eq!(symbol.text.as_deref(), Some("dia 5"));
    assert_eq!(symbol.form, Some(PresentationForm::Symbol));
    assert_eq!(
        origin(symbol.placement.as_ref().expect("placement")),
        ([13., 24., 35.], None)
    );
}

#[test]
fn conflicting_carrier_placements_report_ambiguity_even_with_annotation_plane() {
    let result = decode(
        "#50=AXIS2_PLACEMENT_3D('',#11,#5,#6);
#51=TEXT_STRING_REPRESENTATION('',(#20,#55),#2);
#52=REPRESENTATION_MAP(#16,#51);
#53=ANNOTATION_TEXT('',#52,#50);
#54=ANNOTATION_TEXT_OCCURRENCE('',(),#53);
#55=TEXT_LITERAL('','dia 6',#56,'',.RIGHT.,#19);
#56=AXIS2_PLACEMENT_3D('',#14,#5,#6);
#57=PLANE('',#50);
#58=ANNOTATION_PLANE('',(),#57,(#54));",
    );
    assert!(
        charged(
            &result,
            StepLossCode::PresentationAnnotationPlacementAmbiguous
        ),
        "conflicting carrier placements with a plane should report ambiguity"
    );
    assert_eq!(presentation(&result, 54).placement, None);
}

#[test]
fn annotation_planes_that_differ_state_no_placement() {
    let result = decode(
        "#50=AXIS2_PLACEMENT_3D('',#15,#5,#6);
#51=PLANE('',#50);
#52=ANNOTATION_PLANE('',(),#30,(#24));
#53=ANNOTATION_PLANE('',(),#51,(#24));
#54=DRAUGHTING_MODEL('',(#24,#52,#53),#2);",
    );
    assert!(charged(
        &result,
        StepLossCode::PresentationAnnotationPlacementAmbiguous
    ));
    assert_eq!(presentation(&result, 24).placement, None);
}

#[test]
fn an_annotation_plane_lists_an_occurrence_in_a_select_wrapper() {
    let result = decode(
        "#50=ANNOTATION_PLANE('',(),#30,(DRAUGHTING_CALLOUT_ELEMENT(#24)));
#51=DRAUGHTING_MODEL('',(#24,#50),#2);",
    );
    assert_eq!(
        origin(
            presentation(&result, 24)
                .placement
                .as_ref()
                .expect("placement")
        ),
        ([10., 20., 35.], Some([3., 4.]))
    );
}

#[test]
fn a_list_in_a_select_wrapper_reads_as_the_list() {
    let read = |records: &str| {
        let result = decode_inline(records);
        let losses = result.report().losses.iter();
        (
            cadmpeg_core::serde_erase::json::to_value(&result.ir().model).expect("model"),
            cadmpeg_core::serde_erase::json::to_value(&result.ir().geometry).expect("geometry"),
            losses.map(|loss| loss.message.clone()).collect::<Vec<_>>(),
        )
    };
    let datums = "#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));
#5=PRODUCT_DEFINITION_SHAPE('PMI shape','',#99);
#6=SHAPE_ASPECT('face','',#5,.T.);
#7=DATUM('',$,#5,.F.,'A');
#11=(LENGTH_MEASURE_WITH_UNIT() MEASURE_REPRESENTATION_ITEM() MEASURE_WITH_UNIT(LENGTH_MEASURE(1.5),#1) REPRESENTATION_ITEM(''));
#20=DATUM_REFERENCE(1,#7);
#31=PERPENDICULARITY_TOLERANCE('common','',#11,#6,(#20));
#99=UNRESOLVED_PRODUCT();";
    let strokes = "#50=COORDINATES_LIST('',3,((0.,0.,0.),(1.,0.,0.),(2.,0.,0.)));
#51=TESSELLATED_CURVE_SET('',#50,((1,2),(2,3)));
#52=TESSELLATED_GEOMETRIC_SET('',(#51));
#53=TESSELLATED_ANNOTATION_OCCURRENCE('',(),#52);";
    let items = "#50=DRAUGHTING_CALLOUT('size',(#21,#42));
#51=ANNOTATION_PLANE('',(),#30,(#50));
#52=DRAUGHTING_MODEL('',(#50,#51),#2);
#53=DRAUGHTING_MODEL_ITEM_ASSOCIATION('','',#10,#52,#50);";
    let set = MODEL.replace("#7,#4,#11)", "#7,#4,#60)") + "#60=GEOMETRIC_SET('',(#11));";
    for (source, list) in [
        (datums.to_owned(), "(#20)"),
        (format!("{MODEL}{strokes}"), "(#51)"),
        (format!("{MODEL}{items}"), "(#21,#42)"),
        (format!("{MODEL}{items}"), "(#50))"),
        (format!("{MODEL}{items}"), "(#50,#51)"),
        (set, "(#11));"),
    ] {
        assert!(source.contains(list), "{list}");
        let end = list.trim_end_matches([')', ';']);
        let inner = format!("{end})");
        let wrapped = source.replace(
            list,
            &list.replacen(&inner, &format!("SELECT_WRAPPER({inner})"), 1),
        );
        assert_ne!(wrapped, source);
        assert_eq!(read(&wrapped), read(&source), "{list}");
    }
}
