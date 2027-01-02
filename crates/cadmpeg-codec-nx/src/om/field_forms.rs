// SPDX-License-Identifier: Apache-2.0
//! The links, lists, and strings of an object-model field
//! (`siemens_nx.md` §3.4).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::bytes::take_at;

use super::model_objects::{read_model_ref, ModelRef};
use super::number_token::read_index;

/// The byte of a held-object field that holds none.
pub(super) const NO_OBJECT: u8 = 0;

pub(super) fn read_byte(bytes: &[u8], at: &mut usize) -> Option<u8> {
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
    /// A link row of the section.
    Row,
}

/// Reads a link of the object `own`.
pub(super) fn read_link(bytes: &[u8], at: &mut usize, own: usize) -> Option<Link> {
    const ROW_OF_ONE_BYTE: u8 = 0xf0;
    const ROW_OF_TWO_BYTES: u8 = 0xf1;
    let width = match *bytes.get(*at)? {
        ROW_OF_ONE_BYTE => 2,
        ROW_OF_TWO_BYTES => 3,
        _ => {
            return Some(match read_model_ref(bytes, at, own)? {
                ModelRef::Null => Link::Null,
                ModelRef::Index(index) => Link::Record(index),
            });
        }
    };
    take_at(bytes, at, width)?;
    Some(Link::Row)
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
    const EMPTY: u8 = 0;
    const OWN: u8 = 3;
    match read_byte(bytes, at)? {
        EMPTY => Some(FieldString::Empty),
        OWN => {
            let len = read_index(bytes, at)?;
            match take_at(bytes, at, len)?.split_last()? {
                (0, text) => Some(FieldString::Own(text)),
                _ => None,
            }
        }
        LISTED_STRING => {
            read_index(bytes, at)?;
            Some(FieldString::Listed)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests;
