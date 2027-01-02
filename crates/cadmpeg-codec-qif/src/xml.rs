// SPDX-License-Identifier: Apache-2.0
//! Bounded XML detection and parsing for ISO 23952 QIF documents.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::design::units::UnitSymbol;
use roxmltree::Node;

use crate::appearances::QifAppearanceKind;
use crate::binary_mesh::{
    parse_normals_binary, parse_triangles_binary, parse_vertices_binary, BinaryTriOutcome,
    BinaryVec3Outcome, MAX_BINARY_WORK_UNITS,
};
use crate::dialect::{QIF2_NAMESPACE, QIF3_NAMESPACE};
use crate::model::QifExchangeDocument;
use crate::xml_exchange;
use crate::xml_util::{
    collect_id_list, infer_linear_symbol_from_meters, parse_f64_list, parse_finite_f64,
    parse_id_ref_child, parse_u64_attr, parse_unit_fields, parse_vec3, parse_xml_bool,
    resolve_angular_rad_per_unit, resolve_angular_symbol, resolve_linear_mm_per_unit,
    resolve_linear_symbol, trimmed_text, MAX_PRODUCT_NODES,
};
use cadmpeg_core::decode::WorkBudget;

const UTF8_BOM: &[u8] = &[0xef, 0xbb, 0xbf];
const ROOT_LOCAL_NAME: &str = "QIFDocument";

// resource-cap: MAX_PROLOGUE_SKIP = 1
const MAX_PROLOGUE_SKIP: usize = 32;

// resource-cap: MAX_PREFIX_LEN = 1
const MAX_PREFIX_LEN: usize = 64;

// resource-cap: MAX_CAPTURED_NAMES = 4
const MAX_CAPTURED_NAMES: usize = 64;

// resource-cap: MAX_MESH_VERTICES = 4
const MAX_MESH_VERTICES: usize = 1_000_000;

// resource-cap: MAX_MESH_TRIANGLES = 4
const MAX_MESH_TRIANGLES: usize = 2_000_000;

// resource-cap: MAX_POINT_CLOUD_POINTS = 4
const MAX_POINT_CLOUD_POINTS: usize = 1_000_000;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct RootProbe {
    pub(crate) version_qif: Option<String>,
    pub(crate) namespace: Option<String>,
    pub(crate) id_max: Option<String>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct QifHeader {
    pub(crate) application_name: Option<String>,
    pub(crate) application_organization: Option<String>,
    pub(crate) application_addon_name: Option<String>,
    pub(crate) author_name: Option<String>,
    pub(crate) author_organization: Option<String>,
    pub(crate) application_source_name: Option<String>,
    pub(crate) description: Option<String>,
    pub(crate) scope: Option<String>,
    pub(crate) timestamp: Option<String>,
    pub(crate) model_number: Option<String>,
    pub(crate) name: Option<String>,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct QifFileUnits {
    pub(crate) linear_unit_name: Option<String>,
    pub(crate) linear_si_unit_name: Option<String>,
    pub(crate) linear_conversion_factor: Option<f64>,
    pub(crate) linear_mm_per_unit: Option<f64>,
    pub(crate) linear_symbol: Option<UnitSymbol>,
    pub(crate) linear_declared: bool,
    pub(crate) angular_unit_name: Option<String>,
    pub(crate) angular_rad_per_unit: Option<f64>,
    pub(crate) angular_symbol: Option<UnitSymbol>,
    pub(crate) mass_symbol: Option<UnitSymbol>,
    pub(crate) time_symbol: Option<UnitSymbol>,
    pub(crate) other_units_present: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RawTransform {
    pub(crate) linear: [[f64; 3]; 3],
    pub(crate) origin: [f64; 3],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct QifPart {
    pub(crate) id: u64,
    pub(crate) name: Option<String>,
    pub(crate) qpid: Option<String>,
    pub(crate) model_number: Option<String>,
    pub(crate) description: Option<String>,
    pub(crate) body_ids: Vec<u64>,
    pub(crate) point_cloud_ids: Vec<u64>,
    pub(crate) external_ref: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct QifAssembly {
    pub(crate) id: u64,
    pub(crate) name: Option<String>,
    pub(crate) qpid: Option<String>,
    pub(crate) model_number: Option<String>,
    pub(crate) description: Option<String>,
    pub(crate) component_ids: Vec<u64>,
    pub(crate) body_ids: Vec<u64>,
    pub(crate) external_ref: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ComponentTarget {
    Part(u64),
    Assembly(u64),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct QifComponent {
    pub(crate) id: u64,
    pub(crate) name: Option<String>,
    pub(crate) qpid: Option<String>,
    pub(crate) target: Option<ComponentTarget>,
    pub(crate) transform_id: Option<u64>,
    pub(crate) inline_transform: Option<RawTransform>,
    pub(crate) invalid_inline_transform: bool,
    pub(crate) hidden: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RootProductRef {
    Part(u64),
    Assembly(u64),
    Component(u64),
}

#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct QifSurfaceMesh {
    pub(crate) id: u64,
    pub(crate) name: Option<String>,
    pub(crate) vertices: Vec<[f64; 3]>,
    pub(crate) normals: Vec<[f64; 3]>,
    pub(crate) triangles: Vec<[u32; 3]>,
    pub(crate) has_binary_vertices: bool,
    pub(crate) has_binary_triangles: bool,
    pub(crate) binary_pending_reasons: Vec<String>,
    pub(crate) binary_invalid_reasons: Vec<String>,
    pub(crate) invalid_data: bool,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct QifFaceMesh {
    pub(crate) id: u64,
    pub(crate) name: Option<String>,
    pub(crate) surface_id: Option<u64>,
    pub(crate) triangles: Vec<[u32; 3]>,
    pub(crate) has_binary_triangles: bool,
    pub(crate) binary_pending_reasons: Vec<String>,
    pub(crate) binary_invalid_reasons: Vec<String>,
    pub(crate) invalid_data: bool,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct QifPointCloud {
    pub(crate) id: u64,
    pub(crate) scope: &'static str,
    pub(crate) name: Option<String>,
    pub(crate) positions: Vec<[f64; 3]>,
    pub(crate) normals: Vec<[f64; 3]>,
    pub(crate) invalid_data: bool,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct QifProduct {
    pub(crate) root_ref: Option<RootProductRef>,
    pub(crate) parts: Vec<QifPart>,
    pub(crate) assemblies: Vec<QifAssembly>,
    pub(crate) components: Vec<QifComponent>,
    pub(crate) transforms: BTreeMap<u64, RawTransform>,
    pub(crate) invalid_transform_ids: BTreeSet<u64>,
    pub(crate) body_shells: BTreeMap<u64, Vec<u64>>,
    pub(crate) body_faces: BTreeMap<u64, Vec<u64>>,
    pub(crate) shell_faces: BTreeMap<u64, Vec<u64>>,
    pub(crate) face_surface: BTreeMap<u64, u64>,
    pub(crate) vertex_count: u64,
    pub(crate) edge_count: u64,
    pub(crate) loop_count: u64,
    pub(crate) face_count: u64,
    pub(crate) face_mesh_count: u64,
    pub(crate) shell_count: u64,
    pub(crate) body_count: u64,
    pub(crate) point_count: u64,
    pub(crate) curve12_count: u64,
    pub(crate) curve13_count: u64,
    pub(crate) curve_mesh_count: u64,
    pub(crate) surface_exact_count: u64,
    pub(crate) surface_mesh_count: u64,
    pub(crate) surface_kinds: BTreeMap<String, u64>,
    pub(crate) surface_meshes: Vec<QifSurfaceMesh>,
    pub(crate) face_meshes: Vec<QifFaceMesh>,
    pub(crate) point_clouds: Vec<QifPointCloud>,
    pub(crate) appearances: crate::appearances::QifAppearanceInventory,
    pub(crate) saved_views: Vec<crate::views::QifSavedView>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct QifPmiInventory {
    pub(crate) datum_definition_count: u64,
    pub(crate) datum_labels: Vec<String>,
    pub(crate) datum_reference_frame_count: u64,
    pub(crate) feature_definition_count: u64,
    pub(crate) feature_nominal_count: u64,
    pub(crate) feature_item_count: u64,
    pub(crate) feature_types: BTreeMap<String, u64>,
    pub(crate) formal_standard: Option<String>,
    pub(crate) characteristic_definition_count: u64,
    pub(crate) characteristic_nominal_count: u64,
    pub(crate) characteristic_item_count: u64,
    pub(crate) characteristic_types: BTreeMap<String, u64>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct QifMetrologyInventory {
    pub(crate) sections: BTreeSet<&'static str>,
    pub(crate) measured_feature_count: u64,
    pub(crate) measured_characteristic_count: u64,
}

impl QifMetrologyInventory {
    pub(crate) fn has_plan(&self) -> bool {
        self.sections.contains("plan")
    }

    pub(crate) fn has_results(&self) -> bool {
        self.sections.contains("results")
    }
}

#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct QifDocument {
    pub(crate) version_qif: Option<String>,
    pub(crate) id_max: Option<String>,
    pub(crate) namespace: Option<String>,
    pub(crate) qpid: Option<String>,
    pub(crate) version_time_created: Option<String>,
    pub(crate) sections: Vec<String>,
    pub(crate) header: QifHeader,
    pub(crate) standards_count: u64,
    pub(crate) standard_names: Vec<String>,
    pub(crate) units: QifFileUnits,
    pub(crate) product: QifProduct,
    pub(crate) pmi: QifPmiInventory,
    pub(crate) metrology: QifMetrologyInventory,
    pub(crate) exchange: QifExchangeDocument,
    pub(crate) exact_brep: crate::brep_xml::QifExactBrep,
    pub(crate) pmi_extras: crate::pmi_lower::QifPmiExtras,
    pub(crate) inventory_capped: bool,
}

/// Classifies a leading byte slice as an ISO 23952 QIF XML document.
pub(crate) fn detect_qif_xml(bytes: &[u8]) -> Confidence {
    let Some(rest) = skip_xml_prologue(bytes) else {
        return Confidence::No;
    };
    let Some(after_name) = strip_qif_root_open(rest) else {
        return Confidence::No;
    };
    let tag_end = after_name
        .iter()
        .position(|&byte| byte == b'>')
        .unwrap_or(after_name.len());
    let opening_attrs = after_name.get(..tag_end).unwrap_or(after_name);
    if contains_subslice(opening_attrs, QIF3_NAMESPACE.as_bytes())
        || contains_subslice(opening_attrs, QIF2_NAMESPACE.as_bytes())
        || contains_subslice(opening_attrs, b"versionQIF=")
    {
        Confidence::High
    } else {
        Confidence::Medium
    }
}

/// Probes `versionQIF`, `idMax`, and QIF namespace from a leading `<QIFDocument ...>`
/// opening tag without parsing the full XML tree.
pub(crate) fn probe_root_header(bytes: &[u8]) -> RootProbe {
    let mut probe = RootProbe::default();
    let Some(rest) = skip_xml_prologue(bytes) else {
        return probe;
    };
    let Some(after_name) = strip_qif_root_open(rest) else {
        return probe;
    };
    let tag_end = after_name
        .iter()
        .position(|&byte| byte == b'>')
        .unwrap_or(after_name.len());
    let Some(attrs) = after_name
        .get(..tag_end)
        .and_then(|slice| std::str::from_utf8(slice).ok())
    else {
        return probe;
    };
    probe.version_qif = extract_xml_attr(attrs, "versionQIF");
    probe.id_max = extract_xml_attr(attrs, "idMax");
    if attrs.contains(QIF3_NAMESPACE) {
        probe.namespace = Some(QIF3_NAMESPACE.to_owned());
    } else if attrs.contains(QIF2_NAMESPACE) {
        probe.namespace = Some(QIF2_NAMESPACE.to_owned());
    }
    probe
}

/// Parses a complete QIF XML document using the session's bounded XML parser.
pub(crate) fn parse_qif_document(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
) -> Result<QifDocument, CodecError> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| CodecError::malformed("QIF document is not valid UTF-8"))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let doc = ctx.parse_xml(text, "QIF document")?;
    let root = doc.root_element();
    if root.tag_name().name() != ROOT_LOCAL_NAME {
        return Err(CodecError::malformed(
            "QIF root element is not `<QIFDocument>`",
        ));
    }

    let mut parsed = QifDocument::default();
    if let Some(version) = root.attribute("versionQIF").map(str::trim) {
        if !version.is_empty() {
            parsed.version_qif = Some(version.to_owned());
        }
    }
    if let Some(id_max) = root.attribute("idMax").map(str::trim) {
        if !id_max.is_empty() {
            parsed.id_max = Some(id_max.to_owned());
        }
    }
    if let Some(ns) = root.tag_name().namespace().map(str::trim) {
        if !ns.is_empty() {
            parsed.namespace = Some(ns.to_owned());
        }
    }

    for section in root.children().filter(Node::is_element) {
        let name = section.tag_name().name();
        match name {
            "QPId" => {
                if let Some(value) = trimmed_text(section) {
                    parsed.qpid = Some(value);
                }
            }
            "Version" => {
                push_unique_capped(&mut parsed.sections, name, &mut parsed.inventory_capped);
                parse_version_section(section, &mut parsed);
            }
            "Header" => {
                push_unique_capped(&mut parsed.sections, name, &mut parsed.inventory_capped);
                parse_header(section, &mut parsed.header);
            }
            "StandardsDefinitions" => {
                push_unique_capped(&mut parsed.sections, name, &mut parsed.inventory_capped);
                parse_standards(section, &mut parsed);
            }
            "FileUnits" => {
                push_unique_capped(&mut parsed.sections, name, &mut parsed.inventory_capped);
                parse_file_units(section, &mut parsed.units);
                crate::pmi_lower::parse_file_units_other_nested(section, &mut parsed.pmi_extras);
            }
            "DatumDefinitions" => {
                push_unique_capped(&mut parsed.sections, name, &mut parsed.inventory_capped);
                parse_datum_definitions(section, &mut parsed.pmi, &mut parsed.inventory_capped);
            }
            "DatumReferenceFrames" => {
                push_unique_capped(&mut parsed.sections, name, &mut parsed.inventory_capped);
                parse_datum_reference_frames(section, &mut parsed.pmi);
                crate::pmi_lower::parse_drf_extras(section, &mut parsed.pmi_extras);
            }
            "Product" => {
                push_unique_capped(&mut parsed.sections, name, &mut parsed.inventory_capped);
                parse_product(
                    section,
                    &mut parsed.product,
                    &mut parsed.exact_brep,
                    &mut parsed.inventory_capped,
                );
            }
            "Features" => {
                push_unique_capped(&mut parsed.sections, name, &mut parsed.inventory_capped);
                parse_features(section, &mut parsed.pmi, &mut parsed.inventory_capped);
            }
            "Characteristics" => {
                push_unique_capped(&mut parsed.sections, name, &mut parsed.inventory_capped);
                parse_characteristics(section, &mut parsed.pmi, &mut parsed.inventory_capped);
                crate::pmi_lower::parse_characteristics_extras(section, &mut parsed.pmi_extras);
            }
            "Plan" => {
                push_unique_capped(&mut parsed.sections, name, &mut parsed.inventory_capped);
                parsed.metrology.sections.insert("plan");
            }
            "Results" => {
                push_unique_capped(&mut parsed.sections, name, &mut parsed.inventory_capped);
                parsed.metrology.sections.insert("results");
                parse_results(
                    section,
                    &mut parsed.metrology,
                    &mut parsed.product,
                    &mut parsed.inventory_capped,
                );
            }
            "MeasurementResources" => {
                push_unique_capped(&mut parsed.sections, name, &mut parsed.inventory_capped);
                parsed.metrology.sections.insert("resources");
            }
            "Statistics" => {
                push_unique_capped(&mut parsed.sections, name, &mut parsed.inventory_capped);
                parsed.metrology.sections.insert("statistics");
            }
            "Rules" => {
                push_unique_capped(&mut parsed.sections, name, &mut parsed.inventory_capped);
                parsed.metrology.sections.insert("rules");
            }
            other => {
                push_unique_capped(&mut parsed.sections, other, &mut parsed.inventory_capped);
            }
        }
    }

    parsed.exchange = xml_exchange::parse_exchange_document(root, bytes);

    Ok(parsed)
}

fn parse_version_section(node: Node<'_, '_>, parsed: &mut QifDocument) {
    for child in node.children().filter(Node::is_element) {
        if child.tag_name().name() == "TimeCreated" {
            if let Some(value) = trimmed_text(child) {
                parsed.version_time_created = Some(value);
            }
        }
    }
}

fn parse_header(node: Node<'_, '_>, header: &mut QifHeader) {
    for child in node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "Application" => {
                for app_child in child.children().filter(Node::is_element) {
                    let Some(value) = trimmed_text(app_child) else {
                        continue;
                    };
                    match app_child.tag_name().name() {
                        "Name" => header.application_name = Some(value),
                        "Organization" => header.application_organization = Some(value),
                        "AddonName" => header.application_addon_name = Some(value),
                        _ => {}
                    }
                }
            }
            "Author" => {
                for auth_child in child.children().filter(Node::is_element) {
                    let Some(value) = trimmed_text(auth_child) else {
                        continue;
                    };
                    match auth_child.tag_name().name() {
                        "Name" => header.author_name = Some(value),
                        "Organization" => header.author_organization = Some(value),
                        _ => {}
                    }
                }
            }
            "ApplicationSource" => {
                for src_child in child.children().filter(Node::is_element) {
                    if src_child.tag_name().name() == "Name" {
                        if let Some(value) = trimmed_text(src_child) {
                            header.application_source_name = Some(value);
                        }
                    }
                }
            }
            "Description" => {
                if let Some(value) = trimmed_text(child) {
                    header.description = Some(value);
                }
            }
            "Scope" => {
                if let Some(value) = trimmed_text(child) {
                    header.scope = Some(value);
                }
            }
            "TimeStamp" | "TimeCreated" => {
                if let Some(value) = trimmed_text(child) {
                    header.timestamp = Some(value);
                }
            }
            "ModelNumber" | "PartNumber" => {
                if let Some(value) = trimmed_text(child) {
                    header.model_number = Some(value);
                }
            }
            "Name" => {
                if let Some(value) = trimmed_text(child) {
                    header.name = Some(value);
                }
            }
            _ => {}
        }
    }
}

fn parse_standards(node: Node<'_, '_>, parsed: &mut QifDocument) {
    for child in node.children().filter(Node::is_element) {
        if child.tag_name().name() == "Standard" {
            inc_u64(&mut parsed.standards_count);
            let mut org = None;
            let mut desig = None;
            for sub in child.children().filter(Node::is_element) {
                match sub.tag_name().name() {
                    "Organization" => {
                        org = sub
                            .children()
                            .filter(Node::is_element)
                            .find_map(trimmed_text)
                            .or_else(|| trimmed_text(sub));
                    }
                    "Designator" => desig = trimmed_text(sub),
                    _ => {}
                }
            }
            let label = match (org, desig) {
                (Some(o), Some(d)) => Some(format!("{o} {d}")),
                (Some(o), None) => Some(o),
                (None, Some(d)) => Some(d),
                (None, None) => None,
            };
            if let Some(label) = label {
                push_unique_capped(
                    &mut parsed.standard_names,
                    &label,
                    &mut parsed.inventory_capped,
                );
            }
        }
    }
}

fn parse_file_units(node: Node<'_, '_>, units: &mut QifFileUnits) {
    for child in node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "PrimaryUnits" => parse_primary_units(child, units),
            "OtherUnits" => units.other_units_present = true,
            _ => {}
        }
    }
}

fn parse_primary_units(node: Node<'_, '_>, units: &mut QifFileUnits) {
    for child in node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "LinearUnit" => {
                units.linear_declared = true;
                let (si_name, unit_name, factor) = parse_unit_fields(child);
                units.linear_conversion_factor = factor;
                units.linear_symbol = unit_name
                    .as_deref()
                    .and_then(resolve_linear_symbol)
                    .or_else(|| factor.and_then(infer_linear_symbol_from_meters));
                units.linear_mm_per_unit =
                    resolve_linear_mm_per_unit(si_name.as_deref(), unit_name.as_deref(), factor);
                units.linear_si_unit_name = si_name;
                units.linear_unit_name = unit_name;
            }
            "AngularUnit" => {
                let (si_name, unit_name, factor) = parse_unit_fields(child);
                units.angular_symbol = unit_name.as_deref().and_then(resolve_angular_symbol);
                units.angular_rad_per_unit =
                    resolve_angular_rad_per_unit(si_name.as_deref(), unit_name.as_deref(), factor);
                units.angular_unit_name = unit_name;
            }
            "MassUnit" => {
                let (_, unit_name, _) = parse_unit_fields(child);
                units.mass_symbol = unit_name.as_deref().and_then(resolve_mass_symbol);
            }
            "TimeUnit" => {
                let (_, unit_name, _) = parse_unit_fields(child);
                units.time_symbol = unit_name.as_deref().and_then(resolve_time_symbol);
            }
            _ => {}
        }
    }
}

fn resolve_mass_symbol(name: &str) -> Option<UnitSymbol> {
    let lower = name.trim().to_ascii_lowercase();
    match lower.as_str() {
        "kg" | "kilogram" | "kilograms" => Some(UnitSymbol::Kg),
        "g" | "gram" | "grams" => Some(UnitSymbol::G),
        "lb" | "lbs" | "pound" | "pounds" => Some(UnitSymbol::Lb),
        _ => None,
    }
}

fn resolve_time_symbol(name: &str) -> Option<UnitSymbol> {
    let lower = name.trim().to_ascii_lowercase();
    match lower.as_str() {
        "s" | "sec" | "second" | "seconds" => Some(UnitSymbol::S),
        "min" | "minute" | "minutes" => Some(UnitSymbol::Min),
        "h" | "hr" | "hour" | "hours" => Some(UnitSymbol::H),
        _ => None,
    }
}

fn parse_product(
    node: Node<'_, '_>,
    product: &mut QifProduct,
    brep: &mut crate::brep_xml::QifExactBrep,
    capped: &mut bool,
) {
    for child in node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "PartSet" => parse_part_set(child, product, capped),
            "AssemblySet" => parse_assembly_set(child, product, capped),
            "ComponentSet" => parse_component_set(child, product, capped),
            "RootPart" => {
                if let Some(id) = parse_id_ref_child(child) {
                    product.root_ref = Some(RootProductRef::Part(id));
                }
            }
            "RootAssembly" => {
                if let Some(id) = parse_id_ref_child(child) {
                    product.root_ref = Some(RootProductRef::Assembly(id));
                }
            }
            "RootComponent" => {
                if let Some(id) = parse_id_ref_child(child) {
                    product.root_ref = Some(RootProductRef::Component(id));
                }
            }
            "TransformSet" | "CoordinateSystemList" => {
                parse_transform_set(child, product, capped);
            }
            "TopologySet" => parse_topology_set(child, product, brep, capped),
            "GeometrySet" => parse_geometry_set(child, product, brep, capped),
            "PointCloudSet" => parse_point_cloud_set(child, "product", product, capped),
            "ViewSet" => crate::views::parse_view_set(child, &mut product.saved_views, capped),
            _ => {}
        }
    }
}

fn parse_part_set(node: Node<'_, '_>, product: &mut QifProduct, capped: &mut bool) {
    for child in node.children().filter(Node::is_element) {
        if child.tag_name().name() != "Part" {
            continue;
        }
        if product.parts.len() >= MAX_PRODUCT_NODES {
            *capped = true;
            break;
        }
        let Some(id) = parse_u64_attr(child, "id") else {
            continue;
        };
        let mut part = QifPart {
            id,
            name: None,
            qpid: None,
            model_number: None,
            description: None,
            body_ids: Vec::new(),
            point_cloud_ids: Vec::new(),
            external_ref: None,
        };
        for field in child.children().filter(Node::is_element) {
            match field.tag_name().name() {
                "Name" => part.name = trimmed_text(field),
                "QPId" => part.qpid = trimmed_text(field),
                "ModelNumber" => part.model_number = trimmed_text(field),
                "Description" => part.description = trimmed_text(field),
                "DefinitionInternal" => {
                    for def_child in field.children().filter(Node::is_element) {
                        match def_child.tag_name().name() {
                            "BodyIds" => collect_id_list(def_child, &mut part.body_ids, capped),
                            "PointCloudIds" => {
                                collect_id_list(def_child, &mut part.point_cloud_ids, capped);
                            }
                            _ => {}
                        }
                    }
                }
                "DefinitionExternal" => {
                    part.external_ref = Some(parse_external_ref(field));
                }
                _ => {}
            }
        }
        product
            .appearances
            .record_from_node(child, QifAppearanceKind::Part, id, capped);
        product.parts.push(part);
    }
}

fn parse_assembly_set(node: Node<'_, '_>, product: &mut QifProduct, capped: &mut bool) {
    for child in node.children().filter(Node::is_element) {
        if child.tag_name().name() != "Assembly" {
            continue;
        }
        if product.assemblies.len() >= MAX_PRODUCT_NODES {
            *capped = true;
            break;
        }
        let Some(id) = parse_u64_attr(child, "id") else {
            continue;
        };
        let mut assembly = QifAssembly {
            id,
            name: None,
            qpid: None,
            model_number: None,
            description: None,
            component_ids: Vec::new(),
            body_ids: Vec::new(),
            external_ref: None,
        };
        for field in child.children().filter(Node::is_element) {
            match field.tag_name().name() {
                "Name" => assembly.name = trimmed_text(field),
                "QPId" => assembly.qpid = trimmed_text(field),
                "ModelNumber" => assembly.model_number = trimmed_text(field),
                "Description" => assembly.description = trimmed_text(field),
                "DefinitionInternal" => {
                    for def_child in field.children().filter(Node::is_element) {
                        match def_child.tag_name().name() {
                            "ComponentIds" => {
                                collect_id_list(def_child, &mut assembly.component_ids, capped);
                            }
                            "BodyIds" => {
                                collect_id_list(def_child, &mut assembly.body_ids, capped);
                            }
                            _ => {}
                        }
                    }
                }
                "DefinitionExternal" => {
                    assembly.external_ref = Some(parse_external_ref(field));
                }
                _ => {}
            }
        }
        product
            .appearances
            .record_from_node(child, QifAppearanceKind::Assembly, id, capped);
        product.assemblies.push(assembly);
    }
}

fn parse_component_set(node: Node<'_, '_>, product: &mut QifProduct, capped: &mut bool) {
    for child in node.children().filter(Node::is_element) {
        if child.tag_name().name() != "Component" {
            continue;
        }
        if product.components.len() >= MAX_PRODUCT_NODES {
            *capped = true;
            break;
        }
        let Some(id) = parse_u64_attr(child, "id") else {
            continue;
        };
        let mut component = QifComponent {
            id,
            name: None,
            qpid: None,
            target: None,
            transform_id: None,
            inline_transform: None,
            invalid_inline_transform: false,
            hidden: None,
        };
        for field in child.children().filter(Node::is_element) {
            match field.tag_name().name() {
                "Name" => component.name = trimmed_text(field),
                "QPId" => component.qpid = trimmed_text(field),
                "Part" => {
                    if let Some(target_id) = parse_id_ref_child(field) {
                        component.target = Some(ComponentTarget::Part(target_id));
                    }
                }
                "Assembly" => {
                    if let Some(target_id) = parse_id_ref_child(field) {
                        component.target = Some(ComponentTarget::Assembly(target_id));
                    }
                }
                "Transform" => {
                    if let Some(tid) = parse_id_ref_child(field) {
                        component.transform_id = Some(tid);
                    } else if let Some(inline) = parse_transform_node(field) {
                        component.inline_transform = Some(inline);
                    } else {
                        component.invalid_inline_transform = true;
                    }
                }
                "Hidden" => {
                    if let Some(text) = trimmed_text(field) {
                        component.hidden = parse_xml_bool(&text);
                    }
                }
                _ => {}
            }
        }
        product
            .appearances
            .record_from_node(child, QifAppearanceKind::Component, id, capped);
        product.components.push(component);
    }
}

fn parse_external_ref(node: Node<'_, '_>) -> String {
    for child in node.children().filter(Node::is_element) {
        if child.tag_name().name() == "ExternalFileReference" {
            for sub in child.children().filter(Node::is_element) {
                if matches!(sub.tag_name().name(), "URI" | "FileName" | "Description") {
                    if let Some(value) = trimmed_text(sub) {
                        return value;
                    }
                }
            }
        }
    }
    "external".to_owned()
}

fn parse_transform_set(node: Node<'_, '_>, product: &mut QifProduct, capped: &mut bool) {
    for child in node.children().filter(Node::is_element) {
        if !matches!(child.tag_name().name(), "Transform" | "CoordinateSystem") {
            continue;
        }
        if product.transforms.len() >= MAX_PRODUCT_NODES {
            *capped = true;
            break;
        }
        let Some(id) = parse_u64_attr(child, "id") else {
            continue;
        };
        if let Some(transform) = parse_transform_node(child) {
            product.transforms.insert(id, transform);
        } else {
            product.invalid_transform_ids.insert(id);
        }
    }
}

fn parse_transform_node(node: Node<'_, '_>) -> Option<RawTransform> {
    let mut matrix33: Option<[[f64; 3]; 3]> = None;
    let mut x_dir: Option<[f64; 3]> = None;
    let mut y_dir: Option<[f64; 3]> = None;
    let mut z_dir: Option<[f64; 3]> = None;
    let mut origin = [0.0, 0.0, 0.0];
    let mut saw_any = false;

    for child in node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "Matrix33" => {
                saw_any = true;
                let values = parse_f64_list(child.text().unwrap_or(""), 9)?;
                if values.len() != 9 {
                    return None;
                }
                matrix33 = Some([
                    [values[0], values[1], values[2]],
                    [values[3], values[4], values[5]],
                    [values[6], values[7], values[8]],
                ]);
            }
            "XDirection" => {
                saw_any = true;
                x_dir = Some(parse_vec3(child.text().unwrap_or(""))?);
            }
            "YDirection" => {
                saw_any = true;
                y_dir = Some(parse_vec3(child.text().unwrap_or(""))?);
            }
            "ZDirection" => {
                saw_any = true;
                z_dir = Some(parse_vec3(child.text().unwrap_or(""))?);
            }
            "Origin" | "Translation" => {
                saw_any = true;
                origin = parse_vec3(child.text().unwrap_or(""))?;
            }
            _ => {}
        }
    }

    if !saw_any {
        return None;
    }

    let linear = if let Some(m) = matrix33 {
        m
    } else if let (Some(x), Some(y), Some(z)) = (x_dir, y_dir, z_dir) {
        [[x[0], y[0], z[0]], [x[1], y[1], z[1]], [x[2], y[2], z[2]]]
    } else if x_dir.is_none() && y_dir.is_none() && z_dir.is_none() {
        [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
    } else {
        return None;
    };

    Some(RawTransform { linear, origin })
}

fn parse_topology_set(
    node: Node<'_, '_>,
    product: &mut QifProduct,
    brep: &mut crate::brep_xml::QifExactBrep,
    capped: &mut bool,
) {
    for child in node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "VertexSet" => {
                product.vertex_count =
                    checked_add_u64(product.vertex_count, count_element_children(child));
                crate::brep_xml::parse_vertex_set(child, brep, capped);
            }
            "EdgeSet" => {
                product.edge_count =
                    checked_add_u64(product.edge_count, count_element_children(child));
                crate::brep_xml::parse_edge_set(child, brep, capped);
            }
            "LoopSet" => {
                product.loop_count =
                    checked_add_u64(product.loop_count, count_element_children(child));
                crate::brep_xml::parse_loop_set(child, brep, capped);
            }
            "FaceSet" => parse_face_set(child, product, brep, capped),
            "ShellSet" => parse_shell_set(child, product, brep, capped),
            "BodySet" => parse_body_set(child, product, brep, capped),
            "PointCloudSet" => parse_point_cloud_set(child, "topology", product, capped),
            _ => {}
        }
    }
}

fn parse_face_set(
    node: Node<'_, '_>,
    product: &mut QifProduct,
    brep: &mut crate::brep_xml::QifExactBrep,
    capped: &mut bool,
) {
    for child in node.children().filter(Node::is_element) {
        let name = child.tag_name().name();
        if name == "FaceMesh" {
            inc_u64(&mut product.face_mesh_count);
            if product.face_meshes.len() >= MAX_PRODUCT_NODES {
                *capped = true;
                continue;
            }
            let Some(id) = parse_u64_attr(child, "id") else {
                continue;
            };
            let mut face_mesh = QifFaceMesh {
                id,
                ..QifFaceMesh::default()
            };
            for field in child.children().filter(Node::is_element) {
                match field.tag_name().name() {
                    "Name" => face_mesh.name = trimmed_text(field),
                    "Surface" => {
                        if let Some(surface_id) = parse_id_ref_child(field) {
                            face_mesh.surface_id = Some(surface_id);
                            product.face_surface.insert(id, surface_id);
                        }
                    }
                    "Triangles" => {
                        parse_triangles_node(
                            field,
                            &mut face_mesh.triangles,
                            &mut face_mesh.invalid_data,
                            capped,
                        );
                    }
                    "TrianglesBinary" => {
                        let budget = WorkBudget::new(MAX_BINARY_WORK_UNITS);
                        match parse_triangles_binary(field, &budget) {
                            BinaryTriOutcome::Decoded(tris) => face_mesh.triangles = tris,
                            BinaryTriOutcome::Pending(reason) => {
                                face_mesh.has_binary_triangles = true;
                                face_mesh.binary_pending_reasons.push(reason);
                            }
                            BinaryTriOutcome::Invalid(reason) => {
                                face_mesh.invalid_data = true;
                                face_mesh.binary_invalid_reasons.push(reason);
                            }
                            BinaryTriOutcome::Capped => *capped = true,
                        }
                    }
                    _ => {}
                }
            }
            product
                .appearances
                .record_from_node(child, QifAppearanceKind::FaceMesh, id, capped);
            product.face_meshes.push(face_mesh);
        } else {
            inc_u64(&mut product.face_count);
            if let Some(id) = parse_u64_attr(child, "id") {
                crate::brep_xml::parse_face_element(child, id, brep, capped);
                product
                    .appearances
                    .record_from_node(child, QifAppearanceKind::Face, id, capped);
                if product.face_surface.len() < MAX_PRODUCT_NODES {
                    for field in child.children().filter(Node::is_element) {
                        if field.tag_name().name() == "Surface" {
                            if let Some(surface_id) = parse_id_ref_child(field) {
                                product.face_surface.insert(id, surface_id);
                            }
                        }
                    }
                }
            }
        }
    }
}

fn parse_shell_set(
    node: Node<'_, '_>,
    product: &mut QifProduct,
    brep: &mut crate::brep_xml::QifExactBrep,
    capped: &mut bool,
) {
    for child in node.children().filter(Node::is_element) {
        inc_u64(&mut product.shell_count);
        let Some(id) = parse_u64_attr(child, "id") else {
            continue;
        };
        if product.shell_faces.len() >= MAX_PRODUCT_NODES {
            *capped = true;
            continue;
        }
        let mut faces = Vec::new();
        for field in child.children().filter(Node::is_element) {
            if field.tag_name().name() == "FaceIds" {
                collect_id_list(field, &mut faces, capped);
            }
        }
        crate::brep_xml::parse_shell_element(child, id, &faces, brep, capped);
        if !faces.is_empty() {
            product.shell_faces.insert(id, faces);
        }
    }
}

fn parse_body_set(
    node: Node<'_, '_>,
    product: &mut QifProduct,
    brep: &mut crate::brep_xml::QifExactBrep,
    capped: &mut bool,
) {
    for child in node.children().filter(Node::is_element) {
        inc_u64(&mut product.body_count);
        let Some(id) = parse_u64_attr(child, "id") else {
            continue;
        };
        if product.body_shells.len() >= MAX_PRODUCT_NODES {
            *capped = true;
            continue;
        }
        let mut shells = Vec::new();
        let mut faces = Vec::new();
        for field in child.children().filter(Node::is_element) {
            match field.tag_name().name() {
                "ShellIds" => collect_id_list(field, &mut shells, capped),
                "FaceIds" => collect_id_list(field, &mut faces, capped),
                _ => {}
            }
        }
        crate::brep_xml::parse_body_element(child, id, &shells, &faces, brep, capped);
        product
            .appearances
            .record_from_node(child, QifAppearanceKind::Body, id, capped);
        if !shells.is_empty() {
            product.body_shells.insert(id, shells);
        }
        if !faces.is_empty() {
            product.body_faces.insert(id, faces);
        }
    }
}

fn parse_geometry_set(
    node: Node<'_, '_>,
    product: &mut QifProduct,
    brep: &mut crate::brep_xml::QifExactBrep,
    capped: &mut bool,
) {
    for child in node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "PointSet" => {
                product.point_count =
                    checked_add_u64(product.point_count, count_element_children(child));
                crate::brep_xml::parse_point_set(child, brep, capped);
            }
            "Curve12Set" => {
                product.curve12_count =
                    checked_add_u64(product.curve12_count, count_element_children(child));
                crate::brep_xml::parse_curve12_set(child, brep, capped);
            }
            "Curve13Set" => {
                product.curve13_count =
                    checked_add_u64(product.curve13_count, count_element_children(child));
                crate::brep_xml::parse_curve13_set(child, brep, capped);
            }
            "CurveMeshSet" => {
                product.curve_mesh_count =
                    checked_add_u64(product.curve_mesh_count, count_element_children(child));
            }
            "SurfaceSet" => parse_surface_set(child, product, brep, capped),
            "PointCloudSet" => parse_point_cloud_set(child, "geometry", product, capped),
            _ => {}
        }
    }
}

fn parse_surface_set(
    node: Node<'_, '_>,
    product: &mut QifProduct,
    brep: &mut crate::brep_xml::QifExactBrep,
    capped: &mut bool,
) {
    for child in node.children().filter(Node::is_element) {
        let kind = child.tag_name().name();
        increment_kind_map(&mut product.surface_kinds, kind, capped);
        if kind == "SurfaceMesh" {
            inc_u64(&mut product.surface_mesh_count);
            if product.surface_meshes.len() >= MAX_PRODUCT_NODES {
                *capped = true;
                continue;
            }
            let Some(id) = parse_u64_attr(child, "id") else {
                continue;
            };
            let mut mesh = QifSurfaceMesh {
                id,
                ..QifSurfaceMesh::default()
            };
            for field in child.children().filter(Node::is_element) {
                match field.tag_name().name() {
                    "Name" => mesh.name = trimmed_text(field),
                    "Vertices" => parse_vec3_list_node(
                        field,
                        &mut mesh.vertices,
                        MAX_MESH_VERTICES,
                        &mut mesh.invalid_data,
                        capped,
                    ),
                    "Normals" => parse_vec3_list_node(
                        field,
                        &mut mesh.normals,
                        MAX_MESH_VERTICES,
                        &mut mesh.invalid_data,
                        capped,
                    ),
                    "Triangles" => parse_triangles_node(
                        field,
                        &mut mesh.triangles,
                        &mut mesh.invalid_data,
                        capped,
                    ),
                    "VerticesBinary" => {
                        let budget = WorkBudget::new(MAX_BINARY_WORK_UNITS);
                        match parse_vertices_binary(field, &budget) {
                            BinaryVec3Outcome::Decoded(verts) => mesh.vertices = verts,
                            BinaryVec3Outcome::Pending(reason) => {
                                mesh.has_binary_vertices = true;
                                mesh.binary_pending_reasons.push(reason);
                            }
                            BinaryVec3Outcome::Invalid(reason) => {
                                mesh.invalid_data = true;
                                mesh.binary_invalid_reasons.push(reason);
                            }
                            BinaryVec3Outcome::Capped => *capped = true,
                        }
                    }
                    "NormalsBinary" => {
                        let budget = WorkBudget::new(MAX_BINARY_WORK_UNITS);
                        match parse_normals_binary(field, &budget) {
                            BinaryVec3Outcome::Decoded(norms) => mesh.normals = norms,
                            BinaryVec3Outcome::Pending(reason) => {
                                mesh.binary_pending_reasons.push(reason);
                            }
                            BinaryVec3Outcome::Invalid(reason) => {
                                mesh.invalid_data = true;
                                mesh.binary_invalid_reasons.push(reason);
                            }
                            BinaryVec3Outcome::Capped => *capped = true,
                        }
                    }
                    "TrianglesBinary" => {
                        let budget = WorkBudget::new(MAX_BINARY_WORK_UNITS);
                        match parse_triangles_binary(field, &budget) {
                            BinaryTriOutcome::Decoded(tris) => mesh.triangles = tris,
                            BinaryTriOutcome::Pending(reason) => {
                                mesh.has_binary_triangles = true;
                                mesh.binary_pending_reasons.push(reason);
                            }
                            BinaryTriOutcome::Invalid(reason) => {
                                mesh.invalid_data = true;
                                mesh.binary_invalid_reasons.push(reason);
                            }
                            BinaryTriOutcome::Capped => *capped = true,
                        }
                    }
                    _ => {}
                }
            }
            product
                .appearances
                .record_from_node(child, QifAppearanceKind::SurfaceMesh, id, capped);
            product.surface_meshes.push(mesh);
        } else {
            inc_u64(&mut product.surface_exact_count);
            if let Some(id) = parse_u64_attr(child, "id") {
                crate::brep_xml::parse_surface_element(child, id, brep, capped);
            }
        }
    }
}

fn parse_point_cloud_set(
    node: Node<'_, '_>,
    scope: &'static str,
    product: &mut QifProduct,
    capped: &mut bool,
) {
    let mut fallback_id = 0_u64;
    for child in node.children().filter(Node::is_element) {
        if !matches!(
            child.tag_name().name(),
            "PointCloud" | "MeasuredPointSet" | "Points"
        ) {
            continue;
        }
        if product.point_clouds.len() >= MAX_PRODUCT_NODES {
            *capped = true;
            break;
        }
        inc_u64(&mut fallback_id);
        let id = parse_u64_attr(child, "id").unwrap_or(fallback_id);
        let mut cloud = QifPointCloud {
            id,
            scope,
            ..QifPointCloud::default()
        };
        for field in child.children().filter(Node::is_element) {
            match field.tag_name().name() {
                "Name" => cloud.name = trimmed_text(field),
                "Points" | "Vertices" | "PointList" => parse_vec3_list_node(
                    field,
                    &mut cloud.positions,
                    MAX_POINT_CLOUD_POINTS,
                    &mut cloud.invalid_data,
                    capped,
                ),
                "Normals" | "NormalList" => parse_vec3_list_node(
                    field,
                    &mut cloud.normals,
                    MAX_POINT_CLOUD_POINTS,
                    &mut cloud.invalid_data,
                    capped,
                ),
                "Point" | "XYZ" => {
                    if cloud.positions.len() >= MAX_POINT_CLOUD_POINTS {
                        *capped = true;
                        break;
                    }
                    if let Some(pt) = parse_point_element(field) {
                        cloud.positions.push(pt);
                    } else {
                        cloud.invalid_data = true;
                    }
                }
                _ => {}
            }
        }
        product.point_clouds.push(cloud);
    }
}

fn parse_datum_definitions(node: Node<'_, '_>, pmi: &mut QifPmiInventory, capped: &mut bool) {
    for child in node.children().filter(Node::is_element) {
        if child.tag_name().name() == "DatumDefinition" {
            inc_u64(&mut pmi.datum_definition_count);
            for sub in child.children().filter(Node::is_element) {
                if sub.tag_name().name() == "DatumLabel" {
                    if let Some(label) = trimmed_text(sub) {
                        push_unique_capped(&mut pmi.datum_labels, &label, capped);
                    }
                }
            }
        }
    }
}

fn parse_datum_reference_frames(node: Node<'_, '_>, pmi: &mut QifPmiInventory) {
    for child in node.children().filter(Node::is_element) {
        if child.tag_name().name() == "DatumReferenceFrame" {
            inc_u64(&mut pmi.datum_reference_frame_count);
        }
    }
}

fn parse_features(node: Node<'_, '_>, pmi: &mut QifPmiInventory, capped: &mut bool) {
    for child in node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "FeatureDefinitions" => {
                for item in child.children().filter(Node::is_element) {
                    inc_u64(&mut pmi.feature_definition_count);
                    increment_kind_map(&mut pmi.feature_types, item.tag_name().name(), capped);
                }
            }
            "FeatureNominals" => {
                pmi.feature_nominal_count =
                    checked_add_u64(pmi.feature_nominal_count, count_element_children(child));
            }
            "FeatureItems" => {
                pmi.feature_item_count =
                    checked_add_u64(pmi.feature_item_count, count_element_children(child));
            }
            _ => {}
        }
    }
}

fn parse_characteristics(node: Node<'_, '_>, pmi: &mut QifPmiInventory, capped: &mut bool) {
    for child in node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "FormalStandard" => {
                if let Some(value) = child
                    .children()
                    .filter(Node::is_element)
                    .find_map(trimmed_text)
                    .or_else(|| trimmed_text(child))
                {
                    pmi.formal_standard = Some(value);
                }
            }
            "CharacteristicDefinitions" => {
                for item in child.children().filter(Node::is_element) {
                    inc_u64(&mut pmi.characteristic_definition_count);
                    increment_kind_map(
                        &mut pmi.characteristic_types,
                        item.tag_name().name(),
                        capped,
                    );
                }
            }
            "CharacteristicNominals" => {
                pmi.characteristic_nominal_count = checked_add_u64(
                    pmi.characteristic_nominal_count,
                    count_element_children(child),
                );
            }
            "CharacteristicItems" => {
                pmi.characteristic_item_count =
                    checked_add_u64(pmi.characteristic_item_count, count_element_children(child));
            }
            _ => {}
        }
    }
}

fn parse_results(
    node: Node<'_, '_>,
    metrology: &mut QifMetrologyInventory,
    product: &mut QifProduct,
    capped: &mut bool,
) {
    for child in node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "MeasurementResultsSet" => {
                for result in child.children().filter(Node::is_element) {
                    parse_measurement_results(result, metrology, product, capped);
                }
            }
            "MeasuredFeatures" => {
                metrology.measured_feature_count = checked_add_u64(
                    metrology.measured_feature_count,
                    count_element_children(child),
                );
            }
            "MeasuredCharacteristics" => {
                metrology.measured_characteristic_count = checked_add_u64(
                    metrology.measured_characteristic_count,
                    count_element_children(child),
                );
            }
            "PointCloudSet" => parse_point_cloud_set(child, "results", product, capped),
            _ => {}
        }
    }
}

fn parse_measurement_results(
    node: Node<'_, '_>,
    metrology: &mut QifMetrologyInventory,
    product: &mut QifProduct,
    capped: &mut bool,
) {
    for child in node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "MeasuredFeatures" => {
                metrology.measured_feature_count = checked_add_u64(
                    metrology.measured_feature_count,
                    count_element_children(child),
                );
            }
            "MeasuredCharacteristics" => {
                for inner in child.children().filter(Node::is_element) {
                    if inner.tag_name().name() == "CharacteristicMeasurements" {
                        metrology.measured_characteristic_count = checked_add_u64(
                            metrology.measured_characteristic_count,
                            count_element_children(inner),
                        );
                    } else {
                        inc_u64(&mut metrology.measured_characteristic_count);
                    }
                }
            }
            "PointCloudSet" => parse_point_cloud_set(child, "results", product, capped),
            _ => {}
        }
    }
}

fn parse_vec3_list_node(
    node: Node<'_, '_>,
    out: &mut Vec<[f64; 3]>,
    limit: usize,
    invalid: &mut bool,
    capped: &mut bool,
) {
    let mut had_child_elements = false;
    for child in node.children().filter(Node::is_element) {
        had_child_elements = true;
        if out.len() >= limit {
            *capped = true;
            return;
        }
        if let Some(pt) = parse_point_element(child) {
            out.push(pt);
        } else {
            *invalid = true;
        }
    }
    if had_child_elements {
        return;
    }
    let Some(text) = node.text().map(str::trim).filter(|s| !s.is_empty()) else {
        return;
    };
    let mut tokens = text.split_ascii_whitespace();
    while let Some(x_tok) = tokens.next() {
        let (Some(y_tok), Some(z_tok)) = (tokens.next(), tokens.next()) else {
            *invalid = true;
            break;
        };
        if out.len() >= limit {
            *capped = true;
            break;
        }
        match (
            parse_finite_f64(x_tok),
            parse_finite_f64(y_tok),
            parse_finite_f64(z_tok),
        ) {
            (Some(x), Some(y), Some(z)) => out.push([x, y, z]),
            _ => *invalid = true,
        }
    }
}

fn parse_triangles_node(
    node: Node<'_, '_>,
    out: &mut Vec<[u32; 3]>,
    invalid: &mut bool,
    capped: &mut bool,
) {
    let mut had_child_elements = false;
    for child in node.children().filter(Node::is_element) {
        had_child_elements = true;
        if out.len() >= MAX_MESH_TRIANGLES {
            *capped = true;
            return;
        }
        let text = child.text().unwrap_or("");
        let mut tokens = text.split_ascii_whitespace();
        let (Some(a), Some(b), Some(c), None) = (
            tokens.next().and_then(|s| s.parse::<u32>().ok()),
            tokens.next().and_then(|s| s.parse::<u32>().ok()),
            tokens.next().and_then(|s| s.parse::<u32>().ok()),
            tokens.next(),
        ) else {
            *invalid = true;
            continue;
        };
        out.push([a, b, c]);
    }
    if had_child_elements {
        return;
    }
    let Some(text) = node.text().map(str::trim).filter(|s| !s.is_empty()) else {
        return;
    };
    let mut tokens = text.split_ascii_whitespace();
    while let Some(a_tok) = tokens.next() {
        let (Some(b_tok), Some(c_tok)) = (tokens.next(), tokens.next()) else {
            *invalid = true;
            break;
        };
        if out.len() >= MAX_MESH_TRIANGLES {
            *capped = true;
            break;
        }
        match (
            a_tok.parse::<u32>(),
            b_tok.parse::<u32>(),
            c_tok.parse::<u32>(),
        ) {
            (Ok(a), Ok(b), Ok(c)) => out.push([a, b, c]),
            _ => *invalid = true,
        }
    }
}

fn parse_point_element(node: Node<'_, '_>) -> Option<[f64; 3]> {
    if let Some(xyz) = node
        .children()
        .filter(Node::is_element)
        .find(|child| child.tag_name().name() == "XYZ")
    {
        return parse_vec3(xyz.text().unwrap_or(""));
    }
    parse_vec3(node.text().unwrap_or(""))
}

fn count_element_children(node: Node<'_, '_>) -> u64 {
    let mut count = 0_u64;
    for _ in node.children().filter(Node::is_element) {
        inc_u64(&mut count);
    }
    count
}

fn inc_u64(value: &mut u64) {
    *value = value.checked_add(1).unwrap_or(*value);
}

fn checked_add_u64(left: u64, right: u64) -> u64 {
    left.checked_add(right).unwrap_or(left)
}

fn increment_kind_map(map: &mut BTreeMap<String, u64>, key: &str, capped: &mut bool) {
    if let Some(count) = map.get_mut(key) {
        inc_u64(count);
        return;
    }
    if map.len() >= MAX_CAPTURED_NAMES {
        *capped = true;
        return;
    }
    map.insert(key.to_owned(), 1);
}

fn push_unique_capped(list: &mut Vec<String>, item: &str, capped: &mut bool) {
    if list.iter().any(|existing| existing == item) {
        return;
    }
    if list.len() >= MAX_CAPTURED_NAMES {
        *capped = true;
        return;
    }
    list.push(item.to_owned());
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

fn strip_qif_root_open(bytes: &[u8]) -> Option<&[u8]> {
    let rest = bytes.strip_prefix(b"<")?;
    if let Some(after) = strip_tag_name(rest, ROOT_LOCAL_NAME.as_bytes()) {
        return Some(after);
    }
    // Optional XML namespace prefix: `<qif:QIFDocument ...>`.
    let colon = rest
        .iter()
        .take(MAX_PREFIX_LEN)
        .position(|&byte| byte == b':')?;
    let prefix = rest.get(..colon)?;
    if !is_ascii_ncname(prefix) {
        return None;
    }
    let after_colon = rest.get(colon.checked_add(1)?..)?;
    strip_tag_name(after_colon, ROOT_LOCAL_NAME.as_bytes())
}

fn strip_tag_name<'a>(bytes: &'a [u8], tag: &[u8]) -> Option<&'a [u8]> {
    let rest = bytes.strip_prefix(tag)?;
    match rest.first() {
        Some(b'>' | b'/' | b' ' | b'\t' | b'\r' | b'\n') | None => Some(rest),
        Some(_) => None,
    }
}

fn is_ascii_ncname(bytes: &[u8]) -> bool {
    let Some((&first, tail)) = bytes.split_first() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == b'_') {
        return false;
    }
    tail.iter()
        .all(|&b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

fn extract_xml_attr(attrs: &str, name: &str) -> Option<String> {
    let mut cursor = attrs;
    while let Some(pos) = cursor.find(name) {
        let before_ok = pos == 0
            || cursor
                .as_bytes()
                .get(pos.checked_sub(1)?)
                .is_some_and(u8::is_ascii_whitespace);
        let after = cursor.get(pos.checked_add(name.len())?..)?;
        if before_ok {
            let after_ws = after.trim_start();
            if let Some(after_eq) = after_ws.strip_prefix('=') {
                let after_eq = after_eq.trim_start();
                let (quote, rest) = if let Some(r) = after_eq.strip_prefix('"') {
                    ('"', r)
                } else if let Some(r) = after_eq.strip_prefix('\'') {
                    ('\'', r)
                } else {
                    cursor = after;
                    continue;
                };
                if let Some(end) = rest.find(quote) {
                    let val = rest.get(..end)?.trim();
                    if !val.is_empty() {
                        return Some(val.to_owned());
                    }
                }
            }
        }
        cursor = after;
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

#[cfg(test)]
mod tests {
    use cadmpeg_ir::codec::Confidence;
    use cadmpeg_ir::design::units::UnitSymbol;

    use super::{
        detect_qif_xml, parse_qif_document, probe_root_header, resolve_linear_mm_per_unit,
    };

    #[test]
    fn detects_qif_documents_with_bom_comments_prefixes_and_rejects_other_xml() {
        assert_eq!(
            detect_qif_xml(
                b"\xef\xbb\xbf<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!-- comment -->\n<QIFDocument xmlns=\"http://qifstandards.org/xsd/qif3\" versionQIF=\"3.0.0\"/>"
            ),
            Confidence::High
        );
        assert_eq!(
            detect_qif_xml(b"<qif:QIFDocument xmlns:qif=\"http://qifstandards.org/xsd/qif3\"/>"),
            Confidence::High
        );
        assert_eq!(
            detect_qif_xml(b"<QIFDocument versionQIF=\"2.1.0\"/>"),
            Confidence::High
        );
        assert_eq!(detect_qif_xml(b"<QIFDocument/>"), Confidence::Medium);

        // Non-QIF XML formats must be cleanly rejected.
        for other in [
            b"<?xml version=\"1.0\"?><svg xmlns=\"http://www.w3.org/2000/svg\"/>".as_slice(),
            b"<?xml version=\"1.0\"?><Model_3dxml xmlns=\"http://www.3ds.com/xsd/3DXML\"/>",
            b"<?xml version=\"1.0\"?><EDMDDataSet xmlns:foundation=\"http://www.prostep.org/ecad-mcad/edmd/4.0/foundation\"/>",
            b"<?xml version=\"1.0\"?><uos xmlns=\"http://www.steptools.com/ns/ap242\"/>",
            b"<?xml version=\"1.0\"?><ifcXML xmlns=\"http://www.buildingsmart-tech.org/ifcXML/IFC4/Add2\"/>",
            b"<?xml version=\"1.0\"?><QIFDocumentExtra/>",
            b"ISO-10303-21;\nHEADER;\n",
            b"{\"ir_version\": 11}",
        ] {
            assert_eq!(
                detect_qif_xml(other),
                Confidence::No,
                "expected Confidence::No for {:?}",
                std::str::from_utf8(other)
            );
        }
    }

    #[test]
    fn probes_root_header_attributes_from_prefix() {
        let probe = probe_root_header(
            b"<?xml version=\"1.0\"?><QIFDocument xmlns=\"http://qifstandards.org/xsd/qif3\" versionQIF=\"3.0.0\" idMax=\"42\">",
        );
        assert_eq!(probe.version_qif.as_deref(), Some("3.0.0"));
        assert_eq!(probe.id_max.as_deref(), Some("42"));
        assert_eq!(
            probe.namespace.as_deref(),
            Some("http://qifstandards.org/xsd/qif3")
        );
    }

    #[test]
    fn resolves_qif_linear_unit_conversion_to_millimeters() {
        assert_eq!(
            resolve_linear_mm_per_unit(Some("meter"), Some("mm"), Some(0.001)),
            Some(1.0)
        );
        assert_eq!(
            resolve_linear_mm_per_unit(Some("meter"), Some("inch"), Some(0.0254)),
            Some(25.4)
        );
        assert_eq!(
            resolve_linear_mm_per_unit(None, Some("cm"), None),
            Some(10.0)
        );
        assert_eq!(
            resolve_linear_mm_per_unit(None, Some("furlong"), None),
            None
        );
    }

    #[test]
    fn parses_units_header_product_and_pmi_sections() {
        let xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<QIFDocument xmlns="http://qifstandards.org/xsd/qif3" versionQIF="3.0.0" idMax="10">
  <QPId>11111111-2222-3333-4444-555555555555</QPId>
  <Header>
    <Application><Name>TestCAD</Name><Organization>Acme</Organization></Application>
    <Author><Name>Engineer</Name></Author>
    <Description>Bracket with PMI</Description>
    <TimeStamp>2026-01-02T03:04:05Z</TimeStamp>
  </Header>
  <FileUnits>
    <PrimaryUnits>
      <LinearUnit>
        <SIUnitName>meter</SIUnitName>
        <UnitName>inch</UnitName>
        <UnitConversion><Factor>0.0254</Factor></UnitConversion>
      </LinearUnit>
      <AngularUnit>
        <SIUnitName>radian</SIUnitName>
        <UnitName>degree</UnitName>
        <UnitConversion><Factor>0.017453292519943295</Factor></UnitConversion>
      </AngularUnit>
    </PrimaryUnits>
  </FileUnits>
  <DatumDefinitions n="1">
    <DatumDefinition id="1"><DatumLabel>A</DatumLabel></DatumDefinition>
  </DatumDefinitions>
  <Features>
    <FeatureDefinitions n="1"><PlaneFeatureDefinition id="2"/></FeatureDefinitions>
    <FeatureNominals n="1"><PlaneFeatureNominal id="3"/></FeatureNominals>
    <FeatureItems n="1"><PlaneFeatureItem id="4"/></FeatureItems>
  </Features>
  <Characteristics>
    <CharacteristicDefinitions n="1"><FlatnessCharacteristicDefinition id="5"/></CharacteristicDefinitions>
    <CharacteristicNominals n="1"><FlatnessCharacteristicNominal id="6"/></CharacteristicNominals>
    <CharacteristicItems n="1"><FlatnessCharacteristicItem id="7"/></CharacteristicItems>
  </Characteristics>
</QIFDocument>"#;
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _root) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            xml,
            &arena,
            &cadmpeg_core::decode::DecodePolicy::default(),
        )
        .expect("context");
        let doc = parse_qif_document(&ctx, xml).expect("parse");
        ctx.finish_session().expect("session");

        assert_eq!(doc.version_qif.as_deref(), Some("3.0.0"));
        assert_eq!(
            doc.qpid.as_deref(),
            Some("11111111-2222-3333-4444-555555555555")
        );
        assert_eq!(doc.header.application_name.as_deref(), Some("TestCAD"));
        assert_eq!(doc.header.author_name.as_deref(), Some("Engineer"));
        assert_eq!(doc.units.linear_symbol, Some(UnitSymbol::In));
        assert_eq!(doc.units.linear_mm_per_unit, Some(25.4));
        assert_eq!(doc.units.angular_symbol, Some(UnitSymbol::Deg));
        assert_eq!(doc.pmi.datum_definition_count, 1);
        assert_eq!(doc.pmi.datum_labels, vec!["A"]);
        assert_eq!(doc.pmi.feature_definition_count, 1);
        assert_eq!(doc.pmi.characteristic_item_count, 1);
    }
}
