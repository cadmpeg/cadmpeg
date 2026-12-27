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

#[test]
fn an_empty_edge_item_leaves_the_listed_edges_of_a_chamfer() {
    let (source, mut properties) = fixture(0);
    properties[0].edit(|payload| {
        payload.kind = PmDcFeaturePropertyKind::References {
            family: PmDcFeatureReferenceFamily::EdgeCollection,
            items: reference_list(&[3, 8]),
        };
    });
    properties.push(test_property(
        7,
        PmDcFeaturePropertyKind::EdgeItem {
            index_references: PmDcU32List::new(2, None, Vec::new()).expect("empty index list"),
            index_reference_value: -1,
            value: 0,
        },
    ));
    let operands = operands(
        &source,
        |reference| {
            properties.iter().find(|property| {
                Some(property.identity.record_ordinal) == reference.record_ordinal()
            })
        },
        |_| Length::new(2.0),
        |_| None,
    )
    .map_err(NativeReason::note)
    .expect("a chamfer of the listed edge");
    assert_eq!(operands.edges.identity.record_ordinal, 1);
}
