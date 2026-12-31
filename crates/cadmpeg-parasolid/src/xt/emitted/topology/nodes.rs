// SPDX-License-Identifier: Apache-2.0
//! Topology tables read from the node sequence of a partition or plain stream
//! (`parasolid.md` §2).

use crate::records::PrimaryRecords;

/// The node sequence of `payload`, a transmit stream, when it frames complete
/// records or reaches its terminator.
pub fn sequence(payload: &[u8]) -> Option<PrimaryRecords<'_>> {
    let records = PrimaryRecords::read(payload).ok()??;
    records.has_records_or_terminated().then_some(records)
}
