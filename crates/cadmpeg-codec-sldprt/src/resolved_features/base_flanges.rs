// SPDX-License-Identifier: Apache-2.0
//! The sheet-metal base flange (`moSMBaseFlange_c`) as its object stream
//! states it: the profile feature it consumes, the template it starts, and the
//! side of its thickness (`docs/formats/sldprt.md` §2, sheet metal).

use std::collections::HashMap;

use cadmpeg_core::decode::View;

use super::component_paths::is_profile_feature_object;
use crate::records::{Feature, FeatureHistory, FeatureInputLane, ObjectId};

const BASE_FLANGE_CLASS: &str = "moSMBaseFlange_c";
const TEMPLATE_CLASS: &str = "moTemplateSheetMetal_c";
const GAUGE_TABLE_CLASS: &str = "moSMEnvTableFeat_c";

/// The end of the four flag words of the tail's closing block.
const FLAGS_END: usize = 16;
/// The zero bytes after the flag words.
const ZERO_RUN: usize = 5;
/// The start of the u16 `0` between the two f64 gaps: after the zero run and
/// the first gap.
const GAP_MIDDLE: usize = FLAGS_END + ZERO_RUN + 8;
/// The end of the second gap.
const GAP_END: usize = GAP_MIDDLE + 2 + 8;
/// The zero bytes that end the tail.
const CLOSING_ZEROS: usize = 16;
/// The bytes of the closing block from its first flag word.
const CLOSING_BLOCK: usize = GAP_END + CLOSING_ZEROS;
/// The most bytes between the end of the closing block and the name marker
/// of the next object.
const OBJECT_SLACK: usize = 64;

/// How a base flange places its thickness against its profile's oriented
/// normal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Side {
    /// The thickness lies along the normal.
    Forward,
    /// The thickness lies against the normal.
    Reversed,
}

/// What the object stream states of one base flange.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BaseFlange {
    /// The history record of the base flange.
    pub(crate) feature: String,
    /// The history record of the profile feature the flange consumes.
    pub(crate) profile: Option<String>,
    /// The history record of the sheet-metal template the flange starts the
    /// sheet with. A flange that follows no template adds to an existing
    /// sheet.
    pub(crate) template: Option<String>,
    /// The side of the thickness, where the flag words state one.
    pub(crate) side: Option<Side>,
    /// The first tail flag word is `1` beside the side word `1`: the side is
    /// stated, and the first word, whose role is open (EV-23), is unread.
    pub(crate) first_flag_unread: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Reading {
    profile: Option<String>,
    template: Option<String>,
    side: Option<Side>,
    first_flag_unread: bool,
}

/// The base flanges of `histories`, with what each lane of `lanes` that holds
/// its object states. A fact that the lanes holding the object do not agree on,
/// or that no lane states, is `None`.
pub(crate) fn read(histories: &[FeatureHistory], lanes: &[FeatureInputLane]) -> Vec<BaseFlange> {
    let mut flanges = Vec::new();
    for history in histories {
        let mut by_source = HashMap::<u32, Option<&Feature>>::new();
        for feature in &history.features {
            if let Some(source) = feature.source_value() {
                by_source
                    .entry(source)
                    .and_modify(|slot| *slot = None)
                    .or_insert(Some(feature));
            }
        }
        for feature in history
            .features
            .iter()
            .filter(|feature| feature.input_class.as_deref() == Some(BASE_FLANGE_CLASS))
        {
            let reading = feature
                .source_value()
                .map(|source| agreed(lanes, source, &by_source))
                .unwrap_or_default();
            flanges.push(BaseFlange {
                feature: feature.id.clone(),
                profile: reading.profile,
                template: reading.template,
                side: reading.side,
                first_flag_unread: reading.first_flag_unread,
            });
        }
    }
    flanges
}

/// The reading of the lanes that hold the object `source`, where they agree.
fn agreed(
    lanes: &[FeatureInputLane],
    source: u32,
    by_source: &HashMap<u32, Option<&Feature>>,
) -> Reading {
    let readings = lanes
        .iter()
        .filter_map(|lane| lane_reading(lane, source, by_source))
        .collect::<Vec<_>>();
    match readings.split_first() {
        Some((first, rest)) if rest.iter().all(|other| other == first) => first.clone(),
        _ => Reading::default(),
    }
}

/// What `lane` states of the base flange object `source`, or `None` where the
/// lane holds no such object.
fn lane_reading(
    lane: &FeatureInputLane,
    source: u32,
    by_source: &HashMap<u32, Option<&Feature>>,
) -> Option<Reading> {
    let mut first = HashMap::<u32, u64>::new();
    for name in &lane.names {
        if let Some(id) = name.object_id.and_then(ObjectId::value) {
            first
                .entry(id)
                .and_modify(|offset| *offset = (*offset).min(name.offset))
                .or_insert(name.offset);
        }
    }
    let start = *first.get(&source)?;
    let mut order = first
        .into_iter()
        .map(|(id, offset)| (offset, id))
        .collect::<Vec<_>>();
    order.sort_unstable();
    let at = order.iter().position(|&(_, id)| id == source)?;
    let end = match order.get(at + 1) {
        Some(&(offset, _)) => usize::try_from(offset).ok()?,
        None => lane.native_payload.len(),
    };
    let window = lane.native_payload.get(usize::try_from(start).ok()?..end)?;
    let words = tail_words(window);
    let side = words.and_then(side_of);
    let first_flag_unread = side.is_some() && matches!(words, Some((1, 1)));
    let mut profile = None;
    let mut template = None;
    for &(_, id) in order[..at].iter().rev() {
        let Some(Some(candidate)) = by_source.get(&id) else {
            break;
        };
        match candidate.input_class.as_deref() {
            Some(TEMPLATE_CLASS) if template.is_none() => template = Some(candidate.id.clone()),
            Some(TEMPLATE_CLASS) => {
                return Some(Reading {
                    profile: None,
                    template: None,
                    side,
                    first_flag_unread,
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
        template,
        side,
        first_flag_unread,
    })
}

/// The two flag words of the tail of the base flange object that fills
/// `window` up to the name marker of the next object. The closing block that
/// holds them is the last one of the object and ends within [`OBJECT_SLACK`]
/// bytes of that marker; two such blocks leave the words unread.
fn tail_words(window: &[u8]) -> Option<(u32, u32)> {
    let last = window.len().checked_sub(CLOSING_BLOCK)?;
    let first = last.max(OBJECT_SLACK) - OBJECT_SLACK;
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
/// are `0` or `1`, u32 `1` twice, five zero bytes, an f64 gap, a u16 `0`, an
/// f64 gap, and sixteen zero bytes.
fn words_at(window: &[u8], at: usize) -> Option<(u32, u32)> {
    let word = |index: usize| View::u32_le_at(window, at + index * 4);
    let (first, second) = (word(0)?, word(1)?);
    (first <= 1
        && second <= 1
        && word(2)? == 1
        && word(3)? == 1
        && zeros(window, at + FLAGS_END, ZERO_RUN)
        && zeros(window, at + GAP_MIDDLE, 2)
        && zeros(window, at + GAP_END, CLOSING_ZEROS))
    .then_some((first, second))
}

fn zeros(bytes: &[u8], at: usize, len: usize) -> bool {
    bytes
        .get(at..at + len)
        .is_some_and(|run| run.iter().all(|&byte| byte == 0))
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
    use std::collections::BTreeMap;

    use super::*;
    use crate::records::{FeatureInputName, FeatureSource};

    fn closing_block(first: u32, second: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        for word in [first, second, 1, 1] {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
        bytes.extend_from_slice(&[0; ZERO_RUN]);
        bytes.extend_from_slice(&0.5_f64.to_le_bytes());
        bytes.extend_from_slice(&[0; 2]);
        bytes.extend_from_slice(&0.25_f64.to_le_bytes());
        bytes.extend_from_slice(&[0; CLOSING_ZEROS]);
        bytes
    }

    fn feature(id: &str, source: u32, class: Option<&str>) -> Feature {
        Feature {
            id: id.into(),
            parent: "history".into(),
            xml_tag: "Feature".into(),
            tree_parent: None,
            source_id: FeatureSource::from_value(source),
            ordinal: source,
            name: id.into(),
            kind: "Feature".into(),
            input_class: class.map(Into::into),
            suppressed: false,
            parameters: BTreeMap::new(),
            dimension_properties: BTreeMap::new(),
            properties: BTreeMap::new(),
            text: None,
            content: Vec::new(),
        }
    }

    fn history(features: Vec<Feature>) -> FeatureHistory {
        FeatureHistory {
            id: "history".into(),
            part_name: None,
            properties: BTreeMap::new(),
            content: Vec::new(),
            configurations: Vec::new(),
            features,
        }
    }

    /// A lane whose objects start at the given offsets, over `payload`.
    fn lane(payload: Vec<u8>, objects: &[(u32, u64)]) -> FeatureInputLane {
        FeatureInputLane {
            id: "lane".into(),
            configuration: None,
            native_payload: payload.into(),
            classes: Vec::new(),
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
            scalars: Vec::new(),
            relation_bindings: Vec::new(),
            relation_instances: Vec::new(),
            body_selections: Vec::new(),
            edge_selections: Vec::new(),
            surface_selections: Vec::new(),
            generated_surface_identities: Vec::new(),
            references: Vec::new(),
            sketch_entities: Vec::new(),
        }
    }

    /// A stream of a profile, a template, a gauge table, a base flange with
    /// the closing block `words`, and a following object.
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
            feature("profile", 1, Some("moProfileFeature_c")),
            feature("template", 2, Some(TEMPLATE_CLASS)),
            feature("gauge", 3, Some(GAUGE_TABLE_CLASS)),
            feature("flange", 4, Some(BASE_FLANGE_CLASS)),
            feature("next", 5, Some("moEdgeFlange_c")),
        ])
    }

    #[test]
    fn forward_and_reversed_flange_state_their_profile_and_template() {
        for (words, side) in [
            ((1, 1), Side::Forward),
            ((0, 1), Side::Forward),
            ((0, 0), Side::Reversed),
        ] {
            let flanges = read(&[sheet()], &[stream(words)]);
            assert_eq!(
                flanges,
                vec![BaseFlange {
                    feature: "flange".into(),
                    profile: Some("profile".into()),
                    template: Some("template".into()),
                    side: Some(side),
                    first_flag_unread: words == (1, 1),
                }]
            );
        }
    }

    #[test]
    fn only_the_pair_one_one_leaves_the_first_flag_unread() {
        for (words, unread) in [((1, 1), true), ((0, 1), false), ((0, 0), false)] {
            let flanges = read(&[sheet()], &[stream(words)]);
            assert_eq!(flanges[0].first_flag_unread, unread, "{words:?}");
        }
        let refused = read(&[sheet()], &[stream((1, 0))]);
        assert_eq!(refused[0].side, None);
        assert!(!refused[0].first_flag_unread);
    }

    #[test]
    fn a_flag_pair_outside_the_stated_forms_states_no_side() {
        let flanges = read(&[sheet()], &[stream((1, 0))]);
        assert_eq!(flanges.len(), 1);
        assert_eq!(flanges[0].side, None);
        assert_eq!(flanges[0].profile.as_deref(), Some("profile"));
        for words in [(2, 1), (1, 2)] {
            assert_eq!(read(&[sheet()], &[stream(words)])[0].side, None);
        }
    }

    #[test]
    fn a_flange_after_no_template_states_none() {
        let mut history = sheet();
        history.features[1].input_class = Some("moRefPlane_c".into());
        let flanges = read(&[history], &[stream((0, 1))]);
        assert_eq!(flanges[0].template, None);
        assert_eq!(flanges[0].profile, None);
        assert_eq!(flanges[0].side, Some(Side::Forward));
    }

    #[test]
    fn an_unknown_object_before_the_flange_ends_the_profile_search() {
        let mut history = sheet();
        history.features.remove(2);
        let flanges = read(&[history], &[stream((0, 1))]);
        assert_eq!(flanges[0].template, None);
        assert_eq!(flanges[0].profile, None);
        assert_eq!(flanges[0].side, Some(Side::Forward));
    }

    #[test]
    fn lanes_that_disagree_state_nothing() {
        let flanges = read(&[sheet()], &[stream((0, 1)), stream((0, 0))]);
        assert_eq!(
            flanges,
            vec![BaseFlange {
                feature: "flange".into(),
                profile: None,
                template: None,
                side: None,
                first_flag_unread: false,
            }]
        );
    }

    #[test]
    fn a_closing_block_far_from_the_next_object_is_not_the_tail() {
        let mut payload = vec![7; 40];
        payload.extend_from_slice(&closing_block(0, 1));
        payload.extend_from_slice(&[7; OBJECT_SLACK + 1]);
        let next = u64::try_from(payload.len()).unwrap();
        payload.extend_from_slice(&[7; 8]);
        let lane = lane(payload, &[(4, 40), (5, next)]);
        let history = history(vec![
            feature("flange", 4, Some(BASE_FLANGE_CLASS)),
            feature("next", 5, None),
        ]);
        assert_eq!(read(&[history], &[lane])[0].side, None);
    }

    #[test]
    fn two_closing_blocks_at_the_end_state_no_side() {
        let mut window = vec![7; 8];
        window.extend_from_slice(&closing_block(0, 1));
        window.extend_from_slice(&closing_block(0, 0));
        assert_eq!(tail_words(&window), None);
        let mut window = vec![7; 8];
        window.extend_from_slice(&closing_block(0, 0));
        assert_eq!(tail_words(&window), Some((0, 0)));
    }
}
