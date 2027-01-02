// SPDX-License-Identifier: Apache-2.0
//! The coordinate systems on which the `SKETCH` operations of a
//! feature-history section lie.
//!
//! `siemens_nx.md` §7.1 "**Owned features.**" states them.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

use super::operation_record::OperationPayload;
use super::pattern_members::History;

/// The `DATUM_CSYS` of each of `operations` that is a `SKETCH`, as its position
/// in the list. It is the first of the features that the sketch is made from.
pub(crate) fn sketch_frames(
    section: &[u8],
    operations: &[(usize, OperationPayload<'_>)],
) -> Vec<Option<usize>> {
    let is_sketch = |payload: &OperationPayload<'_>| payload.name() == "SKETCH";
    let history = operations
        .iter()
        .any(|(_, payload)| is_sketch(payload))
        .then(|| History::read(section, operations))
        .flatten();
    let Some(history) = history else {
        return operations.iter().map(|_| None).collect();
    };
    operations
        .iter()
        .enumerate()
        .map(|(at, (_, payload))| {
            is_sketch(payload).then_some(())?;
            let frame = *history.owned(at)?.inputs.first()?;
            (operations.get(frame)?.1.name() == "DATUM_CSYS").then_some(frame)
        })
        .collect()
}
