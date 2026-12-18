use super::super::is_class_token;
use super::super::selections::component_profile_path_record_at;
use crate::layout::{
    mfc_new_class_header as class_head, sweep_component_suffix as suffix,
    sweep_component_tail as tail, sweep_options as options, sweep_reference_blob_prefix as blob,
    sweep_reference_blob_trailer as footer, sweep_wire_contact as wire, zlb_wrapper_header as zlb,
};
use crate::records::FeatureInputLane;
use cadmpeg_core::decode::{bounded_len, View};

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Operand {
    pub(super) offset: usize,
    pub(super) source: Option<u32>,
    pub(super) radius_mm: Option<f64>,
    pub(super) header_assumed: bool,
}

pub(in crate::resolved_features) fn class_body(
    payload: &[u8],
    offset: usize,
    class: &str,
) -> Option<usize> {
    let token = View::u16_le_at(payload, offset + class_head::TAG)?;
    if is_class_token(token) {
        return offset.checked_add(std::mem::size_of::<u16>());
    }
    if token != u16::MAX || View::u16_le_at(payload, offset + class_head::SCHEMA)? != 1 {
        return None;
    }
    let count = View::u16_le_at(payload, offset + class_head::NAME_LENGTH)?;
    let start = offset.checked_add(class_head::LEN)?;
    let len = bounded_len(u64::from(count), 1, payload.len().checked_sub(start)?)?;
    let end = start.checked_add(len)?;
    (payload.get(start..end)? == class.as_bytes()).then_some(end)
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
            if payload.get(end + blob::FIRST_ZERO) != Some(&blob::FIRST_ZERO_VALUE)
                || payload.get(end + blob::SECOND_ZERO) != Some(&blob::SECOND_ZERO_VALUE)
            {
                return None;
            }
            let outer = View::u32_le_at(payload, end + blob::OUTER_LENGTH)?;
            let inner = View::u32_le_at(payload, end + blob::INNER_LENGTH)?;
            let overhead = u32::try_from(zlb::LEN + footer::LEN).ok()?;
            if outer.checked_sub(5)? != inner || inner < overhead {
                return None;
            }
            let body = end.checked_add(blob::LEN)?;
            let len = bounded_len(u64::from(inner), 1, payload.len().checked_sub(body)?)?;
            let packed = View::u32_le_at(payload, body + zlb::ZLIB_MEMBER_SIZE)?;
            if payload.get(body..body + zlb::MAGIC_VALUE.len())? != zlb::MAGIC_VALUE {
                return None;
            }
            if packed.checked_add(overhead)? != inner {
                return None;
            }
            end = body.checked_add(len)?;
        }
        _ => return None,
    }
    let frame = payload.get(end..end.checked_add(suffix::LEN)?)?;
    (frame[suffix::SENTINEL..suffix::ZEROS] == suffix::SENTINEL_VALUE
        && frame[suffix::ZEROS..] == suffix::ZEROS_VALUE)
        .then_some(end + suffix::LEN)
}

fn circular_radius(payload: &[u8], offset: usize) -> Option<f64> {
    let frame = payload.get(offset..offset.checked_add(options::LEN)?)?;
    if View::u16_le_at(frame, options::CIRCULAR_SECTION)? != 1
        || View::u16_le_at(frame, options::SECTION_WORD)? != options::SECTION_WORD_VALUE
    {
        return None;
    }
    let diameter_m = View::f64_le_at(frame, options::DIAMETER)?;
    let radius_mm = diameter_m * 500.0;
    (radius_mm.is_finite() && radius_mm > 0.0).then_some(radius_mm)
}

/// The end of the `moWireContact_c` body that starts at `body`.
pub(in crate::resolved_features) fn wire_contact_end(payload: &[u8], body: usize) -> Option<usize> {
    if View::u32_le_at(payload, body + wire::ZERO)? != wire::ZERO_VALUE
        || View::u32_le_at(payload, body + wire::ONE)? != wire::ONE_VALUE
        || View::i32_le_at(payload, body + wire::SENTINEL)? != wire::SENTINEL_VALUE
        || View::u16_le_at(payload, body + wire::DIMENSION)? != wire::DIMENSION_VALUE
    {
        return None;
    }
    for vector in [wire::FIRST_VECTOR, wire::SECOND_VECTOR] {
        for axis in 0..3 {
            if !View::f64_le_at(payload, body + vector + axis * 8)?.is_finite() {
                return None;
            }
        }
    }
    body.checked_add(wire::LEN)
}

/// The first `moWireContact_c` body in `start..end`.
///
/// The cross-section reference lies before this body and the path reference
/// after it.
pub(in crate::resolved_features) fn first_wire_contact_body(
    payload: &[u8],
    start: usize,
    end: usize,
) -> Option<usize> {
    let last = end.checked_sub(wire::LEN)?;
    let marker = wire::SENTINEL_VALUE.to_le_bytes();
    let region_end = last
        .checked_add(wire::SENTINEL)?
        .checked_add(marker.len())?
        .min(payload.len());
    let region = payload.get(start..region_end)?;
    let mut from = 0;
    while let Some(offset) = region
        .get(from..)
        .and_then(|rest| rest.windows(marker.len()).position(|bytes| bytes == marker))
    {
        let Some(hit) = from.checked_add(offset) else {
            break;
        };
        let Some(next) = hit.checked_add(1) else {
            break;
        };
        from = next;
        let body = hit
            .checked_sub(wire::SENTINEL)
            .and_then(|body| start.checked_add(body));
        let Some(body) = body else {
            continue;
        };
        if body <= last && wire_contact_end(payload, body).is_some() {
            return Some(body);
        }
    }
    None
}

/// What an object's bytes state about its sweep path.
#[derive(Debug, Clone)]
pub(super) enum Read {
    /// The object names its wire contact by class, and the contact places the
    /// path.
    Named(Operand),
    /// The object names no class for its wire contact, and its one stored body
    /// places the path.
    Stored(Operand),
    /// Stored wire contacts do not state which one is the path.
    Ambiguous,
    /// A class-named wire contact has an incomplete child record.
    Incomplete,
    /// The object stores no wire contact.
    Absent,
}

impl Read {
    /// The operand this reading places, when it places one.
    pub(super) fn operand(&self) -> Option<&Operand> {
        match self {
            Self::Named(operand) | Self::Stored(operand) => Some(operand),
            Self::Ambiguous | Self::Incomplete | Self::Absent => None,
        }
    }

    /// Whether two readings state the same operand, by whichever route.
    pub(super) fn agrees(&self, other: &Self) -> bool {
        self.operand() == other.operand()
    }

    /// Whether the path comes from a body the object stores without a class
    /// name for it.
    pub(super) fn stored_contact(&self) -> bool {
        matches!(self, Self::Stored(_))
    }

    /// Whether the object stores a wire contact that states no unique path.
    pub(super) fn retains_contact(&self) -> bool {
        matches!(self, Self::Ambiguous | Self::Incomplete)
    }
}

/// How the wire contacts of an object place its sweep path.
enum Placement {
    /// A class-named wire contact places the path.
    Named { offset: usize, prefix: usize },
    /// The one stored wire-contact body that carries the reference, the child
    /// and a complete source record places the path.
    Stored { offset: usize, prefix: usize },
    /// Stored wire contacts do not state which one is the path.
    Ambiguous,
    /// A class-named wire contact has an incomplete child record.
    Incomplete,
    /// The object stores no wire contact.
    Absent,
}

/// The wire-contact end and the component-profile or reference-curve prefix
/// of the one wire contact in `start..end`.
fn path_placement(lane: &FeatureInputLane, start: usize, end: usize) -> Placement {
    let Some(payload) = lane.native_payload.get(..end) else {
        return Placement::Absent;
    };
    let mut contacts = lane.classes.iter().filter(|class| {
        class.name == "moWireContact_c"
            && usize::try_from(class.offset).is_ok_and(|offset| (start..end).contains(&offset))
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
    stored_contact(payload, start, end)
}

/// The wire-contact end and child prefix of the body at `body`.
fn placed(payload: &[u8], body: usize) -> Option<(usize, usize)> {
    let offset = wire_contact_end(payload, body)?;
    let child = class_body(payload, offset, "moGeneralCurveRef_w")?;
    let prefix = class_body(payload, child, "moCompProfile_c")
        .or_else(|| class_body(payload, child, "moCompReferenceCurve_c"))?;
    Some((offset, prefix))
}

/// The wire-contact end and child prefix of the one body in `start..end` whose
/// reference, child and complete source record follow it, for an object that
/// stores no class name for its contact.
fn stored_contact(payload: &[u8], start: usize, end: usize) -> Placement {
    let Some(last) = end.checked_sub(wire::LEN) else {
        return Placement::Absent;
    };
    let marker = wire::SENTINEL_VALUE.to_le_bytes();
    let region_end = last
        .checked_add(wire::SENTINEL)
        .and_then(|value| value.checked_add(marker.len()));
    let Some(region) = region_end.and_then(|region_end| payload.get(start..region_end)) else {
        return Placement::Absent;
    };
    let mut found = None;
    let mut from = 0;
    while let Some(offset) = region
        .get(from..)
        .and_then(|rest| rest.windows(marker.len()).position(|bytes| bytes == marker))
    {
        let Some(hit) = from.checked_add(offset) else {
            break;
        };
        let Some(next) = hit.checked_add(1) else {
            break;
        };
        from = next;
        let body = hit
            .checked_sub(wire::SENTINEL)
            .and_then(|body| start.checked_add(body));
        let Some(body) = body else {
            continue;
        };
        if body > last {
            continue;
        }
        let Some(placement) = placed(payload, body) else {
            continue;
        };
        if component_profile_path_record_at(payload, placement.1).is_none() {
            continue;
        }
        if found.is_some() {
            return Placement::Ambiguous;
        }
        found = Some(placement);
    }
    found.map_or(Placement::Absent, |(offset, prefix)| Placement::Stored {
        offset,
        prefix,
    })
}

/// The component-profile or reference-curve prefix of the wire contact in
/// `start..end`.
pub(super) fn path_prefix(lane: &FeatureInputLane, start: usize, end: usize) -> Option<usize> {
    match path_placement(lane, start, end) {
        Placement::Named { prefix, .. } | Placement::Stored { prefix, .. } => Some(prefix),
        Placement::Ambiguous | Placement::Incomplete | Placement::Absent => None,
    }
}

/// The path operand that the wire contacts in `start..end` state.
pub(super) fn path(lane: &FeatureInputLane, start: usize, end: usize) -> Read {
    let Some(payload) = lane.native_payload.get(..end) else {
        return Read::Absent;
    };
    let (stored, offset, prefix) = match path_placement(lane, start, end) {
        Placement::Named { offset, prefix } => (false, offset, prefix),
        Placement::Stored { offset, prefix } => (true, offset, prefix),
        Placement::Ambiguous => return Read::Ambiguous,
        Placement::Incomplete => return Read::Incomplete,
        Placement::Absent => return Read::Absent,
    };
    let record = component_profile_path_record_at(payload, prefix);
    let radius_mm = record
        .and_then(|(_, end, _)| component_end(payload, end))
        .and_then(|options| circular_radius(payload, options));
    let operand = Operand {
        offset,
        source: record.map(|(source, _, _)| source),
        radius_mm,
        header_assumed: record.is_some_and(|(_, _, assumed)| assumed),
    };
    if stored {
        Read::Stored(operand)
    } else {
        Read::Named(operand)
    }
}

#[cfg(test)]
mod tests;
