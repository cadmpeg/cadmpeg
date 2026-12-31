// SPDX-License-Identifier: Apache-2.0
//! The line that the axis selection of a Revolve stores beside the identity of
//! the selected entity.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::scope::{DesignParameterScope, DesignScopePayload};
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;
use cadmpeg_ir::design::construction::AxisValue;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};

use super::construction_groups::take_record_reference;
use super::entity_selections::parse_entity_selection_prefix;
use crate::container::ContainerScan;
use crate::design::decode::meta::{metadata_for_bulk_stream, unique_typed_frame_where};
use crate::layout::revolve_axis_tracking_carrier as carrier;
use crate::metastream::IndexedRecordOffsets;

const SELECTION_TYPE: (&str, u32) = ("5A1BF548-241F-46FD-9FB5-E4B05126EB9D", 1);
const CARRIER_TYPE: (&str, u32) = ("50AEE8B4-9456-4DD7-847D-6F6C909BBB9D", 0);
use crate::design::parameters::DESIGN_LENGTH_TO_MILLIMETRE as MM_PER_CM;
/// Bytes of one row-major 4 x 4 f64 matrix.
const MATRIX_LEN: usize = 16 * size_of::<f64>();

/// The stored line of each axis group of a Revolve with one member, by group.
pub(crate) fn read(
    scan: &ContainerScan<'_>,
    scopes: &[DesignParameterScope],
    groups: &[DesignConstructionOperandGroup],
) -> Result<HashMap<String, AxisValue>, CodecError> {
    let revolved = scopes
        .iter()
        .filter(|scope| matches!(scope.payload(), DesignScopePayload::Revolve(Some(_))))
        .filter_map(|scope| Some((native_stream(&scope.id)?, scope.record_index)))
        .collect::<HashSet<_>>();
    let mut readers = HashMap::new();
    let mut lines = HashMap::new();
    for group in groups {
        let ([member], Some(stream)) = (group.members(), native_stream(&group.id)) else {
            continue;
        };
        if group.role() != DesignOperandRole::ROLE_0X21
            || !revolved.contains(&(stream, group.scope_record_index))
        {
            continue;
        }
        let reader = match readers.entry(stream) {
            Entry::Occupied(held) => held.into_mut(),
            Entry::Vacant(slot) => slot.insert(Reader::open(scan, stream)?),
        };
        if let Some(line) = reader.as_ref().and_then(|reader| reader.line(member.value)) {
            lines.insert(group.id.clone(), line);
        }
    }
    Ok(lines)
}

struct Reader<'a> {
    bytes: &'a [u8],
    offsets: Arc<IndexedRecordOffsets>,
    types: Vec<(String, u32)>,
}

impl<'a> Reader<'a> {
    fn open(scan: &'a ContainerScan<'_>, stream: &str) -> Result<Option<Self>, CodecError> {
        let Some(entry) = scan.design_stream_entry_for_scope(ContainerRole::Bulkstream, stream)
        else {
            return Ok(None);
        };
        let Some(meta) = metadata_for_bulk_stream(scan, &entry.name)? else {
            return Ok(None);
        };
        Ok(Some(Self {
            bytes: scan.entry_bytes(&entry.name)?,
            offsets: scan.design_record_offsets(&entry.name)?,
            types: meta
                .types
                .iter()
                .map(|data| (data.type_guid.as_str().to_owned(), data.version))
                .collect(),
        }))
    }

    fn start(&self, record: u32, kind: (&str, u32)) -> Option<usize> {
        let (start, _, _) = unique_typed_frame_where(
            &self.offsets,
            &self.types,
            self.bytes.len(),
            record,
            kind.0,
            |version| version == kind.1,
        )?;
        Some(start)
    }

    fn line(&self, selection: u32) -> Option<AxisValue> {
        let start = self.start(selection, SELECTION_TYPE)?;
        let prefix = parse_entity_selection_prefix(self.bytes, start, selection)?;
        let count_at = prefix.after_context_id.checked_add(8)?;
        if View::u32_le_at(self.bytes, count_at)? != 1 {
            return None;
        }
        let mut at = count_at.checked_add(4)?;
        let (record, _) = take_record_reference(self.bytes, &mut at)?;
        carrier_line(self.bytes, self.start(record, CARRIER_TYPE)?)
    }
}

/// The line of the tracking carrier at `start`. The links to its end points are
/// null when the selected entity is a datum axis.
fn carrier_line(bytes: &[u8], start: usize) -> Option<AxisValue> {
    if bytes
        .get(start.checked_add(carrier::ZERO_RUN_10)?..start.checked_add(carrier::START_POINT)?)?
        != [0; 10]
    {
        return None;
    }
    let mut at = start.checked_add(carrier::END_POINT_LINK)?;
    skip_link(bytes, &mut at)?;
    if bytes.get(at) != Some(&0) {
        return None;
    }
    at = at.checked_add(1_usize)?;
    skip_link(bytes, &mut at)?;
    at = match bytes.get(at)? {
        0 => at.checked_add(1_usize)?.checked_add(MATRIX_LEN)?,
        1 => at.checked_add(1_usize)?,
        _ => return None,
    };
    take_record_reference(bytes, &mut at)?;
    let vector = |at: usize| {
        Some(Vector3::new(
            View::f64_le_at(bytes, at)?,
            View::f64_le_at(bytes, at.checked_add(8_usize)?)?,
            View::f64_le_at(bytes, at.checked_add(16_usize)?)?,
        ))
    };
    let point = vector(start.checked_add(carrier::START_POINT)?)?.scale(MM_PER_CM);
    Some(AxisValue {
        origin: FinitePoint3::new(Point3::new(point.x, point.y, point.z))?,
        direction: UnitVector3::normalized(vector(start.checked_add(carrier::VECTOR)?)?)?,
    })
}

fn skip_link(bytes: &[u8], at: &mut usize) -> Option<()> {
    if bytes.get(*at)? == &0 {
        *at = (*at).checked_add(1_usize)?;
        return Some(());
    }
    take_record_reference(bytes, at)?;
    Some(())
}

#[cfg(test)]
mod tests;
