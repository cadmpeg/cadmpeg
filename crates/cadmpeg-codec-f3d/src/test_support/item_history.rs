// SPDX-License-Identifier: Apache-2.0
//! Timelines whose items store history states in their own records.

use crate::records::entity_header::{
    DesignFeatureTimeline, DesignTimelineFrame, DesignTimelineItemHistory, DesignTimelineItemTail,
};
use crate::records::feature::scope::DesignScopeTailFlags;
use crate::records::identity::Located;

/// The flags of an item tail that sets none.
pub(crate) const PLAIN_FLAGS: DesignScopeTailFlags = DesignScopeTailFlags {
    suppression: [false; 2],
    unevaluated: false,
    wide_state: None,
    state_offset: 0,
    no_result: false,
    rolled_back: false,
    no_result_offset: 0,
    envelope_offset: None,
};

/// A timeline of `stream` whose items are the records of `histories`, each
/// with its history.
pub(crate) fn timeline(
    stream: &str,
    histories: Vec<(u64, DesignTimelineItemHistory)>,
) -> DesignFeatureTimeline {
    let one = std::num::NonZeroU64::MIN;
    let items = histories
        .iter()
        .map(|&(value, _)| Located { value, offset: 0 })
        .collect();
    DesignFeatureTimeline::try_new(
        crate::ids::native_design_feature_timeline_id_in_stream(stream, 0),
        DesignTimelineFrame::test_items(0, items),
        crate::records::references::DesignClassTag::try_from("256".to_owned()).unwrap(),
        one,
        0,
        one,
    )
    .unwrap()
    .with_item_tails(
        histories
            .into_iter()
            .map(|(record_index, history)| DesignTimelineItemTail {
                record_index,
                flags: PLAIN_FLAGS,
                history: Some(history),
                parameter_owner_record_indices: Vec::new(),
            })
            .collect(),
    )
    .unwrap()
}
