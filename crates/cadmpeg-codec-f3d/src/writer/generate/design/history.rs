// SPDX-License-Identifier: Apache-2.0
//! The ASM history that installs the current bodies (f3d.md §3.1, "History
//! of a Base Feature" and "History states"; asm.md §3): a root state and one
//! state for each item that commits a state, whose one bulletin board inserts
//! the entity slots of the item's result body that no earlier state holds. A
//! Base Feature commits one state that inserts every entity slot of the
//! solved model except slot `0`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_asm::sab::{Record, Token};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::ListedExportLoss;
use cadmpeg_ir::report::loss::LossNote;

use crate::writer::generate::native_bytes::{
    native_i64, native_ident, native_ref, native_subident,
};

pub(super) const ROOT_STATE: u32 = 2;
pub(super) const HEAD_STATE: u32 = 3;
pub(super) const NULL_STATE: u32 = u32::MAX;
/// The preamble's `history_entry_count`: `1`, the least value the field
/// stores. asm-open-items.md HS-02 leaves open what it counts.
const HISTORY_ENTRY_COUNT: i64 = 1;
const SNAPSHOT_FLAGS: u64 = 2;
use crate::design::parameters::DESIGN_LENGTH_TO_MILLIMETRE as SNAPSHOT_SCALE;

pub(in crate::writer::generate) fn with_insertion_history(
    smbh: &[u8],
    states: &[usize],
) -> Result<(Vec<u8>, Vec<LossNote>), CodecError> {
    let framed = cadmpeg_asm::edit::AsmEditSet::frame(smbh)?;
    let (boards, unreached) = boards(framed.records(), states)?;
    let mut notes = Vec::new();
    notes.extend(ListedExportLoss::RecordResidualUnavailable.note(
        "F3D",
        &format!("writes history_entry_count {HISTORY_ENTRY_COUNT}, the least value the field stores, which asm-open-items.md HS-02 leaves open"),
        ["the history_stream record of the B-rep stream (its history_entry_count)"],
    ));
    notes.extend(ListedExportLoss::RecordResidualUnavailable.note(
        "F3D",
        "inserts these ASM records in the bulletin board of the first history state after the root state: no result body reaches them, and f3d.md §3.1 states the records of a state only as the records of its body",
        unreached
            .iter()
            .filter_map(|&index| framed.records().get(index))
            .map(|record| format!("ASM record {} ({})", record.index, record.name)),
    ));
    let mut bytes = model_part(smbh)?.to_vec();
    let root = i64::from(ROOT_STATE);
    let count = i64::try_from(boards.len())
        .map_err(|_| CodecError::NotImplemented("history state count exceeds i64".into()))?;
    let head = root
        .checked_add(count)
        .ok_or_else(|| CodecError::NotImplemented("history state count exceeds i64".into()))?;
    // Node `n` is the state `head - n / 2` for even `n` and `root + n / 2`
    // for odd `n`; the records stand in node order (f3d.md §3.1, "History
    // chain").
    let order = node_order(root, head);
    let node = |state: i64| -> i64 {
        order
            .iter()
            .position(|&at| at == state)
            .and_then(|at| i64::try_from(at).ok())
            .unwrap_or(-1)
    };
    for part in ["Begin", "of", "ASM", "History"] {
        native_subident(&mut bytes, part)?;
    }
    native_ident(&mut bytes, "Data")?;
    native_ident(&mut bytes, "history_stream")?;
    for value in [head, head, 0, HISTORY_ENTRY_COUNT] {
        native_i64(&mut bytes, value);
    }
    for reference in [-1, 0, node(root), -1] {
        native_ref(&mut bytes, reference);
    }
    bytes.push(0x11);
    for &state in &order {
        let next_state = state.checked_add(1).map_or(-1, node);
        let prev_state = state.checked_sub(1).map_or(-1, node);
        delta_state(&mut bytes, state, [next_state, prev_state, node(state)])?;
        if let Some(slots) = state
            .checked_sub(root)
            .and_then(|delta| delta.checked_sub(1))
            .and_then(|delta| usize::try_from(delta).ok())
            .and_then(|at| boards.get(at))
        {
            native_i64(&mut bytes, 1);
            native_ref(&mut bytes, node(state));
            native_i64(&mut bytes, 2);
            for &slot in slots {
                native_i64(&mut bytes, 1);
                native_ref(&mut bytes, -1);
                native_ref(&mut bytes, slot);
            }
            native_i64(&mut bytes, 0);
        }
        end_state(&mut bytes);
    }
    for part in ["End", "of", "ASM", "History"] {
        native_subident(&mut bytes, part)?;
    }
    native_ident(&mut bytes, "Section")?;
    bytes.push(0x11);
    for part in ["End", "of", "ASM"] {
        native_subident(&mut bytes, part)?;
    }
    native_ident(&mut bytes, "data")?;
    Ok((bytes, notes))
}

fn node_order(root: i64, head: i64) -> Vec<i64> {
    let (mut low, mut high) = (root, head);
    let mut order = Vec::new();
    while low <= high {
        order.push(high);
        if low < high {
            order.push(low);
        }
        let (Some(next_high), Some(next_low)) = (high.checked_sub(1), low.checked_add(1)) else {
            break;
        };
        high = next_high;
        low = next_low;
    }
    order
}

fn boards(records: &[Record], states: &[usize]) -> Result<(Vec<Vec<i64>>, Vec<usize>), CodecError> {
    let slots = records.len();
    let slot = |index: usize| {
        i64::try_from(index)
            .map_err(|_| CodecError::NotImplemented("ASM record count exceeds i64".into()))
    };
    if states.len() <= 1 {
        return Ok((
            vec![(1..slots).map(slot).collect::<Result<_, _>>()?],
            Vec::new(),
        ));
    }
    let bodies = records
        .iter()
        .filter(|record| record.name == "body")
        .map(|record| record.index)
        .collect::<Vec<_>>();
    let mut owner = vec![None::<usize>; records.len()];
    for (state, &body) in states.iter().enumerate() {
        let start = bodies.get(body).copied();
        debug_assert!(
            start.is_some(),
            "the B-rep stream writes one body record for each body of the design, in the design's body order, and each state names one of those bodies"
        );
        let start =
            start.ok_or_else(|| CodecError::malformed(format_args!("no ASM body {body}")))?;
        let mut stack = vec![start];
        while let Some(index) = stack.pop() {
            if owner.get(index).copied().flatten().is_some() {
                continue;
            }
            let record = records.get(index);
            debug_assert!(
                record.is_some(),
                "each reference of the B-rep stream names one of its records"
            );
            let record = record
                .ok_or_else(|| CodecError::malformed(format_args!("ASM reference {index}")))?;
            owner[index] = Some(state);
            for token in record.tokens.iter() {
                let Token::Ref(reference) = token else {
                    continue;
                };
                let Ok(reference) = usize::try_from(*reference) else {
                    continue;
                };
                if reference != 0 && !bodies.contains(&reference) {
                    stack.push(reference);
                }
            }
        }
    }
    let mut boards = vec![Vec::new(); states.len()];
    let mut unreached = Vec::new();
    for (index, state) in owner.into_iter().enumerate().skip(1) {
        if state.is_none() {
            unreached.push(index);
        }
        boards[state.unwrap_or(0)].push(slot(index)?);
    }
    Ok((boards, unreached))
}

/// The snapshot stream of a Base Feature design from `stream`, a B-rep
/// stream written with no history whose body carries no name: its records,
/// the flags word `2`, `scale` `10.0`, and `End-of-ASM-data` (f3d.md §3.1,
/// "Archive members of a Base Feature design").
pub(in crate::writer::generate) fn snapshot(stream: &[u8]) -> Result<Vec<u8>, CodecError> {
    let mut bytes = model_part(stream)?.to_vec();
    for part in ["End", "of", "ASM"] {
        native_subident(&mut bytes, part)?;
    }
    native_ident(&mut bytes, "data")?;
    with_header(&bytes, SNAPSHOT_FLAGS, SNAPSHOT_SCALE)
}

fn model_part(stream: &[u8]) -> Result<&[u8], CodecError> {
    let mut empty_tail = Vec::new();
    native_ident(&mut empty_tail, "delta_state")?;
    stream.strip_suffix(empty_tail.as_slice()).ok_or_else(|| {
        CodecError::Malformed(
            "the generated B-rep stream does not end with an empty history tail".into(),
        )
    })
}

/// A `delta_state` header: its identity, the constants `1` and `0`, the
/// previous, next and node references, `-1`, `0`, and the false sentinel.
fn delta_state(bytes: &mut Vec<u8>, state: i64, links: [i64; 3]) -> Result<(), CodecError> {
    native_ident(bytes, "delta_state")?;
    for value in [state, 1, 0] {
        native_i64(bytes, value);
    }
    for reference in links.into_iter().chain([-1, 0]) {
        native_ref(bytes, reference);
    }
    bytes.push(0x0b);
    Ok(())
}

fn end_state(bytes: &mut Vec<u8>) {
    native_i64(bytes, 0);
    native_i64(bytes, 0);
    bytes.push(0x11);
}

/// `stream`, a binary ASM stream, with its header flags word and its
/// `scale` replaced (asm.md §1): the flags word at offset 39, and the f64
/// after the product, version and date strings.
pub(in crate::writer::generate) fn with_header(
    stream: &[u8],
    flags: u64,
    scale: f64,
) -> Result<Vec<u8>, CodecError> {
    const MAGIC: &[u8] = b"ASM BinaryFile8";
    const FLAGS: usize = 39;
    const FLAGS_END: usize = FLAGS + 8;
    const STRING: u8 = 0x07;
    const DOUBLE: u8 = 0x06;
    let malformed = || CodecError::Malformed("the generated B-rep stream header".into());
    if !stream.starts_with(MAGIC) {
        return Err(malformed());
    }
    let mut at = FLAGS_END;
    for _ in 0..3 {
        if stream.get(at) != Some(&STRING) {
            return Err(malformed());
        }
        let length_at = at.checked_add(1).ok_or_else(malformed)?;
        let length = usize::from(*stream.get(length_at).ok_or_else(malformed)?);
        at = at
            .checked_add(2)
            .and_then(|next| next.checked_add(length))
            .ok_or_else(malformed)?;
    }
    let scale_start = at.checked_add(1).ok_or_else(malformed)?;
    let scale_end = at.checked_add(9).ok_or_else(malformed)?;
    if stream.get(at) != Some(&DOUBLE) || stream.len() < scale_end {
        return Err(malformed());
    }
    let mut out = stream.to_vec();
    cadmpeg_core::bytes::overwrite(&mut out, FLAGS, &flags.to_le_bytes())
        .map_err(|_| malformed())?;
    cadmpeg_core::bytes::overwrite(&mut out, scale_start, &scale.to_le_bytes())
        .map_err(|_| malformed())?;
    Ok(out)
}
