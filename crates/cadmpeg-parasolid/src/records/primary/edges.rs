// SPDX-License-Identifier: Apache-2.0

use super::PrimaryRecords;
use crate::records::node_type;
use crate::xmt::NonNullXmt;
use std::ops::Range;

/// The frame of one type-16 EDGE node.
pub struct EdgeFrame {
    pub(crate) xmt: NonNullXmt,
    pub(crate) range: Range<usize>,
    pub(crate) fixed_fields_at: Option<usize>,
}

impl PrimaryRecords<'_> {
    /// Frames of the type-16 EDGE nodes in stream order.
    pub(crate) fn edge_frames(&self) -> Vec<EdgeFrame> {
        let edges = self
            .records
            .iter()
            .filter(|record| record.definition.kind == node_type::EDGE);
        let unique = cadmpeg_core::decode::unique_keys(edges.clone().map(|record| record.xmt));
        edges
            .map(|record| EdgeFrame {
                xmt: record.xmt,
                range: record.range.clone(),
                fixed_fields_at: if self.matches_base(record) && unique.contains(&record.xmt) {
                    record.fields.first().map(|field| field.start)
                } else {
                    None
                },
            })
            .collect()
    }
}
