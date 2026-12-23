// SPDX-License-Identifier: Apache-2.0
//! Identity framing for the pre-`7C05` design stream.

use std::cell::OnceCell;

use cadmpeg_core::decode::{u64_from_index, View};
use serde::{Deserialize, Serialize};

use crate::container::{self, FragmentedStream, InnerDir, OuterContainerDeclaration};
use crate::wire::proxy::{self, ProxyForm};

pub(crate) mod design_records;
pub(crate) mod restatement;
mod stream_form;

use design_records::DesignRecords;
use stream_form::{ByteOrder, StreamForm};

pub(crate) const CATALOG_OPEN: &[u8] = b"\xde\x04\xfe\xfe\x12CATCatalogManager";
const SCHEMA_PROGRAM_PREFIX: &[u8] = b"\xfe\xfe\xfe";
const SCHEMA_PROGRAM_FOOTER_BODY: &[u8] = b"\x11\x00\x00\x00DASSAULT-SYSTEMES\x05\x00\x00\x00CATIA";
const SCHEMA_PROGRAM_FOOTER: &[u8] = b"\x4e\x11\x00\x00\x00DASSAULT-SYSTEMES\x05\x00\x00\x00CATIA";
#[cfg(test)]
pub(crate) const SCHEMA_PROGRAM_OFFSET_FROM_CATALOG: usize =
    CATALOG_OPEN.len() + SCHEMA_PROGRAM_PREFIX.len();

/// One typed parameter clause in a legacy relation signature.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LegacyRelationParameter {
    /// Expression-local parameter.
    pub(crate) parameter: String,
    /// Source value type.
    pub(crate) value_type: String,
}

/// Result of a complete legacy relation signature.
#[derive(Debug, Clone, PartialEq, Eq)]
enum LegacyRelationResult {
    /// `VoidType` result with a named output parameter.
    Void {
        /// Output parameter for the void relation.
        output: LegacyRelationParameter,
    },
    /// Non-void result type with no output parameter.
    Typed(String),
}

/// Parsed roles in a complete legacy relation signature.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LegacyRelationSignature {
    /// Ordered input parameters.
    pub(crate) inputs: Vec<LegacyRelationParameter>,
    /// Result type and optional void output.
    result: LegacyRelationResult,
}

impl LegacyRelationSignature {
    pub(crate) fn into_parts(
        self,
    ) -> (
        Vec<LegacyRelationParameter>,
        Option<LegacyRelationParameter>,
        String,
    ) {
        let (output, result_type) = match self.result {
            LegacyRelationResult::Void { output } => (Some(output), "VoidType".to_owned()),
            LegacyRelationResult::Typed(result_type) => (None, result_type),
        };
        (self.inputs, output, result_type)
    }
}

/// Stored legacy identity record lead.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "u8", into = "u8")]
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
    LeadE5,
    /// Lead `0xfd`.
    LeadFd,
}

impl TryFrom<u8> for CatiaLegacyIdentityLead {
    type Error = String;

    fn try_from(lead: u8) -> Result<Self, Self::Error> {
        match lead {
            0x81 => Ok(Self::Lead81),
            0x82 => Ok(Self::Lead82),
            0x83 => Ok(Self::Lead83),
            0x84 => Ok(Self::Lead84),
            0xe5 => Ok(Self::LeadE5),
            0xfd => Ok(Self::LeadFd),
            _ => Err(format!("lead {lead:#x} is not 0x81 to 0x84, 0xe5, or 0xfd")),
        }
    }
}

impl From<CatiaLegacyIdentityLead> for u8 {
    fn from(lead: CatiaLegacyIdentityLead) -> Self {
        match lead {
            CatiaLegacyIdentityLead::Lead81 => 0x81,
            CatiaLegacyIdentityLead::Lead82 => 0x82,
            CatiaLegacyIdentityLead::Lead83 => 0x83,
            CatiaLegacyIdentityLead::Lead84 => 0x84,
            CatiaLegacyIdentityLead::LeadE5 => 0xe5,
            CatiaLegacyIdentityLead::LeadFd => 0xfd,
        }
    }
}

/// One stored entity identity in a legacy identity run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LegacyEntityIdentity {
    /// Offset of the `EA` identity delimiter.
    pub(crate) offset: usize,
    /// Little-endian identity following the delimiter.
    pub(crate) entity_id: u32,
    /// Stored record lead following the identity. An early stream version
    /// stores none.
    pub(crate) lead: Option<CatiaLegacyIdentityLead>,
}

/// One complete compact schema program following a legacy catalog opener.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LegacySchemaProgram {
    /// Offset of the first program byte after the fixed prefix.
    pub(crate) offset: usize,
    /// Offset of the production following the program.
    pub(crate) boundary_offset: usize,
    /// Production that closes the program.
    pub(crate) boundary: LegacySchemaProgramBoundary,
    /// Exact program bytes, including the terminal `FE`.
    pub(crate) bytes: Vec<u8>,
    /// Complete inclusive-length identifier packets in source order.
    pub(crate) identifiers: Vec<LegacySchemaIdentifier>,
}

/// Production that closes a compact legacy schema program.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LegacySchemaProgramBoundary {
    /// Fixed vendor footer preceded by the terminal `FE`.
    VendorFooter,
    /// Validated outer stream directory preceded by the terminal `FE`.
    StreamDirectory,
}

/// One complete inclusive-length identifier packet in a compact schema program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LegacySchemaIdentifier {
    /// Offset of the inclusive-length byte.
    pub(crate) offset: usize,
    /// Stored identifier.
    pub(crate) value: String,
}

/// A monotonically identified legacy run terminated by its schema catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LegacyEntityRun {
    /// Offset of the opening record head's class, when a stream header states
    /// the run's form.
    opening: Option<usize>,
    /// Offset of the fixed catalog opening production.
    pub(crate) catalog_offset: usize,
    /// Complete compact schema program following the catalog opener.
    pub(crate) schema_program: Option<LegacySchemaProgram>,
    /// First stored identity in the run.
    pub(crate) first_identity: LegacyEntityIdentity,
    /// Remaining identities in source order.
    following_identities: Vec<LegacyEntityIdentity>,
}

impl LegacyEntityRun {
    /// Stored identities in source order.
    pub(crate) fn identities(&self) -> impl Iterator<Item = &LegacyEntityIdentity> {
        std::iter::once(&self.first_identity).chain(&self.following_identities)
    }
}

/// The streams that hold the legacy runs of a file.
pub(crate) struct RunStreams<'a> {
    data: &'a [u8],
    /// The catalog openers of the file, in file order.
    openers: Vec<usize>,
    directory_offset: Option<usize>,
    /// The streams with an opener whose extents do not abut.
    fragmented: Vec<FragmentedStream>,
}

impl<'a> RunStreams<'a> {
    pub(crate) fn of(data: &'a [u8]) -> Self {
        let openers = memchr::memmem::find_iter(data, CATALOG_OPEN).collect::<Vec<_>>();
        let (directory_offset, directory) = (!openers.is_empty())
            .then(|| container::parse_outer_stream_directory_with_range(data))
            .flatten()
            .map(|(range, directory)| (range.start, directory))
            .unzip();
        Self {
            fragmented: directory.map_or_else(Vec::new, |directory| {
                FragmentedStream::holding(data, &directory, &openers)
            }),
            data,
            openers,
            directory_offset,
        }
    }

    /// The runs in the file order of their catalogs. The bytes of a run start
    /// after the catalog opener before it in its stream.
    pub(crate) fn runs(&self) -> Vec<StoredRun<'_>> {
        let held = |opener| {
            self.fragmented
                .iter()
                .any(|stream| stream.logical(opener).is_some())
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

/// One run and the bytes of the stream that holds it.
pub(crate) struct StoredRun<'a> {
    bytes: &'a [u8],
    /// The stream of a run whose extents do not abut. The offsets of `run`
    /// count in it.
    stream: Option<&'a FragmentedStream>,
    run: LegacyEntityRun,
    records: OnceCell<Option<DesignRecords<'a>>>,
    proxy_records: OnceCell<Option<Vec<ProxyRecord<'a>>>>,
}

/// One inline connector proxy stored in a legacy `CATCtorProxyCont` run.
pub(in crate::legacy_entity) struct ProxyRecord<'a> {
    pub(in crate::legacy_entity) entity_id: u32,
    /// Stored identity bytes of the picked element, when present.
    pub(in crate::legacy_entity) element: Option<&'a [u8]>,
    /// The complete point production ending in `FE`.
    pub(in crate::legacy_entity) point: &'a [u8],
}

/// The legacy opener of a connector proxy run's inline proxy records.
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

    /// The file offset of the run's catalog opener.
    pub(crate) fn catalog_offset(&self) -> Option<usize> {
        self.physical(self.run.catalog_offset)
    }

    fn physical(&self, offset: usize) -> Option<usize> {
        match self.stream {
            Some(stream) => stream.physical(offset),
            None => Some(offset),
        }
    }

    /// The declared container whose stream holds the run.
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

    /// The inline connector proxies between identity one and the catalog
    /// opener, when the run consists of contiguous proxy records.
    pub(in crate::legacy_entity) fn proxy_records(&self) -> Option<&[ProxyRecord<'a>]> {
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
                    big_endian: form.order == ByteOrder::Big,
                };
                let mut at = start.checked_add(relative)?;
                let mut last_id = 0_u32;
                let mut proxies = Vec::new();
                while at < end {
                    let raw = proxy::read(self.bytes.get(at..end)?, proxy_form)?;
                    (raw.entity_id > last_id).then_some(())?;
                    last_id = raw.entity_id;
                    proxies.push(ProxyRecord {
                        entity_id: raw.entity_id,
                        element: raw.element,
                        point: raw.point,
                    });
                    at = at.checked_add(raw.end)?;
                }
                (!proxies.is_empty() && at == end).then_some(proxies)
            })
            .as_deref()
    }

    /// The design records, at their file offsets.
    pub(crate) fn records(&self) -> Option<&DesignRecords<'a>> {
        self.records
            .get_or_init(|| {
                let mut design = design_records::read(self.bytes, &self.run);
                design.place(|offset| self.physical(offset))?;
                Some(design)
            })
            .as_ref()
    }

    /// The run at its file offsets, when they keep the order of the run.
    pub(crate) fn at_file_offsets(&self) -> Option<LegacyEntityRun> {
        let run = self.run.clone();
        let Some(stream) = self.stream else {
            return Some(run);
        };
        let run = run.placed(|offset| stream.physical(offset))?;
        run.identities()
            .map(|identity| identity.offset)
            .chain([run.catalog_offset])
            .is_sorted()
            .then_some(run)
    }
}

impl LegacyEntityRun {
    /// The run with each offset replaced by its place.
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

/// The run that the catalog opener at `catalog_offset` closes, in the bytes
/// from `from`.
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

/// The identities before a catalog opener whose stream has no opening head: the
/// last suffix that strictly increases.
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

/// Six-byte productions that end at or before the catalog and do not start inside an earlier production.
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

/// First `4D` or `4E` footer body preceded by the terminal `FE`.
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

/// Parse a complete legacy relation type signature.
pub(crate) fn parse_relation_signature(source: &str) -> Option<LegacyRelationSignature> {
    let source = source.strip_suffix('\n').unwrap_or(source);
    let (clauses, result_type) = source.rsplit_once(") : ")?;
    let clauses = clauses.strip_prefix('(')?;
    let result_type = result_type.trim();
    if result_type.is_empty() {
        return None;
    }
    let mut inputs = Vec::new();
    let mut output = None;
    let mut names = std::collections::HashSet::new();
    if !clauses.trim().is_empty() {
        for clause in clauses.split(',') {
            let (parameter, role_type) = clause.split_once(':')?;
            let parameter = parameter.trim();
            let role_type = role_type.trim();
            let (output_role, value_type) = if let Some(value_type) = role_type.strip_prefix("#In")
            {
                (false, value_type.trim())
            } else {
                let value_type = role_type.strip_prefix("#Out")?;
                (true, value_type.trim())
            };
            if parameter.is_empty() || value_type.is_empty() || names.contains(parameter) {
                return None;
            }
            names.insert(parameter);
            let parameter = LegacyRelationParameter {
                parameter: parameter.to_owned(),
                value_type: value_type.to_owned(),
            };
            if output_role {
                if output.replace(parameter).is_some() {
                    return None;
                }
            } else {
                inputs.push(parameter);
            }
        }
    }
    let result = if result_type == "VoidType" {
        let output = output?;
        LegacyRelationResult::Void { output }
    } else if output.is_none() {
        LegacyRelationResult::Typed(result_type.to_owned())
    } else {
        return None;
    };
    Some(LegacyRelationSignature { inputs, result })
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
