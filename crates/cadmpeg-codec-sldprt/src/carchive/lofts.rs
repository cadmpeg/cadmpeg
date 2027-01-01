// SPDX-License-Identifier: Apache-2.0
//! The references of a loft or a boundary feature: its sections, its guides and its connectors.

use super::boundary::{CONTACT_CLASS, DIRECTION_CLASS, FACE_REFERENCE_CLASS, SYNCH_CLASS};
use super::reader::{Reader, WalkedEntity, GROUP_CLASS};
use super::references::WRAPPER_SUFFIX;

const MARK_CLASS: &str = "moPMarkRecord_c";
/// The classes of a loft and that of a boundary feature.
const LOFT_CLASSES: &[&str] = &[
    "moBlend_c",
    "moBlendCut_c",
    "moBlendRefSurface_c",
    "moNetBlend_c",
];

/// An object that can be part of a loft.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LoftPart {
    pub(crate) at: usize,
    pub(crate) kind: LoftPartKind,
    /// The u16 before the object.
    pub(crate) before: Option<u16>,
    /// The u16 after the object.
    pub(crate) after: Option<u16>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum LoftPartKind {
    Mark,
    Contact,
    Synchronization,
    /// The reference of a contact to a face, or that of the direction that the contact holds.
    OfContact,
    /// Another reference, and what it names where it follows a contact.
    Reference(Option<WalkedEntity>),
}

/// The objects that can be parts of lofts, in stream order, without those that stand in a
/// reference or a group. A stream without a loft has none.
pub(super) fn parts(reader: &Reader<'_>) -> Vec<LoftPart> {
    let mut trace = reader.trace.iter();
    if !trace.any(|object| LOFT_CLASSES.contains(&&*object.class)) {
        return Vec::new();
    }
    let mut parts = Vec::<LoftPart>::new();
    let mut inside = 0;
    let mut last = "";
    for object in &reader.trace {
        let directs = std::mem::replace(&mut last, &object.class) == DIRECTION_CLASS;
        if object.at < inside {
            continue;
        }
        let class = &*object.class;
        let reference = class.ends_with(WRAPPER_SUFFIX);
        let end = reader.ends.get(&object.at).copied();
        if reference || class == GROUP_CLASS {
            inside = end.unwrap_or(object.body);
        }
        let mut before = parts.iter().rev();
        let held = before.find(|part| part.kind != LoftPartKind::OfContact);
        let guided = held.is_some_and(|part| part.kind == LoftPartKind::Contact);
        let kind = match class {
            MARK_CLASS => LoftPartKind::Mark,
            CONTACT_CLASS => LoftPartKind::Contact,
            SYNCH_CLASS => LoftPartKind::Synchronization,
            FACE_REFERENCE_CLASS if guided => LoftPartKind::OfContact,
            _ if reference && guided && directs => LoftPartKind::OfContact,
            _ if reference => {
                let named = guided.then(|| reader.component(object.body));
                LoftPartKind::Reference(named.flatten())
            }
            _ => continue,
        };
        let before = object.at.checked_sub(2);
        parts.push(LoftPart {
            at: object.at,
            kind,
            before: before.and_then(|at| reader.pu16(at).ok()),
            after: end.and_then(|at| reader.pu16(at).ok()),
        });
    }
    parts
}

/// What the next reference of a loft is.
#[derive(Clone, Copy)]
enum Next {
    Section,
    Guide,
    Connector,
    /// The contact of a section of a boundary feature stands before its synchronization reference.
    Contact,
    /// The curve of the synchronization reference of a section, then that of the section.
    Synchronized,
    Nothing,
}

/// What the curve reference of each guide of a loft names. `parts` are the objects of the loft.
/// `None` where the counts of the loft do not cover its references.
///
/// After the mark record, a loft has a u16 count and its sections, then a u16 count and its
/// guides, each a contact and a curve reference. Connectors follow, each a synchronization
/// reference that a curve reference can follow.
pub(crate) fn guides(parts: &[LoftPart]) -> Option<Vec<Option<&WalkedEntity>>> {
    let own = after_mark(parts)?;
    let mut next = Next::Section;
    let mut sections = Vec::new();
    let mut contacts = Vec::new();
    let mut guides = Vec::new();
    for part in own {
        next = match (&part.kind, next) {
            (LoftPartKind::Contact, _) => {
                contacts.push(part);
                Next::Guide
            }
            (LoftPartKind::Synchronization, _) => Next::Connector,
            (LoftPartKind::OfContact, next) => next,
            (LoftPartKind::Reference(_), Next::Section) => {
                sections.push(part);
                Next::Section
            }
            (LoftPartKind::Reference(named), Next::Guide) => {
                guides.push(named.as_ref());
                Next::Nothing
            }
            (LoftPartKind::Reference(_), Next::Connector) => Next::Nothing,
            _ => return None,
        };
    }
    let counts = |stored: Option<u16>, count: usize| {
        stored.is_some_and(|stored| usize::from(stored) == count)
    };
    // Objects of the last section can stand after its reference, so its end is no sure place of
    // the count.
    let guide_count = match contacts.first() {
        Some(contact) => contact.before,
        None => sections.last()?.after,
    };
    let covered = counts(sections.first()?.before, sections.len())
        && contacts.len() == guides.len()
        && counts(guide_count, guides.len());
    covered.then_some(guides)
}

/// Whether each reference of a boundary feature, whose objects are `parts`, is part of a section
/// or of a connector.
///
/// A section is a contact, a synchronization reference with a curve reference, and the curve
/// reference of the section. A connector is a synchronization reference that a curve reference can
/// follow.
pub(crate) fn covers_boundary(parts: &[LoftPart]) -> bool {
    let Some(own) = after_mark(parts) else {
        return false;
    };
    let mut next = Next::Nothing;
    for part in own {
        next = match (&part.kind, next) {
            (LoftPartKind::Contact, _) => Next::Contact,
            (LoftPartKind::Synchronization, Next::Contact) => Next::Synchronized,
            (LoftPartKind::Synchronization, _) => Next::Connector,
            (LoftPartKind::OfContact, next) => next,
            (LoftPartKind::Reference(_), Next::Synchronized) => Next::Connector,
            (LoftPartKind::Reference(_), Next::Connector) => Next::Nothing,
            _ => return false,
        };
    }
    !own.is_empty()
}

fn after_mark(parts: &[LoftPart]) -> Option<&[LoftPart]> {
    let mark = parts
        .iter()
        .position(|part| part.kind == LoftPartKind::Mark)?;
    parts.get(mark.checked_add(1)?..)
}

#[cfg(test)]
mod tests {
    use super::{covers_boundary, guides, parts, LoftPart};
    use crate::carchive::reader::Trace;
    use crate::test_support::carchive::read_with;

    /// The parts of a loft that stores the counts and the objects `stored`.
    fn read(stored: &[(Option<u16>, &str)]) -> Vec<LoftPart> {
        let (mut bytes, mut trace) = (Vec::new(), Vec::new());
        for (count, class) in stored {
            bytes.extend(count.map(u16::to_le_bytes).into_iter().flatten());
            trace.extend((!class.is_empty()).then(|| Trace {
                class: (*class).into(),
                at: bytes.len(),
                body: bytes.len() + 2,
            }));
            bytes.extend([0xff; 2]);
        }
        read_with(&bytes, None, |reader| {
            for object in &trace {
                reader.ends.insert(object.at, object.body);
            }
            reader.trace = trace.clone();
            parts(reader)
        })
    }

    fn guide_count(stored: &[(Option<u16>, &str)]) -> Option<usize> {
        guides(&read(stored)).map(|guides| guides.len())
    }

    const LOFT: (Option<u16>, &str) = (None, "moBlend_c");
    const MARK: (Option<u16>, &str) = (None, "moPMarkRecord_c");
    const CURVE: (Option<u16>, &str) = (None, "moGeneralCurveRef_w");
    const CONTACT: (Option<u16>, &str) = (None, "moWireContact_c");
    const SYNCH: (Option<u16>, &str) = (None, "moLoftSynchRef_c");

    fn counted(count: u16, class: &str) -> (Option<u16>, &str) {
        (Some(count), class)
    }

    #[test]
    fn the_counts_of_a_loft_cover_its_references() {
        let sections = [LOFT, MARK, counted(2, "moGeneralCurveRef_w"), CURVE];
        let count =
            |rest: &[(Option<u16>, &'static str)]| guide_count(&[&sections[..], rest].concat());
        assert_eq!(count(&[counted(0, "")]), Some(0));
        let guides = [counted(2, "moWireContact_c"), CURVE, CONTACT, CURVE];
        assert_eq!(count(&guides), Some(2));
        assert_eq!(
            count(&[&guides[..], &[SYNCH, CURVE, SYNCH]].concat()),
            Some(2)
        );
        // A face of the contact is no guide.
        let face = (None, "moSingleFaceRef_w");
        assert_eq!(
            count(&[counted(1, "moWireContact_c"), face, CURVE]),
            Some(1)
        );
        // The count misses a guide, and a reference has no known part.
        assert_eq!(
            count(&[counted(1, "moWireContact_c"), CURVE, CONTACT, CURVE]),
            None
        );
        assert_eq!(count(&[&guides[..], &[CURVE]].concat()), None);
        assert_eq!(count(&[counted(0, "moGeneralCurveRef_w")]), None);
    }

    #[test]
    fn a_boundary_feature_holds_sections_and_connectors() {
        let boundary = (None, "moNetBlend_c");
        let face = (None, "moSingleFaceRef_w");
        let section = [CONTACT, face, SYNCH, CURVE, CURVE];
        let covered = |rest: &[(Option<u16>, &'static str)]| {
            covers_boundary(&read(&[&[boundary, MARK], &section[..], rest].concat()))
        };
        assert!(covered(&[]));
        assert!(covered(&[SYNCH, CURVE, SYNCH, SYNCH, CURVE]));
        // The plane of the direction of a contact.
        let direction = (None, "moDirectionSpec_c");
        let plane = (None, "moPlaneRef_w");
        assert!(covered(&[CONTACT, direction, plane, SYNCH, CURVE, CURVE]));
        assert!(!covered(&[CONTACT, plane, SYNCH, CURVE, CURVE]));
        assert!(!covered(&[CURVE]));
        assert!(!covered(&[SYNCH, CURVE, CURVE]));
    }

    #[test]
    fn a_stream_without_a_loft_has_no_part() {
        assert!(read(&[MARK, CURVE]).is_empty());
    }
}
