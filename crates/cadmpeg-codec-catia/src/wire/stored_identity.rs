// SPDX-License-Identifier: Apache-2.0
//! The stored identity of an entity (`catia.md` §7.3.4).

use cadmpeg_core::decode::View;

use crate::layout::stored_identity_header as header;
use crate::layout::stored_identity_prefixed_name as prefixed;
use crate::layout::stored_identity_time as tail;

/// The byte before the identity of an entity in a name.
const ENTITY_NAME: u8 = 0x09;

/// An entity of a document, named by the document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StoredIdentity<'a> {
    pub(crate) document: [u8; 16],
    /// Counted names, the outermost first.
    names: &'a [u8],
    /// The identity states the application that wrote it. It then names an
    /// entity of another container of the same document.
    pub(crate) in_document: bool,
    /// The time of the document, in seconds since 1970-01-01.
    pub(crate) time: Option<u32>,
}

impl<'a> StoredIdentity<'a> {
    pub(crate) fn read(identity: &'a [u8]) -> Option<Self> {
        identity.starts_with(&header::OPENING_VALUE).then_some(())?;
        let length = usize::try_from(View::u32_le_at(identity, header::NAMES_LENGTH)?).ok()?;
        let end = header::NAME_LENGTH.checked_add(length)?;
        let names = identity.get(header::NAME_LENGTH..end)?;
        let mut rest = names;
        while !rest.is_empty() {
            (_, rest) = counted(rest)?;
        }
        let (in_document, time) = match identity.get(end..)? {
            [] => (false, None),
            [length, rest @ ..] => {
                let tail = rest.get(usize::from(*length)..)?;
                let framed = tail.len() == tail::LEN && tail.starts_with(&tail::OPENING_VALUE);
                framed.then_some(())?;
                (*length != 0, Some(View::u32_le_at(tail, tail::TIME)?))
            }
        };
        Some(Self {
            document: *identity.get(header::DOCUMENT..)?.first_chunk()?,
            names,
            in_document,
            time,
        })
    }

    /// The name of the entity. `None` where the identity counts several.
    pub(crate) fn name(&self) -> Option<&'a [u8]> {
        let (name, rest) = counted(self.names)?;
        rest.is_empty().then_some(name)
    }

    /// The entity that the name states by its identity.
    pub(crate) fn entity(&self) -> Option<u32> {
        match self.name()? {
            [ENTITY_NAME, identity @ ..] if identity.len() == 4 => View::u32_le_at(identity, 0),
            _ => None,
        }
    }

    /// The prefix and number of a prefixed name (`02 10 <prefix:12> <number:u32be>`).
    pub(crate) fn prefixed_name(&self) -> Option<([u8; 12], u32)> {
        let name = self.name()?;
        (name.len() == prefixed::LEN && name.starts_with(&prefixed::OPENING_VALUE)).then_some(())?;
        let prefix = *name.get(prefixed::PREFIX..)?.first_chunk()?;
        let number = View::u32_be_at(name, prefixed::NUMBER)?;
        Some((prefix, number))
    }
}

/// The name `<length:u16le> <bytes>` at the start of `names`, and the names
/// after it.
fn counted(names: &[u8]) -> Option<(&[u8], &[u8])> {
    let length = usize::from(View::u16_le_at(names, 0)?);
    names.get(2..)?.split_at_checked(length)
}

#[cfg(test)]
mod tests {
    use super::StoredIdentity;

    const DOCUMENT: [u8; 16] = [7; 16];

    fn identity(names: &[&[u8]], tail: &[u8]) -> Vec<u8> {
        let mut stored = Vec::new();
        for name in names {
            stored.extend(
                u16::try_from(name.len())
                    .expect("a short name")
                    .to_le_bytes(),
            );
            stored.extend_from_slice(name);
        }
        let mut bytes = vec![0x11, 0x03];
        bytes.extend(DOCUMENT);
        bytes.extend(
            u32::try_from(stored.len())
                .expect("short names")
                .to_le_bytes(),
        );
        bytes.extend(stored);
        bytes.extend_from_slice(tail);
        bytes
    }

    fn time(application: &[u8], time: u32) -> Vec<u8> {
        let mut tail = vec![u8::try_from(application.len()).expect("a short application")];
        tail.extend_from_slice(application);
        tail.push(0x0c);
        tail.extend([0; 10]);
        tail.push(0x04);
        tail.extend(time.to_le_bytes());
        tail
    }

    #[test]
    fn an_entity_name_states_an_identity_in_each_length_of_the_form() {
        for (tail, in_document, stored) in [
            (Vec::new(), false, None),
            (time(b"", 9), false, Some(9)),
            (time(b"XYZAB", 9), true, Some(9)),
        ] {
            let bytes = identity(&[&[0x09, 6, 1, 0, 0]], &tail);
            let read = StoredIdentity::read(&bytes).expect("a stored identity");
            assert_eq!(read.document, DOCUMENT);
            assert_eq!(read.entity(), Some(262));
            assert_eq!(read.prefixed_name(), None);
            assert_eq!((read.in_document, read.time), (in_document, stored));
        }
    }

    #[test]
    fn a_prefixed_name_states_its_prefix_and_big_endian_number() {
        let prefix = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];
        let mut name = vec![0x02, 0x10];
        name.extend(prefix);
        name.extend(36_u32.to_be_bytes());
        let bytes = identity(&[&name], &time(b"", 9));
        let read = StoredIdentity::read(&bytes).expect("a stored identity");
        assert_eq!(read.entity(), None);
        assert_eq!(read.prefixed_name(), Some((prefix, 36)));

        let mut wrong_opening = name.clone();
        wrong_opening[1] = 0x11;
        for names in [
            vec![wrong_opening.as_slice()],
            vec![&name[..17]],
            vec![name.as_slice(), b"a"],
        ] {
            let bytes = identity(&names, &[]);
            let read = StoredIdentity::read(&bytes).expect("stored");
            assert_eq!(read.prefixed_name(), None);
        }
    }

    #[test]
    fn the_stored_length_ends_a_name_before_the_time() {
        let bytes = identity(&[b"\x06\0\0\0(F1)"], &time(b"", 9));
        let read = StoredIdentity::read(&bytes).expect("a stored identity");
        assert_eq!(read.name(), Some(&b"\x06\0\0\0(F1)"[..]));
        assert_eq!(read.entity(), None);
    }

    #[test]
    fn several_names_are_not_one_name() {
        let bytes = identity(&[&[0x09, 6, 0, 0, 0], b"a"], &[]);
        let read = StoredIdentity::read(&bytes).expect("a stored identity");
        assert_eq!((read.name(), read.entity()), (None, None));
    }

    #[test]
    fn a_byte_outside_the_form_leaves_the_identity_unread() {
        let entity: &[u8] = &[0x09, 6, 0, 0, 0];
        let valid = identity(&[entity], &time(b"", 9));
        let mut opening = valid.clone();
        opening[0] = 0x12;
        let mut separator = valid.clone();
        separator[31] = 1;
        for bytes in [
            opening,
            separator,
            valid[..valid.len() - 1].to_vec(),
            identity(&[entity], &[0]),
            identity(&[entity], &[])[..24].to_vec(),
        ] {
            assert_eq!(StoredIdentity::read(&bytes), None, "{bytes:02x?}");
        }
    }
}
