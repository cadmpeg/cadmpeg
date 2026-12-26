// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::feature::tests::{reference_list, test_feature, test_property};
use crate::pmdc::PmDcU32List;

pub(crate) fn fixture(form: u16) -> (PmDcFeature, Vec<PmDcFeatureProperty>) {
    (
        test_feature(
            100,
            12,
            &[(0, 1), (1, 5), (2, 49), (3, 50), (4, 3), (5, 4), (10, 51)],
        ),
        vec![
            test_property(
                1,
                PmDcFeaturePropertyKind::References {
                    family: PmDcFeatureReferenceFamily::EdgeCollection,
                    items: reference_list(&[3]),
                },
            ),
            test_property(
                2,
                PmDcFeaturePropertyKind::EdgeItem {
                    index_references: indexes(),
                    index_reference_value: -1,
                    value: 0,
                },
            ),
            test_property(
                3,
                PmDcFeaturePropertyKind::Enumeration {
                    family: PmDcFeatureEnumFamily::Chamfer,
                    type_value: 2,
                    value: form,
                },
            ),
            test_property(
                4,
                PmDcFeaturePropertyKind::Boolean {
                    name: String::new(),
                    name_value: 0,
                    value: true,
                },
            ),
            test_property(
                5,
                PmDcFeaturePropertyKind::References {
                    family: PmDcFeatureReferenceFamily::FaceCollection,
                    items: reference_list(&[7]),
                },
            ),
            test_property(
                6,
                PmDcFeaturePropertyKind::FaceItem {
                    index_references: indexes(),
                },
            ),
        ],
    )
}

fn indexes() -> PmDcU32List {
    PmDcU32List::new(2, Some(crate::pmdc::PmDcListMetadata::U32([1, 0])), vec![9])
        .expect("index list")
}
