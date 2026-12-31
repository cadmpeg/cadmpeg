// SPDX-License-Identifier: Apache-2.0
//! Bounded `XML` prefix sniffers and parsers for Autodesk `DWF` `manifest.xml`,
//! section `descriptor.xml`, and `DWFx` OPC metadata (`[Content_Types].xml`,
//! `_rels/.rels`, `docProps/core.xml`).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_container::has_extension;
use std::collections::BTreeMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use roxmltree::Node;

const UTF8_BOM: &[u8] = &[0xef, 0xbb, 0xbf];

// resource-cap: MAX_PROLOGUE_SKIP = 1
const MAX_PROLOGUE_SKIP: usize = 32;

// resource-cap: MAX_MANIFEST_SECTIONS = 4
const MAX_MANIFEST_SECTIONS: usize = 1024;

// resource-cap: MAX_MANIFEST_RESOURCES = 4
const MAX_MANIFEST_RESOURCES: usize = 4096;

// resource-cap: MAX_DESCRIPTOR_RESOURCES = 4
const MAX_DESCRIPTOR_RESOURCES: usize = 4096;

// resource-cap: MAX_OPC_RELS = 4
const MAX_OPC_RELS: usize = 1024;

/// Common document metadata fields collected from DWF properties or OPC core properties.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct DwfProperties {
    pub(crate) title: Option<String>,
    pub(crate) author: Option<String>,
    pub(crate) subject: Option<String>,
    pub(crate) description: Option<String>,
    pub(crate) creator: Option<String>,
    pub(crate) created: Option<String>,
    pub(crate) modified: Option<String>,
    pub(crate) source_product: Option<String>,
    pub(crate) source_product_version: Option<String>,
    pub(crate) source_filename: Option<String>,
    pub(crate) keywords: Option<String>,
    pub(crate) units: Option<String>,
}

impl DwfProperties {
    pub(crate) fn merge_missing_from(&mut self, other: &Self) {
        if self.title.is_none() {
            self.title.clone_from(&other.title);
        }
        if self.author.is_none() {
            self.author.clone_from(&other.author);
        }
        if self.subject.is_none() {
            self.subject.clone_from(&other.subject);
        }
        if self.description.is_none() {
            self.description.clone_from(&other.description);
        }
        if self.creator.is_none() {
            self.creator.clone_from(&other.creator);
        }
        if self.created.is_none() {
            self.created.clone_from(&other.created);
        }
        if self.modified.is_none() {
            self.modified.clone_from(&other.modified);
        }
        if self.source_product.is_none() {
            self.source_product.clone_from(&other.source_product);
        }
        if self.source_product_version.is_none() {
            self.source_product_version
                .clone_from(&other.source_product_version);
        }
        if self.source_filename.is_none() {
            self.source_filename.clone_from(&other.source_filename);
        }
        if self.keywords.is_none() {
            self.keywords.clone_from(&other.keywords);
        }
        if self.units.is_none() {
            self.units.clone_from(&other.units);
        }
    }
}

/// High-level DWF section role classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum SectionRole {
    EPlot,
    EModel,
    EPlotGlobal,
    EModelGlobal,
    Data,
    Signatures,
    Other,
}

impl SectionRole {
    pub(crate) fn from_type_str(value: &str) -> Self {
        let lower = value.to_ascii_lowercase();
        if lower.contains("eplotglobal") {
            Self::EPlotGlobal
        } else if lower.contains("emodelglobal") {
            Self::EModelGlobal
        } else if lower.contains("eplot") {
            Self::EPlot
        } else if lower.contains("emodel") {
            Self::EModel
        } else if lower.contains("signature") {
            Self::Signatures
        } else if lower.contains(".data") || lower == "data" {
            Self::Data
        } else {
            Self::Other
        }
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::EPlot => "ePlot",
            Self::EModel => "eModel",
            Self::EPlotGlobal => "ePlotGlobal",
            Self::EModelGlobal => "eModelGlobal",
            Self::Data => "Data",
            Self::Signatures => "Signatures",
            Self::Other => "Other",
        }
    }
}

/// One resource entry declared inside `<dwf:Toc>` or `<Resources>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DwfResource {
    pub(crate) role: Option<String>,
    pub(crate) mime: Option<String>,
    pub(crate) href: Option<String>,
}

impl DwfResource {
    pub(crate) fn is_descriptor(&self) -> bool {
        self.role
            .as_deref()
            .is_some_and(|role| role.eq_ignore_ascii_case("descriptor"))
            || self
                .href
                .as_deref()
                .is_some_and(|href| href.to_ascii_lowercase().ends_with("descriptor.xml"))
    }

    pub(crate) fn is_w2d(&self) -> bool {
        self.mime
            .as_deref()
            .is_some_and(|mime| mime.eq_ignore_ascii_case("application/x-w2d"))
            || self
                .role
                .as_deref()
                .is_some_and(|role| role.eq_ignore_ascii_case("2d graphics"))
            || self
                .href
                .as_deref()
                .is_some_and(|href| has_extension(&href, "w2d"))
    }

    pub(crate) fn is_w3d(&self) -> bool {
        self.mime
            .as_deref()
            .is_some_and(|mime| mime.eq_ignore_ascii_case("application/x-w3d"))
            || self
                .role
                .as_deref()
                .is_some_and(|role| role.eq_ignore_ascii_case("3d graphics"))
            || self
                .href
                .as_deref()
                .is_some_and(|href| has_extension(&href, "w3d"))
    }

    pub(crate) fn is_thumbnail(&self) -> bool {
        self.role.as_deref().is_some_and(|role| {
            let lower = role.to_ascii_lowercase();
            lower.contains("thumbnail") || lower.contains("preview") || lower == "icon"
        })
    }

    pub(crate) fn is_object_data(&self) -> bool {
        self.role.as_deref().is_some_and(|role| {
            let lower = role.to_ascii_lowercase();
            lower.contains("object definition")
                || lower.contains("content definition")
                || lower.contains("content presentation")
        })
    }
}

/// One `<dwf:Section>` declared in `manifest.xml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ManifestSection {
    pub(crate) role: SectionRole,
    pub(crate) name: Option<String>,
    pub(crate) title: Option<String>,
    pub(crate) descriptor_href: Option<String>,
    pub(crate) resources: Vec<DwfResource>,
}

/// Parsed summary of a DWF `manifest.xml` document.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct DwfManifestInfo {
    pub(crate) version: Option<String>,
    pub(crate) object_id: Option<String>,
    pub(crate) properties: DwfProperties,
    pub(crate) interfaces: Vec<String>,
    pub(crate) sections: Vec<ManifestSection>,
    pub(crate) sections_capped: bool,
    pub(crate) resources_capped: bool,
    pub(crate) dependency_count: u64,
}

impl DwfManifestInfo {
    pub(crate) fn section_role_counts(&self) -> BTreeMap<&'static str, u64> {
        let mut counts = BTreeMap::new();
        for section in &self.sections {
            let entry = counts.entry(section.role.label()).or_insert(0_u64);
            *entry = entry.checked_add(1).unwrap_or(*entry);
        }
        counts
    }
}

/// Parsed summary of a DWF section `descriptor.xml`.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct SectionDescriptorInfo {
    pub(crate) role: Option<SectionRole>,
    pub(crate) title: Option<String>,
    pub(crate) units: Option<String>,
    pub(crate) properties: DwfProperties,
    pub(crate) resources: Vec<DwfResource>,
    pub(crate) resources_capped: bool,
}

/// Parsed OPC `_rels/.rels` summary for `DWFx` packages.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct OpcRelsInfo {
    pub(crate) document_sequence_target: Option<String>,
    pub(crate) fixed_document_sequence_target: Option<String>,
    pub(crate) core_properties_target: Option<String>,
    pub(crate) manifest_targets: Vec<String>,
}

/// Parsed OPC `[Content_Types].xml` summary for `DWFx` packages.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct ContentTypesInfo {
    pub(crate) manifest_overrides: Vec<String>,
    pub(crate) descriptor_overrides: Vec<String>,
}

/// Checks whether expanded leading bytes look like a DWF `manifest.xml`
/// (and explicitly rejects Dassault 3DXML `Manifest.xml`).
pub(crate) fn looks_like_dwf_manifest_prefix(bytes: &[u8]) -> bool {
    let Some(rest) = skip_xml_prologue(bytes) else {
        return false;
    };
    if contains_subslice(rest, b"www.3ds.com")
        || contains_subslice(rest, b"Manifest.xsd")
        || contains_subslice(rest, b"<Root>")
        || contains_subslice(rest, b"<Root ")
    {
        return false;
    }
    if starts_with_tag(rest, b"<dwf:Manifest") {
        return true;
    }
    if !starts_with_tag(rest, b"<Manifest") {
        return false;
    }
    contains_subslice(rest, b"dwf:")
        || contains_subslice(rest, b"com.autodesk.dwf")
        || contains_subslice(rest, b"schemas.autodesk.com/dwf")
        || contains_subslice(rest, b"<Sections")
        || contains_subslice(rest, b"<Interfaces")
        || contains_subslice(rest, b"<Section ")
}

/// Checks whether expanded leading bytes look like a DWF section `descriptor.xml`.
pub(crate) fn looks_like_dwf_descriptor_prefix(bytes: &[u8]) -> bool {
    let Some(rest) = skip_xml_prologue(bytes) else {
        return false;
    };
    if starts_with_tag(rest, b"<ePlot:Section")
        || starts_with_tag(rest, b"<eModel:Section")
        || starts_with_tag(rest, b"<ePlotGlobal:Section")
        || starts_with_tag(rest, b"<eModelGlobal:Section")
        || starts_with_tag(rest, b"<dwf:Section")
    {
        return true;
    }
    if !starts_with_tag(rest, b"<Section") {
        return false;
    }
    contains_subslice(rest, b"autodesk.com")
        || contains_subslice(rest, b"ePlot")
        || contains_subslice(rest, b"eModel")
        || contains_subslice(rest, b"dwf:")
}

/// Checks whether expanded leading bytes of `_rels/.rels` declare an Autodesk DWF/`DWFx` relationship.
pub(crate) fn looks_like_dwfx_rels_prefix(bytes: &[u8]) -> bool {
    let Some(rest) = skip_xml_prologue(bytes) else {
        return false;
    };
    if !starts_with_tag(rest, b"<Relationships") {
        return false;
    }
    contains_subslice_ascii_case(rest, b"schemas.autodesk.com/dwfx/")
        || contains_subslice_ascii_case(rest, b"schemas.autodesk.com/dwf/")
}

/// Checks whether expanded leading bytes of `[Content_Types].xml` declare DWF/`DWFx` MIME types.
pub(crate) fn looks_like_dwfx_content_types_prefix(bytes: &[u8]) -> bool {
    let Some(rest) = skip_xml_prologue(bytes) else {
        return false;
    };
    if !starts_with_tag(rest, b"<Types") {
        return false;
    }
    contains_subslice_ascii_case(rest, b"application/x-w2d")
        || contains_subslice_ascii_case(rest, b"application/x-w3d")
        || contains_subslice_ascii_case(rest, b"autodesk.dwf")
        || contains_subslice_ascii_case(rest, b"dwfx")
}

/// Parses a DWF `manifest.xml` document using `DecodeContext::parse_xml`.
pub(crate) fn parse_dwf_manifest(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
) -> Result<DwfManifestInfo, CodecError> {
    let text = decode_utf8(bytes, "DWF manifest.xml")?;
    let doc = ctx.parse_xml(text, "DWF manifest.xml")?;
    let root = doc.root_element();
    if root.tag_name().name() != "Manifest" {
        return Err(CodecError::malformed(
            "`manifest.xml` root element is not `<Manifest>`",
        ));
    }

    let mut has_3dxml_root_child = false;
    let mut has_dwf_child = false;
    for child in root.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "Root" => has_3dxml_root_child = true,
            "Sections" | "Interfaces" | "Properties" | "Dependencies" | "Section" => {
                has_dwf_child = true;
            }
            _ => {}
        }
    }
    let is_dwf_ns = root
        .tag_name()
        .namespace()
        .is_some_and(|ns| ns.to_ascii_lowercase().contains("dwf"))
        || root.attribute("version").is_some();
    if has_3dxml_root_child && !has_dwf_child && !is_dwf_ns {
        return Err(CodecError::malformed(
            "`manifest.xml` is not a DWF manifest",
        ));
    }

    let mut info = DwfManifestInfo {
        version: non_empty_attr(root, "version"),
        object_id: non_empty_attr(root, "objectId"),
        ..DwfManifestInfo::default()
    };

    let mut total_resources: usize = 0;

    for child in root.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "Properties" => parse_property_list(child, &mut info.properties),
            "Interfaces" => {
                for iface in child.children().filter(Node::is_element) {
                    if iface.tag_name().name() == "Interface" {
                        if let Some(name) =
                            non_empty_attr(iface, "name").or_else(|| non_empty_attr(iface, "href"))
                        {
                            push_unique(&mut info.interfaces, &name);
                        }
                    }
                }
            }
            "Sections" => {
                for sec in child.children().filter(Node::is_element) {
                    if sec.tag_name().name() != "Section" {
                        continue;
                    }
                    if info.sections.len() >= MAX_MANIFEST_SECTIONS {
                        info.sections_capped = true;
                        break;
                    }
                    let parsed = parse_manifest_section(
                        sec,
                        &mut total_resources,
                        &mut info.resources_capped,
                    );
                    info.sections.push(parsed);
                }
            }
            "Section" => {
                if info.sections.len() < MAX_MANIFEST_SECTIONS {
                    let parsed = parse_manifest_section(
                        child,
                        &mut total_resources,
                        &mut info.resources_capped,
                    );
                    info.sections.push(parsed);
                } else {
                    info.sections_capped = true;
                }
            }
            "Dependencies" => {
                for dep in child.children().filter(Node::is_element) {
                    if dep.tag_name().name() == "Dependency" {
                        info.dependency_count = info
                            .dependency_count
                            .checked_add(1)
                            .unwrap_or(info.dependency_count);
                    }
                }
            }
            _ => {}
        }
    }

    Ok(info)
}

/// Parses a DWF section `descriptor.xml` document.
pub(crate) fn parse_section_descriptor(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
) -> Result<SectionDescriptorInfo, CodecError> {
    let text = decode_utf8(bytes, "DWF section descriptor.xml")?;
    let doc = ctx.parse_xml(text, "DWF section descriptor.xml")?;
    let root = doc.root_element();
    let root_name = root.tag_name().name();
    if root_name != "Section" && root_name != "GlobalSection" {
        return Err(CodecError::malformed(
            "`descriptor.xml` root element is not `<Section>`",
        ));
    }

    let role = infer_descriptor_role(root);
    let mut info = SectionDescriptorInfo {
        role,
        title: non_empty_attr(root, "title"),
        ..SectionDescriptorInfo::default()
    };

    for child in root.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "Properties" => parse_property_list(child, &mut info.properties),
            "Paper" => {
                if info.units.is_none() {
                    info.units = non_empty_attr(child, "units");
                }
            }
            "Units" | "Unit" => {
                if info.units.is_none() {
                    info.units = non_empty_attr(child, "units")
                        .or_else(|| non_empty_attr(child, "type"))
                        .or_else(|| non_empty_attr(child, "name"))
                        .or_else(|| trimmed_text(child));
                }
            }
            "Space" => {
                if info.units.is_none() {
                    info.units = non_empty_attr(child, "units");
                }
                for grand in child.children().filter(Node::is_element) {
                    if (grand.tag_name().name() == "Units" || grand.tag_name().name() == "Unit")
                        && info.units.is_none()
                    {
                        info.units = non_empty_attr(grand, "units")
                            .or_else(|| non_empty_attr(grand, "type"))
                            .or_else(|| non_empty_attr(grand, "name"))
                            .or_else(|| trimmed_text(grand));
                    }
                }
            }
            "Resources" => {
                for res in child.children().filter(Node::is_element) {
                    if info.resources.len() >= MAX_DESCRIPTOR_RESOURCES {
                        info.resources_capped = true;
                        break;
                    }
                    let parsed = parse_resource_node(res);
                    if parsed.href.is_some() || parsed.role.is_some() || parsed.mime.is_some() {
                        info.resources.push(parsed);
                    }
                }
            }
            _ => {}
        }
    }

    if info.units.is_none() {
        info.units.clone_from(&info.properties.units);
    }
    if info.properties.title.is_none() {
        info.properties.title.clone_from(&info.title);
    }

    Ok(info)
}

/// Parses OPC `_rels/.rels` to extract `DWFx` and XPS relationship targets.
pub(crate) fn parse_opc_rels(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
) -> Result<OpcRelsInfo, CodecError> {
    let text = decode_utf8(bytes, "OPC _rels/.rels")?;
    let doc = ctx.parse_xml(text, "OPC _rels/.rels")?;
    let root = doc.root_element();
    if root.tag_name().name() != "Relationships" {
        return Err(CodecError::malformed(
            "`_rels/.rels` root element is not `<Relationships>`",
        ));
    }

    let mut info = OpcRelsInfo::default();
    for child in root
        .children()
        .filter(|node| node.is_element() && node.tag_name().name() == "Relationship")
        .take(MAX_OPC_RELS)
    {
        let rel_type = non_empty_attr(child, "Type").unwrap_or_default();
        let target = non_empty_attr(child, "Target");
        let type_lower = rel_type.to_ascii_lowercase();

        if type_lower.contains("schemas.autodesk.com/dwfx/")
            || type_lower.contains("schemas.autodesk.com/dwf/")
        {
            if type_lower.contains("documentsequence") && info.document_sequence_target.is_none() {
                info.document_sequence_target.clone_from(&target);
            }
            if type_lower.contains("manifest") {
                if let Some(t) = &target {
                    push_unique(&mut info.manifest_targets, t);
                }
            }
        }
        if type_lower.contains("fixedrepresentation")
            && info.fixed_document_sequence_target.is_none()
        {
            info.fixed_document_sequence_target.clone_from(&target);
        }
        if type_lower.contains("metadata/core-properties") && info.core_properties_target.is_none()
        {
            info.core_properties_target.clone_from(&target);
        }
        if let Some(t) = &target {
            if t.to_ascii_lowercase().ends_with("manifest.xml") {
                push_unique(&mut info.manifest_targets, t);
            }
        }
    }

    Ok(info)
}

/// Parses OPC `[Content_Types].xml` to extract DWF/`DWFx` manifest and descriptor overrides.
pub(crate) fn parse_content_types(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
) -> Result<ContentTypesInfo, CodecError> {
    let text = decode_utf8(bytes, "OPC [Content_Types].xml")?;
    let doc = ctx.parse_xml(text, "OPC [Content_Types].xml")?;
    let root = doc.root_element();
    if root.tag_name().name() != "Types" {
        return Err(CodecError::malformed(
            "`[Content_Types].xml` root element is not `<Types>`",
        ));
    }

    let mut info = ContentTypesInfo::default();
    for child in root.children().filter(Node::is_element).take(MAX_OPC_RELS) {
        if child.tag_name().name() == "Override" {
            if let Some(part_name) = non_empty_attr(child, "PartName") {
                let lower = part_name.to_ascii_lowercase();
                if lower.ends_with("/manifest.xml") || lower == "/manifest.xml" {
                    push_unique(&mut info.manifest_overrides, &part_name);
                } else if lower.ends_with("/descriptor.xml") || lower == "/descriptor.xml" {
                    push_unique(&mut info.descriptor_overrides, &part_name);
                }
            }
        }
    }

    Ok(info)
}

/// Parses OPC `docProps/core.xml` (`<cp:coreProperties>`) metadata.
pub(crate) fn parse_core_properties(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
) -> Result<DwfProperties, CodecError> {
    let text = decode_utf8(bytes, "OPC core properties")?;
    let doc = ctx.parse_xml(text, "OPC core properties")?;
    let root = doc.root_element();
    if root.tag_name().name() != "coreProperties" {
        return Err(CodecError::malformed(
            "OPC core properties root element is not `<coreProperties>`",
        ));
    }

    let mut props = DwfProperties::default();
    for child in root.children().filter(Node::is_element) {
        let Some(value) = trimmed_text(child) else {
            continue;
        };
        match child.tag_name().name() {
            "title" => props.title = Some(value),
            "creator" => props.author = Some(value),
            "subject" => props.subject = Some(value),
            "description" => props.description = Some(value),
            "keywords" => props.keywords = Some(value),
            "created" => props.created = Some(value),
            "modified" => props.modified = Some(value),
            _ => {}
        }
    }

    Ok(props)
}

fn parse_manifest_section(
    sec: Node<'_, '_>,
    total_resources: &mut usize,
    resources_capped: &mut bool,
) -> ManifestSection {
    let section_type = non_empty_attr(sec, "type");
    let role = section_type
        .as_deref()
        .map_or(SectionRole::Other, SectionRole::from_type_str);
    let mut descriptor_href = None;
    let mut resources = Vec::new();

    for child in sec.children().filter(Node::is_element) {
        if child.tag_name().name() == "Toc" {
            for res in child.children().filter(Node::is_element) {
                if res.tag_name().name() != "Resource" {
                    continue;
                }
                if *total_resources >= MAX_MANIFEST_RESOURCES {
                    *resources_capped = true;
                    break;
                }
                let Some(next_total) = total_resources.checked_add(1) else {
                    *resources_capped = true;
                    break;
                };
                *total_resources = next_total;
                let parsed = parse_resource_node(res);
                if parsed.is_descriptor() && descriptor_href.is_none() {
                    descriptor_href.clone_from(&parsed.href);
                }
                resources.push(parsed);
            }
        }
    }

    ManifestSection {
        role,
        name: non_empty_attr(sec, "name"),
        title: non_empty_attr(sec, "title"),
        descriptor_href,
        resources,
    }
}

fn parse_resource_node(node: Node<'_, '_>) -> DwfResource {
    DwfResource {
        role: non_empty_attr(node, "role"),
        mime: non_empty_attr(node, "mime"),
        href: non_empty_attr(node, "href"),
    }
}

fn set_if_none(slot: &mut Option<String>, value: String) {
    if slot.is_none() {
        *slot = Some(value);
    }
}

fn parse_property_list(properties_node: Node<'_, '_>, out: &mut DwfProperties) {
    for child in properties_node.children().filter(Node::is_element) {
        if child.tag_name().name() != "Property" {
            continue;
        }
        let Some(name) = non_empty_attr(child, "name") else {
            continue;
        };
        let Some(value) = non_empty_attr(child, "value").or_else(|| trimmed_text(child)) else {
            continue;
        };
        match name.to_ascii_lowercase().as_str() {
            "title" => set_if_none(&mut out.title, value),
            "author" => set_if_none(&mut out.author, value),
            "subject" => set_if_none(&mut out.subject, value),
            "description" => set_if_none(&mut out.description, value),
            "creator" => set_if_none(&mut out.creator, value),
            "created" | "creation_time" | "creationtime" => set_if_none(&mut out.created, value),
            "modified" | "modification_time" | "modificationtime" => {
                set_if_none(&mut out.modified, value);
            }
            "sourceproductname" | "source_product_name" => {
                set_if_none(&mut out.source_product, value);
            }
            "sourceproductversion" | "source_product_version" => {
                set_if_none(&mut out.source_product_version, value);
            }
            "sourcefilename" | "source_filename" => {
                set_if_none(&mut out.source_filename, value);
            }
            "keywords" => set_if_none(&mut out.keywords, value),
            "units" | "unit" => set_if_none(&mut out.units, value),
            _ => {}
        }
    }
}

fn infer_descriptor_role(root: Node<'_, '_>) -> Option<SectionRole> {
    if let Some(ns) = root.tag_name().namespace() {
        let role = SectionRole::from_type_str(ns);
        if role != SectionRole::Other {
            return Some(role);
        }
    }
    if let Some(ty) = root.attribute("type") {
        let role = SectionRole::from_type_str(ty);
        if role != SectionRole::Other {
            return Some(role);
        }
    }
    if let Some(name) = root.attribute("name") {
        let role = SectionRole::from_type_str(name);
        if role != SectionRole::Other {
            return Some(role);
        }
    }
    None
}

fn decode_utf8<'a>(bytes: &'a [u8], label: &str) -> Result<&'a str, CodecError> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| CodecError::malformed(format!("{label} is not valid UTF-8")))?;
    Ok(text.strip_prefix('\u{feff}').unwrap_or(text))
}

fn non_empty_attr(node: Node<'_, '_>, name: &str) -> Option<String> {
    let value = node.attribute(name)?.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

fn trimmed_text(node: Node<'_, '_>) -> Option<String> {
    let text = node.text()?.trim();
    (!text.is_empty()).then(|| text.to_owned())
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

fn contains_subslice_ascii_case(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() {
        return true;
    }
    haystack
        .windows(needle.len())
        .any(|window| window.eq_ignore_ascii_case(needle))
}

#[cfg(test)]
mod tests {
    use super::{
        looks_like_dwf_descriptor_prefix, looks_like_dwf_manifest_prefix,
        looks_like_dwfx_content_types_prefix, looks_like_dwfx_rels_prefix,
    };

    #[test]
    fn manifest_prefix_distinguishes_dwf_from_3dxml() {
        let dwf = br#"<?xml version="1.0" encoding="utf-8"?><dwf:Manifest version="6.0" xmlns:dwf="http://schemas.autodesk.com/dwf/2003/manifest"><dwf:Sections/></dwf:Manifest>"#;
        let dwf_unprefixed =
            br#"<Manifest version="6.0"><Sections><Section type="com.autodesk.dwf.ePlot"/></Sections></Manifest>"#;
        let threedxml = br#"<?xml version="1.0" encoding="utf-8"?><Manifest xsi:noNamespaceSchemaLocation="Manifest.xsd"><Root>Part.3dxml</Root></Manifest>"#;

        assert!(looks_like_dwf_manifest_prefix(dwf));
        assert!(looks_like_dwf_manifest_prefix(dwf_unprefixed));
        assert!(!looks_like_dwf_manifest_prefix(threedxml));
    }

    #[test]
    fn descriptor_and_opc_prefixes_match_dwf_only() {
        assert!(looks_like_dwf_descriptor_prefix(
            br#"<?xml version="1.0"?><eModel:Section version="1.0" xmlns:eModel="http://schemas.autodesk.com/dwf/eModel"/>"#
        ));
        assert!(!looks_like_dwf_descriptor_prefix(b"<Document/>"));

        assert!(looks_like_dwfx_rels_prefix(
            br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Type="http://schemas.autodesk.com/dwfx/2007/relationships/documentsequence" Target="/dwf/documents/1/documentSequence.ds"/></Relationships>"#
        ));
        assert!(!looks_like_dwfx_rels_prefix(
            br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#
        ));

        assert!(looks_like_dwfx_content_types_prefix(
            br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="w3d" ContentType="application/x-w3d"/></Types>"#
        ));
        assert!(!looks_like_dwfx_content_types_prefix(
            br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/></Types>"#
        ));
    }
}
