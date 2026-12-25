// SPDX-License-Identifier: Apache-2.0
//! Linked Reverse Normal scopes and Design timelines.

use cadmpeg_f3d_native::records::entity_header::DesignFeatureTimeline;
use cadmpeg_f3d_native::records::feature::body_ops::DesignReverseNormalOperation;
use cadmpeg_f3d_native::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};
use cadmpeg_f3d_native::records::identity::Located;

pub(crate) const STREAM: &str = "f3d:native/BulkStream.dat";
const GROUP: u32 = 704;

pub(crate) fn linked(record_index: u32, link: Option<&str>) -> DesignParameterScope {
    let mut scope = DesignParameterScope::try_empty(
        &format!("{STREAM}:design-parameter-scope#{record_index}"),
        DesignFeatureKind::ReverseNormal,
        record_index,
    )
    .unwrap();
    if let DesignScopePayloadMut::ReverseNormal(slot) = scope.payload_mut() {
        *slot = Some(DesignReverseNormalOperation {
            body_group: Located {
                value: GROUP,
                offset: 26,
            },
            link: link.map(|guid| Located {
                value: cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText::try_from(
                    guid.to_owned(),
                )
                .unwrap(),
                offset: 40,
            }),
        });
    }
    scope
}

pub(crate) fn timeline(items: &[u64]) -> DesignFeatureTimeline {
    timeline_in(STREAM, items)
}

pub(crate) fn timeline_in(stream: &str, items: &[u64]) -> DesignFeatureTimeline {
    crate::design::test_support::timeline_with(stream, 10, 35, 0, 17, items)
}
