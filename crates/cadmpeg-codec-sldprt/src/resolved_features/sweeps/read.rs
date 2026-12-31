#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::super::is_class_token;
use super::super::selections::component_profile_path_record_at;
use crate::carchive::reader::{SweepTwist, WalkedSweepOptions};
use crate::carchive::rules::feature::sweep_options;
use crate::declaration::declaration_at;
use crate::layout::{
    sweep_component_suffix as suffix, sweep_component_tail as tail,
    sweep_reference_blob_prefix as blob, sweep_reference_blob_trailer as footer,
    sweep_wire_contact as wire, zlb_wrapper_header as zlb,
};
use crate::records::FeatureInputLane;
use cadmpeg_core::decode::{bounded_len, View};
use std::ops::Range;

#[derive(Debug, Clone)]
pub(super) struct Operand {
    pub(super) offset: usize,
    pub(super) source: Option<u32>,
    pub(super) radius_mm: Option<f64>,
    /// `None` where the options do not read.
    pub(super) twist: Option<SweepTwist>,
    pub(super) header_assumed: bool,
}

pub(in crate::resolved_features) fn class_body(
    payload: &[u8],
    offset: usize,
    class: &str,
) -> Option<usize> {
    if View::u16_le_at(payload, offset).is_some_and(is_class_token) {
        return offset.checked_add(std::mem::size_of::<u16>());
    }
    declaration_at(payload, offset)
        .filter(|declaration| declaration.schema == 1 && declaration.name == class)
        .and_then(|declaration| declaration.body())
}

fn component_end(payload: &[u8], source_end: usize) -> Option<usize> {
    let frame = payload.get(source_end..source_end.checked_add(tail::LEN)?)?;
    if frame[tail::LEADING_ZEROS..tail::REFERENCE_SENTINEL] != tail::LEADING_ZEROS_VALUE
        || frame[tail::REFERENCE_SENTINEL..tail::SECOND_ZEROS] != tail::REFERENCE_SENTINEL_VALUE
        || frame[tail::SECOND_ZEROS..tail::UNIT] != tail::SECOND_ZEROS_VALUE
        || View::f64_le_at(frame, tail::UNIT)? != tail::UNIT_VALUE
    {
        return None;
    }
    let mut end = source_end.checked_add(tail::LEN)?;
    match frame[tail::BODY_FLAG] {
        0 => {}
        1 => {
            if payload.get(end.checked_add(blob::FIRST_ZERO)?) != Some(&blob::FIRST_ZERO_VALUE)
                || payload.get(end.checked_add(blob::SECOND_ZERO)?)
                    != Some(&blob::SECOND_ZERO_VALUE)
            {
                return None;
            }
            let outer = View::u32_le_at(payload, end.checked_add(blob::OUTER_LENGTH)?)?;
            let inner = View::u32_le_at(payload, end.checked_add(blob::INNER_LENGTH)?)?;
            let overhead = u32::try_from(zlb::LEN.checked_add(footer::LEN)?).ok()?;
            if outer.checked_sub(5)? != inner || inner < overhead {
                return None;
            }
            let body = end.checked_add(blob::LEN)?;
            let len = bounded_len(u64::from(inner), 1, payload.len().checked_sub(body)?)?;
            let packed = View::u32_le_at(payload, body.checked_add(zlb::ZLIB_MEMBER_SIZE)?)?;
            if payload.get(body..body.checked_add(zlb::MAGIC_VALUE.len())?)? != zlb::MAGIC_VALUE {
                return None;
            }
            if packed.checked_add(overhead)? != inner {
                return None;
            }
            end = body.checked_add(len)?;
        }
        _ => return None,
    }
    let sentinel_end = end.checked_add(suffix::ZEROS)?;
    let sentinel = payload.get(end..sentinel_end)?;
    (sentinel == suffix::SENTINEL_VALUE).then_some(sentinel_end)
}

fn circular_radius(options: WalkedSweepOptions) -> Option<f64> {
    let radius_mm = options.diameter_m? * 500.0;
    (radius_mm.is_finite() && radius_mm > 0.0).then_some(radius_mm)
}

pub(in crate::resolved_features) fn wire_contact_end(payload: &[u8], body: usize) -> Option<usize> {
    if View::u32_le_at(payload, body.checked_add(wire::ZERO)?)? != wire::ZERO_VALUE
        || View::u32_le_at(payload, body.checked_add(wire::ONE)?)? != wire::ONE_VALUE
        || View::i32_le_at(payload, body.checked_add(wire::SENTINEL)?)? != wire::SENTINEL_VALUE
        || View::u16_le_at(payload, body.checked_add(wire::DIMENSION)?)? != wire::DIMENSION_VALUE
    {
        return None;
    }
    for vector in [wire::FIRST_VECTOR, wire::SECOND_VECTOR] {
        for axis in 0_usize..3 {
            let at = body
                .checked_add(vector)?
                .checked_add(axis.checked_mul(8_usize)?)?;
            if !View::f64_le_at(payload, at)?.is_finite() {
                return None;
            }
        }
    }
    body.checked_add(wire::LEN)
}

pub(in crate::resolved_features) fn wire_contact_bodies(
    payload: &[u8],
    object: Range<usize>,
) -> impl Iterator<Item = usize> + '_ {
    let end = object.end.min(payload.len());
    let mut from = object.start.checked_add(wire::SENTINEL);
    std::iter::from_fn(move || loop {
        let start = from?;
        let window = payload.get(start..end)?;
        let hit = start.checked_add(memchr::memmem::find(
            window,
            &wire::SENTINEL_VALUE.to_le_bytes(),
        )?)?;
        from = hit.checked_add(1_usize);
        let body = hit.checked_sub(wire::SENTINEL)?;
        if wire_contact_end(payload, body).is_some_and(|tail| tail <= end) {
            return Some(body);
        }
    })
}

#[derive(Debug, Clone)]
pub(super) enum Read {
    Named(Operand),
    Stored(Operand),
    Ambiguous,
    Incomplete,
    Absent,
}

impl Read {
    pub(super) fn operand(&self) -> Option<&Operand> {
        match self {
            Self::Named(operand) | Self::Stored(operand) => Some(operand),
            Self::Ambiguous | Self::Incomplete | Self::Absent => None,
        }
    }

    pub(super) fn stored_contact(&self) -> bool {
        matches!(self, Self::Stored(_))
    }

    pub(super) fn retains_contact(&self) -> bool {
        matches!(self, Self::Ambiguous | Self::Incomplete)
    }
}

enum Placement {
    Named { offset: usize, prefix: usize },
    Stored { offset: usize, prefix: usize },
    Ambiguous,
    Incomplete,
    Absent,
}

fn path_placement(lane: &FeatureInputLane, object: Range<usize>) -> Placement {
    let Some(payload) = lane.native_payload.get(..object.end) else {
        return Placement::Absent;
    };
    let mut contacts = lane.classes.iter().filter(|class| {
        class.name == "moWireContact_c"
            && usize::try_from(class.offset).is_ok_and(|offset| object.contains(&offset))
    });
    if let Some(contact) = contacts.next() {
        if contacts.next().is_some() {
            return Placement::Ambiguous;
        }
        let Some(body) = usize::try_from(contact.offset)
            .ok()
            .and_then(|offset| class_body(payload, offset, "moWireContact_c"))
        else {
            return Placement::Incomplete;
        };
        return placed(payload, body).map_or(Placement::Incomplete, |(offset, prefix)| {
            Placement::Named { offset, prefix }
        });
    }
    stored_contact(payload, object)
}

fn placed(payload: &[u8], body: usize) -> Option<(usize, usize)> {
    let offset = wire_contact_end(payload, body)?;
    let child = class_body(payload, offset, "moGeneralCurveRef_w")?;
    let prefix = class_body(payload, child, "moCompProfile_c")
        .or_else(|| class_body(payload, child, "moCompReferenceCurve_c"))?;
    Some((offset, prefix))
}

fn stored_contact(payload: &[u8], object: Range<usize>) -> Placement {
    let mut placements = wire_contact_bodies(payload, object)
        .filter_map(|body| placed(payload, body))
        .filter(|(_, prefix)| component_profile_path_record_at(payload, *prefix).is_some());
    match (placements.next(), placements.next()) {
        (Some((offset, prefix)), None) => Placement::Stored { offset, prefix },
        (Some(_), Some(_)) => Placement::Ambiguous,
        (None, _) => Placement::Absent,
    }
}

pub(super) fn path_prefix(lane: &FeatureInputLane, object: Range<usize>) -> Option<usize> {
    match path_placement(lane, object) {
        Placement::Named { prefix, .. } | Placement::Stored { prefix, .. } => Some(prefix),
        Placement::Ambiguous | Placement::Incomplete | Placement::Absent => None,
    }
}

pub(super) fn path(lane: &FeatureInputLane, object: Range<usize>) -> Read {
    let Some(payload) = lane.native_payload.get(..object.end) else {
        return Read::Absent;
    };
    let (stored, offset, prefix) = match path_placement(lane, object) {
        Placement::Named { offset, prefix } => (false, offset, prefix),
        Placement::Stored { offset, prefix } => (true, offset, prefix),
        Placement::Ambiguous => return Read::Ambiguous,
        Placement::Incomplete => return Read::Incomplete,
        Placement::Absent => return Read::Absent,
    };
    let record = component_profile_path_record_at(payload, prefix);
    let options = record
        .and_then(|(_, end, _)| component_end(payload, end))
        .and_then(|offset| sweep_options::at_slice(payload, offset))
        .map(|(_, options)| options);
    let operand = Operand {
        offset,
        source: record.map(|(source, _, _)| source),
        radius_mm: options.and_then(circular_radius),
        twist: options.map(|options| options.twist),
        header_assumed: record.is_some_and(|(_, _, assumed)| assumed),
    };
    if stored {
        Read::Stored(operand)
    } else {
        Read::Named(operand)
    }
}
