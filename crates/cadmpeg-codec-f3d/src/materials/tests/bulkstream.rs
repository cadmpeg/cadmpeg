// SPDX-License-Identifier: Apache-2.0

use super::raw_body_map_pair;
use crate::test_support::body_map_fixture::resolved_body_binding;

#[test]
fn single_pass_bulkstream_matches_legacy_binding() {
    let bindings = [
        resolved_body_binding(
            "Design/BulkStream.dat",
            100,
            11,
            "BREP.0.smbh",
            "f3d:model:body#1",
        ),
        resolved_body_binding(
            "Design/Other/BulkStream.dat",
            200,
            22,
            "BREP.1.smbh",
            "f3d:model:body#2",
        ),
        resolved_body_binding(
            "Design/Other/BulkStream.dat",
            300,
            33,
            "BREP.1.smbh",
            "f3d:model:body#3",
        ),
        resolved_body_binding(
            "Design/Other/BulkStream.dat",
            300,
            33,
            "BREP.1.smbh",
            "f3d:model:body#4",
        ),
    ];
    let index = crate::materials::index_body_bindings(&bindings);
    assert_eq!(
        crate::materials::binding_for_map_pair(
            &index,
            "f3d:Design/BulkStream.dat:body-binding#100",
            7,
            100,
            11,
            108,
        )
        .unwrap()
        .and_then(|binding| binding.body.as_ref())
        .map(cadmpeg_ir::ids::BodyId::as_str),
        Some("f3d:model:body#1")
    );
    assert_eq!(
        crate::materials::binding_for_map_pair(
            &index,
            "f3d:Design/Other/BulkStream.dat:body-binding#200",
            7,
            200,
            22,
            208,
        )
        .unwrap()
        .and_then(|binding| binding.body.as_ref())
        .map(cadmpeg_ir::ids::BodyId::as_str),
        Some("f3d:model:body#2")
    );
    assert!(crate::materials::binding_for_map_pair(
        &index,
        "f3d:Design/BulkStream.dat:body-binding#999",
        7,
        999,
        99,
        1007,
    )
    .unwrap()
    .is_none());
    assert!(crate::materials::binding_for_map_pair(
        &index,
        "f3d:Design/Other/BulkStream.dat:body-binding#300",
        7,
        300,
        33,
        308,
    )
    .is_err());

    let pairs = [
        raw_body_map_pair(100, 11),
        raw_body_map_pair(200, 22),
        raw_body_map_pair(300, 22),
    ];
    let pair_index = crate::materials::index_body_map(&pairs);
    assert_eq!(
        crate::materials::unique_body_map_pair_indexed(&pair_index, 11)
            .map(|pair| pair.asm_key_offset),
        Some(100)
    );
    for entity in [99, 22] {
        assert!(crate::materials::unique_body_map_pair_indexed(&pair_index, entity).is_none());
    }
}
