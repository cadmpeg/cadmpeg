// SPDX-License-Identifier: Apache-2.0
//! The body head of a knit (`moSewRefSurface_c`).

use crate::carchive::reader::Reader;

/// The bytes from the end of the feature fields in which the head of a knit starts.
const HEAD_REACH: usize = 64;
/// The most references in a list of the head.
const REFERENCES: u16 = 4096;
const BODIES: u32 = 256;
/// A u16 reference with this value has its index in the u32 after it.
const LONG_REFERENCE: u16 = 0x7fff;
const NEW_OBJECT: u32 = 0x8000_0000;

/// Keep the bodies that the knit makes, whose object starts at `at` and whose feature fields end
/// here.
pub(super) fn note(reader: &mut Reader<'_>, at: usize) {
    let mut starts = (reader.p..reader.len()).take(HEAD_REACH);
    if let Some(made) = starts.find_map(|start| made_bodies(reader, start)) {
        reader.made_bodies.push((at, made));
    }
}

/// The identifiers of the bodies that the head at `at` lists: u16 `1`, u16 `0` and a counted list
/// of references, u32 `1` and a second list, u16 `0`, then a counted list of identifiers, the u32
/// kind of the result and a u32 that is `0` or `1`.
fn made_bodies(reader: &Reader<'_>, at: usize) -> Option<Vec<u32>> {
    let word = |at: usize| reader.pu32(at).ok();
    let half = |at: usize| reader.pu16(at).ok();
    if word(at)? != 1 {
        return None;
    }
    let first = references(reader, at.checked_add(4)?)?;
    if word(first)? != 1 {
        return None;
    }
    let second = references(reader, first.checked_add(4)?)?;
    if half(second)? != 0 {
        return None;
    }
    let count = word(second.checked_add(2)?).filter(|count| (1..=BODIES).contains(count))?;
    let ids = second.checked_add(6)?;
    let end = ids.checked_add(usize::try_from(count).ok()?.checked_mul(4)?)?;
    if !matches!(word(end)?, 2 | 3) || word(end.checked_add(4)?)? > 1 {
        return None;
    }
    (ids..end).step_by(4).map(word).collect()
}

/// The end of the u16 count at `at` and that many references to objects of the stream.
fn references(reader: &Reader<'_>, at: usize) -> Option<usize> {
    let count = reader.pu16(at).ok().filter(|count| *count <= REFERENCES)?;
    let mut at = at.checked_add(2)?;
    for _ in 0..count {
        let index = reader.pu16(at).ok()?;
        at = at.checked_add(2)?;
        if index == LONG_REFERENCE {
            reader
                .pu32(at)
                .ok()
                .filter(|index| index & NEW_OBJECT == 0)?;
            at = at.checked_add(4)?;
        } else if index == 0 || index > LONG_REFERENCE {
            return None;
        }
    }
    Some(at)
}

#[cfg(test)]
mod tests {
    use super::note;
    use crate::test_support::carchive::read_with;

    /// A head after ten bytes of the feature: one reference, two references of which one is long,
    /// and the body `404` of the kind `kind`.
    fn head(kind: u32) -> Vec<u8> {
        let mut bytes = vec![0, 0, 1, 0, 0xfa, 0x90, 0, 0, 0, 0];
        bytes.extend(1_u32.to_le_bytes());
        bytes.extend([1, 0, 0xc3, 1]);
        bytes.extend(1_u32.to_le_bytes());
        bytes.extend([2, 0, 0xc4, 1, 0xff, 0x7f]);
        bytes.extend(70_000_u32.to_le_bytes());
        bytes.extend([0, 0]);
        for word in [1, 404, kind, 0] {
            bytes.extend(u32::to_le_bytes(word));
        }
        bytes.extend([0; 40]);
        bytes
    }

    fn made(bytes: &[u8]) -> Vec<(usize, Vec<u32>)> {
        read_with(bytes, None, |reader| {
            note(reader, 7);
            reader.made_bodies.clone()
        })
    }

    #[test]
    fn a_knit_lists_the_bodies_that_it_makes() {
        for kind in [2, 3] {
            assert_eq!(made(&head(kind)), [(7, vec![404])], "{kind}");
        }
    }

    #[test]
    fn a_head_whose_fields_do_not_hold_lists_no_body() {
        assert!(made(&head(4)).is_empty());
        let read = head(3);
        // A reference that is a class tag, no u16 `0` before the identifiers, and no identifier.
        for (at, value) in [(17, 0x81), (32, 1), (34, 0)] {
            let mut bytes = read.clone();
            bytes[at] = value;
            assert!(made(&bytes).is_empty(), "{at}");
        }
    }
}
