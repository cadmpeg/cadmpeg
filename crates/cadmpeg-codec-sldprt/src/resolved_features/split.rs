//! Native Split surface-reference prefixes.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_core::decode::View;
use cadmpeg_ir::report::loss::LossNote;

use super::scalars::FeatureObjects;
use super::stream_votes::StreamVotes;
use crate::carchive::rules::feature::opens_with_tail_marker;
use crate::declaration::declaration_at;
use crate::layout::feature_object_block_tail as block_tail;
use crate::layout::split_first_surface_identity_short as identity;
use crate::layout::split_surface_prefix as prefix;
use crate::layout::split_surface_wide_prefix as wide;
use crate::loss::SldprtLossCode;
use crate::records::{FeatureHistory, FeatureInputLane};
use crate::word::{class_tag_at, tag_at, TagWord};
use cadmpeg_core::mfc_string::text_range;

#[derive(Debug, PartialEq, Eq)]
struct SurfacePrefix<'a> {
    count: u16,
    token: u32,
    class: Option<&'a str>,
    identity_words: Option<Vec<u32>>,
}

#[derive(Default)]
struct PrefixValues<'a> {
    count: Option<u16>,
    token: Option<u32>,
    class: Option<&'a str>,
    identity_words: Option<Vec<u32>>,
}

impl<'a> From<SurfacePrefix<'a>> for PrefixValues<'a> {
    fn from(value: SurfacePrefix<'a>) -> Self {
        Self {
            count: Some(value.count),
            token: Some(value.token),
            class: value.class,
            identity_words: value.identity_words,
        }
    }
}

fn class_body(bytes: &[u8], reference: usize, token: u16, class: &str) -> Option<usize> {
    if token == u16::MAX {
        declaration_at(bytes, reference)
            .filter(|declaration| declaration.name == class)
            .and_then(|declaration| declaration.body())
    } else {
        class_tag_at(bytes, reference).map(|(_, end)| end)
    }
}

fn identity_words(
    bytes: &[u8],
    reference: usize,
    token: u16,
    class: Option<&str>,
) -> Option<Vec<u32>> {
    let class = class?;
    let own_count = if matches!(class, "moEndFace3IntSurfIdRep_c" | "moSimpleSurfIdRep_c") {
        crate::word::identity_own_words(class)?
    } else {
        return None;
    };
    let body = class_body(bytes, reference, token, class)?;
    let word = View::u16_le_at(bytes, body.checked_add(identity::WORD)?)?;
    let mut words = Vec::new();
    words.push(u32::from(word));
    let fr_at = body.checked_add(identity::FR_CLASS_TOKEN)?;
    let Some(fr) = View::u16_le_at(bytes, fr_at) else {
        return Some(words);
    };
    let Some(fr_tag) = tag_at(bytes, fr_at) else {
        return Some(words);
    };
    words.push(fr_tag.raw);
    let Some(producer_at) = class_body(bytes, fr_at, fr, "moFR_c") else {
        return Some(words);
    };
    let Some(producer_tag) = tag_at(bytes, producer_at) else {
        return Some(words);
    };
    words.push(producer_tag.raw);
    if producer_tag.class {
        return Some(words);
    }
    let producer_body = bytes.get(producer_tag.end..)?;
    for offset in [
        identity::FEATURE_ID,
        identity::STAMP,
        identity::OWN_WORD_0,
        identity::OWN_WORD_1,
        identity::OWN_WORD_2,
    ]
    .into_iter()
    .take(2_usize.checked_add(own_count)?)
    {
        let relative = offset.checked_sub(identity::FEATURE_ID)?;
        let Some(value) = View::u32_le_at(producer_body, relative) else {
            break;
        };
        words.push(value);
    }
    Some(words)
}

fn surface_class(lane: &FeatureInputLane, offset: usize) -> Option<&str> {
    let at = u64::try_from(offset).ok()?;
    let declared = lane.classes.iter().find(|class| class.offset == at);
    let referenced = lane
        .references
        .iter()
        .find(|reference| reference.offset == at)
        .and_then(|reference| reference.class_ref.as_ref())
        .and_then(|id| lane.classes.iter().find(|class| &class.id == id));
    let class = declared.or(referenced)?;
    matches!(
        class.name.as_str(),
        "moEndFace3IntSurfIdRep_c" | "moSimpleSurfIdRep_c"
    )
    .then_some(class.name.as_str())
}

fn read_prefix<'a>(
    payload: &[u8],
    start: usize,
    end: usize,
    class_at: impl Fn(usize) -> Option<&'a str>,
) -> Option<SurfacePrefix<'a>> {
    let bytes = payload.get(..end)?;
    let mut found = None;
    for string in start..end {
        let Some(tail) = text_range(bytes, string).map(|text| text.end) else {
            continue;
        };
        if !bytes
            .get(tail.checked_add(block_tail::MARKER)?..tail.checked_add(block_tail::SLOT)?)
            .is_some_and(opens_with_tail_marker)
            || bytes.get(
                tail.checked_add(block_tail::ALL_ONES)?..tail.checked_add(block_tail::MINUS_ONE)?,
            ) != Some(&[0xff; 8])
            || View::u16_le_at(bytes, tail.checked_add(block_tail::TWO)?) != Some(2)
        {
            continue;
        }
        let narrow = tail.checked_add(prefix::COUNT)?;
        let at = if View::u32_le_at(bytes, tail.checked_add(wide::PADDING)?)
            == Some(wide::PADDING_VALUE)
        {
            tail.checked_add(wide::COUNT)?
        } else {
            narrow
        };
        let Some(count) = View::u16_le_at(bytes, at).filter(|count| *count != 0) else {
            continue;
        };
        let reference = at.checked_add(2)?;
        let Some(raw_token) = View::u16_le_at(bytes, reference) else {
            continue;
        };
        let Some(TagWord { raw: token, .. }) = tag_at(bytes, reference) else {
            continue;
        };
        let class = class_at(reference);
        if raw_token == u16::MAX && class.is_none() {
            continue;
        }
        if found.is_some() {
            return None;
        }
        found = Some(SurfacePrefix {
            count,
            token,
            class,
            identity_words: identity_words(bytes, reference, raw_token, class),
        });
    }
    found
}

fn merge_prefixes<'a>(
    readings: impl IntoIterator<Item = (String, Option<SurfacePrefix<'a>>)>,
) -> (
    std::collections::HashMap<String, PrefixValues<'a>>,
    std::collections::BTreeSet<String>,
) {
    let mut values: std::collections::HashMap<String, PrefixValues<'a>> =
        std::collections::HashMap::new();
    let mut conflicting = std::collections::BTreeSet::new();
    for (id, prefix) in readings {
        let Some(prefix) = prefix else {
            continue;
        };
        let value = PrefixValues::from(prefix);
        let Some(previous) = values.get_mut(&id) else {
            values.insert(id, value);
            continue;
        };
        let mut disagree = false;
        if previous.count != value.count {
            previous.count = None;
            disagree = true;
        }
        if previous.token != value.token {
            previous.token = None;
            disagree = true;
        }
        if previous.class != value.class {
            previous.class = None;
            disagree = true;
        }
        if previous.identity_words != value.identity_words {
            previous.identity_words = None;
            disagree = true;
        }
        if disagree {
            conflicting.insert(id);
        }
    }
    (values, conflicting)
}

pub(crate) fn enrich(
    histories: &mut [FeatureHistory],
    lanes: &[FeatureInputLane],
    votes: &StreamVotes,
    losses: &mut Vec<LossNote>,
) {
    let splits = histories
        .iter()
        .flat_map(|history| &history.features)
        .filter(|feature| feature.input_class.as_deref() == Some("moSplit_c"))
        .collect::<Vec<_>>();
    if splits.is_empty() {
        return;
    }
    let mut readings = Vec::new();
    let mut active = std::collections::BTreeSet::new();
    for lane in lanes {
        let objects = FeatureObjects::new(histories, lane);
        for split in &splits {
            let Some(object) = objects.span(split) else {
                continue;
            };
            if votes.is_active(lane) {
                active.insert(split.id.clone());
            }
            let prefix = read_prefix(&lane.native_payload, object.start, object.end, |at| {
                surface_class(lane, at)
            });
            readings.push((split.id.clone(), lane, prefix));
        }
    }
    // The active lane's object decides alone.
    let readings = readings
        .into_iter()
        .filter(|(id, lane, _)| votes.is_active(lane) || !active.contains(id))
        .map(|(id, _, prefix)| (id, prefix));
    let (values, conflicting) = merge_prefixes(readings);
    for id in &conflicting {
        losses.push(SldprtLossCode::FeatureSplitSurfacePrefixConflict.note(format!(
            "configuration lanes read different Split prefixes for {id}; the fields they disagree on are not stated"
        )));
    }
    for feature in histories
        .iter_mut()
        .flat_map(|history| &mut history.features)
    {
        if let Some(PrefixValues {
            count,
            token,
            class,
            identity_words,
        }) = values.get(&feature.id)
        {
            if count.is_none() && token.is_none() && class.is_none() && identity_words.is_none() {
                continue;
            }
            if let Some(count) = count {
                feature.properties.insert(
                    cadmpeg_core::nonblank_literal!("SplitSurfaceReferenceCount"),
                    count.to_string(),
                );
            }
            if let Some(token) = token {
                feature.properties.insert(
                    cadmpeg_core::nonblank_literal!("SplitFirstSurfaceReferenceToken"),
                    token.to_string(),
                );
            }
            if let Some(class) = class {
                feature.properties.insert(
                    cadmpeg_core::nonblank_literal!("SplitFirstSurfaceReferenceClass"),
                    (*class).to_owned(),
                );
            }
            if let Some(words) = identity_words {
                feature.properties.insert(
                    cadmpeg_core::nonblank_literal!("SplitFirstSurfaceIdentityWords"),
                    words
                        .iter()
                        .map(u32::to_string)
                        .collect::<Vec<_>>()
                        .join(","),
                );
            }
            losses.push(SldprtLossCode::FeatureSplitSurfacePrefixAssumed.note("Split prefix is read as a counted surface-reference list; reference roles remain native"));
        }
    }
}

#[cfg(test)]
mod tests;
