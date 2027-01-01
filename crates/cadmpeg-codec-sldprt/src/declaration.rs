// SPDX-License-Identifier: Apache-2.0
//! The class declaration that an MFC `CArchive` stream writes before the first
//! object of a class: `ff ff`, the schema of the class, the length of its name
//! and the name (`docs/formats/sldprt.md` §8). The object's body follows.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::layout::mfc_new_class_header as header;
use cadmpeg_core::decode::View;

/// The most bytes that name a class: MFC reads the name into 64 bytes that end
/// with a zero.
pub(crate) const LONGEST_NAME: usize = 63;

const SCHEMA_ONE: [u8; 4] = [0xff, 0xff, 0x01, 0x00];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Declaration<'a> {
    pub(crate) offset: usize,
    pub(crate) schema: u16,
    pub(crate) name: &'a str,
}

impl Declaration<'_> {
    pub(crate) fn body(&self) -> Option<usize> {
        self.offset
            .checked_add(header::LEN)
            .and_then(|start| start.checked_add(self.name.len()))
    }

    pub(crate) fn is_distinct(&self) -> bool {
        self.name.len() >= 3
    }
}

/// Appends the declaration of the class `name`.
pub(crate) fn push_declaration(
    bytes: &mut Vec<u8>,
    schema: u16,
    name: &str,
) -> Result<(), std::num::TryFromIntError> {
    let length = u16::try_from(name.len())?;
    bytes.extend(u16::MAX.to_le_bytes());
    bytes.extend(schema.to_le_bytes());
    bytes.extend(length.to_le_bytes());
    bytes.extend_from_slice(name.as_bytes());
    Ok(())
}

/// The schema and the name bytes of the declaration header at `at`, whatever
/// the name holds. [`declaration_at`] also asks for a class name.
pub(crate) fn declaration_head(bytes: &[u8], at: usize) -> Option<(u16, &[u8])> {
    let start = at.checked_add(header::LEN)?;
    let head = bytes.get(at..start)?;
    if View::u16_le_at(head, header::TAG)? != u16::MAX {
        return None;
    }
    let schema = View::u16_le_at(head, header::SCHEMA)?;
    let length = usize::from(View::u16_le_at(head, header::NAME_LENGTH)?);
    Some((schema, bytes.get(start..start.checked_add(length)?)?))
}

pub(crate) fn declaration_at(bytes: &[u8], at: usize) -> Option<Declaration<'_>> {
    let (schema, name) = declaration_head(bytes, at)?;
    let letter = |byte: &u8| byte.is_ascii_alphanumeric() || *byte == b'_';
    if schema == u16::MAX
        || !(1..=LONGEST_NAME).contains(&name.len())
        || name[0].is_ascii_digit()
        || !name.iter().all(letter)
    {
        return None;
    }
    Some(Declaration {
        offset: at,
        schema,
        name: std::str::from_utf8(name).ok()?,
    })
}

pub(crate) fn declarations(bytes: &[u8]) -> impl Iterator<Item = Declaration<'_>> {
    marked(bytes, &SCHEMA_ONE[..2])
}

pub(crate) fn schema_one_declarations(bytes: &[u8]) -> impl Iterator<Item = Declaration<'_>> {
    marked(bytes, &SCHEMA_ONE)
}

fn marked<'a>(
    bytes: &'a [u8],
    marker: &'static [u8],
) -> impl Iterator<Item = Declaration<'a>> + use<'a> {
    let finder = memchr::memmem::Finder::new(marker);
    let mut from: usize = 0;
    std::iter::from_fn(move || loop {
        let at = from.checked_add(finder.find(bytes.get(from..)?)?)?;
        let Some(declaration) = declaration_at(bytes, at) else {
            from = at.checked_add(1)?;
            continue;
        };
        from = declaration.body()?;
        return Some(declaration);
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::put_class_declaration;

    #[test]
    fn a_stream_gives_its_declarations_in_order() {
        let mut bytes = vec![0xff; 5];
        bytes.push(0);
        let first = put_class_declaration(&mut bytes, 1, "moPart_c");
        bytes.extend([0xff, 0xff, 7]);
        let second = put_class_declaration(&mut bytes, 0x1a0, "_Vendor9");
        bytes.extend([0xff, 0xff]);
        let found = declarations(&bytes).collect::<Vec<_>>();
        assert_eq!(
            found
                .iter()
                .map(|found| (found.offset, found.schema, found.name))
                .collect::<Vec<_>>(),
            [(first, 1, "moPart_c"), (second, 0x1a0, "_Vendor9")]
        );
        assert_eq!(found[0].body(), Some(first + 6 + "moPart_c".len()));
        assert_eq!(
            schema_one_declarations(&bytes).collect::<Vec<_>>(),
            found[..1]
        );
    }

    #[test]
    fn a_marker_before_other_bytes_is_no_declaration() {
        let declared = |schema: u16, name: &str| {
            let mut bytes = Vec::new();
            put_class_declaration(&mut bytes, schema, name);
            declaration_at(&bytes, 0).is_some()
        };
        assert!(declared(0, "M"));
        assert!(!declared(1, ""));
        assert!(declared(1, &"a".repeat(63)));
        assert!(!declared(1, &"a".repeat(64)));
        assert!(!declared(1, "mo-Part"));
        assert!(!declared(1, "9mo"));
        assert!(!declared(u16::MAX, "moPart_c"));
        assert!(declaration_at(b"\xff\xff\x01\x00\x08\x00moPart", 0).is_none());
        assert!(declaration_at(b"\xff\xff\x01", 0).is_none());
        assert!(declaration_at(b"", 1).is_none());
    }
}
