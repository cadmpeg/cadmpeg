// SPDX-License-Identifier: Apache-2.0
//! What a stream with an embedded schema token states at the first node of a
//! type that differs from base 13006.

use super::kind;
use crate::records;

/// The declaration of `kind`, or `None` for a type that the writer states with
/// its base field list.
pub(super) fn of(kind: u16) -> Option<Vec<u8>> {
    let description = match kind {
        kind::INTERSECTION => return records::appended_fields(kind),
        kind::POLYLINE_DATA => "Polyline data",
        kind::PSM_MESH => "PSM Mesh",
        kind::INTEGER_TOOTH => "Integer Tooth",
        kind::INTEGER_COMB => "Integer Comb",
        kind::VECTOR_TOOTH => "Vector Tooth",
        kind::VECTOR_COMB => "Vector Comb",
        kind::POLYLINE => "Polyline",
        kind::MESH => "Mesh",
        kind::INTERSECTION_DATA => "Intersection data",
        _ => return None,
    };
    records::declared_fields(kind, description)
}
