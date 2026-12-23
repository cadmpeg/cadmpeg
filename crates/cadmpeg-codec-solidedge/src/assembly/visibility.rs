// SPDX-License-Identifier: Apache-2.0
//! The display states of `IOT/Default` (`docs/formats/solidedge.md` §9.12).
//!
//! The stream is a form word and one root node. The members of the root node
//! are records of the document's occurrences; the members of a nested node are
//! objects of the referenced document and state none of them.

use std::collections::BTreeSet;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;

use super::HIDDEN_FLAG;
use crate::layout::{
    visibility_header, visibility_placement, visibility_property, visibility_record,
};

/// The form whose nodes store no property table and whose records store no
/// reserved word.
const FORM_SHORT: u32 = 1;
/// The form whose nodes store a property table.
const FORM_PROPERTIES: u32 = 2;
/// The flag of a node; a record without it is an entry.
const NODE_FLAG: u32 = 0x8000_0000;
/// The flags of an entry that each add one word after its head.
const WORD_FLAGS: u32 = 0x0008_0001;
/// The flag of an entry with a placement block after its head and words.
const PLACEMENT_FLAG: u32 = 0x8000;
/// The two words that open a placement block of one placement.
const PLACEMENT_HEAD: [u32; 2] = [1, 1];

/// What the stream states about the occurrences of the document.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Visibility {
    pub(super) hidden: BTreeSet<u32>,
    /// The form word, where it is not [`FORM_PROPERTIES`].
    pub(super) assumed_form: Option<u32>,
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
    short: bool,
}

impl Reader<'_> {
    fn word(&mut self) -> Option<u32> {
        let word = View::u32_le_at(self.bytes, self.at)?;
        self.at = self.at.checked_add(4)?;
        Some(word)
    }

    /// The flags and the object of the record at the cursor.
    fn head(&mut self) -> Option<(u32, u32)> {
        let flags = self.word()?;
        if !self.short {
            self.at = self
                .at
                .checked_add(visibility_record::OCCURRENCE - visibility_record::RESERVED)?;
        }
        Some((flags, self.word()?))
    }

    /// Step over the data that `flags` adds after the head of an entry.
    fn entry_data(&mut self, flags: u32) -> Option<()> {
        for _ in 0..(flags & WORD_FLAGS).count_ones() {
            self.word()?;
        }
        if flags & PLACEMENT_FLAG != 0 {
            let start = self.at;
            if [self.word()?, self.word()?] != PLACEMENT_HEAD {
                return None;
            }
            self.at = start.checked_add(visibility_placement::LEN)?;
            self.bytes.get(start..self.at)?;
        }
        Some(())
    }

    /// The member count of the node whose head ends at the cursor. The
    /// property table before it states no visibility.
    fn members(&mut self) -> Option<u32> {
        if !self.short {
            let properties = usize::try_from(self.word()?).ok()?;
            self.at = properties
                .checked_mul(visibility_property::LEN)?
                .checked_add(self.at)?;
        }
        self.word()
    }
}

/// Read the members of the node whose head ends at the cursor. `hidden`
/// collects the hidden members of the root node. `None` where the node does
/// not fit in the stream.
fn node(
    ctx: &DecodeContext<'_>,
    reader: &mut Reader<'_>,
    mut hidden: Option<&mut BTreeSet<u32>>,
) -> Result<Option<()>, CodecError> {
    let _depth = ctx.enter_nested("Solid Edge occurrence visibility nesting")?;
    let Some(count) = reader.members() else {
        return Ok(None);
    };
    for _ in 0..count {
        let Some((flags, object)) = reader.head() else {
            return Ok(None);
        };
        if let Some(hidden) = hidden.as_deref_mut() {
            if flags & HIDDEN_FLAG != 0 {
                hidden.insert(object);
            }
        }
        if flags & NODE_FLAG != 0 {
            if node(ctx, reader, None)?.is_none() {
                return Ok(None);
            }
        } else if reader.entry_data(flags).is_none() {
            return Ok(None);
        }
    }
    Ok(Some(()))
}

/// The visibility that `bytes` states, or `None` where the root node does not
/// fit in the stream. Bytes after the root node are not read.
pub(super) fn read(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
) -> Result<Option<Visibility>, CodecError> {
    let Some(form) = View::u32_le_at(bytes, visibility_header::FORM) else {
        return Ok(None);
    };
    let mut reader = Reader {
        bytes,
        at: visibility_header::LEN,
        short: form == FORM_SHORT,
    };
    if reader
        .head()
        .is_none_or(|(flags, _)| flags & NODE_FLAG == 0)
    {
        return Ok(None);
    }
    let mut hidden = BTreeSet::new();
    Ok(
        node(ctx, &mut reader, Some(&mut hidden))?.map(|()| Visibility {
            hidden,
            assumed_form: (form != FORM_PROPERTIES).then_some(form),
        }),
    )
}
