// SPDX-License-Identifier: Apache-2.0
//! `DerivedContext` records: older derive operations (f3d.md §1.5, "An older
//! derive operation is stored as one `DerivedContext` record").

use std::collections::{BTreeSet, HashMap};

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{bounded_len, DecodeContext, View};
use cadmpeg_core::text::is_guid_hyphenated;
use cadmpeg_core::CodecError;

use crate::bytes::{lp_ascii_strict, lp_utf16_bounded};
use crate::container::ContainerScan;
use crate::design::decode::external_derive::EXTERNAL_DERIVE_TYPE;
use crate::records::entity_header::{SegmentTypeData, DESIGN_MODULE_FUSION};
use crate::records::feature::derived_context::{
    DesignDerivedContext, DesignDerivedContextScope, DesignDerivedIdentity, DesignDerivedSource,
    DesignDerivedSourceKind, Wire, ZERO_GUID,
};

/// The registered type of a derive operation of this form.
pub(crate) const CONTEXT_TYPE: &str = "428956BD-1956-4BAF-A4F8-D01D0C465FF1";
const CONTEXT_VERSION: u32 = 2;
const BODY_TYPE: &str = "D3937028-C20C-4E65-B010-94AD418A5C20";
const SKETCH_TYPE: &str = "44A64366-4BD3-4B24-881A-F94C206E8F2D";
const ROOT_TYPE: &str = "E03784ED-5E19-4E14-B9F2-3B07017018CD";
const KIND: &str = "DerivedContext";
const HEADER_LEN: usize = 11;
const GUID_LEN: usize = 36;
/// The fewest bytes of a local reference.
const REFERENCE_LEN: usize = 11;
const TEXT_UNITS: std::ops::RangeInclusive<usize> = 1..=1024;

/// The types of the source elements of a scope.
const SOURCE_TYPES: [(&str, DesignDerivedSourceKind); 2] = [
    (BODY_TYPE, DesignDerivedSourceKind::Body),
    (SKETCH_TYPE, DesignDerivedSourceKind::Sketch),
];

/// How a record spells the document that it names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Form {
    /// A source element with an asset GUID and the URN of a cloud file.
    Urn,
    /// A source element with a source occurrence identity.
    Key,
    /// No source element: the asset GUID and the name.
    Name,
}

impl Form {
    /// The form of the base type `ExternalDerived` at `version`.
    fn of(version: u32) -> Option<Self> {
        match version {
            1 => Some(Form::Urn),
            2 => Some(Form::Key),
            3 => Some(Form::Name),
            _ => None,
        }
    }
}

/// Whether the identity `element` equals that of the root component element
/// `root`. `None` where an identity is zero, and where the asset GUID and the
/// cloud file disagree.
fn matches(element: &DesignDerivedIdentity, root: &DesignDerivedIdentity) -> Option<bool> {
    use DesignDerivedIdentity::{File, Occurrence};
    match (element, root) {
        (Occurrence(key), Occurrence(root)) => (*key != 0 && *root != 0).then_some(key == root),
        (
            File { asset, version_urn },
            File {
                asset: root_asset,
                version_urn: root_urn,
            },
        ) if asset != ZERO_GUID && root_asset != ZERO_GUID => {
            let same = asset.eq_ignore_ascii_case(root_asset);
            (same == (version_urn == root_urn)).then_some(same)
        }
        _ => None,
    }
}

struct Element {
    record: u64,
    type_guid: String,
    identity: DesignDerivedIdentity,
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

    fn type_guid(&mut self) -> Option<String> {
        let (text, end) = lp_ascii_strict(self.frame, self.at, GUID_LEN..=GUID_LEN)?;
        self.at = end;
        Some(text.to_owned())
    }

    /// The target of a local reference.
    fn reference(&mut self) -> Option<u32> {
        self.literal(&[1])?;
        let target = u32::try_from(self.long()?).ok()?;
        self.zeros(2)?;
        (target != 0).then_some(target)
    }

    /// A zero byte, or the local reference in its place.
    fn skip_optional_reference(&mut self) -> Option<()> {
        self.zeros(1).or_else(|| self.reference().map(drop))
    }

    /// A count of items that each take `least` bytes or more.
    fn count(&mut self, least: usize) -> Option<usize> {
        let count = u64::from(self.number()?);
        bounded_len(count, least, self.frame.len().checked_sub(self.at)?)
    }

    fn element(&mut self, form: Form) -> Option<Element> {
        self.literal(&[1])?;
        let record = self.long().filter(|record| *record != 0)?;
        self.literal(&[1])?;
        let (type_guid, identity) = if form == Form::Urn {
            self.zeros(4)?;
            let asset = self.guid()?;
            self.zeros(1)?;
            let type_guid = self.type_guid()?;
            self.guid()?;
            self.literal(&[1])?;
            self.guid()?;
            let version_urn = self.text()?;
            (
                type_guid,
                DesignDerivedIdentity::File { asset, version_urn },
            )
        } else {
            let key = self.long()?;
            self.zeros(1)?;
            let type_guid = self.type_guid()?;
            self.zeros(1)?;
            (type_guid, DesignDerivedIdentity::Occurrence(key))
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
}

/// Read the record `record_index` of the form `form` whose primary frame is
/// exactly `frame`.
fn parse(frame: &[u8], record_index: u32, form: Form) -> Option<Parsed> {
    let mut fields = Fields {
        frame,
        at: HEADER_LEN,
    };
    fields.zeros(10)?;
    fields.guid()?;
    fields.reference()?;
    fields.reference()?;
    fields.guid()?;
    fields.long()?;
    fields.zeros(match form {
        Form::Name => 0,
        Form::Key => 8,
        Form::Urn => 4,
    })?;
    let asset = fields.guid()?;
    let root = if form == Form::Name {
        fields.zeros(1)?;
        None
    } else {
        Some(
            fields
                .element(form)
                .filter(|root| root.type_guid.eq_ignore_ascii_case(ROOT_TYPE))?,
        )
    };
    let source_version_urn = match root.as_ref().map(|root| &root.identity) {
        Some(DesignDerivedIdentity::File {
            asset: repeated,
            version_urn,
        }) => {
            repeated.eq_ignore_ascii_case(&asset).then_some(())?;
            Some(version_urn.clone())
        }
        Some(DesignDerivedIdentity::Occurrence(_)) | None => None,
    };
    let source_name = fields.text()?;
    if form == Form::Name {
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
            let (_, kind) = SOURCE_TYPES
                .into_iter()
                .find(|(guid, _)| element.type_guid.eq_ignore_ascii_case(guid))?;
            let same = root
                .as_ref()
                .and_then(|root| matches(&element.identity, &root.identity));
            sources.push(Some(DesignDerivedSource {
                kind,
                record_index: element.record,
                matches_source_identity: same,
                other_identity: (same != Some(true)).then_some(element.identity),
            }));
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
    })
}

/// The form that the one version of the base type in `types` selects.
fn base_form(types: &[SegmentTypeData]) -> Option<Form> {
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
        .then(|| Form::of(version))?
}

/// Read every `DerivedContext` record of every Design stream. A record off
/// the grammar stays unread, and its scopes keep their omitted source.
pub(crate) fn decode(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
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
        let rows = meta
            .types
            .iter()
            .enumerate()
            .filter(|(_, row)| {
                row.type_guid.as_str().eq_ignore_ascii_case(CONTEXT_TYPE)
                    && row.version == CONTEXT_VERSION
                    && row.module == DESIGN_MODULE_FUSION
                    && row.base_type_guid.value().is_some_and(|base| {
                        base.as_str().eq_ignore_ascii_case(EXTERNAL_DERIVE_TYPE)
                    })
            })
            .collect::<Vec<_>>();
        if rows.is_empty() {
            continue;
        }
        let Some(form) = base_form(&meta.types) else {
            continue;
        };
        let Some(bulk_entry) = scan
            .entries
            .iter()
            .find(|candidate| candidate.name.strip_prefix(prefix) == Some("BulkStream.dat"))
        else {
            continue;
        };
        let bytes = scan.entry_bytes(&bulk_entry.name)?;
        let frames = match crate::metastream::primary_record_frames(&meta, bytes.len()) {
            Ok(frames) => frames,
            Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
            Err(_) => continue,
        };
        let by_record = frames
            .iter()
            .map(|frame| (frame.entity_id, frame))
            .collect::<HashMap<_, _>>();
        for (tag, row) in rows {
            for entity in row.entities.values().copied().collect::<BTreeSet<_>>() {
                let context = by_record.get(&entity).and_then(|frame| {
                    let record = bytes.get(frame.start..frame.member_end)?;
                    if !crate::metastream::indexed_header_selects(record, tag, entity) {
                        return None;
                    }
                    let record_index = u32::try_from(entity).ok()?;
                    let parsed = parse(record, record_index, form)?;
                    let byte_offset = u64::try_from(frame.start).ok()?;
                    DesignDerivedContext::try_from(Wire {
                        id: super::text::design_record_id(
                            &bulk_entry.name,
                            ":design-derived-context#",
                            byte_offset,
                        ),
                        byte_offset,
                        record_index,
                        ordinal: parsed.ordinal,
                        source_name: parsed.source_name,
                        source_asset: parsed.source_asset,
                        source_version_urn: parsed.source_version_urn,
                        scopes: parsed.scopes,
                    })
                    .ok()
                });
                if let Some(context) = context {
                    ctx.charge_entities(1, "F3D derived context")?;
                    out.push(context);
                }
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
