// SPDX-License-Identifier: Apache-2.0
//! Native split-body head values.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use crate::carchive::reader::{Ptr, Reader, Stop};
use crate::layout::mfc_new_class_header as class_head;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;

use super::scalars::FeatureObjects;
use super::stream_votes::StreamVotes;
use crate::layout::split_body_single_input_head as head;
use crate::loss::SldprtLossCode;
use crate::records::{FeatureHistory, FeatureInputClass, FeatureInputLane};
use crate::word::short_class_index;
use cadmpeg_core::mfc_string::MARKER as STRING_MARKER;

#[cfg(test)]
mod tests;

const DOCUMENT_CLASS: &str = "moExtObject_c";
const STRING_HANDLE_CLASS: &str = "moCStringHandle_c";
const DECLARATION_INDICES: u16 = 2;
const CONFIRMATION_COUNTER: u32 = 0x8000;

type Head = (u16, u32, [u8; 18]);

fn values(payload: &[u8]) -> Option<Head> {
    if payload.len() != head::LEN
        || payload.get(head::PREFIX..head::INPUT_OBJECT)? != head::PREFIX_VALUE
        || payload.get(head::MIDDLE..head::M_VALUE)? != head::MIDDLE_VALUE
        || payload.get(head::SUFFIX..head::STATE)? != head::SUFFIX_VALUE
        || View::u32_le_at(payload, head::END_WORD)? != head::END_WORD_VALUE
    {
        return None;
    }
    let input = View::u16_le_at(payload, head::INPUT_OBJECT)?;
    if input >= 0x7fff {
        return None;
    }
    Some((
        input,
        View::u32_le_at(payload, head::M_VALUE)?,
        payload.get(head::STATE..head::END_WORD)?.try_into().ok()?,
    ))
}

fn first_values(payload: &[u8]) -> Option<Head> {
    payload.windows(head::LEN).find_map(values)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DocumentTag {
    Absent,
    /// One class tag opens a complete `moExtObject_c` object.
    Known(u16),
    /// Tagged objects of that shape occur, but no single class tag opens a
    /// complete `moExtObject_c` object.
    Unproven,
}

fn adjacent_handle(offset: usize) -> Option<usize> {
    const HANDLE_GAP: usize = class_head::LEN + DOCUMENT_CLASS.len();
    offset.checked_add(HANDLE_GAP)
}

fn declares_handle_at(classes: &[FeatureInputClass], at: usize) -> bool {
    classes
        .iter()
        .any(|class| class.name == STRING_HANDLE_CLASS && usize::try_from(class.offset) == Ok(at))
}

fn tagged_pair(payload: &[u8], at: usize) -> Option<u16> {
    const TAG_INDEX_CEILING: u16 = 0x7fff - DECLARATION_INDICES - 1;
    const MARKER_END: usize = 4 + STRING_MARKER.len();
    let tag = View::u16_le_at(payload, at)?;
    if short_class_index(tag).is_none_or(|index| index > TAG_INDEX_CEILING) {
        return None;
    }
    let handle = View::u16_le_at(payload, at.checked_add(2_usize)?)?;
    let marker = payload.get(at.checked_add(4_usize)?..at.checked_add(MARKER_END)?)?;
    (handle == tag.checked_add(DECLARATION_INDICES)? && marker == STRING_MARKER).then_some(tag)
}

fn complete_document(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    at: usize,
    tag: u16,
) -> Result<bool, CodecError> {
    let Some(index) = short_class_index(tag).map(u32::from) else {
        return Ok(false);
    };
    let handle_index = index
        .checked_add(u32::from(DECLARATION_INDICES))
        .ok_or_else(|| CodecError::malformed("split-body handle index overflow"))?;
    let known = HashMap::from([
        (index, Arc::<str>::from(DOCUMENT_CLASS)),
        (handle_index, Arc::<str>::from(STRING_HANDLE_CLASS)),
    ]);
    let mut reader = Reader::new(ctx, payload, at, known, CONFIRMATION_COUNTER, None);
    match reader.ptr(Some(&[DOCUMENT_CLASS])) {
        Ok(Ptr::Obj { .. }) => Ok(true),
        Ok(Ptr::Null | Ptr::Ref { .. }) => Ok(false),
        Err(Stop::DepthLimit) => Err(crate::carchive::depth_refusal(ctx)),
        Err(Stop::Refused(limit)) => Err(CodecError::ResourceLimit(limit)),
        Err(Stop::Bad(_) | Stop::End(_) | Stop::Unknown(_)) => Ok(false),
    }
}

fn document_tag(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    classes: &[FeatureInputClass],
) -> Result<DocumentTag, CodecError> {
    // The declaration pair, when this lane writes it, bounds where tagged
    // objects can stand. A configuration declares each class once across
    // its streams (§2.2), so a lane can hold tagged objects whose classes
    // the other stream declared; the pair forms themselves are then scanned
    // from the start of the lane, and each tag is confirmed by a complete
    // read.
    const HANDLE_BODY_OFFSET: usize = class_head::LEN + STRING_HANDLE_CLASS.len();
    let after = if let Some((_, handle)) = classes
        .iter()
        .filter(|class| class.name == DOCUMENT_CLASS)
        .filter_map(|class| usize::try_from(class.offset).ok())
        .filter_map(|offset| Some((offset, adjacent_handle(offset)?)))
        .find(|&(_, handle)| declares_handle_at(classes, handle))
    {
        handle
            .checked_add(HANDLE_BODY_OFFSET)
            .ok_or_else(|| CodecError::malformed("SLDPRT split-body handle offset overflow"))?
    } else {
        0
    };
    let mut candidates = BTreeMap::<u16, Vec<usize>>::new();
    for at in after..payload.len() {
        if let Some(tag) = tagged_pair(payload, at) {
            candidates.entry(tag).or_default().push(at);
        }
    }
    if candidates.is_empty() {
        return Ok(DocumentTag::Absent);
    }
    let mut confirmed = Vec::new();
    for (tag, offsets) in &candidates {
        for &at in offsets {
            if complete_document(ctx, payload, at, *tag)? {
                confirmed.push(*tag);
                break;
            }
        }
    }
    Ok(match confirmed.as_slice() {
        [tag] => DocumentTag::Known(*tag),
        _ => DocumentTag::Unproven,
    })
}

fn cstring_at(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    at: usize,
) -> Result<Option<String>, CodecError> {
    let mut reader = Reader::new(ctx, payload, at, HashMap::new(), 0, None);
    match reader.cstring() {
        Ok(path) => Ok(Some(path)),
        Err(Stop::DepthLimit) => Err(crate::carchive::depth_refusal(ctx)),
        Err(Stop::Refused(limit)) => Err(CodecError::ResourceLimit(limit)),
        Err(Stop::Bad(_) | Stop::End(_) | Stop::Unknown(_)) => Ok(None),
    }
}

fn document_paths(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    classes: &[FeatureInputClass],
    tag: DocumentTag,
    start: usize,
    end: usize,
) -> Result<(Vec<String>, usize), CodecError> {
    let mut found = BTreeMap::<usize, Option<String>>::new();
    let Some(payload) = payload.get(..end) else {
        return Ok((Vec::new(), 0));
    };
    for class in classes.iter().filter(|class| class.name == DOCUMENT_CLASS) {
        let Ok(offset) = usize::try_from(class.offset) else {
            continue;
        };
        if !(start..end).contains(&offset) {
            continue;
        }
        let path = match adjacent_handle(offset) {
            Some(handle) if declares_handle_at(classes, handle) => {
                const HANDLE_BODY_OFFSET: usize = class_head::LEN + STRING_HANDLE_CLASS.len();
                match handle.checked_add(HANDLE_BODY_OFFSET) {
                    Some(body) => cstring_at(ctx, payload, body)?,
                    None => None,
                }
            }
            _ => None,
        };
        found.insert(offset, path);
    }
    if tag != DocumentTag::Absent {
        for at in start..end {
            let Some(pair) = tagged_pair(payload, at) else {
                continue;
            };
            let path = match tag {
                DocumentTag::Known(known) if known == pair => match at.checked_add(4_usize) {
                    Some(body) => cstring_at(ctx, payload, body)?,
                    None => None,
                },
                DocumentTag::Known(_) if complete_document(ctx, payload, at, pair)? => None,
                DocumentTag::Known(_) | DocumentTag::Absent => continue,
                DocumentTag::Unproven => None,
            };
            found.insert(at, path);
        }
    }
    let mut paths = Vec::new();
    let mut unread = 0_usize;
    for path in found.into_values() {
        match path {
            Some(path) => paths.push(path),
            None => {
                unread = unread
                    .checked_add(1_usize)
                    .ok_or_else(|| CodecError::malformed("split-body unread path overflow"))?;
            }
        }
    }
    Ok((paths, unread))
}

#[derive(Debug, Default)]
struct Reading<'a> {
    paths: Vec<String>,
    unread: usize,
    unbounded: bool,
    heads: Vec<(&'a FeatureInputLane, Option<Head>)>,
}

fn read_lanes<'a>(
    ctx: &DecodeContext<'_>,
    histories: &[FeatureHistory],
    lanes: &'a [FeatureInputLane],
) -> Result<BTreeMap<String, Reading<'a>>, CodecError> {
    let mut readings = BTreeMap::<String, Reading<'a>>::new();
    for lane in lanes {
        let objects = FeatureObjects::new(histories, lane);
        let mut lane_tag = None;
        let mut seen = HashSet::new();
        for feature in histories.iter().flat_map(|history| &history.features) {
            if feature.input_class.as_deref() != Some("moSplitBody_c") || seen.contains(&feature.id)
            {
                continue;
            }
            let Some(std::ops::Range { start, end }) = objects.span(feature) else {
                continue;
            };
            seen.insert(feature.id.clone());
            let reading = readings.entry(feature.id.clone()).or_default();
            let end = if objects.next_start(start).is_none() {
                start.checked_add(1_usize).and_then(|after_start| {
                    lane.names
                        .iter()
                        .filter_map(|other| usize::try_from(other.offset).ok())
                        .filter(|other| (after_start..end).contains(other))
                        .min()
                })
            } else {
                Some(end)
            };
            let Some(end) = end else {
                reading.unbounded = true;
                continue;
            };
            let bytes = &lane.native_payload[start..end];
            let tag = match lane_tag {
                Some(tag) => tag,
                None => *lane_tag.insert(document_tag(ctx, &lane.native_payload, &lane.classes)?),
            };
            let (paths, unread) =
                document_paths(ctx, &lane.native_payload, &lane.classes, tag, start, end)?;
            for path in paths {
                if !reading.paths.contains(&path) {
                    reading.paths.push(path);
                }
            }
            reading.unread = reading.unread.max(unread);
            reading.heads.push((lane, first_values(bytes)));
        }
    }
    Ok(readings)
}

fn feature_notes(id: &str, reading: &Reading<'_>, head: Option<&Head>, losses: &mut Vec<LossNote>) {
    if reading.unbounded {
        losses.push(
            SldprtLossCode::SplitBodyOperandsUnread
                .note(format!(
            "feature {id}: a lane proves no object start after the feature's name, so the bytes \
             after it are unread."
        ))
                .with_entity(id),
        );
    }
    if reading.unread != 0 {
        losses.push(
            SldprtLossCode::SplitBodyOperandsUnread
                .note(format!(
                    "feature {id}: {} referenced document paths are unread.",
                    reading.unread
                ))
                .with_entity(id),
        );
    }
    if !reading.paths.is_empty() {
        losses.push(
            SldprtLossCode::SplitBodyDocumentsInferred
                .note(format!(
            "feature {id}: {} document paths in its feature span are read as its references.",
            reading.paths.len()
        ))
                .with_entity(id),
        );
    }
    losses.push(match head {
        Some(_) => SldprtLossCode::SplitBodyHeadInferred
            .note(format!(
            "feature {id}: the first single-input head pattern of a lane's object, in byte order, \
             is read as the split-body head."
        ))
            .with_entity(id),
        None => SldprtLossCode::SplitBodyHeadUnread
            .note(format!(
                "feature {id}: the single-input split-body head is unread, or the lanes give \
                 different heads."
            ))
            .with_entity(id),
    });
}

pub(crate) fn enrich(
    ctx: &DecodeContext<'_>,
    histories: &mut [FeatureHistory],
    lanes: &[FeatureInputLane],
    votes: &StreamVotes,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let readings = read_lanes(ctx, histories, lanes)?;
    let empty = Reading::default();
    let mut noted = HashSet::new();
    let mut kept = BTreeSet::new();
    for feature in histories
        .iter_mut()
        .flat_map(|history| &mut history.features)
    {
        if feature.input_class.as_deref() != Some("moSplitBody_c") {
            continue;
        }
        let reading = readings.get(&feature.id).unwrap_or(&empty);
        let head = votes.stored(reading.heads.iter().copied());
        if noted.insert(feature.id.clone()) {
            feature_notes(&feature.id, reading, head.as_ref(), losses);
        }
        let mut values = reading
            .paths
            .iter()
            .enumerate()
            .map(|(index, path)| {
                (
                    cadmpeg_core::nonblank_literal!("SplitBodyReferencedDocumentPath{}", index),
                    path.clone(),
                )
            })
            .collect::<Vec<_>>();
        if let Some((input, m, state)) = head {
            values.extend([
                (
                    cadmpeg_core::nonblank_literal!("SplitBodyInputObject"),
                    input.to_string(),
                ),
                (
                    cadmpeg_core::nonblank_literal!("SplitBodyMValue"),
                    m.to_string(),
                ),
                (
                    cadmpeg_core::nonblank_literal!("SplitBodyHeadState"),
                    cadmpeg_core::text::lower_hex(&state),
                ),
            ]);
        }
        for (key, value) in values {
            match feature.properties.entry(key) {
                std::collections::btree_map::Entry::Vacant(entry) => {
                    entry.insert(value);
                }
                std::collections::btree_map::Entry::Occupied(entry) if entry.get() != &value => {
                    if kept.insert((feature.id.clone(), entry.key().clone())) {
                        losses.push(SldprtLossCode::SplitBodySourceValueKept.note(format!(
                            "feature {}: the source property {} is kept; the decoded value {value} \
                             differs.",
                            feature.id,
                            entry.key()
                        )));
                    }
                }
                std::collections::btree_map::Entry::Occupied(_) => {}
            }
        }
    }
    Ok(())
}
