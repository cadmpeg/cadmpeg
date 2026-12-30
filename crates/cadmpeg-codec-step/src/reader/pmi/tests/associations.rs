// SPDX-License-Identifier: Apache-2.0

use std::num::NonZeroU32;

use super::annotation;
use crate::loss::StepLossCode;
use crate::test_support::assert_valid;
use crate::test_support::exchange::decode_inline;
use crate::test_support::exchange::decode_source;
use crate::test_support::retains_record_number;
use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::parameter::{LimitSide, Tolerance};
use cadmpeg_ir::design::selection::StepRef;
use cadmpeg_ir::pmi::{
    AngleSelection, DimensionModifier, MeasuredAlong, PmiDefinition, PmiDimension,
    PmiDimensionKind, PmiTarget, PresentationForm,
};
use cadmpeg_ir::report::export::ExportReport;
use cadmpeg_ir::topology::Unstated;

const ASPECTS: &str = "#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));
#2=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1)) REPRESENTATION_CONTEXT('model','3D'));
#3=PRODUCT_DEFINITION_SHAPE('','',#9);
#4=SHAPE_REPRESENTATION('',(#21,#22,#23,#24),#2);
#9=UNRESOLVED_PRODUCT();
#11=SHAPE_ASPECT('','',#3,.T.);
#12=SHAPE_ASPECT('','',#3,.T.);
#13=SHAPE_ASPECT('','',#3,.T.);
#14=SHAPE_ASPECT('','',#3,.T.);
#21=CARTESIAN_POINT('',(1.,0.,0.));
#22=CARTESIAN_POINT('',(2.,0.,0.));
#23=CARTESIAN_POINT('',(3.,0.,0.));
#24=CARTESIAN_POINT('',(4.,0.,0.));
#31=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#11,#4,#21);
#32=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#12,#4,#22);
#33=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#13,#4,#23);
#34=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#14,#4,#24);
#41=(LENGTH_MEASURE_WITH_UNIT() MEASURE_REPRESENTATION_ITEM() MEASURE_WITH_UNIT(LENGTH_MEASURE(5.),#1) REPRESENTATION_ITEM('nominal value'));
#42=SHAPE_DIMENSION_REPRESENTATION('',(#41),#2);
";

fn decode(records: &str) -> DecodeResult {
    let result = decode_inline(&format!("{ASPECTS}{records}"));
    assert_valid(result.ir());
    result
}

fn dimension(result: &DecodeResult, id: u64) -> &PmiDimension {
    match &annotation(result, id).definition {
        PmiDefinition::Dimension(dimension) => dimension,
        other => panic!("{other:?}"),
    }
}

fn targets(result: &DecodeResult, id: u64) -> Vec<u64> {
    let targets = annotation(result, id).targets.iter();
    targets
        .map(|target| match &target.entity {
            PmiTarget::Point { point } => point.as_str(),
            PmiTarget::Unresolved { .. } => target.entity.unresolved_text().expect("text"),
            other => panic!("{other:?}"),
        })
        .map(|id| {
            id.rsplit_once('#')
                .expect("instance")
                .1
                .parse()
                .expect("id")
        })
        .collect()
}

fn charged(result: &DecodeResult, code: StepLossCode, text: &str) -> bool {
    let mut losses = result.report().losses.iter();
    losses.any(|loss| loss.code == code.kind() && loss.message.contains(text))
}

#[test]
fn a_location_lists_its_relating_targets_before_its_related_targets() {
    let result = decode(
        "#51=COMPOSITE_SHAPE_ASPECT('','',#3,.T.);
#52=SHAPE_ASPECT_RELATIONSHIP('','',#51,#14);
#53=SHAPE_ASPECT_RELATIONSHIP('','',#51,#12);
#60=DIMENSIONAL_LOCATION('two to one','',#51,#11);
#61=DIMENSIONAL_LOCATION('one to one','',#13,#11);
#62=DIMENSIONAL_LOCATION('one to two','',#11,#51);
#63=DIMENSIONAL_LOCATION('same','',#11,#11);",
    );
    assert_eq!(targets(&result, 60), [24, 22, 21]);
    assert_eq!(dimension(&result, 60).first_side, NonZeroU32::new(2));
    assert_eq!(targets(&result, 61), [23, 21]);
    assert_eq!(dimension(&result, 61).first_side, NonZeroU32::new(1));
    assert_eq!(targets(&result, 62), [21, 24, 22]);
    assert_eq!(dimension(&result, 62).first_side, NonZeroU32::new(1));
    assert_eq!(targets(&result, 63), [21]);
    assert_eq!(dimension(&result, 63).first_side, None);
    assert_eq!(annotation(&result, 63).unstated, None);
    assert_eq!(annotation(&result, 62).unstated, None);
}

#[test]
fn a_complex_location_does_not_join_the_targets_of_its_aspects() {
    let result = decode(
        "#60=(DIMENSIONAL_LOCATION() DIRECTED_DIMENSIONAL_LOCATION() SHAPE_ASPECT_RELATIONSHIP('','',#11,#12));
#61=DIMENSIONAL_SIZE(#11,'diameter');
#62=DIMENSIONAL_SIZE(#12,'diameter');",
    );
    assert_eq!(targets(&result, 60), [21, 22]);
    assert_eq!(
        dimension(&result, 60).dimension,
        PmiDimensionKind::DirectedLocation
    );
    assert_eq!(targets(&result, 61), [21]);
    assert_eq!(targets(&result, 62), [22]);
}

#[test]
fn only_a_location_with_an_aspect_that_is_not_read_is_marked() {
    let result = decode(
        "#60=DIRECTED_DIMENSIONAL_LOCATION('','',#11,#11);
#61=DIMENSIONAL_LOCATION('','',#11,#41);",
    );
    assert_eq!(
        dimension(&result, 60).dimension,
        PmiDimensionKind::DirectedLocation
    );
    assert_eq!(dimension(&result, 60).first_side, None);
    assert_eq!(annotation(&result, 60).unstated, None);
    assert_eq!(annotation(&result, 61).unstated, Some(Unstated::Members));
    for dimension in ["#60", "#61"] {
        assert!(charged(
            &result,
            StepLossCode::PmiLocationSidesUnstated,
            dimension
        ));
    }
    let (text, report) = written(&result);
    assert!(!text.contains("DIMENSIONAL_LOCATION("), "{text}");
    assert!(unwritten(&report), "{:#?}", report.losses);
}

#[test]
fn an_angular_dimension_keeps_its_angle_selection() {
    let result = decode(
        "#60=ANGULAR_LOCATION('','',#11,#12,.LARGE.);
#61=(ANGULAR_LOCATION(.EQUAL.) DIMENSIONAL_LOCATION() SHAPE_ASPECT_RELATIONSHIP('','',#11,#12));
#62=ANGULAR_SIZE(#11,'',.SMALL.);
#63=ANGULAR_SIZE(#11,'',.WIDE.);",
    );
    let selection = |id| dimension(&result, id).angle_selection;
    assert_eq!(selection(60), Some(AngleSelection::Large));
    assert_eq!(selection(61), Some(AngleSelection::Equal));
    assert_eq!(selection(62), Some(AngleSelection::Small));
    assert_eq!(selection(63), None);
    assert!(charged(
        &result,
        StepLossCode::PmiAngleSelectionUnparsed,
        "#63"
    ));
}

#[test]
fn a_dimension_with_a_path_is_the_length_of_that_path() {
    let result = decode(
        "#60=(DIMENSIONAL_LOCATION() DIMENSIONAL_LOCATION_WITH_PATH(#13) SHAPE_ASPECT_RELATIONSHIP('','',#11,#12));
#61=DIMENSIONAL_SIZE(#11,'curve length');",
    );
    let PmiDimensionKind::CurveLength { path } = &dimension(&result, 60).dimension else {
        panic!("curve length")
    };
    assert_eq!(path.len(), 1);
    assert!(
        matches!(&path[0].entity, PmiTarget::Point { point } if point.as_str().ends_with("#23"))
    );
    assert_eq!(targets(&result, 60), [21, 22]);
    assert_eq!(
        dimension(&result, 61).dimension,
        PmiDimensionKind::CurveLength { path: Vec::new() }
    );
}

#[test]
fn an_orientation_placement_states_the_direction_in_both_forms() {
    let result = decode(
        "#50=DIRECTION('',(0.,0.,1.));
#51=DIRECTION('',(0.,1.,0.));
#52=AXIS2_PLACEMENT_3D('orientation',#21,#50,#51);
#53=SHAPE_DIMENSION_REPRESENTATION('',(#41,#52),#2);
#54=DIMENSIONAL_CHARACTERISTIC_REPRESENTATION(#60,#53);
#55=PROPERTY_DEFINITION('','',#61);
#56=REPRESENTATION('',(#52),#2);
#57=PROPERTY_DEFINITION_REPRESENTATION(#55,#56);
#60=DIMENSIONAL_LOCATION('','',#11,#12);
#61=DIMENSIONAL_LOCATION('','',#11,#12);",
    );
    for id in [60, 61] {
        assert!(matches!(
            dimension(&result, id).along,
            Some(MeasuredAlong::Direction(direction)) if *direction.as_raw() == [0., 1., 0.]
        ));
    }
}

#[test]
fn qualifiers_state_the_limit_the_places_and_the_principle() {
    let result = decode(
        "#43=(LENGTH_MEASURE_WITH_UNIT() MEASURE_REPRESENTATION_ITEM() MEASURE_WITH_UNIT(LENGTH_MEASURE(5.),#1) QUALIFIED_REPRESENTATION_ITEM((#51,#52)) REPRESENTATION_ITEM('nominal value'));
#44=(LENGTH_MEASURE_WITH_UNIT() MEASURE_REPRESENTATION_ITEM() MEASURE_WITH_UNIT(LENGTH_MEASURE(5.),#1) QUALIFIED_REPRESENTATION_ITEM((#53,#54)) REPRESENTATION_ITEM('nominal value'));
#51=TYPE_QUALIFIER('maximum');
#52=VALUE_FORMAT_TYPE_QUALIFIER('NR2 1.3');
#53=TYPE_QUALIFIER('average');
#54=VALUE_FORMAT_TYPE_QUALIFIER('NR2 2.2');
#55=SHAPE_DIMENSION_REPRESENTATION('',(#43),#2);
#56=SHAPE_DIMENSION_REPRESENTATION('independency',(#44),#2);
#57=DIMENSIONAL_CHARACTERISTIC_REPRESENTATION(#60,#55);
#58=DIMENSIONAL_CHARACTERISTIC_REPRESENTATION(#61,#56);
#60=DIMENSIONAL_SIZE(#11,'radius');
#61=DIMENSIONAL_SIZE(#12,'diameter');",
    );
    let radius = dimension(&result, 60);
    assert_eq!(
        radius.tolerance,
        Some(Tolerance::SingleLimit(LimitSide::Maximum))
    );
    assert!(radius.modifiers.is_empty());
    assert!(!retains_record_number(result.ir(), 52));
    let diameter = dimension(&result, 61);
    assert_eq!(diameter.tolerance, None);
    let average = DimensionModifier::Native(crate::pmi_words::native("average").expect("a name"));
    assert_eq!(
        diameter.modifiers,
        [DimensionModifier::Independency, average].into()
    );
    for (id, format) in [(60, "NR2 1.3"), (61, "NR2 2.2")] {
        let setting = annotation(&result, id)
            .source_settings
            .get("step:value_format");
        assert!(matches!(
            setting,
            Some(NativeOption::Text(Dimension::Literal(text))) if text.as_str() == format
        ));
    }
    assert!(!retains_record_number(result.ir(), 54));
}

#[test]
fn a_value_format_is_that_of_the_one_presentation_of_the_dimension() {
    let result = decode(
        "#43=(LENGTH_MEASURE_WITH_UNIT() MEASURE_REPRESENTATION_ITEM() MEASURE_WITH_UNIT(LENGTH_MEASURE(5.),#1) QUALIFIED_REPRESENTATION_ITEM((#52)) REPRESENTATION_ITEM('nominal value'));
#52=VALUE_FORMAT_TYPE_QUALIFIER('NR2..2.3');
#55=SHAPE_DIMENSION_REPRESENTATION('',(#43),#2);
#57=DIMENSIONAL_CHARACTERISTIC_REPRESENTATION(#60,#55);
#60=DIMENSIONAL_SIZE(#11,'radius');
#70=LINEAR_DIMENSION('',());
#71=DRAUGHTING_MODEL('',(#70),#2);
#72=DRAUGHTING_MODEL_ITEM_ASSOCIATION('','',#60,#71,#70);",
    );
    let PmiDefinition::Presentation(shown) = &annotation(&result, 70).definition else {
        panic!("presentation")
    };
    let Some(PresentationForm::Dimension(display)) = &shown.form else {
        panic!("{:?}", shown.form)
    };
    let format = display.number_format.as_ref().expect("number format");
    assert_eq!((format.decimals, format.trim_zeros), (Some(3), Some(true)));
    assert_eq!((&format.prefix, &format.suffix), (&None, &None));
    assert!(annotation(&result, 60).source_settings.is_empty());
    assert!(retains_record_number(result.ir(), 52));
}

#[test]
fn a_composite_tolerance_names_its_upper_segment() {
    let result = decode(
        "#50=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.5),#1);
#60=POSITION_TOLERANCE('','',#50,#11);
#61=POSITION_TOLERANCE('','',#50,#11);
#62=FLATNESS_TOLERANCE('','',#50,#11);
#70=GEOMETRIC_TOLERANCE_RELATIONSHIP('composite','',#60,#61);
#71=GEOMETRIC_TOLERANCE_RELATIONSHIP('composite','',#61,#62);
#72=GEOMETRIC_TOLERANCE_RELATIONSHIP('precedence','',#60,#62);",
    );
    let upper = |id| match &annotation(&result, id).definition {
        PmiDefinition::GeometricTolerance { composite_of, .. } => {
            composite_of.as_ref().map(|id| id.as_str().to_owned())
        }
        other => panic!("{other:?}"),
    };
    assert_eq!(upper(60), None);
    assert_eq!(upper(61).as_deref(), Some("step:presentation:pmi#60"));
    assert_eq!(upper(62), None);
    for id in ["#71", "#72"] {
        assert!(charged(
            &result,
            StepLossCode::PmiToleranceRelationshipUnmapped,
            id
        ));
    }
}

#[test]
fn a_tolerance_targets_the_product_or_its_dimension() {
    let result = decode(
        "#50=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.5),#1);
#60=SURFACE_PROFILE_TOLERANCE('','',#50,#3);
#61=DIMENSIONAL_LOCATION('','',#13,#11);
#62=STRAIGHTNESS_TOLERANCE('','',#50,#61);",
    );
    assert_eq!(targets(&result, 60), [3]);
    assert!(charged(
        &result,
        StepLossCode::PmiProductTargetUnresolved,
        "#60"
    ));
    let dimension = PmiTarget::Annotation {
        annotation: annotation(&result, 61).id.clone(),
    };
    assert_eq!(annotation(&result, 62).targets, [dimension.into()]);
    assert_eq!(count(&result, StepLossCode::PmiToleranceOnDimension), 0);
}

#[test]
fn an_aspect_of_a_component_names_its_occurrence() {
    let result = decode(
        "#50=NEXT_ASSEMBLY_USAGE_OCCURRENCE('1','','',#9,#9,$);
#51=COMPONENT_PATH_SHAPE_ASPECT('','',#3,.T.,#50,#12);
#60=DIMENSIONAL_SIZE(#51,'diameter');",
    );
    assert_eq!(targets(&result, 60), [22]);
    let path = annotation(&result, 60).targets[0]
        .path
        .as_ref()
        .expect("path");
    assert!(matches!(&path.0[..], [step] if matches!(step.occurrence, StepRef::Native(_))));
}

#[test]
fn an_aspect_identifies_its_own_items_its_members_or_what_it_is_related_to() {
    let result = decode(
        "#50=SHAPE_ASPECT('','',#3,.T.);
#51=SHAPE_ASPECT_RELATIONSHIP('','',#50,#12);
#52=CENTRE_OF_SYMMETRY('','',#3,.F.);
#53=SHAPE_ASPECT_DERIVING_RELATIONSHIP('','',#52,#13);
#54=SHAPE_ASPECT('','',#3,.T.);
#55=ITEM_IDENTIFIED_REPRESENTATION_USAGE('','',#54,#4,SET_REPRESENTATION_ITEM((#24,#21)));
#56=SHAPE_ASPECT_RELATIONSHIP('','',#11,#12);
#60=DIMENSIONAL_SIZE(#50,'');
#61=DIMENSIONAL_SIZE(#52,'');
#62=DIMENSIONAL_SIZE(#54,'');
#63=DIMENSIONAL_SIZE(#11,'');",
    );
    assert_eq!(targets(&result, 60), [22]);
    assert_eq!(targets(&result, 61), [52]);
    assert!(charged(&result, StepLossCode::PmiAspectUnresolved, "#52"));
    assert_eq!(targets(&result, 62), [24, 21]);
    assert_eq!(targets(&result, 63), [21]);
    assert!(retains_record_number(result.ir(), 56));
}

#[test]
fn a_datum_target_holds_its_region_apart_from_the_feature_it_is_on() {
    let result = decode(
        "#60=DATUM_TARGET('','area',#3,.T.,'1');
#61=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#60,#4,#24);
#62=FEATURE_FOR_DATUM_TARGET_RELATIONSHIP('','',#12,#60);
#63=PLACED_DATUM_TARGET_FEATURE('','point',#3,.T.,'2');
#64=FEATURE_FOR_DATUM_TARGET_RELATIONSHIP('','',#13,#63);",
    );
    let region = |id| match &annotation(&result, id).definition {
        PmiDefinition::DatumTarget { basis, .. } => basis.clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(targets(&result, 60), [22]);
    assert!(matches!(
        &region(60)[..],
        [region] if matches!(&region.entity, PmiTarget::Point { point } if point.as_str().ends_with("#24"))
    ));
    assert_eq!(targets(&result, 63), [23]);
    assert!(region(63).is_empty());
}

#[test]
fn statements_of_one_dimension_that_disagree_are_charged() {
    let result = decode(
        "#5=DIRECTION('',(0.,0.,1.));
#6=DIRECTION('',(1.,0.,0.));
#7=DIRECTION('',(0.,1.,0.));
#43=(LENGTH_MEASURE_WITH_UNIT() MEASURE_REPRESENTATION_ITEM() MEASURE_WITH_UNIT(LENGTH_MEASURE(5.),#1) QUALIFIED_REPRESENTATION_ITEM((#51,#52,#53,#54)) REPRESENTATION_ITEM('nominal value'));
#44=AXIS2_PLACEMENT_3D('orientation',#21,#5,#6);
#45=AXIS2_PLACEMENT_3D('orientation',#21,#5,#7);
#51=TYPE_QUALIFIER('maximum');
#52=TYPE_QUALIFIER('minimum');
#53=VALUE_FORMAT_TYPE_QUALIFIER('NR2 1.3');
#54=VALUE_FORMAT_TYPE_QUALIFIER('NR2 1.2');
#55=SHAPE_DIMENSION_REPRESENTATION('',(#43,#44,#45),#2);
#57=DIMENSIONAL_CHARACTERISTIC_REPRESENTATION(#60,#55);
#60=DIMENSIONAL_SIZE(#11,'radius');",
    );
    for code in [
        StepLossCode::PmiValueFormatDisagreed,
        StepLossCode::PmiOrientationAmbiguous,
        StepLossCode::PmiTypeQualifierUnread,
    ] {
        assert!(charged(&result, code, "#60"), "{code:?}");
    }
    let radius = dimension(&result, 60);
    assert_eq!(radius.along, None);
    assert_eq!(
        radius.tolerance,
        Some(Tolerance::SingleLimit(LimitSide::Maximum))
    );
}

#[test]
fn a_path_of_a_dimension_that_is_no_length_is_charged() {
    let result = decode(
        "#43=MEASURE_REPRESENTATION_ITEM('nominal value',POSITIVE_RATIO_MEASURE(2.),#1);
#55=SHAPE_DIMENSION_REPRESENTATION('',(#43),#2);
#57=DIMENSIONAL_CHARACTERISTIC_REPRESENTATION(#60,#55);
#60=DIMENSIONAL_SIZE_WITH_PATH(#11,'',#13);",
    );
    assert!(charged(
        &result,
        StepLossCode::PmiDimensionPathOmitted,
        "#13"
    ));
}

fn count(result: &DecodeResult, code: StepLossCode) -> usize {
    let losses = result.report().losses.iter();
    losses.filter(|loss| loss.code == code.kind()).count()
}

#[test]
fn the_datum_of_a_composite_feature_is_no_part_of_the_feature() {
    let result = decode(
        "#50=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.1),#1);
#70=(COMPOSITE_SHAPE_ASPECT() DATUM_FEATURE() SHAPE_ASPECT('','',#3,.T.));
#71=SHAPE_ASPECT_RELATIONSHIP('','',#70,#11);
#72=SHAPE_ASPECT_RELATIONSHIP('','',#70,#12);
#73=DATUM('','',#3,.F.,'A');
#74=SHAPE_ASPECT_RELATIONSHIP('','',#70,#73);
#75=FLATNESS_TOLERANCE('','',#50,#70);
#76=DIMENSIONAL_LOCATION('','',#70,#13);",
    );
    assert_eq!(targets(&result, 75), [21, 22]);
    assert_eq!(targets(&result, 76), [21, 22, 23]);
    assert_eq!(dimension(&result, 76).first_side, NonZeroU32::new(2));
    assert_eq!(targets(&result, 73), [21, 22]);
    assert_eq!(count(&result, StepLossCode::PmiAspectUnresolved), 0);
}

#[test]
fn a_tolerance_of_a_datum_target_takes_its_region() {
    let result = decode(
        "#50=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.1),#1);
#70=PLACED_DATUM_TARGET_FEATURE('','point',#3,.T.,'1');
#71=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#70,#4,#21);
#73=FLATNESS_TOLERANCE('','',#50,#70);",
    );
    assert_eq!(targets(&result, 73), [21]);
    assert_eq!(count(&result, StepLossCode::PmiAspectUnresolved), 0);
}

#[test]
fn deviations_hold_where_a_qualifier_restates_a_limit() {
    let result = decode(
        "#50=TYPE_QUALIFIER('maximum');
#51=TYPE_QUALIFIER('minimum');
#52=(LENGTH_MEASURE_WITH_UNIT() MEASURE_REPRESENTATION_ITEM() MEASURE_WITH_UNIT(LENGTH_MEASURE(5.),#1) QUALIFIED_REPRESENTATION_ITEM((#50)) REPRESENTATION_ITEM('nominal value'));
#53=SHAPE_DIMENSION_REPRESENTATION('',(#52),#2);
#54=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(-0.1),#1);
#55=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.2),#1);
#56=TOLERANCE_VALUE(#54,#55);
#57=PLUS_MINUS_TOLERANCE(#56,#60);
#60=DIMENSIONAL_SIZE(#11,'diameter');
#61=DIMENSIONAL_CHARACTERISTIC_REPRESENTATION(#60,#53);
#70=(LENGTH_MEASURE_WITH_UNIT() MEASURE_REPRESENTATION_ITEM() MEASURE_WITH_UNIT(LENGTH_MEASURE(5.),#1) REPRESENTATION_ITEM('nominal value'));
#71=(LENGTH_MEASURE_WITH_UNIT() MEASURE_REPRESENTATION_ITEM() MEASURE_WITH_UNIT(LENGTH_MEASURE(5.5),#1) QUALIFIED_REPRESENTATION_ITEM((#50)) REPRESENTATION_ITEM('upper limit'));
#72=(LENGTH_MEASURE_WITH_UNIT() MEASURE_REPRESENTATION_ITEM() MEASURE_WITH_UNIT(LENGTH_MEASURE(4.5),#1) QUALIFIED_REPRESENTATION_ITEM((#51)) REPRESENTATION_ITEM('lower limit'));
#73=SHAPE_DIMENSION_REPRESENTATION('',(#70,#71,#72),#2);
#74=DIMENSIONAL_SIZE(#12,'diameter');
#75=DIMENSIONAL_CHARACTERISTIC_REPRESENTATION(#74,#73);",
    );
    for (id, lower, upper) in [(60, -0.1, 0.2), (74, -0.5, 0.5)] {
        let Some(Tolerance::Deviations(deviations)) = &dimension(&result, id).tolerance else {
            panic!("{:?}", dimension(&result, id).tolerance)
        };
        assert!((deviations.lower.get() - lower).abs() < 1.0e-12);
        assert!((deviations.upper.get() - upper).abs() < 1.0e-12);
    }
    assert!(dimension(&result, 74).modifiers.is_empty());
    assert!(charged(
        &result,
        StepLossCode::PmiTypeQualifierUnread,
        "#60"
    ));
    assert_eq!(count(&result, StepLossCode::PmiTypeQualifierUnread), 1);
    assert!(!retains_record_number(result.ir(), 51));
}

#[test]
fn a_usage_of_no_decoded_item_is_charged_once() {
    let result = decode(
        "#50=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.1),#1);
#51=SHAPE_ASPECT('','',#3,.T.);
#52=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#51,#4,#9);
#60=FLATNESS_TOLERANCE('','',#50,#51);
#61=FLATNESS_TOLERANCE('','',#50,#51);",
    );
    assert_eq!(targets(&result, 60), [51]);
    assert_eq!(targets(&result, 61), [51]);
    assert_eq!(count(&result, StepLossCode::PmiAspectUnresolved), 1);
    assert!(charged(&result, StepLossCode::PmiAspectUnresolved, "#52"));
}

#[test]
fn a_projection_end_is_every_item_of_its_aspect() {
    let result = decode(
        "#50=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.1),#1);
#70=COMPOSITE_SHAPE_ASPECT('','',#3,.T.);
#71=SHAPE_ASPECT_RELATIONSHIP('','',#70,#11);
#72=SHAPE_ASPECT_RELATIONSHIP('','',#70,#12);
#73=POSITION_TOLERANCE('','',#50,#13);
#74=TOLERANCE_ZONE_FORM('cylindrical or circular');
#75=TOLERANCE_ZONE('','',#3,.F.,(#73),#74);
#76=PROJECTED_ZONE_DEFINITION(#75,(#14),#70,#50);",
    );
    let PmiDefinition::GeometricTolerance { zones, .. } = &annotation(&result, 73).definition
    else {
        panic!("tolerance");
    };
    let end = &zones[0].projections[0].end;
    let ends = end.iter().map(|target| match &target.entity {
        PmiTarget::Point { point } => point.as_str(),
        other => panic!("{other:?}"),
    });
    assert_eq!(
        ends.collect::<Vec<_>>(),
        ["step:data:point#21", "step:data:point#22"]
    );
}

#[test]
fn an_aspect_takes_the_parts_that_relate_to_it_the_other_way() {
    let result = decode(
        "#50=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.1),#1);
#60=COMPOSITE_SHAPE_ASPECT('','',#3,.T.);
#61=SHAPE_ASPECT_RELATIONSHIP('','',#11,#60);
#62=SHAPE_ASPECT_RELATIONSHIP('','',#12,#60);
#63=FLATNESS_TOLERANCE('','',#50,#60);
#70=SHAPE_ASPECT('','',#3,.T.);
#71=SHAPE_ASPECT_RELATIONSHIP('','',#13,#70);
#72=SHAPE_ASPECT_RELATIONSHIP('','',#14,#70);
#73=FLATNESS_TOLERANCE('','',#50,#70);
#80=DATUM('','',#3,.F.,'A');
#81=SHAPE_ASPECT_RELATIONSHIP('','',#11,#80);",
    );
    assert_eq!(targets(&result, 63), [21, 22]);
    assert_eq!(targets(&result, 73), [23, 24]);
    assert_eq!(targets(&result, 80), [21]);
    for aspect in ["#60", "#70", "#80"] {
        assert!(charged(
            &result,
            StepLossCode::PmiAspectDirectionAssumed,
            aspect
        ));
    }
    assert_eq!(count(&result, StepLossCode::PmiAspectDirectionAssumed), 3);
}

#[test]
fn a_part_with_no_item_does_not_take_the_items_of_the_whole() {
    let result = decode(
        "#50=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.1),#1);
#60=COMPOSITE_SHAPE_ASPECT('','',#3,.T.);
#61=SHAPE_ASPECT('','',#3,.T.);
#62=SHAPE_ASPECT_RELATIONSHIP('','',#60,#11);
#63=SHAPE_ASPECT_RELATIONSHIP('','',#60,#61);
#64=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#60,#4,#22);
#65=FLATNESS_TOLERANCE('','',#50,#61);",
    );
    assert_eq!(targets(&result, 65), [61]);
    assert_eq!(count(&result, StepLossCode::PmiAspectDirectionAssumed), 0);
}

#[test]
fn a_part_of_a_composite_does_not_take_the_items_of_another_aspect() {
    let result = decode(
        "#50=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.1),#1);
#60=COMPOSITE_SHAPE_ASPECT('','',#3,.T.);
#61=SHAPE_ASPECT('','',#3,.T.);
#62=SHAPE_ASPECT_RELATIONSHIP('','',#60,#12);
#63=SHAPE_ASPECT_RELATIONSHIP('','',#60,#61);
#64=SHAPE_ASPECT_RELATIONSHIP('','',#11,#61);
#65=FLATNESS_TOLERANCE('','',#50,#60);",
    );
    assert_eq!(targets(&result, 65), [22, 61]);
    assert_eq!(count(&result, StepLossCode::PmiAspectDirectionAssumed), 0);
}

#[test]
fn a_feature_does_not_take_the_items_of_a_datum_target_on_it() {
    let result = decode(
        "#50=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.1),#1);
#60=SHAPE_ASPECT('','',#3,.T.);
#61=PLACED_DATUM_TARGET_FEATURE('','point',#3,.T.,'1');
#62=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#61,#4,#22);
#63=SHAPE_ASPECT_RELATIONSHIP('','',#61,#60);
#64=FLATNESS_TOLERANCE('','',#50,#60);",
    );
    assert_eq!(targets(&result, 64), [60]);
    assert_eq!(count(&result, StepLossCode::PmiAspectDirectionAssumed), 0);
}

#[test]
fn a_tolerance_of_a_dimension_that_is_the_feature_loses_nothing() {
    let result = decode(
        "#50=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.1),#1);
#70=DIMENSIONAL_SIZE_WITH_DATUM_FEATURE('','',#3,.T.,#70,'diameter');
#71=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#70,#4,#21);
#74=FLATNESS_TOLERANCE('','',#50,#70);",
    );
    assert_eq!(targets(&result, 74), [21]);
    assert_eq!(count(&result, StepLossCode::PmiToleranceOnDimension), 0);
}

#[test]
fn a_datum_target_takes_the_datum_that_relates_to_it_the_other_way() {
    let result = decode(
        "#60=DATUM('','',#3,.F.,'A');
#61=DATUM_TARGET('','area',#3,.T.,'1');
#62=SHAPE_ASPECT_RELATIONSHIP('','',#60,#61);
#63=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#61,#4,#21);",
    );
    assert!(matches!(
        &annotation(&result, 61).definition,
        PmiDefinition::DatumTarget { datum: Some(datum), .. }
            if *datum == annotation(&result, 60).id
    ));
    assert!(annotation(&result, 60).targets.is_empty());
    assert_eq!(annotation(&result, 60).unstated, None);
    assert_eq!(count(&result, StepLossCode::PmiAspectUnresolved), 0);
    assert!(charged(
        &result,
        StepLossCode::PmiAspectDirectionAssumed,
        "#61"
    ));
}

#[test]
fn an_aspect_identifies_a_mesh() {
    let result = decode(
        "#50=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.1),#1);
#70=COORDINATES_LIST('',3,((0.,0.,0.),(1.,0.,0.),(0.,1.,0.)));
#71=TRIANGULATED_FACE('',#70,3,((0.,0.,1.)),$,(),((1,2,3)));
#72=TESSELLATED_SHAPE_REPRESENTATION('',(#73),#2);
#73=TESSELLATED_SHELL('',(#71),$);
#74=SHAPE_ASPECT('','',#3,.T.);
#75=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#74,#72,#71);
#76=FLATNESS_TOLERANCE('','',#50,#74);",
    );
    assert!(matches!(
        &annotation(&result, 76).targets[..],
        [target] if matches!(&target.entity, PmiTarget::Tessellation { tessellation } if tessellation.as_str().ends_with("mesh#71"))
    ));
    assert_eq!(count(&result, StepLossCode::PmiAspectUnresolved), 0);
}

const PLACED_DATUM: &str = "#50=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.1),#1);
#60=DATUM('','',#3,.F.,'A');
#61=PLACED_DATUM_TARGET_FEATURE('','point',#3,.T.,'1');
#62=SHAPE_ASPECT_RELATIONSHIP('','',#61,#60);
";

#[test]
fn a_datum_without_targets_stays_a_side_and_an_end() {
    let result = decode(&format!(
        "{PLACED_DATUM}#70=DIMENSIONAL_LOCATION('','',#60,#12);
#71=(GEOMETRIC_TOLERANCE('','',#50,#11) POSITION_TOLERANCE());
#72=TOLERANCE_ZONE('','',#3,.F.,(#71),#73);
#73=TOLERANCE_ZONE_FORM('cylindrical or circular');
#74=PROJECTED_ZONE_DEFINITION(#72,(),#60,#50);"
    ));
    assert_eq!(targets(&result, 70), [61, 22]);
    assert_eq!(dimension(&result, 70).first_side, NonZeroU32::new(1));
}

#[test]
fn a_common_datum_of_placed_datums_has_no_targets() {
    let result = decode(&format!(
        "{PLACED_DATUM}#63=DATUM('','',#3,.F.,'B');
#64=PLACED_DATUM_TARGET_FEATURE('','point',#3,.T.,'1');
#65=SHAPE_ASPECT_RELATIONSHIP('','',#64,#63);
#66=(COMMON_DATUM() COMPOSITE_SHAPE_ASPECT() DATUM('A-B') SHAPE_ASPECT('','',#3,.F.));
#67=SHAPE_ASPECT_RELATIONSHIP('','',#66,#60);
#68=SHAPE_ASPECT_RELATIONSHIP('','',#66,#63);"
    ));
    for datum in [60, 63, 66] {
        assert!(annotation(&result, datum).targets.is_empty());
        assert_eq!(annotation(&result, datum).unstated, None);
    }
    assert_eq!(count(&result, StepLossCode::PmiAspectUnresolved), 0);
}

fn written(result: &DecodeResult) -> (String, ExportReport) {
    let mut output = Vec::new();
    let options = crate::StepWriteOptions::default();
    let schema = crate::StepSchema::Ap242Edition3;
    let report = crate::export::write_step(result.ir(), &mut output, schema, &options);
    let text = String::from_utf8(output).expect("utf8");
    (text, report.expect("write"))
}

fn unwritten(report: &ExportReport) -> bool {
    let code = StepLossCode::PmiAnnotationNotWritten.kind();
    report.losses.iter().any(|loss| loss.code == code)
}

#[test]
fn a_tolerance_is_written_on_its_dimension_and_a_location_between_its_sides() {
    let result = decode(
        "#50=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.1),#1);
#61=DIMENSIONAL_LOCATION('','',#13,#11);
#62=STRAIGHTNESS_TOLERANCE('','',#50,#61);
#63=COMPOSITE_SHAPE_ASPECT('','',#3,.T.);
#64=SHAPE_ASPECT_RELATIONSHIP('','',#63,#12);
#65=SHAPE_ASPECT_RELATIONSHIP('','',#63,#14);
#66=POSITION_TOLERANCE('','',#50,#11);
#67=TOLERANCE_ZONE('','',#3,.F.,(#66),#68);
#68=TOLERANCE_ZONE_FORM('cylindrical or circular');
#69=PROJECTED_ZONE_DEFINITION(#67,(#13),#63,#50);",
    );
    let (text, report) = written(&result);
    assert!(!unwritten(&report), "{:#?}", report.losses);
    let read = decode_source(text);
    let definitions = |result: &DecodeResult| {
        let mut annotations = result.ir().model.pmi.iter();
        let dimension = annotations
            .find_map(|annotation| match &annotation.definition {
                PmiDefinition::Dimension(dimension) => {
                    Some((annotation.id.clone(), dimension.first_side))
                }
                _ => None,
            })
            .expect("dimension");
        let mut on_dimension = false;
        let mut ends = Vec::new();
        for annotation in &result.ir().model.pmi {
            if let PmiDefinition::GeometricTolerance { zones, .. } = &annotation.definition {
                let target = PmiTarget::Annotation {
                    annotation: dimension.0.clone(),
                };
                on_dimension |= annotation.targets == [target.into()];
                let projections = zones.iter().flat_map(|zone| &zone.projections);
                ends.extend(projections.map(|projection| projection.end.len()));
            }
        }
        (dimension.1, on_dimension, ends)
    };
    assert_eq!(definitions(&read), definitions(&result));
    assert_eq!(definitions(&read), (NonZeroU32::new(1), true, vec![2]));
}

const DATUM_FEATURE: &str = "#50=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.1),#1);
#60=DATUM_FEATURE('','',#3,.T.);
#61=DATUM('','',#3,.F.,'A');
#62=SHAPE_ASPECT_RELATIONSHIP('','',#60,#61);
#64=FLATNESS_TOLERANCE('','',#50,#60);
";

#[test]
fn a_datum_feature_with_no_item_takes_the_items_of_its_datum() {
    let result = decode(&format!(
        "{DATUM_FEATURE}#63=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#61,#4,#21);"
    ));
    assert_eq!(targets(&result, 64), [21]);
    assert_eq!(targets(&result, 61), [21]);
    assert!(charged(
        &result,
        StepLossCode::PmiDatumFeatureItemsAssumed,
        "#60"
    ));
    assert_eq!(count(&result, StepLossCode::PmiDatumFeatureItemsAssumed), 1);
    assert_eq!(count(&result, StepLossCode::PmiAspectUnresolved), 0);
}

#[test]
fn a_datum_feature_with_an_item_of_its_own_keeps_it() {
    let result = decode(&format!(
        "{DATUM_FEATURE}#63=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#61,#4,#21);
#65=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#60,#4,#22);"
    ));
    assert_eq!(targets(&result, 64), [22]);
    assert_eq!(count(&result, StepLossCode::PmiDatumFeatureItemsAssumed), 0);
}

#[test]
fn a_datum_feature_whose_datum_has_no_item_stays_unresolved() {
    let result = decode(DATUM_FEATURE);
    assert_eq!(targets(&result, 64), [60]);
    assert_eq!(count(&result, StepLossCode::PmiDatumFeatureItemsAssumed), 0);
    assert!(charged(&result, StepLossCode::PmiAspectUnresolved, "#60"));
}

#[test]
fn a_datum_feature_with_two_datums_stays_unresolved() {
    let result = decode(&format!(
        "{DATUM_FEATURE}#63=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#61,#4,#21);
#66=DATUM('','',#3,.F.,'B');
#67=SHAPE_ASPECT_RELATIONSHIP('','',#60,#66);
#68=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#66,#4,#22);"
    ));
    assert_eq!(targets(&result, 64), [60]);
    assert_eq!(count(&result, StepLossCode::PmiDatumFeatureItemsAssumed), 0);
    assert!(charged(&result, StepLossCode::PmiAspectUnresolved, "#60"));
}

#[test]
fn a_datum_feature_takes_no_item_of_another_feature_of_its_datum() {
    let result = decode(&format!(
        "{DATUM_FEATURE}#63=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#61,#4,#21);
#70=DATUM_FEATURE('','',#3,.T.);
#71=SHAPE_ASPECT_RELATIONSHIP('','',#70,#61);
#72=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#70,#4,#22);"
    ));
    assert_eq!(targets(&result, 64), [21]);
}

#[test]
fn a_datum_feature_that_its_datum_names_the_other_way_stays_unresolved() {
    let result = decode(
        "#50=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.1),#1);
#60=DATUM_FEATURE('','',#3,.T.);
#61=DATUM('','',#3,.F.,'A');
#62=SHAPE_ASPECT_RELATIONSHIP('','',#61,#60);
#63=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#61,#4,#21);
#64=FLATNESS_TOLERANCE('','',#50,#60);",
    );
    assert_eq!(targets(&result, 64), [60]);
    assert_eq!(count(&result, StepLossCode::PmiDatumFeatureItemsAssumed), 0);
}

#[test]
fn a_measure_qualification_qualifies_the_measure_that_it_names() {
    let result = decode(
        "#50=VALUE_FORMAT_TYPE_QUALIFIER('NR2 1.3');
#51=TYPE_QUALIFIER('average');
#52=VALUE_FORMAT_TYPE_QUALIFIER('NR2 1.2');
#53=TYPE_QUALIFIER('designed');
#54=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(-0.1),#1);
#55=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.2),#1);
#56=TOLERANCE_VALUE(#54,#55);
#57=PLUS_MINUS_TOLERANCE(#56,#60);
#58=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.05),#1);
#60=DIMENSIONAL_SIZE(#11,'radius');
#61=DIMENSIONAL_CHARACTERISTIC_REPRESENTATION(#60,#42);
#62=FLATNESS_TOLERANCE('','',#58,#12);
#70=MEASURE_QUALIFICATION('','',#41,(#50,#51));
#71=MEASURE_QUALIFICATION('','',#54,(#52));
#72=MEASURE_QUALIFICATION('','',#55,(#52));
#73=MEASURE_QUALIFICATION('','',#58,(#52,#53));",
    );
    for (id, name, expected) in [
        (60, "step:value_format", "NR2 1.3"),
        (60, "step:tolerance_value_format", "NR2 1.2"),
        (62, "step:value_format", "NR2 1.2"),
        (62, "step:type_qualifier", "designed"),
    ] {
        let setting = annotation(&result, id).source_settings.get(name);
        assert!(
            matches!(
                setting,
                Some(NativeOption::Text(Dimension::Literal(text))) if text.as_str() == expected
            ),
            "#{id} {name}: {setting:?}"
        );
    }
    let average = DimensionModifier::Native(crate::pmi_words::native("average").expect("a name"));
    assert_eq!(dimension(&result, 60).modifiers, [average].into());
    for id in 70..=73 {
        assert!(!retains_record_number(result.ir(), id), "#{id}");
    }
}

#[test]
fn deviations_with_formats_that_disagree_state_no_format() {
    let result = decode(
        "#50=VALUE_FORMAT_TYPE_QUALIFIER('NR2 1.3');
#52=VALUE_FORMAT_TYPE_QUALIFIER('NR2 1.2');
#54=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(-0.1),#1);
#55=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.2),#1);
#56=TOLERANCE_VALUE(#54,#55);
#57=PLUS_MINUS_TOLERANCE(#56,#60);
#60=DIMENSIONAL_SIZE(#11,'radius');
#61=DIMENSIONAL_CHARACTERISTIC_REPRESENTATION(#60,#42);
#71=MEASURE_QUALIFICATION('','',#54,(#50));
#72=MEASURE_QUALIFICATION('','',#55,(#52));",
    );
    assert!(annotation(&result, 60).source_settings.is_empty());
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == StepLossCode::PmiValueFormatDisagreed.kind()));
    for id in [71, 72] {
        assert!(retains_record_number(result.ir(), id), "#{id}");
    }
}

#[test]
fn a_magnitude_of_a_measure_without_a_quantity_takes_that_of_its_unit() {
    let result = decode(
        "#50=MEASURE_WITH_UNIT(CONTEXT_DEPENDENT_MEASURE(0.05),#51);
#51=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.CENTI.,.METRE.));
#62=FLATNESS_TOLERANCE('','',#50,#12);",
    );
    let PmiDefinition::GeometricTolerance {
        magnitude: Some(magnitude),
        ..
    } = &annotation(&result, 62).definition
    else {
        panic!("a tolerance with a magnitude")
    };
    assert_eq!(
        magnitude.get().quantity,
        cadmpeg_ir::pmi::PmiQuantity::Length
    );
    assert!((magnitude.get().value.get() - 0.5).abs() < 1.0e-12);
}
