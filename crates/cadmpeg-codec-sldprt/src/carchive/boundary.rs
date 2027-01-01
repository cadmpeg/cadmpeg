// SPDX-License-Identifier: Apache-2.0
//! The sections that a boundary feature (`moNetBlend_c`) lists in its two directions.

use super::reader::{Reader, WalkedEntity, GROUP_CLASS};
use super::references::WRAPPER_SUFFIX;

pub(super) const CONTACT_CLASS: &str = "moWireContact_c";
pub(super) const SYNCH_CLASS: &str = "moLoftSynchRef_c";
const CURVE_REFERENCE_CLASS: &str = "moGeneralCurveRef_w";
pub(super) const FACE_REFERENCE_CLASS: &str = "moSingleFaceRef_w";
pub(super) const DIRECTION_CLASS: &str = "moDirectionSpec_c";
/// The u32 `1`, the u16 count `0` of references, the u32 `0` and the byte `1` before the vector of
/// a direction that names no reference.
const VECTOR_HEAD: [u8; 11] = [1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1];
/// The bytes before the synchronization reference after a contact: u32 `0`, u32 `1`, the i32
/// condition and a u32 flag.
const CONTACT_WORDS: usize = 16;
/// The u32 `0` and `1` before the condition of a contact.
const CONTACT_HEAD: [u8; 8] = [0, 0, 0, 0, 1, 0, 0, 0];
/// The bytes of a contact of two vectors before the synchronization reference: the words
/// [`FREE_HEAD`] and the second vector.
const FREE_WORDS: usize = 38;
/// u32 `0`, u32 `1`, the i32 condition `-1` and u16 `2`.
const FREE_HEAD: [u8; 14] = [0, 0, 0, 0, 1, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 2, 0];
/// The condition of a contact that states the position only.
pub(crate) const CONTACT_FREE: u32 = u32::MAX;

/// One section of a boundary feature.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct BoundarySection {
    /// Where its contact stands.
    pub(crate) at: usize,
    /// The u16 before the contact: the number of sections of the direction that the section opens,
    /// and `0` for each other section.
    pub(crate) lead: u16,
    /// What its curve reference names.
    pub(crate) curve: Option<WalkedEntity>,
    /// What each face reference of its contact names.
    pub(crate) faces: Vec<Option<WalkedEntity>>,
    /// The direction that its contact holds.
    pub(crate) direction: Option<ContactDirection>,
    /// The condition word of its contact. `None` where the contact has another form.
    pub(crate) condition: Option<u32>,
}

/// The direction in which a surface leaves a section.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ContactDirection {
    /// A stored vector.
    Vector([f64; 3]),
    /// What the reference of the direction names.
    Reference(Option<WalkedEntity>),
}

/// The sections that the walk of `reader` read, in stream order. A section is a contact, a
/// synchronization reference and the curve reference that ends it.
pub(super) fn sections(reader: &Reader<'_>) -> Vec<BoundarySection> {
    let is = |index: usize, class: &str| {
        let object = reader.trace.get(index);
        object.is_some_and(|object| &*object.class == class)
    };
    let contacts = (0..reader.trace.len()).filter(|index| is(*index, CONTACT_CLASS));
    contacts
        .filter_map(|index| section(reader, index))
        .collect()
}

/// The section whose contact is the object `index` of the trace.
fn section(reader: &Reader<'_>, index: usize) -> Option<BoundarySection> {
    let contact = reader.trace.get(index)?;
    let mut faces = Vec::new();
    let mut direction = None;
    let mut synch = None;
    let mut curve = None;
    let mut inside = contact.at;
    for object in reader.trace.get(index.checked_add(1)?..)? {
        if object.at < inside {
            continue;
        }
        match &*object.class {
            CONTACT_CLASS => break,
            SYNCH_CLASS if synch.is_some() => break,
            SYNCH_CLASS => synch = Some(object.at),
            CURVE_REFERENCE_CLASS if synch.is_some() => curve = Some(object.body),
            FACE_REFERENCE_CLASS if synch.is_none() => faces.push(reader.component(object.body)),
            DIRECTION_CLASS if synch.is_none() => {
                direction = Some(match vector(reader, object.body) {
                    Some(vector) => ContactDirection::Vector(vector),
                    None => ContactDirection::Reference(None),
                });
            }
            class if synch.is_none() && class.ends_with(WRAPPER_SUFFIX) => {
                if let Some(ContactDirection::Reference(named @ None)) = &mut direction {
                    *named = reader.component(object.body);
                }
            }
            _ => {}
        }
        if object.class.ends_with(WRAPPER_SUFFIX) || &*object.class == GROUP_CLASS {
            inside = *reader.ends.get(&object.at)?;
        }
    }
    let synch = synch?;
    Some(BoundarySection {
        at: contact.at,
        lead: reader.pu16(contact.at.checked_sub(2)?).ok()?,
        curve: curve.and_then(|at| reader.component(at)),
        faces,
        direction,
        condition: condition(reader, [contact.at, synch]),
    })
}

/// The condition word of the contact that stands between `at` and the synchronization reference
/// at `synch`.
fn condition(reader: &Reader<'_>, [at, synch]: [usize; 2]) -> Option<u32> {
    let before = |length| synch.checked_sub(length).filter(|start| *start > at);
    if before(FREE_WORDS).is_some_and(|words| reader.eq(words, &FREE_HEAD)) {
        return Some(CONTACT_FREE);
    }
    let words = before(CONTACT_WORDS)?;
    reader.eq(words, &CONTACT_HEAD).then_some(())?;
    reader.pu32(words.checked_add(CONTACT_HEAD.len())?).ok()
}

/// The vector of the direction object whose bytes start at `body`.
fn vector(reader: &Reader<'_>, body: usize) -> Option<[f64; 3]> {
    if !reader.eq(body, &VECTOR_HEAD) {
        return None;
    }
    let mut at = body.checked_add(VECTOR_HEAD.len())?;
    let mut vector = [0.0; 3];
    for value in &mut vector {
        *value = reader.pf64(at).ok()?;
        at = at.checked_add(size_of::<f64>())?;
    }
    Some(vector)
}

#[cfg(test)]
mod tests {
    use super::{sections, ContactDirection, CONTACT_FREE, CONTACT_HEAD, FREE_HEAD, VECTOR_HEAD};
    use crate::carchive::reader::Trace;
    use crate::test_support::carchive::read_with;

    /// A contact with the lead `lead`, `faces` face references and the last bytes `end`, then the synchronization reference and the curve reference of its section.
    fn put(bytes: &mut Vec<u8>, trace: &mut Vec<Trace>, lead: u16, faces: usize, end: &[u8]) {
        let mut put = |bytes: &mut Vec<u8>, class: &str| {
            trace.push(Trace {
                class: class.into(),
                at: bytes.len(),
                body: bytes.len() + 2,
            });
            bytes.extend([0; 2]);
        };
        bytes.extend(lead.to_le_bytes());
        put(bytes, "moWireContact_c");
        for _ in 0..faces {
            put(bytes, "moContactData_c");
            put(bytes, "moSingleFaceRef_w");
        }
        bytes.extend(1.0_f64.to_le_bytes());
        bytes.extend(end);
        put(bytes, "moLoftSynchRef_c");
        put(bytes, "moGeneralCurveRef_w");
    }

    #[test]
    fn a_section_is_a_contact_with_the_words_before_its_synchronization_reference() {
        let (mut bytes, mut trace) = (Vec::new(), Vec::new());
        let words = |condition: i32| {
            let condition = condition.to_le_bytes();
            [&CONTACT_HEAD[..], &condition, &[0; 4]].concat()
        };
        let second_vector = [&FREE_HEAD[..], &[0; 24]].concat();
        put(&mut bytes, &mut trace, 4, 0, &words(-1));
        put(&mut bytes, &mut trace, 0, 2, &words(2));
        put(&mut bytes, &mut trace, 0, 0, &second_vector);
        put(&mut bytes, &mut trace, 0, 0, &[7; 16]);
        let ends = trace.iter().map(|object| (object.at, object.body));
        let ends = ends.collect::<Vec<_>>();
        read_with(&bytes, None, |reader| {
            reader.trace = trace.clone();
            for (at, end) in &ends {
                reader.ends.insert(*at, *end);
            }
            let read = sections(reader);
            let read = read
                .iter()
                .map(|section| (section.lead, section.faces.len(), section.condition));
            let expected = [
                (4, 0, Some(CONTACT_FREE)),
                (0, 2, Some(2)),
                (0, 0, Some(CONTACT_FREE)),
                (0, 0, None),
            ];
            assert_eq!(read.collect::<Vec<_>>(), expected);
        });
    }

    #[test]
    fn a_contact_holds_a_vector_or_a_reference_for_its_direction() {
        let read = |head: &[u8], reference: bool| {
            let (mut bytes, mut trace) = (vec![0; 2], Vec::new());
            let mut put = |bytes: &mut Vec<u8>, class: &str| {
                bytes.extend([0; 2]);
                trace.push(Trace {
                    class: class.into(),
                    at: bytes.len() - 2,
                    body: bytes.len(),
                });
            };
            for class in ["moWireContact_c", "moContactData_c", "moDirectionSpec_c"] {
                put(&mut bytes, class);
            }
            bytes.extend(head);
            bytes.extend([-1.0_f64, 0.0, 0.0].map(f64::to_le_bytes).concat());
            if reference {
                put(&mut bytes, "moPlaneRef_w");
            }
            bytes.extend([0; 24]);
            put(&mut bytes, "moLoftSynchRef_c");
            put(&mut bytes, "moGeneralCurveRef_w");
            read_with(&bytes, None, |reader| {
                for object in &trace {
                    reader.ends.insert(object.at, object.body);
                }
                reader.trace.clone_from(&trace);
                sections(reader)[0].direction.clone()
            })
        };
        let vector = ContactDirection::Vector([-1.0, 0.0, 0.0]);
        assert_eq!(read(&VECTOR_HEAD, false), Some(vector));
        let one_reference = [1, 0, 0, 0, 1, 0];
        let unnamed = ContactDirection::Reference(None);
        assert_eq!(read(&one_reference, true), Some(unnamed));
    }
}
