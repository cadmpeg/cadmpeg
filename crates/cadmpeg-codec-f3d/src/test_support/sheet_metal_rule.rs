// SPDX-License-Identifier: Apache-2.0
//! Sheet-metal rule records in the layout of `docs/formats/f3d.md` §3.1.

use super::{indexed_header, lp_utf16};

pub(crate) const RULE_GUID: &str = "B42ED662-8999-4C1B-A744-759D1D446D55";
pub(crate) const ALLOWANCE_GUID: &str = "B4439D38-AFFE-464E-A4CB-CD6620BEBB78";

/// A rule record, and the bend-allowance record that follows a version-1 rule.
#[derive(Clone, Copy)]
pub(crate) struct Rule {
    pub(crate) version: u32,
    pub(crate) index: u32,
    pub(crate) allowance_index: u32,
    pub(crate) bend_radius: f64,
    pub(crate) thickness: f64,
    pub(crate) k_factor: f64,
    /// The number of material trailers.
    pub(crate) trailers: usize,
}

impl Rule {
    pub(crate) fn new(version: u32) -> Self {
        Self {
            version,
            index: 60,
            allowance_index: 61,
            bend_radius: 0.5,
            thickness: 0.125,
            k_factor: 0.3,
            trailers: 1,
        }
    }

    pub(crate) fn write(self, bytes: &mut Vec<u8>) {
        indexed_header(bytes, *b"000", self.index);
        bytes.extend([0; 10]);
        if self.version == 0 {
            bytes.extend(1_u32.to_le_bytes());
            reference(bytes, 30);
        }
        bytes.extend(3_u32.to_le_bytes());
        for (expression, value) in [
            ("Thickness", self.thickness),
            ("5 mm", self.bend_radius),
            ("Thickness * 0.5", self.thickness * 0.5),
            ("Thickness * 2.0", self.thickness * 2.0),
        ] {
            entry(bytes, expression, value);
        }
        bytes.extend(0_u32.to_le_bytes());
        for _ in 0..self.trailers {
            if self.version == 0 {
                bytes.extend(self.k_factor.to_le_bytes());
            } else {
                entry(bytes, "Thickness * 4.0", self.thickness * 4.0);
                bytes.extend(0_u32.to_le_bytes());
            }
            lp_utf16(bytes, "Alloy");
            entry(bytes, "Thickness", self.thickness);
            if self.version == 1 {
                entry(bytes, "1.25 mm", self.thickness);
                reference(bytes, 62);
                reference(bytes, self.allowance_index);
            }
        }
        indexed_header(bytes, *b"001", self.index);
        if self.version == 1 {
            indexed_header(bytes, *b"002", self.allowance_index);
            bytes.extend([0; 10]);
            bytes.extend(self.k_factor.to_le_bytes());
            indexed_header(bytes, *b"001", self.allowance_index);
        }
    }
}

fn entry(bytes: &mut Vec<u8>, expression: &str, value: f64) {
    lp_utf16(bytes, expression);
    bytes.extend(value.to_le_bytes());
}

fn reference(bytes: &mut Vec<u8>, index: u32) {
    bytes.push(1);
    bytes.extend(u64::from(index).to_le_bytes());
    bytes.extend([0, 0]);
}
