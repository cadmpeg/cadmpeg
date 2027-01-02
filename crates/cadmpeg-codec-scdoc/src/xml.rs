// SPDX-License-Identifier: Apache-2.0
//! Bounded XML detection and metadata extraction for `SpaceClaim` / Discovery
//! OPC package parts.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use roxmltree::Node;

const UTF8_BOM: &[u8] = &[0xef, 0xbb, 0xbf];
const CORE_NAMESPACE_MARKER: &[u8] = b"urn:core";
const DOCUMENT_ROOT_TAG: &str = "Document";
// resource-cap: MAX_DOCUMENT_ELEMENTS = 1
const MAX_DOCUMENT_ELEMENTS: usize = 2_000_000;

// resource-cap: MAX_PROLOGUE_SKIP = 1
const MAX_PROLOGUE_SKIP: usize = 64;

// resource-cap: MAX_PROLOGUE_WINDOW = 1
const MAX_PROLOGUE_WINDOW: usize = 512;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct AppProperties {
    pub(crate) application: Option<String>,
    pub(crate) app_version: Option<String>,
    pub(crate) length_type: Option<String>,
    pub(crate) length_scale: Option<String>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct CoreProperties {
    pub(crate) title: Option<String>,
    pub(crate) creator: Option<String>,
    pub(crate) subject: Option<String>,
    pub(crate) description: Option<String>,
    pub(crate) keywords: Option<String>,
    pub(crate) last_modified_by: Option<String>,
    pub(crate) created: Option<String>,
    pub(crate) modified: Option<String>,
    pub(crate) revision: Option<String>,
    pub(crate) version: Option<String>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct ContentTypeInfo {
    pub(crate) modeler: Option<String>,
    pub(crate) modeler_version: Option<String>,
    pub(crate) geometry_extension: Option<String>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct VersionHistory {
    pub(crate) version_count: u64,
    pub(crate) min_release: Option<i64>,
    pub(crate) max_release: Option<i64>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct DocumentUnits {
    pub(crate) length_scale: Option<String>,
    pub(crate) length_type: Option<String>,
    pub(crate) length_factor: Option<String>,
    pub(crate) mass_factor: Option<String>,
    pub(crate) time_factor: Option<String>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct DocumentInventory {
    pub(crate) format_version: Option<String>,
    pub(crate) design_name: Option<String>,
    pub(crate) units: DocumentUnits,
    pub(crate) part_count: u64,
    pub(crate) body_count: u64,
    pub(crate) midsurface_body_count: u64,
    pub(crate) face_count: u64,
    pub(crate) edge_count: u64,
    pub(crate) component_count: u64,
    pub(crate) named_selection_count: u64,
    pub(crate) layer_count: u64,
    pub(crate) material_count: u64,
    pub(crate) physics_object_count: u64,
    pub(crate) drawing_count: u64,
    pub(crate) has_encrypted_data_element: bool,
    pub(crate) scan_capped: bool,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct DiscoveryInfo {
    pub(crate) root_tag: Option<String>,
    pub(crate) last_save_time: Option<String>,
}

/// Checks whether expanded leading bytes of `SpaceClaim/document.xml` open a
/// `SpaceClaim` `<Document ... xmlns="urn:core">` root element.
pub(crate) fn looks_like_document_prefix(bytes: &[u8]) -> bool {
    let Some(rest) = skip_xml_prologue(bytes) else {
        return false;
    };
    if !starts_with_tag(rest, b"<Document") {
        return false;
    }
    let end = rest.len().min(MAX_PROLOGUE_WINDOW);
    let head = rest.get(..end).unwrap_or(rest);
    let tag_end = head
        .iter()
        .position(|&byte| byte == b'>')
        .unwrap_or(head.len());
    let opening_tag = head.get(..tag_end).unwrap_or(head);
    contains_subslice(opening_tag, CORE_NAMESPACE_MARKER)
}

/// Parses `docProps/app.xml` for application identity and unit defaults.
pub(crate) fn parse_app_properties(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
) -> Result<AppProperties, CodecError> {
    let text = decode_utf8(bytes, "docProps/app.xml")?;
    let doc = ctx.parse_xml(text, "scdoc docProps/app.xml")?;
    let mut info = AppProperties::default();
    for child in doc.root_element().children().filter(Node::is_element) {
        match child.tag_name().name() {
            "Application" => info.application = trimmed_text(child),
            "AppVersion" => info.app_version = trimmed_text(child),
            "LengthType" => info.length_type = trimmed_text(child),
            "LengthScale" => info.length_scale = trimmed_text(child),
            _ => {}
        }
    }
    Ok(info)
}

/// Parses an OPC core-properties `.psmdcp` document.
pub(crate) fn parse_core_properties(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
) -> Result<CoreProperties, CodecError> {
    let text = decode_utf8(bytes, "core-properties")?;
    let doc = ctx.parse_xml(text, "scdoc core-properties")?;
    let mut info = CoreProperties::default();
    for child in doc.root_element().children().filter(Node::is_element) {
        match child.tag_name().name() {
            "title" => info.title = trimmed_text(child),
            "creator" => info.creator = trimmed_text(child),
            "subject" => info.subject = trimmed_text(child),
            "description" => info.description = trimmed_text(child),
            "keywords" => info.keywords = trimmed_text(child),
            "lastModifiedBy" => info.last_modified_by = trimmed_text(child),
            "created" => info.created = trimmed_text(child),
            "modified" => info.modified = trimmed_text(child),
            "revision" => info.revision = trimmed_text(child),
            "version" => info.version = trimmed_text(child),
            _ => {}
        }
    }
    Ok(info)
}

/// Parses `[Content_Types].xml` to extract declared geometry kernel hints.
pub(crate) fn parse_content_types(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
) -> Result<ContentTypeInfo, CodecError> {
    let text = decode_utf8(bytes, "[Content_Types].xml")?;
    let doc = ctx.parse_xml(text, "scdoc [Content_Types].xml")?;
    let mut info = ContentTypeInfo::default();
    for child in doc.root_element().children().filter(Node::is_element) {
        if child.tag_name().name() != "Default" {
            continue;
        }
        let Some(content_type) = child.attribute("ContentType") else {
            continue;
        };
        if !content_type.contains("modeler=") {
            continue;
        }
        if let Some(ext) = child.attribute("Extension") {
            let ext = ext.trim();
            if !ext.is_empty() {
                info.geometry_extension = Some(ext.to_ascii_lowercase());
            }
        }
        for part in content_type.split(';') {
            let part = part.trim();
            if let Some(val) = part.strip_prefix("modeler=") {
                let val = val.trim();
                if !val.is_empty() {
                    info.modeler = Some(val.to_owned());
                }
            } else if let Some(val) = part.strip_prefix("version=") {
                let val = val.trim();
                if !val.is_empty() {
                    info.modeler_version = Some(val.to_owned());
                }
            }
        }
        break;
    }
    Ok(info)
}

/// Parses `SpaceClaim/Schemas/package.xsd` and returns the release segment of
/// its `targetNamespace`, if present.
pub(crate) fn parse_package_schema_release(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
) -> Result<Option<String>, CodecError> {
    let text = decode_utf8(bytes, "SpaceClaim/Schemas/package.xsd")?;
    let doc = ctx.parse_xml(text, "scdoc package.xsd")?;
    let Some(ns) = doc.root_element().attribute("targetNamespace") else {
        return Ok(None);
    };
    let release = ns.trim().rsplit('/').next().unwrap_or(ns.trim());
    if release.is_empty() {
        Ok(None)
    } else {
        Ok(Some(release.to_owned()))
    }
}

/// Parses `SpaceClaim/versions.xml` for version count and release range.
pub(crate) fn parse_version_history(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
) -> Result<VersionHistory, CodecError> {
    let text = decode_utf8(bytes, "SpaceClaim/versions.xml")?;
    let doc = ctx.parse_xml(text, "scdoc versions.xml")?;
    let mut info = VersionHistory::default();
    for child in doc.root_element().children().filter(Node::is_element) {
        match child.tag_name().name() {
            "Versions" => {
                info.version_count = u64_from_index(
                    child
                        .children()
                        .filter(|node| node.is_element() && node.tag_name().name() == "guid")
                        .count(),
                );
            }
            "HighestSavedFromMajorReleases" => {
                for node in child.children().filter(Node::is_element) {
                    if let Some(value) = trimmed_text(node).and_then(|s| s.parse::<i64>().ok()) {
                        info.min_release =
                            Some(info.min_release.map_or(value, |cur| cur.min(value)));
                        info.max_release =
                            Some(info.max_release.map_or(value, |cur| cur.max(value)));
                    }
                }
            }
            _ => {}
        }
    }
    Ok(info)
}

/// Parses `SpaceClaim/Discovery/discoverycore.xml`.
pub(crate) fn parse_discovery_core(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
) -> Result<DiscoveryInfo, CodecError> {
    let text = decode_utf8(bytes, "SpaceClaim/Discovery/discoverycore.xml")?;
    let doc = ctx.parse_xml(text, "scdoc discoverycore.xml")?;
    let root = doc.root_element();
    let mut info = DiscoveryInfo {
        root_tag: Some(root.tag_name().name().to_owned()),
        last_save_time: None,
    };
    for child in root.children().filter(Node::is_element) {
        if child.tag_name().name() == "LastSaveTime" {
            info.last_save_time = trimmed_text(child);
            break;
        }
    }
    Ok(info)
}

/// Parses `SpaceClaim/document.xml` for format version, units, design name, and
/// top-level modeling entity counts.
pub(crate) fn parse_document(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
) -> Result<DocumentInventory, CodecError> {
    let text = decode_utf8(bytes, "SpaceClaim/document.xml")?;
    let doc = ctx.parse_xml(text, "scdoc SpaceClaim/document.xml")?;
    let root = doc.root_element();
    if root.tag_name().name() != DOCUMENT_ROOT_TAG {
        return Err(CodecError::malformed(
            "`SpaceClaim/document.xml` root element is not `<Document>`",
        ));
    }

    let mut inventory = DocumentInventory {
        format_version: root
            .attribute("version")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        ..DocumentInventory::default()
    };

    let mut seen = 0usize;
    for node in root.descendants() {
        if !node.is_element() {
            continue;
        }
        seen = seen
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("SpaceClaim document element count overflow"))?;
        if seen > MAX_DOCUMENT_ELEMENTS {
            inventory.scan_capped = true;
            break;
        }
        match node.tag_name().name() {
            "PartDef" => inc_u64(&mut inventory.part_count)?,
            "NominalBodyDef" => inc_u64(&mut inventory.body_count)?,
            "NominalMidsurfaceBodyDef" => inc_u64(&mut inventory.midsurface_body_count)?,
            "NominalFaceDef" => inc_u64(&mut inventory.face_count)?,
            "NominalEdgeDef" => inc_u64(&mut inventory.edge_count)?,
            "ComponentDef" => inc_u64(&mut inventory.component_count)?,
            "NamedSelectionDef" => inc_u64(&mut inventory.named_selection_count)?,
            "LayerDef" => inc_u64(&mut inventory.layer_count)?,
            "MaterialDef" => inc_u64(&mut inventory.material_count)?,
            "PhysicsObjectDef" => inc_u64(&mut inventory.physics_object_count)?,
            "DrawingDef" => inc_u64(&mut inventory.drawing_count)?,
            "EncryptedData" => inventory.has_encrypted_data_element = true,
            "RootCaptionDef" => {
                if inventory.design_name.is_none() {
                    inventory.design_name = child_text(node, "name");
                }
            }
            "DocumentUnitsDef" => {
                parse_document_units(node, &mut inventory.units);
            }
            _ => {}
        }
    }

    Ok(inventory)
}

fn inc_u64(count: &mut u64) -> Result<(), CodecError> {
    *count = count
        .checked_add(1)
        .ok_or_else(|| CodecError::malformed("SpaceClaim document element count overflow"))?;
    Ok(())
}

fn parse_document_units(node: Node<'_, '_>, units: &mut DocumentUnits) {
    let Some(container) = node
        .children()
        .find(|child| child.is_element() && child.tag_name().name() == "units")
    else {
        return;
    };
    for child in container.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "massFactor" => units.mass_factor = trimmed_text(child),
            "timeFactor" => units.time_factor = trimmed_text(child),
            "lengthProperties" => {
                for prop in child.children().filter(Node::is_element) {
                    match prop.tag_name().name() {
                        "scale" => units.length_scale = trimmed_text(prop),
                        "type" => units.length_type = trimmed_text(prop),
                        "factor" => units.length_factor = trimmed_text(prop),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
}

fn decode_utf8<'a>(bytes: &'a [u8], label: &str) -> Result<&'a str, CodecError> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| CodecError::malformed(format!("`{label}` is not valid UTF-8")))?;
    Ok(text.strip_prefix('\u{feff}').unwrap_or(text))
}

fn child_text(node: Node<'_, '_>, child_name: &str) -> Option<String> {
    node.children()
        .find(|child| child.is_element() && child.tag_name().name() == child_name)
        .and_then(trimmed_text)
}

fn trimmed_text(node: Node<'_, '_>) -> Option<String> {
    node.text()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn skip_xml_prologue(bytes: &[u8]) -> Option<&[u8]> {
    let mut rest = bytes.strip_prefix(UTF8_BOM).unwrap_or(bytes);
    rest = trim_leading_ascii_ws(rest);
    let mut steps = 0usize;
    while rest.starts_with(b"<?") || rest.starts_with(b"<!--") {
        if steps >= MAX_PROLOGUE_SKIP {
            return None;
        }
        steps = steps.checked_add(1)?;
        if rest.starts_with(b"<?") {
            let close = find_subslice(rest, b"?>")?;
            rest = trim_leading_ascii_ws(rest.get(close..)?.get(2..)?);
        } else {
            let close = find_subslice(rest, b"-->")?;
            rest = trim_leading_ascii_ws(rest.get(close..)?.get(3..)?);
        }
    }
    Some(rest)
}

fn trim_leading_ascii_ws(mut bytes: &[u8]) -> &[u8] {
    while let Some((&first, tail)) = bytes.split_first() {
        if first.is_ascii_whitespace() {
            bytes = tail;
        } else {
            break;
        }
    }
    bytes
}

fn starts_with_tag(bytes: &[u8], tag: &[u8]) -> bool {
    let Some(after) = bytes.strip_prefix(tag) else {
        return false;
    };
    after
        .first()
        .is_some_and(|&byte| byte == b'>' || byte == b'/' || byte.is_ascii_whitespace())
}

fn contains_subslice(haystack: &[u8], needle: &[u8]) -> bool {
    find_subslice(haystack, needle).is_some()
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}
