// SPDX-License-Identifier: Apache-2.0
//! A generated design whose one timeline item is a Fold along several lines.

use super::operand_records::{append_group, append_parameter, Parameter};
use super::push_reference_u64;
use super::record_archive::RecordArchive;

const FOLD_GUID: &str = "1CF7B9E3-5DB6-4F9D-A131-6DE7535BFF52";
const LINE_GUID: &str = "5A1BF548-241F-46FD-9FB5-E4B05126EB9D";
const BEND_LINE_GUID: &str = "88277BC9-C80C-4758-9AD4-DE6CCBEA220A";
const LINE_ROLE: u32 = 0x21;
const SCOPE: u32 = 1500;

/// One bend line.
#[derive(Clone, Copy)]
pub(crate) struct Line {
    /// The record that selects the sketch line.
    pub(crate) pick: u32,
    pub(crate) degrees: f64,
    pub(crate) position: u32,
}

/// The bend-line records of a Fold.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Links {
    /// Each names the angle owner after its line group.
    Agreeing,
    /// The scope names none.
    Missing,
    /// Each names the angle owner of the next line, the last that of the first.
    Shifted,
}

/// An archive whose one timeline item is a Fold along `lines`, in the order in
/// which they were added.
pub(crate) fn f3d_with_fold(smbh: &[u8], lines: &[Line], links: Links) -> Vec<u8> {
    let mut records = RecordArchive::new();
    let mut references = Vec::new();
    for (group, line) in (1600..).step_by(10).zip(lines) {
        references.extend([group, line.pick, group + 5]);
    }
    let mut body = vec![0; 64];
    if links != Links::Missing {
        let count = u32::try_from(lines.len()).expect("line count");
        body.extend_from_slice(&count.to_le_bytes());
        for (group, _) in (1600..).step_by(10).zip(lines) {
            push_reference_u64(&mut body, group + 8);
        }
    }
    records.append_scope((FOLD_GUID, 2), SCOPE, &body, &references, "Fold");
    let mut owners = references
        .iter()
        .skip(2)
        .step_by(3)
        .copied()
        .collect::<Vec<_>>();
    if links == Links::Shifted {
        owners.rotate_left(1);
    }
    for ((group, owner), line) in (1600..).step_by(10).zip(owners).zip(lines) {
        if links != Links::Missing {
            let mut link = vec![0; 10];
            link.extend_from_slice(&[1, 0]);
            link.extend_from_slice(&line.position.to_le_bytes());
            push_reference_u64(&mut link, u64::from(owner));
            push_reference_u64(&mut link, u64::from(group));
            records.append_unpaired((BEND_LINE_GUID, 0), group + 8, &link);
        }
    }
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
