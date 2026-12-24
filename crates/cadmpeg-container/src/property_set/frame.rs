// SPDX-License-Identifier: Apache-2.0
//! The sections, the value ranges and the dictionary of a property-set stream.

use cadmpeg_core::decode::{index_from_u32, DecodeContext, View};
use cadmpeg_core::CodecError;

use super::layout::{
    dictionary_entry, property_entry, section_entry, section_header, stream_header,
};
use super::value::StoredText;
use super::Fault;

/// The header and the section list of a stream.
#[derive(Debug, Clone, Copy)]
pub struct PropertySetStream<'a> {
    /// The stated version.
    pub version: u16,
    /// The stated system identifier.
    pub system_identifier: u32,
    /// The stated class identifier, in stored byte order.
    pub clsid: [u8; 16],
    /// The section entries.
    list: View<'a>,
}

/// One entry of the section list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SectionEntry {
    /// The format identifier of the section, in stored byte order.
    pub fmtid: [u8; 16],
    /// Offset of the section from the first byte of the stream.
    pub offset: usize,
}

impl<'a> PropertySetStream<'a> {
    /// Whether `bytes` start with the byte-order mark of a property set.
    #[must_use]
    pub fn has_byte_order_mark(bytes: &[u8]) -> bool {
        View::u16_le_at(bytes, stream_header::BYTE_ORDER) == Some(stream_header::BYTE_ORDER_VALUE)
    }

    /// Reads the header of `stream` and bounds its section list.
    ///
    /// # Errors
    ///
    /// Returns a fault when the stream ends in the header or in the section
    /// list, or has another byte-order mark.
    pub fn read(mut stream: View<'a>) -> Result<Self, Fault> {
        let short = Fault::Header(stream.location());
        let mut header = stream
            .req_take_child(stream_header::LEN)
            .map_err(|_| short)?;
        let record = header.window();
        let word = |offset| View::u32_le_at(record, offset).ok_or(short);
        let half = |offset| View::u16_le_at(record, offset).ok_or(short);
        if !Self::has_byte_order_mark(record) {
            return Err(Fault::ByteOrder);
        }
        let outside = Fault::SectionList(stream.location());
        let sections = stream
            .counted(
                u64::from(word(stream_header::SECTION_COUNT)?),
                section_entry::LEN,
            )
            .ok_or(outside)?
            .get();
        Ok(Self {
            version: half(stream_header::VERSION)?,
            system_identifier: word(stream_header::SYSTEM_IDENTIFIER)?,
            clsid: header
                .skip(stream_header::CLSID)
                .and_then(|()| header.array())
                .ok_or(short)?,
            list: stream
                .req_take_child(sections * section_entry::LEN)
                .map_err(|_| outside)?,
        })
    }

    /// The number of sections.
    #[must_use]
    pub fn section_count(&self) -> usize {
        self.list.window().len() / section_entry::LEN
    }

    /// Offset of the first byte after the section list, from the first byte of
    /// the stream.
    #[must_use]
    pub fn list_end(&self) -> usize {
        stream_header::LEN + self.list.window().len()
    }

    /// The section entries, in stored order.
    pub fn sections(&self) -> impl Iterator<Item = SectionEntry> + 'a {
        let mut list = self.list;
        std::iter::from_fn(move || {
            let mut entry = list.req_take_child(section_entry::LEN).ok()?;
            let offset = View::u32_le_at(entry.window(), section_entry::SECTION_OFFSET)?;
            entry.skip(section_entry::FMTID)?;
            Some(SectionEntry {
                fmtid: entry.array()?,
                offset: index_from_u32(offset),
            })
        })
    }
}

/// The bytes and the property list of a section.
#[derive(Debug, Clone, Copy)]
pub struct Section<'a> {
    /// The section, as long as it states.
    pub view: View<'a>,
    /// The property entries.
    list: View<'a>,
}

/// One entry of the property list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PropertyEntry {
    /// The property identifier.
    pub id: u32,
    /// Offset of the value from the first byte of the section.
    pub offset: u32,
}

impl<'a> Section<'a> {
    /// The bytes of the section that starts `offset` bytes after the start of
    /// `stream`, as many as it states.
    ///
    /// # Errors
    ///
    /// Returns a fault when the section passes the end of `stream` or is
    /// shorter than its header.
    pub fn extent(stream: View<'a>, offset: usize) -> Result<View<'a>, Fault> {
        let mut rest = tail(stream, offset, "section size")?;
        let size = View::u32_le_at(rest.window(), section_header::SIZE)
            .ok_or_else(|| truncated(rest, "section size"))?;
        let view = rest
            .req_take_child(index_from_u32(size))
            .map_err(|_| Fault::Section)?;
        if view.window().len() < section_header::LEN {
            return Err(truncated(view, "section header"));
        }
        Ok(view)
    }

    /// Reads the section that starts `offset` bytes after the start of
    /// `stream` and does not pass its end.
    ///
    /// # Errors
    ///
    /// Returns a fault when the section or its property list is not bounded.
    pub fn read(stream: View<'a>, offset: usize) -> Result<Self, Fault> {
        let view = Self::extent(stream, offset)?;
        let mut list = view;
        let header = list
            .req_take(section_header::LEN)
            .map_err(|_| truncated(view, "section header"))?;
        let count = View::u32_le_at(header, section_header::PROPERTY_COUNT)
            .ok_or_else(|| truncated(view, "property count"))?;
        let outside = Fault::PropertyList(list.location());
        let count = list
            .counted(u64::from(count), property_entry::LEN)
            .ok_or(outside)?
            .get();
        Ok(Self {
            view,
            list: list
                .req_take_child(count * property_entry::LEN)
                .map_err(|_| outside)?,
        })
    }

    /// The number of property entries.
    #[must_use]
    pub fn property_count(&self) -> usize {
        self.list.window().len() / property_entry::LEN
    }

    /// Offset of the first byte after the property list, from the first byte
    /// of the section.
    #[must_use]
    pub fn list_end(&self) -> usize {
        section_header::LEN + self.list.window().len()
    }

    /// The property entries, in stored order.
    pub fn properties(&self) -> impl Iterator<Item = PropertyEntry> + 'a {
        let mut list = self.list;
        std::iter::from_fn(move || {
            let entry = list.take(property_entry::LEN)?;
            Some(PropertyEntry {
                id: View::u32_le_at(entry, property_entry::PROPERTY_ID)?,
                offset: View::u32_le_at(entry, property_entry::VALUE_OFFSET)?,
            })
        })
    }

    /// The bytes from the value at `offset` to the end of the section.
    ///
    /// # Errors
    ///
    /// Returns a fault when `offset` passes the end of the section.
    pub fn value_at(&self, offset: u32) -> Result<View<'a>, Fault> {
        tail(self.view, index_from_u32(offset), "property value")
    }

    /// The bytes of each value, which end where the next value of the section
    /// starts.
    ///
    /// # Errors
    ///
    /// Returns [`Fault::ValueOffset`] for the first value that has no bytes of
    /// its own on a multiple of four after the property list, and a resource
    /// error when the ranges do not fit the retained-byte budget.
    pub fn slots(&self, ctx: &DecodeContext<'_>) -> Result<Slots<'a>, CodecError> {
        let mut order = ctx.alloc_filled(
            self.property_count(),
            (0_u32, 0_u32),
            "allocate property value ranges",
        )?;
        let first = self.list_end();
        for (slot, entry) in order.iter_mut().zip(self.properties()) {
            let offset = index_from_u32(entry.offset);
            if offset < first || !offset.is_multiple_of(4) || offset >= self.view.window().len() {
                return Err(Fault::ValueOffset { id: entry.id }.into());
            }
            *slot = (entry.offset, entry.id);
        }
        let in_order = order.windows(2).all(|pair| pair[0].0 < pair[1].0);
        if !in_order {
            order.sort_unstable();
            if let Some(pair) = order.windows(2).find(|pair| pair[0].0 == pair[1].0) {
                return Err(Fault::ValueOffset { id: pair[1].1 }.into());
            }
        }
        Ok(Slots {
            section: self.view,
            order,
            in_order,
        })
    }
}

/// The values of a section, in the order of their bytes.
#[derive(Debug)]
pub struct Slots<'a> {
    section: View<'a>,
    /// The offset and the property of each value, by offset.
    order: Vec<(u32, u32)>,
    /// Whether the property list has the same order.
    pub in_order: bool,
}

/// The bytes of one value.
#[derive(Debug, Clone, Copy)]
pub struct Slot<'a> {
    /// The property that has the value.
    pub id: u32,
    /// The value, with its padding.
    pub view: View<'a>,
}

impl<'a> Slots<'a> {
    /// The values, in the order of their bytes.
    pub fn iter(&self) -> impl Iterator<Item = Slot<'a>> + '_ {
        self.order
            .iter()
            .enumerate()
            .filter_map(move |(index, &(offset, id))| {
                let end = self
                    .order
                    .get(index + 1)
                    .map_or(self.section.window().len(), |next| index_from_u32(next.0));
                let mut slot = tail(self.section, index_from_u32(offset), "property value").ok()?;
                let view = slot.req_take_child(end - index_from_u32(offset)).ok()?;
                Some(Slot { id, view })
            })
    }

    /// The bytes of the first value of property `id`.
    #[must_use]
    pub fn find(&self, id: u32) -> Option<View<'a>> {
        self.iter().find(|slot| slot.id == id).map(|slot| slot.view)
    }
}

/// How a dictionary fills each name to a multiple of four bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NamePadding {
    /// It does not. The next entry follows the name.
    Packed,
    /// With zero bytes.
    Zero,
    /// With bytes of any value.
    Any,
}

/// The entries of a dictionary: a property identifier and its name.
///
/// The iteration ends with the first entry that does not read.
#[derive(Debug, Clone, Copy)]
pub struct Dictionary<'a> {
    cursor: View<'a>,
    code_page: u16,
    padding: NamePadding,
    left: usize,
}

impl<'a> Dictionary<'a> {
    /// Reads the dictionary at the start of `view`, whose names are in
    /// `code_page`.
    ///
    /// # Errors
    ///
    /// Returns a fault when `view` cannot hold the entries that it counts.
    pub fn read(view: View<'a>, code_page: u16, padding: NamePadding) -> Result<Self, Fault> {
        let mut cursor = view;
        let count = cursor
            .req_u32_le()
            .map_err(|_| truncated(view, "dictionary entry count"))?;
        let left = cursor
            .counted(u64::from(count), dictionary_entry::LEN)
            .ok_or(Fault::Dictionary(cursor.location()))?
            .get();
        Ok(Self {
            cursor,
            code_page,
            padding,
            left,
        })
    }

    /// The number of entries that are not read yet.
    #[must_use]
    pub fn left(&self) -> usize {
        self.left
    }

    /// The bytes after the entries that are read.
    #[must_use]
    pub fn rest(&self) -> &'a [u8] {
        self.cursor.unread()
    }

    fn entry(&mut self) -> Result<(u32, StoredText<'a>), Fault> {
        let cut = truncated(self.cursor, "dictionary entry");
        let entry = self
            .cursor
            .req_take(dictionary_entry::LEN)
            .map_err(|_| cut)?;
        let id = View::u32_le_at(entry, dictionary_entry::PROPERTY_ID).ok_or(cut)?;
        let units = View::u32_le_at(entry, dictionary_entry::NAME_LENGTH).ok_or(cut)?;
        let name =
            StoredText::take_units(&mut self.cursor, units, self.code_page, "dictionary name")?;
        match self.padding {
            NamePadding::Packed => {}
            NamePadding::Zero => {
                if take_padding(&mut self.cursor)?
                    .iter()
                    .any(|byte| *byte != 0)
                {
                    return Err(Fault::Padding);
                }
            }
            NamePadding::Any => {
                take_padding(&mut self.cursor)?;
            }
        }
        Ok((id, name))
    }
}

impl<'a> Iterator for Dictionary<'a> {
    type Item = Result<(u32, StoredText<'a>), Fault>;

    fn next(&mut self) -> Option<Self::Item> {
        self.left = self.left.checked_sub(1)?;
        let entry = self.entry();
        if entry.is_err() {
            self.left = 0;
        }
        Some(entry)
    }
}

/// Takes the bytes from the cursor to the next multiple of four from the start
/// of the window.
pub(super) fn take_padding<'a>(cursor: &mut View<'a>) -> Result<&'a [u8], Fault> {
    let location = cursor.location();
    cursor
        .req_take((4 - cursor.read_len() % 4) % 4)
        .map_err(|_| Fault::Truncated {
            field: "padding",
            location,
        })
}

/// The bytes of `view` from `offset`, where `field` starts.
fn tail<'a>(view: View<'a>, offset: usize, field: &'static str) -> Result<View<'a>, Fault> {
    let mut rest = view;
    rest.skip(offset)
        .and_then(|()| rest.req_take_child(rest.remaining()).ok())
        .ok_or(Fault::Truncated {
            field,
            location: view.location_at(view.end()),
        })
}

/// The fault of `field`, which does not fit at the cursor of `view`.
pub(super) fn truncated(view: View<'_>, field: &'static str) -> Fault {
    Fault::Truncated {
        field,
        location: view.location(),
    }
}
