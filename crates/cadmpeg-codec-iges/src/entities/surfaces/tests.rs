// SPDX-License-Identifier: Apache-2.0

use crate::test_support::{
    assert_lossless, assert_valid_model, code_count, decode, first_nurbs_surface, nurbs_curve_at,
    nurbs_surface_at, reports_text, GLOBAL_V4_0, GLOBAL_V5_0,
};
use cadmpeg_ir::geometry::SolvedCurveGeometry;

use std::io::Cursor;

use cadmpeg_core::decode::DecodeArena;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::decode::DecodePolicy;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Codec;
use cadmpeg_ir::codec::DecodeOptions;
use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::Curve;
use cadmpeg_ir::geometry::CurveGeometry;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::geometry::Surface;
use cadmpeg_ir::geometry::SurfaceGeometry;
use cadmpeg_ir::ids::CurveId;
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::topology::Edge;
use cadmpeg_ir::topology::Point;
use cadmpeg_ir::topology::Vertex;
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::CadIr;

use crate::loss::IgesLossCode;

use crate::test_support::test_owned::owned_test_file;
use crate::test_support::test_owned::owned_test_file_with_fields;
use crate::test_support::test_owned::owned_test_file_with_global;
use crate::test_support::test_owned::owned_test_file_with_global_and_line_fonts;
use crate::test_support::test_owned::DirectoryFields;
use crate::test_support::test_owned::OwnedTestEntity;
use crate::test_support::test_owned::FIXTURE_GLOBAL;
use crate::test_support::test_procedural_surfaces::interval_certified_linear_bezier_ruled_surface_file;
use crate::test_support::test_surface_fixtures::circular_ruled_surface_file;
use crate::test_support::test_surface_fixtures::composite_ruled_surface_file;
use crate::test_support::test_surface_fixtures::composite_tabulated_cylinder_file;
use crate::test_support::test_surface_fixtures::ellipse_surface_of_revolution_file;
use crate::test_support::test_surface_fixtures::hyperbola_surface_of_revolution_file;
use crate::test_support::test_surface_fixtures::hyperbola_surface_of_revolution_file_with_global;
use crate::test_support::test_surface_fixtures::line_surface_of_revolution_file;
use crate::test_support::test_surface_fixtures::line_surface_of_revolution_file_with_global;
use crate::test_support::test_surface_fixtures::offset_nurbs_surface_file;
use crate::test_support::test_surface_fixtures::rational_ruled_surface_file;
use crate::test_support::test_surface_fixtures::trimmed_surface_of_revolution_file;

use crate::IgesCodec;

const EPS_RATIONAL_RULED: f64 = 1.0e-10;
const EPS_LINEAR_BEZIER_RULED: f64 = 1.0e-5;

use super::revolution_turn;

#[track_caller]
fn assert_effective_version(result: &DecodeResult, version: &str) {
    assert_eq!(
        result.report().dialects().unwrap().primary().declared()["effective_version"],
        version
    );
}

#[track_caller]
fn constructed_surface<'a>(
    result: &'a DecodeResult,
    id: &str,
) -> (&'a Surface, &'a ProceduralSurfaceDefinition) {
    let geometry = &result.ir().geometry;
    let surface = geometry
        .surfaces
        .iter()
        .find(|surface| surface.id.as_str() == id)
        .unwrap_or_else(|| panic!("no surface {id}"));
    let SurfaceGeometry::Procedural { construction, .. } = &surface.geometry else {
        panic!("expected a construction-backed surface at {id}");
    };
    let procedural = geometry
        .procedural_surfaces
        .iter()
        .find(|procedural| procedural.id == *construction)
        .unwrap_or_else(|| panic!("no construction of {id}"));
    (surface, procedural.definition())
}

#[track_caller]
fn curve_geometry<'a>(result: &'a DecodeResult, id: &CurveId) -> &'a CurveGeometry {
    &result
        .ir()
        .geometry
        .curves
        .iter()
        .find(|curve| curve.id == *id)
        .unwrap_or_else(|| panic!("no curve {id:?}"))
        .geometry
}

#[track_caller]
fn point_on_curve(geometry: &CurveGeometry, parameter: f64) -> FinitePoint3 {
    cadmpeg_ir::eval::decode::curve_point(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        geometry,
        parameter,
    )
    .expect("directrix evaluates")
}

#[track_caller]
fn point_on_surface(result: &DecodeResult, id: &SurfaceId, u: f64, v: f64) -> FinitePoint3 {
    let index = cadmpeg_ir::index::ModelIndex::build(result.ir());
    cadmpeg_ir::eval::model_surface_point_by_id(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        &index,
        id,
        u,
        v,
    )
    .expect("surface evaluates")
}

fn type128_surface_with_closure(
    global: &[u8],
    closed_u: i64,
    closed_v: i64,
    poles: &str,
) -> Vec<u8> {
    let parameters =
        format!("128,1,1,1,1,{closed_u},{closed_v},1,0,0,0,0,1,1,0,0,1,1,1,1,1,1,{poles},0,1,0,1;");
    owned_test_file_with_global_and_line_fonts(
        &[OwnedTestEntity::new(
            128, 0, "SURFACE", "00000000", parameters,
        )],
        global,
        &[(1, 1)],
    )
}

#[track_caller]
fn assert_ruled_between<const N: usize>(
    surface: &cadmpeg_ir::geometry::nurbs::NurbsSurface,
    rails: [&NurbsCurve; 2],
    second_rate: f64,
    samples: [(f64, f64); N],
) {
    for (u, v) in samples {
        let first_point = nurbs_curve_at(rails[0], u).expect("first rail point");
        let second_point = nurbs_curve_at(rails[1], second_rate * u).expect("second rail point");
        let expected = Point3::new(
            (1.0 - v) * first_point.x + v * second_point.x,
            (1.0 - v) * first_point.y + v * second_point.y,
            (1.0 - v) * first_point.z + v * second_point.z,
        );
        let actual = nurbs_surface_at(surface, u, v).expect("ruled surface point");
        assert!(
            actual.distance(expected) <= EPS_RATIONAL_RULED,
            "({u}, {v})"
        );
    }
}

#[test]
fn decode_type_140_uses_the_bounded_support_midpoint_normal() {
    // The saddle z = uv has the normal (-1, -1, 2)/√6 at the middle of its
    // domain and (0, 0, 1) at its origin.
    let result = decode(offset_nurbs_surface_file(
        "-0.4082482904638631D0,-0.4082482904638631D0,0.8164965809277261D0",
    ));
    let (surface, definition) = constructed_surface(&result, "iges:model:surface#D3");
    let ProceduralSurfaceDefinition::Offset(offset) = definition else {
        panic!("{definition:?}");
    };
    assert_eq!(offset.support().as_str(), "iges:model:surface#D1");
    assert_eq!(offset.distance().get(), 1.0);
    assert!(surface.geometry.solved().is_none());
    let point = point_on_surface(&result, &surface.id, 0.0, 0.0);
    assert_eq!(point.get(), Point3::new(0.0, 0.0, 1.0));
    assert_lossless(&result);
    assert_valid_model(result.ir());

    // Not that normal, but on its side of the support.
    let result = decode(offset_nurbs_surface_file("0,0,1"));
    let point = point_on_surface(&result, &surface.id, 0.0, 0.0);
    assert_eq!(point.get(), Point3::new(0.0, 0.0, 1.0));
    let losses = &result.report().losses;
    assert_eq!(losses.len(), 1, "{losses:#?}");
    assert_eq!(losses[0].code, IgesLossCode::OffsetSideAssumed.kind());
}

#[test]
fn an_offset_indicator_that_is_no_support_normal_selects_the_likely_side() {
    for (indicator, distance, height) in [
        ("0,0,0", 2, 2.0),
        (".6,.8,0", 2, 2.0),
        ("0,0,.5", 2, 2.0),
        ("0,0,-.5", 2, -2.0),
        ("0,0,0", -2, -2.0),
        ("0,0,-.5", -2, 2.0),
    ] {
        let result = decode(owned_test_file(&[
            OwnedTestEntity::new(128, 0, "SUPPORT", "00000000", UNIT_SQUARE),
            OwnedTestEntity::new(
                140,
                0,
                "OFFSET",
                "00000000",
                format!("140,{indicator},{distance},1;"),
            ),
        ]));

        let id = SurfaceId::try_from("iges:model:surface#D3").unwrap();
        assert_eq!(
            point_on_surface(&result, &id, 0.0, 0.0).get(),
            Point3::new(0.0, 0.0, height),
            "{indicator} {distance}"
        );
        let losses = &result.report().losses;
        assert_eq!(losses.len(), 1, "{losses:#?}");
        assert_eq!(losses[0].code, IgesLossCode::OffsetSideAssumed.kind());
        let side = if height < 0.0 { "negative" } else { "positive" };
        assert!(
            losses[0].message.contains(&format!("the {side} side")),
            "{}",
            losses[0].message
        );
        assert_valid_model(result.ir());
    }
}

/// The offset by 2 along z of a support in the plane z = 0, under a quarter
/// turn about x, a mirror in z, and no motion. Only a motion needs a copy of
/// the support.
#[test]
fn a_type_140_matrix_places_the_offset() {
    let supports = [(128, UNIT_SQUARE), (108, "108,0,0,1,0,0,0,0,0,0;")];
    let matrices = [
        (0, "124,1,0,0,10,0,0,-1,0,0,1,0,0;", [10.0, -2.0, 0.0], 3),
        (1, "124,1,0,0,10,0,1,0,0,0,0,-1,0;", [10.0, 0.0, -2.0], 3),
        (0, "124,1,0,0,0,0,1,0,0,0,0,1,0;", [0.0, 0.0, 2.0], 2),
    ];
    for (entity_type, support) in supports {
        for (form, matrix, [x, y, z], surfaces) in matrices {
            let result = decode(owned_test_file_with_fields(
                &[
                    OwnedTestEntity::new(entity_type, 0, "SUPPORT", "00000000", support),
                    OwnedTestEntity::new(124, form, "PLACE", "00010000", matrix),
                    OwnedTestEntity::new(140, 0, "OFFSET", "00000000", "140,0,0,1,2,1;"),
                ],
                FIXTURE_GLOBAL,
                DirectoryFields {
                    transforms: &[(5, 3)],
                    ..DirectoryFields::default()
                },
            ));

            let id = SurfaceId::try_from("iges:model:surface#D5").unwrap();
            assert_eq!(
                point_on_surface(&result, &id, 0.0, 0.0).get(),
                Point3::new(x, y, z),
                "{entity_type} {matrix}"
            );
            assert_eq!(result.ir().geometry.surfaces.len(), surfaces);
            assert_lossless(&result);
            assert_valid_model(result.ir());
        }
    }
}

/// A Type 144 face at Directory sequence 15 on `second`, a Type 140 that the
/// matrix moves by `shift` along z. Its support is `support` or the offset by 1
/// from it. The boundary is a rectangle at `height` and states both curves as equal.
fn face_on_an_offset(support: (i64, &str), second: &str, shift: i64, height: i64) -> DecodeResult {
    let model = format!("106,1,5,{height},0.5,0.25,1.5,0.25,1.5,0.75,0.5,0.75,0.5,0.25;");
    let pcurve = "106,1,5,0,0.25,0.25,0.75,0.25,0.75,0.75,0.25,0.75,0.25,0.25;";
    let matrix = format!("124,1,0,0,0,0,1,0,0,0,0,1,{shift};");
    decode(owned_test_file_with_fields(
        &[
            OwnedTestEntity::new(110, 0, "LINE", "00010000", "110,0,0,0,2,0,0;"),
            OwnedTestEntity::new(support.0, 0, "SUPPORT", "00010000", support.1),
            OwnedTestEntity::new(140, 0, "FIRST", "00010000", "140,0,0,1,1,3;"),
            OwnedTestEntity::new(140, 0, "SECOND", "00010000", second),
            OwnedTestEntity::new(106, 63, "MODEL", "00010000", model),
            OwnedTestEntity::new(106, 63, "PCURVE", "00010500", pcurve),
            OwnedTestEntity::new(142, 0, "ON_SURF", "00010000", "142,0,7,11,9,3;"),
            OwnedTestEntity::new(144, 0, "TRIMMED", "00000000", "144,7,1,0,13;"),
            OwnedTestEntity::new(124, 0, "PLACE", "00010000", matrix),
        ],
        FIXTURE_GLOBAL,
        DirectoryFields {
            transforms: &[(7, 17)],
            ..DirectoryFields::default()
        },
    ))
}

/// The rectangle from the origin to (2, 1), as a tabulated cylinder over a line
/// and as a spline surface, both with source parameters from 0 to 1. A face on
/// an offset of it, on an offset of that offset, and on a shifted offset states
/// its boundary in the parameters of the rectangle.
#[test]
fn a_boundary_on_an_offset_states_the_parameters_of_the_support() {
    let cylinder = (122, "122,1,0,1,0;");
    let spline = (
        128,
        "128,1,1,1,1,0,0,1,0,0,0,0,1,1,0,0,1,1,1,1,1,1,0,0,0,2,0,0,0,1,0,2,1,0,0,1,0,1;",
    );
    for (support, second, shift, height) in [
        (cylinder, "140,0,0,1,1,5;", 0, 2),
        (cylinder, "140,0,0,1,3,3;", 0, 3),
        (spline, "140,0,0,1,1,5;", 0, 2),
        (spline, "140,0,0,1,2,3;", 10, 12),
    ] {
        let result = face_on_an_offset(support, second, shift, height);
        let geometry = &result.ir().geometry;
        assert_eq!(
            geometry.faces.len(),
            1,
            "{} {second}: {:#?}",
            support.0,
            result.report().losses
        );
        assert_eq!(geometry.faces[0].surface.as_str(), "iges:model:surface#D7");
        assert!(geometry
            .coedges
            .iter()
            .all(|coedge| !coedge.pcurves.is_empty()));
        assert_lossless(&result);
        assert_valid_model(result.ir());
    }
}

/// The active parameters of the support start inside the boundary.
#[test]
fn a_boundary_on_a_placed_offset_stays_in_the_domain_of_the_support() {
    let support = (
        128,
        "128,1,1,1,1,0,0,1,0,0,0,0,1,1,0,0,1,1,1,1,1,1,0,0,0,2,0,0,0,1,0,2,1,0,0.375,1,0,1;",
    );
    for (second, shift, height) in [("140,0,0,1,2,3;", 0, 2), ("140,0,0,1,2,3;", 10, 12)] {
        let result = face_on_an_offset(support, second, shift, height);
        assert!(result.ir().geometry.faces.is_empty());
        assert!(reports_text(
            result.report(),
            IgesLossCode::BoundaryPcurveOutsideSupportDomain,
            "declared support parameter bounds"
        ));
    }
}

/// A placed offset of a square with parameters from 1 to 2, and of a half
/// cylinder. The indicator of the half cylinder points against the normal in
/// the middle, and along the normal at the start.
#[test]
fn an_offset_of_a_placed_offset_reads_its_indicator_in_the_middle() {
    let square = "128,1,1,1,1,0,0,1,0,0,1,1,2,2,1,1,2,2,1,1,1,1,0,0,0,1,0,0,0,1,0,1,1,0,1,2,1,2;";
    let turn = "120,3,1,0,3.141592653589793;";
    for (entity_type, support, indicator, side) in
        [(128, square, "0,0,1", 1.0), (120, turn, "-1,2,0", -1.0)]
    {
        let result = decode(owned_test_file_with_fields(
            &[
                OwnedTestEntity::new(110, 0, "LINE", "00010000", "110,5,0,0,5,0,1;"),
                OwnedTestEntity::new(110, 0, "AXIS", "00010000", "110,0,0,0,0,0,1;"),
                OwnedTestEntity::new(entity_type, 0, "SUPPORT", "00000000", support),
                OwnedTestEntity::new(140, 0, "FIRST", "00000000", format!("140,{indicator},1,5;")),
                OwnedTestEntity::new(
                    140,
                    0,
                    "SECOND",
                    "00000000",
                    format!("140,{indicator},1,7;"),
                ),
                OwnedTestEntity::new(124, 0, "PLACE", "00010000", "124,1,0,0,0,0,1,0,0,0,0,1,9;"),
            ],
            FIXTURE_GLOBAL,
            DirectoryFields {
                transforms: &[(7, 11)],
                ..DirectoryFields::default()
            },
        ));

        let (_, definition) = constructed_surface(&result, "iges:model:surface#D9");
        let ProceduralSurfaceDefinition::Offset(offset) = definition else {
            panic!("{definition:?}");
        };
        assert_eq!(offset.distance().get(), side);
        assert!(result
            .report()
            .losses
            .iter()
            .all(|loss| loss.code == IgesLossCode::OffsetSideAssumed.kind()));
        assert_valid_model(result.ir());
    }
}

const UNIT_SQUARE: &str =
    "128,1,1,1,1,0,0,1,0,0,0,0,1,1,0,0,1,1,1,1,1,1,0,0,0,1,0,0,0,1,0,1,1,0,0,1,0,1;";

#[test]
fn an_offset_finds_a_support_that_comes_later_in_the_directory() {
    let result = decode(owned_test_file(&[
        OwnedTestEntity::new(140, 0, "TOP", "00000000", "140,0,0,-1,5,3;"),
        OwnedTestEntity::new(140, 0, "MIDDLE", "00010000", "140,0,0,1,2,5;"),
        OwnedTestEntity::new(128, 0, "BASE", "00010000", UNIT_SQUARE),
        OwnedTestEntity::new(140, 0, "FIRST", "00000000", "140,0,0,1,7,3;"),
    ]));

    for (id, height) in [
        ("iges:model:surface#D1", -3.0),
        ("iges:model:surface#D3", 2.0),
        ("iges:model:surface#D7", 9.0),
    ] {
        let id = SurfaceId::try_from(id).unwrap();
        assert_eq!(
            point_on_surface(&result, &id, 0.25, 0.5).get(),
            Point3::new(0.25, 0.5, height)
        );
    }
    assert_lossless(&result);
    assert_valid_model(result.ir());
}

#[test]
fn offsets_of_each_other_are_given_up() {
    let result = decode(owned_test_file(&[
        OwnedTestEntity::new(140, 0, "FIRST", "00000000", "140,0,0,1,1,3;"),
        OwnedTestEntity::new(140, 0, "SECOND", "00000000", "140,0,0,1,1,1;"),
        OwnedTestEntity::new(128, 0, "KEPT", "00000000", UNIT_SQUARE),
    ]));

    let surfaces = &result.ir().geometry.surfaces;
    assert_eq!(surfaces.len(), 1);
    assert_eq!(surfaces[0].id.as_str(), "iges:model:surface#D5");
    crate::test_support::assert_gives_up(result.report(), &[("entity", 1)]);
    let message = &result.report().losses[0].message;
    assert!(
        message.contains("offset support surface is missing")
            && message.ends_with("dropped=[iges:model:surface#D3]"),
        "{message}"
    );
}

#[test]
fn an_offset_distance_that_overflows_gives_up_only_its_surface() {
    let global = String::from_utf8(FIXTURE_GLOBAL.to_vec())
        .unwrap()
        .replace("1.0,2,2HMM", "1.0,1,4HINCH");
    for support in [
        OwnedTestEntity::new(128, 0, "SUPPORT", "00000000", UNIT_SQUARE),
        OwnedTestEntity::new(108, 0, "SUPPORT", "00000000", "108,0,0,1,0,0,0,0,0,0;"),
    ] {
        let result = decode(owned_test_file_with_global(
            &[
                support,
                OwnedTestEntity::new(140, 0, "OFFSET", "00000000", "140,0,0,1,1D308,1;"),
            ],
            global.as_bytes(),
        ));

        let surfaces = &result.ir().geometry.surfaces;
        assert_eq!(surfaces.len(), 1);
        assert_eq!(surfaces[0].id.as_str(), "iges:model:surface#D1");
        assert!(reports_text(
            result.report(),
            IgesLossCode::GeometryNotProjected,
            "non-finite offset distance"
        ));
        crate::test_support::assert_gives_up(result.report(), &[("entity", 3)]);
    }
}

fn curve_on_surface(model: OwnedTestEntity) -> [OwnedTestEntity; 4] {
    [
        model,
        OwnedTestEntity::new(108, 0, "PLANE", "00010000", "108,0,0,1,0,0,0,0,0,0;"),
        OwnedTestEntity::new(
            106,
            63,
            "PCURVE",
            "00010500",
            "106,1,5,0,0,0,1,0,1,1,0,1,0,0;",
        ),
        OwnedTestEntity::new(142, 0, "CURVSRF", "00010000", "142,0,3,5,1,3;"),
    ]
}

#[test]
fn a_ruled_surface_takes_the_model_curve_of_a_type_142_rail() {
    let mut entities = Vec::from(curve_on_surface(OwnedTestEntity::new(
        110,
        0,
        "MODEL",
        "00010000",
        "110,0,0,0,1,0,0;",
    )));
    entities.extend([
        OwnedTestEntity::new(110, 0, "RAIL", "00010000", "110,0,0,4,1,0,4;"),
        OwnedTestEntity::new(118, 0, "RULED", "00000000", "118,7,9,0,0;"),
    ]);
    let result = decode(owned_test_file(&entities));

    let (surface, definition) = constructed_surface(&result, "iges:model:surface#D11");
    let ProceduralSurfaceDefinition::Ruled { first, second, .. } = definition else {
        panic!("{definition:?}");
    };
    assert_eq!(first.as_str(), "iges:model:curve#D1");
    assert_eq!(second.as_str(), "iges:model:curve#D9");
    assert_eq!(
        nurbs_surface_at(first_nurbs_surface(&result), 0.5, 0.5),
        Ok(Point3::new(0.5, 0.0, 2.0)),
        "{surface:?}"
    );
    assert_valid_model(result.ir());
}

/// A quadratic rail over `[0, 1]` through the plane of height `z`.
fn curved_rail(poles: [[f64; 2]; 3], z: f64) -> OwnedTestEntity {
    let poles: String = poles
        .iter()
        .flat_map(|[x, y]| [x, y, &z].map(|value| format!("{value},")))
        .collect();
    OwnedTestEntity::new(
        126,
        0,
        "RAIL",
        "00010000",
        format!("126,2,2,0,0,1,0,0,0,0,1,1,1,1,1,1,{poles}0,1,0,0,1;"),
    )
}

const RAIL_POLES: [[f64; 2]; 3] = [[0.0, 0.0], [1.0, 2.0], [3.0, 0.0]];

#[test]
fn rails_that_are_translates_rule_a_surface_of_equal_arc_length() {
    let mut reversed = RAIL_POLES;
    reversed.reverse();
    for (second, direction) in [(RAIL_POLES, 0), (reversed, 1)] {
        let result = decode(owned_test_file(&[
            curved_rail(RAIL_POLES, 0.0),
            curved_rail(second, 4.0),
            OwnedTestEntity::new(
                118,
                0,
                "RULED",
                "00000000",
                format!("118,1,3,{direction},0;"),
            ),
        ]));
        assert_eq!(
            nurbs_surface_at(first_nurbs_surface(&result), 0.25, 0.5),
            Ok(Point3::new(0.5625, 0.75, 2.0))
        );
        assert_valid_model(result.ir());
    }

    let mut other = RAIL_POLES;
    other[1][0] = 1.1;
    let result = decode(owned_test_file(&[
        curved_rail(RAIL_POLES, 0.0),
        curved_rail(other, 4.0),
        OwnedTestEntity::new(118, 0, "RULED", "00000000", "118,1,3,0,0;"),
    ]));
    assert!(result.ir().geometry.surfaces.is_empty());
}

/// The carrier of the surface has the parameters of its rails, and the source
/// parameters are fractions of their arc lengths.
#[test]
fn a_parameter_curve_on_a_surface_of_equal_arc_length_is_not_read() {
    let face = |preference: u8| {
        decode(owned_test_file(&[
            curved_rail(RAIL_POLES, 0.0),
            curved_rail(RAIL_POLES, 4.0),
            OwnedTestEntity::new(118, 0, "RULED", "00010000", "118,1,3,0,0;"),
            OwnedTestEntity::new(110, 0, "END", "00010000", "110,3,0,0,3,0,4;"),
            curved_rail([RAIL_POLES[2], RAIL_POLES[1], RAIL_POLES[0]], 4.0),
            OwnedTestEntity::new(110, 0, "START", "00010000", "110,0,0,4,0,0,0;"),
            OwnedTestEntity::new(102, 0, "MODEL", "00010000", "102,4,1,7,9,11;"),
            OwnedTestEntity::new(
                106,
                63,
                "PCURVE",
                "00010500",
                "106,1,5,0,0,0,1,0,1,1,0,1,0,0;",
            ),
            OwnedTestEntity::new(
                142,
                0,
                "ONSURF",
                "00010000",
                format!("142,0,5,15,13,{preference};"),
            ),
            OwnedTestEntity::new(144, 0, "TRIMMED", "00000000", "144,5,1,0,17;"),
        ]))
    };
    let result = face(2);
    assert_eq!(
        result.ir().geometry.faces.len(),
        1,
        "{:#?}",
        result.report().losses
    );
    assert!(result
        .ir()
        .geometry
        .coedges
        .iter()
        .all(|coedge| coedge.pcurves.is_empty()));
    assert_valid_model(result.ir());
    assert!(face(1).ir().geometry.faces.is_empty());
}

#[test]
fn a_revolution_names_the_model_curve_of_a_type_142_generatrix() {
    let mut entities = Vec::from(curve_on_surface(OwnedTestEntity::new(
        126,
        0,
        "MODEL",
        "00010000",
        "126,1,1,1,0,1,0,0,0,1,1,1,1,2,0,0,3,0,0,0,1,0,1,0;",
    )));
    entities.extend([
        OwnedTestEntity::new(110, 0, "AXIS", "00010000", "110,0,0,0,0,0,1;"),
        OwnedTestEntity::new(120, 0, "REVOLVE", "00000000", "120,9,7,0,1.5;"),
    ]);
    let result = decode(owned_test_file(&entities));

    let (_, definition) = constructed_surface(&result, "iges:model:surface#D11");
    let ProceduralSurfaceDefinition::Revolution(revolution) = definition else {
        panic!("{definition:?}");
    };
    assert_eq!(revolution.directrix().as_str(), "iges:model:curve#D1");
    assert_valid_model(result.ir());
}

#[test]
fn decode_skips_a_nurbs_surface_over_its_pole_limit() {
    let decoded = decode(owned_test_file(&[OwnedTestEntity::new(
        128,
        0,
        "SURFACE",
        "00000000",
        "128,1000,1000,1,1,0,0,0,0,0;",
    )]));

    assert!(decoded.ir().geometry.surfaces.is_empty());
    assert!(reports_text(
        decoded.report(),
        IgesLossCode::GeometryNotProjected,
        "surface pole count exceeds 1000000"
    ));
    crate::test_support::assert_gives_up(decoded.report(), &[("entity", 1)]);
}

#[test]
fn project_skips_a_revolution_surface_over_its_pole_limit() {
    let pole_count = 111_112_usize;
    let last = u32::try_from(pole_count - 1).unwrap();
    assert!(super::revolution_pole_count_exceeds_limit(pole_count, 9));
    assert!(!super::revolution_pole_count_exceeds_limit(2, 9));

    let bytes = owned_test_file(&[
        OwnedTestEntity::new(110, 0, "AXIS", "00010000", "110,0,0,0,0,0,1;"),
        OwnedTestEntity::new(
            126,
            0,
            "PROFILE",
            "00010000",
            "126,1,1,1,0,1,0,0,0,1,1,1,1,1,1,0,0,0,1,0,0,0,0,1;",
        ),
        OwnedTestEntity::new(
            120,
            0,
            "REVOLVE",
            "00000000",
            "120,1,3,0,6.283185307179586;",
        ),
    ]);
    let scan = crate::card::scan(&bytes).unwrap();
    let (global, _) = crate::test_support::parse_global(&scan).unwrap();
    let (directory, parameters) = crate::test_support::with_service_context(&bytes, |ctx| {
        let (directory, quarantined) = crate::directory::parse(&scan, global.global_table(), ctx)?;
        let parameters = crate::parameter::assemble(&scan, &directory, &quarantined, &global)?;
        Ok::<_, CodecError>((directory, parameters))
    })
    .unwrap();

    let mut knots = vec![0.0, 0.0];
    for index in 1..last {
        knots.push(f64::from(index));
    }
    knots.push(f64::from(last));
    knots.push(f64::from(last));
    let mut points = Vec::new();
    for index in 0..pole_count {
        let x = f64::from(u32::try_from(index).unwrap());
        points.push(Point3::new(x, 0.0, 0.0));
    }
    let generatrix = NurbsCurve::from_lanes(1, knots, points, None, false).unwrap();
    let interval = [0.0, f64::from(last)];

    let axis_id = crate::ids::curve(&crate::ids::Stem::directory(1_u32));
    let generatrix_id = crate::ids::curve(&crate::ids::Stem::directory(3_u32));
    let generatrix_stem = crate::ids::Stem::directory(3_u32);
    let start_point = crate::ids::point(&generatrix_stem.tail(crate::ids::Word::Start));
    let end_point = crate::ids::point(&generatrix_stem.tail(crate::ids::Word::End));
    let start_vertex = crate::ids::vertex(&generatrix_stem.tail(crate::ids::Word::Start));
    let end_vertex = crate::ids::vertex(&generatrix_stem.tail(crate::ids::Word::End));
    let edge_id = crate::ids::edge(&generatrix_stem);

    let mut ir = CadIr::empty();
    ir.geometry.curves.push(Curve::new(
        axis_id,
        CurveGeometry::Solved(SolvedCurveGeometry::Line(
            cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
            )
            .unwrap(),
        )),
    ));
    ir.geometry.curves.push(Curve::new(
        generatrix_id.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(generatrix)),
    ));
    ir.geometry.points.extend([
        Point::new(
            start_point.clone(),
            FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
            None,
        ),
        Point::new(
            end_point.clone(),
            FinitePoint3::new(Point3::new(f64::from(last), 0.0, 0.0)).unwrap(),
            None,
        ),
    ]);
    ir.geometry.vertices.extend([
        Vertex::new(start_vertex.clone(), start_point),
        Vertex::new(end_vertex.clone(), end_point),
    ]);
    ir.geometry.edges.push(Edge {
        ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
            start_vertex,
            end_vertex,
        )),
        ..Edge::new(
            edge_id,
            cadmpeg_ir::topology::EdgeCarrier::new(Some(generatrix_id), Some(interval)).unwrap(),
        )
    });

    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let outcome = super::project(
        &mut ir,
        &directory,
        &parameters.records,
        &global.length_context().unwrap(),
        &ctx,
        &mut super::super::geometry::SourceSequences::default(),
    )
    .unwrap();

    assert!(ir.geometry.surfaces.is_empty());
    assert!(!outcome.decoded.contains(&5_u32));
    assert!(outcome.losses.iter().any(|loss| {
        loss.code == IgesLossCode::GeometryNotProjected.kind()
            && loss
                .message
                .contains("revolution pole count exceeds 1000000")
    }));
}

#[test]
fn a_revolution_turn_canonicalizes_a_full_sweep_with_decimal_roundoff() {
    let turn = revolution_turn([0.0, std::f64::consts::TAU + std::f64::consts::TAU * 5.0e-13])
        .expect("a near-full finite sweep has an exact rational basis");

    assert_eq!(turn.poles().count(), 9);
    assert_eq!(turn.knots().last(), Some(&std::f64::consts::TAU));
}

#[test]
fn decode_projects_an_interval_certified_linear_bezier_ruled_surface() {
    let result = decode(interval_certified_linear_bezier_ruled_surface_file());

    assert_eq!(result.ir().geometry.procedural_surfaces.len(), 1);
    assert!(!result.report().losses.iter().any(|loss| {
        loss.code == IgesLossCode::GeometryNotProjected.kind()
            && loss.message.contains("entity type 118")
    }));
    let surface = result
        .ir()
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id.as_str() == "iges:model:surface#D5")
        .and_then(|surface| match surface.geometry.solved() {
            Some(SolvedSurfaceGeometry::Nurbs(surface)) => Some(surface),
            _ => None,
        })
        .expect("linear Bezier ruled surface");
    let midpoint = cadmpeg_ir::eval::decode::nurbs_surface_point(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        surface,
        0.5,
        0.5,
    )
    .expect("linear Bezier ruled midpoint");
    assert!(
        midpoint.distance(Point3::new(1.5, 0.5, 0.0)) <= EPS_LINEAR_BEZIER_RULED,
        "{midpoint:?}"
    );
    assert!(cadmpeg_check::validate::validate_neutral(result.ir())
        .expect("validate the neutral model")
        .is_ok());
}

#[test]
fn decode_reconciles_rational_ruled_rail_denominators_exactly() {
    let result = decode(rational_ruled_surface_file());
    let Some(SolvedSurfaceGeometry::Nurbs(surface)) =
        result.ir().geometry.surfaces[0].geometry.solved()
    else {
        panic!("expected an exact rational ruled cache");
    };
    assert_eq!((surface.u_degree(), surface.v_degree()), (4, 1));
    assert!(surface.weights().is_some());
    assert!(!result.report().losses.iter().any(|loss| {
        loss.code == IgesLossCode::GeometryNotProjected.kind()
            && loss.message.contains("entity type 118")
    }));
    let curve_point = |sequence: u32, parameter: f64| {
        let curve = result
            .ir()
            .geometry
            .curves
            .iter()
            .find(|curve| curve.id.as_str() == format!("iges:model:curve#D{sequence}"))
            .expect("rail curve");
        cadmpeg_ir::eval::decode::curve_point(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &curve.geometry,
            parameter,
        )
        .expect("rail point")
    };
    for (u, v) in [(0.2, 0.25), (0.5, 0.5), (0.8, 0.75)] {
        let first = curve_point(1, u);
        let second = curve_point(3, u);
        let expected = Point3::new(
            (1.0 - v) * first.x + v * second.x,
            (1.0 - v) * first.y + v * second.y,
            (1.0 - v) * first.z + v * second.z,
        );
        let actual = cadmpeg_ir::eval::decode::nurbs_surface_point(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            surface,
            u,
            v,
        )
        .expect("surface point");
        assert!(
            actual.distance(expected) <= EPS_RATIONAL_RULED,
            "{actual:?} vs {expected:?}"
        );
    }
    assert!(cadmpeg_check::validate::validate_neutral(result.ir())
        .expect("validate the neutral model")
        .is_ok());
}

fn ruled_rail(degree: u32, boundaries: &[f64], y: f64) -> NurbsCurve {
    let degree_index = cadmpeg_core::decode::index_from_u32(degree);
    let last = *boundaries.last().unwrap();
    let mut knots = vec![0.0; degree_index + 1];
    knots.extend(&boundaries[..boundaries.len() - 1]);
    knots.extend(vec![last; degree_index + 1]);
    let count = knots.len() - degree_index - 1;
    let points = (0..count)
        .map(|index| {
            let x = f64::from(u32::try_from(index).unwrap());
            Point3::new(x, y, f64::from(u32::try_from(index % 3).unwrap()))
        })
        .collect();
    NurbsCurve::from_lanes(degree, knots, points, None, false).unwrap()
}

#[test]
fn ruled_carrier_of_long_interleaved_rails_partitions_by_search() {
    let spans = 1_u32 << 14;
    let first_boundaries: Vec<f64> = (1..=spans).map(f64::from).collect();
    let mut second_boundaries: Vec<f64> = (1..spans).map(|knot| f64::from(knot) - 0.5).collect();
    second_boundaries.push(f64::from(spans));
    let first = ruled_rail(1, &first_boundaries, 0.0);
    let second = ruled_rail(2, &second_boundaries, 1.0);

    let surface = super::ruled_surface_carrier(&first, &second)
        .expect("ruled lanes pair")
        .expect("partition-aligned ruled carrier");
    let aligned = 2 * cadmpeg_core::decode::index_from_u32(spans) - 1;
    assert_eq!((surface.u_degree(), surface.v_degree()), (3, 1));
    assert_eq!(surface.u_count(), 3 * aligned + 1);
}

#[test]
fn ruled_rails_over_the_blend_limit_are_skipped_with_a_loss() {
    use crate::test_support::test_curves_and_surfaces::planar_nurbs_parameters;

    let rail = |label: &str, degree: u32, y: f64| {
        OwnedTestEntity::new(
            126,
            0,
            label,
            "00010000",
            planar_nurbs_parameters(degree, 129, false, |index| {
                [f64::from(index) / f64::from(degree), y]
            }),
        )
    };
    let result = decode(owned_test_file(&[
        rail("RAIL1", 255, 0.0),
        rail("RAIL2", 256, 1.0),
        OwnedTestEntity::new(118, 1, "RULED", "00000000", "118,1,3,0,0;"),
    ]));

    assert!(!result
        .ir()
        .geometry
        .surfaces
        .iter()
        .any(|surface| surface.id.as_str() == "iges:model:surface#D5"));
    assert!(
        result.report().losses.iter().any(|loss| {
            crate::test_support::reports(loss, IgesLossCode::GeometryNotProjected)
                && loss.message.contains("MAX_BEZIER_BLENDS")
        }),
        "{:#?}",
        result.report().losses
    );
}

#[test]
fn only_a_stated_developability_claim_is_reported_as_not_transferred() {
    let ruled = |claim: &str| {
        decode(owned_test_file(&[
            OwnedTestEntity::new(110, 0, "RAIL1", "00010000", "110,0,0,0,1,0,0;"),
            OwnedTestEntity::new(110, 0, "RAIL2", "00010000", "110,0,1,0,1,1,1;"),
            OwnedTestEntity::new(118, 1, "RULED", "00000000", format!("118,1,3,0,{claim};")),
        ]))
    };
    assert_lossless(&ruled("0"));
    crate::test_support::assert_single_loss(
        &ruled("1"),
        IgesLossCode::RuledDevelopabilityNotTransferred,
    );
    crate::test_support::assert_single_loss(
        &ruled("2"),
        IgesLossCode::RuledDevelopabilityRecovered,
    );
}

#[test]
fn homogeneous_ruled_carrier_splits_mismatched_knot_partitions() {
    let first = NurbsCurve::from_lanes(
        1,
        vec![0.0, 0.0, 0.5, 1.0, 1.0],
        vec![
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(0.5, 0.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
        ],
        None,
        false,
    )
    .expect("valid first rail");
    let second = NurbsCurve::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![Point3::new(0.0, 1.0, 0.0), Point3::new(1.0, 1.0, 0.0)],
        Some(vec![1.0, 0.5]),
        false,
    )
    .expect("valid second rail");
    let surface = super::ruled_surface_carrier(&first, &second)
        .expect("ruled lanes pair")
        .expect("partition-aligned rational ruled carrier");
    assert_eq!((surface.u_degree(), surface.v_degree()), (2, 1));
    assert_eq!((surface.u_count(), surface.v_count()), (5, 2));
    assert_eq!(
        surface.u_knots().as_slice(),
        [0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0]
    );
    assert_ruled_between(&surface, [&first, &second], 1.0, [(0.25, 0.4), (0.75, 0.6)]);
}

#[test]
fn decode_projects_rational_circular_arc_length_ruled_surface() {
    let result = decode(circular_ruled_surface_file());
    let Some(SolvedSurfaceGeometry::Nurbs(surface)) =
        result.ir().geometry.surfaces[0].geometry.solved()
    else {
        panic!("expected an exact circular ruled cache");
    };
    assert_eq!((surface.u_degree(), surface.v_degree()), (2, 1));
    assert!(surface.weights().is_some());
    assert!(!result.report().losses.iter().any(|loss| {
        loss.code == IgesLossCode::GeometryNotProjected.kind()
            && loss.message.contains("entity type 118")
    }));
    assert!(cadmpeg_check::validate::validate_neutral(result.ir())
        .expect("validate the neutral model")
        .is_ok());
}

#[test]
fn decode_projects_composite_ruled_and_tabulated_carriers() {
    let ruled = decode(composite_ruled_surface_file());
    assert_eq!(ruled.ir().geometry.procedural_surfaces.len(), 1);
    assert!(ruled
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == IgesLossCode::RuledDevelopabilityNotTransferred.kind()));
    assert!(cadmpeg_check::validate::validate_neutral(ruled.ir())
        .expect("validate the neutral model")
        .is_ok());

    let tabulated = decode(composite_tabulated_cylinder_file());
    assert_eq!(tabulated.ir().geometry.procedural_surfaces.len(), 1);
    assert!(
        tabulated.report().losses.is_empty(),
        "{:#?}",
        tabulated.report().losses
    );
    assert!(cadmpeg_check::validate::validate_neutral(tabulated.ir())
        .expect("validate the neutral model")
        .is_ok());
}

#[test]
fn decode_solves_a_surface_of_revolution_from_an_ellipse_carrier() {
    let result = decode(ellipse_surface_of_revolution_file());

    assert_eq!(result.ir().geometry.procedural_surfaces.len(), 1);
    assert_lossless(&result);
    let surface = first_nurbs_surface(&result);
    let point = nurbs_surface_at(
        surface,
        std::f64::consts::FRAC_PI_4,
        std::f64::consts::FRAC_PI_4,
    )
    .expect("ellipse revolution evaluates");
    assert!((point.x - 0.5).abs() < 1.0e-12);
    assert!((point.y - 1.5).abs() < 1.0e-12);
    assert!(point.z.abs() < 1.0e-12);
    assert_valid_model(result.ir());
}

#[test]
fn decode_solves_a_surface_of_revolution_from_a_line_with_roundoff_endpoints() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(line_surface_of_revolution_file()),
            &DecodeOptions::default(),
        )
        .expect("line revolution fixture decodes");
    let surface = result
        .ir()
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id.as_str() == "iges:model:surface#D5")
        .expect("line revolution surface");
    let cadmpeg_ir::geometry::SurfaceGeometry::Procedural { construction, .. } = &surface.geometry
    else {
        panic!("expected an exact construction-backed revolution");
    };
    let procedural = result
        .ir()
        .geometry
        .procedural_surfaces
        .iter()
        .find(|procedural| procedural.id == *construction)
        .expect("line revolution construction");
    let cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Revolution(
        definition_payload_0,
    ) = procedural.definition()
    else {
        panic!("expected an exact revolution definition");
    };
    let directrix = definition_payload_0.directrix();
    let Some(parameter_interval) = &definition_payload_0
        .parameter_interval()
        .map(cadmpeg_ir::topology::IncreasingParameterInterval::endpoints)
    else {
        panic!("expected an exact revolution definition");
    };
    assert_eq!(directrix.as_str(), "iges:model:curve#D3");
    assert!(matches!(
        result
            .ir()
            .geometry
            .curves
            .iter()
            .find(|curve| curve.id == *directrix)
            .expect("line generatrix")
            .geometry,
        cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Line(_))
    ));
    assert_eq!(*parameter_interval, [0.0, 1.0]);
    assert_eq!(
        procedural
            .record_bounds()
            .map(cadmpeg_ir::geometry::RecordBounds::get),
        Some([Some(0.0), Some(6.606_051_667_958_6), None, None])
    );
    assert!(
        result
            .report()
            .losses
            .iter()
            .all(|loss| loss.code != IgesLossCode::GeometryNotProjected.kind()),
        "{:#?}",
        result.report().losses
    );
    let validation =
        cadmpeg_check::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

#[test]
fn decode_uses_recovered_global_resolution_for_line_revolution_admission() {
    let global = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,64,38,6,308,15,0H,1.0,2,2HMM,1,1.0,15H20260714.000000,2e-06.,1000.0,6Hauthor,3Horg,11,0,0H,0H;";
    let result = IgesCodec
        .decode(
            &mut Cursor::new(line_surface_of_revolution_file_with_global(global)),
            &DecodeOptions::default(),
        )
        .expect("line revolution with recoverable Global syntax decodes");

    assert_eq!(result.ir().tolerances.linear.get(), 2e-6);
    assert_eq!(
        result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code == IgesLossCode::GlobalNumericSyntaxRecovered.kind())
            .count(),
        1
    );
    assert!(
        result
            .report()
            .losses
            .iter()
            .all(|loss| loss.code != IgesLossCode::GeometryNotProjected.kind()),
        "{:#?}",
        result.report().losses
    );
    assert_eq!(result.ir().geometry.procedural_surfaces.len(), 1);
}

#[test]
fn decode_solves_a_surface_of_revolution_from_an_exact_hyperbola_carrier() {
    const EPS_REVOLUTION_POINT: f64 = 1.0e-12;

    let fixtures = [
        ("5.3", hyperbola_surface_of_revolution_file()),
        (
            "4.0",
            hyperbola_surface_of_revolution_file_with_global(GLOBAL_V4_0),
        ),
        (
            "5.0",
            hyperbola_surface_of_revolution_file_with_global(GLOBAL_V5_0),
        ),
    ];
    for (version, bytes) in fixtures {
        let result = decode(bytes);
        assert_effective_version(&result, version);

        let (surface, definition) = constructed_surface(&result, "iges:model:surface#D5");
        let ProceduralSurfaceDefinition::Revolution(definition_payload_0) = definition else {
            panic!("expected an exact revolution definition");
        };
        let directrix = definition_payload_0.directrix();
        let Some(parameter_interval) = &definition_payload_0
            .parameter_interval()
            .map(cadmpeg_ir::topology::IncreasingParameterInterval::endpoints)
        else {
            panic!("expected an exact revolution definition");
        };
        let angular_interval = definition_payload_0.angular_interval().endpoints();
        assert_eq!(directrix.as_str(), "iges:model:curve#D3");
        assert_eq!(angular_interval, [0.0, std::f64::consts::FRAC_PI_2]);
        let directrix_geometry = curve_geometry(&result, directrix);
        assert!(matches!(
            directrix_geometry,
            cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Hyperbola(_))
        ));
        let parameter = parameter_interval[0].midpoint(parameter_interval[1]);
        let source_point = point_on_curve(directrix_geometry, parameter);
        let quarter_turn =
            point_on_surface(&result, &surface.id, parameter, std::f64::consts::FRAC_PI_2);
        let expected = Point3::new(-source_point.y, source_point.x, source_point.z);
        assert!(quarter_turn.distance(expected) < EPS_REVOLUTION_POINT);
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
fn decode_projects_a_trimmed_revolution_at_an_intermediate_native_angle() {
    let result = decode(trimmed_surface_of_revolution_file());

    assert!(
        result
            .ir()
            .geometry
            .faces
            .iter()
            .any(|face| face.id.as_str() == "iges:model:face#D13"),
        "losses={:#?}",
        result.report().losses
    );
    let surface = result
        .ir()
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id.as_str() == "iges:model:surface#D5")
        .expect("trimmed revolution support");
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
        .expect("trimmed revolution construction");
    assert_eq!(
        procedural
            .record_bounds()
            .map(cadmpeg_ir::geometry::RecordBounds::get),
        Some([Some(0.0), Some(2.0), None, None])
    );
    let cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Revolution(
        definition_payload_0,
    ) = procedural.definition()
    else {
        panic!("expected bounded trimmed revolution");
    };
    let Some(parameter_interval) = &definition_payload_0
        .parameter_interval()
        .map(cadmpeg_ir::topology::IncreasingParameterInterval::endpoints)
    else {
        panic!("expected bounded trimmed revolution");
    };
    assert_eq!(*parameter_interval, [0.0, 1.0]);
    assert!(
        matches!(
            result.report().losses.as_slice(),
            [loss] if loss.code == IgesLossCode::BoundaryWindingUnresolved.kind()
        ),
        "a boundary with no closed parameter-space image keeps its source traversal with one loss"
    );
    let validation =
        cadmpeg_check::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

mod projection;

mod tabulated;

#[test]
fn ruled_developability_claim_does_not_hide_readable_rails() {
    for claim in ["2", "", "3Hbad", "1E999", "bad"] {
        let bytes = owned_test_file(&[
            OwnedTestEntity::new(110, 0, "FIRST", "00000000", "110,0,0,0,1,0,0;"),
            OwnedTestEntity::new(110, 0, "SECOND", "00000000", "110,0,1,0,1,1,0;"),
            OwnedTestEntity::new(118, 0, "RULED", "00000000", format!("118,1,3,0,{claim};")),
        ]);
        let result = decode(bytes);
        assert_eq!(result.ir().geometry.surfaces.len(), 1, "claim {claim}");
        let Some(SolvedSurfaceGeometry::Nurbs(surface)) =
            result.ir().geometry.surfaces[0].geometry.solved()
        else {
            panic!("exact ruled cache")
        };
        assert_eq!(
            cadmpeg_ir::eval::decode::nurbs_surface_point(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                surface,
                0.25,
                0.75
            )
            .map(FinitePoint3::get),
            Ok(Point3::new(0.25, 0.75, 0.0))
        );
        assert!(result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == IgesLossCode::RuledDevelopabilityRecovered.kind()));
    }
}

#[test]
fn type122_projection_keeps_rational_directrix_weights() {
    let bytes = owned_test_file(&[
        OwnedTestEntity::new(
            126,
            0,
            "RATIONAL",
            "00000000",
            "126,2,2,1,0,0,0,0,0,0,1,1,1,1,0.5,1,0,0,0,1,1,0,2,0,0,0,1,0,0,1;",
        ),
        OwnedTestEntity::new(122, 0, "TABULATE", "00000000", "122,1,0,0,2;"),
    ]);
    let result = decode(bytes);
    assert!(result.ir().geometry.surfaces.iter().any(|surface| matches!(
        &surface.geometry,
        cadmpeg_ir::geometry::SurfaceGeometry::Procedural {
            cache: Some(SolvedSurfaceGeometry::Nurbs(nurbs)),
            ..
        } if nurbs.weights().is_some()
    )));
}

#[test]
fn a_directrix_pointer_to_no_directory_entry_is_unreadable() {
    let bytes = owned_test_file(&[OwnedTestEntity::new(
        122,
        0,
        "TABULATE",
        "00000000",
        "122,9,0,0,2;",
    )]);
    let result = decode(bytes);
    assert!(
        result.report().losses.iter().any(|loss| {
            loss.code == cadmpeg_ir::unknown::part::Cause::Unreadable.kind()
                && loss.message.contains("directrix entity is missing")
        }),
        "{:#?}",
        result.report().losses
    );
}

#[test]
fn a_nonfinite_placed_carrier_gives_up_undecoded_and_a_pinned_decode_accepts_it() {
    for bytes in [
        crate::test_support::test_tabulated_surfaces::placed_tabulated_nurbs_overflow_file(),
        crate::test_support::test_surface_fixtures::placed_overflow_surface_of_revolution_file(),
    ] {
        IgesCodec
            .decode(
                &mut Cursor::new(bytes.clone()),
                &crate::test_support::strict_options(),
            )
            .unwrap();
        let result = decode(bytes);
        let losses = &result.report().losses;
        assert!(
            losses.iter().any(|loss| {
                loss.code == cadmpeg_ir::unknown::part::record_undecoded_kind()
                    && loss.message.contains("non-finite")
            }),
            "{losses:#?}"
        );
        assert!(
            !losses.iter().any(|loss| {
                loss.code == IgesLossCode::GeometryNotProjected.kind()
                    && loss.message.contains("non-finite")
            }),
            "{losses:#?}"
        );
    }
}

#[test]
fn a_reversed_ruled_rail_keeps_knots_whose_sum_is_not_finite() {
    let bytes = owned_test_file(&[
        OwnedTestEntity::new(110, 0, "RAIL1", "00010000", "110,0,0,0,1,0,0;"),
        OwnedTestEntity::new(
            126,
            0,
            "RAIL2",
            "00010000",
            "126,1,1,1,0,1,0,8D307,8D307,1D308,1D308,1,1,0,1,0,1,1,0,8D307,1D308,0,0,1;",
        ),
        OwnedTestEntity::new(118, 1, "RULED", "00000000", "118,1,3,1,1;"),
    ]);
    let result = decode(bytes);
    let surface = first_nurbs_surface(&result);
    let corner = |u, v| nurbs_surface_at(surface, u, v).expect("evaluate a corner");
    assert_eq!(corner(0.0, 1.0), Point3::new(1.0, 1.0, 0.0));
    assert_eq!(corner(1.0, 1.0), Point3::new(0.0, 1.0, 0.0));
    assert_valid_model(result.ir());
}

#[test]
fn homogeneous_ruled_carrier_aligns_relative_parameter_partitions() {
    let first = NurbsCurve::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
        None,
        false,
    )
    .expect("valid first rail");
    let second = NurbsCurve::from_lanes(
        2,
        vec![0.0, 0.0, 0.0, 2.0, 2.0, 2.0],
        vec![
            Point3::new(0.0, 1.0, 0.0),
            Point3::new(1.0, 2.0, 0.0),
            Point3::new(2.0, 1.0, 0.0),
        ],
        Some(vec![1.0, 0.5, 1.0]),
        false,
    )
    .expect("valid second rail");
    let surface = super::ruled_surface_carrier(&first, &second)
        .expect("ruled lanes pair")
        .expect("relative-parameter rational ruled carrier");
    assert_eq!((surface.u_degree(), surface.v_degree()), (3, 1));
    assert_eq!((surface.u_count(), surface.v_count()), (4, 2));
    assert_ruled_between(
        &surface,
        [&first, &second],
        2.0,
        [(0.2, 0.25), (0.6, 0.75), (0.9, 0.5)],
    );
}

#[test]
fn type128_parallel_staging_matches_serial_and_refuses_deterministically() {
    use cadmpeg_core::decode::ResourceDimension;

    let mut entities = Vec::with_capacity(70);
    for i in 0..70 {
        let z = f64::from(i);
        entities.push(OwnedTestEntity::new(
            128,
            0,
            format!("S{i}"),
            "00000000",
            format!(
                "128,1,1,1,1,0,0,1,0,0,0.0,0.0,1.0,1.0,0.0,0.0,1.0,1.0,1.0,1.0,1.0,1.0,\
                 0.0,0.0,{z},1.0,0.0,{z},0.0,1.0,{z},1.0,1.0,{z},0.0,1.0,0.0,1.0;"
            ),
        ));
    }
    let bytes = owned_test_file(&entities);
    let result = decode(bytes.clone());
    assert_eq!(result.ir().geometry.surfaces.len(), 70);
    assert_eq!(result.ir().geometry.procedural_surfaces.len(), 70);
    assert_lossless(&result);

    let mut options = DecodeOptions::default();
    options.policy.limits.max_entities = 70 + 25 * 2 + 1;
    let err = IgesCodec
        .decode(&mut Cursor::new(bytes), &options)
        .unwrap_err();
    assert!(
        matches!(
            err,
            cadmpeg_ir::DecodeFailure::Codec(CodecError::ResourceLimit(limit))
                if limit.dimension == ResourceDimension::Entities
                    && limit.operation == "iges_geometry_surfaces"
                    && limit.additional == 1
        ),
        "{err:?}"
    );
}

#[test]
fn ruled_carrier_keeps_a_resource_refusal_out_of_the_loss_text() {
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_retained_bytes = 1;
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let refusal = ctx
        .retain_bytes(2, "iges ruled carrier")
        .expect_err("two bytes exceed the retained ceiling");
    let CodecError::ResourceLimit(limit) = refusal else {
        panic!("expected a retained limit refusal");
    };

    assert!(matches!(
        super::ruled_carrier_or_loss(Err(CodecError::ResourceLimit(limit))),
        Err(CodecError::ResourceLimit(actual)) if actual == limit
    ));
    assert_eq!(
        super::ruled_carrier_or_loss(Err(CodecError::Malformed("invalid rail".into())))
            .unwrap()
            .unwrap_err(),
        format!(
            "ruled rails state no NURBS carrier: {}",
            CodecError::Malformed("invalid rail".into())
        )
    );
    assert_eq!(
        super::ruled_carrier_or_loss(Ok(None)).unwrap().unwrap_err(),
        "ruled rails do not have a finite exact NURBS carrier"
    );
}

#[test]
fn the_rails_of_a_reversed_ruled_surface_run_along_its_carrier() {
    let result = decode(owned_test_file(&[
        OwnedTestEntity::new(110, 0, "RAIL1", "00010000", "110,0,0,0,1,0,0;"),
        OwnedTestEntity::new(110, 0, "RAIL2", "00010000", "110,1,1,0,0,1,0;"),
        OwnedTestEntity::new(118, 1, "RULED", "00000000", "118,1,3,1,1;"),
    ]));
    let geometry = &result.ir().geometry;
    let ProceduralSurfaceDefinition::Ruled { second, .. } =
        geometry.procedural_surfaces[0].definition()
    else {
        panic!("a ruled construction")
    };
    let rail = geometry
        .curves
        .iter()
        .find(|curve| &curve.id == second)
        .expect("the second rail");
    let Some(SolvedCurveGeometry::Nurbs(rail)) = rail.geometry.solved() else {
        panic!("a NURBS second rail")
    };
    let surface = first_nurbs_surface(&result);
    for parameter in [0.0, 0.25, 1.0] {
        assert_eq!(
            nurbs_curve_at(rail, parameter),
            nurbs_surface_at(surface, parameter, 1.0)
        );
    }
    assert_valid_model(result.ir());
}

#[test]
fn closed_c1_type128_promotes_periodicity_while_c0_crease_does_not() {
    // 5-control-point closed quartic Bézier loop in u (degree 4, knots [0..0, 1..1]):
    //   C(0) = P0 = (1,0), C(1) = P4 = (1,0), C(0.5) = (-0.5, 0)
    //   C'(0) = 4*(P1 - P0) = (0, 4), C'(1) = 4*(P4 - P3)
    // For C1 continuity: P3 = (1, -1). For a C0-only crease: P3 = (2, -1).
    let build = |p3: &str, with_seam_crossing_pcurve: bool| {
        let mut entities = vec![OwnedTestEntity::new(
            128,
            0,
            "CLOSED",
            "00010000",
            format!(
                "128,4,1,4,1,1,0,1,0,0,\
                 0,0,0,0,0,1,1,1,1,1,\
                 0,0,1,1,\
                 1,1,1,1,1,1,1,1,1,1,\
                 1,0,0, 1,1,0, -3,0,0, {p3},0, 1,0,0,\
                 1,0,1, 1,1,1, -3,0,1, {p3},1, 1,0,1,\
                 0,1,0,1;"
            ),
        )];
        if with_seam_crossing_pcurve {
            entities.extend([
                OwnedTestEntity::new(
                    126,
                    0,
                    "P1",
                    "00010500",
                    "126,1,1,1,0,1,0,0,0,1,1,1,1,-0.25,0.2,0,0.25,0.2,0,0,1,0,0,1;",
                ),
                OwnedTestEntity::new(
                    126,
                    0,
                    "P2",
                    "00010500",
                    "126,1,1,1,0,1,0,0,0,1,1,1,1,0.25,0.2,0,0.25,0.8,0,0,1,0,0,1;",
                ),
                OwnedTestEntity::new(
                    126,
                    0,
                    "P3",
                    "00010500",
                    "126,1,1,1,0,1,0,0,0,1,1,1,1,0.25,0.8,0,-0.25,0.8,0,0,1,0,0,1;",
                ),
                OwnedTestEntity::new(
                    126,
                    0,
                    "P4",
                    "00010500",
                    "126,1,1,1,0,1,0,0,0,1,1,1,1,-0.25,0.8,0,-0.25,0.2,0,0,1,0,0,1;",
                ),
                OwnedTestEntity::new(102, 0, "LOOP", "00010500", "102,4,3,5,7,9;"),
                OwnedTestEntity::new(142, 0, "ONS", "00010000", "142,1,1,11,0,1;"),
                OwnedTestEntity::new(144, 0, "TRM", "00000000", "144,1,1,0,13;"),
            ]);
        }
        owned_test_file(&entities)
    };

    let smooth = decode(build("1,-1", true));
    let surface = first_nurbs_surface(&smooth);
    assert!(surface.u_periodic(), "smooth C1 closed seam should promote");
    assert!(!surface.v_periodic(), "open v axis must stay non-periodic");
    assert_eq!(
        smooth.ir().geometry.faces.len(),
        1,
        "losses={:#?}",
        smooth.report().losses
    );
    assert_valid_model(smooth.ir());

    // P3 = (2, -1) breaks tangent matching at u=0 vs u=1 -> must stay non-periodic.
    let crease = decode(build("2,-1", false));
    let crease_surface = first_nurbs_surface(&crease);
    assert!(
        !crease_surface.u_periodic(),
        "C0-only crease must not promote to periodic"
    );
}

#[test]
fn type_120_full_revolution_with_angle_roundoff_promotes_periodic_v_seam() {
    let build = |end_angle: &str| {
        owned_test_file(&[
            // D1: Revolution axis along Z through origin
            OwnedTestEntity::new(110, 0, "AXIS", "00010000", "110,0,0,0,0,0,1;"),
            // D3: Generatrix line at radius 1 from z=0 to z=2
            OwnedTestEntity::new(110, 0, "GEN", "00010000", "110,1,0,0,1,0,2;"),
            // D5: Type 120 revolution with serialized end angle
            OwnedTestEntity::new(
                120,
                0,
                "REV",
                "00000000",
                format!("120,1,3,0.0,{end_angle};"),
            ),
        ])
    };

    // 6.283185307 is 2*pi rounded to 10 digits (~1.8e-10 rad short of TAU,
    // beyond ANGULAR_TOLERANCE but C1-closed within minimum resolution).
    let full = decode(build("6.283185307"));
    let full_surface = first_nurbs_surface(&full);
    assert!(
        full_surface.v_periodic(),
        "rounded full revolution should promote v_periodic"
    );
    assert!(!full_surface.u_periodic());
    assert_valid_model(full.ir());

    // Negative case: genuinely open arc short of 2*pi stays non-periodic.
    let partial = decode(build("6.28"));
    let partial_surface = first_nurbs_surface(&partial);
    assert!(
        !partial_surface.v_periodic(),
        "open revolution must not promote v_periodic"
    );
}

#[test]
fn placed_ruled_surface_applies_transform_to_both_rails() {
    let build = |transforms: &[(u32, i64)]| {
        let entities = [
            OwnedTestEntity::new(
                126,
                0,
                "RAIL1",
                "00010000",
                "126,1,1,0,0,1,0,0,0,1,1,1,1,0,0,0,2,0,0,0,1;",
            ),
            OwnedTestEntity::new(
                126,
                0,
                "RAIL2",
                "00010000",
                "126,1,1,0,0,1,0,0,0,1,1,1,1,0,1,0,2,1,0,0,1;",
            ),
            OwnedTestEntity::new(
                124,
                0,
                "XFORM",
                "00000000",
                "124,1,0,0,10,0,1,0,20,0,0,1,30;",
            ),
            OwnedTestEntity::new(118, 1, "RULED", "00000000", "118,1,3,0,0;"),
        ];
        crate::test_support::test_owned::owned_test_file_with_fields(
            &entities,
            crate::test_support::test_owned::FIXTURE_GLOBAL,
            crate::test_support::test_owned::DirectoryFields {
                transforms,
                ..crate::test_support::test_owned::DirectoryFields::default()
            },
        )
    };
    let unplaced = decode(build(&[]));
    let placed = decode(build(&[(7, 5)]));
    assert_eq!(unplaced.ir().geometry.surfaces.len(), 1);
    assert_eq!(
        placed.ir().geometry.surfaces.len(),
        1,
        "losses={:#?}",
        placed.report().losses
    );
    let p0 = cadmpeg_ir::eval::decode::nurbs_surface_point(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        first_nurbs_surface(&unplaced),
        0.5,
        0.5,
    )
    .expect("unplaced sample");
    let p1 = cadmpeg_ir::eval::decode::nurbs_surface_point(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        first_nurbs_surface(&placed),
        0.5,
        0.5,
    )
    .expect("placed sample");
    assert!((p1.x - (p0.x + 10.0)).abs() < 1e-6, "p0={p0:?} p1={p1:?}");
    assert!((p1.y - (p0.y + 20.0)).abs() < 1e-6, "p0={p0:?} p1={p1:?}");
    assert!((p1.z - (p0.z + 30.0)).abs() < 1e-6, "p0={p0:?} p1={p1:?}");
}
