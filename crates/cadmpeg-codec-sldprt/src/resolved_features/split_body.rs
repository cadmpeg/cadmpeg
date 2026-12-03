// SPDX-License-Identifier: Apache-2.0
//! Native split-body head values.

use crate::carchive::reader::{Reader, Stop};
use crate::layout::mfc_new_class_header as class_head;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;

use super::scalars::{FeatureObjectNames, FeatureObjectStarts};
use crate::layout::split_body_single_input_head as head;
use crate::records::{FeatureHistory, FeatureInputLane};

#[cfg(test)]
mod tests;

fn values(payload: &[u8]) -> Option<(u16, u32, [u8; 18])> {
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

fn first_values(payload: &[u8]) -> Option<(u16, u32, [u8; 18])> {
    payload.windows(head::LEN).find_map(values)
}

fn document_paths(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    classes: &[crate::records::FeatureInputClass],
    start: usize,
    end: usize,
) -> Result<(Vec<String>, usize), CodecError> {
    let mut paths = Vec::new();
    let mut unread = 0;
    let Some(payload) = payload.get(..end) else {
        return Ok((paths, unread));
    };
    for class in classes.iter().filter(|class| class.name == "moExtObject_c") {
        let Ok(offset) = usize::try_from(class.offset) else {
            continue;
        };
        if !(start..end).contains(&offset) {
            continue;
        }
        let Some(handle) = offset.checked_add(class_head::LEN + class.name.len()) else {
            unread += 1;
            continue;
        };
        let declared = classes.iter().any(|class| {
            class.name == "moCStringHandle_c" && usize::try_from(class.offset) == Ok(handle)
        });
        if !declared {
            unread += 1;
            continue;
        }
        let Some(body) = handle.checked_add(class_head::LEN + "moCStringHandle_c".len()) else {
            unread += 1;
            continue;
        };
        let mut reader = Reader::new(
            ctx,
            payload,
            body,
            std::collections::HashMap::new(),
            0,
            None,
        );
        match reader.cstring() {
            Ok(path) => paths.push(path),
            Err(Stop::Refused(limit)) => return Err(CodecError::ResourceLimit(limit)),
            Err(Stop::Bad(_) | Stop::End(_) | Stop::Unknown(_)) => unread += 1,
        }
    }
    Ok((paths, unread))
}

pub(crate) fn enrich(
    ctx: &DecodeContext<'_>,
    histories: &mut [FeatureHistory],
    lanes: &[FeatureInputLane],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<(), CodecError> {
    let mut readings = std::collections::BTreeMap::new();
    let mut documents = std::collections::BTreeMap::<String, Vec<String>>::new();
    for lane in lanes {
        let names = FeatureObjectNames::new(&lane.names);
        let starts = FeatureObjectStarts::new(histories, &names);
        for feature in histories.iter().flat_map(|history| &history.features) {
            if feature.input_class.as_deref() != Some("moSplitBody_c") {
                continue;
            }
            let Some(name) = names.of(feature) else {
                continue;
            };
            let Ok(start) = usize::try_from(name.offset) else {
                continue;
            };
            let end = starts.end(name.offset, lane.native_payload.len());
            let Some(bytes) = lane.native_payload.get(start..end) else {
                continue;
            };
            let (paths, unread) =
                document_paths(ctx, &lane.native_payload, &lane.classes, start, end)?;
            if unread != 0 {
                losses.push(
                    crate::loss::SldprtLossCode::SplitBodyOperandsUnread.note(format!(
                        "feature {}: {unread} referenced document paths are unread.",
                        feature.id
                    )),
                );
            }
            if !paths.is_empty() {
                losses.push(crate::loss::SldprtLossCode::SplitBodyDocumentsInferred.note(format!(
                    "feature {}: {} document paths in its feature span are read as its references.", feature.id, paths.len()
                )));
            }
            documents
                .entry(feature.id.clone())
                .or_default()
                .extend(paths);
            let reading = first_values(bytes);
            readings
                .entry(feature.id.clone())
                .or_insert_with(Vec::new)
                .push(reading);
        }
    }
    for feature in histories
        .iter_mut()
        .flat_map(|history| &mut history.features)
    {
        if feature.input_class.as_deref() != Some("moSplitBody_c") {
            continue;
        }
        for (index, path) in documents
            .remove(&feature.id)
            .unwrap_or_default()
            .into_iter()
            .enumerate()
        {
            let key = cadmpeg_core::nonblank_literal!("SplitBodyReferencedDocumentPath{}", index);
            match feature.properties.entry(key) {
                std::collections::btree_map::Entry::Vacant(entry) => {
                    entry.insert(path);
                }
                std::collections::btree_map::Entry::Occupied(entry) if entry.get() != &path => {
                    losses.push(crate::loss::SldprtLossCode::SplitBodyOperandsUnread.note(
                        format!(
                            "feature {}: referenced document {} conflicts with a source property.",
                            feature.id, index
                        ),
                    ));
                }
                std::collections::btree_map::Entry::Occupied(_) => {}
            }
        }
        let reading = readings
            .get(&feature.id)
            .and_then(|readings| readings.iter().find_map(Option::as_ref));
        let Some(first) = reading else {
            losses.push(
                crate::loss::SldprtLossCode::SplitBodyHeadUnread.note(format!(
                    "feature {}: the single-input split-body head is unread.",
                    feature.id
                )),
            );
            continue;
        };
        losses.push(crate::loss::SldprtLossCode::SplitBodyHeadInferred.note(format!(
            "feature {}: the first readable single-input head pattern in lane and byte order is read as the split-body head.", feature.id
        )));
        let (input, m, state) = first;
        for (key, value) in [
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
                crate::carchive::reader::hex(state),
            ),
        ] {
            match feature.properties.entry(key) {
                std::collections::btree_map::Entry::Vacant(entry) => {
                    entry.insert(value);
                }
                std::collections::btree_map::Entry::Occupied(entry) if entry.get() != &value => {
                    losses.push(crate::loss::SldprtLossCode::SplitBodyHeadUnread.note(format!(
                            "feature {}: split-body head value {} conflicts with a source property.", feature.id, entry.key()
                        )));
                }
                std::collections::btree_map::Entry::Occupied(_) => {}
            }
        }
    }
    Ok(())
}
