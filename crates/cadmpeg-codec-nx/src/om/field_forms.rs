// SPDX-License-Identifier: Apache-2.0
//! The links, lists, and strings of an object-model field
//! (`siemens_nx.md` §3.4).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::bytes::take_at;

use super::model_objects::{read_model_ref, ModelRef};
use super::number_token::read_index;

/// The byte of a held-object field that holds none.
pub(super) const NO_OBJECT: u8 = 0;

fn read_byte(bytes: &[u8], at: &mut usize) -> Option<u8> {
    take_at(bytes, at, 1)?.first().copied()
}

/// Reads the length of a list.
pub(super) fn read_list(bytes: &[u8], at: &mut usize) -> Option<usize> {
    const EMPTY: u8 = 0;
    const FILLED: u8 = 1;
    match read_byte(bytes, at)? {
        EMPTY => Some(0),
        FILLED => read_index(bytes, at),
        _ => None,
    }
}

/// What a link field names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Link {
    Null,
    /// An object of the same section.
    Record(usize),
    /// A link row of the section, by its place.
    Row(usize),
}

/// Reads a link of the object `own`.
pub(super) fn read_link(bytes: &[u8], at: &mut usize, own: usize) -> Option<Link> {
    const ROW_OF_ONE_BYTE: u8 = 0xf0;
    const ROW_OF_TWO_BYTES: u8 = 0xf1;
    let width = match *bytes.get(*at)? {
        ROW_OF_ONE_BYTE => 1,
        ROW_OF_TWO_BYTES => 2,
        _ => {
            return Some(match read_model_ref(bytes, at, own)? {
                ModelRef::Null => Link::Null,
                ModelRef::Index(index) => Link::Record(index),
            });
        }
    };
    let mut end = at.checked_add(1)?;
    let row = take_at(bytes, &mut end, width)?;
    *at = end;
    Some(Link::Row(
        row.iter()
            .fold(0, |row, byte| row << 8 | usize::from(*byte)),
    ))
}

/// Passes the link at `at` in an object whose place the reader does not know.
pub(super) fn pass_link(bytes: &[u8], mut at: usize) -> Option<usize> {
    // The smallest place from which each one-byte link names an object.
    const OWN: usize = 0x40;
    read_link(bytes, &mut at, OWN)?;
    Some(at)
}

/// A string field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FieldString<'a> {
    Empty,
    Own(&'a [u8]),
    /// A string that the class holds for several objects.
    Listed,
}

/// The first byte of a string that the class holds for several objects.
pub(super) const LISTED_STRING: u8 = 5;

pub(super) fn read_string<'a>(bytes: &'a [u8], at: &mut usize) -> Option<FieldString<'a>> {
    const OWN: u8 = 3;
    match read_byte(bytes, at)? {
        NO_STRING => Some(FieldString::Empty),
        OWN => read_own_string(bytes, at),
        LISTED_STRING => {
            read_index(bytes, at)?;
            Some(FieldString::Listed)
        }
        _ => None,
    }
}

/// Reads a text, which has another first byte than a string.
pub(super) fn read_text<'a>(bytes: &'a [u8], at: &mut usize) -> Option<FieldString<'a>> {
    const OWN: u8 = 4;
    match read_byte(bytes, at)? {
        NO_STRING => Some(FieldString::Empty),
        OWN => read_own_string(bytes, at),
        _ => None,
    }
}

const NO_STRING: u8 = 0;

fn read_own_string<'a>(bytes: &'a [u8], at: &mut usize) -> Option<FieldString<'a>> {
    let len = read_index(bytes, at)?;
    match take_at(bytes, at, len)?.split_last()? {
        (0, text) => Some(FieldString::Own(text)),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
