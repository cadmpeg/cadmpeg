// SPDX-License-Identifier: Apache-2.0
//! An `Extrude` profile face on one of two bodies, where the other body is a
//! copy whose faces carry some of the names.

use super::deleted_group::{bind_operation, copied_body};
use super::prior_feature::without_face;
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;

#[test]
fn a_profile_takes_the_face_with_its_full_name_where_the_extrude_changes_it_alone() {
    let (mut operand, topology) = copied_body();
    operand.scope_reference_ordinal = 0;
    let own_name = F3dLossCode::FeatureFaceRecipeOwnNameAssumed.kind();
    let bound_face = F3dLossCode::FeatureExtrudeFaceRecipeBoundFaceAssumed.kind();
    let bind = |result, updated: &[i64]| {
        bind_operation(
            DesignFeatureKind::Extrude,
            operand.clone(),
            (topology.clone(), result),
            updated,
        )
    };
    assert_eq!(
        bind(topology.clone(), &[100]),
        (vec![100], vec![own_name.clone()])
    );
    assert_eq!(
        bind(without_face(&topology, 100), &[]),
        (vec![100], vec![own_name])
    );
    assert_eq!(bind(topology.clone(), &[104]), (vec![104], vec![]));
    for updated in [&[][..], &[100, 104]] {
        assert_eq!(
            bind(topology.clone(), updated),
            (vec![104], vec![bound_face.clone()]),
            "{updated:?}"
        );
    }
}
