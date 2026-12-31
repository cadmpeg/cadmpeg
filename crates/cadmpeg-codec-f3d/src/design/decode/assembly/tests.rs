// SPDX-License-Identifier: Apache-2.0

use super::exact_legacy_as_built_face_selection;
use crate::design::decode::operands::face_operand_frames::RecipeIndex;
use crate::design::test_support::{indexed_record_offsets_for_test, with_test_decode_context};
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};

const STREAM: &str = "f3d:FusionAssetName[Active]/Design1/BulkStream.dat";

#[test]
fn a_recipe_program_over_the_limit_costs_the_legacy_selection_and_is_reported() {
    let (bytes, recipe) = crate::test_support::over_long_face_selection(STREAM, 100, &[0; 10]);
    let scope = DesignParameterScope::try_empty(
        &format!("{STREAM}:design-parameter-scope#80"),
        DesignFeatureKind::Fillet,
        80,
    )
    .unwrap();
    let mut losses = Vec::new();
    let selection = with_test_decode_context(|ctx| {
        exact_legacy_as_built_face_selection(
            ctx,
            &bytes,
            &indexed_record_offsets_for_test(&bytes),
            &scope,
            1,
            (100, "306"),
            (
                &RecipeIndex::new(std::slice::from_ref(&recipe)),
                "Design/BulkStream.dat",
                &mut losses,
            ),
        )
    });
    assert!(selection.unwrap().is_none());
    assert_eq!(losses.len(), 1, "{losses:?}");
}
