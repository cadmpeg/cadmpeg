// SPDX-License-Identifier: Apache-2.0
//! Native net-blend reference cells and control cells.

use cadmpeg_core::decode::View;
use cadmpeg_core::text::NonBlankString;
use std::collections::BTreeMap;

use super::scalars::{FeatureObjectNames, FeatureObjectStarts};
use crate::layout::feature_object_block_tail as tail;
use crate::layout::net_blend_controls as controls;
use crate::layout::net_blend_reference_prefix as prefix;
use crate::records::{FeatureHistory, FeatureInputLane};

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

fn object_inputs(bytes: &[u8], padding: Option<usize>) -> Option<Inputs> {
    let mut found = None;
    for at in memchr::memmem::find_iter(bytes, &[0xff, 0xfe, 0xff]) {
        let Some(&length) = bytes.get(at + 3) else {
            continue;
        };
        let length = usize::from(length);
        let end = at.checked_add(4 + length * 2)?;
        if bytes.get(end..end.checked_add(5)?) != Some(&[0, 0xff, 0xff, 0, 0])
            || View::u16_le_at(bytes, end.checked_add(tail::TWO)?) != Some(2)
        {
            continue;
        }
        for extra in [0usize, 4] {
            if padding.is_some_and(|padding| padding != extra) {
                continue;
            }
            let Some(value) = end
                .checked_add(tail::LEN + extra)
                .and_then(|end| bytes.get(end..))
                .and_then(inputs)
            else {
                continue;
            };
            if found.is_some() {
                return None;
            }
            found = Some(value);
        }
    }
    found
}

pub(crate) fn enrich(
    histories: &mut [FeatureHistory],
    lanes: &[FeatureInputLane],
    version: Option<&str>,
) {
    let padding = version
        .and_then(|value| value.parse::<u32>().ok())
        .map(|version| if version >= 11000 { 4 } else { 0 });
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
                object_inputs(lane.native_payload.get(start..end)?, padding)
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
        let Some(Some(value)) = records.get(&feature.id) else {
            continue;
        };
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
    fn frame() -> Vec<u8> {
        let mut bytes = vec![0xff, 0xfe, 0xff, 0];
        let mut trailer = vec![0; tail::LEN];
        trailer[..5].copy_from_slice(&[0, 0xff, 0xff, 0, 0]);
        trailer[tail::TWO..tail::TWO + 2].copy_from_slice(&2u16.to_le_bytes());
        bytes.extend(trailer);
        bytes.extend(prefix());
        bytes
    }

    #[test]
    fn block_tail_frames_the_native_prefix() {
        assert_eq!(object_inputs(&frame(), Some(0)), inputs(&prefix()));
        let mut bytes = frame();
        bytes[4] = 1;
        assert!(object_inputs(&bytes, Some(0)).is_none());
    }

    #[test]
    fn two_framed_prefixes_are_ambiguous() {
        let mut bytes = frame();
        bytes.extend(frame());
        assert!(object_inputs(&bytes, Some(0)).is_none());
    }
    #[test]
    fn declared_tail_width_selects_the_native_prefix() {
        let mut bytes = frame();
        let body = 4 + tail::LEN;
        drop(bytes.splice(body..body, [0; 4]));
        assert_eq!(object_inputs(&bytes, Some(4)), inputs(&prefix()));
        assert_eq!(object_inputs(&bytes, None), inputs(&prefix()));
        assert!(object_inputs(&bytes, Some(0)).is_none());
    }

    #[test]
    fn a_truncated_later_string_keeps_the_prefix() {
        let mut bytes = frame();
        bytes.extend([0xff, 0xfe, 0xff]);
        assert_eq!(object_inputs(&bytes, Some(0)), inputs(&prefix()));
    }
}
