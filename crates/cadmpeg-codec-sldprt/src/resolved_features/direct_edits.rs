//! Direct face and body edit inputs.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::axes::{line_blocks, without_rounding};
use super::scalars::{FeatureObjects, LaneObjects};
use crate::classification::FeatureClass;
use crate::records::classify;
use crate::records::{indexed_features, FeatureInputLane};
use crate::sole::{sole, unanimous_by};
use crate::stored::NATIVE_TO_IR;
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::decode::View;
use cadmpeg_ir::scalar::FiniteVector3;
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::scalar::{FiniteReal, Length};
use std::collections::BTreeMap;
use std::ops::Range;

use crate::layout::body_move_transform as block;

const EPS_DIRECT_EDITS_MOVE_BODY_TRANSLATION_RECORD_E9: f64 = 1.0e-9;
const EPS_DIRECT_EDITS_MOVE_BODY_TRANSLATION_RECORD_E12: f64 = 1.0e-12;
const EPS_DIRECT_EDITS_ENRICH_HISTORY_MOVE_FACE_TRANSLATIONS_E12: f64 = 1.0e-12;

#[derive(Debug, Clone, PartialEq)]
pub(super) struct MoveBodyTranslationRecord {
    pub(super) selection_offset: usize,
    pub(super) local_body_ids: Vec<u32>,
    translation_m: FiniteVector3,
}

pub(super) fn move_body_translation_record(
    payload: &[u8],
    object_start: usize,
    object_end: usize,
    data_class_offset: u64,
) -> Option<MoveBodyTranslationRecord> {
    let (Ok(data_class_offset), Some(end)) = (
        usize::try_from(data_class_offset),
        super::DeclaredEnd::of(object_end, payload.len()),
    ) else {
        return None;
    };
    let end = end.get();
    if data_class_offset < object_start || data_class_offset >= end {
        return None;
    }
    let scalar = |offset: usize| {
        let value = View::f64_le_at(payload, offset)?;
        FiniteReal::new(value)
    };
    let mut candidate = None;
    let scan_end = end.checked_sub(block::LEN + 16)?;
    for selection_offset in data_class_offset..scan_end {
        let Some(count) = View::u32_le_at(payload, selection_offset)
            .and_then(|value| usize::try_from(value).ok())
        else {
            continue;
        };
        if !(1..=4096).contains(&count) {
            continue;
        }
        let Some(ids_start) = selection_offset.checked_add(4) else {
            continue;
        };
        let Some(ids_end) = count
            .checked_mul(4)
            .and_then(|length| ids_start.checked_add(length))
        else {
            continue;
        };
        let Some(ids_end_after) = ids_end.checked_add(4) else {
            continue;
        };
        let Some(matrix_offset) = ids_end.checked_add(12) else {
            continue;
        };
        let Some(copy_at) = matrix_offset.checked_add(block::COPY) else {
            continue;
        };
        if matrix_offset
            .checked_add(block::LEN)
            .is_none_or(|required| required > end)
            || payload.get(ids_end..ids_end_after) != Some(u32::MAX.to_le_bytes().as_slice())
            || payload.get(ids_end_after..matrix_offset) != Some([0; 8].as_slice())
            || View::u32_le_at(payload, copy_at) != Some(0)
        {
            continue;
        }
        let matrix = (|| {
            let mut values = [FiniteReal::ZERO; 9];
            for (index, value) in values.iter_mut().enumerate() {
                let offset = index
                    .checked_mul(8)
                    .and_then(|o| matrix_offset.checked_add(o))?;
                *value = scalar(offset)?;
            }
            Some(values)
        })();
        let Some(matrix) = matrix else {
            continue;
        };
        let tail_check = (|| {
            let tag_start = matrix_offset.checked_add(72)?;
            let tag_end = matrix_offset.checked_add(80)?;
            let scale_at = matrix_offset.checked_add(104)?;
            let three_scalars_ok = (0_usize..3).all(|index| {
                index
                    .checked_mul(8)
                    .and_then(|o| tag_end.checked_add(o))
                    .and_then(&scalar)
                    .is_some()
            });
            Some(
                payload.get(tag_start..tag_end) != Some(1u64.to_le_bytes().as_slice())
                    || !three_scalars_ok
                    || scalar(scale_at).is_none_or(|value| {
                        (value.get() - 1.0).abs() > EPS_DIRECT_EDITS_MOVE_BODY_TRANSLATION_RECORD_E9
                    }),
            )
        })();
        if matrix
            .iter()
            .zip([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0])
            .any(|(actual, expected)| {
                (actual.get() - expected).abs() > EPS_DIRECT_EDITS_MOVE_BODY_TRANSLATION_RECORD_E9
            })
            || tail_check.unwrap_or(true)
        {
            continue;
        }
        let Some((x, y, z)) = (|| {
            let delta = matrix_offset.checked_add(block::DELTA)?;
            Some((
                scalar(delta)?,
                scalar(delta.checked_add(8)?)?,
                scalar(delta.checked_add(16)?)?,
            ))
        })() else {
            continue;
        };
        let canonical = |component: FiniteReal| {
            if component.get().abs() <= EPS_DIRECT_EDITS_MOVE_BODY_TRANSLATION_RECORD_E12 {
                FiniteReal::ZERO
            } else {
                component
            }
        };
        let translation_m =
            FiniteVector3::from_components(canonical(x), canonical(y), canonical(z));
        let Some(ids) = payload.get(ids_start..ids_end) else {
            continue;
        };
        let local_body_ids = super::selections::read_compact_body_ids(ids);
        if local_body_ids.contains(&0) {
            continue;
        }
        if candidate.is_some() {
            return None;
        }
        candidate = Some(MoveBodyTranslationRecord {
            selection_offset,
            local_body_ids,
            translation_m,
        });
    }
    candidate
}

pub(crate) fn enrich_history_move_face_translations(
    histories: &mut [crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
    part_version: Option<u32>,
) {
    let directions = move_face_directions(histories, lanes, part_version);
    for feature in histories
        .iter_mut()
        .flat_map(|history| &mut history.features)
    {
        let Some(direction) = directions.get(&feature.id) else {
            continue;
        };
        if feature.states_any(&crate::records::MOVE_FACE_PROPERTIES) {
            continue;
        }
        feature
            .properties
            .insert(cadmpeg_core::nonblank_literal!("Mode"), "Translate".into());
        let direction = direction.as_raw();
        let direction = format!("{},{},{}", direction.x, direction.y, direction.z);
        feature
            .properties
            .insert(cadmpeg_core::nonblank_literal!("Direction"), direction);
    }
}

pub(crate) fn move_face_directions(
    histories: &[crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
    part_version: Option<u32>,
) -> BTreeMap<String, UnitVector3> {
    let mut candidates = BTreeMap::<(usize, usize), Vec<Option<UnitVector3>>>::new();
    for lane in lanes {
        let objects = FeatureObjects::new(histories, lane);
        for (key, feature) in indexed_features(histories) {
            if classify(feature) != Some(FeatureClass::MoveFace) {
                continue;
            }
            let Some(Range { start, end }) = objects.span(feature) else {
                continue;
            };
            let direction_specs = lane
                .classes
                .iter()
                .filter(|class| {
                    class.name == "moDirectionSpec_c"
                        && (u64_from_index(start)..u64_from_index(end)).contains(&class.offset)
                })
                .count();
            let line_refs = lane.classes.iter().filter(|class| {
                class.name == "moLineRef_w"
                    && (u64_from_index(start)..u64_from_index(end)).contains(&class.offset)
            });
            if direction_specs != 1 || sole(line_refs).is_none() {
                candidates.entry(key).or_default().push(None);
                continue;
            }
            let blocks = line_blocks(&lane.native_payload, start, end, part_version);
            let mut unique = Vec::new();
            for block in blocks {
                let direction = without_rounding(block.line.direction);
                if !unique.contains(&direction) {
                    unique.push(direction);
                }
            }
            candidates
                .entry(key)
                .or_default()
                .push(match unique.as_slice() {
                    [direction] => Some(*direction),
                    _ => None,
                });
        }
    }
    let mut directions = BTreeMap::new();
    for ((history_index, feature_index), candidates) in candidates {
        let same = |left: &Option<UnitVector3>, right: &Option<UnitVector3>| {
            left.zip(*right).is_some_and(|(left, right)| {
                let (left, right) = (left.as_raw(), right.as_raw());
                [left.x - right.x, left.y - right.y, left.z - right.z]
                    .iter()
                    .all(|part| {
                        part.abs() <= EPS_DIRECT_EDITS_ENRICH_HISTORY_MOVE_FACE_TRANSLATIONS_E12
                    })
            })
        };
        let Some(Some(first)) = unanimous_by(candidates, same) else {
            continue;
        };
        let feature = &histories[history_index].features[feature_index];
        directions.insert(feature.id.clone(), first);
    }
    directions
}

pub(crate) fn enrich_history_move_body_translations(
    histories: &mut [crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
) {
    let translations = move_body_translations(histories, lanes);
    for feature in histories
        .iter_mut()
        .flat_map(|history| &mut history.features)
    {
        let Some(translation) = translations.get(&feature.id) else {
            continue;
        };
        if feature.properties.contains_key("Translation") {
            continue;
        }
        let [x, y, z] = translation.map(Length::get);
        feature.properties.insert(
            cadmpeg_core::nonblank_literal!("Translation"),
            format!("{x}mm,{y}mm,{z}mm"),
        );
    }
}

pub(crate) fn move_body_translations(
    histories: &[crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
) -> BTreeMap<String, [Length; 3]> {
    let objects = LaneObjects::new(histories, lanes);
    let read = |lane: &FeatureInputLane, object: Range<usize>| {
        let data = sole(lane.classes.iter().filter(|class| {
            class.name == "moMoveCopyBodyData_c"
                && usize::try_from(class.offset).is_ok_and(|offset| object.contains(&offset))
        }))?;
        move_body_translation_record(&lane.native_payload, object.start, object.end, data.offset)
            .map(|record| record.translation_m)
    };
    let millimetres = |metres: f64| Length::new(metres * NATIVE_TO_IR);
    histories
        .iter()
        .flat_map(|history| &history.features)
        .filter(|feature| classify(feature) == Some(FeatureClass::MoveBody))
        .filter_map(|feature| {
            let translation = objects.agreed(feature, read)?.get();
            let translation = [
                millimetres(translation.x)?,
                millimetres(translation.y)?,
                millimetres(translation.z)?,
            ];
            Some((feature.id.clone(), translation))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{block, move_body_translation_record, MoveBodyTranslationRecord};
    use cadmpeg_ir::scalar::FiniteReal;
    use cadmpeg_ir::scalar::FiniteVector3;

    #[test]
    fn move_body_translation_requires_fixed_identity_and_no_copy() {
        let selection_offset = 64;
        let mut payload = vec![0; 384];
        payload[selection_offset..selection_offset + 4].copy_from_slice(&2u32.to_le_bytes());
        payload[selection_offset + 4..selection_offset + 8].copy_from_slice(&17u32.to_le_bytes());
        payload[selection_offset + 8..selection_offset + 12].copy_from_slice(&23u32.to_le_bytes());
        payload[selection_offset + 12..selection_offset + 16]
            .copy_from_slice(&u32::MAX.to_le_bytes());
        let matrix_offset = selection_offset + 24;
        for (index, value) in [1.0f64, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]
            .into_iter()
            .enumerate()
        {
            payload[matrix_offset + index * 8..matrix_offset + index * 8 + 8]
                .copy_from_slice(&value.to_le_bytes());
        }
        payload[matrix_offset + 72..matrix_offset + 80].copy_from_slice(&1u64.to_le_bytes());
        payload[matrix_offset + 104..matrix_offset + 112].copy_from_slice(&1.0f64.to_le_bytes());
        for (index, value) in [0.01f64, -0.02, 0.03].into_iter().enumerate() {
            payload[matrix_offset + block::DELTA + index * 8
                ..matrix_offset + block::DELTA + 8 + index * 8]
                .copy_from_slice(&value.to_le_bytes());
        }

        assert_eq!(
            move_body_translation_record(&payload, 0, payload.len(), 0),
            Some(MoveBodyTranslationRecord {
                selection_offset,
                local_body_ids: vec![17, 23],
                translation_m: FiniteVector3::from_components(
                    FiniteReal::new(0.01).expect("finite x"),
                    FiniteReal::new(-0.02).expect("finite y"),
                    FiniteReal::new(0.03).expect("finite z"),
                ),
            })
        );
        let mut rotated = payload.clone();
        rotated[matrix_offset..matrix_offset + 8].copy_from_slice(&0.0f64.to_le_bytes());
        assert_eq!(
            move_body_translation_record(&rotated, 0, rotated.len(), 0),
            None
        );
        payload[matrix_offset + block::COPY] = 1;
        assert_eq!(
            move_body_translation_record(&payload, 0, payload.len(), 0),
            None
        );
    }
}
