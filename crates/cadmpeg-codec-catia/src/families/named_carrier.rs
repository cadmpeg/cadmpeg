// SPDX-License-Identifier: Apache-2.0
//! Planes, lines, and points that a record outside the B-rep names by record
//! identity or allocation address (`docs/formats/catia.md` §3.7.8).

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::View;
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::units::{FinitePoint3, OrthonormalFrame3, UnitVector3};

use crate::families::consolidated::allocation::AllocationJournal;
use crate::families::e5::records::stored_plane_axes;
use crate::families::freeform::standard_carriers::decode_masked_plane;
use crate::layout::b5_line_profile as b5_line;
use crate::layout::b5_plane_payload as b5_plane;
use crate::wire::bytes::{f64_le, f64_point, f64_vector};
use crate::wire::records::{consolidated_records_in_sources, ConsolidatedFamily, SourceExtent};

/// The opening byte of an E5 or B5 carrier payload.
const FRAMED_LEAD: u8 = 0x80;
/// The low bits of the kind byte of an E5 or B5 record.
const RECORD_KIND: u8 = 0x03;

/// One carrier in the coordinates of the component that owns it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum NamedCarrier {
    /// The normal is the cross product of the stored axes.
    Plane(PlaneSurface),
    Line {
        origin: FinitePoint3,
        direction: UnitVector3,
    },
    Point(FinitePoint3),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CarrierClass {
    Plane,
    Line,
    Point,
}

impl CarrierClass {
    fn e5(class: u8) -> Option<Self> {
        match class {
            0xc8 => Some(Self::Plane),
            0x64 => Some(Self::Line),
            _ => None,
        }
    }

    fn b(class: u8) -> Option<Self> {
        match class {
            0x27 => Some(Self::Plane),
            0x0e => Some(Self::Line),
            0x02 => Some(Self::Point),
            _ => None,
        }
    }

    /// The carrier of an E5 or B5 payload.
    pub(super) fn framed(self, payload: &[u8]) -> Option<NamedCarrier> {
        let (lead, body) = payload.split_first()?;
        (*lead == FRAMED_LEAD).then_some(())?;
        match self {
            Self::Plane => {
                let (u_axis, v_axis) = stored_plane_axes(payload)?;
                Some(NamedCarrier::Plane(PlaneSurface::new(
                    f64_point(payload, b5_plane::ORIGIN)?,
                    OrthonormalFrame3::completing(u_axis, v_axis)?,
                )))
            }
            Self::Line => line(body),
            Self::Point => point(body),
        }
    }

    /// The carrier of a consolidated B-family payload.
    pub(super) fn consolidated(self, payload: &[u8]) -> Option<NamedCarrier> {
        match self {
            Self::Plane => decode_masked_plane(payload).map(NamedCarrier::Plane),
            Self::Line => line(payload),
            Self::Point => point(payload),
        }
    }
}

/// The carriers among `names` that `segment` stores. Two records of one name
/// that store different carriers name none. A name is an allocation address
/// only when no framed record has it as its identity.
pub(crate) fn named_carriers(
    data: &[u8],
    segment: &SourceExtent,
    names: &HashSet<u32>,
) -> HashMap<u32, NamedCarrier> {
    let mut found = HashMap::<u32, Option<NamedCarrier>>::new();
    if let Some(bytes) = data.get(segment.range()) {
        for at in memchr::memchr2_iter(0xe5, 0xb5, bytes) {
            if let Some((name, carrier)) = framed_carrier(bytes, at, names) {
                admit(&mut found, name, carrier);
            }
        }
    }
    let unframed: HashSet<u32> = names
        .iter()
        .copied()
        .filter(|name| !found.contains_key(name))
        .collect();
    if !unframed.is_empty() {
        for (name, carrier) in consolidated_carriers(data, segment, &unframed) {
            admit(&mut found, name, carrier);
        }
    }
    found
        .into_iter()
        .filter_map(|(name, carrier)| Some((name, carrier?)))
        .collect()
}

fn admit(found: &mut HashMap<u32, Option<NamedCarrier>>, name: u32, carrier: NamedCarrier) {
    found
        .entry(name)
        .and_modify(|stored| *stored = stored.filter(|stored| *stored == carrier))
        .or_insert(Some(carrier));
}

/// The carrier of the E5 or B5 record at `at` when `names` holds its identity.
fn framed_carrier(bytes: &[u8], at: usize, names: &HashSet<u32>) -> Option<(u32, NamedCarrier)> {
    let mut record = View::over_retained(bytes.get(at..)?);
    let (class, length, name) = if record.u8()? == 0xe5 {
        (record.u8()? == 0x0d).then_some(())?;
        let kind = record.u8()?;
        (kind & 0x0f == RECORD_KIND).then_some(())?;
        let class = CarrierClass::e5(record.u8()?)?;
        record.skip(1)?;
        let length = record.u16_le()?;
        (record.u16_le()? == 0).then_some(())?;
        (class, usize::from(length), record.u32_le()?)
    } else {
        let kind = record.u8()?;
        (kind & 0x0f == RECORD_KIND).then_some(())?;
        let class = CarrierClass::b(record.u8()?)?;
        (class, usize::from(record.u8()?), record.u32_le()?)
    };
    names.contains(&name).then_some(())?;
    Some((name, class.framed(record.take(length)?)?))
}

/// The carriers of the consolidated records of `segment` by their absolute
/// allocation address (§3.1).
fn consolidated_carriers(
    data: &[u8],
    segment: &SourceExtent,
    names: &HashSet<u32>,
) -> Vec<(u32, NamedCarrier)> {
    let sources = [vec![segment.clone()]];
    let Ok(records) = consolidated_records_in_sources(data, &sources) else {
        return Vec::new();
    };
    let journal = AllocationJournal::with_sources(data, &sources, &records);
    let mut carriers = Vec::new();
    for (index, record) in records.iter().enumerate() {
        let carrier = (record.family() == ConsolidatedFamily::B)
            .then(|| CarrierClass::b(record.class()))
            .flatten()
            .and_then(|class| {
                let name = u32::try_from(journal.absolute_address(index)?).ok()?;
                names.contains(&name).then_some(())?;
                let payload = record.payload_bytes(data, &sources)?;
                Some((name, class.consolidated(&payload)?))
            });
        carriers.extend(carrier);
    }
    carriers
}

/// A point, a unit direction, 1.0, and the parameter range.
fn line(body: &[u8]) -> Option<NamedCarrier> {
    let at = |offset: usize| offset - b5_line::POINT;
    (body.len() == at(b5_line::LEN)).then_some(())?;
    (f64_le(body, at(b5_line::ONE))?.get() == 1.0).then_some(())?;
    let direction = f64_vector(body, at(b5_line::DIRECTION))?;
    Some(NamedCarrier::Line {
        origin: f64_point(body, at(b5_line::POINT))?,
        direction: UnitVector3::new(direction.get())?,
    })
}

fn point(body: &[u8]) -> Option<NamedCarrier> {
    (body.len() == 24).then_some(())?;
    Some(NamedCarrier::Point(f64_point(body, 0)?))
}

#[cfg(test)]
mod tests;
