//! Ordered loft sections and guide curves of `moBlend_c` records.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use super::component_paths::{component_feature_precedes, is_profile_feature_object};
use super::scalars::FeatureObjectNames;
use super::selections::{
    component_child_prefix_at, component_profile_path_record_at, component_profile_placed_record_at,
};
use super::stream_votes::StreamVotes;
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

#[derive(Debug, Clone, PartialEq)]
struct Operands {
    sections: Vec<u32>,
    guides: Result<Vec<Option<u32>>, &'static str>,
    short_form: bool,
    guide_short_form: bool,
    all_reference: bool,
}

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

fn closed_profile(payload: &[u8], prefix: usize) -> Option<(u32, usize, bool, bool)> {
    let (source, record_end, placement_assumed, header_word) = profile_source(payload, prefix)?;
    let (suffix_start, tail) = section_tail_end(payload, record_end)?;
    let end = suffix_start.checked_add(suffix::LEN)?;
    let closing = payload.get(suffix_start..end)?;
    (closing.get(suffix::SENTINEL..suffix::ZEROS) == Some(suffix::SENTINEL_VALUE.as_slice())
        && closing.get(suffix::ZEROS..) == Some(suffix::ZEROS_VALUE.as_slice()))
    .then_some((
        source,
        end,
        placement_assumed || tail != SectionTail::Long,
        header_word,
    ))
}

fn section_at(payload: &[u8], offset: usize) -> Option<(u32, usize, bool, bool)> {
    let child = class_body(payload, offset, "moGeneralCurveRef_w")?;
    let prefix = class_body(payload, child, "moCompProfile_c")?;
    closed_profile(payload, prefix)
}

fn section_tail_end(payload: &[u8], start: usize) -> Option<(usize, SectionTail)> {
    let long = || {
        let end = start.checked_add(tail::LEN)?;
        let frame = payload.get(start..end)?;
        (frame.get(tail::ZEROS..tail::UNIT) == Some(tail::ZEROS_VALUE.as_slice())
            && View::f64_le_at(frame, tail::UNIT)? == tail::UNIT_VALUE
            && frame.get(tail::BODY_FLAG) == Some(&tail::BODY_FLAG_VALUE))
        .then_some((end, SectionTail::Long))
    };
    let short = || {
        let end = start.checked_add(short_tail::LEN)?;
        let frame = payload.get(start..end)?;
        (frame.get(short_tail::ZEROS..short_tail::UNIT) == Some(short_tail::ZEROS_VALUE.as_slice())
            && View::f64_le_at(frame, short_tail::UNIT)? == short_tail::UNIT_VALUE
            && frame.get(short_tail::BODY_FLAG) == Some(&short_tail::BODY_FLAG_VALUE))
        .then_some((end, SectionTail::Short))
    };
    let reference = || {
        let end = start.checked_add(reference_tail::LEN)?;
        let frame = payload.get(start..end)?;
        (frame.get(reference_tail::LEADING_ZEROS..reference_tail::REFERENCE_SENTINEL)
            == Some(reference_tail::LEADING_ZEROS_VALUE.as_slice())
            && frame.get(reference_tail::REFERENCE_SENTINEL..reference_tail::SECOND_ZEROS)
                == Some(reference_tail::REFERENCE_SENTINEL_VALUE.as_slice())
            && frame.get(reference_tail::SECOND_ZEROS..reference_tail::UNIT)
                == Some(reference_tail::SECOND_ZEROS_VALUE.as_slice())
            && View::f64_le_at(frame, reference_tail::UNIT)? == reference_tail::UNIT_VALUE
            && frame.get(reference_tail::BODY_FLAG) == Some(&reference_tail::BODY_FLAG_VALUE))
        .then_some((end, SectionTail::Reference))
    };
    long().or_else(short).or_else(reference)
}

enum GuideChild {
    EntityGroup,
    Profile { source: u32, short_form: bool },
}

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
            closing.get(suffix::SENTINEL..suffix::ZEROS) == Some(suffix::SENTINEL_VALUE.as_slice())
                && closing.get(suffix::ZEROS..) == Some(suffix::ZEROS_VALUE.as_slice())
        })
}

fn guide_count(payload: &[u8], count: usize) -> Option<(Vec<Option<u32>>, bool)> {
    let declared = usize::from(View::u16_le_at(payload, count)?);
    let mut at = count.checked_add(COUNT)?;
    let mut guides = Vec::new();
    let mut short_form = false;
    for index in 0..declared {
        if index > 0 {
            let next_start = at.checked_add(1)?;
            at = (next_start..payload.len()).find(|&next| guide_at(payload, next).is_some())?;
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
    if declared > 0
        && at.checked_add(1).is_none_or(|next_start| {
            !(next_start..=payload.len()).any(|end| closes_component(payload, end))
        })
    {
        return None;
    }
    Some((guides, short_form))
}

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

fn operands_at(
    scoped: &[u8],
    first: usize,
    next_name: impl Fn(usize) -> usize,
) -> Option<Operands> {
    let payload = scoped.get(..next_name(first).min(scoped.len()))?;
    let count = View::u16_le_at(payload, first.checked_sub(COUNT)?)?;
    if count < MIN_SECTIONS
        || View::u32_le_at(payload, first.checked_sub(SECTION_COUNT)?)? != u32::from(count)
    {
        return None;
    }
    let mut sections = Vec::new();
    let mut short_form = false;
    let mut reference_sections = 0_usize;
    let mut cursor = first;
    for _ in 0..count {
        let (source, next, short, reference) = section_at(payload, cursor)?;
        sections.push(source);
        short_form |= short;
        reference_sections = reference_sections.checked_add(usize::from(reference))?;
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
        guide_short_form: guide_short,
        all_reference: reference_sections == usize::from(count),
    })
}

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
    Absent,
    Reason(&'static str),
}

fn consensus(
    feature: &Feature,
    histories: &[FeatureHistory],
    lanes: &[FeatureInputLane],
    streams: &StreamVotes,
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
    let mut readings = Vec::new();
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
        readings.push((lane, reading));
    }
    let active = readings.iter().find(|(lane, _)| streams.is_active(lane));
    let Some((_, first)) = active.or(readings.first()) else {
        return Err(Unread::Absent);
    };
    let sections = readings
        .iter()
        .map(|(lane, reading)| (*lane, reading.as_ref().ok().map(|r| &r.sections)))
        .collect::<Vec<_>>();
    let Some(sections) = streams
        .decided(&sections)
        .map(|sections| (*sections).clone())
    else {
        let disagree = "its configurations do not agree on its section records";
        return Err(Unread::Reason(
            first.as_ref().err().copied().unwrap_or(disagree),
        ));
    };
    let guides = readings
        .iter()
        .map(|(lane, reading)| (*lane, reading.as_ref().ok().map(|r| &r.guides)));
    let guides = streams.stored(guides).cloned().unwrap_or(Err(
        "its configurations do not agree on its guide-curve records",
    ));
    let read = || {
        readings
            .iter()
            .filter_map(|(_, reading)| reading.as_ref().ok())
    };
    Ok(Operands {
        sections,
        guides,
        short_form: read().any(|reading| reading.short_form),
        guide_short_form: read().any(|reading| reading.guide_short_form),
        all_reference: read().all(|reading| reading.all_reference),
    })
}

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

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LoftOperands {
    pub(crate) sections: Result<Vec<Result<String, String>>, String>,
    pub(crate) guides: Result<Vec<Option<Result<String, String>>>, &'static str>,
    /// Whether a section or a guide has an assumed source form.
    pub(crate) short_form: bool,
    /// Whether a guide has an assumed source form.
    pub(crate) guide_short_form: bool,
}

const SURFACE_SECTION_FORM: &str = "its sections do not use the header-word source placement";

fn unread(reason: &'static str) -> LoftOperands {
    LoftOperands {
        sections: Err(reason.to_owned()),
        guides: Err(reason),
        short_form: false,
        guide_short_form: false,
    }
}

pub(crate) fn operands(
    record: &Feature,
    histories: &[FeatureHistory],
    lanes: &[FeatureInputLane],
    streams: &StreamVotes,
) -> Option<LoftOperands> {
    if !is_loft(record) {
        return None;
    }
    let surface = class_kind(record) == NativeClassKind::SurfaceLoft;
    let operands = match consensus(record, histories, lanes, streams) {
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
        guide_short_form: operands.guide_short_form,
    })
}

#[cfg(test)]
pub(crate) mod tests;
