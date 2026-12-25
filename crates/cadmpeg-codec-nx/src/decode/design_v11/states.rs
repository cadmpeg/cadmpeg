// SPDX-License-Identifier: Apache-2.0
//! The stored Parasolid states of an NX part (§3.1 Stored states).
//!
//! Each mark of a Deltas stream stores a kernel state of the part. The state
//! of the current mark is the partition, which the document holds, and a
//! state with no topology gives a design evaluation nothing. The decoder
//! composes no other mark into a design evaluation, so each of those states
//! stays in its native record and is charged by name.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::report::loss::LossNote;

use crate::loss::NxLossCode;
use crate::native::operation::History;
use crate::native::parasolid::deltas_metadata::stored_states;

#[cfg(test)]
mod tests;

/// Charges each stored Parasolid state of `ir` by its mark, except the marks
/// that `history` states as redundant.
pub(in crate::decode) fn charge(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &CadIr,
    history: &History,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let Some(namespace) = ir.native.own(token) else {
        return Ok(());
    };
    let mut states = stored_states(ctx, namespace)?;
    states.retain(|state| {
        !usize::try_from(state.stream_ordinal)
            .is_ok_and(|stream| history.redundant_marks.contains(&(stream, state.xmt)))
    });
    if states.is_empty() {
        return Ok(());
    }
    let named = states
        .iter()
        .map(|state| {
            let direction = if state.forward { "forward" } else { "backward" };
            format!("{} (mark {}, {direction})", state.id, state.identifier)
        })
        .collect::<Vec<_>>();
    losses.push(NxLossCode::StoredStateUnread.note(format!(
        "NX stores {} Parasolid state(s) with topology, other than the current state, as Deltas marks; the decoder composes no mark into a design evaluation, and each stays in its native record: {}",
        named.len(),
        named.join(", ")
    )));
    Ok(())
}
