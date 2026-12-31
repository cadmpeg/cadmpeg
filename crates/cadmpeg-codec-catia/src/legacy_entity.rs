// SPDX-License-Identifier: Apache-2.0
//! Identity framing for the pre-`7C05` design stream.

use std::cell::OnceCell;

use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;
use serde::{Deserialize, Serialize};

use crate::container::{self, FragmentedStream, InnerDir, OuterContainerDeclaration};
use crate::wire::proxy::{self, ProxyForm};

pub(crate) mod design_records;
pub(crate) mod restatement;
mod stream_form;

use design_records::DesignRecords;
use stream_form::StreamForm;

pub(crate) const CATALOG_OPEN: &[u8] = b"\xde\x04\xfe\xfe\x12CATCatalogManager";
const SCHEMA_PROGRAM_PREFIX: &[u8] = b"\xfe\xfe\xfe";
const SCHEMA_PROGRAM_FOOTER_BODY: &[u8] = b"\x11\x00\x00\x00DASSAULT-SYSTEMES\x05\x00\x00\x00CATIA";
const SCHEMA_PROGRAM_FOOTER: &[u8] = b"\x4e\x11\x00\x00\x00DASSAULT-SYSTEMES\x05\x00\x00\x00CATIA";
#[cfg(test)]
pub(crate) const SCHEMA_PROGRAM_OFFSET_FROM_CATALOG: usize =
    CATALOG_OPEN.len() + SCHEMA_PROGRAM_PREFIX.len();

/// Stored legacy identity record lead.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, cadmpeg_derive::WireCode)]
#[serde(try_from = "u8", into = "u8")]
#[wire(
    repr = u8,
    start = 0x81,
    error_fmt = "lead {value:#x} is not 0x81 to 0x84, 0xe5, or 0xfd"
)]
pub(crate) enum CatiaLegacyIdentityLead {
    /// Lead `0x81`.
    Lead81,
    /// Lead `0x82`.
    Lead82,
    /// Lead `0x83`.
    Lead83,
    /// Lead `0x84`.
    Lead84,
    /// Lead `0xe5`.
    #[wire(code = 0xe5)]
    LeadE5,
    /// Lead `0xfd`.
    #[wire(code = 0xfd)]
    LeadFd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LegacyEntityIdentity {
    pub(crate) offset: usize,
    /// Little-endian identity following the delimiter.
    pub(crate) entity_id: u32,
    pub(crate) lead: Option<CatiaLegacyIdentityLead>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LegacySchemaProgram {
    pub(crate) offset: usize,
    pub(crate) boundary_offset: usize,
    pub(crate) boundary: LegacySchemaProgramBoundary,
    pub(crate) bytes: Vec<u8>,
    pub(crate) identifiers: Vec<LegacySchemaIdentifier>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LegacySchemaProgramBoundary {
    VendorFooter,
    StreamDirectory,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LegacySchemaIdentifier {
    pub(crate) offset: usize,
    pub(crate) value: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LegacyEntityRun {
    opening: Option<usize>,
    pub(crate) catalog_offset: usize,
    pub(crate) schema_program: Option<LegacySchemaProgram>,
    pub(crate) first_identity: LegacyEntityIdentity,
    following_identities: Vec<LegacyEntityIdentity>,
}

impl LegacyEntityRun {
    pub(crate) fn identities(&self) -> impl Iterator<Item = &LegacyEntityIdentity> {
        std::iter::once(&self.first_identity).chain(&self.following_identities)
    }
}

pub(crate) struct RunStreams<'a> {
    data: &'a [u8],
    openers: Vec<usize>,
    directory_offset: Option<usize>,
    fragmented: Vec<FragmentedStream>,
}

impl<'a> RunStreams<'a> {
    pub(crate) fn of_charged(ctx: &DecodeContext<'_>, data: &'a [u8]) -> Result<Self, CodecError> {
        Self::build(Some(ctx), data)
    }

    #[cfg(test)]
    pub(crate) fn of(data: &'a [u8]) -> Self {
        Self::build(None, data).expect("uncharged legacy stream scan cannot fail")
    }

    fn build(ctx: Option<&DecodeContext<'_>>, data: &'a [u8]) -> Result<Self, CodecError> {
        let openers = memchr::memmem::find_iter(data, CATALOG_OPEN).collect::<Vec<_>>();
        let (directory_offset, directory) = (!openers.is_empty())
            .then(|| container::parse_outer_stream_directory_with_range(data))
            .flatten()
            .map(|(range, directory)| (range.start, directory))
            .unzip();
        let fragmented = match directory {
            Some(directory) => FragmentedStream::holding(ctx, data, &directory, &openers)?,
            None => Vec::new(),
        };
        Ok(Self {
            data,
            openers,
            directory_offset,
            fragmented,
        })
    }

    pub(crate) fn runs(&self) -> Vec<StoredRun<'_>> {
        let held = |opener| {
            self.fragmented
                .iter()
                .any(|stream| stream.extents.logical(opener).is_some())
        };
        let mut from = 0;
        let mut runs = Vec::new();
        for &opener in &self.openers {
            if !held(opener) {
                let run = parse_run_before(self.data, from, opener, self.directory_offset);
                runs.extend(run.map(|run| StoredRun::new(self.data, None, run)));
            }
            from = opener + CATALOG_OPEN.len();
        }
        for stream in &self.fragmented {
            let bytes = stream.bytes();
            let mut from = 0;
            for opener in memchr::memmem::find_iter(bytes, CATALOG_OPEN) {
                let run = parse_run_before(bytes, from, opener, None);
                runs.extend(run.map(|run| StoredRun::new(bytes, Some(stream), run)));
                from = opener + CATALOG_OPEN.len();
            }
        }
        runs.sort_by_key(StoredRun::catalog_offset);
        runs.dedup_by_key(|run| run.catalog_offset());
        runs
    }
}

pub(crate) struct StoredRun<'a> {
    bytes: &'a [u8],
    stream: Option<&'a FragmentedStream>,
    run: LegacyEntityRun,
    records: OnceCell<Option<DesignRecords<'a>>>,
    proxy_records: OnceCell<Option<ProxyRun<'a>>>,
}

pub(in crate::legacy_entity) struct ProxyRecord<'a> {
    pub(in crate::legacy_entity) entity_id: u32,
    pub(in crate::legacy_entity) element: Option<&'a [u8]>,
    pub(in crate::legacy_entity) point: &'a [u8],
}

/// The connector proxy records of a run, up to the first one without a reading.
pub(in crate::legacy_entity) struct ProxyRun<'a> {
    pub(in crate::legacy_entity) records: Vec<ProxyRecord<'a>>,
    /// Where the records end, when that is short of the catalog.
    pub(in crate::legacy_entity) stopped: Option<usize>,
}

const PROXY_RECORD_OPENER: &[u8] = b"\x08\x0fCATAsmCstProxy";

impl<'a> StoredRun<'a> {
    fn new(bytes: &'a [u8], stream: Option<&'a FragmentedStream>, run: LegacyEntityRun) -> Self {
        Self {
            bytes,
            stream,
            run,
            records: OnceCell::new(),
            proxy_records: OnceCell::new(),
        }
    }

    pub(crate) fn catalog_offset(&self) -> Option<usize> {
        self.physical(self.run.catalog_offset)
    }

    fn physical(&self, offset: usize) -> Option<usize> {
        match self.stream {
            Some(stream) => stream.extents.physical(offset),
            None => Some(offset),
        }
    }

    pub(crate) fn container<'d>(
        &self,
        directory: &InnerDir,
        declared: &'d [OuterContainerDeclaration],
    ) -> Option<&'d OuterContainerDeclaration> {
        if let Some(stream) = self.stream {
            let mut holding = declared
                .iter()
                .filter(|container| container.stream_name == stream.name());
            return holding.next().filter(|_| holding.next().is_none());
        }
        let start = self.run.first_identity.offset;
        let length = self.run.catalog_offset.checked_sub(start)?;
        container::outer_container_for_extent(
            directory,
            declared,
            u64_from_index(start),
            u64_from_index(length),
        )
    }

    pub(in crate::legacy_entity) fn proxy_records(&self) -> Option<&ProxyRun<'a>> {
        self.proxy_records
            .get_or_init(|| {
                let start = self.run.first_identity.offset;
                let end = self.run.catalog_offset;
                let window = self.bytes.get(start..end)?;
                let relative = memchr::memmem::find(window, PROXY_RECORD_OPENER)?;
                let form = self
                    .run
                    .opening
                    .and_then(|opening| StreamForm::before(self.bytes, opening))
                    .unwrap_or_else(StreamForm::headerless);
                let proxy_form = ProxyForm {
                    allow_inline_names: true,
                    order: form.order,
                };
                let mut at = start.checked_add(relative)?;
                let mut last_id = 0_u32;
                let mut proxies = Vec::new();
                while at < end {
                    let Some(raw) = self
                        .bytes
                        .get(at..end)
                        .and_then(|rest| proxy::read(rest, proxy_form))
                        .filter(|raw| raw.entity_id > last_id)
                    else {
                        break;
                    };
                    last_id = raw.entity_id;
                    proxies.push(ProxyRecord {
                        entity_id: raw.entity_id,
                        element: raw.element,
                        point: raw.point,
                    });
                    at = at.checked_add(raw.end)?;
                }
                Some(ProxyRun {
                    records: proxies,
                    stopped: (at != end).then_some(at),
                })
            })
            .as_ref()
    }

    fn proxy_opens_at(&self, at: usize) -> bool {
        self.bytes
            .get(at..)
            .is_some_and(|rest| rest.starts_with(PROXY_RECORD_OPENER))
    }

    /// The general reading of the records that start at `start` or after it.
    fn records_from(&self, start: usize) -> DesignRecords<'a> {
        let mut design = design_records::read(self.bytes, &self.run);
        design.records.retain(|record| record.offset >= start);
        design.unread_objects = design
            .records
            .iter()
            .filter(|record| record.object.is_none())
            .count();
        design
    }

    pub(crate) fn records(&self) -> Option<&DesignRecords<'a>> {
        self.records
            .get_or_init(|| {
                let mut design = design_records::read(self.bytes, &self.run);
                design.place(|offset| self.physical(offset))?;
                Some(design)
            })
            .as_ref()
    }

    pub(crate) fn at_file_offsets(&self) -> Option<LegacyEntityRun> {
        let run = self.run.clone();
        let Some(stream) = self.stream else {
            return Some(run);
        };
        let run = run.placed(|offset| stream.extents.physical(offset))?;
        run.identities()
            .map(|identity| identity.offset)
            .chain([run.catalog_offset])
            .is_sorted()
            .then_some(run)
    }
}

impl LegacyEntityRun {
    fn placed(mut self, place: impl Fn(usize) -> Option<usize>) -> Option<Self> {
        let put = |offset: &mut usize| {
            *offset = place(*offset)?;
            Some(())
        };
        put(&mut self.catalog_offset)?;
        if let Some(opening) = &mut self.opening {
            put(opening)?;
        }
        for identity in
            std::iter::once(&mut self.first_identity).chain(&mut self.following_identities)
        {
            put(&mut identity.offset)?;
        }
        if let Some(program) = &mut self.schema_program {
            put(&mut program.offset)?;
            put(&mut program.boundary_offset)?;
            for identifier in &mut program.identifiers {
                put(&mut identifier.offset)?;
            }
        }
        Some(self)
    }
}

fn parse_run_before(
    data: &[u8],
    from: usize,
    catalog_offset: usize,
    directory_offset: Option<usize>,
) -> Option<LegacyEntityRun> {
    let opened = StreamForm::find(data, from, catalog_offset);
    let identities = match &opened {
        Some((opening, form)) => form.identities(data, *opening, catalog_offset)?,
        None => rising_identities(data, from, catalog_offset),
    };
    let opening = opened.map(|(opening, _)| opening);
    let &first_identity = identities.first()?;
    if first_identity.entity_id != 1 {
        return None;
    }
    let schema_program = parse_schema_program(data, catalog_offset, directory_offset);
    Some(LegacyEntityRun {
        opening,
        catalog_offset,
        schema_program,
        first_identity,
        following_identities: identities.into_iter().skip(1).collect::<Vec<_>>(),
    })
}

fn parse_schema_program(
    data: &[u8],
    catalog_offset: usize,
    directory_offset: Option<usize>,
) -> Option<LegacySchemaProgram> {
    let (offset, boundary_offset, boundary, source) = (|| {
        let prefix_offset = catalog_offset.checked_add(CATALOG_OPEN.len())?;
        let offset = prefix_offset.checked_add(SCHEMA_PROGRAM_PREFIX.len())?;
        if data.get(prefix_offset..offset)? != SCHEMA_PROGRAM_PREFIX {
            return None;
        }
        let search_end = memchr::memmem::find(&data[offset..], CATALOG_OPEN)
            .and_then(|relative| offset.checked_add(relative))
            .unwrap_or(data.len());
        let footer_offset = schema_program_footer(data, offset, search_end);
        let (boundary_offset, boundary) = if let Some(footer_offset) = footer_offset {
            (footer_offset, LegacySchemaProgramBoundary::VendorFooter)
        } else {
            let directory_offset = directory_offset?;
            if directory_offset <= offset
                || directory_offset > search_end
                || data.get(directory_offset - 1) != Some(&0xfe)
            {
                return None;
            }
            (
                directory_offset,
                LegacySchemaProgramBoundary::StreamDirectory,
            )
        };
        Some((
            offset,
            boundary_offset,
            boundary,
            data.get(offset..boundary_offset)?,
        ))
    })()?;
    let bytes = source.to_vec();
    Some(LegacySchemaProgram {
        offset,
        boundary_offset,
        boundary,
        identifiers: parse_schema_identifiers(&bytes, offset),
        bytes,
    })
}

fn rising_identities(data: &[u8], from: usize, catalog_offset: usize) -> Vec<LegacyEntityIdentity> {
    let candidates = data
        .get(from..catalog_offset)
        .unwrap_or_default()
        .windows(6)
        .enumerate()
        .filter_map(|(relative, bytes)| {
            if bytes[0] != 0xea {
                return None;
            }
            let entity_id = View::u32_le_at(bytes, 1).filter(|entity_id| *entity_id != 0)?;
            let lead = CatiaLegacyIdentityLead::try_from(bytes[5])
                .ok()
                .filter(|lead| {
                    !matches!(
                        lead,
                        CatiaLegacyIdentityLead::Lead83 | CatiaLegacyIdentityLead::Lead84
                    )
                })?;
            Some(LegacyEntityIdentity {
                offset: from + relative,
                entity_id,
                lead: Some(lead),
            })
        })
        .collect::<Vec<_>>();
    let mut identities = admissible_identities(candidates, catalog_offset);
    let suffix_start = identities
        .windows(2)
        .rposition(|pair| pair[0].entity_id >= pair[1].entity_id)
        .map_or(0, |index| index + 1);
    identities.drain(..suffix_start);
    identities
}

fn admissible_identities(
    identities: Vec<LegacyEntityIdentity>,
    catalog_offset: usize,
) -> Vec<LegacyEntityIdentity> {
    let mut kept = Vec::new();
    let mut next_offset = 0usize;
    for identity in identities {
        let Some(production_end) = identity.offset.checked_add(6) else {
            continue;
        };
        if production_end > catalog_offset || identity.offset < next_offset {
            continue;
        }
        next_offset = production_end;
        kept.push(identity);
    }
    kept
}

fn schema_program_footer(data: &[u8], offset: usize, search_end: usize) -> Option<usize> {
    let mut from = offset;
    while from < search_end {
        let relative = memchr::memmem::find(&data[from..search_end], SCHEMA_PROGRAM_FOOTER_BODY)?;
        let body = from.checked_add(relative)?;
        let tag = body.checked_sub(1)?;
        let tag_byte = data.get(tag).copied();
        if tag > offset
            && data.get(tag - 1) == Some(&0xfe)
            && (tag_byte == Some(0x4d) || tag_byte == Some(SCHEMA_PROGRAM_FOOTER[0]))
        {
            return Some(tag);
        }
        from = body.checked_add(1)?;
    }
    None
}

pub(crate) fn parse_schema_identifiers(
    bytes: &[u8],
    program_offset: usize,
) -> Vec<LegacySchemaIdentifier> {
    let mut identifiers = Vec::new();
    for (relative, first) in bytes.iter().enumerate() {
        let Some((offset, value)) = (|| {
            let value_len = usize::from(*first).checked_sub(1)?;
            if value_len == 0 {
                return None;
            }
            let value_offset = relative.checked_add(1)?;
            let end = value_offset.checked_add(value_len)?;
            let value = std::str::from_utf8(bytes.get(value_offset..end)?).ok()?;
            if !valid_identifier(value) || bytes.get(end).is_some_and(|following| *following < 0x81)
            {
                return None;
            }
            Some((program_offset.checked_add(relative)?, value))
        })() else {
            continue;
        };
        let identifier = LegacySchemaIdentifier {
            offset,
            value: value.to_owned(),
        };
        identifiers.push(identifier);
    }
    identifiers
}

pub(crate) fn valid_identifier(name: &str) -> bool {
    let mut characters = name.chars();
    characters
        .next()
        .is_some_and(|character| character == '_' || character.is_alphabetic())
        && characters.all(|character| character == '_' || character.is_alphanumeric())
}

#[cfg(test)]
mod tests;
