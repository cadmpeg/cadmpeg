// SPDX-License-Identifier: Apache-2.0
//! Bounded XML prefix sniffers and parsers for ASCON KOMPAS-3D `MetaInfo` and
//! `MetaProductInfo` manifests.
#![cfg_attr(
    not(test),
    deny(
        clippy::arithmetic_side_effects,
        clippy::disallowed_methods,
        clippy::indexing_slicing
    )
)]

use std::borrow::Cow;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::text::attribute_text_checked;
use cadmpeg_core::CodecError;
use roxmltree::Node;

use crate::dialect::KompasDocKind;

const UTF8_BOM: &[u8] = &[0xef, 0xbb, 0xbf];
const UTF16LE_BOM: &[u8] = &[0xff, 0xfe];
const UTF16BE_BOM: &[u8] = &[0xfe, 0xff];

// resource-cap: MAX_PROLOGUE_SKIP = 1
const MAX_PROLOGUE_SKIP: usize = 32;

// resource-cap: MAX_XML_NODES = 4
const MAX_XML_NODES: usize = 16_384;

// resource-cap: MAX_EXTERNAL_REFS = 4
pub(crate) const MAX_EXTERNAL_REFS: usize = 256;

// resource-cap: MAX_SHEETS = 4
pub(crate) const MAX_SHEETS: usize = 128;

// resource-cap: MAX_SNIFF_BYTES = 1
const MAX_SNIFF_BYTES: usize = 8192;

/// One external component or source-model reference extracted from KOMPAS-3D
/// assembly (`.a3d`) or drawing (`.cdw`) metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ExternalRef {
    pub(crate) path: String,
    pub(crate) name: Option<String>,
    pub(crate) designation: Option<String>,
    pub(crate) kind: Option<KompasDocKind>,
}

/// Structured metadata collected from KOMPAS-3D XML manifests (`MetaInfo`,
/// `MetaProductInfo`) or legacy OLE2 property/header streams.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct KompasMetadata {
    pub(crate) doc_kind: Option<KompasDocKind>,
    pub(crate) kompas_version: Option<String>,
    pub(crate) application: Option<String>,
    pub(crate) title: Option<String>,
    pub(crate) designation: Option<String>,
    pub(crate) subject: Option<String>,
    pub(crate) author: Option<String>,
    pub(crate) organization: Option<String>,
    pub(crate) material: Option<String>,
    pub(crate) mass: Option<String>,
    pub(crate) density: Option<String>,
    pub(crate) volume: Option<String>,
    pub(crate) area: Option<String>,
    pub(crate) units: Option<String>,
    pub(crate) comments: Option<String>,
    pub(crate) keywords: Option<String>,
    pub(crate) created: Option<String>,
    pub(crate) modified: Option<String>,
    pub(crate) sheets: Vec<String>,
    pub(crate) external_refs: Vec<ExternalRef>,
    pub(crate) capped: bool,
}

impl KompasMetadata {
    /// Merges missing scalar fields and deduplicated sheet/reference entries
    /// from `other` into `self`.
    pub(crate) fn merge_from(&mut self, other: Self) {
        if self.doc_kind.is_none() {
            self.doc_kind = other.doc_kind;
        }
        set_if_none(&mut self.kompas_version, other.kompas_version);
        set_if_none(&mut self.application, other.application);
        set_if_none(&mut self.title, other.title);
        set_if_none(&mut self.designation, other.designation);
        set_if_none(&mut self.subject, other.subject);
        set_if_none(&mut self.author, other.author);
        set_if_none(&mut self.organization, other.organization);
        set_if_none(&mut self.material, other.material);
        set_if_none(&mut self.mass, other.mass);
        set_if_none(&mut self.density, other.density);
        set_if_none(&mut self.volume, other.volume);
        set_if_none(&mut self.area, other.area);
        set_if_none(&mut self.units, other.units);
        set_if_none(&mut self.comments, other.comments);
        set_if_none(&mut self.keywords, other.keywords);
        set_if_none(&mut self.created, other.created);
        set_if_none(&mut self.modified, other.modified);
        for sheet in other.sheets {
            self.push_sheet(&sheet);
        }
        for ext_ref in other.external_refs {
            self.push_external_ref(ext_ref);
        }
        self.capped |= other.capped;
    }

    pub(crate) fn push_sheet(&mut self, raw: &str) {
        let Some(cleaned) = clean_text(raw) else {
            return;
        };
        if self
            .sheets
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(&cleaned))
        {
            return;
        }
        if self.sheets.len() >= MAX_SHEETS {
            self.capped = true;
            return;
        }
        self.sheets.push(cleaned);
    }

    pub(crate) fn push_external_ref(&mut self, candidate: ExternalRef) {
        let Some(path) = clean_text(&candidate.path) else {
            return;
        };
        if let Some(existing) = self
            .external_refs
            .iter_mut()
            .find(|item| item.path.eq_ignore_ascii_case(&path))
        {
            if existing.name.is_none() {
                existing.name = candidate.name.and_then(|value| clean_text(&value));
            }
            if existing.designation.is_none() {
                existing.designation = candidate.designation.and_then(|value| clean_text(&value));
            }
            if existing.kind.is_none() {
                existing.kind = candidate.kind.or_else(|| kind_from_path(&path));
            }
            return;
        }
        if self.external_refs.len() >= MAX_EXTERNAL_REFS {
            self.capped = true;
            return;
        }
        self.external_refs.push(ExternalRef {
            kind: candidate.kind.or_else(|| kind_from_path(&path)),
            path,
            name: candidate.name.and_then(|value| clean_text(&value)),
            designation: candidate.designation.and_then(|value| clean_text(&value)),
        });
    }
}

/// Checks whether expanded leading bytes look like a KOMPAS-3D `MetaProductInfo`
/// XML manifest while rejecting unrelated XML vocabularies.
pub(crate) fn looks_like_meta_product_info_prefix(bytes: &[u8]) -> bool {
    let Some(text) = decode_prefix_text(bytes) else {
        return false;
    };
    let Some(rest) = skip_xml_prologue(text.as_bytes()) else {
        return false;
    };
    if has_foreign_xml_markers(rest) {
        return false;
    }
    starts_with_tag_ci(rest, b"<metaproductinfo")
        || starts_with_tag_ci(rest, b"<productinfo")
        || starts_with_tag_ci(rest, b"<kompasproductinfo")
        || starts_with_tag_ci(rest, b"<objects")
        || (starts_with_tag_ci(rest, b"<metainfo") && has_kompas_xml_markers(rest))
}

/// Checks whether expanded leading bytes look like a KOMPAS-3D `MetaInfo` XML
/// manifest while rejecting generic or foreign XML documents.
pub(crate) fn looks_like_meta_info_prefix(bytes: &[u8]) -> bool {
    let Some(text) = decode_prefix_text(bytes) else {
        return false;
    };
    let Some(rest) = skip_xml_prologue(text.as_bytes()) else {
        return false;
    };
    if has_foreign_xml_markers(rest) {
        return false;
    }
    if starts_with_tag_ci(rest, b"<kompasmetainfo")
        || starts_with_tag_ci(rest, b"<kompasdocument")
        || starts_with_tag_ci(rest, b"<metaproductinfo")
    {
        return true;
    }
    if starts_with_tag_ci(rest, b"<metainfo") || starts_with_tag_ci(rest, b"<documentmetainfo") {
        return has_kompas_xml_markers(rest);
    }
    false
}

/// Checks whether arbitrary XML bytes carry explicit KOMPAS-3D XML markers.
pub(crate) fn looks_like_kompas_xml(bytes: &[u8]) -> bool {
    looks_like_meta_product_info_prefix(bytes) || looks_like_meta_info_prefix(bytes)
}

/// Parses a KOMPAS-3D `MetaInfo` or `MetaProductInfo` XML document into
/// structured [`KompasMetadata`].
pub(crate) fn parse_kompas_xml(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    label: &str,
) -> Result<KompasMetadata, CodecError> {
    let text = decode_xml_text(bytes, label)?;
    let doc = ctx.parse_xml(&text, "KOMPAS XML manifest")?;
    let root = doc.root_element();
    let root_name = root.tag_name().name();

    if root_name.eq_ignore_ascii_case("Manifest")
        || root_name.eq_ignore_ascii_case("Types")
        || root_name.eq_ignore_ascii_case("Relationships")
    {
        return Err(CodecError::malformed(format!(
            "{label} root element `<{root_name}>` is not a KOMPAS-3D metadata manifest"
        )));
    }

    let mut meta = KompasMetadata::default();
    if let Some(kind) = infer_kind_from_root(root) {
        meta.doc_kind = Some(kind);
    }

    for (visited, node) in doc.descendants().filter(Node::is_element).enumerate() {
        if visited >= MAX_XML_NODES {
            meta.capped = true;
            break;
        }

        let tag = node.tag_name().name();
        let tag_lower = tag.to_ascii_lowercase();

        // Capture attributes directly on any container/info/root element.
        extract_node_attributes(node, &tag_lower, &mut meta);

        // Capture `<property name="..." value="..."/>` or `<property id="...">text</property>`.
        if tag_lower == "property" || tag_lower == "prop" || tag_lower == "param" {
            extract_property_element(node, &mut meta);
            continue;
        }

        // Capture `<sheet .../>` entries for drawings.
        if tag_lower == "sheet" || tag_lower == "format" && node.attribute("sheet").is_some() {
            extract_sheet_element(node, &mut meta);
            continue;
        }

        // Capture external component / referenced document elements.
        if is_reference_element(&tag_lower) {
            extract_reference_element(node, &mut meta);
        }

        // Capture scalar text-content elements (`<title>...</title>`, `<designation>...</designation>`, etc.).
        if let Some(value) = direct_trimmed_text(node) {
            assign_field_by_name(&tag_lower, &value, &mut meta);
        }
    }

    Ok(meta)
}

pub(crate) fn clean_text(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (cleaned, _) = attribute_text_checked(trimmed);
    cleaned
}

pub(crate) fn kind_from_path(path: &str) -> Option<KompasDocKind> {
    let ext = std::path::Path::new(path.trim()).extension()?;
    if ext.eq_ignore_ascii_case("m3d") {
        Some(KompasDocKind::Part)
    } else if ext.eq_ignore_ascii_case("a3d") {
        Some(KompasDocKind::Assembly)
    } else if ext.eq_ignore_ascii_case("cdw") {
        Some(KompasDocKind::Drawing)
    } else {
        None
    }
}

fn infer_kind_from_root(root: Node<'_, '_>) -> Option<KompasDocKind> {
    for attr in ["docType", "documentType", "type", "fileType", "kind", "ext"] {
        if let Some(val) = attr_ci(root, attr) {
            if let Some(kind) = KompasDocKind::from_token(&val) {
                return Some(kind);
            }
        }
    }
    let tag = root.tag_name().name().to_ascii_lowercase();
    if tag.contains("assembly") {
        Some(KompasDocKind::Assembly)
    } else if tag.contains("drawing") {
        Some(KompasDocKind::Drawing)
    } else if tag.contains("part") && !tag.contains("product") {
        Some(KompasDocKind::Part)
    } else {
        None
    }
}

fn extract_node_attributes(node: Node<'_, '_>, tag_lower: &str, meta: &mut KompasMetadata) {
    // Avoid pulling child component attributes (like `<component name="Bolt"/>`) into
    // the root document's title/designation/material fields.
    if is_reference_element(tag_lower)
        || tag_lower == "property"
        || tag_lower == "prop"
        || tag_lower == "param"
        || tag_lower == "sheet"
    {
        return;
    }

    for attr in node.attributes() {
        let key = attr.name().to_ascii_lowercase();
        let val = attr.value().trim();
        if val.is_empty() {
            continue;
        }
        match key.as_str() {
            "doctype" | "documenttype" | "filetype" | "documentkind" | "ext" => {
                if meta.doc_kind.is_none() {
                    meta.doc_kind = KompasDocKind::from_token(val);
                }
            }
            "type" if is_document_header_tag(tag_lower) => {
                if meta.doc_kind.is_none() {
                    meta.doc_kind = KompasDocKind::from_token(val);
                }
            }
            "version" | "kompasversion" | "appversion" | "formatversion" | "productversion"
            | "creatorversion"
                if is_document_header_tag(tag_lower) || key != "version" =>
            {
                set_if_none(&mut meta.kompas_version, clean_text(val));
            }
            "application" | "app" | "appname" | "product" | "software" => {
                set_if_none(&mut meta.application, clean_text(val));
            }
            "title" | "documentname" | "productname" | "partname" => {
                set_if_none(&mut meta.title, clean_text(val));
            }
            "name" if is_document_header_tag(tag_lower) => {
                set_if_none(&mut meta.title, clean_text(val));
            }
            "designation" | "marking" | "mark" | "partnumber" | "number"
                if is_document_header_tag(tag_lower) || key != "number" =>
            {
                set_if_none(&mut meta.designation, clean_text(val));
            }
            "subject" => set_if_none(&mut meta.subject, clean_text(val)),
            "author" | "creator" => set_if_none(&mut meta.author, clean_text(val)),
            "organization" | "company" | "org" => {
                set_if_none(&mut meta.organization, clean_text(val));
            }
            "material" | "materialname" => set_if_none(&mut meta.material, clean_text(val)),
            "mass" | "weight" => set_if_none(&mut meta.mass, clean_text(val)),
            "density" => set_if_none(&mut meta.density, clean_text(val)),
            "volume" => set_if_none(&mut meta.volume, clean_text(val)),
            "area" | "surfacearea" => set_if_none(&mut meta.area, clean_text(val)),
            "units" | "lengthunit" | "unit" => set_if_none(&mut meta.units, clean_text(val)),
            "comment" | "comments" | "description" => {
                set_if_none(&mut meta.comments, clean_text(val));
            }
            "keywords" => set_if_none(&mut meta.keywords, clean_text(val)),
            "created" | "creationdate" | "datecreate" => {
                set_if_none(&mut meta.created, clean_text(val));
            }
            "modified" | "modificationdate" | "datemodify" => {
                set_if_none(&mut meta.modified, clean_text(val));
            }
            _ => {}
        }
    }
}

fn is_document_header_tag(tag_lower: &str) -> bool {
    matches!(
        tag_lower,
        "metainfo"
            | "kompasmetainfo"
            | "documentmetainfo"
            | "metaproductinfo"
            | "productinfo"
            | "kompasproductinfo"
            | "fileinfo"
            | "documentinfo"
            | "document"
            | "header"
            | "kompas"
            | "kompasdocument"
            | "product"
            | "properties"
            | "documentproperties"
            | "massproperties"
            | "physicalproperties"
    )
}

fn extract_property_element(node: Node<'_, '_>, meta: &mut KompasMetadata) {
    let key = attr_ci(node, "name")
        .or_else(|| attr_ci(node, "id"))
        .or_else(|| attr_ci(node, "key"))
        .or_else(|| attr_ci(node, "code"));
    let Some(key) = key else {
        return;
    };
    let value = attr_ci(node, "value").or_else(|| direct_trimmed_text(node));
    let Some(value) = value else {
        return;
    };
    let unit = attr_ci(node, "unit").or_else(|| attr_ci(node, "units"));
    let formatted = match unit {
        Some(u) if !value.contains(&u) => format!("{value} {u}"),
        _ => value,
    };
    assign_field_by_name(&key.to_ascii_lowercase(), &formatted, meta);
}

fn extract_sheet_element(node: Node<'_, '_>, meta: &mut KompasMetadata) {
    let label = attr_ci(node, "name")
        .or_else(|| attr_ci(node, "title"))
        .or_else(|| attr_ci(node, "sheet"))
        .or_else(|| attr_ci(node, "number").map(|n| format!("Sheet {n}")))
        .or_else(|| direct_trimmed_text(node));
    if let Some(label) = label {
        meta.push_sheet(&label);
    }
}

fn is_reference_element(tag_lower: &str) -> bool {
    matches!(
        tag_lower,
        "object"
            | "component"
            | "part"
            | "subassembly"
            | "reference"
            | "ref"
            | "link"
            | "externaldocument"
            | "externalfile"
            | "sourcemodel"
            | "sourcedocument"
            | "modelref"
            | "file"
            | "dependency"
    )
}

fn extract_reference_element(node: Node<'_, '_>, meta: &mut KompasMetadata) {
    let path = attr_ci(node, "fileName")
        .or_else(|| attr_ci(node, "filename"))
        .or_else(|| attr_ci(node, "file"))
        .or_else(|| attr_ci(node, "path"))
        .or_else(|| attr_ci(node, "sourceFile"))
        .or_else(|| attr_ci(node, "href"))
        .or_else(|| attr_ci(node, "target"))
        .or_else(|| child_text_ci(node, "fileName"))
        .or_else(|| child_text_ci(node, "path"))
        .or_else(|| child_text_ci(node, "file"))
        .or_else(|| {
            let text = direct_trimmed_text(node)?;
            is_kompas_document_path(&text).then_some(text)
        });
    let Some(path) = path else {
        return;
    };
    if !is_plausible_ref_path(&path) {
        return;
    }

    let name = attr_ci(node, "name")
        .or_else(|| attr_ci(node, "title"))
        .or_else(|| child_text_ci(node, "name"));
    let designation = attr_ci(node, "designation")
        .or_else(|| attr_ci(node, "marking"))
        .or_else(|| child_text_ci(node, "designation"))
        .or_else(|| child_text_ci(node, "marking"));
    let kind = attr_ci(node, "type")
        .or_else(|| attr_ci(node, "docType"))
        .and_then(|raw| KompasDocKind::from_token(&raw))
        .or_else(|| kind_from_path(&path));

    meta.push_external_ref(ExternalRef {
        path,
        name,
        designation,
        kind,
    });
}

fn assign_field_by_name(key_lower: &str, value: &str, meta: &mut KompasMetadata) {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return;
    }
    match key_lower {
        "doctype" | "documenttype" | "filetype" | "documentkind" | "extension" => {
            if meta.doc_kind.is_none() {
                meta.doc_kind = KompasDocKind::from_token(trimmed);
            }
        }
        "version" | "kompasversion" | "appversion" | "formatversion" | "productversion"
        | "creatorversion" => {
            set_if_none(&mut meta.kompas_version, clean_text(trimmed));
        }
        "application" | "appname" | "software" | "program" => {
            set_if_none(&mut meta.application, clean_text(trimmed));
        }
        "title" | "documentname" | "productname" | "partname" | "наименование" => {
            set_if_none(&mut meta.title, clean_text(trimmed));
        }
        "designation" | "marking" | "mark" | "partnumber" | "обозначение" => {
            set_if_none(&mut meta.designation, clean_text(trimmed));
        }
        "subject" => set_if_none(&mut meta.subject, clean_text(trimmed)),
        "author" | "creator" | "автор" => set_if_none(&mut meta.author, clean_text(trimmed)),
        "organization" | "company" | "org" | "организация" => {
            set_if_none(&mut meta.organization, clean_text(trimmed));
        }
        "material" | "materialname" | "материал" => {
            set_if_none(&mut meta.material, clean_text(trimmed));
        }
        "mass" | "weight" | "масса" => set_if_none(&mut meta.mass, clean_text(trimmed)),
        "density" | "плотность" => set_if_none(&mut meta.density, clean_text(trimmed)),
        "volume" | "объем" | "объём" => {
            set_if_none(&mut meta.volume, clean_text(trimmed));
        }
        "area" | "surfacearea" | "площадь" => {
            set_if_none(&mut meta.area, clean_text(trimmed));
        }
        "units" | "lengthunit" | "unit" => set_if_none(&mut meta.units, clean_text(trimmed)),
        "comment" | "comments" | "description" | "примечание" => {
            set_if_none(&mut meta.comments, clean_text(trimmed));
        }
        "keywords" => set_if_none(&mut meta.keywords, clean_text(trimmed)),
        "created" | "creationdate" | "datecreate" => {
            set_if_none(&mut meta.created, clean_text(trimmed));
        }
        "modified" | "modificationdate" | "datemodify" => {
            set_if_none(&mut meta.modified, clean_text(trimmed));
        }
        _ => {}
    }
}

pub(crate) fn is_kompas_document_path(candidate: &str) -> bool {
    std::path::Path::new(candidate.trim())
        .extension()
        .is_some_and(|ext| {
            ext.eq_ignore_ascii_case("m3d")
                || ext.eq_ignore_ascii_case("a3d")
                || ext.eq_ignore_ascii_case("cdw")
                || ext.eq_ignore_ascii_case("frw")
                || ext.eq_ignore_ascii_case("spw")
        })
}

fn is_plausible_ref_path(candidate: &str) -> bool {
    let trimmed = candidate.trim();
    !trimmed.is_empty() && trimmed.len() <= 512 && !trimmed.contains('\0')
}

fn attr_ci(node: Node<'_, '_>, name: &str) -> Option<String> {
    node.attributes()
        .find(|attr| attr.name().eq_ignore_ascii_case(name))
        .map(|attr| attr.value().trim().to_owned())
        .filter(|value| !value.is_empty())
}

fn child_text_ci(node: Node<'_, '_>, name: &str) -> Option<String> {
    node.children()
        .filter(Node::is_element)
        .find(|child| child.tag_name().name().eq_ignore_ascii_case(name))
        .and_then(direct_trimmed_text)
}

fn direct_trimmed_text(node: Node<'_, '_>) -> Option<String> {
    let text = node.text()?.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

fn set_if_none(slot: &mut Option<String>, candidate: Option<String>) {
    if slot.is_none() {
        *slot = candidate;
    }
}

/// Decodes UTF-8 (with optional BOM) or UTF-16LE/BE (with BOM) XML payload bytes.
pub(crate) fn decode_xml_text<'a>(
    bytes: &'a [u8],
    label: &str,
) -> Result<Cow<'a, str>, CodecError> {
    if let Some(rest) = bytes.strip_prefix(UTF16LE_BOM) {
        return decode_utf16(rest, true, label).map(Cow::Owned);
    }
    if let Some(rest) = bytes.strip_prefix(UTF16BE_BOM) {
        return decode_utf16(rest, false, label).map(Cow::Owned);
    }
    let stripped = bytes.strip_prefix(UTF8_BOM).unwrap_or(bytes);
    let text = std::str::from_utf8(stripped)
        .map_err(|_| CodecError::malformed(format!("{label} is not valid UTF-8 or UTF-16 XML")))?;
    Ok(Cow::Borrowed(text))
}

fn decode_prefix_text(bytes: &[u8]) -> Option<String> {
    let cap = bytes.len().min(MAX_SNIFF_BYTES);
    let slice = bytes.get(..cap)?;
    if let Some(rest) = slice.strip_prefix(UTF16LE_BOM) {
        let even = rest.len() & !1;
        return decode_utf16(rest.get(..even)?, true, "XML prefix").ok();
    }
    if let Some(rest) = slice.strip_prefix(UTF16BE_BOM) {
        let even = rest.len() & !1;
        return decode_utf16(rest.get(..even)?, false, "XML prefix").ok();
    }
    let stripped = slice.strip_prefix(UTF8_BOM).unwrap_or(slice);
    Some(String::from_utf8_lossy(stripped).into_owned())
}

fn decode_utf16(bytes: &[u8], little_endian: bool, label: &str) -> Result<String, CodecError> {
    let chunks = bytes.chunks_exact(2);
    if !chunks.remainder().is_empty() {
        return Err(CodecError::malformed(format!(
            "{label} UTF-16 stream has odd byte length"
        )));
    }
    let units: Vec<u16> = chunks
        .map(|pair| {
            if little_endian {
                View::u16_le_at(pair, 0)
            } else {
                View::u16_be_at(pair, 0)
            }
            .ok_or_else(|| CodecError::malformed(format!("{label} UTF-16 stream truncated")))
        })
        .collect::<Result<_, _>>()?;
    String::from_utf16(&units)
        .map_err(|_| CodecError::malformed(format!("{label} contains invalid UTF-16 surrogates")))
}

fn has_foreign_xml_markers(bytes: &[u8]) -> bool {
    contains_ci(bytes, b"www.3ds.com")
        || contains_ci(bytes, b"schemas.autodesk.com")
        || contains_ci(bytes, b"schemas.openxmlformats.org")
        || contains_ci(bytes, b"schemas.microsoft.com/xps")
        || contains_ci(bytes, b"com.autodesk.dwf")
        || contains_ci(bytes, b"www.w3.org/2000/svg")
        || contains_ci(bytes, b"spaceclaim")
        || contains_ci(bytes, b"freecad")
}

fn has_kompas_xml_markers(bytes: &[u8]) -> bool {
    contains_ci(bytes, b"kompas")
        || contains_ci(bytes, b"ascon")
        || contains_ci(bytes, b"metaproductinfo")
        || contains_ci(bytes, b"fileinfo")
        || contains_ci(bytes, b"documentinfo")
        || contains_ci(bytes, b"documentproperties")
        || contains_ci(bytes, b"doctype")
        || contains_ci(bytes, b"designation")
        || contains_ci(bytes, b"ksdocument")
        || contains_ci(bytes, b".m3d")
        || contains_ci(bytes, b".a3d")
        || contains_ci(bytes, b".cdw")
        || contains_subslice(bytes, "КОМПАС".as_bytes())
        || contains_subslice(bytes, "АСКОН".as_bytes())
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

fn starts_with_tag_ci(bytes: &[u8], tag_lower: &[u8]) -> bool {
    let Some(head) = bytes.get(..tag_lower.len()) else {
        return false;
    };
    if !head.eq_ignore_ascii_case(tag_lower) {
        return false;
    }
    match bytes.get(tag_lower.len()) {
        Some(&b) => b.is_ascii_whitespace() || b == b'>' || b == b'/' || b == b':',
        None => true,
    }
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn contains_subslice(haystack: &[u8], needle: &[u8]) -> bool {
    find_subslice(haystack, needle).is_some()
}

pub(crate) fn contains_ci(haystack: &[u8], needle_lower: &[u8]) -> bool {
    if needle_lower.is_empty() || needle_lower.len() > haystack.len() {
        return false;
    }
    haystack
        .windows(needle_lower.len())
        .any(|window| window.eq_ignore_ascii_case(needle_lower))
}
