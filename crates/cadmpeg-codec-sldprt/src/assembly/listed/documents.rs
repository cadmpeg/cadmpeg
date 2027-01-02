// SPDX-License-Identifier: Apache-2.0
//! The documents that an assembly's configuration stream lists.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;

use super::components::declared;
use super::text::{tag, text, Tag};
use crate::layout::listed_document_end as document_end;
use crate::layout::listed_document_tail as document_tail;

const LIST_CLASS: &str = "moExtObjectList_c";
const DOCUMENT_CLASS: &str = "moExtObject_c";
const STRING_CLASS: &str = "moCStringHandle_c";

/// The `swVersion` from which a document object has more parts
/// (`docs/formats/sldprt.md` §2.3).
const LONGER_DOCUMENT_VERSION: u32 = 9000;

/// The document paths by the number of the document object.
pub(super) type Documents = BTreeMap<u32, String>;

/// Reads the document list. `None` when the stream has no list, or one of
/// another layout.
pub(super) fn read(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    version: u32,
) -> Result<Option<Documents>, CodecError> {
    if version >= LONGER_DOCUMENT_VERSION {
        return Ok(None);
    }
    let Some((mut list, count)) = List::declared(ctx, payload) else {
        return Ok(None);
    };
    let mut documents = Documents::new();
    for _ in 0..count {
        ctx.charge_entities(1, "read SolidWorks listed document")?;
        let Some((number, path)) = list.document()? else {
            return Ok(None);
        };
        documents.insert(number, path);
    }
    Ok(Some(documents))
}

/// The strings of the path and name handles in the document list, by map index, up to the end of
/// the list or to the first document of another layout.
pub(in crate::assembly) fn strings(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
) -> Result<BTreeMap<u32, String>, CodecError> {
    let Some((mut list, count)) = List::declared(ctx, payload) else {
        return Ok(BTreeMap::new());
    };
    for _ in 0..count {
        ctx.charge_entities(1, "read SolidWorks listed document")?;
        if list.document()?.is_none() {
            break;
        }
    }
    Ok(list.strings)
}

/// The numbers of the two classes and of the next object or class.
#[derive(Clone, Copy)]
struct Numbers {
    document: u32,
    string: u32,
    next: u32,
}

impl Numbers {
    /// The next number, `None` when the numbers run out.
    fn take(&mut self) -> Option<u32> {
        let number = self.next;
        self.next = number.checked_add(1)?;
        Some(number)
    }
}

struct List<'a> {
    ctx: &'a DecodeContext<'a>,
    payload: &'a [u8],
    at: usize,
    numbers: Option<Numbers>,
    strings: BTreeMap<u32, String>,
}

impl<'a> List<'a> {
    /// The list that `payload` declares, and the count of its documents.
    fn declared(ctx: &'a DecodeContext<'a>, payload: &'a [u8]) -> Option<(Self, u16)> {
        let (_, start) = declared(payload, 0, LIST_CLASS)?;
        let count = View::u16_le_at(payload, start)?;
        let list = Self {
            ctx,
            payload,
            at: start.checked_add(size_of::<u16>())?,
            numbers: None,
            strings: BTreeMap::new(),
        };
        Some((list, count))
    }

    /// The number and the path of the document object at the position, which
    /// moves to its end.
    fn document(&mut self) -> Result<Option<(u32, String)>, CodecError> {
        let Some((document, after)) = tag(self.payload, self.at) else {
            return Ok(None);
        };
        let numbers = match self.numbers {
            Some(numbers) => Some(numbers),
            None => self.first_numbers(document, after),
        };
        let Some(mut numbers) = numbers else {
            return Ok(None);
        };
        let class = match document {
            Tag::Declaration(DOCUMENT_CLASS) => numbers.take(),
            Tag::Class(class) => Some(class).filter(|class| *class == numbers.document),
            _ => None,
        };
        let (Some(class), Some(number)) = (class, numbers.take()) else {
            return Ok(None);
        };
        numbers.document = class;
        self.numbers = Some(numbers);
        self.at = after;
        let Some(path) = self.string()? else {
            return Ok(None);
        };
        if self.string()?.is_none() {
            return Ok(None);
        }
        let Some(configuration) = self.at.checked_add(document_tail::CONFIGURATION) else {
            return Ok(None);
        };
        let Some((_, end)) = text(self.ctx, self.payload, configuration)? else {
            return Ok(None);
        };
        let Some(next_at) = end.checked_add(document_end::LEN) else {
            return Ok(None);
        };
        self.at = next_at;
        Ok(Some((number, path)))
    }

    /// The numbers before the first document object. Its path declares the
    /// string class, and its name repeats that class by number.
    fn first_numbers(&self, document: Tag<'_>, after: usize) -> Option<Numbers> {
        if document != Tag::Declaration(DOCUMENT_CLASS) {
            return None;
        }
        let (Tag::Declaration(STRING_CLASS), path) = tag(self.payload, after)? else {
            return None;
        };
        let name = cadmpeg_core::mfc_string::text_range(self.payload, path)?.end;
        let (Tag::Class(string), _) = tag(self.payload, name)? else {
            return None;
        };
        // The document class, the document and the string class are numbered in
        // this order.
        let next = string.checked_sub(2)?;
        Some(Numbers {
            document: next,
            string,
            next,
        })
    }

    /// The string of the handle at the position, which moves to its end. An
    /// absent handle gives an empty string.
    fn string(&mut self) -> Result<Option<String>, CodecError> {
        let (Some((handle, after)), Some(numbers)) =
            (tag(self.payload, self.at), &mut self.numbers)
        else {
            return Ok(None);
        };
        let class = match handle {
            Tag::Object(0) => {
                self.at = after;
                return Ok(Some(String::new()));
            }
            Tag::Object(number) => {
                self.at = after;
                let Some(string) = self.strings.get(&number) else {
                    return Ok(None);
                };
                self.ctx.retain_bytes(
                    cadmpeg_core::decode::u64_from_index(string.len()),
                    "repeat SolidWorks listed document string",
                )?;
                return Ok(Some(string.clone()));
            }
            Tag::Declaration(STRING_CLASS) => numbers.take(),
            Tag::Class(class) => Some(class).filter(|class| *class == numbers.string),
            Tag::Declaration(_) => None,
        };
        let (Some(class), Some(number)) = (class, numbers.take()) else {
            return Ok(None);
        };
        numbers.string = class;
        let Some((string, end)) = text(self.ctx, self.payload, after)? else {
            return Ok(None);
        };
        self.at = end;
        self.strings.insert(number, string.clone());
        Ok(Some(string))
    }
}
