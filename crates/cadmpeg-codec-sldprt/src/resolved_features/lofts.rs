//! Ordered loft sections and guide curves of `moBlend_c` records.

use super::component_paths::{component_feature_precedes, is_profile_feature_object};
use super::scalars::FeatureObjectNames;
use super::selections::{
    component_child_prefix_at, component_profile_path_record_at, component_profile_placed_record_at,
};
use super::sweeps::read::{class_body, wire_contact_end};
use crate::classification::{native_object_class, NativeClassKind};
use crate::layout::{
    component_profile_source_placements as placement,
    loft_section_reference_tail as reference_tail, loft_section_short_tail as short_tail,
    loft_section_tail as tail, sweep_component_suffix as suffix,
};
use crate::records::{Feature, FeatureHistory, FeatureInputLane, ObjectId};
use cadmpeg_core::decode::View;
use std::collections::HashSet;

const COUNT: usize = std::mem::size_of::<u16>();
const SECTION_COUNT: usize = std::mem::size_of::<u32>() + COUNT;
pub(crate) const MIN_SECTIONS: u16 = 2;

/// The section and guide operands of one loft record.
#[derive(Debug, Clone, PartialEq)]
struct Operands {
    /// Section source IDs in stored order.
    sections: Vec<u32>,
    /// Each guide curve. `None` is an entity-group child. `Some` is the source
    /// ID of a component-profile child. `Err` is why the guide records do not read.
    guides: Result<Vec<Option<u32>>, &'static str>,
    /// Whether a section or a guide reads through a component-source form no
    /// stored surface confirms.
    short_form: bool,
    /// Whether every section uses the header-word source placement.
    all_reference: bool,
}

/// Which loft section tail follows a component source record.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SectionTail {
    /// Twenty zero bytes, a unit f64, and a body flag of `0`.
    Long,
    /// Eight zero bytes, a unit f64, and a body flag of `0`.
    Short,
    /// Twelve zero bytes, a four-byte `ff` sentinel, eight zero bytes, a unit
    /// f64, and a body flag of `0`.
    Reference,
}

/// The source a component-profile child names: its id, the offset after the
/// source record, whether the placement is unconfirmed, and whether the
/// source follows the header word at prefix +81.
fn profile_source(payload: &[u8], prefix: usize) -> Option<(u32, usize, bool, bool)> {
    if let Some((source, end, at)) = component_profile_placed_record_at(payload, prefix) {
        return Some((source, end, at == placement::SHORT_SOURCE, false));
    }
    let (source, end, header_word) = component_profile_path_record_at(payload, prefix)?;
    Some((source, end, header_word, header_word))
}

/// A closed component profile: the source id, the offset after the suffix,
/// whether the form is unconfirmed, and whether it is the header-word form.
fn closed_profile(payload: &[u8], prefix: usize) -> Option<(u32, usize, bool, bool)> {
    let (source, record_end, placement_assumed, header_word) = profile_source(payload, prefix)?;
    let (suffix_start, tail) = section_tail_end(payload, record_end)?;
    let end = suffix_start.checked_add(suffix::LEN)?;
    let closing = payload.get(suffix_start..end)?;
    (closing[suffix::SENTINEL..suffix::ZEROS] == suffix::SENTINEL_VALUE
        && closing[suffix::ZEROS..] == suffix::ZEROS_VALUE)
        .then_some((
            source,
            end,
            placement_assumed || tail != SectionTail::Long,
            header_word,
        ))
}

/// A `moGeneralCurveRef_w` that holds a `moCompProfile_c`: the referenced
/// source ID, the offset after the operand, whether the operand reads through
/// an unconfirmed component-source form, and whether that form is the
/// header-word placement with the component-reference tail.
fn section_at(payload: &[u8], offset: usize) -> Option<(u32, usize, bool, bool)> {
    let child = class_body(payload, offset, "moGeneralCurveRef_w")?;
    let prefix = class_body(payload, child, "moCompProfile_c")?;
    closed_profile(payload, prefix)
}

/// The end of the loft section tail at `start`, and which tail is stored there.
fn section_tail_end(payload: &[u8], start: usize) -> Option<(usize, SectionTail)> {
    let long = || {
        let frame = payload.get(start..start.checked_add(tail::LEN)?)?;
        (frame[tail::ZEROS..tail::UNIT] == tail::ZEROS_VALUE
            && View::f64_le_at(frame, tail::UNIT)? == tail::UNIT_VALUE
            && frame[tail::BODY_FLAG] == tail::BODY_FLAG_VALUE)
            .then_some((start + tail::LEN, SectionTail::Long))
    };
    let short = || {
        let frame = payload.get(start..start.checked_add(short_tail::LEN)?)?;
        (frame[short_tail::ZEROS..short_tail::UNIT] == short_tail::ZEROS_VALUE
            && View::f64_le_at(frame, short_tail::UNIT)? == short_tail::UNIT_VALUE
            && frame[short_tail::BODY_FLAG] == short_tail::BODY_FLAG_VALUE)
            .then_some((start + short_tail::LEN, SectionTail::Short))
    };
    let reference = || {
        let frame = payload.get(start..start.checked_add(reference_tail::LEN)?)?;
        (frame[reference_tail::LEADING_ZEROS..reference_tail::REFERENCE_SENTINEL]
            == reference_tail::LEADING_ZEROS_VALUE
            && frame[reference_tail::REFERENCE_SENTINEL..reference_tail::SECOND_ZEROS]
                == reference_tail::REFERENCE_SENTINEL_VALUE
            && frame[reference_tail::SECOND_ZEROS..reference_tail::UNIT]
                == reference_tail::SECOND_ZEROS_VALUE
            && View::f64_le_at(frame, reference_tail::UNIT)? == reference_tail::UNIT_VALUE
            && frame[reference_tail::BODY_FLAG] == reference_tail::BODY_FLAG_VALUE)
            .then_some((start + reference_tail::LEN, SectionTail::Reference))
    };
    long().or_else(short).or_else(reference)
}

/// The child of one guide curve.
enum GuideChild {
    /// A `moCompEntGroup_c` child with no component source record.
    EntityGroup,
    /// A `moCompProfile_c` child, the source it names, and whether that child
    /// reads through an unconfirmed component-source form.
    Profile { source: u32, short_form: bool },
}

/// A guide curve at `offset`. [`GuideChild::EntityGroup`] is a
/// `moCompEntGroup_c` child with the ten-byte child prefix and no section
/// source record. [`GuideChild::Profile`] is a `moCompProfile_c` child with
/// that prefix, one complete source record, a section tail and the
/// component-reference suffix. A high-bit class token matches any class name,
/// so the entity-group form is tried first.
fn guide_at(payload: &[u8], offset: usize) -> Option<GuideChild> {
    let body = class_body(payload, offset, "moWireContact_c")?;
    let reference = wire_contact_end(payload, body)?;
    let child = class_body(payload, reference, "moGeneralCurveRef_w")?;
    if let Some(prefix) = class_body(payload, child, "moCompEntGroup_c") {
        if component_child_prefix_at(payload, prefix) && profile_source(payload, prefix).is_none() {
            return Some(GuideChild::EntityGroup);
        }
    }
    let prefix = class_body(payload, child, "moCompProfile_c")?;
    if !component_child_prefix_at(payload, prefix) {
        return None;
    }
    let (source, _, short_form, _) = closed_profile(payload, prefix)?;
    Some(GuideChild::Profile { source, short_form })
}

fn closes_component(payload: &[u8], end: usize) -> bool {
    end.checked_sub(suffix::LEN)
        .and_then(|start| payload.get(start..end))
        .is_some_and(|closing| {
            closing[suffix::SENTINEL..suffix::ZEROS] == suffix::SENTINEL_VALUE
                && closing[suffix::ZEROS..] == suffix::ZEROS_VALUE
        })
}

/// The guide-curve count at `count`, when its guide curves follow it
/// consecutively: the first immediately, each other immediately after the
/// component-reference suffix that closes the one before it, and a suffix
/// after the start of the last.
fn guide_count(payload: &[u8], count: usize) -> Option<(Vec<Option<u32>>, bool)> {
    let declared = usize::from(View::u16_le_at(payload, count)?);
    let mut at = count.checked_add(COUNT)?;
    let mut guides = Vec::with_capacity(declared);
    let mut short_form = false;
    for index in 0..declared {
        if index > 0 {
            at = (at + 1..payload.len()).find(|&next| guide_at(payload, next).is_some())?;
            if !closes_component(payload, at) {
                return None;
            }
        } else if guide_at(payload, at).is_none() {
            return None;
        }
        match guide_at(payload, at)? {
            GuideChild::EntityGroup => guides.push(None),
            GuideChild::Profile {
                source,
                short_form: short,
            } => {
                short_form |= short;
                guides.push(Some(source));
            }
        }
    }
    if declared > 0 && !(at + 1..=payload.len()).any(|end| closes_component(payload, end)) {
        return None;
    }
    Some((guides, short_form))
}

/// Whether a non-zero u32 and a u16 of the same value end at `at`.
fn counts_before(payload: &[u8], at: usize) -> bool {
    let (Some(wide), Some(count)) = (
        at.checked_sub(SECTION_COUNT)
            .and_then(|start| View::u32_le_at(payload, start)),
        at.checked_sub(COUNT)
            .and_then(|start| View::u16_le_at(payload, start)),
    ) else {
        return false;
    };
    count != 0 && wide == u32::from(count)
}

/// The operands of the loft whose name record is at `start`: those that
/// begin at the first section-shaped operand before `bound` that two equal
/// section counts precede. The object ends at the first name record after
/// that operand, `next_name`.
fn read_operands(
    payload: &[u8],
    start: usize,
    bound: usize,
    next_name: impl Fn(usize) -> usize,
) -> Option<Operands> {
    let scoped = payload.get(..bound.min(payload.len()))?;
    let first = (start.checked_add(SECTION_COUNT)?..scoped.len())
        .find(|&at| counts_before(scoped, at) && section_at(scoped, at).is_some())?;
    operands_at(scoped, first, next_name)
}

/// The operands whose first section operand is at `first`.
fn operands_at(
    scoped: &[u8],
    first: usize,
    next_name: impl Fn(usize) -> usize,
) -> Option<Operands> {
    let payload = scoped.get(..next_name(first).min(scoped.len()))?;
    let count = View::u16_le_at(payload, first - COUNT)?;
    if count < MIN_SECTIONS || View::u32_le_at(payload, first - SECTION_COUNT)? != u32::from(count)
    {
        return None;
    }
    let mut sections = Vec::new();
    let mut short_form = false;
    let mut reference_sections = 0;
    let mut cursor = first;
    for _ in 0..count {
        let (source, next, short, reference) = section_at(payload, cursor)?;
        sections.push(source);
        short_form |= short;
        reference_sections += usize::from(reference);
        cursor = next;
    }
    let (guides, guide_short) = guide_count(payload, cursor).map_or(
        (Err("its guide-curve records are unreadable"), false),
        |(guides, short)| (Ok(guides), short),
    );
    Some(Operands {
        sections,
        guides,
        short_form: short_form || guide_short,
        all_reference: reference_sections == usize::from(count),
    })
}

/// The first name record after `offset` whose object `ends` selects.
fn next_name(lane: &FeatureInputLane, offset: usize, ends: impl Fn(Option<u32>) -> bool) -> usize {
    lane.names
        .iter()
        .filter(|name| ends(name.object_id.and_then(ObjectId::value)))
        .filter_map(|name| usize::try_from(name.offset).ok())
        .filter(|at| *at > offset)
        .min()
        .unwrap_or(lane.native_payload.len())
}

enum Unread {
    /// No lane holds the loft record.
    Absent,
    /// Why the loft keeps no sections.
    Reason(&'static str),
}

/// The operands every lane that holds `feature` agrees on. Lanes that agree
/// on the sections and differ on the guide curves give the sections.
fn consensus(
    feature: &Feature,
    histories: &[FeatureHistory],
    lanes: &[FeatureInputLane],
) -> Result<Operands, Unread> {
    let Some(source) = feature.source_value() else {
        return Err(Unread::Reason("it has no object identifier"));
    };
    let held = histories
        .iter()
        .flat_map(|history| &history.features)
        .filter(|candidate| candidate.parent == feature.parent)
        .filter(|candidate| is_profile_feature_object(candidate))
        .filter_map(Feature::source_value)
        .filter(|id| *id < source)
        .collect::<HashSet<_>>();
    let mut votes = Vec::new();
    for lane in lanes {
        let names = FeatureObjectNames::new(&lane.names);
        if !names.has_candidate(feature) {
            continue;
        }
        let reading = match names.of(feature) {
            Some(name)
                if name
                    .object_id
                    .and_then(ObjectId::value)
                    .is_some_and(|id| id != source) =>
            {
                Err("its name record names another object")
            }
            name => name
                .and_then(|name| usize::try_from(name.offset).ok())
                .and_then(|start| {
                    let bound = next_name(lane, start, |id| {
                        id.is_none_or(|id| id > source || !held.contains(&id))
                    });
                    read_operands(&lane.native_payload, start, bound, |first| {
                        next_name(lane, first, |_| true)
                    })
                })
                .ok_or("its section records are unreadable"),
        };
        votes.push(reading);
    }
    let Some(first) = votes.first() else {
        return Err(Unread::Absent);
    };
    let first = first.clone().map_err(Unread::Reason)?;
    if !votes.iter().all(|reading| {
        reading
            .as_ref()
            .is_ok_and(|reading| reading.sections == first.sections)
    }) {
        return Err(Unread::Reason(
            "its configurations do not agree on its section records",
        ));
    }
    let guides = if votes
        .iter()
        .flatten()
        .all(|reading| reading.guides == first.guides)
    {
        first.guides
    } else {
        Err("its configurations do not agree on its guide-curve records")
    };
    Ok(Operands {
        sections: first.sections,
        guides,
        short_form: votes.iter().flatten().any(|reading| reading.short_form),
        all_reference: votes.iter().flatten().all(|reading| reading.all_reference),
    })
}

/// The record of the sketch that the section with source ID `source` names.
fn section_producer(
    source: u32,
    consumer: &Feature,
    histories: &[FeatureHistory],
) -> Result<String, String> {
    let mut matches = histories
        .iter()
        .flat_map(|history| &history.features)
        .filter(|feature| {
            feature.source_value() == Some(source) && feature.parent == consumer.parent
        });
    let Some(producer) = matches.next() else {
        return Err(format!("section {source} names no feature of its history"));
    };
    if matches.next().is_some() {
        return Err(format!("section {source} names several features"));
    }
    if !is_profile_feature_object(producer) {
        return Err(format!("section {source} names no sketch"));
    }
    if !component_feature_precedes(producer.into(), consumer.into()) {
        return Err(format!("section {source} names a later feature"));
    }
    Ok(producer.id.clone())
}

fn class_kind(feature: &Feature) -> NativeClassKind {
    native_object_class(feature.input_class.as_deref().unwrap_or_default())
}

fn is_loft(feature: &Feature) -> bool {
    matches!(
        class_kind(feature),
        NativeClassKind::Loft | NativeClassKind::SurfaceLoft
    )
}

/// The operands of a loft that its lanes store.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LoftOperands {
    /// For each section in stored order, the record of its sketch or why it
    /// names none; or why the section records do not read.
    pub(crate) sections: Result<Vec<Result<String, String>>, String>,
    /// Each guide curve in stored order. `None` is an entity-group child whose
    /// curves stay unread. `Some` is the sketch a component-profile child
    /// names, or why that source names none.
    pub(crate) guides: Result<Vec<Option<Result<String, String>>>, &'static str>,
    /// Whether a section or a guide reads through a component-source form no
    /// stored surface confirms.
    pub(crate) short_form: bool,
}

/// Why a surface loft keeps its sections unread: its section list holds a
/// section that does not use the header-word source placement.
const SURFACE_SECTION_FORM: &str = "its sections do not use the header-word source placement";

/// Loft operands whose sections and guides stay unread for `reason`.
fn unread(reason: &'static str) -> LoftOperands {
    LoftOperands {
        sections: Err(reason.to_owned()),
        guides: Err(reason),
        short_form: false,
    }
}

/// The operands of the loft `record` that every lane that holds it stores.
pub(crate) fn operands(
    record: &Feature,
    histories: &[FeatureHistory],
    lanes: &[FeatureInputLane],
) -> Option<LoftOperands> {
    if !is_loft(record) {
        return None;
    }
    let surface = class_kind(record) == NativeClassKind::SurfaceLoft;
    let operands = match consensus(record, histories, lanes) {
        Ok(operands) => operands,
        Err(Unread::Absent) => return None,
        Err(Unread::Reason(reason)) => return Some(unread(reason)),
    };
    if surface && !operands.all_reference {
        return Some(unread(SURFACE_SECTION_FORM));
    }
    let sections = operands
        .sections
        .iter()
        .map(|section| section_producer(*section, record, histories))
        .collect();
    let guides = operands.guides.map(|guides| {
        guides
            .into_iter()
            .map(|source| source.map(|source| section_producer(source, record, histories)))
            .collect()
    });
    Some(LoftOperands {
        sections: Ok(sections),
        guides,
        short_form: operands.short_form,
    })
}

#[cfg(test)]
pub(crate) mod tests;
