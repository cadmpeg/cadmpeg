// SPDX-License-Identifier: Apache-2.0
//! Circular-pattern operands and bounded neutral projection.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::Angle;
use cadmpeg_ir::units::{FinitePoint3, NonzeroVector3, UnitVector3};

use super::operation::{Operation, PatternLaw, Seed};
use super::result::FeatureResult;
use super::{
    history, history_feature_id, result_from_collection, PmDcFeatureProperty,
    PmDcFeaturePropertyKind, PmDcPatternFamily, PmDcPatternFeature, ProjectionIndex,
};
use crate::design::ParameterValue;
use crate::layout::pm_dc_pattern_suppression_pair as suppression_pair;
use crate::layout::pm_dc_pattern_suppression_prefix as suppression;
use crate::pmdc::{content_header, Cursor, PmDcReference};

/// Slot of the reference that lists the copies a pattern leaves out.
pub(crate) const SUPPRESSION_SLOT: usize = 1;

/// Number of lead references of a pattern record before its tail.
const HEAD_SLOTS: usize = 6;

/// Largest difference from a whole turn, in radians, that still reads as one.
const EPS_WHOLE_TURN: f64 = 1.0e-9;

/// Internal centimetres to model millimetres.
const CENTIMETRE_TO_MILLIMETRE: f64 = 10.0;

/// The tail references of a pattern record, in stored order.
fn tail(source: &PmDcPatternFeature) -> &[PmDcReference] {
    source.property_slots.get(HEAD_SLOTS..).unwrap_or_default()
}

/// The property slot words of a pattern record that name records. An
/// unqualified word in the tail of a circular pattern is a value.
pub(crate) fn record_words(
    source: &PmDcPatternFeature,
) -> impl Iterator<Item = PmDcReference> + '_ {
    let circular = source.family == PmDcPatternFamily::Circular;
    source
        .property_slots
        .iter()
        .enumerate()
        .filter(move |(slot, word)| !circular || *slot < HEAD_SLOTS || word.qualified())
        .map(|(_, word)| *word)
}

/// Slot indices of the tail references of a circular-pattern record.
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

/// Whether `angle` states a whole turn.
pub(crate) fn is_whole_turn(angle: Angle) -> bool {
    (angle.get() - Angle::FULL_TURN.get()).abs() <= EPS_WHOLE_TURN
}

/// The left-out copies that a suppression record lists.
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
    let mut distinct = HashSet::new();
    if pairs
        .iter()
        .any(|pair| pair.contains(&0) || *pair == [1, 1] || !distinct.insert(*pair))
    {
        return Err(CodecError::malformed(
            "Inventor pattern suppression coordinates are invalid",
        ));
    }
    Ok(pairs)
}

/// The angle parameter of a circular pattern, in radians.
fn angle_at(
    source: &PmDcPatternFeature,
    ordinal: u32,
    index: &ProjectionIndex<'_>,
) -> Option<Angle> {
    let parameter = index
        .parameters
        .get(&(source.identity.segment_token.as_str(), ordinal))?
        .as_ref()?;
    match index.parameter_values.get(parameter.id().as_str())? {
        ParameterValue::Angle(value) => Some(*value),
        _ => None,
    }
}

/// The line of a work-axis property, in model millimetres.
fn axis_line(
    origin: &[cadmpeg_ir::scalar::FiniteReal; 3],
    span: &[cadmpeg_ir::scalar::FiniteReal; 3],
) -> Option<(FinitePoint3, NonzeroVector3)> {
    let point = FinitePoint3::new(Point3::new(
        origin[0].get() * CENTIMETRE_TO_MILLIMETRE,
        origin[1].get() * CENTIMETRE_TO_MILLIMETRE,
        origin[2].get() * CENTIMETRE_TO_MILLIMETRE,
    ))?;
    let direction =
        UnitVector3::normalized(Vector3::new(span[0].get(), span[1].get(), span[2].get()))?;
    Some((point, NonzeroVector3::from(direction)))
}

/// The left-out copies of a circular pattern, counted from zero along the ring.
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
    let mut omitted = Vec::new();
    for pair in pairs {
        if pair[1] != 1 || pair[0] < 2 || pair[0] > count {
            return None;
        }
        omitted.push(pair[0] - 1);
    }
    Some(omitted)
}

pub(super) fn project(
    ctx: &DecodeContext<'_>,
    source: &PmDcPatternFeature,
    index: &ProjectionIndex<'_>,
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
    // The record's control byte states no field layout, and a pattern whose
    // lead list holds operands states no fields of this form.
    if source.control != 0 || !source.properties.references().is_empty() {
        return None;
    }
    let token = source.identity.segment_token.as_str();
    let mut count = None;
    let mut angle = None;
    let mut axis = None;
    let mut collection = None;
    let mut modes = 0;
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
                    if count.replace(*model_value).is_some() {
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
                PmDcFeaturePropertyKind::CircularPatternMode { .. } => modes += 1,
                // Any flag whose meaning is not established may change the
                // construction, so the pattern stays native.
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
        // A tail reference of a kind this decoder does not read.
        return None;
    }
    if modes > 1 {
        return None;
    }
    let count = count?;
    let angle = angle?;
    let (origin, direction) = axis?;
    if count < 2 || angle.get() <= 0.0 || !count_copies_match(source, count) {
        return None;
    }
    let mut seeds = Vec::new();
    let mut distinct = HashSet::new();
    for reference in source.participants.references() {
        let ordinal = reference.record_ordinal()?;
        let seed = history.placement(ordinal)?;
        if !matches!(
            seed.kind,
            history::HistoryNodeKind::Feature | history::HistoryNodeKind::Pattern
        ) || !seed.model_history
            || seed.ordinal >= placement.ordinal
            || !distinct.insert(ordinal)
        {
            return None;
        }
        let mut identity = source.identity.clone();
        identity.record_ordinal = ordinal;
        let id = match history_feature_id(&identity) {
            Ok(id) => id,
            Err(error) => return Some(Err(error)),
        };
        seeds.push(Seed::Feature(id));
    }
    if seeds.is_empty() {
        return None;
    }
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
        step,
        omitted,
    };
    if let Err(error) = super::charge_history_feature(ctx) {
        return Some(Err(error));
    }
    index.note_operation(&source.id(), Operation::Pattern { seeds, law });
    Some(Ok(result))
}

/// The Boolean that slot `slot` names, when it states one.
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

/// One loss per circular pattern that stays native, and one per assumption the
/// projected patterns rest on.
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
