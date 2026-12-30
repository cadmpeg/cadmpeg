// SPDX-License-Identifier: Apache-2.0
//! Positional entries of a feature reference list in `MdlRefInfo`.

use crate::psb;
use cadmpeg_core::decode::View;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    pub(crate) entity: u32,
    pub(crate) kind: u32,
    pub(crate) feature: u32,
    pub(crate) attribute: u32,
}

fn identity(view: &mut View<'_>) -> Option<u32> {
    let packed = matches!(view.unread().first(), Some(0xc0..=0xdf));
    let (id, end) = psb::packed_compact_int(view.window(), view.position())?;
    (!packed || id >= 0x4000).then_some(())?;
    view.seek(end)?;
    Some(id)
}

fn head(payload: &[u8], start: usize) -> Option<(u32, usize, usize)> {
    let mut view = View::over_retained(payload);
    view.seek(start)?;
    let owner = identity(&mut view)?;
    psb::expect(&mut view, &[0xf6])?;
    if view.unread().first() == Some(&0xf7) {
        view.skip(1)?;
        psb::complete_compact(&mut view)?;
    }
    let array = psb::array_header(&mut view, psb::complete_compact).ok()?;
    psb::expect(&mut view, &[0xe3, 0xf7])?;
    (psb::complete_compact(&mut view)? == array.class.checked_add(1)?).then_some(())?;
    Some((owner, array.count.get(), view.position()))
}

fn entry(payload: &[u8], start: usize) -> Option<(Entry, usize)> {
    let mut view = View::over_retained(payload);
    view.seek(start)?;
    let entity = identity(&mut view)?;
    let kind = psb::complete_compact(&mut view)?;
    let feature = identity(&mut view)?;
    (feature != 0).then_some(())?;
    let length = view.unread().iter().take(256).position(|byte| *byte == 0)?;
    let name = view.take(length)?;
    (!name.is_empty() && !name.iter().any(u8::is_ascii_control)).then_some(())?;
    psb::expect(&mut view, &[0])?;
    (identity(&mut view)? == entity && identity(&mut view)? == entity).then_some(())?;
    let attribute = psb::complete_compact(&mut view)?;
    Some((
        Entry {
            entity,
            kind,
            feature,
            attribute,
        },
        view.position(),
    ))
}

pub(crate) fn owners(payload: &[u8]) -> impl Iterator<Item = u32> + '_ {
    (0..payload.len())
        .filter(|start| {
            *start == 0
                || start.checked_sub(1).and_then(|before| payload.get(before)) == Some(&0xe3)
        })
        .filter_map(|start| head(payload, start).map(|(owner, _, _)| owner))
}

pub(crate) fn entries(payload: &[u8], owner: u32) -> Vec<Entry> {
    let heads = (0..payload.len())
        .filter(|start| {
            *start == 0
                || start.checked_sub(1).and_then(|before| payload.get(before)) == Some(&0xe3)
        })
        .filter_map(|start| head(payload, start).map(|head| (start, head)))
        .collect::<Vec<_>>();
    let mut result = Vec::new();
    for (index, (_, (id, count, start))) in heads.iter().enumerate() {
        if *id != owner {
            continue;
        }
        let end = index
            .checked_add(1)
            .and_then(|next| heads.get(next))
            .map_or(payload.len(), |(start, _)| *start);
        let Some(region) = payload.get(..end) else {
            continue;
        };
        let mut values = Vec::new();
        let mut cursor = *start;
        let mut read = 0_usize;
        while cursor < end && read < *count {
            if let Some((value, next)) = entry(region, cursor) {
                values.push(value);
                let Some(next_read) = read.checked_add(1) else {
                    break;
                };
                read = next_read;
                cursor = next;
            } else {
                let Some(next) = cursor.checked_add(1) else {
                    break;
                };
                cursor = next;
            }
        }
        if read != *count {
            return Vec::new();
        }
        result.extend(values);
    }
    result
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SketchLoops {
    pub(crate) feature: u32,
    pub(crate) loops: Vec<u32>,
    pub(crate) curves: Vec<u32>,
}

pub(crate) fn sketch_loops(entries: &[Entry]) -> Option<SketchLoops> {
    let mut result = None::<SketchLoops>;
    for entry in entries
        .iter()
        .filter(|entry| matches!(entry.kind, 180 | 62))
    {
        let loops = result.get_or_insert_with(|| SketchLoops {
            feature: entry.feature,
            loops: Vec::new(),
            curves: Vec::new(),
        });
        let (ids, attribute) = if entry.kind == 180 {
            (&mut loops.loops, 0)
        } else {
            (&mut loops.curves, 8)
        };
        if loops.feature != entry.feature
            || entry.attribute != attribute
            || ids.contains(&entry.entity)
        {
            return None;
        }
        ids.push(entry.entity);
    }
    result.filter(|loops| !loops.loops.is_empty() && !loops.curves.is_empty())
}
