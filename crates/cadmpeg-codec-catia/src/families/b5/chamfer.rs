// SPDX-License-Identifier: Apache-2.0
//! Object-id class-`3b` chamfer syntax and native source records.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::families::chamfer::ChamferParameters;
use crate::families::object_frames::object_stream_frames;
use crate::wire::bytes::read_f64_array;
use crate::wire::object_reference::ObjectReference;

pub(crate) struct B5Chamfer {
    pub(crate) pos: usize,
    pub(crate) end: usize,
    pub(crate) object_id: u32,
    pub(crate) references: [ObjectReference; 5],
    pub(crate) parameters: ChamferParameters,
}

pub(crate) fn payload(bytes: &[u8]) -> Option<([ObjectReference; 5], ChamferParameters)> {
    if bytes.first() != Some(&0x85) {
        return None;
    }
    let mut at = 1;
    let references = [
        ObjectReference::read(bytes, &mut at)?,
        ObjectReference::read(bytes, &mut at)?,
        ObjectReference::read(bytes, &mut at)?,
        ObjectReference::read(bytes, &mut at)?,
        ObjectReference::read(bytes, &mut at)?,
    ];
    if bytes.len().checked_sub(at)? != 22 {
        return None;
    }
    let floats_at = at.checked_add(6)?;
    let controls = bytes.get(at..floats_at)?.try_into().ok()?;
    let parameters = ChamferParameters::decode(controls, read_f64_array::<2>(bytes, floats_at)?)?;
    Some((references, parameters))
}

pub(crate) fn records(bytes: &[u8]) -> Vec<B5Chamfer> {
    let mut records = Vec::new();
    for frame in object_stream_frames(bytes) {
        if frame.family != 0xb5 || frame.class != 0x3b {
            continue;
        }
        let Some((references, parameters)) = frame.payload(bytes).and_then(payload) else {
            continue;
        };
        records.push(B5Chamfer {
            pos: frame.start,
            end: frame.end,
            object_id: frame.object_id,
            references,
            parameters,
        });
    }
    records
}
