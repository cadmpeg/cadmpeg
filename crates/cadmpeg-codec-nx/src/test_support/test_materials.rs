// SPDX-License-Identifier: Apache-2.0
//! A hand-built `model` section with one material and two body records.

use super::test_sections::SectionFixture;

pub(crate) const CLASSES: [&str; 9] = [
    "UGS::OM::RootObject",
    "UGS::RM_part",
    "UGS::Solid::Body",
    "UGS::PHYS_material",
    "UGS::OM::OptPointerValue",
    "UGS::RM_one_complex_record_area",
    "UGS::RM_one_link_record_area",
    "UGS::RM_link_record_area",
    "UGS::NAMREC",
];
const OPTION: u8 = 5;
const NAME: u8 = 6;
const LINK: u8 = 7;
const LINKS: u8 = 8;
const NAMREC: u8 = 9;
const SAVES: [u8; 2] = [0x01, 0x02];
const NULL: u8 = 0xff;

// The objects of the section, by index.
const PART: u8 = 1;
const FIRST_BODY: u8 = 2;
const SECOND_BODY: u8 = 3;
pub(crate) const MATERIAL: usize = 4;

/// The segments that the body records name.
pub(crate) const FIRST_SEGMENT: u8 = 11;
pub(crate) const SECOND_SEGMENT: u8 = 13;

#[derive(Clone, Copy)]
pub(crate) enum Body {
    First,
    Second,
}

impl Body {
    pub(crate) fn place(self) -> usize {
        usize::from(match self {
            Self::First => FIRST_BODY,
            Self::Second => SECOND_BODY,
        })
    }
}

fn link(own: usize, target: usize) -> u8 {
    u8::try_from(0x40 + target).unwrap() - u8::try_from(own).unwrap()
}

fn string(text: &str) -> Vec<u8> {
    let mut out = vec![0x03, u8::try_from(text.len() + 2).unwrap()];
    out.extend(text.bytes());
    out.push(0);
    out
}

/// A material record. `state` 4 is that of an object that the part has now.
pub(crate) fn material(name: &str, library: &str, bodies: &[Body], state: u8) -> Vec<u8> {
    let links = bodies.iter().map(|body| link(MATERIAL, body.place()));
    let area = if bodies.len() == 1 { LINK } else { LINKS };
    let mut out = SAVES.to_vec();
    out.extend([NULL, OPTION, 0x00, 0xf0, 0x02, area, NAME, 0x00]);
    out.extend([0xa7, 0x01, 0x66, NAMREC]);
    out.extend(string(name));
    out.extend([0x02, 0xe0, 0x28, 0x01, 0x78, 0xa1]);
    if area == LINKS {
        out.extend([0x01, u8::try_from(bodies.len() + 1).unwrap()]);
    }
    out.extend(links);
    out.extend([0x80, 0x88, 0x01, state, 0x01]);
    out.extend(string(library));
    out.extend([NULL, NULL, 0x02, 0x01, 0x01]);
    out
}

/// A body record of an exported solid.
fn body(segment: u8) -> Vec<u8> {
    let mut out = SAVES.to_vec();
    out.extend([NULL, 0x00, 0x47, 0x01, 0x04, 0x01, 0xc0, 0x44, 0x04, 0x00]);
    out.extend([0x80, 0x81, 0x02, segment + 1, 0x01, 0x93, 0x8e, 0x02, 0x0d]);
    out
}

/// The objects of a section whose material has `bodies`.
pub(crate) fn objects(bodies: &[Body]) -> Vec<Vec<u8>> {
    let mut part = SAVES.to_vec();
    // The first material, no defaults, three links, and the type 136.
    part.extend([0x01, 0x02, link(usize::from(PART), MATERIAL), 0x00]);
    part.extend([NULL; 3]);
    part.extend([0x01, 0x02, 0x80, 0x88]);
    vec![
        vec![link(0, usize::from(PART)), 0x00],
        part,
        body(FIRST_SEGMENT),
        body(SECOND_SEGMENT),
        material(
            "Alloy",
            "steels.xml",
            if bodies.is_empty() {
                &[Body::First]
            } else {
                bodies
            },
            4,
        ),
        // The last object has no object ID in the reader of this section.
        vec![0xee],
    ]
}

pub(crate) fn section(objects: &[Vec<u8>]) -> Vec<u8> {
    SectionFixture {
        classes: &CLASSES,
        objects,
        rows: &[],
        class_data: None,
        without_id: 1,
    }
    .bytes()
}
