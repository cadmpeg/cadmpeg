// SPDX-License-Identifier: Apache-2.0
//! A CC0 Fusion component mirror whose source component lost one of its two
//! nested components before the mirror.

use super::decode;
use crate::loss::F3dLossCode;

const OUTER_MIRROR: &str = "7284026e-3689-4cdb-908d-6df9ac4761f9";
const INNER_MIRROR: &str = "601f1223-9b43-49dc-88d8-05099dbf5b20";
const INNER_TWO_MIRROR: &str = "2ab07a8d-2cae-478c-b882-d256cff3fb76";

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
