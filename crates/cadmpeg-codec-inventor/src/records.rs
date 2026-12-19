// SPDX-License-Identifier: Apache-2.0
//! Exact Inventor `RSe` metadata tables and bulk-record framing.

use cadmpeg_core::decode::{ArenaClass, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::Identity;
use cadmpeg_ir::unknown::part::outcome::PartOutcome;
use cadmpeg_ir::unknown::part::{Cause, Part};

use crate::layout::meta_body_prefix as meta_prefix;
use crate::layout::meta_reverse_header as reverse_header;
use crate::layout::meta_type_descriptor as type_desc;

pub(crate) mod long_references;
pub(crate) mod references;

const SECTION_COUNT: usize = 11;
const TERMINAL_ID_LEN: usize = 16;
const SECTION_11_PAYLOAD_LEN: usize = 0x48;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BlockDescriptor {
    ordinal: u32,
    stored: bool,
    payload_len: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TypeDescriptor {
    pub(crate) index: u32,
    pub(crate) id: [u8; 16],
    pub(crate) fields: [(u16, u32); 2],
}

/// An `RSe` metadata section number from 1 through 11.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "u8", into = "u8")]
pub(crate) enum MetaSectionNumber {
    One = 1,
    Two = 2,
    Three = 3,
    Four = 4,
    Five = 5,
    Six = 6,
    Seven = 7,
    Eight = 8,
    Nine = 9,
    Ten = 10,
    Eleven = 11,
}

impl TryFrom<u8> for MetaSectionNumber {
    type Error = String;

    fn try_from(number: u8) -> Result<Self, Self::Error> {
        match number {
            1 => Ok(Self::One),
            2 => Ok(Self::Two),
            3 => Ok(Self::Three),
            4 => Ok(Self::Four),
            5 => Ok(Self::Five),
            6 => Ok(Self::Six),
            7 => Ok(Self::Seven),
            8 => Ok(Self::Eight),
            9 => Ok(Self::Nine),
            10 => Ok(Self::Ten),
            11 => Ok(Self::Eleven),
            _ => Err(format!(
                "metadata section number {number} is outside 1..=11"
            )),
        }
    }
}

impl From<MetaSectionNumber> for u8 {
    fn from(number: MetaSectionNumber) -> Self {
        match number {
            MetaSectionNumber::One => 1,
            MetaSectionNumber::Two => 2,
            MetaSectionNumber::Three => 3,
            MetaSectionNumber::Four => 4,
            MetaSectionNumber::Five => 5,
            MetaSectionNumber::Six => 6,
            MetaSectionNumber::Seven => 7,
            MetaSectionNumber::Eight => 8,
            MetaSectionNumber::Nine => 9,
            MetaSectionNumber::Ten => 10,
            MetaSectionNumber::Eleven => 11,
        }
    }
}

impl std::fmt::Display for MetaSectionNumber {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        u8::from(*self).fmt(f)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReverseSectionNumber {
    Five,
    Six,
    Seven,
    Eight,
    Nine,
    Ten,
    Eleven,
}

impl From<ReverseSectionNumber> for MetaSectionNumber {
    fn from(number: ReverseSectionNumber) -> Self {
        match number {
            ReverseSectionNumber::Five => Self::Five,
            ReverseSectionNumber::Six => Self::Six,
            ReverseSectionNumber::Seven => Self::Seven,
            ReverseSectionNumber::Eight => Self::Eight,
            ReverseSectionNumber::Nine => Self::Nine,
            ReverseSectionNumber::Ten => Self::Ten,
            ReverseSectionNumber::Eleven => Self::Eleven,
        }
    }
}

impl std::fmt::Display for ReverseSectionNumber {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        MetaSectionNumber::from(*self).fmt(f)
    }
}

#[derive(Debug)]
pub(crate) struct MetaSection<'a> {
    pub(crate) number: MetaSectionNumber,
    pub(crate) discriminator: u32,
    pub(crate) payload: View<'a>,
}

#[derive(Debug)]
pub(crate) struct MetaTables<'a> {
    pub(crate) prefix: [u16; 7],
    pub(crate) blocks: Vec<BlockDescriptor>,
    pub(crate) types: Vec<TypeDescriptor>,
    pub(crate) sections: [MetaSection<'a>; SECTION_COUNT],
    pub(crate) terminal_id: [u8; 16],
    pub(crate) block_table: PartOutcome<'a>,
    pub(crate) type_table: PartOutcome<'a>,
    pub(crate) long_references: Vec<long_references::Entry>,
    pub(crate) references: [ReferenceTable<'a>; 3],
}

#[derive(Debug)]
pub(crate) struct RseRecordFrame<'a> {
    pub(crate) ordinal: u32,
    pub(crate) selector: u32,
    type_index: u32,
    /// Whether the selector has no paged index in the type table and its low
    /// byte was read as the type index.
    pub(crate) selector_assumed: bool,
    pub(crate) type_id: [u8; 16],
    pub(crate) payload_offset: u64,
    pub(crate) payload: View<'a>,
    /// The stored payload bytes when `payload` holds a derived grammar form.
    stored_payload: Option<View<'a>>,
    trailing_length_written: bool,
    pub(crate) trailer: View<'a>,
}

impl<'a> RseRecordFrame<'a> {
    /// The payload bytes as the bulk stream stores them.
    pub(crate) fn stored(&self) -> View<'a> {
        self.stored_payload.unwrap_or(self.payload)
    }

    /// Replaces the grammar payload with `derived` and keeps the stored bytes.
    pub(crate) fn derive_payload(&mut self, derived: View<'a>) {
        self.stored_payload = Some(self.stored());
        self.payload = derived;
    }

    pub(crate) fn type_index(&self) -> u32 {
        self.type_index
    }
    pub(crate) fn payload_len(&self) -> Result<u32, CodecError> {
        u32::try_from(self.stored().window().len())
            .map_err(|_| CodecError::Malformed("RSe payload length exceeds u32".into()))
    }
    pub(crate) fn trailing_payload_len(&self) -> Result<u32, CodecError> {
        if self.trailing_length_written {
            self.payload_len()
        } else {
            Ok(0)
        }
    }
}

#[derive(Debug)]
pub(crate) struct RseRecordTable<'a> {
    /// The records that the record grammars read.
    pub(crate) records: Vec<RseRecordFrame<'a>>,
    /// The `PmDc` and `PmBRep` records of a segment major version with
    /// class-offset words that have no class-offset layout. They keep their
    /// stored bytes and their identity, and no record grammar reads them.
    pub(crate) unread: Vec<RseRecordFrame<'a>>,
    pub(crate) stream_trailer: View<'a>,
}

impl<'a> RseRecordTable<'a> {
    /// Every framed record, read or unread, in ordinal order.
    pub(crate) fn all_records(&self) -> Vec<&RseRecordFrame<'a>> {
        let mut all = self.records.iter().chain(&self.unread).collect::<Vec<_>>();
        all.sort_by_key(|record| record.ordinal);
        all
    }
}

// resource-cap: MAX_METADATA_SECTION_ENTRIES = 2
pub(crate) const MAX_METADATA_SECTION_ENTRIES: u32 = 1_000_000;

/// Section index and row width for the fixed-width reference join.
pub(crate) const REFERENCE_SECTIONS: [(usize, usize); 3] = [
    (6, crate::layout::meta_segment_pair::LEN),
    (7, crate::layout::meta_external_revision::LEN),
    (9, crate::layout::meta_external_reference::LEN),
];

#[derive(Debug)]
pub(crate) struct ReferenceTable<'a> {
    pub(crate) outcome: PartOutcome<'a>,
    pub(crate) declared_count: u32,
    pub(crate) payload: View<'a>,
    pub(crate) count: Option<usize>,
    width: usize,
}

impl<'a> ReferenceTable<'a> {
    pub(crate) fn read(
        token: Option<&str>,
        section: &MetaSection<'a>,
        width: usize,
    ) -> Result<Self, CodecError> {
        let part = meta_section_part(token, section)?;
        let payload = section.payload;
        let declared_count = section.discriminator;
        let (outcome, count) = match reference_section_count(declared_count, payload, width) {
            Ok(count) => (PartOutcome::admitted(part), Some(count)),
            Err(error) => (PartOutcome::refused(part, Cause::Unreadable, &error), None),
        };
        Ok(Self {
            outcome,
            declared_count,
            payload,
            count,
            width,
        })
    }

    pub(crate) fn entry(&self, index: u32) -> Option<View<'a>> {
        let index = usize::try_from(index).ok()?;
        if index >= self.count? {
            return None;
        }
        let start = self
            .payload
            .start()
            .checked_add(index.checked_mul(self.width)?)?;
        self.payload.child(start, start.checked_add(self.width)?)
    }
}

pub(crate) fn reference_section_count(
    count: u32,
    payload: View<'_>,
    width: usize,
) -> Result<usize, CodecError> {
    let bounded = payload.counted(u64::from(count), width).ok_or_else(|| {
        CodecError::malformed(format_args!(
            "reference table of {count} entries has only {} bytes for {width}-byte entries",
            payload.remaining(),
        ))
    })?;
    if bounded.get().checked_mul(width) != Some(payload.remaining()) {
        return Err(CodecError::NotImplemented(format!(
            "reference table of {count} entries stores {} bytes outside the {width}-byte entry form",
            payload.remaining()
        )));
    }
    if count > MAX_METADATA_SECTION_ENTRIES {
        return Err(CodecError::NotImplemented(format!(
            "reference table count {count} exceeds the metadata entry limit"
        )));
    }
    Ok(bounded.get())
}

pub(crate) fn parse_meta_tables<'a>(
    body: View<'a>,
    token: Option<&str>,
) -> Result<MetaTables<'a>, CodecError> {
    let mut view = body;
    let prefix =
        crate::reader::u16_array::<{ meta_prefix::LEN / 2 }>(&mut view, "metadata prefix")?;

    // The terminal id is the last 16 bytes of the body and bounds the reverse
    // section walk, so it is read before the forward sections claim the span
    // between them.
    let terminal_position = body
        .end()
        .checked_sub(TERMINAL_ID_LEN)
        .ok_or_else(|| CodecError::truncated(body.location(), "metadata terminal id"))?;
    let mut terminal = crate::reader::at(body, terminal_position, "metadata terminal id")?;
    let terminal_start = terminal.read_len();
    let terminal_id =
        crate::reader::array::<TERMINAL_ID_LEN>(&mut terminal, "metadata terminal id")?;

    let (block_count, section_1_payload, section_1_footer) =
        counted_section(&mut view, 4, "block-size table")?;
    let section_1 = MetaSection {
        number: MetaSectionNumber::One,
        discriminator: u32::try_from(block_count).map_err(|_| {
            CodecError::Malformed("Inventor numeric value exceeds target range".into())
        })?,
        payload: section_1_payload,
    };

    let (section_2_count, section_2_payload, _) = counted_section(&mut view, 10, "section 2")?;
    let section_2 = MetaSection {
        number: MetaSectionNumber::Two,
        discriminator: u32::try_from(section_2_count).map_err(|_| {
            CodecError::Malformed("Inventor numeric value exceeds target range".into())
        })?,
        payload: section_2_payload,
    };
    let (section_3_count, section_3_payload, _) = counted_section(&mut view, 28, "section 3")?;
    let section_3 = MetaSection {
        number: MetaSectionNumber::Three,
        discriminator: u32::try_from(section_3_count).map_err(|_| {
            CodecError::Malformed("Inventor numeric value exceeds target range".into())
        })?,
        payload: section_3_payload,
    };
    let (type_count, section_4_payload, section_4_footer) =
        counted_section(&mut view, type_desc::LEN, "type table")?;
    let section_4 = MetaSection {
        number: MetaSectionNumber::Four,
        discriminator: u32::try_from(type_count).map_err(|_| {
            CodecError::Malformed("Inventor numeric value exceeds target range".into())
        })?,
        payload: section_4_payload,
    };

    let mut end = terminal_start;
    let mut payload_len = SECTION_11_PAYLOAD_LEN;
    let mut reverse = |number| reverse_section(body, number, &mut end, &mut payload_len);
    let section_11 = reverse(ReverseSectionNumber::Eleven)?;
    let section_10 = reverse(ReverseSectionNumber::Ten)?;
    let section_9 = reverse(ReverseSectionNumber::Nine)?;
    let section_8 = reverse(ReverseSectionNumber::Eight)?;
    let section_7 = reverse(ReverseSectionNumber::Seven)?;
    let section_6 = reverse(ReverseSectionNumber::Six)?;
    let section_5 = reverse(ReverseSectionNumber::Five)?;
    if end != section_4_footer {
        return Err(CodecError::malformed(format_args!(
            "RSe metadata section chain ends at {end}, expected {section_4_footer}"
        )));
    }
    let sections = [
        section_1, section_2, section_3, section_4, section_5, section_6, section_7, section_8,
        section_9, section_10, section_11,
    ];
    let section_1_end = meta_prefix::LEN + 4 + block_count * 4;
    if section_1_footer != section_1_end {
        return Err(CodecError::malformed(format_args!(
            "RSe block-size table ends at {section_1_footer}, expected {section_1_end}"
        )));
    }
    let block_table = forward_table(token, &sections[0])?;
    let type_table = forward_table(token, &sections[3])?;
    let mut blocks = Vec::new();
    let mut sizes = section_1_payload;
    if block_table.failure().is_none() {
        for ordinal in 0..block_count {
            let encoded = crate::reader::u32(&mut sizes, "block-size entry")?;
            blocks.push(BlockDescriptor {
                ordinal: u32::try_from(ordinal).map_err(|_| {
                    CodecError::Malformed("Inventor numeric value exceeds target range".into())
                })?,
                stored: encoded & 0x8000_0000 != 0,
                payload_len: encoded & 0x7fff_ffff,
            });
        }
    }

    // Section 4 is a counted frame like sections 1 through 3, and its count is
    // not bounded by the selector's low byte: the selector page reaches
    // descriptors from index 256.
    let mut types = Vec::new();
    if type_table.failure().is_none() {
        for index in 0..type_count {
            let entry = child(
                section_4_payload,
                index * type_desc::LEN,
                (index + 1) * type_desc::LEN,
                "type descriptor",
            )?;
            let mut entry = crate::pmdc::Cursor::new(entry);
            types.push(TypeDescriptor {
                index: u32::try_from(index).map_err(|_| {
                    CodecError::Malformed("Inventor numeric value exceeds target range".into())
                })?,
                id: entry.take_array("type descriptor id")?,
                fields: [
                    (
                        entry.u16("type descriptor field 0 key")?,
                        entry.u32("type descriptor field 0 value")?,
                    ),
                    (
                        entry.u16("type descriptor field 1 key")?,
                        entry.u32("type descriptor field 1 value")?,
                    ),
                ],
            });
        }
    }

    let [pairs, revisions, external] = REFERENCE_SECTIONS
        .map(|(index, width)| ReferenceTable::read(token, &sections[index], width));
    let references = [pairs?, revisions?, external?];
    Ok(MetaTables {
        prefix,
        blocks,
        types,
        sections,
        terminal_id,
        block_table,
        type_table,
        references,
        long_references: Vec::new(),
    })
}

fn forward_table<'a>(
    token: Option<&str>,
    section: &MetaSection<'a>,
) -> Result<PartOutcome<'a>, CodecError> {
    let part = meta_section_part(token, section)?;
    if section.discriminator > MAX_METADATA_SECTION_ENTRIES {
        Ok(PartOutcome::refused(
            part.digest_only(),
            Cause::Undecoded,
            &CodecError::NotImplemented(format!(
                "RSe metadata section {} count {} exceeds the metadata entry limit",
                section.number, section.discriminator,
            )),
        ))
    } else {
        Ok(PartOutcome::admitted(part))
    }
}

pub(crate) fn meta_section_part<'a>(
    token: Option<&str>,
    section: &MetaSection<'a>,
) -> Result<Part<'a>, CodecError> {
    let part = Part::new(
        "inventor",
        "meta-section",
        section.payload,
        [ArenaClass::Model],
    );
    match token {
        Some(token) => Ok(part
            .in_stream(
                cadmpeg_ir::stream_name!("RSeStorage/M")
                    .with_suffix(format_args!("{token}:expanded")),
            )
            .contained_in(Identity::new(format!(
                "inventor:rse:meta-section#{token}-{}",
                section.number
            ))?)),
        None => Ok(part),
    }
}

pub(crate) fn bulk_part<'a>(
    kind: &'static str,
    token: Option<&str>,
    extent: View<'a>,
) -> Result<Part<'a>, CodecError> {
    let part = Part::new(
        "inventor",
        kind,
        extent,
        [ArenaClass::Model, ArenaClass::Design],
    )
    .digest_only();
    match token {
        Some(token) => Ok(part
            .in_stream(
                cadmpeg_ir::stream_name!("RSeStorage/B")
                    .with_suffix(format_args!("{token}:expanded")),
            )
            .contained_in(Identity::new(format!("inventor:rse:segment-bulk#{token}"))?)),
        None => Ok(part),
    }
}

/// How a record selector selects its section 4 type descriptor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SelectorReading {
    /// Bits 8 to 15 are a page from 1, bits 16 to 31 are zero, and the
    /// index `(page - 1) * 256` plus the low byte is in the type table.
    Paged(u32),
    /// Any other selector: its low byte is read as the type index.
    LowByte(u32),
}

impl SelectorReading {
    pub(crate) const fn index(self) -> u32 {
        match self {
            Self::Paged(index) | Self::LowByte(index) => index,
        }
    }
}

/// The paged type index of `selector`: `(page - 1) * 256` plus the low byte,
/// where bits 8 to 15 are a page from 1 and bits 16 to 31 are zero.
pub(crate) fn paged_index(selector: u32) -> Option<u32> {
    let page = selector >> 8;
    (1..=0xff)
        .contains(&page)
        .then(|| (page - 1) * 256 + (selector & 0xff))
}

/// The reading of record selector `selector` in a type table of `type_count`
/// descriptors.
pub(crate) fn selector_reading(selector: u32, type_count: usize) -> SelectorReading {
    match paged_index(selector) {
        Some(index) if usize::try_from(index).is_ok_and(|index| index < type_count) => {
            SelectorReading::Paged(index)
        }
        _ => SelectorReading::LowByte(selector & 0xff),
    }
}

pub(crate) fn frame_bulk_records<'a>(
    bulk: View<'a>,
    tables: &MetaTables<'_>,
    segment_version_major: u8,
    token: Option<&str>,
) -> Result<(RseRecordTable<'a>, PartOutcome<'a>), CodecError> {
    let mut cursor = Cursor::new(bulk);
    let mut records = Vec::new();
    for block in tables.blocks.iter().filter(|block| block.stored) {
        let selector = cursor.u32("record type selector")?;
        let reading = selector_reading(selector, tables.types.len());
        let type_index = reading.index();
        let descriptor = usize::try_from(type_index)
            .ok()
            .and_then(|index| tables.types.get(index))
            .ok_or_else(|| {
                CodecError::malformed(format_args!(
                    "RSe record {} selects absent type index {type_index}",
                    block.ordinal
                ))
            })?;
        let payload_offset = cadmpeg_core::decode::u64_from_index(cursor.position());
        let payload = cursor.view(
            usize::try_from(block.payload_len).map_err(|_| {
                CodecError::Malformed("Inventor numeric value exceeds target range".into())
            })?,
            "record payload",
        )?;
        let trailing_payload_len = cursor.u32("record trailing payload length")?;
        if trailing_payload_len != 0 && trailing_payload_len != block.payload_len {
            return Err(CodecError::malformed(format_args!(
                "RSe record {} declares payload length {} but trails with {trailing_payload_len}",
                block.ordinal, block.payload_len
            )));
        }
        let trailer_start = cursor.position();
        if uses_extended_record_trailer(segment_version_major) {
            parse_extended_record_trailer(&mut cursor)?;
        }
        let trailer = child(bulk, trailer_start, cursor.position(), "record trailer")?;
        records.push(RseRecordFrame {
            ordinal: block.ordinal,
            selector,
            type_index,
            selector_assumed: matches!(reading, SelectorReading::LowByte(_)),
            type_id: descriptor.id,
            payload_offset,
            payload,
            stored_payload: None,
            trailing_length_written: trailing_payload_len != 0,
            trailer,
        });
    }
    let trailer_start = cursor.position();
    let stream_trailer = child(bulk, trailer_start, bulk.window().len(), "stream trailer")?;
    let part = bulk_part("rse-bulk-trailer", token, stream_trailer)?;
    let trailer = match cursor.u32("stream trailer marker") {
        Ok(u32::MAX) => PartOutcome::admitted(part),
        Ok(marker) => PartOutcome::damaged(
            part,
            &CodecError::malformed(format_args!("RSe stream trailer marker is {marker:#010x}")),
        ),
        Err(error) => PartOutcome::damaged(part, &error),
    };
    Ok((
        RseRecordTable {
            records,
            unread: Vec::new(),
            stream_trailer,
        },
        trailer,
    ))
}

fn reverse_section<'a>(
    body: View<'a>,
    number: ReverseSectionNumber,
    end: &mut usize,
    payload_len: &mut usize,
) -> Result<MetaSection<'a>, CodecError> {
    // The previous section's back span states `payload_len`, so it is a whole
    // `u32` wide and its sum with the 8-byte header passes a 32-bit `usize`.
    // The two subtractions state that sum without forming it: the chain holds
    // the section only when `end` covers the header and then the payload.
    let header = end
        .checked_sub(reverse_header::LEN)
        .and_then(|after_header| after_header.checked_sub(*payload_len))
        .ok_or_else(|| CodecError::Malformed("RSe metadata section chain underflows".into()))?;
    let mut view = crate::reader::at(body, body.start() + header, "metadata section back span")?;
    let previous_span =
        usize::try_from(crate::reader::u32(&mut view, "metadata section back span")?).map_err(
            |_| CodecError::Malformed("Inventor numeric value exceeds target range".into()),
        )?;
    let discriminator = crate::reader::u32(&mut view, "metadata section discriminator")?;
    if previous_span < 4 {
        return Err(CodecError::malformed(format_args!(
            "RSe metadata section {number} has invalid back span {previous_span}"
        )));
    }
    let payload = child(
        body,
        header + reverse_header::LEN,
        *end,
        "metadata section payload",
    )?;
    *end = header;
    *payload_len = previous_span - 4;
    Ok(MetaSection {
        number: number.into(),
        discriminator,
        payload,
    })
}

/// Reads one counted metadata section from the live forward cursor, leaving it
/// on the byte after the section's footer span.
fn counted_section<'a>(
    view: &mut View<'a>,
    item_size: usize,
    name: &'static str,
) -> Result<(usize, View<'a>, usize), CodecError> {
    let count = usize::try_from(crate::reader::u32(view, name)?)
        .map_err(|_| CodecError::Malformed("Inventor numeric value exceeds target range".into()))?;
    let payload_len = count
        .checked_mul(item_size)
        .ok_or_else(|| CodecError::truncated(view.location(), name))?;
    // The take states the payload's window: a `payload_len` the section does
    // not hold is the located truncation, and the window it returns is exactly
    // the bytes it advanced over. It advances by `payload_len` on success, so
    // the window offset it reached is the payload's exclusive end.
    let payload = crate::reader::take_child(view, payload_len, name)?;
    let footer = view.read_len();
    let span = usize::try_from(crate::reader::u32(view, name)?)
        .map_err(|_| CodecError::Malformed("Inventor numeric value exceeds target range".into()))?;
    let expected_span = 4_usize
        .checked_add(payload_len)
        .ok_or_else(|| CodecError::malformed("RSe metadata section span overflows"))?;
    if span != expected_span {
        return Err(CodecError::malformed(format_args!(
            "RSe metadata {name} spans {span} bytes, expected {expected_span}"
        )));
    }
    Ok((count, payload, footer))
}

/// Section 5 indexes into `type_count` when the payload is that sequence.
///
/// Each item is a little-endian u16 strictly less than `type_count`. The
/// items exhaust the payload, and every index from 0 through `type_count - 1`
/// occurs at least once. Any other payload stays untyped.
pub(crate) fn section_five_type_indexes(
    section: &MetaSection<'_>,
    type_count: usize,
) -> Option<Vec<u32>> {
    if section.number != MetaSectionNumber::Five || type_count == 0 {
        return None;
    }
    let bytes = section.payload.window();
    if bytes.len() < 2 || bytes.len() % 2 != 0 || bytes.len() / 2 < type_count {
        return None;
    }
    let mut seen = vec![false; type_count];
    let mut indexes = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.chunks_exact(2) {
        let stored = u16::from_le_bytes([pair[0], pair[1]]);
        let index = usize::from(stored);
        if index >= type_count {
            return None;
        }
        seen[index] = true;
        indexes.push(u32::from(stored));
    }
    if seen.contains(&false) {
        return None;
    }
    Some(indexes)
}

/// Loss note for metadata sections whose payloads stay exact bytes.
pub(crate) fn untyped_auxiliary_note(numbers: &[MetaSectionNumber]) -> String {
    let labels: Vec<String> = numbers.iter().map(ToString::to_string).collect();
    let list = match labels.as_slice() {
        [] => String::new(),
        [one] => one.clone(),
        [first, second] => format!("{first} and {second}"),
        labels => {
            let head = labels[..labels.len() - 1].join(", ");
            format!("{head}, and {}", labels[labels.len() - 1])
        }
    };
    let noun = if numbers.len() == 1 {
        "section"
    } else {
        "sections"
    };
    format!("Retained metadata {noun} {list} as exact bytes with unresolved item semantics.")
}

/// Content checks for bounded reverse sections whose facts the `RSe` inventory
/// retains in its native section directory.
pub(crate) fn validate_auxiliary_section(section: &MetaSection<'_>) -> Result<(), CodecError> {
    if matches!(
        section.number,
        MetaSectionNumber::Five | MetaSectionNumber::Six
    ) {
        return Ok(());
    }
    let count = section.discriminator;
    if count > MAX_METADATA_SECTION_ENTRIES {
        return Err(CodecError::NotImplemented(format!(
            "RSe metadata section {} count exceeds {MAX_METADATA_SECTION_ENTRIES}",
            section.number,
        )));
    }
    match section.number {
        MetaSectionNumber::Nine => references::validate(section.payload, count),
        MetaSectionNumber::Eleven
            if u64::from(count) * 4
                != cadmpeg_core::decode::u64_from_index(section.payload.window().len()) =>
        {
            Err(CodecError::malformed(format_args!(
                "RSe metadata section 11 stores {} bytes for {count} four-byte entries",
                section.payload.window().len(),
            )))
        }
        _ => Ok(()),
    }
}

fn uses_extended_record_trailer(segment_version_major: u8) -> bool {
    segment_version_major > 18
}

fn parse_extended_record_trailer(cursor: &mut Cursor<'_>) -> Result<(), CodecError> {
    if !cursor.record_trailer_presence()? {
        return Ok(());
    }
    let property_count = cursor.u32("record trailer property count")?;
    if property_count & 0x8000_0000 != 0 {
        return Ok(());
    }
    if property_count > 65_536 {
        return Err(CodecError::Malformed(
            "RSe record trailer property count exceeds 65536".into(),
        ));
    }
    for _ in 0..property_count {
        cursor.sized_bytes(65_536, "record trailer property name")?;
        match cursor.u32("record trailer property type")? {
            1 => cursor.skip(3, "record trailer property")?,
            3 | 7 => cursor.skip(4, "record trailer property")?,
            8 | 10 => cursor.skip(6, "record trailer property")?,
            11 => cursor.skip(10, "record trailer property")?,
            14 => {
                cursor.skip(2, "record trailer byte-array type")?;
                let len = usize::try_from(cursor.u32("record trailer byte-array length")?)
                    .map_err(|_| {
                        CodecError::Malformed("Inventor numeric value exceeds target range".into())
                    })?;
                cursor.skip(len, "record trailer byte array")?;
            }
            value => {
                return Err(CodecError::NotImplemented(format!(
                    "RSe record trailer property type {value} is not implemented"
                )));
            }
        }
    }
    let list_type = cursor.u16("record trailer list type")?;
    let list_marker = cursor.u16("record trailer list marker")?;
    if list_type != 6 || list_marker != 0x3000 {
        return Err(CodecError::malformed(format_args!(
            "RSe record trailer list marker is ({list_type:#06x}, {list_marker:#06x})"
        )));
    }
    let reference_count = cursor.u32("record trailer reference count")?;
    if reference_count > 65_536 {
        return Err(CodecError::Malformed(
            "RSe record trailer reference count exceeds 65536".into(),
        ));
    }
    if reference_count != 0 {
        cursor.skip(8, "record trailer reference header")?;
        for _ in 0..reference_count {
            cursor.sized_bytes(65_536, "record trailer reference name")?;
            cursor.skip(4, "record trailer reference value")?;
        }
    }
    Ok(())
}

/// Carves the window `start..end`, stated as offsets of `parent`'s own window.
///
/// Every caller states both bounds as positions the parent's cursor reached, or
/// as multiples of one entry size inside a payload of that many entries, so the
/// bounds are ordered and inside the window and the refusal has no reaching
/// input. It stands because each remaining caller carves a span whose length is
/// not the count of a take at the cursor: the type descriptor indexes a
/// retained payload, the record trailer spans from a saved position to the one
/// a variable-length parse reached, the stream trailer spans to the window's
/// end, and the metadata section payload takes both bounds from the backward
/// section chain. A caller that does hold that count takes the window itself
/// with `reader::take_child`, where the take is the whole proof. The two sums
/// are total because `parent.start()` plus the window's length is
/// `parent.end()`, and neither bound passes that length.
fn child<'a>(
    parent: View<'a>,
    start: usize,
    end: usize,
    name: &str,
) -> Result<View<'a>, CodecError> {
    parent
        .child(parent.start() + start, parent.start() + end)
        .ok_or_else(|| CodecError::malformed(format_args!("RSe {name} range is invalid")))
}

struct Cursor<'a> {
    source: View<'a>,
}

#[cfg(test)]
use crate::test_support::test_fixtures::push_u32;

#[cfg(test)]
pub(crate) fn synthetic_meta_table_body() -> Vec<u8> {
    synthetic_meta_table_body_with_types(1)
}

/// The synthetic metadata body with `type_count` identical type descriptors.
#[cfg(test)]
pub(crate) fn synthetic_meta_table_body_with_types(type_count: u32) -> Vec<u8> {
    let mut body = Vec::new();
    for value in [3_u16, 0, 2, 1, 0, 4, 0] {
        body.extend_from_slice(&value.to_le_bytes());
    }
    test_counted(&mut body, &[0x8000_0003, 0x8000_0005], 4);
    test_counted(&mut body, &[], 10);
    test_counted(&mut body, &[], 28);
    push_u32(&mut body, type_count);
    for _ in 0..type_count {
        body.extend_from_slice(&[0x55; 16]);
        body.extend_from_slice(&1_u16.to_le_bytes());
        push_u32(&mut body, 2);
        body.extend_from_slice(&3_u16.to_le_bytes());
        push_u32(&mut body, 4);
    }
    push_u32(&mut body, 4 + type_count * 28);

    let payloads = [0_usize, 0, 0, 0, 0, 0, SECTION_11_PAYLOAD_LEN];
    let counts = [u32::MAX, 0, 0, 0, 0, 0, 18];
    push_u32(&mut body, counts[0]);
    body.resize(body.len() + payloads[0], 0);
    for index in 1..payloads.len() {
        push_u32(
            &mut body,
            u32::try_from(payloads[index - 1]).expect("fixture value fits u32") + 4,
        );
        push_u32(&mut body, counts[index]);
        body.resize(body.len() + payloads[index], 0);
    }
    body.extend_from_slice(&[0x77; 16]);
    body
}

#[cfg(test)]
fn test_counted(body: &mut Vec<u8>, values: &[u32], item_size: usize) {
    push_u32(
        body,
        u32::try_from(values.len()).expect("fixture value fits u32"),
    );
    for value in values {
        push_u32(body, *value);
    }
    body.resize(body.len() + values.len() * (item_size - 4), 0);
    push_u32(
        body,
        u32::try_from(4 + values.len() * item_size).expect("fixture value fits u32"),
    );
}

impl<'a> Cursor<'a> {
    const fn new(source: View<'a>) -> Self {
        Self { source }
    }

    /// The offset already read, relative to the start of the window.
    fn position(&self) -> usize {
        self.source.read_len()
    }

    /// Reads the extended record trailer presence flag, which states only
    /// whether a trailer follows.
    fn record_trailer_presence(&mut self) -> Result<bool, CodecError> {
        let value = crate::reader::u8(&mut self.source, "record trailer presence")?;
        match value {
            0 => Ok(false),
            1 => Ok(true),
            value => Err(CodecError::malformed(format_args!(
                "RSe record trailer presence is {value}"
            ))),
        }
    }

    fn u16(&mut self, name: &'static str) -> Result<u16, CodecError> {
        crate::reader::u16(&mut self.source, name)
    }

    fn u32(&mut self, name: &'static str) -> Result<u32, CodecError> {
        crate::reader::u32(&mut self.source, name)
    }

    fn skip(&mut self, len: usize, name: &'static str) -> Result<(), CodecError> {
        self.view(len, name).map(|_| ())
    }

    fn view(&mut self, len: usize, name: &'static str) -> Result<View<'a>, CodecError> {
        // The take proves the range with no arithmetic: a `len` the window does
        // not hold is the located truncation it states, on every target, and
        // the window it returns is exactly the bytes it advanced over.
        crate::reader::take_child(&mut self.source, len, name)
    }

    fn sized_bytes(&mut self, maximum: usize, name: &'static str) -> Result<(), CodecError> {
        let len = usize::try_from(self.u32(name)?).map_err(|_| {
            CodecError::Malformed("Inventor numeric value exceeds target range".into())
        })?;
        if len > maximum {
            return Err(CodecError::malformed(format_args!(
                "RSe {name} exceeds {maximum} bytes"
            )));
        }
        self.skip(len, name)
    }
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::{DecodeArena, DecodePolicy};
    use cadmpeg_core::serde_erase::json;

    use super::{
        frame_bulk_records, parse_extended_record_trailer, parse_meta_tables, selector_reading,
        synthetic_meta_table_body, Cursor, SelectorReading, TERMINAL_ID_LEN,
    };
    use crate::layout::meta_body_prefix as meta_prefix;
    use crate::test_support::test_fixtures::push_u32;
    use crate::test_support::truncation::located_truncation;
    use cadmpeg_core::decode::{DecodeContext, View};

    #[test]
    fn record_trailer_type_diagnostic_names_the_type() {
        let mut bytes = vec![1_u8];
        push_u32(&mut bytes, 1);
        push_u32(&mut bytes, 0);
        push_u32(&mut bytes, 99);
        with_view(&bytes, |view| {
            let error = parse_extended_record_trailer(&mut Cursor::new(view))
                .expect_err("unsupported trailer type");
            assert!(error.to_string().contains("property type 99"));
        });
    }

    #[test]
    fn metadata_tables_frame_forward_and_backward_sections() {
        let body = meta_fixture();
        with_view(&body, |view| {
            let planted_prefix = [3_u16, 0, 2, 1, 0, 4, 0]
                .into_iter()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>();
            assert_eq!(&body[..14], planted_prefix.as_slice());
            let tables = parse_meta_tables(view, None).expect("synthetic metadata tables parse");
            assert_eq!(tables.prefix, [3, 0, 2, 1, 0, 4, 0]);
            assert_eq!(tables.blocks.len(), 2);
            assert_eq!(tables.types.len(), 1);
            assert_eq!(tables.types[0].id, [0x55; 16]);
            assert_eq!(tables.types[0].fields, [(1, 2), (3, 4)]);
            assert_eq!(tables.sections.len(), 11);
            assert_eq!(tables.sections[10].payload.window().len(), 0x48);
        });
    }

    #[test]
    fn type_table_count_is_not_bounded_by_the_selector_byte() {
        let body = super::synthetic_meta_table_body_with_types(300);
        with_view(&body, |view| {
            let tables = parse_meta_tables(view, None).expect("300 type descriptors frame");
            assert_eq!(tables.types.len(), 300);
            assert_eq!(tables.types[299].index, 299);
            assert_eq!(tables.types[299].fields, [(1, 2), (3, 4)]);
        });
    }

    #[test]
    fn selector_page_extends_the_low_byte_past_256_types() {
        for (selector, count, reading) in [
            (0x105, 300, SelectorReading::Paged(5)),
            (0x1ff, 300, SelectorReading::Paged(255)),
            (0x200, 300, SelectorReading::Paged(256)),
            (0x20c, 300, SelectorReading::Paged(268)),
            (0x301, 600, SelectorReading::Paged(513)),
            (0x05, 300, SelectorReading::LowByte(5)),
            (0x0001_0105, 300, SelectorReading::LowByte(5)),
            (0x22c, 300, SelectorReading::LowByte(0x2c)),
            (0x20c, 100, SelectorReading::LowByte(12)),
        ] {
            assert_eq!(selector_reading(selector, count), reading, "{selector:#x}");
        }
    }

    #[test]
    fn a_page_two_selector_frames_the_record_with_its_paged_type() {
        let mut meta = super::synthetic_meta_table_body_with_types(300);
        // Forward sections 1 to 3 and the section 4 count precede the type
        // descriptors.
        let descriptors = meta_prefix::LEN + (4 + 2 * 4 + 4) + 8 + 8 + 4;
        for (index, id) in [(0_usize, 0x10_u8), (0x2c, 0x30), (256, 0x20)] {
            let at = descriptors + index * super::type_desc::LEN;
            meta[at..at + 16].fill(id);
        }
        with_view(&meta, |meta_view| {
            let tables = parse_meta_tables(meta_view, None).expect("300 type descriptors frame");
            let mut bulk = Vec::new();
            for (selector, len) in [(0x100, 3_u8), (0x200, 5)] {
                push_u32(&mut bulk, selector);
                bulk.resize(bulk.len() + usize::from(len), 0x41);
                push_u32(&mut bulk, u32::from(len));
            }
            push_u32(&mut bulk, u32::MAX);
            with_view(&bulk, |bulk_view| {
                let (records, _) =
                    frame_bulk_records(bulk_view, &tables, 18, None).expect("both pages frame");
                assert_eq!(records.records[0].type_id, [0x10; 16]);
                assert_eq!(records.records[1].type_id, [0x20; 16]);
                assert_eq!(records.records[1].type_index(), 256);
                assert!(!records.records[1].selector_assumed);
            });
            bulk[11..15].copy_from_slice(&0x22c_u32.to_le_bytes());
            with_view(&bulk, |bulk_view| {
                let (records, _) = frame_bulk_records(bulk_view, &tables, 18, None)
                    .expect("a paged index past the table keeps the low byte");
                assert_eq!(records.records[1].type_id, [0x30; 16]);
                assert_eq!(records.records[1].type_index(), 0x2c);
                assert!(records.records[1].selector_assumed);
            });
        });
    }

    #[test]
    fn bulk_records_require_lengths_types_and_stream_exhaustion() {
        let meta = meta_fixture();
        with_view(&meta, |meta_view| {
            let tables =
                parse_meta_tables(meta_view, None).expect("synthetic metadata tables parse");
            let mut bulk = Vec::new();
            push_u32(&mut bulk, 0x100);
            bulk.extend_from_slice(&[0x41; 3]);
            push_u32(&mut bulk, 3);
            push_u32(&mut bulk, 0x100);
            bulk.extend_from_slice(&[0x42; 5]);
            push_u32(&mut bulk, 5);
            push_u32(&mut bulk, u32::MAX);
            bulk.extend_from_slice(&[7, 8]);
            with_view(&bulk, |bulk_view| {
                let (records, trailer) = frame_bulk_records(bulk_view, &tables, 18, None)
                    .expect("synthetic bulk records parse");
                assert_eq!(records.records.len(), 2);
                assert_eq!(records.records[1].payload.window(), &[0x42; 5]);
                assert!(trailer.failure().is_none());
                assert_eq!(
                    records.stream_trailer.window(),
                    &[0xff, 0xff, 0xff, 0xff, 7, 8]
                );
            });
            bulk[24] = 0;
            with_view(&bulk, |bulk_view| {
                let (records, trailer) = frame_bulk_records(bulk_view, &tables, 18, None)
                    .expect("independently framed records survive the trailer");
                assert_eq!(records.records.len(), 2);
                let (cause, reason) = trailer.failure().expect("damaged trailer");
                assert_eq!(cause, cadmpeg_ir::unknown::part::Cause::Unreadable);
                assert!(reason.contains("trailer marker"), "{reason}");
            });
        });
    }

    #[test]
    fn only_zero_and_one_state_extended_record_trailer_presence() {
        for byte in 0..=u8::MAX {
            let bytes = [byte];
            with_view(&bytes, |view| {
                let mut cursor = Cursor::new(view);
                let observed = match cursor.record_trailer_presence() {
                    Ok(true) => "present".to_owned(),
                    Ok(false) => "absent".to_owned(),
                    Err(error) => error.to_string(),
                };
                let expected = match byte {
                    0 => "absent".to_owned(),
                    1 => "present".to_owned(),
                    value => format!("malformed container: RSe record trailer presence is {value}"),
                };
                assert_eq!(observed, expected);

                let mut record = Cursor::new(view);
                let through_record = match parse_extended_record_trailer(&mut record) {
                    Ok(()) => "accepted".to_owned(),
                    Err(error) => error.to_string(),
                };
                if byte > 1 {
                    assert_eq!(through_record, expected);
                } else {
                    assert_ne!(through_record, expected);
                }
            });
        }
    }

    #[test]
    fn an_absent_record_trailer_presence_byte_is_truncation() {
        with_view(&[], |view| {
            let mut cursor = Cursor::new(view);
            let observed = match cursor.record_trailer_presence() {
                Ok(present) => format!("read {present}"),
                Err(error) => error.to_string(),
            };
            assert_eq!(
                observed,
                "truncated input during record trailer presence at space 0 offset 0"
            );
        });
    }

    #[test]
    fn a_truncated_rse_record_read_is_located_and_names_its_field() {
        let short = [0_u8; 1];
        for (field, text) in [
            (
                "record trailer list type",
                located_truncation(
                    Cursor::new(View::over_retained(&short)).u16("record trailer list type"),
                ),
            ),
            (
                "record type selector",
                located_truncation(
                    Cursor::new(View::over_retained(&short)).u32("record type selector"),
                ),
            ),
            (
                "record payload",
                located_truncation(
                    Cursor::new(View::over_retained(&short)).view(2, "record payload"),
                ),
            ),
            (
                "record trailer presence",
                located_truncation(Cursor::new(View::over_retained(&[])).record_trailer_presence()),
            ),
        ] {
            assert_eq!(text, format!("Truncated {field} at offset 0"));
        }
    }

    #[test]
    fn a_truncated_metadata_table_body_is_located_and_names_its_field() {
        for (bytes, expected) in [
            (Vec::new(), "Truncated metadata prefix at offset 0"),
            (vec![0; 14], "Truncated metadata terminal id at offset 0"),
            (vec![0; 16], "Truncated block-size table at offset 14"),
        ] {
            with_view(&bytes, |view| {
                assert_eq!(located_truncation(parse_meta_tables(view, None)), expected);
            });
        }
    }

    #[test]
    fn a_metadata_terminal_id_under_the_window_start_is_located() {
        let bytes = [0_u8; 30];
        with_view(&bytes, |view| {
            let body = view.child(10, 24).expect("a 14-byte child of 30 bytes");
            assert_eq!(
                located_truncation(parse_meta_tables(body, None)),
                "Truncated metadata terminal id at offset 8"
            );
        });
    }

    #[test]
    fn opaque_auxiliary_discriminators_are_not_counts() {
        for number in [
            super::MetaSectionNumber::Five,
            super::MetaSectionNumber::Six,
        ] {
            let bytes = [0x35, 0xa2, 0x17];
            let section = super::MetaSection {
                number,
                discriminator: u32::MAX,
                payload: View::over_retained(&bytes),
            };
            assert!(super::validate_auxiliary_section(&section).is_ok());
            assert_eq!(section.payload.window(), &bytes);
            assert!(super::section_five_type_indexes(&section, 1).is_none());
        }
    }

    #[test]
    fn section_five_type_indexes_name_every_type_and_exhaust_the_payload() {
        let bytes = [0_u8, 0, 1, 0, 0, 0];
        let section = super::MetaSection {
            number: super::MetaSectionNumber::Five,
            discriminator: 1,
            payload: View::over_retained(&bytes),
        };
        assert_eq!(
            super::section_five_type_indexes(&section, 2),
            Some(vec![0, 1, 0])
        );
        let missing = [0_u8, 0, 0, 0];
        let incomplete = super::MetaSection {
            number: super::MetaSectionNumber::Five,
            discriminator: 0,
            payload: View::over_retained(&missing),
        };
        assert!(super::section_five_type_indexes(&incomplete, 2).is_none());
        let out_of_range = [0_u8, 0, 2, 0];
        let foreign = super::MetaSection {
            number: super::MetaSectionNumber::Five,
            discriminator: 0,
            payload: View::over_retained(&out_of_range),
        };
        assert!(super::section_five_type_indexes(&foreign, 2).is_none());
        let odd = [0_u8, 0, 1];
        let odd_section = super::MetaSection {
            number: super::MetaSectionNumber::Five,
            discriminator: 0,
            payload: View::over_retained(&odd),
        };
        assert!(super::section_five_type_indexes(&odd_section, 2).is_none());
    }

    #[test]
    fn untyped_auxiliary_note_names_the_sections_that_stay_bytes() {
        assert_eq!(
            super::untyped_auxiliary_note(&[
                super::MetaSectionNumber::Five,
                super::MetaSectionNumber::Six,
            ]),
            "Retained metadata sections 5 and 6 as exact bytes with unresolved item semantics."
        );
        assert_eq!(
            super::untyped_auxiliary_note(&[super::MetaSectionNumber::Six]),
            "Retained metadata section 6 as exact bytes with unresolved item semantics."
        );
    }

    #[test]
    fn malformed_auxiliary_contents_keep_their_established_section_frame() {
        use cadmpeg_ir::unknown::part::Cause;

        for (number, count, payload_len, cause) in [
            (
                super::ReverseSectionNumber::Ten,
                super::MAX_METADATA_SECTION_ENTRIES + 1,
                0,
                Cause::Undecoded,
            ),
            (super::ReverseSectionNumber::Nine, 1, 3, Cause::Unreadable),
            (
                super::ReverseSectionNumber::Eleven,
                1,
                super::SECTION_11_PAYLOAD_LEN,
                Cause::Unreadable,
            ),
        ] {
            let mut bytes = 4_u32.to_le_bytes().to_vec();
            bytes.extend_from_slice(&count.to_le_bytes());
            bytes.resize(8 + payload_len, 0);
            let mut end = bytes.len();
            let mut length = payload_len;
            let section =
                super::reverse_section(View::over_retained(&bytes), number, &mut end, &mut length)
                    .expect("the reverse walk can locate the section and its predecessor");
            assert_eq!(end, 0);
            assert_eq!(length, 0);
            assert_eq!(section.payload.window(), &bytes[8..]);
            let error = super::validate_auxiliary_section(&section)
                .expect_err("the established section has a content failure");
            assert_eq!(Cause::Unreadable.of(&error), cause);
        }
    }

    #[test]
    fn a_reverse_section_the_forward_sections_leave_no_room_for_underflows() {
        // Fourteen prefix bytes, four empty counted sections and the terminal
        // id. Section 11 declares a 0x48-byte payload, which the 46 bytes
        // before the terminal id cannot hold behind its 8-byte header.
        let mut body = vec![0_u8; meta_prefix::LEN];
        for _ in 0..4 {
            push_u32(&mut body, 0);
            push_u32(&mut body, 4);
        }
        body.extend_from_slice(&[0_u8; TERMINAL_ID_LEN]);
        with_view(&body, |view| {
            let observed = match parse_meta_tables(view, None) {
                Ok(tables) => format!("the body parsed with {} sections", tables.sections.len()),
                Err(error) => error.to_string(),
            };
            assert_eq!(
                observed,
                "malformed container: RSe metadata section chain underflows"
            );
        });
    }

    #[test]
    fn a_record_trailer_byte_array_longer_than_its_window_is_located() {
        // One property of type 14, whose byte-array length is the largest
        // `u32`. The window holds 19 bytes and none of them follow the length,
        // so the take states the truncation at the offset already read. The
        // outcome is the same on every target.
        let mut trailer = vec![1_u8];
        push_u32(&mut trailer, 1);
        push_u32(&mut trailer, 0);
        push_u32(&mut trailer, 14);
        trailer.extend_from_slice(&[0, 0]);
        push_u32(&mut trailer, u32::MAX);
        assert_eq!(trailer.len(), 19);
        with_view(&trailer, |view| {
            let mut cursor = Cursor::new(view);
            let observed = match parse_extended_record_trailer(&mut cursor) {
                Ok(()) => "the record trailer parsed".to_owned(),
                Err(error) => error.to_string(),
            };
            assert_eq!(
                observed,
                "truncated input during record trailer byte array at space 0 offset 19"
            );
        });
    }

    fn meta_fixture() -> Vec<u8> {
        synthetic_meta_table_body()
    }

    fn with_view(bytes: &[u8], test: impl FnOnce(View<'_>)) {
        let arena = DecodeArena::new();
        let (_, view) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::default())
            .expect("synthetic RSe data fits policy");
        test(view);
    }
    #[test]
    fn metadata_section_numbers_have_a_closed_numeric_wire_form() {
        for number in 0..=u8::MAX {
            let parsed = json::from_value::<super::MetaSectionNumber>(cadmpeg_core::json!(number));
            if (1..=11).contains(&number) {
                assert_eq!(
                    json::to_value(parsed.expect("section number is in 1..=11"))
                        .expect("section number is in 1..=11"),
                    cadmpeg_core::json!(number)
                );
            } else {
                assert!(parsed.is_err());
            }
        }
    }
}
