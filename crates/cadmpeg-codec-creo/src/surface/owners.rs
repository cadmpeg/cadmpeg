// SPDX-License-Identifier: Apache-2.0
//! Stored surface-row owners and guarded single-root ownership assumptions.

pub(crate) mod unstated;

use std::collections::{BTreeSet, HashMap};
use std::ops::ControlFlow;

use cadmpeg_core::decode::unique_index;
use cadmpeg_core::graph::follow;

use crate::psb::exactly_one_match;
use crate::psb::token;

use super::SurfaceRow;

const LIST_TYPE_BODY: u8 = 0x62;
const LIST_TYPE_QUILT: u8 = 0x39;
const NULL_MEMBER: u8 = 0xe1;
const NULL_VALUE: u8 = 0xf6;
const WIDE_IDENTIFIER: u8 = 0xf5;
const ROW_OPEN: u8 = 0xe3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum SurfaceOwner {
    Body(u32),
    Quilt(u32),
    Unowned,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SurfaceRowOwner {
    pub(crate) surface_id: u32,
    pub(crate) owner: SurfaceOwner,
    pub(crate) offset: usize,
}

/// Owners of the rows of every complete counted `srf_array` frame.
///
/// A named prototype states `list_id` and `list_type` by name. A positional
/// row ends with `e1 <list_id> <list_type>` before the next row's `e3` or,
/// for the last row, before the next array's named header.
pub(crate) fn row_owners(payload: &[u8]) -> Vec<SurfaceRowOwner> {
    let rows = super::counted_row_bounds(payload);
    let mut owners = Vec::new();
    for (index, (row, frame_end)) in rows.iter().enumerate() {
        let next_row = rows
            .get(index + 1)
            .filter(|(_, next_end)| next_end == frame_end)
            .map(|(next, _)| next.offset);
        let owner = if is_named_row(payload, row.offset) {
            named_owner(payload, row.offset, next_row.unwrap_or(*frame_end))
        } else {
            let boundary = match next_row {
                Some(next) => next
                    .checked_sub(1)
                    .filter(|at| payload.get(*at) == Some(&ROW_OPEN)),
                None => frame_end
                    .checked_sub(2)
                    .filter(|at| payload.get(*at) == Some(&token::NAMED_RECORD)),
            };
            boundary.and_then(|boundary| positional_owner(payload, row.offset, boundary))
        };
        if let Some(owner) = owner {
            owners.push(SurfaceRowOwner {
                surface_id: row.id,
                owner,
                offset: row.offset,
            });
        }
    }
    owners
}

fn is_named_row(payload: &[u8], offset: usize) -> bool {
    payload.get(offset..offset + b"geom_id\0".len()) == Some(b"geom_id\0".as_slice())
}

fn named_owner(payload: &[u8], start: usize, end: usize) -> Option<SurfaceOwner> {
    let region = payload.get(start..end)?;
    let id_label = exactly_one_match(region, b"list_id\0")?;
    let (list_id, after_id) = list_id_value(region, id_label + b"list_id\0".len())?;
    let type_header = [token::NAMED_RECORD, 0x01];
    let type_label = after_id + type_header.len();
    (region.get(after_id..type_label) == Some(type_header.as_slice())
        && region.get(type_label..type_label + b"list_type\0".len())
            == Some(b"list_type\0".as_slice()))
    .then_some(())?;
    owner(list_id, *region.get(type_label + b"list_type\0".len())?)
}

fn positional_owner(payload: &[u8], start: usize, boundary: usize) -> Option<SurfaceOwner> {
    let kind_at = boundary.checked_sub(1)?;
    let mut matches = (1..=3).filter_map(|width: usize| {
        let id_at = kind_at.checked_sub(width)?;
        let flip_at = id_at.checked_sub(1)?;
        (flip_at > start && payload.get(flip_at) == Some(&NULL_MEMBER)).then_some(())?;
        let (list_id, after) = list_id_value(payload, id_at)?;
        (after == kind_at).then_some(list_id)
    });
    let list_id = matches.next()?;
    matches.next().is_none().then_some(())?;
    owner(list_id, *payload.get(kind_at)?)
}

pub(crate) fn quilt_geometry_roots(payload: &[u8]) -> Vec<u32> {
    const LABEL: &[u8] = b"qlt_array\0";
    const NEXT_LABELS: [&[u8]; 4] = [LABEL, b"srf_array\0", b"crv_array\0", b"lo_array\0"];
    let mut roots = Vec::new();
    let mut search = 0;
    while let Some(label) = cadmpeg_core::bytes::find_from(payload, LABEL, search) {
        let region_start = label + LABEL.len();
        search = region_start;
        let mut region_end = payload.len();
        for next in NEXT_LABELS {
            if let Some(at) = cadmpeg_core::bytes::find_from(payload, next, region_start) {
                region_end = region_end.min(at);
            }
        }
        let region = &payload[region_start..region_end];
        let mut cursor = 0;
        while let Some(start) = cadmpeg_core::bytes::find_from(region, b"quilt_id\0", cursor) {
            let next =
                cadmpeg_core::bytes::find_from(region, b"quilt_id\0", start + b"quilt_id\0".len())
                    .unwrap_or(region.len());
            let record = &region[start..next];
            let data_type = named_compact_value(record, b"data_type\0");
            let root = named_identifier_value(record, b"first_geom_ptr\0");
            let used = named_identifier_value(record, b"used_by_feat_id\0").is_some();
            if data_type == Some(u32::from(LIST_TYPE_QUILT)) && !used {
                if let Some(root) = root.filter(|root| *root != 0) {
                    roots.push(root);
                }
            }
            cursor = next;
        }
    }
    roots.sort_unstable();
    roots.dedup();
    roots
}

fn named_compact_value(record: &[u8], label: &[u8]) -> Option<u32> {
    let at = cadmpeg_core::bytes::find(record, label)? + label.len();
    let (value, after) = crate::psb::compact_int(record, at);
    (after > at).then_some(value)
}

fn named_identifier_value(record: &[u8], label: &[u8]) -> Option<u32> {
    let at = cadmpeg_core::bytes::find(record, label)? + label.len();
    list_id_value(record, at)?.0
}

pub(crate) fn quilt_geometry_ids<'a>(
    roots: &[u32],
    surface_rows: &'a [SurfaceRow],
    active_datum_rows: &'a [SurfaceRow],
) -> BTreeSet<u32> {
    let by_id = |rows: &'a [SurfaceRow]| unique_index(rows.iter().map(|row| (row.id, row)));
    let visible = by_id(surface_rows);
    let datums = by_id(active_datum_rows);
    let mut complete = HashMap::new();
    for root in roots {
        follow(*root, &mut complete, |id| {
            let (row, ends) = match visible.get(&id) {
                Some(row) => (*row, true),
                None => (datums.get(&id).copied().flatten(), false),
            };
            match row {
                Some(row) if row.next_surface != 0 => ControlFlow::Continue(row.next_surface),
                Some(_) if ends => ControlFlow::Break(Some(())),
                _ => ControlFlow::Break(None),
            }
        });
    }
    complete
        .into_iter()
        .filter(|(id, ends)| ends.is_some() && visible.contains_key(id))
        .map(|(id, _)| id)
        .collect()
}

/// The complete chain of each quilt root that shares no row with `solid` or
/// with another quilt.
pub(crate) fn separate_quilts(
    roots: &[u32],
    solid: &BTreeSet<u32>,
    surface_rows: &[SurfaceRow],
    active_datum_rows: &[SurfaceRow],
) -> Vec<BTreeSet<u32>> {
    let chains: Vec<_> = roots
        .iter()
        .map(|root| quilt_geometry_ids(&[*root], surface_rows, active_datum_rows))
        .collect();
    let mut claims = HashMap::<u32, usize>::new();
    for id in chains.iter().flatten().chain(solid) {
        *claims.entry(*id).or_default() += 1;
    }
    chains
        .into_iter()
        .filter(|chain| !chain.is_empty() && chain.iter().all(|id| claims.get(id) == Some(&1)))
        .collect()
}

fn list_id_value(payload: &[u8], at: usize) -> Option<(Option<u32>, usize)> {
    match *payload.get(at)? {
        NULL_VALUE => Some((None, at + 1)),
        WIDE_IDENTIFIER => {
            let [high, low] = [*payload.get(at + 1)?, *payload.get(at + 2)?];
            Some((
                Some(u32::from(WIDE_IDENTIFIER) << 16 | u32::from(high) << 8 | u32::from(low)),
                at + 3,
            ))
        }
        0xc0..=0xdf => {
            let (value, end) = crate::psb::packed_compact_int(payload, at)?;
            (value >= 0x4000).then_some((Some(value), end))
        }
        0x00..=0xbf => {
            let (value, after) = crate::psb::complete_compact_int(payload, at)?;
            Some((Some(value), after))
        }
        _ => None,
    }
}

fn owner(list_id: Option<u32>, list_type: u8) -> Option<SurfaceOwner> {
    match (list_id, list_type) {
        (None, NULL_VALUE) => Some(SurfaceOwner::Unowned),
        (Some(id), LIST_TYPE_BODY) => Some(SurfaceOwner::Body(id)),
        (Some(id), LIST_TYPE_QUILT) => Some(SurfaceOwner::Quilt(id)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{quilt_geometry_ids, quilt_geometry_roots, separate_quilts};
    use crate::surface::{BoundaryType, SurfaceKind, SurfaceRow};
    use std::collections::BTreeSet;

    fn shell_row(id: u32, next_surface: u32) -> SurfaceRow {
        SurfaceRow {
            id,
            kind: SurfaceKind::Plane,
            feature_id: 1,
            reversed: false,
            boundary_type: BoundaryType::Code00,
            next_surface,
            offset: 0,
        }
    }

    #[test]
    fn a_quilt_used_by_a_feature_names_no_quilt_rows() {
        let payload = |used_by: u8| {
            let mut bytes = b"\xe0\x00qlt_array\0\xf3\xf8\x01\xe3\
\xe0\x01quilt_id\0\x76\xe0\x01data_type\0\x39\xe0\x01first_geom_ptr\0\x7b\
\xe0\x01used_by_feat_id\0"
                .to_vec();
            bytes.push(used_by);
            bytes.extend_from_slice(b"\xe0\x01next_quilt_ptr\0\x00");
            bytes
        };
        assert_eq!(quilt_geometry_roots(&payload(0xf6)), vec![123]);
        assert!(quilt_geometry_roots(&payload(0x29)).is_empty());
    }

    #[test]
    fn quilt_geometry_chain_crosses_active_datum_row() {
        let visible = [shell_row(123, 111), shell_row(109, 0)];
        let active_datum = [shell_row(111, 109)];
        assert_eq!(
            quilt_geometry_ids(&[123], &visible, &active_datum),
            std::collections::BTreeSet::from([109, 123])
        );
    }

    #[test]
    fn quilt_geometry_chain_rejects_active_datum_row_ending() {
        let visible = [shell_row(123, 111)];
        let active_datum = [shell_row(111, 0)];
        assert!(quilt_geometry_ids(&[123], &visible, &active_datum).is_empty());
    }

    #[test]
    fn quilt_geometry_ids_prefer_unique_visible_rows_over_active_datum_collisions() {
        let visible = [shell_row(123, 111), shell_row(111, 0)];
        let active_datum = [shell_row(111, 109), shell_row(109, 0)];
        assert_eq!(
            quilt_geometry_ids(&[123], &visible, &active_datum),
            std::collections::BTreeSet::from([111, 123])
        );
        let ambiguous_visible = [shell_row(123, 111), shell_row(111, 0), shell_row(111, 109)];
        assert!(quilt_geometry_ids(&[123], &ambiguous_visible, &active_datum).is_empty());
    }

    #[test]
    fn separate_quilts_are_complete_and_share_no_row() {
        let visible = [
            shell_row(1, 0),
            shell_row(20, 21),
            shell_row(21, 0),
            shell_row(30, 0),
            shell_row(40, 99),
        ];
        let quilts = |roots: &[u32], solid: &[u32]| {
            separate_quilts(roots, &solid.iter().copied().collect(), &visible, &[])
        };
        assert_eq!(
            quilts(&[20, 30, 40], &[1]),
            [BTreeSet::from([20, 21]), BTreeSet::from([30])]
        );
        assert_eq!(quilts(&[20, 30], &[1, 21]), [BTreeSet::from([30])]);
        assert_eq!(quilts(&[20, 21, 30], &[1]), [BTreeSet::from([30])]);
    }
}
