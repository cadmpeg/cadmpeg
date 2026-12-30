// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::disallowed_methods)]

use crate::validate::validate_neutral;
use cadmpeg_ir::diff;
use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::native::NativeRecord;

#[test]
fn native_records_use_own_ids_for_counts_diff_and_validation() {
    let left = unit_cube().expect("valid unit cube fixture");
    let mut right = left.clone();
    right
        .native
        .namespace_any_mut(cadmpeg_ir::codec_id!("f3d"))
        .arenas_mut()
        .insert(
            cadmpeg_core::nonblank_literal!("act_guids"),
            vec![NativeRecord::new(
                cadmpeg_ir::ids::Identity::new("f3d:test:act-guid#0").expect("valid identity"),
                serde_json::Map::new(),
            )
            .expect("valid native identity")],
        );
    right
        .native
        .namespace_any_mut(cadmpeg_ir::codec_id!("sldprt"))
        .arenas_mut()
        .insert(
            cadmpeg_core::nonblank_literal!("configurations"),
            vec![NativeRecord::new(
                cadmpeg_ir::ids::Identity::new("sldprt:test:configuration#0")
                    .expect("valid identity"),
                serde_json::Map::new(),
            )
            .expect("valid native identity")],
        );
    right.native.finalize();

    let result = diff(&left, &right);
    assert_eq!(
        result
            .per_arena
            .iter()
            .find(|arena| arena.kind == "native.f3d.act_guids")
            .unwrap()
            .added,
        ["f3d:test:act-guid#0"]
    );
    assert_eq!(
        result
            .per_arena
            .iter()
            .find(|arena| arena.kind == "native.sldprt.configurations")
            .unwrap()
            .added,
        ["sldprt:test:configuration#0"]
    );
    cadmpeg_ir::examples::add_document_root(&mut right);
    let report = validate_neutral(&right).expect("validate the neutral model");
    assert_eq!(report.entity_counts["native.f3d.act_guids"], 1);
    assert_eq!(report.entity_counts["native.sldprt.configurations"], 1);
    assert!(report.is_ok(), "{:?}", report.findings);

    right
        .native
        .namespace_any_mut(cadmpeg_ir::codec_id!("sldprt"))
        .arenas_mut()
        .get_mut("configurations")
        .unwrap()[0] = NativeRecord::new(
        cadmpeg_ir::ids::Identity::new("f3d:test:act-guid#0").expect("valid identity"),
        serde_json::Map::new(),
    )
    .expect("valid native identity");
    right.native.finalize();
    assert!(validate_neutral(&right)
        .expect("validate the neutral model")
        .findings
        .iter()
        .any(|finding| finding.message == "entity id is not globally unique"));
}
