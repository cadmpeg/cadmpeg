// SPDX-License-Identifier: Apache-2.0
//! Bounded `XML` detection and parsing for `Manifest.xml` and `Model_3dxml`.

use std::collections::BTreeMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;
use roxmltree::Node;

const UTF8_BOM: &[u8] = &[0xef, 0xbb, 0xbf];
const NAMESPACE_MARKER: &[u8] = b"www.3ds.com/xsd/3DXML";
const MODEL_ROOT_TAG: &str = "Model_3dxml";
const MANIFEST_ROOT_TAG: &str = "Manifest";
const URN_PREFIX: &str = "urn:3DXML:";

// resource-cap: MAX_PROLOGUE_SKIP = 1
const MAX_PROLOGUE_SKIP: usize = 32;

// resource-cap: MAX_ASSOCIATED_FILES = 4
const MAX_ASSOCIATED_FILES: usize = 4096;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ManifestInfo {
    pub(crate) root_member: String,
    pub(crate) date: Option<String>,
    pub(crate) with_authoring_data: Option<String>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct ModelHeader {
    pub(crate) schema_version: Option<String>,
    pub(crate) title: Option<String>,
    pub(crate) author: Option<String>,
    pub(crate) generator: Option<String>,
    pub(crate) created: Option<String>,
    pub(crate) default_namespace: Option<String>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct ModelInventory {
    pub(crate) header: ModelHeader,
    pub(crate) root_id: Option<String>,
    pub(crate) reference_3d_count: u64,
    pub(crate) instance_3d_count: u64,
    pub(crate) reference_rep_count: u64,
    pub(crate) instance_rep_count: u64,
    pub(crate) rep_formats: BTreeMap<String, u64>,
    pub(crate) associated_files: Vec<String>,
    pub(crate) material_ref_count: u64,
    pub(crate) rep_image_count: u64,
    pub(crate) default_view_present: bool,
    pub(crate) root_sections: Vec<String>,
}

/// Checks whether expanded leading bytes of `Manifest.xml` start with a
/// `3DXML` `<Manifest>` root element declaring `<Root>`.
pub(crate) fn looks_like_manifest_prefix(bytes: &[u8]) -> bool {
    let Some(rest) = skip_xml_prologue(bytes) else {
        return false;
    };
    if !starts_with_tag(rest, b"<Manifest") {
        return false;
    }
    contains_subslice(rest, b"<Root>")
        || contains_subslice(rest, b"<Root ")
        || contains_subslice(rest, b"Manifest.xsd")
}

/// Classifies a leading byte slice as a standalone `Model_3dxml` document.
pub(crate) fn detect_standalone_xml(bytes: &[u8]) -> Confidence {
    let Some(rest) = skip_xml_prologue(bytes) else {
        return Confidence::No;
    };
    if !starts_with_tag(rest, b"<Model_3dxml") {
        return Confidence::No;
    }
    let tag_end = rest
        .iter()
        .position(|&byte| byte == b'>')
        .unwrap_or(rest.len());
    let opening_tag = rest.get(..tag_end).unwrap_or(rest);
    if contains_subslice(opening_tag, NAMESPACE_MARKER) {
        Confidence::High
    } else {
        Confidence::Medium
    }
}

/// Parses `Manifest.xml` using the decode session's bounded `XML` parser.
pub(crate) fn parse_manifest(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
) -> Result<ManifestInfo, CodecError> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| CodecError::malformed("`Manifest.xml` is not valid UTF-8"))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let doc = ctx.parse_xml(text, "3DXML Manifest.xml")?;
    let root = doc.root_element();
    if root.tag_name().name() != MANIFEST_ROOT_TAG {
        return Err(CodecError::malformed(
            "`Manifest.xml` root element is not `<Manifest>`",
        ));
    }

    let mut root_member = None;
    let mut date = None;
    let mut with_authoring_data = None;
    for child in root.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "Root" => {
                if let Some(value) = trimmed_text(child) {
                    root_member = Some(value);
                }
            }
            "Date" => {
                if let Some(value) = trimmed_text(child) {
                    date = Some(value);
                }
            }
            "WithAuthoringData" => {
                if let Some(value) = trimmed_text(child) {
                    with_authoring_data = Some(value);
                }
            }
            _ => {}
        }
    }

    let root_member = root_member.ok_or_else(|| {
        CodecError::malformed("`Manifest.xml` does not declare a non-empty `<Root>` member")
    })?;

    Ok(ManifestInfo {
        root_member,
        date,
        with_authoring_data,
    })
}

/// Parses a `Model_3dxml` root document and summarizes its header and product
/// structure inventory.
pub(crate) fn parse_model_xml(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
) -> Result<ModelInventory, CodecError> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| CodecError::malformed("`3DXML` root document is not valid UTF-8"))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let doc = ctx.parse_xml(text, "3DXML root document")?;
    let root = doc.root_element();
    if root.tag_name().name() != MODEL_ROOT_TAG {
        return Err(CodecError::malformed(
            "`3DXML` root document element is not `<Model_3dxml>`",
        ));
    }

    let mut inventory = ModelInventory::default();
    if let Some(ns) = root.tag_name().namespace() {
        if !ns.is_empty() {
            inventory.header.default_namespace = Some(ns.to_owned());
        }
    }

    for section in root.children().filter(Node::is_element) {
        let section_name = section.tag_name().name();
        match section_name {
            "Header" => parse_header(section, &mut inventory.header),
            "ProductStructure" => {
                push_unique(&mut inventory.root_sections, section_name);
                parse_product_structure(section, &mut inventory);
            }
            "CATMaterialRef" => {
                push_unique(&mut inventory.root_sections, section_name);
                parse_material_ref_section(section, &mut inventory);
            }
            "CATRepImage" => {
                push_unique(&mut inventory.root_sections, section_name);
                parse_rep_image_section(section, &mut inventory);
            }
            "DefaultView" | "CATMaterial" => {
                push_unique(&mut inventory.root_sections, section_name);
                inventory.default_view_present = true;
            }
            other => {
                push_unique(&mut inventory.root_sections, other);
            }
        }
    }

    Ok(inventory)
}

fn parse_header(header_node: Node<'_, '_>, header: &mut ModelHeader) {
    for child in header_node.children().filter(Node::is_element) {
        let Some(value) = trimmed_text(child) else {
            continue;
        };
        match child.tag_name().name() {
            "SchemaVersion" => header.schema_version = Some(value),
            "Title" => header.title = Some(value),
            "Author" => header.author = Some(value),
            "Generator" => header.generator = Some(value),
            "Created" => header.created = Some(value),
            _ => {}
        }
    }
}

fn parse_product_structure(section: Node<'_, '_>, inventory: &mut ModelInventory) {
    if let Some(root_id) = section.attribute("root").map(str::trim) {
        if !root_id.is_empty() {
            inventory.root_id = Some(root_id.to_owned());
        }
    }
    for child in section.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "Reference3D" => {
                inventory.reference_3d_count = inventory
                    .reference_3d_count
                    .checked_add(1)
                    .unwrap_or(inventory.reference_3d_count);
            }
            "Instance3D" => {
                inventory.instance_3d_count = inventory
                    .instance_3d_count
                    .checked_add(1)
                    .unwrap_or(inventory.instance_3d_count);
            }
            "ReferenceRep" => {
                inventory.reference_rep_count = inventory
                    .reference_rep_count
                    .checked_add(1)
                    .unwrap_or(inventory.reference_rep_count);
                if let Some(format) = child.attribute("format").map(str::trim) {
                    if !format.is_empty() {
                        let entry = inventory.rep_formats.entry(format.to_owned()).or_insert(0);
                        *entry = entry.checked_add(1).unwrap_or(*entry);
                    }
                }
                record_associated_file(child, &mut inventory.associated_files);
            }
            "InstanceRep" => {
                inventory.instance_rep_count = inventory
                    .instance_rep_count
                    .checked_add(1)
                    .unwrap_or(inventory.instance_rep_count);
            }
            _ => {}
        }
    }
}

fn parse_material_ref_section(section: Node<'_, '_>, inventory: &mut ModelInventory) {
    for child in section.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "CATMatReference" => {
                inventory.material_ref_count = inventory
                    .material_ref_count
                    .checked_add(1)
                    .unwrap_or(inventory.material_ref_count);
            }
            "MaterialDomain" => {
                record_associated_file(child, &mut inventory.associated_files);
            }
            _ => {}
        }
    }
}

fn parse_rep_image_section(section: Node<'_, '_>, inventory: &mut ModelInventory) {
    for child in section.children().filter(Node::is_element) {
        if child.tag_name().name() == "CATRepresentationImage" {
            inventory.rep_image_count = inventory
                .rep_image_count
                .checked_add(1)
                .unwrap_or(inventory.rep_image_count);
            record_associated_file(child, &mut inventory.associated_files);
        }
    }
}

fn record_associated_file(node: Node<'_, '_>, files: &mut Vec<String>) {
    if files.len() >= MAX_ASSOCIATED_FILES {
        return;
    }
    let Some(raw) = node.attribute("associatedFile").map(str::trim) else {
        return;
    };
    let target = raw
        .strip_prefix(URN_PREFIX)
        .unwrap_or(raw)
        .split('#')
        .next()
        .unwrap_or("")
        .trim();
    if !target.is_empty() {
        push_unique(files, target);
    }
}

fn push_unique(list: &mut Vec<String>, item: &str) {
    if !list.iter().any(|existing| existing == item) {
        list.push(item.to_owned());
    }
}

fn trimmed_text(node: Node<'_, '_>) -> Option<String> {
    let text = node.text()?.trim();
    if text.is_empty() {
        None
    } else {
        Some(text.to_owned())
    }
}

fn skip_xml_prologue(mut bytes: &[u8]) -> Option<&[u8]> {
    bytes = bytes.strip_prefix(UTF8_BOM).unwrap_or(bytes);
    for _ in 0..MAX_PROLOGUE_SKIP {
        bytes = trim_ascii_start(bytes);
        if let Some(after) = bytes.strip_prefix(b"<?") {
            let end = find_subslice(after, b"?>")?;
            bytes = after.get(end.checked_add(2)?..)?;
            continue;
        }
        if let Some(after) = bytes.strip_prefix(b"<!--") {
            let end = find_subslice(after, b"-->")?;
            bytes = after.get(end.checked_add(3)?..)?;
            continue;
        }
        return Some(bytes);
    }
    None
}

fn trim_ascii_start(mut bytes: &[u8]) -> &[u8] {
    while let Some((&first, rest)) = bytes.split_first() {
        if first.is_ascii_whitespace() {
            bytes = rest;
        } else {
            break;
        }
    }
    bytes
}

fn starts_with_tag(bytes: &[u8], tag: &[u8]) -> bool {
    let Some(rest) = bytes.strip_prefix(tag) else {
        return false;
    };
    matches!(
        rest.first(),
        Some(b'>' | b'/' | b' ' | b'\t' | b'\r' | b'\n') | None
    )
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn contains_subslice(haystack: &[u8], needle: &[u8]) -> bool {
    find_subslice(haystack, needle).is_some()
}
