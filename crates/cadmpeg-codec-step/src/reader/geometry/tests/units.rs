// SPDX-License-Identifier: Apache-2.0
//! STEP geometry, pcurve, NURBS, unit, replica, and trim tests.

#![allow(clippy::default_trait_access)]

use cadmpeg_core::serde_erase::json;

use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::scalar::PositiveReal;

use crate::loss::StepLossCode;
use crate::test_support::exchange::decode_source;
use crate::test_support::reports_loss;

const EPS_LINEAR_UNCERTAINTY: f64 = 1.0e-12;
const DECLARED_CONTEXT_UNCERTAINTY_MM: f64 = 1.0e-7;

fn assert_ambiguous_length_uncertainty(
    losses: &[cadmpeg_ir::report::loss::LossNote],
    values: &[f64],
    default_linear: f64,
) {
    let ambiguous = losses
        .iter()
        .filter(|loss| loss.code == StepLossCode::UncertaintyLengthAmbiguous.kind())
        .collect::<Vec<_>>();
    assert_eq!(ambiguous.len(), 1, "{losses:#?}");
    assert_eq!(ambiguous[0].severity, cadmpeg_ir::report::Severity::Warning);
    let listed = values
        .iter()
        .map(|value| format!("{value:?}"))
        .collect::<Vec<_>>()
        .join(", ");
    assert!(
        ambiguous[0]
            .message
            .contains(&format!("values in millimetres ({listed})")),
        "{}",
        ambiguous[0].message
    );
    assert!(
        ambiguous[0]
            .message
            .contains(&format!("keeps the default {default_linear:?}")),
        "{}",
        ambiguous[0].message
    );
}

const EPS_CONE_ANGLE: f64 = 1.0e-12;

#[test]
fn unresolvable_length_unit_reports_an_error_loss() {
    let source = b"ISO-10303-21;HEADER;FILE_DESCRIPTION(('unresolvable length unit'),'2;1');FILE_NAME('unit','',(''),(''),'','','');FILE_SCHEMA(('AP242'));ENDSEC;DATA;#1=(LENGTH_UNIT() NAMED_UNIT(*));#2=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));#3=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#2)) REPRESENTATION_CONTEXT('model','3D'));#4=CARTESIAN_POINT('',(1.,2.,3.));#5=SHAPE_REPRESENTATION('',(#4),#3);ENDSEC;END-ISO-10303-21;";
    let result = decode_source(source);
    let loss = result
        .report()
        .losses
        .iter()
        .find(|loss| {
            loss.message
                .starts_with("the document length unit did not resolve")
        })
        .expect("unresolved length unit loss");
    assert_eq!(loss.code, StepLossCode::DocumentLengthUnitUnresolved.kind());
    assert_eq!(loss.severity, cadmpeg_ir::report::Severity::Error);
    assert_eq!(
        loss.message,
        "the document length unit did not resolve; coordinates are unscaled and reported as millimetres"
    );
}

fn assert_unscoped_cadir_fallback_point(
    first_length_unit: u64,
    second_length_unit: u64,
    expected_x: f64,
    expect_unresolved_loss: bool,
) {
    let source = format!(
        "ISO-10303-21;HEADER;FILE_DESCRIPTION(('document fallback units'),'2;1');FILE_NAME('document-fallback-units','2026-08-15T00:00:00',('cadmpeg'),('cadmpeg'),'cadmpeg-step','','');FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF'));ENDSEC;DATA;#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));#2=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#1);#3=(CONVERSION_BASED_UNIT('inch',#2) LENGTH_UNIT() NAMED_UNIT(*));#4=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));#5=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#{first_length_unit},#4)) REPRESENTATION_CONTEXT('first','3D'));#6=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#{second_length_unit},#4)) REPRESENTATION_CONTEXT('second','3D'));#7=CARTESIAN_POINT('unscoped',(1.,0.,0.));#8=REPRESENTATION_CONTEXT('unscoped','3D');#9=SHAPE_REPRESENTATION('unscoped',(#7),#8);ENDSEC;END-ISO-10303-21;"
    );
    let result = decode_source(source.as_bytes());
    let point = result
        .ir()
        .geometry
        .points
        .iter()
        .find(|point| point.id.as_str() == "step:data:point#7")
        .expect("unscoped document point");
    assert_eq!(point.position().get().x, expected_x);
    assert_eq!(
        result
            .report()
            .losses
            .iter()
            .any(|loss| { loss.code == StepLossCode::DocumentLengthUnitUnresolved.kind() }),
        expect_unresolved_loss
    );
}

#[test]
fn conflicting_cadir_fallback_units_are_order_independent() {
    assert_unscoped_cadir_fallback_point(1, 3, 1.0, true);
    assert_unscoped_cadir_fallback_point(3, 1, 1.0, true);
}

#[test]
fn equivalent_context_units_define_cadir_fallback_scale() {
    assert_unscoped_cadir_fallback_point(1, 1, 1.0, false);
    assert_unscoped_cadir_fallback_point(3, 3, 25.4, false);
}

#[test]
fn one_unscoped_unit_record_can_supply_cadir_fallback_scale() {
    let source = b"ISO-10303-21;HEADER;FILE_DESCRIPTION(('unscoped unit'),'2;1');FILE_NAME('unscoped-unit','2026-08-16T00:00:00',('cadmpeg'),('cadmpeg'),'cadmpeg-step','','');FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF'));ENDSEC;DATA;#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.CENTI.,.METRE.));#2=CARTESIAN_POINT('unscoped',(1.,0.,0.));#3=GEOMETRIC_REPRESENTATION_CONTEXT(3);#4=SHAPE_REPRESENTATION('unscoped',(#2),#3);ENDSEC;END-ISO-10303-21;";
    let result = decode_source(source);
    let point = result
        .ir()
        .geometry
        .points
        .iter()
        .find(|point| point.id.as_str() == "step:data:point#2")
        .expect("unscoped point");
    assert_eq!(point.position().get().x, 10.0);
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| { loss.code == StepLossCode::DocumentLengthUnitUnresolved.kind() }));
}

#[test]
pub(crate) fn decode_transfers_placed_analytic_geometry_in_millimetres() {
    use cadmpeg_ir::geometry::{
        CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
    };

    let bytes = include_bytes!("../../../../tests/fixtures/ap242_geometry.p21");
    let result = decode_source(bytes);

    assert_eq!(result.ir().geometry.points.len(), 1);
    let placed = result
        .ir()
        .geometry
        .points
        .iter()
        .find(|point| point.id.as_str() == "step:data:point#3")
        .unwrap();
    assert_eq!(placed.position().get().x, 1.0);
    assert_eq!(placed.position().get().y, 2.0);
    assert_eq!(placed.position().get().z, 3.0);
    assert_eq!(result.ir().geometry.curves.len(), 9);
    assert!(result.ir().geometry.curves.iter().any(|curve| {
        curve.id.as_str() == "step:data:curve#45"
            && matches!(
                curve.geometry,
                CurveGeometry::Solved(SolvedCurveGeometry::Composite { .. })
            )
    }));
    assert!(result.ir().geometry.curves.iter().any(
        |curve| matches!(curve.geometry, CurveGeometry::Solved(SolvedCurveGeometry::Line(line_curve))
                if {
                    let origin = line_curve.origin().get();
                    let direction = *line_curve.direction().as_raw();
                    origin.x == 1.0
                        && origin.y == 2.0
                        && origin.z == 3.0
                        && direction.x == 0.0
                        && direction.y == 0.0
                        && direction.z == 1.0
                })
    ));
    assert!(result.report().losses.iter().any(|loss| {
        loss.message
        == "GEOMETRICALLY_BOUNDED_SURFACE_SHAPE_REPRESENTATION #51 has no indexed surface member; \
            set dropped"
    }));
    assert!(result
        .ir()
        .geometry
        .procedural_curves
        .iter()
        .any(|curve| match curve.definition() { cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Subset(matched_payload) => matches!((&matched_payload.parameter_range().endpoints(),), ([start, end],) if *start == 0.0 && (*end - std::f64::consts::FRAC_PI_2).abs() < 1.0e-12), _ => false }));
    assert!(result.ir().geometry.curves.iter().any(
        |curve| matches!(curve.geometry, CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(ellipse_curve))
                if {
                    let major_radius = ellipse_curve.major_radius().get();
        let minor_radius = ellipse_curve.minor_radius().get();
                    major_radius == 6.0 && minor_radius == 2.0
                })
    ));
    assert!(result.ir().geometry.curves.iter().any(|curve| matches!(
        &curve.geometry,
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs))
        if nurbs.degree() == 2
            && nurbs.knots().as_slice() == [0.0, 0.0, 0.0, 1.0, 1.0, 1.0]
            && nurbs.pole_rows().weights() == Some(vec![1.0, 0.5, 1.0])
    )));
    assert_eq!(result.ir().geometry.surfaces.len(), 10);
    assert!(result
        .ir()
        .model
        .appearance_bindings
        .iter()
        .any(|binding| matches!(
            &binding.target.entity,
            cadmpeg_ir::appearance::AppearanceTarget::Curve(_)
        )));
    assert!(result
        .ir()
        .model
        .appearance_bindings
        .iter()
        .any(|binding| matches!(
            &binding.target.entity,
            cadmpeg_ir::appearance::AppearanceTarget::Surface(_)
        )));
    assert!(result
        .ir()
        .model
        .appearance_bindings
        .iter()
        .any(|binding| matches!(
            &binding.target.entity,
            cadmpeg_ir::appearance::AppearanceTarget::Point(_)
        )));
    assert!(!reports_loss(result.report(), "STYLED_ITEM #43"));
    assert!(!reports_loss(result.report(), "STYLED_ITEM #52"));
    let target_id =
        |binding: &cadmpeg_ir::appearance::AppearanceBinding| match &binding.target.entity {
            cadmpeg_ir::appearance::AppearanceTarget::Point(point) => point.as_str().to_owned(),
            cadmpeg_ir::appearance::AppearanceTarget::Curve(curve) => curve.as_str().to_owned(),
            _ => String::new(),
        };
    for set_member in ["step:data:point#3", "step:data:curve#8"] {
        assert_eq!(
            result
                .ir()
                .model
                .appearance_bindings
                .iter()
                .filter(|binding| target_id(binding) == set_member)
                .count(),
            2,
            "{set_member} is styled directly and through the styled curve set"
        );
    }
    assert!(result
        .ir()
        .model
        .appearance_bindings
        .iter()
        .any(|binding| matches!(
            &binding.target.entity,
            cadmpeg_ir::appearance::AppearanceTarget::Unresolved
        ) && binding.source_entity_id.as_deref() == Some("#6")));
    assert!(result.ir().geometry.curves.iter().any(|curve| matches!(
        &curve.geometry,
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs))
            if curve.id.as_str() == "step:data:curve#48"
            && nurbs.degree() == 1
            && nurbs.knots().as_slice() == [0.0, 0.0, 1.0, 2.0, 2.0]
    )));
    assert!(result.ir().geometry.surfaces.iter().any(
        |surface| matches!(surface.geometry, SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface))
                if {
                    let origin = plane_surface.origin();
        let normal = plane_surface.frame().axis().as_raw();
                    origin.x == 1.0 && origin.y == 2.0 && origin.z == 3.0 && normal.z == 1.0
                })
    ));
    assert!(result.ir().geometry.surfaces.iter().any(|surface| matches!(
        &surface.geometry,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs))
        if nurbs.u_degree() == 1
            && nurbs.v_degree() == 1
            && nurbs.u_count() == 2
            && nurbs.v_count() == 2
            && nurbs.u_knots().as_slice() == [0.0, 0.0, 1.0, 1.0]
            && nurbs.v_knots().as_slice() == [0.0, 0.0, 1.0, 1.0]
            && nurbs.pole_grid().weights().map(|rows| rows.concat()) == Some(vec![1.0, 1.0, 1.0, 0.75])
    )));
    assert!(result.ir().geometry.surfaces.iter().any(
        |surface| matches!(surface.geometry, SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder_surface))
        if {
            let radius = cylinder_surface.radius().get();
            radius == 5.0
        })
    ));
    assert!(result.ir().geometry.surfaces.iter().any(
        |surface| matches!(surface.geometry, SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone_surface))
                if {
                    let radius = cone_surface.radius().get();
        let ratio = cone_surface.ratio().get();
        let half_angle = cone_surface.half_angle().get();
                    radius == 5.0 && ratio == 1.0 && half_angle == 0.25
                })
    ));
    assert!(result.ir().geometry.surfaces.iter().any(
        |surface| matches!(surface.geometry, SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(sphere_surface))
        if {
            let radius = sphere_surface.radius().get();
            radius == 5.0
        })
    ));
    assert!(result.ir().geometry.surfaces.iter().any(
        |surface| matches!(surface.geometry, SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(torus_surface))
                if {
                    let major_radius = torus_surface.major_radius().get();
        let minor_radius = torus_surface.minor_radius().get();
                    major_radius == 8.0 && minor_radius == 2.0
                })
    ));
    assert!(result.ir().geometry.curves.iter().any(
        |curve| matches!(curve.geometry, CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve))
                if {
                    let center = circle_curve.center().get();
        let radius = circle_curve.radius().get();
                    center.x == 1.0 && center.y == 2.0 && center.z == 3.0 && radius == 4.0
                })
    ));
    assert!(result.report().geometry_transferred());
    assert_eq!(result.ir().geometry.procedural_curves.len(), 3);
    let cartesian_trim = result
        .ir()
        .geometry
        .procedural_curves
        .iter()
        .find(|curve| curve.id.as_str() == "step:construction:trimmed_curve#29")
        .expect("Cartesian trimmed curve");
    assert!(match cartesian_trim.definition() {
        cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Subset(
            matched_payload,
        ) =>
            matches!((&matched_payload.parameter_range().endpoints(),), ([start, end],) if *start == 0.0 && (*end - std::f64::consts::FRAC_PI_2).abs() < 1.0e-12),
        _ => false,
    });
    let (source, parameter_range) = result
        .ir()
        .geometry
        .procedural_curves
        .iter()
        .find_map(|curve| match curve.definition() {
            cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Subset(
                definition_payload,
            ) => {
                let source = definition_payload.source();
                let parameter_range = definition_payload.parameter_range();
                Some((source, *parameter_range))
            }
            _ => None,
        })
        .expect("trimmed curve was not retained as a subset construction");
    assert_eq!(source.as_str(), "step:data:curve#8");
    assert_eq!(
        parameter_range.endpoints(),
        [0.0, std::f64::consts::FRAC_PI_2]
    );
    assert!(result
        .ir()
        .geometry
        .procedural_curves
        .iter()
        .any(|curve| match curve.definition() {
            cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::SpatialOffset(
                matched_payload,
            ) => matches!(
                (
                    matched_payload.distance().get(),
                    matched_payload.self_intersect(),
                ),
                (1.0, None,)
            ),
            _ => false,
        }));
    assert_eq!(result.ir().geometry.procedural_surfaces.len(), 4);
    assert!(result
        .ir()
        .geometry
        .procedural_surfaces
        .iter()
        .any(|surface| matches!(
            surface.definition(),
            cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::DegenerateTorus {
                select_outer: true
            }
        )));
    assert!(result
        .ir()
        .geometry
        .procedural_surfaces
        .iter()
        .any(|surface| matches!(
            surface.definition(),
            cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::LinearSweep(definition_payload)
                if definition_payload.direction().get().z == 2.0
        )));
    assert!(result
        .ir()
        .geometry
        .procedural_surfaces
        .iter()
        .any(|surface| matches!(
            surface.definition(),
            cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::AxisRevolution(definition_payload)
                if definition_payload.axis_direction().as_raw().z == 1.0
        )));
    assert!(result
        .ir()
        .geometry
        .procedural_surfaces
        .iter()
        .any(|surface| {
            match surface.definition() {
                cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::ParallelOffset(
                    matched_payload,
                ) => {
                    matches!(
                        (
                            matched_payload.distance().get(),
                            matched_payload.self_intersect(),
                        ),
                        (0.5, Some(false),)
                    )
                }
                _ => false,
            }
        }));
}

#[test]
pub(crate) fn decode_conical_apex_and_context_plane_angle_units() {
    let bytes = include_bytes!("../../../../tests/fixtures/ap242_degree_cone.p21");
    let result = decode_source(bytes);

    assert!(result.ir().geometry.surfaces.iter().any(
        |surface| matches!(surface.geometry, SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone_surface))
        if {
            let radius = cone_surface.radius().get();
            let half_angle = cone_surface.half_angle().get();
            radius == 0.0 && (half_angle - std::f64::consts::FRAC_PI_4).abs() < EPS_CONE_ANGLE
        })
    ));
    let validation =
        cadmpeg_check::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(
        validation
            .findings
            .iter()
            .all(|finding| finding.check != cadmpeg_ir::report::check::Check::CarrierReachability),
        "{:#?}",
        validation.findings
    );
}

#[test]
pub(crate) fn decode_resolves_conversion_units_and_linear_uncertainty() {
    let bytes = include_bytes!("../../../../tests/fixtures/ap242_conversion_units.p21");
    let result = decode_source(bytes);

    assert_eq!(result.ir().geometry.points.len(), 1);
    assert_eq!(result.ir().geometry.points[0].position().get().x, 50.8);
    assert!((result.ir().tolerances.linear.get() - 0.0254).abs() < EPS_LINEAR_UNCERTAINTY);
}

#[test]
fn decode_selects_a_length_uncertainty_after_an_angular_measure() {
    let result = crate::test_support::exchange::decode_inline(
        "#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));\n#2=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#1);\n#3=(CONVERSION_BASED_UNIT('inch',#2) LENGTH_UNIT() NAMED_UNIT(*));\n#4=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));\n#5=UNCERTAINTY_MEASURE_WITH_UNIT(PLANE_ANGLE_MEASURE(0.5),#4,'angle_accuracy','');\n#6=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.002),#3,'distance_accuracy_value','');\n#7=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#5,#6)) GLOBAL_UNIT_ASSIGNED_CONTEXT((#3,#4)) REPRESENTATION_CONTEXT('model','3D'));\n#8=CARTESIAN_POINT('two inches',(2.,0.,0.));\n#9=SHAPE_REPRESENTATION('construction points',(#8),#7);",
    );

    assert!((result.ir().tolerances.linear.get() - 0.0508).abs() < EPS_LINEAR_UNCERTAINTY);
    assert!(!crate::test_support::has_loss(
        &result.report().losses,
        StepLossCode::UncertaintyLengthAmbiguous.kind(),
        &[],
    ));
}

#[test]
fn decode_named_uncertainty_selection_is_order_independent() {
    let source = "ISO-10303-21;HEADER;FILE_DESCRIPTION(('ordered uncertainty'),'2;1');FILE_NAME('ordered-uncertainty','2026-08-16T00:00:00',('cadmpeg'),('cadmpeg'),'cadmpeg-step','','');FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF'));ENDSEC;DATA;#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));#2=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.1),#1,'manufacturing_accuracy','');#3=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.2),#1,'distance_accuracy_value','');#4=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));#5=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#2,#3)) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#4)) REPRESENTATION_CONTEXT('model','3D'));#6=CARTESIAN_POINT('point',(1.,0.,0.));#7=SHAPE_REPRESENTATION('construction points',(#6),#5);ENDSEC;END-ISO-10303-21;";
    for source in [
        source.to_owned(),
        source.replace(
            "GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#2,#3))",
            "GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#3,#2))",
        ),
    ] {
        let result = decode_source(source.as_bytes());
        assert!((result.ir().tolerances.linear.get() - 0.2).abs() < EPS_LINEAR_UNCERTAINTY);
        assert!(result
            .report()
            .losses
            .iter()
            .all(|loss| { loss.code != StepLossCode::UncertaintyLengthAmbiguous.kind() }));
    }
}

#[test]
fn decode_uses_uncertainty_name_not_description() {
    let source = "ISO-10303-21;HEADER;FILE_DESCRIPTION(('uncertainty labels'),'2;1');FILE_NAME('uncertainty-labels','2026-08-16T00:00:00',('cadmpeg'),('cadmpeg'),'cadmpeg-step','','');FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF'));ENDSEC;DATA;#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));#2=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.1),#1,'manufacturing_accuracy','distance_accuracy_value');#3=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.2),#1,'other_accuracy','');#4=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));#5=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#2,#3)) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#4)) REPRESENTATION_CONTEXT('model','3D'));#6=CARTESIAN_POINT('point',(1.,0.,0.));#7=SHAPE_REPRESENTATION('construction points',(#6),#5);ENDSEC;END-ISO-10303-21;";
    let result = decode_source(source.as_bytes());

    assert_eq!(
        result.ir().tolerances.linear.get(),
        cadmpeg_ir::units::Tolerances::default().linear.get()
    );
    assert_ambiguous_length_uncertainty(
        &result.report().losses,
        &[0.1, 0.2],
        cadmpeg_ir::units::Tolerances::default().linear.get(),
    );
}

#[test]
fn decode_keeps_representation_uncertainty_scoped_to_native_source() {
    let result = crate::test_support::exchange::decode_inline(
        "#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));#2=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));#3=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.1),#1,'distance_accuracy_value','global');#4=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#3)) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#2)) REPRESENTATION_CONTEXT('model','3D'));#5=CARTESIAN_POINT('point',(1.,0.,0.));#6=SHAPE_REPRESENTATION('global',(#5),#4);#7=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.2),#1,'representation_accuracy','scoped');#8=(REPRESENTATION('scoped',(#5),#4) UNCERTAINTY_ASSIGNED_REPRESENTATION((#7)));",
    );

    assert!((result.ir().tolerances.linear.get() - 0.1).abs() < EPS_LINEAR_UNCERTAINTY);
    assert!(result
        .ir()
        .native_unknowns("step")
        .expect("STEP unknown arena")
        .iter()
        .any(|record| {
            record.id.as_str().ends_with("#8")
                && record
                    .id
                    .as_str()
                    .contains("uncertainty_assigned_representation")
        }));
}

#[test]
fn decode_reports_ambiguous_length_uncertainty() {
    let source = b"ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('ambiguous uncertainty'),'2;1');\nFILE_NAME('ambiguous-uncertainty','2026-07-14T00:00:00',('cadmpeg'),('cadmpeg'),'cadmpeg-step','','');\nFILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF'));\nENDSEC;\nDATA;\n#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));\n#2=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.1),#1,'first_accuracy','');\n#3=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.2),#1,'second_accuracy','');\n#4=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));\n#5=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#2,#3)) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#4)) REPRESENTATION_CONTEXT('model','3D'));\n#6=CARTESIAN_POINT('point',(1.,0.,0.));\n#7=SHAPE_REPRESENTATION('construction points',(#6),#5);\nENDSEC;\nEND-ISO-10303-21;\n";
    let result = decode_source(source);

    let default_linear = cadmpeg_ir::units::Tolerances::default().linear.get();
    assert!((result.ir().tolerances.linear.get() - default_linear).abs() < EPS_LINEAR_UNCERTAINTY);
    assert_ambiguous_length_uncertainty(&result.report().losses, &[0.1, 0.2], default_linear);
}

#[test]
fn decode_resolves_agreeing_context_uncertainties_without_ambiguity() {
    let result = crate::test_support::exchange::decode_inline(
        "#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));#2=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));#3=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-07),#1,'distance_accuracy_value','confusion accuracy');#4=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#3)) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#2)) REPRESENTATION_CONTEXT('first','3D'));#5=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));#6=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));#7=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-07),#5,'distance_accuracy_value','confusion accuracy');#8=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#7)) GLOBAL_UNIT_ASSIGNED_CONTEXT((#5,#6)) REPRESENTATION_CONTEXT('second','3D'));#9=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));#10=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));#11=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-07),#9,'distance_accuracy_value','confusion accuracy');#12=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#11)) GLOBAL_UNIT_ASSIGNED_CONTEXT((#9,#10)) REPRESENTATION_CONTEXT('third','3D'));#13=CARTESIAN_POINT('first point',(1.,0.,0.));#14=SHAPE_REPRESENTATION('first',(#13),#4);#15=CARTESIAN_POINT('second point',(2.,0.,0.));#16=SHAPE_REPRESENTATION('second',(#15),#8);#17=CARTESIAN_POINT('third point',(3.,0.,0.));#18=SHAPE_REPRESENTATION('third',(#17),#12);",
    );

    assert!(
        (result.ir().tolerances.linear.get() - DECLARED_CONTEXT_UNCERTAINTY_MM).abs()
            < EPS_LINEAR_UNCERTAINTY
    );
    assert!(!crate::test_support::has_loss(
        &result.report().losses,
        StepLossCode::UncertaintyLengthAmbiguous.kind(),
        &[],
    ));
}

const DISTINCT_CONTEXT_UNCERTAINTY_SOURCE: &str = "ISO-10303-21;HEADER;FILE_DESCRIPTION(('distinct context uncertainty'),'2;1');FILE_NAME('distinct-context-uncertainty','2026-08-18T00:00:00',('cadmpeg'),('cadmpeg'),'cadmpeg-step','','');FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF'));ENDSEC;DATA;#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));#2=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));#3=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.1),#1,'distance_accuracy_value','');#4=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#3)) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#2)) REPRESENTATION_CONTEXT('coarse','3D'));#5=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.2),#1,'distance_accuracy_value','');#6=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#5)) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#2)) REPRESENTATION_CONTEXT('fine','3D'));#7=CARTESIAN_POINT('coarse point',(1.,0.,0.));#8=SHAPE_REPRESENTATION('coarse',(#7),#4);#9=CARTESIAN_POINT('fine point',(2.,0.,0.));#10=SHAPE_REPRESENTATION('fine',(#9),#6);ENDSEC;END-ISO-10303-21;";

#[test]
fn decode_reports_distinct_context_uncertainties_as_ambiguous() {
    let source = DISTINCT_CONTEXT_UNCERTAINTY_SOURCE;
    let result = decode_source(source.as_bytes());

    let default_linear = cadmpeg_ir::units::Tolerances::default().linear.get();
    assert!((result.ir().tolerances.linear.get() - default_linear).abs() < EPS_LINEAR_UNCERTAINTY);
    assert_ambiguous_length_uncertainty(&result.report().losses, &[0.1, 0.2], default_linear);
}

#[test]
fn decode_does_not_let_a_named_context_uncertainty_mask_another_context() {
    let source = "ISO-10303-21;HEADER;FILE_DESCRIPTION(('masked context uncertainty'),'2;1');FILE_NAME('masked-context-uncertainty','2026-08-18T00:00:00',('cadmpeg'),('cadmpeg'),'cadmpeg-step','','');FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF'));ENDSEC;DATA;#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));#2=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));#3=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.1),#1,'distance_accuracy_value','');#4=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#3)) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#2)) REPRESENTATION_CONTEXT('named','3D'));#5=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.1),#1,'first_accuracy','');#6=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.2),#1,'second_accuracy','');#7=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#5,#6)) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#2)) REPRESENTATION_CONTEXT('unnamed','3D'));#8=CARTESIAN_POINT('named point',(1.,0.,0.));#9=SHAPE_REPRESENTATION('named',(#8),#4);#10=CARTESIAN_POINT('unnamed point',(2.,0.,0.));#11=SHAPE_REPRESENTATION('unnamed',(#10),#7);ENDSEC;END-ISO-10303-21;";
    let result = decode_source(source.as_bytes());

    let default_linear = cadmpeg_ir::units::Tolerances::default().linear.get();
    assert!((result.ir().tolerances.linear.get() - default_linear).abs() < EPS_LINEAR_UNCERTAINTY);
    assert_ambiguous_length_uncertainty(&result.report().losses, &[0.1, 0.2], default_linear);
}

#[test]
fn decode_scales_geometry_by_its_representation_context() {
    let source = b"ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('per representation units'),'2;1');\nFILE_NAME('per-representation-units','2026-07-14T00:00:00',('cadmpeg'),('cadmpeg'),'cadmpeg-step','','');\nFILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF'));\nENDSEC;\nDATA;\n#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));\n#2=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#1);\n#3=(CONVERSION_BASED_UNIT('inch',#2) LENGTH_UNIT() NAMED_UNIT(*));\n#4=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));\n#5=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#4)) REPRESENTATION_CONTEXT('metric','3D'));\n#6=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#3,#4)) REPRESENTATION_CONTEXT('inch','3D'));\n#7=CARTESIAN_POINT('metric point',(10.,0.,0.));\n#8=CARTESIAN_POINT('inch point',(1.,0.,0.));\n#9=SHAPE_REPRESENTATION('metric representation',(#7),#5);\n#10=SHAPE_REPRESENTATION('inch representation',(#8),#6);\nENDSEC;\nEND-ISO-10303-21;\n";
    let result = decode_source(source);

    let metric = result
        .ir()
        .geometry
        .points
        .iter()
        .find(|point| point.id.as_str() == "step:data:point#7")
        .expect("metric point");
    let inch = result
        .ir()
        .geometry
        .points
        .iter()
        .find(|point| point.id.as_str() == "step:data:point#8")
        .expect("inch point");
    assert!((metric.position().get().x - 10.0).abs() < 1.0e-12);
    assert!((inch.position().get().x - 25.4).abs() < 1.0e-12);
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| { loss.code == StepLossCode::ConflictingRepresentationUnits.kind() }));
}

#[track_caller]
fn unit_scales_of(
    source: &str,
) -> (
    super::super::UnitScales,
    Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    let (exchange, _) =
        crate::test_support::with_service_context(source.as_bytes(), crate::parse::parse_inner)
            .expect("parse unit source");
    let mut losses = Vec::new();
    let scales = resolve_unit_scales_for_test(&exchange, &mut losses);
    (scales, losses)
}

fn resolve_unit_scales_for_test(
    exchange: &crate::parse::Exchange,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> super::super::UnitScales {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(b"", &arena, &DecodePolicy::default())
        .expect("empty root fits policy");
    super::super::resolve_unit_scales(exchange, PositiveReal::ONE, PositiveReal::ONE, losses, &ctx)
        .expect("unit scales fit policy")
}

#[test]
fn mapped_target_items_use_their_target_representation_context_units() {
    let source = "ISO-10303-21;HEADER;FILE_DESCRIPTION(('mapped units'),'2;1');FILE_NAME('mapped-units','2026-08-16T00:00:00',('cadmpeg'),('cadmpeg'),'cadmpeg-step','','');FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF'));ENDSEC;DATA;#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));
#2=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#1);
#3=(CONVERSION_BASED_UNIT('inch',#2) LENGTH_UNIT() NAMED_UNIT(*));
#4=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1)) REPRESENTATION_CONTEXT('source','3D'));
#5=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#3)) REPRESENTATION_CONTEXT('target','3D'));
#6=CARTESIAN_POINT('source',(1.,0.,0.));
#7=SHAPE_REPRESENTATION('source',(#6),#4);
#8=CARTESIAN_POINT('target',(1.,0.,0.));
#9=AXIS2_PLACEMENT_3D('target',#8,$,$);
#10=REPRESENTATION_MAP(#6,#7);
#11=MAPPED_ITEM('mapped',#10,#9);
#12=SHAPE_REPRESENTATION('target',(#11),#5);ENDSEC;END-ISO-10303-21;";
    let (scales, losses) = unit_scales_of(source);
    assert_eq!(
        scales.length.get(&8).copied().map(PositiveReal::get),
        Some(25.4)
    );
    assert!(losses
        .iter()
        .all(|loss| { loss.code != StepLossCode::ConflictingRepresentationUnits.kind() }));
}

#[test]
fn indirect_representation_items_inherit_the_root_context_units() {
    let source = "ISO-10303-21;HEADER;FILE_DESCRIPTION(('indirect units'),'2;1');FILE_NAME('indirect-units','2026-08-16T00:00:00',('cadmpeg'),('cadmpeg'),'cadmpeg-step','','');FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF'));ENDSEC;DATA;#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));#2=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#1);#3=(CONVERSION_BASED_UNIT('inch',#2) LENGTH_UNIT() NAMED_UNIT(*));#4=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#3)) REPRESENTATION_CONTEXT('model','3D'));#5=CARTESIAN_POINT('point',(1.,0.,0.));#6=DIRECTION('direction',(1.,0.,0.));#7=VECTOR('vector',#6,2.);#8=LINE('line',#5,#7);#9=SHAPE_REPRESENTATION('line',(#8),#4);ENDSEC;END-ISO-10303-21;";
    let (scales, losses) = unit_scales_of(source);
    assert_eq!(
        scales.length.get(&5).copied().map(PositiveReal::get),
        Some(25.4)
    );
    assert_eq!(
        scales.length.get(&8).copied().map(PositiveReal::get),
        Some(25.4)
    );
    assert!(losses
        .iter()
        .all(|loss| { loss.code != StepLossCode::ConflictingRepresentationUnits.kind() }));
}

#[test]
fn generic_representation_relationships_do_not_transfer_unit_contexts() {
    let source = "ISO-10303-21;HEADER;FILE_DESCRIPTION(('related units'),'2;1');FILE_NAME('related-units','2026-08-16T00:00:00',('cadmpeg'),('cadmpeg'),'cadmpeg-step','','');FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF'));ENDSEC;DATA;#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));#2=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#1);#3=(CONVERSION_BASED_UNIT('inch',#2) LENGTH_UNIT() NAMED_UNIT(*));#4=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#3)) REPRESENTATION_CONTEXT('source','3D'));#5=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1)) REPRESENTATION_CONTEXT('related','3D'));#6=CARTESIAN_POINT('source',(1.,0.,0.));#7=SHAPE_REPRESENTATION('source',(#6),#4);#8=CARTESIAN_POINT('related',(1.,0.,0.));#9=SHAPE_REPRESENTATION('related',(#8),#5);#10=REPRESENTATION_RELATIONSHIP('related representations','',#7,#9);ENDSEC;END-ISO-10303-21;";
    let (scales, losses) = unit_scales_of(source);
    assert_eq!(
        scales.length.get(&6).copied().map(PositiveReal::get),
        Some(25.4)
    );
    assert!(losses
        .iter()
        .all(|loss| { loss.code != StepLossCode::ConflictingRepresentationUnits.kind() }));
}

#[test]
fn shared_representation_items_reject_conflicting_context_units() {
    let source = "ISO-10303-21;HEADER;FILE_DESCRIPTION(('shared units'),'2;1');FILE_NAME('shared-units','2026-08-16T00:00:00',('cadmpeg'),('cadmpeg'),'cadmpeg-step','','');FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF'));ENDSEC;DATA;#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));#2=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#1);#3=(CONVERSION_BASED_UNIT('inch',#2) LENGTH_UNIT() NAMED_UNIT(*));#4=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1)) REPRESENTATION_CONTEXT('metric','3D'));#5=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#3)) REPRESENTATION_CONTEXT('inch','3D'));#6=CARTESIAN_POINT('shared',(1.,0.,0.));#7=SHAPE_REPRESENTATION('metric',(#6),#4);#8=SHAPE_REPRESENTATION('inch',(#6),#5);ENDSEC;END-ISO-10303-21;";
    let (scales, losses) = unit_scales_of(source);
    assert_eq!(scales.length.get(&6).copied().map(PositiveReal::get), None);
    assert!(losses
        .iter()
        .any(|loss| { loss.code == StepLossCode::ConflictingRepresentationUnits.kind() }));
}

fn quarter_circle_trim(name: &str, factor: &str) -> cadmpeg_ir::codec::DecodeResult {
    crate::test_support::exchange::decode_inline(&format!(
        "#10=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));\n\
         #11=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));\n\
         #12=DIMENSIONAL_EXPONENTS(0.,0.,0.,0.,0.,0.,0.);\n\
         #13=PLANE_ANGLE_MEASURE_WITH_UNIT(PLANE_ANGLE_MEASURE({factor}),#11);\n\
         #14=(CONVERSION_BASED_UNIT('{name}',#13) NAMED_UNIT(#12) PLANE_ANGLE_UNIT());\n\
         #15=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#10,#14)) REPRESENTATION_CONTEXT('model','3D'));\n\
         #20=GEOMETRIC_CURVE_SET('',(#30));\n\
         #21=GEOMETRICALLY_BOUNDED_WIREFRAME_SHAPE_REPRESENTATION('',(#20),#15);\n\
         #30=TRIMMED_CURVE('',#31,(PARAMETER_VALUE(0.)),(PARAMETER_VALUE(90.)),.T.,.PARAMETER.);\n\
         #31=CIRCLE('',#32,1.);\n\
         #32=AXIS2_PLACEMENT_3D('',#33,#34,#35);\n\
         #33=CARTESIAN_POINT('',(0.,0.,0.));\n\
         #34=DIRECTION('',(0.,0.,1.));\n\
         #35=DIRECTION('',(1.,0.,0.));\n"
    ))
}

fn trim_end(result: &cadmpeg_ir::codec::DecodeResult) -> f64 {
    let [curve] = result.ir().geometry.procedural_curves.as_slice() else {
        panic!("one trimmed curve");
    };
    let value = json::to_value(curve).unwrap();
    value["definition"]["parameter_range"][1].as_f64().unwrap()
}

fn corrections(result: &cadmpeg_ir::codec::DecodeResult) -> usize {
    result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == StepLossCode::AngleUnitFactorCorrected.kind())
        .count()
}

#[test]
fn a_degree_unit_with_an_approximate_factor_reads_as_pi_over_180() {
    let result = quarter_circle_trim("degree", "0.017452006980802792");
    assert_eq!(trim_end(&result), 90.0 * (std::f64::consts::PI / 180.0));
    assert_eq!(corrections(&result), 1);
}

/// `π/180` to nine significant digits is `π/180` as written; the next number
/// of that length is not.
#[test]
fn a_degree_factor_of_nine_digits_reports_no_correction() {
    for (factor, expected) in [
        ("0.0174532925", 0),
        ("1.74532925E-02", 0),
        ("0.0174532926", 1),
        ("0.01745329", 1),
    ] {
        let result = quarter_circle_trim("degree", factor);
        assert_eq!(trim_end(&result), 90.0 * (std::f64::consts::PI / 180.0));
        assert_eq!(corrections(&result), expected, "{factor}");
    }
}

#[test]
fn exponents_that_repeat_the_kind_of_their_units_are_read() {
    use crate::test_support::retains_record_number;

    let units = |angle: &str, length: &str| {
        format!(
            "#1=DIMENSIONAL_EXPONENTS({angle});\n\
             #2=DIMENSIONAL_EXPONENTS({length});\n\
             #3=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));\n\
             #4=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));\n\
             #5=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#3);\n\
             #6=PLANE_ANGLE_MEASURE_WITH_UNIT(PLANE_ANGLE_MEASURE(0.0174532925199433),#4);\n\
             #7=(CONVERSION_BASED_UNIT('INCH',#5) LENGTH_UNIT() NAMED_UNIT(#2));\n\
             #8=(CONVERSION_BASED_UNIT('DEGREE',#6) NAMED_UNIT(#1) PLANE_ANGLE_UNIT());\n\
             #9=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#7,#8)) REPRESENTATION_CONTEXT('model','3D'));\n\
             #10=CARTESIAN_POINT('',(1.,0.,0.));\n\
             #11=GEOMETRIC_SET('',(#10));\n\
             #12=SHAPE_REPRESENTATION('',(#11),#9);\n"
        )
    };
    let zero = "0.,0.,0.,0.,0.,0.,0.";
    let length = "1.,0.,0.,0.,0.,0.,0.";
    let retained = |source: &str| {
        let result = crate::test_support::exchange::decode_inline(source);
        [1, 2].map(|number| retains_record_number(result.ir(), number))
    };
    assert_eq!(retained(&units(zero, length)), [false, false]);
    assert_eq!(retained(&units(length, length)), [true, false]);
    assert_eq!(retained(&units(zero, "1.,0.,0.")), [false, true]);
    let shared = units(zero, length).replace("NAMED_UNIT(#2)", "NAMED_UNIT(#1)");
    assert!(retained(&shared)[0]);
}

#[test]
fn a_degree_unit_with_the_exact_factor_reports_no_correction() {
    let result = quarter_circle_trim(" DEGREE ", "0.0174532925199433");
    assert_eq!(trim_end(&result), 90.0 * (std::f64::consts::PI / 180.0));
    assert_eq!(corrections(&result), 0);
}

#[test]
fn a_grad_unit_keeps_its_stated_factor() {
    let result = quarter_circle_trim("grad", "0.0157");
    assert_eq!(trim_end(&result), 90.0 * 0.0157);
    assert_eq!(corrections(&result), 0);
}

#[test]
fn document_length_unit_resolution_distinguishes_declared_assumed_unresolved_and_conflicting() {
    use crate::native::{StepLengthUnitDecl, StepLengthUnitStatus};
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    let resolve = |data_section: &str| {
        let step = format!(
            "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('unit test'),'2;1');\n\
             FILE_NAME('unit','2026-12-15T00:00:00',(''),(''),'','','');\n\
             FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF'));\n\
             ENDSEC;\nDATA;\n{data_section}\nENDSEC;\nEND-ISO-10303-21;\n"
        );
        let (exchange, _) =
            crate::test_support::with_service_context(step.as_bytes(), crate::parse::parse_inner)
                .expect("parse inline step");
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(b"", &arena, &DecodePolicy::default())
            .expect("empty root fits policy");
        super::super::units::resolve_document_length_unit(&exchange, &ctx)
            .expect("resolve document length unit")
    };

    let unspecified = resolve(
        "#1=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));\n\
         #2=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1)) REPRESENTATION_CONTEXT('model','3D'));",
    );
    assert_eq!(unspecified.scale, PositiveReal::ONE);
    assert_eq!(unspecified.record.status, StepLengthUnitStatus::Unspecified);
    assert_eq!(
        unspecified.record.assumed_default.as_deref(),
        Some("millimeter")
    );
    assert_eq!(unspecified.record.factor_to_mm, 1.0);
    assert!(unspecified.record.declared.is_none());
    let loss = unspecified.loss.expect("warning loss when unit omitted");
    assert_eq!(loss.code, StepLossCode::DocumentLengthUnitAssumed.kind());
    assert_eq!(loss.severity, cadmpeg_ir::report::Severity::Warning);

    let bad_si = resolve(
        "#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.SECOND.));\n\
         #2=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1)) REPRESENTATION_CONTEXT('model','3D'));",
    );
    assert_eq!(bad_si.record.status, StepLengthUnitStatus::Unresolved);
    assert_eq!(bad_si.record.assumed_default.as_deref(), Some("millimeter"));
    assert_eq!(bad_si.record.factor_to_mm, 1.0);
    assert!(bad_si.loss.as_ref().is_some_and(|l| {
        l.code == StepLossCode::DocumentLengthUnitUnresolved.kind() && l.provenance.is_some()
    }));
    assert!(matches!(
        bad_si.record.contexts[0].units[0],
        StepLengthUnitDecl::Unresolved {
            unit: Some(ref unit),
            prefix: Some(ref prefix),
            ..
        } if unit == "SECOND" && prefix == "MILLI"
    ));

    let cycle = resolve(
        "#1=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(2.0),#2);\n\
         #2=(CONVERSION_BASED_UNIT('self',#1) LENGTH_UNIT() NAMED_UNIT(*));\n\
         #3=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#2)) REPRESENTATION_CONTEXT('model','3D'));",
    );
    assert_eq!(cycle.record.status, StepLengthUnitStatus::Unresolved);
    assert!(cycle
        .record
        .reason
        .as_deref()
        .is_some_and(|reason| reason.contains("cyclic")));
}

#[test]
fn presentation_only_context_does_not_conflict_with_geometry_units_or_uncertainty() {
    let source = b"ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('presentation context'),'2;1');\nFILE_NAME('pres-ctx','2026-08-18T00:00:00',('cadmpeg'),('cadmpeg'),'cadmpeg-step','','');\nFILE_SCHEMA(('AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }'));\nENDSEC;\nDATA;\n#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.CENTI.,.METRE.));\n#2=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(2.54),#1);\n#3=(CONVERSION_BASED_UNIT('INCH',#2) LENGTH_UNIT() NAMED_UNIT(*));\n#4=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));\n#5=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.001),#3,'DISTANCE_ACCURACY_VALUE','');\n#6=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#5)) GLOBAL_UNIT_ASSIGNED_CONTEXT((#3,#4)) REPRESENTATION_CONTEXT('geom','3D'));\n#7=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));\n#8=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-6),#7,'DISTANCE_ACCURACY_VALUE','');\n#9=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#8)) GLOBAL_UNIT_ASSIGNED_CONTEXT((#7,#4)) REPRESENTATION_CONTEXT('pres','3D'));\n#10=CARTESIAN_POINT('one inch',(1.,0.,0.));\n#11=SHAPE_REPRESENTATION('geom',(#10),#6);\n#12=COLOUR_RGB('',1.,0.,0.);\n#13=PRESENTATION_STYLE_ASSIGNMENT((#12));\n#14=STYLED_ITEM('',(#13),#10);\n#15=MECHANICAL_DESIGN_GEOMETRIC_PRESENTATION_REPRESENTATION('',(#14),#9);\nENDSEC;\nEND-ISO-10303-21;\n";
    let result = decode_source(source);
    let point = result
        .ir()
        .geometry
        .points
        .iter()
        .find(|p| p.id.as_str() == "step:data:point#10")
        .expect("decoded inch point");
    assert!((point.position().get().x - 25.4).abs() < EPS_LINEAR_UNCERTAINTY);
    assert!((result.ir().tolerances.linear.get() - 0.0254).abs() < EPS_LINEAR_UNCERTAINTY);
    assert!(result.report().losses.iter().all(|loss| {
        loss.code != StepLossCode::DocumentLengthUnitUnresolved.kind()
            && loss.code != StepLossCode::UncertaintyLengthAmbiguous.kind()
    }));
}

#[test]
fn simple_draughting_model_and_presentation_view_use_own_unit_contexts() {
    let source = "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('draughting units'),'2;1');\nFILE_NAME('drg-units','2026-08-18T00:00:00',('cadmpeg'),('cadmpeg'),'cadmpeg-step','','');\nFILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF'));\nENDSEC;\nDATA;\n#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));\n#2=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#1);\n#3=(CONVERSION_BASED_UNIT('INCH',#2) LENGTH_UNIT() NAMED_UNIT(*));\n#4=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));\n#5=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#4)) REPRESENTATION_CONTEXT('mm','3D'));\n#6=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#3,#4)) REPRESENTATION_CONTEXT('inch','3D'));\n#7=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#3,#4)) REPRESENTATION_CONTEXT('view','3D'));\n#10=CARTESIAN_POINT('mm pt',(1.,0.,0.));\n#11=SHAPE_REPRESENTATION('geom',(#10),#5);\n#12=CARTESIAN_POINT('inch pt',(1.,0.,0.));\n#13=DRAUGHTING_MODEL('draft',(#12),#6);\n#14=PRESENTATION_VIEW('view',(),#7);\nENDSEC;\nEND-ISO-10303-21;\n";
    let (scales, _losses) = unit_scales_of(source);
    assert_eq!(scales.length.get(&10), None);
    assert_eq!(
        scales.length.get(&12).copied().map(PositiveReal::get),
        Some(25.4)
    );
    let (exchange, _) =
        crate::test_support::with_service_context(source.as_bytes(), crate::parse::parse_inner)
            .expect("parse");
    let pres_only = crate::reader::geometry::presentation_only_contexts(&exchange);
    assert!(pres_only.contains(&7), "pres_only={pres_only:?}");
    assert!(!pres_only.contains(&6), "pres_only={pres_only:?}");
}

#[test]
fn absent_angle_unit_is_assumed_while_broken_angle_unit_is_unresolved() {
    let absent = crate::test_support::exchange::decode_inline(
        "#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));\n\
         #2=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1)) REPRESENTATION_CONTEXT('model','3D'));\n\
         #3=CARTESIAN_POINT('',(1.,0.,0.));",
    );
    assert!(crate::test_support::has_loss(
        &absent.report().losses,
        StepLossCode::DocumentAngleUnitAssumed.kind(),
        &[],
    ));
    assert!(!crate::test_support::has_loss(
        &absent.report().losses,
        StepLossCode::DocumentAngleUnitUnresolved.kind(),
        &[],
    ));

    let broken = crate::test_support::exchange::decode_inline(
        "#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));\n\
         #2=(NAMED_UNIT(*) PLANE_ANGLE_UNIT());\n\
         #3=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#2)) REPRESENTATION_CONTEXT('model','3D'));\n\
         #4=CARTESIAN_POINT('',(1.,0.,0.));",
    );
    assert!(crate::test_support::has_loss(
        &broken.report().losses,
        StepLossCode::DocumentAngleUnitUnresolved.kind(),
        &[],
    ));
}

#[test]
fn axis2_placement_3d_refuses_wrong_kind_axis_with_a_loss() {
    for axis in ["#1", ".T."] {
        let decoded = crate::test_support::exchange::decode_inline(&format!(
            "#1=CARTESIAN_POINT('',(0.,0.,0.));\n\
             #2=AXIS2_PLACEMENT_3D('',#1,{axis},$);\n\
             #3=PLANE('',#2);"
        ));
        assert!(decoded.ir().geometry.surfaces.is_empty(), "{axis}");
        assert!(crate::test_support::has_loss(
            &decoded.report().losses,
            cadmpeg_ir::unknown::part::Cause::Unreadable.kind(),
            &["#2", "axis"],
        ));
    }
}
