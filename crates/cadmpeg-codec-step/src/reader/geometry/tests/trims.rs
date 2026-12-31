// SPDX-License-Identifier: Apache-2.0
//! STEP geometry, pcurve, NURBS, unit, replica, and trim tests.

#![allow(clippy::default_trait_access)]

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::eval::{model_surface_partials_by_id, model_surface_point_by_id};
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::ParameterInterval;

use crate::loss::StepLossCode;
use crate::test_support::assert_valid;
use crate::test_support::exchange::decode_inline;
use crate::test_support::exchange::{decode_source, written_step};
use crate::test_support::has_loss;
use crate::StepSchema;

#[test]
fn rectangular_trimmed_surface_preserves_basis_ranges_and_senses() {
    let source = "#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));\
#2=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1)) REPRESENTATION_CONTEXT('model','3D'));\
#3=CARTESIAN_POINT('',(0.,0.,0.));\
#4=DIRECTION('',(0.,0.,1.));\
#5=DIRECTION('',(1.,0.,0.));\
#6=AXIS2_PLACEMENT_3D('',#3,#4,#5);\
#7=PLANE('',#6);\
#8=RECTANGULAR_TRIMMED_SURFACE('trim',#7,3.,1.,4.,2.,.F.,.F.);\
#9=GEOMETRIC_SET('',(#8));\
#10=GEOMETRICALLY_BOUNDED_SURFACE_SHAPE_REPRESENTATION('',(#9),#2);";
    let decoded = decode_inline(source);
    let trimmed = decoded
        .ir()
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id.as_str() == "step:data:surface#8")
        .expect("trimmed surface carrier");
    assert!(matches!(
        trimmed.geometry.solved(),
        Some(SolvedSurfaceGeometry::Plane(_))
    ));
    let procedural = decoded
        .ir()
        .geometry
        .procedural_surfaces
        .iter()
        .find(|surface| {
            decoded
                .ir()
                .geometry
                .procedural_surface_owner(&surface.id)
                .map(SurfaceId::as_str)
                == Some("step:data:surface#8")
        })
        .expect("trimmed surface construction");
    assert!(match procedural.definition() {
        cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Subset(
            matched_payload,
        ) =>
            matches!((matched_payload.support(), &matched_payload.parameter_ranges().map(cadmpeg_ir::scalar::DirectedParameterRange::endpoints), matched_payload.u_sense(), matched_payload.v_sense(),), (support, [[3.0, 1.0], [4.0, 2.0]], Some(false), Some(false),) if support.as_str() == "step:data:surface#7"),
        _ => false,
    });
    let index = ModelIndex::build(decoded.ir());
    let trimmed_id = SurfaceId::mint("step:data:surface#8").expect("identity grammar");
    assert_eq!(
        model_surface_point_by_id(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &index,
            &trimmed_id,
            0.0,
            0.0
        )
        .map(cadmpeg_ir::scalar::FinitePoint3::get),
        Ok(Point3::new(3.0, 4.0, 0.0))
    );
    assert_eq!(
        model_surface_point_by_id(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &index,
            &trimmed_id,
            2.0,
            2.0
        )
        .map(cadmpeg_ir::scalar::FinitePoint3::get),
        Ok(Point3::new(1.0, 2.0, 0.0))
    );
    let partials = model_surface_partials_by_id(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        &index,
        &trimmed_id,
        1.0,
        1.0,
    )
    .expect("trimmed surface partials");
    assert_eq!(partials.du, Vector3::new(-1.0, 0.0, 0.0));
    assert_eq!(partials.dv, Vector3::new(0.0, -1.0, 0.0));

    let (text, report) = written_step(decoded.ir(), StepSchema::Ap214);
    assert!(text.contains("RECTANGULAR_TRIMMED_SURFACE"));
    assert!(!report.losses.iter().any(|loss| {
        loss.message
            .contains("procedural surface definition(s) and")
    }));

    let round_trip = decode_source(text);
    let round_trip = round_trip
        .ir()
        .geometry
        .procedural_surfaces
        .iter()
        .find(|surface| match surface.definition() {
            cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Subset(
                matched_payload,
            ) => matches!(
                (
                    &matched_payload
                        .parameter_ranges()
                        .map(cadmpeg_ir::scalar::DirectedParameterRange::endpoints),
                    matched_payload.u_sense(),
                    matched_payload.v_sense(),
                ),
                ([[3.0, 1.0], [4.0, 2.0]], Some(false), Some(false),)
            ),
            _ => false,
        })
        .expect("round-trip trimmed surface construction");
    assert!(match round_trip.definition() {
        cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Subset(
            matched_payload,
        ) => matches!(
            (
                &matched_payload
                    .parameter_ranges()
                    .map(cadmpeg_ir::scalar::DirectedParameterRange::endpoints),
                matched_payload.u_sense(),
                matched_payload.v_sense(),
            ),
            ([[3.0, 1.0], [4.0, 2.0]], Some(false), Some(false),)
        ),
        _ => false,
    });
}

#[test]
fn rectangular_trimmed_surface_unwraps_cyclic_basis_parameters() {
    let source = "#1=CARTESIAN_POINT('',(0.,0.,0.));
#2=DIRECTION('',(0.,0.,1.));
#3=DIRECTION('',(1.,0.,0.));
#4=AXIS2_PLACEMENT_3D('',#1,#2,#3);
#5=CYLINDRICAL_SURFACE('',#4,2.);
#6=RECTANGULAR_TRIMMED_SURFACE('trim',#5,5.5,.5,1.,3.,.T.,.T.);
#7=GEOMETRIC_SET('',(#6));
#8=GEOMETRICALLY_BOUNDED_SURFACE_SHAPE_REPRESENTATION('',(#7),#9);
#9=(GEOMETRIC_REPRESENTATION_CONTEXT(3)REPRESENTATION_CONTEXT('',''));";
    let decoded = decode_inline(source);
    let construction = decoded
        .ir()
        .geometry
        .procedural_surfaces
        .iter()
        .find(|surface| {
            decoded
                .ir()
                .geometry
                .procedural_surface_owner(&surface.id)
                .map(SurfaceId::as_str)
                == Some("step:data:surface#6")
        })
        .expect("cyclic trimmed surface construction");
    let cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Subset(
        definition_payload_0,
    ) = construction.definition()
    else {
        panic!(
            "unexpected cyclic trimmed definition: {:?}",
            construction.definition()
        );
    };
    let parameter_ranges = definition_payload_0
        .parameter_ranges()
        .map(cadmpeg_ir::scalar::DirectedParameterRange::endpoints);
    let Some(true) = definition_payload_0.u_sense() else {
        panic!(
            "unexpected cyclic trimmed definition: {:?}",
            construction.definition()
        );
    };
    let Some(true) = definition_payload_0.v_sense() else {
        panic!(
            "unexpected cyclic trimmed definition: {:?}",
            construction.definition()
        );
    };
    assert!((parameter_ranges[0][0] - 5.5).abs() < 1.0e-12);
    assert!((parameter_ranges[0][1] - (0.5 + std::f64::consts::TAU)).abs() < 1.0e-12);
    let index = ModelIndex::build(decoded.ir());
    let point = model_surface_point_by_id(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        &index,
        &SurfaceId::mint("step:data:surface#6").expect("identity grammar"),
        parameter_ranges[0][1] - parameter_ranges[0][0],
        1.0,
    )
    .expect("cyclic trimmed endpoint");
    assert!((point.x - 2.0 * 0.5_f64.cos()).abs() < 1.0e-12);
    assert!((point.y - 2.0 * 0.5_f64.sin()).abs() < 1.0e-12);
    assert!((point.z - 2.0).abs() < 1.0e-12);
}

#[test]
fn rectangular_trimmed_surface_shifts_a_wide_finite_nurbs_seam() {
    let max = f64::MAX;
    let half = max * 0.5;
    let source = format!(
        "#1=CARTESIAN_POINT('',(0.,0.,0.));\n\
#2=CARTESIAN_POINT('',(0.,1.,0.));\n\
#3=CARTESIAN_POINT('',(1.,0.,0.));\n\
#4=CARTESIAN_POINT('',(1.,1.,0.));\n\
#5=B_SPLINE_SURFACE_WITH_KNOTS('',1,1,((#1,#2),(#3,#4)),.UNSPECIFIED.,.T.,.F.,.F.,(2,2),(2,2),(-{max},{max}),(0.,1.),.UNSPECIFIED.);\n\
#6=RECTANGULAR_TRIMMED_SURFACE('wide',#5,{half},-{max},0.,1.,.T.,.T.);\n\
#7=GEOMETRIC_SET('',(#6));\n\
#8=GEOMETRICALLY_BOUNDED_SURFACE_SHAPE_REPRESENTATION('',(#7),#9);\n\
#9=(GEOMETRIC_REPRESENTATION_CONTEXT(3)REPRESENTATION_CONTEXT('',''));",
        max = format_args!("{max:e}"),
        half = format_args!("{half:e}")
    );
    let decoded = decode_inline(&source);
    let construction = decoded
        .ir()
        .geometry
        .procedural_surfaces
        .iter()
        .find(|surface| {
            decoded
                .ir()
                .geometry
                .procedural_surface_owner(&surface.id)
                .map(SurfaceId::as_str)
                == Some("step:data:surface#6")
        })
        .expect("wide trimmed surface construction");
    let cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Subset(payload) =
        construction.definition()
    else {
        panic!("wide trim is not a subset surface");
    };
    assert_eq!(
        payload
            .parameter_ranges()
            .map(cadmpeg_ir::scalar::DirectedParameterRange::endpoints),
        [[half, max], [0.0, 1.0]]
    );
}

#[test]
fn rectangular_trimmed_surface_unwraps_both_periodic_directions_and_senses() {
    let decoded = decode_source(include_bytes!("data/pc05_periodic_trim.p21"));

    let expected = [
        (
            "step:data:surface#8",
            [[5.5, 0.5 + std::f64::consts::TAU], [0.5, 4.5]],
            true,
            true,
        ),
        (
            "step:data:surface#9",
            [
                [5.5, 0.5 + std::f64::consts::TAU],
                [0.5 + std::f64::consts::TAU, 4.5],
            ],
            true,
            false,
        ),
        (
            "step:data:surface#10",
            [
                [0.5 + std::f64::consts::TAU, 5.5],
                [5.5, 0.5 + std::f64::consts::TAU],
            ],
            false,
            true,
        ),
        (
            "step:data:surface#11",
            [[4.5, 0.5], [4.5, 0.5]],
            false,
            false,
        ),
    ];
    for (surface_id, expected_ranges, expected_u_sense, expected_v_sense) in expected {
        let construction = decoded
            .ir()
            .geometry
            .procedural_surfaces
            .iter()
            .find(|surface| {
                decoded
                    .ir()
                    .geometry
                    .procedural_surface_owner(&surface.id)
                    .map(SurfaceId::as_str)
                    == Some(surface_id)
            })
            .expect("periodic trimmed surface construction");
        assert!(match construction.definition() {
            cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Subset(
                matched_payload,
            ) =>
                matches!((&matched_payload.parameter_ranges().map(cadmpeg_ir::scalar::DirectedParameterRange::endpoints), matched_payload.u_sense(), matched_payload.v_sense(),), (parameter_ranges, Some(u_sense), Some(v_sense),) if parameter_ranges
                .iter()
                .flatten()
                .zip(expected_ranges.iter().flatten())
                .all(|(actual, expected)| (actual - expected).abs() < 1.0e-12)
                && *u_sense == expected_u_sense
                && *v_sense == expected_v_sense),
            _ => false,
        });
    }

    assert_valid(decoded.ir());
}

#[test]
fn rectangular_trimmed_surface_keeps_topology_pcurves_in_local_uv_space() {
    let source = include_str!("../../../../tests/fixtures/ap214_sheet.p21").replace(
        "#28=PLANE('',#27);",
        "#58=PLANE('',#27);\n#28=RECTANGULAR_TRIMMED_SURFACE('',#58,0.,10.,0.,10.,.T.,.T.);",
    );
    let decoded = decode_source(source);
    let face = decoded.ir().geometry.faces.first().expect("trimmed face");
    assert_eq!(face.surface.as_str(), "step:data:surface#28");
    let construction = decoded
        .ir()
        .geometry
        .procedural_surfaces
        .iter()
        .find(|surface| {
            decoded.ir().geometry.procedural_surface_owner(&surface.id) == Some(&face.surface)
        })
        .expect("trimmed face construction");
    assert!(match construction.definition() {
        cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Subset(
            matched_payload,
        ) =>
            matches!((matched_payload.support(), &matched_payload.parameter_ranges().map(cadmpeg_ir::scalar::DirectedParameterRange::endpoints), matched_payload.u_sense(), matched_payload.v_sense(),), (support, [[0.0, 10.0], [0.0, 10.0]], Some(true), Some(true),) if support.as_str() == "step:data:surface#58"),
        _ => false,
    });
    assert_valid(decoded.ir());
}

#[test]
fn catia_cartesian_trim_points_resolve_on_nurbs_curve() {
    let result = decode_inline(
        "#1=CARTESIAN_POINT('',(0.,0.,0.));
#2=CARTESIAN_POINT('',(1.,1.,0.));
#3=CARTESIAN_POINT('',(2.,0.,0.));
#4=B_SPLINE_CURVE_WITH_KNOTS('',2,(#1,#2,#3),.UNSPECIFIED.,.U.,.U.,(3,3),(0.,2.),.UNSPECIFIED.);
#5=TRIMMED_CURVE('',#4,(#1),(#3),.T.,.CARTESIAN.);
#6=COMPOSITE_CURVE_SEGMENT(.DISCONTINUOUS.,.T.,#5);
#7=COMPOSITE_CURVE('',(#6),.U.);
#8=GEOMETRIC_SET('NONE',(#7));
#9=GEOMETRICALLY_BOUNDED_SURFACE_SHAPE_REPRESENTATION('',(#8),#10);
#10=(GEOMETRIC_REPRESENTATION_CONTEXT(3)REPRESENTATION_CONTEXT('',''));",
    );

    assert_eq!(result.ir().geometry.curves.len(), 3);
    assert_eq!(result.ir().geometry.procedural_curves.len(), 1);
    assert!(has_loss(
        &result.report().losses,
        StepLossCode::DecodeWarning.kind(),
        &["UNKNOWN periodicity", "#4"]
    ));
    assert_valid(result.ir());
}

#[test]
fn line_numeric_trim_uses_vector_magnitude_and_length_unit() {
    let result = decode_inline(
        "#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));
#2=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1)) REPRESENTATION_CONTEXT('model','3D'));
#10=CARTESIAN_POINT('',(0.,0.,0.));
#11=CARTESIAN_POINT('',(2.,0.,0.));
#12=DIRECTION('',(1.,0.,0.));
#13=VECTOR('',#12,2.);
#14=LINE('',#10,#13);
#15=TRIMMED_CURVE('',#14,(#11),(PARAMETER_VALUE(1.)),.T.,.UNSPECIFIED.);
#16=GEOMETRIC_CURVE_SET('',(#15));
#17=SHAPE_REPRESENTATION('',(#16),#2);",
    );
    assert!(result
        .ir()
        .geometry
        .procedural_curves
        .iter()
        .any(|curve| match curve.definition() { cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Subset(matched_payload) => matches!((&matched_payload.parameter_range().endpoints(),), ([start, end],) if (start - 2.0).abs() < 1.0e-12 && (end - 2.0).abs() < 1.0e-12), _ => false }));
}

#[track_caller]
fn decode_trimmed_circle(records: &str) -> DecodeResult {
    decode_inline(&format!(
        "#20=CARTESIAN_POINT('',(0.,0.,0.));
#21=DIRECTION('',(0.,0.,1.));
#22=DIRECTION('',(1.,0.,0.));
#23=AXIS2_PLACEMENT_3D('',#20,#21,#22);
#24=CIRCLE('',#23,1.);
{records}
#41=GEOMETRIC_CURVE_SET('',(#40));
#42=SHAPE_REPRESENTATION('',(#41),$);"
    ))
}

#[track_caller]
fn trimmed_curve_range(result: &DecodeResult) -> ParameterInterval {
    result
        .ir()
        .geometry
        .procedural_curves
        .iter()
        .find_map(|curve| match curve.definition() {
            ProceduralCurveDefinition::Subset(subset)
                if curve.id.as_str() == "step:construction:trimmed_curve#40" =>
            {
                Some(*subset.parameter_range())
            }
            _ => None,
        })
        .expect("trimmed curve #40")
}

#[test]
fn trimmed_curve_prefers_the_parameter_value_under_parameter_master() {
    let result = decode_trimmed_circle(
        "#30=CARTESIAN_POINT('',(1.,0.,0.));
#31=CARTESIAN_POINT('',(0.,-1.,0.));
#40=TRIMMED_CURVE('',#24,(#30,PARAMETER_VALUE(0.)), (#31,PARAMETER_VALUE(4.712388980)),.T.,.PARAMETER.);",
    );
    let parameter_range = trimmed_curve_range(&result);
    assert_eq!(parameter_range.endpoints()[0], 0.0);
    assert!((parameter_range.endpoints()[1] - 3.0 * std::f64::consts::PI / 2.0).abs() < 1.0e-9);
    assert!(result.report().losses.iter().all(|loss| {
        !loss
            .message
            .contains("fell back to a Cartesian trim selector")
    }));
}

#[test]
fn trimmed_curve_prefers_the_point_under_cartesian_master() {
    let result = decode_trimmed_circle(
        "#30=CARTESIAN_POINT('',(1.,0.,0.));
#31=CARTESIAN_POINT('',(0.,-1.,0.));
#40=TRIMMED_CURVE('',#24,(#30,PARAMETER_VALUE(0.)), (#31,PARAMETER_VALUE(4.712388980)),.T.,.CARTESIAN.);",
    );
    let parameter_range = trimmed_curve_range(&result);
    assert_eq!(parameter_range.endpoints()[0], 0.0);
    assert!((parameter_range.endpoints()[1] - 3.0 * std::f64::consts::PI / 2.0).abs() < 1.0e-12);
    assert!(result.report().losses.iter().all(|loss| {
        !loss
            .message
            .contains("fell back to a parameter trim selector")
    }));
    assert_valid(result.ir());
}

#[test]
fn trimmed_curve_opposed_sense_retains_the_periodic_branch() {
    let result = decode_trimmed_circle(
        "#40=TRIMMED_CURVE('',#24,(PARAMETER_VALUE(0.)),(PARAMETER_VALUE(1.5707963267948966)),.F.,.PARAMETER.);",
    );
    let parameter_range = trimmed_curve_range(&result);
    assert!((parameter_range.endpoints()[0] - std::f64::consts::FRAC_PI_2).abs() < 1.0e-12);
    assert!((parameter_range.endpoints()[1] - std::f64::consts::TAU).abs() < 1.0e-12);
    assert!(result.ir().geometry.procedural_curves.iter().any(|curve| {
        match curve.definition() { cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Subset(matched_payload) => matches!((matched_payload.sense(),), (sense,) if curve.id.as_str() == "step:construction:trimmed_curve#40" && !sense), _ => false }
    }));
    let text = written_step(result.ir(), StepSchema::Ap214).0;
    assert!(text.contains(".F.,.PARAMETER."));
    assert_valid(result.ir());
}

#[test]
fn trimmed_curve_forward_sense_wraps_a_closed_basis() {
    let result = decode_trimmed_circle(
        "#40=TRIMMED_CURVE('',#24,(PARAMETER_VALUE(5.)),(PARAMETER_VALUE(1.)),.T.,.PARAMETER.);",
    );
    let parameter_range = trimmed_curve_range(&result);
    assert!((parameter_range.endpoints()[0] - 5.0).abs() < 1.0e-12);
    assert!((parameter_range.endpoints()[1] - (1.0 + std::f64::consts::TAU)).abs() < 1.0e-12);
    assert_valid(result.ir());
}

#[test]
fn trimmed_curve_reports_a_fallback_when_the_preferred_form_is_absent() {
    let result = decode_trimmed_circle(
        "#30=CARTESIAN_POINT('',(1.,0.,0.));
#31=CARTESIAN_POINT('',(0.,-1.,0.));
#40=TRIMMED_CURVE('',#24,(#30), (#31,PARAMETER_VALUE(4.712388980)),.T.,.PARAMETER.);",
    );
    assert_eq!(
        result
            .report()
            .losses
            .iter()
            .filter(|loss| {
                loss.code == StepLossCode::DecodeWarning.kind()
                    && loss.message.contains("TRIMMED_CURVE #40")
                    && loss.message.contains("Cartesian trim selector")
            })
            .count(),
        1
    );
}

#[test]
fn a_trimmed_curve_without_a_master_representation_uses_the_selectors_it_has() {
    let result = decode_trimmed_circle(
        "#31=CARTESIAN_POINT('',(0.,1.,0.));
#40=TRIMMED_CURVE('',#24,(PARAMETER_VALUE(0.)),(#31),.T.,$);",
    );
    let [start, end] = trimmed_curve_range(&result).endpoints();
    assert!(start.abs() < 1.0e-12);
    assert!((end - std::f64::consts::FRAC_PI_2).abs() < 1.0e-12);
    assert!(has_loss(
        &result.report().losses,
        StepLossCode::TrimSelectorAssumed.kind(),
        &[]
    ));
    assert_valid(result.ir());
}

#[test]
fn a_preferred_selector_that_gives_no_parameter_leaves_the_other() {
    let result = decode_trimmed_circle(
        "#40=TRIMMED_CURVE('',#24,(#21,PARAMETER_VALUE(0.)),(#21,PARAMETER_VALUE(1.)),.T.,.CARTESIAN.);",
    );
    let [start, end] = trimmed_curve_range(&result).endpoints();
    assert!(start.abs() < 1.0e-12);
    assert!((end - 1.0).abs() < 1.0e-12);
    assert!(has_loss(
        &result.report().losses,
        StepLossCode::TrimSelectorAssumed.kind(),
        &[]
    ));
}

#[test]
fn a_trimmed_surface_whose_construction_fails_is_one_unknown_carrier() {
    let source = "#1=CARTESIAN_POINT('',(0.,0.,0.));
#2=DIRECTION('',(0.,0.,1.));
#3=DIRECTION('',(1.,0.,0.));
#4=AXIS2_PLACEMENT_3D('',#1,#2,#3);
#5=CYLINDRICAL_SURFACE('',#4,2.);
#6=RECTANGULAR_TRIMMED_SURFACE('trim',#5,6.283185307179586,0.,1.,3.,.T.,.T.);
#7=GEOMETRIC_SET('',(#6));
#8=GEOMETRICALLY_BOUNDED_SURFACE_SHAPE_REPRESENTATION('',(#7),#9);
#9=(GEOMETRIC_REPRESENTATION_CONTEXT(3)REPRESENTATION_CONTEXT('',''));";
    let decoded = decode_inline(source);
    let carriers: Vec<_> = decoded
        .ir()
        .geometry
        .surfaces
        .iter()
        .filter(|surface| surface.id.as_str() == "step:data:surface#6")
        .collect();
    assert_eq!(carriers.len(), 1, "{carriers:?}");
    assert!(
        matches!(
            carriers[0].geometry,
            cadmpeg_ir::geometry::SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. })
        ),
        "{:?}",
        carriers[0].geometry
    );
    assert!(decoded
        .report()
        .losses
        .iter()
        .all(|loss| loss.code != cadmpeg_ir::unknown::part::record_unreadable_kind()));
}

#[test]
fn off_curve_cartesian_trim_on_analytic_curves_is_rejected_or_reported() {
    let source = "#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));
#2=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1)) REPRESENTATION_CONTEXT('model','3D'));
#3=CARTESIAN_POINT('',(0.,0.,0.));
#4=DIRECTION('',(0.,0.,1.));
#5=DIRECTION('',(1.,0.,0.));
#6=AXIS2_PLACEMENT_3D('',#3,#4,#5);
#7=CIRCLE('',#6,5.);
#8=CARTESIAN_POINT('',(5.,0.,0.));
#9=CARTESIAN_POINT('',(0.,15.,0.));
#10=TRIMMED_CURVE('',#7,(#8),(#9),.T.,.CARTESIAN.);
#11=LINE('',#3,#12);
#12=VECTOR('',#5,1.);
#13=CARTESIAN_POINT('',(1.,0.,0.));
#14=CARTESIAN_POINT('',(2.,10.,0.));
#15=TRIMMED_CURVE('',#11,(#13),(#14),.T.,.CARTESIAN.);
#16=ELLIPSE('',#6,6.,3.);
#17=CARTESIAN_POINT('',(6.,0.,0.));
#18=CARTESIAN_POINT('',(0.,13.,0.));
#19=TRIMMED_CURVE('',#16,(#17),(#18),.T.,.CARTESIAN.);
#20=GEOMETRIC_CURVE_SET('',(#10,#15,#19));
#21=SHAPE_REPRESENTATION('',(#20),#2);";
    let decoded = decode_inline(source);
    for id in [10, 15, 19] {
        let kept = decoded
            .ir()
            .geometry
            .curves
            .iter()
            .any(|curve| curve.id.as_str() == format!("step:data:curve#{id}"));
        let warned = decoded
            .report()
            .losses
            .iter()
            .any(|loss| loss.message.contains(&format!("TRIMMED_CURVE #{id}")));
        assert!(
            !kept || warned,
            "TRIMMED_CURVE #{id} silently accepted an off-curve Cartesian trim point with no loss"
        );
    }
}
