// SPDX-License-Identifier: Apache-2.0
//! CSG primitives and swept-area solids (ISO 10303-42 §6.4) decode to design
//! features and to derived bodies whose measured and tessellated volumes,
//! areas, and centroids equal their closed forms.

use std::f64::consts::PI;
use std::fmt::Write as _;

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::swept::PrimitiveShape;
use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::CadIr;
use cadmpeg_measure::test_support::round_trip::measured;
use cadmpeg_measure::value::Quantity;

use crate::loss::StepLossCode;
use crate::test_support::exchange::decode_inline;

const MEASURE_RELATIVE: f64 = 1.0e-9;

const TESSELLATION_CHORD: f64 = 1.0e-3;

const TESSELLATION_RELATIVE: f64 = 1.0e-3;

const DEGREE: &str = "0.0174532925199433";

fn exchange(items: &str, geometry: &str) -> String {
    exchange_in(items, geometry, "#10", DEGREE)
}

fn exchange_in(items: &str, geometry: &str, length: &str, degree: &str) -> String {
    format!(
        "#1=APPLICATION_CONTEXT('csg');\n\
         #2=PRODUCT_CONTEXT('',#1,'mechanical');\n\
         #3=PRODUCT('part','part','',(#2));\n\
         #4=PRODUCT_DEFINITION_FORMATION('','',#3);\n\
         #5=PRODUCT_DEFINITION_CONTEXT('part definition',#1,'design');\n\
         #6=PRODUCT_DEFINITION('design','',#4,#5);\n\
         #7=PRODUCT_DEFINITION_SHAPE('','',#6);\n\
         #8=SHAPE_DEFINITION_REPRESENTATION(#7,#20);\n\
         #10=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));\n\
         #11=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));\n\
         #12=DIMENSIONAL_EXPONENTS(0.,0.,0.,0.,0.,0.,0.);\n\
         #13=PLANE_ANGLE_MEASURE_WITH_UNIT(PLANE_ANGLE_MEASURE({degree}),#11);\n\
         #14=(CONVERSION_BASED_UNIT('DEGREE',#13) NAMED_UNIT(#12) PLANE_ANGLE_UNIT());\n\
         #15=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT(({length},#14)) REPRESENTATION_CONTEXT('model','3D'));\n\
         #16=DIMENSIONAL_EXPONENTS(1.,0.,0.,0.,0.,0.,0.);\n\
         #17=(CONVERSION_BASED_UNIT('INCH',#9) LENGTH_UNIT() NAMED_UNIT(#16));\n\
         #9=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#10);\n\
         #20=CSG_SHAPE_REPRESENTATION('',({items}),#15);\n\
         #21=DIRECTION('',(0.,0.,1.));\n\
         #22=DIRECTION('',(1.,0.,0.));\n\
         #23=DIRECTION('',(0.,1.,0.));\n\
         {geometry}"
    )
}

fn decode(items: &str, geometry: &str) -> CadIr {
    decode_inline(&exchange(items, geometry)).ir().clone()
}

fn body_measures(ir: &CadIr) -> (f64, f64, [f64; 3]) {
    let report = measured("csg", ir).expect("measure");
    let [body] = report.bodies().as_slice() else {
        panic!("one body row, got {}", report.bodies().len());
    };
    let scalar = |quantity: Option<&Quantity<cadmpeg_measure::value::Scalar>>| {
        quantity
            .and_then(Quantity::measured)
            .map(|value| value.value().value.get())
            .expect("measured")
    };
    let centroid = body
        .centroid()
        .as_ref()
        .and_then(Quantity::measured)
        .map(|value| value.value().value.get())
        .expect("centroid");
    (
        scalar(body.volume().as_ref()),
        scalar(body.area().as_ref()),
        [centroid.x, centroid.y, centroid.z],
    )
}

fn tessellated_area(ir: &CadIr) -> f64 {
    let options = cadmpeg_tessellate::Options {
        chord: TESSELLATION_CHORD,
        ..cadmpeg_tessellate::Options::default()
    };
    let mut tessellator = cadmpeg_tessellate::Tessellator::new(ir, options);
    let mut total = 0.0;
    for face in &ir.geometry.faces {
        let mesh = tessellator.face(&face.id).expect("face tessellates");
        for triangle in &mesh.triangles {
            let [first, second, third] = triangle.map(|index| mesh.positions[index]);
            let along = [second.x - first.x, second.y - first.y, second.z - first.z];
            let across = [third.x - first.x, third.y - first.y, third.z - first.z];
            let normal = [
                along[1] * across[2] - along[2] * across[1],
                along[2] * across[0] - along[0] * across[2],
                along[0] * across[1] - along[1] * across[0],
            ];
            total += (normal[0] * normal[0] + normal[1] * normal[1] + normal[2] * normal[2]).sqrt()
                / 2.0;
        }
    }
    total
}

fn assert_relative(label: &str, computed: f64, expected: f64, relative: f64) {
    let allowed = relative * expected.abs().max(1.0);
    assert!(
        (computed - expected).abs() <= allowed,
        "{label}: computed {computed}, expected {expected}, allowed {allowed}"
    );
}

fn assert_solid(label: &str, ir: &CadIr, volume: f64, area: f64, centroid: [f64; 3]) {
    let validation = cadmpeg_check::validate::validate_neutral(ir).expect("validate");
    let errors: Vec<_> = validation
        .findings
        .iter()
        .filter(|finding| finding.severity == cadmpeg_ir::report::Severity::Error)
        .collect();
    assert!(errors.is_empty(), "{label}: {errors:#?}");
    let (measured_volume, measured_area, measured_centroid) = body_measures(ir);
    assert_relative(label, measured_volume, volume, MEASURE_RELATIVE);
    assert_relative(label, measured_area, area, MEASURE_RELATIVE);
    for axis in 0..3 {
        assert_relative(
            label,
            measured_centroid[axis],
            centroid[axis],
            MEASURE_RELATIVE,
        );
    }
    assert_relative(label, tessellated_area(ir), area, TESSELLATION_RELATIVE);
}

#[test]
fn a_block_spans_the_positive_octant_of_its_placement() {
    let ir = decode(
        "#30",
        "#30=BLOCK('block',#31,2.,3.,4.);\n\
         #31=AXIS2_PLACEMENT_3D('',#32,#21,#23);\n\
         #32=CARTESIAN_POINT('',(1.,2.,3.));\n",
    );
    assert_solid("block", &ir, 24.0, 52.0, [1.0 - 1.5, 2.0 + 1.0, 3.0 + 2.0]);
}

#[test]
fn a_cylinder_stands_on_its_base_along_its_axis() {
    let ir = decode(
        "#30",
        "#30=RIGHT_CIRCULAR_CYLINDER('cylinder',#31,5.,2.);\n\
         #31=AXIS1_PLACEMENT('',#32,#22);\n\
         #32=CARTESIAN_POINT('',(1.,0.,0.));\n",
    );
    assert_solid("cylinder", &ir, 20.0 * PI, 28.0 * PI, [3.5, 0.0, 0.0]);
}

#[test]
fn a_cone_widens_from_its_placement_against_its_axis() {
    let ir = decode(
        "#30",
        "#30=RIGHT_CIRCULAR_CONE('cone',#31,3.,1.,45.);\n\
         #31=AXIS1_PLACEMENT('',#32,#21);\n\
         #32=CARTESIAN_POINT('',(0.,0.,3.));\n",
    );
    let (base, top, height) = (4.0_f64, 1.0_f64, 3.0_f64);
    let volume = PI * height / 3.0 * (base * base + base * top + top * top);
    let slant = (height * height + (base - top) * (base - top)).sqrt();
    let area = PI * (base + top) * slant + PI * (base * base + top * top);
    let rise = height * (base * base + 2.0 * base * top + 3.0 * top * top)
        / (4.0 * (base * base + base * top + top * top));
    assert_solid("frustum", &ir, volume, area, [0.0, 0.0, rise]);
}

#[test]
fn a_cone_of_zero_radius_has_its_apex_at_the_placement() {
    let ir = decode(
        "#30",
        "#30=RIGHT_CIRCULAR_CONE('cone',#31,3.,0.,45.);\n\
         #31=AXIS1_PLACEMENT('',#32,#21);\n\
         #32=CARTESIAN_POINT('',(0.,0.,0.));\n",
    );
    let area = PI * 3.0 * 18.0_f64.sqrt() + PI * 9.0;
    assert_solid("pointed cone", &ir, 9.0 * PI, area, [0.0, 0.0, -2.25]);
}

#[test]
fn a_sphere_and_a_torus_have_their_closed_forms() {
    let sphere = decode(
        "#30",
        "#30=SPHERE('sphere',2.,#32);\n\
         #32=CARTESIAN_POINT('',(1.,1.,1.));\n",
    );
    assert_solid(
        "sphere",
        &sphere,
        32.0 * PI / 3.0,
        16.0 * PI,
        [1.0, 1.0, 1.0],
    );
    let torus = decode(
        "#30",
        "#30=TORUS('torus',#31,5.,1.);\n\
         #31=AXIS1_PLACEMENT('',#32,#22);\n\
         #32=CARTESIAN_POINT('',(0.,0.,0.));\n",
    );
    assert_solid(
        "torus",
        &torus,
        10.0 * PI * PI,
        20.0 * PI * PI,
        [0.0, 0.0, 0.0],
    );
}

#[test]
fn a_wedge_extrudes_its_trapezoid() {
    let ir = decode(
        "#30",
        "#30=RIGHT_ANGULAR_WEDGE('wedge',#31,4.,3.,2.,1.);\n\
         #31=AXIS2_PLACEMENT_3D('',#32,#21,#22);\n\
         #32=CARTESIAN_POINT('',(0.,0.,0.));\n",
    );
    let slant = (9.0_f64 + 9.0).sqrt();
    let area = 2.0 * 7.5 + 2.0 * (4.0 + 3.0 + 1.0 + slant);
    let centroid_x = (4.0 * 4.0 + 4.0 * 1.0 + 1.0) / (3.0 * 5.0);
    let centroid_y = 3.0 * (4.0 + 2.0 * 1.0) / (3.0 * 5.0);
    assert_solid("wedge", &ir, 15.0, area, [centroid_x, centroid_y, 1.0]);
}

#[test]
fn an_extruded_area_sweeps_its_boundary() {
    let ir = decode(
        "#30",
        "#30=EXTRUDED_AREA_SOLID('extrusion',#31,#21,3.);\n\
         #31=CURVE_BOUNDED_SURFACE('',#32,(#34),.F.);\n\
         #32=PLANE('',#33);\n\
         #33=AXIS2_PLACEMENT_3D('',#40,#21,#22);\n\
         #34=BOUNDARY_CURVE('',(#35,#36,#37,#38),.F.);\n\
         #35=COMPOSITE_CURVE_SEGMENT(.CONTINUOUS.,.T.,#50);\n\
         #36=COMPOSITE_CURVE_SEGMENT(.CONTINUOUS.,.T.,#51);\n\
         #37=COMPOSITE_CURVE_SEGMENT(.CONTINUOUS.,.T.,#52);\n\
         #38=COMPOSITE_CURVE_SEGMENT(.CONTINUOUS.,.T.,#53);\n\
         #40=CARTESIAN_POINT('',(0.,0.,0.));\n\
         #41=CARTESIAN_POINT('',(2.,0.,0.));\n\
         #42=CARTESIAN_POINT('',(2.,2.,0.));\n\
         #43=CARTESIAN_POINT('',(0.,2.,0.));\n\
         #44=VECTOR('',#22,1.);\n\
         #45=VECTOR('',#23,1.);\n\
         #46=LINE('',#40,#44);\n\
         #47=LINE('',#41,#45);\n\
         #48=LINE('',#43,#44);\n\
         #49=LINE('',#40,#45);\n\
         #50=TRIMMED_CURVE('',#46,(#40),(#41),.T.,.CARTESIAN.);\n\
         #51=TRIMMED_CURVE('',#47,(#41),(#42),.T.,.CARTESIAN.);\n\
         #52=TRIMMED_CURVE('',#48,(#42),(#43),.F.,.CARTESIAN.);\n\
         #53=TRIMMED_CURVE('',#49,(#43),(#40),.F.,.CARTESIAN.);\n",
    );
    assert_solid("extruded square", &ir, 12.0, 32.0, [1.0, 1.0, 1.5]);
}

#[test]
fn a_swept_boundary_that_crosses_itself_is_refused() {
    let decoded = decode_inline(&exchange(
        "#30",
        "#30=EXTRUDED_AREA_SOLID('extrusion',#31,#21,3.);\n\
         #31=CURVE_BOUNDED_SURFACE('',#32,(#34),.F.);\n\
         #32=PLANE('',#33);\n\
         #33=AXIS2_PLACEMENT_3D('',#40,#21,#22);\n\
         #34=BOUNDARY_CURVE('',(#35,#36,#37,#38),.F.);\n\
         #35=COMPOSITE_CURVE_SEGMENT(.CONTINUOUS.,.T.,#50);\n\
         #36=COMPOSITE_CURVE_SEGMENT(.CONTINUOUS.,.T.,#51);\n\
         #37=COMPOSITE_CURVE_SEGMENT(.CONTINUOUS.,.T.,#52);\n\
         #38=COMPOSITE_CURVE_SEGMENT(.CONTINUOUS.,.T.,#53);\n\
         #40=CARTESIAN_POINT('',(0.,0.,0.));\n\
         #41=CARTESIAN_POINT('',(2.,2.,0.));\n\
         #42=CARTESIAN_POINT('',(2.,0.,0.));\n\
         #43=CARTESIAN_POINT('',(0.,1.,0.));\n\
         #44=DIRECTION('',(1.,1.,0.));\n\
         #45=DIRECTION('',(0.,-1.,0.));\n\
         #46=DIRECTION('',(-2.,1.,0.));\n\
         #47=VECTOR('',#44,1.);\n\
         #48=VECTOR('',#45,1.);\n\
         #49=VECTOR('',#46,1.);\n\
         #54=LINE('',#40,#47);\n\
         #55=LINE('',#41,#48);\n\
         #56=LINE('',#42,#49);\n\
         #57=LINE('',#43,#48);\n\
         #50=TRIMMED_CURVE('',#54,(#40),(#41),.T.,.CARTESIAN.);\n\
         #51=TRIMMED_CURVE('',#55,(#41),(#42),.T.,.CARTESIAN.);\n\
         #52=TRIMMED_CURVE('',#56,(#42),(#43),.T.,.CARTESIAN.);\n\
         #53=TRIMMED_CURVE('',#57,(#43),(#40),.T.,.CARTESIAN.);\n",
    ));
    assert!(decoded.ir().geometry.bodies.is_empty());
    assert!(
        decoded
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == StepLossCode::CsgSolidUnsynthesized.kind()),
        "{:?}",
        decoded.report().losses
    );
}

#[test]
fn a_revolved_area_obeys_pappus() {
    let ir = decode(
        "#30",
        "#30=REVOLVED_AREA_SOLID('revolution',#31,#36,90.);\n\
         #31=CURVE_BOUNDED_SURFACE('',#32,(#34),.F.);\n\
         #32=PLANE('',#33);\n\
         #33=AXIS2_PLACEMENT_3D('',#40,#23,#22);\n\
         #34=BOUNDARY_CURVE('',(#35),.F.);\n\
         #35=COMPOSITE_CURVE_SEGMENT(.CONTINUOUS.,.T.,#38);\n\
         #36=AXIS1_PLACEMENT('',#41,#21);\n\
         #37=CIRCLE('',#39,1.);\n\
         #38=TRIMMED_CURVE('',#37,(PARAMETER_VALUE(0.)),(PARAMETER_VALUE(360.)),.T.,.PARAMETER.);\n\
         #39=AXIS2_PLACEMENT_3D('',#40,#23,#22);\n\
         #40=CARTESIAN_POINT('',(3.,0.,0.));\n\
         #41=CARTESIAN_POINT('',(0.,0.,0.));\n",
    );
    let path = 3.0 * PI / 2.0;
    let volume = PI * path;
    let area = 2.0 * PI * path + 2.0 * PI;
    let centroid = 3.0 * (2.0 / PI) * (1.0 + 1.0 / 36.0);
    assert_solid(
        "quarter torus",
        &ir,
        volume,
        area,
        [centroid, centroid, 0.0],
    );
}

#[test]
fn each_primitive_is_a_feature_whose_current_state_holds_its_body() {
    let ir = decode(
        "#30",
        "#30=BLOCK('block',#31,2.,3.,4.);\n\
         #31=AXIS2_PLACEMENT_3D('',#32,#21,#22);\n\
         #32=CARTESIAN_POINT('',(0.,0.,0.));\n",
    );
    let [feature] = ir.design.features.as_slice() else {
        panic!("one feature");
    };
    let FeatureOperation::Primitive(primitive) = &feature.definition.operation else {
        panic!("a primitive");
    };
    let PrimitiveShape::Box { size } = &primitive.shape else {
        panic!("a box");
    };
    let literal = |dimension: &Option<
        cadmpeg_ir::design::dimension::Dimension<cadmpeg_ir::scalar::PositiveLength>,
    >| match dimension {
        Some(cadmpeg_ir::design::dimension::Dimension::Literal(value)) => value.get(),
        _ => panic!("a literal size"),
    };
    assert_eq!(size.each_ref().map(literal), [2.0, 3.0, 4.0]);
    let [scope] = ir.design.scopes.as_slice() else {
        panic!("one scope");
    };
    let [state] = scope.current.as_slice() else {
        panic!("one current state");
    };
    assert_eq!(
        state.at,
        Position::After(Member::Feature(feature.id.clone()))
    );
    assert_eq!(state.bodies, vec![ir.geometry.bodies[0].id.clone()]);
    assert_eq!(
        ir.model.product_definitions[0].bodies,
        vec![ir.geometry.bodies[0].id.clone()]
    );
}

#[test]
fn a_derived_body_is_annotated_derived() {
    let decoded = decode_inline(&exchange(
        "#30",
        "#30=SPHERE('sphere',2.,#32);\n\
         #32=CARTESIAN_POINT('',(0.,0.,0.));\n",
    ));
    let body = decoded.ir().geometry.bodies[0].id.as_str().to_owned();
    let (_, _, fidelity) = decoded.into_parts();
    let note = fidelity
        .annotations
        .exactness()
        .get(body.as_str())
        .expect("an exactness note");
    assert_eq!(note.entity(), cadmpeg_ir::Exactness::Derived);
}

#[test]
fn a_boolean_tree_has_features_and_no_body() {
    let decoded = decode_inline(&exchange(
        "#33",
        "#30=BLOCK('block',#31,2.,2.,2.);\n\
         #31=AXIS2_PLACEMENT_3D('',#32,#21,#22);\n\
         #32=CARTESIAN_POINT('',(0.,0.,0.));\n\
         #34=RIGHT_CIRCULAR_CYLINDER('hole',#35,2.,0.5);\n\
         #35=AXIS1_PLACEMENT('',#36,#21);\n\
         #36=CARTESIAN_POINT('',(1.,1.,0.));\n\
         #37=BOOLEAN_RESULT('',.DIFFERENCE.,#30,#34);\n\
         #33=CSG_SOLID('solid',#37);\n",
    ));
    let ir = decoded.ir();
    assert!(ir.geometry.bodies.is_empty());
    assert_eq!(ir.design.features.len(), 3);
    let FeatureOperation::Combine(combine) = &ir.design.features[2].definition.operation else {
        panic!("the last feature is the combine");
    };
    assert_eq!(
        combine.op,
        Some(cadmpeg_ir::design::options::BooleanOp::Cut)
    );
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == StepLossCode::CsgBooleanUnevaluated.kind()));
}

fn assert_cycle_refused(booleans: &str, cycle: &[&str]) {
    let decoded = decode_inline(&exchange(
        "#33",
        &format!(
            "{booleans}\
             #33=CSG_SOLID('',#30);\n\
             #35=BLOCK('block',#36,1.,1.,1.);\n\
             #36=AXIS2_PLACEMENT_3D('',#37,#21,#22);\n\
             #37=CARTESIAN_POINT('',(0.,0.,0.));\n"
        ),
    ));
    let cycles: Vec<_> = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| {
            loss.code == cadmpeg_ir::unknown::part::record_unreadable_kind()
                && loss.message.contains("operand cycle")
        })
        .collect();
    let members = cycle.join(", ");
    assert_eq!(
        cycles.len(),
        cycle.len(),
        "{members}: one give-up per cycle member"
    );
    assert!(
        cycles.iter().all(|loss| loss.message.contains(&members)),
        "{members}: each give-up names the cycle"
    );
    assert!(
        decoded.ir().geometry.bodies.is_empty(),
        "{members}: no body"
    );
    let features = &decoded.ir().design.features;
    assert!(
        !features
            .iter()
            .any(|feature| matches!(feature.definition.operation, FeatureOperation::Combine(_))),
        "{members}: no combine"
    );
    let ids: Vec<_> = features.iter().map(|feature| feature.id.as_str()).collect();
    assert_eq!(
        ids,
        ["step:design:feature#35"],
        "{members}: the block's feature alone"
    );
}

#[test]
fn a_boolean_result_that_is_its_own_operand_is_refused() {
    assert_cycle_refused("#30=BOOLEAN_RESULT('b',.UNION.,#30,#35);\n", &["#30"]);
}

#[test]
fn a_boolean_result_that_closes_a_second_cycle_is_a_member_of_both() {
    assert_cycle_refused(
        "#30=BOOLEAN_RESULT('a',.UNION.,#31,#32);\n\
         #31=BOOLEAN_RESULT('b',.UNION.,#30,#35);\n\
         #32=BOOLEAN_RESULT('c',.UNION.,#31,#35);\n",
        &["#30", "#31", "#32"],
    );
}

#[test]
fn a_revolved_profile_point_beside_the_axis_lies_on_it() {
    let ir = decode(
        "#30",
        "#30=REVOLVED_AREA_SOLID('dome',#31,#36,360.);\n\
         #31=CURVE_BOUNDED_SURFACE('',#32,(#34),.F.);\n\
         #32=PLANE('',#33);\n\
         #33=AXIS2_PLACEMENT_3D('',#40,#23,#22);\n\
         #34=BOUNDARY_CURVE('',(#35,#37,#38),.F.);\n\
         #35=COMPOSITE_CURVE_SEGMENT(.CONTINUOUS.,.T.,#50);\n\
         #37=COMPOSITE_CURVE_SEGMENT(.CONTINUOUS.,.T.,#51);\n\
         #38=COMPOSITE_CURVE_SEGMENT(.CONTINUOUS.,.T.,#52);\n\
         #36=AXIS1_PLACEMENT('',#40,#21);\n\
         #40=CARTESIAN_POINT('',(0.,0.,0.));\n\
         #41=CARTESIAN_POINT('',(2.,0.,0.));\n\
         #42=CARTESIAN_POINT('',(1.E-9,0.,2.));\n\
         #43=VECTOR('',#22,1.);\n\
         #44=VECTOR('',#21,1.);\n\
         #45=LINE('',#40,#43);\n\
         #46=LINE('',#42,#44);\n\
         #47=AXIS2_PLACEMENT_3D('',#40,#23,#22);\n\
         #48=CIRCLE('',#47,2.);\n\
         #50=TRIMMED_CURVE('',#45,(#40),(#41),.T.,.CARTESIAN.);\n\
         #51=TRIMMED_CURVE('',#48,(PARAMETER_VALUE(0.)),(PARAMETER_VALUE(270.)),.F.,.PARAMETER.);\n\
         #52=TRIMMED_CURVE('',#46,(#42),(#40),.T.,.CARTESIAN.);\n",
    );
    assert_solid(
        "hemisphere",
        &ir,
        16.0 * PI / 3.0,
        12.0 * PI,
        [0.0, 0.0, 0.75],
    );
}

fn quarter_disc(angle: &str, degree: &str) -> String {
    exchange_in(
        "#30",
        &format!(
            "#30=REVOLVED_AREA_SOLID('dome',#31,#36,{angle});\n\
             #31=CURVE_BOUNDED_SURFACE('',#32,(#34),.F.);\n\
             #32=PLANE('',#33);\n\
             #33=AXIS2_PLACEMENT_3D('',#40,#23,#22);\n\
             #34=BOUNDARY_CURVE('',(#35,#37,#38),.F.);\n\
             #35=COMPOSITE_CURVE_SEGMENT(.CONTINUOUS.,.T.,#50);\n\
             #37=COMPOSITE_CURVE_SEGMENT(.CONTINUOUS.,.T.,#51);\n\
             #38=COMPOSITE_CURVE_SEGMENT(.CONTINUOUS.,.T.,#52);\n\
             #36=AXIS1_PLACEMENT('',#40,#21);\n\
             #40=CARTESIAN_POINT('',(0.,0.,0.));\n\
             #41=CARTESIAN_POINT('',(2.,0.,0.));\n\
             #42=CARTESIAN_POINT('',(0.,0.,2.));\n\
             #43=VECTOR('',#22,1.);\n\
             #44=VECTOR('',#21,1.);\n\
             #45=LINE('',#40,#43);\n\
             #46=LINE('',#42,#44);\n\
             #47=AXIS2_PLACEMENT_3D('',#40,#23,#22);\n\
             #48=CIRCLE('',#47,2.);\n\
             #50=TRIMMED_CURVE('',#45,(#40),(#41),.T.,.CARTESIAN.);\n\
             #51=TRIMMED_CURVE('',#48,(#41),(#42),.F.,.CARTESIAN.);\n\
             #52=TRIMMED_CURVE('',#46,(#42),(#40),.T.,.CARTESIAN.);\n"
        ),
        "#10",
        degree,
    )
}

#[test]
fn a_partial_revolution_touching_the_axis_meshes_and_obeys_pappus() {
    let ir = decode_inline(&quarter_disc("90.", DEGREE)).ir().clone();
    assert_solid(
        "quarter of a hemisphere",
        &ir,
        4.0 * PI / 3.0,
        5.0 * PI,
        [0.75, 0.75, 0.75],
    );
}

#[test]
fn a_full_turn_of_a_rounded_degree_is_a_full_revolution() {
    for degree in ["0.017453293", "0.01745329252", "0.017452006980802792"] {
        let ir = decode_inline(&quarter_disc("360.", degree)).ir().clone();
        assert_solid(degree, &ir, 16.0 * PI / 3.0, 12.0 * PI, [0.0, 0.0, 0.75]);
    }
}

#[test]
fn an_inch_block_measures_in_millimetres() {
    let inch = 25.4_f64;
    let ir = decode_inline(&exchange_in(
        "#30",
        "#30=BLOCK('block',#31,1.,2.,3.);\n\
         #31=AXIS2_PLACEMENT_3D('',#32,#21,#22);\n\
         #32=CARTESIAN_POINT('',(1.,0.,0.));\n",
        "#17",
        DEGREE,
    ))
    .ir()
    .clone();
    assert_solid(
        "inch block",
        &ir,
        6.0 * inch.powi(3),
        22.0 * inch * inch,
        [1.5 * inch, inch, 1.5 * inch],
    );
}

#[test]
fn an_extruded_profile_keeps_its_hole() {
    let ir = decode(
        "#30",
        "#30=EXTRUDED_AREA_SOLID('x',#31,#21,1.);\n\
         #31=CURVE_BOUNDED_SURFACE('',#32,(#34,#60),.F.);\n\
         #32=PLANE('',#33);\n\
         #33=AXIS2_PLACEMENT_3D('',#39,#21,#22);\n\
         #34=BOUNDARY_CURVE('',(#35),.F.);\n\
         #35=COMPOSITE_CURVE_SEGMENT(.CONTINUOUS.,.T.,#50);\n\
         #39=CARTESIAN_POINT('',(0.,0.,0.));\n\
         #50=POLYLINE('',(#40,#41,#42,#43,#40));\n\
         #40=CARTESIAN_POINT('',(0.,0.,0.));\n\
         #41=CARTESIAN_POINT('',(4.,0.,0.));\n\
         #42=CARTESIAN_POINT('',(4.,4.,0.));\n\
         #43=CARTESIAN_POINT('',(0.,4.,0.));\n\
         #60=BOUNDARY_CURVE('',(#61),.F.);\n\
         #61=COMPOSITE_CURVE_SEGMENT(.CONTINUOUS.,.T.,#62);\n\
         #62=CIRCLE('',#63,1.);\n\
         #63=AXIS2_PLACEMENT_3D('',#64,#21,#22);\n\
         #64=CARTESIAN_POINT('',(2.,2.,0.));\n",
    );
    assert_solid("holed plate", &ir, 16.0 - PI, 48.0, [2.0, 2.0, 0.5]);
}

#[test]
fn a_cone_feature_frame_lies_at_its_base() {
    let ir = decode(
        "#30",
        "#30=RIGHT_CIRCULAR_CONE('cone',#31,3.,1.,45.);\n\
         #31=AXIS1_PLACEMENT('',#32,#22);\n\
         #32=CARTESIAN_POINT('',(5.,1.,2.));\n",
    );
    let FeatureOperation::Primitive(primitive) = &ir.design.features[0].definition.operation else {
        panic!("a primitive");
    };
    let frame = primitive
        .placement
        .as_ref()
        .and_then(|placement| placement.resolved.as_ref())
        .expect("a resolved frame");
    let origin = frame.origin.get();
    assert_eq!([origin.x, origin.y, origin.z], [2.0, 1.0, 2.0]);
    assert_eq!(frame.z_axis, cadmpeg_ir::scalar::UnitVector3::X_AXIS);
}

fn assert_refused(label: &str, geometry: &str) {
    let decoded = decode_inline(&exchange("#30", geometry));
    assert!(decoded.ir().geometry.bodies.is_empty(), "{label}: no body");
    assert_eq!(
        decoded.ir().design.features.len(),
        1,
        "{label}: one feature"
    );
    assert!(
        decoded
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == StepLossCode::CsgSolidUnsynthesized.kind()),
        "{label}: a csg.solid-unsynthesized loss"
    );
}

#[test]
fn an_open_polyline_profile_is_refused() {
    assert_refused(
        "open polyline",
        "#30=EXTRUDED_AREA_SOLID('x',#31,#21,1.);\n\
         #31=CURVE_BOUNDED_SURFACE('',#32,(#34),.F.);\n\
         #32=PLANE('',#33);\n\
         #33=AXIS2_PLACEMENT_3D('',#39,#21,#22);\n\
         #34=BOUNDARY_CURVE('',(#35),.F.);\n\
         #35=COMPOSITE_CURVE_SEGMENT(.CONTINUOUS.,.T.,#50);\n\
         #39=CARTESIAN_POINT('',(0.,0.,0.));\n\
         #50=POLYLINE('',(#40,#41,#42,#43));\n\
         #40=CARTESIAN_POINT('',(0.,0.,0.));\n\
         #41=CARTESIAN_POINT('',(4.,0.,0.));\n\
         #42=CARTESIAN_POINT('',(4.,4.,0.));\n\
         #43=CARTESIAN_POINT('',(0.,4.,0.));\n",
    );
}

fn rectangle_revolution(x0: f64, x1: f64, y0: f64, angle: &str) -> String {
    format!(
        "#30=REVOLVED_AREA_SOLID('ring',#31,#36,{angle});\n\
         #31=CURVE_BOUNDED_SURFACE('',#32,(#34),.F.);\n\
         #32=PLANE('',#33);\n\
         #33=AXIS2_PLACEMENT_3D('',#40,#23,#22);\n\
         #34=BOUNDARY_CURVE('',(#35),.F.);\n\
         #35=COMPOSITE_CURVE_SEGMENT(.CONTINUOUS.,.T.,#50);\n\
         #36=AXIS1_PLACEMENT('',#39,#21);\n\
         #39=CARTESIAN_POINT('',(0.,0.,0.));\n\
         #50=POLYLINE('',(#40,#41,#42,#43,#40));\n\
         #40=CARTESIAN_POINT('',({x0:?},{y0:?},0.));\n\
         #41=CARTESIAN_POINT('',({x1:?},{y0:?},0.));\n\
         #42=CARTESIAN_POINT('',({x1:?},{y0:?},1.));\n\
         #43=CARTESIAN_POINT('',({x0:?},{y0:?},1.));\n"
    )
}

#[test]
fn a_profile_off_the_axis_half_plane_is_refused() {
    assert_refused("straddling", &rectangle_revolution(-1.0, 2.0, 0.0, "360."));
    assert_refused("offset plane", &rectangle_revolution(1.0, 2.0, 1.0, "90."));
}

#[test]
fn a_revolved_rectangle_is_a_washer() {
    let ir = decode("#30", &rectangle_revolution(1.0, 2.0, 0.0, "360."));
    let area = 2.0 * PI * (4.0 - 1.0) + 2.0 * PI * (1.0 + 2.0);
    assert_solid("washer", &ir, 3.0 * PI, area, [0.0, 0.0, 0.5]);
}

fn plant_block(orientations: &[u64]) -> cadmpeg_ir::codec::DecodeResult {
    let mut items = vec!["#30".to_owned()];
    let mut geometry = String::from(
        "#30=BLOCK('block',#31,2.,3.,4.);\n\
         #31=AXIS2_PLACEMENT_3D('',#32,#21,#22);\n\
         #32=CARTESIAN_POINT('',(1.,0.,0.));\n\
         #41=CARTESIAN_POINT('plant item location',(10.,20.,30.));\n",
    );
    for orientation in orientations {
        items.push(format!("#{orientation}"));
    }
    for orientation in orientations {
        writeln!(
            geometry,
            "#{orientation}=AXIS2_PLACEMENT_3D('plant item orientation',#41,#21,#23);"
        )
        .expect("write a placement");
    }
    decode_inline(&exchange(&items.join(","), &geometry).replace(
        "#20=CSG_SHAPE_REPRESENTATION",
        "#20=PLANT_CSG_SHAPE_REPRESENTATION",
    ))
}

fn has_point(ir: &CadIr, expected: [f64; 3]) -> bool {
    ir.geometry.points.iter().any(|point| {
        let position = point.position().get();
        let found = [position.x, position.y, position.z];
        found
            .iter()
            .zip(expected)
            .all(|(found, expected)| (found - expected).abs() <= MEASURE_RELATIVE)
    })
}

#[test]
fn a_plant_item_orientation_places_its_csg_items() {
    let decoded = plant_block(&[40]);
    let ir = decoded.ir();
    assert!(has_point(ir, [10.0, 21.0, 30.0]));
    assert!(has_point(ir, [7.0, 23.0, 34.0]));
    assert_solid("plant block", ir, 24.0, 52.0, [8.5, 22.0, 32.0]);
    let FeatureOperation::Primitive(primitive) = &ir.design.features[0].definition.operation else {
        panic!("a primitive");
    };
    let frame = primitive
        .placement
        .as_ref()
        .and_then(|placement| placement.resolved.as_ref())
        .expect("a resolved frame");
    let origin = frame.origin.get();
    assert_eq!([origin.x, origin.y, origin.z], [10.0, 21.0, 30.0]);
    assert_eq!(frame.x_axis, cadmpeg_ir::scalar::UnitVector3::Y_AXIS);
}

#[test]
fn two_plant_item_orientations_place_nothing() {
    let decoded = plant_block(&[40, 42]);
    assert_solid("unplaced block", decoded.ir(), 24.0, 52.0, [2.0, 1.5, 2.0]);
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == StepLossCode::CsgPlantOrientationAmbiguous.kind()));
}

#[test]
fn an_unspecified_trim_follows_the_parameter() {
    let ir = decode(
        "#30",
        "#30=EXTRUDED_AREA_SOLID('x',#31,#21,1.);\n\
         #31=CURVE_BOUNDED_SURFACE('',#32,(#34),.F.);\n\
         #32=PLANE('',#33);\n\
         #33=AXIS2_PLACEMENT_3D('',#39,#21,#22);\n\
         #34=BOUNDARY_CURVE('',(#35,#36,#37,#38),.F.);\n\
         #35=COMPOSITE_CURVE_SEGMENT(.CONTINUOUS.,.T.,#50);\n\
         #36=COMPOSITE_CURVE_SEGMENT(.CONTINUOUS.,.T.,#51);\n\
         #37=COMPOSITE_CURVE_SEGMENT(.CONTINUOUS.,.T.,#52);\n\
         #38=COMPOSITE_CURVE_SEGMENT(.CONTINUOUS.,.T.,#53);\n\
         #39=CARTESIAN_POINT('',(0.,0.,0.));\n\
         #40=CARTESIAN_POINT('',(0.,0.,0.));\n\
         #41=CARTESIAN_POINT('',(2.,0.,0.));\n\
         #42=CARTESIAN_POINT('',(2.,2.,0.));\n\
         #43=CARTESIAN_POINT('',(0.,2.,0.));\n\
         #45=CARTESIAN_POINT('',(5.,0.,0.));\n\
         #60=VECTOR('',#22,1.);\n\
         #61=LINE('',#40,#60);\n\
         #50=TRIMMED_CURVE('',#61,(PARAMETER_VALUE(0.),#40),(PARAMETER_VALUE(2.),#45),.T.,.UNSPECIFIED.);\n\
         #62=VECTOR('',#23,1.);\n\
         #63=LINE('',#41,#62);\n\
         #51=TRIMMED_CURVE('',#63,(PARAMETER_VALUE(0.),#41),(PARAMETER_VALUE(2.),#42),.T.,.UNSPECIFIED.);\n\
         #24=DIRECTION('',(-1.,0.,0.));\n\
         #64=VECTOR('',#24,1.);\n\
         #65=LINE('',#42,#64);\n\
         #52=TRIMMED_CURVE('',#65,(PARAMETER_VALUE(0.),#42),(PARAMETER_VALUE(2.),#43),.T.,.UNSPECIFIED.);\n\
         #25=DIRECTION('',(0.,-1.,0.));\n\
         #66=VECTOR('',#25,1.);\n\
         #67=LINE('',#43,#66);\n\
         #53=TRIMMED_CURVE('',#67,(PARAMETER_VALUE(0.),#43),(PARAMETER_VALUE(2.),#40),.T.,.UNSPECIFIED.);\n",
    );
    assert_solid("parameter square", &ir, 4.0, 16.0, [1.0, 1.0, 0.5]);
}

#[test]
fn two_disjoint_extruded_squares_keep_both_outers() {
    let ir = decode(
        "#30",
        "#30=EXTRUDED_AREA_SOLID('x',#31,#21,1.);\n\
         #31=CURVE_BOUNDED_SURFACE('',#32,(#34,#60),.F.);\n\
         #32=PLANE('',#33);\n\
         #33=AXIS2_PLACEMENT_3D('',#39,#21,#22);\n\
         #34=BOUNDARY_CURVE('',(#35),.F.);\n\
         #35=COMPOSITE_CURVE_SEGMENT(.CONTINUOUS.,.T.,#50);\n\
         #39=CARTESIAN_POINT('',(0.,0.,0.));\n\
         #50=POLYLINE('',(#40,#41,#42,#43,#40));\n\
         #40=CARTESIAN_POINT('',(0.,0.,0.));\n\
         #41=CARTESIAN_POINT('',(2.,0.,0.));\n\
         #42=CARTESIAN_POINT('',(2.,2.,0.));\n\
         #43=CARTESIAN_POINT('',(0.,2.,0.));\n\
         #60=BOUNDARY_CURVE('',(#61),.F.);\n\
         #61=COMPOSITE_CURVE_SEGMENT(.CONTINUOUS.,.T.,#70);\n\
         #70=POLYLINE('',(#71,#72,#73,#74,#71));\n\
         #71=CARTESIAN_POINT('',(4.,0.,0.));\n\
         #72=CARTESIAN_POINT('',(6.,0.,0.));\n\
         #73=CARTESIAN_POINT('',(6.,2.,0.));\n\
         #74=CARTESIAN_POINT('',(4.,2.,0.));\n",
    );
    assert_solid("two squares", &ir, 8.0, 32.0, [3.0, 1.0, 0.5]);
}

#[test]
fn a_plant_orientation_without_a_point_stays_unplaced() {
    let decoded = decode_inline(
        &exchange(
            "#30,#40",
            "#30=BLOCK('block',#31,2.,3.,4.);\n\
             #31=AXIS2_PLACEMENT_3D('',#32,#21,#22);\n\
             #32=CARTESIAN_POINT('',(1.,0.,0.));\n\
             #40=AXIS2_PLACEMENT_3D('plant item orientation',$,#21,#23);\n",
        )
        .replace(
            "#20=CSG_SHAPE_REPRESENTATION",
            "#20=PLANT_CSG_SHAPE_REPRESENTATION",
        ),
    );
    assert_solid("unplaced block", decoded.ir(), 24.0, 52.0, [2.0, 1.5, 2.0]);
    assert!(
        decoded
            .report()
            .losses
            .iter()
            .any(|loss| { loss.code.to_string() == "step/csg.plant-orientation-unresolved" }),
        "losses: {:?}",
        decoded
            .report()
            .losses
            .iter()
            .map(|loss| loss.code.to_string())
            .collect::<Vec<_>>()
    );
}

#[test]
fn two_plant_representations_with_different_frames_place_nothing() {
    let decoded = decode_inline(
        &exchange(
            "#30,#40",
            "#30=BLOCK('block',#31,2.,3.,4.);\n\
             #31=AXIS2_PLACEMENT_3D('',#32,#21,#22);\n\
             #32=CARTESIAN_POINT('',(1.,0.,0.));\n\
             #41=CARTESIAN_POINT('plant item location',(10.,20.,30.));\n\
             #40=AXIS2_PLACEMENT_3D('plant item orientation',#41,#21,#23);\n\
             #141=CARTESIAN_POINT('other plant item location',(0.,0.,0.));\n\
             #140=AXIS2_PLACEMENT_3D('plant item orientation',#141,#21,#23);\n\
             #120=PLANT_CSG_SHAPE_REPRESENTATION('',(#30,#140),#15);\n",
        )
        .replace(
            "#20=CSG_SHAPE_REPRESENTATION",
            "#20=PLANT_CSG_SHAPE_REPRESENTATION",
        ),
    );
    assert_solid("unplaced block", decoded.ir(), 24.0, 52.0, [2.0, 1.5, 2.0]);
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| { loss.code == StepLossCode::CsgPlantOrientationAmbiguous.kind() }));
}

#[test]
fn a_piping_component_definition_scopes_its_feature() {
    let decoded = decode_inline(
        &exchange(
            "#30",
            "#30=SPHERE('sphere',2.,#32);\n\
             #32=CARTESIAN_POINT('',(0.,0.,0.));\n",
        )
        .replace(
            "#6=PRODUCT_DEFINITION('design','',#4,#5);",
            "#6=PIPING_COMPONENT_DEFINITION('design','',#4,#5);",
        ),
    );
    let ir = decoded.ir();
    let [definition] = ir.model.product_definitions.as_slice() else {
        panic!("one product definition");
    };
    assert_eq!(definition.bodies, vec![ir.geometry.bodies[0].id.clone()]);
    let [scope] = ir.design.scopes.as_slice() else {
        panic!("one scope");
    };
    assert_eq!(scope.definition, definition.id);
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == StepLossCode::CsgDesignUnscoped.kind()));
}
