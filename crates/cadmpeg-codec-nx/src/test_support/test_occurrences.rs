// SPDX-License-Identifier: Apache-2.0
//! A hand-built section of the occurrences. An assembly has one component,
//! whose file has two instances of its own.

use super::test_sections::SectionFixture;

pub(crate) const CLASSES: [&str; 6] = [
    "UGS::OM::RootObject",
    "UGS::OCC_part",
    "UGS::OCC::BasicInstance",
    "UGS::OCC_part_occurrence",
    "UGS::Assy::Core::BasicInstanceOverride",
    "UGS::PART_family_instance",
];
const INSTANCE_CLASS: u8 = 3;
const NULL: u8 = 0xff;
const SAVES: [u8; 2] = [0x01, 0x02];

// The objects of the section, by index.
pub(crate) const MAIN: usize = 1;
pub(crate) const INSTANCE: usize = 2;
pub(crate) const ROOT: usize = 3;
pub(crate) const COMPONENT: usize = 4;
pub(crate) const FIRST_BELOW: usize = 5;
pub(crate) const SECOND_BELOW: usize = 6;
pub(crate) const OVERRIDE: usize = 7;
pub(crate) const MEMBER: usize = 8;

/// The link rows. The first two lead to the instances of the component file,
/// and the others to the family part.
pub(crate) const ROWS: [(u8, u8); 4] = [(1, 6), (1, 9), (2, 77), (2, 78)];

fn link(own: usize, target: usize) -> u8 {
    u8::try_from(0x40 + target - own).unwrap()
}

/// The link of a field, where an object names another one or a row.
#[derive(Clone, Copy)]
pub(crate) enum To {
    Null,
    Object(usize),
    Row(u8),
}

impl To {
    fn bytes(self, own: usize) -> Vec<u8> {
        match self {
            Self::Null => vec![NULL],
            Self::Object(target) => {
                vec![u8::try_from(0x40 + target).unwrap() - u8::try_from(own).unwrap()]
            }
            Self::Row(row) => vec![0xf0, row],
        }
    }
}

pub(crate) struct Occurrence {
    pub(crate) own: usize,
    pub(crate) next: To,
    pub(crate) parent: To,
    pub(crate) instance: To,
    pub(crate) change: To,
    pub(crate) state: [u8; 2],
    /// The link that one form of the class has in addition.
    pub(crate) more: Option<To>,
}

impl Occurrence {
    pub(crate) fn bytes(&self) -> Vec<u8> {
        let to = |target: To| target.bytes(self.own);
        let mut out = SAVES.to_vec();
        out.extend(to(self.next));
        // Options of a form that the reader does not need.
        out.extend([0x07, 0x00, 0xf0, 0x02]);
        out.extend([
            0x40, 0x02, 0x04, 0x01, 0xc0, 0x12, 0x34, 0x56, 0x80, 0x99, 0x02,
        ]);
        out.extend([1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1]);
        out.extend([NULL, NULL, 0x00, NULL]);
        out.extend(to(self.parent));
        match self.parent {
            To::Null => out.push(0x00),
            To::Object(_) | To::Row(_) => out.extend([INSTANCE_CLASS, 0x01]),
        }
        out.extend([NULL, NULL, 0x04, 0x04, b'A', b'1', 0x00]);
        if let Some(more) = self.more {
            out.extend(to(more));
        }
        out.extend(to(self.instance));
        out.extend([NULL, 0xf0, 0x01, 0xe0, 0x12, 0x34, 0x56, 0x78]);
        out.extend(to(self.change));
        out.push(0x01);
        out.extend(self.state);
        out
    }
}

pub(crate) fn occurrence(own: usize, next: To, parent: To, instance: To) -> Occurrence {
    Occurrence {
        own,
        next,
        parent,
        instance,
        change: To::Null,
        state: [0, 0],
        more: None,
    }
}

pub(crate) fn component() -> Occurrence {
    occurrence(
        COMPONENT,
        To::Object(FIRST_BELOW),
        To::Object(ROOT),
        To::Object(INSTANCE),
    )
}

/// The first instance below the component, which the assembly suppresses.
pub(crate) fn suppressed_below() -> Occurrence {
    Occurrence {
        change: To::Object(OVERRIDE),
        state: [1, 1],
        ..occurrence(
            FIRST_BELOW,
            To::Object(SECOND_BELOW),
            To::Object(COMPONENT),
            To::Row(0),
        )
    }
}

pub(crate) fn override_of(path: &[To]) -> Vec<u8> {
    let mut out = SAVES.to_vec();
    for _ in 0..2 {
        out.extend([1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1]);
    }
    out.extend([0x01, u8::try_from(path.len() + 1).unwrap()]);
    out.extend(path.iter().flat_map(|step| step.bytes(OVERRIDE)));
    out.extend([NULL, 0x00, NULL, NULL, 0x05, 0x01, 0x01]);
    out
}

pub(crate) fn main_object(family: To) -> Vec<u8> {
    let mut out = SAVES.to_vec();
    out.extend([link(MAIN, INSTANCE), link(MAIN, ROOT), 0x00]);
    out.extend([NULL, NULL, 0x00, 0x00, 0x00, NULL]);
    out.extend(family.bytes(MAIN));
    out.extend([NULL; 2]);
    out
}

/// The bytes of the placement in the instance are `placement`.
pub(crate) fn objects(placement: &[u8]) -> Vec<Vec<u8>> {
    let second = occurrence(SECOND_BELOW, To::Null, To::Object(COMPONENT), To::Row(1));
    vec![
        vec![link(0, MAIN), 0x00],
        main_object(To::Null),
        [&SAVES[..], &[NULL, 0x00], placement, &[0xee; 4]].concat(),
        occurrence(ROOT, To::Object(COMPONENT), To::Null, To::Null).bytes(),
        component().bytes(),
        suppressed_below().bytes(),
        second.bytes(),
        override_of(&[To::Row(0), To::Object(INSTANCE)]),
        vec![0x05, 0x80, 0x99, 0xf0, 0x02, 0xf0, 0x03],
    ]
}

pub(crate) fn section(objects: &[Vec<u8>]) -> Vec<u8> {
    SectionFixture {
        classes: &CLASSES,
        objects,
        rows: &ROWS,
        class_data: None,
        without_id: 0,
    }
    .bytes()
}
