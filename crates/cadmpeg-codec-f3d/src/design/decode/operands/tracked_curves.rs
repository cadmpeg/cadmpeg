// SPDX-License-Identifier: Apache-2.0
//! Read the Sketch curves that the tracked-results table of an Extrude names.

use crate::container::ContainerScan;
use crate::design::decode::meta::{dynamic_type, metadata_for_bulk_stream};
use crate::design::extrusions::Extrusion;
use crate::ids::native_stream;
use crate::metastream::{raw_indexed_record_header_at, MetaStream};
use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{index_from_u64, View};
use cadmpeg_core::CodecError;
use std::collections::{BTreeMap, HashMap};

/// A Sketch curve of an exterior loop that gave an Extrude a side face in one
/// of its computations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TrackedCurve {
    pub(crate) primary_id: u64,
    /// Zero names no secondary identity.
    pub(crate) secondary_id: u64,
    /// The primary identities of the curves that met the curve at its first
    /// and at its second end.
    pub(crate) ends: [Vec<u64>; 2],
}

/// A type-table row that a record of the table has to select.
struct Registration {
    guid: &'static str,
    base: &'static str,
    module: &'static str,
    version: u32,
}

const TABLE: Registration = Registration {
    guid: "B7F34D7B-DAC4-41A5-B67D-D672537C3BFA",
    base: "CB844AB6-240D-4FC9-9C9F-3679DC896D6F",
    module: "Fusion",
    version: 2,
};
const ENTRY: Registration = Registration {
    guid: "335CC7BD-BBE5-40AA-9E8C-5EC99D427A3A",
    base: "5C069ACB-169F-4555-9792-815B4671DDA0",
    module: "EntityTracking",
    version: 0,
};
const CURVE: Registration = Registration {
    guid: "2DEE34BE-FA70-4D54-979C-164D86FDA786",
    base: "70F5E801-1E8E-436E-8A09-36487F8A2859",
    module: "EntityTracking",
    version: 2,
};

/// The bytes of a plain and of a typed local reference.
const REFERENCE_LENGTHS: [usize; 2] = [11, crate::bytes::TYPED_LOCAL_REFERENCE_LEN];

/// The primary records of one Design stream.
struct Records<'a> {
    bytes: &'a [u8],
    meta: &'a MetaStream,
    offsets: HashMap<u64, usize>,
}

impl<'a> Records<'a> {
    fn new(bytes: &'a [u8], meta: &'a MetaStream) -> Self {
        let offsets = meta
            .records
            .iter()
            .filter_map(|record| Some((record.entity_id, index_from_u64(record.bulk_offset)?)))
            .collect();
        Self {
            bytes,
            meta,
            offsets,
        }
    }

    /// The bytes after the header of record `index`, when its class is `kind`.
    fn body(&self, index: u32, kind: &Registration) -> Option<View<'a>> {
        let at = *self.offsets.get(&u64::from(index))?;
        let header = raw_indexed_record_header_at(self.bytes, at)?;
        if header.record_index != index {
            return None;
        }
        let (_, row) = dynamic_type(self.meta, &header.design_class_tag()?)?;
        if row.version != kind.version
            || row.module != kind.module
            || !row.type_guid.as_str().eq_ignore_ascii_case(kind.guid)
            || !row
                .base_type_guid
                .value()?
                .as_str()
                .eq_ignore_ascii_case(kind.base)
        {
            return None;
        }
        let mut view = View::over_retained(self.bytes);
        view.seek(at)?;
        view.skip(11)?;
        Some(view)
    }

    /// The curves of the tracked-results table that the item tail at `tail`
    /// names. An entry that tracks something else, a run of coincident curves
    /// as one side face, or a curve of a hole loop, names no curve.
    fn tracked_curves(&self, tail: u64) -> Option<Vec<TrackedCurve>> {
        let at = index_from_u64(tail)?;
        let mut tail = View::over_retained(self.bytes);
        tail.seek(at)?;
        // The family ordinal, a zero word and the custom label.
        tail.skip(4)?;
        (tail.u32_le()? == 0).then_some(())?;
        let label = tail.u32_le()?;
        tail.skip(usize::try_from(label).ok()?.checked_mul(2)?)?;
        // A zero word and three state bytes precede the reference.
        (tail.u32_le()? == 0).then_some(())?;
        tail.skip(3)?;
        let mut table = self.body(local_reference(&mut tail)?, &TABLE)?;
        (table.take(10)? == [0; 10]).then_some(())?;
        let count = table.u32_le()?;
        let count = table
            .counted(u64::from(count), REFERENCE_LENGTHS[0] + 8)?
            .get();
        let mut curves = Vec::new();
        for _ in 0..count {
            let entry = local_reference(&mut table)?;
            table.u64_le()?;
            curves.extend(self.curve(entry));
        }
        Some(curves)
    }

    fn curve(&self, entry: u32) -> Option<TrackedCurve> {
        let mut entry = self.body(entry, &ENTRY)?;
        (entry.take(9)? == [0; 9]).then_some(())?;
        // The longer form stores a zero word before the reference.
        match entry.u8()? {
            0 => {}
            1 if entry.u32_le()? == 0 => {}
            _ => return None,
        }
        let mut record = self.body(local_reference(&mut entry)?, &CURVE)?;
        (record.take(10)? == [0; 10]).then_some(())?;
        if [record.u32_le()?, record.u32_le()?, record.u32_le()?] != [1, 0, 1]
            || !matches!(record.u32_le()?, 2 | 3)
        {
            return None;
        }
        let (primary_id, secondary_id) = (record.u64_le()?, record.u64_le()?);
        // The sense of a curve of an exterior loop, before two operands.
        (record.u32_le()? == 1).then_some(())?;
        record.skip(8)?;
        (record.u64_le()? == 0).then_some(())?;
        let mut end = || -> Option<Vec<u64>> {
            let count = record.u32_le()?;
            let count = record.counted(u64::from(count), 8)?.get();
            (0..count).map(|_| record.u64_le()).collect()
        };
        Some(TrackedCurve {
            primary_id,
            secondary_id,
            ends: [end()?, end()?],
        })
    }
}

/// Take a plain or a typed local reference.
fn local_reference(view: &mut View<'_>) -> Option<u32> {
    let unread = view.unread();
    let (target, length) = REFERENCE_LENGTHS.into_iter().find_map(|length| {
        let typed = length != REFERENCE_LENGTHS[0];
        Some((
            crate::bytes::local_reference_target(unread, 0, typed)?,
            length,
        ))
    })?;
    view.skip(length)?;
    Some(target)
}

/// Read the tracked curves of each Extrude that names an absent curve.
pub(crate) fn bind_tracked_curves(
    scan: &ContainerScan,
    extrusions: &mut [Extrusion<'_>],
) -> Result<(), CodecError> {
    let mut by_stream = BTreeMap::<&str, Vec<_>>::new();
    for extrusion in extrusions {
        let scope = extrusion.scope;
        if let Some((stream, absent)) =
            native_stream(&scope.id).zip(extrusion.absent_curves.as_mut())
        {
            by_stream.entry(stream).or_default().push((scope, absent));
        }
    }
    for (stream, extrusions) in by_stream {
        let Some(entry) = scan.design_stream_entry_for_scope(ContainerRole::Bulkstream, stream)
        else {
            continue;
        };
        let Some(meta) = metadata_for_bulk_stream(scan, &entry.name)? else {
            continue;
        };
        let records = Records::new(scan.entry_bytes(&entry.name)?, &meta);
        for (scope, absent) in extrusions {
            absent.tracked = records
                .tracked_curves(scope.feature_ordinal_offset())
                .unwrap_or_default();
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
