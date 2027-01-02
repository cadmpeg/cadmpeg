// SPDX-License-Identifier: Apache-2.0
//! Bounded `XML` detection and parsing for `Manifest.xml` and `Model_3dxml`
//! documents.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::bytes;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;
use roxmltree::Node;

use crate::material_xml::{
    self, MaterialConnectionRecord, MaterialDomainInstanceRecord, MaterialDomainRecord,
    MaterialRefRecord, RepImageRecord,
};
use crate::numbers;
use crate::view_records::{self, DefaultViewPropertyRecord, UnreadViewContent, ViewpointRecord};
use crate::xml_util::contains_ascii_ignore_case;
pub(crate) use crate::xml_util::{
    attr_non_empty, increment_u64, normalize_associated_target, parse_bool_flag, trimmed_text,
};

const UTF8_BOM: &[u8] = &[0xef, 0xbb, 0xbf];
const NAMESPACE_3DXML_MARKER: &[u8] = b"www.3ds.com/xsd/3DXML";
const AUTODESK_DWF_MARKER: &[u8] = b"schemas.autodesk.com/dwf";
const MODEL_ROOT_TAG: &str = "Model_3dxml";
const MANIFEST_ROOT_TAG: &str = "Manifest";

// resource-cap: MAX_PROLOGUE_SKIP = 1
const MAX_PROLOGUE_SKIP: usize = 32;

// resource-cap: MAX_MANIFEST_FIELDS = 1
const MAX_MANIFEST_FIELDS: usize = 64;

// resource-cap: MAX_PRODUCT_NODES = 4
const MAX_PRODUCT_NODES: usize = 65_536;

// resource-cap: MAX_ATTRIBUTES = 2
const MAX_ATTRIBUTES: usize = 256;

// resource-cap: MAX_INLINE_XML_REP_BYTES = 2
const MAX_INLINE_XML_REP_BYTES: usize = 256 * 1024 * 1024;

/// What `Manifest.xml` states.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ManifestInfo {
    pub(crate) root_member: String,
    pub(crate) with_authoring_data: Option<bool>,
    /// The other elements, as (element name, text).
    pub(crate) fields: Vec<(String, String)>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct ModelHeader {
    pub(crate) schema_version: Option<String>,
    pub(crate) title: Option<String>,
    pub(crate) author: Option<String>,
    pub(crate) generator: Option<String>,
    pub(crate) created: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProductRefRecord {
    pub(crate) id: String,
    pub(crate) name: Option<String>,
    /// Child elements with text, in document order.
    pub(crate) attributes: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ProductInstanceRecord {
    pub(crate) id: String,
    pub(crate) name: Option<String>,
    pub(crate) aggregated_by: Option<String>,
    pub(crate) instance_of: Option<String>,
    pub(crate) relative_matrix: Option<[f64; 12]>,
    pub(crate) attributes: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RepRefRecord {
    pub(crate) id: String,
    pub(crate) name: Option<String>,
    pub(crate) format: Option<String>,
    /// The archive member that holds the representation.
    pub(crate) associated_file: Option<String>,
    pub(crate) attributes: Vec<(String, String)>,
    /// The payload is a CATIA document.
    pub(crate) is_authored: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RepInstanceRecord {
    pub(crate) id: String,
    pub(crate) name: Option<String>,
    pub(crate) aggregated_by: Option<String>,
    pub(crate) instance_of: Option<String>,
    pub(crate) attributes: Vec<(String, String)>,
}

/// A `RepFormat` record: it gives a `ReferenceRep` its format and payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RepFormatRecord {
    pub(crate) owner: String,
    pub(crate) format: Option<String>,
    pub(crate) associated_file: Option<String>,
}

/// A `GeometricRepresentationSet/Representation` of the same document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SetRepresentation {
    pub(crate) id: String,
    /// The `AssociatedXML` tree, as a `Root` element of its own.
    pub(crate) xml: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InlineXmlRep {
    pub(crate) owner_rep_id: Option<String>,
    pub(crate) xml: String,
}

/// Material and image records parsed from a referenced sub-document, tagged
/// with that document's lowercased member name.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MaterialDocInventory {
    pub(crate) doc_key: String,
    pub(crate) material_refs: Vec<MaterialRefRecord>,
    pub(crate) material_domains: Vec<MaterialDomainRecord>,
    pub(crate) material_domain_instances: Vec<MaterialDomainInstanceRecord>,
    pub(crate) rep_images: Vec<RepImageRecord>,
    pub(crate) rep_image_count: u64,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct ModelInventory {
    pub(crate) header: ModelHeader,
    pub(crate) root_id: Option<String>,
    pub(crate) reference_3d_count: u64,
    pub(crate) instance_3d_count: u64,
    pub(crate) reference_rep_count: u64,
    pub(crate) instance_rep_count: u64,
    pub(crate) rep_formats: BTreeMap<String, u64>,
    pub(crate) material_ref_count: u64,
    pub(crate) rep_image_count: u64,
    pub(crate) root_sections: Vec<String>,
    pub(crate) product_refs: Vec<ProductRefRecord>,
    pub(crate) product_instances: Vec<ProductInstanceRecord>,
    pub(crate) rep_refs: Vec<RepRefRecord>,
    pub(crate) rep_instances: Vec<RepInstanceRecord>,
    pub(crate) rep_format_records: Vec<RepFormatRecord>,
    pub(crate) set_representations: Vec<SetRepresentation>,
    /// Elements of `ProductStructure` or material sections that no code reads, by name.
    pub(crate) unread_elements: BTreeMap<String, u64>,
    pub(crate) default_view_properties: Vec<DefaultViewPropertyRecord>,
    pub(crate) viewpoints: Vec<ViewpointRecord>,
    pub(crate) unread_view_content: UnreadViewContent,
    /// Root document sections that no stage reads, with their element counts.
    pub(crate) unread_sections: BTreeMap<String, usize>,
    pub(crate) material_refs: Vec<MaterialRefRecord>,
    pub(crate) material_domains: Vec<MaterialDomainRecord>,
    pub(crate) material_domain_instances: Vec<MaterialDomainInstanceRecord>,
    pub(crate) rep_images: Vec<RepImageRecord>,
    pub(crate) material_docs: Vec<MaterialDocInventory>,
    pub(crate) material_connections: Vec<MaterialConnectionRecord>,
    pub(crate) unread_connection_roles: BTreeMap<String, u64>,
    pub(crate) materials_capped: bool,
    pub(crate) connections_capped: bool,
    pub(crate) inline_xml_reps: Vec<InlineXmlRep>,
    pub(crate) malformed_matrix_count: u64,
    /// A record limit of the decoder stopped the read of some records.
    pub(crate) structure_capped: bool,
}

impl ModelInventory {
    pub(crate) fn has_authored_markers(&self) -> bool {
        self.rep_refs.iter().any(|rep| rep.is_authored)
    }
}

pub(crate) fn is_binary_tessellation_format(format: &str) -> bool {
    matches!(format.to_ascii_uppercase().as_str(), "UVR" | "CGR")
}

pub(crate) fn is_xml_tessellated_format(format: &str) -> bool {
    format.eq_ignore_ascii_case("TESSELLATED")
}

/// Checks whether expanded leading bytes of `Manifest.xml` start with a
/// `3DXML` `<Manifest>` root element, rejecting Autodesk DWF manifests.
pub(crate) fn looks_like_manifest_prefix(bytes: &[u8]) -> bool {
    if contains_ascii_ignore_case(bytes, AUTODESK_DWF_MARKER) {
        return false;
    }
    let Some(rest) = skip_xml_prologue(bytes) else {
        return false;
    };
    if !starts_with_tag(rest, b"<Manifest") {
        return false;
    }
    bytes::find(rest, b"<Root>").is_some()
        || bytes::find(rest, b"<Root ").is_some()
        || bytes::find(rest, b"Manifest.xsd").is_some()
        || bytes::find(rest, NAMESPACE_3DXML_MARKER).is_some()
        || bytes::find(rest, b"<WithAuthoringData").is_some()
}

/// Checks whether expanded bytes of a `.3DRep` member start with an `XML`
/// tessellated representation header (`<XMLRepresentation` or `<?xml`).
pub(crate) fn looks_like_xml_rep_prefix(bytes: &[u8]) -> bool {
    let Some(rest) = skip_xml_prologue(bytes) else {
        return false;
    };
    starts_with_tag(rest, b"<XMLRepresentation")
}

/// Checks whether expanded bytes of a `.3DRep` member start with an `<Osm>`
/// rendering feature document.
pub(crate) fn looks_like_xml_techrep_prefix(bytes: &[u8]) -> bool {
    let Some(rest) = skip_xml_prologue(bytes) else {
        return false;
    };
    starts_with_tag(rest, b"<Osm")
}

/// Checks whether expanded bytes start with an XML `<!DOCTYPE` declaration
/// (after optional BOM, XML declaration, comments, and whitespace), so callers
/// can route DTD-bearing `.3DRep` payloads through the bounded XML parser for
/// explicit rejection.
pub(crate) fn looks_like_xml_doctype_prefix(bytes: &[u8]) -> bool {
    let Some(rest) = skip_xml_prologue(bytes) else {
        return false;
    };
    starts_with_tag_ignore_ascii_case(rest, b"<!DOCTYPE")
}

/// Classifies a leading byte slice as a standalone `Model_3dxml` document.
pub(crate) fn detect_standalone_xml(bytes: &[u8]) -> Confidence {
    if contains_ascii_ignore_case(bytes, AUTODESK_DWF_MARKER) {
        return Confidence::No;
    }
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
    if bytes::find(opening_tag, NAMESPACE_3DXML_MARKER).is_some() {
        Confidence::High
    } else {
        Confidence::Medium
    }
}

pub(crate) fn document_text<'t>(bytes: &'t [u8], what: &str) -> Result<&'t str, CodecError> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| CodecError::malformed(format!("{what} is not valid UTF-8")))?;
    Ok(text.strip_prefix('\u{feff}').unwrap_or(text))
}

/// Parses `Manifest.xml` using the decode session's bounded `XML` parser.
pub(crate) fn parse_manifest(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
) -> Result<ManifestInfo, CodecError> {
    let text = document_text(bytes, "`Manifest.xml`")?;
    let doc = ctx.parse_xml(text, "3DXML manifest")?;
    let root = doc.root_element();
    if root.tag_name().name() != MANIFEST_ROOT_TAG {
        return Err(CodecError::malformed(
            "manifest root element is not `<Manifest>`",
        ));
    }
    if root.tag_name().namespace().is_some_and(|namespace| {
        contains_ascii_ignore_case(namespace.as_bytes(), AUTODESK_DWF_MARKER)
    }) {
        return Err(CodecError::WrongFormat(
            "manifest belongs to Autodesk DWF, not 3DXML".into(),
        ));
    }

    let mut root_member = None;
    let mut with_authoring_data = None;
    let mut fields = Vec::new();
    for child in root.children().filter(Node::is_element) {
        let name = child.tag_name().name();
        let Some(value) = trimmed_text(child) else {
            continue;
        };
        match name {
            "Root" => root_member = Some(normalize_associated_target(&value)),
            "WithAuthoringData" => with_authoring_data = parse_bool_flag(&value),
            _ => {
                if fields.len() < MAX_MANIFEST_FIELDS {
                    fields.push((name.to_owned(), value));
                }
            }
        }
    }
    let Some(root_member) = root_member.filter(|member| !member.is_empty()) else {
        return Err(CodecError::malformed(
            "`Manifest.xml` does not declare a non-empty `<Root>` member",
        ));
    };
    Ok(ManifestInfo {
        root_member,
        with_authoring_data,
        fields,
    })
}

/// Parses one `Model_3dxml` document, charging inline XML representation text
/// against `inline_bytes_used` across all documents of the session.
pub(crate) fn parse_model_xml(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    inline_bytes_used: &mut usize,
) -> Result<ModelInventory, CodecError> {
    let text = document_text(bytes, "the `3DXML` document")?;
    let doc = ctx.parse_xml(text, "3DXML document")?;
    let root = doc.root_element();
    if root.tag_name().name() != MODEL_ROOT_TAG {
        return Err(CodecError::malformed(
            "`3DXML` document element is not `<Model_3dxml>`",
        ));
    }

    let mut inventory = ModelInventory::default();

    for section in root.children().filter(Node::is_element) {
        let section_name = section.tag_name().name();
        push_unique(&mut inventory.root_sections, section_name);
        match section_name {
            "Header" => parse_header(section, &mut inventory),
            "ProductStructure" => {
                if let Some(root_id) = attr_non_empty(section, "root") {
                    inventory.root_id = Some(root_id);
                }
                for node in section.children().filter(Node::is_element) {
                    parse_structure_element(node, text, inline_bytes_used, &mut inventory);
                }
            }
            "GeometricRepresentationSet" => {
                for node in section.children().filter(Node::is_element) {
                    record_set_representation(node, text, inline_bytes_used, &mut inventory);
                }
            }
            "CATMaterialRef" => material_xml::parse_material_ref_section(
                section,
                &mut inventory.material_ref_count,
                &mut inventory.material_refs,
                &mut inventory.material_domains,
                &mut inventory.material_domain_instances,
                &mut inventory.unread_elements,
                &mut inventory.materials_capped,
            ),
            "CATRepImage" => material_xml::parse_rep_image_section(
                section,
                &mut inventory.rep_image_count,
                &mut inventory.rep_images,
                &mut inventory.unread_elements,
                &mut inventory.materials_capped,
            ),
            "DefaultView" => view_records::parse_default_view(
                section,
                &mut inventory.viewpoints,
                &mut inventory.default_view_properties,
                &mut inventory.unread_view_content,
            ),
            "CATMaterial" => material_xml::parse_material_section(
                section,
                &mut inventory.material_connections,
                &mut inventory.unread_elements,
                &mut inventory.unread_connection_roles,
                &mut inventory.connections_capped,
            ),
            "XMLRepresentation" => {
                record_inline_xml_rep(section, text, None, inline_bytes_used, &mut inventory);
            }
            other => {
                let elements = section.children().filter(Node::is_element).count();
                let slot = inventory
                    .unread_sections
                    .entry(other.to_owned())
                    .or_default();
                *slot = slot.checked_add(elements.max(1)).unwrap_or(*slot);
            }
        }
    }

    Ok(inventory)
}

fn parse_header(header_node: Node<'_, '_>, inventory: &mut ModelInventory) {
    for child in header_node.children().filter(Node::is_element) {
        let Some(value) = trimmed_text(child) else {
            continue;
        };
        match child.tag_name().name() {
            "SchemaVersion" => inventory.header.schema_version = Some(value),
            "Title" => inventory.header.title = Some(value),
            "Author" => inventory.header.author = Some(value),
            "Generator" => inventory.header.generator = Some(value),
            "Created" => inventory.header.created = Some(value),
            _ => {}
        }
    }
}

fn element_attributes(node: Node<'_, '_>) -> Vec<(String, String)> {
    node.children()
        .filter(Node::is_element)
        .filter(|child| {
            !matches!(
                child.tag_name().name(),
                "IsAggregatedBy" | "IsInstanceOf" | "RelativeMatrix" | "XMLRepresentation"
            )
        })
        .filter_map(|child| {
            trimmed_text(child).map(|text| (child.tag_name().name().to_owned(), text))
        })
        .take(MAX_ATTRIBUTES)
        .collect()
}

fn child_text(node: Node<'_, '_>, name: &str) -> Option<String> {
    node.children()
        .find(|child| child.is_element() && child.tag_name().name() == name)
        .and_then(trimmed_text)
}

fn push_record<T>(records: &mut Vec<T>, record: T, capped: &mut bool) {
    if records.len() < MAX_PRODUCT_NODES {
        records.push(record);
    } else {
        *capped = true;
    }
}

fn parse_structure_element(
    node: Node<'_, '_>,
    source_text: &str,
    inline_bytes_used: &mut usize,
    inventory: &mut ModelInventory,
) {
    let tag = node.tag_name().name();
    let id = || attr_non_empty(node, "id");
    let name = attr_non_empty(node, "name");
    match tag {
        "Reference3D" => {
            increment_u64(&mut inventory.reference_3d_count);
            let ordinal = inventory.product_refs.len();
            let record = ProductRefRecord {
                id: id().unwrap_or_else(|| format!("ref_{ordinal}")),
                name,
                attributes: element_attributes(node),
            };
            push_record(
                &mut inventory.product_refs,
                record,
                &mut inventory.structure_capped,
            );
        }
        "Instance3D" => {
            increment_u64(&mut inventory.instance_3d_count);
            let ordinal = inventory.product_instances.len();
            let mut relative_matrix = None;
            if let Some(matrix) = node
                .children()
                .find(|child| child.is_element() && child.tag_name().name() == "RelativeMatrix")
            {
                relative_matrix = trimmed_text(matrix).and_then(|text| numbers::array::<12>(&text));
                if relative_matrix.is_none() {
                    increment_u64(&mut inventory.malformed_matrix_count);
                }
            }
            let record = ProductInstanceRecord {
                id: id().unwrap_or_else(|| format!("inst_{ordinal}")),
                name,
                aggregated_by: child_text(node, "IsAggregatedBy"),
                instance_of: child_text(node, "IsInstanceOf"),
                relative_matrix,
                attributes: element_attributes(node),
            };
            push_record(
                &mut inventory.product_instances,
                record,
                &mut inventory.structure_capped,
            );
        }
        "ReferenceRep" => {
            increment_u64(&mut inventory.reference_rep_count);
            let ordinal = inventory.rep_refs.len();
            let associated_file = attr_non_empty(node, "associatedFile")
                .map(|raw| normalize_associated_target(&raw))
                .filter(|value| !value.is_empty());
            let record = RepRefRecord {
                id: id().unwrap_or_else(|| format!("rep_{ordinal}")),
                name,
                format: attr_non_empty(node, "format"),
                is_authored: associated_file
                    .as_deref()
                    .is_some_and(crate::xml_util::is_authored_catia_member),
                associated_file,
                attributes: element_attributes(node),
            };
            for child in node.children().filter(Node::is_element) {
                if child.tag_name().name() == "XMLRepresentation" {
                    record_inline_xml_rep(
                        child,
                        source_text,
                        Some(record.id.clone()),
                        inline_bytes_used,
                        inventory,
                    );
                }
            }
            if let Some(format) = &record.format {
                increment_u64(inventory.rep_formats.entry(format.clone()).or_insert(0));
            }
            push_record(
                &mut inventory.rep_refs,
                record,
                &mut inventory.structure_capped,
            );
        }
        "InstanceRep" => {
            increment_u64(&mut inventory.instance_rep_count);
            let ordinal = inventory.rep_instances.len();
            let record = RepInstanceRecord {
                id: id().unwrap_or_else(|| format!("instrep_{ordinal}")),
                name,
                aggregated_by: child_text(node, "IsAggregatedBy"),
                instance_of: child_text(node, "IsInstanceOf"),
                attributes: element_attributes(node),
            };
            push_record(
                &mut inventory.rep_instances,
                record,
                &mut inventory.structure_capped,
            );
        }
        "RepFormat" => {
            let record = RepFormatRecord {
                owner: attr_non_empty(node, "owner").unwrap_or_default(),
                format: attr_non_empty(node, "format"),
                associated_file: attr_non_empty(node, "associatedFile"),
            };
            push_record(
                &mut inventory.rep_format_records,
                record,
                &mut inventory.structure_capped,
            );
        }
        other => {
            increment_u64(
                inventory
                    .unread_elements
                    .entry(other.to_owned())
                    .or_insert(0),
            );
        }
    }
}

fn record_set_representation(
    node: Node<'_, '_>,
    source_text: &str,
    inline_bytes_used: &mut usize,
    inventory: &mut ModelInventory,
) {
    let associated = node
        .children()
        .find(|child| child.is_element() && child.tag_name().name() == "AssociatedXML");
    let (Some(id), Some(associated)) = (attr_non_empty(node, "id"), associated) else {
        increment_u64(
            inventory
                .unread_elements
                .entry(node.tag_name().name().to_owned())
                .or_insert(0),
        );
        return;
    };
    let range = associated.range();
    let Some(slice) = source_text.get(range) else {
        return;
    };
    let Some(next_total) = inline_bytes_used
        .checked_add(slice.len())
        .filter(|total| *total <= MAX_INLINE_XML_REP_BYTES)
    else {
        inventory.structure_capped = true;
        return;
    };
    *inline_bytes_used = next_total;
    let xml = splice_missing_namespaces(associated, slice);
    let xml = xml
        .strip_prefix("<AssociatedXML")
        .map(|rest| match rest.strip_suffix("</AssociatedXML>") {
            Some(body) => format!("<Root{body}</Root>"),
            None => format!("<Root{rest}"),
        })
        .unwrap_or(xml);
    push_record(
        &mut inventory.set_representations,
        SetRepresentation { id, xml },
        &mut inventory.structure_capped,
    );
}

fn record_inline_xml_rep(
    node: Node<'_, '_>,
    source_text: &str,
    owner_rep_id: Option<String>,
    inline_bytes_used: &mut usize,
    inventory: &mut ModelInventory,
) {
    let range = node.range();
    let Some(slice) = source_text.get(range.start..range.end) else {
        return;
    };
    let Some(next_total) = inline_bytes_used.checked_add(slice.len()) else {
        inventory.structure_capped = true;
        return;
    };
    if next_total > MAX_INLINE_XML_REP_BYTES {
        inventory.structure_capped = true;
        return;
    }
    *inline_bytes_used = next_total;
    let xml = splice_missing_namespaces(node, slice);
    push_record(
        &mut inventory.inline_xml_reps,
        InlineXmlRep { owner_rep_id, xml },
        &mut inventory.structure_capped,
    );
}

fn splice_missing_namespaces(node: Node<'_, '_>, slice: &str) -> String {
    let Some(gt_idx) = slice.find('>') else {
        return slice.to_owned();
    };
    let insert_at = slice
        .get(..gt_idx)
        .filter(|head| head.ends_with('/'))
        .and_then(|_| gt_idx.checked_sub(1))
        .unwrap_or(gt_idx);
    let open_tag = slice.get(..insert_at).unwrap_or("");
    let mut additions = String::new();
    for ns in node.namespaces() {
        let Some(prefix) = ns.name() else {
            continue;
        };
        let decl = format!("xmlns:{prefix}=");
        if !open_tag.contains(&decl) {
            additions.push(' ');
            additions.push_str(&decl);
            additions.push('"');
            additions.push_str(ns.uri());
            additions.push('"');
        }
    }
    if additions.is_empty() {
        return slice.to_owned();
    }
    let Some(cap) = slice.len().checked_add(additions.len()) else {
        return slice.to_owned();
    };
    let mut out = String::with_capacity(cap);
    out.push_str(open_tag);
    out.push_str(&additions);
    if let Some(tail) = slice.get(insert_at..) {
        out.push_str(tail);
    }
    out
}

fn push_unique(list: &mut Vec<String>, item: &str) {
    if !list.iter().any(|existing| existing == item) {
        list.push(item.to_owned());
    }
}

fn skip_xml_prologue(mut bytes: &[u8]) -> Option<&[u8]> {
    bytes = bytes.strip_prefix(UTF8_BOM).unwrap_or(bytes);
    for _ in 0..MAX_PROLOGUE_SKIP {
        bytes = trim_ascii_start(bytes);
        if let Some(after) = bytes.strip_prefix(b"<?") {
            let end = bytes::find(after, b"?>")?;
            bytes = after.get(end.checked_add(2)?..)?;
            continue;
        }
        if let Some(after) = bytes.strip_prefix(b"<!--") {
            let end = bytes::find(after, b"-->")?;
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

fn starts_with_tag_ignore_ascii_case(bytes: &[u8], tag: &[u8]) -> bool {
    let Some(prefix) = bytes.get(..tag.len()) else {
        return false;
    };
    if !prefix.eq_ignore_ascii_case(tag) {
        return false;
    }
    matches!(
        bytes.get(tag.len()),
        Some(b'>' | b'/' | b' ' | b'\t' | b'\r' | b'\n') | None
    )
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    use super::{parse_model_xml, MAX_INLINE_XML_REP_BYTES};

    #[test]
    fn inline_xml_rep_byte_budget_is_shared_across_documents() {
        let doc = br#"<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
<XMLRepresentation><Root xsi:type="BagRepType"/></XMLRepresentation>
</Model_3dxml>"#;
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(doc, &arena, &DecodePolicy::default()).expect("context");
        let mut used = MAX_INLINE_XML_REP_BYTES - 10;
        let inv = parse_model_xml(&ctx, doc, &mut used).expect("parse");
        assert!(inv.structure_capped);
        assert!(inv.inline_xml_reps.is_empty());
    }
}
