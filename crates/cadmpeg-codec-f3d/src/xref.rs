// SPDX-License-Identifier: Apache-2.0
//! External-reference (`XRef`) and document-type entries of a `.f3d` container
//! ([spec §1.2](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#12-stored-property-and-configuration-entries),
//! [§1.4](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#14-external-references)).
//!
//! [`decode`] collects external document identities and occurrence roles.
//! [`document_type`] reads document-type properties. [`document_kind`]
//! identifies a BREP-less placement assembly.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

pub(crate) mod api_export;
pub(crate) mod lineage;
mod object_prelude;
pub(crate) mod operation_pose;

use crate::loss::F3dLossCode;
use cadmpeg_core::container::ContainerRole;
use cadmpeg_f3d_native::bytes::Utf16Controls;

use std::collections::HashSet;

use serde::Deserialize;

use cadmpeg_core::decode::{ArenaClass, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::products::{Occurrence, ProductDefinition};
use cadmpeg_ir::unknown::part::{Cause, GivenUpPart};
use cadmpeg_ir::ExternalDocument;

use crate::container::ContainerScan;
use crate::layout::component_insert_grouped_identity_carrier as grouped_identity_layout;
use crate::layout::legacy_attributed_external_placement_empty_attributes as legacy_empty_attributes;
use crate::layout::legacy_attributed_external_placement_identity_control as legacy_identity_control;
use crate::layout::legacy_attributed_external_placement_identity_tail as legacy_identity_tail;
use crate::layout::legacy_attributed_external_placement_matrix_tail as legacy_matrix_tail;
use crate::layout::legacy_attributed_external_placement_members as legacy_members;
use crate::layout::legacy_attributed_external_placement_prefix as legacy_prefix;
use crate::layout::root_instance_prefix as root_instance;
use crate::metastream::RecordIndex;
use cadmpeg_f3d_native::bytes::property_block::PropertyBlock;
use cadmpeg_f3d_native::bytes::utf16::Utf16View;
use cadmpeg_f3d_native::bytes::{
    is_guid_relaxed, lp_ascii_filtered_view, lp_ascii_strict, lp_utf16_bounded,
    lp_utf16_bounded_view, matrix_rows_at, take_owned_reference, take_reference, Reference,
};
use cadmpeg_f3d_native::records::body_ownership::COMPONENT_GUID;
use cadmpeg_f3d_native::records::scene::ROOT_INSTANCE_NAME;
use cadmpeg_f3d_native::records::sketch_placement::{placements_agree, SketchPlacementMatrix};
use cadmpeg_f3d_native::records::{
    component_path::ComponentPathTransform,
    feature::{assembly_features::DesignComponentInsertConstruction, scope::DesignParameterScope},
    xref::{
        DerivedReference, XrefDesign, XrefLocalOwner, XrefPlacementSource, XrefPlacementTransform,
        XrefReference,
    },
};

/// Top-level container entry holding the external-reference table.
pub(crate) use crate::container::REDIRECTIONS_ENTRY;
const PROPERTIES_ENTRY: &str = "Properties.dat";
const COMPONENT_REFERENCE_ENTRY: &str = "ComponentReferenceData.json";

const OCCURRENCE_PLACEMENT_TYPE_GUID: &str = "CE2913AA-CFE0-4F04-9102-24424ED3BCFA";
/// `CommonData` component-path carriers (spec §1.4).
pub(crate) const COMPONENT_PATH_TYPE_GUID: &str = "3B6814F4-D87B-46BD-AD9D-0BE07880F7BB";

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct XrefTable {
    pub(crate) designs: Vec<XrefDesign>,
    pub(crate) identity_losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    pub(crate) documents: std::collections::BTreeMap<String, ExternalDocument>,
    pub(crate) references: Vec<XrefReference>,
    pub(crate) derived_references: Vec<DerivedReference>,
    pub(crate) derived_assets: std::collections::BTreeMap<u32, String>,
    pub(crate) unplaced_references: Vec<String>,
    pub(crate) placement_failures: Vec<OccurrencePlacementFailure>,
    pub(crate) unbound_legacy_placements: Vec<OccurrencePlacementFailure>,
    /// The carriers of nested contained poses that no reference takes, by
    /// Design stream and record.
    pub(crate) unbound_nested_poses: std::collections::BTreeSet<(String, u64)>,
    pub(crate) unnamed_insertion_frames: std::collections::BTreeSet<(String, u64)>,
    pub(crate) ambiguous_current_poses: Vec<(u64, Vec<u64>)>,
    pub(crate) placement_overrides: Vec<PlacementOverride>,
    pub(crate) placement_metadata_missing: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PlacementOverride {
    pub(crate) ordinal: u32,
    pub(crate) count: usize,
}

#[derive(Debug)]
pub(crate) enum DocumentType {
    /// No entry, an empty payload, or a payload without a `docstruct` member.
    NotStated,
    Stated(Docstruct),
    Unreadable(CodecError),
}

#[derive(Debug)]
pub(crate) struct Docstruct {
    pub(crate) doc_type: String,
    pub(crate) subtype: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DocumentKind {
    /// The model is the placement of the external-reference targets.
    Assembly,
    /// An assembly by its references and its absent B-rep streams. The stored
    /// document type does not read, so the document can also be a model.
    AssumedAssembly,
    /// The document stores its own model.
    Model,
}

#[derive(Deserialize)]
struct RedirectionsJson {
    name: String,
    #[serde(rename = "schema-version")]
    schema_version: u32,
    designs: Vec<DesignJson>,
    /// `{}` in a leaf document, an array in a referencing document.
    references: ReferencesJson,
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum ReferencesJson {
    List(Vec<ReferenceJson>),
    /// The only legal non-array form is the empty leaf object `{}`.
    Leaf {},
}

#[derive(Deserialize)]
struct DesignJson {
    #[serde(rename = "file-version")]
    file_version: i64,
    #[serde(rename = "targetFileName")]
    target_file_name: String,
    #[serde(rename = "displayName")]
    display_name: String,
    #[serde(rename = "lineageUrn")]
    lineage_urn: String,
    #[serde(rename = "versionUrn")]
    version_urn: String,
}

#[derive(cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "type")]
enum ReferenceJson {
    #[serde(rename = "XREF")]
    Xref(ReferenceFieldsJson),
    #[serde(rename = "DERIVED")]
    Derived(ReferenceFieldsJson),
}

#[derive(Deserialize)]
struct ReferenceFieldsJson {
    from: String,
    #[serde(rename = "relativePath")]
    relative_path: String,
    properties: Vec<PropertyJson>,
}

#[derive(Deserialize)]
enum PropertyJson {
    #[serde(rename = "neutronRole")]
    Role(StringProperty),
    #[serde(rename = "neutronData")]
    Data(StringProperty),
}

#[derive(cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "dataType", deny_unknown_fields)]
enum StringProperty {
    #[serde(rename = "STRING")]
    String { value: String },
}

impl ReferenceFieldsJson {
    fn into_record(self, ordinal: usize) -> Result<XrefReference, CodecError> {
        let Self {
            from,
            relative_path,
            properties,
        } = self;
        let from = required_text(from, format_args!("references[{ordinal}].from"))?;
        let relative_path = required_text(
            relative_path,
            format_args!("references[{ordinal}].relativePath"),
        )?;
        let mut role = None;
        let mut data = None;
        for property in properties {
            let (name, value, slot) = match property {
                PropertyJson::Role(StringProperty::String { value }) => {
                    ("neutronRole", value, &mut role)
                }
                PropertyJson::Data(StringProperty::String { value }) => {
                    ("neutronData", value, &mut data)
                }
            };
            if slot.replace(value).is_some() {
                return Err(redirections_error(format_args!(
                    "references[{ordinal}].properties repeats {name}"
                )));
            }
        }
        let neutron_role = role.ok_or_else(|| {
            redirections_error(format_args!(
                "references[{ordinal}].properties is missing neutronRole"
            ))
        })?;
        let neutron_role = required_text(
            neutron_role,
            format_args!("references[{ordinal}].properties.neutronRole.value"),
        )?;
        let neutron_data = data.ok_or_else(|| {
            redirections_error(format_args!(
                "references[{ordinal}].properties is missing neutronData"
            ))
        })?;
        let id = format!("f3d:xref:reference#{ordinal}");
        Ok(XrefReference {
            current_pose: None,
            operation_pose: None,
            contained_poses: Vec::new(),
            owned_poses: Vec::new(),
            nested_contained_poses: Vec::new(),
            hidden_contained: Vec::new(),
            id,
            ordinal: ordinal_at(ordinal)?,
            occurrence_ordinal: 0,
            placement_source: None,
            from,
            relative_path,
            neutron_role,
            neutron_data,
            transform: None,
        })
    }

    fn into_derived(self, ordinal: usize) -> Result<DerivedReference, CodecError> {
        let reference = self.into_record(ordinal)?;
        Ok(DerivedReference {
            id: format!("f3d:derived:reference#{ordinal}"),
            ordinal: reference.ordinal,
            from: reference.from,
            relative_path: reference.relative_path,
            neutron_role: reference.neutron_role,
            neutron_data: reference.neutron_data,
        })
    }
}

fn redirections_error(message: impl std::fmt::Display) -> CodecError {
    CodecError::malformed(format_args!("{REDIRECTIONS_ENTRY}: {message}"))
}

fn required_text(
    value: String,
    field: impl std::fmt::Display,
) -> Result<cadmpeg_f3d_native::records::xref::RequiredXrefText, CodecError> {
    value
        .try_into()
        .map_err(|_| redirections_error(format_args!("{field} must be non-empty")))
}

fn validate_component_reference_data(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
) -> Result<(), CodecError> {
    if !scan
        .entries
        .iter()
        .any(|entry| entry.name == COMPONENT_REFERENCE_ENTRY)
    {
        return Ok(());
    }
    parse_component_reference_data(ctx, scan.entry_bytes(COMPONENT_REFERENCE_ENTRY)?)?;
    Ok(())
}

fn parse_component_reference_data(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
) -> Result<serde_json::Value, CodecError> {
    let text = std::str::from_utf8(bytes).map_err(|error| {
        CodecError::malformed(format_args!(
            "{COMPONENT_REFERENCE_ENTRY} is not valid JSON: {error}"
        ))
    })?;
    let value = ctx
        .parse_json_value(text, "parse F3D component reference JSON")
        .map_err(|error| {
            let CodecError::Malformed(error) = error else {
                return error;
            };
            CodecError::malformed(format_args!(
                "{COMPONENT_REFERENCE_ENTRY} is not valid JSON: {error}"
            ))
        })?;
    if !value.is_object() {
        return Err(CodecError::malformed(format_args!(
            "{COMPONENT_REFERENCE_ENTRY} must contain a top-level JSON object"
        )));
    }
    Ok(value)
}

const MANIFEST_ENTRY: &str = "Manifest.dat";

pub(crate) const MANIFEST_REFERENCES_PART: &str = "manifest-references";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum XrefSource {
    Entry(String),
    ManifestReferences,
}

#[derive(Debug)]
pub(crate) struct XrefFailure {
    pub(crate) source: XrefSource,
    pub(crate) error: CodecError,
}

impl XrefFailure {
    fn of(source: XrefSource) -> impl FnOnce(CodecError) -> Self {
        move |error| Self { source, error }
    }

    fn entry(entry: &str, error: CodecError) -> Self {
        Self {
            source: XrefSource::Entry(entry.to_owned()),
            error,
        }
    }

    pub(crate) fn give_up(
        &self,
        ctx: &DecodeContext<'_>,
        scan: &ContainerScan<'_>,
    ) -> Result<Option<GivenUpPart>, CodecError> {
        let cause = Cause::Unreadable.of(&self.error);
        let error = cause.error(format!("F3D external-reference table: {}", self.error));
        match &self.source {
            XrefSource::Entry(entry) => scan.give_up_entry(ctx, entry, cause, error),
            XrefSource::ManifestReferences => {
                let (Some(extension), Some(manifest)) = (
                    scan.manifest_reference_extension,
                    scan.entry_view(MANIFEST_ENTRY),
                ) else {
                    return Ok(None);
                };
                let start = extension
                    .start()
                    .checked_sub(manifest.start())
                    .ok_or_else(|| {
                        CodecError::malformed(
                            "F3D manifest reference extension precedes its manifest",
                        )
                    })?;
                let end = start.checked_add(extension.window().len()).ok_or_else(|| {
                    CodecError::malformed("F3D manifest reference extension overflows")
                })?;
                scan.give_up_entry_span(
                    ctx,
                    MANIFEST_ENTRY,
                    MANIFEST_REFERENCES_PART,
                    start..end,
                    [ArenaClass::Model],
                    (cause, error),
                )
                .map(Some)
            }
        }
    }
}

pub(crate) fn refuses(error: &CodecError) -> bool {
    error.is_fatal() || matches!(error, CodecError::NotImplemented(_))
}

fn reference_data(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    unread: &mut Vec<XrefFailure>,
) -> Result<Option<(XrefTable, XrefSource)>, XrefFailure> {
    if let Err(error) = validate_component_reference_data(ctx, scan) {
        let failure = XrefFailure::entry(COMPONENT_REFERENCE_ENTRY, error);
        if refuses(&failure.error) {
            return Err(failure);
        }
        unread.push(failure);
    }
    match scan.entry_bytes(REDIRECTIONS_ENTRY) {
        Ok(bytes) => parse(ctx, bytes)
            .map(|table| Some((table, XrefSource::Entry(REDIRECTIONS_ENTRY.to_owned()))))
            .map_err(|error| XrefFailure::entry(REDIRECTIONS_ENTRY, error)),
        Err(error) if error.is_fatal() => Err(XrefFailure::entry(REDIRECTIONS_ENTRY, error)),
        Err(_) => {
            let source = XrefSource::ManifestReferences;
            api_export::decode(ctx, scan)
                .map(|table| {
                    table.map(|mut table| {
                        if !scan.lists_entry(REDIRECTIONS_ENTRY) {
                            if let Some(index) = scan.lineage_members::<lineage::LineageMembers>() {
                                lineage::resolve(&mut table, index);
                            }
                        }
                        (table, source.clone())
                    })
                })
                .map_err(XrefFailure::of(source))
        }
    }
}

pub(crate) fn decode(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    unread: &mut Vec<XrefFailure>,
) -> Result<Option<XrefTable>, XrefFailure> {
    decode_with_scopes(ctx, scan, &[], unread)
}

pub(crate) fn decode_with_scopes(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    scopes: &[DesignParameterScope],
    unread: &mut Vec<XrefFailure>,
) -> Result<Option<XrefTable>, XrefFailure> {
    let Some((mut table, source)) = reference_data(ctx, scan, unread)? else {
        return Ok(None);
    };
    unread.extend(bind_occurrences(scan, &mut table, scopes).map_err(XrefFailure::of(source))?);
    Ok(Some(table))
}

fn ordinal_at(position: usize) -> Result<u32, CodecError> {
    u32::try_from(position).map_err(|_| {
        CodecError::malformed(format_args!(
            "F3D external-reference ordinal {position} exceeds u32"
        ))
    })
}

fn parse(ctx: &DecodeContext<'_>, bytes: &[u8]) -> Result<XrefTable, CodecError> {
    let text = std::str::from_utf8(bytes).map_err(|error| {
        CodecError::malformed(format_args!(
            "{REDIRECTIONS_ENTRY} is not valid JSON: {error}"
        ))
    })?;
    let parsed: RedirectionsJson = ctx
        .parse_json(text, "parse F3D redirections JSON")
        .map_err(|error| {
            let CodecError::Malformed(error) = error else {
                return error;
            };
            CodecError::malformed(format_args!(
                "{REDIRECTIONS_ENTRY} is not valid JSON: {error}"
            ))
        })?;
    if parsed.name != "RedirectionsStream" {
        return Err(redirections_error(format_args!(
            "name must be RedirectionsStream"
        )));
    }
    if parsed.schema_version != 0 {
        let message = format!(
            "F3D {REDIRECTIONS_ENTRY}: unsupported schema-version {}",
            parsed.schema_version
        );
        return Err(CodecError::NotImplemented(message));
    }
    if parsed.designs.is_empty() {
        return Err(redirections_error(
            "designs must contain the document entry",
        ));
    }
    let mut designs: Vec<XrefDesign> = Vec::new();
    let mut identity_losses = Vec::new();
    for (ordinal, design) in parsed.designs.into_iter().enumerate() {
        let target_file_name = required_text(
            design.target_file_name,
            format_args!("designs[{ordinal}].targetFileName"),
        )?;
        let id = format!("f3d:xref:design#{ordinal}");
        let incoming = XrefDesign {
            id,
            ordinal: ordinal_at(ordinal)?,
            file_version: design.file_version,
            target_file_name,
            display_name: design.display_name,
            lineage_urn: design.lineage_urn,
            version_urn: design.version_urn,
        };
        if let Some(existing) = designs
            .iter_mut()
            .find(|existing| existing.target_file_name == incoming.target_file_name)
        {
            let name = message_name(existing.target_file_name.as_str(), std::iter::empty());
            if existing.file_version != incoming.file_version {
                identity_losses.push(F3dLossCode::XrefArchiveIdentityDisagrees.note(format!(
                    "{name}: conflicting design file_version values {} and {}; keeping the first design row",
                    existing.file_version, incoming.file_version
                )));
            }
            for (field, stored, other) in [
                (
                    "display_name",
                    &mut existing.display_name,
                    incoming.display_name,
                ),
                (
                    "lineage_urn",
                    &mut existing.lineage_urn,
                    incoming.lineage_urn,
                ),
                (
                    "version_urn",
                    &mut existing.version_urn,
                    incoming.version_urn,
                ),
            ] {
                let present = |value: &str| (!value.trim().is_empty()).then(|| value.to_owned());
                let mut merged = present(stored);
                match merge_identity_value(&mut merged, present(&other)) {
                    Ok(()) => {
                        if let Some(value) = merged {
                            *stored = value;
                        }
                    }
                    Err(_) => identity_losses.push(F3dLossCode::XrefArchiveIdentityDisagrees.note(format!(
                        "{name}: conflicting design {field} values {stored:?} and {other:?}; keeping the first design row"
                    ))),
                }
            }
            continue;
        }
        designs.push(incoming);
    }
    let references = match parsed.references {
        ReferencesJson::List(references) if !references.is_empty() => references,
        ReferencesJson::List(_) => {
            return Err(redirections_error(
                "references must be {} when the document has no outgoing references",
            ));
        }
        ReferencesJson::Leaf {} => Vec::new(),
    };
    let mut admitted_references = Vec::new();
    let mut derived_references = Vec::new();
    for (ordinal, reference) in references.into_iter().enumerate() {
        match reference {
            ReferenceJson::Xref(fields) => admitted_references.push(fields.into_record(ordinal)?),
            ReferenceJson::Derived(fields) => {
                derived_references.push(fields.into_derived(ordinal)?);
            }
        }
    }
    Ok(XrefTable {
        designs,
        references: admitted_references,
        derived_references,
        identity_losses,
        ..Default::default()
    })
}

/// The document type that `Properties.dat` states (spec §1.2).
pub(crate) fn document_type(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
) -> Result<DocumentType, CodecError> {
    if !scan.lists_entry(PROPERTIES_ENTRY) {
        return Ok(DocumentType::NotStated);
    }
    match read_docstruct(ctx, scan) {
        Ok(Some(docstruct)) => Ok(DocumentType::Stated(docstruct)),
        Ok(None) => Ok(DocumentType::NotStated),
        Err(error) if error.is_fatal() => Err(error),
        Err(error) => Ok(DocumentType::Unreadable(error)),
    }
}

fn read_docstruct(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
) -> Result<Option<Docstruct>, CodecError> {
    let mut view = View::over_retained(scan.entry_bytes(PROPERTIES_ENTRY)?);
    let payload = view
        .u32_le()
        .and_then(|count| usize::try_from(count).ok())
        .and_then(|count| view.take(count))
        .ok_or_else(|| properties_error("the payload ends before its byte count"))?;
    if payload.is_empty() {
        return Ok(None);
    }
    let text = std::str::from_utf8(payload).map_err(properties_error)?;
    let value = ctx
        .parse_json_value(text, "parse F3D properties JSON")
        .map_err(|error| match error {
            CodecError::Malformed(error) => properties_error(error),
            error => error,
        })?;
    let properties = value
        .as_object()
        .ok_or_else(|| properties_error("the payload is not a JSON object"))?;
    let Some(docstruct) = properties.get("docstruct") else {
        return Ok(None);
    };
    let doc_type = docstruct
        .get("type")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| properties_error("docstruct states no type string"))?
        .to_owned();
    Ok(Some(Docstruct {
        doc_type,
        subtype: docstruct.get("subtype").cloned(),
    }))
}

pub(crate) fn properties_error(message: impl std::fmt::Display) -> CodecError {
    CodecError::malformed(format_args!("{PROPERTIES_ENTRY}: {message}"))
}

/// Gives up `Properties.dat` for `error`. An entry that the container scan
/// gave up is given up once.
pub(crate) fn give_up_properties(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    error: CodecError,
) -> Result<Option<GivenUpPart>, CodecError> {
    let cause = Cause::Unreadable.of(&error);
    scan.give_up_entry(ctx, PROPERTIES_ENTRY, cause, error)
}

pub(crate) fn document_kind(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    table: Option<&XrefTable>,
    model_body_maps_empty: bool,
) -> Result<DocumentKind, CodecError> {
    if table.is_none_or(|table| table.references.is_empty()) {
        return Ok(DocumentKind::Model);
    }
    if model_body_maps_empty {
        return Ok(DocumentKind::Assembly);
    }
    if crate::container::design_breps(scan).next().is_some() {
        return Ok(DocumentKind::Model);
    }
    Ok(match document_type(ctx, scan)? {
        DocumentType::NotStated => DocumentKind::Assembly,
        DocumentType::Stated(docstruct) if docstruct.doc_type == "assembly-design" => {
            DocumentKind::Assembly
        }
        DocumentType::Stated(_) => DocumentKind::Model,
        DocumentType::Unreadable(_) => DocumentKind::AssumedAssembly,
    })
}

pub(crate) fn file_name(path: &str) -> Option<&str> {
    let bytes = path.as_bytes();
    let mut last = None;
    let mut start = 0;
    let mut at = 0;
    while at < bytes.len() {
        let width = match &bytes[at..] {
            [b'/' | b'\\', ..] => 1,
            [b'%', b'2', b'F' | b'f', ..]
            | [b'%', b'5', b'C' | b'c', ..]
            | [b'%', b'3', b'A' | b'a', ..] => 3,
            _ => {
                at = at.checked_add(1)?;
                continue;
            }
        };
        if at > start {
            last = Some(&path[start..at]);
        }
        at = at.checked_add(width)?;
        start = at;
    }
    if start < path.len() {
        Some(&path[start..])
    } else {
        last
    }
}

/// The file name of `path` in quotes, as a message prints text of the file,
/// with a digest where a path of `known` has the same file name.
pub(crate) fn message_name<'k>(path: &str, known: impl IntoIterator<Item = &'k str>) -> String {
    let component = file_name(path);
    let name = component.map_or_else(
        || "unnamed reference".to_owned(),
        |name| format!("{name:?}"),
    );
    if known
        .into_iter()
        .any(|other| other != path && file_name(other) == component)
    {
        let digest = Sha256Digest::digest(path.as_bytes());
        format!("{name} ({:.6})", digest.as_str())
    } else {
        name
    }
}

impl XrefTable {
    pub(crate) fn paths(&self) -> impl Iterator<Item = &str> {
        self.references
            .iter()
            .map(|reference| reference.relative_path.as_str())
            .chain(
                self.derived_references
                    .iter()
                    .map(|reference| reference.relative_path.as_str()),
            )
    }

    pub(crate) fn message_name(&self, path: &str) -> String {
        message_name(path, self.paths())
    }
}

pub(crate) fn design_for<'a>(
    table: &'a XrefTable,
    reference: &XrefReference,
) -> Option<&'a XrefDesign> {
    table
        .designs
        .iter()
        .find(|design| design.target_file_name == reference.relative_path)
}

pub(crate) fn merge_identity_value<T: Clone + PartialEq>(
    stored: &mut Option<T>,
    incoming: Option<T>,
) -> Result<(), (T, T)> {
    match (stored.as_ref(), incoming) {
        (Some(previous), Some(value)) if previous != &value => Err((previous.clone(), value)),
        (None, value) => {
            *stored = value;
            Ok(())
        }
        _ => Ok(()),
    }
}

pub(crate) fn document_identity(design: &XrefDesign) -> ExternalDocument {
    ExternalDocument {
        document_id: cadmpeg_core::text::NonBlankString::new(design.lineage_urn.clone()),
        version: cadmpeg_core::text::NonBlankString::new(design.version_urn.clone()),
        ..ExternalDocument::default()
    }
}

pub(crate) struct ExternalOccurrenceProjection {
    pub(crate) definitions: Vec<ProductDefinition>,
    pub(crate) occurrences: Vec<Occurrence>,
    pub(crate) placements: Vec<(
        cadmpeg_ir::ids::OccurrenceId,
        Option<cadmpeg_ir::ids::OccurrenceId>,
    )>,
    pub(crate) at_current_pose: std::collections::BTreeSet<cadmpeg_ir::ids::OccurrenceId>,
    pub(crate) losses: Vec<cadmpeg_ir::report::loss::LossNote>,
}

pub(crate) fn document_definition_id(path: &str) -> cadmpeg_ir::ids::ProductDefinitionId {
    cadmpeg_ir::ids::ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "xref", "document"),
        cadmpeg_ir::ids::IdentityKey::encode_segment(path),
    )
}

pub(crate) fn is_document_definition(definition: &cadmpeg_ir::ids::ProductDefinitionId) -> bool {
    definition.as_str().contains("xref:document#")
}

pub(crate) fn has_projected_placement(
    reference: &XrefReference,
    occurrences: &[Occurrence],
) -> bool {
    occurrences.iter().any(|occurrence| {
        occurrence
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str)
            == Some(reference.id.as_str())
    })
}

pub(crate) const IDENTITY_ROWS: [[f64; 4]; 4] = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

/// The matrix of a placement; one that stores no matrix is the identity.
pub(crate) fn pose_rows(transform: Option<impl Into<[[f64; 4]; 4]>>) -> [[f64; 4]; 4] {
    transform.map_or(IDENTITY_ROWS, Into::into)
}

pub(crate) enum InsertReferenceMatch<'a> {
    None,
    One(&'a XrefReference),
    Ambiguous(Vec<&'a XrefReference>),
}

impl<'a> InsertReferenceMatch<'a> {
    pub(crate) fn unique(self) -> Option<&'a XrefReference> {
        match self {
            Self::One(reference) => Some(reference),
            Self::None | Self::Ambiguous(_) => None,
        }
    }
}

fn single_match(matches: Vec<&XrefReference>) -> InsertReferenceMatch<'_> {
    match matches.len() {
        0 => InsertReferenceMatch::None,
        1 => InsertReferenceMatch::One(matches[0]),
        _ => InsertReferenceMatch::Ambiguous(matches),
    }
}

pub(crate) fn component_insert_scope_reference<'a>(
    references: impl IntoIterator<Item = &'a XrefReference>,
    scope: &cadmpeg_f3d_native::records::feature::scope::DesignParameterScope,
) -> InsertReferenceMatch<'a> {
    let stream = cadmpeg_f3d_native::ids::native_stream(&scope.id)
        .unwrap_or(cadmpeg_f3d_native::ids::DEFAULT_STREAM);
    if let Some(construction) = scope.component_insert_construction() {
        return component_insert_reference(references, stream, construction);
    }
    let Some(carrier) = scope
        .component_insert_placement()
        .and_then(|placement| placement.carrier_record_index)
        .map(u64::from)
    else {
        return InsertReferenceMatch::None;
    };
    let matches = references
        .into_iter()
        .filter(|reference| {
            reference.placement_source.as_ref().is_some_and(|source| {
                source.stream == stream && source.carrier_record_index == carrier
            })
        })
        .collect();
    single_match(matches)
}

pub(crate) fn component_insert_reference<'a>(
    references: impl IntoIterator<Item = &'a XrefReference>,
    stream: &str,
    construction: &DesignComponentInsertConstruction,
) -> InsertReferenceMatch<'a> {
    let kept_placement = construction
        .placement
        .as_ref()
        .is_some_and(|placement| placement.carrier_offset.is_none());
    let matches = references
        .into_iter()
        .filter(|reference| {
            reference.neutron_role.as_str() == construction.neutron_role
                && reference.placement_source.as_ref().is_some_and(|source| {
                    source.stream == stream
                        && source.carrier_record_index
                            == u64::from(construction.carrier_record_index)
                })
                && (kept_placement
                    || placements_agree(
                        pose_rows(reference.transform),
                        construction.transform().rows(),
                    )
                    || legacy_carrier_kept_moved_pose(reference, construction))
        })
        .collect();
    single_match(matches)
}

fn legacy_carrier_kept_moved_pose(
    reference: &XrefReference,
    construction: &DesignComponentInsertConstruction,
) -> bool {
    let Some(source) = &reference.placement_source else {
        return false;
    };
    let Some(details) = legacy_attributed_placement_details(&source.frame_bytes) else {
        return false;
    };
    let kept = pose_rows(details.transform);
    details.carrier_record_index == u64::from(construction.carrier_record_index)
        && details.role.eq_str(construction.neutron_role.as_str())
        && pose_rows(reference.transform) == kept
}

pub(crate) fn unique_occurrence<'a>(
    reference: &XrefReference,
    occurrences: &'a [Occurrence],
) -> Option<&'a Occurrence> {
    let mut matches = occurrences.iter().filter(|occurrence| {
        is_document_definition(&occurrence.prototype)
            && occurrence
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
                == Some(reference.id.as_str())
    });
    let occurrence = matches.next()?;
    matches.next().is_none().then_some(occurrence)
}

fn bind_occurrences(
    scan: &ContainerScan,
    table: &mut XrefTable,
    scopes: &[DesignParameterScope],
) -> Result<Vec<XrefFailure>, CodecError> {
    let mut streams = Vec::new();
    let mut unread = Vec::new();
    for entry in scan
        .entries
        .iter()
        .filter(|entry| scan.is_design_stream(entry, ContainerRole::Bulkstream))
    {
        let OccurrenceRecords {
            bytes,
            serializer_magic,
            carriers,
            placements,
            failures,
            metadata_missing,
        } = match occurrence_records(scan, &entry.name) {
            Ok(records) => records,
            Err(failure) if refuses(&failure.error) => return Err(failure.error),
            Err(failure) => {
                unread.push(failure);
                continue;
            }
        };
        table.placement_metadata_missing |= metadata_missing;
        let poses = carriers
            .iter()
            .filter_map(|record| bytes.get(record.offset..record.end))
            .filter_map(|body| component_path_pose(body, serializer_magic))
            .collect::<Vec<_>>();
        let contained = carriers
            .iter()
            .filter_map(|record| bytes.get(record.offset..record.end))
            .filter_map(|body| contained_component_path_pose(body, serializer_magic))
            .collect::<Vec<_>>();
        let owned = carriers
            .iter()
            .filter_map(|record| bytes.get(record.offset..record.end))
            .filter_map(|body| owned_component_path_pose(body, serializer_magic))
            .collect::<Vec<_>>();
        let nested = carriers
            .iter()
            .filter_map(|record| bytes.get(record.offset..record.end))
            .filter_map(|body| nested_contained_component_path_pose(body, serializer_magic))
            .collect::<Vec<_>>();

        streams.push((
            placements,
            failures,
            cadmpeg_f3d_native::ids::native_scope(&entry.name),
            (poses, contained, owned, nested),
        ));
    }
    let mut expanded = Vec::new();
    let roles = table
        .references
        .iter()
        .map(|reference| reference.neutron_role.as_str())
        .collect::<HashSet<_>>();
    let unbound_legacy_placements = streams
        .iter()
        .flat_map(|(placements, _, _, _)| placements)
        .filter(|placement| {
            legacy_external_placement_details(&placement.frame_bytes).is_some()
                && !placement
                    .link_names
                    .iter()
                    .any(|name| roles.contains(name.as_str()))
        })
        .map(|placement| OccurrencePlacementFailure {
            carrier_record_index: Some(placement.carrier_record_index),
            link_names: placement.link_names.clone(),
            pose_unstated: false,
        })
        .collect();
    let mut unbound_nested_poses = streams
        .iter()
        .flat_map(|(_, _, stream, (_, _, _, nested))| {
            nested
                .iter()
                .map(move |pose| (stream.clone(), pose.carrier_record_index))
        })
        .collect::<std::collections::BTreeSet<_>>();
    let mut placement_overrides = Vec::new();
    let mut ambiguous_current_poses = Vec::new();
    for reference in &table.references {
        let mut occurrences = Vec::new();
        for (placements, _, stream, (poses, contained, owned, nested)) in &streams {
            let direct = select_component_insert_transforms(
                scopes.iter().filter_map(|scope| {
                    let stream = cadmpeg_f3d_native::ids::native_stream(&scope.id)?;
                    let construction = scope.component_insert_construction()?;
                    Some((stream, construction))
                }),
                stream,
                &reference.neutron_role,
            );
            let (selected, structured_count) =
                occurrence_transforms_with_precedence(direct, placements, &reference.neutron_role);
            if structured_count != 0 {
                placement_overrides.push(PlacementOverride {
                    ordinal: reference.ordinal,
                    count: structured_count,
                });
            }
            for placement in selected {
                let pose = match current_pose(poses, &placement, &reference.neutron_role) {
                    CurrentPose::One(pose) => Some(pose),
                    CurrentPose::None => None,
                    CurrentPose::Ambiguous(carriers) => {
                        ambiguous_current_poses.push((placement.carrier_record_index, carriers));
                        None
                    }
                };
                let contained = contained
                    .iter()
                    .filter(|pose| {
                        pose.placement_record_index == placement.carrier_record_index
                            && cross_document_carrier_matches(
                                &pose.role,
                                pose.legacy_identity,
                                reference.neutron_role.as_str(),
                                &placement.frame_bytes,
                            )
                    })
                    .filter_map(|pose| {
                        Some(cadmpeg_f3d_native::records::xref::XrefContainedPose {
                            carrier_record_index: pose.carrier_record_index,
                            frame_bytes: pose.frame_bytes.clone().into(),
                            contained_record_index: pose.contained_record_index,
                            owner_record_indices: pose.owner_record_indices.clone(),
                            transform: pose
                                .transform
                                .map(XrefPlacementTransform::try_from)
                                .transpose()
                                .ok()?,
                        })
                    })
                    .collect::<Vec<_>>();
                let owned = owned
                    .iter()
                    .filter(|pose| {
                        pose.placement_record_index == placement.carrier_record_index
                            && pose.names(reference.neutron_role.as_str(), &placement.frame_bytes)
                    })
                    .filter_map(|pose| {
                        Some(cadmpeg_f3d_native::records::xref::XrefOwnedPose {
                            carrier_record_index: pose.carrier_record_index,
                            frame_bytes: pose.frame_bytes.clone().into(),
                            owner_record_indices: pose.owner_record_indices.clone(),
                            transform: pose
                                .transform
                                .map(XrefPlacementTransform::try_from)
                                .transpose()
                                .ok()?,
                            superseded: false,
                        })
                    })
                    .collect::<Vec<_>>();
                let nested = nested
                    .iter()
                    .filter(|pose| {
                        pose.placement_record_index == placement.carrier_record_index
                            && cross_document_carrier_matches(
                                &pose.role,
                                None,
                                reference.neutron_role.as_str(),
                                &placement.frame_bytes,
                            )
                    })
                    .filter_map(|pose| {
                        Some(cadmpeg_f3d_native::records::xref::XrefNestedContainedPose {
                            carrier_record_index: pose.carrier_record_index,
                            frame_bytes: pose.frame_bytes.clone().into(),
                            path_record_indices: pose.path_record_indices.clone(),
                            owner_record_indices: pose.owner_record_indices.clone(),
                            transform: pose
                                .transform
                                .map(XrefPlacementTransform::try_from)
                                .transpose()
                                .ok()?,
                            superseded: false,
                        })
                    })
                    .collect::<Vec<_>>();
                for pose in &nested {
                    unbound_nested_poses.remove(&(stream.clone(), pose.carrier_record_index));
                }
                occurrences.push((placement, stream.clone(), pose, (contained, owned, nested)));
            }
        }
        if occurrences.is_empty() {
            expanded.push(reference.clone());
            continue;
        }
        let keep_reference_id = table.derived_references.is_empty()
            && occurrences.len() == 1
            && states_control_one(&occurrences[0].0.frame_bytes);
        for (
            occurrence_ordinal,
            (
                placement,
                stream,
                current_pose,
                (contained_poses, owned_poses, nested_contained_poses),
            ),
        ) in occurrences.into_iter().enumerate()
        {
            let occurrence_id = if keep_reference_id {
                reference.id.clone()
            } else {
                format!(
                    "f3d:xref:reference#{}-occurrence-{occurrence_ordinal}",
                    reference.ordinal
                )
            };
            expanded.push(XrefReference {
                id: occurrence_id,
                occurrence_ordinal: ordinal_at(occurrence_ordinal)?,
                placement_source: Some(XrefPlacementSource {
                    frame_bytes: placement.frame_bytes.into(),
                    stream,
                    occurrence_guid: placement.occurrence_guid,
                    carrier_record_index: placement.carrier_record_index,
                    owner: placement.owner,
                }),
                transform: placement
                    .transform
                    .map(XrefPlacementTransform::try_from)
                    .transpose()
                    .map_err(CodecError::NotImplemented)?,
                current_pose,
                contained_poses,
                nested_contained_poses,
                owned_poses,
                ..reference.clone()
            });
        }
    }
    let taken = expanded
        .iter()
        .filter_map(|reference| reference.placement_source.as_ref())
        .filter(|source| stores_insertion_frame(&source.frame_bytes))
        .map(|source| (source.stream.clone(), source.carrier_record_index))
        .collect::<HashSet<_>>();
    for (_, failures, stream, _) in streams {
        for failure in failures {
            let frame = failure
                .carrier_record_index
                .map(|record| (stream.clone(), record))
                .filter(|frame| failure.pose_unstated && taken.contains(frame));
            match frame {
                Some(frame) => {
                    table.unnamed_insertion_frames.insert(frame);
                }
                None => table.placement_failures.push(failure),
            }
        }
    }
    table.references = expanded;
    table.unbound_legacy_placements = unbound_legacy_placements;
    table.unbound_nested_poses = unbound_nested_poses;
    table.placement_overrides = placement_overrides;
    table.ambiguous_current_poses = ambiguous_current_poses;
    Ok(unread)
}

struct OccurrenceRecords<'a> {
    bytes: &'a [u8],
    serializer_magic: Option<u32>,
    carriers: Vec<IndexedRecord>,
    placements: Vec<OccurrencePlacement>,
    failures: Vec<OccurrencePlacementFailure>,
    metadata_missing: bool,
}

fn occurrence_records<'a>(
    scan: &ContainerScan<'a>,
    entry: &str,
) -> Result<OccurrenceRecords<'a>, XrefFailure> {
    let in_stream = |error| XrefFailure::entry(entry, error);
    let bytes = scan.entry_bytes(entry).map_err(in_stream)?;
    let meta_entry = scan.paired_meta(entry);
    let (serializer_magic, headers, carriers, posed) = if let Some(meta_entry) = meta_entry {
        let in_meta = |error| XrefFailure::entry(&meta_entry.name, error);
        let meta = scan.parsed_metastream(&meta_entry.name).map_err(in_meta)?;
        let meta_bytes = scan.entry_bytes(&meta_entry.name).map_err(in_meta)?;
        let serializer_magic =
            crate::metastream::serializer_magic(meta_bytes, &meta_entry.name).map_err(in_meta)?;
        let index = RecordIndex::new(bytes, &meta).map_err(in_stream)?;
        (
            Some(serializer_magic),
            typed_occurrence_placement_records(&index),
            component_path_records(&index).map_err(in_stream)?,
            operation_table_targets(&index),
        )
    } else {
        (None, Vec::new(), Vec::new(), HashSet::new())
    };
    let (placements, mut failures) = occurrence_placements_with_failures(
        bytes,
        &headers,
        serializer_magic,
        None::<&HashSet<usize>>,
        Some(&posed),
    )
    .map_err(in_stream)?;
    let posed_placements = carriers
        .iter()
        .filter_map(|record| bytes.get(record.offset..record.end))
        .filter_map(|body| posed_placement(body, serializer_magic))
        .collect::<HashSet<_>>();
    retain_unnamed(&mut failures, &posed_placements);
    Ok(OccurrenceRecords {
        bytes,
        serializer_magic,
        carriers,
        placements,
        failures,
        metadata_missing: meta_entry.is_none(),
    })
}

fn posed_placement(body: &[u8], serializer_magic: Option<u32>) -> Option<u64> {
    two_element_path(body, serializer_magic).map(|path| path.placement_record_index)
}

fn retain_unnamed(failures: &mut Vec<OccurrencePlacementFailure>, posed_placements: &HashSet<u64>) {
    failures.retain(|failure| {
        !failure.pose_unstated
            || failure
                .carrier_record_index
                .is_none_or(|placement| !posed_placements.contains(&placement))
    });
}

enum CurrentPose {
    None,
    One(cadmpeg_f3d_native::records::xref::XrefCurrentPose),
    Ambiguous(Vec<u64>),
}

fn current_pose(
    poses: &[ComponentPathPose],
    placement: &OccurrencePlacement,
    role: &str,
) -> CurrentPose {
    let matching = poses
        .iter()
        .filter(|pose| {
            pose.placement_record_index == placement.carrier_record_index
                && match pose.legacy_target {
                    Some(target) => legacy_placement_target(&placement.frame_bytes) == Some(target),
                    None => pose.role == role,
                }
        })
        .collect::<Vec<_>>();
    let pose = match matching.as_slice() {
        [] => return CurrentPose::None,
        [pose] => pose,
        many => {
            return CurrentPose::Ambiguous(
                many.iter().map(|pose| pose.carrier_record_index).collect(),
            );
        }
    };
    let Ok(transform) = pose
        .transform
        .map(XrefPlacementTransform::try_from)
        .transpose()
    else {
        return CurrentPose::None;
    };
    CurrentPose::One(cadmpeg_f3d_native::records::xref::XrefCurrentPose {
        carrier_record_index: pose.carrier_record_index,
        frame_bytes: pose.frame_bytes.clone().into(),
        transform,
        last_operation_record_index: None,
        superseded: false,
    })
}

fn select_component_insert_transforms<'a, I>(
    constructions: I,
    stream: &str,
    role: &str,
) -> Vec<(u64, [[f64; 4]; 4])>
where
    I: IntoIterator<Item = (&'a str, &'a DesignComponentInsertConstruction)>,
{
    constructions
        .into_iter()
        .filter(|(construction_stream, construction)| {
            *construction_stream == stream
                && construction.neutron_role == role
                && !construction.carrier_moved
        })
        .map(|(_, construction)| {
            (
                u64::from(construction.carrier_record_index),
                construction.transform().rows(),
            )
        })
        .collect::<Vec<_>>()
}

/// The placements of `role`, each carrier of `direct` once, and the number of
/// stored placements that state a transform of `direct` again.
fn occurrence_transforms_with_precedence(
    direct: Vec<(u64, [[f64; 4]; 4])>,
    placements: &[OccurrencePlacement],
    role: &str,
) -> (Vec<OccurrencePlacement>, usize) {
    let mut selected = Vec::new();
    let mut overridden = HashSet::new();
    for placement in placements
        .iter()
        .filter(|placement| placement.link_names.iter().any(|name| name == role))
    {
        let mut placement = placement.clone();
        let mut stated = direct
            .iter()
            .filter(|(carrier, _)| *carrier == placement.carrier_record_index)
            .map(|(_, transform)| *transform)
            .peekable();
        let first = stated.peek().is_none() || overridden.insert(placement.carrier_record_index);
        if stated.any(|transform| placements_agree(pose_rows(placement.transform), transform)) {
            placement.transform = Some(pose_rows(placement.transform));
        }
        if first {
            selected.push(placement);
        }
    }
    let repeated = placements
        .iter()
        .filter(|placement| placement.link_names.iter().any(|name| name == role))
        .filter(|placement| {
            direct
                .iter()
                .filter(|(carrier, _)| *carrier == placement.carrier_record_index)
                .any(|(_, transform)| placements_agree(pose_rows(placement.transform), *transform))
        })
        .count();
    for (carrier_record_index, transform) in direct {
        if overridden.insert(carrier_record_index) {
            selected.push(OccurrencePlacement {
                frame_bytes: Vec::new(),
                occurrence_guid: None,
                carrier_record_index,
                owner: None,
                link_names: vec![role.to_owned()],
                transform: Some(transform),
            });
        }
    }
    (selected, repeated)
}

fn operation_table_targets(index: &RecordIndex<'_>) -> HashSet<u64> {
    operation_pose::direct_table_targets(
        index
            .typed("Fusion", operation_pose::TYPE_GUID)
            .iter()
            .map(|record| (record.design_type.version, record.members)),
    )
}

fn typed_occurrence_placement_records(index: &RecordIndex<'_>) -> Vec<IndexedRecord> {
    typed_records(index, "Component", OCCURRENCE_PLACEMENT_TYPE_GUID)
}

fn component_paths<'a>(index: &RecordIndex<'a>) -> impl Iterator<Item = (usize, &'a [u8])> {
    let stream_end = index.frames().last().map(|frame| frame.end);
    index
        .typed("CommonData", COMPONENT_PATH_TYPE_GUID)
        .into_iter()
        .map(move |record| {
            let body = record.members;
            let closed = (Some(record.frame.member_end) == stream_end)
                .then(|| component_path_len(body))
                .flatten();
            (record.frame.start, &body[..closed.unwrap_or(body.len())])
        })
}

fn component_path_records(index: &RecordIndex<'_>) -> Result<Vec<IndexedRecord>, CodecError> {
    component_paths(index)
        .map(|(offset, body)| {
            let end = offset
                .checked_add(body.len())
                .ok_or_else(|| CodecError::malformed("F3D component path record end overflow"))?;
            Ok(IndexedRecord { offset, end })
        })
        .collect()
}

fn component_path_len(body: &[u8]) -> Option<usize> {
    let (_, at) = occurrence_path_members(body)?;
    let placement = at.checked_add(1)?;
    let mut lengths = std::collections::BTreeSet::new();
    for magic in SERIALIZER_READINGS {
        for identity_marker in [true, false] {
            let Some((_, tail)) = placement_matrix_end(
                body,
                placement,
                identity_marker,
                decode_matrix::<ComponentPathTransform>,
            ) else {
                continue;
            };
            if let Some((len, _)) = placement_tail_end(body, tail, magic, false) {
                if body
                    .get(..len)
                    .and_then(component_path_closing_chain)
                    .is_some_and(|chain| chain.closings_name_records)
                {
                    lengths.insert(len);
                }
            }
        }
    }
    let len = lengths.pop_first()?;
    lengths.is_empty().then_some(len)
}

fn typed_records(index: &RecordIndex<'_>, module: &str, type_guid: &str) -> Vec<IndexedRecord> {
    index
        .typed(module, type_guid)
        .into_iter()
        .map(|record| IndexedRecord {
            offset: record.frame.start,
            end: record.frame.member_end,
        })
        .collect()
}

fn component_path_bodies<'a>(index: &RecordIndex<'a>) -> impl Iterator<Item = &'a [u8]> {
    component_paths(index).map(|(_, body)| body)
}

#[derive(Debug)]
struct IndexedRecord {
    offset: usize,
    end: usize,
}

#[cfg(test)]
fn indexed_records(bytes: &[u8]) -> Vec<IndexedRecord> {
    let mut records: Vec<IndexedRecord> = Vec::new();
    for at in bytes
        .len()
        .checked_sub(11)
        .into_iter()
        .flat_map(|last| 0..last)
    {
        if View::u32_le_at(bytes, at) != Some(3) {
            continue;
        }
        let Some(tag) = bytes.get(at + 4..at + 7) else {
            continue;
        };
        if !tag.iter().all(u8::is_ascii_digit) || bytes.get(at + 7..at + 15).is_none() {
            continue;
        }
        if let Some(previous) = records.last_mut() {
            previous.end = at;
        }

        records.push(IndexedRecord {
            offset: at,
            end: bytes.len(),
        });
    }
    records
}

/// One occurrence-placement record: the target path it names and the transform
/// it places that path at
/// ([spec §1.4](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#14-external-references)
/// "**Placement.**").
#[derive(Debug, Clone, PartialEq)]
struct OccurrencePlacement {
    frame_bytes: Vec<u8>,
    occurrence_guid: Option<cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText>,
    carrier_record_index: u64,
    owner: Option<XrefLocalOwner>,
    link_names: Vec<String>,
    transform: Option<[[f64; 4]; 4]>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OccurrencePlacementFailure {
    pub(crate) carrier_record_index: Option<u64>,
    pub(crate) link_names: Vec<String>,
    pub(crate) pose_unstated: bool,
}

#[cfg(test)]
fn occurrence_placements(
    bytes: &[u8],
    records: &[IndexedRecord],
    serializer_magic: Option<u32>,
) -> Vec<OccurrencePlacement> {
    occurrence_placements_filtered(bytes, records, serializer_magic, None)
}

#[cfg(test)]
fn occurrence_placements_filtered(
    bytes: &[u8],
    records: &[IndexedRecord],
    serializer_magic: Option<u32>,
    typed_offsets: Option<&HashSet<usize>>,
) -> Vec<OccurrencePlacement> {
    occurrence_placements_with_failures(
        bytes,
        records,
        serializer_magic,
        typed_offsets,
        None::<&HashSet<u64>>,
    )
    .expect("test placement parse")
    .0
}

fn occurrence_placements_with_failures<S1: std::hash::BuildHasher, S2: std::hash::BuildHasher>(
    bytes: &[u8],
    records: &[IndexedRecord],
    serializer_magic: Option<u32>,
    typed_offsets: Option<&HashSet<usize, S1>>,
    posed: Option<&HashSet<u64, S2>>,
) -> Result<(Vec<OccurrencePlacement>, Vec<OccurrencePlacementFailure>), CodecError> {
    let mut placements = Vec::new();
    let mut failures = Vec::new();
    for record in records
        .iter()
        .filter(|record| typed_offsets.is_none_or(|offsets| offsets.contains(&record.offset)))
    {
        let Some(body) = bytes.get(record.offset..record.end) else {
            continue;
        };
        if lp_ascii_strict(body, root_instance::INSTANCE_NAME_LENGTH, 0..=256)
            .is_some_and(|(name, _)| name.as_bytes() == ROOT_INSTANCE_NAME)
            || occurrence_path_elements(body).is_some_and(|(names, _, _)| names.is_empty())
        {
            continue;
        }
        let unposed = posed.is_some_and(|posed| {
            stores_insertion_frame(body)
                && View::u64_le_at(body, 7).is_none_or(|record| !posed.contains(&record))
        });
        let placement = occurrence_placement(body, serializer_magic)?;
        if placement.is_none() || unposed {
            let link_names = occurrence_path(body)
                .map(|(names, _)| names)
                .or_else(|| {
                    legacy_occurrence_role(body)
                        .or_else(|| legacy_closing_role(body))
                        .map(|role| vec![role.to_string()])
                })
                .unwrap_or_default();
            failures.push(OccurrencePlacementFailure {
                carrier_record_index: View::u64_le_at(body, 7),
                link_names,
                pose_unstated: placement.is_some(),
            });
        }
        placements.extend(placement);
    }
    Ok((placements, failures))
}

fn occurrence_placement(
    body: &[u8],
    serializer_magic: Option<u32>,
) -> Result<Option<OccurrencePlacement>, CodecError> {
    let Some(carrier_record_index) = View::u64_le_at(body, 7) else {
        return Ok(None);
    };
    if let Some(details) = legacy_attributed_placement_details(body) {
        return Ok(Some(legacy_external_placement(body, details)));
    }
    if legacy_occurrence_placement(body).is_none() || compact_legacy_placement(body) {
        if let Some(details) = compact_legacy_placement_details(body) {
            return Ok(Some(legacy_external_placement(body, details)));
        }
    }
    if let Some((role, transform)) = legacy_occurrence_placement(body) {
        let role = role.to_string();
        let link_names = [role].into_iter().collect::<Vec<_>>();
        return Ok(Some(OccurrencePlacement {
            frame_bytes: body.to_vec(),
            occurrence_guid: None,
            carrier_record_index,
            owner: None,
            link_names,
            transform,
        }));
    }
    if let Some(placement) = repeated_target_occurrence_placement(body)? {
        return Ok(Some(placement));
    }
    if let Some(placement) = modern_occurrence_placement(body, serializer_magic) {
        return Ok(Some(placement));
    }
    let Some(record_index) = View::u32_le_at(body, 7) else {
        return Ok(None);
    };
    let Some(identity) = grouped_component_insert_identity(body, 0, body.len(), record_index)
    else {
        return Ok(None);
    };
    let link_names = vec![identity.role.to_string()];
    Ok(Some(OccurrencePlacement {
        frame_bytes: Vec::new(),
        occurrence_guid: None,
        carrier_record_index: u64::from(record_index),
        owner: None,
        link_names,
        transform: None,
    }))
}

fn repeated_target_occurrence_placement(
    body: &[u8],
) -> Result<Option<OccurrencePlacement>, CodecError> {
    Ok(
        repeated_target_occurrence_placement_details(body)?.map(|details| OccurrencePlacement {
            frame_bytes: body.to_vec(),
            carrier_record_index: details.carrier_record_index,
            occurrence_guid: Some(details.occurrence_guid),
            owner: Some(details.owner),
            link_names: details.link_names,
            transform: details.transform.map(|(_, matrix)| matrix),
        }),
    )
}

struct RepeatedTargetPlacementDetails {
    occurrence_guid: cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText,
    occurrence_guid_offset: usize,
    carrier_record_index: u64,
    owner: XrefLocalOwner,
    link_names: Vec<String>,
    role: String,
    role_offset: usize,
    transform: Option<(usize, [[f64; 4]; 4])>,
}

pub(crate) fn placement_source_matches(reference: &XrefReference) -> Result<bool, CodecError> {
    let Some(source) = &reference.placement_source else {
        return Ok(true);
    };
    if let Some(details) = legacy_external_placement_details(&source.frame_bytes) {
        return Ok(
            source.occurrence_guid.as_ref() == Some(&details.occurrence_guid)
                && details.role.eq_str(reference.neutron_role.as_str())
                && pose_rows(reference.transform) == pose_rows(details.transform)
                && source.carrier_record_index == details.carrier_record_index
                && source.owner.as_ref().is_some_and(|owner| {
                    owner.target == details.owner && owner.type_guid.is_none()
                }),
        );
    }
    if let Some((role, _, transform)) = legacy_occurrence_placement_details(&source.frame_bytes) {
        return Ok(source.occurrence_guid.is_none()
            && source.owner.is_none()
            && role.eq_str(reference.neutron_role.as_str())
            && View::u64_le_at(&source.frame_bytes, 7) == Some(source.carrier_record_index)
            && pose_rows(reference.transform) == pose_rows(transform.map(|(_, matrix)| matrix)));
    }
    let Some(guid) = source.occurrence_guid.as_ref() else {
        return Ok(source.frame_bytes.is_empty());
    };
    Ok(
        repeated_target_occurrence_placement_details(&source.frame_bytes)?.is_some_and(|details| {
            details.occurrence_guid == *guid
                && details.carrier_record_index == source.carrier_record_index
                && source.owner.as_ref() == Some(&details.owner)
        }),
    )
}

pub(crate) fn current_pose_matches(reference: &XrefReference) -> bool {
    let Some(current) = &reference.current_pose else {
        return true;
    };
    let Some(source) = &reference.placement_source else {
        return false;
    };
    if current.superseded
        && (source.owner.is_none() || !own_path_chain_is_placement(&current.frame_bytes))
    {
        return false;
    }
    readings(&current.frame_bytes, component_path_pose).any(|pose| {
        pose.carrier_record_index == current.carrier_record_index
            && pose.placement_record_index == source.carrier_record_index
            && match pose.legacy_target {
                Some(target) => legacy_placement_target(&source.frame_bytes) == Some(target),
                None => pose.role == reference.neutron_role.as_str(),
            }
            && pose.transform == current.transform.map(XrefPlacementTransform::rows)
    })
}

pub(crate) fn legacy_placement_metadata_native(source: &XrefPlacementSource) -> bool {
    legacy_external_placement_details(&source.frame_bytes).is_some()
}

pub(crate) fn grounded_to_parent(reference: &XrefReference) -> Option<bool> {
    let source = reference.placement_source.as_ref()?;
    legacy_external_placement_details(&source.frame_bytes)?.grounded_to_parent
}

pub(crate) fn instance_ordinal(reference: &XrefReference) -> Option<u32> {
    let source = reference.placement_source.as_ref()?;
    legacy_external_placement_details(&source.frame_bytes).map(|details| details.ordinal)
}

struct LegacyExternalPlacementDetails<'a> {
    carrier_record_index: u64,
    ordinal: u32,
    occurrence_guid: cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText,
    occurrence_guid_offset: usize,
    owner: u64,
    role: Utf16View<'a>,
    role_offset: usize,
    transform: Option<[[f64; 4]; 4]>,
    transform_offset: Option<usize>,
    lead: usize,
    ordinal_prefix: Option<u8>,
    grounded_to_parent: Option<bool>,
    leading_null_discriminator_assumed: bool,
    leading_target_differs_assumed: bool,
}

fn legacy_external_placement(
    body: &[u8],
    details: LegacyExternalPlacementDetails<'_>,
) -> OccurrencePlacement {
    OccurrencePlacement {
        frame_bytes: body.to_vec(),
        occurrence_guid: Some(details.occurrence_guid),
        carrier_record_index: details.carrier_record_index,
        owner: Some(XrefLocalOwner {
            target: details.owner,
            type_guid: None,
        }),
        link_names: vec![details.role.to_string()],
        transform: details.transform,
    }
}

pub(crate) fn legacy_placement_path_assumptions(body: &[u8]) -> Vec<F3dLossCode> {
    let Some(details) = legacy_external_placement_details(body) else {
        return Vec::new();
    };
    let mut codes = Vec::new();
    if details.leading_null_discriminator_assumed {
        codes.push(F3dLossCode::XrefPlacementLeadingNullDiscriminatorAssumed);
    }
    if details.leading_target_differs_assumed {
        codes.push(F3dLossCode::XrefPlacementLeadingTargetDiffersAssumed);
    }
    if details.ordinal_prefix == Some(1) {
        codes.push(F3dLossCode::XrefPlacementOrdinalPrefixOneAssumed);
    }
    codes
}

/// The attributed or compact legacy external placement of `body`, in the
/// precedence of [`occurrence_placement`]: a frame that the legacy typed
/// grammar also closes is the typed placement (DR-1077).
fn legacy_external_placement_details(body: &[u8]) -> Option<LegacyExternalPlacementDetails<'_>> {
    legacy_attributed_placement_details(body).or_else(|| {
        (legacy_occurrence_placement_details(body).is_none() || compact_legacy_placement(body))
            .then(|| compact_legacy_placement_details(body))
            .flatten()
    })
}

fn legacy_external_placement_prefix(body: &[u8]) -> Option<LegacyOccurrenceTarget<'_>> {
    let tag_units = usize::try_from(legacy_prefix::CLASS_TAG_LENGTH_VALUE).ok()?;
    let (tag, _) = lp_ascii_strict(body, legacy_prefix::CLASS_TAG_LENGTH, tag_units..=tag_units)?;
    if !tag.as_bytes().iter().all(u8::is_ascii_digit)
        || View::u32_le_at(body, legacy_prefix::INSTANCE_NAME_LENGTH)?
            != legacy_prefix::INSTANCE_NAME_LENGTH_VALUE
        || body.get(legacy_prefix::PATH_MARKER) != Some(&legacy_prefix::PATH_MARKER_VALUE)
        || View::u32_le_at(body, legacy_prefix::PATH_COUNT)? != legacy_prefix::PATH_COUNT_VALUE
    {
        return None;
    }
    let mut target_end = legacy_prefix::TARGET_REFERENCE;
    let first = take_legacy_occurrence_reference(body, &mut target_end)?;
    if target_end != legacy_prefix::PATH_DISCRIMINATOR
        || first.entity == 0
        || first.source_occurrence_identity == 0
        || !first.type_guid.eq_ignore_ascii_case(COMPONENT_GUID)
    {
        return None;
    }
    View::u32_le_at(body, legacy_prefix::PATH_DISCRIMINATOR)?;
    Some(first)
}

fn compact_legacy_placement_details(body: &[u8]) -> Option<LegacyExternalPlacementDetails<'_>> {
    let first = legacy_external_placement_prefix(body)?;
    let mut at = legacy_prefix::LEN;
    let attributes = match *body.get(at)? {
        0 => {
            at = at.checked_add(1)?;
            false
        }
        1 => {
            if View::u32_le_at(body, at.checked_add(1)?)? != 0 {
                return None;
            }
            at = at.checked_add(legacy_empty_attributes::LEN)?;
            true
        }
        _ => return None,
    };
    compact_legacy_members(body, &first, at, None).or_else(|| {
        let at = attributes
            .then(|| object_prelude::end(body, &first, at))
            .flatten()
            .unwrap_or(at);
        let prefix = *body.get(at).filter(|prefix| **prefix <= 1)?;
        compact_legacy_members(body, &first, at.checked_add(1)?, Some(prefix))
    })
}

fn compact_legacy_members<'a>(
    body: &'a [u8],
    first: &LegacyOccurrenceTarget<'_>,
    at: usize,
    ordinal_prefix: Option<u8>,
) -> Option<LegacyExternalPlacementDetails<'a>> {
    let mut at = at;
    let ordinal = View::u32_le_at(body, at).filter(|ordinal| *ordinal != 0)?;
    at = at.checked_add(4)?;
    let (metadata_guid, next) = lp_utf16_bounded_view(body, at, 36..=36, Utf16Controls::Allow)?;
    if !metadata_guid.is_guid_relaxed() {
        return None;
    }
    at = next;
    let occurrence_guid_offset = at.checked_add(4)?;
    let (occurrence_guid, next) = lp_utf16_bounded_view(body, at, 36..=36, Utf16Controls::Allow)?;
    let occurrence_guid = occurrence_guid.to_string().try_into().ok()?;
    at = next;
    if body.get(at) != Some(&0) {
        return None;
    }
    at = at.checked_add(1)?;
    let repeated = take_legacy_occurrence_reference(body, &mut at)?;
    if !first.names_same(&repeated) {
        return None;
    }
    let (transform, next) =
        placement_matrix_end(body, at, true, decode_matrix::<XrefPlacementTransform>)?;
    let transform_offset = transform.is_some().then(|| at.checked_add(1)).flatten();
    at = next;
    if View::u32_le_at(body, at)? != 0 {
        return None;
    }
    at = at.checked_add(4)?;
    let role_offset = at.checked_add(4)?;
    let (role, next) = lp_utf16_bounded_view(body, at, 1..=256, Utf16Controls::Allow)?;
    at = next;
    if body.get(at) != Some(&0) {
        return None;
    }
    at = at.checked_add(1)?;
    let Reference::Local {
        target: owner,
        inline_type_guid: None,
    } = take_reference(body, &mut at)?
    else {
        return None;
    };
    (owner != 0 && at == body.len()).then_some(LegacyExternalPlacementDetails {
        carrier_record_index: View::u64_le_at(body, legacy_prefix::ENTITY)?,
        ordinal,
        occurrence_guid,
        occurrence_guid_offset,
        owner,
        role,
        role_offset,
        transform,
        transform_offset,
        lead: 0,
        ordinal_prefix,
        grounded_to_parent: None,
        leading_null_discriminator_assumed: false,
        leading_target_differs_assumed: false,
    })
}

fn legacy_attributed_placement_details(body: &[u8]) -> Option<LegacyExternalPlacementDetails<'_>> {
    legacy_attributed_placement_generation(body, false)
        .or_else(|| legacy_attributed_placement_generation(body, true))
        .or_else(|| legacy_leading_path_placement_details(body))
}

fn legacy_leading_path_placement_details(
    body: &[u8],
) -> Option<LegacyExternalPlacementDetails<'_>> {
    let count = usize::try_from(View::u32_le_at(body, legacy_prefix::PATH_COUNT)?).ok()?;
    let max_count = LEADING_PATH_ELEMENTS_MAX.checked_add(1)?;
    if !(2..=max_count).contains(&count) {
        return None;
    }
    let mut at = legacy_prefix::TARGET_REFERENCE;
    let mut elements = Vec::with_capacity(count);
    for _ in 0..count {
        let start = at;
        let target = match *body.get(at)? {
            0 => {
                at = at.checked_add(1)?;
                None
            }
            _ => Some(take_legacy_occurrence_reference(body, &mut at)?),
        };
        let discriminator = View::u32_le_at(body, at)?;
        at = at.checked_add(4)?;
        elements.push((start, target, discriminator));
    }
    let (last_start, last, _) = elements.pop()?;
    let last = last?;
    let leading_null_discriminator_assumed = elements
        .iter()
        .any(|(_, element, discriminator)| element.is_none() && *discriminator != u32::MAX);
    let leading_target_differs_assumed = elements.iter().any(|(_, element, _)| {
        element.as_ref().is_some_and(|element| {
            element.entity != last.entity
                || element.source_occurrence_identity != last.source_occurrence_identity
                || !element.type_guid.eq_ignore_ascii_case(last.type_guid)
        })
    });
    let lead = last_start.checked_sub(legacy_prefix::TARGET_REFERENCE)?;
    let mut single = body.get(..legacy_prefix::PATH_COUNT)?.to_vec();
    single.extend_from_slice(&legacy_prefix::PATH_COUNT_VALUE.to_le_bytes());
    single.extend_from_slice(body.get(last_start..)?);
    let details = legacy_attributed_placement_generation(&single, false)
        .or_else(|| legacy_attributed_placement_generation(&single, true))?;
    let role_offset = details.role_offset.checked_add(lead)?;
    let units = usize::try_from(legacy_identity_tail::ROLE_LENGTH_VALUE).ok()?;
    Some(LegacyExternalPlacementDetails {
        carrier_record_index: details.carrier_record_index,
        ordinal: details.ordinal,
        occurrence_guid: details.occurrence_guid,
        occurrence_guid_offset: details.occurrence_guid_offset.checked_add(lead)?,
        owner: details.owner,
        role: lp_utf16_bounded_view(
            body,
            role_offset.checked_sub(4)?,
            units..=units,
            Utf16Controls::Allow,
        )?
        .0,
        role_offset,
        transform: details.transform,
        transform_offset: match details.transform_offset {
            Some(offset) => Some(offset.checked_add(lead)?),
            None => None,
        },
        lead,
        ordinal_prefix: None,
        grounded_to_parent: details.grounded_to_parent,
        leading_null_discriminator_assumed,
        leading_target_differs_assumed,
    })
}

const LEADING_PATH_ELEMENTS_MAX: usize = 8;

fn legacy_attributed_placement_generation(
    body: &[u8],
    leading_placement: bool,
) -> Option<LegacyExternalPlacementDetails<'_>> {
    use crate::layout::pathless_attributed_external_placement_prefix as pathless;
    let first = legacy_external_placement_prefix(body);
    let prefix_len = if first.is_some() {
        legacy_prefix::LEN
    } else {
        let (tag, _) = lp_ascii_strict(body, 0, 3..=3)?;
        if !tag.as_bytes().iter().all(u8::is_ascii_digit)
            || body.get(pathless::EMPTY_NAME..pathless::LEN)? != [0; 5]
        {
            return None;
        }
        pathless::LEN
    };
    let properties = legacy_placement_properties(body, prefix_len)?;
    let members_start = properties.end();
    let leading_len = if leading_placement {
        let flag_at = members_start.checked_add(legacy_members::METADATA_GUID_LENGTH)?;
        let (_, end) =
            placement_matrix_end(body, flag_at, true, decode_matrix::<XrefPlacementTransform>)?;
        end.checked_sub(flag_at)?
    } else {
        0
    };
    let member_offset = |offset: usize| {
        offset.checked_add(if offset >= legacy_members::METADATA_GUID_LENGTH {
            leading_len
        } else {
            0
        })
    };
    let members_len = legacy_members::LEN.checked_add(leading_len)?;
    let tail_start = members_start.checked_add(members_len)?;
    let members = body.get(members_start..tail_start)?;
    let control = View::u16_le_at(members, legacy_members::CONTROL)?;
    let ordinal = View::u32_le_at(members, legacy_members::ORDINAL)?;
    if (control != legacy_members::CONTROL_VALUE
        && control != legacy_identity_control::CONTROL_VALUE)
        || ordinal == 0
        || members.get(member_offset(legacy_members::REFERENCE_SEPARATOR)?)
            != Some(&legacy_members::REFERENCE_SEPARATOR_VALUE)
    {
        return None;
    }
    for (offset, units) in [
        (
            member_offset(legacy_members::METADATA_GUID_LENGTH)?,
            legacy_members::METADATA_GUID_LENGTH_VALUE,
        ),
        (
            member_offset(legacy_members::TRACKING_GUID_LENGTH)?,
            legacy_members::TRACKING_GUID_LENGTH_VALUE,
        ),
    ] {
        let units = usize::try_from(units).ok()?;
        if !lp_utf16_bounded_view(members, offset, units..=units, Utf16Controls::Allow)?
            .0
            .is_guid_relaxed()
        {
            return None;
        }
    }
    let mut reference_end = member_offset(legacy_members::METADATA_REFERENCE)?;
    if !matches!(
        take_reference(members, &mut reference_end)?,
        Reference::CrossSegment { target, inline_type_guid: None, .. } if target != 0
    ) || reference_end != member_offset(legacy_members::REFERENCE_SEPARATOR)?
    {
        return None;
    }
    let mut repeated_end = member_offset(legacy_members::REPEATED_TARGET_REFERENCE)?;
    let repeated = take_legacy_occurrence_reference(members, &mut repeated_end)?;
    if repeated_end != member_offset(legacy_members::IDENTITY_FLAG)?
        || repeated.entity == 0
        || repeated.source_occurrence_identity == 0
        || !repeated.type_guid.eq_ignore_ascii_case(COMPONENT_GUID)
        || first.as_ref().is_some_and(|first| {
            repeated.entity != first.entity
                || repeated.source_occurrence_identity != first.source_occurrence_identity
                || !repeated.type_guid.eq_ignore_ascii_case(first.type_guid)
        })
    {
        return None;
    }
    let tail = body.get(tail_start..)?;
    let (tail, identity_tail_start, transform) =
        match *members.get(member_offset(legacy_members::IDENTITY_FLAG)?)? {
            1 => (tail, tail_start, None),
            0 if tail.len() == legacy_matrix_tail::LEN => (
                tail.get(legacy_matrix_tail::ZERO..)?,
                tail_start.checked_add(legacy_matrix_tail::ZERO)?,
                Some(decode_matrix::<XrefPlacementTransform>(
                    tail,
                    legacy_matrix_tail::MATRIX,
                )?),
            ),
            _ => return None,
        };
    if tail.len() != legacy_identity_tail::LEN
        || View::u32_le_at(tail, legacy_identity_tail::ZERO)? != legacy_identity_tail::ZERO_VALUE
        || tail.get(legacy_identity_tail::SEPARATOR) != Some(&legacy_identity_tail::SEPARATOR_VALUE)
    {
        return None;
    }
    let role_units = usize::try_from(legacy_identity_tail::ROLE_LENGTH_VALUE).ok()?;
    let (role, _) = lp_utf16_bounded_view(
        tail,
        legacy_identity_tail::ROLE_LENGTH,
        role_units..=role_units,
        Utf16Controls::Allow,
    )?;
    if !role.is_guid_relaxed() {
        return None;
    }
    let mut owner_end = legacy_identity_tail::OWNER_MARKER;
    let Reference::Local {
        target: owner,
        inline_type_guid: None,
    } = take_reference(tail, &mut owner_end)?
    else {
        return None;
    };
    if owner == 0 || owner_end != tail.len() {
        return None;
    }
    let tracking_units = usize::try_from(legacy_members::TRACKING_GUID_LENGTH_VALUE).ok()?;
    let tracking_offset = member_offset(legacy_members::TRACKING_GUID_LENGTH)?;
    let occurrence_guid_offset = members_start.checked_add(tracking_offset)?.checked_add(4)?;
    let role_offset = identity_tail_start
        .checked_add(legacy_identity_tail::ROLE_LENGTH)?
        .checked_add(4)?;
    let transform_offset = match transform {
        Some(_) => Some(tail_start.checked_add(legacy_matrix_tail::MATRIX)?),
        None => None,
    };
    Some(LegacyExternalPlacementDetails {
        carrier_record_index: View::u64_le_at(body, legacy_prefix::ENTITY)?,
        ordinal,
        occurrence_guid: lp_utf16_bounded_view(
            members,
            tracking_offset,
            tracking_units..=tracking_units,
            Utf16Controls::Allow,
        )?
        .0
        .to_string()
        .try_into()
        .ok()?,
        occurrence_guid_offset,
        owner,
        role,
        role_offset,
        transform,
        transform_offset,
        lead: 0,
        ordinal_prefix: None,
        grounded_to_parent: Some(control == legacy_identity_control::CONTROL_VALUE),
        leading_null_discriminator_assumed: false,
        leading_target_differs_assumed: false,
    })
}

pub(crate) struct AttributedInsertCarrier {
    pub(crate) role: String,
    pub(crate) role_offset: usize,
    pub(crate) transform_offset: Option<usize>,
    pub(crate) occurrence_key: cadmpeg_f3d_native::records::identity::Located<
        cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText,
    >,
}

pub(crate) fn attributed_component_insert_carrier(
    bytes: &[u8],
    carrier_at: usize,
    relation_at: usize,
    carrier_record_index: u32,
) -> Option<AttributedInsertCarrier> {
    let details = legacy_attributed_placement_details(bytes.get(carrier_at..relation_at)?)?;
    if details.carrier_record_index != u64::from(carrier_record_index) {
        return None;
    }
    Some(AttributedInsertCarrier {
        role: details.role.to_string(),
        role_offset: carrier_at.checked_add(details.role_offset)?,
        transform_offset: match details.transform_offset {
            Some(offset) => Some(carrier_at.checked_add(offset)?),
            None => None,
        },
        occurrence_key: cadmpeg_f3d_native::records::identity::Located {
            value: details.occurrence_guid,
            offset: cadmpeg_core::decode::u64_from_index(
                carrier_at.checked_add(details.occurrence_guid_offset)?,
            ),
        },
    })
}

fn states_control_one(body: &[u8]) -> bool {
    legacy_attributed_placement_details(body)
        .and_then(|details| legacy_prefix::LEN.checked_add(details.lead))
        .and_then(|at| legacy_placement_properties(body, at))
        .filter(|properties| properties.count() != 0)
        .and_then(|properties| properties.end().checked_add(legacy_members::CONTROL))
        .and_then(|at| View::u16_le_at(body, at))
        == Some(legacy_identity_control::CONTROL_VALUE)
}

fn legacy_placement_properties(body: &[u8], at: usize) -> Option<PropertyBlock<'_>> {
    if body.get(at) != Some(&legacy_empty_attributes::MARKER_VALUE) {
        return None;
    }
    PropertyBlock::read(body, at)
}

macro_rules! xref_some {
    ($value:expr) => {
        match $value {
            Some(value) => value,
            None => return Ok(None),
        }
    };
}

fn repeated_target_occurrence_placement_details(
    body: &[u8],
) -> Result<Option<RepeatedTargetPlacementDetails>, CodecError> {
    use crate::layout::pathless_external_placement_prefix as pathless;
    let (mut link_names, path_target, mut at) =
        if let Some((names, target, at)) = occurrence_target_path(body) {
            (names, Some(target), at)
        } else {
            let (tag, _) = xref_some!(lp_ascii_strict(body, 0, 3..=3));
            if !tag.as_bytes().iter().all(u8::is_ascii_digit) {
                return Ok(None);
            }
            if body
                .get(pathless::EMPTY_NAME..pathless::CONTROL)
                .is_none_or(|bytes| bytes.iter().any(|byte| *byte != 0))
            {
                return Ok(None);
            }
            (Vec::new(), None, pathless::CONTROL)
        };
    let control = xref_some!(View::u32_le_at(body, at));
    if control == 0 || (path_target.is_none() && control != pathless::CONTROL_VALUE) {
        return Ok(None);
    }
    at = xref_some!(at.checked_add(4));
    let (metadata_guid, next) = xref_some!(lp_utf16_bounded(body, at, 36..=36));
    if !is_guid_relaxed(&metadata_guid) {
        return Ok(None);
    }
    let occurrence_guid_offset = xref_some!(next.checked_add(4));
    let (occurrence_guid, next) = xref_some!(lp_utf16_bounded(body, next, 36..=36));
    let occurrence_guid = xref_some!(occurrence_guid.try_into().ok());
    at = next;
    if body.get(at) == Some(&0) {
        at = xref_some!(at.checked_add(1));
    } else if path_target.is_none() {
        return Ok(None);
    }
    let repeated_start = at;
    let repeated = xref_some!(take_owned_reference(body, &mut at));
    if path_target
        .as_ref()
        .is_some_and(|target| !same_external_target(target, &repeated))
    {
        return Ok(None);
    }
    if path_target.is_none() {
        if cross_document_target(&repeated, COMPONENT_GUID).is_none() {
            return Ok(None);
        }
        link_names.push(xref_some!(repeated.link_name()).to_owned());
    }
    if repeated.target() == Some(0) {
        return Ok(None);
    }
    let role = xref_some!(repeated.link_name()).to_owned();
    let role_offset = xref_some!(reference_role_offset(body, repeated_start));
    let (matrix, next) = xref_some!(placement_matrix_end(
        body,
        at,
        true,
        decode_matrix::<XrefPlacementTransform>,
    ));
    let transform = match matrix {
        Some(matrix) => Some((xref_some!(at.checked_add(1)), matrix)),
        None => None,
    };
    at = next;
    if xref_some!(View::u32_le_at(body, at)) != 0 {
        return Ok(None);
    }
    at = xref_some!(at.checked_add(4));
    let (final_role, next) = xref_some!(lp_utf16_bounded(body, at, 0..=256));
    if final_role != role {
        return Ok(None);
    }
    at = next;
    if body.get(at) != Some(&0) {
        return Ok(None);
    }
    at = xref_some!(at.checked_add(1));
    let (target, type_guid) =
        xref_some!(xref_some!(take_owned_reference(body, &mut at)).into_local());
    Ok(
        (target != 0 && at == body.len()).then_some(RepeatedTargetPlacementDetails {
            occurrence_guid,
            occurrence_guid_offset,
            carrier_record_index: xref_some!(View::u64_le_at(body, 7)),
            owner: XrefLocalOwner { target, type_guid },
            link_names,
            transform,
            role,
            role_offset,
        }),
    )
}

fn same_external_target(
    left: &Reference<String, String>,
    right: &Reference<String, String>,
) -> bool {
    match (left, right) {
        (
            Reference::CrossDocument {
                target: a,
                segment: sa,
                asset_guid: aa,
                link_name: ra,
                version: va,
                ..
            },
            Reference::CrossDocument {
                target: b,
                segment: sb,
                asset_guid: ab,
                link_name: rb,
                version: vb,
                ..
            },
        ) => {
            a == b
                && sa == sb
                && aa.eq_ignore_ascii_case(ab)
                && left
                    .document_type()
                    .zip(right.document_type())
                    .is_some_and(|(a, b)| a.eq_ignore_ascii_case(b))
                && ra == rb
                && match (va, vb) {
                    (None, None) => true,
                    (Some((ka, ua)), Some((kb, ub))) => ka.eq_ignore_ascii_case(kb) && ua == ub,
                    _ => false,
                }
        }
        _ => false,
    }
}

fn reference_role_offset(body: &[u8], start: usize) -> Option<usize> {
    let mut at = start.checked_add(9)?;
    if View::u32_le_at(body, at) == Some(36) {
        at = lp_ascii_strict(body, at, 36..=36)?.1;
    }
    at = at.checked_add(5)?;
    at = lp_utf16_bounded_view(body, at, 0..=64, Utf16Controls::Allow)?
        .1
        .checked_add(1)?;
    if let Some((guid, end)) = lp_ascii_strict(body, at, 36..=36) {
        if cadmpeg_core::text::is_guid_hyphenated(guid) {
            at = end;
        }
    }
    at.checked_add(4)
}

pub(crate) fn repeated_target_component_insert(
    bytes: &[u8],
    carrier_at: usize,
    relation_at: usize,
    carrier_record_index: u32,
    expected: SketchPlacementMatrix,
) -> Result<Option<(String, usize, Option<usize>)>, CodecError> {
    let (role, role_offset, transform) = xref_some!(repeated_target_component_insert_carrier(
        bytes,
        carrier_at,
        relation_at,
        carrier_record_index
    )?);
    let stored = pose_rows(transform.map(|(_, matrix)| matrix));
    if !placements_agree(stored, expected.rows()) {
        return Ok(None);
    }
    Ok(Some((
        role,
        role_offset,
        transform.map(|(offset, _)| offset),
    )))
}

pub(crate) type InsertCarrierPlacement = (String, usize, Option<(usize, [[f64; 4]; 4])>);

pub(crate) fn repeated_target_component_insert_carrier(
    bytes: &[u8],
    carrier_at: usize,
    relation_at: usize,
    carrier_record_index: u32,
) -> Result<Option<InsertCarrierPlacement>, CodecError> {
    let body = xref_some!(bytes.get(carrier_at..relation_at));
    if xref_some!(View::u64_le_at(body, 7)) != u64::from(carrier_record_index) {
        return Ok(None);
    }
    let details = xref_some!(repeated_target_occurrence_placement_details(body)?);
    let role_pos = xref_some!(carrier_at.checked_add(details.role_offset));
    let transform_pos = match details.transform {
        Some((offset, matrix)) => Some((xref_some!(carrier_at.checked_add(offset)), matrix)),
        None => None,
    };
    Ok(Some((details.role, role_pos, transform_pos)))
}

pub(crate) struct GroupedInsertIdentity<'a> {
    pub(crate) role: Utf16View<'a>,
    pub(crate) role_offset: usize,
    occurrence_key: Utf16View<'a>,
    occurrence_key_offset: usize,
}

/// The role and the occurrence key of a grouped identity carrier. The class
/// tag is the row of the record type in the table of its segment, so the
/// members alone select the form (f3d.md §3.1).
pub(crate) fn grouped_component_insert_identity(
    bytes: &[u8],
    carrier_at: usize,
    relation_at: usize,
    carrier_record_index: u32,
) -> Option<GroupedInsertIdentity<'_>> {
    const ROLE_LEN: std::ops::RangeInclusive<usize> = 36..=256;
    const AFTER_ROLE_VALUE: &[u8] = &[0, 0, 0, 0, 1, 0, 0, 0];
    const MARKER_AFTER_METADATA: &[u8] = &[0, 1, 3, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0];
    const MARKER_AFTER_PLACEMENT: &[u8] = &[0, 1, 0, 0, 0, 0];
    const MARKER_AFTER_REPEATED_IDENTITY: &[u8] = &[1, 0, 0, 0, 0];
    const CLOSURE: &[u8] = &[0, 1, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0];

    let (_, after_tag) = lp_ascii_filtered_view(bytes, carrier_at, 3..=3, u8::is_ascii_digit)?;
    if after_tag != carrier_at.checked_add(7)?
        || View::u32_le_at(bytes, after_tag) != Some(carrier_record_index)
        || relation_at.checked_sub(carrier_at)? < grouped_identity_layout::LEN
        || bytes.get(carrier_at.checked_add(11)?..carrier_at.checked_add(19)?)? != [0; 8]
        || bytes.get(carrier_at.checked_add(19)?) != Some(&1)
        || bytes.get(carrier_at.checked_add(20)?..carrier_at.checked_add(24)?)? != [1, 0, 0, 0]
        || bytes.get(carrier_at.checked_add(24)?) != Some(&1)
        || bytes.get(carrier_at.checked_add(33)?) != Some(&1)
        || bytes.get(carrier_at.checked_add(34)?..carrier_at.checked_add(38)?)? != [0; 4]
    {
        return None;
    }
    let occurrence_identity = View::u64_le_at(
        bytes,
        carrier_at.checked_add(grouped_identity_layout::OCCURRENCE_IDENTITY)?,
    )?;
    let (component_guid, mut at) = lp_utf16_bounded_view(
        bytes,
        carrier_at.checked_add(grouped_identity_layout::FIRST_COMPONENT_GUID)?,
        36..=36,
        Utf16Controls::Allow,
    )?;
    if !component_guid.is_guid_relaxed() {
        return None;
    }
    if bytes.get(at) != Some(&0) {
        return None;
    }
    at = at.checked_add(1)?;
    let (type_guid, next) = lp_ascii_strict(bytes, at, 36..=36)?;
    if !is_guid_relaxed(type_guid) {
        return None;
    }
    at = next;
    let first_role_at = at;
    let (role, next) = lp_utf16_bounded_view(bytes, at, ROLE_LEN, Utf16Controls::Allow)?;
    if !role.is_guid_relaxed() && !role.is_guid_urn_role() {
        return None;
    }
    at = next;
    match (bytes.get(at..at.checked_add(2)?)?, role.len()) {
        ([0, 1], _) | ([0, 3], 36) => {}
        ([0, 4], units) if units != 36 => {}
        _ => return None,
    }
    at = at.checked_add(2)?;
    if bytes.get(at..at.checked_add(AFTER_ROLE_VALUE.len())?)? != AFTER_ROLE_VALUE {
        return None;
    }
    at = at.checked_add(AFTER_ROLE_VALUE.len())?;

    let (metadata_guid_a, next) = lp_utf16_bounded_view(bytes, at, 36..=36, Utf16Controls::Allow)?;
    if !metadata_guid_a.is_guid_relaxed() {
        return None;
    }
    at = next;
    let occurrence_key_offset = at.checked_add(4)?;
    let (occurrence_key, next) = lp_utf16_bounded_view(bytes, at, 36..=36, Utf16Controls::Allow)?;
    if !occurrence_key.is_guid_relaxed() {
        return None;
    }
    at = next;
    if bytes.get(at..at.checked_add(MARKER_AFTER_METADATA.len())?) == Some(MARKER_AFTER_METADATA) {
        at = at.checked_add(MARKER_AFTER_METADATA.len())?;
    } else {
        if bytes.get(at..at.checked_add(2)?)? != [0, 1]
            || View::u64_le_at(bytes, at.checked_add(2)?)? != occurrence_identity
        {
            return None;
        }
        at = at.checked_add(10)?;
        if bytes.get(at..at.checked_add(MARKER_AFTER_REPEATED_IDENTITY.len())?)?
            != MARKER_AFTER_REPEATED_IDENTITY
        {
            return None;
        }
        at = at.checked_add(MARKER_AFTER_REPEATED_IDENTITY.len())?;
    }

    let (repeated_component_guid, next) =
        lp_utf16_bounded_view(bytes, at, 36..=36, Utf16Controls::Allow)?;
    if !repeated_component_guid.is_guid_relaxed()
        || !repeated_component_guid.eq_ignore_ascii_case(component_guid)
    {
        return None;
    }
    at = next;
    if bytes.get(at) != Some(&0) {
        return None;
    }
    at = at.checked_add(1)?;
    let (repeated_type_guid, next) = lp_ascii_strict(bytes, at, 36..=36)?;
    if !is_guid_relaxed(repeated_type_guid) || !repeated_type_guid.eq_ignore_ascii_case(type_guid) {
        return None;
    }
    at = next;
    let (repeated_role, next) = lp_utf16_bounded_view(bytes, at, ROLE_LEN, Utf16Controls::Allow)?;
    if !repeated_role.eq_ignore_ascii_case(role) {
        return None;
    }
    at = next;
    if bytes.get(at..at.checked_add(MARKER_AFTER_PLACEMENT.len())?)? != MARKER_AFTER_PLACEMENT {
        return None;
    }
    at = at.checked_add(MARKER_AFTER_PLACEMENT.len())?;

    let (final_role, next) = lp_utf16_bounded_view(bytes, at, ROLE_LEN, Utf16Controls::Allow)?;
    if !final_role.eq_ignore_ascii_case(role) {
        return None;
    }
    at = next;
    let closure_end = at.checked_add(CLOSURE.len())?;
    if bytes.get(at..closure_end)? != CLOSURE || closure_end != relation_at {
        return None;
    }
    Some(GroupedInsertIdentity {
        role,
        role_offset: first_role_at.checked_add(4)?,
        occurrence_key,
        occurrence_key_offset,
    })
}

fn modern_occurrence_placement(
    body: &[u8],
    serializer_magic: Option<u32>,
) -> Option<OccurrencePlacement> {
    let (link_names, at) = occurrence_path(body)?;
    let ClosedPlacement { transform, .. } = placement_matrix_and_tail(body, at, serializer_magic)?;
    Some(OccurrencePlacement {
        frame_bytes: Vec::new(),
        occurrence_guid: None,
        carrier_record_index: View::u64_le_at(body, 7)?,
        owner: None,
        link_names,
        transform,
    })
}

struct ClosedPlacement {
    transform: Option<[[f64; 4]; 4]>,
    tail_offset: usize,
    closings_name_records: bool,
}

fn placement_matrix_and_tail(
    body: &[u8],
    at: usize,
    serializer_magic: Option<u32>,
) -> Option<ClosedPlacement> {
    placement_matrix_and_tail_with(
        body,
        at,
        serializer_magic,
        decode_matrix::<XrefPlacementTransform>,
        false,
    )
}

fn cross_document_carrier_matches(
    role: &str,
    legacy_identity: Option<u64>,
    reference_role: &str,
    placement_frame: &[u8],
) -> bool {
    match legacy_identity {
        Some(identity) => legacy_source_occurrence_identity(placement_frame) == Some(identity),
        None => role == reference_role,
    }
}

/// The closing of a component-path record. A stream with the current
/// serializer magic stores either the tagged form or the plain two-reference
/// form, so the plain form is the fallback.
fn component_path_closing(
    body: &[u8],
    at: usize,
    serializer_magic: Option<u32>,
    decode_matrix: MatrixDecoder,
    allow_legacy_closing: bool,
) -> Option<ClosedPlacement> {
    [serializer_magic, None].into_iter().find_map(|magic| {
        placement_matrix_and_tail_with(body, at, magic, decode_matrix, allow_legacy_closing)
    })
}

type MatrixDecoder = fn(&[u8], usize) -> Option<[[f64; 4]; 4]>;

/// The length of an identity flag and what follows it: 1 states the identity,
/// 0 is followed by a matrix.
fn identity_flag_length(flag: u8) -> Option<usize> {
    match flag {
        1 => Some(1),
        0 => Some(129),
        _ => None,
    }
}

fn placement_matrix_end(
    body: &[u8],
    at: usize,
    identity_marker: bool,
    decode_matrix: MatrixDecoder,
) -> Option<(Option<[[f64; 4]; 4]>, usize)> {
    if identity_marker {
        let end = at.checked_add(identity_flag_length(*body.get(at)?)?)?;
        let matrix = if body.get(at) == Some(&1) {
            None
        } else {
            Some(decode_matrix(body, at.checked_add(1)?)?)
        };
        Some((matrix, end))
    } else {
        let matrix = decode_matrix(body, at)?;
        Some((Some(matrix), at.checked_add(128)?))
    }
}

fn placement_matrix_and_tail_with(
    body: &[u8],
    at: usize,
    serializer_magic: Option<u32>,
    decode_matrix: MatrixDecoder,
    allow_legacy_closing: bool,
) -> Option<ClosedPlacement> {
    for identity_marker in [true, false] {
        let Some((transform, cursor)) =
            placement_matrix_end(body, at, identity_marker, decode_matrix)
        else {
            continue;
        };
        if let Some(closings_name_records) =
            placement_tail_with(body, cursor, serializer_magic, allow_legacy_closing)
        {
            return Some(ClosedPlacement {
                transform,
                tail_offset: cursor,
                closings_name_records,
            });
        }
    }
    None
}

const NUMBERED_CHAIN: u8 = 3;

pub(crate) struct ClosingOccurrenceChain<'a> {
    references: View<'a>,
    count: usize,
    closings_name_records: bool,
    /// The occurrence numbers of the form that counts no reference.
    pub(crate) numbers: Vec<u32>,
}

pub(crate) fn component_path_closing_chain(body: &[u8]) -> Option<ClosingOccurrenceChain<'_>> {
    let (_, at) = occurrence_path_members(body)?;
    if body.get(at) != Some(&0) {
        return None;
    }
    let placement = readings(body, |body, magic| {
        placement_matrix_and_tail_with(
            body,
            at.checked_add(1)?,
            magic,
            decode_matrix::<ComponentPathTransform>,
            false,
        )
    })
    .next()?;
    let mut view = View::over_retained(body);
    let (count, start) = closing_run_count(body, placement.tail_offset, 0)?;
    let mut end = start;
    for _ in 0..count {
        take_reference(body, &mut end)?;
    }
    let mut numbers = Vec::new();
    if count == 0 && body.get(end) == Some(&NUMBERED_CHAIN) {
        view.seek(end.checked_add(1)?)?;
        let count = view.u32_le()?;
        let count = view.counted(u64::from(count), size_of::<u32>())?.get();
        numbers = (0..count).map(|_| view.u32_le()).collect::<Option<_>>()?;
    }
    Some(ClosingOccurrenceChain {
        references: view.child(start, end)?,
        count,
        closings_name_records: placement.closings_name_records,
        numbers,
    })
}

pub(crate) fn component_path_names_contained(body: &[u8], placement: u64, target: u64) -> bool {
    let Some(parts) = path_parts(body) else {
        return false;
    };
    let Some(elements) = contained_elements(&parts) else {
        return false;
    };
    let TargetName::Role(role) = &elements.name else {
        return false;
    };
    parts.locals.first() == Some(&placement)
        && elements.contained_record_index == target
        && component_path_closing_chain(body)
            .is_some_and(|chain| chain.names_contained(placement, target, role))
}

impl ClosingOccurrenceChain<'_> {
    pub(crate) fn is_empty(&self) -> bool {
        self.count == 0 && self.numbers.is_empty()
    }

    /// The records that the counted references name when each is a component or
    /// an occurrence of this document.
    pub(crate) fn local_records(&self) -> Option<Vec<u64>> {
        use cadmpeg_f3d_native::records::component_path::DesignComponentPathElementKind as Kind;
        let mut at = 0;
        (0..self.count)
            .map(|_| {
                let reference = take_reference(self.references.window(), &mut at)?;
                let (target, guid) = reference.local()?;
                let admitted = Kind::Component.admits_inline_type(guid)
                    || Kind::Occurrence.admits_inline_type(guid);
                (target != 0 && admitted).then_some(target)
            })
            .collect()
    }

    pub(crate) fn to_design_closing_chain(
        &self,
    ) -> Option<cadmpeg_f3d_native::records::component_path::DesignComponentPathClosingChain> {
        use cadmpeg_f3d_native::records::component_path::DesignComponentPathClosingChain as Chain;
        if self.is_empty() {
            return None;
        }
        if !self.numbers.is_empty() {
            return Some(Chain::Numbers {
                numbers: self.numbers.clone(),
            });
        }
        Some(match self.local_records() {
            Some(records) => Chain::Records { records },
            None => Chain::Unresolved,
        })
    }

    /// The local and the contained placements of a path in chain order,
    /// outermost first. The chain names each of `locals` and then each of
    /// `contained` exactly once. It repeats the record and the document of each
    /// contained placement, and the link name of the outermost one only.
    fn nested_placements<'m>(
        &self,
        mut locals: Vec<u64>,
        mut contained: Vec<&'m PathTarget>,
    ) -> Option<(Vec<u64>, Vec<&'m PathTarget>)> {
        use cadmpeg_f3d_native::records::component_path::DesignComponentPathElementKind as Kind;
        let mut owners = Vec::new();
        let mut path = Vec::new();
        let mut at = 0;
        for _ in 0..self.count {
            let reference = take_reference(self.references.window(), &mut at)?;
            if let Some((target, guid)) = reference.local() {
                if !path.is_empty() || !Kind::Occurrence.admits_inline_type(guid) {
                    return None;
                }
                let member = locals.iter().position(|local| *local == target)?;
                owners.push(locals.swap_remove(member));
                continue;
            }
            if !reference
                .document_type()
                .is_some_and(|guid| guid.eq_ignore_ascii_case(OCCURRENCE_PLACEMENT_TYPE_GUID))
            {
                return None;
            }
            let Reference::CrossDocument {
                target,
                asset_guid,
                link_name,
                ..
            } = &reference
            else {
                return None;
            };
            let member = contained.iter().position(|placement| {
                placement.entity == *target
                    && (placement.document.as_deref())
                        .is_some_and(|document| asset_guid.eq_str(document))
                    && (!path.is_empty()
                        || matches!(&placement.name, TargetName::Role(role) if link_name.eq_str(role)))
            })?;
            path.push(contained.swap_remove(member));
        }
        (locals.is_empty() && contained.is_empty()).then_some((owners, path))
    }

    fn names_contained(&self, placement: u64, target: u64, role: &str) -> bool {
        if self.count != 2 {
            return false;
        }
        let mut at = 0;
        if !matches!(take_reference(self.references.window(), &mut at), Some(Reference::Local { target, inline_type_guid }) if target == placement && inline_type_guid.is_none_or(|guid| guid.eq_ignore_ascii_case(OCCURRENCE_PLACEMENT_TYPE_GUID)))
        {
            return false;
        }
        let Some(reference) = take_reference(self.references.window(), &mut at) else {
            return false;
        };
        matches!(&reference, Reference::CrossDocument { target: record, link_name, .. } if *record == target && reference.document_type().is_some_and(|guid| guid.eq_ignore_ascii_case(OCCURRENCE_PLACEMENT_TYPE_GUID)) && link_name.eq_str(role))
    }
}

/// The current pose that a `CommonData` component-path carrier stores for one
/// occurrence placed at the document root
/// ([spec §1.4](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#14-external-references)).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ComponentPathPose {
    pub(crate) carrier_record_index: u64,
    pub(crate) placement_record_index: u64,
    pub(crate) role: String,
    pub(crate) legacy_target: Option<(u64, u64)>,
    pub(crate) transform: Option<[[f64; 4]; 4]>,
    pub(crate) frame_bytes: Vec<u8>,
}

/// What names a target of another document: the role of its link, or in older
/// records the source occurrence identity.
#[derive(Clone, PartialEq, Eq)]
enum TargetName {
    Role(String),
    Identity(u64),
}

impl TargetName {
    fn into_role_and_identity(self) -> (String, Option<u64>) {
        match self {
            Self::Role(role) => (role, None),
            Self::Identity(identity) => (String::new(), Some(identity)),
        }
    }
}

struct PathTarget {
    entity: u64,
    /// The asset that a qualified target states.
    document: Option<String>,
    name: TargetName,
    type_guid: Option<String>,
    /// The number of local members in front of this one.
    locals_before: usize,
}

impl PathTarget {
    fn is(&self, type_guid: &str) -> bool {
        self.entity != 0
            && (self.type_guid.as_deref()).is_some_and(|guid| guid.eq_ignore_ascii_case(type_guid))
    }
}

/// The members of a component path that names another document: the targets
/// there and the local occurrences, each in stored order.
struct PathParts {
    targets: Vec<PathTarget>,
    locals: Vec<u64>,
    legacy: bool,
    end: usize,
}

fn path_parts(body: &[u8]) -> Option<PathParts> {
    let mut parts = PathParts {
        targets: Vec::new(),
        locals: Vec::new(),
        legacy: false,
        end: 0,
    };
    if let Some((members, end)) = occurrence_path_members(body) {
        parts.end = end;
        for (member, _) in members {
            if let Some(local) = typed_local_placement(&member) {
                parts.locals.push(local);
            } else {
                let document = match &member {
                    Reference::CrossDocument { asset_guid, .. } => Some(asset_guid.clone()),
                    _ => None,
                };
                parts.targets.push(PathTarget {
                    entity: member.target()?,
                    document,
                    name: TargetName::Role(member.link_name()?.to_owned()),
                    type_guid: member.document_type().map(str::to_owned),
                    locals_before: parts.locals.len(),
                });
            }
        }
        return Some(parts);
    }
    let (members, end) = legacy_occurrence_path_members(body)?;
    parts.legacy = true;
    parts.end = end;
    for member in members {
        match member {
            LegacyPathMember::Local(local) => parts.locals.push(local),
            LegacyPathMember::Legacy(target) => parts.targets.push(PathTarget {
                entity: target.entity,
                document: None,
                name: TargetName::Identity(target.source_occurrence_identity),
                type_guid: Some(target.type_guid.to_owned()),
                locals_before: parts.locals.len(),
            }),
        }
    }
    Some(parts)
}

/// A path of one target in another document and one local occurrence.
struct TwoElementPath {
    placement_record_index: u64,
    target: PathTarget,
    chain_owners: Option<Vec<u64>>,
    transform: Option<[[f64; 4]; 4]>,
}

fn two_element_path(body: &[u8], serializer_magic: Option<u32>) -> Option<TwoElementPath> {
    let parts = path_parts(body)?;
    let (Ok([target]), &[placement_record_index]) =
        (<[_; 1]>::try_from(parts.targets), parts.locals.as_slice())
    else {
        return None;
    };
    let names_component = target.is(COMPONENT_GUID);
    if (parts.legacy && !names_component) || body.get(parts.end) != Some(&0) {
        return None;
    }
    let closed = component_path_closing(
        body,
        parts.end.checked_add(1)?,
        serializer_magic,
        decode_matrix::<XrefPlacementTransform>,
        false,
    )?;
    Some(TwoElementPath {
        placement_record_index,
        target,
        chain_owners: names_component
            .then(|| closing_chain_owners(body, closed.tail_offset, placement_record_index))
            .flatten(),
        transform: closed.transform,
    })
}

fn closing_chain_owners(body: &[u8], tail_offset: usize, placement: u64) -> Option<Vec<u64>> {
    match closing_local_prefix(body, tail_offset)?.as_slice() {
        [owners @ .., last] if *last == placement => Some(owners.iter().rev().copied().collect()),
        _ => None,
    }
}

pub(crate) fn own_path_chain_is_placement(body: &[u8]) -> bool {
    readings(body, two_element_path)
        .any(|path| path.chain_owners.is_some_and(|owners| owners.is_empty()))
}

pub(crate) fn component_path_pose(
    body: &[u8],
    serializer_magic: Option<u32>,
) -> Option<ComponentPathPose> {
    let path = two_element_path(body, serializer_magic)?;
    if path.chain_owners.is_some_and(|owners| !owners.is_empty()) {
        return None;
    }
    Some(ComponentPathPose {
        carrier_record_index: View::u64_le_at(body, 7)?,
        placement_record_index: path.placement_record_index,
        legacy_target: match path.target.name {
            TargetName::Role(_) => None,
            TargetName::Identity(identity) => Some((path.target.entity, identity)),
        },
        role: path.target.name.into_role_and_identity().0,
        transform: path.transform,
        frame_bytes: body.to_vec(),
    })
}

pub(crate) fn legacy_placement_target(body: &[u8]) -> Option<(u64, u64)> {
    if let Some(lead) = legacy_external_placement_details(body).map(|details| details.lead) {
        let mut at = legacy_prefix::TARGET_REFERENCE.checked_add(lead)?;
        let target = take_legacy_occurrence_reference(body, &mut at)?;
        return Some((target.entity, target.source_occurrence_identity));
    }
    legacy_occurrence_placement_details(body)?;
    legacy_occurrence_prefix(body, false)?.target
}

pub(crate) fn legacy_source_occurrence_identity(body: &[u8]) -> Option<u64> {
    legacy_placement_target(body).map(|(_, identity)| identity)
}

/// The world pose that a `CommonData` component-path carrier stores for an
/// occurrence inside an external occurrence
/// ([spec §1.4](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#14-external-references)).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ContainedPathPose {
    pub(crate) carrier_record_index: u64,
    pub(crate) role: String,
    pub(crate) legacy_identity: Option<u64>,
    pub(crate) component_record_index: u64,
    pub(crate) contained_record_index: u64,
    pub(crate) placement_record_index: u64,
    pub(crate) owner_record_indices: Vec<u64>,
    pub(crate) transform: Option<[[f64; 4]; 4]>,
    pub(crate) frame_bytes: Vec<u8>,
}

pub(crate) fn contained_component_path_pose(
    body: &[u8],
    serializer_magic: Option<u32>,
) -> Option<ContainedPathPose> {
    let parts = path_parts(body)?;
    let elements = contained_elements(&parts)?;
    let (closed, (placement_record_index, owner_record_indices)) =
        parts.closing(body, serializer_magic)?;
    let (role, legacy_identity) = elements.name.into_role_and_identity();
    Some(ContainedPathPose {
        carrier_record_index: View::u64_le_at(body, 7)?,
        role,
        legacy_identity,
        component_record_index: elements.component_record_index,
        contained_record_index: elements.contained_record_index,
        placement_record_index,
        owner_record_indices,
        transform: closed.transform,
        frame_bytes: body.to_vec(),
    })
}

/// The world pose that a `CommonData` component-path carrier stores for an
/// occurrence two or more placements inside an external occurrence
/// ([spec §1.4](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#14-external-references)).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct NestedContainedPathPose {
    pub(crate) carrier_record_index: u64,
    /// The occurrence role of the outermost contained placement.
    pub(crate) role: String,
    pub(crate) placement_record_index: u64,
    /// The contained placement records, outermost first.
    pub(crate) path_record_indices: Vec<u64>,
    /// The local occurrence carriers that hold the placement, innermost first.
    pub(crate) owner_record_indices: Vec<u64>,
    pub(crate) transform: Option<[[f64; 4]; 4]>,
    pub(crate) frame_bytes: Vec<u8>,
}

/// The elements of the path stand in any order; the closing occurrence chain
/// orders the placements.
pub(crate) fn nested_contained_component_path_pose(
    body: &[u8],
    serializer_magic: Option<u32>,
) -> Option<NestedContainedPathPose> {
    let parts = path_parts(body)?;
    let (components, contained) = parts
        .targets
        .iter()
        .partition::<Vec<_>, _>(|target| target.is(COMPONENT_GUID));
    if parts.legacy
        || components.len() != 1
        || contained.len() < 2
        || !(contained.iter()).all(|target| target.is(OCCURRENCE_PLACEMENT_TYPE_GUID))
    {
        return None;
    }
    let closed = parts.closed(body, serializer_magic)?;
    let (mut owner_record_indices, path) =
        component_path_closing_chain(body)?.nested_placements(parts.locals.clone(), contained)?;
    let placement_record_index = owner_record_indices.pop()?;
    owner_record_indices.reverse();
    let TargetName::Role(role) = &path.first()?.name else {
        return None;
    };
    Some(NestedContainedPathPose {
        carrier_record_index: View::u64_le_at(body, 7)?,
        role: role.clone(),
        placement_record_index,
        path_record_indices: path.iter().map(|placement| placement.entity).collect(),
        owner_record_indices,
        transform: closed.transform,
        frame_bytes: body.to_vec(),
    })
}

#[derive(Clone, Copy)]
enum LegacyPathMember<'a> {
    Local(u64),
    Legacy(LegacyOccurrenceTarget<'a>),
}

fn take_nonzero_legacy_reference<'a>(
    body: &'a [u8],
    at: &mut usize,
) -> Option<LegacyOccurrenceTarget<'a>> {
    let mut cursor = *at;
    let target = take_legacy_occurrence_reference(body, &mut cursor)?;
    if target.entity == 0 || target.source_occurrence_identity == 0 {
        return None;
    }
    *at = cursor;
    Some(target)
}

fn component_path_header(
    body: &[u8],
    count_range: std::ops::RangeInclusive<usize>,
) -> Option<(&str, usize, usize)> {
    let (_, after_tag) = lp_ascii_strict(body, 0, 3..=3)?;
    let (name, mut at) = lp_ascii_strict(body, after_tag.checked_add(8)?, 0..=256)?;
    if body.get(at) != Some(&1) {
        return None;
    }
    at = at.checked_add(1)?;
    let count = usize::try_from(View::u32_le_at(body, at)?).ok()?;
    count_range
        .contains(&count)
        .then_some((name, count, at.checked_add(4)?))
}

fn legacy_occurrence_path_members(body: &[u8]) -> Option<(Vec<LegacyPathMember<'_>>, usize)> {
    let (_, count, mut at) = component_path_header(body, 2..=4096)?;
    let mut members = Vec::with_capacity(count);
    let mut has_legacy = false;
    for _ in 0..count {
        if let Some(target) = take_nonzero_legacy_reference(body, &mut at) {
            has_legacy = true;
            members.push(LegacyPathMember::Legacy(target));
        } else {
            let local = typed_local_placement(&take_owned_reference(body, &mut at)?)?;
            members.push(LegacyPathMember::Local(local));
        }
        View::u32_le_at(body, at)?;
        at = at.checked_add(4)?;
    }
    has_legacy.then_some((members, at))
}

fn closing_run_count(body: &[u8], tail_offset: usize, min_count: usize) -> Option<(usize, usize)> {
    let count = usize::try_from(View::u32_le_at(body, tail_offset)?).ok()?;
    (min_count..=256)
        .contains(&count)
        .then_some((count, tail_offset.checked_add(4)?))
}

fn closing_local_prefix(body: &[u8], tail_offset: usize) -> Option<Vec<u64>> {
    let (count, mut at) = closing_run_count(body, tail_offset, 1)?;
    let mut locals = Vec::new();
    let mut seen_legacy = false;
    for _ in 0..count {
        if take_nonzero_legacy_reference(body, &mut at).is_some() {
            seen_legacy = true;
        } else {
            let local = typed_local_placement(&take_owned_reference(body, &mut at)?)?;
            if seen_legacy {
                return None;
            }
            locals.push(local);
        }
    }
    Some(locals)
}

/// The placement that `locals` name, and its owners, innermost first. The
/// closing chain names the same records, outermost first.
fn local_chain(locals: &[u64], closing_locals: Option<&[u64]>) -> Option<(u64, Vec<u64>)> {
    let (&first, rest) = locals.split_first()?;
    if rest.is_empty() {
        return Some((first, Vec::new()));
    }
    match closing_locals {
        Some(chain) if chain.len() == locals.len() => {
            let mut expected = locals.to_vec();
            let mut actual = chain.to_vec();
            expected.sort_unstable();
            actual.sort_unstable();
            if expected != actual {
                return None;
            }
            let (&placement, owners_outer_first) = chain.split_last()?;
            let owners = owners_outer_first.iter().rev().copied().collect();
            Some((placement, owners))
        }
        Some(&[only]) => (only == first).then(|| (first, rest.to_vec())),
        None => Some((first, rest.to_vec())),
        Some(_) => None,
    }
}

/// The occurrence that an occurrence path names inside an external occurrence
/// ([spec §1.4](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#14-external-references)).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ContainedPath {
    pub(crate) contained_record_index: Option<u64>,
    pub(crate) placement_record_index: u64,
    pub(crate) owner_record_indices: Vec<u64>,
}

/// The records of this document that a component path names, in order. The
/// path of a whole linked design also names the root component of that design.
pub(crate) fn local_component_path(body: &[u8]) -> Option<Vec<u64>> {
    if let Some((members, _)) = occurrence_path_members(body) {
        return members
            .iter()
            .filter(|(member, _)| cross_document_target(member, COMPONENT_GUID).is_none())
            .map(|(member, _)| member.local().map(|(target, _)| target))
            .collect();
    }
    let (members, _) = legacy_occurrence_path_members(body)?;
    members
        .iter()
        .filter_map(|member| match member {
            LegacyPathMember::Local(target) => Some(Some(*target)),
            LegacyPathMember::Legacy(root)
                if root.type_guid.eq_ignore_ascii_case(COMPONENT_GUID) =>
            {
                None
            }
            LegacyPathMember::Legacy(_) => Some(None),
        })
        .collect()
}

pub(crate) fn contained_component_path(body: &[u8]) -> Option<ContainedPath> {
    let parts = path_parts(body)?;
    let elements = contained_elements(&parts)?;
    let magic = Some(crate::metastream::MODERN_SERIALIZER_MAGIC);
    let closing_locals = (parts.legacy.then(|| parts.closed(body, magic)).flatten())
        .and_then(|closed| closing_local_prefix(body, closed.tail_offset));
    let (placement_record_index, owner_record_indices) =
        local_chain(&parts.locals, closing_locals.as_deref())?;
    Some(ContainedPath {
        contained_record_index: (!elements.nested).then_some(elements.contained_record_index),
        placement_record_index,
        owner_record_indices,
    })
}

pub(crate) fn contained_pose_is_nested(
    pose: &cadmpeg_f3d_native::records::xref::XrefContainedPose,
) -> bool {
    path_parts(&pose.frame_bytes)
        .is_some_and(|parts| contained_elements(&parts).is_some_and(|elements| elements.nested))
}

pub(crate) fn component_path_has_inline_local_type(body: &[u8]) -> bool {
    occurrence_path_members(body).is_some_and(|(members, _)| {
        members
            .iter()
            .any(|(element, _)| element.local().is_some_and(|(_, guid)| guid.is_some()))
    })
}

struct ContainedElements {
    /// The component and the contained occurrence have different names.
    nested: bool,
    name: TargetName,
    component_record_index: u64,
    contained_record_index: u64,
}

fn contained_elements(parts: &PathParts) -> Option<ContainedElements> {
    let [leading, following, deeper @ ..] = parts.targets.as_slice() else {
        return None;
    };
    let nested = leading.name != following.name;
    let (first, second) = (leading.locals_before, following.locals_before);
    let occurrence_first =
        nested && !parts.legacy && first == second && following.is(COMPONENT_GUID);
    let (component, contained) = if occurrence_first {
        (following, leading)
    } else {
        (leading, following)
    };
    let ordered = (first == 0 || first == second) && (second <= 1 || second == parts.locals.len());
    if parts.locals.is_empty()
        || !ordered
        || (nested && second == 0 && !occurrence_first)
        || !component.is(COMPONENT_GUID)
        || !contained.is(OCCURRENCE_PLACEMENT_TYPE_GUID)
        || !(deeper.iter()).all(|target| {
            parts.legacy
                && target.is(OCCURRENCE_PLACEMENT_TYPE_GUID)
                && !nested
                && target.name == component.name
                && target.locals_before == second
        })
    {
        return None;
    }
    Some(ContainedElements {
        nested,
        name: contained.name.clone(),
        component_record_index: component.entity,
        contained_record_index: contained.entity,
    })
}

impl PathParts {
    fn closed(&self, body: &[u8], serializer_magic: Option<u32>) -> Option<ClosedPlacement> {
        (body.get(self.end) == Some(&0)).then_some(())?;
        component_path_closing(
            body,
            self.end.checked_add(1)?,
            serializer_magic,
            decode_matrix::<XrefPlacementTransform>,
            self.legacy,
        )
    }

    /// The closing of the path with its placement and the owners of that.
    fn closing(
        &self,
        body: &[u8],
        serializer_magic: Option<u32>,
    ) -> Option<(ClosedPlacement, (u64, Vec<u64>))> {
        let closed = self.closed(body, serializer_magic)?;
        let chain = closing_local_prefix(body, closed.tail_offset)
            .and_then(|closing| local_chain(&self.locals, Some(&closing)))
            .or_else(|| (!self.legacy).then(|| local_chain(&self.locals, None))?)?;
        Some((closed, chain))
    }
}

fn typed_local_placement(reference: &Reference<String, String>) -> Option<u64> {
    let (target, guid) = reference.local()?;
    (target != 0
        && cadmpeg_f3d_native::records::component_path::DesignComponentPathElementKind::Occurrence
            .admits_inline_type(guid))
    .then_some(target)
}

fn cross_document_target<'a>(
    reference: &'a Reference<String, String>,
    type_guid: &str,
) -> Option<(u64, &'a str)> {
    match reference {
        Reference::CrossDocument {
            target, link_name, ..
        } if *target != 0
            && reference
                .document_type()
                .is_some_and(|guid| guid.eq_ignore_ascii_case(type_guid)) =>
        {
            Some((*target, link_name.as_str()))
        }
        _ => None,
    }
}

/// The world pose that a `CommonData` component-path carrier stores for an
/// external occurrence below local owners
/// ([spec §1.4](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#14-external-references)).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct OwnedPathPose {
    pub(crate) carrier_record_index: u64,
    pub(crate) role: String,
    pub(crate) legacy_identity: Option<u64>,
    legacy_entity: Option<u64>,
    pub(crate) placement_record_index: u64,
    pub(crate) owner_record_indices: Vec<u64>,
    pub(crate) transform: Option<[[f64; 4]; 4]>,
    pub(crate) frame_bytes: Vec<u8>,
}

impl OwnedPathPose {
    fn names(&self, role: &str, placement_frame: &[u8]) -> bool {
        cross_document_carrier_matches(&self.role, self.legacy_identity, role, placement_frame)
            && self.legacy_entity.is_none_or(|entity| {
                legacy_placement_target(placement_frame).is_some_and(|(target, _)| target == entity)
            })
    }
}

pub(crate) fn owned_component_path_pose(
    body: &[u8],
    serializer_magic: Option<u32>,
) -> Option<OwnedPathPose> {
    let (target, legacy_entity, placement_record_index, owner_record_indices, transform) =
        if let Some(path) = two_element_path(body, serializer_magic) {
            let owners = path.chain_owners.filter(|owners| !owners.is_empty())?;
            let entity =
                matches!(path.target.name, TargetName::Identity(_)).then_some(path.target.entity);
            (
                path.target,
                entity,
                path.placement_record_index,
                owners,
                path.transform,
            )
        } else {
            let mut parts = path_parts(body)?;
            let [target] = parts.targets.as_slice() else {
                return None;
            };
            let ordered = target.locals_before <= 1 || target.locals_before == parts.locals.len();
            if parts.locals.len() < 2 || !ordered || !target.is(COMPONENT_GUID) {
                return None;
            }
            let (closed, (placement, owners)) = parts.closing(body, serializer_magic)?;
            (
                parts.targets.pop()?,
                None,
                placement,
                owners,
                closed.transform,
            )
        };
    let (role, legacy_identity) = target.name.into_role_and_identity();
    Some(OwnedPathPose {
        carrier_record_index: View::u64_le_at(body, 7)?,
        role,
        legacy_identity,
        legacy_entity,
        placement_record_index,
        owner_record_indices,
        transform,
        frame_bytes: body.to_vec(),
    })
}

pub(crate) fn owned_path_states_chain(body: &[u8]) -> bool {
    path_parts(body)
        .is_some_and(|parts| parts.targets.len().checked_add(parts.locals.len()) == Some(2))
}

pub(crate) fn owned_pose_reaches(
    pose: &cadmpeg_f3d_native::records::xref::XrefOwnedPose,
    owners: &[u64],
    complete: bool,
) -> bool {
    if owned_path_states_chain(&pose.frame_bytes) {
        complete && owners == pose.owner_record_indices
    } else {
        owners.starts_with(&pose.owner_record_indices)
    }
}

fn owned_marks_match(reference: &XrefReference, owner_stated: bool) -> bool {
    let chain = |pose: &cadmpeg_f3d_native::records::xref::XrefOwnedPose| {
        (
            owned_path_states_chain(&pose.frame_bytes),
            pose.owner_record_indices.clone(),
        )
    };
    let marked = reference
        .owned_poses
        .iter()
        .filter(|pose| pose.superseded)
        .map(chain)
        .collect::<HashSet<_>>();
    marked.is_empty()
        || (owner_stated
            && reference
                .owned_poses
                .iter()
                .all(|pose| pose.superseded || !marked.contains(&chain(pose))))
}

/// The serializer magics under which retained frame bytes are read.
const SERIALIZER_READINGS: [Option<u32>; 2] =
    [None, Some(crate::metastream::MODERN_SERIALIZER_MAGIC)];

/// What `read` finds in a retained record, whose stream form is not retained.
fn readings<'a, T>(
    body: &'a [u8],
    read: impl Fn(&'a [u8], Option<u32>) -> Option<T> + 'a,
) -> impl Iterator<Item = T> + 'a {
    SERIALIZER_READINGS
        .into_iter()
        .filter_map(move |magic| read(body, magic))
}

/// Whether each of `retained` has a source placement and agrees with it.
fn poses_match<T>(
    reference: &XrefReference,
    retained: &[T],
    matches: impl Fn(&T, &XrefPlacementSource) -> bool,
) -> bool {
    retained.is_empty()
        || (reference.placement_source.as_ref())
            .is_some_and(|source| retained.iter().all(|pose| matches(pose, source)))
}

pub(crate) fn owned_poses_match(reference: &XrefReference) -> bool {
    let role = reference.neutron_role.as_str();
    poses_match(reference, &reference.owned_poses, |retained, source| {
        readings(&retained.frame_bytes, owned_component_path_pose).any(|pose| {
            pose.carrier_record_index == retained.carrier_record_index
                && pose.placement_record_index == source.carrier_record_index
                && pose.names(role, &source.frame_bytes)
                && pose.owner_record_indices == retained.owner_record_indices
                && pose.transform == retained.transform.map(XrefPlacementTransform::rows)
        })
    }) && (reference.placement_source.as_ref())
        .is_none_or(|source| owned_marks_match(reference, source.owner.is_some()))
}

/// Re-reads the retained contained poses of `reference`. A pose is marked
/// superseded only where the last operation of the reference allows it.
pub(crate) fn contained_poses_match(reference: &XrefReference) -> bool {
    let role = reference.neutron_role.as_str();
    poses_match(reference, &reference.contained_poses, |retained, source| {
        readings(&retained.frame_bytes, contained_component_path_pose).any(|pose| {
            pose.carrier_record_index == retained.carrier_record_index
                && pose.placement_record_index == source.carrier_record_index
                && cross_document_carrier_matches(
                    &pose.role,
                    pose.legacy_identity,
                    role,
                    &source.frame_bytes,
                )
                && pose.contained_record_index == retained.contained_record_index
                && pose.owner_record_indices == retained.owner_record_indices
                && pose.transform == retained.transform.map(XrefPlacementTransform::rows)
        })
    }) && poses_match(
        reference,
        &reference.nested_contained_poses,
        |retained, source| {
            (!retained.superseded || reference.superseding_operation(retained).is_some())
                && readings(&retained.frame_bytes, nested_contained_component_path_pose).any(
                    |pose| {
                        pose.carrier_record_index == retained.carrier_record_index
                            && pose.placement_record_index == source.carrier_record_index
                            && cross_document_carrier_matches(
                                &pose.role,
                                None,
                                role,
                                &source.frame_bytes,
                            )
                            && pose.path_record_indices == retained.path_record_indices
                            && pose.owner_record_indices == retained.owner_record_indices
                            && pose.transform
                                == retained.transform.map(XrefPlacementTransform::rows)
                    },
                )
        },
    )
}

/// The current pose that a `CommonData` component-path carrier stores for one
/// local occurrence
/// ([spec §1.4](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#14-external-references)).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LocalComponentPathPose {
    pub(crate) carrier_record_index: u64,
    pub(crate) component_record_index: u64,
    pub(crate) occurrence_record_index: u64,
    pub(crate) transform: Option<[[f64; 4]; 4]>,
    pub(crate) frame_bytes: Vec<u8>,
}

pub(crate) fn local_component_path_pose(
    body: &[u8],
    serializer_magic: Option<u32>,
) -> Option<LocalComponentPathPose> {
    use cadmpeg_f3d_native::records::component_path::DesignComponentPathElementKind as Kind;
    let (members, at) = occurrence_path_members(body)?;
    let [(component, _), (occurrence, _)] = members.as_slice() else {
        return None;
    };
    let ((component_record_index, component_type), (occurrence_record_index, occurrence_type)) =
        (component.local()?, occurrence.local()?);
    if !Kind::Component.admits_inline_type(component_type)
        || !Kind::Occurrence.admits_inline_type(occurrence_type)
    {
        return None;
    }
    if component_record_index == 0 || occurrence_record_index == 0 || body.get(at) != Some(&0) {
        return None;
    }
    let ClosedPlacement { transform, .. } = component_path_closing(
        body,
        at.checked_add(1)?,
        serializer_magic,
        decode_matrix::<XrefPlacementTransform>,
        false,
    )?;
    Some(LocalComponentPathPose {
        carrier_record_index: View::u64_le_at(body, 7)?,
        component_record_index,
        occurrence_record_index,
        transform,
        frame_bytes: body.to_vec(),
    })
}

pub(crate) fn local_component_path_poses(
    index: &RecordIndex<'_>,
    serializer_magic: Option<u32>,
) -> Vec<LocalComponentPathPose> {
    component_path_bodies(index)
        .filter_map(|body| local_component_path_pose(body, serializer_magic))
        .collect()
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ComponentPathCarrier {
    pub(crate) carrier_record_index: u64,
    pub(crate) elements: Vec<(u64, u32)>,
    pub(crate) inline_types:
        Vec<Option<cadmpeg_f3d_native::records::component_path::DesignComponentPathElementKind>>,
    pub(crate) transform: Option<[[f64; 4]; 4]>,
    pub(crate) frame_bytes: Vec<u8>,
}

/// Parse a component-path carrier of any length whose elements are local
/// records without an inline type. The matrix is orthonormal; determinant
/// `-1` states a mirrored placement. A stream with the current serializer
/// magic stores the closing reference run either with or without the tagged
/// u32 run; the byte after the counted references selects the form.
pub(crate) fn component_path_carrier(
    body: &[u8],
    serializer_magic: Option<u32>,
) -> Option<ComponentPathCarrier> {
    use cadmpeg_f3d_native::records::component_path::DesignComponentPathElementKind as Kind;
    let (members, at) = occurrence_path_members(body)?;
    let mut elements = Vec::with_capacity(members.len());
    let mut inline_types = Vec::with_capacity(members.len());
    for (element, discriminator) in &members {
        let (record_index, inline_type) = element.local()?;
        let inline_kind = match inline_type {
            None => None,
            Some(_) if Kind::Component.admits_inline_type(inline_type) => Some(Kind::Component),
            Some(_) if Kind::Occurrence.admits_inline_type(inline_type) => Some(Kind::Occurrence),
            Some(_) => return None,
        };
        if record_index == 0 {
            return None;
        }
        elements.push((record_index, *discriminator));
        inline_types.push(inline_kind);
    }
    if body.get(at) != Some(&0) {
        return None;
    }
    let ClosedPlacement { transform, .. } = component_path_closing(
        body,
        at.checked_add(1)?,
        serializer_magic,
        decode_matrix::<ComponentPathTransform>,
        false,
    )?;
    Some(ComponentPathCarrier {
        carrier_record_index: View::u64_le_at(body, 7)?,
        elements,
        inline_types,
        transform,
        frame_bytes: body.to_vec(),
    })
}

pub(crate) fn component_path_carriers(
    index: &RecordIndex<'_>,
    serializer_magic: Option<u32>,
) -> Vec<ComponentPathCarrier> {
    component_path_bodies(index)
        .filter_map(|body| component_path_carrier(body, serializer_magic))
        .collect()
}

pub(crate) fn unadmitted_local_component_paths(
    index: &RecordIndex<'_>,
    serializer_magic: Option<u32>,
) -> Vec<UnadmittedLocalPath> {
    component_path_bodies(index)
        .filter_map(|body| unadmitted_local_component_path(body, serializer_magic))
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UnadmittedLocalPath {
    pub(crate) carrier_record_index: u64,
    pub(crate) elements: Vec<u64>,
}

pub(crate) fn unadmitted_local_component_path(
    body: &[u8],
    serializer_magic: Option<u32>,
) -> Option<UnadmittedLocalPath> {
    if !local_component_path_unadmitted(body, serializer_magic) {
        return None;
    }
    let (members, _) = occurrence_path_members(body)?;
    let elements = members
        .iter()
        .map(|(element, _)| element.local().map(|(record_index, _)| record_index))
        .collect::<Option<Vec<_>>>()?;
    Some(UnadmittedLocalPath {
        carrier_record_index: u64::from(View::u32_le_at(
            body,
            crate::layout::indexed_design_record_header::RECORD_INDEX,
        )?),
        elements,
    })
}

pub(crate) fn stored_component_paths(index: &RecordIndex<'_>) -> usize {
    component_path_bodies(index).count()
}

pub(crate) fn unread_component_paths(
    index: &RecordIndex<'_>,
    serializer_magic: Option<u32>,
) -> usize {
    component_path_bodies(index)
        .filter(|body| {
            local_component_path_pose(body, serializer_magic).is_none()
                && component_path_carrier(body, serializer_magic).is_none()
        })
        .count()
}

pub(crate) fn local_component_path_unadmitted(body: &[u8], serializer_magic: Option<u32>) -> bool {
    occurrence_path_members(body)
        .is_some_and(|(members, _)| members.iter().all(|(element, _)| element.local().is_some()))
        && local_component_path_pose(body, serializer_magic).is_none()
        && component_path_carrier(body, serializer_magic).is_none()
}

pub(crate) fn component_path_matches(
    path: &cadmpeg_f3d_native::records::component_path::DesignComponentPath,
) -> bool {
    readings(&path.frame_bytes, component_path_carrier).any(|carrier| {
        carrier.carrier_record_index == path.carrier_record_index
            && carrier.elements.len() == path.elements.len()
            && carrier.elements.iter().zip(&path.elements).all(
                |((record, discriminator), element)| {
                    *record == element.record_index && *discriminator == element.discriminator
                },
            )
            && carrier.transform == path.transform.map(ComponentPathTransform::rows)
            && path.closing_chain
                == component_path_closing_chain(&path.frame_bytes)
                    .and_then(|chain| chain.to_design_closing_chain())
    })
}

fn closing_chain_can_end_at(body: &[u8], target: u64) -> bool {
    let Some(chain) = component_path_closing_chain(body) else {
        return false;
    };
    if !chain.numbers.is_empty() {
        return true;
    }
    let mut at = 0;
    (0..chain.count)
        .map_while(|_| take_reference(chain.references.window(), &mut at))
        .last()
        .is_some_and(|reference| matches!(reference, Reference::Local { target: record, .. } if record == target))
}

pub(crate) fn local_current_pose_matches(
    occurrence: &cadmpeg_f3d_native::records::feature::assembly_features::DesignComponentOccurrence,
) -> bool {
    let Some(current) = &occurrence.current_pose else {
        return true;
    };
    if current.superseded
        && !closing_chain_can_end_at(&current.frame_bytes, u64::from(occurrence.record_index))
    {
        return false;
    }
    readings(&current.frame_bytes, local_component_path_pose).any(|pose| {
        pose.carrier_record_index == current.carrier_record_index
            && pose.component_record_index == occurrence.component_record_index
            && pose.occurrence_record_index == u64::from(occurrence.record_index)
            && pose.transform == current.transform.map(XrefPlacementTransform::rows)
    })
}

pub(crate) fn identity_component_insert_carrier(
    bytes: &[u8],
    carrier_at: usize,
    relation_at: usize,
    carrier_record_index: u32,
) -> Option<(String, usize)> {
    let body = bytes.get(carrier_at..relation_at)?;
    if View::u64_le_at(body, 7)? != u64::from(carrier_record_index) {
        return None;
    }
    let LegacyOccurrencePrefix {
        end: mut at,
        target,
        ..
    } = legacy_occurrence_prefix(body, true)?;
    if target.is_none() || body.get(at) != Some(&1) {
        return None;
    }
    at = at.checked_add(1)?;
    if View::u32_le_at(body, at)? != 0 {
        return None;
    }
    at = at.checked_add(4)?;
    let role_at = at.checked_add(4)?;
    let (role, next) = lp_utf16_bounded_view(body, at, 36..=36, Utf16Controls::Allow)?;
    if !role.is_guid_relaxed() || body.get(next..)? != [0, 1, 6, 0, 0, 0, 0, 0, 0, 0, 0, 0] {
        return None;
    }
    Some((role.to_string(), carrier_at.checked_add(role_at)?))
}

fn legacy_occurrence_placement(body: &[u8]) -> Option<(Utf16View<'_>, Option<[[f64; 4]; 4]>)> {
    legacy_occurrence_placement_details(body)
        .map(|(link_name, _, transform)| (link_name, transform.map(|(_, matrix)| matrix)))
}

pub(crate) fn compact_legacy_placement(body: &[u8]) -> bool {
    use crate::layout::legacy_attributed_external_placement_prefix as compact;
    legacy_occurrence_placement_details(body).is_some() && body.get(compact::LEN) == Some(&0)
}

fn prefixed_legacy_placement(body: &[u8]) -> bool {
    compact_legacy_placement_details(body).is_some_and(|details| details.ordinal_prefix.is_some())
}

pub(crate) fn stores_insertion_frame(body: &[u8]) -> bool {
    compact_legacy_placement(body) || prefixed_legacy_placement(body)
}

type LegacyPlacementDetails<'a> = (Utf16View<'a>, usize, Option<(usize, [[f64; 4]; 4])>);

fn legacy_occurrence_placement_details(body: &[u8]) -> Option<LegacyPlacementDetails<'_>> {
    let LegacyOccurrencePrefix {
        end: mut at,
        target,
        ..
    } = legacy_occurrence_prefix(body, false)?;
    target?;
    let (matrix, next) =
        placement_matrix_end(body, at, true, decode_matrix::<XrefPlacementTransform>)?;
    let transform = matrix.map(|matrix| (at.checked_add(1), matrix));
    let transform = match transform {
        Some((Some(offset), matrix)) => Some((offset, matrix)),
        Some((None, _)) => return None,
        None => None,
    };
    at = next;
    if View::u32_le_at(body, at)? != 0 {
        return None;
    }
    at = at.checked_add(4)?;
    let role_offset = at.checked_add(4)?;
    let (link_name, after_role) = lp_utf16_bounded_view(body, at, 36..=36, Utf16Controls::Allow)?;
    if !link_name.is_guid_relaxed() {
        return None;
    }
    at = after_role;
    let closing_end = at.checked_add(12)?;
    if body.get(at..closing_end)? != [0, 1, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0] {
        return None;
    }
    at = closing_end;
    (at == body.len()).then_some((link_name, role_offset, transform))
}

pub(crate) fn legacy_typed_component_insert_carrier(
    bytes: &[u8],
    carrier_at: usize,
    relation_at: usize,
    carrier_record_index: u32,
    expected: SketchPlacementMatrix,
) -> Option<(String, usize, Option<usize>)> {
    let body = bytes.get(carrier_at..relation_at)?;
    if View::u64_le_at(body, 7)? != u64::from(carrier_record_index) {
        return None;
    }
    let (role, role_offset, transform) = legacy_occurrence_placement_details(body)?;
    let stored = pose_rows(transform.map(|(_, matrix)| matrix));
    let role_pos = carrier_at.checked_add(role_offset)?;
    let transform_pos = match transform {
        Some((offset, _)) => Some(carrier_at.checked_add(offset)?),
        None => None,
    };
    placements_agree(stored, expected.rows()).then_some((role.to_string(), role_pos, transform_pos))
}

fn legacy_occurrence_role(body: &[u8]) -> Option<Utf16View<'_>> {
    let flag_at = legacy_occurrence_prefix(body, false)?.end;
    // The role does not depend on whether the matrix is a placement: a record
    // with a matrix that is not one fails under its role.
    let mut at = flag_at.checked_add(identity_flag_length(*body.get(flag_at)?)?)?;
    if View::u32_le_at(body, at)? != 0 {
        return None;
    }
    at = at.checked_add(4)?;
    let (link_name, _) = lp_utf16_bounded_view(body, at, 36..=36, Utf16Controls::Allow)?;
    link_name.is_guid_relaxed().then_some(link_name)
}

fn legacy_closing_role(body: &[u8]) -> Option<Utf16View<'_>> {
    const ROLE_UNITS_MAX: usize = 256;
    const CLOSING_LEN: usize = 12;

    legacy_external_placement_prefix(body)?;
    let role_end = body.len().checked_sub(CLOSING_LEN)?;
    let mut at = role_end.checked_add(1)?;
    let (owner, None) = take_reference(body, &mut at)?.local()? else {
        return None;
    };
    if body.get(role_end) != Some(&0) || owner == 0 || at != body.len() {
        return None;
    }
    (1..=ROLE_UNITS_MAX).find_map(|units| {
        let span = units.checked_mul(2)?.checked_add(4)?;
        let start = role_end.checked_sub(span)?;
        Some(lp_utf16_bounded_view(body, start, units..=units, Utf16Controls::Allow)?.0)
    })
}

type LocatedOccurrenceKey = cadmpeg_f3d_native::records::identity::Located<
    cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText,
    usize,
>;

/// The occurrence key of an occurrence placement record and the offset of its
/// text in `body`.
pub(crate) fn placement_occurrence_key(
    body: &[u8],
) -> Result<Option<LocatedOccurrenceKey>, CodecError> {
    if let Some(details) = legacy_external_placement_details(body) {
        return Ok(Some(LocatedOccurrenceKey {
            value: details.occurrence_guid,
            offset: details.occurrence_guid_offset,
        }));
    }
    if let Some(details) = repeated_target_occurrence_placement_details(body)? {
        return Ok(Some(LocatedOccurrenceKey {
            value: details.occurrence_guid,
            offset: details.occurrence_guid_offset,
        }));
    }
    let Some(record) = View::u32_le_at(body, 7) else {
        return Ok(None);
    };
    let grouped = grouped_component_insert_identity(body, 0, body.len(), record)
        .map(|identity| (identity.occurrence_key, identity.occurrence_key_offset));
    let prefixed = || {
        let insert = legacy_occurrence_placement_details(body).is_none();
        if insert {
            identity_component_insert_carrier(body, 0, body.len(), record)?;
        }
        let key_at = legacy_occurrence_prefix(body, insert)?.key_at;
        let (key, _) = lp_utf16_bounded_view(body, key_at, 36..=36, Utf16Controls::Allow)?;
        Some((key, key_at.checked_add(4)?))
    };
    Ok(grouped.or_else(prefixed).and_then(|(key, offset)| {
        Some(LocatedOccurrenceKey {
            value: key.to_string().try_into().ok()?,
            offset,
        })
    }))
}

/// Whether the carrier `body` has none of the forms in which the key of an
/// external occurrence is settled. An identity insertion carrier with control
/// word 1 also has the frame of an external placement; its key stays an
/// assumption.
pub(crate) fn assumes_occurrence_key(body: &[u8]) -> Result<bool, CodecError> {
    if let Some(details) = legacy_external_placement_details(body) {
        return Ok(details.grounded_to_parent == Some(true)
            && u32::try_from(details.carrier_record_index).is_ok_and(|record| {
                identity_component_insert_carrier(body, 0, body.len(), record).is_some()
            }));
    }
    Ok(repeated_target_occurrence_placement_details(body)?.is_none())
}

struct LegacyOccurrencePrefix {
    /// The offset after the second target reference.
    end: usize,
    /// The entity and the source identity that both target references name.
    target: Option<(u64, u64)>,
    /// The offset of the length word of the occurrence key.
    key_at: usize,
}

fn legacy_occurrence_prefix(body: &[u8], insert: bool) -> Option<LegacyOccurrencePrefix> {
    let (name, _, mut at) = component_path_header(body, 1..=1)?;
    if insert && !name.is_empty() {
        return None;
    }
    let first_target = take_legacy_occurrence_reference(body, &mut at)?;
    if insert && !first_target.type_guid.eq_ignore_ascii_case(COMPONENT_GUID) {
        return None;
    }
    View::u32_le_at(body, at)?;
    at = at.checked_add(4)?;
    if !insert && body.get(at) == Some(&0) {
        at = at.checked_add(1)?;
        if View::u32_le_at(body, at)? == 0 {
            return None;
        }
        at = at.checked_add(4)?;
    } else {
        if View::u32_le_at(body, at)? != 1 {
            return None;
        }
        at = at.checked_add(4)?;
        if body.get(at) != Some(&0) {
            return None;
        }
        at = at.checked_add(1)?;
        if insert {
            if !matches!(body.get(at), Some(0 | 1)) || body.get(at.checked_add(1)?) != Some(&0) {
                return None;
            }
            at = at.checked_add(2)?;
        }
        if View::u32_le_at(body, at)? != 1 {
            return None;
        }
        at = at.checked_add(4)?;
    }
    let mut key_at = at;
    for _ in 0..2 {
        key_at = at;
        let (guid, next) = lp_utf16_bounded_view(body, at, 36..=36, Utf16Controls::Allow)?;
        if !guid.is_guid_relaxed() {
            return None;
        }
        at = next;
    }
    if insert {
        if body.get(at) != Some(&1)
            || View::u64_le_at(body, at.checked_add(1)?)? == 0
            || body.get(at.checked_add(9)?..at.checked_add(16)?)? != [0, 1, 1, 0, 0, 0, 0]
        {
            return None;
        }
        at = at.checked_add(16)?;
    } else {
        if body.get(at) != Some(&0) {
            return None;
        }
        at = at.checked_add(1)?;
    }
    let second_target = take_legacy_occurrence_reference(body, &mut at)?;
    let targets_match = first_target.entity == second_target.entity
        && first_target.source_occurrence_identity == second_target.source_occurrence_identity
        && first_target
            .type_guid
            .eq_ignore_ascii_case(second_target.type_guid);
    Some(LegacyOccurrencePrefix {
        end: at,
        target: targets_match
            .then_some((first_target.entity, first_target.source_occurrence_identity)),
        key_at,
    })
}

#[derive(Clone, Copy)]
struct LegacyOccurrenceTarget<'a> {
    entity: u64,
    source_occurrence_identity: u64,
    type_guid: &'a str,
}

impl LegacyOccurrenceTarget<'_> {
    fn names_same(&self, other: &LegacyOccurrenceTarget<'_>) -> bool {
        self.entity == other.entity
            && self.source_occurrence_identity == other.source_occurrence_identity
            && self.type_guid.eq_ignore_ascii_case(other.type_guid)
    }
}

fn take_legacy_occurrence_reference<'a>(
    body: &'a [u8],
    at: &mut usize,
) -> Option<LegacyOccurrenceTarget<'a>> {
    if body.get(*at) != Some(&1) {
        return None;
    }
    *at = at.checked_add(1)?;
    let entity = View::u64_le_at(body, *at)?;
    *at = at.checked_add(8)?;
    if body.get(*at) != Some(&1) {
        return None;
    }
    *at = at.checked_add(1)?;
    let source_occurrence_identity = View::u64_le_at(body, *at)?;
    *at = at.checked_add(8)?;
    if body.get(*at) != Some(&0) {
        return None;
    }
    *at = at.checked_add(1)?;
    let (type_guid, next) = lp_ascii_strict(body, *at, 36..=36)?;
    if !is_guid_relaxed(type_guid) {
        return None;
    }
    *at = next;
    if body.get(*at) != Some(&0) {
        return None;
    }
    *at = at.checked_add(1)?;
    Some(LegacyOccurrenceTarget {
        entity,
        source_occurrence_identity,
        type_guid,
    })
}

fn occurrence_path(body: &[u8]) -> Option<(Vec<String>, usize)> {
    occurrence_target_path(body).map(|(names, _, end)| (names, end))
}

type OccurrenceTargetPath = (Vec<String>, Reference<String, String>, usize);

fn occurrence_target_path(body: &[u8]) -> Option<OccurrenceTargetPath> {
    let (names, target, at) = occurrence_path_elements(body)?;
    (body.get(at) == Some(&0)).then_some((names, target, at.checked_add(1)?))
}

fn occurrence_path_elements(body: &[u8]) -> Option<OccurrenceTargetPath> {
    let (members, at) = occurrence_path_members(body)?;
    let link_names = members
        .iter()
        .filter_map(|(element, _)| element.link_name().map(str::to_owned))
        .collect();
    let target = members.into_iter().last()?.0;
    Some((link_names, target, at))
}

type PathMembers = Vec<(Reference<String, String>, u32)>;

fn occurrence_path_members(body: &[u8]) -> Option<(PathMembers, usize)> {
    let (_, count, mut at) = component_path_header(body, 1..=4096)?;
    let mut members = Vec::new();
    for _ in 0..count {
        let element = take_owned_reference(body, &mut at)?;
        let discriminator = View::u32_le_at(body, at)?;
        at = at.checked_add(4)?;
        members.push((element, discriminator));
    }
    Some((members, at))
}

fn placement_tail_with(
    body: &[u8],
    at: usize,
    serializer_magic: Option<u32>,
    allow_legacy: bool,
) -> Option<bool> {
    placement_tail_end(body, at, serializer_magic, allow_legacy).and_then(
        |(end, closings_name_records)| (end == body.len()).then_some(closings_name_records),
    )
}

/// The end of the reference runs that close a placement, and whether both
/// closing references are non-null with a target other than `0`.
fn placement_tail_end(
    body: &[u8],
    at: usize,
    serializer_magic: Option<u32>,
    allow_legacy: bool,
) -> Option<(usize, bool)> {
    let (count, mut at) = closing_run_count(body, at, 0)?;
    for _ in 0..count {
        if allow_legacy && take_nonzero_legacy_reference(body, &mut at).is_some() {
            continue;
        }
        take_reference(body, &mut at)?;
    }
    // Only the modern MetaStream serializer magic admits the tagged run. Its
    // tag byte is neither reference presence value.
    if serializer_magic == Some(crate::metastream::MODERN_SERIALIZER_MAGIC) {
        if matches!(body.get(at), Some(0 | 1)) {
            return None;
        }
        at = at.checked_add(1)?;
        let tagged = usize::try_from(View::u32_le_at(body, at)?).ok()?;
        if tagged > 256 {
            return None;
        }
        at = at.checked_add(4)?.checked_add(tagged.checked_mul(4)?)?;
        take_reference(body, &mut at)?;
    }
    let closings = [
        take_reference(body, &mut at)?,
        take_reference(body, &mut at)?,
    ];
    let closings_name_records = closings
        .iter()
        .all(|closing| closing.target().is_some_and(|target| target != 0));
    Some((at, closings_name_records))
}

/// The matrix at `at` where `T` admits it.
fn decode_matrix<T>(bytes: &[u8], at: usize) -> Option<[[f64; 4]; 4]>
where
    T: TryFrom<[[f64; 4]; 4]> + Into<[[f64; 4]; 4]>,
{
    T::try_from(matrix_rows_at(bytes, at)?).ok().map(T::into)
}

#[cfg(test)]
mod tests;
