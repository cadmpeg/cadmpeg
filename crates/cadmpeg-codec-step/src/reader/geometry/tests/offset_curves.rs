// SPDX-License-Identifier: Apache-2.0
//! `OFFSET_CURVE_3D`: where the curve lies, and what reads its parameter.

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::eval::{admission::EvaluationAdmission, model_curve_point_by_id};
use cadmpeg_ir::ids::CurveId;
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::Point3;

use crate::test_support::assert_valid;
use crate::test_support::exchange::{decode_inline, decode_source};

const EPS: f64 = 1.0e-12;
const DISTANCE: f64 = 0.5;

/// A line, a circle, an ellipse and a parabolic spline (#10 to #13), each
/// offset by [`DISTANCE`] about Z (#20 to #23), then `extra`.
fn offsets(extra: &str) -> DecodeResult {
    decode_inline(&format!(
        "#1=CARTESIAN_POINT('',(1.,2.,3.));
#2=DIRECTION('',(0.,0.,1.));
#3=DIRECTION('',(1.,0.,0.));
#4=AXIS2_PLACEMENT_3D('',#1,#2,#3);
#5=VECTOR('',#3,1.);
#6=CARTESIAN_POINT('',(0.,0.,0.));
#7=CARTESIAN_POINT('',(1.,0.,0.));
#8=CARTESIAN_POINT('',(2.,2.,0.));
#10=LINE('',#1,#5);
#11=CIRCLE('',#4,4.);
#12=ELLIPSE('',#4,6.,2.);
#13=B_SPLINE_CURVE_WITH_KNOTS('',2,(#6,#7,#8),.UNSPECIFIED.,.F.,.F.,(3,3),(0.,1.),.UNSPECIFIED.);
#20=OFFSET_CURVE_3D('',#10,{DISTANCE:?},.F.,#2);
#21=OFFSET_CURVE_3D('',#11,{DISTANCE:?},.F.,#2);
#22=OFFSET_CURVE_3D('',#12,{DISTANCE:?},.F.,#2);
#23=OFFSET_CURVE_3D('',#13,{DISTANCE:?},.F.,#2);
#40=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));
#41=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));
#42=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#40,#41)) REPRESENTATION_CONTEXT('',''));
{extra}"
    ))
}

fn assert_point(decoded: &DecodeResult, curve: u64, parameter: f64, expected: Point3) {
    let actual = model_curve_point_by_id(
        EvaluationAdmission::Standard,
        &ModelIndex::build(decoded.ir()),
        &CurveId::mint(format!("step:data:curve#{curve}")).unwrap(),
        parameter,
    )
    .unwrap_or_else(|failure| panic!("curve #{curve} at {parameter}: {failure:?}"))
    .get();
    assert!(
        actual.distance(expected) < EPS,
        "curve #{curve} at {parameter}: {actual:?} is not {expected:?}"
    );
}

/// The point [`DISTANCE`] to the left of `tangent` at `[x, y]`.
fn beside([x, y]: [f64; 2], tangent: [f64; 2], z: f64) -> Point3 {
    let scale = DISTANCE / tangent[0].hypot(tangent[1]);
    Point3::new(x - tangent[1] * scale, y + tangent[0] * scale, z)
}

/// The offset of the parabolic spline (2t, 2t²).
fn beside_spline(t: f64, z: f64) -> Point3 {
    beside([2.0 * t, 2.0 * t * t], [1.0, 2.0 * t], z)
}

#[test]
fn an_offset_curve_lies_beside_its_basis_curve() {
    let decoded = offsets(
        "#30=GEOMETRIC_SET('',(#20,#21,#22,#23));
#31=SHAPE_REPRESENTATION('',(#30),#42);",
    );
    for t in [0.0_f64, 0.3, 0.8] {
        let (sin, cos) = t.sin_cos();
        assert_point(&decoded, 20, t, beside([1.0 + t, 2.0], [1.0, 0.0], 3.0));
        assert_point(
            &decoded,
            21,
            t,
            beside([1.0 + 4.0 * cos, 2.0 + 4.0 * sin], [-sin, cos], 3.0),
        );
        assert_point(
            &decoded,
            22,
            t,
            beside(
                [1.0 + 6.0 * cos, 2.0 + 2.0 * sin],
                [-6.0 * sin, 2.0 * cos],
                3.0,
            ),
        );
        assert_point(&decoded, 23, t, beside_spline(t, 0.0));
    }
    assert_valid(decoded.ir());
}

#[test]
fn trims_and_replicas_of_an_offset_curve_follow_it() {
    let decoded = offsets(
        "#24=CARTESIAN_POINT('',(4.5,2.,3.));
#25=CARTESIAN_POINT('',(1.,5.5,3.));
#26=TRIMMED_CURVE('',#21,(#24),(#25),.T.,.CARTESIAN.);
#27=TRIMMED_CURVE('',#23,(PARAMETER_VALUE(0.25)),(PARAMETER_VALUE(0.75)),.T.,.PARAMETER.);
#28=CARTESIAN_POINT('',(0.,0.,5.));
#29=CARTESIAN_TRANSFORMATION_OPERATOR_3D('',$,$,#28,1.,$);
#30=CURVE_REPLICA('',#23,#29);
#31=TRIMMED_CURVE('',#30,(PARAMETER_VALUE(0.75)),(PARAMETER_VALUE(0.25)),.F.,.PARAMETER.);
#32=GEOMETRIC_SET('',(#26,#27,#30,#31));
#33=SHAPE_REPRESENTATION('',(#32),#42);",
    );
    assert_point(&decoded, 26, 0.0, Point3::new(4.5, 2.0, 3.0));
    assert_point(
        &decoded,
        26,
        std::f64::consts::FRAC_PI_2,
        Point3::new(1.0, 5.5, 3.0),
    );
    assert_point(&decoded, 27, 0.25, beside_spline(0.5, 0.0));
    assert_point(&decoded, 30, 0.5, beside_spline(0.5, 5.0));
    assert_point(&decoded, 31, 0.125, beside_spline(0.625, 5.0));
    assert!(
        decoded.report().losses.is_empty(),
        "{:?}",
        decoded.report().losses
    );
    assert_valid(decoded.ir());
}

#[test]
fn an_edge_on_an_offset_line_takes_its_range_from_its_vertices() {
    let decoded = decode_source(
        include_str!("../../../../tests/fixtures/ap214_sheet.p21").replace(
            "#16=LINE('',#3,#13);",
            "#16=OFFSET_CURVE_3D('',#70,-2.,.F.,#9);
#70=LINE('',#71,#13);
#71=CARTESIAN_POINT('',(0.,2.,0.));",
        ),
    );
    let edge = decoded
        .ir()
        .geometry
        .edges
        .iter()
        .find(|edge| edge.id.as_str().ends_with("edge#19"))
        .expect("edge on the offset line");
    let [start, end] = edge.param_range().expect("range of the edge").get();
    assert!(start.abs() < EPS && (end - 10.0).abs() < EPS);
    assert_valid(decoded.ir());
}
