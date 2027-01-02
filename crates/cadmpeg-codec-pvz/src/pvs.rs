// SPDX-License-Identifier: Apache-2.0
//! `.pvs` structure members (§3): the header, the stream directory, and the
//! model the streams carry.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

mod atom;
mod element;
mod properties;
mod structure;
mod xml;

use std::collections::BTreeMap;
use std::rc::Rc;

use cadmpeg_core::decode::{index_from_u32, u64_from_index, ArenaClass, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, Part};

use crate::layout::{pvs_header, pvs_stream_entry_head as stream_entry};
use crate::loss::{LossTally, PvzLossCode};
use crate::read::{at, record};
use atom::StringPool;
use element::Element;

const SIGNATURE_LEN: usize = 10;
const BINARY_PREFIX: &[u8] = b"PV-PVS";
const XML_PREFIX: &[u8] = b"<PV_FILE";

mod family {
    /// String-pool stream root (§3.5).
    pub(super) const STRING_POOL: u8 = 0x01;
    /// Structure stream root (§3.6).
    pub(super) const STRUCTURE: u8 = 0x02;
    /// Property stream root (§3.13).
    pub(super) const PROPERTIES: u8 = 0x03;
    /// Component definition (§3.6).
    pub(super) const DEFINITION: u8 = 0x20;
    /// Child occurrence (§3.9).
    pub(super) const OCCURRENCE: u8 = 0x21;
    /// Geometry element (§3.8).
    pub(super) const GEOMETRY: u8 = 0x23;
    /// Property set (§3.13).
    pub(super) const PROPERTY_SET: u8 = 0x2a;
    /// Property (§3.13).
    pub(super) const PROPERTY: u8 = 0x2b;
    /// Appearance palette container (§3.12).
    pub(super) const APPEARANCE_PALETTE: u8 = 0x2e;
    /// Appearance palette entry (§3.12).
    pub(super) const PALETTE_ENTRY: u8 = 0x2f;
}

/// Stream types of the directory (§3.3).
mod stream_type {
    pub(super) const STRING_POOL: u8 = 1;
    pub(super) const STRUCTURE: u8 = 2;
    pub(super) const PROPERTIES: u8 = 3;
}

/// Structure-member generation: the four digits of the binary signature
/// (§3.1) or of the XML `version` attribute (§3.14).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Generation {
    Pvs0301,
    Pvs0302,
    Pvs0303,
    Pvs0304,
    Pvs0305,
}

impl Generation {
    const ALL: [Self; 5] = [
        Self::Pvs0301,
        Self::Pvs0302,
        Self::Pvs0303,
        Self::Pvs0304,
        Self::Pvs0305,
    ];

    pub(crate) const fn signature(self) -> &'static str {
        match self {
            Self::Pvs0301 => "PV-PVS0301",
            Self::Pvs0302 => "PV-PVS0302",
            Self::Pvs0303 => "PV-PVS0303",
            Self::Pvs0304 => "PV-PVS0304",
            Self::Pvs0305 => "PV-PVS0305",
        }
    }

    pub(crate) const fn digits(self) -> &'static str {
        match self {
            Self::Pvs0301 => "0301",
            Self::Pvs0302 => "0302",
            Self::Pvs0303 => "0303",
            Self::Pvs0304 => "0304",
            Self::Pvs0305 => "0305",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Form {
    /// The binary form (§3.1).
    Binary,
    /// The XML form (§3.14).
    Xml,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Declared {
    pub(crate) generation: Generation,
    pub(crate) form: Form,
}

impl Declared {
    pub(crate) fn text(self) -> &'static str {
        match self.form {
            Form::Binary => self.generation.signature(),
            Form::Xml => self.generation.digits(),
        }
    }
}

pub(crate) fn declared(member: View<'_>) -> Option<Declared> {
    let window = member.window();
    if let Some(leading) = window.get(..SIGNATURE_LEN) {
        if let Some(generation) = Generation::ALL
            .into_iter()
            .find(|generation| generation.signature().as_bytes() == leading)
        {
            return Some(Declared {
                generation,
                form: Form::Binary,
            });
        }
    }
    let version = xml::declared_version(window)?;
    Generation::ALL
        .into_iter()
        .find(|generation| generation.digits().as_bytes() == version)
        .map(|generation| Declared {
            generation,
            form: Form::Xml,
        })
}

/// The signature or XML version of a member that declares a generation other
/// than the known ones.
pub(crate) fn unknown_declaration(member: View<'_>) -> Option<(Form, &str)> {
    let window = member.window();
    let digits = |text: &[u8]| text.len() == 4 && text.iter().all(u8::is_ascii_digit);
    if let Some(leading) = window.get(..SIGNATURE_LEN) {
        if leading.strip_prefix(BINARY_PREFIX).is_some_and(digits) {
            return std::str::from_utf8(leading)
                .ok()
                .map(|text| (Form::Binary, text));
        }
    }
    let version = xml::declared_version(window).filter(|version| digits(version))?;
    std::str::from_utf8(version)
        .ok()
        .map(|text| (Form::Xml, text))
}

/// Refuses a structure in which an occurrence places no stored definition.
fn check_occurrences(definitions: &[Definition]) -> Result<(), CodecError> {
    let count = definitions.len();
    for (index, definition) in definitions.iter().enumerate() {
        if let Some(occurrence) = definition
            .occurrences
            .iter()
            .find(|occurrence| occurrence.definition >= count)
        {
            return Err(CodecError::malformed(format_args!(
                "definition {index} places definition {} of {count}",
                occurrence.definition
            )));
        }
    }
    Ok(())
}

/// The role a definition plays in the product tree (§3.7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DefinitionRole {
    Component,
    /// The root of an illustration package (§3.11).
    IllustrationRoot,
}

/// One component definition (§3.6, §3.7). Text fields share string-pool
/// entries.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Definition {
    pub(crate) name: Rc<str>,
    pub(crate) role: DefinitionRole,
    pub(crate) geometry: Option<Rc<str>>,
    pub(crate) occurrences: Vec<ChildOccurrence>,
    pub(crate) properties: Vec<Property>,
}

/// One child occurrence (§3.9).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ChildOccurrence {
    pub(crate) definition: usize,
    pub(crate) placement: Placement,
    pub(crate) feature_id: Rc<str>,
}

/// A placement (§3.10), in stored metres.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Placement {
    pub(crate) translation: Option<[f64; 3]>,
    pub(crate) basis: Option<[f64; 9]>,
}

/// One property (§3.13).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Property {
    pub(crate) stream: Rc<str>,
    pub(crate) name: Rc<str>,
    pub(crate) value: Rc<str>,
}

/// One appearance palette entry from a structure-stream `0x2e` element (§3.12).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum PaletteEntry {
    /// Type `0x04`: three `f32` values.
    Rgb([f32; 3]),
    /// Type `0x05`: six `f32` values.
    Six([f32; 6]),
    /// Type `0x15`: ten `f32` values.
    Ten([f32; 10]),
}

#[derive(Debug, Default)]
pub(crate) struct Structure {
    pub(crate) definitions: Vec<Definition>,
    pub(crate) residue: Residue,
    pub(crate) given_up: Vec<GivenUpPart>,
}

#[derive(Debug, Default)]
pub(crate) struct Residue {
    elements: BTreeMap<u8, usize>,
    /// Typed `0x2f` entries parsed from root-level `0x2e` palettes (§3.12).
    pub(crate) palette: Vec<PaletteEntry>,
    tally: LossTally,
    /// XML elements outside the mapped subset (§3.14), by name.
    xml_elements: BTreeMap<String, usize>,
    skipped_streams: Vec<String>,
}

impl Residue {
    fn element(&mut self, element: &Element<'_>) -> Result<(), CodecError> {
        let count = self.elements.entry(element.family).or_default();
        *count = count
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("PVZ structure element counter overflows"))?;
        Ok(())
    }

    fn xml_element(&mut self, name: &str) -> Result<(), CodecError> {
        let count = self.xml_elements.entry(name.to_owned()).or_default();
        *count = count
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("PVZ XML element counter overflows"))?;
        Ok(())
    }

    fn absorb(&mut self, other: Self) -> Result<(), CodecError> {
        for (family, count) in other.elements {
            let total = self.elements.entry(family).or_default();
            *total = total
                .checked_add(count)
                .ok_or_else(|| CodecError::malformed("PVZ structure element counter overflows"))?;
        }
        for (name, count) in other.xml_elements {
            let total = self.xml_elements.entry(name).or_default();
            *total = total
                .checked_add(count)
                .ok_or_else(|| CodecError::malformed("PVZ XML element counter overflows"))?;
        }
        self.palette.extend(other.palette);
        self.tally.merge(&other.tally);
        self.skipped_streams.extend(other.skipped_streams);
        Ok(())
    }

    pub(crate) fn losses(&self) -> Vec<LossNote> {
        let mut losses = Vec::new();
        if !self.elements.is_empty() || !self.xml_elements.is_empty() {
            let families = self
                .elements
                .iter()
                .map(|(family, count)| format!("{family:#04x} x{count}"))
                .chain(
                    self.xml_elements
                        .iter()
                        .map(|(name, count)| format!("<{name}> x{count}")),
                )
                .collect::<Vec<_>>()
                .join(", ");
            let palette_note = if self.palette.is_empty() {
                String::new()
            } else {
                let rgb = self
                    .palette
                    .iter()
                    .filter(|entry| matches!(entry, PaletteEntry::Rgb(_)))
                    .count();
                let six = self
                    .palette
                    .iter()
                    .filter(|entry| matches!(entry, PaletteEntry::Six(_)))
                    .count();
                let ten = self
                    .palette
                    .iter()
                    .filter(|entry| matches!(entry, PaletteEntry::Ten(_)))
                    .count();
                format!(
                    "; {} typed 0x2f entries decoded (0x04 x{rgb}, 0x05 x{six}, 0x15 x{ten})",
                    self.palette.len()
                )
            };
            losses.push(PvzLossCode::StructureElementUndecoded.note(format!(
                "structure elements outside the decoded model were not transferred: {families} \
                 (appearance palettes, illustrations, groups, and occurrence attributes; \
                 PVZ-06, PVZ-07, PVZ-08){palette_note}"
            )));
        }
        losses.extend(self.tally.notes(""));
        for reason in &self.skipped_streams {
            losses.push(PvzLossCode::StructureStreamUndecoded.note(reason.clone()));
        }
        losses
    }
}

/// One stream directory entry with its stored payload (§3.2).
struct Stream<'a> {
    kind: u8,
    codec: u8,
    name: String,
    payload: View<'a>,
}

/// Decodes structure member `name` in its binary (§3.1) or XML (§3.14) form.
pub(crate) fn read(
    ctx: &DecodeContext<'_>,
    name: &str,
    member: View<'_>,
) -> Result<Structure, CodecError> {
    let window = member.window();
    if window.starts_with(BINARY_PREFIX) {
        read_binary(ctx, name, member)
    } else if window.starts_with(XML_PREFIX) {
        xml::read(ctx, name, window)
    } else {
        Err(CodecError::malformed(
            "structure member opens with neither PV-PVS nor <PV_FILE",
        ))
    }
}

fn read_binary(
    ctx: &DecodeContext<'_>,
    name: &str,
    member: View<'_>,
) -> Result<Structure, CodecError> {
    let streams = directory(ctx, member)?;
    let mut residue = Residue::default();
    let mut given_up = Vec::new();
    let mut pool = None;
    for stream in streams
        .iter()
        .filter(|s| s.kind == stream_type::STRING_POOL)
    {
        let root = Element::read_stream(ctx, expand(ctx, stream)?)?;
        if !root.is(
            family::STRING_POOL,
            crate::layout::token::DESC_U8_LENGTH,
            None,
        ) && !root.is(
            family::STRING_POOL,
            crate::layout::token::DESC_U16_LENGTH,
            None,
        ) {
            return Err(CodecError::malformed(format_args!(
                "string-pool root is family {:#04x} descriptor {:#04x}",
                root.family, root.descriptor
            )));
        }
        if pool.replace(StringPool::read(ctx, root.payload)?).is_some() {
            return Err(CodecError::malformed(
                "structure member has more than one string-pool stream",
            ));
        }
    }
    let pool = pool.unwrap_or_default();
    let mut definitions = None;
    for stream in streams.iter().filter(|s| s.kind == stream_type::STRUCTURE) {
        let root = Element::read_stream(ctx, expand(ctx, stream)?)?;
        let read = structure::read(&root, &pool, &mut residue)?;
        if definitions.replace(read).is_some() {
            return Err(CodecError::malformed(
                "structure member has more than one structure stream",
            ));
        }
    }
    let mut definitions = definitions
        .ok_or_else(|| CodecError::malformed("structure member has no structure stream"))?;
    for stream in &streams {
        match stream.kind {
            stream_type::STRING_POOL | stream_type::STRUCTURE => {}
            stream_type::PROPERTIES => {
                let offset = stream
                    .payload
                    .start()
                    .checked_sub(member.start())
                    .ok_or_else(|| {
                        CodecError::malformed(format_args!(
                            "structure stream offset {} precedes member start {}",
                            stream.payload.start(),
                            member.start()
                        ))
                    })?;
                let mut part = Part::at(
                    "pvz",
                    "pvs-stream",
                    u64_from_index(offset),
                    stream.payload.window(),
                    [ArenaClass::Model],
                )
                .in_stream(crate::ids::member_stream_name(name));
                if !stream.name.is_empty() {
                    part = part.named(stream.name.as_str());
                }
                ctx.decode_part(part, Cause::Unreadable, &mut given_up, || {
                    let root = Element::read_stream(ctx, expand(ctx, stream)?)?;
                    properties::apply(&stream.name, &root, &pool, &mut definitions, &mut residue)
                })?;
            }
            other => residue.skipped_streams.push(format!(
                "stream {:?} of undefined type {other} ({} stored bytes) was not decoded",
                stream.name,
                stream.payload.window().len()
            )),
        }
    }
    Ok(Structure {
        definitions,
        residue,
        given_up,
    })
}

fn expand<'a>(ctx: &DecodeContext<'a>, stream: &Stream<'_>) -> Result<View<'a>, CodecError> {
    if stream.codec != stream_entry::CODEC_VALUE {
        return Err(CodecError::NotImplemented(format!(
            "stream {:?} of type {} uses undefined codec {}",
            stream.name, stream.kind, stream.codec
        )));
    }
    cadmpeg_container::compression::inflate_gzip_member(ctx, stream.payload)
}

/// Reads the header and the stream directory, and partitions the member into
/// stream payloads (§3.1, §3.2).
fn directory<'a>(ctx: &DecodeContext<'_>, member: View<'a>) -> Result<Vec<Stream<'a>>, CodecError> {
    let mut view = member;
    let header = record(&mut view, pvs_header::LEN)?;
    let first_stream = at(header, pvs_header::FIRST_STREAM_OFFSET)?.req_u32_le()?;
    let declared = at(header, pvs_header::STREAM_COUNT)?.req_u32_le()?;
    let count = view
        .counted(u64::from(declared), stream_entry::LEN)
        .ok_or_else(|| {
            CodecError::malformed(format_args!(
                "structure member declares {declared} streams in {} bytes",
                view.remaining()
            ))
        })?;
    let mut entries = ctx.alloc_filled_bounded(
        count,
        (0, 0, String::new(), 0),
        "PVZ structure stream directory",
    )?;
    for slot in &mut entries {
        let head = record(&mut view, stream_entry::LEN)?;
        let stream_type = at(head, stream_entry::STREAM_TYPE)?.req_u8()?;
        let codec = at(head, stream_entry::CODEC)?.req_u8()?;
        let name_len = at(head, stream_entry::NAME_LENGTH)?.req_u8()?;
        let name = String::from_utf8_lossy(view.req_take(usize::from(name_len))?).into_owned();
        let stored = view.req_u32_le()?;
        *slot = (stream_type, codec, name, index_from_u32(stored));
    }
    let first = index_from_u32(first_stream);
    if view.read_len() != first {
        return Err(CodecError::malformed(format_args!(
            "stream directory ends at offset {}, not at the first stream offset {first}",
            view.read_len()
        )));
    }
    let mut streams = Vec::with_capacity(entries.len());
    for (stream_type, codec, name, stored) in entries {
        let payload = view.req_take_child(stored)?;
        streams.push(Stream {
            kind: stream_type,
            codec,
            name,
            payload,
        });
    }
    if !view.is_empty() {
        return Err(CodecError::malformed(format_args!(
            "structure member leaves {} bytes after its last stream",
            view.remaining()
        )));
    }
    Ok(streams)
}

#[cfg(test)]
mod tests;
