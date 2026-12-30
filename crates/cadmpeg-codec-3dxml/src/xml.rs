// SPDX-License-Identifier: Apache-2.0
//! Bounded `XML` detection and parsing for `Manifest.xml`, `3dxc` package
//! descriptors, `Model_3dxml`, and V6/`3DEXPERIENCE` authored product
//! structures.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;
use roxmltree::Node;

const UTF8_BOM: &[u8] = &[0xef, 0xbb, 0xbf];
const NAMESPACE_3DXML_MARKER: &[u8] = b"www.3ds.com/xsd/3DXML";
const NAMESPACE_3DXC_MARKER: &[u8] = b"www.3ds.com/xsd/3DXC";
const NAMESPACE_3DS_MARKER: &[u8] = b"www.3ds.com";
const AUTODESK_DWF_MARKER: &[u8] = b"schemas.autodesk.com/dwf";
const MODEL_ROOT_TAG: &str = "Model_3dxml";
const MANIFEST_ROOT_TAG: &str = "Manifest";
const URN_3DXML_PREFIX: &str = "urn:3DXML:";
const URN_3DXC_PREFIX: &str = "urn:3DXC:";

const THREEDXC_ROOT_TAGS: &[&str] = &[
    "Package_3dxc",
    "Model_3dxc",
    "Exchange_3dxc",
    "Briefcase_3dxc",
    "CAT3DXC",
];

// resource-cap: MAX_PROLOGUE_SKIP = 1
const MAX_PROLOGUE_SKIP: usize = 32;

// resource-cap: MAX_ASSOCIATED_FILES = 4
const MAX_ASSOCIATED_FILES: usize = 4096;

// resource-cap: MAX_MANIFEST_EXPORTED_FILES = 4
const MAX_MANIFEST_EXPORTED_FILES: usize = 4096;

// resource-cap: MAX_PRODUCT_NODES = 4
const MAX_PRODUCT_NODES: usize = 65_536;

// resource-cap: MAX_XML_TRAVERSAL_NODES = 4
const MAX_XML_TRAVERSAL_NODES: usize = 262_144;

// resource-cap: MAX_VIEW_PROPERTIES = 4
const MAX_VIEW_PROPERTIES: usize = 65_536;

// resource-cap: MAX_MATERIAL_REFS = 4
const MAX_MATERIAL_REFS: usize = 16_384;

// resource-cap: MAX_INLINE_XML_REP_BYTES = 2
const MAX_INLINE_XML_REP_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ManifestInfo {
    pub(crate) manifest_member: String,
    pub(crate) root_member: Option<String>,
    pub(crate) date: Option<String>,
    pub(crate) with_authoring_data: Option<String>,
    pub(crate) package_format: Option<String>,
    pub(crate) package_version: Option<String>,
    pub(crate) platform: Option<String>,
    pub(crate) namespace: Option<String>,
    pub(crate) schema_location: Option<String>,
    pub(crate) is_3dxc_package: bool,
    pub(crate) has_authoring_flag: bool,
    pub(crate) inline_model_document: bool,
    pub(crate) exported_files: Vec<String>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct ModelHeader {
    pub(crate) schema_version: Option<String>,
    pub(crate) title: Option<String>,
    pub(crate) author: Option<String>,
    pub(crate) generator: Option<String>,
    pub(crate) created: Option<String>,
    pub(crate) modified: Option<String>,
    pub(crate) comment: Option<String>,
    pub(crate) package_format: Option<String>,
    pub(crate) default_namespace: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProductRefRecord {
    pub(crate) id: String,
    pub(crate) tag: String,
    pub(crate) xsi_type: Option<String>,
    pub(crate) name: Option<String>,
    pub(crate) v_name: Option<String>,
    pub(crate) external_id: Option<String>,
    pub(crate) description: Option<String>,
    pub(crate) version: Option<String>,
    pub(crate) discipline: Option<String>,
    pub(crate) usage: Option<String>,
    pub(crate) maturity: Option<String>,
    pub(crate) nature: Option<String>,
    pub(crate) is_authored: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ProductInstanceRecord {
    pub(crate) id: String,
    pub(crate) tag: String,
    pub(crate) name: Option<String>,
    pub(crate) aggregated_by: Option<String>,
    pub(crate) instance_of: Option<String>,
    pub(crate) relative_matrix: Option<[f64; 12]>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RepRefRecord {
    pub(crate) id: String,
    pub(crate) tag: String,
    pub(crate) xsi_type: Option<String>,
    pub(crate) name: Option<String>,
    pub(crate) format: Option<String>,
    pub(crate) version: Option<String>,
    pub(crate) associated_file: Option<String>,
    pub(crate) discipline: Option<String>,
    pub(crate) usage: Option<String>,
    pub(crate) is_authored: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RepInstanceRecord {
    pub(crate) id: String,
    pub(crate) tag: String,
    pub(crate) name: Option<String>,
    pub(crate) aggregated_by: Option<String>,
    pub(crate) instance_of: Option<String>,
    pub(crate) relative_matrix: Option<[f64; 12]>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct RgbaColor {
    pub(crate) r: f64,
    pub(crate) g: f64,
    pub(crate) b: f64,
    pub(crate) a: f64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MaterialTargetRef {
    pub(crate) document: Option<String>,
    pub(crate) fragment: String,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DefaultViewPropertyRecord {
    pub(crate) occurrence_path: Vec<String>,
    pub(crate) color: Option<RgbaColor>,
    pub(crate) visible: Option<bool>,
    pub(crate) material_ref: Option<MaterialTargetRef>,
    pub(crate) invalid_color: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MaterialRefRecord {
    pub(crate) id: String,
    pub(crate) name: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MaterialDomainRecord {
    pub(crate) id: String,
    pub(crate) format: Option<String>,
    pub(crate) color: Option<RgbaColor>,
    pub(crate) has_textures: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MaterialDomainInstanceRecord {
    pub(crate) aggregated_by: Option<String>,
    pub(crate) instance_of: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InlineXmlRep {
    pub(crate) owner_rep_id: Option<String>,
    pub(crate) xml: String,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ModelFlags(u8);

impl ModelFlags {
    const DEFAULT_VIEW: u8 = 1 << 0;
    const AUTHORING_SECTION: u8 = 1 << 1;
    const STRUCTURE_CAPPED: u8 = 1 << 2;
    const THREEDXC_IDENTITY: u8 = 1 << 3;

    const fn has(self, mask: u8) -> bool {
        (self.0 & mask) != 0
    }

    fn set(&mut self, mask: u8) {
        self.0 |= mask;
    }
}

#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct ModelInventory {
    pub(crate) root_tag: String,
    pub(crate) header: ModelHeader,
    pub(crate) root_id: Option<String>,
    pub(crate) reference_3d_count: u64,
    pub(crate) instance_3d_count: u64,
    pub(crate) reference_rep_count: u64,
    pub(crate) instance_rep_count: u64,
    pub(crate) product_3d_count: u64,
    pub(crate) vpm_reference_count: u64,
    pub(crate) vpm_instance_count: u64,
    pub(crate) vpm_rep_reference_count: u64,
    pub(crate) vpm_rep_instance_count: u64,
    pub(crate) cat_3d_rep_count: u64,
    pub(crate) cat_part_rep_count: u64,
    pub(crate) authoring_stream_count: u64,
    pub(crate) rep_formats: BTreeMap<String, u64>,
    pub(crate) associated_files: Vec<String>,
    pub(crate) material_ref_count: u64,
    pub(crate) rep_image_count: u64,
    pub(crate) root_sections: Vec<String>,
    pub(crate) product_refs: Vec<ProductRefRecord>,
    pub(crate) product_instances: Vec<ProductInstanceRecord>,
    pub(crate) rep_refs: Vec<RepRefRecord>,
    pub(crate) rep_instances: Vec<RepInstanceRecord>,
    pub(crate) default_view_properties: Vec<DefaultViewPropertyRecord>,
    pub(crate) material_refs: Vec<MaterialRefRecord>,
    pub(crate) material_domains: Vec<MaterialDomainRecord>,
    pub(crate) material_domain_instances: Vec<MaterialDomainInstanceRecord>,
    pub(crate) inline_xml_reps: Vec<InlineXmlRep>,
    pub(crate) malformed_matrix_count: u64,
    pub(crate) flags: ModelFlags,
}

impl ModelInventory {
    pub(crate) const fn is_structure_capped(&self) -> bool {
        self.flags.has(ModelFlags::STRUCTURE_CAPPED)
    }

    pub(crate) fn has_authored_markers(&self) -> bool {
        self.flags.has(ModelFlags::AUTHORING_SECTION)
            || self.authoring_stream_count > 0
            || self.vpm_reference_count > 0
            || self.vpm_instance_count > 0
            || self.vpm_rep_reference_count > 0
            || self.vpm_rep_instance_count > 0
            || self.cat_3d_rep_count > 0
            || self.cat_part_rep_count > 0
            || self.product_refs.iter().any(|node| node.is_authored)
            || self.rep_refs.iter().any(|rep| rep.is_authored)
            || self
                .rep_formats
                .keys()
                .any(|fmt| is_authored_rep_format(fmt))
    }

    pub(crate) fn has_3dxc_markers(&self) -> bool {
        if self.flags.has(ModelFlags::THREEDXC_IDENTITY) || is_3dxc_root_tag(&self.root_tag) {
            return true;
        }
        if self
            .header
            .package_format
            .as_deref()
            .is_some_and(contains_3dxc_ascii)
        {
            return true;
        }
        self.header
            .default_namespace
            .as_deref()
            .is_some_and(contains_3dxc_ascii)
    }

    pub(crate) fn total_product_ref_count(&self) -> u64 {
        sum_u64([
            self.reference_3d_count,
            self.product_3d_count,
            self.vpm_reference_count,
        ])
    }

    pub(crate) fn total_product_instance_count(&self) -> u64 {
        sum_u64([self.instance_3d_count, self.vpm_instance_count])
    }

    pub(crate) fn total_rep_ref_count(&self) -> u64 {
        sum_u64([
            self.reference_rep_count,
            self.vpm_rep_reference_count,
            self.cat_3d_rep_count,
            self.cat_part_rep_count,
        ])
    }

    pub(crate) fn total_rep_instance_count(&self) -> u64 {
        sum_u64([self.instance_rep_count, self.vpm_rep_instance_count])
    }
}

/// Checks whether expanded leading bytes of `Manifest.xml` start with a
/// `3DXML` or `3DEXPERIENCE` `.3dxc` `<Manifest>` root element, rejecting
/// Autodesk DWF manifests.
pub(crate) fn looks_like_manifest_prefix(bytes: &[u8]) -> bool {
    if contains_subslice_ignore_ascii_case(bytes, AUTODESK_DWF_MARKER) {
        return false;
    }
    let Some(rest) = skip_xml_prologue(bytes) else {
        return false;
    };
    if !starts_with_tag(rest, b"<Manifest") {
        return false;
    }
    contains_subslice(rest, b"<Root>")
        || contains_subslice(rest, b"<Root ")
        || contains_subslice(rest, b"<RootDocument")
        || contains_subslice(rest, b"Manifest.xsd")
        || contains_subslice(rest, NAMESPACE_3DXML_MARKER)
        || contains_subslice(rest, NAMESPACE_3DXC_MARKER)
        || contains_subslice_ignore_ascii_case(rest, b"<WithAuthoringData")
        || contains_subslice_ignore_ascii_case(rest, b"3dxc")
}

/// Checks whether expanded leading bytes of a `.3dxc` descriptor member
/// (`3dxc.xml`, `3DXCManifest.xml`, `*.3dxc.xml`) look like a Dassault `3dxc`
/// manifest or package document.
pub(crate) fn looks_like_3dxc_manifest_prefix(bytes: &[u8]) -> bool {
    if contains_subslice_ignore_ascii_case(bytes, AUTODESK_DWF_MARKER) {
        return false;
    }
    if looks_like_manifest_prefix(bytes) {
        return true;
    }
    let Some(rest) = skip_xml_prologue(bytes) else {
        return false;
    };
    if starts_with_any_3dxc_root_tag(rest) {
        return true;
    }
    if starts_with_tag(rest, b"<Model_3dxml") {
        return contains_subslice(rest, NAMESPACE_3DS_MARKER)
            || contains_subslice_ignore_ascii_case(rest, b"3dxc")
            || contains_subslice(rest, b"<VPMReference")
            || contains_subslice(rest, b"<CAT3DRepReference")
            || contains_subslice(rest, b"<ProductStructure");
    }
    false
}

/// Checks whether expanded bytes of a `.3DRep` member start with an `XML`
/// tessellated representation header (`<XMLRepresentation` or `<?xml`).
pub(crate) fn looks_like_xml_rep_prefix(bytes: &[u8]) -> bool {
    let Some(rest) = skip_xml_prologue(bytes) else {
        return false;
    };
    starts_with_tag(rest, b"<XMLRepresentation")
        || starts_with_tag(rest, b"<Model_3dxml")
        || starts_with_tag(rest, b"<BagRep")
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

/// Classifies a leading byte slice as a standalone `Model_3dxml` or `.3dxc`
/// XML document.
pub(crate) fn detect_standalone_xml(bytes: &[u8]) -> Confidence {
    if contains_subslice_ignore_ascii_case(bytes, AUTODESK_DWF_MARKER) {
        return Confidence::No;
    }
    let Some(rest) = skip_xml_prologue(bytes) else {
        return Confidence::No;
    };
    let is_model = starts_with_tag(rest, b"<Model_3dxml");
    let is_3dxc = starts_with_any_3dxc_root_tag(rest);
    if !is_model && !is_3dxc {
        return Confidence::No;
    }
    let tag_end = rest
        .iter()
        .position(|&byte| byte == b'>')
        .unwrap_or(rest.len());
    let opening_tag = rest.get(..tag_end).unwrap_or(rest);
    if contains_subslice(opening_tag, NAMESPACE_3DXML_MARKER)
        || contains_subslice(opening_tag, NAMESPACE_3DXC_MARKER)
        || (is_3dxc && contains_subslice(opening_tag, NAMESPACE_3DS_MARKER))
    {
        Confidence::High
    } else {
        Confidence::Medium
    }
}

/// Parses `Manifest.xml` or a `.3dxc` manifest/descriptor using the decode
/// session's bounded `XML` parser.
pub(crate) fn parse_manifest(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    manifest_member: &str,
    is_3dxc_named: bool,
) -> Result<ManifestInfo, CodecError> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| CodecError::malformed("`Manifest.xml` is not valid UTF-8"))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let doc = ctx.parse_xml(text, "3DXML/3DXC manifest")?;
    let root = doc.root_element();
    let root_tag = root.tag_name().name();
    let root_is_manifest = root_tag == MANIFEST_ROOT_TAG;
    let root_is_3dxc_doc = is_3dxc_root_tag(root_tag);
    let root_is_model = root_tag == MODEL_ROOT_TAG;

    if !root_is_manifest && !(is_3dxc_named && (root_is_3dxc_doc || root_is_model)) {
        return Err(CodecError::malformed(
            "manifest root element is not `<Manifest>` or a recognized `.3dxc` package root",
        ));
    }

    let namespace = root
        .tag_name()
        .namespace()
        .filter(|ns| !ns.is_empty())
        .map(str::to_owned);
    if namespace
        .as_deref()
        .is_some_and(|ns| contains_subslice_ignore_ascii_case(ns.as_bytes(), AUTODESK_DWF_MARKER))
    {
        return Err(CodecError::WrongFormat(
            "manifest belongs to Autodesk DWF, not 3DXML/3DXC".into(),
        ));
    }

    let schema_location = root
        .attributes()
        .find(|attr| matches!(attr.name(), "noNamespaceSchemaLocation" | "schemaLocation"))
        .map(|attr| attr.value().trim().to_owned())
        .filter(|value| !value.is_empty());

    let mut root_member = if root_is_manifest {
        root.attribute("rootDocument")
            .or_else(|| root.attribute("rootMember"))
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
    } else {
        None
    };
    let mut date = None;
    let mut with_authoring_data = None;
    let mut package_format = root
        .attribute("format")
        .or_else(|| root.attribute("packageType"))
        .or_else(|| root.attribute("type"))
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    let mut package_version = root
        .attribute("version")
        .or_else(|| root.attribute("schemaVersion"))
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    let mut platform = root
        .attribute("platform")
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    let mut has_authoring_element = false;
    let mut inline_model_document = root_is_model;
    let mut exported_files = Vec::new();

    for child in root.children().filter(Node::is_element) {
        let name = child.tag_name().name();
        match name {
            "Root" | "RootDocument" | "MainDocument" | "EntryPoint" => {
                if let Some(value) = trimmed_text(child)
                    .or_else(|| attr_non_empty(child, "href"))
                    .or_else(|| attr_non_empty(child, "path"))
                {
                    root_member = Some(normalize_associated_target(&value));
                }
            }
            "Date" | "ExportDate" | "CreationDate" => {
                if let Some(value) = trimmed_text(child) {
                    date = Some(value);
                }
            }
            "WithAuthoringData" => {
                if let Some(value) = trimmed_text(child) {
                    with_authoring_data = Some(value);
                }
            }
            "PackageType" | "PackageFormat" | "ExchangeType" | "Format" | "ContentType" => {
                if let Some(value) = trimmed_text(child) {
                    package_format = Some(value);
                }
            }
            "Version" | "SchemaVersion" | "PackageVersion" => {
                if let Some(value) = trimmed_text(child) {
                    package_version = Some(value);
                }
            }
            "Platform" | "Application" | "Generator" | "Source" | "Release" => {
                if let Some(value) = trimmed_text(child) {
                    platform = Some(value);
                }
            }
            "Authoring" | "AuthoringData" | "AuthoringStream" | "CATAuthoring" => {
                has_authoring_element = true;
                inline_model_document |= root_is_3dxc_doc;
            }
            "ProductStructure"
            | "VPMProductStructure"
            | "PLMProductStructure"
            | "Header"
            | "VPMReference"
            | "Reference3D"
            | "Product3D"
            | "CAT3DRepReference" => {
                inline_model_document = true;
            }
            "ExportedFile" | "File" | "Member" | "Stream" => {
                if exported_files.len() < MAX_MANIFEST_EXPORTED_FILES {
                    if let Some(file) = attr_non_empty(child, "path")
                        .or_else(|| attr_non_empty(child, "name"))
                        .or_else(|| attr_non_empty(child, "href"))
                        .or_else(|| trimmed_text(child))
                    {
                        let normalized = normalize_associated_target(&file);
                        if !normalized.is_empty() {
                            push_unique(&mut exported_files, &normalized);
                        }
                    }
                }
            }
            "Files" | "Members" | "Streams" => {
                for grandchild in child.children().filter(Node::is_element) {
                    if exported_files.len() >= MAX_MANIFEST_EXPORTED_FILES {
                        break;
                    }
                    if let Some(file) = attr_non_empty(grandchild, "path")
                        .or_else(|| attr_non_empty(grandchild, "name"))
                        .or_else(|| attr_non_empty(grandchild, "href"))
                        .or_else(|| trimmed_text(grandchild))
                    {
                        let normalized = normalize_associated_target(&file);
                        if !normalized.is_empty() {
                            push_unique(&mut exported_files, &normalized);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    let is_3dxc_package = is_3dxc_named
        || root_is_3dxc_doc
        || package_format.as_deref().is_some_and(contains_3dxc_ascii)
        || namespace.as_deref().is_some_and(contains_3dxc_ascii)
        || schema_location.as_deref().is_some_and(contains_3dxc_ascii)
        || root_member.as_deref().is_some_and(has_3dxc_target_name);

    let has_authoring_flag =
        has_authoring_element || with_authoring_data.as_deref().is_some_and(is_truthy_flag);

    if root_member.is_none() && !inline_model_document && !is_3dxc_package {
        return Err(CodecError::malformed(
            "`Manifest.xml` does not declare a non-empty `<Root>` member",
        ));
    }

    Ok(ManifestInfo {
        manifest_member: manifest_member.to_owned(),
        root_member,
        date,
        with_authoring_data,
        package_format,
        package_version,
        platform,
        namespace,
        schema_location,
        is_3dxc_package,
        has_authoring_flag,
        inline_model_document,
        exported_files,
    })
}

/// Parses a `Model_3dxml` or `.3dxc` package XML root document and extracts its
/// header, product structure, representation references, and authored sections.
pub(crate) fn parse_model_xml(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
) -> Result<ModelInventory, CodecError> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| CodecError::malformed("`3DXML` root document is not valid UTF-8"))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let doc = ctx.parse_xml(text, "3DXML/3DXC root document")?;
    let root = doc.root_element();
    let root_tag = root.tag_name().name();
    if root_tag != MODEL_ROOT_TAG && !is_3dxc_root_tag(root_tag) {
        return Err(CodecError::malformed(
            "`3DXML` root document element is not `<Model_3dxml>` or a `.3dxc` root",
        ));
    }

    let mut inventory = ModelInventory {
        root_tag: root_tag.to_owned(),
        ..ModelInventory::default()
    };
    if is_3dxc_root_tag(root_tag) {
        inventory.flags.set(ModelFlags::THREEDXC_IDENTITY);
    }
    if let Some(ns) = root.tag_name().namespace() {
        if !ns.is_empty() {
            if contains_3dxc_ascii(ns) {
                inventory.flags.set(ModelFlags::THREEDXC_IDENTITY);
            }
            inventory.header.default_namespace = Some(ns.to_owned());
        }
    }
    if let Some(fmt) =
        attr_non_empty(root, "format").or_else(|| attr_non_empty(root, "packageType"))
    {
        if contains_3dxc_ascii(&fmt) {
            inventory.flags.set(ModelFlags::THREEDXC_IDENTITY);
        }
        inventory.header.package_format = Some(fmt);
    }
    if let Some(root_id) = attr_non_empty(root, "root") {
        inventory.root_id = Some(root_id);
    }

    let mut visited_nodes: usize = 0;
    let mut inline_bytes_used: usize = 0;

    for section in root.children().filter(Node::is_element) {
        let section_name = section.tag_name().name();
        match section_name {
            "Header" => parse_header(section, &mut inventory),
            "ProductStructure" | "VPMProductStructure" | "PLMProductStructure" => {
                push_unique(&mut inventory.root_sections, section_name);
                if section_name != "ProductStructure" {
                    inventory.flags.set(ModelFlags::AUTHORING_SECTION);
                }
                if let Some(root_id) = attr_non_empty(section, "root") {
                    inventory.root_id = Some(root_id);
                }
                walk_product_container(
                    section,
                    text,
                    &mut inline_bytes_used,
                    &mut inventory,
                    &mut visited_nodes,
                    false,
                );
            }
            "Authoring" | "AuthoringData" | "CATAuthoring" => {
                push_unique(&mut inventory.root_sections, section_name);
                inventory.flags.set(ModelFlags::AUTHORING_SECTION);
                if let Some(root_id) = attr_non_empty(section, "root") {
                    if inventory.root_id.is_none() {
                        inventory.root_id = Some(root_id);
                    }
                }
                walk_product_container(
                    section,
                    text,
                    &mut inline_bytes_used,
                    &mut inventory,
                    &mut visited_nodes,
                    true,
                );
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
                inventory.flags.set(ModelFlags::DEFAULT_VIEW);
                if section_name == "DefaultView" {
                    parse_default_view_section(section, &mut inventory);
                }
            }
            "XMLRepresentation" => {
                push_unique(&mut inventory.root_sections, section_name);
                record_inline_xml_rep(section, text, None, &mut inline_bytes_used, &mut inventory);
            }
            // Direct VPM / Product3D / CATPart / CAT3DRepReference / AuthoringStream at root level.
            "Reference3D" | "Product3D" | "VPMReference" | "CATProduct" | "Instance3D"
            | "VPMInstance" | "ReferenceRep" | "VPMRepReference" | "CAT3DRepReference"
            | "CATRepReference" | "CATPart" | "CATShape" | "3DRep" | "Rep3D" | "InstanceRep"
            | "VPMRepInstance" | "CAT3DRepInstance" | "CATRepInstance" | "AuthoringStream" => {
                push_unique(&mut inventory.root_sections, section_name);
                inspect_structure_element(
                    section,
                    text,
                    &mut inline_bytes_used,
                    &mut inventory,
                    false,
                );
            }
            other => {
                push_unique(&mut inventory.root_sections, other);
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
            "Modified" => inventory.header.modified = Some(value),
            "Comment" | "Comments" => inventory.header.comment = Some(value),
            "PackageFormat" | "PackageType" | "Format" | "ExchangeType" => {
                if contains_3dxc_ascii(&value) {
                    inventory.flags.set(ModelFlags::THREEDXC_IDENTITY);
                }
                inventory.header.package_format = Some(value);
            }
            _ => {}
        }
    }
}

fn walk_product_container(
    container: Node<'_, '_>,
    source_text: &str,
    inline_bytes_used: &mut usize,
    inventory: &mut ModelInventory,
    visited_nodes: &mut usize,
    in_authoring_section: bool,
) {
    let mut stack: Vec<(Node<'_, '_>, bool)> = container
        .children()
        .filter(Node::is_element)
        .map(|child| (child, in_authoring_section))
        .collect();
    stack.reverse();

    while let Some((node, in_auth)) = stack.pop() {
        let Some(next) = visited_nodes.checked_add(1) else {
            inventory.flags.set(ModelFlags::STRUCTURE_CAPPED);
            break;
        };
        if next > MAX_XML_TRAVERSAL_NODES {
            inventory.flags.set(ModelFlags::STRUCTURE_CAPPED);
            break;
        }
        *visited_nodes = next;

        let tag = node.tag_name().name();
        match tag {
            "ProductStructure"
            | "VPMProductStructure"
            | "PLMProductStructure"
            | "Authoring"
            | "AuthoringData"
            | "CATAuthoring"
            | "Representations"
            | "Products" => {
                let child_auth = in_auth
                    || matches!(
                        tag,
                        "Authoring"
                            | "AuthoringData"
                            | "CATAuthoring"
                            | "VPMProductStructure"
                            | "PLMProductStructure"
                    );
                if child_auth {
                    inventory.flags.set(ModelFlags::AUTHORING_SECTION);
                }
                if let Some(root_id) = attr_non_empty(node, "root") {
                    if inventory.root_id.is_none() {
                        inventory.root_id = Some(root_id);
                    }
                }
                let mut children: Vec<(Node<'_, '_>, bool)> = node
                    .children()
                    .filter(Node::is_element)
                    .map(|child| (child, child_auth))
                    .collect();
                children.reverse();
                stack.extend(children);
            }
            _ => {
                inspect_structure_element(node, source_text, inline_bytes_used, inventory, in_auth);
            }
        }
    }
}

fn inspect_structure_element(
    node: Node<'_, '_>,
    source_text: &str,
    inline_bytes_used: &mut usize,
    inventory: &mut ModelInventory,
    in_authoring_section: bool,
) {
    let tag = node.tag_name().name();
    match tag {
        "Reference3D" | "Product3D" | "VPMReference" | "CATProduct" => {
            match tag {
                "Reference3D" => increment_u64(&mut inventory.reference_3d_count),
                "Product3D" => increment_u64(&mut inventory.product_3d_count),
                "VPMReference" | "CATProduct" => {
                    increment_u64(&mut inventory.vpm_reference_count);
                }
                _ => {}
            }
            let record = parse_product_ref(
                node,
                tag,
                in_authoring_section,
                inventory.product_refs.len(),
            );
            if inventory.product_refs.len() < MAX_PRODUCT_NODES {
                inventory.product_refs.push(record);
            } else {
                inventory.flags.set(ModelFlags::STRUCTURE_CAPPED);
            }
        }
        "Instance3D" | "VPMInstance" => {
            match tag {
                "Instance3D" => increment_u64(&mut inventory.instance_3d_count),
                "VPMInstance" => increment_u64(&mut inventory.vpm_instance_count),
                _ => {}
            }
            let record = parse_product_instance(
                node,
                tag,
                inventory.product_instances.len(),
                &mut inventory.malformed_matrix_count,
            );
            if inventory.product_instances.len() < MAX_PRODUCT_NODES {
                inventory.product_instances.push(record);
            } else {
                inventory.flags.set(ModelFlags::STRUCTURE_CAPPED);
            }
        }
        "ReferenceRep" | "VPMRepReference" | "CAT3DRepReference" | "CATRepReference"
        | "CATPart" | "CATShape" | "3DRep" | "Rep3D" => {
            match tag {
                "ReferenceRep" | "3DRep" | "Rep3D" => {
                    increment_u64(&mut inventory.reference_rep_count);
                }
                "CAT3DRepReference" => increment_u64(&mut inventory.cat_3d_rep_count),
                "CATPart" | "CATShape" => increment_u64(&mut inventory.cat_part_rep_count),
                "VPMRepReference" | "CATRepReference" => {
                    increment_u64(&mut inventory.vpm_rep_reference_count);
                }
                _ => {}
            }
            let record = parse_rep_ref(node, tag, in_authoring_section, inventory.rep_refs.len());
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
                let entry = inventory.rep_formats.entry(format.clone()).or_insert(0);
                increment_u64(entry);
            }
            if let Some(file) = &record.associated_file {
                if inventory.associated_files.len() < MAX_ASSOCIATED_FILES {
                    push_unique(&mut inventory.associated_files, file);
                }
            }
            if inventory.rep_refs.len() < MAX_PRODUCT_NODES {
                inventory.rep_refs.push(record);
            } else {
                inventory.flags.set(ModelFlags::STRUCTURE_CAPPED);
            }
        }
        "InstanceRep" | "VPMRepInstance" | "CAT3DRepInstance" | "CATRepInstance" => {
            match tag {
                "InstanceRep" => increment_u64(&mut inventory.instance_rep_count),
                "VPMRepInstance" | "CAT3DRepInstance" | "CATRepInstance" => {
                    increment_u64(&mut inventory.vpm_rep_instance_count);
                }
                _ => {}
            }
            let record = parse_rep_instance(
                node,
                tag,
                inventory.rep_instances.len(),
                &mut inventory.malformed_matrix_count,
            );
            if inventory.rep_instances.len() < MAX_PRODUCT_NODES {
                inventory.rep_instances.push(record);
            } else {
                inventory.flags.set(ModelFlags::STRUCTURE_CAPPED);
            }
        }
        "AuthoringStream" | "Stream" => {
            increment_u64(&mut inventory.authoring_stream_count);
            record_associated_file(node, &mut inventory.associated_files);
            if let Some(file) = attr_non_empty(node, "path")
                .or_else(|| attr_non_empty(node, "file"))
                .or_else(|| attr_non_empty(node, "href"))
                .or_else(|| trimmed_text(node))
            {
                let target = normalize_associated_target(&file);
                if !target.is_empty() && inventory.associated_files.len() < MAX_ASSOCIATED_FILES {
                    push_unique(&mut inventory.associated_files, &target);
                }
            }
        }
        _ => {}
    }
}

fn parse_product_ref(
    node: Node<'_, '_>,
    tag: &str,
    in_authoring_section: bool,
    ordinal: usize,
) -> ProductRefRecord {
    let xsi_type = attr_xsi_type(node);
    let mut name = attr_non_empty(node, "name");
    let mut v_name = None;
    let mut external_id = attr_non_empty(node, "PLM_ExternalID");
    let mut description = None;
    let mut version = attr_non_empty(node, "version").or_else(|| attr_non_empty(node, "revision"));
    let mut discipline = None;
    let mut usage = None;
    let mut maturity = None;
    let mut nature = None;

    for child in node.children().filter(Node::is_element) {
        let Some(value) = trimmed_text(child) else {
            continue;
        };
        match child.tag_name().name() {
            "PLM_ExternalID" => external_id = Some(value),
            "V_Name" => v_name = Some(value),
            "V_description" => description = Some(value),
            "V_version" | "revision" => version = Some(value),
            "V_discipline" => discipline = Some(value),
            "V_usage" => usage = Some(value),
            "V_maturity" => maturity = Some(value),
            "V_nature" => nature = Some(value),
            _ => {}
        }
    }

    if name.is_none() {
        name.clone_from(&v_name);
    }
    let id = attr_non_empty(node, "id")
        .or_else(|| attr_non_empty(node, "plm_id"))
        .or_else(|| external_id.clone())
        .unwrap_or_else(|| format!("ref_{ordinal}"));

    let is_authored = in_authoring_section
        || matches!(tag, "VPMReference" | "CATProduct")
        || xsi_type.as_deref().is_some_and(is_authored_xsi_type);

    ProductRefRecord {
        id,
        tag: tag.to_owned(),
        xsi_type,
        name,
        v_name,
        external_id,
        description,
        version,
        discipline,
        usage,
        maturity,
        nature,
        is_authored,
    }
}

fn parse_product_instance(
    node: Node<'_, '_>,
    tag: &str,
    ordinal: usize,
    malformed_matrix_count: &mut u64,
) -> ProductInstanceRecord {
    let mut name = attr_non_empty(node, "name");
    let mut aggregated_by = attr_non_empty(node, "aggregatedBy");
    let mut instance_of = attr_non_empty(node, "instanceOf");
    let mut relative_matrix = None;

    for child in node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "IsAggregatedBy" => {
                if let Some(value) = trimmed_text(child) {
                    aggregated_by = Some(value);
                }
            }
            "IsInstanceOf" => {
                if let Some(value) = trimmed_text(child) {
                    instance_of = Some(value);
                }
            }
            "RelativeMatrix" => {
                if let Some(text) = trimmed_text(child) {
                    if let Some(matrix) = parse_relative_matrix(&text) {
                        relative_matrix = Some(matrix);
                    } else {
                        increment_u64(malformed_matrix_count);
                    }
                } else {
                    increment_u64(malformed_matrix_count);
                }
            }
            "V_Name" | "PLM_ExternalID" if name.is_none() => {
                name = trimmed_text(child);
            }
            _ => {}
        }
    }

    let id = attr_non_empty(node, "id")
        .or_else(|| attr_non_empty(node, "plm_id"))
        .unwrap_or_else(|| format!("inst_{ordinal}"));

    ProductInstanceRecord {
        id,
        tag: tag.to_owned(),
        name,
        aggregated_by,
        instance_of,
        relative_matrix,
    }
}

fn parse_rep_ref(
    node: Node<'_, '_>,
    tag: &str,
    in_authoring_section: bool,
    ordinal: usize,
) -> RepRefRecord {
    let xsi_type = attr_xsi_type(node);
    let mut name = attr_non_empty(node, "name");
    let mut format = attr_non_empty(node, "format");
    let version = attr_non_empty(node, "version");
    let mut associated_file = attr_non_empty(node, "associatedFile")
        .or_else(|| attr_non_empty(node, "file"))
        .or_else(|| attr_non_empty(node, "href"))
        .map(|raw| normalize_associated_target(&raw))
        .filter(|value| !value.is_empty());
    let mut discipline = None;
    let mut usage = None;

    for child in node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "V_discipline" => discipline = trimmed_text(child),
            "V_usage" => usage = trimmed_text(child),
            "V_Name" | "PLM_ExternalID" if name.is_none() => name = trimmed_text(child),
            "V_PrimaryFileName" | "AssociatedFile" | "Stream" | "AuthoringStream"
                if associated_file.is_none() =>
            {
                if let Some(raw) = attr_non_empty(child, "associatedFile")
                    .or_else(|| attr_non_empty(child, "path"))
                    .or_else(|| attr_non_empty(child, "href"))
                    .or_else(|| trimmed_text(child))
                {
                    let normalized = normalize_associated_target(&raw);
                    if !normalized.is_empty() {
                        associated_file = Some(normalized);
                    }
                }
            }
            _ => {}
        }
    }

    if format.is_none() {
        format = match tag {
            "CATPart" => Some("CATPart".to_owned()),
            "CATShape" => Some("CATShape".to_owned()),
            "CAT3DRepReference" => Some("CAT3DRep".to_owned()),
            _ => None,
        };
    }

    let id = attr_non_empty(node, "id")
        .or_else(|| attr_non_empty(node, "plm_id"))
        .unwrap_or_else(|| format!("rep_{ordinal}"));

    let is_authored = in_authoring_section
        || matches!(
            tag,
            "VPMRepReference" | "CAT3DRepReference" | "CATRepReference" | "CATPart" | "CATShape"
        )
        || xsi_type.as_deref().is_some_and(is_authored_xsi_type)
        || format.as_deref().is_some_and(is_authored_rep_format);

    RepRefRecord {
        id,
        tag: tag.to_owned(),
        xsi_type,
        name,
        format,
        version,
        associated_file,
        discipline,
        usage,
        is_authored,
    }
}

fn parse_rep_instance(
    node: Node<'_, '_>,
    tag: &str,
    ordinal: usize,
    malformed_matrix_count: &mut u64,
) -> RepInstanceRecord {
    let mut name = attr_non_empty(node, "name");
    let mut aggregated_by = attr_non_empty(node, "aggregatedBy");
    let mut instance_of = attr_non_empty(node, "instanceOf");
    let mut relative_matrix = None;

    for child in node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "IsAggregatedBy" => {
                if let Some(value) = trimmed_text(child) {
                    aggregated_by = Some(value);
                }
            }
            "IsInstanceOf" => {
                if let Some(value) = trimmed_text(child) {
                    instance_of = Some(value);
                }
            }
            "RelativeMatrix" => {
                if let Some(text) = trimmed_text(child) {
                    if let Some(matrix) = parse_relative_matrix(&text) {
                        relative_matrix = Some(matrix);
                    } else {
                        increment_u64(malformed_matrix_count);
                    }
                } else {
                    increment_u64(malformed_matrix_count);
                }
            }
            "V_Name" | "PLM_ExternalID" if name.is_none() => {
                name = trimmed_text(child);
            }
            _ => {}
        }
    }

    let id = attr_non_empty(node, "id")
        .or_else(|| attr_non_empty(node, "plm_id"))
        .unwrap_or_else(|| format!("instrep_{ordinal}"));

    RepInstanceRecord {
        id,
        tag: tag.to_owned(),
        name,
        aggregated_by,
        instance_of,
        relative_matrix,
    }
}

fn parse_relative_matrix(text: &str) -> Option<[f64; 12]> {
    let mut values = [0.0_f64; 12];
    let mut iter = text.split_whitespace();
    for slot in &mut values {
        let token = iter.next()?;
        let parsed: f64 = token.parse().ok()?;
        if !parsed.is_finite() {
            return None;
        }
        *slot = parsed;
    }
    if iter.next().is_some() {
        return None;
    }
    Some(values)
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
        inventory.flags.set(ModelFlags::STRUCTURE_CAPPED);
        return;
    };
    if next_total > MAX_INLINE_XML_REP_BYTES {
        inventory.flags.set(ModelFlags::STRUCTURE_CAPPED);
        return;
    }
    *inline_bytes_used = next_total;
    let xml = splice_missing_namespaces(node, slice);
    inventory
        .inline_xml_reps
        .push(InlineXmlRep { owner_rep_id, xml });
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

fn parse_default_view_section(section: Node<'_, '_>, inventory: &mut ModelInventory) {
    for child in section.children().filter(Node::is_element) {
        if child.tag_name().name() != "DefaultViewProperty" {
            continue;
        }
        if inventory.default_view_properties.len() >= MAX_VIEW_PROPERTIES {
            inventory.flags.set(ModelFlags::STRUCTURE_CAPPED);
            break;
        }
        if let Some(prop) = parse_default_view_property(child) {
            inventory.default_view_properties.push(prop);
        }
    }
}

fn parse_default_view_property(node: Node<'_, '_>) -> Option<DefaultViewPropertyRecord> {
    let mut occurrence_path = Vec::new();
    let mut color = None;
    let mut invalid_color = false;
    let mut visible = None;
    let mut material_ref = None;

    for child in node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "OccurenceId" | "OccurrenceId" => {
                for id_node in child.children().filter(Node::is_element) {
                    if id_node.tag_name().name() == "id" {
                        if let Some(text) = trimmed_text(id_node) {
                            let target = parse_urn_reference(&text);
                            if !target.fragment.is_empty() {
                                occurrence_path.push(target.fragment);
                            }
                        }
                    }
                }
                if occurrence_path.is_empty() {
                    if let Some(text) = trimmed_text(child) {
                        let target = parse_urn_reference(&text);
                        if !target.fragment.is_empty() {
                            occurrence_path.push(target.fragment);
                        }
                    }
                }
            }
            "GraphicProperties" => {
                if let Some(show_attr) = attr_non_empty(child, "show") {
                    visible = parse_bool_flag(&show_attr);
                }
                for gp_child in child.children().filter(Node::is_element) {
                    match gp_child.tag_name().name() {
                        "SurfaceAttributes" => match parse_surface_color(gp_child) {
                            ColorParse::Color(parsed) => color = Some(parsed),
                            ColorParse::Invalid => invalid_color = true,
                            ColorParse::Absent => {}
                        },
                        "Show" => {
                            if let Some(raw) =
                                trimmed_text(gp_child).or_else(|| attr_non_empty(gp_child, "value"))
                            {
                                visible = parse_bool_flag(&raw);
                            }
                        }
                        "GeneralAttributes" if visible.is_none() => {
                            if let Some(show_attr) = attr_non_empty(gp_child, "show") {
                                visible = parse_bool_flag(&show_attr);
                            }
                            for ga_child in gp_child.children().filter(Node::is_element) {
                                if ga_child.tag_name().name() == "Show" {
                                    if let Some(raw) = trimmed_text(ga_child)
                                        .or_else(|| attr_non_empty(ga_child, "value"))
                                    {
                                        visible = parse_bool_flag(&raw);
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            "SurfaceAttributes" => match parse_surface_color(child) {
                ColorParse::Color(parsed) => color = Some(parsed),
                ColorParse::Invalid => invalid_color = true,
                ColorParse::Absent => {}
            },
            "Show" => {
                if let Some(raw) = trimmed_text(child).or_else(|| attr_non_empty(child, "value")) {
                    visible = parse_bool_flag(&raw);
                }
            }
            "MaterialApplication" => {
                if let Some(mat_ref) = parse_material_application(child) {
                    material_ref = Some(mat_ref);
                }
            }
            _ => {}
        }
    }

    if occurrence_path.is_empty()
        && color.is_none()
        && !invalid_color
        && visible.is_none()
        && material_ref.is_none()
    {
        return None;
    }

    Some(DefaultViewPropertyRecord {
        occurrence_path,
        color,
        visible,
        material_ref,
        invalid_color,
    })
}

fn parse_material_application(node: Node<'_, '_>) -> Option<MaterialTargetRef> {
    if let Some(raw) = attr_non_empty(node, "associatedFile")
        .or_else(|| attr_non_empty(node, "href"))
        .or_else(|| attr_non_empty(node, "materialRef"))
    {
        let parsed = parse_urn_reference(&raw);
        if !parsed.fragment.is_empty() {
            return Some(parsed);
        }
    }
    for child in node.children().filter(Node::is_element) {
        if matches!(child.tag_name().name(), "MaterialId" | "MaterialReference") {
            for id_node in child.children().filter(Node::is_element) {
                if id_node.tag_name().name() == "id" {
                    if let Some(raw) = trimmed_text(id_node) {
                        let parsed = parse_urn_reference(&raw);
                        if !parsed.fragment.is_empty() {
                            return Some(parsed);
                        }
                    }
                }
            }
            if let Some(raw) = attr_non_empty(child, "associatedFile")
                .or_else(|| attr_non_empty(child, "href"))
                .or_else(|| trimmed_text(child))
            {
                let parsed = parse_urn_reference(&raw);
                if !parsed.fragment.is_empty() {
                    return Some(parsed);
                }
            }
        }
    }
    trimmed_text(node)
        .map(|raw| parse_urn_reference(&raw))
        .filter(|parsed| !parsed.fragment.is_empty())
}

fn parse_material_ref_section(section: Node<'_, '_>, inventory: &mut ModelInventory) {
    for child in section.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "CATMatReference" => {
                increment_u64(&mut inventory.material_ref_count);
                if inventory.material_refs.len() < MAX_MATERIAL_REFS {
                    let id = attr_non_empty(child, "id")
                        .unwrap_or_else(|| format!("mat_{}", inventory.material_refs.len()));
                    let name = attr_non_empty(child, "name").or_else(|| {
                        child
                            .children()
                            .find(|c| {
                                c.is_element()
                                    && matches!(c.tag_name().name(), "V_Name" | "PLM_ExternalID")
                            })
                            .and_then(trimmed_text)
                    });
                    inventory.material_refs.push(MaterialRefRecord { id, name });
                }
            }
            "MaterialDomain" => {
                record_associated_file(child, &mut inventory.associated_files);
                if inventory.material_domains.len() < MAX_MATERIAL_REFS {
                    let id = attr_non_empty(child, "id")
                        .unwrap_or_else(|| format!("dom_{}", inventory.material_domains.len()));
                    let format = attr_non_empty(child, "format");
                    let mut color = None;
                    let mut has_textures = false;
                    for dom_child in child.children().filter(Node::is_element) {
                        match dom_child.tag_name().name() {
                            "SurfaceAttributes" => {
                                if let ColorParse::Color(parsed) = parse_surface_color(dom_child) {
                                    color = Some(parsed);
                                }
                            }
                            "Color" => {
                                if let ColorParse::Color(parsed) = parse_rgba_color_node(dom_child)
                                {
                                    color = Some(parsed);
                                }
                            }
                            "PLMRelation" => {
                                for rel_child in dom_child.children().filter(Node::is_element) {
                                    if attr_non_empty(rel_child, "associatedFile")
                                        .or_else(|| attr_non_empty(rel_child, "href"))
                                        .or_else(|| trimmed_text(rel_child))
                                        .is_some()
                                    {
                                        has_textures = true;
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                    inventory.material_domains.push(MaterialDomainRecord {
                        id,
                        format,
                        color,
                        has_textures,
                    });
                }
            }
            "MaterialDomainInstance"
                if inventory.material_domain_instances.len() < MAX_MATERIAL_REFS =>
            {
                let mut aggregated_by = attr_non_empty(child, "aggregatedBy");
                let mut instance_of = attr_non_empty(child, "instanceOf");
                for inst_child in child.children().filter(Node::is_element) {
                    match inst_child.tag_name().name() {
                        "IsAggregatedBy" => aggregated_by = trimmed_text(inst_child),
                        "IsInstanceOf" => instance_of = trimmed_text(inst_child),
                        _ => {}
                    }
                }
                inventory
                    .material_domain_instances
                    .push(MaterialDomainInstanceRecord {
                        aggregated_by,
                        instance_of,
                    });
            }
            _ => {}
        }
    }
}

fn parse_rep_image_section(section: Node<'_, '_>, inventory: &mut ModelInventory) {
    for child in section.children().filter(Node::is_element) {
        if child.tag_name().name() == "CATRepresentationImage" {
            increment_u64(&mut inventory.rep_image_count);
            record_associated_file(child, &mut inventory.associated_files);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum ColorParse {
    Absent,
    Color(RgbaColor),
    Invalid,
}

pub(crate) fn parse_surface_color(surface_attrs: Node<'_, '_>) -> ColorParse {
    let mut saw_color = false;
    for child in surface_attrs.children().filter(Node::is_element) {
        if matches!(child.tag_name().name(), "Color" | "RGBAColorType") {
            saw_color = true;
            match parse_rgba_color_node(child) {
                ColorParse::Color(color) => return ColorParse::Color(color),
                ColorParse::Invalid => return ColorParse::Invalid,
                ColorParse::Absent => {}
            }
        }
    }
    if saw_color {
        ColorParse::Invalid
    } else {
        ColorParse::Absent
    }
}

pub(crate) fn parse_line_color(line_attrs: Node<'_, '_>) -> ColorParse {
    parse_surface_color(line_attrs)
}

pub(crate) fn parse_rgba_color_node(node: Node<'_, '_>) -> ColorParse {
    let (Some(r_raw), Some(g_raw), Some(b_raw)) = (
        attr_non_empty(node, "red"),
        attr_non_empty(node, "green"),
        attr_non_empty(node, "blue"),
    ) else {
        return ColorParse::Absent;
    };
    let (Ok(r), Ok(g), Ok(b)) = (
        r_raw.parse::<f64>(),
        g_raw.parse::<f64>(),
        b_raw.parse::<f64>(),
    ) else {
        return ColorParse::Invalid;
    };
    let a = match attr_non_empty(node, "alpha") {
        Some(a_raw) => match a_raw.parse::<f64>() {
            Ok(val) => val,
            Err(_) => return ColorParse::Invalid,
        },
        None => 1.0,
    };
    if !r.is_finite()
        || !g.is_finite()
        || !b.is_finite()
        || !a.is_finite()
        || !(0.0..=1.0).contains(&r)
        || !(0.0..=1.0).contains(&g)
        || !(0.0..=1.0).contains(&b)
        || !(0.0..=1.0).contains(&a)
    {
        return ColorParse::Invalid;
    }
    ColorParse::Color(RgbaColor { r, g, b, a })
}

pub(crate) fn parse_urn_reference(raw: &str) -> MaterialTargetRef {
    let trimmed = raw.trim();
    let without_urn = trimmed
        .strip_prefix(URN_3DXML_PREFIX)
        .or_else(|| trimmed.strip_prefix(URN_3DXC_PREFIX))
        .unwrap_or(trimmed);
    if let Some((doc, frag)) = without_urn.split_once('#') {
        let doc = doc.trim();
        let frag = frag.trim();
        MaterialTargetRef {
            document: if doc.is_empty() {
                None
            } else {
                Some(doc.to_owned())
            },
            fragment: frag.to_owned(),
        }
    } else {
        MaterialTargetRef {
            document: None,
            fragment: without_urn.trim().to_owned(),
        }
    }
}

pub(crate) fn parse_bool_flag(raw: &str) -> Option<bool> {
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("true") || trimmed == "1" {
        Some(true)
    } else if trimmed.eq_ignore_ascii_case("false") || trimmed == "0" {
        Some(false)
    } else {
        None
    }
}

fn record_associated_file(node: Node<'_, '_>, files: &mut Vec<String>) {
    if files.len() >= MAX_ASSOCIATED_FILES {
        return;
    }
    let Some(raw) = node.attribute("associatedFile").map(str::trim) else {
        return;
    };
    let target = normalize_associated_target(raw);
    if !target.is_empty() {
        push_unique(files, &target);
    }
}

pub(crate) fn normalize_associated_target(raw: &str) -> String {
    let trimmed = raw.trim();
    let without_urn = trimmed
        .strip_prefix(URN_3DXML_PREFIX)
        .or_else(|| trimmed.strip_prefix(URN_3DXC_PREFIX))
        .unwrap_or(trimmed);
    without_urn
        .split('#')
        .next()
        .unwrap_or("")
        .trim()
        .to_owned()
}

pub(crate) fn is_authored_rep_format(format: &str) -> bool {
    let upper = format.trim().to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "AUTHORING"
            | "CATPART"
            | "CATSHAPE"
            | "CATPRODUCT"
            | "CATDRAWING"
            | "CAT3DREP"
            | "3DSHAPE"
            | "3DPART"
            | "EXACT"
            | "BREP"
    ) || upper.contains("AUTHORING")
        || upper.contains("CATPART")
        || upper.contains("CATSHAPE")
}

pub(crate) fn is_binary_tessellation_format(format: &str) -> bool {
    let upper = format.trim().to_ascii_uppercase();
    matches!(upper.as_str(), "UVR" | "CGR")
}

pub(crate) fn is_xml_tessellated_format(format: &str) -> bool {
    format.trim().eq_ignore_ascii_case("TESSELLATED")
}

fn is_authored_xsi_type(xsi_type: &str) -> bool {
    let lower = xsi_type.to_ascii_lowercase();
    lower.contains("vpm")
        || lower.contains("cat3drep")
        || lower.contains("catrep")
        || lower.contains("catpart")
        || lower.contains("catshape")
        || lower.contains("authoring")
}

fn is_3dxc_root_tag(tag: &str) -> bool {
    THREEDXC_ROOT_TAGS
        .iter()
        .any(|candidate| candidate.eq_ignore_ascii_case(tag))
}

fn starts_with_any_3dxc_root_tag(bytes: &[u8]) -> bool {
    THREEDXC_ROOT_TAGS.iter().any(|tag| {
        let Some(capacity) = tag.len().checked_add(1) else {
            return false;
        };
        let mut needle = Vec::with_capacity(capacity);
        needle.push(b'<');
        needle.extend_from_slice(tag.as_bytes());
        starts_with_tag_ignore_ascii_case(bytes, &needle)
    })
}

fn contains_3dxc_ascii(text: &str) -> bool {
    contains_subslice_ignore_ascii_case(text.as_bytes(), b"3dxc")
}

fn has_3dxc_target_name(path: &str) -> bool {
    std::path::Path::new(path)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("3dxc"))
        || path
            .as_bytes()
            .last_chunk::<9>()
            .is_some_and(|tail| tail.eq_ignore_ascii_case(b".3dxc.xml"))
}

fn is_truthy_flag(value: &str) -> bool {
    let trimmed = value.trim();
    trimmed.eq_ignore_ascii_case("true") || trimmed == "1"
}

pub(crate) fn attr_non_empty(node: Node<'_, '_>, name: &str) -> Option<String> {
    node.attribute(name)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

pub(crate) fn attr_xsi_type(node: Node<'_, '_>) -> Option<String> {
    node.attributes()
        .find(|attr| attr.name() == "type")
        .map(|attr| attr.value().trim().to_owned())
        .filter(|value| !value.is_empty())
}

pub(crate) fn increment_u64(counter: &mut u64) {
    *counter = counter.checked_add(1).unwrap_or(*counter);
}

fn sum_u64<const N: usize>(values: [u64; N]) -> u64 {
    values
        .into_iter()
        .fold(0_u64, |acc, value| acc.checked_add(value).unwrap_or(acc))
}

fn push_unique(list: &mut Vec<String>, item: &str) {
    if !list.iter().any(|existing| existing == item) {
        list.push(item.to_owned());
    }
}

pub(crate) fn trimmed_text(node: Node<'_, '_>) -> Option<String> {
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

fn contains_subslice_ignore_ascii_case(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() {
        return true;
    }
    haystack
        .windows(needle.len())
        .any(|window| window.eq_ignore_ascii_case(needle))
}
