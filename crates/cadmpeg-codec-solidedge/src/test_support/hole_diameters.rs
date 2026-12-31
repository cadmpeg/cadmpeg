// SPDX-License-Identifier: Apache-2.0
//! Documents with diameter dimensions of hole positions (§5.5, §7.2).

use super::sketch_items::{sketch_formula, sketch_names};
use super::{
    curve_body, legacy, profile_2d_body, profile_body, profile_group, profile_set_body,
    second_member_table, slotted_document, Dress, HoleProps, Member2d, Object, ProfileFrame, Slot,
    DRESSUP_CLASSES, EXTENT_SET,
};
use crate::layout::{
    double_value_object, extent_slots, hole_2d, hole_slots, object_frame,
    sketch_dim_after_operands, sketch_dim_header,
};

const PROFILE_FORM: u16 = 6;
const PROFILE_2D_FORM: u16 = 7;
const CIRCLE_FORM: u16 = 9;
const DOUBLE_FORM: u16 = 14;
const DIMENSION_FORM: u16 = 15;
const HOLE_FORM: u16 = 17;
const NAME_MANAGER_FORM: u16 = 20;
const FORMULA_FORM: u16 = 21;
const FRAME: ProfileFrame = ProfileFrame {
    origin: [0.0, 0.0, 0.0],
    normal: [0.0, 0.0, 1.0],
    x_axis: [1.0, 0.0, 0.0],
};
const UNUSED_PROFILE: u32 = EXTENT_SET + 11;
const VARIABLE: u32 = 700;
const LENGTH_UNIT: u16 = 1;

fn object(id: u32, form: u16, mut bytes: Vec<u8>) -> Object {
    Object {
        id,
        form,
        flags: 0,
        body: bytes.split_off(object_frame::LEN),
    }
}

fn put(bytes: &mut [u8], at: usize, value: &[u8]) {
    bytes[at..at + value.len()].copy_from_slice(value);
}

/// A hole position at `x` on the x axis with the bore diameter `bore`.
pub(crate) fn hole_position(id: u32, x: f64, bore: f64) -> Object {
    let mut bytes = vec![0_u8; 99];
    put(&mut bytes, hole_2d::X, &x.to_le_bytes());
    put(&mut bytes, hole_2d::BORE_DIAMETER, &bore.to_le_bytes());
    put(&mut bytes, hole_2d::RADIUS, &(bore / 2.0).to_le_bytes());
    object(id, HOLE_FORM, bytes)
}

pub(crate) fn circle(id: u32, values: [f64; 3]) -> Object {
    Object {
        id,
        form: CIRCLE_FORM,
        flags: 0,
        body: curve_body(&values, 34),
    }
}

/// A diameter dimension with one operand.
#[derive(Clone, Copy)]
pub(crate) struct DiameterDimension {
    pub(crate) kind: u8,
    /// The offset of the operand count and the length of an operand entry.
    pub(crate) form: (usize, usize),
    pub(crate) driving: bool,
    pub(crate) operand: u32,
    pub(crate) header: f64,
    pub(crate) trailing: Option<f64>,
}

impl DiameterDimension {
    pub(crate) fn object(self, id: u32) -> Object {
        let (count, entry) = self.form;
        let mut bytes = vec![0_u8; 300];
        bytes[sketch_dim_header::KIND] = self.kind;
        bytes[sketch_dim_header::STATE] = u8::from(self.driving);
        put(&mut bytes, count, &1_u32.to_le_bytes());
        put(&mut bytes, count + 4, &self.operand.to_le_bytes());
        let value = count + 4 + entry + sketch_dim_after_operands::VALUE;
        put(&mut bytes, value, &self.header.to_le_bytes());
        if let Some(trailing) = self.trailing {
            bytes.extend_from_slice(&trailing.to_le_bytes());
            bytes.extend_from_slice(&[1, 0, 1, 0]);
        }
        object(id, DIMENSION_FORM, bytes)
    }
}

fn classes(older: bool) -> Vec<&'static str> {
    let mut classes = if older {
        legacy::classes(&DRESSUP_CLASSES)
    } else {
        DRESSUP_CLASSES.to_vec()
    };
    classes.push("Name Manager object");
    classes.push("Assoc subsystem Standard Relation implementation");
    classes
}

fn ids(members: &[Object]) -> Vec<u32> {
    members.iter().map(|member| member.id).collect()
}

/// The profile of the feature with `members`.
fn profile(members: Vec<Object>) -> Vec<Object> {
    let listed: Vec<Member2d> = ids(&members).into_iter().map(Member2d::Shared).collect();
    let mut objects = profile_group(EXTENT_SET, &FRAME, 1, 200, &listed);
    objects.extend(members);
    objects
}

/// A hole step through all.
pub(crate) struct HoleStep {
    pub(crate) props: HoleProps,
    /// The members of the profile that the step uses.
    pub(crate) members: Vec<Object>,
    /// The members of another profile of the same profile set, which no feature
    /// uses.
    pub(crate) unused: Vec<Object>,
    /// The value, in metres, of the variable that the diameter slot names.
    pub(crate) variable: Option<f64>,
    /// The object to which a formula record gives the value of the variable.
    pub(crate) copy: Option<u32>,
    /// Whether the type table holds the class names of an older save.
    pub(crate) older: bool,
}

impl HoleStep {
    pub(crate) fn new(props: HoleProps, members: Vec<Object>) -> Self {
        Self {
            props,
            members,
            unused: Vec::new(),
            variable: None,
            copy: None,
            older: false,
        }
    }

    pub(crate) fn document(self) -> Vec<u8> {
        let mut words = vec![(hole_slots::PROFILE, EXTENT_SET + 1)];
        let mut extra = profile(self.members);
        if !self.unused.is_empty() {
            for set in extra.iter_mut().filter(|object| object.id == EXTENT_SET) {
                set.body = profile_set_body(&[EXTENT_SET + 1, UNUSED_PROFILE], &[], true);
            }
            let ids = ids(&self.unused);
            let mut list = profile_2d_body(&ids);
            list.extend(second_member_table(&ids, 1));
            extra.push(Object {
                id: UNUSED_PROFILE,
                form: PROFILE_FORM,
                flags: 0,
                body: profile_body(&FRAME, UNUSED_PROFILE + 1, 1),
            });
            extra.push(Object {
                id: UNUSED_PROFILE + 1,
                form: PROFILE_2D_FORM,
                flags: 0,
                body: list,
            });
            extra.extend(self.unused);
        }
        if let Some(value) = self.variable {
            words.push((hole_slots::DIAMETER, VARIABLE));
            let mut bytes = vec![0_u8; double_value_object::LEN];
            put(&mut bytes, double_value_object::VALUE, &value.to_le_bytes());
            put(
                &mut bytes,
                double_value_object::UNIT,
                &LENGTH_UNIT.to_le_bytes(),
            );
            extra.push(object(VARIABLE, DOUBLE_FORM, bytes));
            extra.push(Object {
                id: VARIABLE + 1,
                form: NAME_MANAGER_FORM,
                flags: 0,
                body: sketch_names(&[(VARIABLE, "Bore")]),
            });
        }
        if let Some(output) = self.copy {
            extra.push(Object {
                id: VARIABLE + 2,
                form: FORMULA_FORM,
                flags: 0,
                body: sketch_formula(output, &[VARIABLE], "0E$1"),
            });
        }
        let slots = [
            (hole_slots::PROPERTIES, Dress::Props(self.props)),
            (hole_slots::KIND, Dress::Value(Slot::Double(16.0))),
            (hole_slots::SIDE, Dress::Value(Slot::Double(1.0))),
        ];
        slotted_document(
            "JMHoleFunction",
            &words,
            extra,
            &slots,
            &classes(self.older),
        )
    }
}

/// An extrusion with `members` in its profile and no hole step.
pub(crate) fn extrusion_document(members: Vec<Object>) -> Vec<u8> {
    slotted_document(
        "JMProtrusionFunction",
        &[(extent_slots::PROFILE, EXTENT_SET + 1)],
        profile(members),
        &[],
        &classes(false),
    )
}
