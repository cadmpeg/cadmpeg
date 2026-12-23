// SPDX-License-Identifier: Apache-2.0

use crate::directory::UseFlag;
use std::collections::BTreeSet;
use std::io::Cursor;

use cadmpeg_core::decode::ResourceDimension;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::math::Vector3;

use super::{
    base_geometry_line_font_valid, base_geometry_use_flag_valid, declared_affine_progression,
    is_finite_nonzero_vector, normal_matches_plane, validate_declared_transform_frame,
    DeclaredInterval, DeclaredTransformFrameError, PlanarPairBudget,
};

#[test]
fn planar_pair_budget_refuses_an_item_without_spending_its_pairs() {
    let budget = PlanarPairBudget::new(super::ProjectionLimits::DEFAULT);
    assert!(!budget.admit(32_769));
    assert!(budget.admit(32_768));
    assert!(!budget.admit(1));
    assert!(!budget.admit(usize::MAX));

    let budget = PlanarPairBudget::new(super::ProjectionLimits::DEFAULT);
    for _ in 0..1024 {
        assert!(budget.admit(1024));
    }
    assert!(!budget.admit(1));
}

#[test]
fn composite_coplanarity_refuses_recursion_depth() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_ir::geometry::{
        CompositeCurveSegment, CompositeCurveSegments, CompositeCurveTransition, Curve,
        CurveGeometry,
    };
    use cadmpeg_ir::ids::CurveId;
    use cadmpeg_ir::index::ModelIndex;
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::transform::Transform;
    use cadmpeg_ir::CadIr;

    let child_id = CurveId::mint("iges:model:curve#D1").unwrap();
    let child = Curve {
        parameter_range: None,
        id: child_id.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
            cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        )),
        source_object: None,
    };
    let segments = CompositeCurveSegments::try_from(vec![CompositeCurveSegment {
        curve: child_id,
        same_sense: true,
        transition: CompositeCurveTransition::Continuous,
    }])
    .unwrap();
    let composite = SolvedCurveGeometry::Composite {
        segments,
        self_intersect: None,
    };
    let mut ir = CadIr::empty();
    ir.geometry.curves.push(child);
    let index = ModelIndex::build(&ir);
    let plane = (Point3::new(0.0, 0.0, 0.0), Vector3::new(0.0, 0.0, 1.0));

    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_recursion_depth = 1;
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let result = super::curve_geometry_coplanar(
        &composite,
        &index,
        Transform::identity(),
        plane,
        0.001,
        &mut BTreeSet::new(),
        &ctx,
    );
    assert!(matches!(
        result,
        Err(CodecError::ResourceLimit(limit))
            if limit.dimension == ResourceDimension::RecursionDepth
                && limit.operation == "iges coplanar curve recursion"
    ));
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    assert!(super::curve_geometry_coplanar(
        &composite,
        &index,
        Transform::identity(),
        plane,
        0.001,
        &mut BTreeSet::new(),
        &ctx,
    )
    .unwrap());
}

#[test]
fn composite_coplanarity_reads_a_repeated_member_once() {
    use cadmpeg_ir::geometry::{
        CompositeCurveSegment, CompositeCurveSegments, CompositeCurveTransition, Curve,
        CurveGeometry,
    };
    use cadmpeg_ir::ids::CurveId;
    use cadmpeg_ir::index::ModelIndex;
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::transform::Transform;
    use cadmpeg_ir::CadIr;

    let id = |level: u32| CurveId::mint(format!("iges:model:curve#D{}", 2 * level + 1)).unwrap();
    let mut ir = CadIr::empty();
    ir.geometry.curves.push(Curve {
        parameter_range: None,
        id: id(0),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
            cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        )),
        source_object: None,
    });
    for level in 1..=60 {
        let segment = CompositeCurveSegment {
            curve: id(level - 1),
            same_sense: true,
            transition: CompositeCurveTransition::Continuous,
        };
        ir.geometry.curves.push(Curve {
            parameter_range: None,
            id: id(level),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Composite {
                segments: CompositeCurveSegments::try_from(vec![segment.clone(), segment]).unwrap(),
                self_intersect: None,
            }),
            source_object: None,
        });
    }
    let index = ModelIndex::build(&ir);
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let coplanar = |height: f64| {
        super::curve_geometry_coplanar(
            ir.geometry.curves[60].geometry.solved().unwrap(),
            &index,
            Transform::identity(),
            (Point3::new(0.0, 0.0, height), Vector3::new(0.0, 0.0, 1.0)),
            0.001,
            &mut BTreeSet::new(),
            &ctx,
        )
        .unwrap()
    };
    assert!(coplanar(0.0));
    assert!(!coplanar(1.0));
}

use crate::global::GlobalTable;
use crate::loss::IgesLossCode;
use crate::test_support::test_curves_and_surfaces::{
    circular_arc_file, direction_file, equal_weight_rational_nurbs_curve_file, line_file,
    nurbs_curve_file, polynomial_nurbs_curve_file, rational_nurbs_curve_file,
    transformed_circular_arc_file, transformed_circular_arc_file_with_form,
    transformed_circular_arc_file_with_global,
};
use crate::test_support::test_drawing_and_trimming::test_surface_domains::nested_transformed_point_file;
use crate::test_support::test_owned::{
    owned_test_file, owned_test_file_with_global, owned_test_file_with_global_and_line_fonts,
    OwnedTestEntity,
};
use crate::IgesCodec;

const EPS_RADIUS_COMPARISON: f64 = 1.0e-12;

#[test]
fn plane_normal_match_uses_direction_on_both_sides() {
    let normal = Vector3::new(0.0, 0.0, 1.0);
    assert!(!normal_matches_plane(normal, Vector3::new(0.0, 0.0, 0.0)));
    assert!(normal_matches_plane(
        normal,
        Vector3::new(0.0, 0.0, 1.0e-300)
    ));
    assert!(normal_matches_plane(
        normal,
        Vector3::new(0.0, 0.0, 1.0e300)
    ));
    assert!(!normal_matches_plane(normal, Vector3::new(1.0, 0.0, 0.0)));
}

fn transform_entry(sequence: u32, transform: i64) -> crate::directory::DirectoryEntry {
    crate::directory::DirectoryEntry {
        source_offset: 0,
        source_length: Some(160),
        sequence,
        entity_type: 124,
        parameter_start: 0,
        structure: 0,
        line_font: Some(0),
        level: Some(0),
        view: Some(0),
        transform,
        label_display: Some(0),
        status_padding_recovered: false,
        status: crate::directory::SourceStatus::from_codes([0, 0, 0, 0]),
        line_weight: Some(0),
        color: Some(0),
        parameter_line_count: 0,
        form: 0,
        reserved: [[b' '; 8]; 2],
        label: [b' '; 8],
        subscript: Some(0),
    }
}

#[test]
fn point_display_symbol_targets_follow_the_declared_dialect() {
    assert!(super::point_display_symbol_type_allowed(
        408,
        GlobalTable::V4_0
    ));
    assert!(!super::point_display_symbol_type_allowed(
        308,
        GlobalTable::V4_0
    ));
    assert!(super::point_display_symbol_type_allowed(
        308,
        GlobalTable::V5_0
    ));
    assert!(!super::point_display_symbol_type_allowed(
        408,
        GlobalTable::V5_0
    ));
    assert!(super::point_display_symbol_type_allowed(
        308,
        GlobalTable::Legacy
    ));
    assert!(super::point_display_symbol_type_allowed(
        408,
        GlobalTable::Legacy
    ));
}

#[test]
fn entity_use_flag_six_is_admitted_only_by_the_later_profile() {
    let global_v4 = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,6,0;";
    let global_v5 = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,8,0,0H;";
    let file = |global: &[u8]| {
        owned_test_file_with_global(
            &[OwnedTestEntity {
                entity_type: 116,
                form: 0,
                label: "CONSTR".into(),
                status: "00000600",
                parameters: "116,1,2,3,0;".into(),
            }],
            global,
        )
    };

    let v4 = IgesCodec
        .decode(&mut Cursor::new(file(global_v4)), &DecodeOptions::default())
        .unwrap();
    assert!(v4.ir().geometry.points.is_empty());
    assert!(v4.report().losses.iter().any(|loss| {
        crate::test_support::reports(loss, IgesLossCode::GeometryNotProjected)
            && loss.message.contains("Entity Use Flag 06 is outside")
    }));

    let v5 = IgesCodec
        .decode(&mut Cursor::new(file(global_v5)), &DecodeOptions::default())
        .unwrap();
    assert_eq!(v5.ir().geometry.points.len(), 1);
    assert!(!v5.report().losses.iter().any(|loss| {
        crate::test_support::reports(loss, IgesLossCode::GeometryNotProjected)
            && loss.message.contains("Entity Use Flag 06 is outside")
    }));
}

#[test]
fn base_geometry_line_font_follows_the_declared_dialect() {
    for entity_type in [
        100, 104, 108, 110, 112, 114, 118, 120, 122, 126, 128, 130, 140, 142, 144,
    ] {
        assert!(!base_geometry_line_font_valid(
            entity_type,
            0,
            0,
            GlobalTable::V4_0
        ));
        assert!(base_geometry_line_font_valid(
            entity_type,
            0,
            1,
            GlobalTable::V4_0
        ));
    }
    assert!(base_geometry_line_font_valid(106, 1, 0, GlobalTable::V4_0));
    assert!(base_geometry_line_font_valid(106, 3, 0, GlobalTable::V4_0));
    for form in [11, 12, 13, 63] {
        assert!(!base_geometry_line_font_valid(
            106,
            form,
            0,
            GlobalTable::V4_0
        ));
    }
    assert!(base_geometry_line_font_valid(116, 0, 0, GlobalTable::V4_0));
    assert!(base_geometry_line_font_valid(110, 0, 0, GlobalTable::V5_0));
}

#[test]
fn base_geometry_use_flag_follows_the_declared_dialect() {
    for use_flag in [0, 1, 2, 5] {
        assert!(base_geometry_use_flag_valid(
            110,
            0,
            UseFlag::parse(use_flag, crate::global::GlobalTable::V5Later).unwrap(),
            GlobalTable::V4_0
        ));
    }
    for use_flag in [3, 4] {
        assert!(!base_geometry_use_flag_valid(
            110,
            0,
            UseFlag::parse(use_flag, crate::global::GlobalTable::V5Later).unwrap(),
            GlobalTable::V4_0
        ));
    }
    assert!(base_geometry_use_flag_valid(
        110,
        0,
        UseFlag::parse(3, crate::global::GlobalTable::V5Later).unwrap(),
        GlobalTable::V5_0
    ));
    assert!(!base_geometry_use_flag_valid(
        116,
        0,
        UseFlag::parse(3, crate::global::GlobalTable::V5Later).unwrap(),
        GlobalTable::V4_0
    ));
    assert!(base_geometry_use_flag_valid(
        125,
        0,
        UseFlag::parse(3, crate::global::GlobalTable::V5Later).unwrap(),
        GlobalTable::V4_0
    ));
}

#[test]
fn decode_retains_geometry_with_a_zero_v4_line_font() {
    const GLOBAL_V4: &[u8] = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,6,0;";
    let result = IgesCodec
        .decode(
            &mut Cursor::new(owned_test_file_with_global(
                &[OwnedTestEntity {
                    entity_type: 110,
                    form: 0,
                    label: "LINE".into(),
                    status: "00000000",
                    parameters: "110,0,0,0,1,0,0;".into(),
                }],
                GLOBAL_V4,
            )),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert_eq!(result.ir().geometry.curves.len(), 1);
    assert!(result.report().losses.iter().any(|loss| {
        loss.code == IgesLossCode::DirectoryMetadataNoncanonical.kind()
            && loss
                .message
                .contains("Line Font must be nonzero for this IGES 4.0 geometry entity")
    }));
}

#[test]
fn decode_applies_v4_base_geometry_use_flag_03_by_dialect() {
    let global_v4 = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,6,0;";
    let global_v5 = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,8,0,0H;";
    let result = IgesCodec
        .decode(
            &mut Cursor::new(owned_test_file_with_global_and_line_fonts(
                &[OwnedTestEntity {
                    entity_type: 110,
                    form: 0,
                    label: "LINE".into(),
                    status: "00000300",
                    parameters: "110,0,0,0,1,0,0;".into(),
                }],
                global_v4,
                &[(1, 1)],
            )),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert!(result.ir().geometry.curves.is_empty());
    assert!(result.report().losses.iter().any(|loss| {
        crate::test_support::reports(loss, IgesLossCode::GeometryNotProjected)
            && loss.message.contains(
                "Entity Use Flag 03 is outside the IGES 4.0 base geometry values 00, 01, 02, and 05",
            )
    }));

    let later = IgesCodec
        .decode(
            &mut Cursor::new(owned_test_file_with_global_and_line_fonts(
                &[OwnedTestEntity {
                    entity_type: 110,
                    form: 0,
                    label: "LINE".into(),
                    status: "00000300",
                    parameters: "110,0,0,0,1,0,0;".into(),
                }],
                global_v5,
                &[(1, 1)],
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
    assert_eq!(later.ir().geometry.curves.len(), 1);
    assert!(!later.report().losses.iter().any(|loss| {
        crate::test_support::reports(loss, IgesLossCode::GeometryNotProjected)
            && loss.message.contains("base geometry values")
    }));
}

#[test]
fn point_display_symbol_pointer_targets_follow_the_declared_dialect() {
    fn file(global: &[u8], pointer: u32) -> Vec<u8> {
        owned_test_file_with_global(
            &[
                OwnedTestEntity {
                    entity_type: 308,
                    form: 0,
                    label: "DEF".into(),
                    status: "00000200",
                    parameters: "308,0,3HDEF,0;".into(),
                },
                OwnedTestEntity {
                    entity_type: 408,
                    form: 0,
                    label: "INST".into(),
                    status: "00000000",
                    parameters: "408,1,0,0,0,1;".into(),
                },
                OwnedTestEntity {
                    entity_type: 116,
                    form: 0,
                    label: "POINT".into(),
                    status: "00000000",
                    parameters: format!("116,1,2,3,{pointer};"),
                },
            ],
            global,
        )
    }

    let global_v4 = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,6,0;";
    let global_v5 = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,8,0,0H;";

    let v4 = IgesCodec
        .decode(
            &mut Cursor::new(file(global_v4, 3)),
            &DecodeOptions::default(),
        )
        .unwrap();
    assert!(v4
        .ir()
        .geometry
        .points
        .iter()
        .any(|point| point.id.as_str() == "iges:model:point#D5"));
    assert!(!v4.report().losses.iter().any(|loss| {
        loss.message
            .contains("Type 116 display symbol pointer is invalid")
    }));

    let v5 = IgesCodec
        .decode(
            &mut Cursor::new(file(global_v5, 1)),
            &DecodeOptions::default(),
        )
        .unwrap();
    assert!(v5
        .ir()
        .geometry
        .points
        .iter()
        .any(|point| point.id.as_str() == "iges:model:point#D5"));
    assert!(!v5.report().losses.iter().any(|loss| {
        loss.message
            .contains("Type 116 display symbol pointer is invalid")
    }));

    for (global, pointer) in [(&global_v4[..], 1), (&global_v5[..], 3)] {
        let result = IgesCodec
            .decode(
                &mut Cursor::new(file(global, pointer)),
                &DecodeOptions::default(),
            )
            .unwrap();
        assert!(result
            .ir()
            .geometry
            .points
            .iter()
            .any(|point| point.id.as_str() == "iges:model:point#D5"));
        assert!(result.report().losses.iter().any(|loss| {
            loss.code == IgesLossCode::DisplayDataNotProjected.kind()
                && loss
                    .message
                    .contains("Type 116 display symbol pointer is invalid")
        }));
    }
}

#[test]
fn type125_flash_forms_project_reference_points_and_retain_shape_parameters() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(owned_test_file(&[
                OwnedTestEntity {
                    entity_type: 125,
                    form: 0,
                    label: "FLASH0".into(),
                    status: "00000000",
                    parameters: "125,1,2,0,0,0,11;".into(),
                },
                OwnedTestEntity {
                    entity_type: 125,
                    form: 1,
                    label: "FLASH1".into(),
                    status: "00000000",
                    parameters: "125,3,4,10,0,0,0;".into(),
                },
                OwnedTestEntity {
                    entity_type: 125,
                    form: 2,
                    label: "FLASH2".into(),
                    status: "00000000",
                    parameters: "125,5,6,10,20,0.5,0;".into(),
                },
                OwnedTestEntity {
                    entity_type: 125,
                    form: 3,
                    label: "FLASH3".into(),
                    status: "00000000",
                    parameters: "125,7,8,30,10,0,0;".into(),
                },
                OwnedTestEntity {
                    entity_type: 125,
                    form: 4,
                    label: "FLASH4".into(),
                    status: "00000000",
                    parameters: "125,9,10,40,20,0.75,0;".into(),
                },
                OwnedTestEntity {
                    entity_type: 100,
                    form: 0,
                    label: "DEFINER".into(),
                    status: "00000000",
                    parameters: "100,0,0,0,1,0,1,0;".into(),
                },
            ])),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert_eq!(
        result
            .ir()
            .geometry
            .points
            .iter()
            .filter(|point| {
                matches!(
                    point.id.as_str(),
                    "iges:model:point#D1"
                        | "iges:model:point#D3"
                        | "iges:model:point#D5"
                        | "iges:model:point#D7"
                        | "iges:model:point#D9"
                )
            })
            .count(),
        5
    );
    for (sequence, x, y) in [
        (1, 1.0, 2.0),
        (3, 3.0, 4.0),
        (5, 5.0, 6.0),
        (7, 7.0, 8.0),
        (9, 9.0, 10.0),
    ] {
        let point = result
            .ir()
            .geometry
            .points
            .iter()
            .find(|point| point.id.as_str() == format!("iges:model:point#D{sequence}"))
            .unwrap();
        assert_eq!(
            point.position().get(),
            cadmpeg_ir::math::Point3::new(x, y, 0.0)
        );
    }
    let flashes = &result.ir().native.namespace_any("iges").unwrap().arenas()["flashes"];
    assert_eq!(flashes.len(), 5);
    assert_eq!(flashes[0].fields().unwrap()["form"], 0);
    assert_eq!(
        flashes[0].fields().unwrap()["reference_entity"],
        "iges:entity:directory#11"
    );
    assert_eq!(flashes[2].fields().unwrap()["dimension_1"], 10.0);
    assert_eq!(flashes[2].fields().unwrap()["dimension_2"], 20.0);
    assert_eq!(flashes[2].fields().unwrap()["rotation"], 0.5);
    assert!(
        result.report().losses.is_empty(),
        "{:?}",
        result.report().losses
    );
    let validation = cadmpeg_ir::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{validation:#?}");
}

#[test]
fn type125_flash_is_admitted_in_v4_and_v5() {
    let global_v4 = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,6,0;";
    let global_v5 = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,8,0,0H;";
    for global in [global_v4.as_slice(), global_v5.as_slice()] {
        let result = IgesCodec
            .decode(
                &mut Cursor::new(owned_test_file_with_global(
                    &[OwnedTestEntity {
                        entity_type: 125,
                        form: 2,
                        label: "FLASH".into(),
                        status: "00000000",
                        parameters: "125,3,4,10,20,0.5,0;".into(),
                    }],
                    global,
                )),
                &DecodeOptions::default(),
            )
            .unwrap();
        assert_eq!(result.ir().geometry.points.len(), 1);
        assert_eq!(
            result.ir().native.namespace_any("iges").unwrap().arenas()["flashes"].len(),
            1
        );
        assert!(!result.report().losses.iter().any(|loss| {
            loss.code == IgesLossCode::EntityOutsideEnvelope.kind()
                || loss.code == IgesLossCode::GeometryNotProjected.kind()
        }));
    }
}

#[test]
fn type125_form0_without_defining_entity_reports_display_loss() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(owned_test_file(&[OwnedTestEntity {
                entity_type: 125,
                form: 0,
                label: "FLASH".into(),
                status: "00000000",
                parameters: "125,1,2,0,0,0;".into(),
            }])),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert_eq!(result.ir().geometry.points.len(), 1);
    assert!(result.report().losses.iter().any(|loss| {
        loss.code == IgesLossCode::DisplayDataNotProjected.kind()
            && loss
                .message
                .contains("Type 125 Form 0 has no defining entity pointer")
    }));
    let validation = cadmpeg_ir::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{validation:#?}");
}

fn flash_form0_display_losses(targets: &[(i64, i64, &str)]) -> (usize, bool, bool) {
    let mut entities = vec![OwnedTestEntity {
        entity_type: 125,
        form: 0,
        label: "FLASH".into(),
        status: "00000000",
        parameters: "125,1,2,0,0,0,3;".into(),
    }];
    entities.extend(
        targets
            .iter()
            .map(|(entity_type, form, parameters)| OwnedTestEntity {
                entity_type: *entity_type,
                form: *form,
                label: "TARGET".into(),
                status: "00000000",
                parameters: (*parameters).into(),
            }),
    );
    let result = IgesCodec
        .decode(
            &mut Cursor::new(owned_test_file(&entities)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let losses = result
        .report()
        .losses
        .iter()
        .filter(|loss| {
            loss.code == IgesLossCode::DisplayDataNotProjected.kind()
                && loss.message.contains("Type 125 Form 0")
        })
        .count();
    let point_kept = result
        .ir()
        .geometry
        .points
        .iter()
        .any(|point| point.id.as_str() == "iges:model:point#D1");
    let flashes = &result.ir().native.namespace_any("iges").unwrap().arenas()["flashes"];
    let reference_kept =
        flashes[0].fields().unwrap()["reference_entity"] == "iges:entity:directory#3";
    (losses, point_kept, reference_kept)
}

#[test]
fn type125_form0_line_target_reports_display_loss_and_keeps_reference_point() {
    assert_eq!(
        flash_form0_display_losses(&[(110, 0, "110,1,2,0,3,4,0;")]),
        (1, true, true)
    );
}

#[test]
fn type125_form0_open_arc_target_reports_display_loss() {
    assert_eq!(
        flash_form0_display_losses(&[(100, 0, "100,0,0,0,1,0,0,1;")]),
        (1, true, true)
    );
}

#[test]
fn type125_form0_closed_curve_targets_report_no_display_loss() {
    for targets in [
        vec![(100, 0, "100,0,0,0,1,0,1,0;")],
        vec![(106, 11, "106,1,4,0,0,0,1,0,1,1,0,0;")],
        vec![
            (102, 0, "102,2,5,7;"),
            (110, 0, "110,0,0,0,1,0,0;"),
            (110, 0, "110,1,0,0,0,0,0;"),
        ],
        vec![(
            126,
            0,
            "126,3,1,1,1,0,0,0,0,1,2,3,3,1,1,1,1,0,0,0,1,0,0,1,1,0,0,0,0,0,3,0,0,1;",
        )],
    ] {
        assert_eq!(
            flash_form0_display_losses(&targets),
            (0, true, true),
            "{targets:?}"
        );
    }
}

#[test]
fn type125_form0_open_spline_target_reports_display_loss() {
    assert_eq!(
        flash_form0_display_losses(&[(
            126,
            0,
            "126,3,1,1,0,0,0,0,0,1,2,3,3,1,1,1,1,0,0,0,1,0,0,1,1,0,2,0,0,0,3,0,0,1;",
        )]),
        (1, true, true)
    );
}

#[test]
fn decode_preserves_rational_bspline_weights_and_multiplicities() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(rational_nurbs_curve_file()),
            &DecodeOptions::default(),
        )
        .unwrap();

    let Some(SolvedCurveGeometry::Nurbs(nurbs)) = result.ir().geometry.curves[0].geometry.solved()
    else {
        panic!("expected a NURBS carrier");
    };
    assert_eq!(nurbs.degree(), 2);
    assert_eq!(nurbs.knots().as_slice(), [0.0, 0.0, 0.0, 1.0, 1.0, 1.0]);
    assert_eq!(nurbs.pole_rows().weights(), Some(vec![1.0, 0.5, 1.0]));
    let point = cadmpeg_ir::eval::decode::nurbs_curve_point_at(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        nurbs,
        0.5,
    )
    .map(cadmpeg_ir::units::FinitePoint3::get)
    .expect("evaluate the rational midpoint");
    assert!(
        point.distance(cadmpeg_ir::math::Point3::new(1.0, 1.0 / 3.0, 0.0)) < 1.0e-12,
        "{point:?}"
    );
    assert!(result.report().losses.is_empty());
    let validation = cadmpeg_ir::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

#[test]
fn decode_recovers_a_rational_declaration_with_equal_weights() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(equal_weight_rational_nurbs_curve_file()),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert_eq!(result.ir().geometry.curves.len(), 1);
    assert_eq!(result.report().losses.len(), 1);
    assert_eq!(
        result.report().losses[0].code,
        IgesLossCode::SplineClaimRecovered.kind()
    );
}

#[test]
fn decode_recovers_inconsistent_type_126_planar_and_closed_flags() {
    for (flags, normal) in [
        ([1, 0, 0, 0], [1, 0, 0]),
        ([1, 1, 0, 0], [0, 0, 1]),
        ([0, 0, 0, 0], [0, 0, 0]),
    ] {
        let parameters = format!(
            "126,2,2,{},{},{},{},0,0,0,1,1,1,1,0.5,1,0,0,0,1,1,0,2,0,0,0,1,{},{},{};",
            flags[0], flags[1], flags[2], flags[3], normal[0], normal[1], normal[2]
        );
        let result = IgesCodec
            .decode(
                &mut Cursor::new(polynomial_nurbs_curve_file(parameters.as_bytes())),
                &DecodeOptions::default(),
            )
            .unwrap();
        assert!(
            result.ir().geometry.curves.len() == 1,
            "flags={flags:?}: losses={:?}",
            result.report().losses
        );
        assert_eq!(result.report().losses.len(), 1, "flags={flags:?}");
        assert_eq!(
            result.report().losses[0].code,
            IgesLossCode::SplineClaimRecovered.kind(),
            "flags={flags:?}"
        );
    }
}

#[test]
fn decode_uses_strict_global_resolution_for_type_126_closed_flag() {
    for (endpoint, prop2, decoded) in [
        ("0.000999", 1, true),
        ("0.001", 0, true),
        ("0.001", 1, false),
        ("0.001001", 0, true),
    ] {
        let parameters =
            format!("126,1,1,1,{prop2},1,0,0,0,1,1,1,1,0,0,0,{endpoint},0,0,0,1,0,0,1;");
        let result = IgesCodec
            .decode(
                &mut Cursor::new(polynomial_nurbs_curve_file(parameters.as_bytes())),
                &DecodeOptions::default(),
            )
            .unwrap();

        assert_eq!(
            result.ir().geometry.curves.len(),
            1,
            "endpoint={endpoint}, PROP2={prop2}"
        );
        assert_eq!(
            result.report().losses.is_empty(),
            decoded,
            "endpoint={endpoint}, PROP2={prop2}: {:?}",
            result.report().losses
        );
        if !decoded {
            assert_eq!(
                result.report().losses[0].code,
                IgesLossCode::SplineClaimRecovered.kind()
            );
        }
    }
}

#[test]
fn declared_transform_validation_separates_frame_and_handedness_invariants() {
    let intervals = |rows: [[f64; 3]; 3]| {
        std::array::from_fn::<_, 9, _>(|index| {
            DeclaredInterval::around(rows[index / 3][index % 3], 0.0)
        })
    };

    assert_eq!(
        validate_declared_transform_frame(
            intervals([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]),
            1.0,
        ),
        Ok(())
    );
    assert_eq!(
        validate_declared_transform_frame(
            intervals([[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]),
            -1.0,
        ),
        Ok(())
    );
    assert_eq!(
        validate_declared_transform_frame(
            intervals([[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]),
            1.0,
        ),
        Err(DeclaredTransformFrameError::WrongDeterminant)
    );
    assert_eq!(
        validate_declared_transform_frame(
            intervals([[1.1, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]),
            1.0,
        ),
        Err(DeclaredTransformFrameError::NotOrthonormal)
    );
}

#[test]
fn declared_intervals_prove_or_reject_an_affine_control_polygon() {
    assert!(declared_affine_progression(
        &[0.0, 1.0, 2.0, 3.0],
        &[0.0; 4]
    ));
    assert!(declared_affine_progression(
        &[0.0, 1.000_002, 2.000_004, 3.0],
        &[0.0, 5.0e-6, 5.0e-6, 0.0]
    ));
    assert!(!declared_affine_progression(
        &[0.0, 1.0, 2.2, 3.0],
        &[0.0; 4]
    ));
}

#[test]
fn type_123_accepts_a_finite_non_unit_direction() {
    assert!(is_finite_nonzero_vector(Vector3::new(2.0, -3.0, 4.0)));
    assert!(!is_finite_nonzero_vector(Vector3::new(0.0, 0.0, 0.0)));

    let result = IgesCodec
        .decode(
            &mut Cursor::new(direction_file()),
            &DecodeOptions::default(),
        )
        .unwrap();
    let direction = &result.ir().native.namespace_any("iges").unwrap().arenas()["directions"][0];
    assert_eq!(
        direction.fields().unwrap()["components"],
        cadmpeg_core::json!([2.0, -3.0, 4.0])
    );
    assert_eq!(result.report().losses.len(), 1);
    assert_eq!(
        result.report().losses[0].code,
        IgesLossCode::EntityRetainedUnprojected.kind()
    );
}

#[test]
fn decode_treats_type_126_periodic_flag_as_evaluation_metadata() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(polynomial_nurbs_curve_file(
                b"126,2,2,1,0,1,1,0,0,0,1,1,1,1,1,1,0,0,0,1,1,0,2,0,0,0,1,0,0,1;",
            )),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert_eq!(result.ir().geometry.curves.len(), 1);
    assert!(result.report().losses.is_empty());
    let Some(SolvedCurveGeometry::Nurbs(nurbs)) = result.ir().geometry.curves[0].geometry.solved()
    else {
        panic!("expected a NURBS carrier");
    };
    assert!(!nurbs.periodic());
}

#[test]
fn decode_recovers_type_126_without_required_normal_fields() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(polynomial_nurbs_curve_file(
                b"126,1,1,1,0,1,0,0,0,1,1,1,1,0,0,0,2,0,0,0,1;",
            )),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert_eq!(result.ir().geometry.curves.len(), 1);
    assert_eq!(result.report().losses.len(), 1);
    assert_eq!(
        result.report().losses[0].code,
        IgesLossCode::SplineClaimRecovered.kind()
    );
}

#[test]
fn decode_accepts_omitted_type_126_normal_for_nonplanar_v4_and_v5() {
    let global_v4 = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,6,0;";
    let global_v5 = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,8,0,0H;";
    let parameters = "126,3,1,0,0,1,0,0,0,1,2,3,3,1,1,1,1,0,0,0,1,0,0,1,1,0,0,1,1,0,3,,,;";

    for global in [&global_v4[..], &global_v5[..]] {
        let file = owned_test_file_with_global_and_line_fonts(
            &[OwnedTestEntity {
                entity_type: 126,
                form: 0,
                label: "NURBS".into(),
                status: "00000000",
                parameters: parameters.into(),
            }],
            global,
            &[(1, 1)],
        );
        let result = IgesCodec
            .decode(&mut Cursor::new(file), &DecodeOptions::default())
            .unwrap();

        assert_eq!(result.ir().geometry.curves.len(), 1);
        assert!(!result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == IgesLossCode::GeometryNotProjected.kind()));
    }
}

#[test]
fn decode_projects_a_bounded_polynomial_bspline_curve() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(nurbs_curve_file()),
            &DecodeOptions::default(),
        )
        .unwrap();

    let Some(SolvedCurveGeometry::Nurbs(nurbs)) = result.ir().geometry.curves[0].geometry.solved()
    else {
        panic!("expected a NURBS carrier");
    };
    assert_eq!(nurbs.degree(), 1);
    assert_eq!(nurbs.knots().as_slice(), [0.0, 0.0, 1.0, 1.0]);
    assert_eq!(nurbs.control_points().len(), 2);
    assert_eq!(nurbs.weights(), None);
    assert!(!nurbs.periodic());
    assert_eq!(
        cadmpeg_ir::eval::decode::nurbs_curve_point_at(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            nurbs,
            0.5
        )
        .ok()
        .map(cadmpeg_ir::units::FinitePoint3::get),
        Some(cadmpeg_ir::math::Point3::new(1.0, 0.0, 0.0))
    );
    assert_eq!(
        result.ir().geometry.edges[0]
            .param_range()
            .map(cadmpeg_ir::units::FiniteVector::get),
        Some([0.0, 1.0])
    );
    assert!(result.report().losses.is_empty());
    let validation = cadmpeg_ir::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

#[test]
fn decode_projects_a_degree_zero_polynomial_bspline_curve() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(polynomial_nurbs_curve_file(
                b"126,0,0,0,1,1,0,0,1,1,1,2,3,0,1;",
            )),
            &DecodeOptions::default(),
        )
        .unwrap();

    let Some(SolvedCurveGeometry::Nurbs(nurbs)) = result.ir().geometry.curves[0].geometry.solved()
    else {
        panic!("expected a NURBS carrier");
    };
    assert_eq!(nurbs.degree(), 0);
    assert_eq!(nurbs.knots().as_slice(), [0.0, 1.0]);
    assert_eq!(nurbs.control_points().len(), 1);
    assert_eq!(nurbs.weights(), None);
    assert_eq!(
        cadmpeg_ir::eval::decode::nurbs_curve_point_at(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            nurbs,
            0.5
        )
        .ok()
        .map(cadmpeg_ir::units::FinitePoint3::get),
        Some(cadmpeg_ir::math::Point3::new(1.0, 2.0, 3.0))
    );
    assert_eq!(
        result.ir().geometry.edges[0]
            .param_range()
            .map(cadmpeg_ir::units::FiniteVector::get),
        Some([0.0, 1.0])
    );
    assert!(result.report().losses.is_empty());
    let validation = cadmpeg_ir::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

#[test]
fn decode_preserves_actual_weights_when_polynomial_claim_disagrees() {
    for (weights, claim_usable) in [
        ("1.,0.9999999", true),
        ("1.,0.99", false),
        ("1.D0,0.9999999D0", false),
    ] {
        let parameters = format!("126,1,1,1,0,1,0,0,0,1,1,{weights},0,0,0,2,0,0,0,1,0,0,1;");
        let result = IgesCodec
            .decode(
                &mut Cursor::new(polynomial_nurbs_curve_file(parameters.as_bytes())),
                &DecodeOptions::default(),
            )
            .unwrap();
        assert_eq!(result.ir().geometry.curves.len(), 1, "{weights}");
        assert_eq!(result.report().losses.is_empty(), claim_usable, "{weights}");
        let Some(SolvedCurveGeometry::Nurbs(nurbs)) =
            result.ir().geometry.curves[0].geometry.solved()
        else {
            panic!("expected NURBS");
        };
        assert!(
            nurbs.weights().is_some(),
            "actual unequal weights must survive {weights}"
        );
        if !claim_usable {
            assert!(result
                .report()
                .losses
                .iter()
                .any(|loss| loss.code == crate::loss::IgesLossCode::SplineClaimRecovered.kind()));
        }
    }
}

#[test]
fn decode_clamps_bspline_parameter_range_within_declared_real_significance() {
    for (range_start, decoded) in [("0.12345695", true), ("0.12", false)] {
        let parameters =
            format!("126,1,1,1,0,1,0,0.123457,0.123457,1,1,1,1,0,0,0,2,0,0,{range_start},1,0,0,1;");
        let result = IgesCodec
            .decode(
                &mut Cursor::new(polynomial_nurbs_curve_file(parameters.as_bytes())),
                &DecodeOptions::default(),
            )
            .unwrap();

        assert_eq!(
            result.ir().geometry.edges.len(),
            usize::from(decoded),
            "{range_start}"
        );
        if decoded {
            assert_eq!(
                result.ir().geometry.edges[0]
                    .param_range()
                    .map(cadmpeg_ir::units::FiniteVector::get),
                Some([0.123_457, 1.0])
            );
            assert!(result.report().losses.is_empty());
        } else {
            assert!(result.report().losses[0]
                .message
                .contains("parameter range lies outside the spline knot domain"));
        }
    }
}

#[test]
fn decode_projects_a_counterclockwise_circular_arc() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(circular_arc_file()),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert_eq!(result.ir().geometry.curves.len(), 1);
    let Some(SolvedCurveGeometry::Circle(circle_curve)) =
        result.ir().geometry.curves[0].geometry.solved()
    else {
        panic!("expected a circle carrier");
    };
    let center = circle_curve.center().get();
    let axis = circle_curve.frame().axis().as_raw();
    let ref_direction = circle_curve.frame().reference().as_raw();
    let radius = circle_curve.radius().get();
    assert_eq!(center, cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0));
    assert_eq!(*axis, cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0));
    assert_eq!(
        *ref_direction,
        cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0)
    );
    assert_eq!(radius, 1.0);
    assert_eq!(
        result.ir().geometry.edges[0]
            .param_range()
            .map(cadmpeg_ir::units::FiniteVector::get),
        Some([0.0, std::f64::consts::FRAC_PI_2])
    );
    assert!(result
        .ir()
        .geometry
        .points
        .iter()
        .any(|point| point.position().get() == cadmpeg_ir::math::Point3::new(0.0, 1.0, 0.0)));
    assert!(result.report().losses.is_empty());
    let validation = cadmpeg_ir::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

#[test]
fn decode_accepts_rounded_transformed_circular_arc_frame() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(transformed_circular_arc_file(
                b"124,1.0000049,0,0,0,0,1,0,0,0,0,1,0;",
                b"100,0,0,0,1,0,0,1;",
            )),
            &DecodeOptions::default(),
        )
        .unwrap();

    let Some(SolvedCurveGeometry::Circle(circle_curve)) =
        result.ir().geometry.curves[0].geometry.solved()
    else {
        panic!("expected a circle carrier");
    };
    let radius = circle_curve.radius().get();
    assert!((radius - 1.0).abs() < EPS_RADIUS_COMPARISON);
    assert!(
        result.report().losses.is_empty(),
        "{:#?}",
        result.report().losses
    );
    let validation = cadmpeg_ir::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

#[test]
fn decode_gives_up_transform_roundoff_beyond_its_declared_precision_as_undecoded() {
    // IGES states no receiver tolerance for orthonormality, so the decoder's
    // interval admission is its own bound: a pinned decode accepts the file.
    let mut pinned = DecodeOptions::default();
    pinned.strictness.pinned = true;
    let result = IgesCodec
        .decode(
            &mut Cursor::new(transformed_circular_arc_file(
                b"124,1.0000051,0,0,0,0,1,0,0,0,0,1,0;",
                b"100,0,0,0,1,0,0,1;",
            )),
            &pinned,
        )
        .unwrap();

    assert!(result.ir().geometry.curves.is_empty());
    assert!(result.report().losses.iter().any(|loss| {
        loss.code == cadmpeg_ir::unknown::part::Cause::Undecoded.kind()
            && loss
                .message
                .contains("not orthonormal within its declared numeric precision")
    }));
}

#[test]
fn decode_applies_declared_double_precision_to_transform_coefficients() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(transformed_circular_arc_file(
                b"124,.8D0,-.6000001D0,0,0,.6D0,.8D0,0,0,0,0,1,0;",
                b"100,0,0,0,1,0,0,1;",
            )),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert!(result.ir().geometry.curves.is_empty());
    assert!(result.report().losses.iter().any(|loss| {
        loss.message
            .contains("not orthonormal within its declared numeric precision")
    }));
}

#[test]
fn decode_canonicalizes_a_rounded_left_handed_transform() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(transformed_circular_arc_file_with_form(
                1,
                b"124,.7071068,-.7071068,0,0,.7071068,.7071068,0,0,0,0,-1,0;",
                b"100,0,0,0,1,0,0,1;",
            )),
            &DecodeOptions::default(),
        )
        .unwrap();

    let Some(SolvedCurveGeometry::Circle(circle_curve)) =
        result.ir().geometry.curves[0].geometry.solved()
    else {
        panic!("expected a circle carrier");
    };
    let axis = circle_curve.frame().axis().as_raw();
    let radius = circle_curve.radius().get();
    assert_eq!(*axis, cadmpeg_ir::math::Vector3::new(0.0, -0.0, 1.0));
    assert_eq!(radius, 1.0);
    assert!(result.report().losses.is_empty());
    let validation = cadmpeg_ir::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

#[test]
fn decode_accepts_arc_endpoints_within_model_resolution() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(transformed_circular_arc_file(
                b"124,1,0,0,0,0,1,0,0,0,0,1,0;",
                b"100,0,0,0,16,0,0,16.000999;",
            )),
            &DecodeOptions::default(),
        )
        .unwrap();

    let Some(SolvedCurveGeometry::Circle(circle_curve)) =
        result.ir().geometry.curves[0].geometry.solved()
    else {
        panic!("expected a circle carrier");
    };
    let radius = circle_curve.radius().get();
    assert!((radius - 16.0).abs() < EPS_RADIUS_COMPARISON);
    assert!(
        result.report().losses.is_empty(),
        "{:#?}",
        result.report().losses
    );
    let validation = cadmpeg_ir::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

#[test]
fn decode_rejects_arc_endpoints_beyond_model_resolution() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(transformed_circular_arc_file(
                b"124,1,0,0,0,0,1,0,0,0,0,1,0;",
                b"100,0,0,0,16,0,0,16.001001;",
            )),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert!(result.ir().geometry.curves.is_empty());
    assert!(result.report().losses.iter().any(|loss| {
        loss.message
            .contains("arc start and terminate points have different radii")
    }));
}

#[test]
fn decode_projects_a_line_as_a_normalized_bounded_wire_edge() {
    let result = IgesCodec
        .decode(&mut Cursor::new(line_file(0)), &DecodeOptions::default())
        .unwrap();

    assert_eq!(result.ir().geometry.curves.len(), 1);
    assert_eq!(result.ir().geometry.edges.len(), 1);
    assert_eq!(result.ir().geometry.points.len(), 2);
    let Some(SolvedCurveGeometry::Line(line_curve)) =
        result.ir().geometry.curves[0].geometry.solved()
    else {
        panic!("expected a line carrier");
    };
    let origin = line_curve.origin().get();
    let direction = *line_curve.direction().as_raw();
    assert_eq!(origin, cadmpeg_ir::math::Point3::new(1.0, 2.0, 3.0));
    assert_eq!(direction, cadmpeg_ir::math::Vector3::new(0.6, 0.8, 0.0));
    assert_eq!(
        result.ir().geometry.edges[0]
            .param_range()
            .map(cadmpeg_ir::units::FiniteVector::get),
        Some([0.0, 5.0])
    );
    assert_eq!(result.ir().geometry.shells[0].wire_edges().count(), 1);
    assert!(result.ir().geometry.shells[0]
        .free_vertices()
        .next()
        .is_none());
    assert_eq!(
        result.ir().geometry.curves[0]
            .source_object
            .as_ref()
            .unwrap()
            .object_id,
        "D1"
    );
    assert!(result.report().losses.is_empty());
    let validation = cadmpeg_ir::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

#[test]
fn decode_preserves_semi_bounded_and_unbounded_line_domains_natively() {
    for form in [1, 2] {
        let result = IgesCodec
            .decode(&mut Cursor::new(line_file(form)), &DecodeOptions::default())
            .unwrap();

        assert_eq!(result.ir().geometry.curves.len(), 1);
        assert!(result.ir().geometry.edges.is_empty());
        assert!(result.ir().geometry.bodies.is_empty());
        assert_eq!(
            result.ir().geometry.curves[0]
                .source_object
                .as_ref()
                .unwrap()
                .object_id,
            "D1"
        );
        assert!(result.report().losses.is_empty());
        let native = result.ir().native.namespace_any("iges").unwrap();
        assert_eq!(
            native.arenas()["entities"][0].fields().unwrap()["form"],
            form
        );
        let validation =
            cadmpeg_ir::validate_neutral(result.ir()).expect("validate the neutral model");
        assert!(validation.is_ok(), "{:#?}", validation.findings);
    }
}

#[test]
fn decode_applies_nested_transforms_reflection_units_and_model_scale_once() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(nested_transformed_point_file()),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert_eq!(result.ir().geometry.points.len(), 1);
    assert_eq!(result.ir().geometry.points[0].position().get().x, 0.0);
    assert_eq!(result.ir().geometry.points[0].position().get().y, 80.0);
    assert_eq!(result.ir().geometry.points[0].position().get().z, 60.0);
    assert_eq!(
        result.ir().native.namespace_any("iges").unwrap().arenas()["transformations"].len(),
        2
    );
    assert!(result.report().losses.is_empty());
    let validation = cadmpeg_ir::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

#[test]
fn transform_translation_overflow_after_inch_scaling_is_rejected() {
    crate::test_support::with_service_context(&[], |decode_ctx| {
        use crate::parameter::{ParameterRecord, Token, TokenValue};
        use std::collections::{BTreeMap, BTreeSet};
        let entry = transform_entry(1, 0);
        let values = [
            124.0,
            1.0,
            0.0,
            0.0,
            f64::MAX,
            0.0,
            1.0,
            0.0,
            0.0,
            0.0,
            0.0,
            1.0,
            0.0,
        ];
        let record = ParameterRecord::from_test_tokens(
            1,
            1..2,
            Vec::new(),
            values.len(),
            values
                .into_iter()
                .map(|value| Token {
                    value: TokenValue::real(value),
                    span: 0..0,
                })
                .collect(),
            Vec::new(),
        );
        let result = super::resolve_transform(
            1,
            &BTreeMap::from([(1, &entry)]),
            &BTreeMap::from([(1, &record)]),
            25.4,
            crate::global::RealPrecision {
                single_significance: 6,
                double_significance: 15,
            },
            &mut BTreeSet::new(),
            decode_ctx,
        );
        assert!(result.is_err());
    });
}

#[test]
fn transform_failures_render_original_diagnostics_without_allocating_early() {
    use super::TransformFailure;

    let cases = [
        (TransformFailure::Literal("transformation chain is cyclic"), "transformation chain is cyclic"),
        (TransformFailure::Depth, "transformation chain exceeds 64 entities"),
        (TransformFailure::MissingEntry(7), "transformation D7 is missing"),
        (TransformFailure::WrongTypeForm { sequence: 7, entity_type: 123, form: 2 }, "transformation D7 is type 123 form 2, expected defining type 124 form 0 or 1"),
        (TransformFailure::MissingParameters(7), "transformation D7 parameters are missing"),
        (TransformFailure::NonNumericCoefficient { sequence: 7, index: 12 }, "transformation D7 coefficient 12 is not numeric"),
        (TransformFailure::NonFiniteCoefficient(7), "transformation D7 has a non-finite coefficient"),
        (TransformFailure::NotOrthonormal(7), "transformation D7 linear part is not orthonormal within its declared numeric precision"),
        (TransformFailure::WrongDeterminant { sequence: 7, form: 1 }, "transformation D7 determinant disagrees with form 1 within its declared numeric precision"),
        (TransformFailure::FirstAxis(7), "transformation D7 first axis cannot be normalized"),
        (TransformFailure::SecondAxis(7), "transformation D7 second axis cannot be normalized"),
        (TransformFailure::NonFiniteScaled(7), "transformation D7 has non-finite coefficients after length scaling"),
        (TransformFailure::NonFiniteComposed(7), "transformation D7 has non-finite coefficients after composition"),
    ];
    for (reason, expected) in cases {
        assert_eq!(reason.to_string(), expected);
    }
}

#[test]
fn affine_composition_rejects_translation_overflow() {
    let transform = cadmpeg_ir::transform::Transform::affine([
        [1.0, 0.0, 0.0, f64::MAX],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .unwrap();
    assert!(transform.compose(transform).is_err());
}

#[test]
fn decode_reports_transform_translation_overflow_after_inch_scaling() {
    let global = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,1,2HIN,1,1.0,15H20260714.000000,0.001,1000.0,6Hauthor,3Horg,11,0,0H,0H;";
    let bytes = transformed_circular_arc_file_with_global(
        0,
        b"124,1,0,0,1.7D308,0,1,0,0,0,0,1,0;",
        b"100,0,0,0,1,0,0,1;",
        global,
    );
    let result = IgesCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    assert!(result.ir().geometry.curves.is_empty());
    assert!(result.report().losses.iter().any(|loss| loss
        .message
        .contains("non-finite coefficients after length scaling")));
}

mod ownership;

mod lexical_recovery;

#[test]
fn decode_wraps_a_free_line_in_one_body_region_and_shell() {
    let result = IgesCodec
        .decode(&mut Cursor::new(line_file(0)), &DecodeOptions::default())
        .unwrap();
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert_eq!(result.ir().geometry.regions.len(), 1);
    assert_eq!(result.ir().geometry.shells.len(), 1);
}

#[test]
fn source_object_names_the_directory_entry() {
    let mut entry = transform_entry(1, 0);
    entry.label = *b"HELLO   ";
    entry.level = Some(7);
    let source = super::source_object(&entry).unwrap();
    assert_eq!(source.object_id.as_str(), "D1");
    assert!(source.instance_path.is_empty());
}

#[test]
fn plane_coordinates_project_points_onto_the_plane_axes() {
    use cadmpeg_ir::math::Point3;
    let points = [Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)];
    let plane = (points[0], Vector3::new(0.0, 0.0, 1.0));
    assert_eq!(
        super::plane_coordinates(&points, plane),
        Some(vec![[0.0, 0.0], [0.0, -1.0]])
    );
}

#[test]
fn consumed_support_includes_a_referenced_transform() {
    let directory = [transform_entry(1, 0), transform_entry(3, 1)];
    let records = std::collections::BTreeMap::new();
    assert_eq!(
        super::consumed_support_sequences(&directory, &records),
        [1].into()
    );
}

#[test]
fn flash_shape_domains_follow_the_defined_dimensions() {
    let valid = super::flash_shape_valid;
    assert!(valid(0, None, None, None));
    for (form, length, width, angle) in [
        (1, 4.0, 0.0, 0.0),
        (2, 4.0, 2.0, -0.5),
        (3, 4.0, 2.0, 0.0),
        (4, 4.0, 2.0, 0.5),
        (4, 2.0, 2.0, 0.0),
    ] {
        assert!(valid(form, Some(length), Some(width), Some(angle)));
    }
    for (form, length, width, angle) in [
        (1, 0.0, 0.0, 0.0),
        (1, 4.0, 1.0, 0.0),
        (1, 4.0, 0.0, 1.0),
        (2, 4.0, 0.0, 0.0),
        (3, 2.0, 2.0, 0.0),
        (3, 4.0, 2.0, 1.0),
        (4, 1.0, 2.0, 0.0),
        (5, 4.0, 2.0, 0.0),
        (2, f64::INFINITY, 2.0, 0.0),
        (2, 4.0, f64::NAN, 0.0),
        (2, 4.0, 2.0, f64::INFINITY),
    ] {
        assert!(!valid(form, Some(length), Some(width), Some(angle)));
    }
    for form in 1..=4 {
        assert!(!valid(form, None, Some(2.0), Some(0.0)));
        assert!(!valid(form, Some(4.0), None, Some(0.0)));
        assert!(!valid(form, Some(4.0), Some(2.0), None));
    }
}

#[test]
fn type126_parallel_staging_matches_serial_and_refuses_deterministically() {
    use cadmpeg_core::decode::ResourceDimension;

    let mut entities = Vec::with_capacity(72);
    for i in 0..72 {
        let z = f64::from(i);
        entities.push(OwnedTestEntity {
            entity_type: 126,
            form: 0,
            label: format!("C{i}"),
            status: "00000000",
            parameters: format!(
                "126,1,1,0,0,1,0,0.0,0.0,1.0,1.0,1.0,1.0,0.0,0.0,{z},1.0,0.0,{z},0.0,1.0;"
            ),
        });
    }
    let bytes = owned_test_file(&entities);
    let result = IgesCodec
        .decode(&mut Cursor::new(bytes.clone()), &DecodeOptions::default())
        .unwrap();
    assert_eq!(result.ir().geometry.curves.len(), 72);
    assert_eq!(result.ir().geometry.edges.len(), 72);
    assert!(
        result.report().losses.is_empty(),
        "{:#?}",
        result.report().losses
    );

    // Hit max_entities inside the parallel Type 126 pass (past chunk 0 of 32 curves).
    // Directory parse charges 72 entities; each Type 126 curve charges 6 entities.
    let mut options = DecodeOptions::default();
    options.policy.limits.max_entities = 72 + 40 * 6 + 3;
    let err = IgesCodec
        .decode(&mut Cursor::new(bytes), &options)
        .unwrap_err();
    assert!(
        matches!(
            err,
            cadmpeg_ir::DecodeFailure::Codec(CodecError::ResourceLimit(limit))
                if limit.dimension == ResourceDimension::Entities
                    && limit.operation == "iges_geometry_primitives"
        ),
        "{err:?}"
    );
}
