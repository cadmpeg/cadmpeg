// SPDX-License-Identifier: Apache-2.0

use super::exact_coil_face_selection;
use crate::design::test_support::{indexed_record_offsets_for_test, with_test_decode_context};
use crate::test_support::lp_utf16;
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};

const STREAM: &str = "f3d:FusionAssetName[Active]/Design1/BulkStream.dat";

#[test]
fn a_recipe_program_over_the_limit_costs_the_coil_selection_and_is_reported() {
    let mut prelude = vec![0; 10];
    prelude.push(1);
    prelude.extend_from_slice(&103u32.to_le_bytes());
    prelude.extend_from_slice(&[0; 6]);
    prelude.extend_from_slice(&1u32.to_le_bytes());
    lp_utf16(&mut prelude, "dfa12ed5-41e3-47c2-947d-286843e235df");
    lp_utf16(&mut prelude, "15afb570-2968-417f-8485-96c81b2d332f");
    prelude.extend_from_slice(&2u32.to_le_bytes());
    prelude.extend_from_slice(&0u32.to_le_bytes());
    let (bytes, recipe) = crate::test_support::over_long_face_selection(STREAM, 100, &prelude);
    let scope = DesignParameterScope::try_empty(
        &format!("{STREAM}:design-parameter-scope#80"),
        DesignFeatureKind::CoilPrimitive,
        80,
    )
    .unwrap();
    let mut losses = Vec::new();
    let selection = with_test_decode_context(|ctx| {
        exact_coil_face_selection(
            ctx,
            &bytes,
            &indexed_record_offsets_for_test(&bytes),
            &scope,
            (100, 0, "306"),
            bytes.len(),
            (
                std::slice::from_ref(&recipe),
                "Design/BulkStream.dat",
                &mut losses,
            ),
        )
    });
    assert!(selection.unwrap().is_none());
    assert_eq!(losses.len(), 1, "{losses:?}");
}
