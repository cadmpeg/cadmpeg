// SPDX-License-Identifier: Apache-2.0
//! Placement from keyed class-911 definition entries.

use std::collections::BTreeSet;

use cadmpeg_core::bytes::{find, find_from};
use cadmpeg_core::decode::View;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{FinitePoint3, NonzeroVector3};

use crate::psb::{array_header, compact, consume_if, expect};
use crate::scalar::frame_scalar;
use crate::vecmath::{add, dot, scale, sub};

const ARRAY: &[u8] = b"\xe0\x00feat_defs_911\0";
const NEXT_ARRAY: &[u8] = b"\xe0\x00feat_defs_";
const EPS_FRAME: f64 = 1.0e-9;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct HolePlace {
    pub(crate) feature_id: u32,
    pub(crate) position: FinitePoint3,
    pub(crate) direction: NonzeroVector3,
}

fn scalar(view: &mut View<'_>) -> Option<f64> {
    let head = view.u8()?;
    frame_scalar(head, view)
}

fn slots<const N: usize, T: Copy>(
    view: &mut View<'_>,
    empty: T,
    read: fn(&mut View<'_>) -> Option<T>,
) -> Option<[T; N]> {
    let mut values = [empty; N];
    let mut slot = 0usize;
    while slot < N {
        if let Some(head @ 0xe4..=0xe6) = view.unread().first().copied() {
            view.skip(1)?;
            let previous = *values.get(slot.checked_sub(1)?)?;
            let end = slot.checked_add(usize::from(head.checked_sub(0xe3)?))?;
            values.get_mut(slot..end)?.fill(previous);
            slot = end;
        } else {
            *values.get_mut(slot)? = read(view)?;
            slot = slot.checked_add(1)?;
        }
    }
    Some(values)
}

fn skip_class(view: &mut View<'_>) -> Option<()> {
    if view.unread().first() == Some(&0xf7) {
        view.skip(1)?;
        compact(view)?;
    }
    Some(())
}

fn head(view: &mut View<'_>) -> Option<u32> {
    let key = compact(view)?;
    expect(view, &[0xf6, 0x02])?;
    if view.unread().first() == Some(&0xe3) {
        view.skip(1)?;
        skip_class(view)?;
        for _ in 0..3 {
            compact(view)?;
        }
    }
    expect(view, &[0xe1])?;
    skip_class(view)?;
    expect(view, &[0xe3])?;
    Some(key)
}

fn operand(view: &mut View<'_>) -> Option<()> {
    match view.unread().first()? {
        0xf6 => view.skip(1),
        0xf5 => {
            view.skip(1)?;
            compact(view).map(|_| ())
        }
        _ => compact(view).map(|_| ()),
    }
}

struct Instruction {
    kind: u32,
    value: f64,
    class: Option<u32>,
    end: usize,
}

fn instruction(view: &mut View<'_>, attributes: usize) -> Option<Instruction> {
    let kind = compact(view)?;
    let value = match view.unread().first()? {
        0x0d => {
            view.skip(1)?;
            0.25
        }
        0x0e => {
            view.skip(1)?;
            0.5
        }
        _ => scalar(view)?,
    };
    for _ in 0..4 {
        operand(view)?;
    }
    slots::<2, _>(view, (), operand)?;
    match attributes {
        3 => {
            slots::<3, _>(view, 0, compact)?;
        }
        4 => {
            slots::<4, _>(view, 0, compact)?;
        }
        _ => return None,
    }
    let class = if view.unread().first() == Some(&0xf6) {
        view.skip(1)?;
        None
    } else {
        let header = array_header(view, compact).ok()?;
        expect(view, &[0xe3])?;
        skip_class(view)?;
        Some(header.class)
    };
    Some(Instruction {
        kind,
        value,
        class,
        end: view.position(),
    })
}

fn transform_start(data: &[u8]) -> Option<usize> {
    let mut starts = (0..data.len()).filter(|offset| {
        let mut view = View::over_retained(data);
        let mut read = || -> Option<()> {
            view.seek(*offset)?;
            expect(&mut view, &[0xf2, 0xf7])?;
            let class = compact(&mut view)?;
            let array = array_header(&mut view, compact).ok()?;
            (array.class == class && array.count.get() > 0).then_some(())?;
            expect(&mut view, &[0xe3])
        };
        read().is_some()
    });
    let start = starts.next()?;
    starts.next().is_none().then_some(start)
}

fn placement(data: &[u8], key: u32) -> Option<HolePlace> {
    let mut view = View::over_retained(data);
    let frame = slots::<12, _>(&mut view, 0.0, scalar)?;
    let [[ax, ay, az], [bx, by, bz], [cx, cy, cz], origin] =
        crate::vecmath::local_system_lanes(frame);
    let [x, y, z] = [[ax, bx, cx], [ay, by, cy], [az, bz, cz]];
    let close = |value: f64, target: f64| (value - target).abs() <= EPS_FRAME;
    ([x, y, z]
        .into_iter()
        .all(|axis| close(dot(axis, axis), 1.0))
        && close(dot(x, y), 0.0)
        && close(dot(x, z), 0.0)
        && close(dot(y, z), 0.0))
    .then_some(())?;
    expect(&mut view, &[0xf6, 0x00])?;
    skip_class(&mut view)?;
    let header = array_header(&mut view, compact).ok()?;
    expect(&mut view, &[0xe3])?;
    skip_class(&mut view)?;
    let start = view.position();
    let end = start.checked_add(transform_start(view.unread())?)?;
    let before = data.get(..end)?;
    let mut values = [None; 3];
    let mut count = 0usize;
    let mut class = None;
    let attributes = if header.count.get() == 0 {
        4
    } else {
        [4, 3].into_iter().find(|attributes| {
            let mut view = View::over_retained(before);
            view.seek(start)
                .and_then(|()| instruction(&mut view, *attributes))
                .is_some()
        })?
    };
    let mut offset = start;
    while offset < end {
        let mut row_view = View::over_retained(before);
        row_view.seek(offset)?;
        let row = instruction(&mut row_view, attributes)
            .filter(|row| row.class.is_none() || class.is_none() || row.class == class);
        if let Some(row) = row {
            count = count.checked_add(1)?;
            (count <= header.count.get()).then_some(())?;
            class = class.or(row.class);
            let slot = match row.kind {
                5104 => Some(0),
                5528 => Some(1),
                5538 => Some(2),
                _ => None,
            };
            if let Some(slot) = slot {
                let value = values.get_mut(slot)?;
                value.is_none().then_some(())?;
                *value = Some(row.value);
            }
            offset = row.end;
        } else if offset == start {
            return None;
        } else {
            offset = offset.checked_add(1)?;
        }
        while offset < end && before.get(offset.checked_sub(1)?) != Some(&0xe3) {
            offset = offset.checked_add(1)?;
        }
    }
    (count == header.count.get()).then_some(())?;
    let [diameter, point, length] = values;
    let (position, direction) = if let Some(length) = length {
        (length > 0.0).then_some(())?;
        let end = if point.is_some() {
            let diameter = diameter.filter(|diameter| *diameter > 0.0)?;
            sub(origin, scale(x, diameter / 2.0))
        } else {
            origin
        };
        (add(end, scale(y, length)), scale(y, -1.0))
    } else {
        point.is_none().then_some(())?;
        (origin, z)
    };
    Some(HolePlace {
        feature_id: key,
        position: FinitePoint3::new(Point3::from(position))?,
        direction: NonzeroVector3::new(Vector3::from(direction))?,
    })
}

pub(crate) fn hole_places(payload: &[u8]) -> Vec<HolePlace> {
    read_array(payload).unwrap_or_default()
}

fn read_array(payload: &[u8]) -> Option<Vec<HolePlace>> {
    let array = find(payload, ARRAY)?;
    let start = array.checked_add(ARRAY.len())?;
    find_from(payload, ARRAY, start).is_none().then_some(())?;
    let end = find_from(payload, NEXT_ARRAY, start).unwrap_or(payload.len());
    let data = payload.get(..end)?;
    let mut view = View::over_retained(data);
    view.seek(start)?;
    if view.unread().first() == Some(&0xf4) {
        view.skip(1)?;
        compact(&mut view)?;
    } else {
        consume_if(&mut view, 0xf2)?;
    }
    let header = array_header(&mut view, compact).ok()?;
    expect(&mut view, &[0xe3, 0xf7, 0x03])?;
    let key = head(&mut view)?;
    let mut heads = vec![(key, view.position(), view.position())];
    for offset in view.position()..data.len() {
        if data.get(offset) != Some(&0xe3) {
            continue;
        }
        let mut candidate = View::over_retained(data);
        candidate.seek(offset.checked_add(1)?)?;
        if let Some(key) = head(&mut candidate) {
            (heads.len() < header.count.get()).then_some(())?;
            heads.push((key, offset, candidate.position()));
        }
    }
    let keys = heads
        .iter()
        .map(|(key, _, _)| *key)
        .collect::<BTreeSet<_>>();
    (heads.len() == header.count.get() && keys.len() == header.count.get()).then_some(())?;
    let ends = heads
        .iter()
        .skip(1)
        .map(|(_, start, _)| *start)
        .chain(std::iter::once(end));
    Some(
        heads
            .iter()
            .zip(ends)
            .filter_map(|((key, _, body), end)| placement(data.get(*body..end)?, *key))
            .collect(),
    )
}

#[cfg(test)]
mod tests;
