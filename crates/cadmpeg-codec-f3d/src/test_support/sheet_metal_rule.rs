// SPDX-License-Identifier: Apache-2.0
//! Sheet-metal rule records in the layout of `docs/formats/f3d.md` §3.1.

use super::{indexed_header, lp_ascii, lp_utf16};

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
    /// The value of the gap entry, whose expression is not `Thickness`.
    pub(crate) gap: f64,
    /// The display name, which closes a version-1 rule together with the empty
    /// run of the settings records that name the rule.
    pub(crate) name: Option<&'static str>,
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
            gap: 0.07,
            name: None,
        }
    }

    /// Write the rule record and, after it, the allowance record of a
    /// version-1 rule, which has no paired header.
    pub(crate) fn write(self, bytes: &mut Vec<u8>) {
        indexed_header(bytes, *b"000", self.index);
        bytes.extend(self.body());
        indexed_header(bytes, *b"001", self.index);
        if self.version == 1 {
            indexed_header(bytes, *b"002", self.allowance_index);
            bytes.extend(self.allowance_body());
        }
    }

    /// The bytes of the rule record between its headers.
    pub(crate) fn body(self) -> Vec<u8> {
        let mut bytes = vec![0; 10];
        if self.version == 0 {
            bytes.extend(1_u32.to_le_bytes());
            reference(&mut bytes, 30);
        }
        bytes.extend(3_u32.to_le_bytes());
        entry(&mut bytes, "Thickness", self.thickness);
        if self.version == 0 {
            bytes.push(0);
        }
        for (expression, value) in [
            ("5 mm", self.bend_radius),
            ("Thickness * 0.5", self.thickness * 0.5),
            ("Thickness * 2.0", self.thickness * 2.0),
        ] {
            entry(&mut bytes, expression, value);
        }
        bytes.extend(0_u32.to_le_bytes());
        entry(&mut bytes, "Thickness", self.thickness);
        let uuid = "00000000-0000-0000-0000-000000000000";
        if self.version == 1 {
            for _ in 0..5 {
                lp_ascii(&mut bytes, uuid);
            }
        }
        bytes.extend(0_u32.to_le_bytes());
        bytes.extend(3_u32.to_le_bytes());
        entry(&mut bytes, "Thickness * 4.0", self.thickness * 4.0);
        if self.version == 0 {
            lp_utf16(&mut bytes, uuid);
            bytes.extend(self.k_factor.to_le_bytes());
            lp_utf16(&mut bytes, "Alloy");
            entry(&mut bytes, "0.7 mm", self.gap);
            lp_utf16(&mut bytes, self.name.unwrap_or("Alloy (mm)"));
            entry(&mut bytes, "1.25 mm", self.thickness);
            reference(&mut bytes, 62);
        } else {
            lp_utf16(&mut bytes, "");
            lp_utf16(&mut bytes, "Alloy");
            entry(&mut bytes, "0.7 mm", self.gap);
            entry(&mut bytes, "1.25 mm", self.thickness);
            reference(&mut bytes, 62);
            reference(&mut bytes, self.allowance_index);
            if let Some(name) = self.name {
                lp_utf16(&mut bytes, "mm");
                bytes.push(0);
                lp_utf16(&mut bytes, uuid);
                lp_utf16(&mut bytes, name);
                bytes.extend(0_u32.to_le_bytes());
            }
        }
        bytes
    }

    /// The bytes of the allowance record after its header.
    pub(crate) fn allowance_body(self) -> Vec<u8> {
        let mut bytes = vec![0; 10];
        bytes.extend(self.k_factor.to_le_bytes());
        bytes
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
