// SPDX-License-Identifier: Apache-2.0

use crate::validate::validate_neutral;
use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::report::check::Check;

#[test]
fn ids_are_globally_unique_across_arenas() {
    let mut ir = unit_cube().expect("valid unit cube fixture");
    ir.geometry.points[0].id =
        cadmpeg_ir::ids::PointId::mint(ir.geometry.vertices[0].id.as_str()).unwrap();
    assert!(validate_neutral(&ir)
        .expect("validate the neutral model")
        .findings
        .iter()
        .any(|finding| finding.check == Check::Identity));
}

#[test]
fn native_order_groups_preserve_combined_name_and_finding_order() {
    let mut ir = cadmpeg_ir::CadIr::empty();
    for (format, arena, ids) in [
        ("a", "z", ["test:native:record#2", "test:native:record#1"]),
        ("a", "b.a", ["test:native:record#6", "test:native:record#5"]),
    ] {
        for id in ids {
            ir.native
                .namespace_any_mut(
                    cadmpeg_ir::design::names::CodecId::new(format).expect("a codec id"),
                )
                .arenas_mut()
                .entry(cadmpeg_core::text::NonBlankString::new(arena).expect("an arena name"))
                .or_default()
                .push(
                    cadmpeg_ir::native::NativeRecord::new(
                        id.try_into().unwrap(),
                        serde_json::Map::new(),
                    )
                    .unwrap(),
                );
        }
    }
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let mut findings = Vec::new();
    super::check_identity_and_order(
        &cadmpeg_ir::index::ModelIndex::build(&ir),
        &crate::validate::products::decode_set::file_keys(&ir),
        &mut findings,
    )
    .unwrap();
    assert_eq!(
        findings
            .iter()
            .map(|finding| (
                finding.check,
                finding.entity.as_deref(),
                finding.message.as_str()
            ))
            .collect::<Vec<_>>(),
        vec![
            (
                Check::ArenaOrder,
                Some("test:native:record#5"),
                "arena `native.a.b.a` is not strictly sorted by id"
            ),
            (
                Check::ArenaOrder,
                Some("test:native:record#1"),
                "arena `native.a.z` is not strictly sorted by id"
            ),
        ]
    );
    ctx.finish_session().unwrap();
}

#[test]
fn duplicate_identity_findings_keep_model_then_native_visit_order() {
    let mut ir = cadmpeg_ir::CadIr::empty();
    for id in [
        "test:validation:point#a",
        "test:validation:point#a",
        "test:validation:point#b",
    ] {
        ir.geometry.points.push(cadmpeg_ir::topology::Point::new(
            id.try_into().unwrap(),
            cadmpeg_ir::scalar::FinitePoint3::new(cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0))
                .unwrap(),
            None,
        ));
    }
    for id in ["test:validation:point#b", "test:validation:point#a"] {
        ir.native
            .namespace_any_mut(cadmpeg_ir::codec_id!("test"))
            .arenas_mut()
            .entry(cadmpeg_core::nonblank_literal!("records"))
            .or_default()
            .push(
                cadmpeg_ir::native::NativeRecord::new(
                    id.try_into().unwrap(),
                    serde_json::Map::new(),
                )
                .unwrap(),
            );
    }
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let mut findings = Vec::new();
    super::check_identity_and_order(
        &cadmpeg_ir::index::ModelIndex::build(&ir),
        &crate::validate::products::decode_set::file_keys(&ir),
        &mut findings,
    )
    .unwrap();
    assert_eq!(
        findings
            .iter()
            .map(|finding| (finding.check, finding.entity.as_deref()))
            .collect::<Vec<_>>(),
        [
            (Check::ArenaOrder, Some("test:validation:point#a")),
            (Check::Identity, Some("test:validation:point#a")),
            (Check::Identity, Some("test:validation:point#b")),
            (Check::Identity, Some("test:validation:point#a")),
            (Check::ArenaOrder, Some("test:validation:point#a")),
        ]
    );
    ctx.finish_session().unwrap();
}
