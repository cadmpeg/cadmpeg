// SPDX-License-Identifier: Apache-2.0
//! Synthetic helical protrusion documents (`docs/formats/solidedge.md` §6.5).

use super::{
    feature_with_groups, number_profile_classes, part_body_with_profile, profile_group, put_reals,
    slot_object, Member2d, ProfileFrame, Slot, EXTENT_CLASSES, EXTENT_SET,
};

/// The first slot object of a helix document.
const SLOT_OBJECT: u32 = 600;

/// The slots of a helical protrusion; lengths are in metres.
#[derive(Clone)]
pub(crate) struct HelixSpec {
    /// The slot that names an object that is not in the cluster.
    pub(crate) unread_slot: Option<usize>,
    pub(crate) axis_point: [f64; 3],
    pub(crate) axis_direction: [f64; 3],
    /// The start-end value: 29 or 30.
    pub(crate) from: f64,
    /// The extent kind.
    pub(crate) kind: f64,
    pub(crate) height: f64,
    pub(crate) pitch: f64,
    pub(crate) turns: f64,
    /// The hand value: 1 or 2.
    pub(crate) hand: f64,
    pub(crate) taper_angle: f64,
    pub(crate) radii: [f64; 2],
    pub(crate) thin_wall_options: Option<[f64; 5]>,
    pub(crate) pitch_options: [f64; 2],
    /// The object the taper-side field names.
    pub(crate) taper_side: Slot,
    /// The `f64` at offset 21 of the first limit object of extent kind 15.
    pub(crate) first_limit_stored: f64,
}

impl Default for HelixSpec {
    fn default() -> Self {
        Self {
            unread_slot: None,
            axis_point: [0.0, 0.0, 0.0],
            axis_direction: [0.0, 1.0, 0.0],
            from: 29.0,
            kind: 13.0,
            height: 0.02,
            pitch: 0.005,
            turns: 4.0,
            hand: 2.0,
            taper_angle: 0.0,
            radii: [0.0; 2],
            thin_wall_options: None,
            pitch_options: [0.0; 2],
            taper_side: Slot::Empty,
            first_limit_stored: 0.0,
        }
    }
}

/// A document with one `JMHelixProtrusionFunction` feature, object 10, whose
/// profile is the group of `members` on `frame` (128 bytes after the name)
/// and whose slots hold `spec`.
pub(crate) fn helix_document(
    frame: &ProfileFrame,
    members: &[Member2d],
    spec: &HelixSpec,
) -> Vec<u8> {
    let mut body = part_body_with_profile("JMHelixProtrusionFunction", 128, EXTENT_SET + 1);
    let end = body.len() - 128 - 4;
    body.resize(end + 520 + 4, 0);
    let mut extra = profile_group(EXTENT_SET, frame, 1, 200, members);
    let mut classes = EXTENT_CLASSES.to_vec();
    number_profile_classes(&mut extra, &mut classes);
    if spec.kind == 15.0 {
        for (after, id) in [(296, 900_u32), (324, 901_u32)] {
            body[end + after..end + after + 4].copy_from_slice(&id.to_le_bytes());
            let mut limit = vec![0; 1004];
            if after == 296 {
                put_reals(&mut limit, 21, &[spec.first_limit_stored]);
            }
            extra.push(super::Object {
                id,
                form: 0,
                flags: 0,
                body: limit,
            });
        }
    }
    if let Some(values) = spec.thin_wall_options {
        body.resize(end + 720, 0);
        for (at, word) in [(624, 0x8000_0010_u32), (628, 5_u32), (632, 0x8000_0000_u32)] {
            body[end + at..end + at + 4].copy_from_slice(&word.to_le_bytes());
        }
        for (index, (after, value)) in [636, 656, 676, 696, 716]
            .into_iter()
            .zip(values)
            .enumerate()
        {
            let id = 950 + u32::try_from(index).expect("thin-wall option index");
            body[end + after..end + after + 4].copy_from_slice(&id.to_le_bytes());
            extra.push(
                slot_object(
                    id,
                    if after == 696 && values[0] != 0.0 {
                        Slot::Dim(value)
                    } else {
                        Slot::Double(value)
                    },
                )
                .expect("thin-wall scalar"),
            );
        }
    }
    let table = [
        (
            68,
            Slot::Axis {
                point: spec.axis_point,
                direction: spec.axis_direction,
            },
        ),
        (96, Slot::Double(spec.from)),
        (156, Slot::Double(spec.kind)),
        (184, Slot::Double(spec.height)),
        (212, Slot::Double(spec.pitch)),
        (240, Slot::Double(spec.turns)),
        (268, Slot::Double(spec.hand)),
        (352, Slot::Double(spec.taper_angle)),
        (380, spec.taper_side),
        (408, Slot::Double(spec.pitch_options[0])),
        (436, Slot::Double(spec.pitch_options[1])),
        (464, Slot::Double(spec.radii[0])),
        (492, Slot::Double(spec.radii[1])),
        (520, Slot::Double(1.0)),
    ];
    for (index, (after, slot)) in table.into_iter().enumerate() {
        let id = SLOT_OBJECT + u32::try_from(index).unwrap();
        if let Some(object) = slot_object(id, slot) {
            let at = end + after;
            body[at..at + 4].copy_from_slice(&id.to_le_bytes());
            extra.push(object);
        }
    }
    if let Some(after) = spec.unread_slot {
        body.resize(body.len().max(end + after + 4), 0);
        if (636..=716).contains(&after) {
            for (at, word) in [(624, 0x8000_0010_u32), (628, 5_u32), (632, 0x8000_0000_u32)] {
                body[end + at..end + at + 4].copy_from_slice(&word.to_le_bytes());
            }
        }
        body[end + after..end + after + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    }
    feature_with_groups(body, extra, &classes)
}
