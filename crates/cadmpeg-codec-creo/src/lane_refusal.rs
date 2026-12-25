// SPDX-License-Identifier: Apache-2.0
//! Sink for carrier records whose lanes the IR carrier refuses.

use cadmpeg_core::text::write_separated;

#[derive(Debug, Default)]
pub(crate) struct LaneRefusals {
    records: Vec<String>,
}

pub(crate) struct LaneRefusalContext<'record, 'sink> {
    pub(crate) record: &'record dyn std::fmt::Display,
    pub(crate) refusals: &'sink mut LaneRefusals,
}

pub(crate) struct JoinedLaneRecords<'a>(pub(crate) &'a [String]);

impl std::fmt::Display for JoinedLaneRecords<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write_separated(formatter, self.0, "; ", |formatter, record| {
            formatter.write_str(record)
        })
    }
}

impl<'record, 'sink> LaneRefusalContext<'record, 'sink> {
    pub(crate) fn new(
        record: &'record dyn std::fmt::Display,
        refusals: &'sink mut LaneRefusals,
    ) -> Self {
        Self { record, refusals }
    }
}

impl LaneRefusals {
    pub(crate) fn new() -> Self {
        Self {
            records: Vec::new(),
        }
    }

    pub(crate) fn note(&mut self, record: impl std::fmt::Display, reason: &dyn std::fmt::Display) {
        self.records.push(format!("{record}: {reason}"));
    }

    pub(crate) fn take_records(&mut self) -> Vec<String> {
        std::mem::take(&mut self.records)
    }
}
