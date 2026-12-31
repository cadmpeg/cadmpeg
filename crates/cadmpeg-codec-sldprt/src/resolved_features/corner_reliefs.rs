// SPDX-License-Identifier: Apache-2.0
//! The sheet-metal Corner Relief (`moCornerRelief_c`) as its object stream
//! states it: the shape and the size of the cut, and the two bends that meet
//! at its corner (`docs/formats/sldprt.md` §2, sheet metal).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::sheet_classes::BEND_CLASS;
use crate::sheet_classes::CORNER_RELIEF_CLASS;
use std::collections::HashMap;
use std::ops::Range;

use cadmpeg_core::decode::View;

use super::is_class_token;
use super::lane_objects::{declared, from_object, DECLARATION_PREFIX};
use crate::carchive::rules::feature::is_version;
use crate::layout::{
    corner_relief_bend_component as component, corner_relief_round_parameters as round,
    corner_relief_round_parameters_long as round_long, corner_relief_square_parameters as square,
    corner_relief_tear_parameters as tear,
};
use crate::records::{Feature, FeatureHistory, FeatureInputLane};
use crate::sole::unanimous;

const CORNER_CLASS: &str = "moOneCornerRelief_c";
const BEND_END_CLASS: &str = "moOneBendEnd_c";
const ROUND_CLASS: &str = "moCircularCornerReliefParameters_c";
const SQUARE_CLASS: &str = "moRectangularCornerReliefParameters_c";
const TEAR_CLASS: &str = "moTearCornerReliefParameters_c";

/// The bend ends of one corner.
const ENDS_PER_CORNER: u16 = 2;
/// The bytes of a u16 count.
const COUNT_BYTES: usize = 2;
/// The greatest size, in metres, that a relief states.
const SIZE_CEILING: f64 = 1.0;

/// The shape and the size, in metres, of a relief's cut.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Cut {
    /// A round hole of this radius.
    Round(f64),
    /// A square hole of this width.
    Square(f64),
    /// A cut that removes no material.
    Tear,
}

/// What the object stream states of one corner relief.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CornerRelief {
    /// The history record of the corner relief.
    pub(crate) feature: String,
    /// The cut of its one corner.
    pub(crate) cut: Option<Cut>,
    /// The history records of the two bends that meet at the corner.
    pub(crate) bends: Option<[String; 2]>,
}

#[derive(Debug, Clone, Default, PartialEq)]
struct Reading {
    cut: Option<Cut>,
    bends: Option<[String; 2]>,
}

/// The corner reliefs of `histories`, with what the lanes of `lanes` that
/// hold the object state alike.
pub(crate) fn read(histories: &[FeatureHistory], lanes: &[FeatureInputLane]) -> Vec<CornerRelief> {
    let mut reliefs = Vec::new();
    for history in histories {
        let by_source = history.features_by_source();
        for feature in history
            .features
            .iter()
            .filter(|feature| feature.input_class.as_deref() == Some(CORNER_RELIEF_CLASS))
        {
            let readings = feature
                .source_value()
                .into_iter()
                .flat_map(|source| {
                    lanes
                        .iter()
                        .filter_map(move |lane| Some((lane, from_object(lane, source)?)))
                })
                .map(|(lane, (start, after))| {
                    let end = after
                        .first()
                        .map_or(lane.native_payload.len(), |&(offset, _)| offset);
                    reading(lane, start..end, &by_source)
                })
                .collect::<Vec<_>>();
            let stated = agreed(&readings);
            reliefs.push(CornerRelief {
                feature: feature.id.clone(),
                cut: stated.cut,
                bends: stated.bends,
            });
        }
    }
    reliefs
}

/// The values that every reading states alike.
fn agreed(readings: &[Reading]) -> Reading {
    Reading {
        cut: unanimous(readings.iter().map(|reading| &reading.cut))
            .copied()
            .flatten(),
        bends: unanimous(readings.iter().map(|reading| &reading.bends))
            .cloned()
            .flatten(),
    }
}

/// What the corner relief object at `window` of `lane` states. An object of
/// more than one corner states nothing.
fn reading(
    lane: &FeatureInputLane,
    window: Range<usize>,
    by_source: &HashMap<u32, Option<&Feature>>,
) -> Reading {
    let counted = |class: &str, count: u16| {
        let end = declared(lane, window.clone(), class)?;
        let header_len = class
            .len()
            .checked_add(DECLARATION_PREFIX)?
            .checked_add(COUNT_BYTES)?;
        let at = end.checked_sub(header_len)?;
        (window.contains(&at) && View::u16_le_at(&lane.native_payload, at)? == count).then_some(end)
    };
    if counted(CORNER_CLASS, 1).is_none() {
        return Reading::default();
    }
    let forms = [ROUND_CLASS, SQUARE_CLASS, TEAR_CLASS]
        .into_iter()
        .filter_map(|class| Some((class, declared(lane, window.clone(), class)?)))
        .collect::<Vec<_>>();
    let &[(class, parameters)] = forms.as_slice() else {
        return Reading::default();
    };
    let payload = lane.native_payload.get(parameters..window.end);
    let cut = payload.and_then(|payload| cut(class, payload));
    let bends = counted(BEND_END_CLASS, ENDS_PER_CORNER)
        .and_then(|ends| lane.native_payload.get(ends..parameters))
        .and_then(|ends| bends(ends, by_source));
    Reading { cut, bends }
}

/// The cut that the parameter object of `class` states, whose fields start at
/// `payload`.
fn cut(class: &str, payload: &[u8]) -> Option<Cut> {
    let word = |at: usize| View::u32_le_at(payload, at);
    let size = |at: usize| {
        View::f64_le_at(payload, at).filter(|size| *size > 0.0 && *size <= SIZE_CEILING)
    };
    match class {
        ROUND_CLASS => {
            if word(round::SHAPE_CODE)? != round::SHAPE_CODE_VALUE {
                return None;
            }
            let words = [
                round::WORDS_VALUE,
                round::ONE_FIRST_VALUE,
                round::ONE_SECOND_VALUE,
                round::COUNT_VALUE,
            ];
            let short = words_at(payload, round::WORDS, words);
            let long = words_at(payload, round_long::WORDS, words);
            match (short, long) {
                (true, false) => size(round::RADIUS).map(Cut::Round),
                (false, true) => size(round_long::RADIUS).map(Cut::Round),
                _ => None,
            }
        }
        SQUARE_CLASS => (word(square::SHAPE_CODE)? == square::SHAPE_CODE_VALUE
            && words_at(
                payload,
                square::WORDS,
                [
                    square::WORDS_VALUE,
                    square::ONE_FIRST_VALUE,
                    square::ONE_SECOND_VALUE,
                    square::COUNT_VALUE,
                ],
            ))
        .then(|| size(square::WIDTH).map(Cut::Square))
        .flatten(),
        TEAR_CLASS => (word(tear::SHAPE_CODE)? == tear::SHAPE_CODE_VALUE
            && words_at(
                payload,
                tear::WORDS,
                [
                    tear::WORDS_VALUE,
                    tear::ONE_FIRST_VALUE,
                    tear::ONE_SECOND_VALUE,
                    tear::COUNT_VALUE,
                ],
            ))
        .then_some(Cut::Tear),
        _ => None,
    }
}

/// Whether `payload` holds `words` one after the other from `at`.
fn words_at(payload: &[u8], at: usize, words: [u32; 4]) -> bool {
    (at..)
        .step_by(std::mem::size_of::<u32>())
        .zip(words)
        .all(|(at, word)| View::u32_le_at(payload, at) == Some(word))
}

/// The two distinct bends that the bend ends in `ends` name.
fn bends(ends: &[u8], by_source: &HashMap<u32, Option<&Feature>>) -> Option<[String; 2]> {
    let named =
        memchr::memmem::find_iter(ends, &[0xff; component::ZEROS_SECOND - component::FF_RUN])
            .filter_map(|run| bend_at(ends, run.checked_sub(component::FF_RUN)?))
            .collect::<Vec<_>>();
    let &[first, second] = named.as_slice() else {
        return None;
    };
    let bend = |source: u32| {
        let feature = (*by_source.get(&source)?)?;
        (feature.input_class.as_deref() == Some(BEND_CLASS)).then(|| feature.id.clone())
    };
    (first != second).then_some(())?;
    Some([bend(first)?, bend(second)?])
}

/// The bend that the component at `at` names.
fn bend_at(ends: &[u8], at: usize) -> Option<u32> {
    let zeros = |field: usize, end: usize| {
        at.checked_add(field)
            .zip(at.checked_add(end))
            .and_then(|(start, stop)| ends.get(start..stop))
            .is_some_and(|bytes| bytes.iter().all(|byte| *byte == 0))
    };
    let version = View::u32_le_at(ends, at.checked_add(component::VERSION)?)?;
    (View::u16_le_at(ends, at.checked_add(component::COMPONENT_TAG)?).is_some_and(is_class_token)
        && View::u16_le_at(ends, at.checked_add(component::FORM)?)? == component::FORM_VALUE
        && zeros(component::ZEROS_FIRST, component::FF_RUN)
        && zeros(component::ZEROS_SECOND, component::VERSION)
        && is_version(version))
    .then(|| {
        at.checked_add(component::FEATURE)
            .and_then(|pos| View::u32_le_at(ends, pos))
    })?
}

#[cfg(test)]
mod tests;
