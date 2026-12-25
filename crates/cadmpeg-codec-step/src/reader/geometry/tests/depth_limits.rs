// SPDX-License-Identifier: Apache-2.0
//! Recursion-depth refusals in the STEP geometry reader.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::CodecError;

use crate::test_support::{
    assert_depth_refusal, assert_recursion_limit, p21_data, with_depth_limit,
};

#[test]
fn pcurve_geometry_walk_refuses_depth_limit() {
    let source = p21_data("#1=UNKNOWN_CURVE();");
    assert_depth_refusal(
        source.as_bytes(),
        0,
        "step_pcurve_geometry_walk",
        |exchange, ctx| {
            super::super::decode_pcurve_geometry(
                1,
                exchange,
                super::super::PcurveSources {
                    points: &BTreeMap::new(),
                    vectors: &BTreeMap::new(),
                    placements: &BTreeMap::new(),
                    transformations: &BTreeMap::new(),
                    angle_scale: 1.0,
                },
                &mut Vec::new(),
                &mut BTreeSet::new(),
                ctx,
            )
        },
    );
}

fn surface_scale_refusal(depth_limit: u64) -> CodecError {
    with_depth_limit(b"", depth_limit, |ctx| {
        let ir = cadmpeg_ir::document::CadIr::empty();
        let id = cadmpeg_ir::ids::SurfaceId::mint("test:model:surface#1").expect("valid identity");
        super::super::surface_parameter_scales_for_step(
            &ir,
            &id,
            &cadmpeg_ir::geometry::SurfaceGeometry::Solved(
                cadmpeg_ir::geometry::SolvedSurfaceGeometry::Unknown { record: None },
            ),
            1.0,
            1.0,
            &super::super::CurveParameterScales::default(),
            ctx,
        )
        .expect_err("surface scale exceeds limit")
    })
}

#[test]
fn surface_parameter_scale_walk_refuses_depth_limit() {
    assert_recursion_limit(
        &surface_scale_refusal(0),
        "step_surface_parameter_scale_walk",
    );
}

#[test]
fn surface_geometry_scale_walk_refuses_depth_limit() {
    assert_recursion_limit(
        &surface_scale_refusal(1),
        "step_surface_geometry_scale_walk",
    );
}

#[test]
fn directrix_geometry_scale_walk_refuses_depth_limit() {
    with_depth_limit(b"", 0, |ctx| {
        let error = super::super::directrix_geometry_parameter_scale(
            &cadmpeg_ir::geometry::SolvedCurveGeometry::Unknown { record: None },
            1.0,
            1.0,
            ctx,
        )
        .expect_err("directrix scale exceeds limit");
        assert_recursion_limit(&error, "step_directrix_geometry_scale_walk");
    });
}

#[test]
fn trim_parameter_value_walk_refuses_depth_limit() {
    with_depth_limit(b"", 0, |ctx| {
        let points = BTreeMap::new();
        let geometry = cadmpeg_ir::geometry::SolvedCurveGeometry::Unknown { record: None };
        let mut losses = Vec::new();
        let context = super::super::TrimParameterContext {
            points: &points,
            geometry: Some(&geometry),
            parameter_scale: 1.0,
            parameter_offset: 0.0,
            tolerance: 1.0,
            master_representation: super::super::TrimMasterRepresentation::Parameter,
            record_id: 1,
            losses: &mut losses,
            ctx,
        };
        let error = super::super::trim_parameter_value(&crate::parse::Value::Integer(1), &context)
            .expect_err("trim parameter walk exceeds limit");
        assert_recursion_limit(&error, "step_trim_parameter_value_walk");
    });
}
