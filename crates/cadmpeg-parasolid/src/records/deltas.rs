// SPDX-License-Identifier: Apache-2.0
//! Sequential owner of one Deltas stream.
//!
//! The reader frames the transmit header, the partition prefix, and each section
//! of nodes, maps, and PMARK packets in stream order.

#![cfg_attr(
    not(test),
    deny(
        clippy::arithmetic_side_effects,
        clippy::disallowed_methods,
        clippy::indexing_slicing
    )
)]

use super::instance::{read_status_instance, StatusInstance};
use super::{
    base, node_type, positive, read_definition, BaseVersion, SchemaBase, SchemaPlan,
    UnestablishedBase,
};
use crate::records::deltas::partition_prefix::PartitionPrefixState;
use crate::records::deltas::pmark_state::PmarkState;
use crate::records::deltas::section::{MapEntry, MapRead, SectionKind, TerminalBytes};
use crate::records::deltas::transmit_state::TransmitState;
use crate::xmt::NonNullXmt;
use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;
use serde::{Deserialize, Serialize};
use std::ops::Range;
use std::rc::Rc;

/// The first-use declaration of one node type and its effective field list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Definition {
    declaration: Range<usize>,
    plan: Rc<SchemaPlan>,
}

impl Definition {
    /// Byte range of the declaration in the stream.
    pub fn declaration(&self) -> Range<usize> {
        self.declaration.clone()
    }
    pub(crate) fn plan(&self) -> &SchemaPlan {
        &self.plan
    }
    /// Shared handle to the effective field list.
    pub fn shared_plan(&self) -> Rc<SchemaPlan> {
        Rc::clone(&self.plan)
    }
}

/// One status-framed node instance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instance {
    definition: Rc<Definition>,
    data: StatusInstance,
}

impl Instance {
    /// Declaration of the instance's node type.
    pub fn definition(&self) -> &Definition {
        &self.definition
    }
    /// Byte offset of the instance's node index.
    pub fn identity_at(&self) -> usize {
        self.data.identity_at
    }
    /// Stream-local node index.
    pub fn xmt(&self) -> NonNullXmt {
        self.data.xmt
    }
    /// Variable-field element count, when the node type has a variable field.
    pub fn variable_length(&self) -> Option<u32> {
        self.data.variable_length
    }
    /// Byte range of each effective field.
    pub fn fields(&self) -> &[Range<usize>] {
        &self.data.fields
    }
}

/// One non-node element of a Deltas section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Metadata {
    /// An index map closing a map section.
    Map {
        /// Map entries in stream order.
        entries: Vec<MapEntry>,
        /// Bytes that end the map.
        terminal_bytes: TerminalBytes,
    },
    /// One PMARK packet.
    Pmark(PmarkState),
    /// A terminator that closes a section.
    Terminator {
        /// Kind of the closed section.
        closes: SectionKind,
        /// Byte offset where the closed section began.
        section_start: usize,
    },
    /// The terminator that ends the stream.
    FinalTerminator,
}

/// Content of one Deltas event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventContent {
    /// The transmit header.
    Header(TransmitState),
    /// The partition and current PMARK prefix.
    PartitionPrefix(PartitionPrefixState),
    /// A node instance.
    Instance(Instance),
    /// A map, PMARK, or terminator element.
    Metadata(Metadata),
}

/// One framed element of a Deltas stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    range: Range<usize>,
    content: EventContent,
}

impl Event {
    /// Byte range of the event in the stream.
    pub fn range(&self) -> Range<usize> {
        self.range.clone()
    }
    /// Content of the event.
    pub fn content(&self) -> &EventContent {
        &self.content
    }
}

/// The reason the Deltas reader stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopReason {
    /// The stream does not begin with `PS`.
    MissingHeader,
    /// The schema token names a base schema other than 13006.
    UnsupportedBase,
    /// The transmit header is incomplete or invalid.
    InvalidHeader,
    /// A first-use node declaration is invalid.
    InvalidDeclaration,
    /// A node instance does not frame under its field list.
    InvalidInstance,
    /// A packet type is outside the Deltas grammar at its position.
    UnsupportedPacket,
    /// The stream ends inside an open section.
    UnclosedSection,
    /// The stream ends where the grammar requires another section.
    MissingSection,
    /// An index map is incomplete or invalid.
    InvalidMap,
    /// A PMARK packet is incomplete or invalid.
    InvalidPmark,
}

/// The end state of the Deltas reader.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum DeltasEnd {
    /// The reader consumed the complete stream.
    Complete,
    /// The reader stopped before the end of the stream.
    Stopped {
        /// Byte offset of the unread element.
        offset: usize,
        /// Reason the reader stopped.
        reason: StopReason,
    },
}

/// The framed events of one Deltas stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeltasRecords<'s> {
    source: &'s [u8],
    definitions: Vec<Rc<Definition>>,
    events: Vec<Event>,
    end: DeltasEnd,
    unestablished_base: Option<UnestablishedBase>,
}

struct Header {
    state: TransmitState,
    embedded: bool,
    maximum: u16,
    body_offset: usize,
}

enum HeaderRead {
    /// The header names base 13006 and is valid.
    Accepted(Header),
    UnestablishedBase {
        base: u32,
        body_offset: usize,
        embedded: bool,
    },
    Stopped(StopReason),
}

fn truncated_unestablished_base(source: &[u8]) -> Option<HeaderRead> {
    let (description, token, schema_end, embedded) = crate::stream::read_transmit_schema(source)?;
    std::str::from_utf8(description).ok()?;
    let schema_base = SchemaBase::parse(token.value())?;
    if schema_base == SchemaBase::Known(BaseVersion::V13006) {
        return None;
    }
    let body_offset = schema_end
        .checked_add(if embedded { 2 } else { 0 })
        .and_then(|at| at.checked_add(4))?;
    Some(HeaderRead::UnestablishedBase {
        base: schema_base.number(),
        body_offset,
        embedded,
    })
}

fn header(source: &[u8]) -> HeaderRead {
    if !source.starts_with(b"PS") {
        return HeaderRead::Stopped(StopReason::MissingHeader);
    }
    let Some(parsed) = crate::stream::read(source, crate::stream::TransmitForm::Transmit) else {
        return truncated_unestablished_base(source)
            .unwrap_or(HeaderRead::Stopped(StopReason::InvalidHeader));
    };
    let (Some(description), Some(schema), Some(user_fields)) = (
        std::str::from_utf8(parsed.description).ok(),
        parsed.schema,
        parsed.user_fields,
    ) else {
        return HeaderRead::Stopped(StopReason::InvalidHeader);
    };
    let Some(schema_base) = SchemaBase::parse(schema.value()) else {
        return HeaderRead::Stopped(StopReason::InvalidHeader);
    };
    let body_offset = parsed.body_offset();
    if schema_base != SchemaBase::Known(BaseVersion::V13006) {
        return HeaderRead::UnestablishedBase {
            base: schema_base.number(),
            body_offset,
            embedded: parsed.embedded,
        };
    }
    let maximum = parsed
        .maximum
        .unwrap_or_else(|| base::maximum(BaseVersion::V13006));
    match TransmitState::new(
        description.to_owned(),
        schema.value().to_owned(),
        maximum,
        user_fields,
    ) {
        Ok(state) => HeaderRead::Accepted(Header {
            state,
            embedded: parsed.embedded,
            maximum,
            body_offset,
        }),
        Err(_) => HeaderRead::Stopped(StopReason::InvalidHeader),
    }
}

fn first_definition(
    view: &mut View<'_>,
    kind: u16,
    embedded: bool,
    start: usize,
) -> Result<Option<Definition>, CodecError> {
    let plan = if embedded {
        let Some(count) = view.u8() else {
            return Ok(None);
        };
        read_definition(view, BaseVersion::V13006, kind, count)
    } else {
        super::base_plan(BaseVersion::V13006, None, kind)?
    };
    if let Some(plan) = plan {
        if plan
            .fields
            .iter()
            .any(|field| matches!(field.data_type, super::DataType::Unestablished(_)))
        {
            return Ok(None);
        }
        Ok(Some(Definition {
            declaration: start..view.position(),
            plan: Rc::new(plan),
        }))
    } else {
        Ok(None)
    }
}

fn prefix(
    view: &mut View<'_>,
    embedded: bool,
) -> Result<Option<(PartitionPrefixState, [Definition; 2])>, CodecError> {
    let start = view.position();
    if view.u16_be() != Some(3) {
        return Ok(None);
    }
    let Some(partition) = first_definition(view, 3, embedded, start)? else {
        return Ok(None);
    };
    if !base::matches_base(BaseVersion::V13006, &partition.plan) {
        return Ok(None);
    }
    let Some((xmt, current_pmark, highest_id)) = (|| {
        let xmt = NonNullXmt::try_from(positive(view)?.checked_add(1)?).ok()?;
        let current_pmark = NonNullXmt::try_from(positive(view)?.checked_add(1)?).ok()?;
        Some((xmt, current_pmark, view.u32_be()?))
    })() else {
        return Ok(None);
    };
    let start = view.position();
    if view.u16_be() != Some(4) {
        return Ok(None);
    }
    let Some(pmark) = first_definition(view, 4, embedded, start)? else {
        return Ok(None);
    };
    if !base::matches_base(BaseVersion::V13006, &pmark.plan) {
        return Ok(None);
    }
    let Some(mark) = PmarkState::read(view) else {
        return Ok(None);
    };
    let Some(state) = PartitionPrefixState::new(xmt, current_pmark, highest_id, mark) else {
        return Ok(None);
    };
    Ok(Some((state, [partition, pmark])))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum NodeState {
    Leading,
    Map,
    PmarkHead,
    PmarkNodes,
}

impl NodeState {
    fn kind(self) -> SectionKind {
        match self {
            Self::Leading => SectionKind::Leading,
            Self::Map => SectionKind::Map,
            Self::PmarkHead | Self::PmarkNodes => SectionKind::Pmark,
        }
    }

    fn after(self) -> Expect {
        match self {
            Self::Leading => Expect::FirstMap,
            Self::Map => Expect::PmarkOrFinal,
            Self::PmarkHead | Self::PmarkNodes => Expect::MapOrEnd,
        }
    }
}

#[derive(Clone, Copy)]
enum Expect {
    FirstMap,
    PmarkOrFinal,
    MapOrEnd,
}

struct OpenSection {
    state: NodeState,
    start: usize,
    events: Vec<Event>,
    definitions: Vec<Rc<Definition>>,
}

impl OpenSection {
    fn new(state: NodeState, start: usize) -> Self {
        Self {
            state,
            start,
            events: Vec::new(),
            definitions: Vec::new(),
        }
    }

    fn reset(&mut self, state: NodeState, start: usize) {
        self.state = state;
        self.start = start;
        self.events.clear();
        self.definitions.clear();
    }

    fn push(&mut self, event: Event) {
        self.events.push(event);
    }

    fn first_use(&mut self, definition: Definition) -> Rc<Definition> {
        let definition = Rc::new(definition);
        self.definitions.push(Rc::clone(&definition));
        definition
    }

    fn read_node(
        &mut self,
        view: &mut View<'_>,
        embedded: bool,
        established: &[Option<Rc<Definition>>],
        kind: u16,
        start: usize,
    ) -> Result<Result<(), StopReason>, CodecError> {
        let existing = if let Some(Some(definition)) = established.get(usize::from(kind)) {
            Some(Rc::clone(definition))
        } else {
            self.definitions
                .iter()
                .find(|definition| definition.plan.kind == kind)
                .map(Rc::clone)
        };
        let new = if existing.is_none() {
            match first_definition(view, kind, embedded, start)? {
                Some(definition) => Some(definition),
                None => return Ok(Err(StopReason::InvalidDeclaration)),
            }
        } else {
            None
        };
        let plan = new
            .as_ref()
            .map(|definition| &definition.plan)
            .or_else(|| existing.as_ref().map(|definition| &definition.plan));
        let Some(plan) = plan else {
            return Err(CodecError::Malformed(
                "missing established Parasolid Deltas schema".into(),
            ));
        };
        let Some(data) = read_status_instance(view, plan) else {
            return Ok(Err(StopReason::InvalidInstance));
        };
        let definition = match (existing, new) {
            (Some(definition), _) => definition,
            (_, Some(definition)) => self.first_use(definition),
            _ => {
                return Err(CodecError::Malformed(
                    "missing Parasolid Deltas definition".into(),
                ))
            }
        };
        self.push(Event {
            range: start..view.position(),
            content: EventContent::Instance(Instance { definition, data }),
        });
        if self.state == NodeState::PmarkHead {
            self.state = NodeState::PmarkNodes;
        }
        Ok(Ok(()))
    }
}

fn read_map(view: &mut View<'_>, maximum: u16) -> Result<Metadata, StopReason> {
    let mut entries = Vec::new();
    loop {
        match MapEntry::read(view, maximum) {
            Some(MapRead::Entry(entry)) => entries.push(entry),
            Some(MapRead::End) => break,
            None => return Err(StopReason::InvalidMap),
        }
    }
    let terminal_bytes = TerminalBytes::from(view.array().ok_or(StopReason::InvalidMap)?);
    Ok(Metadata::Map {
        entries,
        terminal_bytes,
    })
}

impl<'s> DeltasRecords<'s> {
    /// Complete stream bytes.
    pub fn source(&self) -> &'s [u8] {
        self.source
    }
    /// First-use declarations in stream order.
    pub fn definitions(&self) -> &[Rc<Definition>] {
        &self.definitions
    }
    /// Framed events in stream order.
    pub fn events(&self) -> &[Event] {
        &self.events
    }
    /// End state of the reader.
    pub fn end(&self) -> &DeltasEnd {
        &self.end
    }
    /// Byte range after the last framed event.
    pub fn suffix(&self) -> Range<usize> {
        match self.end {
            DeltasEnd::Complete => self.source.len()..self.source.len(),
            DeltasEnd::Stopped { offset, .. } => offset..self.source.len(),
        }
    }
    #[must_use]
    pub(crate) fn unestablished_base(&self) -> Option<UnestablishedBase> {
        self.unestablished_base
    }

    /// Inspect only the stream header to report an unestablished schema base,
    /// without framing the events of the Deltas stream.
    #[must_use]
    pub(crate) fn header_unestablished_base(source: &[u8]) -> Option<UnestablishedBase> {
        match header(source) {
            HeaderRead::UnestablishedBase {
                base,
                body_offset,
                embedded,
            } => Some(UnestablishedBase {
                base,
                offset: body_offset,
                embedded,
            }),
            HeaderRead::Accepted(_) | HeaderRead::Stopped(_) => None,
        }
    }

    /// Event counts of the stream.
    pub fn census(&self) -> crate::records::deltas::census::Census<'_, 's> {
        crate::records::deltas::census::Census::new(self)
    }

    /// Report whether `source` starts with a valid transmit header and
    /// partition prefix without framing subsequent stream sections.
    ///
    /// # Errors
    ///
    /// Returns an error when the prefix declares an invalid definition.
    pub fn has_partition_prefix(source: &'s [u8]) -> Result<bool, CodecError> {
        let HeaderRead::Accepted(header) = header(source) else {
            return Ok(false);
        };
        let mut view = View::over_retained(source);
        if view.seek(header.body_offset).is_none() {
            return Ok(false);
        }
        Ok(prefix(&mut view, header.embedded)?.is_some())
    }

    /// Whether `source` reads to its end and neither a node nor a map entry of it is a BODY.
    ///
    /// # Errors
    ///
    /// Returns an error when an established declaration is missing for a framed node.
    pub fn states_no_body(source: &'s [u8]) -> Result<bool, CodecError> {
        let read = Self::read(source)?;
        let names_body = |event: &Event| match event.content() {
            EventContent::Instance(instance) => {
                instance.definition().plan().kind == node_type::BODY
            }
            EventContent::Metadata(Metadata::Map { entries, .. }) => {
                entries.iter().any(|entry| entry.kind() == node_type::BODY)
            }
            EventContent::Header(_)
            | EventContent::PartitionPrefix(_)
            | EventContent::Metadata(
                Metadata::Pmark(_) | Metadata::Terminator { .. } | Metadata::FinalTerminator,
            ) => false,
        };
        Ok(*read.end() == DeltasEnd::Complete && !read.events().iter().any(names_body))
    }

    /// Frame one Deltas stream.
    ///
    /// # Errors
    ///
    /// Returns an error when an established declaration is missing for a framed node.
    pub fn read(source: &'s [u8]) -> Result<Self, CodecError> {
        let mut result = Self {
            source,
            definitions: Vec::new(),
            events: Vec::new(),
            end: DeltasEnd::Complete,
            unestablished_base: None,
        };
        let header = match header(source) {
            HeaderRead::Accepted(header) => header,
            HeaderRead::UnestablishedBase {
                base,
                body_offset,
                embedded,
            } => {
                result.unestablished_base = Some(UnestablishedBase {
                    base,
                    offset: body_offset,
                    embedded,
                });
                result.end = DeltasEnd::Stopped {
                    offset: 0,
                    reason: StopReason::UnsupportedBase,
                };
                return Ok(result);
            }
            HeaderRead::Stopped(reason) => {
                result.end = DeltasEnd::Stopped { offset: 0, reason };
                return Ok(result);
            }
        };
        let mut view = View::over_retained(source);
        if view.seek(header.body_offset).is_none() {
            result.end = DeltasEnd::Stopped {
                offset: 0,
                reason: StopReason::InvalidHeader,
            };
            return Ok(result);
        }
        result.events.push(Event {
            range: 0..view.position(),
            content: EventContent::Header(header.state),
        });
        let start = view.position();
        let Some((state, definitions)) = prefix(&mut view, header.embedded)? else {
            result.end = DeltasEnd::Stopped {
                offset: start,
                reason: StopReason::UnsupportedPacket,
            };
            return Ok(result);
        };
        let mut established: Vec<Option<Rc<Definition>>> = Vec::new();
        for definition in definitions {
            result.establish(&mut established, definition)?;
        }
        result.events.push(Event {
            range: start..view.position(),
            content: EventContent::PartitionPrefix(state),
        });
        let mut section = OpenSection::new(NodeState::Leading, view.position());
        loop {
            let at = view.position();
            let outcome = match view.u16_be() {
                None => Err(StopReason::UnclosedSection),
                Some(1) => match view.u16_be() {
                    None => Err(StopReason::UnclosedSection),
                    Some(1) => {
                        let expect = section.state.after();
                        let closes = section.state.kind();
                        let section_start = section.start;
                        for definition in &section.definitions {
                            let idx = usize::from(definition.plan.kind);
                            if idx >= established.len() {
                                let new_len = idx.checked_add(1).ok_or_else(|| {
                                    CodecError::Malformed(
                                        "Parasolid Deltas schema table overflow".into(),
                                    )
                                })?;
                                let grow =
                                    new_len.checked_sub(established.len()).ok_or_else(|| {
                                        CodecError::Malformed(
                                            "Parasolid Deltas schema table overflow".into(),
                                        )
                                    })?;
                                established.try_reserve_exact(grow).map_err(|_| {
                                    CodecError::Malformed(
                                        "Parasolid Deltas schema table allocation failed".into(),
                                    )
                                })?;
                                established.extend(std::iter::repeat_with(|| None).take(grow));
                            }
                            if let Some(slot) = established.get_mut(idx) {
                                *slot = Some(Rc::clone(definition));
                            }
                        }
                        result.definitions.append(&mut section.definitions);
                        result.events.append(&mut section.events);
                        result.events.push(Event {
                            range: at..view.position(),
                            content: EventContent::Metadata(Metadata::Terminator {
                                closes,
                                section_start,
                            }),
                        });
                        let start = view.position();
                        match expect {
                            Expect::MapOrEnd if view.is_empty() => break,
                            Expect::FirstMap | Expect::MapOrEnd => {
                                if view.is_empty() {
                                    result.end = DeltasEnd::Stopped {
                                        offset: start,
                                        reason: StopReason::MissingSection,
                                    };
                                    break;
                                }
                                section.reset(NodeState::Map, start);
                                match read_map(&mut view, header.maximum) {
                                    Ok(map) => section.push(Event {
                                        range: start..view.position(),
                                        content: EventContent::Metadata(map),
                                    }),
                                    Err(reason) => {
                                        result.end = DeltasEnd::Stopped {
                                            offset: start,
                                            reason,
                                        };
                                        break;
                                    }
                                }
                            }
                            Expect::PmarkOrFinal => {
                                if view.unread() == [0, 1, 0, 1] {
                                    result.events.push(Event {
                                        range: start..source.len(),
                                        content: EventContent::Metadata(Metadata::FinalTerminator),
                                    });
                                    break;
                                }
                                if view.is_empty() {
                                    result.end = DeltasEnd::Stopped {
                                        offset: start,
                                        reason: StopReason::MissingSection,
                                    };
                                    break;
                                }
                                if view.u16_be() != Some(4) {
                                    result.end = DeltasEnd::Stopped {
                                        offset: start,
                                        reason: StopReason::UnsupportedPacket,
                                    };
                                    break;
                                }
                                section.reset(NodeState::PmarkHead, start);
                                let Some(state) = PmarkState::read(&mut view) else {
                                    result.end = DeltasEnd::Stopped {
                                        offset: start,
                                        reason: StopReason::InvalidPmark,
                                    };
                                    break;
                                };
                                section.push(Event {
                                    range: start..view.position(),
                                    content: EventContent::Metadata(Metadata::Pmark(state)),
                                });
                            }
                        }
                        continue;
                    }
                    Some(_) => Err(StopReason::UnsupportedPacket),
                },
                Some(4) if section.state == NodeState::PmarkHead => {
                    match PmarkState::read(&mut view) {
                        Some(state) => {
                            section.push(Event {
                                range: at..view.position(),
                                content: EventContent::Metadata(Metadata::Pmark(state)),
                            });
                            Ok(())
                        }
                        None => Err(StopReason::InvalidPmark),
                    }
                }
                Some(kind) if (kind == 2 || kind > 4) && kind <= header.maximum => {
                    section.read_node(&mut view, header.embedded, &established, kind, at)?
                }
                Some(_) => Err(StopReason::UnsupportedPacket),
            };
            if let Err(reason) = outcome {
                result.end = DeltasEnd::Stopped {
                    offset: section.start,
                    reason,
                };
                break;
            }
        }
        Ok(result)
    }

    fn establish(
        &mut self,
        established: &mut Vec<Option<Rc<Definition>>>,
        definition: Definition,
    ) -> Result<(), CodecError> {
        let idx = usize::from(definition.plan.kind);
        if idx >= established.len() {
            let new_len = idx.checked_add(1).ok_or_else(|| {
                CodecError::Malformed("Parasolid Deltas schema table overflow".into())
            })?;
            let grow = new_len.checked_sub(established.len()).ok_or_else(|| {
                CodecError::Malformed("Parasolid Deltas schema table overflow".into())
            })?;
            established.try_reserve_exact(grow).map_err(|_| {
                CodecError::Malformed("Parasolid Deltas schema table allocation failed".into())
            })?;
            established.extend(std::iter::repeat_with(|| None).take(grow));
        }
        let definition = Rc::new(definition);
        if let Some(slot) = established.get_mut(idx) {
            *slot = Some(Rc::clone(&definition));
        }
        self.definitions.push(definition);
        Ok(())
    }
}

pub(crate) mod census;
pub mod node;
pub mod partition_prefix;
pub mod pmark_state;
pub mod section;
pub mod transmit_state;

#[cfg(test)]
mod tests;
