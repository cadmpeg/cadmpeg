// SPDX-License-Identifier: Apache-2.0
//! `DerivedContext` records and versions `0` to `3` of the `ExternalDerived`
//! record: older derive operations (f3d.md §1.5, "An older derive operation is
//! stored as one `DerivedContext` record", and f3d-open-items.md, DR-4548 and
//! DR-4764).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::design::decode::scopes::shared_frames::zero_run_end;
use std::collections::BTreeSet;

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{bounded_len, DecodeContext, View};
use cadmpeg_core::error::readable;
use cadmpeg_core::text::is_guid_hyphenated;
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;

use crate::container::ContainerScan;
use crate::design::decode::component_bodies::{charge_type_index, owner_container_is_empty};
use crate::design::decode::external_derive::{
    after_header, external_element, results, ExternalDeriveVersion, BODY_TYPE,
    EXTERNAL_DERIVE_TYPE, KIND as OPERATION_KIND, SKETCH_TYPE,
};
use crate::design::decode::joint_motion::JOINT_TYPE_GUID;
use crate::design::decode::scopes::position::operation_base_version;
use crate::layout::indexed_design_record_header;
use crate::loss::F3dLossCode;
use crate::metastream::RecordIndex;
use cadmpeg_f3d_native::bytes::{lp_utf16_bounded, take_reference, Reference};
use cadmpeg_f3d_native::history_records::fast_map::FastMap;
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
    /// An `ExternalDerived` record.
    Operation(OperationLayout),
}

/// What an `ExternalDerived` record stores after the document name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NameSlot {
    Absent,
    Zero,
    Reference,
}

/// The slot of versions `0` to `2` by the version of the operation base type,
/// and what the loss says of it.
const SLOTS: [(u32, NameSlot, &str); 2] = [
    (
        3,
        NameSlot::Absent,
        "no byte after the document name and no Boolean byte before the entries",
    ),
    (
        4,
        NameSlot::Zero,
        "a zero byte after the document name and a Boolean byte before the entries",
    ),
];

/// The layout of an `ExternalDerived` record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct OperationLayout {
    version: ExternalDeriveVersion,
    slot: NameSlot,
}

impl OperationLayout {
    /// `None` for a version pair without a reader here.
    fn new(version: ExternalDeriveVersion, operation_base: Option<u32>) -> Option<Self> {
        use ExternalDeriveVersion::{Four, One, Three, Two, Zero};
        let slot = match version {
            Zero | One | Two => {
                SLOTS
                    .iter()
                    .find(|(base, ..)| Some(*base) == operation_base)?
                    .1
            }
            Three => NameSlot::Reference,
            Four => return None,
        };
        Some(Self { version, slot })
    }

    /// Whether each reference stores the type of its target after the index.
    /// `None` where the layout admits both forms.
    fn typed(self) -> Option<bool> {
        match self.version {
            ExternalDeriveVersion::Zero => Some(true),
            ExternalDeriveVersion::One | ExternalDeriveVersion::Two => Some(false),
            ExternalDeriveVersion::Three | ExternalDeriveVersion::Four => None,
        }
    }

    /// The assumptions that the reading of a record with source elements of the
    /// form `form` rests on.
    fn assumed(self, form: DerivedContextForm) -> String {
        let (version, zeros) = match self.version {
            ExternalDeriveVersion::Zero => {
                (0, "references that store the type of their target, no zero bytes before the asset GUID, and no result run")
            }
            ExternalDeriveVersion::One => {
                (1, "references without the type of their target, four zero bytes before the asset GUID, and no result run")
            }
            ExternalDeriveVersion::Two => {
                (2, "references without the type of their target, eight zero bytes before the asset GUID, and a result run")
            }
            ExternalDeriveVersion::Three | ExternalDeriveVersion::Four => {
                return "version 3 of its type is read as the one that selects its layout, and the layout is assumed (DR-4548)".to_owned();
            }
        };
        let slot = SLOTS
            .iter()
            .find(|(_, slot, _)| *slot == self.slot)
            .map_or_else(String::new, |(base, _, slot)| {
                format!("{slot} for version {base} of the operation base type")
            });
        let elements = if form == DerivedContextForm::Urn {
            "cross-document references"
        } else {
            "elements with a source occurrence identity"
        };
        format!("its layout is assumed, with {zeros} for version {version} of its type, {slot}, and {elements} by the bytes of its root component element (DR-4764)")
    }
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
    /// Whether each reference stores the type of its target after the index,
    /// where the layout states it.
    typed: Option<bool>,
}

impl Fields<'_> {
    fn literal(&mut self, expected: &[u8]) -> Option<()> {
        let mut end = self.at;
        (cadmpeg_core::bytes::take_at(self.frame, &mut end, expected.len())? == expected)
            .then_some(())?;
        self.at = end;
        Some(())
    }

    fn zeros(&mut self, count: usize) -> Option<()> {
        self.at = zero_run_end(self.frame, self.at, count)?;
        Some(())
    }

    fn number(&mut self) -> Option<u32> {
        let value = View::u32_le_at(self.frame, self.at)?;
        self.at = self.at.checked_add(4)?;
        Some(value)
    }

    fn long(&mut self) -> Option<u64> {
        let value = View::u64_le_at(self.frame, self.at)?;
        self.at = self.at.checked_add(8)?;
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

    fn states(&self, inline: bool) -> Option<()> {
        self.typed.is_none_or(|typed| typed == inline).then_some(())
    }

    /// The target of a local reference.
    fn reference(&mut self) -> Option<u32> {
        let (target, inline) = take_reference(self.frame, &mut self.at)?.into_local()?;
        self.states(inline.is_some())?;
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
        self.at = self.at.checked_add(1)?;
        Some(value)
    }

    /// The root component element in the form that its bytes have.
    fn root(&mut self) -> Option<(Element, DerivedContextForm)> {
        let start = self.at;
        [DerivedContextForm::Urn, DerivedContextForm::Key]
            .into_iter()
            .find_map(|form| {
                self.at = start;
                Some((self.element(form)?, form))
            })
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
                inline_type_guid,
                segment,
                asset_guid,
                version,
                ..
            } = element
            else {
                return None;
            };
            self.states(inline_type_guid.is_some())?;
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
            self.states(false)?;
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
    /// The Body-container owner record that a `DerivedContext` record names.
    owner_record: Option<u32>,
    ordinal: u32,
    source_name: String,
    source_asset: Option<String>,
    source_version_urn: Option<String>,
    scopes: Vec<DesignDerivedContextScope>,
    component_scopes: Vec<u32>,
    component_sources: Vec<Vec<DesignDerivedSource>>,
    listed_sources: Vec<DesignDerivedListed>,
}

impl Element {
    /// Whether the element names the asset `asset` or no asset.
    fn admits_asset(&self, asset: &str) -> bool {
        match &self.identity {
            DesignDerivedIdentity::File { asset: named, .. } => named.eq_ignore_ascii_case(asset),
            DesignDerivedIdentity::Occurrence(_) => true,
        }
    }

    /// The cloud file with its version that the element names.
    fn version_urn(&self) -> Option<String> {
        match &self.identity {
            DesignDerivedIdentity::File { version_urn, .. } => version_urn.clone(),
            DesignDerivedIdentity::Occurrence(_) => None,
        }
    }
}

/// Read the record `record_index` of the form `form` whose primary frame is
/// exactly `frame`.
fn parse(frame: &[u8], record_index: u32, form: DerivedContextForm) -> Option<Parsed> {
    let mut fields = Fields {
        frame,
        at: indexed_design_record_header::LEN,
        typed: None,
    };
    fields.zeros(10)?;
    fields.guid()?;
    fields.reference()?;
    let owner_record = fields.reference()?;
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
    root.as_ref()
        .is_none_or(|root| root.admits_asset(&asset))
        .then_some(())?;
    let source_version_urn = root.as_ref().and_then(Element::version_urn);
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
    for _ in 0..fields.count(2_usize.checked_mul(REFERENCE_LEN)?)? {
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
        owner_record: Some(owner_record),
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

/// Read the `ExternalDerived` record `record_index` of the layout `layout` in
/// `frame` up to the ordinal that starts its feature item tail, and the form of
/// its source elements.
fn parse_operation(
    frame: &[u8],
    record_index: u32,
    layout: OperationLayout,
) -> Option<(Parsed, DerivedContextForm)> {
    use ExternalDeriveVersion::{Four, One, Three, Two, Zero};
    let mut fields = Fields {
        frame,
        at: after_header(frame, record_index)?,
        typed: layout.typed(),
    };
    match layout.version {
        Zero | One => fields.zeros(1)?,
        Two | Three | Four => fields.at = results(frame, record_index)?.1,
    }
    if fields.boolean()? {
        fields.zeros(4)?;
    }
    fields.zeros(match layout.version {
        Zero | Three | Four => 0,
        One => 4,
        Two => 8,
    })?;
    let asset = fields.guid()?;
    let (root, form) = if layout.version == Three {
        let form = DerivedContextForm::Key;
        (fields.element(form)?, form)
    } else {
        fields.root()?
    };
    (root.type_guid.eq_ignore_ascii_case(COMPONENT_GUID) && root.admits_asset(&asset))
        .then_some(())?;
    let source_version_urn = root.version_urn();
    let source_name = fields.text()?;
    match layout.slot {
        NameSlot::Absent => {}
        NameSlot::Zero => fields.zeros(1)?,
        NameSlot::Reference => {
            fields.reference()?;
            fields.zeros(1)?;
        }
    }
    let copies_bodies = fields.boolean()?;
    let mut component_scopes = Vec::new();
    for _ in 0..fields.count(REFERENCE_LEN)? {
        component_scopes.push(fields.reference()?);
    }
    (component_scopes.is_empty() == copies_bodies).then_some(())?;
    fields.zeros(4)?;
    fields.reference()?;
    fields.zeros(3)?;
    if layout.slot != NameSlot::Absent {
        fields.boolean()?;
    }
    fields.zeros(4)?;
    let types = if copies_bodies {
        &SOURCE_TYPES[..]
    } else {
        &COMPONENT_SOURCE_TYPES
    };
    let mut scopes = Vec::new();
    let mut component_sources = Vec::new();
    let entries = fields.count(5_usize.checked_add(REFERENCE_LEN)?)?;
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
            let element = fields.element(form)?;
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
        for _ in 0..fields.count(2_usize.checked_mul(REFERENCE_LEN)?)? {
            let listed = listed?;
            let element = fields.element(form)?;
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
    let parsed = Parsed {
        owner_record: None,
        ordinal: fields.number()?,
        source_name,
        source_asset: Some(asset).filter(|asset| asset != ZERO_GUID),
        source_version_urn,
        scopes,
        component_scopes,
        component_sources,
        listed_sources,
    };
    Some((parsed, form))
}

/// The form that the one version of the base type in `types` selects.
fn base_form(types: &[SegmentTypeData]) -> Option<DerivedContextForm> {
    let mut versions = types
        .iter()
        .filter(|row| row.is_type(EXTERNAL_DERIVE_TYPE) && row.module == DESIGN_MODULE_FUSION)
        .map(|row| row.version);
    let version = versions.next()?;
    versions
        .all(|other| other == version)
        .then(|| DerivedContextForm::new(version))?
}

/// The versions of a segment that select a layout beside that of the record
/// type.
#[derive(Clone, Copy, Debug, Default)]
struct Bases {
    /// The form that the base type of a `DerivedContext` record selects.
    context: Option<DerivedContextForm>,
    /// The version of the operation base type.
    operation: Option<u32>,
}

impl Bases {
    fn of(types: &[SegmentTypeData]) -> Self {
        Self {
            context: base_form(types),
            operation: operation_base_version(types),
        }
    }
}

/// The layout of the records of the type `row` in a segment with `bases`.
fn layout(row: &SegmentTypeData, bases: Bases) -> Option<Layout> {
    if let Some(version) = ExternalDeriveVersion::of(row) {
        return OperationLayout::new(version, bases.operation).map(Layout::Operation);
    }
    let context = row.is_registered_as((CONTEXT_TYPE, CONTEXT_VERSION, DESIGN_MODULE_FUSION))
        && row.has_base(EXTERNAL_DERIVE_TYPE);
    bases.context.filter(|_| context).map(Layout::Context)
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
        let meta = scan.parsed_metastream(&entry.name)?;
        let bases = Bases::of(&meta.types);
        let rows = meta
            .types
            .iter()
            .enumerate()
            .filter_map(|(tag, row)| Some((tag, row, layout(row, bases)?)))
            .collect::<Vec<_>>();
        if rows.is_empty() {
            continue;
        }
        let Some(bulk_entry) = scan.paired_bulk(&entry.name) else {
            continue;
        };
        let bytes = scan.entry_bytes(&bulk_entry.name)?;
        let Some(records) = readable(RecordIndex::new(bytes, &meta))? else {
            continue;
        };
        let registered = if rows
            .iter()
            .any(|(_, _, layout)| matches!(layout, Layout::Context(_)))
        {
            charge_type_index(ctx, meta.types.iter(), "F3D derived context type index")?;
            meta.registrations()
        } else {
            FastMap::default()
        };
        let whole_record = |entity: u64| {
            let record = records.record(entity, registered.get(&entity).copied().flatten()?)?;
            let frame = bytes.get(record.frame.start..record.frame.end)?;
            Some((frame, record.design_type))
        };
        for (ordinal, row, layout) in rows {
            for entity in row.entities.values().copied().collect::<BTreeSet<_>>() {
                let read = records.record(entity, ordinal).and_then(|record| {
                    let record_index = u32::try_from(entity).ok()?;
                    let (parsed, assumed) = match layout {
                        Layout::Context(form) => (parse(record.members, record_index, form)?, None),
                        Layout::Operation(layout) => {
                            let (parsed, form) =
                                parse_operation(record.members, record_index, layout)?;
                            (parsed, Some(layout.assumed(form)))
                        }
                    };
                    let empty_body_container = parsed.scopes.is_empty()
                        && parsed.owner_record.is_some_and(|owner| {
                            owner_container_is_empty(u64::from(owner), whole_record)
                        });
                    let byte_offset = u64::try_from(record.frame.start).ok()?;
                    let context = DesignDerivedContext::try_from(Wire {
                        id: super::text::design_record_id(
                            &bulk_entry.name,
                            ":design-derived-context#",
                            byte_offset,
                        ),
                        external_derived: assumed.is_some(),
                        empty_body_container,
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
                    });
                    Some((context.ok()?, assumed))
                });
                if let Some((context, assumed)) = read {
                    ctx.charge_entities(1, "F3D derived context")?;
                    if let Some(assumed) = assumed {
                        losses.push(
                            F3dLossCode::HistoryExternalDeriveLayoutAssumed
                                .note(format!("derive record {}: {assumed}.", context.id)),
                        );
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
