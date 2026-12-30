// SPDX-License-Identifier: Apache-2.0
//! Bounded `TopSolid` metadata extraction from XML manifests/headers/properties,
//! OPC core properties, UTF-8 / UTF-16LE text metadata records, and OLE2
//! `\x05SummaryInformation` / `\x05DocumentSummaryInformation` streams.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::bytes;
use cadmpeg_core::decode::{View, WorkBudget};
use cadmpeg_core::CodecError;
use roxmltree::{Document, ParsingOptions};

// resource-cap: MAX_XML_NODES = 2
const MAX_XML_NODES: u32 = 32_768;

// resource-cap: MAX_METADATA_VALUE_CHARS = 1
const MAX_METADATA_VALUE_CHARS: usize = 256;

// resource-cap: MAX_UTF16_SCAN_BYTES = 2
const MAX_UTF16_SCAN_BYTES: usize = 256 * 1024;

// resource-cap: MAX_TEXT_SCAN_BYTES = 2
const MAX_TEXT_SCAN_BYTES: usize = 1024 * 1024;

// resource-cap: MAX_OLE_PROPERTIES = 2
const MAX_OLE_PROPERTIES: usize = 64;

/// Subsystem markers observed across `TopSolid` XML manifests, member paths,
/// CFB streams, and binary stream bodies.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SubsystemFlags(u8);

impl SubsystemFlags {
    const FEATURE_TREE: u8 = 1 << 0;
    const BREP: u8 = 1 << 1;
    const PARASOLID: u8 = 1 << 2;
    const ASSEMBLY_CONSTRAINTS: u8 = 1 << 3;
    const PDM_PROPERTIES: u8 = 1 << 4;
    const PREVIEW: u8 = 1 << 5;
    const ASSEMBLY_DOCUMENT: u8 = 1 << 6;
    const PART_DOCUMENT: u8 = 1 << 7;

    pub(crate) const fn has_feature_tree(self) -> bool {
        (self.0 & Self::FEATURE_TREE) != 0
    }

    pub(crate) const fn has_brep(self) -> bool {
        (self.0 & Self::BREP) != 0
    }

    pub(crate) const fn has_parasolid(self) -> bool {
        (self.0 & Self::PARASOLID) != 0
    }

    pub(crate) const fn has_assembly_constraints(self) -> bool {
        (self.0 & Self::ASSEMBLY_CONSTRAINTS) != 0
    }

    pub(crate) const fn has_pdm_properties(self) -> bool {
        (self.0 & Self::PDM_PROPERTIES) != 0
    }

    pub(crate) const fn has_preview(self) -> bool {
        (self.0 & Self::PREVIEW) != 0
    }

    pub(crate) const fn has_assembly_document(self) -> bool {
        (self.0 & Self::ASSEMBLY_DOCUMENT) != 0
    }

    pub(crate) const fn has_part_document(self) -> bool {
        (self.0 & Self::PART_DOCUMENT) != 0
    }

    pub(crate) fn set_feature_tree(&mut self) {
        self.0 |= Self::FEATURE_TREE;
    }

    pub(crate) fn set_brep(&mut self) {
        self.0 |= Self::BREP;
    }

    pub(crate) fn set_parasolid(&mut self) {
        self.0 |= Self::PARASOLID;
    }

    pub(crate) fn set_assembly_constraints(&mut self) {
        self.0 |= Self::ASSEMBLY_CONSTRAINTS;
    }

    pub(crate) fn set_pdm_properties(&mut self) {
        self.0 |= Self::PDM_PROPERTIES;
    }

    pub(crate) fn set_preview(&mut self) {
        self.0 |= Self::PREVIEW;
    }

    pub(crate) fn set_assembly_document(&mut self) {
        self.0 |= Self::ASSEMBLY_DOCUMENT;
    }

    pub(crate) fn set_part_document(&mut self) {
        self.0 |= Self::PART_DOCUMENT;
    }
}

/// Document-level header, application, author, title, and PDM metadata
/// extracted from `TopSolid` containers.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct TopSolidMetadata {
    pub(crate) version: Option<String>,
    pub(crate) application: Option<String>,
    pub(crate) author: Option<String>,
    pub(crate) title: Option<String>,
    pub(crate) subject: Option<String>,
    pub(crate) company: Option<String>,
    pub(crate) comments: Option<String>,
    pub(crate) keywords: Option<String>,
    pub(crate) document_type: Option<String>,
    pub(crate) document_id: Option<String>,
    pub(crate) units: Option<String>,
    pub(crate) pdm_part_number: Option<String>,
    pub(crate) pdm_revision: Option<String>,
    pub(crate) pdm_state: Option<String>,
    pub(crate) pdm_project: Option<String>,
}

const FEATURE_TREE_MARKERS: &[&[u8]] = &[
    b"FeatureTree",
    b"OperationTree",
    b"TopSolid.Cad.Design",
    b"DesignOperation",
    b"ParametricHistory",
    b"SketchOperation",
];

const BREP_MARKERS: &[&[u8]] = &[
    b"BrepData",
    b"TopSolidBrep",
    b"TopSolid.Kernel",
    b"SolidBody",
    b"TopologyBody",
];

const ASSEMBLY_CONSTRAINT_MARKERS: &[&[u8]] = &[
    b"AssemblyConstraints",
    b"TopSolid.Cad.Assembly",
    b"ComponentOccurrence",
    b"AssemblyConstraint",
    b"MateConstraint",
    b"SubAssembly",
];

const PDM_MARKERS: &[&[u8]] = &[
    b"PdmProperties",
    b"TopSolid.Pdm",
    b"PdmMetadata",
    b"PartNumber",
    b"DocumentRevision",
    b"LifecycleState",
];

const ASSEMBLY_DOC_MARKERS: &[&[u8]] = &[
    b"TopAsm",
    b"AssemblyDocument",
    b"TopSolid.Cad.Assembly",
    b"DocumentType=Assembly",
    b"DocumentType: Assembly",
];

const PART_DOC_MARKERS: &[&[u8]] = &[
    b"TopPrt",
    b"PartDocument",
    b"TopSolid.Cad.Design",
    b"DocumentType=Part",
    b"DocumentType: Part",
];

/// Checks whether a byte prefix looks like `TopSolid` XML manifest/document metadata
/// and contains no foreign CAD/office XML signatures.
pub(crate) fn looks_like_topsolid_xml_prefix(bytes: &[u8]) -> bool {
    let head = decode_prefix_text(bytes);
    if head.is_empty() {
        return false;
    }
    let lower = head.to_ascii_lowercase();
    if contains_foreign_xml_marker(&lower) {
        return false;
    }
    if !lower.contains('<') {
        return false;
    }
    lower.contains("topsolid")
        || lower.contains("missler")
        || lower.contains("topprt")
        || lower.contains("topasm")
}

/// Checks whether a byte prefix looks like `TopSolid` text/binary header metadata
/// inside a package member.
pub(crate) fn looks_like_topsolid_member_prefix(bytes: &[u8]) -> bool {
    if looks_like_topsolid_xml_prefix(bytes) {
        return true;
    }
    let cap = bytes.len().min(4096);
    let head = &bytes[..cap];
    let lower_ascii: String = head
        .iter()
        .filter(|&&b| (0x20..=0x7e).contains(&b) || b == b'\n' || b == b'\r' || b == b'\t')
        .map(|&b| char::from(b.to_ascii_lowercase()))
        .collect();
    if contains_foreign_xml_marker(&lower_ascii) {
        return false;
    }
    lower_ascii.contains("topsolid.cad")
        || lower_ascii.contains("topsolid.kernel")
        || lower_ascii.contains("topsolid.pdm")
        || lower_ascii.contains("missler.topsolid")
        || lower_ascii.contains("missler topsolid")
        || lower_ascii.contains("topsolid 7")
        || lower_ascii.contains("topsolid7")
        || lower_ascii.contains("topsolid v7")
}

fn contains_foreign_xml_marker(lower: &str) -> bool {
    lower.contains("schemas.autodesk.com/dwf")
        || lower.contains("dwf:manifest")
        || lower.contains("3ds.com/xsd/3dxml")
        || lower.contains("model_3dxml")
        || lower.contains("freecad")
        || lower.contains("spaceclaim")
        || lower.contains("schemas.openxmlformats.org/wordprocessingml")
        || lower.contains("schemas.openxmlformats.org/spreadsheetml")
        || lower.contains("schemas.openxmlformats.org/presentationml")
        || lower.contains("schemas.microsoft.com/3dmanufacturing")
        || lower.contains("schemas.microsoft.com/xps")
        || lower.contains("shapr3d")
}

fn decode_prefix_text(bytes: &[u8]) -> String {
    let cap = bytes.len().min(4096);
    let slice = &bytes[..cap];
    let stripped = slice.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(slice);
    String::from_utf8_lossy(stripped).into_owned()
}

/// Parses a bounded `TopSolid` XML manifest, header, property sheet, or OPC
/// `docProps/core.xml` document, populating `meta` and `flags`.
pub(crate) fn parse_xml_document(
    budget: &WorkBudget,
    bytes: &[u8],
    meta: &mut TopSolidMetadata,
    flags: &mut SubsystemFlags,
) -> Result<bool, CodecError> {
    let text = decode_xml_text(bytes)?;
    let options = ParsingOptions {
        allow_dtd: false,
        nodes_limit: MAX_XML_NODES,
        ..ParsingOptions::default()
    };
    let doc = Document::parse_with_options(&text, options)
        .map_err(|error| CodecError::Malformed(format!("TopSolid XML parse error: {error}")))?;

    let mut nodes_visited = 0u32;
    let mut capped = false;
    for node in doc.descendants() {
        let Some(next_visited) = nodes_visited.checked_add(1) else {
            capped = true;
            break;
        };
        nodes_visited = next_visited;
        if nodes_visited > MAX_XML_NODES || !budget.charge() {
            capped = true;
            break;
        }
        if !node.is_element() {
            continue;
        }
        let tag = node.tag_name().name();
        let tag_lower = tag.to_ascii_lowercase();

        classify_xml_tag(&tag_lower, flags);

        for attr in node.attributes() {
            let attr_key = normalize_key(attr.name());
            let attr_val = sanitize_value(attr.value());
            if !attr_val.is_empty() {
                apply_field(&attr_key, &attr_val, meta, flags);
            }
        }

        // Handle `<Property Name="..." Value="..."/>` and `<Property name="...">text</Property>`.
        if matches!(
            tag_lower.as_str(),
            "property" | "pdmproperty" | "attribute" | "meta"
        ) {
            let prop_name = node
                .attribute("name")
                .or_else(|| node.attribute("Name"))
                .or_else(|| node.attribute("key"))
                .or_else(|| node.attribute("Key"));
            let prop_val = node
                .attribute("value")
                .or_else(|| node.attribute("Value"))
                .or_else(|| node.text());
            if let (Some(name), Some(val)) = (prop_name, prop_val) {
                let key = normalize_key(name);
                let val = sanitize_value(val);
                if !val.is_empty() {
                    apply_field(&key, &val, meta, flags);
                }
            }
            flags.set_pdm_properties();
            continue;
        }

        if let Some(raw_text) = node.text() {
            let val = sanitize_value(raw_text);
            if !val.is_empty() {
                let key = normalize_key(tag);
                apply_field(&key, &val, meta, flags);
            }
        }
    }

    Ok(capped)
}

fn decode_xml_text(bytes: &[u8]) -> Result<String, CodecError> {
    if let Some(rest) = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]) {
        return std::str::from_utf8(rest)
            .map(str::to_owned)
            .map_err(|_| CodecError::Malformed("TopSolid XML is not valid UTF-8".to_owned()));
    }
    if let Some(rest) = bytes.strip_prefix(&[0xff, 0xfe]) {
        let mut units = Vec::with_capacity(rest.len() / 2);
        let mut offset = 0usize;
        while let Some(unit) = View::u16_le_at(rest, offset) {
            units.push(unit);
            let Some(next) = offset.checked_add(2) else {
                break;
            };
            offset = next;
        }
        return String::from_utf16(&units)
            .map_err(|_| CodecError::Malformed("TopSolid XML is not valid UTF-16LE".to_owned()));
    }
    if let Some(rest) = bytes.strip_prefix(&[0xfe, 0xff]) {
        let mut units = Vec::with_capacity(rest.len() / 2);
        let mut offset = 0usize;
        while let Some(unit) = View::u16_be_at(rest, offset) {
            units.push(unit);
            let Some(next) = offset.checked_add(2) else {
                break;
            };
            offset = next;
        }
        return String::from_utf16(&units)
            .map_err(|_| CodecError::Malformed("TopSolid XML is not valid UTF-16BE".to_owned()));
    }
    std::str::from_utf8(bytes)
        .map(str::to_owned)
        .map_err(|_| CodecError::Malformed("TopSolid XML is not valid UTF-8".to_owned()))
}

fn classify_xml_tag(tag_lower: &str, flags: &mut SubsystemFlags) {
    match tag_lower {
        "assemblydocument" | "topasm" | "assembly" => {
            flags.set_assembly_document();
        }
        "partdocument" | "topprt" | "designdocument" => {
            flags.set_part_document();
        }
        "assemblyconstraints" | "constraints" | "constraint" | "occurrences" | "occurrence" => {
            flags.set_assembly_constraints();
        }
        "featuretree" | "features" | "operations" | "operationtree" | "history" => {
            flags.set_feature_tree();
        }
        "brep" | "brepdata" | "bodies" | "solidbody" => {
            flags.set_brep();
        }
        "parasolid" | "parasolidbody" | "parasolidtransmit" => {
            flags.set_parasolid();
            flags.set_brep();
        }
        "pdmproperties" | "pdm" | "pdmmetadata" => {
            flags.set_pdm_properties();
        }
        "preview" | "thumbnail" => {
            flags.set_preview();
        }
        _ => {}
    }
}

/// Scans a raw binary or text payload slice for `TopSolid` subsystem markers and
/// bounded ASCII/UTF-8 and UTF-16LE `Key=Value` metadata pairs.
pub(crate) fn scan_payload_metadata(
    slice: &[u8],
    meta: &mut TopSolidMetadata,
    flags: &mut SubsystemFlags,
) {
    let capped = &slice[..slice.len().min(MAX_TEXT_SCAN_BYTES)];
    scan_subsystem_markers(capped, flags);
    extract_ascii_metadata(capped, meta, flags);
    extract_utf16le_metadata(capped, meta, flags);
}

pub(crate) fn scan_subsystem_markers(slice: &[u8], flags: &mut SubsystemFlags) {
    if contains_any(slice, FEATURE_TREE_MARKERS) {
        flags.set_feature_tree();
    }
    if contains_any(slice, BREP_MARKERS) {
        flags.set_brep();
    }
    if contains_any(slice, ASSEMBLY_CONSTRAINT_MARKERS) {
        flags.set_assembly_constraints();
        flags.set_assembly_document();
    }
    if contains_any(slice, PDM_MARKERS) {
        flags.set_pdm_properties();
    }
    if contains_any(slice, ASSEMBLY_DOC_MARKERS) {
        flags.set_assembly_document();
    }
    if contains_any(slice, PART_DOC_MARKERS) {
        flags.set_part_document();
    }
}

fn contains_any(haystack: &[u8], needles: &[&[u8]]) -> bool {
    needles
        .iter()
        .any(|needle| bytes::contains(haystack, needle))
}

fn extract_ascii_metadata(slice: &[u8], meta: &mut TopSolidMetadata, flags: &mut SubsystemFlags) {
    for raw_record in slice.split(|&b| b == b'\n' || b == b'\r' || b == 0) {
        if raw_record.len() < 3 || raw_record.len() > 1024 {
            continue;
        }
        let Ok(text) = std::str::from_utf8(raw_record) else {
            continue;
        };
        apply_metadata_line(text, meta, flags);
    }
}

fn extract_utf16le_metadata(slice: &[u8], meta: &mut TopSolidMetadata, flags: &mut SubsystemFlags) {
    // resource-cap: MAX_DECODED_LEN = 1
    const MAX_DECODED_LEN: usize = MAX_METADATA_VALUE_CHARS + 64;
    let capped = &slice[..slice.len().min(MAX_UTF16_SCAN_BYTES)];
    let mut i = 0usize;
    while i.checked_add(8).is_some_and(|end| end <= capped.len()) {
        let preceded_by_ascii = i
            .checked_sub(1)
            .and_then(|idx| capped.get(idx))
            .is_some_and(u8::is_ascii_graphic);
        if !preceded_by_ascii
            && capped.get(i).is_some_and(u8::is_ascii_alphabetic)
            && i.checked_add(1).and_then(|idx| capped.get(idx)) == Some(&0)
        {
            let start = i;
            let mut decoded = String::new();
            while i.checked_add(1).is_some_and(|idx| idx < capped.len())
                && decoded.len() < MAX_DECODED_LEN
            {
                let Some(lo) = capped.get(i).copied() else {
                    break;
                };
                let Some(hi) = i.checked_add(1).and_then(|idx| capped.get(idx).copied()) else {
                    break;
                };
                if hi == 0 && (0x20..=0x7e).contains(&lo) {
                    decoded.push(char::from(lo));
                    let Some(next) = i.checked_add(2) else {
                        return;
                    };
                    i = next;
                } else {
                    break;
                }
            }
            if decoded.len() >= 4 && (decoded.contains('=') || decoded.contains(':')) {
                apply_metadata_line(&decoded, meta, flags);
            }
            if i == start {
                let Some(next) = i.checked_add(2) else {
                    return;
                };
                i = next;
            }
        } else {
            let Some(next) = i.checked_add(1) else {
                return;
            };
            i = next;
        }
    }
}

fn apply_metadata_line(raw: &str, meta: &mut TopSolidMetadata, flags: &mut SubsystemFlags) {
    let trimmed = raw.trim();
    let Some((raw_key, raw_val)) = split_key_value(trimmed) else {
        return;
    };
    let key = normalize_key(raw_key);
    let val = sanitize_value(raw_val);
    if !val.is_empty() {
        apply_field(&key, &val, meta, flags);
    }
}

fn apply_field(key: &str, val: &str, meta: &mut TopSolidMetadata, flags: &mut SubsystemFlags) {
    match key {
        "version" | "topsolidversion" | "formatversion" | "schemaversion" | "fileversion" => {
            set_if_absent(&mut meta.version, val);
        }
        "application"
        | "appname"
        | "creatingapplication"
        | "generator"
        | "software"
        | "product" => {
            set_if_absent(&mut meta.application, val);
        }
        "author" | "creator" | "createdby" | "lastsavedby" | "designer" => {
            set_if_absent(&mut meta.author, val);
        }
        "title" | "documenttitle" | "designation" | "documentname" => {
            set_if_absent(&mut meta.title, val);
        }
        "subject" | "description" => {
            set_if_absent(&mut meta.subject, val);
        }
        "company" | "organization" | "vendor" => {
            set_if_absent(&mut meta.company, val);
        }
        "comments" | "comment" => {
            set_if_absent(&mut meta.comments, val);
        }
        "keywords" => {
            set_if_absent(&mut meta.keywords, val);
        }
        "documenttype" | "doctype" | "kind" => {
            set_if_absent(&mut meta.document_type, val);
            let lower = val.to_ascii_lowercase();
            if lower.contains("asm") || lower.contains("assembly") {
                flags.set_assembly_document();
            } else if lower.contains("prt") || lower.contains("part") {
                flags.set_part_document();
            }
        }
        "documentid" | "docid" | "pdmid" | "guid" => {
            set_if_absent(&mut meta.document_id, val);
        }
        "units" | "unit" | "lengthunit" | "modelunits" => {
            set_if_absent(&mut meta.units, val);
        }
        "partnumber" | "pdmpartnumber" | "reference" | "code" => {
            set_if_absent(&mut meta.pdm_part_number, val);
            flags.set_pdm_properties();
        }
        "revision" | "pdmrevision" | "documentrevision" => {
            set_if_absent(&mut meta.pdm_revision, val);
            flags.set_pdm_properties();
        }
        "state" | "pdmstate" | "lifecyclestate" | "status" => {
            set_if_absent(&mut meta.pdm_state, val);
            flags.set_pdm_properties();
        }
        "project" | "pdmproject" | "library" => {
            set_if_absent(&mut meta.pdm_project, val);
            flags.set_pdm_properties();
        }
        _ => {}
    }
}

fn split_key_value(line: &str) -> Option<(&str, &str)> {
    let eq_pos = line.find('=');
    let colon_pos = line.find(':');
    let idx = match (eq_pos, colon_pos) {
        (Some(a), Some(b)) => a.min(b),
        (Some(a), None) => a,
        (None, Some(b)) => b,
        (None, None) => return None,
    };
    let key = line.get(..idx)?.trim();
    let val = line.get(idx.checked_add(1)?..)?.trim();
    if key.is_empty() || key.len() > 40 {
        return None;
    }
    if !key
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b' ' | b'.'))
    {
        return None;
    }
    Some((key, val))
}

fn normalize_key(key: &str) -> String {
    key.bytes()
        .filter(u8::is_ascii_alphanumeric)
        .map(|b| char::from(b.to_ascii_lowercase()))
        .collect()
}

pub(crate) fn sanitize_value(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.trim().chars() {
        if out.len() >= MAX_METADATA_VALUE_CHARS {
            break;
        }
        if !ch.is_control() {
            out.push(ch);
        }
    }
    out.trim().to_owned()
}

fn set_if_absent(slot: &mut Option<String>, val: &str) {
    if slot.is_none() && !val.is_empty() {
        *slot = Some(val.to_owned());
    }
}

/// Bounded OLE2 `\x05SummaryInformation` property-set reader for `TopSolid` 6
/// CFB containers.
///
/// Extracts standard `PID_TITLE` (2), `PID_SUBJECT` (3), `PID_AUTHOR` (4),
/// `PID_KEYWORDS` (5), `PID_COMMENTS` (6), `PID_LASTAUTHOR` (8), and
/// `PID_APPNAME` (18) `VT_LPSTR` (30) / `VT_LPWSTR` (31) values.
pub(crate) fn parse_ole_summary_information(bytes: &[u8], meta: &mut TopSolidMetadata) {
    if bytes.len() < 48 || bytes[0] != 0xfe || bytes[1] != 0xff {
        return;
    }
    let section_count = View::u32_le_at(bytes, 24).unwrap_or(0);
    if section_count == 0 {
        return;
    }
    let Some(section_offset) = View::u32_le_at(bytes, 44).and_then(|v| usize::try_from(v).ok())
    else {
        return;
    };
    let Some(section) = bytes.get(section_offset..) else {
        return;
    };
    if section.len() < 8 {
        return;
    }
    let prop_count = View::u32_le_at(section, 4)
        .and_then(|v| usize::try_from(v).ok())
        .unwrap_or(0)
        .min(MAX_OLE_PROPERTIES);

    for idx in 0..prop_count {
        let Some(entry_pos) = idx.checked_mul(8).and_then(|o| 8usize.checked_add(o)) else {
            break;
        };
        let Some(pid) = View::u32_le_at(section, entry_pos) else {
            break;
        };
        let Some(val_offset) = entry_pos
            .checked_add(4)
            .and_then(|pos| View::u32_le_at(section, pos))
            .and_then(|v| usize::try_from(v).ok())
        else {
            continue;
        };
        let Some(value) = read_ole_string_value(section, val_offset) else {
            continue;
        };
        match pid {
            2 => set_if_absent(&mut meta.title, &value),
            3 => set_if_absent(&mut meta.subject, &value),
            4 | 8 => set_if_absent(&mut meta.author, &value),
            5 => set_if_absent(&mut meta.keywords, &value),
            6 => set_if_absent(&mut meta.comments, &value),
            18 => set_if_absent(&mut meta.application, &value),
            _ => {}
        }
    }
}

/// Bounded OLE2 `\x05DocumentSummaryInformation` reader extracting `PID_COMPANY` (15).
pub(crate) fn parse_ole_doc_summary_information(bytes: &[u8], meta: &mut TopSolidMetadata) {
    if bytes.len() < 48 || bytes[0] != 0xfe || bytes[1] != 0xff {
        return;
    }
    let section_count = View::u32_le_at(bytes, 24).unwrap_or(0);
    if section_count == 0 {
        return;
    }
    let Some(section_offset) = View::u32_le_at(bytes, 44).and_then(|v| usize::try_from(v).ok())
    else {
        return;
    };
    let Some(section) = bytes.get(section_offset..) else {
        return;
    };
    if section.len() < 8 {
        return;
    }
    let prop_count = View::u32_le_at(section, 4)
        .and_then(|v| usize::try_from(v).ok())
        .unwrap_or(0)
        .min(MAX_OLE_PROPERTIES);

    for idx in 0..prop_count {
        let Some(entry_pos) = idx.checked_mul(8).and_then(|o| 8usize.checked_add(o)) else {
            break;
        };
        let Some(pid) = View::u32_le_at(section, entry_pos) else {
            break;
        };
        let Some(val_offset) = entry_pos
            .checked_add(4)
            .and_then(|pos| View::u32_le_at(section, pos))
            .and_then(|v| usize::try_from(v).ok())
        else {
            continue;
        };
        if pid == 15 {
            if let Some(value) = read_ole_string_value(section, val_offset) {
                set_if_absent(&mut meta.company, &value);
            }
        }
    }
}

fn read_ole_string_value(section: &[u8], val_offset: usize) -> Option<String> {
    // resource-cap: MAX_OLE_STRING_LEN = 1
    const MAX_OLE_STRING_LEN: usize = MAX_METADATA_VALUE_CHARS + 1;
    let vt = View::u32_le_at(section, val_offset)?;
    let count = View::u32_le_at(section, val_offset.checked_add(4)?)
        .and_then(|v| usize::try_from(v).ok())?;
    let start = val_offset.checked_add(8)?;
    match vt {
        30 => {
            // VT_LPSTR
            let byte_len = count.min(MAX_OLE_STRING_LEN);
            let raw = section.get(start..start.checked_add(byte_len)?)?;
            let nul_trimmed = raw.split(|&b| b == 0).next().unwrap_or(raw);
            let text = std::str::from_utf8(nul_trimmed).ok()?;
            let clean = sanitize_value(text);
            (!clean.is_empty()).then_some(clean)
        }
        31 => {
            // VT_LPWSTR
            let char_count = count.min(MAX_OLE_STRING_LEN);
            let byte_len = char_count.checked_mul(2)?;
            let raw = section.get(start..start.checked_add(byte_len)?)?;
            let mut units = Vec::with_capacity(char_count);
            let mut offset = 0usize;
            while let Some(u) = View::u16_le_at(raw, offset) {
                if u == 0 {
                    break;
                }
                units.push(u);
                let Some(next) = offset.checked_add(2) else {
                    break;
                };
                offset = next;
            }
            let text = String::from_utf16(&units).ok()?;
            let clean = sanitize_value(&text);
            (!clean.is_empty()).then_some(clean)
        }
        _ => None,
    }
}
