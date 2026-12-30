// SPDX-License-Identifier: Apache-2.0
//! Read the Sketch curves that the tracked-results table of an Extrude names.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::container::ContainerScan;
use crate::design::decode::meta::metadata_for_bulk_stream;
use crate::design::extrusions::Extrusion;
use crate::metastream::{raw_indexed_record_header_at, MetaStream};
use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{index_from_u64, View};
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::bytes::skip_empty_prologue;
use cadmpeg_f3d_native::ids::native_stream;
use std::collections::{BTreeMap, HashMap};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TrackedCurve {
    pub(crate) primary_id: u64,
    pub(crate) secondary_id: u64,
    pub(crate) ends: [Vec<u64>; 2],
}

use crate::design::registrations::{
    Registration, TRACKED_RESULTS_TABLE, TRACKING_CARRIER, TRACKING_WRAPPER,
};

const REFERENCE_LENGTHS: [usize; 2] = [11, cadmpeg_f3d_native::bytes::TYPED_LOCAL_REFERENCE_LEN];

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

    fn body(&self, index: u32, kind: &Registration) -> Option<View<'a>> {
        let at = *self.offsets.get(&u64::from(index))?;
        let header = raw_indexed_record_header_at(self.bytes, at)?;
        if header.record_index != index {
            return None;
        }
        let (_, row) = self.meta.tagged_type(header.design_class_tag()?.as_str())?;
        if !kind.matches(row) {
            return None;
        }
        let mut view = View::over_retained(self.bytes);
        view.seek(at)?;
        view.skip(11)?;
        Some(view)
    }

    fn tracked_curves(&self, tail: u64) -> Option<Vec<TrackedCurve>> {
        let at = index_from_u64(tail)?;
        let mut tail = View::over_retained(self.bytes);
        tail.seek(at)?;
        tail.skip(4)?;
        (tail.u32_le()? == 0).then_some(())?;
        let label = tail.u32_le()?;
        tail.skip(usize::try_from(label).ok()?.checked_mul(2)?)?;
        (tail.u32_le()? == 0).then_some(())?;
        tail.skip(3)?;
        let mut table = self.body(local_reference(&mut tail)?, &TRACKED_RESULTS_TABLE)?;
        (table.take(10)? == [0; 10]).then_some(())?;
        let count = table.u32_le()?;
        let count = table
            .counted(u64::from(count), REFERENCE_LENGTHS[0].checked_add(8_usize)?)?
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
        let mut entry = self.body(entry, &TRACKING_WRAPPER)?;
        skip_empty_prologue(&mut entry)?;
        let mut record = self.body(local_reference(&mut entry)?, &TRACKING_CARRIER)?;
        (record.take(10)? == [0; 10]).then_some(())?;
        if [record.u32_le()?, record.u32_le()?, record.u32_le()?] != [1, 0, 1]
            || !matches!(record.u32_le()?, 2 | 3)
        {
            return None;
        }
        let (primary_id, secondary_id) = (record.u64_le()?, record.u64_le()?);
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

fn local_reference(view: &mut View<'_>) -> Option<u32> {
    let unread = view.unread();
    let (target, length) = REFERENCE_LENGTHS.into_iter().find_map(|length| {
        let typed = length != REFERENCE_LENGTHS[0];
        Some((
            cadmpeg_f3d_native::bytes::local_reference_target(unread, 0, typed)?,
            length,
        ))
    })?;
    view.skip(length)?;
    Some(target)
}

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
