// SPDX-License-Identifier: Apache-2.0
//! Native net-blend reference cells and control cells.

use cadmpeg_core::decode::View;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::report::loss::LossNote;
use std::collections::BTreeMap;

use super::scalars::{FeatureObjectNames, FeatureObjectStarts};
use crate::carchive::rules::feature::opens_with_tail_marker;
use crate::layout::feature_object_block_tail as tail;
use crate::layout::net_blend_controls as controls;
use crate::layout::net_blend_reference_prefix as prefix;
use crate::loss::SldprtLossCode;
use crate::records::{FeatureHistory, FeatureInputLane};

/// Bytes by which the accepted block-tail lengths differ.
const TAIL_STEP: usize = 4;
/// Block-tail lengths the reader accepts, after the version-preferred one.
const TAIL_LENGTHS: [usize; 3] = [tail::LEN - TAIL_STEP, tail::LEN, tail::LEN + TAIL_STEP];
/// First `swVersion` whose block tail is longer than the shortest one.
const FULL_TAIL_VERSION: u32 = 10000;
/// First `swVersion` whose block tail carries the optional last word.
const EXTENDED_TAIL_VERSION: u32 = 11000;

#[derive(Debug, PartialEq, Eq)]
struct Inputs {
    reference_cells: [(u16, u16); 2],
    controls: [u32; 6],
}

fn inputs(bytes: &[u8]) -> Option<Inputs> {
    let head = bytes.get(..prefix::LEN)?;
    if View::u16_le_at(head, prefix::ZERO)? != prefix::ZERO_VALUE
        || head.get(prefix::FIRST_MARKER..prefix::FIRST_MARKER + prefix::FIRST_MARKER_VALUE.len())
            != Some(prefix::FIRST_MARKER_VALUE.as_slice())
        || head
            .get(prefix::SECOND_MARKER..prefix::SECOND_MARKER + prefix::SECOND_MARKER_VALUE.len())
            != Some(prefix::SECOND_MARKER_VALUE.as_slice())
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

/// The inputs behind a tail starting at `end`: the preferred length first,
/// then each accepted length whose follower reads as the reference prefix.
fn inputs_after_tail(bytes: &[u8], end: usize, preferred: usize) -> Option<(Inputs, usize)> {
    std::iter::once(preferred)
        .chain(TAIL_LENGTHS)
        .find_map(|width| {
            let follower = bytes.get(end.checked_add(width)?..)?;
            inputs(follower).map(|value| (value, width))
        })
}

/// Find the inputs after one framed block tail, with the tail length that
/// carried them.
fn object_inputs(bytes: &[u8], preferred: usize) -> Option<(Inputs, usize)> {
    let mut found = None;
    for at in memchr::memmem::find_iter(bytes, &[0xff, 0xfe, 0xff]) {
        let Some(&length) = bytes.get(at + 3) else {
            continue;
        };
        let length = usize::from(length);
        let end = at.checked_add(4 + length * 2)?;
        if !bytes.get(end..).is_some_and(opens_with_tail_marker)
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

/// The tail length the declared `swVersion` prefers.
fn preferred_tail(version: Option<&str>) -> usize {
    let Some(version) = version.and_then(|value| value.parse::<u32>().ok()) else {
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
    version: Option<&str>,
) -> Vec<LossNote> {
    let preferred = preferred_tail(version);
    let mut losses = Vec::new();
    let mut records = BTreeMap::new();
    for lane in lanes {
        let names = FeatureObjectNames::new(&lane.names);
        let starts = FeatureObjectStarts::new(histories, &names);
        for feature in histories.iter().flat_map(|history| &history.features) {
            if feature.input_class.as_deref() != Some("moNetBlend_c") {
                continue;
            }
            let Some(name) = names.of(feature) else {
                continue;
            };
            let value = (|| {
                let start = usize::try_from(name.offset).ok()?;
                let end = starts.end(name.offset, lane.native_payload.len());
                object_inputs(lane.native_payload.get(start..end)?, preferred)
            })();
            records
                .entry(feature.id.clone())
                .and_modify(|entry| {
                    if *entry != value {
                        *entry = None;
                    }
                })
                .or_insert(value);
        }
    }
    for feature in histories
        .iter_mut()
        .flat_map(|history| &mut history.features)
    {
        let Some(Some((value, width))) = records.get(&feature.id) else {
            continue;
        };
        if *width != preferred {
            losses.push(SldprtLossCode::FeatureArchiveLayoutAssumed.note(format!(
                "moNetBlend_c {}: assume feature block tail length {width}",
                feature.id
            )));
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
        for (index, value) in value.controls.iter().enumerate() {
            if let Some(name) = NonBlankString::new(format!("NetBlendControl{}", index + 1)) {
                feature
                    .properties
                    .entry(name)
                    .or_insert_with(|| value.to_string());
            }
        }
    }
    losses
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prefix() -> Vec<u8> {
        let mut bytes = 0u16.to_le_bytes().to_vec();
        for reference in [17u16, 29] {
            bytes.extend(1u32.to_le_bytes());
            bytes.extend(1u16.to_le_bytes());
            bytes.extend(reference.to_le_bytes());
        }
        bytes.extend(0u16.to_le_bytes());
        for value in [1u32, 42, 3, 1] {
            bytes.extend(value.to_le_bytes());
        }
        bytes.extend(1u16.to_le_bytes());
        bytes
    }

    #[test]
    fn retains_both_reference_cells_and_each_control_cell() {
        let decoded = inputs(&prefix()).unwrap();
        assert_eq!(decoded.reference_cells, [(1, 17), (1, 29)]);
        assert_eq!(decoded.controls, [0, 1, 42, 3, 1, 1]);
    }

    #[test]
    fn refuses_truncation_and_non_reference_entries() {
        let mut bytes = prefix();
        for end in 0..bytes.len() {
            assert!(inputs(&bytes[..end]).is_none());
        }
        bytes[8..10].copy_from_slice(&0x8001u16.to_le_bytes());
        assert!(inputs(&bytes).is_none());
        bytes[8..10].copy_from_slice(&17u16.to_le_bytes());
        bytes[2..6].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(inputs(&bytes).is_none());
    }

    fn frame_with(width: usize) -> Vec<u8> {
        let mut bytes = vec![0xff, 0xfe, 0xff, 0];
        let mut trailer = vec![0; width];
        trailer[..5].copy_from_slice(&[0, 0xff, 0xff, 0, 0]);
        trailer[tail::TWO..tail::TWO + 2].copy_from_slice(&2u16.to_le_bytes());
        bytes.extend(trailer);
        bytes.extend(prefix());
        bytes
    }

    fn frame() -> Vec<u8> {
        frame_with(tail::LEN)
    }

    fn found() -> Inputs {
        inputs(&prefix()).unwrap()
    }

    #[test]
    fn block_tail_frames_the_native_prefix() {
        assert_eq!(
            object_inputs(&frame(), tail::LEN),
            Some((found(), tail::LEN))
        );
        let mut bytes = frame();
        bytes[4] = 2;
        assert!(object_inputs(&bytes, tail::LEN).is_none());
    }

    #[test]
    fn a_tail_marker_that_opens_with_byte_one_frames_the_native_prefix() {
        let mut bytes = frame();
        bytes[4] = 1;
        assert_eq!(object_inputs(&bytes, tail::LEN), Some((found(), tail::LEN)));
    }

    #[test]
    fn two_framed_prefixes_are_ambiguous() {
        let mut bytes = frame();
        bytes.extend(frame());
        assert!(object_inputs(&bytes, tail::LEN).is_none());
    }

    #[test]
    fn a_sixty_four_byte_tail_is_found_whatever_length_is_preferred() {
        for preferred in TAIL_LENGTHS {
            assert_eq!(
                object_inputs(&frame(), preferred),
                Some((found(), tail::LEN))
            );
        }
    }

    #[test]
    fn a_sixty_byte_tail_finds_both_reference_cells_and_all_six_controls() {
        let width = tail::LEN - TAIL_STEP;
        let (value, length) = object_inputs(&frame_with(width), tail::LEN).unwrap();
        assert_eq!(length, width);
        assert_eq!(value.reference_cells, [(1, 17), (1, 29)]);
        assert_eq!(value.controls, [0, 1, 42, 3, 1, 1]);
    }

    #[test]
    fn a_sixty_eight_byte_tail_is_found_after_the_preferred_length_fails() {
        let width = tail::LEN + TAIL_STEP;
        assert_eq!(
            object_inputs(&frame_with(width), tail::LEN),
            Some((found(), width))
        );
        assert_eq!(
            object_inputs(&frame_with(width), width),
            Some((found(), width))
        );
    }

    #[test]
    fn a_tail_of_another_length_is_not_framed() {
        for width in [tail::LEN - 2 * TAIL_STEP, tail::LEN + 2 * TAIL_STEP] {
            assert!(object_inputs(&frame_with(width), tail::LEN).is_none());
        }
    }

    #[test]
    fn a_truncated_later_string_keeps_the_prefix() {
        let mut bytes = frame();
        bytes.extend([0xff, 0xfe, 0xff]);
        let value = object_inputs(&bytes, tail::LEN);
        assert_eq!(value, Some((found(), tail::LEN)));
    }
}
