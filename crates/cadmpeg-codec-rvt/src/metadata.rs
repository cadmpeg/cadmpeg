// SPDX-License-Identifier: Apache-2.0
//! Bounded parsers for Revit `PartAtom`, `ProjectInformation`, and
//! `TransmissionData` metadata streams.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_container::has_extension;
use cadmpeg_container::ArchiveSnapshot;
use cadmpeg_core::decode::{utf16le_checked, DecodeContext, View};
use cadmpeg_core::roxmltree::Node;
use cadmpeg_core::CodecError;

// resource-cap: MAX_PART_ATOM_BYTES = 2
pub(crate) const MAX_PART_ATOM_BYTES: u64 = 2 * 1024 * 1024;

// resource-cap: MAX_TRANSMISSION_DATA_BYTES = 2
pub(crate) const MAX_TRANSMISSION_DATA_BYTES: u64 = 2 * 1024 * 1024;

// resource-cap: MAX_EXTERNAL_REFERENCES = 2
const MAX_EXTERNAL_REFERENCES: usize = 4096;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct PartAtomMetadata {
    pub(crate) title: Option<String>,
    pub(crate) updated: Option<String>,
    pub(crate) category: Option<String>,
    pub(crate) product: Option<String>,
    pub(crate) product_version: Option<String>,
    pub(crate) family_variation_count: Option<u32>,
    pub(crate) project_name: Option<String>,
    pub(crate) project_number: Option<String>,
    pub(crate) building_name: Option<String>,
    pub(crate) organization_name: Option<String>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct ExternalFileReference {
    pub(crate) element_id: Option<String>,
    pub(crate) reference_type: Option<String>,
    pub(crate) last_saved_path: Option<String>,
    pub(crate) load_state: Option<String>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct TransmissionMetadata {
    pub(crate) version: Option<String>,
    pub(crate) is_transmitted: Option<String>,
    pub(crate) references: Vec<ExternalFileReference>,
    pub(crate) encoding_replaced: bool,
}

pub(crate) fn parse_project_information(
    ctx: &DecodeContext<'_>,
    zip_view: View<'_>,
) -> Result<Result<PartAtomMetadata, String>, CodecError> {
    let snapshot = match ArchiveSnapshot::new(ctx, zip_view) {
        Ok(snapshot) => snapshot,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(error) => {
            return Ok(Err(format!(
                "`ProjectInformation` ZIP archive could not be opened: {error}"
            )));
        }
    };
    let member_name = snapshot
        .entries()
        .iter()
        .find(|entry| has_extension(&entry.name, "xml"))
        .or_else(|| snapshot.entries().first())
        .map(|entry| entry.name.clone());
    let Some(name) = member_name else {
        return Ok(Err(
            "`ProjectInformation` ZIP archive contains no XML member".to_owned(),
        ));
    };
    let Some(entry) = snapshot.entry(&name) else {
        return Ok(Err(
            "`ProjectInformation` XML member disappeared from ZIP directory".to_owned(),
        ));
    };
    if entry.encrypted {
        return Ok(Err(
            "`ProjectInformation` ZIP member is encrypted".to_owned()
        ));
    }
    if entry.uncompressed_size > MAX_PART_ATOM_BYTES
        || entry.uncompressed_size > ctx.per_expand_allowance()
    {
        return Ok(Err(format!(
            "`ProjectInformation` XML member ({} bytes) exceeds admission bound",
            entry.uncompressed_size
        )));
    }
    let xml_view = match snapshot.open(ctx, &name) {
        Ok(view) => view,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(error) => {
            return Ok(Err(format!(
                "`ProjectInformation` XML member could not be expanded: {error}"
            )));
        }
    };
    parse_part_atom_xml(ctx, xml_view)
}

pub(crate) fn parse_part_atom_xml(
    ctx: &DecodeContext<'_>,
    xml_view: View<'_>,
) -> Result<Result<PartAtomMetadata, String>, CodecError> {
    let Ok(text) = std::str::from_utf8(xml_view.window()) else {
        return Ok(Err("PartAtom XML is not valid UTF-8".to_owned()));
    };
    let doc = match ctx.parse_xml(text, "Revit PartAtom XML") {
        Ok(doc) => doc,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(error) => {
            return Ok(Err(format!("PartAtom XML could not be parsed: {error}")));
        }
    };
    let root = doc.root_element();
    if root.tag_name().name() != "entry" {
        return Ok(Err(format!(
            "PartAtom XML root element is `{}` instead of `entry`",
            root.tag_name().name()
        )));
    }

    let mut meta = PartAtomMetadata::default();
    for child in root.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "title" => {
                meta.title = trimmed_text(child.text());
            }
            "updated" => {
                meta.updated = trimmed_text(child.text());
            }
            "category" => {
                let mut term = None;
                let mut scheme = None;
                for sub in child.children().filter(Node::is_element) {
                    match sub.tag_name().name() {
                        "term" => term = trimmed_text(sub.text()),
                        "scheme" => scheme = trimmed_text(sub.text()),
                        _ => {}
                    }
                }
                if scheme.as_deref() == Some("adsk:revit:grouping") && term.is_some() {
                    meta.category = term;
                }
            }
            "link" => {
                for design_file in child
                    .children()
                    .filter(|node| node.is_element() && node.tag_name().name() == "design-file")
                {
                    for sub in design_file.children().filter(Node::is_element) {
                        match sub.tag_name().name() {
                            "product" => meta.product = trimmed_text(sub.text()),
                            "product-version" => meta.product_version = trimmed_text(sub.text()),
                            _ => {}
                        }
                    }
                }
            }
            "family" => {
                for sub in child.children().filter(Node::is_element) {
                    if sub.tag_name().name() == "variationCount" {
                        if let Some(count_text) = trimmed_text(sub.text()) {
                            if let Ok(count) = count_text.parse::<u32>() {
                                meta.family_variation_count = Some(count);
                            }
                        }
                    }
                }
            }
            "features" => {
                for node in child.descendants().filter(Node::is_element) {
                    match node.tag_name().name() {
                        "Project_Name" if meta.project_name.is_none() => {
                            meta.project_name = trimmed_text(node.text());
                        }
                        "Project_Number" if meta.project_number.is_none() => {
                            meta.project_number = trimmed_text(node.text());
                        }
                        "Building_Name" if meta.building_name.is_none() => {
                            meta.building_name = trimmed_text(node.text());
                        }
                        "Organization_Name" if meta.organization_name.is_none() => {
                            meta.organization_name = trimmed_text(node.text());
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    Ok(Ok(meta))
}

pub(crate) fn parse_transmission_data(
    ctx: &DecodeContext<'_>,
    stream: View<'_>,
) -> Result<Result<TransmissionMetadata, String>, CodecError> {
    let mut cursor = stream;
    let Some(char_count) = cursor.u32_le() else {
        return Ok(Err(
            "`TransmissionData` stream is truncated before its character count".to_owned(),
        ));
    };
    let Some(bounded) = cursor.counted(u64::from(char_count), 2) else {
        return Ok(Err(
            "`TransmissionData` declared character count exceeds stream length".to_owned(),
        ));
    };
    let Some(byte_len) = bounded.get().checked_mul(2) else {
        return Ok(Err("`TransmissionData` byte length overflow".to_owned()));
    };
    let Some(raw) = cursor.take(byte_len) else {
        return Ok(Err(
            "`TransmissionData` UTF-16LE payload is truncated".to_owned()
        ));
    };
    let (text, encoding_replaced) = utf16le_checked(raw);
    let doc = match ctx.parse_xml(&text, "Revit TransmissionData XML") {
        Ok(doc) => doc,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(error) => {
            return Ok(Err(format!(
                "`TransmissionData` XML could not be parsed: {error}"
            )));
        }
    };
    let root = doc.root_element();
    if root.tag_name().name() != "TransmissionData" {
        return Ok(Err(format!(
            "`TransmissionData` root element is `{}` instead of `TransmissionData`",
            root.tag_name().name()
        )));
    }
    let mut meta = TransmissionMetadata {
        version: root
            .attribute("version")
            .and_then(|value| trimmed_text(Some(value))),
        is_transmitted: root
            .attribute("isTransmitted")
            .and_then(|value| trimmed_text(Some(value))),
        references: Vec::new(),
        encoding_replaced,
    };
    for node in root
        .children()
        .filter(|node| node.is_element() && node.tag_name().name() == "ExternalFileReference")
    {
        if meta.references.len() >= MAX_EXTERNAL_REFERENCES {
            break;
        }
        let mut ext_ref = ExternalFileReference::default();
        for child in node.children().filter(Node::is_element) {
            match child.tag_name().name() {
                "ElementId" => ext_ref.element_id = trimmed_text(child.text()),
                "ExternalFileReferenceType" => {
                    ext_ref.reference_type = trimmed_text(child.text());
                }
                "LastSavedPath" => ext_ref.last_saved_path = trimmed_text(child.text()),
                "LastSavedLoadState" => ext_ref.load_state = trimmed_text(child.text()),
                _ => {}
            }
        }
        meta.references.push(ext_ref);
    }
    Ok(Ok(meta))
}

fn trimmed_text(value: Option<&str>) -> Option<String> {
    let trimmed = value?.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{
        build_part_atom_xml, build_project_information_zip, build_transmission_data,
    };
    use cadmpeg_core::decode::{DecodeArena, DecodePolicy};

    #[test]
    fn parses_family_part_atom_xml() {
        let xml = build_part_atom_xml("Generic Fixture", "Furniture", "2023", Some(2));
        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&xml, &arena, &DecodePolicy::default()).unwrap();
        let parsed = parse_part_atom_xml(&ctx, root)
            .expect("no fatal error")
            .expect("part atom parses");
        assert_eq!(parsed.title.as_deref(), Some("Generic Fixture"));
        assert_eq!(parsed.category.as_deref(), Some("Furniture"));
        assert_eq!(parsed.product.as_deref(), Some("Revit"));
        assert_eq!(parsed.product_version.as_deref(), Some("2023"));
        assert_eq!(parsed.family_variation_count, Some(2));
    }

    #[test]
    fn parses_project_information_zip_xml() {
        let zip = build_project_information_zip("Office Tower", "2023", "Project A", "001");
        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&zip, &arena, &DecodePolicy::default()).unwrap();
        let parsed = parse_project_information(&ctx, root)
            .expect("no fatal error")
            .expect("project info parses");
        assert_eq!(parsed.title.as_deref(), Some("Office Tower"));
        assert_eq!(parsed.project_name.as_deref(), Some("Project A"));
        assert_eq!(parsed.project_number.as_deref(), Some("001"));
    }

    #[test]
    fn parses_utf16_transmission_data_xml() {
        let bytes =
            build_transmission_data("5", false, &[("42", "Revit Link", "linked.rvt", "Loaded")]);
        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default()).unwrap();
        let parsed = parse_transmission_data(&ctx, root)
            .expect("no fatal error")
            .expect("transmission data parses");
        assert_eq!(parsed.version.as_deref(), Some("5"));
        assert_eq!(parsed.is_transmitted.as_deref(), Some("false"));
        assert_eq!(parsed.references.len(), 1);
        assert_eq!(parsed.references[0].element_id.as_deref(), Some("42"));
        assert_eq!(
            parsed.references[0].reference_type.as_deref(),
            Some("Revit Link")
        );
        assert_eq!(
            parsed.references[0].last_saved_path.as_deref(),
            Some("linked.rvt")
        );
        assert!(!parsed.encoding_replaced);
    }

    #[test]
    fn malformed_utf16_transmission_data_sets_encoding_replaced() {
        let mut units: Vec<u16> = "<TransmissionData version=\"5\" isTransmitted=\"false\"><ExternalFileReference><ElementId>1"
            .encode_utf16()
            .collect();
        units.push(0xD800);
        units.extend("</ElementId></ExternalFileReference></TransmissionData>".encode_utf16());
        let mut bytes = u32::try_from(units.len()).unwrap().to_le_bytes().to_vec();
        for unit in units {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default()).unwrap();
        let parsed = parse_transmission_data(&ctx, root)
            .expect("no fatal error")
            .expect("transmission data parses");
        assert!(parsed.encoding_replaced);
    }
}
