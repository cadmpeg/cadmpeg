// SPDX-License-Identifier: Apache-2.0
//! A generated design whose one timeline item is a Fold along several lines.

use super::operand_records::{append_group, append_parameter, Parameter};
use super::record_archive::RecordArchive;

const FOLD_GUID: &str = "1CF7B9E3-5DB6-4F9D-A131-6DE7535BFF52";
const LINE_GUID: &str = "5A1BF548-241F-46FD-9FB5-E4B05126EB9D";
const LINE_ROLE: u32 = 0x21;
const SCOPE: u32 = 1500;

/// One bend line.
#[derive(Clone, Copy)]
pub(crate) struct Line {
    /// The record that selects the sketch line.
    pub(crate) pick: u32,
    pub(crate) degrees: f64,
}

/// An archive whose one timeline item is a Fold along `lines`, in the order in
/// which they were added.
pub(crate) fn f3d_with_fold(smbh: &[u8], lines: &[Line]) -> Vec<u8> {
    let mut records = RecordArchive::new();
    let mut references = Vec::new();
    for (group, line) in (1600..).step_by(10).zip(lines) {
        references.extend([group, line.pick, group + 5]);
    }
    records.append_scope((FOLD_GUID, 2), SCOPE, &[0; 64], &references, "Fold");
    for ((group, ordinal), line) in (1600..).step_by(10).zip(0..).zip(lines) {
        append_group(&mut records, SCOPE, group, LINE_ROLE, line.pick);
        records.append((LINE_GUID, 1), line.pick, &[0; 10], &[]);
        let angle = Parameter {
            source_kind: "BendAngle",
            unit: "deg",
            stated: line.degrees,
            evaluated: line.degrees.to_radians(),
        };
        append_parameter(&mut records, SCOPE, group + 5, ordinal, angle);
    }
    records.finish(smbh, SCOPE)
}
