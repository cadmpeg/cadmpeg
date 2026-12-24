//! Native Split surface-reference prefixes.

use cadmpeg_core::decode::View;
use cadmpeg_ir::report::loss::LossNote;

use super::holes::feature_object_byte_ranges;
use crate::carchive::rules::feature::opens_with_tail_marker;
use crate::layout::feature_object_block_tail as block_tail;
use crate::layout::mfc_new_class_header as class_header;
use crate::layout::split_first_surface_identity_short as identity;
use crate::layout::split_surface_prefix as prefix;
use crate::layout::split_surface_wide_prefix as wide;
use crate::loss::SldprtLossCode;
use crate::records::{FeatureHistory, FeatureInputLane};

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

fn reference_tag(bytes: &[u8], at: usize, token: u16) -> Option<(u32, usize, bool)> {
    let short_end = at.checked_add(std::mem::size_of::<u16>())?;
    if token == 0x7fff {
        let value = View::u32_le_at(bytes, short_end)?;
        let end = short_end.checked_add(std::mem::size_of::<u32>())?;
        Some((value, end, value & 0x8000_0000 != 0))
    } else {
        Some((u32::from(token), short_end, token & 0x8000 != 0))
    }
}

fn class_body(bytes: &[u8], reference: usize, token: u16, class: &str) -> Option<usize> {
    if token == u16::MAX {
        let length = usize::from(View::u16_le_at(
            bytes,
            reference.checked_add(class_header::NAME_LENGTH)?,
        )?);
        let name = reference.checked_add(class_header::LEN)?;
        let end = name.checked_add(length)?;
        (bytes.get(name..end) == Some(class.as_bytes())).then_some(end)
    } else {
        let (_, after, is_class) = reference_tag(bytes, reference, token)?;
        is_class.then_some(after)
    }
}

fn identity_words(
    bytes: &[u8],
    reference: usize,
    token: u16,
    class: Option<&str>,
) -> Option<Vec<u32>> {
    let class = class?;
    let own_count = match class {
        "moEndFace3IntSurfIdRep_c" => 3,
        "moSimpleSurfIdRep_c" => 1,
        _ => return None,
    };
    let body = class_body(bytes, reference, token, class)?;
    let word = View::u16_le_at(bytes, body.checked_add(identity::WORD)?)?;
    let mut words = Vec::with_capacity(8);
    words.push(u32::from(word));
    let fr_at = body.checked_add(identity::FR_CLASS_TOKEN)?;
    let Some(fr) = View::u16_le_at(bytes, fr_at) else {
        return Some(words);
    };
    let Some((fr_value, _, _)) = reference_tag(bytes, fr_at, fr) else {
        return Some(words);
    };
    words.push(fr_value);
    let Some(producer_at) = class_body(bytes, fr_at, fr, "moFR_c") else {
        return Some(words);
    };
    let Some(producer) = View::u16_le_at(bytes, producer_at) else {
        return Some(words);
    };
    let Some((producer_value, after_producer, is_object)) =
        reference_tag(bytes, producer_at, producer)
    else {
        return Some(words);
    };
    words.push(producer_value);
    if is_object {
        return Some(words);
    }
    let producer_body = bytes.get(after_producer..)?;
    for offset in [
        identity::FEATURE_ID,
        identity::STAMP,
        identity::OWN_WORD_0,
        identity::OWN_WORD_1,
        identity::OWN_WORD_2,
    ]
    .into_iter()
    .take(2 + own_count)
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
        if bytes.get(string..string.checked_add(3)?) != Some(&[0xff, 0xfe, 0xff]) {
            continue;
        }
        let length = usize::from(*bytes.get(string + 3)?);
        let tail = string.checked_add(4 + 2 * length)?;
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
        let Some((token, _, _)) = reference_tag(bytes, reference, raw_token) else {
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

/// The prefix values of each Split feature over the lanes that name it, and
/// the features whose lanes read different prefixes. A lane whose span yields
/// no prefix is no evidence about the feature: only lanes that read a prefix
/// are compared, and a field two of them disagree on is not stated.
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
    losses: &mut Vec<LossNote>,
) {
    let split_ids = histories
        .iter()
        .flat_map(|history| &history.features)
        .filter(|feature| feature.input_class.as_deref() == Some("moSplit_c"))
        .map(|feature| feature.id.as_str())
        .collect::<std::collections::HashSet<_>>();
    if split_ids.is_empty() {
        return;
    }
    let mut readings = Vec::new();
    for lane in lanes {
        for (id, (_, start, end)) in feature_object_byte_ranges(histories, lane) {
            if split_ids.contains(id) {
                readings.push((
                    id.to_owned(),
                    read_prefix(&lane.native_payload, start, end, |at| {
                        surface_class(lane, at)
                    }),
                ));
            }
        }
    }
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
    for _feature in histories
        .iter()
        .flat_map(|history| &history.features)
        .filter(|feature| feature.input_class.as_deref() == Some("moSplit_c"))
    {
        losses.push(
            SldprtLossCode::FeatureSplitOperandsUnread
                .note("The surface identities before the tools of a Split and the faces that state its pieces remain native"),
        );
    }
}

#[cfg(test)]
mod tests;
