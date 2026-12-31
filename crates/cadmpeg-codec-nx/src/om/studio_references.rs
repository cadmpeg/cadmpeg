// SPDX-License-Identifier: Apache-2.0
//! Exact post-branch storage references in a bounded Studio Surface record.

use super::core_reader::Reader;
use super::operation_record::OperationPayload;
use super::reference_index::PayloadIndexToken;
use super::surface_branches::surface_feature_payload_branches;
use super::surface_envelope::surface_feature_payload_references;
use cadmpeg_core::decode::{u64_from_index, DecodeContext};

const PREFIX: [u8; 22] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 4, 2, 1, 1, 1, 5, 1, 1, 1, 1, 1, 9,
];
const SUFFIX: [u8; 36] = [
    1, 5, 0xff, 0xff, 0xff, 0xff, 0x15, 1, 0x10, 4, 4, 2, 2, 0xa0, 0x5a, 0x50, 8, 8, 2, 2, 1, 1, 1,
    1, 2, 2, 1, 5, 0x2f, 0xa4, 0x7a, 0xe1, 0x47, 0xae, 0x14, 0x7b,
];

pub(crate) fn studio_post_branch_references(
    _ctxx: &DecodeContext<'_>,
    record: OperationPayload<'_>,
) -> Option<[(PayloadIndexToken, u64); 8]> {
    if record.name() != "Studio Surface" {
        return None;
    }
    let envelope = surface_feature_payload_references(record)?;
    let group = surface_feature_payload_branches(record)?;
    let branches = group.into_branches();
    let origin = u64_from_index(record.payload_offset());
    let start = branches.last()?.end_offset().checked_add(8)?;
    let mut r = Reader {
        bytes: record.payload(),
        at: usize::try_from(start.checked_sub(origin)?).ok()?,
    };
    r.fixed(&PREFIX)?;
    let first_at = crate::om::checked_relocate(origin, r.at)?;
    let first = r.payload().filter(|token| token.value() != 0)?;
    let mut references = [(first, first_at); 8];
    for reference in &mut references[1..] {
        let at = crate::om::checked_relocate(origin, r.at)?;
        let token = r.payload().filter(|token| token.value() != 0)?;
        *reference = (token, at);
    }
    r.fixed(&SUFFIX)?;
    if crate::om::checked_relocate(origin, r.at)?.checked_add(10)? != envelope.references()[11].1 {
        return None;
    }
    Some(references)
}
