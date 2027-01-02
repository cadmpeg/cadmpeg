// SPDX-License-Identifier: Apache-2.0
//! Bounded CoCreate / SolidDesigner stream header and member parser.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]
//! Bounded header, member directory (`contents`), hierarchy, transform, and
//! record-framing parser for PTC Creo Elements/Direct (`CoCreate` /
//! `OneSpace Designer` / `SolidDesigner`) package, bundle, and content streams.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::bytes::take_at;
use std::collections::BTreeMap;

use cadmpeg_core::decode::{u64_from_index, WorkBudget};
use cadmpeg_core::CodecError;

use crate::dialect::CoCreateDialect;
use crate::loss::CoCreateLossCode;

// resource-cap: MAX_HEADER_PROBE_BYTES = 1
pub(crate) const MAX_HEADER_PROBE_BYTES: usize = 4096;

// resource-cap: MAX_STREAM_SCAN_LINES = 4
const MAX_STREAM_SCAN_LINES: usize = 8192;

// resource-cap: MAX_RECORDED_MEMBERS = 4
const MAX_RECORDED_MEMBERS: usize = 512;

// resource-cap: MAX_RECORDED_NODES = 4
const MAX_RECORDED_NODES: usize = 512;

// resource-cap: MAX_FIELD_LEN = 1
const MAX_FIELD_LEN: usize = 256;

const CFB_MAGIC: [u8; 8] = [0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1];
const TAR_USTAR_OFFSET: usize = 257;
const TAR_USTAR_MAGIC: &[u8; 5] = b"ustar";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SignatureKind {
    SdPackage,
    SdBundle,
    SdPartContent,
    SdAssemblyContent,
    Pesd,
    SolidDesigner,
    CoCreate,
    OneSpace,
    CreoElementsDirect,
    Contents,
    PkgRecord,
}

impl SignatureKind {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::SdPackage => "SD-Package",
            Self::SdBundle => "SD-Bundle",
            Self::SdPartContent => "SD-PartContent",
            Self::SdAssemblyContent => "SD-AssemblyContent",
            Self::Pesd => "PESD",
            Self::SolidDesigner => "SolidDesigner",
            Self::CoCreate => "CoCreate",
            Self::OneSpace => "OneSpace",
            Self::CreoElementsDirect => "Creo Elements/Direct",
            Self::Contents => "contents",
            Self::PkgRecord => "pkg",
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct SignatureMatch {
    pub(crate) kind: SignatureKind,
    pub(crate) version: Option<String>,
    pub(crate) dialect_hint: Option<CoCreateDialect>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MemberKind {
    Part,
    Assembly,
    Package,
    Bundle,
    Brep,
    Drawing,
    Feature,
    Relation,
    Preview,
    Metadata,
    Other,
}

impl MemberKind {
    pub(crate) const fn label(&self) -> &'static str {
        match self {
            Self::Part => "part",
            Self::Assembly => "assembly",
            Self::Package => "package",
            Self::Bundle => "bundle",
            Self::Brep => "brep",
            Self::Drawing => "drawing",
            Self::Feature => "feature",
            Self::Relation => "relation",
            Self::Preview => "preview",
            Self::Metadata => "metadata",
            Self::Other => "other",
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct StreamMember {
    pub(crate) name: String,
    pub(crate) kind: MemberKind,
    pub(crate) declared_size: Option<u64>,
    pub(crate) actual_size: Option<u64>,
    pub(crate) parent: Option<String>,
    pub(crate) has_transform: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NodeKind {
    Part,
    Assembly,
    Instance,
}

#[derive(Debug, Clone)]
pub(crate) struct HierarchyNode {
    pub(crate) id: String,
    pub(crate) kind: NodeKind,
    pub(crate) name: Option<String>,
    pub(crate) parent: Option<String>,
    pub(crate) target_ref: Option<String>,
    pub(crate) transform: Option<Vec<f64>>,
}

#[derive(Debug, Default, Clone)]
pub(crate) struct StreamMetadata {
    pub(crate) product: Option<String>,
    pub(crate) version: Option<String>,
    pub(crate) release: Option<String>,
    pub(crate) units: Option<String>,
    pub(crate) encoding: Option<String>,
    pub(crate) author: Option<String>,
    pub(crate) created: Option<String>,
    pub(crate) modified: Option<String>,
    pub(crate) title: Option<String>,
    pub(crate) model_name: Option<String>,
    pub(crate) part_number: Option<String>,
    pub(crate) revision: Option<String>,
    pub(crate) system_id: Option<String>,
    pub(crate) declared_container: Option<CoCreateDialect>,
}

impl StreamMetadata {
    pub(crate) fn merge_missing_from(&mut self, other: &Self) {
        merge_opt(&mut self.product, other.product.as_deref());
        merge_opt(&mut self.version, other.version.as_deref());
        merge_opt(&mut self.release, other.release.as_deref());
        merge_opt(&mut self.units, other.units.as_deref());
        merge_opt(&mut self.encoding, other.encoding.as_deref());
        merge_opt(&mut self.author, other.author.as_deref());
        merge_opt(&mut self.created, other.created.as_deref());
        merge_opt(&mut self.modified, other.modified.as_deref());
        merge_opt(&mut self.title, other.title.as_deref());
        merge_opt(&mut self.model_name, other.model_name.as_deref());
        merge_opt(&mut self.part_number, other.part_number.as_deref());
        merge_opt(&mut self.revision, other.revision.as_deref());
        merge_opt(&mut self.system_id, other.system_id.as_deref());
        if self.declared_container.is_none() {
            self.declared_container = other.declared_container;
        }
    }
}

fn merge_opt(dst: &mut Option<String>, src: Option<&str>) {
    if dst.is_none() {
        if let Some(value) = src {
            *dst = Some(value.to_owned());
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct ParsedStream {
    pub(crate) signature: SignatureMatch,
    pub(crate) dialect: CoCreateDialect,
    pub(crate) metadata: StreamMetadata,
    pub(crate) members: Vec<StreamMember>,
    pub(crate) nodes: Vec<HierarchyNode>,
    pub(crate) binary_payload_bytes: u64,
    pub(crate) brep_record_count: u64,
    pub(crate) relation_record_count: u64,
    pub(crate) feature_record_count: u64,
    pub(crate) drawing_record_count: u64,
    pub(crate) preview_record_count: u64,
    pub(crate) invalid_transform_count: u64,
    pub(crate) noncanonical_notes: Vec<String>,
    pub(crate) scan_capped: bool,
}

impl ParsedStream {
    pub(crate) fn part_count(&self) -> u64 {
        let mut count = 0_u64;
        for node in &self.nodes {
            if node.kind == NodeKind::Part {
                count = count.checked_add(1).unwrap_or(count);
            }
        }
        count
    }

    pub(crate) fn assembly_count(&self) -> u64 {
        let mut count = 0_u64;
        for node in &self.nodes {
            if node.kind == NodeKind::Assembly {
                count = count.checked_add(1).unwrap_or(count);
            }
        }
        count
    }

    pub(crate) fn instance_count(&self) -> u64 {
        let mut count = 0_u64;
        for node in &self.nodes {
            if node.kind == NodeKind::Instance {
                count = count.checked_add(1).unwrap_or(count);
            }
        }
        count
    }

    pub(crate) fn transform_count(&self) -> u64 {
        let mut count = 0_u64;
        for node in &self.nodes {
            if node.transform.is_some() {
                count = count.checked_add(1).unwrap_or(count);
            }
        }
        for member in &self.members {
            if member.has_transform {
                count = count.checked_add(1).unwrap_or(count);
            }
        }
        count
    }

    pub(crate) fn hierarchy_names(&self, limit: usize) -> Vec<&str> {
        self.nodes
            .iter()
            .take(limit)
            .map(|node| node.name.as_deref().unwrap_or(node.id.as_str()))
            .collect()
    }

    pub(crate) fn referenced_instance_count(&self) -> u64 {
        let mut count = 0_u64;
        for node in &self.nodes {
            if node.target_ref.is_some() {
                count = count.checked_add(1).unwrap_or(count);
            }
        }
        count
    }

    pub(crate) fn hierarchy_depth(&self) -> u64 {
        if self.nodes.is_empty() {
            return 0;
        }
        let mut parents: BTreeMap<&str, &str> = BTreeMap::new();
        for node in &self.nodes {
            if let Some(parent) = &node.parent {
                parents.insert(node.id.as_str(), parent.as_str());
            }
        }
        let mut max_depth = 1_u64;
        for node in &self.nodes {
            let mut depth = 1_u64;
            let mut cursor = node.id.as_str();
            let mut steps = 0_usize;
            while let Some(&parent) = parents.get(cursor) {
                if steps >= 64 || parent == cursor {
                    break;
                }
                depth = depth.checked_add(1).unwrap_or(depth);
                cursor = parent;
                steps = steps.checked_add(1).unwrap_or(steps);
            }
            if depth > max_depth {
                max_depth = depth;
            }
        }
        max_depth
    }

    pub(crate) fn has_opaque_geometry(&self) -> bool {
        self.brep_record_count > 0
            || self.binary_payload_bytes > 0
            || self.members.iter().any(|member| {
                matches!(
                    member.kind,
                    MemberKind::Brep
                        | MemberKind::Part
                        | MemberKind::Assembly
                        | MemberKind::Package
                )
            })
    }

    pub(crate) fn has_assembly_relations(&self) -> bool {
        self.relation_record_count > 0
            || self.dialect == CoCreateDialect::Sdac
            || self.assembly_count() > 0
            || self.instance_count() > 0
            || self
                .members
                .iter()
                .any(|member| matches!(member.kind, MemberKind::Relation | MemberKind::Assembly))
    }

    pub(crate) fn has_direct_modeling_features(&self) -> bool {
        self.feature_record_count > 0
            || self
                .members
                .iter()
                .any(|member| member.kind == MemberKind::Feature)
    }

    pub(crate) fn has_drawings(&self) -> bool {
        self.drawing_record_count > 0
            || self
                .members
                .iter()
                .any(|member| member.kind == MemberKind::Drawing)
    }

    pub(crate) fn has_previews(&self) -> bool {
        self.preview_record_count > 0
            || self
                .members
                .iter()
                .any(|member| member.kind == MemberKind::Preview)
    }
}

/// Fast negative check rejecting other well-known CAD, archive, and text formats.
pub(crate) fn is_foreign_stream(bytes: &[u8]) -> bool {
    if bytes.is_empty() {
        return true;
    }
    if bytes.starts_with(&CFB_MAGIC)
        || bytes.starts_with(b"PK\x03\x04")
        || bytes.starts_with(b"PK\x05\x06")
        || bytes.starts_with(b"SQLite format 3\0")
        || bytes.starts_with(b"%PDF-")
        || bytes.starts_with(b"PS\0")
        || bytes.starts_with(b"\x1f\x8b")
        || bytes.starts_with(b"\x1f\x9d")
    {
        return true;
    }
    if let Some(end) = TAR_USTAR_OFFSET.checked_add(TAR_USTAR_MAGIC.len()) {
        if bytes.get(TAR_USTAR_OFFSET..end) == Some(TAR_USTAR_MAGIC.as_slice()) {
            return true;
        }
    }
    let trimmed = strip_utf8_bom(bytes);
    let trimmed = skip_leading_ascii_ws(trimmed);
    trimmed.starts_with(b"#UGC:")
        || trimmed.starts_with(b"ISO-10303-21")
        || trimmed.starts_with(b"<?xml")
        || trimmed.starts_with(b"<")
        || trimmed.starts_with(b"{")
        || trimmed.starts_with(b"(DWF ")
        || trimmed.starts_with(b"(W2D ")
        || trimmed.starts_with(b";; HSF")
        || trimmed.starts_with(b"AC10")
        || trimmed.starts_with(b"ACIS ")
        || trimmed.starts_with(b"ASM ")
        || trimmed.starts_with(b"**PART")
        || trimmed.starts_with(b"SolveSpaceREVa")
        || trimmed.starts_with(b"Version ")
        || trimmed.starts_with(b"plasticity")
}

/// Probes leading bytes for a strict PTC Creo Elements/Direct / `CoCreate` /
/// `SolidDesigner` header signature.
pub(crate) fn probe_header_signature(bytes: &[u8]) -> Option<SignatureMatch> {
    if is_foreign_stream(bytes) {
        return None;
    }
    let probe_len = bytes.len().min(MAX_HEADER_PROBE_BYTES);
    let window = strip_utf8_bom(bytes.get(..probe_len)?);
    let first_line_bytes = first_nonempty_line(window)?;
    if first_line_bytes.is_empty()
        || first_line_bytes.len() > 512
        || first_line_bytes
            .iter()
            .any(|&b| b == 0 || (b < 0x20 && b != b'\t'))
    {
        return None;
    }
    let first_line = std::str::from_utf8(first_line_bytes).ok()?.trim();
    let probe_text = ascii_header_preview(window);
    match_first_line(first_line, &probe_text)
}

fn match_first_line(raw_line: &str, probe_text: &str) -> Option<SignatureMatch> {
    let line = strip_comment_or_paren_prefix(raw_line);
    if line.is_empty() {
        return None;
    }

    if let Some(rest) = strip_token_prefix(line, "SD-Package-Bundle")
        .or_else(|| strip_token_prefix(line, "SD-Bundle"))
    {
        return Some(SignatureMatch {
            kind: SignatureKind::SdBundle,
            version: extract_version_token(rest),
            dialect_hint: Some(CoCreateDialect::Bdl),
        });
    }
    if let Some(rest) = strip_token_prefix(line, "SD-Package") {
        let dialect_hint = if contains_ascii_ci(rest, "bundle") {
            Some(CoCreateDialect::Bdl)
        } else {
            Some(CoCreateDialect::Pkg)
        };
        return Some(SignatureMatch {
            kind: SignatureKind::SdPackage,
            version: extract_version_token(rest),
            dialect_hint,
        });
    }
    if let Some(rest) = strip_token_prefix(line, "SD-PartContent")
        .or_else(|| strip_token_prefix(line, "SDPC-Content"))
        .or_else(|| strip_token_prefix(line, "PESD-Part"))
    {
        return Some(SignatureMatch {
            kind: SignatureKind::SdPartContent,
            version: extract_version_token(rest),
            dialect_hint: Some(CoCreateDialect::Sdpc),
        });
    }
    if let Some(rest) = strip_token_prefix(line, "SD-AssemblyContent")
        .or_else(|| strip_token_prefix(line, "SDAC-Content"))
        .or_else(|| strip_token_prefix(line, "PESD-Assembly"))
    {
        return Some(SignatureMatch {
            kind: SignatureKind::SdAssemblyContent,
            version: extract_version_token(rest),
            dialect_hint: Some(CoCreateDialect::Sdac),
        });
    }
    if let Some(rest) = strip_token_prefix(line, "SDPC") {
        if has_version_or_corroboration(rest, probe_text) {
            return Some(SignatureMatch {
                kind: SignatureKind::SdPartContent,
                version: extract_version_token(rest),
                dialect_hint: Some(CoCreateDialect::Sdpc),
            });
        }
    }
    if let Some(rest) = strip_token_prefix(line, "SDAC") {
        if has_version_or_corroboration(rest, probe_text) {
            return Some(SignatureMatch {
                kind: SignatureKind::SdAssemblyContent,
                version: extract_version_token(rest),
                dialect_hint: Some(CoCreateDialect::Sdac),
            });
        }
    }
    if let Some(rest) = strip_token_prefix(line, "PESD-Bundle") {
        return Some(SignatureMatch {
            kind: SignatureKind::SdBundle,
            version: extract_version_token(rest),
            dialect_hint: Some(CoCreateDialect::Bdl),
        });
    }
    if let Some(rest) = strip_token_prefix(line, "PESD-Package") {
        return Some(SignatureMatch {
            kind: SignatureKind::Pesd,
            version: extract_version_token(rest),
            dialect_hint: Some(CoCreateDialect::Pkg),
        });
    }
    if let Some(rest) = strip_token_prefix(line, "PESD") {
        let trimmed_rest = rest.trim_start_matches(['-', '_', '/', ':', ' ', '\t']);
        if extract_version_token(trimmed_rest).is_some()
            || has_cocreate_product_keyword(trimmed_rest)
            || has_corroborating_marker(probe_text)
        {
            return Some(SignatureMatch {
                kind: SignatureKind::Pesd,
                version: extract_version_token(trimmed_rest),
                dialect_hint: infer_dialect_from_banner(trimmed_rest),
            });
        }
    }
    if let Some(rest) = strip_token_prefix_ci(line, "Creo Elements/Direct") {
        return Some(SignatureMatch {
            kind: SignatureKind::CreoElementsDirect,
            version: extract_version_token(rest),
            dialect_hint: infer_dialect_from_banner(rest),
        });
    }
    if let Some(rest) = strip_token_prefix_ci(line, "PE/SolidDesigner")
        .or_else(|| strip_token_prefix_ci(line, "SolidDesigner"))
    {
        if extract_version_token(rest).is_some()
            || has_cocreate_product_keyword(rest)
            || has_corroborating_marker(probe_text)
        {
            return Some(SignatureMatch {
                kind: SignatureKind::SolidDesigner,
                version: extract_version_token(rest),
                dialect_hint: infer_dialect_from_banner(rest),
            });
        }
    }
    if let Some(rest) = strip_token_prefix_ci(line, "CoCreate") {
        if has_cocreate_product_keyword(rest) {
            return Some(SignatureMatch {
                kind: SignatureKind::CoCreate,
                version: extract_version_token(rest),
                dialect_hint: infer_dialect_from_banner(rest),
            });
        }
    }
    if let Some(rest) = strip_token_prefix_ci(line, "OneSpace") {
        if contains_ascii_ci(rest, "designer")
            || contains_ascii_ci(rest, "modeling")
            || contains_ascii_ci(rest, "package")
            || contains_ascii_ci(rest, "bundle")
            || contains_ascii_ci(rest, "soliddesigner")
        {
            return Some(SignatureMatch {
                kind: SignatureKind::OneSpace,
                version: extract_version_token(rest),
                dialect_hint: infer_dialect_from_banner(rest),
            });
        }
    }
    if let Some(rest) = strip_token_prefix_ci(line, "SD_CONTENTS")
        .or_else(|| strip_token_prefix_ci(line, "BEGIN contents"))
        .or_else(|| strip_token_prefix_ci(line, "contents"))
    {
        if has_corroborating_marker(probe_text) {
            return Some(SignatureMatch {
                kind: SignatureKind::Contents,
                version: extract_version_token(rest),
                dialect_hint: infer_dialect_from_banner(rest),
            });
        }
    }
    if let Some(rest) = strip_token_prefix_ci(line, "pkg_header")
        .or_else(|| strip_token_prefix_ci(line, "PKG_HEADER"))
        .or_else(|| strip_token_prefix_ci(line, "pkg"))
    {
        if has_corroborating_marker(probe_text) {
            return Some(SignatureMatch {
                kind: SignatureKind::PkgRecord,
                version: extract_version_token(rest),
                dialect_hint: infer_dialect_from_banner(rest).or(Some(CoCreateDialect::Pkg)),
            });
        }
    }

    None
}

fn has_version_or_corroboration(rest: &str, probe_text: &str) -> bool {
    let trimmed = rest.trim_start_matches(['-', '_', '/', ':', ' ', '\t']);
    extract_version_token(trimmed).is_some()
        || has_cocreate_product_keyword(trimmed)
        || has_corroborating_marker(probe_text)
}

fn has_cocreate_product_keyword(text: &str) -> bool {
    const KEYWORDS: &[&str] = &[
        "soliddesigner",
        "onespace",
        "modeling",
        "designer",
        "package",
        "bundle",
        "part",
        "assembly",
        "content",
        "sdpc",
        "sdac",
        "drafting",
        "elements",
        "release",
        "version",
    ];
    KEYWORDS
        .iter()
        .any(|keyword| contains_ascii_ci(text, keyword))
}

fn has_corroborating_marker(probe_text: &str) -> bool {
    const MARKERS: &[&str] = &[
        "soliddesigner",
        "cocreate",
        "onespace",
        "creo elements/direct",
        "pesd",
        "sd-package",
        "sd-bundle",
        "sd-partcontent",
        "sd-assemblycontent",
        ".sdpc",
        ".sdac",
        "sd_version",
        "pkg_version",
        "sd_part",
        "sd_assembly",
    ];
    MARKERS
        .iter()
        .any(|marker| contains_ascii_ci(probe_text, marker))
}

fn infer_dialect_from_banner(text: &str) -> Option<CoCreateDialect> {
    if contains_ascii_ci(text, "bundle") || contains_ascii_ci(text, "bdl") {
        Some(CoCreateDialect::Bdl)
    } else if contains_ascii_ci(text, "sdac")
        || contains_ascii_ci(text, "assemblycontent")
        || contains_ascii_ci(text, "assembly content")
    {
        Some(CoCreateDialect::Sdac)
    } else if contains_ascii_ci(text, "sdpc")
        || contains_ascii_ci(text, "partcontent")
        || contains_ascii_ci(text, "part content")
    {
        Some(CoCreateDialect::Sdpc)
    } else if contains_ascii_ci(text, "package") || contains_ascii_ci(text, "pkg") {
        Some(CoCreateDialect::Pkg)
    } else {
        None
    }
}

/// Parses a `CoCreate` / Creo Elements/Direct package, bundle, or content stream
/// under `WorkBudget`.
pub(crate) fn parse_stream(bytes: &[u8], work: &WorkBudget) -> Result<ParsedStream, CodecError> {
    let Some(signature) = probe_header_signature(bytes) else {
        return Err(CodecError::WrongFormat(
            "input does not open with a Creo Elements/Direct (CoCreate) package or content header"
                .into(),
        ));
    };

    let mut metadata = StreamMetadata {
        version: signature.version.clone(),
        ..StreamMetadata::default()
    };
    let mut members: Vec<StreamMember> = Vec::new();
    let mut nodes: Vec<HierarchyNode> = Vec::new();
    let mut binary_payload_bytes: u64 = 0;
    let mut brep_record_count: u64 = 0;
    let mut relation_record_count: u64 = 0;
    let mut feature_record_count: u64 = 0;
    let mut drawing_record_count: u64 = 0;
    let mut preview_record_count: u64 = 0;
    let mut invalid_transform_count: u64 = 0;
    let mut noncanonical_notes: Vec<String> = Vec::new();
    let mut scan_capped = false;
    let mut saw_non_utf8 = false;
    let mut in_contents_block = signature.kind == SignatureKind::Contents;

    let body = strip_utf8_bom(bytes);
    let mut offset: usize = 0;
    let mut lines_scanned: usize = 0;

    while offset < body.len() {
        if !work.charge() || lines_scanned >= MAX_STREAM_SCAN_LINES {
            scan_capped = true;
            break;
        }
        lines_scanned = lines_scanned.checked_add(1).unwrap_or(lines_scanned);

        let Some(rest) = body.get(offset..) else {
            break;
        };
        let line_len = rest
            .iter()
            .position(|&b| b == b'\n')
            .map_or(rest.len(), |idx| idx.checked_add(1).unwrap_or(rest.len()));
        let Some(raw_line) = rest.get(..line_len) else {
            break;
        };
        let trimmed_bytes = trim_line_ending(raw_line);

        if is_binary_transition(trimmed_bytes) {
            binary_payload_bytes = binary_payload_bytes
                .checked_add(u64_from_index(rest.len()))
                .unwrap_or(binary_payload_bytes);
            break;
        }

        let line_cow = match std::str::from_utf8(trimmed_bytes) {
            Ok(text) => std::borrow::Cow::Borrowed(text),
            Err(_) => {
                if !saw_non_utf8 {
                    saw_non_utf8 = true;
                    noncanonical_notes.push(
                        "non-UTF-8 byte sequence encountered in ASCII header section".to_owned(),
                    );
                }
                String::from_utf8_lossy(trimmed_bytes)
            }
        };
        let line = line_cow.trim();
        offset = offset.checked_add(line_len).unwrap_or(body.len());

        if line.is_empty() {
            continue;
        }

        // First line banner may also carry inline product info.
        if lines_scanned == 1 {
            if metadata.product.is_none()
                && (contains_ascii_ci(line, "creo elements/direct")
                    || contains_ascii_ci(line, "cocreate")
                    || contains_ascii_ci(line, "onespace")
                    || contains_ascii_ci(line, "soliddesigner"))
            {
                metadata.product = Some(truncate_field(strip_comment_or_paren_prefix(line)));
            }
            continue;
        }

        let lower = line.to_ascii_lowercase();
        if lower == "begin_binary"
            || lower == "---binary---"
            || lower == "end_header"
            || lower == "data:"
            || lower == "binary_payload"
        {
            if let Some(tail) = body.get(offset..) {
                binary_payload_bytes = binary_payload_bytes
                    .checked_add(u64_from_index(tail.len()))
                    .unwrap_or(binary_payload_bytes);
            }
            break;
        }

        if let Some(member_header) = parse_framed_member_header(line) {
            let declared = member_header.declared_size;
            let available = u64_from_index(body.get(offset..).map_or(0, <[u8]>::len));
            let take_u64 = declared.min(available);
            if declared > available {
                noncanonical_notes.push(format!(
                    "framed member `{}` declares {declared} bytes but only {available} remain",
                    member_header.name
                ));
            }
            let take_usize = usize::try_from(take_u64).unwrap_or(0);
            let payload_slice = take_at(body, &mut offset, take_usize).unwrap_or_default();

            if payload_slice
                .iter()
                .take(64)
                .any(|&b| b == 0 || (b < 0x20 && !matches!(b, b'\t' | b'\r' | b'\n')))
            {
                binary_payload_bytes = binary_payload_bytes
                    .checked_add(take_u64)
                    .unwrap_or(binary_payload_bytes);
            }
            if matches!(
                member_header.kind,
                MemberKind::Brep | MemberKind::Part | MemberKind::Assembly
            ) {
                brep_record_count = brep_record_count
                    .checked_add(1)
                    .unwrap_or(brep_record_count);
            } else if member_header.kind == MemberKind::Relation {
                relation_record_count = relation_record_count
                    .checked_add(1)
                    .unwrap_or(relation_record_count);
            } else if member_header.kind == MemberKind::Feature {
                feature_record_count = feature_record_count
                    .checked_add(1)
                    .unwrap_or(feature_record_count);
            } else if member_header.kind == MemberKind::Drawing {
                drawing_record_count = drawing_record_count
                    .checked_add(1)
                    .unwrap_or(drawing_record_count);
            } else if member_header.kind == MemberKind::Preview {
                preview_record_count = preview_record_count
                    .checked_add(1)
                    .unwrap_or(preview_record_count);
            }

            if members.len() < MAX_RECORDED_MEMBERS {
                members.push(StreamMember {
                    name: member_header.name,
                    kind: member_header.kind,
                    declared_size: Some(declared),
                    actual_size: Some(take_u64),
                    parent: member_header.parent,
                    has_transform: false,
                });
            } else {
                scan_capped = true;
            }

            // Skip optional END_MEMBER line immediately following the payload.
            if let Some(after_end) = body.get(offset..).and_then(skip_optional_end_member) {
                offset = offset.checked_add(after_end).unwrap_or(body.len());
            }
            continue;
        }

        if lower == "contents"
            || lower == "contents:"
            || lower == "begin contents"
            || lower == "begin_contents"
            || lower == "sd_contents"
        {
            in_contents_block = true;
            continue;
        }
        if lower == "end contents" || lower == "end_contents" {
            in_contents_block = false;
            continue;
        }

        // Skip pure comment lines after banner.
        if line.starts_with('#') || line.starts_with(';') || line.starts_with("//") {
            continue;
        }

        if let Some(member) = parse_member_line(line, in_contents_block) {
            if members.len() < MAX_RECORDED_MEMBERS {
                members.push(member);
            } else {
                scan_capped = true;
            }
            continue;
        }

        if let Some(node_outcome) = parse_hierarchy_line(line) {
            if node_outcome.invalid_transform {
                invalid_transform_count = invalid_transform_count
                    .checked_add(1)
                    .unwrap_or(invalid_transform_count);
            }
            if nodes.len() < MAX_RECORDED_NODES {
                nodes.push(node_outcome.node);
            } else {
                scan_capped = true;
            }
            continue;
        }

        match classify_opaque_record_tag(&lower) {
            OpaqueRecordTag::Brep => {
                brep_record_count = brep_record_count
                    .checked_add(1)
                    .unwrap_or(brep_record_count);
                continue;
            }
            OpaqueRecordTag::Relation => {
                relation_record_count = relation_record_count
                    .checked_add(1)
                    .unwrap_or(relation_record_count);
                continue;
            }
            OpaqueRecordTag::Feature => {
                feature_record_count = feature_record_count
                    .checked_add(1)
                    .unwrap_or(feature_record_count);
                continue;
            }
            OpaqueRecordTag::Drawing => {
                drawing_record_count = drawing_record_count
                    .checked_add(1)
                    .unwrap_or(drawing_record_count);
                continue;
            }
            OpaqueRecordTag::Preview => {
                preview_record_count = preview_record_count
                    .checked_add(1)
                    .unwrap_or(preview_record_count);
                continue;
            }
            OpaqueRecordTag::None => {}
        }

        parse_metadata_line(line, &mut metadata);
    }

    let dialect = resolve_stream_dialect(&signature, &metadata, &members, &nodes);

    Ok(ParsedStream {
        signature,
        dialect,
        metadata,
        members,
        nodes,
        binary_payload_bytes,
        brep_record_count,
        relation_record_count,
        feature_record_count,
        drawing_record_count,
        preview_record_count,
        invalid_transform_count,
        noncanonical_notes,
        scan_capped,
    })
}

fn resolve_stream_dialect(
    signature: &SignatureMatch,
    metadata: &StreamMetadata,
    members: &[StreamMember],
    nodes: &[HierarchyNode],
) -> CoCreateDialect {
    if let Some(declared) = metadata.declared_container {
        return declared;
    }
    if let Some(hint) = signature.dialect_hint {
        return hint;
    }
    let has_bundle_members = members.len() > 1
        && members
            .iter()
            .any(|m| matches!(m.kind, MemberKind::Package | MemberKind::Drawing));
    if has_bundle_members {
        return CoCreateDialect::Bdl;
    }
    if let [single] = members {
        if single.kind == MemberKind::Assembly {
            return CoCreateDialect::Sdac;
        }
        if single.kind == MemberKind::Part {
            return CoCreateDialect::Sdpc;
        }
    }
    if nodes.iter().any(|n| n.kind == NodeKind::Assembly)
        && signature.kind == SignatureKind::Contents
    {
        return CoCreateDialect::Bdl;
    }
    CoCreateDialect::Pkg
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OpaqueRecordTag {
    None,
    Brep,
    Relation,
    Feature,
    Drawing,
    Preview,
}

fn classify_opaque_record_tag(lower_line: &str) -> OpaqueRecordTag {
    let trimmed = lower_line.trim_start_matches('(').trim_start();
    let tag = trimmed
        .split(|c: char| c.is_ascii_whitespace() || matches!(c, ':' | '=' | ')' | '('))
        .next()
        .unwrap_or("");
    match tag {
        "brep" | "solid_brep" | "sd_brep" | "topology" | "body" | "solid" | "shell"
        | "face_list" | "acis_body" | "geometry" => OpaqueRecordTag::Brep,
        "relation" | "relations" | "assembly_relation" | "mate" | "align" | "constraint"
        | "positioning" | "joint" => OpaqueRecordTag::Relation,
        "feature" | "features" | "direct_modeling" | "direct_edit" | "workplane" | "blend"
        | "chamfer" | "machining" | "sheetmetal" | "history" => OpaqueRecordTag::Feature,
        "drawing" | "annotation" | "sheet" | "mi_drawing" | "view2d" => OpaqueRecordTag::Drawing,
        "preview" | "thumbnail" | "icon" => OpaqueRecordTag::Preview,
        _ => OpaqueRecordTag::None,
    }
}

struct FramedMemberHeader {
    name: String,
    kind: MemberKind,
    declared_size: u64,
    parent: Option<String>,
}

fn parse_framed_member_header(line: &str) -> Option<FramedMemberHeader> {
    let rest = strip_token_prefix_ci(line, "BEGIN_MEMBER")?;
    let tokens = split_shell_tokens(rest);
    let name = tokens.first()?.clone();
    if name.is_empty() {
        return None;
    }
    let mut kind = infer_member_kind(&name, None);
    let mut declared_size: Option<u64> = None;
    let mut parent: Option<String> = None;
    for token in tokens.iter().skip(1) {
        if let Some((k, v)) = token.split_once('=') {
            match k.to_ascii_lowercase().as_str() {
                "size" | "bytes" | "len" => {
                    if let Ok(parsed) = v.parse::<u64>() {
                        declared_size = Some(parsed);
                    }
                }
                "type" | "kind" => {
                    kind = infer_member_kind(&name, Some(v));
                }
                "parent" if !v.is_empty() => {
                    parent = Some(truncate_field(v));
                }
                _ => {}
            }
        } else if declared_size.is_none() {
            if let Ok(parsed) = token.parse::<u64>() {
                declared_size = Some(parsed);
            } else {
                kind = infer_member_kind(&name, Some(token));
            }
        }
    }
    Some(FramedMemberHeader {
        name: truncate_field(&name),
        kind,
        declared_size: declared_size?,
        parent,
    })
}

fn skip_optional_end_member(rest: &[u8]) -> Option<usize> {
    let mut pos = 0;
    while rest.get(pos).is_some_and(|&b| b == b'\r' || b == b'\n') {
        pos = pos.checked_add(1)?;
    }
    let slice = rest.get(pos..)?;
    let line_len = slice
        .iter()
        .position(|&b| b == b'\n')
        .map_or(slice.len(), |idx| idx.checked_add(1).unwrap_or(slice.len()));
    let trimmed = std::str::from_utf8(trim_line_ending(slice.get(..line_len)?))
        .ok()?
        .trim();
    if trimmed.eq_ignore_ascii_case("END_MEMBER") {
        pos.checked_add(line_len)
    } else {
        None
    }
}

fn strip_keyword_ws_ci<'a>(line: &'a str, keyword: &str) -> Option<&'a str> {
    let head = line.get(..keyword.len())?;
    if !head.eq_ignore_ascii_case(keyword) {
        return None;
    }
    let rest = line.get(keyword.len()..)?;
    if rest.starts_with(char::is_whitespace) {
        Some(rest.trim_start())
    } else {
        None
    }
}

fn parse_member_line(line: &str, in_contents_block: bool) -> Option<StreamMember> {
    let cleaned = strip_outer_parens(line);
    if let Some(rest) = strip_keyword_ws_ci(cleaned, "member")
        .or_else(|| strip_keyword_ws_ci(cleaned, "entry"))
        .or_else(|| strip_keyword_ws_ci(cleaned, "entry:"))
        .or_else(|| strip_keyword_ws_ci(cleaned, "file"))
    {
        return parse_member_fields(rest.trim_start_matches(':').trim());
    }
    if in_contents_block && line.contains('|') {
        return parse_pipe_member(line);
    }
    None
}

fn parse_pipe_member(line: &str) -> Option<StreamMember> {
    let parts: Vec<&str> = line.split('|').map(str::trim).collect();
    let Some(&first) = parts.first() else {
        return None;
    };
    if parts.len() < 2 || first.is_empty() {
        return None;
    }
    let name = truncate_field(first);
    let kind_str = parts.get(1).copied();
    let declared_size = parts.get(2).and_then(|s| s.parse::<u64>().ok());
    let parent = parts
        .get(3)
        .filter(|s| !s.is_empty())
        .map(|s| truncate_field(s));
    Some(StreamMember {
        kind: infer_member_kind(&name, kind_str),
        name,
        declared_size,
        actual_size: None,
        parent,
        has_transform: false,
    })
}

fn parse_member_fields(rest: &str) -> Option<StreamMember> {
    if rest.contains('|') {
        return parse_pipe_member(rest);
    }
    let tokens = split_shell_tokens(rest);
    if tokens.is_empty() {
        return None;
    }
    let mut name: Option<String> = None;
    let mut kind_str: Option<String> = None;
    let mut declared_size: Option<u64> = None;
    let mut parent: Option<String> = None;
    let mut has_transform = false;

    let mut idx = 0;
    while let Some(token) = tokens.get(idx) {
        if let Some(keyword) = token.strip_prefix(':') {
            if let Some(val) = tokens.get(idx.checked_add(1).unwrap_or(tokens.len())) {
                match keyword.to_ascii_lowercase().as_str() {
                    "name" | "path" | "file" => name = Some(truncate_field(val)),
                    "type" | "kind" => kind_str = Some(val.clone()),
                    "size" | "bytes" => declared_size = val.parse::<u64>().ok(),
                    "parent" => parent = Some(truncate_field(val)),
                    "transform" | "translate" => has_transform = true,
                    _ => {}
                }
                idx = idx.checked_add(2).unwrap_or(tokens.len());
                continue;
            }
        }
        if let Some((k, v)) = token.split_once('=') {
            match k.to_ascii_lowercase().as_str() {
                "name" | "path" | "file" => name = Some(truncate_field(v)),
                "type" | "kind" => kind_str = Some(v.to_owned()),
                "size" | "bytes" => declared_size = v.parse::<u64>().ok(),
                "parent" => parent = Some(truncate_field(v)),
                "transform" | "translate" => has_transform = true,
                _ => {}
            }
        } else if name.is_none() {
            name = Some(truncate_field(token));
        } else if kind_str.is_none() && token.parse::<u64>().is_err() {
            kind_str = Some(token.clone());
        } else if declared_size.is_none() {
            declared_size = token.parse::<u64>().ok();
        }
        idx = idx.checked_add(1).unwrap_or(tokens.len());
    }

    let name = name?;
    if name.is_empty() {
        return None;
    }
    let kind = infer_member_kind(&name, kind_str.as_deref());
    Some(StreamMember {
        name,
        kind,
        declared_size,
        actual_size: None,
        parent,
        has_transform,
    })
}

struct ParsedNodeOutcome {
    node: HierarchyNode,
    invalid_transform: bool,
}

fn parse_hierarchy_line(line: &str) -> Option<ParsedNodeOutcome> {
    let cleaned = strip_outer_parens(line);
    let (kind, rest) = if let Some(r) = strip_keyword_ws_ci(cleaned, "part") {
        (NodeKind::Part, r)
    } else if let Some(r) = strip_keyword_ws_ci(cleaned, "assembly") {
        (NodeKind::Assembly, r)
    } else {
        let r = strip_keyword_ws_ci(cleaned, "instance")
            .or_else(|| strip_keyword_ws_ci(cleaned, "occurrence"))?;
        (NodeKind::Instance, r)
    };
    let rest = rest.trim();
    if rest.is_empty() || rest.starts_with('=') {
        return None;
    }
    if rest.starts_with(':') && !rest.starts_with(":id") && !rest.starts_with(":name") {
        return None;
    }

    let tokens = split_shell_tokens(rest);
    if tokens.is_empty() {
        return None;
    }
    let mut id: Option<String> = None;
    let mut name: Option<String> = None;
    let mut parent: Option<String> = None;
    let mut target_ref: Option<String> = None;
    let mut transform: Option<Vec<f64>> = None;
    let mut invalid_transform = false;

    let mut idx = 0;
    while let Some(token) = tokens.get(idx) {
        if let Some(keyword) = token.strip_prefix(':') {
            if let Some(val) = tokens.get(idx.checked_add(1).unwrap_or(tokens.len())) {
                match keyword.to_ascii_lowercase().as_str() {
                    "id" => id = Some(truncate_field(val)),
                    "name" => name = Some(truncate_field(val)),
                    "parent" => parent = Some(truncate_field(val)),
                    "ref" | "target" => target_ref = Some(truncate_field(val)),
                    "translate" => match parse_floats(val, &[3]) {
                        Some(vals) => transform = Some(vals),
                        None => invalid_transform = true,
                    },
                    "transform" | "matrix" => match parse_floats(val, &[3, 12, 16]) {
                        Some(vals) => transform = Some(vals),
                        None => invalid_transform = true,
                    },
                    _ => {}
                }
                idx = idx.checked_add(2).unwrap_or(tokens.len());
                continue;
            }
        }
        if let Some((k, v)) = token.split_once('=') {
            match k.to_ascii_lowercase().as_str() {
                "id" => id = Some(truncate_field(v)),
                "name" => name = Some(truncate_field(v)),
                "parent" => parent = Some(truncate_field(v)),
                "ref" | "target" => target_ref = Some(truncate_field(v)),
                "translate" => match parse_floats(v, &[3]) {
                    Some(vals) => transform = Some(vals),
                    None => invalid_transform = true,
                },
                "transform" | "matrix" => match parse_floats(v, &[3, 12, 16]) {
                    Some(vals) => transform = Some(vals),
                    None => invalid_transform = true,
                },
                _ => {}
            }
        } else if id.is_none() {
            id = Some(truncate_field(token));
        }
        idx = idx.checked_add(1).unwrap_or(tokens.len());
    }

    let id = id.or_else(|| name.clone())?;
    if id.is_empty() {
        return None;
    }
    Some(ParsedNodeOutcome {
        node: HierarchyNode {
            id,
            kind,
            name,
            parent,
            target_ref,
            transform,
        },
        invalid_transform,
    })
}

fn parse_floats(raw: &str, allowed_counts: &[usize]) -> Option<Vec<f64>> {
    let mut vals = Vec::new();
    for piece in raw.split(|c: char| c.is_ascii_whitespace() || c == ',') {
        if piece.is_empty() {
            continue;
        }
        let parsed = piece.parse::<f64>().ok()?;
        if !parsed.is_finite() {
            return None;
        }
        vals.push(parsed);
        if vals.len() > 16 {
            return None;
        }
    }
    if allowed_counts.contains(&vals.len()) {
        Some(vals)
    } else {
        None
    }
}

fn parse_metadata_line(line: &str, metadata: &mut StreamMetadata) {
    let cleaned = strip_outer_parens(line);
    let Some((raw_key, raw_val)) = split_key_value(cleaned) else {
        return;
    };
    let key = raw_key.trim().trim_start_matches(':').to_ascii_lowercase();
    let val = unquote(raw_val.trim());
    if val.is_empty() {
        return;
    }
    let val = truncate_field(val);
    match key.as_str() {
        "product" | "application" | "creator" | "generator" | "system" => {
            if metadata.product.is_none() {
                metadata.product = Some(val);
            }
        }
        "version" | "format_version" | "pkg_version" | "sd_version" => {
            if metadata.version.is_none() {
                metadata.version = Some(val);
            }
        }
        "release" | "sd_release" | "build" => {
            if metadata.release.is_none() {
                metadata.release = Some(val);
            }
        }
        "type" | "kind" | "container" | "format" | "content_type" => {
            if metadata.declared_container.is_none() {
                metadata.declared_container = parse_container_type(&val);
            }
        }
        "units" | "unit" | "length_unit" | "length_units" => {
            if metadata.units.is_none() {
                metadata.units = Some(normalize_units(&val));
            }
        }
        "encoding" | "charset" => {
            if metadata.encoding.is_none() {
                metadata.encoding = Some(val);
            }
        }
        "author" | "user" | "created_by" | "owner" => {
            if metadata.author.is_none() {
                metadata.author = Some(val);
            }
        }
        "created" | "date" | "timestamp" | "creation_date" => {
            if metadata.created.is_none() {
                metadata.created = Some(val);
            }
        }
        "modified" | "modified_date" | "last_modified" => {
            if metadata.modified.is_none() {
                metadata.modified = Some(val);
            }
        }
        "title" | "description" => {
            if metadata.title.is_none() {
                metadata.title = Some(val);
            }
        }
        "model_name" | "part_name" | "assembly_name" | "name" => {
            if metadata.model_name.is_none() {
                metadata.model_name = Some(val);
            }
        }
        "part_number" | "doc_id" => {
            if metadata.part_number.is_none() {
                metadata.part_number = Some(val);
            }
        }
        "revision" | "rev" => {
            if metadata.revision.is_none() {
                metadata.revision = Some(val);
            }
        }
        "system_id" | "sys_id" | "uid" if metadata.system_id.is_none() => {
            metadata.system_id = Some(val);
        }
        _ => {}
    }
}

fn parse_container_type(val: &str) -> Option<CoCreateDialect> {
    let lower = val.to_ascii_lowercase();
    match lower.as_str() {
        "pkg" | "package" | "sd-package" | "sd_package" => Some(CoCreateDialect::Pkg),
        "bdl" | "bundle" | "sd-bundle" | "sd_bundle" => Some(CoCreateDialect::Bdl),
        "sdpc" | "part" | "part_content" | "sd-partcontent" | "sd_part" => {
            Some(CoCreateDialect::Sdpc)
        }
        "sdac" | "assembly" | "assembly_content" | "sd-assemblycontent" | "sd_assembly" => {
            Some(CoCreateDialect::Sdac)
        }
        _ => None,
    }
}

fn normalize_units(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "mm" | "millimeter" | "millimeters" | "millimetre" | "millimetres" => {
            "millimeters".to_owned()
        }
        "cm" | "centimeter" | "centimeters" | "centimetre" | "centimetres" => {
            "centimeters".to_owned()
        }
        "m" | "meter" | "meters" | "metre" | "metres" => "meters".to_owned(),
        "in" | "inch" | "inches" => "inches".to_owned(),
        "ft" | "foot" | "feet" => "feet".to_owned(),
        other => other.to_owned(),
    }
}

pub(crate) fn infer_member_kind(name: &str, declared_type: Option<&str>) -> MemberKind {
    if let Some(kind) = declared_type {
        let lower = kind.trim().to_ascii_lowercase();
        if lower.contains("sdpc") || lower == "part" || lower == "part_content" {
            return MemberKind::Part;
        }
        if lower.contains("sdac") || lower == "assembly" || lower == "assembly_content" {
            return MemberKind::Assembly;
        }
        if lower.contains("bdl") || lower == "bundle" {
            return MemberKind::Bundle;
        }
        if lower.contains("pkg") || lower == "package" {
            return MemberKind::Package;
        }
        if lower.contains("brep") || lower.contains("solid") || lower.contains("geom") {
            return MemberKind::Brep;
        }
        if lower.contains("draw") || lower.contains("annot") || lower == "mi" {
            return MemberKind::Drawing;
        }
        if lower.contains("feat") || lower.contains("direct") || lower.contains("workplane") {
            return MemberKind::Feature;
        }
        if lower.contains("rel") || lower.contains("mate") || lower.contains("constraint") {
            return MemberKind::Relation;
        }
        if lower.contains("thumb") || lower.contains("preview") || lower.contains("icon") {
            return MemberKind::Preview;
        }
        if lower.contains("meta") || lower.contains("prop") || lower.contains("info") {
            return MemberKind::Metadata;
        }
    }
    let ext = std::path::Path::new(name)
        .extension()
        .and_then(|value| value.to_str())
        .map(str::to_ascii_lowercase);
    if let Some(ext_str) = ext.as_deref() {
        match ext_str {
            "sdpc" => return MemberKind::Part,
            "sdac" => return MemberKind::Assembly,
            "bdl" => return MemberKind::Bundle,
            "pkg" => return MemberKind::Package,
            "mi" | "drw" | "ann" => return MemberKind::Drawing,
            "png" | "jpg" | "jpeg" | "bmp" => return MemberKind::Preview,
            "txt" | "xml" => return MemberKind::Metadata,
            _ => {}
        }
    }
    let lower_name = name.to_ascii_lowercase();
    if lower_name.contains("brep") || lower_name.contains("solid") {
        MemberKind::Brep
    } else if lower_name.contains("contents") || lower_name.contains("info") {
        MemberKind::Metadata
    } else {
        MemberKind::Other
    }
}

pub(crate) fn push_noncanonical_losses(
    notes: &[String],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    for note in notes {
        losses.push(CoCreateLossCode::ContainerNoncanonical.note(note.clone()));
    }
}

fn strip_utf8_bom(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes)
}

fn skip_leading_ascii_ws(mut bytes: &[u8]) -> &[u8] {
    while let Some((&first, rest)) = bytes.split_first() {
        if first.is_ascii_whitespace() {
            bytes = rest;
        } else {
            break;
        }
    }
    bytes
}

fn first_nonempty_line(bytes: &[u8]) -> Option<&[u8]> {
    let mut rest = bytes;
    while !rest.is_empty() {
        let len = rest
            .iter()
            .position(|&b| b == b'\n')
            .map_or(rest.len(), |idx| idx.checked_add(1).unwrap_or(rest.len()));
        let line = trim_line_ending(rest.get(..len)?);
        if !line.iter().all(u8::is_ascii_whitespace) {
            return Some(line);
        }
        rest = rest.get(len..)?;
    }
    None
}

fn trim_line_ending(mut bytes: &[u8]) -> &[u8] {
    if let Some(stripped) = bytes.strip_suffix(b"\n") {
        bytes = stripped;
    }
    if let Some(stripped) = bytes.strip_suffix(b"\r") {
        bytes = stripped;
    }
    bytes
}

fn is_binary_transition(line: &[u8]) -> bool {
    line.iter()
        .any(|&b| b == 0 || (b < 0x20 && !matches!(b, b'\t' | b'\r' | b'\n')))
}

fn ascii_header_preview(bytes: &[u8]) -> String {
    let mut out = String::new();
    for &b in bytes {
        if b == 0 || (b < 0x20 && !matches!(b, b'\t' | b'\r' | b'\n')) {
            break;
        }
        if b.is_ascii() {
            out.push(char::from(b));
        } else {
            out.push(' ');
        }
    }
    out
}

fn strip_comment_or_paren_prefix(raw: &str) -> &str {
    let mut s = raw.trim();
    if let Some(rest) = s.strip_prefix('#').or_else(|| s.strip_prefix('%')) {
        s = rest.trim_start();
    }
    if let Some(rest) = s.strip_prefix('(') {
        s = rest.trim_start();
    }
    s
}

fn strip_outer_parens(raw: &str) -> &str {
    let trimmed = raw.trim();
    if let Some(inner) = trimmed
        .strip_prefix('(')
        .and_then(|rest| rest.strip_suffix(')'))
    {
        inner.trim()
    } else {
        trimmed
    }
}

fn strip_token_prefix<'a>(line: &'a str, prefix: &str) -> Option<&'a str> {
    let rest = line.strip_prefix(prefix)?;
    if rest.is_empty()
        || rest.starts_with(|c: char| {
            c.is_ascii_whitespace() || matches!(c, '-' | '_' | '/' | ':' | ')' | '=')
        })
    {
        Some(rest)
    } else {
        None
    }
}

fn strip_token_prefix_ci<'a>(line: &'a str, prefix: &str) -> Option<&'a str> {
    let head = line.get(..prefix.len())?;
    if !head.eq_ignore_ascii_case(prefix) {
        return None;
    }
    let rest = line.get(prefix.len()..)?;
    if rest.is_empty()
        || rest.starts_with(|c: char| {
            c.is_ascii_whitespace() || matches!(c, '-' | '_' | '/' | ':' | ')' | '=')
        })
    {
        Some(rest)
    } else {
        None
    }
}

fn contains_ascii_ci(haystack: &str, needle: &str) -> bool {
    haystack
        .to_ascii_lowercase()
        .contains(&needle.to_ascii_lowercase())
}

fn extract_version_token(rest: &str) -> Option<String> {
    for raw in rest
        .split(|c: char| c.is_ascii_whitespace() || matches!(c, '(' | ')' | ',' | ';' | ':' | '='))
    {
        let token = raw.trim_start_matches(['v', 'V', 'r', 'R']);
        if token.is_empty() {
            continue;
        }
        let first_digit = token.as_bytes().first().is_some_and(u8::is_ascii_digit);
        let valid_chars = token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-' || b == b'_');
        if first_digit && valid_chars {
            return Some(truncate_field(token));
        }
    }
    None
}

fn split_key_value(line: &str) -> Option<(&str, &str)> {
    if let Some((k, v)) = line.split_once(':') {
        if !k.trim().is_empty() && !k.contains(' ') {
            return Some((k, v));
        }
    }
    if let Some((k, v)) = line.split_once('=') {
        if !k.trim().is_empty() && !k.contains(' ') {
            return Some((k, v));
        }
    }
    // Lisp-style `(:key "value")` after outer parens stripped -> `:key "value"`
    if let Some(rest) = line.strip_prefix(':') {
        let mut parts = rest.splitn(2, char::is_whitespace);
        let k = parts.next()?;
        let v = parts.next()?.trim();
        if !k.is_empty() && !v.is_empty() {
            return Some((k, v));
        }
    }
    None
}

fn split_shell_tokens(input: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut quote_char = '"';
    for ch in input.chars() {
        if in_quotes {
            if ch == quote_char {
                in_quotes = false;
            } else {
                current.push(ch);
            }
        } else if ch == '"' || ch == '\'' {
            in_quotes = true;
            quote_char = ch;
        } else if ch.is_ascii_whitespace() {
            if !current.is_empty() {
                tokens.push(std::mem::take(&mut current));
            }
        } else {
            current.push(ch);
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

fn unquote(raw: &str) -> &str {
    raw.strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .or_else(|| raw.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
        .unwrap_or(raw)
}

fn truncate_field(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.len() <= MAX_FIELD_LEN {
        return trimmed.to_owned();
    }
    let mut end = MAX_FIELD_LEN;
    while end > 0 && !trimmed.is_char_boundary(end) {
        let Some(next) = end.checked_sub(1) else {
            break;
        };
        end = next;
    }
    trimmed.get(..end).unwrap_or_default().to_owned()
}
