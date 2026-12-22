// SPDX-License-Identifier: Apache-2.0
//! Exact tabulated surface carrier tests.

use super::{
    assert_effective_version, constructed_surface, curve_geometry, point_on_curve, point_on_surface,
};
use crate::test_support::{
    assert_lossless, assert_valid_model, code_count, decode, first_nurbs_surface, nurbs_surface_at,
    GLOBAL_V4_0, GLOBAL_V5_0,
};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;

use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::math::Point3;

use crate::loss::IgesLossCode;
use crate::test_support::test_owned::{owned_test_file, OwnedTestEntity};
use crate::test_support::test_surface_fixtures::{
    tabulated_cylinder_file, tabulated_hyperbola_file, tabulated_hyperbola_file_with_global,
};
use crate::test_support::test_tabulated_surfaces::{
    placed_tabulated_hyperbola_file, placed_tabulated_hyperbola_file_with_global,
    placed_tabulated_line_file, placed_tabulated_line_file_with_global,
};

#[test]
fn decode_solves_a_tabulated_cylinder_as_an_exact_extrusion() {
    let result = decode(tabulated_cylinder_file());

    assert_eq!(result.ir().geometry.procedural_surfaces.len(), 1);
    let surface = first_nurbs_surface(&result);
    assert_eq!(
        nurbs_surface_at(surface, 0.5, 0.5),
        Ok(cadmpeg_ir::math::Point3::new(0.5, 0.0, 1.0))
    );
    assert_lossless(&result);
    assert_valid_model(result.ir());
}

#[test]
fn decode_solves_a_tabulated_surface_from_a_type_142_model_carrier() {
    let result = decode(owned_test_file(&[
        OwnedTestEntity::new(110, 0, "MODEL", "00010000", "110,0,0,0,1,0,0;"),
        OwnedTestEntity::new(108, 0, "PLANE", "00010000", "108,0,0,1,0,0,0,0,0,0;"),
        OwnedTestEntity::new(
            106,
            63,
            "PCURVE",
            "00010500",
            "106,1,5,0,0,0,1,0,1,1,0,1,0,0;",
        ),
        OwnedTestEntity::new(142, 0, "CURVSRF", "00010000", "142,0,3,5,1,3;"),
        OwnedTestEntity::new(122, 0, "TABULATE", "00000000", "122,7,0,1,0;"),
    ]));

    let procedural = result
        .ir()
        .geometry
        .procedural_surfaces
        .iter()
        .find(|surface| {
            result
                .ir()
                .geometry
                .procedural_surface_owner(&surface.id)
                .map(SurfaceId::as_str)
                == Some("iges:model:surface#D9")
        })
        .expect("Type 122 neutral carrier");
    let cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Extrusion(
        definition_payload,
    ) = procedural.definition()
    else {
        panic!("expected an extrusion definition");
    };
    let directrix = definition_payload.directrix();
    assert_eq!(directrix.as_str(), "iges:model:curve#D1");
    assert!(
        result.report().losses.is_empty(),
        "{:?}",
        result.report().losses
    );
}

#[test]
fn decode_solves_a_tabulated_surface_from_an_exact_hyperbola_directrix() {
    const EPS_TABULATED_POINT: f64 = 1.0e-12;

    let fixtures = [
        ("5.3", tabulated_hyperbola_file()),
        ("4.0", tabulated_hyperbola_file_with_global(GLOBAL_V4_0)),
        ("5.0", tabulated_hyperbola_file_with_global(GLOBAL_V5_0)),
    ];
    for (version, bytes) in fixtures {
        let result = decode(bytes);
        assert_effective_version(&result, version);
        let (surface, definition) = constructed_surface(&result, "iges:model:surface#D3");
        let ProceduralSurfaceDefinition::Extrusion(definition_payload_0) = definition else {
            panic!("expected an exact extrusion definition");
        };
        let directrix = definition_payload_0.directrix();
        let Some(parameter_interval) = &definition_payload_0.parameter_interval() else {
            panic!("expected an exact extrusion definition");
        };
        let direction = definition_payload_0.direction();
        let Some(native_position) = &definition_payload_0.native_position() else {
            panic!("expected an exact extrusion definition");
        };
        assert_eq!(directrix.as_str(), "iges:model:curve#D1");
        assert_eq!(
            *native_position,
            Point3::new(3.086_161_269_630_487, 3.525_603_580_931_404, 2.0)
        );
        let directrix_geometry = curve_geometry(&result, directrix);
        assert!(matches!(
            directrix_geometry,
            cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Hyperbola(_))
        ));
        let parameter = parameter_interval[0].midpoint(parameter_interval[1]);
        let directrix_point = point_on_curve(directrix_geometry, parameter);
        let surface_point = point_on_surface(&result, &surface.id, parameter, 1.0);
        assert!(
            surface_point.distance(directrix_point.translated(direction.get(), 1.0))
                < EPS_TABULATED_POINT
        );
        assert_eq!(
            code_count(result.report(), IgesLossCode::GeometryNotProjected),
            0,
            "{:#?}",
            result.report().losses
        );
        assert_valid_model(result.ir());
    }
}

#[test]
fn decode_places_a_tabulated_surface_and_its_exact_directrix() {
    const EPS_PLACED_TABULATED_POINT: f64 = 1.0e-12;

    let fixtures = [
        ("5.3", placed_tabulated_hyperbola_file()),
        (
            "4.0",
            placed_tabulated_hyperbola_file_with_global(GLOBAL_V4_0),
        ),
        (
            "5.0",
            placed_tabulated_hyperbola_file_with_global(GLOBAL_V5_0),
        ),
    ];
    for (version, bytes) in fixtures {
        let result = decode(bytes);
        assert_effective_version(&result, version);
        let (surface, definition) = constructed_surface(&result, "iges:model:surface#D5");
        let ProceduralSurfaceDefinition::Extrusion(definition_payload_0) = definition else {
            panic!("expected an exact placed extrusion definition");
        };
        let directrix = definition_payload_0.directrix();
        let Some(parameter_interval) = &definition_payload_0.parameter_interval() else {
            panic!("expected an exact placed extrusion definition");
        };
        let direction = definition_payload_0.direction();
        let Some(native_position) = &definition_payload_0.native_position() else {
            panic!("expected an exact placed extrusion definition");
        };
        assert_eq!(directrix.as_str(), "iges:model:curve#D5-placed-directrix");
        assert!(
            native_position.distance(Point3::new(
                13.086_161_269_630_487,
                23.525_603_580_931_404,
                32.0,
            )) < EPS_PLACED_TABULATED_POINT
        );
        let directrix_geometry = curve_geometry(&result, directrix);
        assert!(matches!(
            directrix_geometry,
            cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Transformed(_))
        ));
        let parameter = parameter_interval[0].midpoint(parameter_interval[1]);
        let directrix_point = point_on_curve(directrix_geometry, parameter);
        let surface_point = point_on_surface(&result, &surface.id, parameter, 1.0);
        assert!(
            surface_point.distance(directrix_point.translated(direction.get(), 1.0))
                < EPS_PLACED_TABULATED_POINT
        );
        assert_eq!(
            code_count(result.report(), IgesLossCode::GeometryNotProjected),
            0,
            "{:#?}",
            result.report().losses
        );
        assert_valid_model(result.ir());
    }
}

#[test]
fn decode_places_a_nurbs_tabulated_surface_and_its_exact_directrix() {
    let fixtures = [
        ("5.3", placed_tabulated_line_file()),
        ("4.0", placed_tabulated_line_file_with_global(GLOBAL_V4_0)),
        ("5.0", placed_tabulated_line_file_with_global(GLOBAL_V5_0)),
    ];
    for (version, bytes) in fixtures {
        let result = decode(bytes);
        assert_effective_version(&result, version);
        let surface = result
            .ir()
            .geometry
            .surfaces
            .iter()
            .find(|surface| surface.id.as_str() == "iges:model:surface#D5")
            .expect("placed NURBS tabulated surface");
        assert!(matches!(
            surface.geometry.solved_cache(),
            Some(SolvedSurfaceGeometry::Nurbs(_))
        ));
        let procedural = result
            .ir()
            .geometry
            .procedural_surfaces
            .iter()
            .find(|procedural| {
                result
                    .ir()
                    .geometry
                    .procedural_surface_owner(&procedural.id)
                    == Some(&surface.id)
            })
            .expect("placed NURBS tabulated construction");
        let cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Extrusion(
            definition_payload_0,
        ) = procedural.definition()
        else {
            panic!("expected an exact placed NURBS extrusion definition");
        };
        let directrix = definition_payload_0.directrix();
        let direction = definition_payload_0.direction();
        let Some(native_position) = &definition_payload_0.native_position() else {
            panic!("expected an exact placed NURBS extrusion definition");
        };
        assert_eq!(directrix.as_str(), "iges:model:curve#D5-placed-directrix");
        assert_eq!(*direction, cadmpeg_ir::math::Vector3::new(0.0, 0.0, 2.0));
        assert_eq!(*native_position, Point3::new(10.0, 20.0, 32.0));
        let directrix_geometry = curve_geometry(&result, directrix);
        assert!(matches!(
            directrix_geometry,
            cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(_))
        ));
        assert_eq!(
            cadmpeg_ir::eval::decode::curve_point(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                directrix_geometry,
                0.5
            )
            .map(cadmpeg_ir::units::FinitePoint3::get),
            Ok(Point3::new(10.5, 20.0, 30.0))
        );
        assert_eq!(
            cadmpeg_ir::eval::decode::surface_point(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                &surface.geometry,
                0.5,
                0.5
            )
            .map(cadmpeg_ir::units::FinitePoint3::get),
            Ok(Point3::new(10.5, 20.0, 31.0))
        );
        assert_eq!(
            code_count(result.report(), IgesLossCode::GeometryNotProjected),
            0,
            "{:#?}",
            result.report().losses
        );
        assert_valid_model(result.ir());
    }
}
