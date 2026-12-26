// SPDX-License-Identifier: Apache-2.0
//! Ownership assumptions for the single-root layout without row owner fields.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::unique_index;

use super::{list_id_value, named_compact_value, SurfaceOwner, SurfaceRowOwner};
use crate::psb::{self, token};
use crate::surface::{BoundaryType, SurfaceRow};

pub(crate) struct InferredOwners {
    pub(crate) solid_root: u32,
    pub(crate) rows: Vec<SurfaceRowOwner>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Quilt {
    id: u32,
    feature: u32,
    root: u32,
    used: bool,
    next: u32,
}

/// The offset after the only `label` in `record`. A label states its field head,
/// because `feat_id` also ends the name `used_by_feat_id`.
fn field(record: &[u8], label: &[u8]) -> Option<usize> {
    psb::exactly_one_match(record, label)?.checked_add(label.len())
}

fn value(record: &[u8], label: &[u8]) -> Option<u32> {
    list_id_value(record, field(record, label)?)?.0
}

fn identifier(record: &[u8], at: usize) -> Option<(u32, usize)> {
    let (id, end) = list_id_value(record, at)?;
    Some((id?, end))
}

fn attribute_end(record: &[u8], at: usize) -> Option<usize> {
    if record.get(at) == Some(&0xea) {
        let end = at.checked_add(4)?;
        record.get(at..end)?;
        Some(end)
    } else {
        psb::complete_compact_int(record, at).map(|(_, end)| end)
    }
}

fn positional_quilt(record: &[u8], at: usize) -> Option<Quilt> {
    (record.get(at) == Some(&token::COMPOUND_CLOSE)).then_some(())?;
    let (id, after_id) = identifier(record, at.checked_add(1)?)?;
    (record.get(after_id) == Some(&super::LIST_TYPE_QUILT)).then_some(())?;
    let after_attributes = attribute_end(record, attribute_end(record, after_id.checked_add(1)?)?)?;
    let (feature, after_feature) = identifier(record, after_attributes)?;
    let (root, after_root) = identifier(record, after_feature)?;
    let (used, after_used) = list_id_value(record, after_root)?;
    let (next, end) = identifier(record, after_used)?;
    matches!(record.get(end), Some(0xe1 | 0xe3)).then_some(Quilt {
        id,
        feature,
        root,
        used: used.is_some(),
        next,
    })
}

fn quilt_records(payloads: &[&[u8]], head: u32) -> Option<Vec<Quilt>> {
    let mut regions = Vec::new();
    for payload in payloads {
        for label in cadmpeg_core::bytes::find_iter(payload, b"qlt_array\0") {
            let start = label.checked_add(b"qlt_array\0".len())?;
            let tail = payload.get(start..)?;
            let end = [
                b"qlt_array\0".as_slice(),
                b"srf_array\0",
                b"crv_array\0",
                b"lo_array\0",
            ]
            .iter()
            .filter_map(|label| cadmpeg_core::bytes::find(tail, label))
            .min()
            .unwrap_or(tail.len());
            regions.push(tail.get(..end)?);
        }
    }
    let [region] = regions.as_slice() else {
        return None;
    };
    let open: usize = match region.first()? {
        &token::ARRAY_OPEN => 0,
        0xf2 | 0xf3 => 1,
        _ => return None,
    };
    (region.get(open) == Some(&token::ARRAY_OPEN)).then_some(())?;
    let (count, _) = psb::complete_compact_int(region, open.checked_add(1)?)?;
    let first = Quilt {
        id: value(region, b"\xe0\x01quilt_id\0")?,
        feature: value(region, b"\xe0\x01feat_id\0")?,
        root: value(region, b"\xe0\x01first_geom_ptr\0")?,
        used: list_id_value(region, field(region, b"\xe0\x01used_by_feat_id\0")?)?
            .0
            .is_some(),
        next: value(region, b"\xe0\x01next_quilt_ptr\0")?,
    };
    (first.id == head
        && named_compact_value(region, b"data_type\0") == Some(u32::from(super::LIST_TYPE_QUILT)))
    .then_some(())?;
    let mut positional = BTreeMap::new();
    for at in 0..region.len() {
        if let Some(quilt) = positional_quilt(region, at) {
            positional
                .entry(quilt.id)
                .and_modify(|entry| *entry = None)
                .or_insert(Some(quilt));
        }
    }
    let mut seen = BTreeSet::from([head]);
    let mut records = vec![first];
    let mut next = first.next;
    while next != 0 {
        seen.insert(next).then_some(())?;
        let quilt = positional.get(&next).copied().flatten()?;
        records.push(quilt);
        next = quilt.next;
    }
    (u32::try_from(records.len()).ok()? == count).then_some(records)
}

pub(crate) fn infer(
    geomlists: &[u8],
    payloads: &[&[u8]],
    rows: &[SurfaceRow],
    active_datum_rows: &[SurfaceRow],
) -> Option<InferredOwners> {
    cadmpeg_core::bytes::find(geomlists, b"n_bodies\0")
        .is_none()
        .then_some(())?;
    let root = value(geomlists, b"\xe0\x01frst_geom_ptr\0")?;
    (root != 0).then_some(())?;
    let head = value(geomlists, b"\xe0\x01first_quilt_ptr\0")?;
    (head != 0).then_some(())?;
    let mut framed_count = 0usize;
    for payload in payloads {
        cadmpeg_core::bytes::find(payload, b"list_id\0")
            .is_none()
            .then_some(())?;
        crate::surface::every_row_frame_is_complete(payload).then_some(())?;
        framed_count =
            framed_count.checked_add(crate::surface::counted_row_bounds(payload).len())?;
    }
    (framed_count == rows.len()).then_some(())?;
    let mut by_id = BTreeMap::new();
    for row in rows {
        by_id.insert(row.id, row).is_none().then_some(())?;
    }
    (by_id.get(&root)?.boundary_type == BoundaryType::Code00).then_some(())?;
    let datums = unique_index(active_datum_rows.iter().map(|row| (row.id, row)));
    let mut bridges = BTreeSet::new();
    let mut quilt_of = BTreeMap::new();
    let mut open_features = BTreeMap::new();
    for quilt in quilt_records(payloads, head)? {
        if quilt.used {
            (quilt.root == root).then_some(())?;
            continue;
        }
        (quilt.root != 0).then_some(())?;
        let mut next = quilt.root;
        while next != 0 {
            (next != root).then_some(())?;
            if let Some(row) = by_id.get(&next) {
                quilt_of.insert(next, quilt.id).is_none().then_some(())?;
                next = row.next_surface;
                continue;
            }
            // A datum row links two parts of a list. It cannot end the list.
            let bridge = datums
                .get(&next)
                .copied()
                .flatten()
                .filter(|row| row.next_surface != 0);
            let Some(bridge) = bridge else {
                open_features
                    .entry(quilt.feature)
                    .and_modify(|entry| *entry = None)
                    .or_insert(Some(quilt.id));
                break;
            };
            bridges.insert(next).then_some(())?;
            next = bridge.next_surface;
        }
    }
    let mut owners = Vec::new();
    for row in rows {
        let quilt = quilt_of.get(&row.id).copied();
        let owner = match row.boundary_type {
            BoundaryType::Code00 => {
                Some(quilt.map_or(SurfaceOwner::Body(root), SurfaceOwner::Quilt))
            }
            BoundaryType::Code01 => quilt
                .or_else(|| open_features.get(&row.feature_id).copied().flatten())
                .map(SurfaceOwner::Quilt),
            BoundaryType::Code06 | BoundaryType::Code08 | BoundaryType::CodeF6 => {
                quilt.is_none().then_some(())?;
                Some(SurfaceOwner::Unowned)
            }
        };
        if let Some(owner) = owner {
            owners.push(SurfaceRowOwner {
                surface_id: row.id,
                owner,
                offset: row.offset,
            });
        }
    }
    Some(InferredOwners {
        solid_root: root,
        rows: owners,
    })
}

#[cfg(test)]
mod tests;
