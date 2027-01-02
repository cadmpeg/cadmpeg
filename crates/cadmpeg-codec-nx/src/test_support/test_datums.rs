// SPDX-License-Identifier: Apache-2.0
//! Made-up sections whose objects read by the field lists of their classes.

use crate::om::class_fields::{row_signature, SectionClasses};
use crate::om::TypeDefinition;

/// Runs `read` with a registry of `classes`, each with the place of its base.
/// A class with a row in the table states the signature of the row, another
/// one that of `unknown` or of no fields. `members` are the optional fields
/// and the places of their classes.
pub(crate) fn with_classes<T>(
    classes: &[(&str, Option<usize>)],
    unknown: &[&str],
    members: &[(&str, usize)],
    read: impl FnOnce(&SectionClasses<'_>) -> T,
) -> T {
    let token = |value: usize| u8::try_from(value).expect("a token of one byte");
    let tails = classes
        .iter()
        .map(|(name, base)| {
            let fields = if unknown.contains(name) {
                [0xee; 4]
            } else {
                row_signature(name)
            };
            let base = base.map_or(0, |base| base + 1);
            let mut tail = vec![0x05, token(base), 0xaa, 0xaa, 0xaa, 0xaa];
            tail.extend(fields);
            tail.push(token(members.len() + 1));
            tail
        })
        .collect::<Vec<_>>();
    let types = classes
        .iter()
        .zip(&tails)
        .enumerate()
        .map(|(offset, ((name, _), registry_tail))| TypeDefinition {
            offset,
            name,
            registry_tail,
        })
        .collect::<Vec<_>>();
    let mut declarations = Vec::new();
    for (name, owner) in members {
        declarations.extend([token(owner + 1), token(name.len() + 1)]);
        declarations.extend(name.as_bytes());
        declarations.push(0x05);
    }
    read(&SectionClasses::read(&types, &declarations).expect("a registry with signatures"))
}

/// A section with `objects` and the table of their places. Object `n` has the
/// object ID `first_id + n`, and the last two have none.
pub(crate) fn object_section(objects: &[Vec<u8>], first_id: u32) -> Vec<u8> {
    const MARKER: usize = 12;
    let mut section = vec![0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0, 0, 0, 0, 0];
    section.extend(b"OM\x01\x01");
    section.extend([0xaa; 16]);
    let place = |section: &[u8]| u32::try_from(section.len() - MARKER).expect("a small section");
    let mut places = Vec::new();
    for object in objects {
        places.push(place(&section));
        section.extend(object);
    }
    places.push(place(&section));
    section.extend([0; 4]);
    for place in places {
        section.extend(place.to_le_bytes());
    }
    let ids = u32::try_from(objects.len()).expect("few objects");
    section.extend(ids.to_le_bytes());
    for id in 0..ids {
        section.extend((first_id + id).to_le_bytes());
    }
    section
}

/// Link rows to the objects with these IDs.
pub(crate) fn link_rows(section: &mut Vec<u8>, ids: &[u8]) {
    for id in ids {
        // An ID below 127 stands plus one.
        section.extend([0x05, 0x01, id + 1, 0x01, 0x02, 0x4e]);
    }
}
