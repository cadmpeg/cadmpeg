// SPDX-License-Identifier: Apache-2.0

use super::raw_body_map_pair;
use crate::test_support::body_map_fixture::resolved_body_binding;
use crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh;
use crate::test_support::zip_fixture::{f3d_with_smbh_and_protein, with_scan};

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
        crate::materials::resolved_body_for_map_pair_indexed(
            &index,
            "f3d:Design/BulkStream.dat:body-binding#100",
            7,
            100,
            11,
            108,
        )
        .unwrap()
        .as_ref()
        .map(cadmpeg_ir::ids::BodyId::as_str),
        Some("f3d:model:body#1")
    );
    assert_eq!(
        crate::materials::resolved_body_for_map_pair_indexed(
            &index,
            "f3d:Design/Other/BulkStream.dat:body-binding#200",
            7,
            200,
            22,
            208,
        )
        .unwrap()
        .as_ref()
        .map(cadmpeg_ir::ids::BodyId::as_str),
        Some("f3d:model:body#2")
    );
    assert!(crate::materials::resolved_body_for_map_pair_indexed(
        &index,
        "f3d:Design/BulkStream.dat:body-binding#999",
        7,
        999,
        99,
        1007,
    )
    .unwrap()
    .is_none());
    assert!(crate::materials::resolved_body_for_map_pair_indexed(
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
        crate::materials::unique_body_map_pair_indexed(&pair_index, 11, "body")
            .unwrap()
            .map(|pair| pair.asm_key_offset),
        Some(100)
    );
    assert!(
        crate::materials::unique_body_map_pair_indexed(&pair_index, 99, "body")
            .unwrap()
            .is_none()
    );
    assert!(crate::materials::unique_body_map_pair_indexed(&pair_index, 22, "body").is_err());

    let archive = f3d_with_smbh_and_protein(&synthetic_geometry_smbh());
    with_scan(&archive, |scan| {
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let assets = crate::materials::decode_assets(&ctx, scan).unwrap();
        let assignments = crate::materials::decode_design_assignments(scan).unwrap();
        let split =
            crate::materials::bind_with_body_bindings(&ctx, scan, assets, &assignments, &bindings)
                .unwrap();
        let combined = crate::materials::decode_with_body_bindings(&ctx, scan, &bindings).unwrap();
        assert_eq!(split.appearances, combined.appearances);
        assert_eq!(split.bindings, combined.bindings);
        assert_eq!(split.physical_materials, combined.physical_materials);
        assert_eq!(split.mass_properties, combined.mass_properties);
        assert_eq!(
            split.body_presentation_names,
            combined.body_presentation_names
        );
        assert_eq!(split.losses, combined.losses);
    });
}
