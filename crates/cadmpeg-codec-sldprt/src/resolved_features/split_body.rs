// SPDX-License-Identifier: Apache-2.0
//! Native split-body head values.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use crate::carchive::reader::{Ptr, Reader, Stop};
use crate::layout::mfc_new_class_header as class_head;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;

use super::scalars::{FeatureObjectNames, FeatureObjectStarts};
use crate::layout::split_body_single_input_head as head;
use crate::loss::SldprtLossCode;
use crate::records::{FeatureHistory, FeatureInputClass, FeatureInputLane};

#[cfg(test)]
mod tests;

const DOCUMENT_CLASS: &str = "moExtObject_c";
const STRING_HANDLE_CLASS: &str = "moCStringHandle_c";
const CSTRING_MARKER: [u8; 3] = [0xff, 0xfe, 0xff];
const CLASS_TAG_BIT: u16 = 0x8000;
/// A class declaration takes one map index and the object it opens the next.
const DECLARATION_INDICES: u16 = 2;
/// Map index at which a confirmation read numbers its own objects, above every
/// 15-bit class index.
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

/// How the class tag of a `moExtObject_c` object written after the class's
/// declaration reads in one lane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DocumentTag {
    /// The lane declares no `moExtObject_c` with an adjacent
    /// `moCStringHandle_c`, or holds no tagged object of that shape.
    Absent,
    /// One class tag opens a complete `moExtObject_c` object.
    Known(u16),
    /// Tagged objects of that shape occur, but no single class tag opens a
    /// complete `moExtObject_c` object.
    Unproven,
}

/// Offset of the `moCStringHandle_c` declaration that the `moExtObject_c`
/// declaration at `offset` opens its first object with.
fn adjacent_handle(offset: usize) -> Option<usize> {
    offset.checked_add(class_head::LEN + DOCUMENT_CLASS.len())
}

fn declares_handle_at(classes: &[FeatureInputClass], at: usize) -> bool {
    classes
        .iter()
        .any(|class| class.name == STRING_HANDLE_CLASS && usize::try_from(class.offset) == Ok(at))
}

/// The class tag at `at` when the bytes there are a class tag `t`, the tag
/// `t + 2` and a `CString` marker: a tagged `moExtObject_c` whose first
/// `moCStringHandle_c` object is tagged as well.
fn tagged_pair(payload: &[u8], at: usize) -> Option<u16> {
    let tag = View::u16_le_at(payload, at)?;
    if tag & CLASS_TAG_BIT == 0 || (tag & !CLASS_TAG_BIT) > 0x7fff - DECLARATION_INDICES - 1 {
        return None;
    }
    let handle = View::u16_le_at(payload, at.checked_add(2)?)?;
    let marker = payload.get(at.checked_add(4)?..at.checked_add(4 + CSTRING_MARKER.len())?)?;
    (handle == tag + DECLARATION_INDICES && marker == CSTRING_MARKER).then_some(tag)
}

/// Whether a `moExtObject_c` object tagged `tag` reads completely at `at`.
fn complete_document(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    at: usize,
    tag: u16,
) -> Result<bool, CodecError> {
    let index = u32::from(tag & !CLASS_TAG_BIT);
    let known = HashMap::from([
        (index, Arc::<str>::from(DOCUMENT_CLASS)),
        (
            index + u32::from(DECLARATION_INDICES),
            Arc::<str>::from(STRING_HANDLE_CLASS),
        ),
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

/// The class tag of the lane's tagged `moExtObject_c` objects.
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
    let after = classes
        .iter()
        .filter(|class| class.name == DOCUMENT_CLASS)
        .filter_map(|class| usize::try_from(class.offset).ok())
        .filter_map(|offset| Some((offset, adjacent_handle(offset)?)))
        .find(|&(_, handle)| declares_handle_at(classes, handle))
        .and_then(|(_, handle)| handle.checked_add(class_head::LEN + STRING_HANDLE_CLASS.len()))
        .unwrap_or(0);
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

/// The document paths of the `moExtObject_c` objects in `start..end`, in byte
/// order, and the number of such objects whose path is unread.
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
                match handle.checked_add(class_head::LEN + STRING_HANDLE_CLASS.len()) {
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
                DocumentTag::Known(known) if known == pair => cstring_at(ctx, payload, at + 4)?,
                // A complete document under another tag is a document whose
                // path this reading does not take: it is counted unread.
                DocumentTag::Known(_) if complete_document(ctx, payload, at, pair)? => None,
                DocumentTag::Known(_) | DocumentTag::Absent => continue,
                DocumentTag::Unproven => None,
            };
            found.insert(at, path);
        }
    }
    let mut paths = Vec::new();
    let mut unread = 0;
    for path in found.into_values() {
        match path {
            Some(path) => paths.push(path),
            None => unread += 1,
        }
    }
    Ok((paths, unread))
}

/// What the lanes hold for one split-body feature id.
#[derive(Debug, Default)]
struct Reading {
    /// Distinct document paths in lane and byte order.
    paths: Vec<String>,
    /// Most unread document objects in one lane.
    unread: usize,
    /// A lane names the feature but proves no object start after it.
    unbounded: bool,
    head: Option<Head>,
}

fn read_lanes(
    ctx: &DecodeContext<'_>,
    histories: &[FeatureHistory],
    lanes: &[FeatureInputLane],
) -> Result<BTreeMap<String, Reading>, CodecError> {
    let mut readings = BTreeMap::<String, Reading>::new();
    for lane in lanes {
        let names = FeatureObjectNames::new(&lane.names);
        let starts = FeatureObjectStarts::new(histories, &names);
        let mut lane_tag = None;
        let mut seen = HashSet::new();
        for feature in histories.iter().flat_map(|history| &history.features) {
            if feature.input_class.as_deref() != Some("moSplitBody_c") || seen.contains(&feature.id)
            {
                continue;
            }
            let Some(name) = names.of(feature) else {
                continue;
            };
            let Ok(start) = usize::try_from(name.offset) else {
                continue;
            };
            seen.insert(feature.id.clone());
            let reading = readings.entry(feature.id.clone()).or_default();
            let end = starts.next(name.offset).or_else(|| {
                lane.names
                    .iter()
                    .filter(|other| other.offset > name.offset)
                    .filter_map(|other| usize::try_from(other.offset).ok())
                    .min()
            });
            let Some(bytes) = end.and_then(|end| lane.native_payload.get(start..end)) else {
                reading.unbounded = true;
                continue;
            };
            let end = start + bytes.len();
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
            if reading.head.is_none() {
                reading.head = first_values(bytes);
            }
        }
    }
    Ok(readings)
}

fn feature_notes(id: &str, reading: &Reading, losses: &mut Vec<LossNote>) {
    if reading.unbounded {
        losses.push(SldprtLossCode::SplitBodyOperandsUnread.note(format!(
            "feature {id}: a lane proves no object start after the feature's name, so the bytes after it are unread."
        )));
    }
    if reading.unread != 0 {
        losses.push(SldprtLossCode::SplitBodyOperandsUnread.note(format!(
            "feature {id}: {} referenced document paths are unread.",
            reading.unread
        )));
    }
    if !reading.paths.is_empty() {
        losses.push(SldprtLossCode::SplitBodyDocumentsInferred.note(format!(
            "feature {id}: {} document paths in its feature span are read as its references.",
            reading.paths.len()
        )));
    }
    losses.push(match reading.head {
        Some(_) => SldprtLossCode::SplitBodyHeadInferred.note(format!(
            "feature {id}: the first readable single-input head pattern in lane and byte order is read as the split-body head."
        )),
        None => SldprtLossCode::SplitBodyHeadUnread.note(format!(
            "feature {id}: the single-input split-body head is unread."
        )),
    });
}

pub(crate) fn enrich(
    ctx: &DecodeContext<'_>,
    histories: &mut [FeatureHistory],
    lanes: &[FeatureInputLane],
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
        if noted.insert(feature.id.clone()) {
            feature_notes(&feature.id, reading, losses);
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
        if let Some((input, m, state)) = reading.head {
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
                            "feature {}: the source property {} is kept; the decoded value {value} differs.",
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
