// SPDX-License-Identifier: Apache-2.0
//! Circular-pattern operands and bounded neutral projection.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::Angle;
use cadmpeg_ir::scalar::{FinitePoint3, NonzeroVector3, UnitVector3};

use super::operation::{Operation, PatternLaw};
use super::result::FeatureResult;
use super::{
    history, pattern, result_from_collection, PmDcFeatureProperty, PmDcFeaturePropertyKind,
    PmDcPatternFamily, PmDcPatternFeature, ProjectionIndex,
};
use crate::layout::pm_dc_pattern_suppression_pair as suppression_pair;
use crate::layout::pm_dc_pattern_suppression_prefix as suppression;
use crate::pmdc::{content_header, PmDcReference};
use crate::reader::Cursor;
use crate::units::point_mm;

pub(crate) const SUPPRESSION_SLOT: usize = 1;

const HEAD_SLOTS: usize = 6;

fn tail(source: &PmDcPatternFeature) -> &[PmDcReference] {
    source.property_slots.get(HEAD_SLOTS..).unwrap_or_default()
}

pub(crate) fn record_words(
    source: &super::PmDcPatternFeaturePayload,
) -> impl Iterator<Item = PmDcReference> + '_ {
    let circular = source.family == PmDcPatternFamily::Circular;
    source
        .property_slots
        .iter()
        .enumerate()
        .filter(move |(slot, word)| !circular || *slot < HEAD_SLOTS || word.qualified())
        .map(|(_, word)| *word)
}

pub(crate) fn tail_slots(source: &PmDcPatternFeature) -> impl Iterator<Item = usize> + '_ {
    (HEAD_SLOTS..source.property_slots.len())
        .filter(|slot| source.property_slots[*slot].qualified())
}

fn count_copies_match(source: &PmDcPatternFeature, count: u32) -> bool {
    tail(source)
        .iter()
        .filter(|reference| !reference.qualified() && reference.index() != 0)
        .all(|reference| reference.index() == count)
}

pub(super) fn suppression_pairs_valid(
    pairs: &[[u32; 2]],
    first_count: Option<u32>,
    second_count: Option<u32>,
) -> bool {
    let mut distinct = HashSet::new();
    pairs.iter().all(|pair| {
        !pair.contains(&0)
            && *pair != [1, 1]
            && distinct.insert(*pair)
            && first_count.is_none_or(|limit| pair[1] <= limit)
            && second_count.is_none_or(|limit| pair[0] <= limit)
    })
}

pub(super) fn read_suppression(
    ctx: &DecodeContext<'_>,
    source: View<'_>,
    version: u8,
) -> Result<Vec<[u32; 2]>, CodecError> {
    let mut cursor = Cursor::new(source);
    content_header(&mut cursor, version)?;
    if [
        cursor.u16("suppression marker")?,
        cursor.u16("suppression marker")?,
    ] != [suppression::MARKER_VALUE, suppression::MARKER_KIND_VALUE]
    {
        return Err(CodecError::malformed(
            "Inventor pattern suppression marker is invalid",
        ));
    }
    let count = cursor.u32("suppression count")?;
    if count != 0 && cursor.u32_array::<2>("suppression metadata")? != [0, 0] {
        return Err(CodecError::malformed(
            "Inventor pattern suppression metadata is invalid",
        ));
    }
    let count = cadmpeg_core::decode::bounded_count(
        u64::from(count),
        suppression_pair::LEN,
        cursor.remaining(),
    )
    .ok_or_else(|| CodecError::malformed("Inventor pattern suppression count exceeds payload"))?;
    let mut pairs =
        ctx.alloc_filled_bounded(count, [0; 2], "read Inventor pattern suppressions")?;
    for pair in &mut pairs {
        *pair = cursor.u32_array("suppressed instance coordinates")?;
    }
    cursor.finish("pattern suppressions")?;
    if !suppression_pairs_valid(&pairs, None, None) {
        return Err(CodecError::malformed(
            "Inventor pattern suppression coordinates are invalid",
        ));
    }
    Ok(pairs)
}

fn angle_at(
    source: &PmDcPatternFeature,
    ordinal: u32,
    index: &ProjectionIndex<'_>,
) -> Option<Angle> {
    index.angle_value(source.identity.segment_token.as_str(), ordinal)
}

fn axis_line(
    origin: &[cadmpeg_ir::scalar::FiniteReal; 3],
    span: &[cadmpeg_ir::scalar::FiniteReal; 3],
) -> Option<(FinitePoint3, NonzeroVector3)> {
    let point = FinitePoint3::new(point_mm(origin))?;
    let direction =
        UnitVector3::normalized(Vector3::new(span[0].get(), span[1].get(), span[2].get()))?;
    Some((point, NonzeroVector3::from(direction)))
}

fn omitted(
    source: &PmDcPatternFeature,
    count: u32,
    suppressions: &HashMap<(String, u32), Vec<[u32; 2]>>,
) -> Option<Vec<u32>> {
    let reference = source.property_slots.get(SUPPRESSION_SLOT)?;
    let Some(ordinal) = reference.record_ordinal() else {
        return Some(Vec::new());
    };
    let pairs = suppressions.get(&(source.identity.segment_token.as_str().to_owned(), ordinal))?;
    if !suppression_pairs_valid(pairs, Some(1), Some(count)) {
        return None;
    }
    pairs.iter().map(|pair| pair[0].checked_sub(1)).collect()
}

pub(super) fn project(
    ctx: &DecodeContext<'_>,
    source: &PmDcPatternFeature,
    index: &ProjectionIndex<'_>,
    operands: &pattern::Operands,
    history: &history::History,
    suppressions: &HashMap<(String, u32), Vec<[u32; 2]>>,
) -> Option<Result<FeatureResult, CodecError>> {
    if source.family != PmDcPatternFamily::Circular {
        return None;
    }
    let placement = history.placement(source.identity.record_ordinal)?;
    if !placement.model_history {
        return None;
    }
    if source.control != 0 || !source.properties.references().is_empty() {
        return None;
    }
    let token = source.identity.segment_token.as_str();
    let mut count = None;
    let mut angle = None;
    let mut axis = None;
    let mut collection = None;
    let mut mode_seen = false;
    for reference in tail(source)
        .iter()
        .filter(|reference| reference.qualified())
    {
        let Some(ordinal) = reference.record_ordinal() else {
            continue;
        };
        if let Some(property) = index
            .properties
            .get(&(token, ordinal))
            .and_then(Option::as_ref)
        {
            match &property.kind {
                PmDcFeaturePropertyKind::RdxVariable {
                    nominal_value,
                    model_value,
                    ..
                } if nominal_value == model_value => {
                    if count.replace((ordinal, *model_value)).is_some() {
                        return None;
                    }
                }
                PmDcFeaturePropertyKind::WorkAxis { origin, span, .. } => {
                    if axis.replace(axis_line(origin, span)?).is_some() {
                        return None;
                    }
                }
                PmDcFeaturePropertyKind::References {
                    family: super::PmDcFeatureReferenceFamily::ObjectCollection,
                    items,
                } => {
                    if items.references().is_empty() || collection.replace(property).is_some() {
                        return None;
                    }
                }
                PmDcFeaturePropertyKind::CircularPatternMode { .. } => {
                    if mode_seen {
                        return None;
                    }
                    mode_seen = true;
                }
                PmDcFeaturePropertyKind::Boolean { value: false, .. } => {}
                _ => return None,
            }
            continue;
        }
        if let Some(value) = angle_at(source, ordinal, index) {
            if angle.replace(value).is_some() {
                return None;
            }
            continue;
        }
        return None;
    }
    let (count_record, count) = count?;
    let angle = angle?;
    let (origin, direction) = axis?;
    if count < 2 || angle.get() <= 0.0 || !count_copies_match(source, count) {
        return None;
    }
    let seeds = match pattern::feature_seeds(source, history, placement)? {
        Ok(seeds) => seeds,
        Err(error) => return Some(Err(error)),
    };
    let omitted = omitted(source, count, suppressions)?;
    let result = match result_from_collection(ctx, &source.identity, collection?, index)? {
        Ok(result) => result,
        Err(error) => return Some(Err(error)),
    };
    let step = boolean_at(source, 3, |ordinal| {
        index
            .properties
            .get(&(source.identity.segment_token.as_str(), ordinal))
            .and_then(Option::as_ref)
            .copied()
    })
    .unwrap_or(false);
    let law = PatternLaw::Circular {
        origin,
        direction,
        angle,
        count,
        count_parameter: pattern::count_parameter(source, count_record, count, index, operands),
        step,
        omitted,
    };
    if let Err(error) = super::charge_history_feature(ctx) {
        return Some(Err(error));
    }
    index.note_operation(&source.id(), Operation::Pattern { seeds, law });
    Some(Ok(result))
}

fn boolean_at<'a>(
    source: &PmDcPatternFeature,
    slot: usize,
    property: impl Fn(u32) -> Option<&'a PmDcFeatureProperty>,
) -> Option<bool> {
    let ordinal = source
        .property_slots
        .get(slot)
        .and_then(|reference| reference.record_ordinal())?;
    match property(ordinal)?.kind {
        PmDcFeaturePropertyKind::Boolean { value, .. } => Some(value),
        _ => None,
    }
}

fn native_reason<'a>(
    source: &PmDcPatternFeature,
    property: impl Fn(u32) -> Option<&'a PmDcFeatureProperty>,
) -> &'static str {
    if source.control != 0 {
        return "its control byte states no field layout";
    }
    if !source.properties.references().is_empty() {
        return "its lead list states operands outside this form";
    }
    if tail(source)
        .iter()
        .filter(|reference| reference.qualified())
        .any(|reference| {
            reference
                .record_ordinal()
                .and_then(&property)
                .is_some_and(|record| {
                    matches!(
                        record.kind,
                        PmDcFeaturePropertyKind::Boolean { value: true, .. }
                    )
                })
        })
    {
        return "a tail Boolean can change the construction";
    }
    if !tail(source)
        .iter()
        .filter(|reference| reference.qualified())
        .any(|reference| {
            reference
                .record_ordinal()
                .and_then(&property)
                .is_some_and(|record| {
                    matches!(record.kind, PmDcFeaturePropertyKind::WorkAxis { .. })
                })
        })
    {
        return "its tail states no resolved work axis";
    }
    "construction operands are unresolved"
}

pub(crate) fn losses<'a>(
    sources: impl Iterator<Item = &'a PmDcPatternFeature>,
    nodes: super::node::Nodes<'_>,
    properties: &[super::PmDcFeatureProperty],
    suppressions: &HashMap<(String, u32), Vec<[u32; 2]>>,
) -> Vec<LossNote> {
    use crate::loss::InventorLossCode;
    let projected = nodes
        .stated()
        .filter(|(_, operation)| {
            matches!(
                operation,
                Operation::Pattern {
                    law: PatternLaw::Circular { .. },
                    ..
                }
            )
        })
        .map(|(node, _)| node.record.as_str())
        .collect::<HashSet<_>>();
    let property = |source: &PmDcPatternFeature, ordinal: u32| {
        properties.iter().find(|record| {
            record.identity.segment_token == source.identity.segment_token
                && record.identity.record_ordinal == ordinal
        })
    };
    let mut notes = Vec::new();
    for source in sources.filter(|source| source.family == PmDcPatternFamily::Circular) {
        if !projected.contains(source.id().as_str()) {
            let reason = native_reason(source, |ordinal| property(source, ordinal));
            notes.push(
                InventorLossCode::FeatureCircularPatternOperandsNative.note(format!(
                    "Circular pattern {} stays native: {reason}.",
                    source.id()
                )),
            );
            continue;
        }
        if tail(source)
            .iter()
            .any(|reference| !reference.qualified() && reference.index() != 0)
        {
            notes.push(InventorLossCode::FeatureCircularPatternCountCopyAssumed.note(format!(
                "Circular pattern {} reads unqualified nonzero tail words as redundant instance counts; each equals the count variable.",
                source.id()
            )));
        }
        let mode = tail(source)
            .iter()
            .filter(|reference| reference.qualified())
            .find_map(|reference| {
                let ordinal = reference.record_ordinal()?;
                match &property(source, ordinal)?.kind {
                    PmDcFeaturePropertyKind::CircularPatternMode { value, .. } => Some(*value),
                    _ => None,
                }
            });
        if let Some(value) = mode {
            notes.push(InventorLossCode::FeatureCircularPatternModeUnread.note(format!(
                "Circular pattern {} states mode {value}, whose construction meaning is not established.",
                source.id()
            )));
        }
        if boolean_at(source, 3, |ordinal| property(source, ordinal)) == Some(true) {
            notes.push(InventorLossCode::FeatureCircularPatternAngleStepAssumed.note(format!(
                "Circular pattern {} states that its angle is the step from one instance to the next; its run is read with that angle as the pitch.",
                source.id()
            )));
        }
        let ordinals = source
            .property_slots
            .get(SUPPRESSION_SLOT)
            .and_then(|reference| reference.record_ordinal())
            .and_then(|ordinal| {
                suppressions.get(&(source.identity.segment_token.as_str().to_owned(), ordinal))
            });
        if ordinals.is_some_and(|pairs| !pairs.is_empty()) {
            notes.push(InventorLossCode::FeatureCircularPatternOmissionsAssumed.note(format!(
                "Circular pattern {} leaves out copies that the record counts from one as a place along the ring; each omitted place is read as one instance index.",
                source.id()
            )));
        }
    }
    notes
}

#[cfg(test)]
mod tests;
