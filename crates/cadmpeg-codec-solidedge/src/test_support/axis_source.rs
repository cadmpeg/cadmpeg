// SPDX-License-Identifier: Apache-2.0
//! Synthetic revolves and helices with an axis that names its source
//! (`docs/formats/solidedge.md` §6.4).

use super::legacy;
use super::{
    curve_body, feature_with_groups, number_profile_classes, part_body_with_profile, profile_group,
    put_reals, slot_object, Member2d, Object, ProfileFrame, Slot, EXTENT_CLASSES, EXTENT_SET,
};

pub(crate) const REVOLVE: &str = "JMRevolvedProtrusionFunction";
pub(crate) const HELIX: &str = "JMHelixProtrusionFunction";
/// The object of the first profile member; the next members follow it.
pub(crate) const FIRST_MEMBER: u32 = 200;
/// The first object of [`AxisDocument::objects`]; the next ones follow it.
pub(crate) const FIRST_OBJECT: u32 = 700;
const AXIS_OBJECT: u32 = 400;
const SLOT_OBJECT: u32 = 600;

const PLANE_FORM: u16 = 0;
const LINE_FORM: u16 = 8;
const CIRCLE_FORM: u16 = 9;
const AXIS_FORM: u16 = 16;
const PROXY_FORM: u16 = 18;

const LINE_MARKER: [u8; 19] = [
    0x02, 0xC0, 0x13, 0x4E, 0x2D, 0xD1, 0xD3, 0xCD, 0x11, 0x8A, 0xEA, 0x08, 0x00, 0x36, 0x01, 0xB4,
    0x4A, 0x00, 0x00,
];

/// The class identifier that starts a source block. The full form of an axis
/// object repeats it in a later block that is no source block.
const CLASS_ID: [u8; 16] = [
    0xD0, 0x81, 0x00, 0xD6, 0x01, 0x12, 0xCE, 0x11, 0x8E, 0x3B, 0x08, 0x00, 0x36, 0x01, 0xEC, 0x31,
];
const LATER_BLOCK_FROM_END: usize = 96;

/// The bytes of a `CLSID_JMRefAxis` object of `len` bytes, frame included, with
/// a source block for each start and source object of `blocks`.
#[derive(Clone)]
pub(crate) struct AxisRecord {
    pub(crate) point: [f64; 3],
    pub(crate) direction: [f64; 3],
    pub(crate) len: usize,
    pub(crate) blocks: Vec<(usize, u32)>,
}

impl AxisRecord {
    /// The full form of 560 bytes, whose source block starts at 244.
    pub(crate) fn naming(source: u32, direction: [f64; 3]) -> Self {
        Self {
            point: [0.0; 3],
            direction,
            len: 560,
            blocks: vec![(244, source)],
        }
    }

    pub(crate) fn bytes(&self) -> Vec<u8> {
        let mut bytes = vec![0_u8; self.len];
        bytes[12] = 3;
        for (index, value) in self.point.iter().chain(&self.direction).enumerate() {
            let at = 13 + 8 * index;
            bytes[at..at + 8].copy_from_slice(&value.to_le_bytes());
        }
        for &(start, source) in &self.blocks {
            let mut block = CLASS_ID.to_vec();
            for word in [0x10, 0x8000_0000, source] {
                block.extend(word.to_le_bytes());
            }
            block.extend([
                0xC0, 0xFD, 0x6A, 0xA1, 0xC5, 0xAE, 0xCD, 0x11, 0x8B, 0xA4, 0x08, 0x00, 0x36, 0x24,
                0xFC, 0x01,
            ]);
            block.extend(0x10_u32.to_le_bytes());
            bytes[start..start + block.len()].copy_from_slice(&block);
        }
        if !self.blocks.is_empty() {
            let mut later = CLASS_ID.to_vec();
            for word in [0_u32, 1, 0x0008_0006] {
                later.extend(word.to_le_bytes());
            }
            let start = self.len - LATER_BLOCK_FROM_END;
            bytes[start..start + later.len()].copy_from_slice(&later);
        }
        bytes
    }
}

/// An object that the profile does not make itself.
#[derive(Clone, Copy)]
pub(crate) enum Extra {
    /// A sketch line that no profile lists.
    Line([f64; 4]),
    Circle([f64; 3]),
    /// A reference plane through a point with a normal.
    Plane([f64; 3], [f64; 3]),
    /// The proxy of a model edge that holds `lines` sketch lines.
    EdgeProxy {
        line: [f64; 4],
        lines: usize,
    },
    /// The proxy of the reference plane object `plane`, with the fifth tag byte
    /// `last`.
    PlaneProxy {
        line: [f64; 4],
        plane: u32,
        last: u8,
    },
}

impl Extra {
    fn object(self, id: u32) -> Object {
        let (form, body) = match self {
            Self::Line(values) => (LINE_FORM, curve_body(&values, 42)),
            Self::Circle(values) => (CIRCLE_FORM, curve_body(&values, 34)),
            Self::Plane(point, normal) => {
                let mut body = vec![0_u8; 100 - 8];
                put_reals(&mut body, 13, &point);
                put_reals(&mut body, 37, &normal);
                (PLANE_FORM, body)
            }
            Self::EdgeProxy { line, lines } => {
                let mut bytes = vec![0_u8; 320];
                bytes[16..21].copy_from_slice(&[0xC8, 0x02, 0x93, 0x42, 0x02]);
                for index in 0..lines {
                    put_line(&mut bytes, 100 + 80 * index, line);
                }
                (PROXY_FORM, bytes[8..].to_vec())
            }
            Self::PlaneProxy { line, plane, last } => {
                let mut bytes = vec![0_u8; 673];
                bytes[8..12].copy_from_slice(&0x8000_0025_u32.to_le_bytes());
                bytes[20..25].copy_from_slice(&[0xC8, 0x04, 0x93, 0x48, last]);
                put_line(&mut bytes, 100, line);
                for slot in [673 - 176, 673 - 148] {
                    for (index, word) in [0x10, 0x8000_0000, plane].into_iter().enumerate() {
                        let at = slot + 4 * index;
                        bytes[at..at + 4].copy_from_slice(&word.to_le_bytes());
                    }
                }
                (PROXY_FORM, bytes[8..].to_vec())
            }
        };
        Object {
            id,
            form,
            flags: 0,
            body,
        }
    }
}

fn put_line(bytes: &mut [u8], at: usize, line: [f64; 4]) {
    let values = at + LINE_MARKER.len();
    bytes[at..values].copy_from_slice(&LINE_MARKER);
    for (index, value) in line.into_iter().enumerate() {
        let start = values + 8 * index;
        bytes[start..start + 8].copy_from_slice(&value.to_le_bytes());
    }
}

/// A document with one revolve or helix, object 10.
pub(crate) struct AxisDocument<'a> {
    pub(crate) function: &'a str,
    pub(crate) frame: &'a ProfileFrame,
    pub(crate) members: &'a [Member2d],
    pub(crate) axis: AxisRecord,
    pub(crate) objects: &'a [Extra],
    /// The extent kind of a revolve, and the start end of a helix.
    pub(crate) selector: f64,
    /// Whether the classes have their older names (§4.2).
    pub(crate) older: bool,
}

impl AxisDocument<'_> {
    pub(crate) fn bytes(&self) -> Vec<u8> {
        let helix = self.function == HELIX;
        let (profile_after, axis_after) = if helix { (128, 68) } else { (72, 184) };
        let slots = if helix {
            vec![
                (96, self.selector),
                (156, 13.0),
                (184, 0.02),
                (212, 0.005),
                (240, 4.0),
                (268, 2.0),
            ]
        } else {
            vec![
                (100, self.selector),
                (128, 2.0),
                (212, std::f64::consts::FRAC_PI_2),
            ]
        };
        let mut body = part_body_with_profile(self.function, profile_after, EXTENT_SET + 1);
        let end = body.len() - profile_after - 4;
        body.resize(end + if helix { 524 } else { 220 }, 0);
        let mut extra = profile_group(EXTENT_SET, self.frame, 1, FIRST_MEMBER, self.members);
        let mut classes = if self.older {
            legacy::classes(&EXTENT_CLASSES)
        } else {
            EXTENT_CLASSES.to_vec()
        };
        number_profile_classes(&mut extra, &mut classes);
        extra.push(Object {
            id: AXIS_OBJECT,
            form: AXIS_FORM,
            flags: 0,
            body: self.axis.bytes()[8..].to_vec(),
        });
        let mut name = |after: usize, id: u32| {
            body[end + after..end + after + 4].copy_from_slice(&id.to_le_bytes());
        };
        name(axis_after, AXIS_OBJECT);
        for (id, (after, value)) in (SLOT_OBJECT..).zip(slots) {
            name(after, id);
            extra.extend(slot_object(id, Slot::Double(value)));
        }
        for (id, object) in (FIRST_OBJECT..).zip(self.objects) {
            extra.push(object.object(id));
        }
        feature_with_groups(body, extra, &classes)
    }
}
