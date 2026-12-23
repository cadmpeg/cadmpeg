// SPDX-License-Identifier: Apache-2.0
//! External-reference (`XRef`) and document-type entries of a `.f3d` container
//! ([spec §1.2](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#12-stored-property-and-configuration-entries),
//! [§1.4](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#14-external-references)).
//!
//! [`decode`] collects external document identities and occurrence roles.
//! [`docstruct`] reads document-type properties. [`is_assembly`] identifies
//! a BREP-less placement assembly.

pub(crate) mod api_export;
pub(crate) mod lineage;
mod object_prelude;
pub(crate) mod operation_pose;

use crate::loss::F3dLossCode;
use cadmpeg_core::container::ContainerRole;

use std::borrow::Cow;
use std::collections::HashSet;

use serde::Deserialize;

use cadmpeg_core::decode::{ArenaClass, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::products::{ExternalDocument, Occurrence, ProductDefinition};
use cadmpeg_ir::unknown::part::{Cause, GivenUpPart};

use crate::bytes::utf16::Utf16View;
use crate::bytes::{
    is_guid_relaxed, lp_ascii_filtered_view, lp_ascii_strict, lp_utf16_bounded,
    lp_utf16_bounded_view, take_owned_reference, take_reference, Reference,
};
use crate::container::ContainerScan;
use crate::layout::component_insert_grouped_identity_carrier as grouped_identity_layout;
use crate::layout::legacy_attributed_external_placement_attributes as legacy_attributes;
use crate::layout::legacy_attributed_external_placement_empty_attributes as legacy_empty_attributes;
use crate::layout::legacy_attributed_external_placement_identity_control as legacy_identity_control;
use crate::layout::legacy_attributed_external_placement_identity_tail as legacy_identity_tail;
use crate::layout::legacy_attributed_external_placement_matrix_tail as legacy_matrix_tail;
use crate::layout::legacy_attributed_external_placement_members as legacy_members;
use crate::layout::legacy_attributed_external_placement_prefix as legacy_prefix;
use crate::layout::root_instance_prefix as root_instance;
use crate::records::scene::ROOT_INSTANCE_NAME;
use crate::records::{
    feature::{assembly_features::DesignComponentInsertConstruction, scope::DesignParameterScope},
    xref::{DerivedReference, XrefDesign, XrefLocalOwner, XrefPlacementSource, XrefReference},
};

/// Top-level container entry holding the external-reference table.
pub(crate) use crate::container::REDIRECTIONS_ENTRY;
/// Top-level container entry holding the document-properties slot.
const PROPERTIES_ENTRY: &str = "Properties.dat";
/// Top-level JSON document carrying component-reference extension data.
const COMPONENT_REFERENCE_ENTRY: &str = "ComponentReferenceData.json";

/// Stable type-table identity of a Design occurrence-placement record.
const OCCURRENCE_PLACEMENT_TYPE_GUID: &str = "CE2913AA-CFE0-4F04-9102-24424ED3BCFA";
/// `CommonData` component-path carriers (spec §1.4).
pub(crate) const COMPONENT_PATH_TYPE_GUID: &str = "3B6814F4-D87B-46BD-AD9D-0BE07880F7BB";
/// A same-segment reference without an inline type.
const UNTYPED_REFERENCE_LEN: usize = 11;

/// The parsed `RedirectionsStream.dat` table.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct XrefTable {
    /// Design entries in source order; entry 0 is the document itself.
    pub(crate) designs: Vec<XrefDesign>,
    pub(crate) identity_losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    pub(crate) documents: std::collections::BTreeMap<String, ExternalDocument>,
    /// Outgoing XREF placements in source order; empty for a leaf document.
    pub(crate) references: Vec<XrefReference>,
    pub(crate) derived_references: Vec<DerivedReference>,
    pub(crate) unplaced_references: Vec<String>,
    /// Type-admitted placements that do not close under their generation grammar.
    pub(crate) placement_failures: Vec<OccurrencePlacementFailure>,
    pub(crate) unbound_legacy_placements: Vec<OccurrencePlacementFailure>,
    /// The `pose_unstated` placements that a two-element component path names,
    /// with their stream.
    pub(crate) path_posed: Vec<(String, OccurrencePlacementFailure)>,
    /// Placements named by two or more component-path carriers, as
    /// `(placement record, carrier records)`; they keep their placement matrix.
    pub(crate) ambiguous_current_poses: Vec<(u64, Vec<u64>)>,
    /// `(XREF ordinal, placement-record count)` pairs whose structured
    /// placements were superseded by scope-bound Component Insert carriers.
    pub(crate) placement_overrides: Vec<PlacementOverride>,
    pub(crate) placement_metadata_missing: bool,
}

/// One XREF ordinal whose structured placements were superseded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PlacementOverride {
    pub(crate) ordinal: u32,
    pub(crate) count: usize,
}

/// The `docstruct` document-type declaration of a JSON `Properties.dat`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Docstruct {
    /// Document type: `assembly-design` or `part-design`.
    pub(crate) doc_type: String,
    /// Document subtype, e.g. `assembly-standard` or `part-sheetmetal`.
    pub(crate) subtype: Option<String>,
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
}

fn redirections_error(message: impl std::fmt::Display) -> CodecError {
    CodecError::malformed(format_args!("{REDIRECTIONS_ENTRY}: {message}"))
}

fn required_text(
    value: String,
    field: impl std::fmt::Display,
) -> Result<crate::records::xref::RequiredXrefText, CodecError> {
    value
        .try_into()
        .map_err(|_| redirections_error(format_args!("{field} must be non-empty")))
}

/// Validate `ComponentReferenceData.json`, if present.
///
/// The stable grammar is an open top-level JSON object. Member names and values
/// are application-defined extension data: the codec validates the envelope,
/// preserves the original ZIP entry byte-for-byte, and performs no semantic
/// projection without a separately identified field contract.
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

/// The top-level manifest entry, whose reference extension carries the
/// table of a document saved without `RedirectionsStream.dat`.
const MANIFEST_ENTRY: &str = "Manifest.dat";

/// Part kind of the reference extension of the top-level manifest.
pub(crate) const MANIFEST_REFERENCES_PART: &str = "manifest-references";

/// The stored bytes the external-reference decode reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum XrefSource {
    /// An archive entry.
    Entry(String),
    /// The reference extension of the top-level `Manifest.dat`.
    ManifestReferences,
}

/// Stored bytes the external-reference decode read and failed to decode:
/// the table's own source, which drops the table, or an entry beside it.
#[derive(Debug)]
pub(crate) struct XrefFailure {
    pub(crate) source: XrefSource,
    pub(crate) error: CodecError,
}

impl XrefFailure {
    /// The failure of `source` with `error`.
    fn of(source: XrefSource) -> impl FnOnce(CodecError) -> Self {
        move |error| Self { source, error }
    }

    /// The failure of the archive entry `entry` with `error`.
    fn entry(entry: &str, error: CodecError) -> Self {
        Self {
            source: XrefSource::Entry(entry.to_owned()),
            error,
        }
    }

    /// Gives up the stored bytes whose decoding failed: the archive entry,
    /// or the reference extension's bytes in `Manifest.dat`. `None` when the
    /// scan holds no such bytes.
    ///
    /// # Errors
    ///
    /// A refusal of the part helper.
    pub(crate) fn give_up(
        &self,
        ctx: &DecodeContext<'_>,
        scan: &ContainerScan<'_>,
    ) -> Result<Option<GivenUpPart>, CodecError> {
        let cause = Cause::Unreadable.of(&self.error);
        let error = crate::loss::give_up_error(
            cause,
            format_args!("F3D external-reference table: {}", self.error),
        );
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

/// Whether `error` refuses the document instead of giving up the stored
/// bytes it names.
fn refuses(error: &CodecError) -> bool {
    matches!(
        error,
        CodecError::ResourceLimit(_) | CodecError::NotImplemented(_)
    )
}

/// The external-reference table and the stored bytes it is read from. A
/// `ComponentReferenceData.json` that does not decode goes into `unread`;
/// the table does not need it.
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
        Err(error @ CodecError::ResourceLimit(_)) => {
            Err(XrefFailure::entry(REDIRECTIONS_ENTRY, error))
        }
        Err(_) => {
            let source = XrefSource::ManifestReferences;
            api_export::decode(ctx, scan)
                .map(|table| {
                    table.map(|mut table| {
                        // Only an absent table is replaced by identity; a listed but
                        // unreadable table keeps the manifest paths.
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

/// Decode the container's external references. Stored bytes beside the
/// table that do not decode go into `unread`.
pub(crate) fn decode(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    unread: &mut Vec<XrefFailure>,
) -> Result<Option<XrefTable>, XrefFailure> {
    decode_with_scopes(ctx, scan, &[], unread)
}

/// Parse the external-reference table and bind its occurrences to exact
/// `Component Insert` constructions already decoded from the Design streams.
/// Stored bytes beside the table that do not decode go into `unread`: a
/// Design stream whose occurrence records do not read binds no occurrence.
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

/// The `u32` ordinal for an enumerated position, or a malformed-input error.
fn ordinal_at(position: usize) -> Result<u32, CodecError> {
    u32::try_from(position).map_err(|_| {
        CodecError::malformed(format_args!(
            "F3D external-reference ordinal {position} exceeds u32"
        ))
    })
}

/// Parse `RedirectionsStream.dat` bytes into an [`XrefTable`].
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
    let mut designs = Vec::new();
    for (ordinal, design) in parsed.designs.into_iter().enumerate() {
        let target_file_name = required_text(
            design.target_file_name,
            format_args!("designs[{ordinal}].targetFileName"),
        )?;
        let id = format!("f3d:xref:design#{ordinal}");

        designs.push(XrefDesign {
            id,
            ordinal: ordinal_at(ordinal)?,
            file_version: design.file_version,
            target_file_name,
            display_name: design.display_name,
            lineage_urn: design.lineage_urn,
            version_urn: design.version_urn,
        });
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
                let reference = fields.into_record(ordinal)?;
                derived_references.push(DerivedReference {
                    id: format!("f3d:derived:reference#{ordinal}"),
                    ordinal: reference.ordinal,
                    from: reference.from,
                    relative_path: reference.relative_path,
                    neutron_role: reference.neutron_role,
                    neutron_data: reference.neutron_data,
                });
            }
        }
    }
    Ok(XrefTable {
        designs,
        references: admitted_references,
        derived_references,
        ..Default::default()
    })
}

/// Parse the `docstruct` declaration of a non-empty `Properties.dat`, if
/// present. The entry is a `u32` payload byte count followed by that many
/// JSON bytes; count 0 is the empty slot and carries no declaration.
pub(crate) fn docstruct(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
) -> Result<Option<Docstruct>, CodecError> {
    let bytes = match scan.entry_bytes(PROPERTIES_ENTRY) {
        Ok(bytes) => bytes,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(_) => return Ok(None),
    };
    let mut view = View::over_retained(bytes);
    let Some(count) = view.u32_le().and_then(|count| usize::try_from(count).ok()) else {
        return Ok(None);
    };
    let Some(payload) = view.take(count) else {
        return Ok(None);
    };

    let Ok(text) = std::str::from_utf8(payload) else {
        return Ok(None);
    };
    let value = match ctx.parse_json_value(text, "parse F3D properties JSON") {
        Ok(value) => value,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(_) => return Ok(None),
    };
    let Some(docstruct) = value.get("docstruct") else {
        return Ok(None);
    };
    let Some(doc_type) = docstruct.get("type").and_then(serde_json::Value::as_str) else {
        return Ok(None);
    };
    let doc_type = doc_type.to_owned();
    let subtype = docstruct
        .get("subtype")
        .and_then(serde_json::Value::as_str)
        .map(std::borrow::ToOwned::to_owned);
    Ok(Some(Docstruct { doc_type, subtype }))
}

/// An outgoing XREF document with explicitly empty model-body maps is an
/// assembly. Without that map state, require the absence of BREP streams and
/// a document-type declaration that is either `assembly-design` or absent
/// (the empty `Properties.dat` slot or no such entry).
pub(crate) fn is_assembly(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    table: Option<&XrefTable>,
    model_body_maps_empty: bool,
) -> Result<bool, CodecError> {
    if table.is_none_or(|table| table.references.is_empty()) {
        return Ok(false);
    }
    if model_body_maps_empty {
        return Ok(true);
    }
    if crate::container::design_breps(scan).next().is_some() {
        return Ok(false);
    }
    Ok(docstruct(ctx, scan)?.is_none_or(|docstruct| docstruct.doc_type == "assembly-design"))
}

/// The last component of `path` that is not empty. A separator is `/` or `\`,
/// or one of `/`, `\` and `:` in percent encoding.
fn file_name(path: &str) -> Option<&str> {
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
                at += 1;
                continue;
            }
        };
        if at > start {
            last = Some(&path[start..at]);
        }
        at += width;
        start = at;
    }
    if start < path.len() {
        Some(&path[start..])
    } else {
        last
    }
}

/// The name that a message gives the stored document path `path`: its last
/// component. The folders of a stored path can name a person, for example by
/// an operating-system account, so no message states them.
///
/// `known` is the paths that the messages can name. Where another of them has
/// the same file name, the name gets a tag: six hexadecimal digits of the
/// SHA-256 of `path`. The tag of a path does not depend on `known`.
pub(crate) fn message_name<'a, 'k>(
    path: &'a str,
    known: impl IntoIterator<Item = &'k str>,
) -> Cow<'a, str> {
    let component = file_name(path);
    let name = component.unwrap_or("unnamed reference");
    if known
        .into_iter()
        .any(|other| other != path && file_name(other) == component)
    {
        let digest = Sha256Digest::digest(path.as_bytes());
        Cow::Owned(format!("{name} ({:.6})", digest.as_str()))
    } else {
        Cow::Borrowed(name)
    }
}

impl XrefTable {
    /// The target paths of the table's references.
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

    /// The name that a message gives the path `path` of this table.
    pub(crate) fn message_name<'a>(&self, path: &'a str) -> Cow<'a, str> {
        message_name(path, self.paths())
    }
}

/// The lineage/version design entry for one reference: the entry whose
/// `target_file_name` equals the reference's `relative_path`.
pub(crate) fn design_for<'a>(
    table: &'a XrefTable,
    reference: &XrefReference,
) -> Option<&'a XrefDesign> {
    table
        .designs
        .iter()
        .find(|design| design.target_file_name == reference.relative_path)
}

pub(crate) fn document_identity(design: &XrefDesign) -> ExternalDocument {
    ExternalDocument {
        document_id: cadmpeg_core::text::NonBlankString::new(design.lineage_urn.clone()),
        version: cadmpeg_core::text::NonBlankString::new(design.version_urn.clone()),
        ..ExternalDocument::default()
    }
}

/// External product structure projected into local component instance paths.
pub(crate) struct ExternalOccurrenceProjection {
    /// One definition of external storage per referenced document.
    pub(crate) definitions: Vec<ProductDefinition>,
    pub(crate) occurrences: Vec<Occurrence>,
    /// Each occurrence and the local occurrence it sits in, `None` at the
    /// top level, in their order among their siblings.
    pub(crate) placements: Vec<(
        cadmpeg_ir::ids::OccurrenceId,
        Option<cadmpeg_ir::ids::OccurrenceId>,
    )>,
    pub(crate) losses: Vec<cadmpeg_ir::report::loss::LossNote>,
}

/// The definition of the external document at `path`.
pub(crate) fn document_definition_id(path: &str) -> cadmpeg_ir::ids::ProductDefinitionId {
    cadmpeg_ir::ids::ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "xref", "document"),
        cadmpeg_ir::ids::IdentityKey::encode_segment(path),
    )
}

/// Whether `definition` is the definition of an external document.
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

/// The container reference that places the `Component Insert` `scope`: the one
/// its construction selects, else the one whose placement source is the
/// carrier that the relation of its unbound placement names in the same Design
/// stream, when exactly one reference has that source.
pub(crate) fn component_insert_scope_reference<'a>(
    references: &'a [XrefReference],
    scope: &crate::records::feature::scope::DesignParameterScope,
) -> Option<&'a XrefReference> {
    let stream = crate::ids::native_stream(&scope.id).unwrap_or(crate::ids::DEFAULT_STREAM);
    if let Some(construction) = scope.component_insert_construction() {
        return component_insert_reference(references, stream, construction);
    }
    let carrier = u64::from(scope.component_insert_placement()?.carrier_record_index?);
    let mut matches = references.iter().filter(|reference| {
        reference
            .placement_source
            .as_ref()
            .is_some_and(|source| source.stream == stream && source.carrier_record_index == carrier)
    });
    let reference = matches.next()?;
    matches.next().is_none().then_some(reference)
}

/// Return the occurrence bound to a construction carrier in its Design stream.
/// A carrier that stores no equal matrix keeps its own placement, so only an
/// equal repeated matrix requires the reference to carry the scope transform.
pub(crate) fn component_insert_reference<'a>(
    references: &'a [XrefReference],
    stream: &str,
    construction: &DesignComponentInsertConstruction,
) -> Option<&'a XrefReference> {
    let kept_placement = construction
        .placement
        .as_ref()
        .is_some_and(|placement| placement.carrier_offset.is_none());
    let mut matches = references.iter().filter(|reference| {
        reference.neutron_role.as_str() == construction.neutron_role
            && reference.placement_source.as_ref().is_some_and(|source| {
                source.stream == stream
                    && source.carrier_record_index == u64::from(construction.carrier_record_index)
            })
            && (kept_placement
                || reference
                    .transform
                    .map(crate::records::xref::XrefPlacementTransform::rows)
                    == Some((*construction.transform()).into())
                || legacy_carrier_kept_moved_pose(reference, construction))
    });
    let reference = matches.next()?;
    matches.next().is_none().then_some(reference)
}

/// A Component Insert that was dragged and then moved by a joint can keep the
/// insertion matrix in its carrier while the legacy attributed external
/// carrier of the same record and role stores the moved pose. The decoder keeps
/// that stored placement because it differs from the scope transform, so the
/// reference binds the insert when it holds exactly its own frame's placement.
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
    let kept = details.transform.unwrap_or(IDENTITY_ROWS);
    details.carrier_record_index == u64::from(construction.carrier_record_index)
        && details.role.eq_str(construction.neutron_role.as_str())
        && kept != <[[f64; 4]; 4]>::from(*construction.transform())
        && reference.transform.map_or(
            IDENTITY_ROWS,
            crate::records::xref::XrefPlacementTransform::rows,
        ) == kept
}

/// Return the unique projected instance of one native external placement.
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

/// Expand container references through their occurrence records in the active
/// Design `BulkStream` and retain each occurrence-local placement matrix.
/// Returns the failure of each Design stream whose occurrence records do not
/// read; that stream binds no occurrence.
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
            path_posed,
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
        let native_stream = crate::ids::native_scope(&entry.name);
        table.path_posed.extend(
            path_posed
                .into_iter()
                .map(|failure| (native_stream.clone(), failure)),
        );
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

        streams.push((
            placements,
            failures,
            native_stream,
            (poses, contained, owned),
        ));
    }
    let mut expanded = Vec::new();
    let placement_failures = streams
        .iter()
        .flat_map(|(_, failures, _, _)| failures.iter().cloned())
        .collect();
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
    let mut placement_overrides = Vec::new();
    let mut ambiguous_current_poses = Vec::new();
    for reference in &table.references {
        let mut occurrences = Vec::new();
        for (placements, _, stream, (poses, contained, owned)) in &streams {
            let direct = select_component_insert_transforms(
                scopes.iter().filter_map(|scope| {
                    let stream = crate::ids::native_stream(&scope.id)?;
                    let construction = scope.component_insert_construction()?;
                    Some((stream, construction))
                }),
                stream,
                &reference.neutron_role,
            );
            let structured_count =
                superseded_placement_count(&direct, placements, &reference.neutron_role);
            if !direct.is_empty() && structured_count != 0 {
                placement_overrides.push(PlacementOverride {
                    ordinal: reference.ordinal,
                    count: structured_count,
                });
            }
            let selected =
                occurrence_transforms_with_precedence(direct, placements, &reference.neutron_role);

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
                        Some(crate::records::xref::XrefContainedPose {
                            carrier_record_index: pose.carrier_record_index,
                            frame_bytes: pose.frame_bytes.clone().into(),
                            contained_record_index: pose.contained_record_index,
                            owner_record_indices: pose.owner_record_indices.clone(),
                            transform: pose
                                .transform
                                .map(crate::records::xref::XrefPlacementTransform::try_from)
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
                        Some(crate::records::xref::XrefOwnedPose {
                            carrier_record_index: pose.carrier_record_index,
                            frame_bytes: pose.frame_bytes.clone().into(),
                            owner_record_indices: pose.owner_record_indices.clone(),
                            transform: pose
                                .transform
                                .map(crate::records::xref::XrefPlacementTransform::try_from)
                                .transpose()
                                .ok()?,
                            superseded: false,
                        })
                    })
                    .collect::<Vec<_>>();
                occurrences.push((placement, stream.clone(), pose, (contained, owned)));
            }
        }
        if occurrences.is_empty() {
            expanded.push(reference.clone());
            continue;
        }
        let keep_reference_id = table.derived_references.is_empty()
            && occurrences.len() == 1
            && legacy_attributed_placement_details(&occurrences[0].0.frame_bytes).is_some_and(
                |details| {
                    View::u16_le_at(
                        &occurrences[0].0.frame_bytes,
                        legacy_prefix::LEN
                            + legacy_attributes::LEN
                            + legacy_members::CONTROL
                            + details.lead,
                    ) == Some(legacy_identity_control::CONTROL_VALUE)
                },
            );
        for (
            occurrence_ordinal,
            (placement, stream, current_pose, (contained_poses, owned_poses)),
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
                    .map(crate::records::xref::XrefPlacementTransform::try_from)
                    .transpose()
                    .map_err(CodecError::NotImplemented)?,
                current_pose,
                contained_poses,
                owned_poses,
                ..reference.clone()
            });
        }
    }
    table.references = expanded;
    table.placement_failures = placement_failures;
    table.unbound_legacy_placements = unbound_legacy_placements;
    table.placement_overrides = placement_overrides;
    table.ambiguous_current_poses = ambiguous_current_poses;
    Ok(unread)
}

/// The occurrence records one Design stream stores.
struct OccurrenceRecords<'a> {
    bytes: &'a [u8],
    serializer_magic: Option<u32>,
    /// The component-path carrier records.
    carriers: Vec<IndexedRecord>,
    placements: Vec<OccurrencePlacement>,
    failures: Vec<OccurrencePlacementFailure>,
    /// The `pose_unstated` failures whose placement a two-element component
    /// path names.
    path_posed: Vec<OccurrencePlacementFailure>,
    /// Whether the stream has no metastream to frame its typed records.
    metadata_missing: bool,
}

/// Reads the occurrence records of the Design stream `entry`. The failure
/// names the entry whose bytes do not read: the stream, or its metastream.
fn occurrence_records<'a>(
    scan: &ContainerScan<'a>,
    entry: &str,
) -> Result<OccurrenceRecords<'a>, XrefFailure> {
    let in_stream = |error| XrefFailure::entry(entry, error);
    let bytes = scan.entry_bytes(entry).map_err(in_stream)?;
    let meta_entry = entry.strip_suffix("BulkStream.dat").and_then(|prefix| {
        scan.entries
            .iter()
            .find(|candidate| candidate.name.strip_prefix(prefix) == Some("MetaStream.dat"))
    });
    let (serializer_magic, headers, carriers, posed) = if let Some(meta_entry) = meta_entry {
        let in_meta = |error| XrefFailure::entry(&meta_entry.name, error);
        let meta = scan.parsed_metastream(&meta_entry.name).map_err(in_meta)?;
        let meta_bytes = scan.entry_bytes(&meta_entry.name).map_err(in_meta)?;
        let serializer_magic =
            crate::metastream::serializer_magic(meta_bytes, &meta_entry.name).map_err(in_meta)?;
        (
            Some(serializer_magic),
            typed_occurrence_placement_records(bytes, &meta).map_err(in_stream)?,
            component_path_records(bytes, &meta).map_err(in_stream)?,
            operation_table_targets(bytes, &meta).map_err(in_stream)?,
        )
    } else {
        (None, Vec::new(), Vec::new(), HashSet::new())
    };
    let (placements, mut failures) =
        occurrence_placements_with_failures(bytes, &headers, serializer_magic, None, Some(&posed))
            .map_err(in_stream)?;
    let posed_placements = carriers
        .iter()
        .filter_map(|record| bytes.get(record.offset..record.end))
        .filter_map(|body| posed_placement(body, serializer_magic))
        .collect::<HashSet<_>>();
    let path_posed = take_path_posed(&mut failures, &posed_placements);
    Ok(OccurrenceRecords {
        bytes,
        serializer_magic,
        carriers,
        placements,
        failures,
        path_posed,
        metadata_missing: meta_entry.is_none(),
    })
}

/// The placement whose pose a two-element component path states.
fn posed_placement(body: &[u8], serializer_magic: Option<u32>) -> Option<u64> {
    two_element_path(body, serializer_magic).map(|path| path.placement_record_index)
}

/// Take out the `pose_unstated` entries whose placement a two-element
/// component path names: that carrier states a pose of the placement.
fn take_path_posed(
    failures: &mut Vec<OccurrencePlacementFailure>,
    posed_placements: &HashSet<u64>,
) -> Vec<OccurrencePlacementFailure> {
    let (posed, kept) = std::mem::take(failures).into_iter().partition(|failure| {
        failure.pose_unstated
            && failure
                .carrier_record_index
                .is_some_and(|placement| posed_placements.contains(&placement))
    });
    *failures = kept;
    posed
}

/// The component-path carriers that name one placement.
enum CurrentPose {
    None,
    One(crate::records::xref::XrefCurrentPose),
    /// The carrier records of two or more matching carriers.
    Ambiguous(Vec<u64>),
}

/// The current pose of one placement: the unique component-path carrier in the
/// same Design stream whose path names this placement record and role.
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
        .map(crate::records::xref::XrefPlacementTransform::try_from)
        .transpose()
    else {
        return CurrentPose::None;
    };
    CurrentPose::One(crate::records::xref::XrefCurrentPose {
        carrier_record_index: pose.carrier_record_index,
        frame_bytes: pose.frame_bytes.clone().into(),
        transform,
        superseded: false,
    })
}

/// Select the exact `Component Insert` constructions for one Design stream
/// and external-reference role. The construction parser has already joined
/// each role to its scope-owned relation record and verified its carrier
/// transform, so the class tag is not an admission discriminator here.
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
            // a carrier that moved after the insertion keeps its own current matrix
            *construction_stream == stream
                && construction.neutron_role == role
                && !construction.carrier_moved()
        })
        .map(|(_, construction)| {
            (
                u64::from(construction.carrier_record_index),
                construction.transform().rows(),
            )
        })
        .collect::<Vec<_>>()
}

/// Apply a scope transform once to its carrier and keep the other placements.
/// A carrier that stores a placement other than the scope's insertion frame
/// keeps its own placement.
fn occurrence_transforms_with_precedence(
    direct: Vec<(u64, [[f64; 4]; 4])>,
    placements: &[OccurrencePlacement],
    role: &str,
) -> Vec<OccurrencePlacement> {
    let mut selected = Vec::new();
    let mut overridden = HashSet::new();
    for placement in placements
        .iter()
        .filter(|placement| placement.link_names.iter().any(|name| name == role))
    {
        let mut placement = placement.clone();
        if let Some((carrier, transform)) = direct
            .iter()
            .find(|(carrier, _)| *carrier == placement.carrier_record_index)
        {
            if !overridden.insert(*carrier) {
                continue;
            }
            if placement.transform.unwrap_or(IDENTITY_ROWS) == *transform {
                placement.transform = Some(*transform);
            }
        }
        selected.push(placement);
    }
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
    selected
}

/// Count placements whose carrier also has a scope-bound transform equal to
/// its own placement.
fn superseded_placement_count(
    direct: &[(u64, [[f64; 4]; 4])],
    placements: &[OccurrencePlacement],
    role: &str,
) -> usize {
    placements
        .iter()
        .filter(|placement| {
            placement.link_names.iter().any(|name| name == role)
                && direct.iter().any(|(carrier, transform)| {
                    *carrier == placement.carrier_record_index
                        && placement.transform.unwrap_or(IDENTITY_ROWS) == *transform
                })
        })
        .count()
}

/// The occurrence-placement records that the admitted direct operation tables
/// of one Design stream name.
fn operation_table_targets(
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
) -> Result<HashSet<u64>, CodecError> {
    let mut versions = std::collections::HashMap::new();
    for design_type in meta.types.iter().filter(|design_type| {
        design_type.module == "Fusion"
            && design_type
                .type_guid
                .as_str()
                .eq_ignore_ascii_case(operation_pose::TYPE_GUID)
    }) {
        for &entity in design_type.entities.values() {
            versions.insert(entity, design_type.version);
        }
    }
    if versions.is_empty() {
        return Ok(HashSet::new());
    }
    let frames = crate::metastream::primary_record_frames(meta, bytes.len())?;
    Ok(operation_pose::direct_table_targets(
        frames.iter().filter_map(|frame| {
            let version = *versions.get(&frame.entity_id)?;
            let body = bytes.get(frame.start..frame.member_end)?;
            (View::u64_le_at(body, 7) == Some(frame.entity_id)).then_some((version, body))
        }),
    ))
}

/// Return the `BulkStream` offsets whose type-table identity is the stable
/// occurrence-placement type. Dynamic class tags and record shape are not
/// sufficient because unrelated component records can share that shape.
fn typed_occurrence_placement_records(
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
) -> Result<Vec<IndexedRecord>, CodecError> {
    typed_records(bytes, meta, "Component", OCCURRENCE_PLACEMENT_TYPE_GUID)
}

/// The component-path records of one Design stream. The last primary record of
/// a stream ends at its closing references where zero bytes alone follow them
/// and both name a record.
fn component_path_records(
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
) -> Result<Vec<IndexedRecord>, CodecError> {
    let mut records = typed_records(bytes, meta, "CommonData", COMPONENT_PATH_TYPE_GUID)?;
    for record in records
        .iter_mut()
        .filter(|record| record.end == bytes.len())
    {
        if let Some(len) = bytes.get(record.offset..).and_then(component_path_len) {
            record.end = record.offset + len;
        }
    }
    Ok(records)
}

/// The length of the component-path record that starts `body`, where zero
/// bytes alone follow it.
fn component_path_len(body: &[u8]) -> Option<usize> {
    let content = body.iter().rposition(|byte| *byte != 0)? + 1;
    let longest = body.len().min(content + UNTYPED_REFERENCE_LEN);
    (content..=longest).find(|len| {
        body.get(..*len)
            .and_then(component_path_closing_chain)
            .is_some_and(|chain| chain.closings_name_records)
    })
}

/// Return the `BulkStream` record extents registered to one type-table
/// identity, checking each primary header against its registration.
fn typed_records(
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
    module: &str,
    type_guid: &str,
) -> Result<Vec<IndexedRecord>, CodecError> {
    let mut placement_entities = std::collections::HashMap::new();
    for (ordinal, design_type) in meta.types.iter().enumerate().filter(|(_, design_type)| {
        design_type.module == module
            && design_type
                .type_guid
                .as_str()
                .eq_ignore_ascii_case(type_guid)
    }) {
        for &entity in design_type.entities.values() {
            placement_entities.insert(entity, ordinal);
        }
    }
    let mut records = Vec::new();
    for frame in crate::metastream::primary_record_frames(meta, bytes.len())? {
        let Some(&ordinal) = placement_entities.get(&frame.entity_id) else {
            continue;
        };
        let header = bytes.get(frame.start..frame.member_end).ok_or_else(|| {
            CodecError::malformed(format_args!(
                "F3D {module} record index is outside its BulkStream"
            ))
        })?;
        if !crate::metastream::indexed_header_selects(header, ordinal, frame.entity_id) {
            return Err(CodecError::malformed(format_args!(
                "F3D {module} record header disagrees with its registered primary index"
            )));
        }
        records.push(IndexedRecord {
            offset: frame.start,
            end: frame.member_end,
        });
    }
    Ok(records)
}

#[derive(Debug)]
struct IndexedRecord {
    offset: usize,
    end: usize,
}

/// The transforms of every placement whose target path carries `role`, in
/// record order. One occurrence-placement record is one occurrence.
#[cfg(test)]
fn occurrence_transforms(
    placements: &[OccurrencePlacement],
    role: &str,
) -> Vec<Option<[[f64; 4]; 4]>> {
    placements
        .iter()
        .filter(|placement| placement.link_names.iter().any(|name| name == role))
        .map(|placement| placement.transform)
        .collect::<Vec<_>>()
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
    occurrence_guid: Option<crate::records::mesh::DesignRelaxedGuidText>,
    carrier_record_index: u64,
    owner: Option<XrefLocalOwner>,
    /// Cross-document link names carried by the path elements, in path order.
    /// The role-bearing element is not necessarily the first.
    link_names: Vec<String>,
    /// `None` is the stored identity form, which carries no matrix.
    transform: Option<[[f64; 4]; 4]>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OccurrencePlacementFailure {
    pub(crate) carrier_record_index: Option<u64>,
    /// Link names recovered from the valid target-path prefix.
    pub(crate) link_names: Vec<String>,
    /// The record closes as a compact legacy placement, which stores only the
    /// insertion frame, and no direct operation table names it. The placement
    /// is admitted at the insertion frame.
    pub(crate) pose_unstated: bool,
}

/// Parse every indexed record that closes exactly under the occurrence-placement
/// grammar, in record order.
#[cfg(test)]
fn occurrence_placements(
    bytes: &[u8],
    records: &[IndexedRecord],
    serializer_magic: Option<u32>,
) -> Vec<OccurrencePlacement> {
    occurrence_placements_filtered(bytes, records, serializer_magic, None)
}

/// Parse occurrence-placement records, optionally restricted by the
/// `MetaStream` type-table admission set.
#[cfg(test)]
fn occurrence_placements_filtered(
    bytes: &[u8],
    records: &[IndexedRecord],
    serializer_magic: Option<u32>,
    typed_offsets: Option<&HashSet<usize>>,
) -> Vec<OccurrencePlacement> {
    occurrence_placements_with_failures(bytes, records, serializer_magic, typed_offsets, None)
        .expect("test placement parse")
        .0
}

/// Parse admitted placement records and retain role names from records whose
/// target path is valid but whose remaining generation-specific payload is not.
///
/// With `posed`, a compact legacy placement that no direct operation table
/// names also yields a `pose_unstated` entry in the failures: its matrix is
/// the insertion frame, and the placement stays admitted at that frame.
fn occurrence_placements_with_failures(
    bytes: &[u8],
    records: &[IndexedRecord],
    serializer_magic: Option<u32>,
    typed_offsets: Option<&HashSet<usize>>,
    posed: Option<&HashSet<u64>>,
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
            (compact_legacy_placement(body) || prefixed_legacy_placement(body))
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

/// Parse one record body, header included, requiring the member sequence to end
/// exactly at the record end.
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
    // A record that closes as the wide legacy envelope keeps the wide reading
    // when it also closes as the compact member sequence: the compact reading
    // would add an owner whose component-path pose then replaces the scope
    // transform. Only the compact envelope proper takes the compact reading.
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
    let Some((link_name, _)) = grouped_component_insert_identity(body, 0, body.len(), record_index)
    else {
        return Ok(None);
    };
    let link_names = vec![link_name.to_string()];
    Ok(Some(OccurrencePlacement {
        frame_bytes: Vec::new(),
        occurrence_guid: None,
        carrier_record_index: u64::from(record_index),
        owner: None,
        link_names,
        transform: None,
    }))
}

/// Parse the placement generation that repeats the target identity after the
/// standard path and stores the identity flag beside that repeated target.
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
    occurrence_guid: crate::records::mesh::DesignRelaxedGuidText,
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
                && reference.transform.map_or_else(
                    || cadmpeg_ir::transform::Transform::identity().rows(),
                    crate::records::xref::XrefPlacementTransform::rows,
                ) == details
                    .transform
                    .unwrap_or_else(|| cadmpeg_ir::transform::Transform::identity().rows())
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
            && reference.transform.map_or_else(
                || cadmpeg_ir::transform::Transform::identity().rows(),
                crate::records::xref::XrefPlacementTransform::rows,
            ) == transform.map_or_else(
                || cadmpeg_ir::transform::Transform::identity().rows(),
                |(_, matrix)| matrix,
            ));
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

/// Re-read a retained current pose through the carrier parser and require it
/// to name this reference's role and placement record.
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
    [None, Some(crate::metastream::MODERN_SERIALIZER_MAGIC)]
        .into_iter()
        .filter_map(|magic| component_path_pose(&current.frame_bytes, magic))
        .any(|pose| {
            pose.carrier_record_index == current.carrier_record_index
                && pose.placement_record_index == source.carrier_record_index
                && match pose.legacy_target {
                    Some(target) => legacy_placement_target(&source.frame_bytes) == Some(target),
                    None => pose.role == reference.neutron_role.as_str(),
                }
                && pose.transform
                    == current
                        .transform
                        .map(crate::records::xref::XrefPlacementTransform::rows)
        })
}

pub(crate) fn legacy_placement_metadata_native(source: &XrefPlacementSource) -> bool {
    legacy_external_placement_details(&source.frame_bytes).is_some()
}

struct LegacyExternalPlacementDetails<'a> {
    carrier_record_index: u64,
    occurrence_guid: crate::records::mesh::DesignRelaxedGuidText,
    occurrence_guid_offset: usize,
    owner: u64,
    role: Utf16View<'a>,
    role_offset: usize,
    transform: Option<[[f64; 4]; 4]>,
    transform_offset: Option<usize>,
    /// Bytes that path elements before the target add to the fixed prefix.
    lead: usize,
    /// The byte before the ordinal of a compact placement that stores one.
    ordinal_prefix: Option<u8>,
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
        || !first
            .type_guid
            .eq_ignore_ascii_case(crate::records::feature::occurrence_transfer::COMPONENT_TYPE)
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
            at += 1;
            false
        }
        1 => {
            if View::u32_le_at(body, at + 1)? != 0 {
                return None;
            }
            at += legacy_empty_attributes::LEN;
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
        compact_legacy_members(body, &first, at + 1, Some(prefix))
    })
}

/// The members of a compact legacy placement from the ordinal at `at`, which
/// follows the one-byte `ordinal_prefix` when the frame stores one.
fn compact_legacy_members<'a>(
    body: &'a [u8],
    first: &LegacyOccurrenceTarget<'_>,
    at: usize,
    ordinal_prefix: Option<u8>,
) -> Option<LegacyExternalPlacementDetails<'a>> {
    let mut at = at;
    if View::u32_le_at(body, at)? == 0 {
        return None;
    }
    at += 4;
    let (metadata_guid, next) = lp_utf16_bounded_view(body, at, 36..=36)?;
    if !metadata_guid.is_guid_relaxed() {
        return None;
    }
    at = next;
    let occurrence_guid_offset = at + 4;
    let (occurrence_guid, next) = lp_utf16_bounded_view(body, at, 36..=36)?;
    let occurrence_guid = occurrence_guid.to_string().try_into().ok()?;
    at = next;
    if body.get(at) != Some(&0) {
        return None;
    }
    at += 1;
    let repeated = take_legacy_occurrence_reference(body, &mut at)?;
    if !first.names_same(&repeated) {
        return None;
    }
    let identity = *body.get(at)?;
    at += 1;
    let (transform, transform_offset) = match identity {
        1 => (None, None),
        0 => {
            let matrix = decode_rigid_matrix(body, at)?;
            let offset = at;
            at += 128;
            (Some(matrix), Some(offset))
        }
        _ => return None,
    };
    if View::u32_le_at(body, at)? != 0 {
        return None;
    }
    at += 4;
    let role_offset = at + 4;
    let (role, next) = lp_utf16_bounded_view(body, at, 1..=256)?;
    at = next;
    if body.get(at) != Some(&0) {
        return None;
    }
    at += 1;
    let Reference::Local {
        target: owner,
        inline_type_guid: None,
    } = take_reference(body, &mut at)?
    else {
        return None;
    };
    (owner != 0 && at == body.len()).then_some(LegacyExternalPlacementDetails {
        carrier_record_index: View::u64_le_at(body, legacy_prefix::ENTITY)?,
        occurrence_guid,
        occurrence_guid_offset,
        owner,
        role,
        role_offset,
        transform,
        transform_offset,
        lead: 0,
        ordinal_prefix,
        leading_null_discriminator_assumed: false,
        leading_target_differs_assumed: false,
    })
}

fn legacy_attributed_placement_details(body: &[u8]) -> Option<LegacyExternalPlacementDetails<'_>> {
    legacy_attributed_placement_generation(body, false)
        .or_else(|| legacy_attributed_placement_generation(body, true))
        .or_else(|| legacy_leading_path_placement_details(body))
}

/// The attributed legacy placement whose path holds elements before its
/// target. Each leading element is a null reference or a target reference,
/// and each stores a u32 discriminator. The frame after them is the
/// single-element frame, so the elements are retained in the source frame and
/// every later offset shifts by their length.
fn legacy_leading_path_placement_details(
    body: &[u8],
) -> Option<LegacyExternalPlacementDetails<'_>> {
    let count = usize::try_from(View::u32_le_at(body, legacy_prefix::PATH_COUNT)?).ok()?;
    if !(2..=LEADING_PATH_ELEMENTS_MAX + 1).contains(&count) {
        return None;
    }
    let mut at = legacy_prefix::TARGET_REFERENCE;
    let mut elements = Vec::with_capacity(count);
    for _ in 0..count {
        let start = at;
        let target = match *body.get(at)? {
            0 => {
                at += 1;
                None
            }
            _ => Some(take_legacy_occurrence_reference(body, &mut at)?),
        };
        let discriminator = View::u32_le_at(body, at)?;
        at += 4;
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
    let lead = last_start - legacy_prefix::TARGET_REFERENCE;
    let mut single = body.get(..legacy_prefix::PATH_COUNT)?.to_vec();
    single.extend_from_slice(&legacy_prefix::PATH_COUNT_VALUE.to_le_bytes());
    single.extend_from_slice(body.get(last_start..)?);
    let details = legacy_attributed_placement_generation(&single, false)
        .or_else(|| legacy_attributed_placement_generation(&single, true))?;
    let role_offset = details.role_offset.checked_add(lead)?;
    let units = usize::try_from(legacy_identity_tail::ROLE_LENGTH_VALUE).ok()?;
    Some(LegacyExternalPlacementDetails {
        carrier_record_index: details.carrier_record_index,
        occurrence_guid: details.occurrence_guid,
        occurrence_guid_offset: details.occurrence_guid_offset.checked_add(lead)?,
        owner: details.owner,
        role: lp_utf16_bounded_view(body, role_offset.checked_sub(4)?, units..=units)?.0,
        role_offset,
        transform: details.transform,
        transform_offset: match details.transform_offset {
            Some(offset) => Some(offset.checked_add(lead)?),
            None => None,
        },
        lead,
        ordinal_prefix: None,
        leading_null_discriminator_assumed,
        leading_target_differs_assumed,
    })
}

/// The most path elements before the target that an attributed legacy
/// placement stores.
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
    let attributes = body.get(prefix_len..)?;
    let attributes_len = legacy_placement_attributes_len(attributes)?;
    let members_start = prefix_len + attributes_len;
    let leading_len = if leading_placement {
        let flag_at = members_start + legacy_members::METADATA_GUID_LENGTH;
        match *body.get(flag_at)? {
            1 => 1,
            0 => {
                decode_rigid_matrix(body, flag_at + 1)?;
                129
            }
            _ => return None,
        }
    } else {
        0
    };
    let member_offset = |offset: usize| {
        offset
            + if offset >= legacy_members::METADATA_GUID_LENGTH {
                leading_len
            } else {
                0
            }
    };
    let members = body.get(members_start..members_start + legacy_members::LEN + leading_len)?;
    let control = View::u16_le_at(members, legacy_members::CONTROL)?;
    if (control != legacy_members::CONTROL_VALUE
        && !(control == legacy_identity_control::CONTROL_VALUE
            && (leading_placement || attributes_len == legacy_attributes::LEN)))
        || View::u32_le_at(members, legacy_members::ORDINAL)? == 0
        || members.get(member_offset(legacy_members::REFERENCE_SEPARATOR))
            != Some(&legacy_members::REFERENCE_SEPARATOR_VALUE)
    {
        return None;
    }
    for (offset, units) in [
        (
            member_offset(legacy_members::METADATA_GUID_LENGTH),
            legacy_members::METADATA_GUID_LENGTH_VALUE,
        ),
        (
            member_offset(legacy_members::TRACKING_GUID_LENGTH),
            legacy_members::TRACKING_GUID_LENGTH_VALUE,
        ),
    ] {
        let units = usize::try_from(units).ok()?;
        if !lp_utf16_bounded_view(members, offset, units..=units)?
            .0
            .is_guid_relaxed()
        {
            return None;
        }
    }
    let mut reference_end = member_offset(legacy_members::METADATA_REFERENCE);
    if !matches!(
        take_reference(members, &mut reference_end)?,
        Reference::CrossSegment { target, inline_type_guid: None, .. } if target != 0
    ) || reference_end != member_offset(legacy_members::REFERENCE_SEPARATOR)
    {
        return None;
    }
    let mut repeated_end = member_offset(legacy_members::REPEATED_TARGET_REFERENCE);
    let repeated = take_legacy_occurrence_reference(members, &mut repeated_end)?;
    if repeated_end != member_offset(legacy_members::IDENTITY_FLAG)
        || repeated.entity == 0
        || repeated.source_occurrence_identity == 0
        || !repeated
            .type_guid
            .eq_ignore_ascii_case(crate::records::feature::occurrence_transfer::COMPONENT_TYPE)
        || first.as_ref().is_some_and(|first| {
            repeated.entity != first.entity
                || repeated.source_occurrence_identity != first.source_occurrence_identity
                || !repeated.type_guid.eq_ignore_ascii_case(first.type_guid)
        })
    {
        return None;
    }
    let tail_start = members_start + legacy_members::LEN + leading_len;
    let tail = body.get(tail_start..)?;
    let (tail, identity_tail_start, transform) =
        match *members.get(member_offset(legacy_members::IDENTITY_FLAG))? {
            1 => (tail, tail_start, None),
            0 if tail.len() == legacy_matrix_tail::LEN => (
                tail.get(legacy_matrix_tail::ZERO..)?,
                tail_start + legacy_matrix_tail::ZERO,
                Some(decode_rigid_matrix(tail, legacy_matrix_tail::MATRIX)?),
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
    Some(LegacyExternalPlacementDetails {
        carrier_record_index: View::u64_le_at(body, legacy_prefix::ENTITY)?,
        occurrence_guid: lp_utf16_bounded_view(
            members,
            member_offset(legacy_members::TRACKING_GUID_LENGTH),
            tracking_units..=tracking_units,
        )?
        .0
        .to_string()
        .try_into()
        .ok()?,
        occurrence_guid_offset: members_start
            + member_offset(legacy_members::TRACKING_GUID_LENGTH)
            + 4,
        owner,
        role,
        role_offset: identity_tail_start + legacy_identity_tail::ROLE_LENGTH + 4,
        transform,
        transform_offset: transform.map(|_| tail_start + legacy_matrix_tail::MATRIX),
        lead: 0,
        ordinal_prefix: None,
        leading_null_discriminator_assumed: false,
        leading_target_differs_assumed: false,
    })
}

/// A `Component Insert` carrier stored as an attributed legacy placement, with
/// absolute offsets.
pub(crate) struct AttributedInsertCarrier {
    pub(crate) role: String,
    pub(crate) role_offset: usize,
    pub(crate) transform_offset: Option<usize>,
    pub(crate) occurrence_key:
        crate::records::identity::Located<crate::records::mesh::DesignRelaxedGuidText>,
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
        occurrence_key: crate::records::identity::Located {
            value: details.occurrence_guid,
            offset: cadmpeg_core::decode::u64_from_index(
                carrier_at.checked_add(details.occurrence_guid_offset)?,
            ),
        },
    })
}

fn legacy_placement_attributes_len(body: &[u8]) -> Option<usize> {
    if body.get(legacy_empty_attributes::MARKER) != Some(&legacy_empty_attributes::MARKER_VALUE) {
        return None;
    }
    match View::u32_le_at(body, legacy_empty_attributes::COUNT)? {
        legacy_empty_attributes::COUNT_VALUE => Some(legacy_empty_attributes::LEN),
        legacy_attributes::COUNT_VALUE => {
            let body = body.get(..legacy_attributes::LEN)?;
            for (offset, units, expected) in [
                (
                    legacy_attributes::PARENT_NAME_LENGTH,
                    legacy_attributes::PARENT_NAME_LENGTH_VALUE,
                    legacy_attributes::PARENT_NAME_VALUE.as_slice(),
                ),
                (
                    legacy_attributes::PARENT_TYPE_LENGTH,
                    legacy_attributes::PARENT_TYPE_LENGTH_VALUE,
                    legacy_attributes::PARENT_TYPE_VALUE.as_slice(),
                ),
                (
                    legacy_attributes::RESOLUTION_NAME_LENGTH,
                    legacy_attributes::RESOLUTION_NAME_LENGTH_VALUE,
                    legacy_attributes::RESOLUTION_NAME_VALUE.as_slice(),
                ),
                (
                    legacy_attributes::RESOLUTION_TYPE_LENGTH,
                    legacy_attributes::RESOLUTION_TYPE_LENGTH_VALUE,
                    legacy_attributes::RESOLUTION_TYPE_VALUE.as_slice(),
                ),
                (
                    legacy_attributes::SELF_NAME_LENGTH,
                    legacy_attributes::SELF_NAME_LENGTH_VALUE,
                    legacy_attributes::SELF_NAME_VALUE.as_slice(),
                ),
                (
                    legacy_attributes::SELF_TYPE_LENGTH,
                    legacy_attributes::SELF_TYPE_LENGTH_VALUE,
                    legacy_attributes::SELF_TYPE_VALUE.as_slice(),
                ),
            ] {
                let units = usize::try_from(units).ok()?;
                if lp_ascii_strict(body, offset, units..=units)?.0.as_bytes() != expected {
                    return None;
                }
            }
            (body.get(legacy_attributes::PARENT_VALUE)
                == Some(&legacy_attributes::PARENT_VALUE_VALUE)
                && View::u32_le_at(body, legacy_attributes::RESOLUTION_VALUE)?
                    == legacy_attributes::RESOLUTION_VALUE_VALUE
                && body.get(legacy_attributes::SELF_VALUE)
                    == Some(&legacy_attributes::SELF_VALUE_VALUE))
            .then_some(legacy_attributes::LEN)
        }
        _ => None,
    }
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
    at += 4;
    let (metadata_guid, next) = xref_some!(lp_utf16_bounded(body, at, 36..=36));
    if !is_guid_relaxed(&metadata_guid) {
        return Ok(None);
    }
    let (occurrence_guid, next) = xref_some!(lp_utf16_bounded(body, next, 36..=36));
    let occurrence_guid = xref_some!(occurrence_guid.try_into().ok());
    at = next;
    if body.get(at) == Some(&0) {
        at += 1;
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
        if cross_document_target(&repeated, ROOT_COMPONENT_TYPE_GUID).is_none() {
            return Ok(None);
        }
        link_names.push(xref_some!(repeated.link_name()).to_owned());
    }
    if repeated.target() == Some(0) {
        return Ok(None);
    }
    let role = xref_some!(repeated.link_name()).to_owned();
    let role_offset = xref_some!(reference_role_offset(body, repeated_start));
    let transform = match *xref_some!(body.get(at)) {
        1 => {
            at += 1;
            None
        }
        0 => {
            at += 1;
            let offset = at;
            let matrix = xref_some!(decode_rigid_matrix(body, at));
            at = xref_some!(at.checked_add(128));
            Some((offset, matrix))
        }
        _ => return Ok(None),
    };
    if xref_some!(View::u32_le_at(body, at)) != 0 {
        return Ok(None);
    }
    at += 4;
    let (final_role, next) = xref_some!(lp_utf16_bounded(body, at, 0..=256));
    if final_role != role {
        return Ok(None);
    }
    at = next;
    if body.get(at) != Some(&0) {
        return Ok(None);
    }
    at += 1;
    let (target, type_guid) =
        xref_some!(xref_some!(take_owned_reference(body, &mut at)).into_local());
    Ok(
        (target != 0 && at == body.len()).then_some(RepeatedTargetPlacementDetails {
            occurrence_guid,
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
    at = lp_utf16_bounded_view(body, at, 0..=64)?.1.checked_add(1)?;
    if let Some((guid, end)) = lp_ascii_strict(body, at, 36..=36) {
        if crate::bytes::is_guid_hyphenated(guid) {
            at = end;
        }
    }
    at.checked_add(4)
}

/// Bind a repeated-target occurrence carrier to a Component Insert scope
/// through its relation record.
pub(crate) fn repeated_target_component_insert(
    bytes: &[u8],
    carrier_at: usize,
    relation_at: usize,
    carrier_record_index: u32,
    expected_transform: [[f64; 4]; 4],
) -> Result<Option<(String, usize, Option<usize>)>, CodecError> {
    let (role, role_offset, transform) = xref_some!(repeated_target_component_insert_carrier(
        bytes,
        carrier_at,
        relation_at,
        carrier_record_index
    )?);
    if transform.map_or(IDENTITY_ROWS, |(_, matrix)| matrix) != expected_transform {
        return Ok(None);
    }
    Ok(Some((
        role,
        role_offset,
        transform.map(|(offset, _)| offset),
    )))
}

/// Role, role payload offset, and stored `(offset, matrix)` placement of an
/// insert carrier; `None` placement is the stored identity form.
pub(crate) type InsertCarrierPlacement = (String, usize, Option<(usize, [[f64; 4]; 4])>);

/// The role, its payload offset, and the stored placement of the
/// repeated-target occurrence carrier that ends at the relation record of a
/// `Component Insert` scope. `None` placement is the stored identity form.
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
    Ok(Some((
        details.role,
        carrier_at + details.role_offset,
        details
            .transform
            .map(|(offset, matrix)| (carrier_at + offset, matrix)),
    )))
}

/// Parse the grouped identity carrier used by the compact `Component Insert`
/// generation. The carrier has no matrix; its placement is the stored
/// identity transform. The repeated GUID and role fields are part of the
/// carrier grammar, not an occurrence-count signal.
pub(crate) fn grouped_component_insert_identity(
    bytes: &[u8],
    carrier_at: usize,
    relation_at: usize,
    carrier_record_index: u32,
) -> Option<(Utf16View<'_>, usize)> {
    grouped_component_insert_identity_with_layout(
        bytes,
        carrier_at,
        relation_at,
        carrier_record_index,
        "382",
    )
}

/// Parse the class-380 grouped identity carrier used by the class-410/class-261
/// `Component Insert` generation.
pub(crate) fn grouped_component_insert_identity_class380(
    bytes: &[u8],
    carrier_at: usize,
    relation_at: usize,
    carrier_record_index: u32,
) -> Option<(Utf16View<'_>, usize)> {
    grouped_component_insert_identity_with_layout(
        bytes,
        carrier_at,
        relation_at,
        carrier_record_index,
        "380",
    )
}

/// Parse the class-369 grouped identity carrier used by the class-426/class-258
/// `Component Insert` generation.
pub(crate) fn grouped_component_insert_identity_class369(
    bytes: &[u8],
    carrier_at: usize,
    relation_at: usize,
    carrier_record_index: u32,
) -> Option<(Utf16View<'_>, usize)> {
    grouped_component_insert_identity_with_layout(
        bytes,
        carrier_at,
        relation_at,
        carrier_record_index,
        "369",
    )
}

/// Parse the variable-role grouped identity carrier used by the class-434/
/// class-266 `Component Insert` generation.
pub(crate) fn grouped_component_insert_identity_class341(
    bytes: &[u8],
    carrier_at: usize,
    relation_at: usize,
    carrier_record_index: u32,
) -> Option<(Utf16View<'_>, usize)> {
    grouped_component_insert_identity_with_layout(
        bytes,
        carrier_at,
        relation_at,
        carrier_record_index,
        "341",
    )
}

fn grouped_component_insert_identity_with_layout<'a>(
    bytes: &'a [u8],
    carrier_at: usize,
    relation_at: usize,
    carrier_record_index: u32,
    expected_class_tag: &str,
) -> Option<(Utf16View<'a>, usize)> {
    const MARKER_AFTER_ROLE: &[u8] = &[0, 1, 0, 0, 0, 0, 1, 0, 0, 0];
    const CLASS_369_GUID_ROLE_MARKER: &[u8] = &[0, 3, 0, 0, 0, 0, 1, 0, 0, 0];
    const CLASS_369_EXTERNAL_ROLE_MARKER: &[u8] = &[0, 4, 0, 0, 0, 0, 1, 0, 0, 0];
    const MARKER_AFTER_METADATA: &[u8] = &[0, 1, 3, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0];
    const MARKER_AFTER_PLACEMENT: &[u8] = &[0, 1, 0, 0, 0, 0];
    const CLASS_341_REPEAT_MARKER: &[u8] = &[1, 0, 0, 0, 0];
    const CLOSURE: &[u8] = &[0, 1, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0];

    let (class_tag, after_tag) =
        lp_ascii_filtered_view(bytes, carrier_at, 3..=3, u8::is_ascii_digit)?;
    let carrier_span = relation_at.checked_sub(carrier_at)?;
    if class_tag != expected_class_tag
        || after_tag != carrier_at + 7
        || View::u32_le_at(bytes, after_tag) != Some(carrier_record_index)
        || (expected_class_tag != "369"
            && expected_class_tag != "341"
            && carrier_span != grouped_identity_layout::LEN)
        || ((expected_class_tag == "369" || expected_class_tag == "341")
            && carrier_span < grouped_identity_layout::LEN)
        || bytes.get(carrier_at + 11..carrier_at + 19)? != [0; 8]
        || bytes.get(carrier_at + 19) != Some(&1)
        || bytes.get(carrier_at + 20..carrier_at + 24)? != [1, 0, 0, 0]
        || bytes.get(carrier_at + 24) != Some(&1)
        || bytes.get(carrier_at + 33) != Some(&1)
        || bytes.get(carrier_at + 34..carrier_at + 38)? != [0; 4]
    {
        return None;
    }
    let occurrence_identity = View::u64_le_at(
        bytes,
        carrier_at + grouped_identity_layout::OCCURRENCE_IDENTITY,
    )?;
    let (component_guid, mut at) = lp_utf16_bounded_view(
        bytes,
        carrier_at + grouped_identity_layout::FIRST_COMPONENT_GUID,
        36..=36,
    )?;
    if !component_guid.is_guid_relaxed() {
        return None;
    }
    if bytes.get(at) != Some(&0) {
        return None;
    }
    at += 1;
    let (type_guid, next) = lp_ascii_strict(bytes, at, 36..=36)?;
    if !is_guid_relaxed(type_guid) {
        return None;
    }
    at = next;
    let first_role_at = at;
    let variable_role = matches!(expected_class_tag, "341" | "369");
    let role_bounds = if variable_role { 36..=256 } else { 36..=36 };
    let (role, next) = lp_utf16_bounded_view(bytes, at, role_bounds.clone())?;
    let valid_role = if variable_role {
        role.is_guid_relaxed() || role.is_guid_urn_role()
    } else {
        role.is_guid_relaxed()
    };
    if !valid_role {
        return None;
    }
    at = next;
    let marker_after_role = if expected_class_tag == "369" {
        if role.len() == 36 {
            CLASS_369_GUID_ROLE_MARKER
        } else {
            CLASS_369_EXTERNAL_ROLE_MARKER
        }
    } else {
        MARKER_AFTER_ROLE
    };
    if bytes.get(at..at + marker_after_role.len())? != marker_after_role {
        return None;
    }
    at += marker_after_role.len();

    let (metadata_guid_a, next) = lp_utf16_bounded_view(bytes, at, 36..=36)?;
    if !metadata_guid_a.is_guid_relaxed() {
        return None;
    }
    at = next;
    let (metadata_guid_b, next) = lp_utf16_bounded_view(bytes, at, 36..=36)?;
    if !metadata_guid_b.is_guid_relaxed() {
        return None;
    }
    at = next;
    if expected_class_tag == "341" {
        if bytes.get(at..at + 2)? != [0, 1]
            || View::u64_le_at(bytes, at + 2)? != occurrence_identity
        {
            return None;
        }
        at += 10;
        if bytes.get(at..at + CLASS_341_REPEAT_MARKER.len())? != CLASS_341_REPEAT_MARKER {
            return None;
        }
        at += CLASS_341_REPEAT_MARKER.len();
    } else {
        if bytes.get(at..at + MARKER_AFTER_METADATA.len())? != MARKER_AFTER_METADATA {
            return None;
        }
        at += MARKER_AFTER_METADATA.len();
    }

    let (repeated_component_guid, next) = lp_utf16_bounded_view(bytes, at, 36..=36)?;
    if !repeated_component_guid.is_guid_relaxed()
        || !repeated_component_guid.eq_ignore_ascii_case(component_guid)
    {
        return None;
    }
    at = next;
    if bytes.get(at) != Some(&0) {
        return None;
    }
    at += 1;
    let (repeated_type_guid, next) = lp_ascii_strict(bytes, at, 36..=36)?;
    if !is_guid_relaxed(repeated_type_guid) || !repeated_type_guid.eq_ignore_ascii_case(type_guid) {
        return None;
    }
    at = next;
    let (repeated_role, next) = lp_utf16_bounded_view(bytes, at, role_bounds.clone())?;
    if !repeated_role.eq_ignore_ascii_case(role) {
        return None;
    }
    at = next;
    if bytes.get(at..at + MARKER_AFTER_PLACEMENT.len())? != MARKER_AFTER_PLACEMENT {
        return None;
    }
    at += MARKER_AFTER_PLACEMENT.len();

    let (final_role, next) = lp_utf16_bounded_view(bytes, at, role_bounds)?;
    if !final_role.eq_ignore_ascii_case(role) {
        return None;
    }
    at = next;
    if bytes.get(at..at + CLOSURE.len())? != CLOSURE || at + CLOSURE.len() != relation_at {
        return None;
    }
    Some((role, first_role_at + 4))
}

/// Parse the current placement envelope: a standard target path, an optional
/// rigid matrix, and the generation-selected reference runs.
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

/// The transform of a placement body that closes at its record end.
struct ClosedPlacement {
    /// `None` is the stored identity form.
    transform: Option<[[f64; 4]; 4]>,
    tail_offset: usize,
    /// Whether both closing references are non-null with a target other than `0`.
    closings_name_records: bool,
}

/// Read the optional identity marker, the matrix it selects, and the closing
/// reference runs, which must end at the record end.
fn placement_matrix_and_tail(
    body: &[u8],
    at: usize,
    serializer_magic: Option<u32>,
) -> Option<ClosedPlacement> {
    placement_matrix_and_tail_with(body, at, serializer_magic, decode_rigid_matrix, false)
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
) -> Option<ClosedPlacement> {
    component_path_closing_with(body, at, serializer_magic, decode_matrix, false)
}

fn component_path_closing_with(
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

/// Reads a 4x4 matrix at an offset and admits or refuses its linear block.
type MatrixDecoder = fn(&[u8], usize) -> Option<[[f64; 4]; 4]>;

/// [`placement_matrix_and_tail`] with the matrix admission chosen by the caller.
fn placement_matrix_and_tail_with(
    body: &[u8],
    at: usize,
    serializer_magic: Option<u32>,
    decode_matrix: MatrixDecoder,
    allow_legacy_closing: bool,
) -> Option<ClosedPlacement> {
    // The identity marker is absent in the oldest container generation, which
    // always stores the matrix. Both readings start with a zero byte when the
    // marker is present and the matrix follows, so the record end decides.
    for identity_marker in [true, false] {
        let mut cursor = at;
        let mut transform = None;
        if identity_marker {
            match body.get(cursor) {
                Some(1) => cursor += 1,
                Some(0) => {
                    let Some(matrix) = decode_matrix(body, cursor + 1) else {
                        continue;
                    };
                    transform = Some(matrix);
                    cursor += 129;
                }
                _ => continue,
            }
        } else {
            let Some(matrix) = decode_matrix(body, cursor) else {
                continue;
            };
            transform = Some(matrix);
            cursor += 128;
        }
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

/// The tag byte of a closing run that stores the numbers of its occurrences.
pub(crate) const NUMBERED_CHAIN: u8 = 3;

struct ClosingOccurrenceChain<'a> {
    references: View<'a>,
    count: usize,
    closings_name_records: bool,
    /// The number of occurrence numbers of a run without references.
    numbers: u32,
}

fn component_path_closing_chain(body: &[u8]) -> Option<ClosingOccurrenceChain<'_>> {
    let (_, at) = occurrence_path_members(body)?;
    if body.get(at) != Some(&0) {
        return None;
    }
    let placement = [None, Some(crate::metastream::MODERN_SERIALIZER_MAGIC)]
        .into_iter()
        .find_map(|magic| {
            placement_matrix_and_tail_with(body, at + 1, magic, decode_orthonormal_matrix, false)
        })?;
    let mut view = View::over_retained(body);
    view.seek(placement.tail_offset)?;
    let count = view.u32_le()?;
    let count = view.counted(u64::from(count), 1)?.get();
    let start = view.position();
    let mut end = start;
    for _ in 0..count {
        take_reference(body, &mut end)?;
    }
    let numbers = if count == 0 && body.get(end) == Some(&NUMBERED_CHAIN) {
        View::u32_le_at(body, end + 1)?
    } else {
        0
    };
    Some(ClosingOccurrenceChain {
        references: view.child(start, end)?,
        count,
        closings_name_records: placement.closings_name_records,
        numbers,
    })
}

pub(crate) fn component_path_names_contained(body: &[u8], placement: u64, target: u64) -> bool {
    let Some((members, _)) = occurrence_path_members(body) else {
        return false;
    };
    let Some(elements) =
        ordered_contained_elements(&members).or_else(|| nested_contained_elements(&members))
    else {
        return false;
    };
    elements.placement_record_index == placement
        && elements.contained_record_index == target
        && component_path_closing_chain(body)
            .is_some_and(|chain| chain.names_contained(placement, target, elements.role))
}

impl ClosingOccurrenceChain<'_> {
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
    /// The carrier's own indexed record.
    pub(crate) carrier_record_index: u64,
    /// The occurrence-placement record that the path's local element names.
    pub(crate) placement_record_index: u64,
    /// The occurrence role of the path's cross-document element. Empty for a
    /// legacy target element, which stores no link name.
    pub(crate) role: String,
    /// The entity and source occurrence identity of a legacy target element.
    pub(crate) legacy_target: Option<(u64, u64)>,
    /// `None` is the stored identity form.
    pub(crate) transform: Option<[[f64; 4]; 4]>,
    /// The complete carrier record, header included.
    pub(crate) frame_bytes: Vec<u8>,
}

/// The own component path of an external occurrence with exactly two elements:
/// the referenced design and this document's occurrence placement.
struct TwoElementPath {
    placement_record_index: u64,
    role: String,
    legacy_target: Option<(u64, u64)>,
    /// The local owners that the closing occurrence chain names before the
    /// placement, innermost first. `None` when the record closes in another
    /// form.
    chain_owners: Option<Vec<u64>>,
    transform: Option<[[f64; 4]; 4]>,
}

fn two_element_path(body: &[u8], serializer_magic: Option<u32>) -> Option<TwoElementPath> {
    if let Some((legacy_target, placement_record_index, at)) = legacy_root_component_path(body) {
        if body.get(at) != Some(&0) {
            return None;
        }
        let closed = component_path_closing(body, at + 1, serializer_magic, decode_rigid_matrix)?;
        return Some(TwoElementPath {
            placement_record_index,
            role: String::new(),
            legacy_target: Some(legacy_target),
            chain_owners: closing_chain_owners(body, closed.tail_offset, placement_record_index),
            transform: closed.transform,
        });
    }
    let (members, at) = occurrence_path_members(body)?;
    let [(first, _), (second, _)] = members.as_slice() else {
        return None;
    };
    // Both element orders occur: the cross-document element can precede or
    // follow the local element.
    let orders = [(first, second), (second, first)];
    let (document, role, placement_record_index) =
        orders.into_iter().find_map(|(document, placement)| {
            let role = document.link_name()?;
            Some((document, role, typed_local_placement(placement)?))
        })?;
    if body.get(at) != Some(&0) {
        return None;
    }
    let closed = component_path_closing(body, at + 1, serializer_magic, decode_rigid_matrix)?;
    let chain_owners = if cross_document_target(document, ROOT_COMPONENT_TYPE_GUID).is_some() {
        closing_chain_owners(body, closed.tail_offset, placement_record_index)
    } else {
        None
    };
    Some(TwoElementPath {
        placement_record_index,
        role: role.to_owned(),
        legacy_target: None,
        chain_owners,
        transform: closed.transform,
    })
}

/// The local owners that a closing occurrence chain names before
/// `placement`, innermost first. `None` when the chain does not end with
/// `placement`.
fn closing_chain_owners(body: &[u8], tail_offset: usize, placement: u64) -> Option<Vec<u64>> {
    match closing_local_prefix(body, tail_offset)?.as_slice() {
        [owners @ .., last] if *last == placement => Some(owners.iter().rev().copied().collect()),
        _ => None,
    }
}

/// Whether `body` is an own component path with two elements whose closing
/// occurrence chain names the placement alone.
pub(crate) fn own_path_chain_is_placement(body: &[u8]) -> bool {
    [None, Some(crate::metastream::MODERN_SERIALIZER_MAGIC)]
        .into_iter()
        .filter_map(|magic| two_element_path(body, magic))
        .any(|path| path.chain_owners.is_some_and(|owners| owners.is_empty()))
}

/// Parse a component-path carrier whose path is one cross-document element and
/// one local element that names an occurrence-placement record, in either order,
/// or a legacy root-component target and a local element in either order. A
/// carrier whose closing chain names local owners is an [`OwnedPathPose`].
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
        role: path.role,
        legacy_target: path.legacy_target,
        transform: path.transform,
        frame_bytes: body.to_vec(),
    })
}

/// The path of a component-path carrier with exactly two elements: a legacy
/// target of the root-component type and a local occurrence-placement element
/// in either order. Returns the target's entity and source
/// occurrence identity, the placement record, and the offset after the path.
fn legacy_root_component_path(body: &[u8]) -> Option<((u64, u64), u64, usize)> {
    let (_, after_tag) = lp_ascii_strict(body, 0, 3..=3)?;
    let mut at = lp_ascii_strict(body, after_tag.checked_add(8)?, 0..=256)?.1;
    if body.get(at) != Some(&1) || View::u32_le_at(body, at + 1)? != 2 {
        return None;
    }
    at += 5;
    [true, false]
        .into_iter()
        .find_map(|document_first| legacy_root_component_path_order(body, at, document_first))
}

fn legacy_root_component_path_order(
    body: &[u8],
    mut at: usize,
    document_first: bool,
) -> Option<((u64, u64), u64, usize)> {
    let placement = if document_first {
        None
    } else {
        let placement = typed_local_placement(&take_owned_reference(body, &mut at)?)?;
        View::u32_le_at(body, at)?;
        at += 4;
        Some(placement)
    };
    let target = take_legacy_occurrence_reference(body, &mut at)?;
    if target.entity == 0
        || target.source_occurrence_identity == 0
        || !target
            .type_guid
            .eq_ignore_ascii_case(ROOT_COMPONENT_TYPE_GUID)
    {
        return None;
    }
    let target = (target.entity, target.source_occurrence_identity);
    View::u32_le_at(body, at)?;
    at += 4;
    let placement_record_index = match placement {
        Some(placement) => placement,
        None => {
            let placement = typed_local_placement(&take_owned_reference(body, &mut at)?)?;
            View::u32_le_at(body, at)?;
            at += 4;
            placement
        }
    };
    Some((target, placement_record_index, at))
}

/// The entity and source occurrence identity of the legacy target that opens a
/// legacy attributed occurrence-placement record.
pub(crate) fn legacy_placement_target(body: &[u8]) -> Option<(u64, u64)> {
    if let Some(lead) = legacy_external_placement_details(body).map(|details| details.lead) {
        let mut at = legacy_prefix::TARGET_REFERENCE + lead;
        let target = take_legacy_occurrence_reference(body, &mut at)?;
        return Some((target.entity, target.source_occurrence_identity));
    }
    legacy_occurrence_placement_details(body)?;
    let (_, target) = legacy_occurrence_prefix(body, false)?;
    target
}

/// The source occurrence identity of the legacy target references of a
/// legacy attributed, compact, or typed occurrence-placement record.
pub(crate) fn legacy_source_occurrence_identity(body: &[u8]) -> Option<u64> {
    legacy_placement_target(body).map(|(_, identity)| identity)
}

/// Type-table identity of a Design root-component aggregate, which a
/// component-path element names in a referenced design.
const ROOT_COMPONENT_TYPE_GUID: &str = "E03784ED-5E19-4E14-B9F2-3B07017018CD";

/// The world pose that a `CommonData` component-path carrier stores for an
/// occurrence inside an external occurrence
/// ([spec §1.4](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#14-external-references)).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ContainedPathPose {
    /// The carrier's own indexed record.
    pub(crate) carrier_record_index: u64,
    /// The occurrence role of the contained occurrence's placement, or empty
    /// for a legacy target element.
    pub(crate) role: String,
    /// The source occurrence identity of a legacy contained element.
    pub(crate) legacy_identity: Option<u64>,
    /// The root component record of the design that the contained occurrence places.
    pub(crate) component_record_index: u64,
    /// The contained occurrence's placement record in the referenced design.
    pub(crate) contained_record_index: u64,
    /// This document's occurrence-placement record of the external occurrence.
    pub(crate) placement_record_index: u64,
    /// The local occurrence carriers that hold the external occurrence, innermost first.
    pub(crate) owner_record_indices: Vec<u64>,
    /// `None` is the stored identity form.
    pub(crate) transform: Option<[[f64; 4]; 4]>,
    /// The complete carrier record, header included.
    pub(crate) frame_bytes: Vec<u8>,
}

/// Parse a component-path carrier of an occurrence inside an external occurrence.
/// The path is either two cross-document elements of one role (a root
/// component, then an occurrence placement in the referenced design), this
/// document's occurrence placement, and its local owners; or the root
/// component of a design that the referenced design places, this document's
/// occurrence placement, and that nested occurrence's placement in the
/// referenced design, with the document placement before or after the root
/// component. Legacy target elements are also admitted in locals-first,
/// document-first, nested, and multi-occurrence forms.
pub(crate) fn contained_component_path_pose(
    body: &[u8],
    serializer_magic: Option<u32>,
) -> Option<ContainedPathPose> {
    if let Some((members, at)) = occurrence_path_members(body) {
        let elements =
            ordered_contained_elements(&members).or_else(|| nested_contained_elements(&members))?;
        if body.get(at) != Some(&0) {
            return None;
        }
        let ClosedPlacement { transform, .. } =
            component_path_closing(body, at + 1, serializer_magic, decode_rigid_matrix)?;
        return Some(ContainedPathPose {
            carrier_record_index: View::u64_le_at(body, 7)?,
            role: elements.role.to_owned(),
            legacy_identity: None,
            component_record_index: elements.component_record_index,
            contained_record_index: elements.contained_record_index,
            placement_record_index: elements.placement_record_index,
            owner_record_indices: elements.owner_record_indices,
            transform,
            frame_bytes: body.to_vec(),
        });
    }
    legacy_contained_component_path_pose(body, serializer_magic)
}

#[derive(Clone, Copy)]
enum LegacyPathMember<'a> {
    Local(u64),
    Legacy(LegacyOccurrenceTarget<'a>),
}

/// Read a non-zero legacy cross-document occurrence target reference.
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

/// Read the path members and end offset of a legacy component-path carrier
/// mixing local occurrence placements and legacy cross-document targets.
fn legacy_occurrence_path_members(body: &[u8]) -> Option<(Vec<LegacyPathMember<'_>>, usize)> {
    let (_, after_tag) = lp_ascii_strict(body, 0, 3..=3)?;
    let mut at = lp_ascii_strict(body, after_tag.checked_add(8)?, 0..=256)?.1;
    if body.get(at) != Some(&1) {
        return None;
    }
    let count = usize::try_from(View::u32_le_at(body, at + 1)?).ok()?;
    if !(2..=4096).contains(&count) {
        return None;
    }
    at += 5;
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
        at += 4;
    }
    has_legacy.then_some((members, at))
}

/// Read the leading local occurrence records of a closing occurrence chain.
fn closing_local_prefix(body: &[u8], tail_offset: usize) -> Option<Vec<u64>> {
    let count = usize::try_from(View::u32_le_at(body, tail_offset)?).ok()?;
    if count == 0 || count > 256 {
        return None;
    }
    let mut at = tail_offset + 4;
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

/// Split local path records into `(placement_record_index, owners_innermost_first)`.
fn resolve_legacy_local_chain(
    locals: &[u64],
    closing_locals: Option<&[u64]>,
) -> Option<(u64, Vec<u64>)> {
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

struct LegacyContainedSummary {
    local_targets: Vec<u64>,
    component_record_index: u64,
    contained_record_index: u64,
    legacy_identity: u64,
    nested: bool,
}

fn parse_legacy_contained_members(
    members: &[LegacyPathMember<'_>],
) -> Option<LegacyContainedSummary> {
    if members.len() < 3 {
        return None;
    }
    let mut local_targets = Vec::new();
    let mut xdocs = Vec::new();
    let mut phase = 0u8;
    for &member in members {
        match member {
            LegacyPathMember::Local(id) => {
                local_targets.push(id);
                phase = match phase {
                    0 | 1 => 1,
                    2 | 3 => 3,
                    _ => return None,
                };
            }
            LegacyPathMember::Legacy(target) => {
                phase = match phase {
                    0 | 2 => 2,
                    1 | 4 => 4,
                    3 if xdocs.len() == 1 => 4,
                    _ => return None,
                };
                xdocs.push(target);
            }
        }
    }
    if local_targets.is_empty() || xdocs.len() < 2 {
        return None;
    }
    let root = xdocs[0];
    if !root
        .type_guid
        .eq_ignore_ascii_case(ROOT_COMPONENT_TYPE_GUID)
        || !xdocs[1..].iter().all(|xdoc| {
            xdoc.type_guid
                .eq_ignore_ascii_case(OCCURRENCE_PLACEMENT_TYPE_GUID)
        })
    {
        return None;
    }
    let (nested, legacy_identity) = if xdocs.len() == 2 {
        let nested = root.source_occurrence_identity != xdocs[1].source_occurrence_identity;
        if nested
            && !matches!(members.first(), Some(LegacyPathMember::Local(_)))
            && !matches!(members.get(1), Some(LegacyPathMember::Local(_)))
        {
            return None;
        }
        (nested, xdocs[1].source_occurrence_identity)
    } else {
        if !xdocs[1..]
            .iter()
            .all(|xdoc| xdoc.source_occurrence_identity == root.source_occurrence_identity)
        {
            return None;
        }
        (false, root.source_occurrence_identity)
    };
    Some(LegacyContainedSummary {
        local_targets,
        component_record_index: root.entity,
        contained_record_index: xdocs[1].entity,
        legacy_identity,
        nested,
    })
}

fn legacy_contained_component_path_pose(
    body: &[u8],
    serializer_magic: Option<u32>,
) -> Option<ContainedPathPose> {
    let (members, at) = legacy_occurrence_path_members(body)?;
    let summary = parse_legacy_contained_members(&members)?;
    if body.get(at) != Some(&0) {
        return None;
    }
    let ClosedPlacement {
        transform,
        tail_offset,
        ..
    } = component_path_closing_with(body, at + 1, serializer_magic, decode_rigid_matrix, true)?;
    let closing_locals = closing_local_prefix(body, tail_offset)?;
    let (placement_record_index, owner_record_indices) =
        resolve_legacy_local_chain(&summary.local_targets, Some(&closing_locals))?;
    Some(ContainedPathPose {
        carrier_record_index: View::u64_le_at(body, 7)?,
        role: String::new(),
        legacy_identity: Some(summary.legacy_identity),
        component_record_index: summary.component_record_index,
        contained_record_index: summary.contained_record_index,
        placement_record_index,
        owner_record_indices,
        transform,
        frame_bytes: body.to_vec(),
    })
}

/// The occurrence that an occurrence path names inside an external occurrence
/// ([spec §1.4](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#14-external-references)).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ContainedPath {
    /// The contained occurrence's placement record in the referenced design;
    /// `None` when it sits in a design that the referenced design places.
    pub(crate) contained_record_index: Option<u64>,
    /// This document's occurrence-placement record of the external occurrence.
    pub(crate) placement_record_index: u64,
    /// The local occurrence carriers that hold the external occurrence,
    /// innermost first.
    pub(crate) owner_record_indices: Vec<u64>,
}

/// Read a record whose occurrence path, after its indexed header and an
/// LP-ASCII name, has one of the forms by which component-path carriers name
/// an occurrence inside an external occurrence. The cross-document elements
/// are qualified references, or legacy targets.
pub(crate) fn contained_component_path(body: &[u8]) -> Option<ContainedPath> {
    if let Some((members, _)) = occurrence_path_members(body) {
        let (elements, nested) = match ordered_contained_elements(&members) {
            Some(elements) => (elements, false),
            None => (nested_contained_elements(&members)?, true),
        };
        return Some(ContainedPath {
            contained_record_index: (!nested).then_some(elements.contained_record_index),
            placement_record_index: elements.placement_record_index,
            owner_record_indices: elements.owner_record_indices,
        });
    }
    legacy_contained_component_path(body)
}

/// Contained path with legacy cross-document elements (locals-first,
/// document-first, nested, or multi-occurrence).
fn legacy_contained_component_path(body: &[u8]) -> Option<ContainedPath> {
    let (members, at) = legacy_occurrence_path_members(body)?;
    let summary = parse_legacy_contained_members(&members)?;
    let closing_locals = (body.get(at) == Some(&0))
        .then(|| {
            component_path_closing_with(
                body,
                at + 1,
                Some(crate::metastream::MODERN_SERIALIZER_MAGIC),
                decode_rigid_matrix,
                true,
            )
            .and_then(|closed| closing_local_prefix(body, closed.tail_offset))
        })
        .flatten();
    let (placement_record_index, owner_record_indices) =
        resolve_legacy_local_chain(&summary.local_targets, closing_locals.as_deref())?;
    Some(ContainedPath {
        contained_record_index: (!summary.nested).then_some(summary.contained_record_index),
        placement_record_index,
        owner_record_indices,
    })
}

/// Whether a retained contained pose is a carrier of a nested design.
pub(crate) fn contained_pose_is_nested(pose: &crate::records::xref::XrefContainedPose) -> bool {
    occurrence_path_members(&pose.frame_bytes)
        .is_some_and(|(members, _)| nested_contained_elements(&members).is_some())
        || legacy_occurrence_path_members(&pose.frame_bytes).is_some_and(|(members, _)| {
            parse_legacy_contained_members(&members).is_some_and(|summary| summary.nested)
        })
}

pub(crate) fn component_path_has_inline_local_type(body: &[u8]) -> bool {
    occurrence_path_members(body).is_some_and(|(members, _)| {
        members
            .iter()
            .any(|(element, _)| element.local().is_some_and(|(_, guid)| guid.is_some()))
    })
}

/// The elements of a contained-occurrence component path.
struct ContainedElements<'a> {
    role: &'a str,
    component_record_index: u64,
    contained_record_index: u64,
    placement_record_index: u64,
    owner_record_indices: Vec<u64>,
}

/// The path of one role: root component, contained placement, this document's
/// placement, then its local owners, innermost first.
fn ordered_contained_elements(members: &PathMembers) -> Option<ContainedElements<'_>> {
    contained_elements(members, false)
}

fn nested_contained_elements(members: &PathMembers) -> Option<ContainedElements<'_>> {
    contained_elements(members, true)
}

fn contained_elements(members: &PathMembers, nested: bool) -> Option<ContainedElements<'_>> {
    let [(first, _), (second, _), (third, _), rest @ ..] = members.as_slice() else {
        return None;
    };
    if nested && first.local().is_none() && second.local().is_none() {
        return None;
    }
    let (component, contained, placement, owners) = if first.local().is_some() {
        if second.local().is_some() {
            let [(component, _), (contained, _)] = members.get(members.len().checked_sub(2)?..)?
            else {
                return None;
            };
            (
                component,
                contained,
                first,
                members.get(1..members.len() - 2)?,
            )
        } else {
            (second, third, first, rest)
        }
    } else if second.local().is_some() {
        (first, third, second, rest)
    } else {
        (first, second, third, rest)
    };
    let (component_record_index, component_role) =
        cross_document_target(component, ROOT_COMPONENT_TYPE_GUID)?;
    let (contained_record_index, role) =
        cross_document_target(contained, OCCURRENCE_PLACEMENT_TYPE_GUID)?;
    if (component_role != role) != nested {
        return None;
    }
    Some(ContainedElements {
        role,
        component_record_index,
        contained_record_index,
        placement_record_index: typed_local_placement(placement)?,
        owner_record_indices: owners
            .iter()
            .map(|(owner, _)| typed_local_placement(owner))
            .collect::<Option<Vec<_>>>()?,
    })
}

/// The target of a same-document occurrence-placement element, with or
/// without its inline type.
fn typed_local_placement(reference: &Reference<String, String>) -> Option<u64> {
    let (target, guid) = reference.local()?;
    (target != 0
        && crate::records::component_path::DesignComponentPathElementKind::Occurrence
            .admits_inline_type(guid))
    .then_some(target)
}

/// The target and link name of a cross-document element of one target type.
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
    /// The carrier's own indexed record.
    pub(crate) carrier_record_index: u64,
    /// The occurrence role of the cross-document element, or empty for a
    /// legacy target element.
    pub(crate) role: String,
    /// The source occurrence identity of a legacy target element.
    pub(crate) legacy_identity: Option<u64>,
    /// The entity of the legacy target element of a two-element path.
    legacy_entity: Option<u64>,
    /// This document's occurrence-placement record of the external occurrence.
    pub(crate) placement_record_index: u64,
    /// The local occurrence carriers that hold it, innermost first.
    pub(crate) owner_record_indices: Vec<u64>,
    /// `None` is the stored identity form.
    pub(crate) transform: Option<[[f64; 4]; 4]>,
    /// The complete carrier record, header included.
    pub(crate) frame_bytes: Vec<u8>,
}

impl OwnedPathPose {
    /// Whether the cross-document or legacy target element names the design of
    /// the placement `placement_frame` with occurrence role `role`.
    fn names(&self, role: &str, placement_frame: &[u8]) -> bool {
        cross_document_carrier_matches(&self.role, self.legacy_identity, role, placement_frame)
            && self.legacy_entity.is_none_or(|entity| {
                legacy_placement_target(placement_frame).is_some_and(|(target, _)| target == entity)
            })
    }
}

/// Parse a component-path carrier whose path is the referenced design's root
/// component (a cross-document element or legacy target element), this
/// document's occurrence placement, and one or more of its local owners. A path
/// without owners takes them from its closing occurrence chain.
pub(crate) fn owned_component_path_pose(
    body: &[u8],
    serializer_magic: Option<u32>,
) -> Option<OwnedPathPose> {
    if let Some(path) = two_element_path(body, serializer_magic) {
        let owner_record_indices = path.chain_owners.filter(|owners| !owners.is_empty())?;
        return Some(OwnedPathPose {
            carrier_record_index: View::u64_le_at(body, 7)?,
            role: path.role,
            legacy_identity: path.legacy_target.map(|(_, identity)| identity),
            legacy_entity: path.legacy_target.map(|(entity, _)| entity),
            placement_record_index: path.placement_record_index,
            owner_record_indices,
            transform: path.transform,
            frame_bytes: body.to_vec(),
        });
    }
    if let Some((members, at)) = occurrence_path_members(body) {
        let [(component, _), (placement, _), owners @ ..] = members.as_slice() else {
            return None;
        };
        let (component, placement, owners) = if component.local().is_some() {
            if placement.local().is_some() {
                let (root, _) = members.last()?;
                (root, component, members.get(1..members.len() - 1)?)
            } else {
                (placement, component, owners)
            }
        } else {
            (component, placement, owners)
        };
        let (_, role) = cross_document_target(component, ROOT_COMPONENT_TYPE_GUID)?;
        let placement_record_index = typed_local_placement(placement)?;
        if owners.is_empty() || placement_record_index == 0 || body.get(at) != Some(&0) {
            return None;
        }
        let owner_record_indices = owners
            .iter()
            .map(|(owner, _)| typed_local_placement(owner))
            .collect::<Option<Vec<_>>>()?;
        let ClosedPlacement { transform, .. } =
            component_path_closing(body, at + 1, serializer_magic, decode_rigid_matrix)?;
        return Some(OwnedPathPose {
            carrier_record_index: View::u64_le_at(body, 7)?,
            role: role.to_owned(),
            legacy_identity: None,
            legacy_entity: None,
            placement_record_index,
            owner_record_indices,
            transform,
            frame_bytes: body.to_vec(),
        });
    }
    legacy_owned_component_path_pose(body, serializer_magic)
}

fn legacy_owned_component_path_pose(
    body: &[u8],
    serializer_magic: Option<u32>,
) -> Option<OwnedPathPose> {
    let (members, at) = legacy_occurrence_path_members(body)?;
    if members.len() < 3 {
        return None;
    }
    let (root, local_members) = match members.as_slice() {
        [LegacyPathMember::Legacy(root), rest @ ..] => (*root, rest),
        [rest @ .., LegacyPathMember::Legacy(root)] => (*root, rest),
        _ => return None,
    };
    if !root
        .type_guid
        .eq_ignore_ascii_case(ROOT_COMPONENT_TYPE_GUID)
    {
        return None;
    }
    let local_targets = local_members
        .iter()
        .map(|member| match member {
            LegacyPathMember::Local(id) => Some(*id),
            LegacyPathMember::Legacy(_) => None,
        })
        .collect::<Option<Vec<_>>>()?;
    if local_targets.len() < 2 || body.get(at) != Some(&0) {
        return None;
    }
    let ClosedPlacement {
        transform,
        tail_offset,
        ..
    } = component_path_closing_with(body, at + 1, serializer_magic, decode_rigid_matrix, true)?;
    let closing_locals = closing_local_prefix(body, tail_offset)?;
    let (placement_record_index, owner_record_indices) =
        resolve_legacy_local_chain(&local_targets, Some(&closing_locals))?;
    if owner_record_indices.is_empty() {
        return None;
    }
    Some(OwnedPathPose {
        carrier_record_index: View::u64_le_at(body, 7)?,
        role: String::new(),
        legacy_identity: Some(root.source_occurrence_identity),
        legacy_entity: None,
        placement_record_index,
        owner_record_indices,
        transform,
        frame_bytes: body.to_vec(),
    })
}

/// Whether the owners of an own component path come from its closing
/// occurrence chain, which names every owner of one instance.
pub(crate) fn owned_path_states_chain(body: &[u8]) -> bool {
    legacy_root_component_path(body).is_some()
        || occurrence_path_members(body).is_some_and(|(members, _)| members.len() == 2)
}

/// Whether an own component-path pose is a pose of the instance below
/// `owners`, innermost first; `complete` states that they are all its owners.
/// A closing chain names every owner; an element list can omit outer owners.
pub(crate) fn owned_pose_reaches(
    pose: &crate::records::xref::XrefOwnedPose,
    owners: &[u64],
    complete: bool,
) -> bool {
    if owned_path_states_chain(&pose.frame_bytes) {
        complete && owners == pose.owner_record_indices
    } else {
        owners.starts_with(&pose.owner_record_indices)
    }
}

/// Whether the `superseded` marks of the owned poses fit the placement: it
/// states the owner that decides them, and poses with one owner list in one
/// form have one mark.
fn owned_marks_match(reference: &XrefReference, owner_stated: bool) -> bool {
    let chain = |pose: &crate::records::xref::XrefOwnedPose| {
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

/// Re-read a reference's retained owned poses through the carrier parser and
/// require each to name this reference's role and placement record, with a
/// `superseded` mark that fits the placement.
pub(crate) fn owned_poses_match(reference: &XrefReference) -> bool {
    if reference.owned_poses.is_empty() {
        return true;
    }
    let Some(source) = &reference.placement_source else {
        return false;
    };
    if !owned_marks_match(reference, source.owner.is_some()) {
        return false;
    }
    reference.owned_poses.iter().all(|retained| {
        [None, Some(crate::metastream::MODERN_SERIALIZER_MAGIC)]
            .into_iter()
            .filter_map(|magic| owned_component_path_pose(&retained.frame_bytes, magic))
            .any(|pose| {
                pose.carrier_record_index == retained.carrier_record_index
                    && pose.placement_record_index == source.carrier_record_index
                    && pose.names(reference.neutron_role.as_str(), &source.frame_bytes)
                    && pose.owner_record_indices == retained.owner_record_indices
                    && pose.transform
                        == retained
                            .transform
                            .map(crate::records::xref::XrefPlacementTransform::rows)
            })
    })
}

/// Re-read a reference's retained contained poses through the carrier parser
/// and require each to name this reference's role and placement record.
pub(crate) fn contained_poses_match(reference: &XrefReference) -> bool {
    if reference.contained_poses.is_empty() {
        return true;
    }
    let Some(source) = &reference.placement_source else {
        return false;
    };
    reference.contained_poses.iter().all(|retained| {
        [None, Some(crate::metastream::MODERN_SERIALIZER_MAGIC)]
            .into_iter()
            .filter_map(|magic| contained_component_path_pose(&retained.frame_bytes, magic))
            .any(|pose| {
                pose.carrier_record_index == retained.carrier_record_index
                    && pose.placement_record_index == source.carrier_record_index
                    && cross_document_carrier_matches(
                        &pose.role,
                        pose.legacy_identity,
                        reference.neutron_role.as_str(),
                        &source.frame_bytes,
                    )
                    && pose.contained_record_index == retained.contained_record_index
                    && pose.owner_record_indices == retained.owner_record_indices
                    && pose.transform
                        == retained
                            .transform
                            .map(crate::records::xref::XrefPlacementTransform::rows)
            })
    })
}

/// The current pose that a `CommonData` component-path carrier stores for one
/// local occurrence
/// ([spec §1.4](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#14-external-references)).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LocalComponentPathPose {
    /// The carrier's own indexed record.
    pub(crate) carrier_record_index: u64,
    /// The component record that the path's first element names.
    pub(crate) component_record_index: u64,
    /// The local occurrence carrier that the path's second element names.
    pub(crate) occurrence_record_index: u64,
    /// `None` is the stored identity form.
    pub(crate) transform: Option<[[f64; 4]; 4]>,
    /// The complete carrier record, header included.
    pub(crate) frame_bytes: Vec<u8>,
}

/// Parse a component-path carrier whose path is two local elements: a
/// component record, then a local occurrence carrier of that component.
pub(crate) fn local_component_path_pose(
    body: &[u8],
    serializer_magic: Option<u32>,
) -> Option<LocalComponentPathPose> {
    use crate::records::component_path::DesignComponentPathElementKind as Kind;
    let (members, at) = occurrence_path_members(body)?;
    let [(component, component_discriminator), (occurrence, occurrence_discriminator)] =
        members.as_slice()
    else {
        return None;
    };
    let ((component_record_index, component_type), (occurrence_record_index, occurrence_type)) =
        (component.local()?, occurrence.local()?);
    // An element that states an inline type states a nonzero instance
    // discriminator.
    if (component_type.is_some() && *component_discriminator == 0)
        || (occurrence_type.is_some() && *occurrence_discriminator == 0)
    {
        return None;
    }
    if !Kind::Component.admits_inline_type(component_type)
        || !Kind::Occurrence.admits_inline_type(occurrence_type)
    {
        return None;
    }
    if component_record_index == 0 || occurrence_record_index == 0 || body.get(at) != Some(&0) {
        return None;
    }
    let ClosedPlacement { transform, .. } =
        component_path_closing(body, at + 1, serializer_magic, decode_rigid_matrix)?;
    Some(LocalComponentPathPose {
        carrier_record_index: View::u64_le_at(body, 7)?,
        component_record_index,
        occurrence_record_index,
        transform,
        frame_bytes: body.to_vec(),
    })
}

/// The local component-path poses of one Design stream, from the records its
/// type table registers as component paths.
pub(crate) fn local_component_path_poses(
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
    serializer_magic: Option<u32>,
) -> Result<Vec<LocalComponentPathPose>, CodecError> {
    Ok(component_path_records(bytes, meta)?
        .iter()
        .filter_map(|record| bytes.get(record.offset..record.end))
        .filter_map(|body| local_component_path_pose(body, serializer_magic))
        .collect())
}

/// A component-path carrier whose path elements are all local records.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ComponentPathCarrier {
    /// The carrier's own indexed record.
    pub(crate) carrier_record_index: u64,
    /// Record index and instance discriminator of each element, in path order.
    pub(crate) elements: Vec<(u64, u32)>,
    /// The kind that each element's inline type GUID states, in path order.
    /// `None` is an element without an inline type.
    pub(crate) inline_types:
        Vec<Option<crate::records::component_path::DesignComponentPathElementKind>>,
    /// `None` is the stored identity form.
    pub(crate) transform: Option<[[f64; 4]; 4]>,
    /// The complete carrier record, header included.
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
    use crate::records::component_path::DesignComponentPathElementKind as Kind;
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
        if inline_kind.is_some() && *discriminator == 0 {
            return None;
        }
        if record_index == 0 {
            return None;
        }
        elements.push((record_index, *discriminator));
        inline_types.push(inline_kind);
    }
    if body.get(at) != Some(&0) {
        return None;
    }
    let ClosedPlacement { transform, .. } =
        component_path_closing(body, at + 1, serializer_magic, decode_orthonormal_matrix)?;
    Some(ComponentPathCarrier {
        carrier_record_index: View::u64_le_at(body, 7)?,
        elements,
        inline_types,
        transform,
        frame_bytes: body.to_vec(),
    })
}

/// The component-path carriers of one Design stream, from the records its
/// type table registers as component paths.
pub(crate) fn component_path_carriers(
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
    serializer_magic: Option<u32>,
) -> Result<Vec<ComponentPathCarrier>, CodecError> {
    Ok(component_path_records(bytes, meta)?
        .iter()
        .filter_map(|record| bytes.get(record.offset..record.end))
        .filter_map(|body| component_path_carrier(body, serializer_magic))
        .collect())
}

/// Count the component-path records of one Design stream whose path elements
/// are all local references but that neither the two-element current-pose form
/// nor the any-length local form admits.
pub(crate) fn unadmitted_local_component_paths(
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
    serializer_magic: Option<u32>,
) -> Result<usize, CodecError> {
    Ok(component_path_records(bytes, meta)?
        .iter()
        .filter_map(|record| bytes.get(record.offset..record.end))
        .filter(|body| local_component_path_unadmitted(body, serializer_magic))
        .count())
}

/// Count the component-path records of one Design stream, whatever their form.
pub(crate) fn stored_component_paths(
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
) -> Result<usize, CodecError> {
    Ok(typed_records(bytes, meta, "CommonData", COMPONENT_PATH_TYPE_GUID)?.len())
}

/// Count the component-path records of one Design stream that neither the
/// two-element current-pose form nor the any-length local form reads, whatever
/// their path elements are.
pub(crate) fn unread_component_paths(
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
    serializer_magic: Option<u32>,
) -> Result<usize, CodecError> {
    Ok(component_path_records(bytes, meta)?
        .iter()
        .filter_map(|record| bytes.get(record.offset..record.end))
        .filter(|body| {
            local_component_path_pose(body, serializer_magic).is_none()
                && component_path_carrier(body, serializer_magic).is_none()
        })
        .count())
}

/// Whether a component-path record has only local path elements and matches
/// neither the two-element current-pose form nor the any-length local form.
pub(crate) fn local_component_path_unadmitted(body: &[u8], serializer_magic: Option<u32>) -> bool {
    occurrence_path_members(body)
        .is_some_and(|(members, _)| members.iter().all(|(element, _)| element.local().is_some()))
        && local_component_path_pose(body, serializer_magic).is_none()
        && component_path_carrier(body, serializer_magic).is_none()
}

/// Re-read a retained component-path record through the carrier parser and
/// require it to state the retained path and matrix.
pub(crate) fn component_path_matches(
    path: &crate::records::component_path::DesignComponentPath,
) -> bool {
    [None, Some(crate::metastream::MODERN_SERIALIZER_MAGIC)]
        .into_iter()
        .filter_map(|magic| component_path_carrier(&path.frame_bytes, magic))
        .any(|carrier| {
            carrier.carrier_record_index == path.carrier_record_index
                && carrier.elements.len() == path.elements.len()
                && carrier.elements.iter().zip(&path.elements).all(
                    |((record, discriminator), element)| {
                        *record == element.record_index && *discriminator == element.discriminator
                    },
                )
                && carrier.transform
                    == path
                        .transform
                        .map(crate::records::component_path::ComponentPathTransform::rows)
        })
}

/// Whether the closing occurrence chain of a component path ends at the local
/// record `target`. A chain of occurrence numbers ends at any record: the ACT
/// instance records that bind the numbers are not part of the path.
fn closing_chain_can_end_at(body: &[u8], target: u64) -> bool {
    let Some(chain) = component_path_closing_chain(body) else {
        return false;
    };
    if chain.numbers != 0 {
        return true;
    }
    let mut at = 0;
    (0..chain.count)
        .map_while(|_| take_reference(chain.references.window(), &mut at))
        .last()
        .is_some_and(|reference| matches!(reference, Reference::Local { target: record, .. } if record == target))
}

/// Re-read a local occurrence's retained current pose through the carrier
/// parser and require it to name this occurrence's component and carrier. A
/// superseded pose has a closing chain that can end at the carrier.
pub(crate) fn local_current_pose_matches(
    occurrence: &crate::records::feature::assembly_features::DesignComponentOccurrence,
) -> bool {
    let Some(current) = &occurrence.current_pose else {
        return true;
    };
    if current.superseded
        && !closing_chain_can_end_at(&current.frame_bytes, u64::from(occurrence.record_index))
    {
        return false;
    }
    [None, Some(crate::metastream::MODERN_SERIALIZER_MAGIC)]
        .into_iter()
        .filter_map(|magic| local_component_path_pose(&current.frame_bytes, magic))
        .any(|pose| {
            pose.carrier_record_index == current.carrier_record_index
                && pose.component_record_index == occurrence.component_record_index
                && pose.occurrence_record_index == u64::from(occurrence.record_index)
                && pose.transform
                    == current
                        .transform
                        .map(crate::records::xref::XrefPlacementTransform::rows)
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
    let (mut at, target) = legacy_occurrence_prefix(body, true)?;
    if target.is_none() || body.get(at) != Some(&1) {
        return None;
    }
    at += 1;
    if View::u32_le_at(body, at)? != 0 {
        return None;
    }
    at += 4;
    let role_at = at + 4;
    let (role, next) = lp_utf16_bounded_view(body, at, 36..=36)?;
    if !role.is_guid_relaxed() || body.get(next..)? != [0, 1, 6, 0, 0, 0, 0, 0, 0, 0, 0, 0] {
        return None;
    }
    Some((role.to_string(), carrier_at + role_at))
}

/// Parse the legacy typed placement envelope.
///
/// This form keeps the same stable type-table identity as the current
/// placement, but its target-reference carrier is wider and its matrix is
/// after the repeated target envelope. The dynamic class tag is deliberately
/// not an admission key: the type-table identity and exact member framing are
/// the stable discriminators.
fn legacy_occurrence_placement(body: &[u8]) -> Option<(Utf16View<'_>, Option<[[f64; 4]; 4]>)> {
    legacy_occurrence_placement_details(body)
        .map(|(link_name, _, transform)| (link_name, transform.map(|(_, matrix)| matrix)))
}

/// Whether a legacy typed placement has the compact envelope. Its matrix is the
/// insertion frame; the occurrence's direct operation table states its pose.
pub(crate) fn compact_legacy_placement(body: &[u8]) -> bool {
    use crate::layout::legacy_attributed_external_placement_prefix as compact;
    legacy_occurrence_placement_details(body).is_some() && body.get(compact::LEN) == Some(&0)
}

/// Whether `body` is a compact legacy placement with a one-byte ordinal prefix.
fn prefixed_legacy_placement(body: &[u8]) -> bool {
    compact_legacy_placement_details(body).is_some_and(|details| details.ordinal_prefix.is_some())
}

/// The legacy typed placement with the payload offset of its role and the
/// offset of its matrix, relative to the record header.
type LegacyPlacementDetails<'a> = (Utf16View<'a>, usize, Option<(usize, [[f64; 4]; 4])>);

fn legacy_occurrence_placement_details(body: &[u8]) -> Option<LegacyPlacementDetails<'_>> {
    let (mut at, target) = legacy_occurrence_prefix(body, false)?;
    target?;
    let identity_marker = *body.get(at)?;
    at += 1;
    let transform = match identity_marker {
        1 => None,
        0 => {
            let matrix = decode_rigid_matrix(body, at)?;
            let offset = at;
            at = at.checked_add(128)?;
            Some((offset, matrix))
        }
        _ => return None,
    };
    if View::u32_le_at(body, at)? != 0 {
        return None;
    }
    at += 4;
    let role_offset = at.checked_add(4)?;
    let (link_name, after_role) = lp_utf16_bounded_view(body, at, 36..=36)?;
    if !link_name.is_guid_relaxed() {
        return None;
    }
    at = after_role;
    if body.get(at..at + 12)? != [0, 1, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0] {
        return None;
    }
    at += 12;
    (at == body.len()).then_some((link_name, role_offset, transform))
}

/// Bind a legacy typed occurrence placement to a Component Insert scope
/// through its relation record. The carrier ends at the relation record, and
/// its placement equals the scope transform.
pub(crate) fn legacy_typed_component_insert_carrier(
    bytes: &[u8],
    carrier_at: usize,
    relation_at: usize,
    carrier_record_index: u32,
    expected_transform: [[f64; 4]; 4],
) -> Option<(String, usize, Option<usize>)> {
    let body = bytes.get(carrier_at..relation_at)?;
    if View::u64_le_at(body, 7)? != u64::from(carrier_record_index) {
        return None;
    }
    let (role, role_offset, transform) = legacy_occurrence_placement_details(body)?;
    let matrix = transform.map_or(
        cadmpeg_ir::transform::Transform::identity().rows(),
        |(_, matrix)| matrix,
    );
    (matrix == expected_transform).then(|| {
        (
            role.to_string(),
            carrier_at + role_offset,
            transform.map(|(offset, _)| carrier_at + offset),
        )
    })
}

/// Return the role from a structurally valid legacy placement prefix.
///
/// The role is recovered even when the transform or closing tail is damaged,
/// so the caller can report an undecoded typed placement against the correct
/// external reference instead of treating it as an unrelated record.
fn legacy_occurrence_role(body: &[u8]) -> Option<Utf16View<'_>> {
    let (mut at, _) = legacy_occurrence_prefix(body, false)?;
    match *body.get(at)? {
        1 => at += 1,
        0 => at = at.checked_add(129)?,
        _ => return None,
    }
    if View::u32_le_at(body, at)? != 0 {
        return None;
    }
    at += 4;
    let (link_name, _) = lp_utf16_bounded_view(body, at, 36..=36)?;
    link_name.is_guid_relaxed().then_some(link_name)
}

/// Return the role that ends a legacy external placement, before its zero byte
/// and its owner reference.
///
/// The members before the role can be of a form that the decoder does not
/// read. The pairs of code units of a role lie above the length bound, so the
/// first length that fits is the stored one.
fn legacy_closing_role(body: &[u8]) -> Option<Utf16View<'_>> {
    const ROLE_UNITS_MAX: usize = 256;
    /// The zero byte and the untyped local owner reference.
    const CLOSING_LEN: usize = 12;

    legacy_external_placement_prefix(body)?;
    let role_end = body.len().checked_sub(CLOSING_LEN)?;
    let mut at = role_end + 1;
    let (owner, None) = take_reference(body, &mut at)?.local()? else {
        return None;
    };
    if body.get(role_end) != Some(&0) || owner == 0 || at != body.len() {
        return None;
    }
    (1..=ROLE_UNITS_MAX).find_map(|units| {
        let start = role_end.checked_sub(4 + 2 * units)?;
        Some(lp_utf16_bounded_view(body, start, units..=units)?.0)
    })
}

/// Parse the shared prefix of the legacy identity and matrix forms. The
/// target entity and source occurrence identity are present when the two
/// target references agree.
fn legacy_occurrence_prefix(body: &[u8], insert: bool) -> Option<(usize, Option<(u64, u64)>)> {
    let (_class_tag, after_tag) = lp_ascii_strict(body, 0, 3..=3)?;
    let mut at = after_tag.checked_add(8)?;
    let (name, after_name) = lp_ascii_strict(body, at, 0..=256)?;
    if insert && !name.is_empty() {
        return None;
    }
    at = after_name;
    if body.get(at) != Some(&1) {
        return None;
    }
    at += 1;
    if View::u32_le_at(body, at)? != 1 {
        return None;
    }
    at += 4;
    let first_target = take_legacy_occurrence_reference(body, &mut at)?;
    if insert
        && !first_target
            .type_guid
            .eq_ignore_ascii_case("E03784ED-5E19-4E14-B9F2-3B07017018CD")
    {
        return None;
    }
    View::u32_le_at(body, at)?;
    at += 4;
    // The compact envelope ends the path at the instance discriminator and
    // stores a positive ordinal; the wide envelope stores `u32 1`, the path
    // terminator, and `u32 1`.
    if !insert && body.get(at) == Some(&0) {
        at += 1;
        if View::u32_le_at(body, at)? == 0 {
            return None;
        }
        at += 4;
    } else {
        if View::u32_le_at(body, at)? != 1 {
            return None;
        }
        at += 4;
        if body.get(at) != Some(&0) {
            return None;
        }
        at += 1;
        if insert {
            if !matches!(body.get(at), Some(0 | 1)) || body.get(at + 1) != Some(&0) {
                return None;
            }
            at += 2;
        }
        if View::u32_le_at(body, at)? != 1 {
            return None;
        }
        at += 4;
    }
    for _ in 0..2 {
        let (guid, next) = lp_utf16_bounded_view(body, at, 36..=36)?;
        if !guid.is_guid_relaxed() {
            return None;
        }
        at = next;
    }
    if insert {
        if body.get(at) != Some(&1)
            || View::u64_le_at(body, at + 1)? == 0
            || body.get(at + 9..at + 16)? != [0, 1, 1, 0, 0, 0, 0]
        {
            return None;
        }
        at += 16;
    } else {
        if body.get(at) != Some(&0) {
            return None;
        }
        at += 1;
    }
    let second_target = take_legacy_occurrence_reference(body, &mut at)?;
    let targets_match = first_target.entity == second_target.entity
        && first_target.source_occurrence_identity == second_target.source_occurrence_identity
        && first_target
            .type_guid
            .eq_ignore_ascii_case(second_target.type_guid);
    Some((
        at,
        targets_match.then_some((first_target.entity, first_target.source_occurrence_identity)),
    ))
}

#[derive(Clone, Copy)]
struct LegacyOccurrenceTarget<'a> {
    entity: u64,
    source_occurrence_identity: u64,
    type_guid: &'a str,
}

impl LegacyOccurrenceTarget<'_> {
    /// Whether both references name one occurrence of one component.
    fn names_same(&self, other: &LegacyOccurrenceTarget<'_>) -> bool {
        self.entity == other.entity
            && self.source_occurrence_identity == other.source_occurrence_identity
            && self.type_guid.eq_ignore_ascii_case(other.type_guid)
    }
}

/// Consume one legacy occurrence target reference.
fn take_legacy_occurrence_reference<'a>(
    body: &'a [u8],
    at: &mut usize,
) -> Option<LegacyOccurrenceTarget<'a>> {
    if body.get(*at) != Some(&1) {
        return None;
    }
    *at += 1;
    let entity = View::u64_le_at(body, *at)?;
    *at = at.checked_add(8)?;
    if body.get(*at) != Some(&1) {
        return None;
    }
    *at += 1;
    let source_occurrence_identity = View::u64_le_at(body, *at)?;
    *at = at.checked_add(8)?;
    if body.get(*at) != Some(&0) {
        return None;
    }
    *at += 1;
    let (type_guid, next) = lp_ascii_strict(body, *at, 36..=36)?;
    if !is_guid_relaxed(type_guid) {
        return None;
    }
    *at = next;
    if body.get(*at) != Some(&0) {
        return None;
    }
    *at += 1;
    Some(LegacyOccurrenceTarget {
        entity,
        source_occurrence_identity,
        type_guid,
    })
}

/// Parse the target-path prefix shared by every occurrence-placement form.
fn occurrence_path(body: &[u8]) -> Option<(Vec<String>, usize)> {
    occurrence_target_path(body).map(|(names, _, end)| (names, end))
}

type OccurrenceTargetPath = (Vec<String>, Reference<String, String>, usize);

fn occurrence_target_path(body: &[u8]) -> Option<OccurrenceTargetPath> {
    let (names, target, at) = occurrence_path_elements(body)?;
    (body.get(at) == Some(&0)).then_some((names, target, at + 1))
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

/// Read the counted path elements with their instance discriminators, ending
/// before the path terminator.
/// Path elements with their instance discriminators, in path order.
type PathMembers = Vec<(Reference<String, String>, u32)>;

fn occurrence_path_members(body: &[u8]) -> Option<(PathMembers, usize)> {
    let (_, after_tag) = lp_ascii_strict(body, 0, 3..=3)?;
    let mut at = after_tag.checked_add(8)?;
    at = lp_ascii_strict(body, at, 0..=256)?.1;
    if body.get(at) != Some(&1) {
        return None;
    }
    at += 1;
    let count = View::u32_le_at(body, at).and_then(|count| usize::try_from(count).ok())?;
    if count == 0 || count > 4096 {
        return None;
    }
    at += 4;
    let mut members = Vec::new();
    for _ in 0..count {
        let element = take_owned_reference(body, &mut at)?;
        let discriminator = View::u32_le_at(body, at)?;
        at += 4;
        members.push((element, discriminator));
    }
    Some((members, at))
}

/// Consume the three reference runs that close a placement, returning `Some`
/// only when they end exactly at the record end. The value states whether both
/// closing references are non-null with a target other than `0`.
fn placement_tail_with(
    body: &[u8],
    mut at: usize,
    serializer_magic: Option<u32>,
    allow_legacy: bool,
) -> Option<bool> {
    let count = usize::try_from(View::u32_le_at(body, at)?).ok()?;
    if count > 256 {
        return None;
    }
    at += 4;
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
        at += 1;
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
    (at == body.len()).then(|| {
        closings
            .iter()
            .all(|closing| closing.target().is_some_and(|target| target != 0))
    })
}

/// A matrix whose linear block is orthonormal with determinant `1` or `-1`.
fn decode_orthonormal_matrix(bytes: &[u8], at: usize) -> Option<[[f64; 4]; 4]> {
    let mut view = View::over_retained(bytes);
    view.seek(at)?;
    let mut rows = [[0.0; 4]; 4];
    for row in &mut rows {
        for value in row {
            *value = view.f64_le()?;
        }
    }
    crate::records::component_path::ComponentPathTransform::try_from(rows)
        .ok()
        .map(crate::records::component_path::ComponentPathTransform::rows)
}

fn decode_rigid_matrix(bytes: &[u8], at: usize) -> Option<[[f64; 4]; 4]> {
    let mut view = View::over_retained(bytes);
    view.seek(at)?;
    let mut rows = [[0.0; 4]; 4];
    for row in &mut rows {
        for value in row {
            *value = view.f64_le()?;
        }
    }
    crate::records::xref::XrefPlacementTransform::try_from(rows)
        .ok()
        .map(crate::records::xref::XrefPlacementTransform::rows)
}

#[cfg(test)]
mod tests;
