// SPDX-License-Identifier: Apache-2.0
//! `RSe` storage navigation and stable governing types.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_core::text::is_decimal_digits;
use std::collections::{btree_map, BTreeMap, HashMap};

use cadmpeg_container::compound::ledger::StreamLedger;
use cadmpeg_container::compound::{
    CompoundEntry, CompoundSnapshot, CompoundStreamEntry, CompoundStreamId,
};
use cadmpeg_container::compression::{inflate_zlib_exact, inflate_zstd_exact};
use cadmpeg_core::decode::{ArenaClass, DecodeContext, ExpandSpec, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::{Identity, IdentityKey};
use cadmpeg_ir::unknown::part::outcome::PartOutcome;
use cadmpeg_ir::unknown::part::{Cause, Part};

use crate::database::{
    parse_database, parse_registry, parse_revisions, DatabaseHeader, ExtensionFailure,
    RevisionTable, RseDatabase, RseSchema, SegmentRegistry,
};
use crate::kernel::{parse_carrier, ActiveCarrier, ActiveCarrierState, KERNEL_RECORD_TYPE_ID};
use crate::layout::bulk_envelope as envelope;
use crate::reader::Cursor;
use crate::streams::stream_part;
use serde::{Deserialize, Serialize};

use crate::records::{
    frame_bulk_records, parse_meta_tables, MetaTables, RseRecordFrame, RseRecordTable,
};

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

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct SegmentToken(IdentityKey);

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

    pub(crate) fn key(&self) -> &IdentityKey {
        &self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SegmentPair {
    pub(crate) token: SegmentToken,
    pub(crate) metadata: CompoundStreamId,
    pub(crate) bulk: CompoundStreamId,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct MetaStreamDeclaration {
    pub(crate) marker: String,
    pub(crate) version: u16,
}

impl MetaStreamDeclaration {
    pub(crate) const VERIFIED_MARKER: &'static str = "RSe Meta Stream Version 8";
    pub(crate) const VERIFIED_VERSION: u16 = 8;
    pub(crate) const STAMPED_TIMESTAMP_VERSIONS: [u16; 2] = [5, 6];

    pub(crate) fn is_verified(&self) -> bool {
        self.marker == Self::VERIFIED_MARKER && self.version == Self::VERIFIED_VERSION
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Family {
    #[serde(rename = "DlDocDcSegmentType")]
    Document,
    #[serde(rename = "DlBRxSegmentType")]
    Browser,
    #[serde(rename = "DlDirectorySegmentType")]
    Directory,
    #[serde(rename = "AppSegmentType")]
    Application,
    #[serde(rename = "DlSheetDcSegmentType")]
    Sheet,
    #[serde(rename = "DlSheetSmSegmentType")]
    SheetCache,
    #[serde(rename = "DlSheetDlSegmentType")]
    SheetDisplay,
}

impl Family {
    pub(crate) fn from_type_name(name: &str) -> Option<Self> {
        match name {
            "DlDocDcSegmentType" => Some(Self::Document),
            "DlBRxSegmentType" => Some(Self::Browser),
            "DlDirectorySegmentType" => Some(Self::Directory),
            "AppSegmentType" => Some(Self::Application),
            "DlSheetDcSegmentType" => Some(Self::Sheet),
            "DlSheetSmSegmentType" => Some(Self::SheetCache),
            "DlSheetDlSegmentType" => Some(Self::SheetDisplay),
            _ => None,
        }
    }

    pub(crate) const fn is_drawing_content(self) -> bool {
        !matches!(self, Self::Application)
    }

    pub(crate) const fn type_name(self) -> &'static str {
        match self {
            Self::Document => "DlDocDcSegmentType",
            Self::Browser => "DlBRxSegmentType",
            Self::Directory => "DlDirectorySegmentType",
            Self::Application => "AppSegmentType",
            Self::Sheet => "DlSheetDcSegmentType",
            Self::SheetCache => "DlSheetSmSegmentType",
            Self::SheetDisplay => "DlSheetDlSegmentType",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum PresentationFamily {
    #[serde(rename = "DxDocDcSegmentType")]
    Document,
    #[serde(rename = "DxDcSegmentType")]
    Design,
    #[serde(rename = "DxBRxSegmentType")]
    Browser,
    #[serde(rename = "DxGRxSegmentType")]
    Graphics,
    #[serde(rename = "DxAppSegmentType")]
    Application,
    #[serde(rename = "DxViewSegmentType")]
    View,
    #[serde(rename = "IpnDocSegmentType")]
    IpnDocument,
    #[serde(rename = "IpnStoryboardSegmentType")]
    Storyboard,
    #[serde(rename = "PresentationDocSegmentType")]
    PresentationDocument,
}

impl PresentationFamily {
    pub(crate) fn from_type_name(name: &str) -> Option<Self> {
        match name {
            "DxDocDcSegmentType" => Some(Self::Document),
            "DxDcSegmentType" => Some(Self::Design),
            "DxBRxSegmentType" => Some(Self::Browser),
            "DxGRxSegmentType" => Some(Self::Graphics),
            "DxAppSegmentType" => Some(Self::Application),
            "DxViewSegmentType" => Some(Self::View),
            "IpnDocSegmentType" => Some(Self::IpnDocument),
            "IpnStoryboardSegmentType" => Some(Self::Storyboard),
            "PresentationDocSegmentType" => Some(Self::PresentationDocument),
            _ => None,
        }
    }

    pub(crate) const fn type_name(self) -> &'static str {
        match self {
            Self::Document => "DxDocDcSegmentType",
            Self::Design => "DxDcSegmentType",
            Self::Browser => "DxBRxSegmentType",
            Self::Graphics => "DxGRxSegmentType",
            Self::Application => "DxAppSegmentType",
            Self::View => "DxViewSegmentType",
            Self::IpnDocument => "IpnDocSegmentType",
            Self::Storyboard => "IpnStoryboardSegmentType",
            Self::PresentationDocument => "PresentationDocSegmentType",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SegmentKind {
    Drawing(Family),
    Presentation(PresentationFamily),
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
    Drawing,
    Presentation,
    Mixed,
    Unknown,
}

impl DocumentKind {
    pub(crate) fn label(&self) -> &str {
        match self {
            Self::Part => "part",
            Self::Assembly => "assembly",
            Self::Drawing => "drawing",
            Self::Presentation => "presentation",
            Self::Mixed => "mixed_part_assembly",
            Self::Unknown => "unknown",
        }
    }
}

impl SegmentKind {
    fn classify(display_name: &str, type_name: Option<&str>) -> Self {
        if let Some(family) = type_name.and_then(Family::from_type_name) {
            return Self::Drawing(family);
        }
        if let Some(family) = type_name.and_then(PresentationFamily::from_type_name) {
            return Self::Presentation(family);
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
            Self::Presentation(family) => family.type_name(),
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

impl SegmentMeta<'_> {
    pub(crate) fn version_major(&self) -> u8 {
        meta_version_major(&self.header_values)
    }
}

pub(crate) fn meta_version_major(header_values: &[u16; 8]) -> u8 {
    header_values[5].to_le_bytes()[0]
}

#[derive(Debug)]
pub(crate) enum SegmentMetaState<'a> {
    Parsed(Box<SegmentMeta<'a>>),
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
    pub(crate) fn record_table(&self) -> Option<&RseRecordTable<'a>> {
        match &self.bulk {
            SegmentBulkState::Framed(SegmentBulk {
                records: RecordFrameState::Framed(table),
                ..
            }) => Some(table),
            _ => None,
        }
    }

    pub(crate) fn version_major(&self) -> Option<u8> {
        self.registry.map(|join| join.version_major).or_else(|| {
            if let SegmentMetaState::Parsed(meta) = &self.meta {
                Some(meta.version_major())
            } else {
                None
            }
        })
    }

    pub(crate) fn readable_version(&self) -> Option<u8> {
        self.version_major()
            .filter(|&version| readable_version_for(self.kind.label(), version))
    }
}

pub(crate) fn readable_version_for(kind: &str, version: u8) -> bool {
    crate::pmdc::record_version_supported(version)
        && (matches!(kind, "pm_dc" | "pm_brep")
            || !crate::pmdc::class_offsets::stores_class_offsets(version))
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

#[derive(Debug)]
pub(crate) struct RseInventory<'a> {
    pub(crate) databases: Vec<DatabaseDescriptor>,
    pub(crate) registry: ParsedState<SegmentRegistry>,
    pub(crate) revisions: ParsedState<RevisionTable>,
    pub(crate) segments: Vec<SegmentDescriptor<'a>>,
    pub(crate) unpaired_metadata: Vec<(SegmentToken, CompoundStreamId)>,
    pub(crate) unpaired_bulk: Vec<(SegmentToken, CompoundStreamId)>,
    pub(crate) active_carrier: ActiveCarrierState<'a>,
}

impl<'a> RseInventory<'a> {
    /// The framed record tables of the segments of `kinds`, each with its
    /// segment and that segment's major version.
    pub(crate) fn record_tables<'s>(
        &'s self,
        kinds: &'s [SegmentKind],
    ) -> impl Iterator<Item = (&'s SegmentDescriptor<'a>, u8, &'s RseRecordTable<'a>)> {
        self.segments
            .iter()
            .filter(|segment| kinds.contains(&segment.kind))
            .filter_map(|segment| {
                Some((segment, segment.version_major()?, segment.record_table()?))
            })
    }

    /// The record tables whose segment version the record readers support.
    pub(crate) fn readable_tables<'s>(
        &'s self,
        kinds: &'s [SegmentKind],
    ) -> impl Iterator<Item = (&'s SegmentDescriptor<'a>, u8, &'s RseRecordTable<'a>)> {
        self.record_tables(kinds)
            .filter(|(segment, _, _)| segment.readable_version().is_some())
    }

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
        let (schema, schemas_disagree) = registry_schema(
            database_descriptors
                .iter()
                .filter_map(DatabaseDescriptor::declared_schema),
        );
        if schemas_disagree {
            let target = snapshot.stream("RSeStorage/RSeSegInfo").or_else(|| {
                database_descriptors
                    .iter()
                    .find(|descriptor| descriptor.declared_schema().is_some())
                    .and_then(|descriptor| snapshot.stream_by_id(descriptor.stream))
            });
            if let Some(target) = target {
                let error = CodecError::malformed(
                    "RSe databases declare disagreeing schemas; assuming schema 31",
                );
                let part = Part::at(
                    "inventor",
                    "rse-schema-conflict",
                    0,
                    &[],
                    [ArenaClass::Model, ArenaClass::Design],
                )
                .in_stream(cadmpeg_ir::stream_name!("inventor:").with_suffix(target.path()));
                streams.add([PartOutcome::damaged(part, &error)]);
            }
        }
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

    pub(crate) fn segment_bands(&self) -> Vec<StorageBand> {
        segment_bands(&self.databases)
    }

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
    let has_drawing = segments.iter().any(|segment| {
        matches!(
            segment.kind,
            SegmentKind::Drawing(family) if family.is_drawing_content()
        )
    });
    let has_presentation = segments
        .iter()
        .any(|segment| matches!(segment.kind, SegmentKind::Presentation(_)));
    match (has_part, has_assembly) {
        (true, false) => DocumentKind::Part,
        (false, true) => DocumentKind::Assembly,
        (true, true) => DocumentKind::Mixed,
        (false, false) => match (has_drawing, has_presentation) {
            (true, false) => DocumentKind::Drawing,
            (false, true) => DocumentKind::Presentation,
            _ => DocumentKind::Unknown,
        },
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

const BULK_PREFIX_LEN: usize = envelope::FORM - envelope::PREFIX;

fn parse_bulk_stream<'a>(
    ctx: &DecodeContext<'a>,
    source: View<'a>,
) -> Result<BulkEnvelope<'a>, CodecError> {
    let mut header = source;
    let prefix = crate::reader::array::<BULK_PREFIX_LEN>(&mut header, "bulk envelope prefix")?;
    let form = BulkForm(crate::reader::u16(&mut header, "bulk envelope form")?);
    if header.remaining() == 0 {
        return Err(CodecError::Malformed(
            "RSe bulk envelope has no compressed member".into(),
        ));
    }
    let compressed_start = source
        .start()
        .checked_add(envelope::LEN)
        .ok_or_else(|| CodecError::Malformed("RSe bulk member offset overflows".into()))?;
    let compressed = source
        .child(compressed_start, source.end())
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
            .map_err(|_| CodecError::malformed("Inventor stored-record position exceeds u32"))?;
    }
    Ok(())
}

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
        if record.type_id == KERNEL_RECORD_TYPE_ID {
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
                    let records = match &segment.meta {
                        SegmentMetaState::Parsed(meta) => {
                            let version = segment
                                .registry
                                .map_or_else(|| meta.version_major(), |join| join.version_major);
                            let tables = &meta.tables;
                            if tables.block_table.failure().is_some() || tables.type_table.failure().is_some() {
                                RecordFrameState::Unavailable(
                                    "malformed container: RSe record framing requires the admitted metadata block and type tables".into(),
                                )
                            } else {
                                match frame_bulk_records(bulk.expanded, tables, version, token) {
                                    Ok((mut records, trailer)) => {
                                        streams.add([trailer]);
                                        if matches!(
                                            segment.kind,
                                            SegmentKind::PmDc | SegmentKind::PmBRep | SegmentKind::AmDc
                                        ) {
                                            number_by_reference(&mut records, version)?;
                                        }
                                        if matches!(
                                            segment.kind,
                                            SegmentKind::PmDc | SegmentKind::PmBRep
                                        ) {
                                            remove_class_offsets(ctx, &mut records, version)?;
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
                        SegmentMetaState::Malformed { .. } => RecordFrameState::Unavailable(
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
    let mut cursor = Cursor::scoped("RSe metadata", source);
    let header = read_meta_declaration(&mut cursor)?;
    *declared = Some(header.clone());
    parse_meta_stream_v8(ctx, cursor, header, token)
}

// resource-cap: MAX_METADATA_TEXT_BYTES = 2
const MAX_METADATA_TEXT_BYTES: usize = 256;
// resource-cap: MAX_METADATA_TEXT_UNITS = 2
const MAX_METADATA_TEXT_UNITS: usize = 4_096;

fn read_meta_declaration(cursor: &mut Cursor<'_>) -> Result<MetaStreamDeclaration, CodecError> {
    let marker = cursor.utf8("marker", MAX_METADATA_TEXT_BYTES)?;
    let version = cursor.u16("version")?;
    Ok(MetaStreamDeclaration { marker, version })
}

fn parse_meta_stream_v8<'a>(
    ctx: &DecodeContext<'a>,
    mut cursor: Cursor<'a>,
    declared: MetaStreamDeclaration,
    token: Option<&str>,
) -> Result<SegmentMeta<'a>, CodecError> {
    let header_values = cursor.u16_array("header values")?;
    let display_name = cursor.utf16_max(ctx, "display name", MAX_METADATA_TEXT_UNITS)?;
    let mut segment_id = [0; 16];
    segment_id.copy_from_slice(cursor.take(16, "segment id")?);
    let state_words = cursor.u32_array("state words")?;
    let stamped = MetaStreamDeclaration::STAMPED_TIMESTAMP_VERSIONS.contains(&declared.version);
    if stamped {
        cursor.u32("creation timestamp value")?;
    }
    let created = cursor.utf8("creation timestamp", MAX_METADATA_TEXT_BYTES)?;
    if stamped {
        cursor.u32("modification timestamp value")?;
    }
    let modified = cursor.utf8("modification timestamp", MAX_METADATA_TEXT_BYTES)?;
    let body_form = cursor.u8("body form")?;
    if cursor.remaining() == 0 {
        return Err(CodecError::Malformed(
            "RSe metadata stream has no compressed body".into(),
        ));
    }
    let compressed = cursor.rest("metadata body")?;
    let body = expand_rse_body(ctx, compressed, body_form)?;
    let mut tables = parse_meta_tables(body, token)?;
    if meta_version_major(&header_values) == 10 && tables.references[0].count.is_none() {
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
        1 => Ok(inflate_zlib_exact(ctx, source, ExpandSpec::Unknown)?),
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

/// The schema whose registry grammar applies: the grammar of the one schema
/// every `RSeDb` stream declared ([`RseSchema::grammar`]), otherwise schema 31
/// with a disagreement flag.
fn registry_schema(declared: impl IntoIterator<Item = RseSchema>) -> (RseSchema, bool) {
    let mut declared = declared.into_iter();
    let Some(first) = declared.next() else {
        return (RseSchema::SCHEMA_31, false);
    };
    if declared.all(|schema| schema == first) {
        (first.grammar(), false)
    } else {
        (RseSchema::SCHEMA_31, true)
    }
}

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

type SegmentCandidate = (
    SegmentStorage,
    SegmentPrefix,
    SegmentToken,
    CompoundStreamId,
);

#[derive(Debug, Default)]
struct SegmentStreams {
    metadata: BTreeMap<SegmentToken, (SegmentStorage, CompoundStreamId)>,
    bulk: BTreeMap<SegmentToken, (SegmentStorage, CompoundStreamId)>,
    repeated: Vec<(SegmentToken, &'static str, CompoundStreamId)>,
}

impl SegmentStreams {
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

fn has_partner(
    token: &SegmentToken,
    storage: SegmentStorage,
    other: &BTreeMap<SegmentToken, (SegmentStorage, CompoundStreamId)>,
) -> bool {
    other
        .get(token)
        .is_some_and(|(other_storage, _)| *other_storage == storage)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SegmentStorage {
    Root,
    Band(StorageBand),
}

impl SegmentStorage {
    pub(crate) fn holds_segments(self, segment_bands: &[StorageBand]) -> bool {
        match self {
            Self::Root => true,
            Self::Band(band) => segment_bands.contains(&band),
        }
    }
}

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

pub(crate) fn segment_stream_child(path: &str) -> Option<(SegmentStorage, &str)> {
    if let Some(name) = direct_rse_child(path) {
        return Some((SegmentStorage::Root, name));
    }
    let (parent, name) = path.rsplit_once('/')?;
    Some((SegmentStorage::Band(band_storage(parent)?), name))
}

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
    match segment_stream_child(path) {
        Some((SegmentStorage::Band(band), name)) if name.eq_ignore_ascii_case("RSeDb") => {
            Some(band)
        }
        _ => None,
    }
}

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

#[derive(Debug, Default)]
pub(crate) struct RecordReferenceTargets {
    counted: HashMap<String, Vec<u32>>,
}

impl RecordReferenceTargets {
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

    pub(crate) fn count_segment(&mut self, token: &str, ordinals: impl IntoIterator<Item = u32>) {
        let mut segment = ordinals.into_iter().collect::<Vec<_>>();
        segment.sort_unstable();
        segment.dedup();
        self.counted.insert(token.to_owned(), segment);
    }

    pub(crate) fn resolve(&self, token: &str, reference: u32) -> Option<u32> {
        let position = (reference & 0x7fff_ffff).checked_sub(1)?;
        match self.counted.get(token) {
            Some(ordinals) => ordinals.get(usize::try_from(position).ok()?).copied(),
            None => Some(position),
        }
    }
}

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

pub(crate) fn select_assembly_carrier<'a>(
    segments: &[SegmentDescriptor<'a>],
) -> ActiveCarrierState<'a> {
    select_carrier(segments, &SegmentKind::AmBRep, "assembly", "AmBRep")
}

pub(crate) fn select_active_carrier<'a>(
    segments: &[SegmentDescriptor<'a>],
    document_kind: &DocumentKind,
) -> ActiveCarrierState<'a> {
    if !matches!(document_kind, DocumentKind::Part) {
        return ActiveCarrierState::NotApplicable;
    }
    select_carrier(segments, &SegmentKind::PmBRep, "part", "PmBRep")
}

fn select_carrier<'a>(
    segments: &[SegmentDescriptor<'a>],
    kind: &SegmentKind,
    document: &str,
    name: &str,
) -> ActiveCarrierState<'a> {
    let is_brep = |segment: &&SegmentDescriptor<'a>| segment.kind == *kind;
    let brep_count = segments.iter().filter(is_brep).count();
    let Some(segment) = segments.iter().rfind(is_brep).filter(|_| brep_count == 1) else {
        return ActiveCarrierState::Unavailable(format!(
            "{document} document has {brep_count} {name} segments; expected one"
        ));
    };
    let SegmentBulkState::Framed(bulk) = &segment.bulk else {
        return ActiveCarrierState::Unavailable(format!("{name} bulk stream is unavailable"));
    };
    let table = match &bulk.records {
        RecordFrameState::Framed(table) => table,
        RecordFrameState::Unavailable(_) => {
            return ActiveCarrierState::Unavailable(format!("{name} record table is unavailable"));
        }
    };
    let is_carrier = |record: &&RseRecordFrame<'a>| record.type_id == KERNEL_RECORD_TYPE_ID;
    let carrier_count = table.records.iter().filter(is_carrier).count();
    let Some(record) = table
        .records
        .iter()
        .rfind(is_carrier)
        .filter(|_| carrier_count == 1)
    else {
        return ActiveCarrierState::Unavailable(format!(
            "{name} contains {carrier_count} typed kernel-carrier records; expected one"
        ));
    };
    let Some(version) = segment.version_major() else {
        return ActiveCarrierState::Unavailable(format!(
            "{name} segment version is unavailable from the registry or metadata"
        ));
    };
    match parse_carrier(
        record.payload,
        segment.pair.token.key(),
        record.ordinal,
        record.payload_offset,
        version,
    ) {
        Ok(carrier) => ActiveCarrierState::Selected(carrier),
        Err(error) => ActiveCarrierState::Unreadable {
            segment_token: segment.pair.token.key().clone(),
            record_ordinal: record.ordinal,
            payload_offset: record.payload_offset,
            payload: record.payload,
            detail: error.to_string(),
        },
    }
}

pub(crate) fn withheld_part<'r>(
    carrier: &ActiveCarrier<'_>,
    offset: u64,
    record: &'r cadmpeg_asm::brep::given_up::WithheldRecord,
) -> Part<'r> {
    bulk_record_part(
        record.kind,
        (&carrier.segment_token, carrier.record_ordinal),
        offset,
        &record.bytes,
        ArenaClass::Model,
    )
    .dropping(record.dropped.iter().cloned())
    .marking(record.marked.iter().cloned())
}

pub(crate) fn take_derived_issues(
    document: &RseInventory<'_>,
    issues: &mut Vec<crate::record_issue::RecordIssue>,
) -> usize {
    let derived = document
        .segments
        .iter()
        .filter(|segment| {
            segment
                .version_major()
                .is_some_and(crate::pmdc::class_offsets::stores_class_offsets)
        })
        .map(|segment| segment.pair.token.key())
        .collect::<Vec<_>>();
    let before = issues.len();
    issues.retain(|issue| !derived.contains(&&issue.segment_token));
    let after = issues.len();
    debug_assert!(before >= after);
    before.abs_diff(after)
}

#[cfg(test)]
mod tests {
    use cadmpeg_test_support::bytes::{push_fields, push_lp};
    mod compression;
    mod derived_issues;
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
        parse_bulk_stream, parse_meta_stream, segment_stream_child, MetaStreamDeclaration,
        RseInventory, SegmentKind, SegmentMetaState,
    };
    use crate::test_support::test_fixtures::primary_envelope_fixture_after_unstored_blocks;
    use cadmpeg_core::decode::DecodeContext;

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
        let design = [([0x38; 16], vec![0x26; 24]), ([0x39; 16], vec![0x27; 24])];
        for (version, first) in [(16, 1), (15, 0)] {
            for assembly in [false, true] {
                let bytes =
                    primary_envelope_fixture_after_unstored_blocks(&design, version, assembly);
                let arena = DecodeArena::new();
                let (ctx, root) =
                    DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
                        .expect("fixture context");
                let snapshot = CompoundSnapshot::new(&ctx, root).expect("compound fixture");
                let inventory = RseInventory::build(&ctx, &snapshot, &mut StreamLedger::default())
                    .expect("RSe fixture");
                let ordinals = |kind: &SegmentKind| {
                    let segment = inventory
                        .segments
                        .iter()
                        .find(|segment| segment.kind == *kind);
                    let table = segment.and_then(|segment| segment.record_table());
                    table
                        .expect("framed segment")
                        .records
                        .iter()
                        .map(|record| record.ordinal)
                        .collect::<Vec<_>>()
                };
                if assembly {
                    assert_eq!(ordinals(&SegmentKind::AmDc), [first, first + 1]);
                } else {
                    assert_eq!(ordinals(&SegmentKind::PmDc), [first, first + 1]);
                    assert_eq!(ordinals(&SegmentKind::PmBRep), [first]);
                }
            }
        }
    }

    #[test]
    fn class_offset_brep_kernel_links_reach_their_own_reader() {
        let mut plain = Vec::new();
        push_fields(&mut plain, "u32:1 u16:2 u32:3");
        plain.push(0);
        push_fields(&mut plain, "u32:0x80000001 u32:4 u32:24");
        let mut marked = Vec::new();
        marked.extend_from_slice(&plain[..6]);
        marked.extend_from_slice(&6u32.to_le_bytes());
        marked.extend_from_slice(&plain[6..]);
        for major in [10, 11, 12, 13] {
            let bytes =
                crate::test_support::test_fixtures::primary_envelope_fixture_with_brep_records(
                    &crate::test_support::test_fixtures::acis_sphere_kernel_stream(21_800),
                    &[([0x39; 16], vec![0x27; 24])],
                    vec![(
                        crate::pmdc::class_offsets::KERNEL_ENTITY_LINK_TYPE,
                        marked.clone(),
                    )],
                    major,
                    false,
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
    fn drawing_family_requires_the_registry_type() {
        assert_eq!(
            SegmentKind::classify("arbitrary", Some("DlDocDcSegmentType")),
            SegmentKind::Drawing(crate::rse::Family::Document)
        );
        assert_eq!(
            SegmentKind::classify("DlDocDcSegmentType", None),
            SegmentKind::Unknown("DlDocDcSegmentType".into())
        );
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
    fn rse_inventory_reports_disagreeing_database_schemas_when_registry_parses() {
        let dummy = ([0x71; 16], vec![0_u8; 8]);
        let mut streams_vec = crate::test_support::test_fixtures::companion_rse_streams(
            29,
            &[crate::test_support::test_fixtures::CompanionSegmentSpec {
                display_name: "DlDocDcSegment",
                segment_id: [0x61; 16],
                type_name: "DlDocDcSegmentType",
                version: 19,
                records: std::slice::from_ref(&dummy),
            }],
        );
        streams_vec.push((
            "RSeStorage/V2/RSeDb".to_owned(),
            crate::test_support::test_fixtures::database_fixture_bytes(31),
        ));
        let refs: Vec<(&str, &[u8])> = streams_vec
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_slice()))
            .collect();
        let file = crate::test_support::test_fixtures::build_cfb(
            crate::container::INVENTOR_PART_CLASS,
            &refs,
        );
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&file, &arena, &DecodePolicy::service())
            .expect("fixture context");
        let snapshot = CompoundSnapshot::new(&ctx, root).expect("compound snapshot");
        let mut ledger = StreamLedger::default();
        let inventory = RseInventory::build(&ctx, &snapshot, &mut ledger).expect("rse inventory");
        assert!(matches!(inventory.registry, super::ParsedState::Parsed(_)));
        let give_ups = ledger.give_ups(&ctx, true).expect("give ups");
        assert!(
            give_ups.iter().any(|entry| {
                format!("{entry:?}").contains("rse-schema-conflict")
                    && format!("{entry:?}").contains("disagreeing schemas")
            }),
            "expected rse-schema-conflict give-up, got {give_ups:#?}"
        );
    }

    #[test]
    fn bulk_stream_rejects_a_suffix_after_the_exact_zlib_member() {
        let bytes = bulk_fixture(true);
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic bulk stream fits policy");
        let error = parse_bulk_stream(&ctx, root).expect_err("trailing suffix must be refused");
        assert!(
            matches!(
                &error,
                cadmpeg_core::CodecError::Malformed(detail)
                    if detail.contains("member does not exhaust its declared input")
            ),
            "{error:?}"
        );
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
