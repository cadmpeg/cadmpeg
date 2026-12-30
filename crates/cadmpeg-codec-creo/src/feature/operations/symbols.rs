// SPDX-License-Identifier: Apache-2.0
//! Feature-owned symbol sets in `LargeText`.

use crate::psb;
use cadmpeg_core::decode::View;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Value {
    Real(f64),
    Logical(bool),
    Unread,
}

pub(crate) fn parameters(payload: &[u8], owner: u32) -> Option<Vec<(String, Value)>> {
    let sets = (0..payload.len())
        .filter_map(|start| {
            let previous = start.checked_sub(1)?;
            (payload.get(previous) == Some(&0xe3)).then_some(())?;
            let (id, after) = psb::packed_compact_int(payload, start)?;
            let end = after.checked_add(3)?;
            (payload.get(after..end) == Some(&[3, 0xe1, 0])).then_some((start, id, end))
        })
        .collect::<Vec<_>>();
    let mut matches = sets
        .iter()
        .enumerate()
        .filter(|(_, (_, id, _))| *id == owner);
    let (index, (_, _, start)) = matches.next()?;
    matches.next().is_none().then_some(())?;
    let end = sets
        .get(index.checked_add(1)?)
        .map_or(payload.len(), |(start, _, _)| *start);
    let mut view = View::over_retained(payload.get(..end)?);
    view.seek(*start)?;
    if view.unread().first() == Some(&0xf7) {
        view.skip(1)?;
        psb::complete_compact(&mut view)?;
    }
    let header = psb::array_header(&mut view, psb::complete_compact).ok()?;
    let mut parameters = Vec::<(String, Value)>::new();
    while parameters.len() < header.count.get() {
        let relative = view.unread().iter().position(|byte| *byte == 0xe3)?;
        view.skip(relative.checked_add(1)?)?;
        let mut row = view;
        if row.unread().first() == Some(&0xf7) {
            row.skip(1)?;
            psb::complete_compact(&mut row)?;
        }
        let Some(length) = row.unread().iter().take(256).position(|byte| *byte == 0) else {
            continue;
        };
        let name = row.take(length)?;
        if name.is_empty()
            || !name
                .iter()
                .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
        {
            continue;
        }
        let name = std::str::from_utf8(name).ok()?.to_owned();
        if psb::expect(&mut row, &[0, 0x27]).is_none() {
            continue;
        }
        psb::complete_compact(&mut row)?;
        psb::expect(&mut row, &[0xe3])?;
        if parameters.iter().any(|(previous, _)| *previous == name) {
            return None;
        }
        let value = match row.unread().first()? {
            0x32 | 0x35 => value(&mut row)?,
            _ => Value::Unread,
        };
        view.seek(row.position())?;
        parameters.push((name, value));
    }
    Some(parameters)
}

fn value(view: &mut View<'_>) -> Option<Value> {
    let class = view.u8()?;
    let label: &[u8] = match class {
        0x32 => b"\xe0\x02value(d_val)\0",
        0x35 => b"\xe0\x05value(l_val)\0",
        _ => return None,
    };
    if view.unread().starts_with(label) {
        view.skip(label.len())?;
    } else if view.unread().first() == Some(&0xf7) {
        view.skip(1)?;
        psb::complete_compact(view)?;
    }
    let head = view.u8()?;
    if class == 0x35 {
        return match head {
            0 => Some(Value::Logical(false)),
            1 => Some(Value::Logical(true)),
            _ => None,
        };
    }
    let number = if head == 0x0e {
        0.5
    } else {
        crate::scalar::frame_scalar(head, view)?
    };
    number.is_finite().then_some(Value::Real(number))
}
