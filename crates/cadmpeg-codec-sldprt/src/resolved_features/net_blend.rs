// SPDX-License-Identifier: Apache-2.0
//! Native net-blend reference cells and control cells.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::View;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::report::loss::LossNote;
use std::ops::Range;

use super::scalars::LaneObjects;
use super::stream_votes::StreamVotes;
use crate::carchive::rules::feature::opens_with_tail_marker;
use crate::layout::feature_object_block_tail as tail;
use crate::layout::net_blend_controls as controls;
use crate::layout::net_blend_reference_prefix as prefix;
use crate::loss::SldprtLossCode;
use crate::records::{indexed_features, FeatureHistory, FeatureInputLane};
use cadmpeg_core::mfc_string::{text_range, MARKER as STRING_MARKER};

const TAIL_STEP: usize = 4;
const TAIL_LENGTHS: [usize; 3] = [tail::LEN - TAIL_STEP, tail::LEN, tail::LEN + TAIL_STEP];
/// First `swVersion` whose block tail is longer than the shortest one.
const FULL_TAIL_VERSION: u32 = 10000;
/// First `swVersion` whose block tail carries the optional last word.
const EXTENDED_TAIL_VERSION: u32 = 11000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Inputs {
    reference_cells: [(u16, u16); 2],
    controls: [u32; 6],
}

fn inputs(bytes: &[u8]) -> Option<Inputs> {
    let head = bytes.get(..prefix::LEN)?;
    if View::u16_le_at(head, prefix::ZERO)? != prefix::ZERO_VALUE
        || head.get(
            prefix::FIRST_MARKER..const { prefix::FIRST_MARKER + prefix::FIRST_MARKER_VALUE.len() },
        ) != Some(prefix::FIRST_MARKER_VALUE.as_slice())
        || head.get(
            prefix::SECOND_MARKER
                ..const { prefix::SECOND_MARKER + prefix::SECOND_MARKER_VALUE.len() },
        ) != Some(prefix::SECOND_MARKER_VALUE.as_slice())
    {
        return None;
    }
    let first_tag = View::u16_le_at(head, prefix::FIRST_TAG)?;
    let second_tag = View::u16_le_at(head, prefix::SECOND_TAG)?;
    let first_reference = View::u16_le_at(head, prefix::FIRST_REFERENCE)?;
    let second_reference = View::u16_le_at(head, prefix::SECOND_REFERENCE)?;
    if first_tag != prefix::FIRST_TAG_VALUE
        || second_tag != prefix::SECOND_TAG_VALUE
        || [first_reference, second_reference]
            .into_iter()
            .any(|reference| reference == 0 || reference >= 0x8000)
    {
        return None;
    }
    let bytes = bytes.get(prefix::LEN..prefix::LEN + controls::LEN)?;
    Some(Inputs {
        reference_cells: [(first_tag, first_reference), (second_tag, second_reference)],
        controls: [
            u32::from(View::u16_le_at(bytes, controls::FIRST)?),
            View::u32_le_at(bytes, controls::SECOND)?,
            View::u32_le_at(bytes, controls::THIRD)?,
            View::u32_le_at(bytes, controls::FOURTH)?,
            View::u32_le_at(bytes, controls::FIFTH)?,
            u32::from(View::u16_le_at(bytes, controls::SIXTH)?),
        ],
    })
}

fn inputs_after_tail(bytes: &[u8], end: usize, preferred: usize) -> Option<(Inputs, usize)> {
    std::iter::once(preferred)
        .chain(TAIL_LENGTHS)
        .find_map(|width| {
            let follower = bytes.get(end.checked_add(width)?..)?;
            inputs(follower).map(|value| (value, width))
        })
}

fn object_inputs(bytes: &[u8], preferred: usize) -> Option<(Inputs, usize)> {
    let mut found = None;
    for at in memchr::memmem::find_iter(bytes, &STRING_MARKER) {
        let Some(end) = text_range(bytes, at).map(|text| text.end) else {
            continue;
        };
        if bytes
            .get(end..)
            .is_none_or(|tail| !opens_with_tail_marker(tail))
            || View::u16_le_at(bytes, end.checked_add(tail::TWO)?) != Some(2)
        {
            continue;
        }
        let Some(value) = inputs_after_tail(bytes, end, preferred) else {
            continue;
        };
        if found.is_some() {
            return None;
        }
        found = Some(value);
    }
    found
}

/// The tail length that the version of a feature stream prefers.
fn preferred_tail(version: Option<u32>) -> usize {
    let Some(version) = version else {
        return tail::LEN;
    };
    if version >= EXTENDED_TAIL_VERSION {
        tail::LEN + TAIL_STEP
    } else if version >= FULL_TAIL_VERSION {
        tail::LEN
    } else {
        tail::LEN - TAIL_STEP
    }
}

pub(crate) fn enrich(
    histories: &mut [FeatureHistory],
    lanes: &[FeatureInputLane],
    version: impl Fn(&FeatureInputLane) -> Option<u32>,
    votes: &StreamVotes,
) -> Vec<LossNote> {
    let mut losses = Vec::new();
    let objects = LaneObjects::new(histories, lanes);
    let records = indexed_features(histories)
        .filter(|(_, feature)| feature.input_class.as_deref() == Some("moNetBlend_c"))
        .filter_map(|(key, feature)| {
            let read = |lane: &FeatureInputLane, object: Range<usize>| {
                let preferred = preferred_tail(version(lane));
                let (value, width) = object_inputs(&lane.native_payload[object], preferred)?;
                Some((value, (width != preferred).then_some(width)))
            };
            Some((key, objects.decided(votes, feature, read)?))
        })
        .collect::<Vec<_>>();
    for ((history, feature), (value, assumed_width)) in records {
        let feature = &mut histories[history].features[feature];
        if let Some(width) = assumed_width {
            losses.push(
                SldprtLossCode::FeatureArchiveLayoutAssumed
                    .note(format!(
                        "moNetBlend_c {}: assume feature block tail length {width}",
                        feature.id
                    ))
                    .with_entity(feature.id.as_str()),
            );
        }
        for (name, group) in ["NetBlendReferenceCell1", "NetBlendReferenceCell2"]
            .into_iter()
            .zip(&value.reference_cells)
        {
            let (tag, reference) = group;
            let text = format!("{tag}:{reference}");
            if let Some(name) = NonBlankString::new(name) {
                feature.properties.entry(name).or_insert(text);
            }
        }
        for (index, value) in (1_usize..).zip(&value.controls) {
            if let Some(name) = NonBlankString::new(format!("NetBlendControl{index}")) {
                feature
                    .properties
                    .entry(name)
                    .or_insert_with(|| value.to_string());
            }
        }
    }
    losses
}
