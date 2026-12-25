// SPDX-License-Identifier: Apache-2.0
//! `RSe` storage navigation and stable governing types.

use cadmpeg_core::text::is_decimal_digits;
use std::collections::{btree_map, BTreeMap, HashMap};

use cadmpeg_container::compound::ledger::StreamLedger;
use cadmpeg_container::compound::{
    CompoundEntry, CompoundSnapshot, CompoundStreamEntry, CompoundStreamId,
};
use cadmpeg_container::compression::{inflate_zlib_exact, inflate_zstd_exact};
use cadmpeg_core::decode::{ArenaClass, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::{Identity, IdentityKey};
use cadmpeg_ir::unknown::part::outcome::PartOutcome;
use cadmpeg_ir::unknown::part::{Cause, Part};

use crate::container::streams::stream_part;
use crate::database::{
    parse_database, parse_registry, parse_revisions, DatabaseHeader, ExtensionFailure,
    RevisionTable, RseDatabase, RseSchema, SegmentRegistry,
};
use crate::kernel::{select_active_carrier, ActiveCarrierState};
use crate::layout::bulk_envelope as envelope;
use crate::records::{frame_bulk_records, parse_meta_tables, MetaTables, RseRecordTable};

/// A validated `V<n>` storage-band number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct StorageBand(u32);

impl StorageBand {
    fn parse(component: &str) -> Option<Self> {
        let (prefix, digits) = component.split_at_checked(1)?;
        if !prefix.eq_ignore_ascii_case("V") {
            return None;
        }
        if !is_decimal_digits(digits) {
            return None;
        }
        digits.parse().ok().map(Self)
    }

    pub(crate) const fn value(self) -> u32 {
        self.0
    }
}

/// Exact suffix shared by one `RSe` metadata and bulk stream.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct SegmentToken(IdentityKey);

/// Which of the two `RSe` streams a segment name introduces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SegmentPrefix {
    Metadata,
    Bulk,
}

impl SegmentToken {
    fn parse(name: &str) -> Option<(SegmentPrefix, Self)> {
        let (prefix, token) = name.split_at_checked(1)?;
        let prefix = match prefix.chars().next() {
            Some('M') => SegmentPrefix::Metadata,
            Some('B') => SegmentPrefix::Bulk,
            _ => return None,
        };
        if token.is_empty() || token.contains('#') || token.chars().any(char::is_whitespace) {
            return None;
        }
        let token = IdentityKey::try_new(token).ok()?;
        Some((prefix, Self(token)))
    }

    pub(crate) fn as_str(&self) -> &str {
        self.0.as_str()
    }

    /// This token as an identity key.
    pub(crate) fn key(&self) -> &IdentityKey {
        &self.0
    }
}

/// One exact M/B stream pair.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SegmentPair {
    pub(crate) token: SegmentToken,
    pub(crate) metadata: CompoundStreamId,
    pub(crate) bulk: CompoundStreamId,
}

/// The marker and version an `RSe` metadata stream declares in its first two
/// fields, as read.
///
/// [`read_meta_stream`] attempts the version-8 body grammar for every marker
/// and version pair. The declaration is kept whether the body parses or not,
/// because the dialect classifier reports what the file said.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct MetaStreamDeclaration {
    pub(crate) marker: String,
    pub(crate) version: u16,
}

impl MetaStreamDeclaration {
    /// The one marker this codec implements a segment metadata grammar for.
    pub(crate) const VERIFIED_MARKER: &'static str = "RSe Meta Stream Version 8";
    /// The one version word this codec implements a segment metadata grammar for.
    pub(crate) const VERIFIED_VERSION: u16 = 8;
    /// The versions whose header stores a `u32` value before each timestamp.
    pub(crate) const STAMPED_TIMESTAMP_VERSIONS: [u16; 2] = [5, 6];

    pub(crate) fn is_verified(&self) -> bool {
        self.marker == Self::VERIFIED_MARKER && self.version == Self::VERIFIED_VERSION
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SegmentKind {
    Drawing(crate::drawing::Family),
    PmBRep,
    MbBRep,
    PmDc,
    PmGraphics,
    PmApp,
    PmBrowser,
    PmResult,
    FbAttribute,
    AmDc,
    AmBRep,
    AmGraphics,
    AmApp,
    AmBrowser,
    AmRx,
    Notebook,
    DesignView,
    Unresolved,
    Unknown(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RegistryJoin {
    pub(crate) version_major: u8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DocumentKind {
    Part,
    Assembly,
    Mixed,
    Unknown,
}

impl DocumentKind {
    pub(crate) fn label(&self) -> &str {
        match self {
            Self::Part => "part",
            Self::Assembly => "assembly",
            Self::Mixed => "mixed_part_assembly",
            Self::Unknown => "unknown",
        }
    }
}

impl SegmentKind {
    fn classify(display_name: &str, type_name: Option<&str>) -> Self {
        if let Some(family) = type_name.and_then(crate::drawing::Family::from_type_name) {
            return Self::Drawing(family);
        }
        match type_name {
            Some("PmBrepSegmentType") => Self::PmBRep,
            Some("MbBrepSegmentType") => Self::MbBRep,
            Some("PmDcSegmentType") => Self::PmDc,
            Some("PmGRxSegmentType") => Self::PmGraphics,
            Some("PmAppSegmentType") => Self::PmApp,
            Some("PmBRxSegmentType" | "PmBrowserSegment") => Self::PmBrowser,
            Some("PmResultSegmentType") => Self::PmResult,
            Some("FBAttributeSegment") => Self::FbAttribute,
            Some("AmDcSegmentType") => Self::AmDc,
            Some("AmBREPSegmentType") => Self::AmBRep,
            Some("AmGRxSegmentType") => Self::AmGraphics,
            Some("AmAppSegmentType") => Self::AmApp,
            Some("AmBRxSegmentType") => Self::AmBrowser,
            Some("AmRxSegmentType") => Self::AmRx,
            Some("NotebookSegmentType") => Self::Notebook,
            Some("FWxDesignViewType" | "FWxDesignViewManagerType") => Self::DesignView,
            Some(type_name) => Self::Unknown(type_name.into()),
            None => Self::Unknown(display_name.into()),
        }
    }

    pub(crate) fn label(&self) -> &str {
        match self {
            Self::Drawing(family) => family.type_name(),
            Self::PmBRep => "pm_brep",
            Self::MbBRep => "mb_brep",
            Self::PmDc => "pm_dc",
            Self::PmGraphics => "pm_graphics",
            Self::PmApp => "pm_app",
            Self::PmBrowser => "pm_browser",
            Self::PmResult => "pm_result",
            Self::FbAttribute => "fb_attribute",
            Self::AmDc => "am_dc",
            Self::AmBRep => "am_brep",
            Self::AmGraphics => "am_graphics",
            Self::AmApp => "am_app",
            Self::AmBrowser => "am_browser",
            Self::AmRx => "am_rx",
            Self::Notebook => "notebook",
            Self::DesignView => "design_view",
            Self::Unresolved => "unresolved",
            Self::Unknown(name) => name,
        }
    }
}

#[derive(Debug)]
pub(crate) struct SegmentMeta<'a> {
    /// The marker and version the stream declared, kept verbatim: the grammar
    /// applied to the body is the version-8 one whatever this says.
    pub(crate) declared: MetaStreamDeclaration,
    pub(crate) header_values: [u16; 8],
    pub(crate) display_name: String,
    pub(crate) segment_id: [u8; 16],
    pub(crate) state_words: [u32; 3],
    pub(crate) created: String,
    pub(crate) modified: String,
    pub(crate) body_form: u8,
    pub(crate) body: View<'a>,
    pub(crate) tables: MetaTables<'a>,
}

#[derive(Debug)]
pub(crate) enum SegmentMetaState<'a> {
    /// The body parsed under the version-8 grammar. The declaration it carries
    /// is not always the verified pair: a foreign marker or version whose body
    /// obeys the grammar is read, and its declaration is what makes the
    /// document dialect-unverified.
    Parsed(Box<SegmentMeta<'a>>),
    /// The stream did not parse. `declared` carries the marker and version when
    /// they were read before the failure, and is `None` when the stream ended
    /// or failed inside those two fields — in which case the stream declares no
    /// dialect evidence at all.
    Malformed {
        declared: Option<MetaStreamDeclaration>,
        detail: String,
    },
}

impl SegmentMetaState<'_> {
    /// The marker and version this stream declared, where it declared them.
    ///
    /// [`Self::Parsed`] reports the declaration it was read from, not the
    /// verified pair: the version-8 grammar is attempted on every stream, so a
    /// parsed stream is not evidence that it declared version 8, and reporting
    /// the verified pair here would erase the unverified admission the
    /// declaration earns.
    pub(crate) fn declaration(&self) -> Option<MetaStreamDeclaration> {
        match self {
            Self::Parsed(meta) => Some(meta.declared.clone()),
            Self::Malformed { declared, .. } => declared.clone(),
        }
    }
}

#[derive(Debug)]
pub(crate) struct SegmentDescriptor<'a, B = SegmentBulk<'a>> {
    pub(crate) pair: SegmentPair,
    pub(crate) registry: Option<RegistryJoin>,
    pub(crate) kind: SegmentKind,
    pub(crate) identity_issues: Vec<String>,
    pub(crate) meta: SegmentMetaState<'a>,
    pub(crate) bulk: SegmentBulkState<B>,
}

impl<'a> SegmentDescriptor<'a> {
    /// The record table, when the bulk stream and its records are framed.
    pub(crate) fn record_table(&self) -> Option<&RseRecordTable<'a>> {
        match &self.bulk {
            SegmentBulkState::Framed(SegmentBulk {
                records: RecordFrameState::Framed(table),
                ..
            }) => Some(table),
            _ => None,
        }
    }

    /// The segment major version that the registry entry states.
    pub(crate) fn version_major(&self) -> Option<u8> {
        self.registry.map(|join| join.version_major)
    }

    /// The segment major version, when the record grammar covers this
    /// segment's records at it. The record framing removes the class-offset
    /// words of `PmDc` and `PmBRep` records only; other segments of the
    /// versions that store them keep their stored bytes and are not read.
    pub(crate) fn readable_version(&self) -> Option<u8> {
        self.version_major().filter(|&version| {
            crate::pmdc::record_version_supported(version)
                && (matches!(self.kind, SegmentKind::PmDc | SegmentKind::PmBRep)
                    || !crate::pmdc::class_offsets::stores_class_offsets(version))
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BulkForm(u16);

impl BulkForm {
    pub(crate) const fn value(self) -> u16 {
        self.0
    }

    const fn compression_method(self) -> u8 {
        self.0.to_le_bytes()[1]
    }
}

#[derive(Debug)]
pub(crate) struct SegmentBulk<'a> {
    pub(crate) prefix: [u8; 16],
    pub(crate) form: BulkForm,
    pub(crate) compressed: View<'a>,
    pub(crate) expanded: View<'a>,
    pub(crate) records: RecordFrameState<'a>,
}

#[derive(Debug)]
struct BulkEnvelope<'a> {
    prefix: [u8; 16],
    form: BulkForm,
    compressed: View<'a>,
    expanded: View<'a>,
}

#[derive(Debug)]
pub(crate) enum RecordFrameState<'a> {
    Framed(RseRecordTable<'a>),
    Unavailable(String),
}

#[derive(Debug)]
pub(crate) enum SegmentBulkState<B> {
    Framed(B),
    Malformed(String),
}

#[derive(Debug)]
pub(crate) enum ParsedState<T> {
    Absent,
    Parsed(T),
    Unavailable(String),
}

#[derive(Debug)]
pub(crate) enum DatabaseState {
    Parsed(RseDatabase),
    Unframed { schema: RseSchema, detail: String },
    Unreadable(String),
}

#[derive(Debug)]
pub(crate) struct DatabaseDescriptor {
    pub(crate) band: StorageBand,
    pub(crate) stream: CompoundStreamId,
    pub(crate) state: DatabaseState,
}

impl DatabaseDescriptor {
    pub(crate) fn declared_schema(&self) -> Option<RseSchema> {
        match &self.state {
            DatabaseState::Parsed(database) => Some(database.schema),
            DatabaseState::Unframed { schema, .. } => Some(*schema),
            DatabaseState::Unreadable(_) => None,
        }
    }

    pub(crate) fn issue_detail(&self) -> Option<String> {
        match &self.state {
            DatabaseState::Parsed(_) => None,
            DatabaseState::Unframed { schema, detail } => {
                Some(DatabaseHeader::unframed_detail(*schema, detail))
            }
            DatabaseState::Unreadable(detail) => Some(detail.clone()),
        }
    }
}

/// `RSe` paths established from the compound directory.
#[derive(Debug)]
pub(crate) struct RseInventory<'a> {
    pub(crate) databases: Vec<DatabaseDescriptor>,
    pub(crate) registry: ParsedState<SegmentRegistry>,
    pub(crate) revisions: ParsedState<RevisionTable>,
    pub(crate) segments: Vec<SegmentDescriptor<'a>>,
    /// The metadata streams without a bulk stream, by token.
    pub(crate) unpaired_metadata: Vec<(SegmentToken, CompoundStreamId)>,
    /// The bulk streams without a metadata stream, by token.
    pub(crate) unpaired_bulk: Vec<(SegmentToken, CompoundStreamId)>,
    pub(crate) active_carrier: ActiveCarrierState<'a>,
}

impl<'a> RseInventory<'a> {
    pub(crate) fn build(
        ctx: &DecodeContext<'a>,
        snapshot: &CompoundSnapshot<'a>,
        streams: &mut StreamLedger<'a>,
    ) -> Result<Self, CodecError> {
        let mut databases = Vec::new();
        let mut candidates = Vec::new();
        for entry in snapshot.entries() {
            let CompoundEntry::Stream(stream) = entry else {
                continue;
            };
            let path = stream.path();
            if let Some(band) = database_band(path) {
                databases.push((band, stream.id()));
                continue;
            }
            let Some((storage, name)) = segment_stream_child(path) else {
                continue;
            };
            let Some((prefix, token)) = SegmentToken::parse(name) else {
                continue;
            };
            candidates.push((storage, prefix, token, stream.id()));
        }
        databases.sort_by_key(|(left, _)| *left);
        let mut database_descriptors = Vec::new();
        for (band, stream_id) in databases {
            let state = match snapshot.stream_by_id(stream_id) {
                Some(stream) => {
                    let mut unread_schema = None;
                    let mut window: &[u8] = &[];
                    let parsed = streams.read(
                        ctx,
                        snapshot,
                        stream,
                        stream_part(stream, "rse-database"),
                        |view| {
                            window = view.window();
                            match parse_database(ctx, view.window())? {
                                DatabaseHeader::Supported(database) => Ok(database),
                                DatabaseHeader::Unframed {
                                    schema,
                                    cause,
                                    detail,
                                } => {
                                    let reason = DatabaseHeader::unframed_detail(schema, &detail);
                                    unread_schema = Some((schema, detail));
                                    Err(cause.error(reason))
                                }
                            }
                        },
                    )?;
                    match parsed {
                        Ok(database) => {
                            if let Some(failure) = &database.extension_failure {
                                streams.add([extension_give_up(stream, window, failure)]);
                            }
                            DatabaseState::Parsed(database)
                        }
                        Err(error) => match unread_schema {
                            Some((schema, detail)) => DatabaseState::Unframed { schema, detail },
                            None => DatabaseState::Unreadable(crate::issue_detail(error)?),
                        },
                    }
                }
                None => DatabaseState::Unreadable("RSe database stream handle is absent".into()),
            };
            database_descriptors.push(DatabaseDescriptor {
                band,
                stream: stream_id,
                state,
            });
        }
        let segment_bands = segment_bands(&database_descriptors);
        let SegmentStreams {
            metadata,
            bulk,
            repeated,
        } = SegmentStreams::admit(candidates, &segment_bands);
        for (token, kind, id) in repeated {
            if let Some(entry) = snapshot.stream_by_id(id) {
                let unread = (!ctx.container_only()).then(|| {
                    CodecError::malformed(format_args!(
                        "RSe segment {} repeats a stream of an earlier storage",
                        token.as_str()
                    ))
                });
                streams.inventory(snapshot, entry, stream_part(entry, kind), unread.as_ref())?;
            }
        }
        // The registry takes the grammar of the schema the `RSeDb` streams
        // declared, and the schema-31 grammar when they declared nothing or
        // disagreed. What the grammar cannot frame degrades here, which is a
        // structural outcome; the declarations decide the admission, not
        // whether the attempt is made. A database that holds the registry in
        // its band extension supplies it when the registry stream is absent.
        let schema = registry_schema(&database_descriptors);
        let registry = match snapshot.stream("RSeStorage/RSeSegInfo") {
            None => database_descriptors
                .iter()
                .find_map(|descriptor| match &descriptor.state {
                    DatabaseState::Parsed(database) => database
                        .extension
                        .as_ref()
                        .map(|extension| extension.registry.clone()),
                    DatabaseState::Unframed { .. } | DatabaseState::Unreadable(_) => None,
                })
                .map_or(ParsedState::Absent, ParsedState::Parsed),
            Some(stream) => match streams.read(
                ctx,
                snapshot,
                stream,
                stream_part(stream, "rse-table"),
                |view| parse_registry(ctx, view.window(), schema),
            )? {
                Ok(value) => ParsedState::Parsed(value),
                Err(error) => ParsedState::Unavailable(crate::issue_detail(error)?),
            },
        };
        let revision_stream = snapshot.stream("RSeStorage/RSeDbRevisionInfo").or_else(|| {
            segment_bands.iter().find_map(|band| {
                snapshot.stream(&format!("RSeStorage/V{}/RSeDbRevisionInfo", band.value()))
            })
        });
        let revisions = match revision_stream {
            None => ParsedState::Absent,
            Some(stream) => match streams.read(
                ctx,
                snapshot,
                stream,
                stream_part(stream, "rse-table"),
                |view| parse_revisions(view.window()),
            )? {
                Ok(value) => ParsedState::Parsed(value),
                Err(error) => ParsedState::Unavailable(crate::issue_detail(error)?),
            },
        };
        let mut pairs = Vec::new();
        for (token, (storage, metadata_id)) in &metadata {
            let Some((_, bulk_id)) = bulk
                .get(token)
                .filter(|(bulk_storage, _)| bulk_storage == storage)
            else {
                continue;
            };
            pairs.push(SegmentPair {
                token: token.clone(),
                metadata: *metadata_id,
                bulk: *bulk_id,
            });
        }
        let mut segments = pairs
            .into_iter()
            .map(
                |pair| -> Result<SegmentDescriptor<'a, BulkEnvelope<'a>>, CodecError> {
                    let mut declared = None;
                    let meta = snapshot
                        .stream_by_id(pair.metadata)
                        .ok_or_else(|| {
                            CodecError::Malformed("RSe metadata stream handle is absent".into())
                        })
                        .and_then(|entry| {
                            streams.read(ctx, snapshot, entry, stream_part(entry, "rse-metadata"), |view| {
                                read_meta_stream(ctx, view, &mut declared, Some(pair.token.as_str())).map_err(|error| {
                                    if declared.as_ref().is_some_and(|header| !header.is_verified())
                                        && matches!(error, CodecError::Malformed(_) | CodecError::Truncated { .. })
                                    {
                                        CodecError::NotImplemented(format!(
                                            "RSe metadata does not read under the version-8 grammar: {error}"
                                        ))
                                    } else {
                                        error
                                    }
                                })
                            })
                            .flatten()
                        });
                    let meta = match meta {
                        Ok(meta) => SegmentMetaState::Parsed(Box::new(meta)),
                        Err(error) => SegmentMetaState::Malformed {
                            declared,
                            detail: crate::issue_detail(error)?,
                        },
                    };
                    let bulk = snapshot
                        .stream_by_id(pair.bulk)
                        .ok_or_else(|| {
                            CodecError::Malformed("RSe bulk stream handle is absent".into())
                        })
                        .and_then(|entry| {
                            streams.read(ctx, snapshot, entry, stream_part(entry, "rse-bulk"), |view| {
                                parse_bulk_stream(ctx, view)
                            })
                            .flatten()
                        });
                    let bulk = match bulk {
                        Ok(bulk) => SegmentBulkState::Framed(bulk),
                        Err(error) => SegmentBulkState::Malformed(crate::issue_detail(error)?),
                    };
                    Ok(SegmentDescriptor {
                        pair,
                        registry: None,
                        kind: SegmentKind::Unresolved,
                        identity_issues: Vec::new(),
                        meta,
                        bulk,
                    })
                },
            )
            .collect::<Result<Vec<_>, _>>()?;
        if let ParsedState::Parsed(registry) = &registry {
            join_registry(&mut segments, registry);
        } else {
            for segment in &mut segments {
                if let SegmentMetaState::Parsed(meta) = &segment.meta {
                    segment.kind = SegmentKind::classify(&meta.display_name, None);
                } else {
                    segment.kind = SegmentKind::Unresolved;
                }
                segment
                    .identity_issues
                    .push("segment registry is unavailable".to_owned());
            }
        }
        let segments = frame_segment_records(ctx, segments, streams)?;
        let unpaired_metadata: Vec<_> = metadata
            .iter()
            .filter(|(token, (storage, _))| !has_partner(token, *storage, &bulk))
            .map(|(token, (_, stream))| (token.clone(), *stream))
            .collect();
        let unpaired_bulk: Vec<_> = bulk
            .iter()
            .filter(|(token, (storage, _))| !has_partner(token, *storage, &metadata))
            .map(|(token, (_, stream))| (token.clone(), *stream))
            .collect();
        for (unpaired, kind, missing) in [
            (&unpaired_metadata, "rse-metadata", "bulk"),
            (&unpaired_bulk, "rse-bulk", "metadata"),
        ] {
            for (token, id) in unpaired {
                if let Some(entry) = snapshot.stream_by_id(*id) {
                    let unread = (!ctx.container_only()).then(|| {
                        CodecError::malformed(format_args!(
                            "RSe segment {} has no {missing} stream",
                            token.as_str()
                        ))
                    });
                    streams.inventory(
                        snapshot,
                        entry,
                        stream_part(entry, kind),
                        unread.as_ref(),
                    )?;
                }
            }
        }
        let document_kind = document_kind_for_segments(&segments);
        let active_carrier = select_active_carrier(&segments, &document_kind);
        Ok(Self {
            databases: database_descriptors,
            registry,
            revisions,
            segments,
            unpaired_metadata,
            unpaired_bulk,
            active_carrier,
        })
    }

    pub(crate) fn document_kind(&self) -> DocumentKind {
        document_kind_for_segments(&self.segments)
    }

    /// The bands whose storage holds segment streams and the revision table.
    pub(crate) fn segment_bands(&self) -> Vec<StorageBand> {
        segment_bands(&self.databases)
    }

    /// The segment major version of each segment that joins one registry
    /// entry, by segment token.
    pub(crate) fn segment_majors(&self) -> HashMap<&str, u8> {
        self.segments
            .iter()
            .filter_map(|segment| {
                segment
                    .registry
                    .map(|join| (segment.pair.token.as_str(), join.version_major))
            })
            .collect()
    }
}

fn document_kind_for_segments(segments: &[SegmentDescriptor<'_>]) -> DocumentKind {
    let has_part = segments.iter().any(|segment| {
        matches!(
            segment.kind,
            SegmentKind::PmBRep
                | SegmentKind::PmDc
                | SegmentKind::PmGraphics
                | SegmentKind::PmApp
                | SegmentKind::PmBrowser
                | SegmentKind::PmResult
        )
    });
    let has_assembly = segments.iter().any(|segment| {
        matches!(
            segment.kind,
            SegmentKind::AmDc
                | SegmentKind::AmBRep
                | SegmentKind::AmGraphics
                | SegmentKind::AmApp
                | SegmentKind::AmBrowser
                | SegmentKind::AmRx
        )
    });
    match (has_part, has_assembly) {
        (true, false) => DocumentKind::Part,
        (false, true) => DocumentKind::Assembly,
        (true, true) => DocumentKind::Mixed,
        (false, false) => DocumentKind::Unknown,
    }
}

fn join_registry<B>(segments: &mut [SegmentDescriptor<'_, B>], registry: &SegmentRegistry) {
    for segment in segments {
        let SegmentMetaState::Parsed(meta) = &segment.meta else {
            segment
                .identity_issues
                .push("segment metadata is unavailable".to_owned());
            segment.kind = SegmentKind::Unresolved;
            continue;
        };
        let mut matches = registry
            .entries
            .iter()
            .filter(|entry| entry.segment_id == meta.segment_id);
        let first = matches.next();
        let second = matches.next();
        let Some(entry) = first.filter(|_| second.is_none()) else {
            let detail = if first.is_none() {
                "metadata segment id is absent from the registry"
            } else {
                "metadata segment id is duplicated in the registry"
            };
            segment.identity_issues.push(detail.to_owned());
            segment.kind = SegmentKind::classify(&meta.display_name, None);
            continue;
        };
        segment.registry = Some(RegistryJoin {
            version_major: entry.version.major,
        });
        segment.kind = SegmentKind::classify(&entry.display_name, Some(&entry.type_name));
        if entry.display_name != meta.display_name {
            segment.identity_issues.push(format!(
                "registry display name {:?} differs from metadata display name {:?}",
                entry.display_name, meta.display_name
            ));
        }
    }
}

fn parse_bulk_stream<'a>(
    ctx: &DecodeContext<'a>,
    source: View<'a>,
) -> Result<BulkEnvelope<'a>, CodecError> {
    let mut header = source;
    let prefix = crate::reader::array::<{ envelope::FORM - envelope::PREFIX }>(
        &mut header,
        "bulk envelope prefix",
    )?;
    let form = BulkForm(crate::reader::u16(&mut header, "bulk envelope form")?);
    if header.remaining() == 0 {
        return Err(CodecError::Malformed(
            "RSe bulk envelope has no compressed member".into(),
        ));
    }
    let compressed = source
        .child(source.start() + envelope::LEN, source.end())
        .ok_or_else(|| CodecError::Malformed("RSe bulk member range is invalid".into()))?;
    let expanded = expand_rse_body(ctx, compressed, form.compression_method())?;
    Ok(BulkEnvelope {
        prefix,
        form,
        compressed,
        expanded,
    })
}

/// Gives each record of a design segment the ordinal that a reference to it
/// selects, so that index `n` names ordinal `n - 1` in every version: the
/// stored position where the references count stored records (section 4), and
/// the block ordinal in later versions.
fn number_by_reference(table: &mut RseRecordTable<'_>, version: u8) -> Result<(), CodecError> {
    if !references_count_stored_records(version) {
        return Ok(());
    }
    for (position, record) in table.records.iter_mut().enumerate() {
        record.ordinal = u32::try_from(position)
            .map_err(|_| CodecError::malformed("PmDc stored-record position exceeds u32"))?;
    }
    Ok(())
}

/// Prepares the `PmDc` records of a segment major version with class-offset
/// words (section 12) for the record grammar.
///
/// A record of a type with a class-offset layout whose positions hold their own
/// offsets gets its payload without those words. Kernel carriers keep their
/// stored payload for the versioned carrier reader. Any other record moves to
/// [`RseRecordTable::unread`]: it keeps its stored bytes and its identity, and
/// no record grammar reads it.
fn remove_class_offsets<'a>(
    ctx: &DecodeContext<'a>,
    table: &mut RseRecordTable<'a>,
    version: u8,
) -> Result<(), CodecError> {
    if !crate::pmdc::class_offsets::stores_class_offsets(version) {
        return Ok(());
    }
    let records = std::mem::take(&mut table.records);
    for mut record in records {
        if record.type_id == crate::kernel::KERNEL_RECORD_TYPE_ID {
            table.records.push(record);
            continue;
        }
        match crate::pmdc::class_offsets::without_class_offsets(
            ctx,
            record.type_id,
            version,
            record.payload,
        )? {
            Some(derived) => {
                record.derive_payload(derived);
                table.records.push(record);
            }
            None => table.unread.push(record),
        }
    }
    Ok(())
}

fn frame_segment_records<'a>(
    ctx: &DecodeContext<'a>,
    segments: Vec<SegmentDescriptor<'a, BulkEnvelope<'a>>>,
    streams: &mut StreamLedger<'a>,
) -> Result<Vec<SegmentDescriptor<'a>>, CodecError> {
    segments
        .into_iter()
        .map(|segment| {
            let bulk = match segment.bulk {
                SegmentBulkState::Malformed(detail) => SegmentBulkState::Malformed(detail),
                SegmentBulkState::Framed(bulk) => {
                    let token = Some(segment.pair.token.as_str());
                    let records = match (&segment.meta, segment.registry) {
                        (SegmentMetaState::Parsed(meta), Some(registry)) => {
                            let tables = &meta.tables;
                            if tables.block_table.failure().is_some() || tables.type_table.failure().is_some() {
                                RecordFrameState::Unavailable(
                                    "malformed container: RSe record framing requires the admitted metadata block and type tables".into(),
                                )
                            } else {
                                match frame_bulk_records(bulk.expanded, tables, registry.version_major, token) {
                                    Ok((mut records, trailer)) => {
                                        streams.add([trailer]);
                                        if matches!(
                                            segment.kind,
                                            SegmentKind::PmDc | SegmentKind::PmBRep | SegmentKind::AmDc
                                        ) {
                                            number_by_reference(&mut records, registry.version_major)?;
                                        }
                                        if matches!(
                                            segment.kind,
                                            SegmentKind::PmDc | SegmentKind::PmBRep
                                        ) {
                                            remove_class_offsets(ctx, &mut records, registry.version_major)?;
                                        }
                                        RecordFrameState::Framed(records)
                                    },
                                    Err(error) => {
                                        let part = crate::records::bulk_part(
                                            "rse-bulk-records", token, bulk.expanded,
                                        )?;
                                        streams.add([PartOutcome::damaged(part, &error)]);
                                        RecordFrameState::Unavailable(crate::issue_detail(error)?)
                                    }
                                }
                            }
                        }
                        (SegmentMetaState::Parsed(_), None) => RecordFrameState::Unavailable(
                            "malformed container: RSe record framing requires the segment registry version".into()
                        ),
                        _ => RecordFrameState::Unavailable(
                            "malformed container: RSe record framing requires parsed segment metadata".into()
                        ),
                    };
                    SegmentBulkState::Framed(SegmentBulk {
                        prefix: bulk.prefix,
                        form: bulk.form,
                        compressed: bulk.compressed,
                        expanded: bulk.expanded,
                        records,
                    })
                }
            };
            Ok(SegmentDescriptor {
                pair: segment.pair,
                registry: segment.registry,
                kind: segment.kind,
                identity_issues: segment.identity_issues,
                meta: segment.meta,
                bulk,
            })
        })
        .collect()
}

/// Reads one `RSe` metadata stream, keeping its declaration through failure.
///
/// The marker and version are read first and then never lost: a body that
/// fails after them is [`SegmentMetaState::Malformed`] carrying the
/// declaration, and only a failure inside those two fields leaves the stream
/// with no declaration to report. Charging the dialect from the declaration a
/// failed parse actually read is what keeps the loss and the report from
/// disagreeing about the same bytes.
#[cfg(test)]
fn parse_meta_stream<'a>(
    ctx: &DecodeContext<'a>,
    source: View<'a>,
) -> Result<SegmentMetaState<'a>, CodecError> {
    let mut declared = None;
    match read_meta_stream(ctx, source, &mut declared, None) {
        Ok(meta) => Ok(SegmentMetaState::Parsed(Box::new(meta))),
        Err(error) if declared.is_some() => Ok(SegmentMetaState::Malformed {
            declared,
            detail: crate::issue_detail(error)?,
        }),
        Err(error) => Err(error),
    }
}

fn read_meta_stream<'a>(
    ctx: &DecodeContext<'a>,
    source: View<'a>,
    declared: &mut Option<MetaStreamDeclaration>,
    token: Option<&str>,
) -> Result<SegmentMeta<'a>, CodecError> {
    let mut cursor = MetaCursor::new(source);
    let header = read_meta_declaration(&mut cursor)?;
    *declared = Some(header.clone());
    parse_meta_stream_v8(ctx, source, cursor, header, token)
}

fn read_meta_declaration(cursor: &mut MetaCursor<'_>) -> Result<MetaStreamDeclaration, CodecError> {
    let marker = cursor.length_prefixed_utf8("marker")?;
    let version = cursor.u16("version")?;
    Ok(MetaStreamDeclaration { marker, version })
}

fn parse_meta_stream_v8<'a>(
    ctx: &DecodeContext<'a>,
    source: View<'a>,
    mut cursor: MetaCursor<'a>,
    declared: MetaStreamDeclaration,
    token: Option<&str>,
) -> Result<SegmentMeta<'a>, CodecError> {
    let header_values = cursor.u16_array("header values")?;
    let display_name = cursor.length_prefixed_utf16(ctx, "display name")?;
    let mut segment_id = [0; 16];
    segment_id.copy_from_slice(cursor.take(16, "segment id")?);
    let state_words = cursor.u32_array("state words")?;
    // A version-5 or version-6 header stores a `u32` value before each
    // timestamp string. The values have no native field; the reader frames
    // them and goes on.
    let stamped = MetaStreamDeclaration::STAMPED_TIMESTAMP_VERSIONS.contains(&declared.version);
    if stamped {
        cursor.u32("creation timestamp value")?;
    }
    let created = cursor.length_prefixed_utf8("creation timestamp")?;
    if stamped {
        cursor.u32("modification timestamp value")?;
    }
    let modified = cursor.length_prefixed_utf8("modification timestamp")?;
    let body_form = cursor.u8("body form")?;
    if cursor.remaining() == 0 {
        return Err(CodecError::Malformed(
            "RSe metadata stream has no compressed body".into(),
        ));
    }
    let compressed = source
        .child(cursor.position(), source.end())
        .ok_or_else(|| CodecError::Malformed("RSe metadata body range is invalid".into()))?;
    let body = expand_rse_body(ctx, compressed, body_form)?;
    let mut tables = parse_meta_tables(body, token)?;
    if header_values[5] & 0xff == 10 && tables.references[0].count.is_none() {
        let section = &tables.sections[6];
        if let Ok(entries) = crate::records::long_references::read(ctx, section, 10) {
            tables.long_references = entries;
            tables.references[0].outcome =
                crate::records::long_references::admitted(token, section)?;
        }
    }
    Ok(SegmentMeta {
        declared,
        header_values,
        display_name,
        segment_id,
        state_words,
        created,
        modified,
        body_form,
        body,
        tables,
    })
}

fn expand_rse_body<'a>(
    ctx: &DecodeContext<'a>,
    source: View<'a>,
    method: u8,
) -> Result<View<'a>, CodecError> {
    match method {
        1 => inflate_zlib_exact(ctx, source),
        2 => inflate_zstd_exact(ctx, source),
        _ => Err(CodecError::malformed(format_args!(
            "unsupported RSe compression method {method}"
        ))),
    }
}

pub(crate) fn fuzz_meta_stream(ctx: &DecodeContext<'_>, source: View<'_>) {
    let _probe = read_meta_stream(ctx, source, &mut None, None);
}

pub(crate) fn fuzz_bulk_stream(ctx: &DecodeContext<'_>, source: View<'_>) {
    let _probe = parse_bulk_stream(ctx, source);
}

struct MetaCursor<'a> {
    source: View<'a>,
}

impl<'a> MetaCursor<'a> {
    const fn new(source: View<'a>) -> Self {
        Self { source }
    }

    fn remaining(&self) -> usize {
        self.source.remaining()
    }

    fn position(&self) -> usize {
        self.source.position()
    }

    fn take(&mut self, len: usize, what: &'static str) -> Result<&'a [u8], CodecError> {
        crate::reader::take(&mut self.source, len, what)
    }

    fn u8(&mut self, what: &'static str) -> Result<u8, CodecError> {
        crate::reader::u8(&mut self.source, what)
    }

    fn u16(&mut self, what: &'static str) -> Result<u16, CodecError> {
        crate::reader::u16(&mut self.source, what)
    }

    fn u32(&mut self, what: &'static str) -> Result<u32, CodecError> {
        crate::reader::u32(&mut self.source, what)
    }

    fn u32_array<const N: usize>(&mut self, what: &'static str) -> Result<[u32; N], CodecError> {
        crate::reader::u32_array(&mut self.source, what)
    }

    fn u16_array<const N: usize>(&mut self, what: &'static str) -> Result<[u16; N], CodecError> {
        crate::reader::u16_array(&mut self.source, what)
    }

    fn length(&mut self, what: &'static str, width: usize) -> Result<usize, CodecError> {
        let count = usize::try_from(self.u32(what)?)
            .map_err(|_| CodecError::malformed(format_args!("RSe metadata {what} is too large")))?;
        count.checked_mul(width).ok_or_else(|| {
            CodecError::malformed(format_args!("RSe metadata {what} length overflows"))
        })
    }

    fn length_prefixed_utf8(&mut self, what: &'static str) -> Result<String, CodecError> {
        let len = self.length(what, 1)?;
        if len > 256 {
            return Err(CodecError::malformed(format_args!(
                "RSe metadata {what} exceeds 256 bytes"
            )));
        }
        let bytes = self.take(len, what)?;
        let text = std::str::from_utf8(bytes)
            .map_err(|_| CodecError::malformed(format_args!("RSe metadata {what} is not UTF-8")))?;
        Ok(text.to_owned())
    }

    fn length_prefixed_utf16(
        &mut self,
        ctx: &DecodeContext<'_>,
        what: &'static str,
    ) -> Result<String, CodecError> {
        let len = self.length(what, 2)?;
        if len > 8_192 {
            return Err(CodecError::malformed(format_args!(
                "RSe metadata {what} exceeds 4096 UTF-16 units"
            )));
        }
        crate::reader::utf16_text(
            ctx,
            &mut self.source,
            len / 2,
            what,
            "retain RSe metadata UTF-16 field",
        )
    }
}

/// The schema whose registry grammar applies: the grammar of the one schema
/// every `RSeDb` stream declared ([`RseSchema::grammar`]), otherwise schema 31.
fn registry_schema(databases: &[DatabaseDescriptor]) -> RseSchema {
    let mut declared = databases
        .iter()
        .filter_map(DatabaseDescriptor::declared_schema);
    let Some(first) = declared.next() else {
        return RseSchema::SCHEMA_31;
    };
    if declared.all(|schema| schema == first) {
        first.grammar()
    } else {
        RseSchema::SCHEMA_31
    }
}

/// The give-up of a band extension that did not frame, over the extension
/// bytes of the `RSeDb` stream `entry`.
fn extension_give_up<'a>(
    entry: &CompoundStreamEntry,
    window: &'a [u8],
    failure: &ExtensionFailure,
) -> PartOutcome<'a> {
    let bytes = window.get(failure.offset..).unwrap_or_default();
    let part = Part::at(
        "inventor",
        "rse-database-extension",
        cadmpeg_core::decode::u64_from_index(failure.offset),
        bytes,
        [ArenaClass::Model, ArenaClass::Design],
    )
    .in_stream(cadmpeg_ir::stream_name!("inventor:").with_suffix(entry.path()));
    PartOutcome::refused(
        part,
        Cause::Unreadable,
        &CodecError::malformed(format_args!(
            "RSe database band extension does not frame: {}",
            failure.detail
        )),
    )
}

/// A stream at a segment stream position: its storage, its name prefix and
/// token, and its stream.
type SegmentCandidate = (
    SegmentStorage,
    SegmentPrefix,
    SegmentToken,
    CompoundStreamId,
);

/// The segment streams of a container, by token.
#[derive(Debug, Default)]
struct SegmentStreams {
    metadata: BTreeMap<SegmentToken, (SegmentStorage, CompoundStreamId)>,
    bulk: BTreeMap<SegmentToken, (SegmentStorage, CompoundStreamId)>,
    /// The streams whose token a stream of the same kind in an earlier
    /// storage holds, with their part kind.
    repeated: Vec<(SegmentToken, &'static str, CompoundStreamId)>,
}

impl SegmentStreams {
    /// Sorts the `(storage, prefix, token, stream)` candidates in container
    /// order. A band storage holds segment streams only when it is one of
    /// `segment_bands`, and another stream in a band storage is not a segment
    /// stream. The first stream of a token and kind is the segment stream; a
    /// later stream of the same token and kind is repeated.
    fn admit(
        candidates: impl IntoIterator<Item = SegmentCandidate>,
        segment_bands: &[StorageBand],
    ) -> Self {
        let mut admitted = Self::default();
        for (storage, prefix, token, id) in candidates {
            if !storage.holds_segments(segment_bands) {
                continue;
            }
            let (streams, kind) = match prefix {
                SegmentPrefix::Metadata => (&mut admitted.metadata, "rse-metadata"),
                SegmentPrefix::Bulk => (&mut admitted.bulk, "rse-bulk"),
            };
            match streams.entry(token) {
                btree_map::Entry::Occupied(earlier) => {
                    admitted.repeated.push((earlier.key().clone(), kind, id));
                }
                btree_map::Entry::Vacant(first) => {
                    first.insert((storage, id));
                }
            }
        }
        admitted
    }
}

/// Whether `other` holds a stream with `token` in `storage`.
fn has_partner(
    token: &SegmentToken,
    storage: SegmentStorage,
    other: &BTreeMap<SegmentToken, (SegmentStorage, CompoundStreamId)>,
) -> bool {
    other
        .get(token)
        .is_some_and(|(other_storage, _)| *other_storage == storage)
}

/// The storage that holds a segment stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SegmentStorage {
    /// `RSeStorage` itself.
    Root,
    /// An `RSeStorage/V<n>` band storage.
    Band(StorageBand),
}

impl SegmentStorage {
    /// Whether this storage holds segment streams: `RSeStorage` always, and a
    /// band storage only when it is one of `segment_bands`.
    pub(crate) fn holds_segments(self, segment_bands: &[StorageBand]) -> bool {
        match self {
            Self::Root => true,
            Self::Band(band) => segment_bands.contains(&band),
        }
    }
}

/// The bands whose `RSeDb` stream declares a schema that keeps the segment
/// streams and the revision table in the band storage.
pub(crate) fn segment_bands(databases: &[DatabaseDescriptor]) -> Vec<StorageBand> {
    databases
        .iter()
        .filter(|descriptor| {
            descriptor
                .declared_schema()
                .is_some_and(RseSchema::keeps_segments_in_band)
        })
        .map(|descriptor| descriptor.band)
        .collect()
}

/// The storage and child name of a stream at a segment stream position: a
/// direct child of `RSeStorage`, or a child of an `RSeStorage/V<n>` band
/// storage.
pub(crate) fn segment_stream_child(path: &str) -> Option<(SegmentStorage, &str)> {
    if let Some(name) = direct_rse_child(path) {
        return Some((SegmentStorage::Root, name));
    }
    let (parent, name) = path.rsplit_once('/')?;
    Some((SegmentStorage::Band(band_storage(parent)?), name))
}

/// The band of an `RSeStorage/V<n>` storage path.
pub(crate) fn band_storage(path: &str) -> Option<StorageBand> {
    direct_rse_child(path).and_then(StorageBand::parse)
}

pub(crate) fn direct_rse_child(path: &str) -> Option<&str> {
    let mut components = path.split('/');
    let storage = components.next()?;
    let child = components.next()?;
    (storage.eq_ignore_ascii_case("RSeStorage") && components.next().is_none()).then_some(child)
}

pub(crate) fn database_band(path: &str) -> Option<StorageBand> {
    let mut components = path.split('/');
    let storage = components.next()?;
    let band = components.next()?;
    let name = components.next()?;
    (storage.eq_ignore_ascii_case("RSeStorage")
        && name.eq_ignore_ascii_case("RSeDb")
        && components.next().is_none())
    .then(|| StorageBand::parse(band))
    .flatten()
}

/// The last segment major version whose record references count stored
/// records.
const LAST_STORED_POSITION_REFERENCE_MAJOR: u8 = 15;

/// Whether one-based record references of a segment count the stored records
/// of the segment.
///
/// `version_major` is the major version of the segment's registry entry. Section
/// 4 of `docs/formats/inventor.md` gives the rule: through segment major
/// version 15, index `n` selects the `n`-th stored record in block order; from
/// segment major version 16, index `n` selects block ordinal `n - 1`. The two
/// rules select the same record when every block of the segment is stored.
pub(crate) const fn references_count_stored_records(version_major: u8) -> bool {
    version_major <= LAST_STORED_POSITION_REFERENCE_MAJOR
}

/// The record ordinals that one-based same-segment record references select.
///
/// A segment whose references count stored records keeps its stored-record
/// ordinals in block order. A block that its descriptor does not mark as
/// stored takes no position.
#[derive(Debug, Default)]
pub(crate) struct RecordReferenceTargets {
    /// The stored-record ordinals, in block order, of each segment whose
    /// references count stored records. A reference of a segment absent from
    /// this map selects block ordinal `n - 1`.
    counted: HashMap<String, Vec<u32>>,
}

impl RecordReferenceTargets {
    /// The targets of the segments in `majors`, keyed by segment token with
    /// their segment major versions, from the `(segment_token, block_ordinal)`
    /// pairs of the stored records, in any order.
    ///
    /// A segment whose major version counts stored records resolves its
    /// references by stored-record position, and a segment of that kind with
    /// no stored record has no target. A segment of a later major version, or
    /// a segment absent from `majors`, resolves index `n` to block ordinal
    /// `n - 1`.
    pub(crate) fn from_records<'a>(
        records: impl IntoIterator<Item = (&'a str, u32)>,
        majors: &HashMap<&'a str, u8>,
    ) -> Self {
        let mut by_segment = BTreeMap::<&str, Vec<u32>>::new();
        for (token, ordinal) in records {
            by_segment.entry(token).or_default().push(ordinal);
        }
        let mut targets = Self::default();
        for (token, major) in majors {
            targets.add_segment(
                token,
                *major,
                by_segment.get(token).into_iter().flatten().copied(),
            );
        }
        targets
    }

    /// Adds the stored-record ordinals of a segment of major version
    /// `version_major` when its references count stored records.
    pub(crate) fn add_segment(
        &mut self,
        token: &str,
        version_major: u8,
        ordinals: impl IntoIterator<Item = u32>,
    ) {
        if references_count_stored_records(version_major) {
            self.count_segment(token, ordinals);
        }
    }

    /// Resolves the references of segment `token` by stored-record position
    /// among `ordinals`, in any order.
    pub(crate) fn count_segment(&mut self, token: &str, ordinals: impl IntoIterator<Item = u32>) {
        let mut segment = ordinals.into_iter().collect::<Vec<_>>();
        segment.sort_unstable();
        segment.dedup();
        self.counted.insert(token.to_owned(), segment);
    }

    /// The block ordinal that the one-based record reference `reference`
    /// selects in segment `token`.
    ///
    /// Bit 31 is a reference qualifier and does not change the index
    /// arithmetic. A zero index is null. A position past the last stored record
    /// selects nothing.
    pub(crate) fn resolve(&self, token: &str, reference: u32) -> Option<u32> {
        let position = (reference & 0x7fff_ffff).checked_sub(1)?;
        match self.counted.get(token) {
            Some(ordinals) => ordinals.get(usize::try_from(position).ok()?).copied(),
            None => Some(position),
        }
    }
}

/// A part of `kind` holding content of the class `holds`, whose `bytes`
/// start at `offset` in the expanded bulk stream of the segment `token`, and
/// whose stub links to the `RSe` record `ordinal` of that segment.
pub(crate) fn bulk_record_part<'b>(
    kind: &'static str,
    (token, ordinal): (&IdentityKey, u32),
    offset: u64,
    bytes: &'b [u8],
    holds: ArenaClass,
) -> Part<'b> {
    let stream =
        cadmpeg_ir::stream_name!("RSeStorage/B").with_suffix(format_args!("{token}:expanded"));
    let record = Identity::compose(
        &cadmpeg_ir::identity_namespace!("inventor", "rse", "record"),
        token.clone().dash(ordinal),
    );
    Part::at("inventor", kind, offset, bytes, [holds])
        .in_stream(stream)
        .contained_in(record)
}

#[cfg(test)]
mod tests {
    use cadmpeg_test_support::bytes::push_lp;
    mod compression;
    mod references;
    mod storage;

    use std::io::Write as _;

    use cadmpeg_test_support::bytes::push_lp_utf16;

    use cadmpeg_container::compound::ledger::StreamLedger;
    use cadmpeg_container::compound::CompoundSnapshot;
    use cadmpeg_core::decode::{DecodeArena, DecodePolicy};
    use flate2::write::ZlibEncoder;
    use flate2::Compression;

    use super::{
        parse_bulk_stream, parse_meta_stream, segment_stream_child, MetaCursor,
        MetaStreamDeclaration, RseInventory, SegmentKind, SegmentMeta, SegmentMetaState,
        SegmentToken,
    };
    use cadmpeg_core::decode::DecodeContext;
    use cadmpeg_core::CodecError;

    #[test]
    fn class_offset_profile_carriers_reach_their_own_reader() {
        let payload = vec![0x35; 48];
        for major in [10, 11, 12, 13] {
            let records = [
                (crate::kernel::KERNEL_RECORD_TYPE_ID, payload.clone()),
                ([0x39; 16], vec![0x27; 24]),
            ];
            let bytes =
                crate::test_support::test_fixtures::primary_envelope_fixture_with_design_version(
                    &crate::test_support::test_fixtures::acis_sphere_kernel_stream(21_800),
                    &records,
                    major,
                );
            let arena = DecodeArena::new();
            let (ctx, root) =
                DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
                    .expect("fixture context");
            let snapshot = CompoundSnapshot::new(&ctx, root).expect("compound fixture");
            let inventory = RseInventory::build(&ctx, &snapshot, &mut StreamLedger::default())
                .expect("RSe fixture");
            let segment = inventory
                .segments
                .iter()
                .find(|segment| segment.kind == SegmentKind::PmDc)
                .expect("design segment");
            let super::SegmentBulkState::Framed(bulk) = &segment.bulk else {
                panic!("framed bulk")
            };
            let super::RecordFrameState::Framed(table) = &bulk.records else {
                panic!("framed records")
            };
            assert_eq!(table.records.len(), 1);
            assert_eq!(table.records[0].ordinal, 0);
            assert_eq!(table.records[0].payload.window(), payload);
            assert_eq!(table.unread.len(), 1);
            assert_eq!(table.unread[0].ordinal, 1);
        }
    }

    #[test]
    fn a_design_record_after_an_unstored_block_takes_the_ordinal_its_references_select() {
        let bytes =
            crate::test_support::test_fixtures::primary_envelope_fixture_with_design_version(
                &crate::test_support::test_fixtures::acis_sphere_kernel_stream(21_800),
                &[([0x38; 16], vec![0x26; 24]), ([0x39; 16], vec![0x27; 24])],
                15,
            );
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
            .expect("fixture context");
        let snapshot = CompoundSnapshot::new(&ctx, root).expect("compound fixture");
        let mut inventory = RseInventory::build(&ctx, &snapshot, &mut StreamLedger::default())
            .expect("RSe fixture");
        let table = inventory
            .segments
            .iter_mut()
            .filter(|segment| segment.kind == SegmentKind::PmDc)
            .find_map(|segment| match &mut segment.bulk {
                super::SegmentBulkState::Framed(super::SegmentBulk {
                    records: super::RecordFrameState::Framed(table),
                    ..
                }) => Some(table),
                _ => None,
            })
            .expect("design records");
        for (version, second) in [(16, 2), (15, 1)] {
            // Block 1 is not stored.
            table.records[1].ordinal = 2;
            super::number_by_reference(table, version).expect("few records");
            assert_eq!(table.records[1].ordinal, second);
        }
    }

    #[test]
    fn class_offset_brep_kernel_links_reach_their_own_reader() {
        const KERNEL_LINK: [u8; 16] = [
            0x21, 0x75, 0x0f, 0xcc, 0xd1, 0x11, 0x27, 0x80, 0xe3, 0x86, 0x19, 0x96, 0x22, 0x59,
            0x01, 0x7a,
        ];
        // A kernel-entity link of 23 bytes, and the same record with its
        // class-offset word at offset 6.
        let mut plain = Vec::new();
        plain.extend_from_slice(&1u32.to_le_bytes());
        plain.extend_from_slice(&2u16.to_le_bytes());
        plain.extend_from_slice(&3u32.to_le_bytes());
        plain.push(0);
        plain.extend_from_slice(&0x8000_0001u32.to_le_bytes());
        plain.extend_from_slice(&4u32.to_le_bytes());
        plain.extend_from_slice(&24u32.to_le_bytes());
        let mut marked = Vec::new();
        marked.extend_from_slice(&plain[..6]);
        marked.extend_from_slice(&6u32.to_le_bytes());
        marked.extend_from_slice(&plain[6..]);
        for major in [10, 11, 12, 13] {
            let bytes =
                crate::test_support::test_fixtures::primary_envelope_fixture_with_brep_records(
                    &crate::test_support::test_fixtures::acis_sphere_kernel_stream(21_800),
                    &[([0x39; 16], vec![0x27; 24])],
                    vec![(KERNEL_LINK, marked.clone())],
                    major,
                );
            let arena = DecodeArena::new();
            let (ctx, root) =
                DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
                    .expect("fixture context");
            let snapshot = CompoundSnapshot::new(&ctx, root).expect("compound fixture");
            let inventory = RseInventory::build(&ctx, &snapshot, &mut StreamLedger::default())
                .expect("RSe fixture");
            let segment = inventory
                .segments
                .iter()
                .find(|segment| segment.kind == SegmentKind::PmBRep)
                .expect("B-rep segment");
            let super::SegmentBulkState::Framed(bulk) = &segment.bulk else {
                panic!("framed bulk")
            };
            let super::RecordFrameState::Framed(table) = &bulk.records else {
                panic!("framed records")
            };
            // The carrier keeps its stored bytes; the kernel-entity link
            // reads through its derived payload.
            assert_eq!(table.records.len(), 2, "major {major}");
            assert_eq!(
                table.records[0].type_id,
                crate::kernel::KERNEL_RECORD_TYPE_ID,
                "major {major}"
            );
            assert_eq!(table.records[1].payload.window(), plain.as_slice());
            assert_eq!(table.records[1].stored().window(), marked.as_slice());
            assert!(table.unread.is_empty(), "major {major}");
        }
    }

    #[test]
    fn database_issue_detail_reports_unframed_and_unreadable_streams() {
        let bytes =
            crate::test_support::test_fixtures::primary_envelope_fixture_with_broken_database();
        let arena = DecodeArena::new();
        let (setup_ctx, root) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
                .expect("database fixture context");
        let snapshot = CompoundSnapshot::new(&setup_ctx, root).expect("compound fixture");
        let mut inventory =
            RseInventory::build(&setup_ctx, &snapshot, &mut StreamLedger::default())
                .expect("RSe fixture");
        let descriptor = &mut inventory.databases[0];
        assert!(descriptor.issue_detail().is_some(), "unframed issue");
        descriptor.state = super::DatabaseState::Unreadable("bad".into());
        assert_eq!(descriptor.issue_detail(), Some("bad".into()));
    }

    #[test]
    fn drawing_family_requires_the_registry_type() {
        assert_eq!(
            SegmentKind::classify("arbitrary", Some("DlDocDcSegmentType")),
            SegmentKind::Drawing(crate::drawing::Family::Document)
        );
        assert_eq!(
            SegmentKind::classify("DlDocDcSegmentType", None),
            SegmentKind::Unknown("DlDocDcSegmentType".into())
        );
    }

    #[test]
    fn rse_unknown_segment_kind_keeps_its_name() {
        assert_eq!(SegmentKind::classify("abc", None).label(), "abc");
    }

    #[test]
    fn segment_token_parses_a_metadata_name() {
        let (_, token) = SegmentToken::parse("Mseg").expect("valid metadata name");
        assert_eq!(token.as_str(), "seg");
    }

    #[test]
    fn invalid_segment_token_is_skipped() {
        assert!(SegmentToken::parse("M#").is_none());
    }

    #[test]
    fn metadata_utf8_field_decodes() {
        let mut bytes = Vec::new();
        push_lp(&mut bytes, "é".as_bytes());
        let arena = DecodeArena::new();
        let (_, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
            .expect("metadata field fits service policy");
        assert_eq!(
            MetaCursor::new(root)
                .length_prefixed_utf8("marker")
                .expect("valid UTF-8 field"),
            "é"
        );
    }

    #[test]
    fn metadata_utf16_field_decodes() {
        let mut bytes = Vec::new();
        push_lp_utf16(&mut bytes, "€");
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
            .expect("metadata field fits service policy");
        assert_eq!(
            MetaCursor::new(root)
                .length_prefixed_utf16(&ctx, "display name")
                .expect("valid UTF-16 field"),
            "€"
        );
    }

    /// Runs `check` on the metadata that the stream `bytes` parses to.
    #[track_caller]
    fn with_parsed_meta(bytes: &[u8], check: impl FnOnce(&SegmentMeta<'_>)) {
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::default())
            .expect("synthetic metadata stream fits policy");
        let SegmentMetaState::Parsed(meta) =
            parse_meta_stream(&ctx, root).expect("synthetic metadata stream parses")
        else {
            panic!("parsed metadata state")
        };
        check(&meta);
    }

    #[test]
    fn meta_stream_v8_frames_header_and_exact_zlib_body() {
        with_parsed_meta(&meta_fixture(false), |meta| {
            assert_eq!(meta.declared.version, 8);
            assert_eq!(meta.header_values, [1, 0, 2, 0, 3, 0, 4, 0]);
            assert_eq!(meta.display_name, "PmBRepSegment");
            assert_eq!(meta.segment_id, [0x5a; 16]);
            assert_eq!(meta.state_words, [5, 6, 7]);
            assert_eq!(meta.tables.blocks.len(), 2);
            assert_eq!(meta.tables.types.len(), 1);
        });
    }

    #[test]
    fn meta_stream_v5_frames_a_value_before_each_timestamp() {
        with_parsed_meta(&meta_v5_fixture(), |meta| {
            assert_eq!(meta.declared.version, 5);
            assert_eq!(meta.state_words, [5, 6, 7]);
            assert_eq!(meta.created, "created");
            assert_eq!(meta.modified, "modified");
            assert_eq!(meta.tables.blocks.len(), 2);
        });
    }

    #[test]
    fn meta_stream_v6_frames_a_value_before_each_timestamp() {
        with_parsed_meta(&meta_v6_fixture(), |meta| {
            assert_eq!(meta.declared.version, 6);
            assert_eq!(meta.state_words, [5, 6, 7]);
            assert_eq!(meta.created, "created");
            assert_eq!(meta.modified, "modified");
            assert_eq!(meta.tables.blocks.len(), 2);
        });
    }

    #[test]
    fn segment_streams_are_rse_or_band_storage_children() {
        assert_eq!(
            segment_stream_child("RSeStorage/Mseg"),
            Some((super::SegmentStorage::Root, "Mseg"))
        );
        assert_eq!(
            segment_stream_child("RSeStorage/V1/Bseg"),
            Some((super::SegmentStorage::Band(super::StorageBand(1)), "Bseg"))
        );
        assert_eq!(segment_stream_child("RSeStorage/Templates/Mseg"), None);
        assert_eq!(
            segment_stream_child("RSeStorage/V1/RSeEmbeddings/Mseg"),
            None
        );
        assert_eq!(segment_stream_child("Other/V1/Mseg"), None);
    }

    #[test]
    fn a_complete_type_section_beyond_the_entry_cap_leaves_the_other_sections() {
        use crate::records::{MetaSectionNumber, MAX_METADATA_SECTION_ENTRIES};
        use cadmpeg_ir::unknown::part::Cause;
        let count = MAX_METADATA_SECTION_ENTRIES + 1;
        let body = crate::records::synthetic_meta_table_body_with_types(count);
        let bytes = meta_fixture_with_body(false, &body);
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("metadata fits the session");
        let mut declaration = None;
        let meta = super::read_meta_stream(&ctx, root, &mut declaration, Some("seg"))
            .expect("the verified frame and its sibling sections read");
        assert!(meta.declared.is_verified());
        assert_eq!(meta.tables.blocks.len(), 2);
        assert_eq!(meta.tables.sections[3].discriminator, count);
        assert_eq!(meta.tables.sections[10].number, MetaSectionNumber::Eleven);
        assert!(meta.tables.types.is_empty());
        let loss = meta
            .tables
            .type_table
            .give_up(&ctx, true)
            .expect("reserve the section report")
            .expect("the type section has a give-up")
            .loss();
        assert_eq!(loss.code, Cause::Undecoded.kind());
        assert!(loss.message.contains("section 4 count"), "{loss:?}");
        assert!(
            loss.message.contains("RSeStorage/Mseg:expanded"),
            "{loss:?}"
        );
    }

    #[test]
    fn meta_stream_v8_rejects_a_zlib_suffix() {
        let bytes = meta_fixture(true);
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic metadata stream fits policy");
        let state = parse_meta_stream(&ctx, root).expect("the declaration reads before the body");
        let SegmentMetaState::Malformed { declared, detail } = state else {
            panic!("a zlib suffix fails after the declaration")
        };
        assert_eq!(
            declared,
            Some(MetaStreamDeclaration {
                marker: MetaStreamDeclaration::VERIFIED_MARKER.into(),
                version: MetaStreamDeclaration::VERIFIED_VERSION,
            }),
            "a body failure keeps the declaration the stream did read"
        );
        assert!(!detail.is_empty());
    }

    #[test]
    fn bulk_stream_frames_prefix_form_and_exact_zlib_member() {
        let bytes = bulk_fixture(false);
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic bulk stream fits policy");
        assert_eq!(&bytes[..16], &[0x3c; 16]);
        assert_eq!(
            u16::from_le_bytes(bytes[16..18].try_into().expect("planted form")),
            0x0104
        );
        assert!(bytes.len() > 18);
        let bulk = parse_bulk_stream(&ctx, root).expect("synthetic bulk stream parses");
        assert_eq!(bulk.prefix.len(), 16);
        assert_eq!(bulk.prefix, [0x3c; 16]);
        assert_eq!(bulk.form.value(), 0x0104);
        assert_eq!(bulk.expanded.window(), b"framed bulk records");
    }

    #[test]
    fn a_truncated_bulk_envelope_is_located_and_names_its_field() {
        for (len, expected) in [
            (10, "Truncated bulk envelope prefix at offset 0"),
            (17, "Truncated bulk envelope form at offset 16"),
        ] {
            let bytes = vec![0x3c; len];
            let arena = DecodeArena::new();
            let text =
                match DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default()) {
                    Ok((ctx, root)) => match parse_bulk_stream(&ctx, root) {
                        Ok(envelope) => format!("the read succeeded with {envelope:?}"),
                        Err(CodecError::Truncated {
                            location,
                            operation,
                        }) => format!("Truncated {operation} at offset {}", location.offset),
                        Err(error) => error.to_string(),
                    },
                    Err(error) => error.to_string(),
                };
            assert_eq!(text, expected);
        }
    }

    #[test]
    fn bulk_stream_rejects_a_suffix_after_the_exact_zlib_member() {
        let bytes = bulk_fixture(true);
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic bulk stream fits policy");
        assert!(parse_bulk_stream(&ctx, root).is_err());
    }

    fn meta_v5_fixture() -> Vec<u8> {
        stamped_meta_fixture(5, b"RSe Meta Stream Version 5")
    }

    fn meta_v6_fixture() -> Vec<u8> {
        stamped_meta_fixture(6, b"RSe Meta Stream Version 6")
    }

    fn stamped_meta_fixture(version: u16, marker: &[u8]) -> Vec<u8> {
        let mut bytes = Vec::new();
        push_lp(&mut bytes, marker);
        bytes.extend_from_slice(&version.to_le_bytes());
        for value in 1_u32..=4 {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        push_lp_utf16(&mut bytes, "PmBRepSegment");
        bytes.extend_from_slice(&[0x5a; 16]);
        for value in 5_u32..=7 {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.extend_from_slice(&8_u32.to_le_bytes());
        push_lp(&mut bytes, b"created");
        bytes.extend_from_slice(&9_u32.to_le_bytes());
        push_lp(&mut bytes, b"modified");
        bytes.push(1);
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
        encoder
            .write_all(&crate::records::synthetic_meta_table_body())
            .expect("write synthetic zlib body");
        bytes.extend_from_slice(&encoder.finish().expect("finish synthetic zlib body"));
        bytes
    }

    fn meta_fixture(suffix: bool) -> Vec<u8> {
        meta_fixture_with_body(suffix, &crate::records::synthetic_meta_table_body())
    }

    fn meta_fixture_with_body(suffix: bool, body: &[u8]) -> Vec<u8> {
        let mut bytes = Vec::new();
        push_lp(&mut bytes, b"RSe Meta Stream Version 8");
        bytes.extend_from_slice(&8_u16.to_le_bytes());
        for value in 1_u32..=4 {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        push_lp_utf16(&mut bytes, "PmBRepSegment");
        bytes.extend_from_slice(&[0x5a; 16]);
        for value in 5_u32..=7 {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        push_lp(&mut bytes, b"created");
        push_lp(&mut bytes, b"modified");
        bytes.push(1);
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(body).expect("write synthetic zlib body");
        bytes.extend_from_slice(&encoder.finish().expect("finish synthetic zlib body"));
        if suffix {
            bytes.push(0);
        }
        bytes
    }

    fn bulk_fixture(suffix: bool) -> Vec<u8> {
        let mut bytes = vec![0x3c; 16];
        bytes.extend_from_slice(&0x0104_u16.to_le_bytes());
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
        encoder
            .write_all(b"framed bulk records")
            .expect("write synthetic bulk member");
        bytes.extend_from_slice(&encoder.finish().expect("finish synthetic bulk member"));
        if suffix {
            bytes.push(0);
        }
        bytes
    }
}
