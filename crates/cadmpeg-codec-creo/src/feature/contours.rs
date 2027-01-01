// SPDX-License-Identifier: Apache-2.0
//! Stored before and after face boundaries in `AllFeatur` rows.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use cadmpeg_core::bytes::find_iter;
use cadmpeg_core::decode::View;

use super::helpers::canonical_identifier;
use crate::psb::{self, array_header, expect, skip_class_ref};

#[derive(Clone, Copy)]
struct Classes {
    contours: u32,
    removed: u32,
    inserted: u32,
}

#[derive(Default)]
struct Face {
    id: u32,
    removed: BTreeSet<u32>,
    inserted: BTreeSet<u32>,
}

fn label(view: &mut View<'_>, kind: u8, name: &[u8]) -> Option<bool> {
    let mut probe = *view;
    if probe.take(2) != Some([0xe0, kind].as_slice())
        || probe.take(name.len()) != Some(name)
        || probe.u8() != Some(0)
    {
        return Some(false);
    }
    view.seek(probe.position())?;
    Some(true)
}

fn reference(view: &mut View<'_>) -> Option<u32> {
    expect(view, b"\xf7")?;
    canonical_identifier(view)
}

fn framing(view: &mut View<'_>) -> Option<()> {
    psb::skip_wrapper(view, &[0xf1, 0xf2, 0xf3], &[0x04])
}

fn field_class(payload: &[u8], name: &[u8]) -> Option<u32> {
    let field = [b"\xe0\x00".as_slice(), name, b"\0"].concat();
    let mut result = None;
    for offset in find_iter(payload, &field) {
        let mut view = View::over_retained(payload);
        view.seek(offset.checked_add(field.len())?)?;
        framing(&mut view)?;
        if view.unread().first() == Some(&0xe1) {
            continue;
        }
        let class = array_header(&mut view, canonical_identifier).ok()?.class;
        if result.is_some_and(|previous| previous != class) {
            return None;
        }
        result = Some(class);
    }
    result
}

fn envelope(view: &mut View<'_>) -> Option<()> {
    if label(view, 2, b"envlp")? {
        expect(view, b"\xf9\x02\x02")?;
    }
    let mut slots = 0_usize;
    while slots < 4 {
        let head = view.u8()?;
        let count = match head {
            0xe4..=0xe6 => {
                (slots > 0).then_some(())?;
                crate::psb::repeat_run(&[head], 0, |_, _| None)?.0
            }
            0x0d | 0x0e | 0x11..=0x16 => 1,
            head @ 0x00..=0x02 => {
                matches!(view.u8()?, 0x04 | 0x0c..=0x16 | 0x18).then_some(())?;
                view.skip(usize::from(head).checked_add(1)?)?;
                1
            }
            _ => {
                crate::scalar::frame_scalar(head, view)?;
                1
            }
        };
        slots = slots.checked_add(count)?;
        (slots <= 4).then_some(())?;
    }
    Some(())
}

fn boundary(view: &mut View<'_>, count: &mut Option<usize>) -> Option<BTreeSet<u32>> {
    label(view, 1, b"edges")?;
    if view.unread().first() == Some(&0xf8) {
        let stored = crate::psb::array_count(view, canonical_identifier)?;
        *count = Some(view.counted(u64::from(stored), 1)?.get());
    }
    let count = (*count)?;
    (count > 0).then_some(())?;
    view.counted(cadmpeg_core::decode::u64_from_index(count), 1)?;
    let mut ids = BTreeSet::new();
    for _ in 0..count {
        ids.insert(canonical_identifier(view)?);
    }
    label(view, 1, b"first_edge_id")?;
    ids.contains(&canonical_identifier(view)?).then_some(())?;
    label(view, 1, b"trv")?;
    matches!(view.u8()?, 1 | 0xf6).then_some(())?;
    label(view, 1, b"prev_cntr_id")?;
    if view.unread().first() == Some(&0xf6) {
        view.skip(1)?;
    } else {
        canonical_identifier(view)?;
    }
    envelope(view)?;
    Some(ids)
}

fn continuation(view: &mut View<'_>, class: u32) -> Option<()> {
    framing(view)?;
    if view.unread().first() == Some(&0xf7) {
        (reference(view)? == class).then_some(())?;
    }
    expect(view, b"\xe2")
}

fn boundaries(view: &mut View<'_>, class: u32, count: &mut Option<usize>) -> Option<BTreeSet<u32>> {
    framing(view)?;
    if view.unread().first() == Some(&0xf7) {
        (reference(view)? == class).then_some(())?;
    }
    if view.unread().first() == Some(&0xe1) {
        view.skip(1)?;
        return Some(BTreeSet::new());
    }
    let header = array_header(view, canonical_identifier).ok()?;
    (header.class == class && header.count.get() > 0).then_some(())?;
    expect(view, b"\xe2")?;
    skip_class_ref(view, canonical_identifier)?;
    let mut ids = BTreeSet::new();
    for index in 0..header.count.get() {
        if index != 0 {
            continuation(view, class)?;
        }
        ids.extend(boundary(view, count)?);
    }
    Some(ids)
}

fn at_class(view: &View<'_>, class: u32) -> bool {
    let mut probe = *view;
    if framing(&mut probe).is_none() {
        return false;
    }
    if probe.unread().first() == Some(&0xf7) {
        return reference(&mut probe) == Some(class);
    }
    array_header(&mut probe, canonical_identifier).is_ok_and(|header| header.class == class)
}

fn next_field(view: &View<'_>, class: u32) -> Option<()> {
    let mut probe = *view;
    framing(&mut probe)?;
    match probe.unread().first()? {
        0xf7 => (reference(&mut probe)? != class).then_some(()),
        0xe0 | 0xe1 | 0xe3 => Some(()),
        _ => None,
    }
}

fn array(view: &mut View<'_>, classes: Classes, count: &mut Option<usize>) -> Option<Vec<Face>> {
    let header = array_header(view, canonical_identifier).ok()?;
    (header.class == classes.contours && header.count.get() > 0).then_some(())?;
    expect(view, b"\xe2")?;
    skip_class_ref(view, canonical_identifier)?;
    let mut faces = Vec::new();
    let mut distinct = BTreeSet::new();
    for index in 0..header.count.get() {
        if index != 0 {
            continuation(view, classes.contours)?;
        }
        label(view, 1, b"p_srf")?;
        let id = canonical_identifier(view)?;
        label(view, 1, b"srf_id")?;
        (canonical_identifier(view)? == id && distinct.insert(id)).then_some(())?;
        let mut face = Face {
            id,
            ..Face::default()
        };
        if label(view, 0, b"inserted")? {
            face.inserted = boundaries(view, classes.inserted, count)?;
        } else {
            if !at_class(view, classes.inserted) {
                label(view, 0, b"removed")?;
                face.removed = boundaries(view, classes.removed, count)?;
            }
            let labelled = label(view, 0, b"inserted")?;
            if labelled || at_class(view, classes.inserted) || view.unread().first() == Some(&0xe1)
            {
                face.inserted = boundaries(view, classes.inserted, count)?;
            }
        }
        faces.push(face);
    }
    next_field(view, classes.contours)?;
    Some(faces)
}

/// The replaced edges, each with the two faces that lost it.
pub(crate) type ReplacedEdges = BTreeMap<u32, [u32; 2]>;

fn replaced(faces: &[Face]) -> ReplacedEdges {
    let mut removed = BTreeMap::<u32, BTreeSet<u32>>::new();
    let mut inserted = BTreeMap::<u32, BTreeSet<u32>>::new();
    for face in faces {
        for edge in &face.removed {
            removed.entry(*edge).or_default().insert(face.id);
        }
        for edge in &face.inserted {
            inserted.entry(*edge).or_default().insert(face.id);
        }
    }
    removed
        .iter()
        .filter_map(|(edge, faces)| {
            let mut beside = faces.iter().copied();
            let (Some(first), Some(second), None) = (beside.next(), beside.next(), beside.next())
            else {
                return None;
            };
            (!inserted.contains_key(edge)
                && !inserted
                    .iter()
                    .any(|(new, owners)| !removed.contains_key(new) && faces.is_subset(owners)))
            .then_some((*edge, [first, second]))
        })
        .collect()
}

pub(crate) fn read(payload: &[u8], row: Range<usize>) -> Option<ReplacedEdges> {
    payload.get(row.clone())?;
    let classes = Classes {
        contours: field_class(payload, b"contours")?,
        removed: field_class(payload, b"removed")?,
        inserted: field_class(payload, b"inserted")?,
    };
    (classes.contours != classes.removed && classes.contours != classes.inserted).then_some(())?;
    let mut count = None;
    let mut consumed = 0;
    let mut result = None;
    for offset in find_iter(payload.get(..row.end)?, b"\xf8") {
        if offset < consumed {
            continue;
        }
        let mut probe = View::over_retained(payload);
        probe.seek(offset)?;
        if crate::psb::array_count(&mut probe, canonical_identifier)
            .and_then(|_| reference(&mut probe))
            != Some(classes.contours)
        {
            continue;
        }
        let end = if offset < row.start {
            row.start
        } else {
            row.end
        };
        let mut view = View::over_retained(payload).child(offset, end)?;
        let faces = array(&mut view, classes, &mut count);
        if row.contains(&offset) {
            result.is_none().then_some(())?;
            result = Some(replaced(&faces?));
        } else if faces.is_none() {
            count = None;
        }
        consumed = view.position();
    }
    result
}

#[cfg(test)]
mod tests;
