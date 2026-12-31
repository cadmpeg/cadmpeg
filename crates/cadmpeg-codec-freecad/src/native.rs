// SPDX-License-Identifier: Apache-2.0
//! Versioned FCStd-native records.

pub(crate) mod element_map;
pub(crate) mod entry_read;
pub(crate) mod frame;
pub(crate) mod joint;
pub(crate) mod object_identity;

use cadmpeg_container::compression::inflate_exact_into;
use cadmpeg_container::MemberPath;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::scalar::FiniteVector;
use cadmpeg_ir::transform::Transform;
use frame::FiniteFrame;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::hash::sha256_hex;
use cadmpeg_ir::ids::IdentityKey;
use cadmpeg_ir::native::bytes::NativeBytes;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::num::NonZeroU64;

/// Geometric tolerances shared across the `FreeCAD` codec.
pub(crate) const POSITION_TOLERANCE_MM: f64 = 1.0e-5;
pub(crate) const COINCIDENT_MM: f64 = 1.0e-6;
pub(crate) const DIRECTION_TOLERANCE: f64 = 1.0e-6;
/// OCCT `Precision::Confusion()`.
pub(crate) const CONFUSION_MM: f64 = 1.0e-7;
pub(crate) const PERPENDICULAR_TOLERANCE: f64 = 1.0e-9;
pub(crate) const FULL_TURN_RAD: f64 = 1.0e-9;
/// Cap used when rejecting revolutions whose stored sweep exceeds a full turn.
pub(crate) const FULL_TURN_CAP_RAD: f64 = 1.0e-12;

pub(crate) fn keeps_native(ctx: &cadmpeg_core::decode::DecodeContext<'_>) -> bool {
    ctx.depth() != cadmpeg_core::decode::DecodeDepth::Geometry && ctx.wants_native("fcstd")
}

pub(crate) fn native_id(kind: &str, key: impl AsRef<str>) -> String {
    format!(
        "fcstd:native:{kind}#{}",
        IdentityKey::encode_segment(key.as_ref())
    )
}

pub(crate) fn native_child_id(kind: &str, parent: &str, child: &str) -> String {
    let parent_key = id_key(parent);
    format!(
        "fcstd:native:{kind}#{parent_key}:{}",
        IdentityKey::encode_segment(child)
    )
}

pub(crate) fn model_id(kind: &str, parent: &str, child: impl AsRef<str>) -> String {
    let child = child.as_ref();
    let child_key = if child.is_empty() {
        String::new()
    } else {
        IdentityKey::encode_segment(child).into_string()
    };
    format!("fcstd:model:{kind}#{}:{}", id_key(parent), child_key)
}

pub(crate) fn id_key(id: &str) -> &str {
    id.split_once('#').map_or(id, |(_, key)| key)
}

pub(crate) fn payload_of(id: &str, is_payload: impl Fn(&str) -> bool) -> Option<&str> {
    let mut key = id_key(id);
    loop {
        if is_payload(key) {
            return Some(key);
        }
        key = key.rsplit_once(':')?.0;
    }
}

/// An index in the attachment map-mode table.
///
/// The wire spelling is the decimal index as a JSON string, which is what
/// `App::PropertyEnumeration` carries in the source document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(try_from = "String")]
pub(crate) struct MapModeIndex(pub(crate) u8);

impl MapModeIndex {
    pub(crate) fn try_new(index: usize) -> Result<Self, String> {
        if index >= MAP_MODE_NAMES.len() {
            return Err(format!("map_mode index {index} is out of range"));
        }
        u8::try_from(index)
            .map(Self)
            .map_err(|_| format!("map_mode index {index} exceeds its storage range"))
    }
}

impl TryFrom<&str> for MapModeIndex {
    type Error = String;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        let index = value
            .parse::<usize>()
            .map_err(|_| format!("map_mode {value:?} is not an index"))?;
        Self::try_new(index)
    }
}

impl TryFrom<String> for MapModeIndex {
    type Error = String;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::try_from(value.as_str())
    }
}

impl std::fmt::Display for MapModeIndex {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(formatter)
    }
}

impl serde::Serialize for MapModeIndex {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

pub(crate) fn property<'a>(
    properties: &[&'a PropertyRecord],
    name: &str,
) -> Option<&'a PropertyRecord> {
    properties
        .iter()
        .copied()
        .find(|property| property.name == name)
}

pub(crate) fn sole_named_property<P: std::ops::Deref<Target = PropertyRecord>>(
    owner: &str,
    properties: impl IntoIterator<Item = P>,
    name: &str,
) -> Result<Option<P>, CodecError> {
    let mut matching = properties
        .into_iter()
        .filter(|property| property.name == name);
    let first = matching.next();
    if matching.next().is_some() {
        return Err(CodecError::malformed(format_args!(
            "{owner} property {name} occurs more than once"
        )));
    }
    Ok(first)
}

/// The number of the element of `kind` that a subelement path ends in:
/// `Pad.Face3` ends in face 3.
pub(crate) fn element_index(path: &str, kind: &str) -> Option<usize> {
    let digits = path.rsplit('.').next()?.strip_prefix(kind)?;
    digits
        .bytes()
        .all(|byte| byte.is_ascii_digit())
        .then(|| digits.parse().ok())?
}

pub(crate) const SUPPORT_NAMES: [&str; 2] = ["AttachmentSupport", "Support"];

pub(crate) struct ChosenSupport<'a> {
    pub(crate) property: &'a PropertyRecord,
    pub(crate) replaced: Option<&'a PropertyRecord>,
}

pub(crate) fn legacy_support<'a>(
    get: &impl Fn(&str) -> Option<&'a PropertyRecord>,
) -> Option<&'a PropertyRecord> {
    get(SUPPORT_NAMES[1]).filter(|property| {
        property.dynamic().is_none()
            && matches!(
                property.type_name.as_str(),
                "App::PropertyLinkSub" | "App::PropertyLinkSubList"
            )
    })
}

pub(crate) fn has_link(property: &PropertyRecord) -> bool {
    property
        .links()
        .iter()
        .any(|link| link.as_ref().is_some_and(|link| link.object().is_some()))
}

/// Whether the support names an object, or cannot be read and so may name one.
pub(crate) fn names_support(chosen: &ChosenSupport<'_>) -> bool {
    has_link(chosen.property) || matches!(chosen.property.body, PropertyBody::Unreadable(_))
}

/// The attachment support restored from `AttachmentSupport` and legacy
/// `Support`, matching `PropertyContainer::Restore` and
/// `AttachExtension::extensionHandleChangedPropertyName`:
/// properties apply in file order (`PropertyRecord.order`); a dynamic `Support`
/// is a user property and is ignored; a legacy `Support` of type
/// `PropertyLinkSub` or `PropertyLinkSubList` overwrites `AttachmentSupport`
/// only when it is non-empty.
pub(crate) fn support_property<'a>(
    get: impl Fn(&str) -> Option<&'a PropertyRecord>,
) -> Option<ChosenSupport<'a>> {
    let current = get(SUPPORT_NAMES[0]);
    let former = legacy_support(&get);
    match (current, former) {
        (Some(current), Some(former)) => {
            let former_non_empty = has_link(former);
            let former_wins = former_non_empty && former.order > current.order;
            let (chosen, other) = if former_wins {
                (former, current)
            } else {
                (current, former)
            };
            let differs = (former_wins || former_non_empty) && current.links() != former.links();
            Some(ChosenSupport {
                property: chosen,
                replaced: differs.then_some(other),
            })
        }
        (Some(property), None) | (None, Some(property)) => Some(ChosenSupport {
            property,
            replaced: None,
        }),
        (None, None) => None,
    }
}

pub(crate) fn body_membership_property<'a>(
    properties: &[&'a PropertyRecord],
) -> Option<&'a PropertyRecord> {
    match (property(properties, "Group"), property(properties, "Model")) {
        (Some(group), None) | (None, Some(group)) if group.type_name == "App::PropertyLinkList" => {
            Some(group)
        }
        _ => None,
    }
}

pub(crate) const MAP_MODE_NAMES: &[&str] = &[
    "Deactivated",
    "Translate",
    "ObjectXY",
    "ObjectXZ",
    "ObjectYZ",
    "FlatFace",
    "TangentPlane",
    "NormalToEdge",
    "FrenetNB",
    "FrenetTN",
    "FrenetTB",
    "Concentric",
    "SectionOfRevolution",
    "ThreePointsPlane",
    "ThreePointsNormal",
    "Folding",
    "ObjectX",
    "ObjectY",
    "ObjectZ",
    "AxisOfCurvature",
    "Directrix1",
    "Directrix2",
    "Asymptote1",
    "Asymptote2",
    "Tangent",
    "Normal",
    "Binormal",
    "TangentU",
    "TangentV",
    "TwoPointLine",
    "IntersectionLine",
    "ProximityLine",
    "ObjectOrigin",
    "Focus1",
    "Focus2",
    "OnEdge",
    "CenterOfCurvature",
    "CenterOfMass",
    "IntersectionPoint",
    "Vertex",
    "ProximityPoint1",
    "ProximityPoint2",
    "AxisOfInertia1",
    "AxisOfInertia2",
    "AxisOfInertia3",
    "InertialCS",
    "FaceNormal",
    "OZX",
    "OZY",
    "OXY",
    "OXZ",
    "OYZ",
    "OYX",
    "ParallelPlane",
    "MidPoint",
];

pub(crate) fn document_definition_id() -> Result<ProductDefinitionId, CodecError> {
    ProductDefinitionId::mint(crate::native::model_id(
        "product_definition",
        "document",
        "root",
    ))
    .map_err(CodecError::malformed)
}

#[cfg(test)]
mod tests {

    use super::native_id;
    use cadmpeg_core::serde_erase::json;

    #[test]
    fn string_table_admission_derives_and_checks_identity_from_index() {
        let mut wire = cadmpeg_core::json!({
            "id": native_id("string-table", "0"),
            "index": 0,
            "owner_property": null,
            "save_all": false,
            "threshold": 0,
            "declared_count": 0,
            "source_entry": null,
            "entries": []
        });
        let table = json::from_value::<super::StringTableRecord>(wire.clone()).unwrap();
        assert_eq!(table.index, 0);
        assert_eq!(table.id(), native_id("string-table", "0"));
        assert_eq!(json::to_value(&table).unwrap(), wire);

        wire["id"] = cadmpeg_core::json!("fcstd:native:string-table#not-the-index");
        let error = json::from_value::<super::StringTableRecord>(wire.clone()).unwrap_err();
        assert!(error.to_string().contains("string table id"));

        let mut ir = cadmpeg_ir::CadIr::empty();
        ir.native
            .namespace_any_mut(cadmpeg_ir::codec_id!("fcstd"))
            .set_arena(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                "string_tables",
                &[wire],
            )
            .unwrap();
        let roundtrip: cadmpeg_ir::CadIr = json::from_value(json::to_value(&ir).unwrap()).unwrap();
        let findings = crate::test_support::validate_native(&roundtrip);
        assert!(findings.iter().any(|finding| {
            finding.message.contains("string table id")
                && finding.check == cadmpeg_ir::report::check::Check::NativeLinks
        }));
    }
}

/// One support attachment and its distinct persisted frames.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(try_from = "AttachmentRecordWire")]
pub(crate) struct AttachmentRecord {
    /// Stable attachment identity.
    pub(crate) id: String,
    /// Attached application object.
    pub(crate) object: String,
    /// Ordered support objects and subelements.
    pub(crate) supports: Vec<Option<LinkTarget>>,
    /// Persisted attachment-map mode.
    pub(crate) map_mode: Option<MapModeIndex>,
    /// Persisted resolved object placement.
    placement: Option<FiniteFrame>,
    /// Persisted attachment-local offset.
    offset: Option<FiniteFrame>,
    /// `offset` placed in `placement`.
    effective_frame: Transform,
}

impl AttachmentRecord {
    pub(crate) fn try_new(
        id: String,
        object: String,
        supports: Vec<Option<LinkTarget>>,
        map_mode: Option<MapModeIndex>,
        placement: Option<FiniteFrame>,
        offset: Option<FiniteFrame>,
    ) -> Result<Self, String> {
        let effective_frame = match (placement, offset) {
            (Some(placement), Some(offset)) => placement
                .transform()
                .compose(offset.transform())
                .map_err(|error| format!("effective_frame: {error}"))?,
            (placement, offset) => placement
                .or(offset)
                .map_or_else(Transform::identity, FiniteFrame::transform),
        };
        Ok(Self {
            id,
            object,
            supports,
            map_mode,
            placement,
            offset,
            effective_frame,
        })
    }
    pub(crate) fn placement(&self) -> Option<FiniteFrame> {
        self.placement
    }
    pub(crate) fn offset(&self) -> Option<FiniteFrame> {
        self.offset
    }

    pub(crate) fn effective_frame(&self) -> [[f64; 4]; 4] {
        self.effective_frame.rows()
    }
}

#[derive(Deserialize)]
struct AttachmentRecordWire {
    id: String,
    object: String,
    supports: Vec<Option<LinkTarget>>,
    map_mode: Option<MapModeIndex>,
    placement: Option<[[f64; 4]; 4]>,
    offset: Option<[[f64; 4]; 4]>,
    effective_frame: [[f64; 4]; 4],
}

#[derive(Serialize)]
struct AttachmentRecordOut<'a> {
    id: &'a str,
    object: &'a str,
    supports: &'a [Option<LinkTarget>],
    map_mode: Option<MapModeIndex>,
    placement: Option<[[f64; 4]; 4]>,
    offset: Option<[[f64; 4]; 4]>,
    effective_frame: [[f64; 4]; 4],
}

impl Serialize for AttachmentRecord {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        AttachmentRecordOut {
            id: &self.id,
            object: &self.object,
            supports: &self.supports,
            map_mode: self.map_mode,
            placement: self.placement().map(FiniteFrame::rows),
            offset: self.offset().map(FiniteFrame::rows),
            effective_frame: self.effective_frame(),
        }
        .serialize(serializer)
    }
}

impl TryFrom<AttachmentRecordWire> for AttachmentRecord {
    type Error = String;

    fn try_from(wire: AttachmentRecordWire) -> Result<Self, Self::Error> {
        let record = Self::try_new(
            wire.id,
            wire.object,
            wire.supports,
            wire.map_mode,
            wire.placement
                .map(FiniteFrame::try_from)
                .transpose()
                .map_err(|error| format!("placement: {error}"))?,
            wire.offset
                .map(FiniteFrame::try_from)
                .transpose()
                .map_err(|error| format!("offset: {error}"))?,
        )?;
        if wire.effective_frame != record.effective_frame() {
            return Err(
                "attachment effective_frame disagrees with placement and offset".to_owned(),
            );
        }
        Ok(record)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ByteSpan {
    start: u64,
    end: u64,
}

impl ByteSpan {
    pub(crate) fn try_new(start: u64, end: u64) -> Result<Self, String> {
        if start >= end {
            return Err("byte span start must be less than end".to_owned());
        }
        Ok(Self { start, end })
    }
    pub(crate) fn start(self) -> u64 {
        self.start
    }
    pub(crate) fn end(self) -> u64 {
        self.end
    }
}

/// Exact XML text paired with its nonempty source interval.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "RetainedXmlWire")]
pub(crate) struct RetainedXml {
    text: String,
    span: ByteSpan,
}

impl RetainedXml {
    fn try_new(text: String, start: u64, end: u64) -> Result<Self, String> {
        let span = ByteSpan::try_new(start, end)?;
        if end - start != cadmpeg_core::decode::u64_from_index(text.len()) {
            return Err("raw_xml length disagrees with byte_start and byte_end".to_owned());
        }
        Ok(Self { text, span })
    }
    pub(crate) fn from_text(text: String, start: u64) -> Result<Self, String> {
        let end = start
            .checked_add(cadmpeg_core::decode::u64_from_index(text.len()))
            .ok_or("raw_xml byte_end overflow")?;
        Self::try_new(text, start, end)
    }
    pub(crate) fn from_source(text: &str, start: u64) -> Result<Self, CodecError> {
        Self::from_text(text.to_owned(), start).map_err(CodecError::Malformed)
    }
    pub(crate) fn text(&self) -> &str {
        &self.text
    }
    pub(crate) fn start(&self) -> u64 {
        self.span.start()
    }
    pub(crate) fn end(&self) -> u64 {
        self.span.end()
    }
}

#[derive(Deserialize)]
struct RetainedXmlWire {
    raw_xml: String,
    byte_start: u64,
    byte_end: u64,
}
impl TryFrom<RetainedXmlWire> for RetainedXml {
    type Error = String;
    fn try_from(wire: RetainedXmlWire) -> Result<Self, Self::Error> {
        Self::try_new(wire.raw_xml, wire.byte_start, wire.byte_end)
    }
}

#[derive(Serialize)]
struct RetainedXmlOut<'a> {
    raw_xml: &'a str,
    byte_start: u64,
    byte_end: u64,
}

impl Serialize for RetainedXml {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        RetainedXmlOut {
            raw_xml: &self.text,
            byte_start: self.span.start(),
            byte_end: self.span.end(),
        }
        .serialize(serializer)
    }
}

/// Document-level GUI state outside application-object view providers.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "GuiDocumentRecordWire")]
pub(crate) struct GuiDocumentRecord {
    /// Stable GUI document identity.
    pub(crate) id: String,
    /// Exact persisted GUI schema declaration when present.
    pub(crate) schema_version: Option<String>,
    /// Exact root attributes.
    pub(crate) attributes: BTreeMap<String, String>,
    /// Ordered camera, active-view, clipping, and other document state.
    pub(crate) states: Vec<GuiStateRecord>,
}

/// One ordered document-level GUI state element.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct GuiStateRecord {
    /// Stable state identity.
    pub(crate) id: String,
    /// Persisted XML element name.
    pub(crate) kind: String,
    /// Exact element attributes.
    pub(crate) attributes: BTreeMap<String, String>,
    /// Ordered descendant value elements.
    pub(crate) values: Vec<ValueRecord>,
    /// Referenced display assets.
    pub(crate) side_entries: Vec<String>,
    /// Retained XML and its byte span.
    #[serde(flatten)]
    pub(crate) xml: RetainedXml,
}

#[derive(Deserialize)]
struct GuiStateRecordWire {
    order: usize,
    #[serde(flatten)]
    state: GuiStateRecord,
}

#[derive(Deserialize)]
struct GuiDocumentRecordWire {
    id: String,
    schema_version: Option<String>,
    attributes: BTreeMap<String, String>,
    states: Vec<GuiStateRecordWire>,
}

#[derive(Serialize)]
struct GuiStateRecordOut<'a> {
    order: usize,
    #[serde(flatten)]
    state: &'a GuiStateRecord,
}

struct GuiStatesOut<'a>(&'a [GuiStateRecord]);

impl Serialize for GuiStatesOut<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(
            self.0
                .iter()
                .enumerate()
                .map(|(order, state)| GuiStateRecordOut { order, state }),
        )
    }
}

#[derive(Serialize)]
struct GuiDocumentRecordOut<'a> {
    id: &'a str,
    schema_version: Option<&'a str>,
    attributes: &'a BTreeMap<String, String>,
    states: GuiStatesOut<'a>,
}

impl Serialize for GuiDocumentRecord {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        GuiDocumentRecordOut {
            id: &self.id,
            schema_version: self.schema_version.as_deref(),
            attributes: &self.attributes,
            states: GuiStatesOut(&self.states),
        }
        .serialize(serializer)
    }
}
impl TryFrom<GuiDocumentRecordWire> for GuiDocumentRecord {
    type Error = String;
    fn try_from(wire: GuiDocumentRecordWire) -> Result<Self, Self::Error> {
        let states = wire
            .states
            .into_iter()
            .enumerate()
            .map(|(order, wire)| {
                if wire.order != order {
                    return Err("GUI state order disagrees with its states position".to_owned());
                }
                Ok(wire.state)
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            id: wire.id,
            schema_version: wire.schema_version,
            attributes: wire.attributes,
            states,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub(crate) enum AnnotationRuntimeType {
    Annotation,
    AnnotationLabel,
    DrawViewAnnotation,
    DrawViewAnnotationPython,
    DrawRichAnno,
    DrawRichAnnoPython,
    DrawViewDimension,
    DrawViewDimExtent,
    LandmarkDimension,
    DrawViewBalloon,
    DrawLeaderLine,
    DrawLeaderLinePython,
    DrawViewSymbol,
    DrawViewSymbolPython,
    DrawViewImage,
    DrawViewImagePython,
    DrawWeldSymbol,
    DrawWeldSymbolPython,
}

impl AnnotationRuntimeType {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Annotation => "App::Annotation",
            Self::AnnotationLabel => "App::AnnotationLabel",
            Self::DrawViewAnnotation => "TechDraw::DrawViewAnnotation",
            Self::DrawViewAnnotationPython => "TechDraw::DrawViewAnnotationPython",
            Self::DrawRichAnno => "TechDraw::DrawRichAnno",
            Self::DrawRichAnnoPython => "TechDraw::DrawRichAnnoPython",
            Self::DrawViewDimension => "TechDraw::DrawViewDimension",
            Self::DrawViewDimExtent => "TechDraw::DrawViewDimExtent",
            Self::LandmarkDimension => "TechDraw::LandmarkDimension",
            Self::DrawViewBalloon => "TechDraw::DrawViewBalloon",
            Self::DrawLeaderLine => "TechDraw::DrawLeaderLine",
            Self::DrawLeaderLinePython => "TechDraw::DrawLeaderLinePython",
            Self::DrawViewSymbol => "TechDraw::DrawViewSymbol",
            Self::DrawViewSymbolPython => "TechDraw::DrawViewSymbolPython",
            Self::DrawViewImage => "TechDraw::DrawViewImage",
            Self::DrawViewImagePython => "TechDraw::DrawViewImagePython",
            Self::DrawWeldSymbol => "TechDraw::DrawWeldSymbol",
            Self::DrawWeldSymbolPython => "TechDraw::DrawWeldSymbolPython",
        }
    }

    pub(crate) const fn is_dimension(self) -> bool {
        matches!(
            self,
            Self::DrawViewDimension | Self::DrawViewDimExtent | Self::LandmarkDimension
        )
    }

    pub(crate) fn from_label(label: &str) -> Option<Self> {
        match label {
            "App::Annotation" => Some(Self::Annotation),
            "App::AnnotationLabel" => Some(Self::AnnotationLabel),
            "TechDraw::DrawViewAnnotation" => Some(Self::DrawViewAnnotation),
            "TechDraw::DrawViewAnnotationPython" => Some(Self::DrawViewAnnotationPython),
            "TechDraw::DrawRichAnno" => Some(Self::DrawRichAnno),
            "TechDraw::DrawRichAnnoPython" => Some(Self::DrawRichAnnoPython),
            "TechDraw::DrawViewDimension" => Some(Self::DrawViewDimension),
            "TechDraw::DrawViewDimExtent" => Some(Self::DrawViewDimExtent),
            "TechDraw::LandmarkDimension" => Some(Self::LandmarkDimension),
            "TechDraw::DrawViewBalloon" => Some(Self::DrawViewBalloon),
            "TechDraw::DrawLeaderLine" => Some(Self::DrawLeaderLine),
            "TechDraw::DrawLeaderLinePython" => Some(Self::DrawLeaderLinePython),
            "TechDraw::DrawViewSymbol" => Some(Self::DrawViewSymbol),
            "TechDraw::DrawViewSymbolPython" => Some(Self::DrawViewSymbolPython),
            "TechDraw::DrawViewImage" => Some(Self::DrawViewImage),
            "TechDraw::DrawViewImagePython" => Some(Self::DrawViewImagePython),
            "TechDraw::DrawWeldSymbol" => Some(Self::DrawWeldSymbol),
            "TechDraw::DrawWeldSymbolPython" => Some(Self::DrawWeldSymbolPython),
            _ => None,
        }
    }
}

impl Serialize for AnnotationRuntimeType {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl TryFrom<String> for AnnotationRuntimeType {
    type Error = String;
    fn try_from(label: String) -> Result<Self, Self::Error> {
        Self::from_label(&label)
            .ok_or_else(|| format!("semantic annotation kind: unsupported runtime type {label}"))
    }
}

/// One semantic annotation object kept distinct from drawing presentation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SemanticAnnotationRecord {
    /// Stable semantic annotation identity.
    pub(crate) id: String,
    /// Owning application object.
    pub(crate) object: String,
    /// Persisted annotation runtime type.
    pub(crate) kind: AnnotationRuntimeType,
    /// Ordered user-visible text fragments.
    pub(crate) text: Vec<String>,
    /// Object and subelement references grouped by source property.
    pub(crate) references: BTreeMap<String, Vec<Option<LinkTarget>>>,
    /// Typed or exactly framed annotation properties grouped by source name.
    pub(crate) parameters: BTreeMap<String, String>,
    /// Referenced symbol, image, or other side entries.
    pub(crate) side_entries: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TechDrawPageKind {
    Page,
    Python,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TechDrawNonPageKind(String);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TechDrawKind {
    Page {
        runtime: TechDrawPageKind,
        views: Vec<String>,
        template: Option<String>,
    },
    Other(TechDrawNonPageKind),
}

impl TechDrawKind {
    pub(crate) fn try_new(
        kind: String,
        views: Vec<String>,
        template: Option<String>,
    ) -> Result<Self, String> {
        let runtime = match kind.as_str() {
            "TechDraw::DrawPage" => Some(TechDrawPageKind::Page),
            "TechDraw::DrawPagePython" => Some(TechDrawPageKind::Python),
            _ => None,
        };
        if let Some(runtime) = runtime {
            Ok(Self::Page {
                runtime,
                views,
                template,
            })
        } else if views.is_empty() && template.is_none() {
            Ok(Self::Other(TechDrawNonPageKind(kind)))
        } else {
            Err("non-page drawing record cannot carry views or a template".to_owned())
        }
    }

    pub(crate) fn as_str(&self) -> &str {
        match self {
            Self::Page {
                runtime: TechDrawPageKind::Page,
                ..
            } => "TechDraw::DrawPage",
            Self::Page {
                runtime: TechDrawPageKind::Python,
                ..
            } => "TechDraw::DrawPagePython",
            Self::Other(kind) => &kind.0,
        }
    }
}

/// One `TechDraw` page, template, view, dimension, or annotation record.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "DrawingRecordWire")]
pub(crate) struct DrawingRecord {
    /// Stable drawing-record identity.
    pub(crate) id: String,
    /// Owning application object.
    pub(crate) object: String,
    /// Persisted `TechDraw` runtime type.
    pub(crate) kind: TechDrawKind,
    /// Ordered source object and subelement references for a view or dimension.
    pub(crate) sources: Vec<Option<LinkTarget>>,
    /// All drawing relationships grouped by their persisted property name.
    pub(crate) relationships: BTreeMap<String, Vec<Option<LinkTarget>>>,
    /// Typed scalar/vector/string drawing fields retained by property name.
    pub(crate) parameters: BTreeMap<String, String>,
    /// Referenced template or drawing side entries.
    pub(crate) side_entries: Vec<String>,
}

#[derive(Deserialize)]
struct DrawingRecordWire {
    id: String,
    object: String,
    kind: String,
    views: Vec<String>,
    template: Option<String>,
    sources: Vec<Option<LinkTarget>>,
    relationships: BTreeMap<String, Vec<Option<LinkTarget>>>,
    parameters: BTreeMap<String, String>,
    side_entries: Vec<String>,
}

#[derive(Serialize)]
struct DrawingRecordOut<'a> {
    id: &'a str,
    object: &'a str,
    kind: &'a str,
    views: &'a [String],
    template: Option<&'a str>,
    sources: &'a [Option<LinkTarget>],
    relationships: &'a BTreeMap<String, Vec<Option<LinkTarget>>>,
    parameters: &'a BTreeMap<String, String>,
    side_entries: &'a [String],
}

impl Serialize for DrawingRecord {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let (views, template) = match &self.kind {
            TechDrawKind::Page {
                views, template, ..
            } => (views.as_slice(), template.as_deref()),
            TechDrawKind::Other(_) => (&[][..], None),
        };
        DrawingRecordOut {
            id: &self.id,
            object: &self.object,
            kind: self.kind.as_str(),
            views,
            template,
            sources: &self.sources,
            relationships: &self.relationships,
            parameters: &self.parameters,
            side_entries: &self.side_entries,
        }
        .serialize(serializer)
    }
}

impl TryFrom<DrawingRecordWire> for DrawingRecord {
    type Error = String;

    fn try_from(wire: DrawingRecordWire) -> Result<Self, Self::Error> {
        let kind = TechDrawKind::try_new(wire.kind, wire.views, wire.template)?;
        Ok(Self {
            id: wire.id,
            object: wire.object,
            kind,
            sources: wire.sources,
            relationships: wire.relationships,
            parameters: wire.parameters,
            side_entries: wire.side_entries,
        })
    }
}

/// One product container, prototype, or placed link occurrence.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(try_from = "ProductNodeRecordWire")]
pub(crate) struct ProductNodeRecord {
    /// Stable record identity.
    pub(crate) id: String,
    /// Owning application object.
    pub(crate) object: String,
    /// Structural family and family-specific payload.
    pub(crate) node: ProductNode,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ProductNode {
    Group(ContainerNode),
    Part(ContainerNode),
    LinkGroup {
        container: ContainerNode,
        element_objects: Vec<String>,
    },
    Occurrence(Box<LinkOccurrence>),
    Array(Box<LinkOccurrence>),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ContainerNode {
    pub(crate) members: Vec<String>,
    pub(crate) local_transform: Option<FiniteFrame>,
    pub(crate) placement_property: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LinkOccurrence {
    pub(crate) container: ContainerNode,
    pub(crate) prototype: Option<String>,
    pub(crate) external_document: Option<ExternalDocument>,
    pub(crate) array: LinkArray,
    pub(crate) link_transform: Option<bool>,
    pub(crate) linked_subelements: Vec<String>,
    pub(crate) claim_child: Option<bool>,
    pub(crate) copy_on_change: Option<CopyOnChange>,
    pub(crate) scale: Option<FiniteVector<3>>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LinkArray {
    count: Option<u64>,
    transforms: Vec<FiniteFrame>,
    scales: Vec<FiniteVector<3>>,
    visibility: Vec<bool>,
    objects: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LinkArrayCardinality {
    Scalar,
    Elements(NonZeroU64),
}

impl LinkArray {
    pub(crate) fn new(
        count: Option<u64>,
        transforms: Vec<FiniteFrame>,
        scales: Vec<FiniteVector<3>>,
        visibility: Vec<bool>,
        objects: Vec<String>,
    ) -> Self {
        Self {
            count,
            transforms,
            scales,
            visibility,
            objects,
        }
    }

    fn cardinality(&self) -> LinkArrayCardinality {
        let elements = self.count.unwrap_or(0);
        match NonZeroU64::new(elements) {
            None => LinkArrayCardinality::Scalar,
            Some(elements) => LinkArrayCardinality::Elements(elements),
        }
    }
}

/// The index of the selected enumeration entry that the value text `raw` stores.
pub(crate) fn stored_index(raw: &str) -> Option<i64> {
    raw.parse().ok()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CopyOnChangePolicy {
    raw: String,
    index: i64,
}

impl CopyOnChangePolicy {
    pub(crate) fn from_raw(raw: String) -> Result<Self, String> {
        let index = stored_index(&raw)
            .ok_or_else(|| "copy-on-change policy must be a signed integer".to_owned())?;
        Ok(Self { raw, index })
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.raw
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CopyOnChange {
    policy: CopyOnChangePolicy,
    pub(crate) source: Option<LinkTarget>,
    pub(crate) group: Option<LinkTarget>,
    touched: Option<bool>,
}

impl CopyOnChange {
    fn from_wire(
        policy: Option<String>,
        source: Option<LinkTarget>,
        group: Option<LinkTarget>,
        touched: Option<bool>,
    ) -> Result<Option<Self>, String> {
        let policy = policy.map(CopyOnChangePolicy::from_raw).transpose()?;
        Self::from_admitted(policy, source, group, touched)
    }

    pub(crate) fn from_admitted(
        policy: Option<CopyOnChangePolicy>,
        source: Option<LinkTarget>,
        group: Option<LinkTarget>,
        touched: Option<bool>,
    ) -> Result<Option<Self>, String> {
        match policy {
            Some(policy) => Ok(Some(Self {
                policy,
                source,
                group,
                touched,
            })),
            None if source.is_none() && group.is_none() && touched.is_none() => Ok(None),
            None => Err("copy_on_change payload requires copy_on_change policy".to_owned()),
        }
    }
}

impl ProductNodeRecord {
    pub(crate) fn kind(&self) -> &'static str {
        match self.node {
            ProductNode::Group(_) => "group",
            ProductNode::Part(_) => "part",
            ProductNode::LinkGroup { .. } => "link_group",
            ProductNode::Occurrence(_) => "occurrence",
            ProductNode::Array(_) => "array",
        }
    }

    fn container(&self) -> &ContainerNode {
        match &self.node {
            ProductNode::Group(node)
            | ProductNode::Part(node)
            | ProductNode::LinkGroup {
                container: node, ..
            } => node,
            ProductNode::Occurrence(node) | ProductNode::Array(node) => &node.container,
        }
    }

    pub(crate) fn members(&self) -> &[String] {
        &self.container().members
    }

    pub(crate) fn local_transform(&self) -> Option<FiniteFrame> {
        self.container().local_transform
    }

    pub(crate) fn placement_property(&self) -> Option<&str> {
        self.container().placement_property.as_deref()
    }

    pub(crate) fn occurrence(&self) -> Option<&LinkOccurrence> {
        match &self.node {
            ProductNode::Occurrence(node) | ProductNode::Array(node) => Some(node),
            _ => None,
        }
    }

    pub(crate) fn prototype(&self) -> Option<&str> {
        self.occurrence().and_then(|node| node.prototype.as_deref())
    }

    pub(crate) fn external_document(&self) -> Option<&ExternalDocument> {
        self.occurrence()
            .and_then(|node| node.external_document.as_ref())
    }

    pub(crate) fn element_count(&self) -> Option<u64> {
        self.occurrence().and_then(|node| node.array.count)
    }

    pub(crate) fn element_cardinality(&self) -> Option<LinkArrayCardinality> {
        self.occurrence().map(|node| node.array.cardinality())
    }

    pub(crate) fn link_transform(&self) -> Option<bool> {
        self.occurrence().and_then(|node| node.link_transform)
    }

    pub(crate) fn element_transforms(&self) -> &[FiniteFrame] {
        self.occurrence()
            .map_or(&[], |node| node.array.transforms.as_slice())
    }

    pub(crate) fn element_scales(&self) -> &[FiniteVector<3>] {
        self.occurrence()
            .map_or(&[], |node| node.array.scales.as_slice())
    }

    pub(crate) fn element_visibility(&self) -> &[bool] {
        self.occurrence()
            .map_or(&[], |node| node.array.visibility.as_slice())
    }

    pub(crate) fn linked_subelements(&self) -> &[String] {
        self.occurrence()
            .map_or(&[], |node| node.linked_subelements.as_slice())
    }

    pub(crate) fn claim_child(&self) -> Option<bool> {
        self.occurrence().and_then(|node| node.claim_child)
    }

    pub(crate) fn copy_on_change(&self) -> Option<&str> {
        self.occurrence()
            .and_then(|node| node.copy_on_change.as_ref())
            .map(|copy| copy.policy.as_str())
    }

    pub(crate) fn copy_on_change_source(&self) -> Option<&LinkTarget> {
        self.occurrence()
            .and_then(|node| node.copy_on_change.as_ref())
            .and_then(|copy| copy.source.as_ref())
    }

    pub(crate) fn copy_on_change_group(&self) -> Option<&LinkTarget> {
        self.occurrence()
            .and_then(|node| node.copy_on_change.as_ref())
            .and_then(|copy| copy.group.as_ref())
    }

    pub(crate) fn copy_on_change_touched(&self) -> Option<bool> {
        self.occurrence()
            .and_then(|node| node.copy_on_change.as_ref())
            .and_then(|copy| copy.touched)
    }

    pub(crate) fn scale(&self) -> Option<[f64; 3]> {
        self.occurrence()
            .and_then(|node| node.scale)
            .map(FiniteVector::get)
    }

    pub(crate) fn element_objects(&self) -> &[String] {
        match &self.node {
            ProductNode::LinkGroup {
                element_objects, ..
            } => element_objects,
            ProductNode::Occurrence(node) | ProductNode::Array(node) => &node.array.objects,
            ProductNode::Group(_) | ProductNode::Part(_) => &[],
        }
    }
}

#[derive(Deserialize)]
struct ProductNodeRecordWire {
    id: String,
    object: String,
    kind: String,
    members: Vec<String>,
    prototype: Option<String>,
    external_document: Option<String>,
    external_document_attribute: Option<String>,
    local_transform: Option<[[f64; 4]; 4]>,
    placement_property: Option<String>,
    element_count: Option<u64>,
    link_transform: Option<bool>,
    element_transforms: Vec<[[f64; 4]; 4]>,
    element_scales: Vec<[f64; 3]>,
    linked_subelements: Vec<String>,
    claim_child: Option<bool>,
    copy_on_change: Option<String>,
    copy_on_change_source: Option<LinkTarget>,
    copy_on_change_group: Option<LinkTarget>,
    copy_on_change_touched: Option<bool>,
    scale: Option<[f64; 3]>,
    element_visibility: Vec<bool>,
    element_objects: Vec<String>,
}

struct FrameRowsOut<'a>(&'a [FiniteFrame]);

impl Serialize for FrameRowsOut<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.iter().copied().map(FiniteFrame::rows))
    }
}

struct Vec3ValuesOut<'a>(&'a [FiniteVector<3>]);

impl Serialize for Vec3ValuesOut<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.iter().copied().map(FiniteVector::get))
    }
}

#[derive(Serialize)]
struct ProductNodeRecordOut<'a> {
    id: &'a str,
    object: &'a str,
    kind: &'static str,
    members: &'a [String],
    prototype: Option<&'a str>,
    external_document: Option<&'a str>,
    external_document_attribute: Option<&'static str>,
    local_transform: Option<[[f64; 4]; 4]>,
    placement_property: Option<&'a str>,
    element_count: Option<u64>,
    link_transform: Option<bool>,
    element_transforms: FrameRowsOut<'a>,
    element_scales: Vec3ValuesOut<'a>,
    linked_subelements: &'a [String],
    claim_child: Option<bool>,
    copy_on_change: Option<&'a str>,
    copy_on_change_source: Option<&'a LinkTarget>,
    copy_on_change_group: Option<&'a LinkTarget>,
    copy_on_change_touched: Option<bool>,
    scale: Option<[f64; 3]>,
    element_visibility: &'a [bool],
    element_objects: &'a [String],
}

impl Serialize for ProductNodeRecord {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        ProductNodeRecordOut {
            id: &self.id,
            object: &self.object,
            kind: self.kind(),
            members: self.members(),
            prototype: self.prototype(),
            external_document: self.external_document().map(ExternalDocument::as_str),
            external_document_attribute: self
                .external_document()
                .and_then(ExternalDocument::attribute),
            local_transform: self.local_transform().map(FiniteFrame::rows),
            placement_property: self.placement_property(),
            element_count: self.element_count(),
            link_transform: self.link_transform(),
            element_transforms: FrameRowsOut(self.element_transforms()),
            element_scales: Vec3ValuesOut(self.element_scales()),
            linked_subelements: self.linked_subelements(),
            claim_child: self.claim_child(),
            copy_on_change: self.copy_on_change(),
            copy_on_change_source: self.copy_on_change_source(),
            copy_on_change_group: self.copy_on_change_group(),
            copy_on_change_touched: self.copy_on_change_touched(),
            scale: self.scale(),
            element_visibility: self.element_visibility(),
            element_objects: self.element_objects(),
        }
        .serialize(serializer)
    }
}

impl ProductNodeRecordWire {
    fn has_occurrence_fields(&self) -> bool {
        self.prototype.is_some()
            || self.external_document.is_some()
            || self.external_document_attribute.is_some()
            || self.element_count.is_some()
            || self.link_transform.is_some()
            || !self.element_transforms.is_empty()
            || !self.element_scales.is_empty()
            || !self.element_visibility.is_empty()
            || !self.linked_subelements.is_empty()
            || self.claim_child.is_some()
            || self.copy_on_change.is_some()
            || self.copy_on_change_source.is_some()
            || self.copy_on_change_group.is_some()
            || self.copy_on_change_touched.is_some()
            || self.scale.is_some()
    }
}

impl TryFrom<ProductNodeRecordWire> for ProductNodeRecord {
    type Error = String;

    fn try_from(wire: ProductNodeRecordWire) -> Result<Self, Self::Error> {
        if !matches!(wire.kind.as_str(), "occurrence" | "array") && wire.has_occurrence_fields() {
            return Err("container product node carries occurrence-only link fields".to_owned());
        }
        if matches!(wire.kind.as_str(), "group" | "part") && !wire.element_objects.is_empty() {
            return Err("non-link container product node carries element_objects".to_owned());
        }
        let container = ContainerNode {
            members: wire.members,
            local_transform: wire
                .local_transform
                .map(FiniteFrame::try_from)
                .transpose()
                .map_err(|error| format!("local_transform: {error}"))?,
            placement_property: wire.placement_property,
        };
        let node = match wire.kind.as_str() {
            "group" => ProductNode::Group(container),
            "part" => ProductNode::Part(container),
            "link_group" => ProductNode::LinkGroup {
                container,
                element_objects: wire.element_objects,
            },
            "occurrence" | "array" => {
                let link = Box::new(LinkOccurrence {
                    container,
                    prototype: wire.prototype,
                    external_document: ExternalDocument::from_wire(
                        wire.external_document,
                        wire.external_document_attribute.as_deref(),
                    )?,
                    array: LinkArray::new(
                        wire.element_count,
                        wire.element_transforms
                            .into_iter()
                            .map(FiniteFrame::try_from)
                            .collect::<Result<Vec<_>, _>>()
                            .map_err(|error| format!("element_transforms: {error}"))?,
                        wire.element_scales
                            .into_iter()
                            .map(|values| {
                                FiniteVector::new(values)
                                    .ok_or("scale vector components must be finite")
                            })
                            .collect::<Result<Vec<_>, _>>()
                            .map_err(|error| format!("element_scales: {error}"))?,
                        wire.element_visibility,
                        wire.element_objects,
                    ),
                    link_transform: wire.link_transform,
                    linked_subelements: wire.linked_subelements,
                    claim_child: wire.claim_child,
                    copy_on_change: CopyOnChange::from_wire(
                        wire.copy_on_change,
                        wire.copy_on_change_source,
                        wire.copy_on_change_group,
                        wire.copy_on_change_touched,
                    )?,
                    scale: wire
                        .scale
                        .map(|values| {
                            FiniteVector::new(values)
                                .ok_or("scale vector components must be finite")
                        })
                        .transpose()
                        .map_err(|error| format!("scale: {error}"))?,
                });
                if wire.kind == "array" {
                    ProductNode::Array(link)
                } else {
                    ProductNode::Occurrence(link)
                }
            }
            _ => return Err("unknown product node kind".to_owned()),
        };
        Ok(Self {
            id: wire.id,
            object: wire.object,
            node,
        })
    }
}

/// One persisted GUI view provider linked to an application object when available.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct GuiViewProviderRecord {
    /// Stable native identity.
    pub(crate) id: String,
    /// Application object identity, or `None` for a GUI-only provider.
    pub(crate) object: Option<NonBlankString>,
    /// Persisted provider name.
    pub(crate) name: String,
    /// Persisted tree-expansion state.
    pub(crate) expanded: Option<bool>,
    /// Source order in `ViewProviderData`.
    pub(crate) order: usize,
    /// Exact provider XML.
    pub(crate) raw_xml: String,
}

/// One persisted property owned by a GUI view provider.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct GuiPropertyRecord {
    /// Stable native identity.
    pub(crate) id: String,
    /// Owning view-provider identity.
    pub(crate) owner: String,
    /// Persisted property name.
    pub(crate) name: String,
    /// Runtime property type.
    pub(crate) type_name: String,
    /// Native status bits.
    pub(crate) status: Option<u64>,
    /// Source order within the provider.
    pub(crate) order: usize,
    /// Ordered value elements.
    pub(crate) values: Vec<ValueRecord>,
    /// Referenced archive entries.
    pub(crate) side_entries: Vec<String>,
    /// Retained XML and its byte span.
    #[serde(flatten)]
    pub(crate) xml: RetainedXml,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ArchiveSpanRole {
    LocalSignature(String),
    LocalFields(String),
    LocalName(String),
    LocalExtra(String),
    CompressedPayload(String),
    DataDescriptor(String),
    EntryArchivePadding(String),
    CentralSignature(String),
    CentralFields(String),
    CentralName(String),
    CentralExtra(String),
    CentralComment(String),
    Zip64EndRecord,
    Zip64EndLocator,
    EndRecord,
    ArchivePadding,
}

impl From<&cadmpeg_container::ZipSpanRole> for ArchiveSpanRole {
    fn from(role: &cadmpeg_container::ZipSpanRole) -> Self {
        use cadmpeg_container::ZipSpanRole;
        match role {
            ZipSpanRole::LocalSignature(entry) => Self::LocalSignature(entry.clone()),
            ZipSpanRole::LocalFields(entry) => Self::LocalFields(entry.clone()),
            ZipSpanRole::LocalName(entry) => Self::LocalName(entry.clone()),
            ZipSpanRole::LocalExtra(entry) => Self::LocalExtra(entry.clone()),
            ZipSpanRole::CompressedPayload(entry) => Self::CompressedPayload(entry.clone()),
            ZipSpanRole::DataDescriptor(entry) => Self::DataDescriptor(entry.clone()),
            ZipSpanRole::CentralSignature(entry) => Self::CentralSignature(entry.clone()),
            ZipSpanRole::CentralFields(entry) => Self::CentralFields(entry.clone()),
            ZipSpanRole::CentralName(entry) => Self::CentralName(entry.clone()),
            ZipSpanRole::CentralExtra(entry) => Self::CentralExtra(entry.clone()),
            ZipSpanRole::CentralComment(entry) => Self::CentralComment(entry.clone()),
            ZipSpanRole::Padding { entry: Some(entry) } => Self::EntryArchivePadding(entry.clone()),
            ZipSpanRole::Padding { entry: None } => Self::ArchivePadding,
            ZipSpanRole::Zip64EndRecord => Self::Zip64EndRecord,
            ZipSpanRole::Zip64EndLocator => Self::Zip64EndLocator,
            ZipSpanRole::EndRecord => Self::EndRecord,
        }
    }
}

impl ArchiveSpanRole {
    pub(crate) fn as_str(&self) -> &'static str {
        match self {
            Self::LocalSignature(_) => "local-signature",
            Self::LocalFields(_) => "local-fields",
            Self::LocalName(_) => "local-name",
            Self::LocalExtra(_) => "local-extra",
            Self::CompressedPayload(_) => "compressed-payload",
            Self::DataDescriptor(_) => "data-descriptor",
            Self::EntryArchivePadding(_) | Self::ArchivePadding => "archive-padding",
            Self::CentralSignature(_) => "central-signature",
            Self::CentralFields(_) => "central-fields",
            Self::CentralName(_) => "central-name",
            Self::CentralExtra(_) => "central-extra",
            Self::CentralComment(_) => "central-comment",
            Self::Zip64EndRecord => "zip64-end-record",
            Self::Zip64EndLocator => "zip64-end-locator",
            Self::EndRecord => "end-record",
        }
    }

    fn entry(&self) -> Option<&str> {
        match self {
            Self::LocalSignature(entry)
            | Self::LocalFields(entry)
            | Self::LocalName(entry)
            | Self::LocalExtra(entry)
            | Self::CompressedPayload(entry)
            | Self::DataDescriptor(entry)
            | Self::EntryArchivePadding(entry)
            | Self::CentralSignature(entry)
            | Self::CentralFields(entry)
            | Self::CentralName(entry)
            | Self::CentralExtra(entry)
            | Self::CentralComment(entry) => Some(entry),
            Self::Zip64EndRecord
            | Self::Zip64EndLocator
            | Self::EndRecord
            | Self::ArchivePadding => None,
        }
    }

    fn from_label(label: &str, entry: Option<String>) -> Result<Self, String> {
        let named = |entry: Option<String>, ctor: fn(String) -> Self| {
            entry
                .map(ctor)
                .ok_or_else(|| format!("archive span role {label} requires an owning entry"))
        };
        let unit = |entry: Option<String>, role: Self| {
            if entry.is_some() {
                Err(format!(
                    "archive span role {label} cannot carry an owning entry"
                ))
            } else {
                Ok(role)
            }
        };
        match label {
            "local-signature" => named(entry, Self::LocalSignature),
            "local-fields" => named(entry, Self::LocalFields),
            "local-name" => named(entry, Self::LocalName),
            "local-extra" => named(entry, Self::LocalExtra),
            "compressed-payload" => named(entry, Self::CompressedPayload),
            "data-descriptor" => named(entry, Self::DataDescriptor),
            "archive-padding" => match entry {
                Some(entry) => Ok(Self::EntryArchivePadding(entry)),
                None => Ok(Self::ArchivePadding),
            },
            "central-signature" => named(entry, Self::CentralSignature),
            "central-fields" => named(entry, Self::CentralFields),
            "central-name" => named(entry, Self::CentralName),
            "central-extra" => named(entry, Self::CentralExtra),
            "central-comment" => named(entry, Self::CentralComment),
            "zip64-end-record" => unit(entry, Self::Zip64EndRecord),
            "zip64-end-locator" => unit(entry, Self::Zip64EndLocator),
            "end-record" => unit(entry, Self::EndRecord),
            _ => Err(format!("unknown archive span role {label}")),
        }
    }
}

/// One physical archive span.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "ArchiveSpanWire")]
pub(crate) struct ArchiveSpan {
    /// Stable span identity.
    pub(crate) id: String,
    /// Nonempty byte interval.
    pub(crate) span: ByteSpan,
    /// Structural role.
    pub(crate) role: ArchiveSpanRole,
}

#[derive(Deserialize)]
struct ArchiveSpanWire {
    id: String,
    start: u64,
    end: u64,
    role: String,
    entry: Option<String>,
}

#[derive(Serialize)]
struct ArchiveSpanOut<'a> {
    id: &'a str,
    start: u64,
    end: u64,
    role: &'static str,
    entry: Option<&'a str>,
}

impl Serialize for ArchiveSpan {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        ArchiveSpanOut {
            id: &self.id,
            start: self.span.start(),
            end: self.span.end(),
            role: self.role.as_str(),
            entry: self.role.entry(),
        }
        .serialize(serializer)
    }
}

impl TryFrom<ArchiveSpanWire> for ArchiveSpan {
    type Error = String;

    fn try_from(wire: ArchiveSpanWire) -> Result<Self, Self::Error> {
        Ok(Self {
            id: wire.id,
            span: ByteSpan::try_new(wire.start, wire.end)?,
            role: ArchiveSpanRole::from_label(&wire.role, wire.entry)?,
        })
    }
}

/// Structural document-kind classification from declared object domains.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum DocumentKind {
    /// At least one `Assembly::` object.
    Assembly,
    /// At least one `TechDraw::` object and no assembly objects.
    Drawing,
    /// At least one `PartDesign::` object and no assembly or drawing objects.
    PartDesign,
    /// At least one `Part::` object and no assembly, drawing, or part-design objects.
    Part,
    /// No declared application objects.
    Empty,
    /// Declared objects with none of the classified domains.
    ApplicationDocument,
}

impl DocumentKind {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Assembly => "assembly",
            Self::Drawing => "drawing",
            Self::PartDesign => "part-design",
            Self::Part => "part",
            Self::Empty => "empty",
            Self::ApplicationDocument => "application-document",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FileVersion {
    spelling: String,
    value: Option<usize>,
}
impl From<String> for FileVersion {
    fn from(spelling: String) -> Self {
        let value = spelling.parse().ok();
        Self { spelling, value }
    }
}
impl FileVersion {
    pub(crate) fn value(&self) -> Option<usize> {
        self.value
    }
    pub(crate) fn as_str(&self) -> &str {
        &self.spelling
    }
}

/// Metadata read from the persistence document.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "DocumentFactsWire")]
pub(crate) struct DocumentFacts {
    /// Stable document-record identity.
    pub(crate) id: String,
    /// Persistence file version.
    pub(crate) file_version: FileVersion,
    /// Producing application version, when carried.
    pub(crate) program_version: Option<String>,
    /// XML document element name.
    pub(crate) root_name: String,
    /// Number of declared application objects.
    pub(crate) object_count: usize,
    /// Application domains present in object declarations.
    pub(crate) domains: Vec<String>,
}

impl DocumentFacts {
    pub(crate) fn document_kind(&self) -> DocumentKind {
        if self.domains.iter().any(|domain| domain == "Assembly") {
            DocumentKind::Assembly
        } else if self.domains.iter().any(|domain| domain == "TechDraw") {
            DocumentKind::Drawing
        } else if self.domains.iter().any(|domain| domain == "PartDesign") {
            DocumentKind::PartDesign
        } else if self.domains.iter().any(|domain| domain == "Part") {
            DocumentKind::Part
        } else if self.object_count == 0 {
            DocumentKind::Empty
        } else {
            DocumentKind::ApplicationDocument
        }
    }
}

#[derive(Deserialize)]
struct DocumentFactsWire {
    id: String,
    file_version: String,
    program_version: Option<String>,
    root_name: String,
    object_count: usize,
    domains: Vec<String>,
    document_kind: DocumentKind,
}

#[derive(Serialize)]
struct DocumentFactsOut<'a> {
    id: &'a str,
    file_version: &'a str,
    program_version: Option<&'a str>,
    root_name: &'a str,
    object_count: usize,
    domains: &'a [String],
    document_kind: DocumentKind,
}

impl Serialize for DocumentFacts {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        DocumentFactsOut {
            id: &self.id,
            file_version: self.file_version.as_str(),
            program_version: self.program_version.as_deref(),
            root_name: &self.root_name,
            object_count: self.object_count,
            domains: &self.domains,
            document_kind: self.document_kind(),
        }
        .serialize(serializer)
    }
}
impl TryFrom<DocumentFactsWire> for DocumentFacts {
    type Error = String;
    fn try_from(wire: DocumentFactsWire) -> Result<Self, Self::Error> {
        let value = Self {
            id: wire.id,
            file_version: wire.file_version.into(),
            program_version: wire.program_version,
            root_name: wire.root_name,
            object_count: wire.object_count,
            domains: wire.domains,
        };
        if wire.document_kind != value.document_kind() {
            return Err("document_kind disagrees with domains and object_count".to_owned());
        }
        Ok(value)
    }
}

/// One declared application object and its persistence state.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "ObjectRecordWire")]
pub(crate) struct ObjectRecord {
    /// Checked identity and its persisted source name.
    pub(crate) identity: object_identity::ObjectIdentity,
    /// Runtime type name.
    pub(crate) type_name: String,
    /// Persisted numeric identity, when present.
    pub(crate) persistent_id: Option<i64>,
    /// Optional custom view-provider type.
    pub(crate) view_type: Option<String>,
    /// Declaration attributes not projected into dedicated fields.
    pub(crate) attributes: BTreeMap<String, String>,
    /// Ordered dependency identities.
    pub(crate) dependencies: Vec<String>,
    /// Positive partial-load capability from the dependency record.
    pub(crate) dependency_allow_partial: Option<std::num::NonZeroU64>,
    /// Source-order index.
    pub(crate) order: usize,
    /// Exact object-data XML and its source span, when present.
    pub(crate) data: Option<RetainedXml>,
}

impl ObjectRecord {
    pub(crate) fn id(&self) -> &String {
        self.identity.id()
    }

    pub(crate) fn name(&self) -> &String {
        self.identity.name()
    }

    /// Whether `Touched` is a nonzero integer. Schema 2 has no restored
    /// `Touched` state, so callers gate on the document vocabulary.
    pub(crate) fn is_touched(&self) -> bool {
        self.attributes
            .get("Touched")
            .and_then(|value| parse_int_flag(value))
            == Some(true)
    }
}

#[derive(Deserialize)]
struct ObjectRecordWire {
    id: String,
    name: String,
    type_name: String,
    persistent_id: Option<i64>,
    view_type: Option<String>,
    attributes: BTreeMap<String, String>,
    dependencies: Vec<String>,
    dependency_allow_partial: Option<i128>,
    order: usize,
    raw_xml: Option<String>,
    byte_start: Option<u64>,
    byte_end: Option<u64>,
}

#[derive(Serialize)]
struct ObjectRecordOut<'a> {
    id: &'a str,
    name: &'a str,
    type_name: &'a str,
    persistent_id: Option<i64>,
    view_type: Option<&'a str>,
    attributes: &'a BTreeMap<String, String>,
    dependencies: &'a [String],
    dependency_allow_partial: Option<i128>,
    order: usize,
    raw_xml: Option<&'a str>,
    byte_start: Option<u64>,
    byte_end: Option<u64>,
}

impl Serialize for ObjectRecord {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let (raw_xml, byte_start, byte_end) = match &self.data {
            Some(data) => (Some(data.text()), Some(data.start()), Some(data.end())),
            None => (None, None, None),
        };
        ObjectRecordOut {
            id: self.id(),
            name: self.name(),
            type_name: &self.type_name,
            persistent_id: self.persistent_id,
            view_type: self.view_type.as_deref(),
            attributes: &self.attributes,
            dependencies: &self.dependencies,
            dependency_allow_partial: self
                .dependency_allow_partial
                .map(|value| i128::from(value.get())),
            order: self.order,
            raw_xml,
            byte_start,
            byte_end,
        }
        .serialize(serializer)
    }
}

impl TryFrom<ObjectRecordWire> for ObjectRecord {
    type Error = String;

    fn try_from(wire: ObjectRecordWire) -> Result<Self, Self::Error> {
        let data = match (wire.raw_xml, wire.byte_start, wire.byte_end) {
            (Some(raw_xml), Some(byte_start), Some(byte_end)) => {
                Some(RetainedXml::try_new(raw_xml, byte_start, byte_end)?)
            }
            (None, None, None) => None,
            _ => {
                return Err(
                    "object data raw_xml, byte_start, and byte_end must be set together".to_owned(),
                );
            }
        };
        Ok(Self {
            identity: object_identity::ObjectIdentity::try_new(wire.id, wire.name)?,
            type_name: wire.type_name,
            persistent_id: wire.persistent_id,
            view_type: wire.view_type,
            attributes: wire.attributes,
            dependencies: wire.dependencies,
            dependency_allow_partial: wire
                .dependency_allow_partial
                .map(|value| {
                    u64::try_from(value)
                        .ok()
                        .and_then(std::num::NonZeroU64::new)
                        .ok_or_else(|| "dependency_allow_partial must be positive".to_owned())
                })
                .transpose()?,
            order: wire.order,
            data,
        })
    }
}

/// One dynamic object extension.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ExtensionRecord {
    /// Stable extension identity.
    pub(crate) id: String,
    /// Owning object identity.
    pub(crate) owner: String,
    /// Persisted extension name.
    pub(crate) name: String,
    /// Runtime extension type.
    pub(crate) type_name: String,
    /// Source-order index.
    pub(crate) order: usize,
    /// Exact extension XML.
    pub(crate) raw_xml: String,
}

/// Dynamic-property persistence metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DynamicPropertyMeta {
    /// Display group.
    pub(crate) group: String,
    /// Documentation string.
    pub(crate) documentation: Option<String>,
    /// Native attribute flags.
    pub(crate) attributes: Option<i64>,
    /// Read-only state.
    pub(crate) read_only: Option<bool>,
    /// Hidden state.
    pub(crate) hidden: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ExternalDocument {
    File(NonBlankString),
    Name(NonBlankString),
}

impl ExternalDocument {
    pub(crate) fn as_str(&self) -> &str {
        match self {
            Self::File(value) | Self::Name(value) => value.as_str(),
        }
    }

    pub(crate) fn attribute(&self) -> Option<&'static str> {
        match self {
            Self::File(_) => Some("file"),
            Self::Name(_) => None,
        }
    }

    fn from_wire(
        document: Option<String>,
        attribute: Option<&str>,
    ) -> Result<Option<Self>, String> {
        match (document, attribute) {
            (None, None | Some("file")) => Ok(None),
            (Some(path), Some("file")) => NonBlankString::new(path)
                .map(Self::File)
                .map(Some)
                .ok_or_else(|| "external document file path must not be empty".to_owned()),
            (Some(name), None) => NonBlankString::new(name)
                .map(Self::Name)
                .map(Some)
                .ok_or_else(|| "external document name must not be empty".to_owned()),
            (_, Some(attribute)) => Err(format!(
                "external document attribute must be \"file\", not {attribute}"
            )),
        }
    }
}

/// One `XLink`, `PropertyLink`, or `PropertyLinkSub` target.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "LinkTargetWire")]
pub(crate) struct LinkTarget {
    /// External document, when the target is not local.
    document: Option<ExternalDocument>,
    /// Target object identity. Empty source names are absent.
    object: Option<NonBlankString>,
    /// Ordered subelement selectors.
    subelements: Vec<String>,
}

impl LinkTarget {
    pub(crate) fn optional_from_wire(wire: LinkTargetWire) -> Result<Option<Self>, String> {
        let document =
            ExternalDocument::from_wire(wire.document, wire.document_attribute.as_deref())?;
        let object = wire.object.and_then(NonBlankString::new);
        if document.is_none() && object.is_none() && wire.subelements.is_empty() {
            return Ok(None);
        }
        Self::try_new(document, object, wire.subelements).map(Some)
    }

    fn try_new(
        document: Option<ExternalDocument>,
        object: Option<NonBlankString>,
        subelements: Vec<String>,
    ) -> Result<Self, String> {
        if document.is_none() && object.is_none() && subelements.is_empty() {
            return Err("link target requires document, object, or subelements".to_owned());
        }
        Ok(Self {
            document,
            object,
            subelements,
        })
    }

    pub(crate) fn document(&self) -> Option<&ExternalDocument> {
        self.document.as_ref()
    }

    pub(crate) fn subelements(&self) -> &[String] {
        &self.subelements
    }

    pub(crate) fn set_object(&mut self, object: NonBlankString) {
        self.object = Some(object);
    }

    pub(crate) fn document_name(&self) -> Option<&str> {
        self.document.as_ref().map(ExternalDocument::as_str)
    }

    pub(crate) fn document_attribute(&self) -> Option<&'static str> {
        self.document.as_ref().and_then(ExternalDocument::attribute)
    }

    pub(crate) fn object(&self) -> Option<&str> {
        self.object.as_ref().map(NonBlankString::as_str)
    }
}

/// The persisted link target fields.
#[derive(Deserialize)]
pub(crate) struct LinkTargetWire {
    pub(crate) document: Option<String>,
    pub(crate) document_attribute: Option<String>,
    pub(crate) object: Option<String>,
    pub(crate) subelements: Vec<String>,
}

#[derive(Serialize)]
struct LinkTargetOut<'a> {
    document: Option<&'a str>,
    document_attribute: Option<&'static str>,
    object: Option<&'a str>,
    subelements: &'a [String],
}

impl Serialize for LinkTarget {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        LinkTargetOut {
            document: self.document_name(),
            document_attribute: self.document_attribute(),
            object: Some(self.object().unwrap_or("")),
            subelements: &self.subelements,
        }
        .serialize(serializer)
    }
}

impl TryFrom<LinkTargetWire> for LinkTarget {
    type Error = String;

    fn try_from(wire: LinkTargetWire) -> Result<Self, Self::Error> {
        let document =
            ExternalDocument::from_wire(wire.document, wire.document_attribute.as_deref())?;
        let object = wire.object.and_then(NonBlankString::new);
        Self::try_new(document, object, wire.subelements)
    }
}

/// One property value element retained in source order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ValueRecord {
    /// Value element tag.
    pub(crate) tag: String,
    /// Ordered position among value elements.
    pub(crate) order: usize,
    /// Value attributes.
    pub(crate) attributes: BTreeMap<String, String>,
    /// Direct text content.
    pub(crate) text: Option<String>,
    /// Exact value-element XML.
    pub(crate) raw_xml: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PropertyBody {
    Unreadable(String),
    Transient,
    Persisted {
        values: Vec<ValueRecord>,
        links: Vec<Option<LinkTarget>>,
        side_entries: Vec<String>,
        dynamic: Option<DynamicPropertyMeta>,
    },
}

/// One persisted property.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "PropertyRecordWire")]
pub(crate) struct PropertyRecord {
    /// Stable native identity.
    pub(crate) id: String,
    /// Owning native object or document identity.
    pub(crate) owner: String,
    /// Persisted property name.
    pub(crate) name: String,
    /// Runtime property type.
    pub(crate) type_name: String,
    /// Broad persistence value family selected by the property type.
    pub(crate) family: PropertyFamily,
    /// Native status bits.
    pub(crate) status: Option<u64>,
    /// Transient declaration or persisted payload.
    pub(crate) body: PropertyBody,
    /// Source-order index within the owner.
    pub(crate) order: usize,
    /// Retained XML and its byte span.
    pub(crate) xml: RetainedXml,
}

/// In-flight byte budget shared by parallel archive inflation and shape decoding.
pub(crate) const WAVE_BYTES: usize = 128 * 1024 * 1024;

pub(crate) fn properties_by_owner<'a>(
    properties: impl IntoIterator<Item = &'a PropertyRecord>,
) -> HashMap<&'a str, Vec<&'a PropertyRecord>> {
    let mut owned = HashMap::<_, Vec<_>>::new();
    for property in properties {
        owned
            .entry(property.owner.as_str())
            .or_default()
            .push(property);
    }
    owned
}

/// The property `name` whose stored value has a reading.
pub(crate) fn stored_property<'a>(
    properties: &[&'a PropertyRecord],
    name: &str,
) -> Option<&'a PropertyRecord> {
    property(properties, name)
        .filter(|property| matches!(property.body, PropertyBody::Persisted { .. }))
}

pub(crate) fn unique_child_element<'a, 'input>(
    parent: roxmltree::Node<'a, 'input>,
    tag: &str,
    duplicate_error: impl std::fmt::Display,
) -> Result<Option<roxmltree::Node<'a, 'input>>, CodecError> {
    let mut children = parent.children().filter(|node| node.has_tag_name(tag));
    let first = children.next();
    if children.next().is_some() {
        Err(CodecError::malformed(duplicate_error))
    } else {
        Ok(first)
    }
}

pub(crate) fn malformed(message: impl Into<String>) -> CodecError {
    CodecError::Malformed(message.into())
}

/// `App::PropertyBool::Restore` (`src/App/PropertyStandard.cpp`): only
/// exact `"true"` is true. Other boolean-like tokens (`"false"`, `"0"`, `"1"`,
/// case variants) read false; non-boolean text yields `None`.
pub(crate) fn property_bool_word(value: &str) -> Option<bool> {
    if value == "true" {
        Some(true)
    } else if value.eq_ignore_ascii_case("true")
        || value.eq_ignore_ascii_case("false")
        || value == "0"
        || value == "1"
    {
        Some(false)
    } else {
        None
    }
}

/// An integer flag attribute (`Construction`, `new`, `IsDriving`):
/// any integer other than zero is true.
pub(crate) fn parse_int_flag(value: &str) -> Option<bool> {
    value.parse::<i64>().ok().map(|flag| flag != 0)
}

/// Whether a sketch geometry XML node is marked as construction geometry,
/// from a `<Construction value="..."/>` element or `geometryModeFlags`.
pub(crate) fn is_construction_geometry(node: roxmltree::Node<'_, '_>) -> bool {
    let mut stated = node
        .descendants()
        .filter(|child| child.has_tag_name("Construction"))
        .peekable();
    if stated.peek().is_some() {
        return stated.any(|child| child.attribute("value").and_then(parse_int_flag) == Some(true));
    }
    node.descendants().any(|child| {
        child.has_tag_name("GeoExtension")
            && child.attribute("type") == Some("Sketcher::SketchGeometryExtension")
            && child
                .attribute("geometryModeFlags")
                .is_some_and(|flags| flags.chars().rev().nth(1) == Some('1'))
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum FloatFault {
    Invalid,
    NonFinite,
}

pub(crate) fn parse_finite_checked(text: &str) -> Result<f64, FloatFault> {
    match text.parse::<f64>() {
        Ok(value) if value.is_finite() => Ok(value),
        Ok(_) => Err(FloatFault::NonFinite),
        Err(_) => Err(FloatFault::Invalid),
    }
}

pub(crate) fn parse_finite(text: &str) -> Option<f64> {
    parse_finite_checked(text).ok()
}

pub(crate) fn freecad_program_version(value: &str) -> Option<(u64, u64)> {
    value
        .split(|character: char| !character.is_ascii_digit() && character != '.')
        .filter(|part| part.contains('.'))
        .find_map(|part| {
            let mut components = part.split('.');
            Some((
                components.next()?.parse().ok()?,
                components.next()?.parse().ok()?,
            ))
        })
}

pub(crate) fn is_python_proxy(
    object: &ObjectRecord,
    properties: &[&PropertyRecord],
    type_names: &[&str],
    module: &str,
    class: &str,
) -> bool {
    type_names.contains(&object.type_name.as_str())
        && properties
            .iter()
            .any(|property| property.name == "Proxy" && property.is_python_class(module, class))
}

#[derive(Clone, Copy)]
pub(crate) struct Binding<'a> {
    pub(crate) path: &'a str,
    pub(crate) dotted: bool,
    pub(crate) expression: Option<&'a str>,
}

impl PropertyRecord {
    pub(crate) fn unreadable(&self) -> Option<&str> {
        match &self.body {
            PropertyBody::Unreadable(detail) => Some(detail),
            _ => None,
        }
    }

    pub(crate) fn is_transient(&self) -> bool {
        matches!(self.body, PropertyBody::Transient)
    }

    pub(crate) fn label(&self) -> Option<&str> {
        if self.name != "Label" || self.type_name != "App::PropertyString" {
            return None;
        }
        // `persistence` reports the strings after the first.
        self.values()
            .iter()
            .find(|value| value.tag == "String")?
            .attributes
            .get("value")
            .map(String::as_str)
    }

    pub(crate) fn values(&self) -> &[ValueRecord] {
        match &self.body {
            PropertyBody::Persisted { values, .. } => values,
            PropertyBody::Transient | PropertyBody::Unreadable(_) => &[],
        }
    }

    /// The value element `tag`, where no second element has that tag.
    pub(crate) fn unrepeated(&self, tag: &str) -> Option<&ValueRecord> {
        let mut matches = self.values().iter().filter(|value| value.tag == tag);
        let value = matches.next()?;
        matches.next().is_none().then_some(value)
    }

    pub(crate) fn sole_value(&self, tag: &str) -> Option<&ValueRecord> {
        match self.values() {
            [value] if value.tag == tag => Some(value),
            _ => None,
        }
    }

    pub(crate) fn bindings(&self) -> impl Iterator<Item = Binding<'_>> {
        self.values()
            .iter()
            .filter(|value| value.tag == "Expression")
            .filter_map(|value| {
                let stated = value.attributes.get("path")?;
                let component = stated.strip_prefix('.');
                Some(Binding {
                    path: component.unwrap_or(stated),
                    dotted: component.is_some(),
                    expression: value.attributes.get("expression").map(String::as_str),
                })
            })
    }

    pub(crate) fn is_python_class(&self, module: &str, class: &str) -> bool {
        self.type_name == "App::PropertyPythonObject"
            && self.values().iter().any(|value| {
                value.attributes.get("class").map(String::as_str) == Some(class)
                    && value.attributes.get("module").map(String::as_str) == Some(module)
            })
    }

    pub(crate) fn sole_flag(&self) -> Option<bool> {
        property_bool_word(self.sole_value("Bool")?.attributes.get("value")?)
    }

    pub(crate) fn links(&self) -> &[Option<LinkTarget>] {
        match &self.body {
            PropertyBody::Persisted { links, .. } => links,
            PropertyBody::Transient | PropertyBody::Unreadable(_) => &[],
        }
    }

    pub(crate) fn side_entries(&self) -> &[String] {
        match &self.body {
            PropertyBody::Persisted { side_entries, .. } => side_entries,
            PropertyBody::Transient | PropertyBody::Unreadable(_) => &[],
        }
    }

    pub(crate) fn dynamic(&self) -> Option<&DynamicPropertyMeta> {
        match &self.body {
            PropertyBody::Persisted { dynamic, .. } => dynamic.as_ref(),
            PropertyBody::Transient | PropertyBody::Unreadable(_) => None,
        }
    }

    pub(crate) fn values_mut(&mut self) -> Option<&mut Vec<ValueRecord>> {
        match &mut self.body {
            PropertyBody::Persisted { values, .. } => Some(values),
            PropertyBody::Transient | PropertyBody::Unreadable(_) => None,
        }
    }
}

#[derive(Deserialize)]
struct PropertyRecordWire {
    id: String,
    owner: String,
    name: String,
    type_name: String,
    family: PropertyFamily,
    status: Option<u64>,
    transient: bool,
    payload_error: Option<String>,
    dynamic: Option<DynamicPropertyMeta>,
    order: usize,
    values: Vec<ValueRecord>,
    links: Vec<Option<LinkTarget>>,
    side_entries: Vec<String>,
    raw_xml: String,
    byte_start: u64,
    byte_end: u64,
}

#[derive(Serialize)]
struct PropertyRecordOut<'a> {
    id: &'a str,
    owner: &'a str,
    name: &'a str,
    type_name: &'a str,
    family: PropertyFamily,
    status: Option<u64>,
    transient: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    payload_error: Option<&'a str>,
    dynamic: Option<&'a DynamicPropertyMeta>,
    order: usize,
    values: &'a [ValueRecord],
    links: &'a [Option<LinkTarget>],
    side_entries: &'a [String],
    raw_xml: &'a str,
    byte_start: u64,
    byte_end: u64,
}

impl Serialize for PropertyRecord {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        PropertyRecordOut {
            id: &self.id,
            owner: &self.owner,
            name: &self.name,
            type_name: &self.type_name,
            family: self.family,
            status: self.status,
            transient: self.is_transient(),
            payload_error: self.unreadable(),
            dynamic: self.dynamic(),
            order: self.order,
            values: self.values(),
            links: self.links(),
            side_entries: self.side_entries(),
            raw_xml: self.xml.text(),
            byte_start: self.xml.start(),
            byte_end: self.xml.end(),
        }
        .serialize(serializer)
    }
}

impl TryFrom<PropertyRecordWire> for PropertyRecord {
    type Error = String;

    fn try_from(wire: PropertyRecordWire) -> Result<Self, Self::Error> {
        let body = if let Some(detail) = wire.payload_error {
            if detail.trim().is_empty()
                || wire.transient
                || !wire.values.is_empty()
                || !wire.links.is_empty()
                || !wire.side_entries.is_empty()
                || wire.dynamic.is_some()
            {
                return Err(
                    "unreadable property requires a diagnostic and no admitted payload".to_owned(),
                );
            }
            PropertyBody::Unreadable(detail)
        } else if wire.transient {
            if !wire.values.is_empty()
                || !wire.links.is_empty()
                || !wire.side_entries.is_empty()
                || wire.dynamic.is_some()
            {
                return Err(
                    "transient property cannot carry values, links, side entries, or dynamic metadata"
                        .to_owned(),
                );
            }
            PropertyBody::Transient
        } else {
            PropertyBody::Persisted {
                values: wire.values,
                links: wire.links,
                side_entries: wire.side_entries,
                dynamic: wire.dynamic,
            }
        };
        Ok(Self {
            id: wire.id,
            owner: wire.owner,
            name: wire.name,
            type_name: wire.type_name,
            family: wire.family,
            status: wire.status,
            body,
            order: wire.order,
            xml: RetainedXml::try_new(wire.raw_xml, wire.byte_start, wire.byte_end)?,
        })
    }
}

/// Format-level property value families.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PropertyFamily {
    /// Boolean, integer, or floating scalar.
    Scalar,
    /// Unit-bearing quantity.
    Quantity,
    /// Enumeration value and option table.
    Enumeration,
    /// Two-, three-, or four-component vector.
    Vector,
    /// Matrix value.
    Matrix,
    /// Placement or transform value.
    Placement,
    /// Text, path, UUID, or byte-string value.
    String,
    /// Key/value map.
    Map,
    /// Ordered list.
    List,
    /// Object, subobject, or external link.
    Link,
    /// Expression bindings.
    Expression,
    /// Embedded or external file reference.
    File,
    /// Exact geometry, mesh, or point carrier.
    Geometry,
    /// Inert serialized Python value.
    PythonObject,
    /// Type without a settled family mapping.
    Unknown,
}

/// One logical archive entry and its graph ownership.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "StoredEntry")]
pub(crate) struct EntryRecord<'a> {
    id: cadmpeg_ir::ids::Identity,
    name: ArchiveEntryName,
    pub(crate) role: cadmpeg_core::container::ContainerRole,
    referenced_by: EntryReferences,
    data: NativeBytes<std::borrow::Cow<'a, [u8]>>,
    /// The raw-DEFLATE stream that stores `data` in the source archive.
    deflated: Option<NativeBytes<std::borrow::Cow<'a, [u8]>>>,
    sha256: String,
}

pub(crate) trait EntryFacts {
    fn id(&self) -> &str;
    fn name(&self) -> &str;
    fn byte_len(&self) -> u64;
    fn sha256(&self) -> &str;
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ArchiveEntryName(String);

impl TryFrom<String> for ArchiveEntryName {
    type Error = &'static str;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        if MemberPath::of(&value) == MemberPath::File {
            Ok(Self(value))
        } else {
            Err("unsafe ZIP entry path")
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct EntryReferences(Vec<String>);

impl TryFrom<Vec<String>> for EntryReferences {
    type Error = String;
    fn try_from(value: Vec<String>) -> Result<Self, Self::Error> {
        if value
            .iter()
            .all(|id| cadmpeg_ir::ids::is_valid_identity(id))
        {
            Ok(Self(value))
        } else {
            Err("entry reference identity is invalid".into())
        }
    }
}

impl<'a> EntryRecord<'a> {
    pub(crate) fn new(
        id: String,
        name: String,
        role: cadmpeg_core::container::ContainerRole,
        referenced_by: Vec<String>,
        data: impl Into<std::borrow::Cow<'a, [u8]>>,
    ) -> Result<Self, CodecError> {
        let data = data.into();
        let id = cadmpeg_ir::ids::Identity::new(id).map_err(CodecError::malformed)?;
        let name = ArchiveEntryName::try_from(name).map_err(CodecError::malformed)?;
        let referenced_by =
            EntryReferences::try_from(referenced_by).map_err(CodecError::malformed)?;
        let sha256 = sha256_hex(&data);
        Ok(Self {
            id,
            name,
            role,
            referenced_by,
            data: NativeBytes::new(data),
            deflated: None,
            sha256,
        })
    }

    /// This record, stated by the raw-DEFLATE `stream` that expands to its
    /// bytes.
    pub(crate) fn deflated_as(mut self, stream: impl Into<std::borrow::Cow<'a, [u8]>>) -> Self {
        self.deflated = Some(NativeBytes::new(stream.into()));
        self
    }

    pub(crate) fn id(&self) -> &str {
        self.id.as_str()
    }
    pub(crate) fn name(&self) -> &str {
        &self.name.0
    }
    pub(crate) fn referenced_by(&self) -> &[String] {
        &self.referenced_by.0
    }
    pub(crate) fn data(&self) -> &[u8] {
        self.data.as_ref()
    }
    pub(crate) fn byte_len(&self) -> u64 {
        cadmpeg_core::decode::u64_from_index(self.data().len())
    }
    pub(crate) fn sha256(&self) -> &str {
        &self.sha256
    }

    pub(crate) fn add_reference(&mut self, owner: &str) -> Result<(), CodecError> {
        if !cadmpeg_ir::ids::is_valid_identity(owner) {
            return Err(CodecError::malformed("entry reference identity is invalid"));
        }
        for candidate in &self.referenced_by.0 {
            if candidate == owner {
                return Ok(());
            }
        }

        let owner = owner.to_owned();
        self.referenced_by.0.push(owner);
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn replace_data(&mut self, bytes: Vec<u8>) {
        self.sha256 = sha256_hex(&bytes);
        self.data = NativeBytes::new(std::borrow::Cow::Owned(bytes));
        self.deflated = None;
    }
}

impl EntryFacts for EntryRecord<'_> {
    fn id(&self) -> &str {
        self.id()
    }
    fn name(&self) -> &str {
        self.name()
    }
    fn byte_len(&self) -> u64 {
        self.byte_len()
    }
    fn sha256(&self) -> &str {
        self.sha256()
    }
}

pub(crate) fn deserialize_lowercase_native_bytes<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<NativeBytes, D::Error> {
    cadmpeg_core::absent_key::deserialize_admitted(deserializer, |text: String| {
        if text.bytes().any(|byte| byte.is_ascii_uppercase()) {
            return Err(serde::de::Error::custom(
                "entry data hex requires lowercase hexadecimal digits",
            ));
        }
        NativeBytes::deserialize(
            serde::de::value::StrDeserializer::<serde::de::value::Error>::new(&text),
        )
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EntryEncoding {
    Raw,
    /// `data` is a raw-DEFLATE stream that expands to the bytes.
    Deflate,
}

impl EntryEncoding {
    const DEFLATE: &'static str = "deflate";

    fn named(name: Option<&str>) -> Result<Self, String> {
        match name {
            None => Ok(Self::Raw),
            Some(Self::DEFLATE) => Ok(Self::Deflate),
            Some(other) => Err(format!("entry encoding {other:?} is unknown")),
        }
    }
}

#[derive(Deserialize)]
struct EntryRecordWire {
    id: String,
    name: String,
    role: String,
    byte_len: u64,
    sha256: String,
    referenced_by: Vec<String>,
    #[serde(deserialize_with = "deserialize_lowercase_native_bytes")]
    data: NativeBytes,
    #[serde(default, deserialize_with = "deserialize_entry_encoding")]
    encoding: Option<String>,
}

cadmpeg_core::named_optional_field!(deserialize_entry_encoding, String, "encoding");

#[derive(Serialize)]
struct EntryRecordOut<'a> {
    id: &'a str,
    byte_len: u64,
    data: NativeBytes<&'a [u8]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    encoding: Option<&'static str>,
    name: &'a str,
    referenced_by: &'a [String],
    role: &'static str,
    sha256: &'a str,
}

impl Serialize for EntryRecord<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let (data, encoding) = match &self.deflated {
            Some(stream) => (stream.as_ref(), Some(EntryEncoding::DEFLATE)),
            None => (self.data(), None),
        };
        EntryRecordOut {
            id: self.id(),
            byte_len: self.byte_len(),
            data: NativeBytes::new(data),
            encoding,
            name: self.name(),
            referenced_by: self.referenced_by(),
            role: self.role.as_str(),
            sha256: self.sha256(),
        }
        .serialize(serializer)
    }
}

/// An entry record as stored, with its `data` not yet checked against its
/// length and digest.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "EntryRecordWire")]
pub(crate) struct StoredEntry {
    id: cadmpeg_ir::ids::Identity,
    name: ArchiveEntryName,
    role: cadmpeg_core::container::ContainerRole,
    referenced_by: EntryReferences,
    byte_len: u64,
    sha256: String,
    data: Vec<u8>,
    encoding: EntryEncoding,
}

impl StoredEntry {
    pub(crate) fn referenced_by(&self) -> &[String] {
        &self.referenced_by.0
    }

    pub(crate) const fn encoding(&self) -> EntryEncoding {
        self.encoding
    }

    /// The stored `data`: the bytes, or the raw-DEFLATE stream that expands
    /// to them.
    pub(crate) fn data(&self) -> &[u8] {
        &self.data
    }

    /// The CRC-32 of the bytes this record states, where they are `byte_len`
    /// bytes long and have digest `sha256`. A raw-DEFLATE stream is expanded
    /// in chunks and not kept.
    pub(crate) fn check(&self) -> Option<u32> {
        let mut digest = ExpandedDigest::default();
        match self.encoding {
            EntryEncoding::Raw => digest.update(&self.data),
            EntryEncoding::Deflate => {
                inflate_exact_into(&self.data, false, self.byte_len, |chunk| {
                    digest.update(chunk);
                })
                .ok()?;
            }
        }
        digest.matches(self.byte_len, &self.sha256)
    }

    fn expand(self) -> Result<EntryRecord<'static>, String> {
        let disagrees = || "entry byte_len/sha256 disagrees with data".to_owned();
        let (data, deflated) = match self.encoding {
            EntryEncoding::Raw => {
                self.check().ok_or_else(disagrees)?;
                (self.data, None)
            }
            EntryEncoding::Deflate => {
                let mut expanded = Vec::new();
                let mut digest = ExpandedDigest::default();
                inflate_exact_into(&self.data, false, self.byte_len, |chunk| {
                    digest.update(chunk);
                    expanded.extend_from_slice(chunk);
                })
                .map_err(|error| CodecError::from(error).to_string())?;
                digest
                    .matches(self.byte_len, &self.sha256)
                    .ok_or_else(disagrees)?;
                (
                    expanded,
                    Some(NativeBytes::new(std::borrow::Cow::Owned(self.data))),
                )
            }
        };
        Ok(EntryRecord {
            id: self.id,
            name: self.name,
            role: self.role,
            referenced_by: self.referenced_by,
            data: NativeBytes::new(std::borrow::Cow::Owned(data)),
            deflated,
            sha256: self.sha256,
        })
    }
}

impl EntryFacts for StoredEntry {
    fn id(&self) -> &str {
        self.id.as_str()
    }
    fn name(&self) -> &str {
        &self.name.0
    }
    fn byte_len(&self) -> u64 {
        self.byte_len
    }
    fn sha256(&self) -> &str {
        &self.sha256
    }
}

impl TryFrom<EntryRecordWire> for StoredEntry {
    type Error = String;

    fn try_from(wire: EntryRecordWire) -> Result<Self, Self::Error> {
        Ok(Self {
            id: cadmpeg_ir::ids::Identity::new(wire.id).map_err(|error| error.to_string())?,
            name: ArchiveEntryName::try_from(wire.name).map_err(str::to_owned)?,
            role: json::from_value(serde_json::Value::String(wire.role))
                .map_err(|error| format!("entry role: {error}"))?,
            referenced_by: EntryReferences::try_from(wire.referenced_by)?,
            byte_len: wire.byte_len,
            sha256: wire.sha256,
            data: wire.data.into_inner(),
            encoding: EntryEncoding::named(wire.encoding.as_deref())?,
        })
    }
}

impl TryFrom<StoredEntry> for EntryRecord<'_> {
    type Error = String;

    fn try_from(stored: StoredEntry) -> Result<Self, Self::Error> {
        stored.expand()
    }
}

#[derive(Default)]
struct ExpandedDigest {
    len: u64,
    sha256: sha2::Sha256,
    crc32: crc32fast::Hasher,
}

impl ExpandedDigest {
    fn update(&mut self, bytes: &[u8]) {
        use sha2::Digest as _;
        self.len += cadmpeg_core::decode::u64_from_index(bytes.len());
        self.sha256.update(bytes);
        self.crc32.update(bytes);
    }

    fn matches(self, byte_len: u64, sha256: &str) -> Option<u32> {
        use sha2::Digest as _;
        let digest = self.sha256.finalize();
        let hex = digest
            .iter()
            .flat_map(|byte| [byte >> 4, byte & 0xf])
            .map(|nibble| char::from(b"0123456789abcdef"[usize::from(nibble)]))
            .collect::<String>();
        (self.len == byte_len && hex == sha256).then(|| self.crc32.finalize())
    }
}

/// One non-overlapping logical-entry byte span.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "LogicalSpanWire")]
pub(crate) struct LogicalSpan {
    /// Stable span identity.
    pub(crate) id: String,
    /// Owning archive entry.
    pub(crate) entry: String,
    /// Nonempty byte interval.
    pub(crate) span: ByteSpan,
    /// Span family and owner.
    pub(crate) classification: LogicalClassification,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LogicalClassification {
    Structural,
    Typed { owner: String },
    NamedOpaque { owner: String },
}

impl LogicalClassification {
    pub(crate) const fn as_str(&self) -> &'static str {
        match self {
            Self::Structural => "structural",
            Self::Typed { .. } => "typed",
            Self::NamedOpaque { .. } => "named_opaque",
        }
    }

    pub(crate) fn owner(&self) -> Option<&str> {
        match self {
            Self::Structural => None,
            Self::Typed { owner } | Self::NamedOpaque { owner } => Some(owner.as_str()),
        }
    }
}

#[derive(Deserialize)]
struct LogicalSpanWire {
    id: String,
    entry: String,
    start: u64,
    end: u64,
    classification: String,
    owner: Option<String>,
}

#[derive(Serialize)]
struct LogicalSpanOut<'a> {
    id: &'a str,
    entry: &'a str,
    start: u64,
    end: u64,
    classification: &'static str,
    owner: Option<&'a str>,
}

impl Serialize for LogicalSpan {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        LogicalSpanOut {
            id: &self.id,
            entry: &self.entry,
            start: self.span.start(),
            end: self.span.end(),
            classification: self.classification.as_str(),
            owner: self.classification.owner(),
        }
        .serialize(serializer)
    }
}

impl TryFrom<LogicalSpanWire> for LogicalSpan {
    type Error = String;

    fn try_from(wire: LogicalSpanWire) -> Result<Self, Self::Error> {
        let classification = match (wire.classification.as_str(), wire.owner) {
            ("structural", None) => LogicalClassification::Structural,
            ("typed", Some(owner)) => LogicalClassification::Typed { owner },
            ("named_opaque", Some(owner)) => LogicalClassification::NamedOpaque { owner },
            ("structural", Some(_)) => {
                return Err("structural logical span cannot carry an owner".to_owned());
            }
            ("typed" | "named_opaque", None) => {
                return Err("typed and named_opaque logical spans require an owner".to_owned());
            }
            _ => return Err("unknown logical classification".to_owned()),
        };
        Ok(Self {
            id: wire.id,
            entry: wire.entry,
            span: ByteSpan::try_new(wire.start, wire.end)?,
            classification,
        })
    }
}

/// Deterministic whole-archive byte-accounting summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ByteCoverageRecord {
    /// Stable report identity.
    pub(crate) id: String,
    /// Complete physical archive length.
    pub(crate) physical_byte_len: u64,
    /// Number of physical partition spans.
    pub(crate) physical_span_count: usize,
    /// Number of logical archive entries.
    pub(crate) logical_entry_count: usize,
    /// Sum of complete logical entry lengths.
    pub(crate) logical_byte_len: u64,
    /// Number of logical partition spans.
    pub(crate) logical_span_count: usize,
    /// Byte count for each closed classification.
    pub(crate) classification_bytes: BTreeMap<String, u64>,
    /// Sorted logical entries containing named opaque bytes.
    pub(crate) named_opaque_entries: Vec<String>,
    /// Whether both physical and logical partitions close exactly.
    pub(crate) exact: bool,
}

/// Persistent string tables in contiguous numeric `HasherIndex` order.
///
/// Construction requires the records already in that order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Vec<StringTableRecord>")]
pub(crate) struct StringTables(Vec<StringTableRecord>);

impl StringTables {
    pub(crate) fn as_slice(&self) -> &[StringTableRecord] {
        &self.0
    }
}

impl TryFrom<Vec<StringTableRecord>> for StringTables {
    type Error = cadmpeg_ir::native::NativeConvertError;

    fn try_from(records: Vec<StringTableRecord>) -> Result<Self, Self::Error> {
        for (position, record) in records.iter().enumerate() {
            if record.index != position {
                return Err(Self::Error::InvalidCollection(format!(
                    "string_tables[{position}].index must equal {position}, got {}",
                    record.index
                )));
            }
        }
        Ok(Self(records))
    }
}

/// One document-wide persistent string table.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "StringTableRecordWire")]
pub(crate) struct StringTableRecord {
    /// Zero-based document table index referenced by shape properties.
    pub(crate) index: usize,
    /// Owning property when the table is serialized beside its first use.
    pub(crate) owner_property: Option<String>,
    /// Whether all strings were persisted; `None` for unreadable metadata.
    save_all: Option<bool>,
    /// Native hashing threshold; `None` for unreadable metadata.
    threshold: Option<i64>,
    /// Referenced side entry, or `None` for inline data.
    pub(crate) source_entry: Option<String>,
    /// Parsed records in serialized order; `None` when the payload is source-only.
    entries: Option<Vec<StringTableEntry>>,
}

impl StringTableRecord {
    pub(crate) fn try_new(
        index: usize,
        owner_property: Option<String>,
        save_all: Option<bool>,
        threshold: Option<i64>,
        source_entry: Option<String>,
        entries: Option<Vec<StringTableEntry>>,
    ) -> Result<Self, String> {
        let mut seen = std::collections::HashSet::new();
        for entry in entries.as_deref().unwrap_or_default() {
            if entry.components.iter().any(|id| !seen.contains(id)) {
                return Err("entries.components must reference earlier string_id values".to_owned());
            }
            if !seen.insert(entry.string_id) {
                return Err("entries.string_id values must be distinct".to_owned());
            }
        }
        Ok(Self {
            index,
            owner_property,
            save_all,
            threshold,
            source_entry,
            entries,
        })
    }

    pub(crate) fn id(&self) -> String {
        native_id("string-table", self.index.to_string())
    }

    pub(crate) fn entries(&self) -> Option<&[StringTableEntry]> {
        self.entries.as_deref()
    }

    fn declared_count(&self) -> Option<usize> {
        self.entries().map(<[StringTableEntry]>::len)
    }
}

#[derive(Deserialize)]
struct StringTableRecordWire {
    id: String,
    index: usize,
    owner_property: Option<String>,
    save_all: Option<bool>,
    threshold: Option<i64>,
    declared_count: Option<usize>,
    source_entry: Option<String>,
    entries: Option<Vec<StringTableEntry>>,
}

#[derive(Serialize)]
struct StringTableRecordOut<'a> {
    id: String,
    index: usize,
    owner_property: Option<&'a str>,
    save_all: Option<bool>,
    threshold: Option<i64>,
    declared_count: Option<usize>,
    source_entry: Option<&'a str>,
    entries: Option<&'a [StringTableEntry]>,
}

impl Serialize for StringTableRecord {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        StringTableRecordOut {
            id: self.id(),
            index: self.index,
            owner_property: self.owner_property.as_deref(),
            save_all: self.save_all,
            threshold: self.threshold,
            declared_count: self.declared_count(),
            source_entry: self.source_entry.as_deref(),
            entries: self.entries(),
        }
        .serialize(serializer)
    }
}

impl TryFrom<StringTableRecordWire> for StringTableRecord {
    type Error = String;

    fn try_from(wire: StringTableRecordWire) -> Result<Self, Self::Error> {
        let expected_id = native_id("string-table", wire.index.to_string());
        if wire.id != expected_id {
            return Err(format!(
                "string table id must be {expected_id} for index {}",
                wire.index
            ));
        }
        if wire.declared_count != wire.entries.as_ref().map(Vec::len) {
            return Err("string table declared_count must equal entries.len()".to_owned());
        }
        Self::try_new(
            wire.index,
            wire.owner_property,
            wire.save_all,
            wire.threshold,
            wire.source_entry,
            wire.entries,
        )
    }
}

/// One relative-coded record in a persistent string table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StringTableEntry {
    /// Restored numeric string identity.
    pub(crate) string_id: i64,
    /// Native flag word.
    pub(crate) flags: u64,
    /// Restored referenced string identities.
    pub(crate) components: Vec<i64>,
    /// Exact payload following the numeric header.
    pub(crate) payload: String,
    /// Exact serialized record without its line terminator.
    pub(crate) raw: String,
}
