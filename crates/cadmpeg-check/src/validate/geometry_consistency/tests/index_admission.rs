// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::math::Point3;

#[test]
fn geometric_checks_reuse_the_prepared_index_without_copying_native_identities() {
    let mut ir = CadIr::empty();
    ir.native
        .namespace_any_mut(cadmpeg_ir::codec_id!("test"))
        .arenas_mut()
        .insert(
            cadmpeg_core::nonblank_literal!("records"),
            (0..1_000)
                .map(|ordinal| {
                    cadmpeg_ir::NativeRecord::new(
                        cadmpeg_ir::ids::Identity::new(format!("test:native:record#{ordinal}"))
                            .unwrap(),
                        serde_json::Map::new(),
                    )
                    .unwrap()
                })
                .collect(),
        );
    let index = cadmpeg_ir::index::ModelIndex::build(&ir);
    let mut policy = DecodePolicy::service();
    policy.limits.max_retained_bytes = 0;
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let mut findings = Vec::new();
    super::super::check_pcurve_surface_consistency(
        &ctx,
        &index,
        &cadmpeg_ir::eval::admission::ModelEvaluationPass::new(),
        &mut findings,
        None,
    )
    .unwrap();
    super::super::check_procedural_support_consistency(
        &ctx,
        &index,
        &cadmpeg_ir::eval::admission::ModelEvaluationPass::new(),
        &mut findings,
    )
    .unwrap();
    assert!(findings.is_empty());
    ctx.finish_session().unwrap();
}

#[test]
fn geometric_vertex_indexes_keep_last_duplicate_and_skip_missing_points() {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let vertex = ir.geometry.vertices[0].clone();
    let mut point = ir
        .geometry
        .points
        .iter()
        .find(|point| point.id == vertex.point)
        .unwrap()
        .clone();
    point.set_position(cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(7.0, 8.0, 9.0)).unwrap());
    ir.geometry.points.push(point);
    let mut missing = vertex.clone();
    missing.point = "test:model:point#missing".try_into().unwrap();
    ir.geometry.vertices.push(missing);
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_retained_bytes = 0;
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    {
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
        assert_eq!(
            index.vertex_position(vertex.id.as_str()),
            Some(&(
                Point3::new(7.0, 8.0, 9.0),
                vertex
                    .tolerance
                    .map(cadmpeg_ir::scalar::PositiveLength::get)
            ))
        );
    }
    ctx.finish_session().unwrap();
}
