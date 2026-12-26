// SPDX-License-Identifier: Apache-2.0
//! `DerivedContext` records and version `3` of the `ExternalDerived` record:
//! older derive operations (f3d.md §1.5, "An older derive operation is stored
//! as one `DerivedContext` record", and f3d-open-items.md, DR-4548).

use std::collections::BTreeSet;

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{bounded_len, DecodeContext, View};
use cadmpeg_core::text::is_guid_hyphenated;
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;

use crate::container::ContainerScan;
use crate::design::decode::external_derive::{
    external_element, results, ExternalDeriveVersion, BODY_TYPE, EXTERNAL_DERIVE_TYPE,
    KIND as OPERATION_KIND, SKETCH_TYPE,
};
use crate::design::decode::joint_motion::JOINT_TYPE_GUID;
use crate::layout::indexed_design_record_header;
use crate::loss::F3dLossCode;
use crate::metastream::RecordIndex;
use cadmpeg_f3d_native::bytes::{lp_utf16_bounded, take_reference, Reference};
use cadmpeg_f3d_native::records::body_ownership::COMPONENT_GUID;
use cadmpeg_f3d_native::records::entity_header::{SegmentTypeData, DESIGN_MODULE_FUSION};
use cadmpeg_f3d_native::records::feature::assembly_features::OCCURRENCE_PLACEMENT_TYPE_GUID;
use cadmpeg_f3d_native::records::feature::derived_context::{
    DerivedContextForm, DesignDerivedContext, DesignDerivedContextScope, DesignDerivedIdentity,
    DesignDerivedListed, DesignDerivedSource, DesignDerivedSourceKind, Wire, ZERO_GUID,
};

/// The registered type of a derive operation of this form.
pub(crate) const CONTEXT_TYPE: &str = "428956BD-1956-4BAF-A4F8-D01D0C465FF1";
const CONTEXT_VERSION: u32 = 2;
const KIND: &str = "DerivedContext";
/// The fewest bytes of a local reference.
const REFERENCE_LEN: usize = 11;
const TEXT_UNITS: std::ops::RangeInclusive<usize> = 1..=1024;

/// The element types of the four lists that end an `ExternalDerived` record,
/// `None` for a list that is empty.
const OPERATION_LISTS: [Option<(&str, DesignDerivedSourceKind)>; 4] = [
    Some((COMPONENT_GUID, DesignDerivedSourceKind::Component)),
    None,
    Some((JOINT_TYPE_GUID, DesignDerivedSourceKind::Joint)),
    None,
];

/// The types of the source elements of component scopes.
const COMPONENT_SOURCE_TYPES: [(&str, DesignDerivedSourceKind); 1] = [(
    OCCURRENCE_PLACEMENT_TYPE_GUID,
    DesignDerivedSourceKind::Occurrence,
)];

/// The types of the source elements of a scope.
const SOURCE_TYPES: [(&str, DesignDerivedSourceKind); 2] = [
    (BODY_TYPE, DesignDerivedSourceKind::Body),
    (SKETCH_TYPE, DesignDerivedSourceKind::Sketch),
];

/// The record type of a derive operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Layout {
    /// A `DerivedContext` record.
    Context(DerivedContextForm),
    /// An `ExternalDerived` record of version `3`.
    Operation,
}

/// Whether the identity `element` equals that of the root component element
/// `root`. `None` where an identity is zero, and where the asset GUID and the
/// cloud file disagree. An element without a cloud file is compared without it.
fn matches(element: &DesignDerivedIdentity, root: &DesignDerivedIdentity) -> Option<bool> {
    use DesignDerivedIdentity::{File, Occurrence};
    match (element, root) {
        (Occurrence(key), Occurrence(root)) => (*key != 0 && *root != 0).then_some(key == root),
        (
            File {
                segment,
                asset,
                version_urn,
            },
            File {
                segment: root_segment,
                asset: root_asset,
                version_urn: root_urn,
            },
        ) if asset != ZERO_GUID && root_asset != ZERO_GUID => {
            let same = asset.eq_ignore_ascii_case(root_asset);
            let urns = version_urn.as_ref().zip(root_urn.as_ref());
            urns.is_none_or(|(urn, root)| same == (urn == root))
                .then_some(same && segment == root_segment)
        }
        _ => None,
    }
}

struct Element {
    record: u64,
    type_guid: String,
    identity: DesignDerivedIdentity,
}

/// The kind that `types` gives the type of `element`.
fn kind_of(
    element: &Element,
    types: &[(&str, DesignDerivedSourceKind)],
) -> Option<DesignDerivedSourceKind> {
    types
        .iter()
        .find(|(guid, _)| element.type_guid.eq_ignore_ascii_case(guid))
        .map(|(_, kind)| *kind)
}

fn source(
    element: Element,
    kind: DesignDerivedSourceKind,
    root: Option<&Element>,
) -> DesignDerivedSource {
    let same = root.and_then(|root| matches(&element.identity, &root.identity));
    DesignDerivedSource {
        kind,
        record_index: element.record,
        matches_source_identity: same,
        other_identity: (same != Some(true)).then_some(element.identity),
    }
}

/// A reader of one frame that fails at the first byte off the grammar.
struct Fields<'a> {
    frame: &'a [u8],
    at: usize,
}

impl Fields<'_> {
    fn literal(&mut self, expected: &[u8]) -> Option<()> {
        let end = self.at.checked_add(expected.len())?;
        (self.frame.get(self.at..end)? == expected).then_some(())?;
        self.at = end;
        Some(())
    }

    fn zeros(&mut self, count: usize) -> Option<()> {
        let end = self.at.checked_add(count)?;
        self.frame
            .get(self.at..end)?
            .iter()
            .all(|byte| *byte == 0)
            .then_some(())?;
        self.at = end;
        Some(())
    }

    fn number(&mut self) -> Option<u32> {
        let value = View::u32_le_at(self.frame, self.at)?;
        self.at += 4;
        Some(value)
    }

    fn long(&mut self) -> Option<u64> {
        let value = View::u64_le_at(self.frame, self.at)?;
        self.at += 8;
        Some(value)
    }

    fn text(&mut self) -> Option<String> {
        let (text, end) = lp_utf16_bounded(self.frame, self.at, TEXT_UNITS)?;
        self.at = end;
        Some(text)
    }

    fn guid(&mut self) -> Option<String> {
        self.text().filter(|text| is_guid_hyphenated(text))
    }

    /// The target of a local reference.
    fn reference(&mut self) -> Option<u32> {
        let (target, _) = take_reference(self.frame, &mut self.at)?.into_local()?;
        u32::try_from(target).ok().filter(|target| *target != 0)
    }

    /// A zero byte, or the local reference in its place.
    fn skip_optional_reference(&mut self) -> Option<()> {
        self.zeros(1).or_else(|| self.reference().map(drop))
    }

    fn boolean(&mut self) -> Option<bool> {
        let value = match self.frame.get(self.at)? {
            0 => false,
            1 => true,
            _ => return None,
        };
        self.at += 1;
        Some(value)
    }

    /// A count of items that each take `least` bytes or more.
    fn count(&mut self, least: usize) -> Option<usize> {
        let count = u64::from(self.number()?);
        bounded_len(count, least, self.frame.len().checked_sub(self.at)?)
    }

    fn element(&mut self, form: DerivedContextForm) -> Option<Element> {
        let (record, type_guid, identity) = if form == DerivedContextForm::Urn {
            let element = take_reference(self.frame, &mut self.at)?;
            let type_guid = element.document_type()?.to_owned();
            let Reference::CrossDocument {
                target,
                segment,
                asset_guid,
                version,
                ..
            } = element
            else {
                return None;
            };
            let asset = asset_guid.to_string();
            let version_urn = version.map(|(_, urn)| urn.to_string());
            if target == 0 || !is_guid_hyphenated(&asset) || version_urn.as_deref() == Some("") {
                return None;
            }
            (
                target,
                type_guid,
                DesignDerivedIdentity::File {
                    segment,
                    asset,
                    version_urn,
                },
            )
        } else {
            let ((record, key, type_guid), end) = external_element(self.frame, self.at)?;
            self.at = end;
            self.zeros(1)?;
            (record, type_guid, DesignDerivedIdentity::Occurrence(key))
        };
        Some(Element {
            record,
            type_guid,
            identity,
        })
    }
}

/// What a frame states of the document that it names and of its scopes.
#[derive(Debug, PartialEq, Eq)]
struct Parsed {
    ordinal: u32,
    source_name: String,
    source_asset: Option<String>,
    source_version_urn: Option<String>,
    scopes: Vec<DesignDerivedContextScope>,
    component_scopes: Vec<u32>,
    component_sources: Vec<Vec<DesignDerivedSource>>,
    listed_sources: Vec<DesignDerivedListed>,
}

/// Read the record `record_index` of the form `form` whose primary frame is
/// exactly `frame`.
fn parse(frame: &[u8], record_index: u32, form: DerivedContextForm) -> Option<Parsed> {
    let mut fields = Fields {
        frame,
        at: indexed_design_record_header::LEN,
    };
    fields.zeros(10)?;
    fields.guid()?;
    fields.reference()?;
    fields.reference()?;
    fields.guid()?;
    fields.long()?;
    fields.zeros(match form {
        DerivedContextForm::Name => 0,
        DerivedContextForm::Key => 8,
        DerivedContextForm::Urn => 4,
    })?;
    let asset = fields.guid()?;
    let root = if form == DerivedContextForm::Name {
        fields.zeros(1)?;
        None
    } else {
        Some(
            fields
                .element(form)
                .filter(|root| root.type_guid.eq_ignore_ascii_case(COMPONENT_GUID))?,
        )
    };
    let source_version_urn = match root.as_ref().map(|root| &root.identity) {
        Some(DesignDerivedIdentity::File {
            asset: repeated,
            version_urn,
            ..
        }) => {
            repeated.eq_ignore_ascii_case(&asset).then_some(())?;
            version_urn.clone()
        }
        Some(DesignDerivedIdentity::Occurrence(_)) | None => None,
    };
    let source_name = fields.text()?;
    if form == DerivedContextForm::Name {
        fields.skip_optional_reference()?;
    }
    fields.literal(&[0, 1])?;
    fields.zeros(4)?;
    let mut scopes = Vec::new();
    for _ in 0..fields.count(REFERENCE_LEN)? {
        scopes.push(DesignDerivedContextScope {
            scope_record_index: fields.reference()?,
            sources: Vec::new(),
        });
    }
    fields.reference()?;
    fields.zeros(8)?;
    for _ in 0..fields.count(2 * REFERENCE_LEN)? {
        let scope_record_index = fields.reference()?;
        let count = fields.count(1).filter(|count| *count != 0)?;
        let mut sources = Vec::new();
        for _ in 0..count {
            if fields.zeros(1).is_some() {
                sources.push(None);
                continue;
            }
            let element = fields.element(form)?;
            let kind = kind_of(&element, &SOURCE_TYPES)?;
            sources.push(Some(source(element, kind, root.as_ref())));
        }
        fields.reference()?;
        scopes.push(DesignDerivedContextScope {
            scope_record_index,
            sources,
        });
    }
    fields.zeros(20)?;
    fields.literal(&3u32.to_le_bytes())?;
    fields.guid().filter(|guid| guid == ZERO_GUID)?;
    fields.zeros(7)?;
    fields.literal(&[0xFF; 4])?;
    fields.text().filter(|kind| kind == KIND)?;
    let ordinal = fields.number()?;
    fields.zeros(8)?;
    let mut listed = Vec::new();
    for _ in 0..fields.count(REFERENCE_LEN)? {
        listed.push(fields.reference()?);
    }
    let named = if scopes.is_empty() {
        Vec::new()
    } else {
        std::iter::once(record_index)
            .chain(scopes.iter().map(|scope| scope.scope_record_index))
            .collect()
    };
    (listed == named).then_some(())?;
    fields.zeros(3)?;
    fields.reference()?;
    fields.literal(&[0, 0xFF, 0xFF, 0xFF, 0xFF])?;
    let word = fields.number()?;
    fields.long()?;
    (fields.number()? == word).then_some(())?;
    fields.reference()?;
    fields.zeros(2)?;
    fields.reference()?;
    if scopes.is_empty() {
        fields.zeros(1)?;
    } else {
        (fields.reference()? == record_index).then_some(())?;
    }
    fields.zeros(1)?;
    (fields.at == frame.len()).then_some(Parsed {
        ordinal,
        source_name,
        source_asset: Some(asset).filter(|asset| asset != ZERO_GUID),
        source_version_urn,
        scopes,
        component_scopes: Vec::new(),
        component_sources: Vec::new(),
        listed_sources: Vec::new(),
    })
}

/// Read the `ExternalDerived` record `record_index` of version `3` in `frame`
/// up to the ordinal that starts its feature item tail.
fn parse_operation(frame: &[u8], record_index: u32) -> Option<Parsed> {
    let (_, at) = results(frame, record_index)?;
    let mut fields = Fields { frame, at };
    if fields.boolean()? {
        fields.zeros(4)?;
    }
    let asset = fields.guid()?;
    let root = fields
        .element(DerivedContextForm::Key)
        .filter(|root| root.type_guid.eq_ignore_ascii_case(COMPONENT_GUID))?;
    let source_name = fields.text()?;
    fields.reference()?;
    fields.zeros(1)?;
    let copies_bodies = fields.boolean()?;
    let mut component_scopes = Vec::new();
    for _ in 0..fields.count(REFERENCE_LEN)? {
        component_scopes.push(fields.reference()?);
    }
    (component_scopes.is_empty() == copies_bodies).then_some(())?;
    fields.zeros(4)?;
    fields.reference()?;
    fields.zeros(3)?;
    fields.boolean()?;
    fields.zeros(4)?;
    let types = if copies_bodies {
        &SOURCE_TYPES[..]
    } else {
        &COMPONENT_SOURCE_TYPES
    };
    let mut scopes = Vec::new();
    let mut component_sources = Vec::new();
    let entries = fields.count(1 + 4 + REFERENCE_LEN)?;
    if entries == 0 {
        return None;
    }
    for _ in 0..entries {
        let scope = if copies_bodies {
            Some(fields.reference()?)
        } else {
            fields.zeros(1)?;
            None
        };
        let mut sources = Vec::new();
        for _ in 0..fields.count(REFERENCE_LEN)? {
            let element = fields.element(DerivedContextForm::Key)?;
            let kind = kind_of(&element, types)?;
            sources.push(source(element, kind, Some(&root)));
        }
        fields.reference()?;
        if sources.is_empty() {
            return None;
        }
        if let Some(scope_record_index) = scope {
            scopes.push(DesignDerivedContextScope {
                scope_record_index,
                sources: sources.into_iter().map(Some).collect(),
            });
        } else {
            component_sources.push(sources);
        }
    }
    let mut listed_sources = Vec::new();
    for listed in OPERATION_LISTS {
        for _ in 0..fields.count(2 * REFERENCE_LEN)? {
            let listed = listed?;
            let element = fields.element(DerivedContextForm::Key)?;
            let kind = kind_of(&element, &[listed])?;
            listed_sources.push(DesignDerivedListed {
                source: source(element, kind, Some(&root)),
                local_record_index: fields.reference()?,
            });
        }
    }
    fields.zeros(4)?;
    fields.literal(&3u32.to_le_bytes())?;
    fields.guid()?;
    fields.zeros(7)?;
    fields.literal(&[0xFF; 4])?;
    fields.text().filter(|kind| kind == OPERATION_KIND)?;
    Some(Parsed {
        ordinal: fields.number()?,
        source_name,
        source_asset: Some(asset).filter(|asset| asset != ZERO_GUID),
        source_version_urn: None,
        scopes,
        component_scopes,
        component_sources,
        listed_sources,
    })
}

/// The form that the one version of the base type in `types` selects.
fn base_form(types: &[SegmentTypeData]) -> Option<DerivedContextForm> {
    let mut versions = types
        .iter()
        .filter(|row| {
            row.type_guid
                .as_str()
                .eq_ignore_ascii_case(EXTERNAL_DERIVE_TYPE)
                && row.module == DESIGN_MODULE_FUSION
        })
        .map(|row| row.version);
    let version = versions.next()?;
    versions
        .all(|other| other == version)
        .then(|| DerivedContextForm::new(version))?
}

/// The layout of the records of the type `row` in a segment whose base type
/// selects `base`.
fn layout(row: &SegmentTypeData, base: Option<DerivedContextForm>) -> Option<Layout> {
    if let Some(version) = ExternalDeriveVersion::of(row) {
        return (version == ExternalDeriveVersion::Three).then_some(Layout::Operation);
    }
    let context = row.module == DESIGN_MODULE_FUSION
        && row.type_guid.as_str().eq_ignore_ascii_case(CONTEXT_TYPE)
        && row.version == CONTEXT_VERSION
        && row
            .base_type_guid
            .value()
            .is_some_and(|base| base.as_str().eq_ignore_ascii_case(EXTERNAL_DERIVE_TYPE));
    base.filter(|_| context).map(Layout::Context)
}

/// Read every derive operation of these two layouts in every Design stream. A
/// record off the grammar stays unread, and its scopes keep their omitted
/// source.
pub(crate) fn decode(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<Vec<DesignDerivedContext>, CodecError> {
    let mut out = Vec::new();
    for entry in scan
        .entries
        .iter()
        .filter(|entry| scan.is_design_stream(entry, ContainerRole::Metastream))
    {
        let Some(prefix) = entry.name.strip_suffix("MetaStream.dat") else {
            continue;
        };
        let meta = scan.parsed_metastream(&entry.name)?;
        let base = base_form(&meta.types);
        let rows = meta
            .types
            .iter()
            .enumerate()
            .filter_map(|(tag, row)| Some((tag, row, layout(row, base)?)))
            .collect::<Vec<_>>();
        if rows.is_empty() {
            continue;
        }
        let Some(bulk_entry) = scan
            .entries
            .iter()
            .find(|candidate| candidate.name.strip_prefix(prefix) == Some("BulkStream.dat"))
        else {
            continue;
        };
        let bytes = scan.entry_bytes(&bulk_entry.name)?;
        let records = match RecordIndex::new(bytes, &meta) {
            Ok(records) => records,
            Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
            Err(_) => continue,
        };
        for (ordinal, row, layout) in rows {
            for entity in row.entities.values().copied().collect::<BTreeSet<_>>() {
                let context = records.record(entity, ordinal).and_then(|record| {
                    let record_index = u32::try_from(entity).ok()?;
                    let parsed = match layout {
                        Layout::Context(form) => parse(record.members, record_index, form),
                        Layout::Operation => parse_operation(record.members, record_index),
                    }?;
                    let byte_offset = u64::try_from(record.frame.start).ok()?;
                    DesignDerivedContext::try_from(Wire {
                        id: super::text::design_record_id(
                            &bulk_entry.name,
                            ":design-derived-context#",
                            byte_offset,
                        ),
                        external_derived: layout == Layout::Operation,
                        byte_offset,
                        record_index,
                        ordinal: parsed.ordinal,
                        source_name: parsed.source_name,
                        source_asset: parsed.source_asset,
                        source_version_urn: parsed.source_version_urn,
                        scopes: parsed.scopes,
                        component_scopes: parsed.component_scopes,
                        component_sources: parsed.component_sources,
                        listed_sources: parsed.listed_sources,
                    })
                    .ok()
                });
                if let Some(context) = context {
                    ctx.charge_entities(1, "F3D derived context")?;
                    if layout == Layout::Operation {
                        losses.push(F3dLossCode::HistoryExternalDeriveLayoutAssumed.note(format!(
                            "derive record {}: version 3 of its type is read as the one that selects its layout, and the layout is assumed (DR-4548).",
                            context.id
                        )));
                    }
                    out.push(context);
                }
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
pub(crate) mod tests;
