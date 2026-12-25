// SPDX-License-Identifier: Apache-2.0
//! The class declaration that an MFC `CArchive` stream writes before the first
//! object of a class: `ff ff`, the schema of the class, the length of its name
//! and the name (`docs/formats/sldprt.md` §8). The object's body follows.

use crate::layout::mfc_new_class_header as header;
use cadmpeg_core::decode::View;

/// The most bytes that name a class: MFC reads the name into 64 bytes that end
/// with a zero.
pub(crate) const LONGEST_NAME: usize = 63;

/// The marker of a declaration with the schema that feature, sketch and display
/// classes write.
const SCHEMA_ONE: [u8; 4] = [0xff, 0xff, 0x01, 0x00];

/// One class declaration of a byte stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Declaration<'a> {
    pub(crate) offset: usize,
    pub(crate) schema: u16,
    pub(crate) name: &'a str,
}

impl Declaration<'_> {
    /// The offset after the declaration, where the body of its object starts.
    pub(crate) fn body(&self) -> usize {
        self.offset + header::LEN + self.name.len()
    }

    /// Whether the name is long enough to set the declaration apart from other
    /// bytes, for a reader that looks for objects in bytes it does not read.
    pub(crate) fn is_distinct(&self) -> bool {
        self.name.len() >= 3
    }
}

/// The class declaration at `at`. The schema `ffff` belongs to a run of `ff`
/// bytes and not to a declaration, and a class name is an identifier.
pub(crate) fn declaration_at(bytes: &[u8], at: usize) -> Option<Declaration<'_>> {
    let start = at.checked_add(header::LEN)?;
    let head = bytes.get(at..start)?;
    let schema = View::u16_le_at(head, header::SCHEMA)?;
    let length = usize::from(View::u16_le_at(head, header::NAME_LENGTH)?);
    if View::u16_le_at(head, header::TAG)? != u16::MAX
        || schema == u16::MAX
        || !(1..=LONGEST_NAME).contains(&length)
    {
        return None;
    }
    let name = bytes.get(start..start + length)?;
    let letter = |byte: &u8| byte.is_ascii_alphanumeric() || *byte == b'_';
    if name[0].is_ascii_digit() || !name.iter().all(letter) {
        return None;
    }
    Some(Declaration {
        offset: at,
        schema,
        name: std::str::from_utf8(name).ok()?,
    })
}

/// The class declarations of `bytes`, in stream order.
pub(crate) fn declarations(bytes: &[u8]) -> impl Iterator<Item = Declaration<'_>> {
    marked(bytes, &SCHEMA_ONE[..2])
}

/// The class declarations of `bytes` with the schema `1`, in stream order.
pub(crate) fn schema_one_declarations(bytes: &[u8]) -> impl Iterator<Item = Declaration<'_>> {
    marked(bytes, &SCHEMA_ONE)
}

fn marked<'a>(
    bytes: &'a [u8],
    marker: &'static [u8],
) -> impl Iterator<Item = Declaration<'a>> + use<'a> {
    let finder = memchr::memmem::Finder::new(marker);
    let mut from = 0;
    std::iter::from_fn(move || loop {
        let at = from + finder.find(bytes.get(from..)?)?;
        let declaration = declaration_at(bytes, at);
        from = declaration.map_or(at + 1, |declaration| declaration.body());
        if declaration.is_some() {
            return declaration;
        }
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
        assert_eq!(found[0].body(), first + 6 + "moPart_c".len());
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

    #[test]
    fn a_name_of_three_bytes_is_distinct() {
        for (name, distinct) in [("M", false), ("mo", false), ("moA", true)] {
            let mut bytes = Vec::new();
            put_class_declaration(&mut bytes, 1, name);
            let declaration = declaration_at(&bytes, 0).expect("the declaration reads");
            assert_eq!(declaration.is_distinct(), distinct);
        }
    }
}
