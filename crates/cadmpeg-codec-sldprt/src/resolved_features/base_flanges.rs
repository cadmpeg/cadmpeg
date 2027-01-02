// SPDX-License-Identifier: Apache-2.0
//! The sheet-metal base flange (`moSMBaseFlange_c`) as its object stream
//! states it: the profile feature it consumes, the template it starts, and the
//! side of its thickness (`docs/formats/sldprt.md` §2, sheet metal).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::HashMap;

use cadmpeg_core::decode::View;

use super::component_paths::is_profile_feature_object;
use super::lane_objects;
use super::stream_votes::StreamVotes;
use crate::records::{Feature, FeatureHistory, FeatureInputLane};
use crate::sheet_classes::{GAUGE_TABLE_CLASS, TEMPLATE_CLASS};

const BASE_FLANGE_CLASS: &str = "moSMBaseFlange_c";

const FLAGS_END: usize = 16;
const ZERO_RUN: usize = 5;
/// The start of the u16 `0` between the two f64 gaps: after the zero run and
/// the first gap.
const GAP_MIDDLE: usize = FLAGS_END + ZERO_RUN + 8;
const GAP_END: usize = GAP_MIDDLE + 2 + 8;
const CLOSING_ZEROS: usize = 16;
const CLOSING_BLOCK: usize = GAP_END + CLOSING_ZEROS;
const OBJECT_SLACK: usize = 64;
/// The last of the four words where its second byte is a flag of value 1.
const FLAGGED_LAST_WORD: u32 = 0x101;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Side {
    Forward,
    Reversed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BaseFlange {
    pub(crate) feature: String,
    pub(crate) profile: Option<String>,
    pub(crate) template: Option<String>,
    /// No template stands before the flange: it adds to an existing sheet.
    pub(crate) attached: bool,
    pub(crate) side: Option<Side>,
    /// The first tail flag word is `1` beside the side word `1`, or the last
    /// tail word holds a flag byte: the side is stated, and the flag, whose
    /// role is open (EV-23), is unread.
    pub(crate) flag_unread: bool,
}

struct Reading {
    profile: Option<String>,
    template: Option<String>,
    attached: bool,
    side: Option<Side>,
    flag_unread: bool,
}

pub(crate) fn read(
    histories: &[FeatureHistory],
    lanes: &[FeatureInputLane],
    votes: &StreamVotes,
) -> Vec<BaseFlange> {
    let mut flanges = Vec::new();
    for history in histories {
        let by_source = history.features_by_source();
        for feature in history
            .features
            .iter()
            .filter(|feature| feature.input_class.as_deref() == Some(BASE_FLANGE_CLASS))
        {
            let readings = feature.source_value().map_or_else(Vec::new, |source| {
                let lanes = lanes.iter();
                lanes
                    .filter_map(|lane| Some((lane, lane_reading(lane, source, &by_source)?)))
                    .collect()
            });
            let object = |field: fn(&Reading) -> &Option<String>| {
                let stated = readings
                    .iter()
                    .map(|(lane, reading)| (*lane, field(reading).clone()));
                votes.stored(stated)
            };
            let profile = object(|reading| &reading.profile);
            let template = object(|reading| &reading.template);
            let attached = readings
                .iter()
                .map(|(lane, reading)| (*lane, Some(reading.attached)))
                .collect::<Vec<_>>();
            let side = readings.iter().map(|(lane, reading)| (*lane, reading.side));
            let side = votes.stored(side);
            flanges.push(BaseFlange {
                feature: feature.id.clone(),
                profile,
                template,
                attached: votes.decided(&attached).copied().unwrap_or_default(),
                side,
                flag_unread: side.is_some()
                    && readings.iter().any(|(_, reading)| reading.flag_unread),
            });
        }
    }
    flanges
}

fn lane_reading(
    lane: &FeatureInputLane,
    source: u32,
    by_source: &HashMap<u32, Option<&Feature>>,
) -> Option<Reading> {
    let (start, after) = lane_objects::from_object(lane, source)?;
    let end = after
        .first()
        .map_or(lane.native_payload.len(), |(offset, _)| *offset);
    let window = lane.native_payload.get(start..end)?;
    let words = tail_words(window);
    let side = words.and_then(|(first, second, _)| side_of((first, second)));
    let flag_unread = side.is_some() && matches!(words, Some((1, 1, _) | (_, _, true)));
    let mut profile = None;
    let mut template = None;
    for id in lane_objects::before(lane, start) {
        let Some(Some(candidate)) = by_source.get(&id) else {
            break;
        };
        match candidate.input_class.as_deref() {
            Some(TEMPLATE_CLASS) if template.is_none() => template = Some(candidate.id.clone()),
            Some(TEMPLATE_CLASS) => {
                return Some(Reading {
                    profile: None,
                    template: None,
                    attached: false,
                    side,
                    flag_unread,
                });
            }
            Some(GAUGE_TABLE_CLASS) => {}
            _ => {
                if is_profile_feature_object(candidate) {
                    profile = Some(candidate.id.clone());
                }
                break;
            }
        }
    }
    Some(Reading {
        profile,
        attached: template.is_none(),
        template,
        side,
        flag_unread,
    })
}

fn tail_words(window: &[u8]) -> Option<(u32, u32, bool)> {
    let last = window.len().checked_sub(CLOSING_BLOCK)?;
    let first = if last >= OBJECT_SLACK {
        last.checked_sub(OBJECT_SLACK)?
    } else {
        0
    };
    let mut found = None;
    for at in first..=last {
        if let Some(words) = words_at(window, at) {
            if found.is_some() {
                return None;
            }
            found = Some(words);
        }
    }
    found
}

/// The flag words of a closing block that starts at `at`: two flag words that
/// are `0` or `1`, u32 `1`, u32 `1` or `0x101`, five zero bytes, an f64 gap, a u16 `0`, an
/// f64 gap, and sixteen zero bytes.
fn words_at(window: &[u8], at: usize) -> Option<(u32, u32, bool)> {
    let word = |index: usize| {
        index
            .checked_mul(4)
            .and_then(|offset| at.checked_add(offset))
            .and_then(|pos| View::u32_le_at(window, pos))
    };
    let (first, second) = (word(0)?, word(1)?);
    (first <= 1
        && second <= 1
        && word(2)? == 1
        && [1, FLAGGED_LAST_WORD].contains(&word(3)?)
        && zeros(window, at.checked_add(FLAGS_END)?, ZERO_RUN)
        && zeros(window, at.checked_add(GAP_MIDDLE)?, 2)
        && zeros(window, at.checked_add(GAP_END)?, CLOSING_ZEROS))
    .then_some((first, second, word(3)? == FLAGGED_LAST_WORD))
}

fn zeros(bytes: &[u8], at: usize, len: usize) -> bool {
    crate::word::zeros_at(bytes, at, len)
}

/// The side the flag words state. The second word is the side: `1` along the
/// profile's normal, `0` against it. One-sided flanges of one construction
/// write the first word `0` or `1` beside a second word `1`, so both pairs
/// state the side along the normal; the pair `1`, `0` is no sampled form, and
/// the first word's role is open (EV-23).
fn side_of(words: (u32, u32)) -> Option<Side> {
    match words {
        (0 | 1, 1) => Some(Side::Forward),
        (0, 0) => Some(Side::Reversed),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use crate::test_support::history::bare_lane;
    use crate::test_support::history::classed_feature;
    use crate::test_support::history::history;
    use cadmpeg_test_support::bytes::push_fields;

    use super::*;
    use crate::records::{FeatureInputName, ObjectId};

    fn closing_block(first: u32, second: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        for word in [first, second, 1, 1] {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
        bytes.extend_from_slice(&[0; ZERO_RUN]);
        push_fields(&mut bytes, "f64:0.5 00*2 f64:0.25");
        bytes.extend_from_slice(&[0; CLOSING_ZEROS]);
        bytes
    }

    fn lane(payload: Vec<u8>, objects: &[(u32, u64)]) -> FeatureInputLane {
        FeatureInputLane {
            native_payload: payload.into(),
            names: objects
                .iter()
                .map(|&(source, offset)| FeatureInputName {
                    id: format!("name:{source}"),
                    parent: "lane".into(),
                    ordinal: 0,
                    offset,
                    object_id: ObjectId::from_value(source),
                    value: format!("object-{source}"),
                })
                .collect(),
            ..bare_lane("lane")
        }
    }

    fn stream(words: (u32, u32)) -> FeatureInputLane {
        let mut payload = vec![7; 40];
        let flange = 40_u64;
        payload.extend_from_slice(&[7; 30]);
        payload.extend_from_slice(&closing_block(words.0, words.1));
        payload.extend_from_slice(&[7; 12]);
        let next = u64::try_from(payload.len()).unwrap();
        payload.extend_from_slice(&[7; 20]);
        lane(payload, &[(1, 0), (2, 10), (3, 20), (4, flange), (5, next)])
    }

    fn sheet() -> FeatureHistory {
        history(vec![
            classed_feature("profile", 1, Some("moProfileFeature_c")),
            classed_feature("template", 2, Some(TEMPLATE_CLASS)),
            classed_feature("gauge", 3, Some(GAUGE_TABLE_CLASS)),
            classed_feature("flange", 4, Some(BASE_FLANGE_CLASS)),
            classed_feature("next", 5, Some("moEdgeFlange_c")),
        ])
    }

    #[test]
    fn forward_and_reversed_flange_state_their_profile_and_template() {
        for (words, side) in [
            ((1, 1), Side::Forward),
            ((0, 1), Side::Forward),
            ((0, 0), Side::Reversed),
        ] {
            let flanges = read(
                &[sheet()],
                &[stream(words)],
                &crate::resolved_features::stream_votes::StreamVotes::default(),
            );
            assert_eq!(
                flanges,
                vec![BaseFlange {
                    feature: "flange".into(),
                    profile: Some("profile".into()),
                    template: Some("template".into()),
                    attached: false,
                    side: Some(side),
                    flag_unread: words == (1, 1),
                }]
            );
        }
    }

    #[test]
    fn a_flag_byte_in_the_last_tail_word_keeps_the_side_and_is_unread() {
        let mut flagged = stream((0, 0));
        let mut payload = flagged.native_payload.to_vec();
        payload[70 + 13] = 1;
        flagged.native_payload = payload.into();
        let flanges = read(
            &[sheet()],
            &[flagged],
            &crate::resolved_features::stream_votes::StreamVotes::default(),
        );
        assert_eq!(flanges[0].side, Some(Side::Reversed));
        assert!(flanges[0].flag_unread);
    }

    #[test]
    fn a_flange_with_no_template_before_it_adds_to_the_sheet() {
        let mut history = sheet();
        history.features[1].input_class = Some("moEdgeFlange_c".into());
        let flanges = read(
            &[history],
            &[stream((0, 1))],
            &crate::resolved_features::stream_votes::StreamVotes::default(),
        );
        assert_eq!(flanges[0].template, None);
        assert!(flanges[0].attached);
        assert_eq!(flanges[0].side, Some(Side::Forward));
        assert!(
            !read(
                &[sheet()],
                &[],
                &crate::resolved_features::stream_votes::StreamVotes::default()
            )[0]
            .attached
        );
    }

    #[test]
    fn a_flag_pair_outside_the_stated_forms_states_no_side() {
        let flanges = read(
            &[sheet()],
            &[stream((1, 0))],
            &crate::resolved_features::stream_votes::StreamVotes::default(),
        );
        assert_eq!(flanges.len(), 1);
        assert_eq!(flanges[0].side, None);
        assert_eq!(flanges[0].profile.as_deref(), Some("profile"));
        for words in [(2, 1), (1, 2)] {
            assert_eq!(
                read(
                    &[sheet()],
                    &[stream(words)],
                    &crate::resolved_features::stream_votes::StreamVotes::default()
                )[0]
                .side,
                None
            );
        }
    }

    #[test]
    fn an_unknown_object_before_the_flange_ends_the_profile_search() {
        let mut history = sheet();
        history.features.remove(2);
        let flanges = read(
            &[history],
            &[stream((0, 1))],
            &crate::resolved_features::stream_votes::StreamVotes::default(),
        );
        assert_eq!(flanges[0].template, None);
        assert_eq!(flanges[0].profile, None);
        assert_eq!(flanges[0].side, Some(Side::Forward));
    }

    #[test]
    fn lanes_that_disagree_on_the_side_keep_the_objects_that_they_share() {
        let flanges = read(
            &[sheet()],
            &[stream((0, 1)), stream((0, 0))],
            &crate::resolved_features::stream_votes::StreamVotes::default(),
        );
        assert_eq!(
            flanges,
            vec![BaseFlange {
                feature: "flange".into(),
                profile: Some("profile".into()),
                template: Some("template".into()),
                side: None,
                attached: false,
                flag_unread: false,
            }]
        );
    }

    #[test]
    fn the_stream_of_the_active_configuration_states_the_side() {
        let mut reversed = stream((0, 0));
        reversed.id = "reversed".into();
        reversed.configuration = Some("1".into());
        let mut forward = stream((0, 1));
        forward.configuration = Some("0".into());
        let votes = crate::resolved_features::stream_votes::StreamVotes::new(Some(0));
        let flanges = read(&[sheet()], &[reversed, forward], &votes);
        assert_eq!(flanges[0].side, Some(Side::Forward));
    }
}
