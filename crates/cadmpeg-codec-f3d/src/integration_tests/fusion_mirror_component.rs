// SPDX-License-Identifier: Apache-2.0
//! A CC0 Fusion component mirror whose source component lost one of its two
//! nested components before the mirror.

use super::decode;
use crate::loss::F3dLossCode;

const OUTER_MIRROR: &str = "81cd7e12-0e0f-4199-ae32-247403e9224b";
const INNER_MIRROR: &str = "a702be19-c988-4c33-9d72-b3610be845e0";
const INNER_TWO_MIRROR: &str = "8578f6fb-ec9d-4966-b392-5373866aa5ac";

#[test]
fn a_component_mirror_leaves_the_copy_of_a_removed_component_out_of_the_product() {
    let result = decode(
        include_bytes!("../../../../corpus/f3d/mirror_component_with_removed_child.f3d").to_vec(),
    );
    let suppressed = |guid: &str| {
        let mut named = result
            .ir()
            .model
            .occurrences
            .iter()
            .filter(|occurrence| occurrence.id.as_str().ends_with(guid));
        let occurrence = named.next().expect("a mirrored occurrence");
        assert!(named.next().is_none());
        occurrence.suppressed
    };
    assert_eq!(suppressed(OUTER_MIRROR), None);
    assert_eq!(suppressed(INNER_TWO_MIRROR), None);
    assert_eq!(suppressed(INNER_MIRROR), Some(true));
    assert_eq!(
        result
            .report()
            .losses
            .iter()
            .filter(
                |loss| loss.code == F3dLossCode::FeatureDerivedInstanceUnplacedSuppressed.kind()
            )
            .count(),
        1
    );
}
