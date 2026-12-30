// SPDX-License-Identifier: Apache-2.0
//! Bounded XML detection and parsing for `ProSTEP` iViP EDMD / IDX documents.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::{DecodeContext, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::design::units::UnitSymbol;
use cadmpeg_ir::report::loss::LossNote;
use roxmltree::Node;

use crate::dialect::IdxVersion;
use crate::loss::IdxLossCode;

const UTF8_BOM: &[u8] = &[0xef, 0xbb, 0xbf];
const ROOT_LOCAL_NAME: &str = "EDMDDataSet";
const PROSTEP_NS_MARKER: &[u8] = b"prostep.org/edmd";
const MIN_TRANSFORM_DET: f64 = 1.0e-12;

// resource-cap: MAX_PROLOGUE_SKIP = 1
const MAX_PROLOGUE_SKIP: usize = 32;

// resource-cap: MAX_BODY_NODES = 4
pub(crate) const MAX_BODY_NODES: usize = 200_000;

// resource-cap: MAX_CURVE_POINTS = 4
const MAX_CURVE_POINTS: usize = 65_536;

// resource-cap: MAX_USER_PROPERTIES = 4
const MAX_USER_PROPERTIES: usize = 256;

/// Resolved global length unit from `<Header>/<GlobalUnitLength>`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct LengthUnitSpec {
    /// Multiplicative conversion factor to canonical millimeters.
    pub(crate) to_mm: f64,
    /// Closest CADIR authoring unit symbol.
    pub(crate) symbol: UnitSymbol,
    /// Canonical uppercase token label (for example `UNIT_MM`).
    pub(crate) canonical_label: &'static str,
}

impl LengthUnitSpec {
    pub(crate) const MM: Self = Self {
        to_mm: 1.0,
        symbol: UnitSymbol::Mm,
        canonical_label: "UNIT_MM",
    };

    pub(crate) fn from_token(raw: &str) -> Option<Self> {
        let token = raw.trim().to_ascii_uppercase();
        match token.as_str() {
            "UNIT_MM" | "MM" | "MILLIMETER" | "MILLIMETRE" => Some(Self::MM),
            "UNIT_CM" | "CM" | "CENTIMETER" | "CENTIMETRE" => Some(Self {
                to_mm: 10.0,
                symbol: UnitSymbol::Cm,
                canonical_label: "UNIT_CM",
            }),
            "UNIT_M" | "M" | "METER" | "METRE" => Some(Self {
                to_mm: UnitSymbol::M.canonical().0,
                symbol: UnitSymbol::M,
                canonical_label: "UNIT_M",
            }),
            "UNIT_UM" | "UNIT_MICRON" | "UM" | "MICRON" => Some(Self {
                to_mm: UnitSymbol::Um.canonical().0,
                symbol: UnitSymbol::Um,
                canonical_label: "UNIT_UM",
            }),
            "UNIT_INCH" | "UNIT_IN" | "INCH" | "IN" => Some(Self {
                to_mm: UnitSymbol::In.canonical().0,
                symbol: UnitSymbol::In,
                canonical_label: "UNIT_INCH",
            }),
            "UNIT_MIL" | "UNIT_THOU" | "MIL" | "THOU" => Some(Self {
                to_mm: 0.0254,
                symbol: UnitSymbol::In,
                canonical_label: "UNIT_MIL",
            }),
            "UNIT_FOOT" | "UNIT_FT" | "FOOT" | "FT" => Some(Self {
                to_mm: UnitSymbol::Ft.canonical().0,
                symbol: UnitSymbol::Ft,
                canonical_label: "UNIT_FOOT",
            }),
            _ => None,
        }
    }
}

/// Transaction instruction kind from `<ProcessInstruction>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TransactionKind {
    SendInformation,
    SendChanges,
    RequestForInformation,
    Other(String),
}

impl TransactionKind {
    pub(crate) fn label(&self) -> &str {
        match self {
            Self::SendInformation => "SendInformation",
            Self::SendChanges => "SendChanges",
            Self::RequestForInformation => "RequestForInformation",
            Self::Other(other) => other.as_str(),
        }
    }

    pub(crate) fn is_incremental_or_request(&self) -> bool {
        !matches!(self, Self::SendInformation)
    }
}

/// Parsed `<Header>` metadata.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct IdxHeader {
    pub(crate) description: Option<String>,
    pub(crate) creator_name: Option<String>,
    pub(crate) creator_company: Option<String>,
    pub(crate) creator_system: Option<String>,
    pub(crate) post_processor: Option<String>,
    pub(crate) post_processor_version: Option<String>,
    pub(crate) global_unit_token: Option<String>,
    pub(crate) global_unit: Option<LengthUnitSpec>,
    pub(crate) creation_date_time: Option<String>,
    pub(crate) modified_date_time: Option<String>,
    pub(crate) version_raw: Option<String>,
    pub(crate) version: Option<IdxVersion>,
    pub(crate) baseline_flag: Option<bool>,
    pub(crate) default_namespace: Option<String>,
}

/// Parsed `<ProcessInstruction>` summary.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct ProcessInstructionInfo {
    pub(crate) kind: Option<TransactionKind>,
    pub(crate) actor: Option<String>,
    pub(crate) description: Option<String>,
    pub(crate) change_count: u64,
    pub(crate) accept_count: u64,
    pub(crate) reject_count: u64,
}

/// Parsed `EDMDIdentifier`.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct EdmdIdentifier {
    pub(crate) system_scope: Option<String>,
    pub(crate) number: Option<String>,
    pub(crate) version: Option<String>,
    pub(crate) revision: Option<String>,
    pub(crate) sequence: Option<String>,
}

/// A 2D point in canonical millimeters.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Point2Mm {
    pub(crate) x: f64,
    pub(crate) y: f64,
}

/// Either an XML ID reference or an inline 2D point.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PointRef {
    Id(String),
    Inline(Point2Mm),
}

/// Either an XML ID reference or an inline curve definition.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum CurveRef {
    Id(String),
    Inline(Box<EdmdCurve>),
}

/// Parsed 2D curve entity from `<Body>`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum EdmdCurve {
    PolyLine {
        id: Option<String>,
        points: Vec<PointRef>,
        closed_attr: Option<bool>,
        thickness_mm: Option<f64>,
    },
    CircleCenter {
        id: Option<String>,
        center: Option<PointRef>,
        diameter_mm: Option<f64>,
        radius_mm: Option<f64>,
    },
    Circle3Point {
        id: Option<String>,
        points: Vec<PointRef>,
    },
    Arc {
        id: Option<String>,
        start: Option<PointRef>,
        end: Option<PointRef>,
        center: Option<PointRef>,
        radius_mm: Option<f64>,
        is_ccw: Option<bool>,
    },
    CompositeCurve {
        id: Option<String>,
        curves: Vec<CurveRef>,
    },
    Line {
        id: Option<String>,
        points: Vec<PointRef>,
    },
    Unsupported {
        id: Option<String>,
        kind: String,
    },
}

/// Parsed `EDMDCurveSet2d` (or unsupported 3D/external geometric model).
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum EdmdGeometricModel {
    CurveSet2d(CurveSet2d),
    ExternalModel {
        id: Option<String>,
        kind: String,
        model_ref: Option<String>,
    },
}

/// Parsed `EDMDCurveSet2d`.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct CurveSet2d {
    pub(crate) id: Option<String>,
    pub(crate) shape_description_type: Option<String>,
    pub(crate) lower_bound_mm: Option<f64>,
    pub(crate) upper_bound_mm: Option<f64>,
    pub(crate) curves: Vec<CurveRef>,
}

/// Parsed `EDMDShapeElement`.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct EdmdShapeElement {
    pub(crate) id: Option<String>,
    pub(crate) name: Option<String>,
    pub(crate) shape_element_type: Option<String>,
    pub(crate) inverted: bool,
    pub(crate) defining_shape_id: Option<String>,
    pub(crate) inline_model: Option<EdmdGeometricModel>,
    pub(crate) properties: Vec<(String, String)>,
}

/// Parsed `EDMDTransformation` (already scaled into canonical millimeters).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct EdmdTransform {
    pub(crate) is_3d: bool,
    pub(crate) rows: [[f64; 4]; 3],
}

/// Parsed `EDMDItemInstance`.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct EdmdItemInstance {
    pub(crate) id: Option<String>,
    pub(crate) instance_name: Option<String>,
    pub(crate) item_ref: Option<String>,
    pub(crate) transform: Option<EdmdTransform>,
    pub(crate) invalid_transform: bool,
    pub(crate) z_offset_mm: Option<f64>,
    pub(crate) properties: Vec<(String, String)>,
}

/// Declared `EDMDItem` kind (`single` vs `assembly`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ItemKind {
    Single,
    Assembly,
}

/// Parsed `EDMDItem`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct EdmdItem {
    pub(crate) id: String,
    pub(crate) kind: ItemKind,
    pub(crate) geometry_type: Option<String>,
    pub(crate) name: Option<String>,
    pub(crate) description: Option<String>,
    pub(crate) identifier: Option<EdmdIdentifier>,
    pub(crate) reference_name: Option<String>,
    pub(crate) package_name: Option<String>,
    pub(crate) assemble_to_name: Option<String>,
    pub(crate) baseline: Option<bool>,
    pub(crate) shape_refs: Vec<String>,
    pub(crate) inline_shapes: Vec<EdmdShapeElement>,
    pub(crate) instance_refs: Vec<String>,
    pub(crate) inline_instances: Vec<EdmdItemInstance>,
    pub(crate) properties: Vec<(String, String)>,
}

/// Complete parsed IDX `<EDMDDataSet>` document.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct ParsedIdx {
    pub(crate) header: IdxHeader,
    pub(crate) process_instruction: ProcessInstructionInfo,
    pub(crate) root_sections: Vec<String>,
    pub(crate) points: BTreeMap<String, Point2Mm>,
    pub(crate) curves: BTreeMap<String, EdmdCurve>,
    pub(crate) models: BTreeMap<String, EdmdGeometricModel>,
    pub(crate) shape_elements: BTreeMap<String, EdmdShapeElement>,
    pub(crate) instances: BTreeMap<String, EdmdItemInstance>,
    pub(crate) items: Vec<EdmdItem>,
    pub(crate) losses: Vec<LossNote>,
}

impl ParsedIdx {
    pub(crate) fn effective_unit(&self) -> LengthUnitSpec {
        self.header.global_unit.unwrap_or(LengthUnitSpec::MM)
    }
}

/// Classifies a leading byte slice as an IDX `<EDMDDataSet>` document.
pub(crate) fn detect_prefix(bytes: &[u8]) -> Confidence {
    let Some(rest) = skip_xml_prologue(bytes) else {
        return Confidence::No;
    };
    let Some(after_tag) = match_edmd_root_open(rest) else {
        return Confidence::No;
    };
    let tag_end = after_tag
        .iter()
        .position(|&byte| byte == b'>')
        .unwrap_or(after_tag.len());
    let opening_tag = after_tag.get(..tag_end).unwrap_or(after_tag);
    if contains_ascii_case_insensitive(opening_tag, PROSTEP_NS_MARKER) {
        Confidence::High
    } else {
        Confidence::Medium
    }
}

/// Parses a complete IDX `<EDMDDataSet>` document under the decode session's
/// bounded XML parser and work budget.
pub(crate) fn parse_document(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    header_only: bool,
) -> Result<ParsedIdx, CodecError> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| CodecError::malformed("IDX document is not valid UTF-8"))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let doc = ctx.parse_xml(text, "IDX EDMDDataSet document")?;
    let root = doc.root_element();
    if root.tag_name().name() != ROOT_LOCAL_NAME {
        return Err(CodecError::WrongFormat(format!(
            "XML root element `<{}>` is not `<EDMDDataSet>`",
            root.tag_name().name()
        )));
    }

    let mut parsed = ParsedIdx::default();
    if let Some(ns) = root.tag_name().namespace() {
        if !ns.is_empty() {
            parsed.header.default_namespace = Some(ns.to_owned());
        }
    }

    let mut header_node = None;
    let mut body_node = None;
    let mut pi_node = None;

    for child in root.children().filter(Node::is_element) {
        let name = child.tag_name().name();
        push_unique(&mut parsed.root_sections, name);
        match name {
            "Header" if header_node.is_none() => header_node = Some(child),
            "Body" if body_node.is_none() => body_node = Some(child),
            "ProcessInstruction" if pi_node.is_none() => pi_node = Some(child),
            _ => {}
        }
    }

    if let Some(node) = header_node {
        parse_header(node, &mut parsed.header, &mut parsed.losses);
    } else {
        parsed.losses.push(
            IdxLossCode::UnitAssumed
                .note("IDX `<Header>` is absent; assuming millimeter length units"),
        );
    }

    if let Some(node) = pi_node {
        parse_process_instruction(node, &mut parsed.process_instruction);
    }

    if !header_only {
        if let Some(node) = body_node {
            let unit_mm = parsed.effective_unit().to_mm;
            let budget = WorkBudget::new(MAX_BODY_NODES);
            parse_body(node, unit_mm, &budget, &mut parsed);
        }
    }

    Ok(parsed)
}

fn parse_header(node: Node<'_, '_>, header: &mut IdxHeader, losses: &mut Vec<LossNote>) {
    for child in node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "Description" => header.description = trimmed_text(child),
            "CreatorName" => header.creator_name = trimmed_text(child),
            "CreatorCompany" => header.creator_company = trimmed_text(child),
            "CreatorSystem" => header.creator_system = trimmed_text(child),
            "Creator" => {
                if header.creator_name.is_none() {
                    header.creator_name = child_text(child, "Name").or_else(|| trimmed_text(child));
                }
            }
            "PostProcessor" => header.post_processor = trimmed_text(child),
            "PostProcessorVersion" => header.post_processor_version = trimmed_text(child),
            "GlobalUnitLength" => {
                if let Some(token) = trimmed_text(child) {
                    header.global_unit_token = Some(token.clone());
                    match LengthUnitSpec::from_token(&token) {
                        Some(spec) => header.global_unit = Some(spec),
                        None => {
                            losses.push(IdxLossCode::UnknownUnit.note(format!(
                                "unrecognized `<GlobalUnitLength>` token `{token}`; assuming millimeters"
                            )));
                        }
                    }
                }
            }
            "CreationDateTime" => header.creation_date_time = trimmed_text(child),
            "ModifiedDateTime" => header.modified_date_time = trimmed_text(child),
            "Version" | "EDMDVersion" => {
                if let Some(ver) = trimmed_text(child) {
                    header.version = IdxVersion::from_token(&ver);
                    header.version_raw = Some(ver);
                }
            }
            "Baseline" | "BaseLine" => {
                header.baseline_flag = trimmed_text(child).and_then(|v| parse_bool(&v));
            }
            _ => {}
        }
    }

    if header.global_unit_token.is_none() {
        losses.push(
            IdxLossCode::UnitAssumed
                .note("`<GlobalUnitLength>` is absent from `<Header>`; assuming millimeters"),
        );
    }
}

fn parse_process_instruction(node: Node<'_, '_>, pi: &mut ProcessInstructionInfo) {
    if let Some(kind_name) = xsi_type_local(node) {
        pi.kind = Some(classify_transaction(kind_name));
    }
    for child in node.children().filter(Node::is_element) {
        let name = child.tag_name().name();
        match name {
            "SendInformation" | "SendChanges" | "RequestForInformation" => {
                if pi.kind.is_none() {
                    pi.kind = Some(classify_transaction(name));
                }
                scan_process_instruction_children(child, pi);
            }
            "Actor" => {
                if pi.actor.is_none() {
                    pi.actor = child_text(child, "Name")
                        .or_else(|| child_text(child, "UserName"))
                        .or_else(|| trimmed_text(child));
                }
            }
            "Description" => {
                if pi.description.is_none() {
                    pi.description = trimmed_text(child);
                }
            }
            "Changes" | "Change" | "NewItem" | "DeletedItem" | "ModifiedItem" | "Transaction" => {
                pi.change_count = pi.change_count.checked_add(1).unwrap_or(pi.change_count);
                scan_process_instruction_children(child, pi);
            }
            "Accept" => {
                pi.accept_count = pi.accept_count.checked_add(1).unwrap_or(pi.accept_count);
            }
            "Reject" => {
                pi.reject_count = pi.reject_count.checked_add(1).unwrap_or(pi.reject_count);
            }
            _ => {
                scan_process_instruction_children(child, pi);
            }
        }
    }
}

fn scan_process_instruction_children(node: Node<'_, '_>, pi: &mut ProcessInstructionInfo) {
    for child in node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "Actor" if pi.actor.is_none() => {
                pi.actor = child_text(child, "Name")
                    .or_else(|| child_text(child, "UserName"))
                    .or_else(|| trimmed_text(child));
            }
            "Description" if pi.description.is_none() => {
                pi.description = trimmed_text(child);
            }
            "Change" | "NewItem" | "DeletedItem" | "ModifiedItem" => {
                pi.change_count = pi.change_count.checked_add(1).unwrap_or(pi.change_count);
            }
            "Accept" => {
                pi.accept_count = pi.accept_count.checked_add(1).unwrap_or(pi.accept_count);
            }
            "Reject" => {
                pi.reject_count = pi.reject_count.checked_add(1).unwrap_or(pi.reject_count);
            }
            _ => {}
        }
    }
}

fn classify_transaction(token: &str) -> TransactionKind {
    if token.eq_ignore_ascii_case("SendInformation") {
        TransactionKind::SendInformation
    } else if token.eq_ignore_ascii_case("SendChanges") {
        TransactionKind::SendChanges
    } else if token.eq_ignore_ascii_case("RequestForInformation") {
        TransactionKind::RequestForInformation
    } else {
        TransactionKind::Other(token.to_owned())
    }
}

fn parse_body(body: Node<'_, '_>, unit_mm: f64, budget: &WorkBudget, parsed: &mut ParsedIdx) {
    let mut synthetic_item_seq: usize = 0;
    for child in body.children().filter(Node::is_element) {
        if !budget.charge() {
            parsed.losses.push(IdxLossCode::WorkCapped.note(format!(
                "stopped scanning IDX `<Body>` after {MAX_BODY_NODES} element(s)"
            )));
            break;
        }
        let local = child.tag_name().name();
        let xtype = xsi_type_local(child);
        let kind = xtype.unwrap_or(local);
        match kind {
            "EDMDCartesianPoint" | "CartesianPoint" => {
                if let Some(id) = element_id(child) {
                    if let Some(pt) = parse_cartesian_point(child, unit_mm) {
                        parsed.points.insert(id, pt);
                    } else {
                        parsed.losses.push(
                            IdxLossCode::DegenerateGeometry
                                .note(format!("point `{id}` is missing finite X/Y coordinates")),
                        );
                    }
                }
            }
            "EDMDPolyLine" | "PolyLine" | "EDMDCircleCenter" | "CircleCenter"
            | "EDMDCircle3Point" | "Circle3Point" | "EDMDArc" | "Arc" | "EDMDCompositeCurve"
            | "CompositeCurve" | "EDMDLine" | "Line" | "EDMDEllipse" | "Ellipse"
            | "EDMDBSplineCurve" | "BSplineCurve" | "Curve" => {
                let curve = parse_curve(child, unit_mm, budget, &mut parsed.losses);
                if let Some(id) = curve_id(&curve).map(str::to_owned) {
                    parsed.curves.insert(id, curve);
                }
            }
            "EDMDCurveSet2d" | "CurveSet2d" | "GeometricModel" | "EDMD3DModel" | "EDMDModel3d"
            | "EDMDExternalModel" | "Model3d" => {
                let model = parse_geometric_model(child, unit_mm, budget, &mut parsed.losses);
                if let Some(id) = model_id(&model).map(str::to_owned) {
                    parsed.models.insert(id, model);
                }
            }
            "EDMDShapeElement" | "ShapeElement" => {
                let shape = parse_shape_element(child, unit_mm, budget, &mut parsed.losses);
                if let Some(id) = shape.id.clone() {
                    parsed.shape_elements.insert(id, shape);
                }
            }
            "EDMDItemInstance" | "ItemInstance" => {
                let inst = parse_item_instance(child, unit_mm);
                if let Some(id) = inst.id.clone() {
                    parsed.instances.insert(id, inst);
                }
            }
            "EDMDItem" | "Item" => {
                synthetic_item_seq = synthetic_item_seq
                    .checked_add(1)
                    .unwrap_or(synthetic_item_seq);
                let item = parse_item(
                    child,
                    synthetic_item_seq,
                    unit_mm,
                    budget,
                    &mut parsed.losses,
                );
                parsed.items.push(item);
            }
            _ => {}
        }
    }
}

fn parse_cartesian_point(node: Node<'_, '_>, unit_mm: f64) -> Option<Point2Mm> {
    let mut x = None;
    let mut y = None;
    for child in node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "X" => x = parse_length_node(child, unit_mm),
            "Y" => y = parse_length_node(child, unit_mm),
            _ => {}
        }
    }
    let (Some(x), Some(y)) = (x, y) else {
        return None;
    };
    (x.is_finite() && y.is_finite()).then_some(Point2Mm { x, y })
}

fn parse_point_ref(node: Node<'_, '_>, unit_mm: f64) -> Option<PointRef> {
    if let Some(href) = node.attribute("href").map(str::trim) {
        let target = href.strip_prefix('#').unwrap_or(href).trim();
        if !target.is_empty() {
            return Some(PointRef::Id(target.to_owned()));
        }
    }
    if let Some(pt) = parse_cartesian_point(node, unit_mm) {
        return Some(PointRef::Inline(pt));
    }
    if let Some(text) = trimmed_text(node) {
        let target = text.strip_prefix('#').unwrap_or(&text).trim();
        if !target.is_empty() {
            return Some(PointRef::Id(target.to_owned()));
        }
    }
    None
}

fn parse_curve(
    node: Node<'_, '_>,
    unit_mm: f64,
    budget: &WorkBudget,
    losses: &mut Vec<LossNote>,
) -> EdmdCurve {
    let id = element_id(node);
    let kind = xsi_type_local(node).unwrap_or_else(|| node.tag_name().name());
    match kind {
        "EDMDPolyLine" | "PolyLine" => {
            let mut points = Vec::new();
            let mut closed_attr = node
                .attribute("Closed")
                .or_else(|| node.attribute("closed"))
                .and_then(parse_bool);
            let mut thickness_mm = None;
            for child in node.children().filter(Node::is_element) {
                match child.tag_name().name() {
                    "Point" => {
                        if points.len() >= MAX_CURVE_POINTS {
                            losses.push(IdxLossCode::WorkCapped.note(format!(
                                "polyline point count exceeded cap ({MAX_CURVE_POINTS})"
                            )));
                            break;
                        }
                        if let Some(pt) = parse_point_ref(child, unit_mm) {
                            points.push(pt);
                        }
                    }
                    "Closed" => {
                        closed_attr = trimmed_text(child).and_then(|v| parse_bool(&v));
                    }
                    "Thickness" => {
                        thickness_mm = parse_length_node(child, unit_mm);
                    }
                    _ => {}
                }
            }
            EdmdCurve::PolyLine {
                id,
                points,
                closed_attr,
                thickness_mm,
            }
        }
        "EDMDCircleCenter" | "CircleCenter" => {
            let mut center = None;
            let mut diameter_mm = None;
            let mut radius_mm = None;
            for child in node.children().filter(Node::is_element) {
                match child.tag_name().name() {
                    "CenterPoint" | "Center" => center = parse_point_ref(child, unit_mm),
                    "Diameter" => diameter_mm = parse_length_node(child, unit_mm),
                    "Radius" => radius_mm = parse_length_node(child, unit_mm),
                    _ => {}
                }
            }
            EdmdCurve::CircleCenter {
                id,
                center,
                diameter_mm,
                radius_mm,
            }
        }
        "EDMDCircle3Point" | "Circle3Point" => {
            let mut points = Vec::new();
            for child in node.children().filter(Node::is_element) {
                if child.tag_name().name() == "Point" && points.len() < 3 {
                    if let Some(pt) = parse_point_ref(child, unit_mm) {
                        points.push(pt);
                    }
                }
            }
            EdmdCurve::Circle3Point { id, points }
        }
        "EDMDArc" | "Arc" => {
            let mut start = None;
            let mut end = None;
            let mut center = None;
            let mut radius_mm = None;
            let mut is_ccw = None;
            for child in node.children().filter(Node::is_element) {
                match child.tag_name().name() {
                    "StartPoint" => start = parse_point_ref(child, unit_mm),
                    "EndPoint" => end = parse_point_ref(child, unit_mm),
                    "CenterPoint" | "Center" => center = parse_point_ref(child, unit_mm),
                    "Radius" => radius_mm = parse_length_node(child, unit_mm),
                    "IsCCW" | "IsCcw" => {
                        is_ccw = trimmed_text(child).and_then(|v| parse_bool(&v));
                    }
                    _ => {}
                }
            }
            EdmdCurve::Arc {
                id,
                start,
                end,
                center,
                radius_mm,
                is_ccw,
            }
        }
        "EDMDCompositeCurve" | "CompositeCurve" => {
            let mut curves = Vec::new();
            for child in node.children().filter(Node::is_element) {
                if !budget.charge() {
                    losses.push(
                        IdxLossCode::WorkCapped
                            .note("stopped scanning `EDMDCompositeCurve` children at work budget"),
                    );
                    break;
                }
                if child.tag_name().name() == "Curve"
                    || child.tag_name().name() == "Segment"
                    || is_curve_type_name(child.tag_name().name())
                {
                    if let Some(cref) = parse_curve_ref(child, unit_mm, budget, losses) {
                        curves.push(cref);
                    }
                }
            }
            EdmdCurve::CompositeCurve { id, curves }
        }
        "EDMDLine" | "Line" => {
            let mut points = Vec::new();
            for child in node.children().filter(Node::is_element) {
                match child.tag_name().name() {
                    "Point" | "StartPoint" | "EndPoint" => {
                        if let Some(pt) = parse_point_ref(child, unit_mm) {
                            points.push(pt);
                        }
                    }
                    _ => {}
                }
            }
            EdmdCurve::Line { id, points }
        }
        other => EdmdCurve::Unsupported {
            id,
            kind: other.to_owned(),
        },
    }
}

fn parse_curve_ref(
    node: Node<'_, '_>,
    unit_mm: f64,
    budget: &WorkBudget,
    losses: &mut Vec<LossNote>,
) -> Option<CurveRef> {
    if let Some(href) = node.attribute("href").map(str::trim) {
        let target = href.strip_prefix('#').unwrap_or(href).trim();
        if !target.is_empty() {
            return Some(CurveRef::Id(target.to_owned()));
        }
    }
    let has_child_elements = node.children().any(|n| n.is_element());
    let has_curve_xsi = xsi_type_local(node).is_some_and(is_curve_type_name);
    if has_child_elements || has_curve_xsi || is_curve_type_name(node.tag_name().name()) {
        return Some(CurveRef::Inline(Box::new(parse_curve(
            node, unit_mm, budget, losses,
        ))));
    }
    if let Some(text) = trimmed_text(node) {
        let target = text.strip_prefix('#').unwrap_or(&text).trim();
        if !target.is_empty() {
            return Some(CurveRef::Id(target.to_owned()));
        }
    }
    None
}

fn parse_geometric_model(
    node: Node<'_, '_>,
    unit_mm: f64,
    budget: &WorkBudget,
    losses: &mut Vec<LossNote>,
) -> EdmdGeometricModel {
    let id = element_id(node);
    let kind = xsi_type_local(node).unwrap_or_else(|| node.tag_name().name());
    if kind.eq_ignore_ascii_case("EDMD3DModel")
        || kind.eq_ignore_ascii_case("EDMDModel3d")
        || kind.eq_ignore_ascii_case("EDMDExternalModel")
        || kind.eq_ignore_ascii_case("Model3d")
    {
        let model_ref = child_text(node, "ModelIdentifier")
            .or_else(|| child_text(node, "Location"))
            .or_else(|| child_text(node, "FileName"))
            .or_else(|| child_text(node, "ModelLocation"));
        return EdmdGeometricModel::ExternalModel {
            id,
            kind: kind.to_owned(),
            model_ref,
        };
    }

    let mut set = CurveSet2d {
        id,
        ..CurveSet2d::default()
    };
    for child in node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "ShapeDescriptionType" => set.shape_description_type = trimmed_text(child),
            "LowerBound" => set.lower_bound_mm = parse_length_node(child, unit_mm),
            "UpperBound" => set.upper_bound_mm = parse_length_node(child, unit_mm),
            "DetailedGeometricModelElement" | "Curve" => {
                if let Some(cref) = parse_curve_ref(child, unit_mm, budget, losses) {
                    set.curves.push(cref);
                }
            }
            other if is_curve_type_name(other) => {
                set.curves.push(CurveRef::Inline(Box::new(parse_curve(
                    child, unit_mm, budget, losses,
                ))));
            }
            _ => {}
        }
    }
    EdmdGeometricModel::CurveSet2d(set)
}

fn parse_shape_element(
    node: Node<'_, '_>,
    unit_mm: f64,
    budget: &WorkBudget,
    losses: &mut Vec<LossNote>,
) -> EdmdShapeElement {
    let mut shape = EdmdShapeElement {
        id: element_id(node),
        ..EdmdShapeElement::default()
    };
    for child in node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "Name" => shape.name = trimmed_text(child),
            "ShapeElementType" => shape.shape_element_type = trimmed_text(child),
            "Inverted" => {
                if let Some(flag) = trimmed_text(child).and_then(|v| parse_bool(&v)) {
                    shape.inverted = flag;
                }
            }
            "DefiningShape" => {
                if let Some(href) = child.attribute("href").map(str::trim) {
                    let target = href.strip_prefix('#').unwrap_or(href).trim();
                    if !target.is_empty() {
                        shape.defining_shape_id = Some(target.to_owned());
                        continue;
                    }
                }
                if child.children().any(|n| n.is_element()) {
                    shape.inline_model =
                        Some(parse_geometric_model(child, unit_mm, budget, losses));
                } else if let Some(text) = trimmed_text(child) {
                    let target = text.strip_prefix('#').unwrap_or(&text).trim();
                    if !target.is_empty() {
                        shape.defining_shape_id = Some(target.to_owned());
                    }
                }
            }
            "UserProperty" if shape.properties.len() < MAX_USER_PROPERTIES => {
                if let Some(prop) = parse_user_property(child) {
                    shape.properties.push(prop);
                }
            }
            _ => {}
        }
    }
    shape
}

fn parse_item(
    node: Node<'_, '_>,
    seq: usize,
    unit_mm: f64,
    budget: &WorkBudget,
    losses: &mut Vec<LossNote>,
) -> EdmdItem {
    let id = element_id(node).unwrap_or_else(|| format!("item_{seq}"));
    let kind_attr = node
        .attribute("ItemType")
        .or_else(|| node.attribute("itemType"))
        .map(str::trim);
    let mut kind = match kind_attr {
        Some(v) if v.eq_ignore_ascii_case("assembly") => ItemKind::Assembly,
        _ => ItemKind::Single,
    };
    let geometry_type = node
        .attribute("geometryType")
        .or_else(|| node.attribute("GeometryType"))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    let mut item = EdmdItem {
        id,
        kind,
        geometry_type,
        name: None,
        description: None,
        identifier: None,
        reference_name: None,
        package_name: None,
        assemble_to_name: None,
        baseline: None,
        shape_refs: Vec::new(),
        inline_shapes: Vec::new(),
        instance_refs: Vec::new(),
        inline_instances: Vec::new(),
        properties: Vec::new(),
    };

    for child in node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "ItemType" => {
                if let Some(v) = trimmed_text(child) {
                    if v.eq_ignore_ascii_case("assembly") {
                        kind = ItemKind::Assembly;
                    }
                }
            }
            "Name" => item.name = trimmed_text(child),
            "Description" => item.description = trimmed_text(child),
            "Identifier" => item.identifier = Some(parse_identifier(child)),
            "ReferenceName" => item.reference_name = trimmed_text(child),
            "PackageName" => item.package_name = trimmed_text(child),
            "AssembleToName" => item.assemble_to_name = trimmed_text(child),
            "BaseLine" | "Baseline" => {
                item.baseline = trimmed_text(child).and_then(|v| parse_bool(&v));
            }
            "Shape" => {
                if let Some(href) = child.attribute("href").map(str::trim) {
                    let target = href.strip_prefix('#').unwrap_or(href).trim();
                    if !target.is_empty() {
                        item.shape_refs.push(target.to_owned());
                        continue;
                    }
                }
                if child.children().any(|n| n.is_element()) {
                    item.inline_shapes
                        .push(parse_shape_element(child, unit_mm, budget, losses));
                } else if let Some(text) = trimmed_text(child) {
                    let target = text.strip_prefix('#').unwrap_or(&text).trim();
                    if !target.is_empty() {
                        item.shape_refs.push(target.to_owned());
                    }
                }
            }
            "ItemInstance" => {
                if let Some(href) = child.attribute("href").map(str::trim) {
                    let target = href.strip_prefix('#').unwrap_or(href).trim();
                    if !target.is_empty() {
                        item.instance_refs.push(target.to_owned());
                        continue;
                    }
                }
                if child.children().any(|n| n.is_element()) {
                    item.inline_instances
                        .push(parse_item_instance(child, unit_mm));
                } else if let Some(text) = trimmed_text(child) {
                    let target = text.strip_prefix('#').unwrap_or(&text).trim();
                    if !target.is_empty() {
                        item.instance_refs.push(target.to_owned());
                    }
                }
            }
            "UserProperty" if item.properties.len() < MAX_USER_PROPERTIES => {
                if let Some(prop) = parse_user_property(child) {
                    item.properties.push(prop);
                }
            }
            _ => {}
        }
    }

    if !item.instance_refs.is_empty() || !item.inline_instances.is_empty() {
        kind = ItemKind::Assembly;
    }
    item.kind = kind;
    item
}

fn parse_item_instance(node: Node<'_, '_>, unit_mm: f64) -> EdmdItemInstance {
    let mut inst = EdmdItemInstance {
        id: element_id(node),
        ..EdmdItemInstance::default()
    };
    for child in node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "Item" => {
                if let Some(href) = child.attribute("href").map(str::trim) {
                    let target = href.strip_prefix('#').unwrap_or(href).trim();
                    if !target.is_empty() {
                        inst.item_ref = Some(target.to_owned());
                    }
                } else if let Some(text) = trimmed_text(child) {
                    let target = text.strip_prefix('#').unwrap_or(&text).trim();
                    if !target.is_empty() {
                        inst.item_ref = Some(target.to_owned());
                    }
                }
            }
            "InstanceName" => {
                inst.instance_name = child_text(child, "Name").or_else(|| trimmed_text(child));
            }
            "Transformation" => match parse_transformation(child, unit_mm) {
                Some(tf) => inst.transform = Some(tf),
                None => inst.invalid_transform = true,
            },
            "ZOffset" => {
                inst.z_offset_mm = parse_length_node(child, unit_mm);
            }
            "UserProperty" if inst.properties.len() < MAX_USER_PROPERTIES => {
                if let Some(prop) = parse_user_property(child) {
                    inst.properties.push(prop);
                }
            }
            _ => {}
        }
    }
    if let (Some(tf), Some(z_off)) = (&mut inst.transform, inst.z_offset_mm) {
        if !tf.is_3d && z_off.is_finite() {
            tf.rows[2][3] += z_off;
        }
    }
    inst
}

fn parse_transformation(node: Node<'_, '_>, unit_mm: f64) -> Option<EdmdTransform> {
    let type_attr = node
        .attribute("TransformationType")
        .or_else(|| node.attribute("transformationType"))
        .map(str::trim);
    let mut is_3d = type_attr.is_some_and(|t| t.eq_ignore_ascii_case("d3"));

    let mut xx: Option<f64> = None;
    let mut xy: Option<f64> = None;
    let mut xz: Option<f64> = None;
    let mut yx: Option<f64> = None;
    let mut yy: Option<f64> = None;
    let mut yz: Option<f64> = None;
    let mut zx: Option<f64> = None;
    let mut zy: Option<f64> = None;
    let mut zz: Option<f64> = None;
    let mut tx: Option<f64> = None;
    let mut ty: Option<f64> = None;
    let mut tz: Option<f64> = None;

    for child in node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "xx" | "XX" => xx = parse_scalar_node(child),
            "xy" | "XY" => xy = parse_scalar_node(child),
            "xz" | "XZ" => {
                is_3d = true;
                xz = parse_scalar_node(child);
            }
            "yx" | "YX" => yx = parse_scalar_node(child),
            "yy" | "YY" => yy = parse_scalar_node(child),
            "yz" | "YZ" => {
                is_3d = true;
                yz = parse_scalar_node(child);
            }
            "zx" | "ZX" => {
                is_3d = true;
                zx = parse_scalar_node(child);
            }
            "zy" | "ZY" => {
                is_3d = true;
                zy = parse_scalar_node(child);
            }
            "zz" | "ZZ" => {
                is_3d = true;
                zz = parse_scalar_node(child);
            }
            "tx" | "TX" => tx = parse_length_node(child, unit_mm),
            "ty" | "TY" => ty = parse_length_node(child, unit_mm),
            "tz" | "TZ" => tz = parse_length_node(child, unit_mm),
            _ => {}
        }
    }

    let rows = if is_3d {
        [
            [
                xx.unwrap_or(1.0),
                xy.unwrap_or(0.0),
                xz.unwrap_or(0.0),
                tx.unwrap_or(0.0),
            ],
            [
                yx.unwrap_or(0.0),
                yy.unwrap_or(1.0),
                yz.unwrap_or(0.0),
                ty.unwrap_or(0.0),
            ],
            [
                zx.unwrap_or(0.0),
                zy.unwrap_or(0.0),
                zz.unwrap_or(1.0),
                tz.unwrap_or(0.0),
            ],
        ]
    } else {
        [
            [xx.unwrap_or(1.0), xy.unwrap_or(0.0), 0.0, tx.unwrap_or(0.0)],
            [yx.unwrap_or(0.0), yy.unwrap_or(1.0), 0.0, ty.unwrap_or(0.0)],
            [0.0, 0.0, 1.0, tz.unwrap_or(0.0)],
        ]
    };

    if rows
        .iter()
        .flatten()
        .any(|component| !component.is_finite())
    {
        return None;
    }

    // Refuse a singular linear 3x3 submatrix.
    let det = rows[0][0] * (rows[1][1] * rows[2][2] - rows[1][2] * rows[2][1])
        - rows[0][1] * (rows[1][0] * rows[2][2] - rows[1][2] * rows[2][0])
        + rows[0][2] * (rows[1][0] * rows[2][1] - rows[1][1] * rows[2][0]);
    if !det.is_finite() || det.abs() <= MIN_TRANSFORM_DET {
        return None;
    }

    Some(EdmdTransform { is_3d, rows })
}

fn parse_identifier(node: Node<'_, '_>) -> EdmdIdentifier {
    let mut ident = EdmdIdentifier::default();
    for child in node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "SystemScope" => ident.system_scope = trimmed_text(child),
            "Number" => ident.number = trimmed_text(child),
            "Version" => ident.version = trimmed_text(child),
            "Revision" => ident.revision = trimmed_text(child),
            "Sequence" => ident.sequence = trimmed_text(child),
            _ => {}
        }
    }
    ident
}

fn parse_user_property(node: Node<'_, '_>) -> Option<(String, String)> {
    let mut key = node
        .attribute("name")
        .or_else(|| node.attribute("Name"))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let mut value = None;
    for child in node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "Key" => {
                key = child_text(child, "ObjectName").or_else(|| trimmed_text(child));
            }
            "Value" | "PropertyValue" => {
                value = child_text(child, "PropertyValue").or_else(|| trimmed_text(child));
            }
            _ => {}
        }
    }
    let key = key?;
    Some((key, value.unwrap_or_default()))
}

fn parse_length_node(node: Node<'_, '_>, global_unit_mm: f64) -> Option<f64> {
    let local_unit = node
        .attribute("unit")
        .or_else(|| node.attribute("Unit"))
        .and_then(LengthUnitSpec::from_token)
        .or_else(|| {
            child_text(node, "Unit")
                .as_deref()
                .and_then(LengthUnitSpec::from_token)
        })
        .map_or(global_unit_mm, |spec| spec.to_mm);
    let raw = parse_scalar_node(node)?;
    let scaled = raw * local_unit;
    scaled.is_finite().then_some(scaled)
}

fn parse_scalar_node(node: Node<'_, '_>) -> Option<f64> {
    let text = child_text(node, "PropertyValue")
        .or_else(|| child_text(node, "Value"))
        .or_else(|| trimmed_text(node))?;
    let val = text.parse::<f64>().ok()?;
    val.is_finite().then_some(val)
}

fn element_id(node: Node<'_, '_>) -> Option<String> {
    node.attribute("id")
        .or_else(|| node.attribute("Id"))
        .or_else(|| node.attribute("ID"))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn xsi_type_local<'a>(node: Node<'a, 'a>) -> Option<&'a str> {
    let raw = node
        .attributes()
        .find(|attr| attr.name() == "type")
        .map(|attr| attr.value().trim())?;
    if raw.is_empty() {
        return None;
    }
    Some(raw.rsplit(':').next().unwrap_or(raw))
}

fn is_curve_type_name(name: &str) -> bool {
    matches!(
        name,
        "EDMDPolyLine"
            | "PolyLine"
            | "EDMDCircleCenter"
            | "CircleCenter"
            | "EDMDCircle3Point"
            | "Circle3Point"
            | "EDMDArc"
            | "Arc"
            | "EDMDCompositeCurve"
            | "CompositeCurve"
            | "EDMDLine"
            | "Line"
            | "EDMDEllipse"
            | "Ellipse"
            | "EDMDBSplineCurve"
            | "BSplineCurve"
    )
}

fn curve_id(curve: &EdmdCurve) -> Option<&str> {
    match curve {
        EdmdCurve::PolyLine { id, .. }
        | EdmdCurve::CircleCenter { id, .. }
        | EdmdCurve::Circle3Point { id, .. }
        | EdmdCurve::Arc { id, .. }
        | EdmdCurve::CompositeCurve { id, .. }
        | EdmdCurve::Line { id, .. }
        | EdmdCurve::Unsupported { id, .. } => id.as_deref(),
    }
}

fn model_id(model: &EdmdGeometricModel) -> Option<&str> {
    match model {
        EdmdGeometricModel::CurveSet2d(set) => set.id.as_deref(),
        EdmdGeometricModel::ExternalModel { id, .. } => id.as_deref(),
    }
}

fn child_text(node: Node<'_, '_>, local_name: &str) -> Option<String> {
    node.children()
        .filter(Node::is_element)
        .find(|child| child.tag_name().name() == local_name)
        .and_then(trimmed_text)
}

fn trimmed_text(node: Node<'_, '_>) -> Option<String> {
    let text = node.text()?.trim();
    if text.is_empty() {
        None
    } else {
        Some(text.to_owned())
    }
}

fn parse_bool(raw: &str) -> Option<bool> {
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("true") || trimmed == "1" {
        Some(true)
    } else if trimmed.eq_ignore_ascii_case("false") || trimmed == "0" {
        Some(false)
    } else {
        None
    }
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
        if let Some(after) = bytes.strip_prefix(b"<!DOCTYPE") {
            let end = skip_doctype_end(after)?;
            bytes = after.get(end..)?;
            continue;
        }
        return Some(bytes);
    }
    None
}

fn skip_doctype_end(bytes: &[u8]) -> Option<usize> {
    let mut depth: usize = 0;
    for (idx, &byte) in bytes.iter().enumerate() {
        match byte {
            b'[' => depth = depth.checked_add(1)?,
            b']' => depth = depth.checked_sub(1)?,
            b'>' if depth == 0 => return idx.checked_add(1),
            _ => {}
        }
    }
    None
}

/// Matches `<EDMDDataSet` or `<prefix:EDMDDataSet` followed by a valid XML tag
/// name delimiter (`>`, `/`, or ASCII whitespace).
fn match_edmd_root_open(bytes: &[u8]) -> Option<&[u8]> {
    let rest = bytes.strip_prefix(b"<")?;
    let name_len = rest
        .iter()
        .position(|&byte| matches!(byte, b'>' | b'/' | b' ' | b'\t' | b'\r' | b'\n'))?;
    let tag_name = rest.get(..name_len)?;
    let local = match tag_name.iter().position(|&byte| byte == b':') {
        Some(colon) => {
            let prefix = tag_name.get(..colon)?;
            if !is_xml_ncname(prefix) {
                return None;
            }
            tag_name.get(colon.checked_add(1)?..)?
        }
        None => tag_name,
    };
    if local != ROOT_LOCAL_NAME.as_bytes() {
        return None;
    }
    rest.get(name_len..)
}

fn is_xml_ncname(bytes: &[u8]) -> bool {
    let Some((&first, tail)) = bytes.split_first() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == b'_') {
        return false;
    }
    tail.iter()
        .all(|&b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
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

fn contains_ascii_case_insensitive(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() {
        return true;
    }
    haystack
        .windows(needle.len())
        .any(|window| window.eq_ignore_ascii_case(needle))
}

#[cfg(test)]
mod tests {
    use super::{detect_prefix, LengthUnitSpec};
    use cadmpeg_ir::codec::Confidence;

    #[test]
    fn detects_idx_variants_and_rejects_foreign_xml() {
        assert_eq!(
            detect_prefix(
                b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<foundation:EDMDDataSet xmlns:foundation=\"http://www.prostep.org/EDMD/Foundation\">"
            ),
            Confidence::High
        );
        assert_eq!(
            detect_prefix(
                b"\xef\xbb\xbf<!-- comment --><EDMDDataSet xmlns=\"http://www.prostep.org/EDMD\">"
            ),
            Confidence::High
        );
        assert_eq!(
            detect_prefix(b"<EDMDDataSet><Header/></EDMDDataSet>"),
            Confidence::Medium
        );
        assert_eq!(
            detect_prefix(
                b"<?xml version=\"1.0\"?><Model_3dxml xmlns=\"http://www.3ds.com/xsd/3DXML\"/>"
            ),
            Confidence::No
        );
        assert_eq!(detect_prefix(b"<QIFDocument/>"), Confidence::No);
        assert_eq!(
            detect_prefix(b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>"),
            Confidence::No
        );
        assert_eq!(detect_prefix(b"<uos/>"), Confidence::No);
        assert_eq!(detect_prefix(b"<EDMDDataSetExtra/>"), Confidence::No);
        assert_eq!(detect_prefix(b"PK\x03\x04"), Confidence::No);
        assert_eq!(detect_prefix(b""), Confidence::No);
    }

    #[test]
    fn maps_idx_length_unit_tokens() {
        assert_eq!(LengthUnitSpec::from_token("UNIT_MM").unwrap().to_mm, 1.0);
        assert_eq!(LengthUnitSpec::from_token("UNIT_INCH").unwrap().to_mm, 25.4);
        assert_eq!(
            LengthUnitSpec::from_token("UNIT_MIL").unwrap().to_mm,
            0.0254
        );
        assert_eq!(LengthUnitSpec::from_token("UNIT_CM").unwrap().to_mm, 10.0);
        assert_eq!(LengthUnitSpec::from_token("UNIT_M").unwrap().to_mm, 1_000.0);
        assert_eq!(LengthUnitSpec::from_token("UNIT_UM").unwrap().to_mm, 0.001);
        assert_eq!(LengthUnitSpec::from_token("UNIT_UNKNOWN"), None);
    }
}
