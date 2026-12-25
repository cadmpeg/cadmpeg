// SPDX-License-Identifier: Apache-2.0
//! Persistent edge operands joined through NMX matching attributes.

use super::node::Node;
use super::operation::operands::{EdgeRead, GeneratedEdge};
use super::operation::{Operation, Operations};
use super::result::FeatureResult;
use super::{PmDcFeature, PmDcFeatureProperty, PmDcFeaturePropertyKind, ProjectionIndex};
use crate::{
    kernel::ActiveCarrierState,
    record_issue::{RecordIssue, RecordIssueFamily},
    rse::{RseInventory, SegmentKind},
};
use cadmpeg_asm::nurbs::toks::SubtypeTable;
use cadmpeg_asm::sab::{Record, Token};
#[cfg(test)]
use cadmpeg_core::decode::View;
use cadmpeg_core::{
    decode::{unique_index, DecodeContext},
    text::NonBlankString,
    CodecError,
};
use std::collections::{HashMap, HashSet};

mod adjacency;
mod archive;
pub(crate) mod geometry;
pub(crate) mod historical;

#[derive(Debug, Default)]
pub(super) struct EdgeInventory {
    pub(super) names: HashMap<(String, u32), Option<EdgeName>>,
    pub(super) geometry: HashMap<(String, u32), geometry::EdgeGeometry>,
    pub(super) generated_sources: Option<HashMap<u32, SourceNames>>,
    pub(super) generated_sources_complete: bool,
    pub(super) historical: HashMap<(String, u32), historical::SelectedEdge>,
    /// The edges that the state before the feature holds for a selector, by
    /// segment token and selector source index.
    pub(super) input_state: std::cell::RefCell<HashMap<(String, u32), historical::SelectedEdge>>,
    /// The direct edge selectors of the segment.
    pub(super) selectors: Vec<historical::StoredSelector>,
    /// The carrier whose construction history holds the state before the edge
    /// treatments that select matched edges.
    pub(super) state_join: Option<StateJoin>,
    /// The generator array of the selector of each historical edge.
    pub(super) historical_generators: HashMap<(String, u32), Vec<u32>>,
    /// Why the joins have no archive records, when they have none.
    pub(super) unavailable: Option<Unavailable>,
    pub(super) faces: HashMap<(String, u32), super::face_selection::SelectedFace>,
    /// Joined selectors whose matched owners include a matching attribute
    /// whose qualifier is not zero.
    pub(super) match_qualifier_assumed: usize,
    /// Joined selectors whose generated name rests on a sweep tail outside
    /// the verified form.
    pub(super) sweep_tail_assumed: usize,
}

/// A carrier whose construction history holds the state before an edge
/// treatment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct StateJoin {
    /// Segment token of the `PmDc` features.
    pub(super) token: String,
    /// Schema of the carrier.
    pub(super) schema: u32,
}

/// Why the edge-naming and stored-edge joins have no archive records.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Unavailable {
    /// The document has no selected active kernel carrier.
    Carrier,
    /// The carrier schema is outside the joined schemas.
    Schema,
    /// The `PmDc` feature records are not in exactly one segment.
    Segments,
    /// No direct edge or face selector, and no flange corner, uses the joins.
    Selectors,
    /// The construction-history archive does not frame.
    Archive,
    /// The construction-history archive frames, but does not end at its terminator.
    ArchiveIncomplete,
}

impl Unavailable {
    /// The pinned kebab detail of the reason.
    pub(super) const fn detail(self) -> &'static str {
        match self {
            Self::Carrier => "carrier",
            Self::Schema => "schema",
            Self::Segments => "segments",
            Self::Selectors => "selectors",
            Self::Archive => "archive",
            Self::ArchiveIncomplete => "archive-incomplete",
        }
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct SourceNames {
    pub(super) face_revisions: usize,
    pub(super) edge_revisions: usize,
}

fn generated_sources(records: &[Record], schema: u32) -> (HashMap<u32, SourceNames>, bool) {
    let mut sources = HashMap::<u32, SourceNames>::new();
    let mut complete = true;
    let mut named_owners = HashSet::new();
    let mut duplicate_owners = HashSet::new();
    for record in records {
        if !generated_candidate(record) {
            continue;
        }
        let fields = values(record);
        if let Some(owner) = duplicate_owner(record, &fields, schema) {
            duplicate_owners.insert(owner);
            continue;
        }
        let Some((owner, generators)) = source_names(record, &fields, schema) else {
            complete = false;
            continue;
        };
        named_owners.insert(owner);
        for source in &generators {
            sources.entry(*source).or_default();
        }
        let Some(owner) = usize::try_from(owner)
            .ok()
            .and_then(|owner| records.get(owner))
        else {
            continue;
        };
        for source in generators {
            if owner.head() == "face" {
                sources.entry(source).or_default().face_revisions += 1;
            }
            if is_edge(owner) {
                sources.entry(source).or_default().edge_revisions += 1;
            }
        }
    }
    complete &= duplicate_owners.iter().all(|owner| {
        named_owners.contains(owner)
            && usize::try_from(*owner)
                .ok()
                .and_then(|owner| records.get(owner))
                .is_some_and(|owner| matches!(owner.head(), "face" | "edge" | "tedge" | "vertex"))
    });
    (sources, complete)
}

fn duplicate_owner(record: &Record, fields: &[&Token], schema: u32) -> Option<i64> {
    if !custom(record) || schema != 44 {
        return None;
    }
    match fields {
        [Token::Ref(_), Token::Long(_), Token::Ref(_), Token::Ref(_), Token::Ref(owner), Token::Str(family), Token::Long(1), Token::Long(44), Token::Long(_), Token::Long(_), Token::Long(_), Token::Long(_)]
            if family == "INV_NMX_DUP" =>
        {
            Some(*owner)
        }
        _ => None,
    }
}

fn generated_candidate(record: &Record) -> bool {
    if custom(record) {
        return matches!(record.chunk(5), Some(Token::Str(family))
        if family.starts_with("INV_NMX_")
            && !matches!(
                family.as_str(),
                "INV_NMX_MATCHED_ATTRIB" | "INV_NMX_FEATURE_DEPENDENCY_ATTRIB"
            ));
    }
    record.name.contains("NMx_Brep_Name_tag")
        || record
            .tokens
            .iter()
            .any(|token| matches!(token, Token::SubIdent(name) if name == "NMx_Brep_Name_tag"))
}

/// Whether a record keeps the name of the history-section wrapper of an ASM
/// or ACIS construction-history archive.
pub(super) fn history_section(name: &str) -> bool {
    matches!(
        name,
        "End-of-ASM-History-Section" | "End-of-ACIS-History-Section"
    )
}

/// The leading class of an `NMx` naming attribute in a schema-38, 40, 41, or 42
/// carrier, for an active record or a history-section snapshot.
pub(super) fn legacy_family(record: &Record) -> Option<&str> {
    if history_section(&record.name) {
        match record.tokens.first()? {
            Token::SubIdent(family) => Some(family.as_str()),
            _ => None,
        }
    } else {
        record.name.split('-').next()
    }
}

/// Whether an ASM carrier schema admits class-chain generated names.
pub(super) const fn legacy_schema(schema: u32) -> bool {
    matches!(schema, 38 | 40 | 41 | 42)
}

pub(super) fn source_names(
    record: &Record,
    fields: &[&Token],
    schema: u32,
) -> Option<(i64, HashSet<u32>)> {
    let [Token::Ref(_), Token::Long(_), Token::Ref(_), Token::Ref(_), Token::Ref(owner), rest @ ..] =
        fields
    else {
        return None;
    };
    if custom(record) {
        if !matches!(schema, 41 | 44) {
            return None;
        }
        let [Token::Str(family), Token::Long(1), Token::Long(44), Token::Long(count), values @ ..] =
            rest
        else {
            return None;
        };
        if !matches!(
            family.as_str(),
            "INV_NMX_GEN_TAG"
                | "INV_NMX_SWEEPGENERATED_TAG"
                | "INV_NMX_BLEND_TAG"
                | "INV_NMX_FLANGE_TAG"
                | "INV_NMX_BEND_TAG"
                | "INV_NMX_FEATURE_TAG"
                | "INV_NMX_SPLIT_VERTEX_TAG"
                | "INV_NMX_SPLIT_EDGE_TAG"
                | "INV_NMX_SPLIT_FACE_TAG"
        ) {
            return None;
        }
        let end = pair_vector_end(*count)?;
        return Some((*owner, pair_sources(values.get(..end)?)?));
    }
    let family = legacy_family(record)?;
    let tail_len = match family {
        "NMx_Generated_Brep_tag" => 3,
        "NMx_Sweep_Generated_Brep_tag" => 10,
        "NMx_flange_tag" | "NMx_blend_tag" => 7,
        "NMx_bend_tag" => 8,
        "NMx_Hole_Brep_tag" => 2,
        _ => return None,
    };
    let [Token::Long(stored_schema), Token::Long(count), values @ ..] = rest else {
        return None;
    };
    if !class_chain_matched_schema(schema) || *stored_schema != i64::from(schema) {
        return None;
    }
    let end = pair_vector_end(*count)?;
    if values.len() != end.checked_add(tail_len)?
        || !values.iter().all(|value| matches!(value, Token::Long(_)))
    {
        return None;
    }
    Some((*owner, pair_sources(values.get(..end)?)?))
}

/// The number of values in the pair vector of a positive source-name count.
fn pair_vector_end(count: i64) -> Option<usize> {
    usize::try_from(count)
        .ok()
        .filter(|count| *count > 0)?
        .checked_mul(2)
}

/// The feature sources of `(feature_source_index, name_value)` integer pairs.
fn pair_sources(pairs: &[&Token]) -> Option<HashSet<u32>> {
    pairs
        .chunks_exact(2)
        .map(|pair| match pair {
            [Token::Long(source), Token::Long(_)] => u32::try_from(*source).ok(),
            _ => None,
        })
        .collect()
}

/// The family of a generated-name attribute that `source_names` admits.
pub(super) fn generated_family<'a>(record: &'a Record, fields: &[&'a Token]) -> Option<&'a str> {
    if custom(record) {
        match fields.get(5)? {
            Token::Str(family) => Some(family.as_str()),
            _ => None,
        }
    } else {
        legacy_family(record)
    }
}

pub(crate) const SELECTOR_TYPE: [u8; 16] = crate::pmdc::inventor_id(0x9087_4d53);

#[derive(Debug, Clone, PartialEq, Eq)]
struct Selector {
    source: u32,
    generator: u32,
    key: u32,
}

/// Whether the direct edge selector of a `PmDc` segment major version stores
/// the qualifier word between its topology and naming-form words.
pub(super) const fn selector_has_qualifier(version: u8) -> bool {
    !matches!(version, 16 | 17 | 19..=21)
}

#[cfg(test)]
fn selector(
    payload: cadmpeg_core::decode::View<'_>,
    version: u8,
) -> Result<Option<Selector>, CodecError> {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )?;
    Ok(
        historical::parse(&ctx, payload, version)?.and_then(|stored| {
            let ([generator], []) = (stored.generators.as_slice(), stored.secondary.as_slice())
            else {
                return None;
            };
            Some(Selector {
                source: stored.source,
                generator: *generator,
                key: stored.key,
            })
        }),
    )
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct EdgeName {
    generator: u32,
    family: String,
    associative_id: i64,
    role: i64,
}

pub(super) fn values(record: &Record) -> Vec<&Token> {
    record.chunks().collect()
}

fn custom(record: &Record) -> bool {
    record.name == "ATTRIB_CUSTOM-attrib"
        || (history_section(&record.name)
            && matches!(record.tokens.as_ref(), [Token::SubIdent(family), Token::Ident(base), ..]
                if family == "ATTRIB_CUSTOM" && base == "attrib"))
}

/// Whether a carrier schema stores the matching attribute `NMx_Matched_Entity`
/// in the class-chain form. Schema 43 stores it in the form of schemas 38,
/// 40, and 42, with its own schema number as the stored schema.
pub(super) const fn class_chain_matched_schema(schema: u32) -> bool {
    legacy_schema(schema) || schema == 43
}

/// The records whose entity number no other record has, by that number.
pub(super) fn records_by_index(records: &[Record]) -> HashMap<i64, &Record> {
    cadmpeg_core::decode::unique_index(
        records
            .iter()
            .filter_map(|record| Some((i64::try_from(record.index).ok()?, record))),
    )
    .into_iter()
    .filter_map(|(index, record)| Some((index, record?)))
    .collect()
}

/// The matching attributes of one owner under one selector pair.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Matched {
    pub(super) attributes: usize,
    /// One of them carries a qualifier other than the owner kind's usual one.
    pub(super) qualifier_assumed: bool,
}

/// The owners whose matching attributes state each (source, key) pair.
#[derive(Default)]
pub(super) struct MatchedOwners(HashMap<(u32, u32), HashMap<i64, Matched>>);

impl MatchedOwners {
    pub(super) fn add(
        &mut self,
        (source, key, owner, qualifier): (u32, u32, i64, i64),
        usual_qualifier: i64,
    ) {
        let matched = self
            .0
            .entry((source, key))
            .or_default()
            .entry(owner)
            .or_default();
        matched.attributes += 1;
        matched.qualifier_assumed |= qualifier != usual_qualifier;
    }

    pub(super) fn get(&self, source: u32, key: u32) -> Option<&HashMap<i64, Matched>> {
        self.0.get(&(source, key))
    }
}

/// A matching attribute with its qualifier. The qualifier is not read for
/// matching: an edge join reads the matching attributes of edge owners and
/// ignores owners of another kind, and a face join reads those of face owners
/// whatever the value and refuses an owner of another kind. A join through a
/// value outside the owner kind's usual value is charged as an assumption.
pub(super) fn matched_qualified(record: &Record, schema: u32) -> Option<(u32, u32, i64, i64)> {
    let fields = values(record);
    let (owner, source, key, qualifier) = if class_chain_matched_schema(schema) {
        if legacy_family(record)? != "NMx_Matched_Entity" {
            return None;
        }
        let [Token::Ref(_), Token::Long(_), Token::Ref(_), Token::Ref(_), Token::Ref(owner), Token::Long(stored_schema), Token::Long(1), Token::Long(source), Token::Long(-1), Token::Long(key), Token::Long(qualifier)] =
            fields.as_slice()
        else {
            return None;
        };
        if *stored_schema != i64::from(schema) {
            return None;
        }
        (owner, source, key, qualifier)
    } else {
        if schema != 44 || !custom(record) {
            return None;
        }
        let [Token::Ref(_), Token::Long(_), Token::Ref(_), Token::Ref(_), Token::Ref(owner), Token::Str(family), Token::Long(1), Token::Long(44), Token::Long(1), Token::Long(source), Token::Long(-1), Token::Long(key), Token::Long(qualifier)] =
            fields.as_slice()
        else {
            return None;
        };
        if family != "INV_NMX_MATCHED_ATTRIB" {
            return None;
        }
        (owner, source, key, qualifier)
    };
    if *owner < 0 {
        return None;
    }
    Some((
        u32::try_from(*source).ok()?,
        u32::try_from(*key).ok()?,
        *owner,
        *qualifier,
    ))
}

/// Whether the `role` and `tail` of a name tag admit it, and whether it rests
/// on a sweep tail outside the verified form. `family` is admitted only when it
/// is the `plain` or the `sweep` tag name.
fn tag_admission(
    family: &str,
    plain: &str,
    sweep: &str,
    role: i64,
    tail: &[&Token],
) -> (bool, bool) {
    if family == plain {
        (tail.is_empty() && matches!(role, 2 | 10 | 18), false)
    } else if family == sweep {
        let verified = matches!(role, 10 | 18)
            && tail.len() == 7
            && tail.iter().all(|token| matches!(token, Token::Long(0)));
        (matches!(role, 10 | 18 | 4106), !verified)
    } else {
        (false, false)
    }
}

/// The generated name of a naming attribute, and whether the name rests on a
/// sweep tail outside the verified form: a role outside 10 and 18, or
/// trailing integers other than seven zeros.
fn generated(record: &Record, schema: u32) -> Option<(i64, EdgeName, bool)> {
    if legacy_schema(schema) && (schema != 41 || !custom(record)) {
        return legacy_generated(record, schema);
    }
    if !custom(record) {
        return None;
    }
    let fields = values(record);
    let [Token::Ref(_), Token::Long(_), Token::Ref(_), Token::Ref(_), Token::Ref(owner), Token::Str(family), Token::Long(1), Token::Long(44), Token::Long(1), Token::Long(generator), Token::Long(-1), Token::Long(associative_id), Token::Long(0), Token::Long(role), tail @ ..] =
        fields.as_slice()
    else {
        return None;
    };
    let (admitted, tail_assumed) = tag_admission(
        family,
        "INV_NMX_GEN_TAG",
        "INV_NMX_SWEEPGENERATED_TAG",
        *role,
        tail,
    );
    if *owner < 0 || *associative_id < 0 || !admitted {
        return None;
    }
    Some((
        *owner,
        EdgeName {
            generator: u32::try_from(*generator).ok()?,
            family: family.clone(),
            associative_id: *associative_id,
            role: *role,
        },
        tail_assumed,
    ))
}

/// A generated edge name of a schema-38, 40, 41, or 42 carrier. A name with one
/// source pair carries the same generator, associative identifier, and role
/// as the `ATTRIB_CUSTOM` name of a schema-44 carrier. The returned flag
/// states that the name rests on a sweep tail outside the verified form.
fn legacy_generated(record: &Record, schema: u32) -> Option<(i64, EdgeName, bool)> {
    let family = legacy_family(record)?;
    let fields = values(record);
    let [Token::Ref(_), Token::Long(_), Token::Ref(_), Token::Ref(_), Token::Ref(owner), Token::Long(stored_schema), Token::Long(1), Token::Long(generator), Token::Long(-1), Token::Long(associative_id), Token::Long(0), Token::Long(role), tail @ ..] =
        fields.as_slice()
    else {
        return None;
    };
    if *owner < 0 || *associative_id < 0 || *stored_schema != i64::from(schema) {
        return None;
    }
    let (admitted, tail_assumed) = tag_admission(
        family,
        "NMx_Generated_Brep_tag",
        "NMx_Sweep_Generated_Brep_tag",
        *role,
        tail,
    );
    if !admitted {
        return None;
    }
    Some((
        *owner,
        EdgeName {
            generator: u32::try_from(*generator).ok()?,
            family: family.to_owned(),
            associative_id: *associative_id,
            role: *role,
        },
        tail_assumed,
    ))
}

fn is_edge(record: &Record) -> bool {
    matches!(record.head(), "edge" | "tedge")
        || (history_section(&record.name)
            && matches!(record.tokens.first(), Some(Token::Ident(name)) if name == "edge"))
}

/// The generated-name join of one segment: the name of each selector, the
/// number of joined selectors whose matched owners include a matching
/// attribute whose qualifier is not zero, and the number whose name rests on
/// a sweep tail outside the verified form.
fn names(
    records: &[Record],
    selectors: &[Selector],
    schema: u32,
) -> (HashMap<u32, Option<EdgeName>>, usize, usize) {
    let edges: HashSet<_> = records
        .iter()
        .filter(|record| is_edge(record))
        .filter_map(|record| i64::try_from(record.index).ok())
        .collect();
    let mut matches: HashMap<(u32, u32), HashMap<i64, bool>> = HashMap::new();
    let mut generated_names: HashMap<i64, HashSet<EdgeName>> = HashMap::new();
    let mut tail_assumed_owners: HashSet<i64> = HashSet::new();
    for record in records {
        if let Some((source, key, owner, qualifier)) = matched_qualified(record, schema) {
            if edges.contains(&owner) {
                matches
                    .entry((source, key))
                    .or_default()
                    .entry(owner)
                    .and_modify(|assumed| *assumed |= qualifier != 0)
                    .or_insert(qualifier != 0);
            }
        }
        if let Some((owner, name, tail_assumed)) = generated(record, schema) {
            generated_names.entry(owner).or_default().insert(name);
            if tail_assumed {
                tail_assumed_owners.insert(owner);
            }
        }
    }
    let mut match_qualifier_assumed = 0usize;
    let mut sweep_tail_assumed = 0usize;
    let joined = unique_index(selectors.iter().filter_map(|selector| {
        let owners = matches.get(&(selector.source, selector.key))?;
        let mut candidates = HashSet::new();
        let mut qualifier_assumed = false;
        let mut tail_assumed = false;
        for (owner, assumed) in owners {
            let names = generated_names.get(owner)?;
            if names.len() != 1 {
                return None;
            }
            qualifier_assumed |= *assumed;
            tail_assumed |= tail_assumed_owners.contains(owner);
            candidates.extend(names.iter().cloned());
        }
        let mut candidates = candidates.into_iter();
        let name = candidates.next()?;
        if name.generator == selector.generator && candidates.next().is_none() {
            match_qualifier_assumed += usize::from(qualifier_assumed);
            sweep_tail_assumed += usize::from(tail_assumed);
            Some((selector.source, name))
        } else {
            None
        }
    }));
    (joined, match_qualifier_assumed, sweep_tail_assumed)
}

/// Whether `EdgeInventory` collects corner `generated_sources` for a carrier
/// schema in a document with a sheet-metal flange.
const fn corner_names_joined(schema: u32, has_flange: bool) -> bool {
    has_flange && matches!(schema, 38 | 40 | 41 | 42 | 43 | 44)
}

/// Whether the selector-to-name join runs for a carrier schema. A schema-44
/// carrier joins in every document; a schema-38, 40, 41, or 42 carrier joins in a
/// document with a sheet-metal flange.
const fn names_joined(schema: u32, has_flange: bool) -> bool {
    schema == 44 || (legacy_schema(schema) && has_flange)
}

/// Keeps the parse failure of one selector record.
fn refused(
    ctx: &DecodeContext<'_>,
    issues: &mut Vec<RecordIssue>,
    segment: &crate::rse::SegmentDescriptor<'_>,
    record: &crate::records::RseRecordFrame<'_>,
    error: CodecError,
) -> Result<(), CodecError> {
    RecordIssue::admit(
        ctx,
        issues,
        RecordIssueFamily::Feature {
            type_id: crate::record_identity::RecordTypeId::from_bytes(record.type_id),
        },
        segment.pair.token.key(),
        record.ordinal,
        "admit Inventor PmDc feature issue",
        error,
    )
}

pub(super) fn inventory(
    ctx: &DecodeContext<'_>,
    document: &RseInventory<'_>,
    issues: &mut Vec<RecordIssue>,
) -> Result<EdgeInventory, CodecError> {
    if ctx.container_only() || ctx.depth() < cadmpeg_core::decode::DecodeDepth::Design {
        return Ok(EdgeInventory::default());
    }
    let ActiveCarrierState::Selected(carrier) = &document.active_carrier else {
        return Ok(EdgeInventory {
            unavailable: Some(Unavailable::Carrier),
            ..EdgeInventory::default()
        });
    };
    if !historical::supported_schema(carrier.schema) {
        return Ok(EdgeInventory {
            unavailable: Some(Unavailable::Schema),
            ..EdgeInventory::default()
        });
    }
    let mut selectors = Vec::new();
    let mut stored_selectors = Vec::new();
    let mut face_selectors = Vec::new();
    let mut sample_geometry = false;
    let mut has_flange = false;
    let mut tokens = HashSet::new();
    for segment in &document.segments {
        if segment.kind != SegmentKind::PmDc {
            continue;
        }
        tokens.insert(segment.pair.token.key().as_str().to_owned());
        let Some(version) = segment.readable_version() else {
            continue;
        };
        let Some(table) = segment.record_table() else {
            continue;
        };
        let record_types = unique_index(
            table
                .records
                .iter()
                .map(|record| (record.ordinal, record.type_id)),
        );
        let mut selector_sources = HashMap::<u32, usize>::new();
        let mut record_sources = HashSet::<u32>::new();
        let stored_start = stored_selectors.len();
        let face_start = face_selectors.len();
        let body_sources = unique_index(
            table
                .records
                .iter()
                .filter(|record| record.type_id == super::face_selection::BODY_TYPE)
                .filter_map(|record| {
                    Some((
                        record.ordinal,
                        historical::source(record.payload, version).ok()?,
                    ))
                }),
        );
        let mut face_sources = HashMap::<u32, usize>::new();
        for record in &table.records {
            has_flange |= record.type_id == super::sheet_metal::flange::TYPE;
            sample_geometry |= record.type_id == super::sheet_metal::flange::TYPE
                && super::sheet_metal::style::prefix_len(version).is_some();
            if record.type_id == super::FEATURE_TYPE
                || super::PATTERN_FEATURE_TYPES.contains(&record.type_id)
            {
                if let Ok(source) = historical::source(record.payload, version) {
                    record_sources.insert(source);
                }
            }
            if matches!(
                record.type_id,
                super::face_selection::SELECTOR_TYPE | super::face_selection::DIRECT_SELECTOR_TYPE
            ) {
                if let Ok(source) = historical::source(record.payload, version) {
                    *face_sources.entry(source).or_default() += 1;
                }
                let parsed = if record.type_id == super::face_selection::DIRECT_SELECTOR_TYPE {
                    super::face_selection::parse_direct(ctx, record.payload, version)
                } else {
                    super::face_selection::parse(ctx, record.payload, version)
                };
                match parsed {
                    Ok(Some(face)) => {
                        if super::face_selection::links(
                            &face,
                            |ordinal| record_types.get(&ordinal).copied().flatten(),
                            |ordinal| body_sources.get(&ordinal).copied().flatten(),
                        ) {
                            face_selectors.push(face);
                        }
                    }
                    Ok(None) => {}
                    Err(error) => refused(ctx, issues, segment, record, error)?,
                }
                continue;
            }
            if record.type_id != SELECTOR_TYPE {
                continue;
            }
            if let Ok(source) = historical::source(record.payload, version) {
                *selector_sources.entry(source).or_default() += 1;
            }
            let stored = match historical::parse(ctx, record.payload, version) {
                Ok(stored) => stored,
                Err(error) => {
                    refused(ctx, issues, segment, record, error)?;
                    None
                }
            };
            if let Some(stored) = stored {
                if let ([generator], []) =
                    (stored.generators.as_slice(), stored.secondary.as_slice())
                {
                    selectors.push(Selector {
                        source: stored.source,
                        generator: *generator,
                        key: stored.key,
                    });
                }
                if historical::links(
                    &stored,
                    |ordinal| record_types.get(&ordinal).copied().flatten(),
                    |ordinal| body_sources.get(&ordinal).copied().flatten(),
                ) {
                    stored_selectors.push(stored);
                }
            }
        }
        let mut face_position = 0;
        face_selectors.retain(|face: &super::face_selection::FaceSelector| {
            let keep = face_position < face_start || face_sources.get(&face.source) == Some(&1);
            face_position += 1;
            keep
        });
        let mut position = 0;
        stored_selectors.retain(|selector| {
            let keep = position < stored_start
                || (selector_sources.get(&selector.source) == Some(&1)
                    && historical::secondary_names_known(selector, &record_sources));
            position += 1;
            keep
        });
    }
    let name_corners = corner_names_joined(carrier.schema, has_flange);
    if tokens.len() != 1
        || (stored_selectors.is_empty()
            && face_selectors.is_empty()
            && (selectors.is_empty() || !names_joined(carrier.schema, has_flange))
            && !name_corners)
    {
        return Ok(EdgeInventory {
            unavailable: Some(if tokens.len() == 1 {
                Unavailable::Selectors
            } else {
                Unavailable::Segments
            }),
            ..EdgeInventory::default()
        });
    }
    let (records, archive_complete) = match archive::records(ctx, carrier) {
        Ok(records) => records,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(_) => {
            return Ok(EdgeInventory {
                unavailable: Some(Unavailable::Archive),
                ..EdgeInventory::default()
            });
        }
    };
    let unavailable = (!archive_complete).then_some(Unavailable::ArchiveIncomplete);
    let Some(token) = tokens.into_iter().next() else {
        return Ok(EdgeInventory {
            unavailable: Some(Unavailable::Segments),
            ..EdgeInventory::default()
        });
    };
    let state_join = archive_complete.then(|| StateJoin {
        token: token.clone(),
        schema: carrier.schema,
    });
    let state_selectors = stored_selectors.clone();
    let historical: HashMap<_, _> = if archive_complete {
        let subtypes = SubtypeTable::from_records(&records);
        historical::selected(ctx, &records, &subtypes, &stored_selectors, carrier.schema)?
            .into_iter()
            .map(|(source, edge)| ((token.clone(), source), edge))
            .collect()
    } else {
        HashMap::new()
    };
    let historical_generators = stored_selectors
        .iter()
        .map(|selector| ((token.clone(), selector.source), selector))
        .filter(|(key, _)| historical.contains_key(key))
        .map(|(key, selector)| (key, selector.generators.clone()))
        .collect();
    let faces = if archive_complete {
        super::face_selection::selected(&records, &face_selectors, carrier.schema)
            .into_iter()
            .map(|(source, face)| ((token.clone(), source), face))
            .collect()
    } else {
        HashMap::new()
    };
    let (generated_sources, generated_sources_complete) = if name_corners {
        let (sources, complete) = generated_sources(&records, carrier.schema);
        (Some(sources), archive_complete && complete)
    } else {
        (None, false)
    };
    if selectors.is_empty() || !names_joined(carrier.schema, has_flange) {
        return Ok(EdgeInventory {
            generated_sources,
            generated_sources_complete,
            historical,
            historical_generators,
            selectors: state_selectors,
            state_join,
            unavailable,
            faces,
            ..EdgeInventory::default()
        });
    }
    let (names, match_qualifier_assumed, sweep_tail_assumed) =
        names(&records, &selectors, carrier.schema);
    let geometry = if sample_geometry {
        geometry::selected(&records, &selectors, &names, carrier.schema)
            .into_iter()
            .map(|(source, geometry)| ((token.clone(), source), geometry))
            .collect()
    } else {
        HashMap::new()
    };
    Ok(EdgeInventory {
        names: names
            .into_iter()
            .map(|(source, name)| ((token.clone(), source), name))
            .collect(),
        geometry,
        selectors: state_selectors,
        state_join,
        generated_sources,
        generated_sources_complete,
        historical,
        historical_generators,
        input_state: std::cell::RefCell::default(),
        unavailable,
        faces,
        match_qualifier_assumed,
        sweep_tail_assumed,
    })
}

/// `consumed` maps a bend or corner record that a projected contour flange
/// represents to that contour flange, which then produces its edges.
pub(super) fn generated_names(
    inventory: &super::FeatureInventory,
    history: &super::history::History,
    sketches: &crate::sketch::SketchInventory,
    consumed: &std::collections::BTreeMap<(String, u32), cadmpeg_ir::design::ids::FeatureId>,
) -> HashMap<(String, u32), Option<GeneratedEdge>> {
    let features = unique_index(inventory.features.iter().map(|feature| {
        (
            (
                feature.identity.segment_token.as_str(),
                feature.header.source_index,
            ),
            feature,
        )
    }));
    let labels = unique_index(inventory.labels.iter().filter_map(|label| {
        Some((
            (
                label.identity.segment_token.as_str(),
                label.header.owner.record_ordinal()?,
            ),
            label,
        ))
    }));
    let sketch_keys: HashSet<_> = sketches
        .sketches
        .iter()
        .map(|s| (s.identity.segment_token.as_str(), s.identity.record_ordinal))
        .collect();
    let plates = unique_index(inventory.labels.iter().filter_map(|label| {
        let [sketch, plate] = label.participants.references() else {
            return None;
        };
        let token = label.identity.segment_token.as_str();
        let sketch = sketch.record_ordinal()?;
        let plate = plate.record_ordinal()?;
        sketch_keys
            .contains(&(token, sketch))
            .then_some(((token, plate), sketch))
    }));
    let entities = unique_index(sketches.entities.iter().map(|entity| {
        (
            (
                entity.identity.segment_token.as_str(),
                entity.identity.record_ordinal,
            ),
            entity,
        )
    }));
    let links = unique_index(inventory.entity_style_links.iter().filter_map(|link| {
        let token = link.identity.segment_token.as_str();
        let entity = entities
            .get(&(token, link.header.owner.record_ordinal()?))?
            .as_ref()?;
        Some((
            (
                token,
                entity.sketch.record_ordinal()?,
                i64::from(link.associative_id),
                link.entity_type,
            ),
            *entity,
        ))
    }));
    let sketch_entity = |feature: &PmDcFeature, name: &EdgeName| {
        let token = feature.identity.segment_token.as_str();
        let key = (token, feature.identity.record_ordinal);
        let label = labels.get(&key)?.as_ref()?;
        let sketch = match super::FeatureFamily::from_class_id(label.class_id())? {
            super::FeatureFamily::Extrusion => {
                let [participant] = label.participants.references() else {
                    return None;
                };
                participant.record_ordinal()?
            }
            super::FeatureFamily::Plate => *plates.get(&key)?.as_ref()?,
            _ => return None,
        };
        if !sketch_keys.contains(&(token, sketch)) {
            return None;
        }
        let entity_type = if name.role == 18 { 1 } else { 2 };
        let entity = links
            .get(&(token, sketch, name.associative_id, entity_type))?
            .as_ref()?;
        if (name.role == 18)
            != matches!(
                entity.kind,
                crate::sketch::PmDcSketchEntityKind::Point { .. }
            )
        {
            return None;
        }
        crate::sketch::entity_id(entity)
    };
    inventory
        .edge_inputs
        .names
        .iter()
        .filter_map(|((token, source), name)| {
            let name = name.as_ref()?;
            let feature: &PmDcFeature =
                features.get(&(token.as_str(), name.generator))?.as_ref()?;
            history.placement(feature.identity.record_ordinal)?;
            let entity = sketch_entity(feature, name)?;
            let feature = match consumed.get(&(token.clone(), feature.identity.record_ordinal)) {
                Some(contour) => contour.clone(),
                None => super::history_feature_id(&feature.identity).ok()?,
            };
            let local_id = NonBlankString::new(format!(
                "inventor:nmx:{}:sketch-entity:{}:role:{}",
                name.family, entity, name.role
            ))?;
            Some((
                (token.clone(), *source),
                Some(GeneratedEdge { feature, local_id }),
            ))
        })
        .collect()
}

pub(super) fn resolve(collection: &PmDcFeatureProperty, index: &ProjectionIndex<'_>) -> EdgeRead {
    let fallback = || EdgeRead::Native(collection.id());
    let PmDcFeaturePropertyKind::References { items, .. } = &collection.kind else {
        return fallback();
    };
    let token = collection.identity.segment_token.as_str();
    let mut edges = Vec::new();
    for item in items.references() {
        let Some(property) = super::resolve_property(token, item.index(), index) else {
            return fallback();
        };
        let PmDcFeaturePropertyKind::EdgeItem {
            index_references,
            index_reference_value: -1,
            value: 0,
        } = &property.kind
        else {
            return fallback();
        };
        for source in index_references.values() {
            let Some(Some(edge)) = index.edge_names.get(&(token.to_owned(), *source)) else {
                return fallback();
            };
            if edges.contains(edge) {
                return fallback();
            }
            edges.push(edge.clone());
        }
    }
    if edges.is_empty() {
        return fallback();
    }
    EdgeRead::Generated {
        edges,
        native: collection.id(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ItemReason {
    Empty,
    Unresolved,
}

/// The items an edge collection lists. `None` when the record is not an edge
/// collection.
fn collection_items(kind: &PmDcFeaturePropertyKind) -> Option<&[crate::pmdc::PmDcReference]> {
    match kind {
        PmDcFeaturePropertyKind::References {
            family: super::PmDcFeatureReferenceFamily::EdgeCollection,
            items,
        } => Some(items.references()),
        _ => None,
    }
}

/// Whether an edge item stores an empty index-reference list. `None` when the
/// record is absent or is not an edge item.
fn is_empty_item(kind: Option<&PmDcFeaturePropertyKind>) -> Option<bool> {
    match kind? {
        PmDcFeaturePropertyKind::EdgeItem {
            index_references, ..
        } => Some(index_references.values().is_empty()),
        _ => None,
    }
}

pub(crate) fn check_items<'a>(
    collection: &PmDcFeatureProperty,
    property: &impl Fn(crate::pmdc::PmDcReference) -> Option<&'a PmDcFeatureProperty>,
) -> Result<(), ItemReason> {
    let items = collection_items(&collection.kind)
        .filter(|items| !items.is_empty())
        .ok_or(ItemReason::Unresolved)?;
    for reference in items {
        match is_empty_item(property(*reference).map(|p| &p.kind)) {
            None => return Err(ItemReason::Unresolved),
            Some(true) => return Err(ItemReason::Empty),
            Some(false) => {}
        }
    }
    Ok(())
}

/// Items of an edge collection, split by whether they store an index-reference list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ItemCounts {
    /// Items that store a nonempty index-reference list.
    pub(crate) listed: usize,
    /// Items that store an empty index-reference list.
    pub(crate) empty: usize,
}

/// Counts the items of an edge collection. `None` when the collection is not
/// an edge collection, lists no item, or lists a record that is not an edge item.
pub(crate) fn count_items<'a>(
    collection: &PmDcFeatureProperty,
    property: &impl Fn(crate::pmdc::PmDcReference) -> Option<&'a PmDcFeatureProperty>,
) -> Option<ItemCounts> {
    let items = collection_items(&collection.kind).filter(|items| !items.is_empty())?;
    let mut counts = ItemCounts {
        listed: 0,
        empty: 0,
    };
    for reference in items {
        if is_empty_item(property(*reference).map(|p| &p.kind))? {
            counts.empty += 1;
        } else {
            counts.listed += 1;
        }
    }
    Some(counts)
}

/// Whether an edge collection lists items and every item stores an empty
/// index-reference list.
pub(crate) fn all_items_empty<'a>(
    collection: &PmDcFeatureProperty,
    property: &impl Fn(crate::pmdc::PmDcReference) -> Option<&'a PmDcFeatureProperty>,
) -> bool {
    collection_items(&collection.kind).is_some_and(|items| {
        !items.is_empty()
            && items
                .iter()
                .all(|reference| is_empty_item(property(*reference).map(|p| &p.kind)) == Some(true))
    })
}

pub(crate) fn native_losses(
    inventory: &super::FeatureInventory,
    nodes: super::node::Nodes<'_>,
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let operations = nodes.operations;
    let mut losses = empty_item_losses(inventory, nodes);
    losses.extend(empty_set_losses(inventory, operations));
    losses.extend(historical::native_losses(operations));
    losses.extend(historical::pieces_losses(inventory, operations));
    losses.extend(historical::ambiguous_owner_losses(inventory, operations));
    losses.extend(historical::fitted_losses(inventory, operations));
    losses.extend(historical::qualifier_losses(inventory, operations));
    if inventory.edge_inputs.match_qualifier_assumed > 0 {
        losses.push(crate::loss::InventorLossCode::FeatureEdgeMatchQualifierAssumed.note(format!(
            "{} generated edge name join(s) read a matching attribute whose last integer is not zero; the join assumes that the qualifier does not change the matched edge.",
            inventory.edge_inputs.match_qualifier_assumed
        )));
    }
    if inventory.edge_inputs.sweep_tail_assumed > 0 {
        losses.push(crate::loss::InventorLossCode::FeatureEdgeSweepTailAssumed.note(format!(
            "{} generated edge name join(s) rest on a sweep generated name whose role or trailing integers differ from the verified form; the join assumes that they do not change the named edge.",
            inventory.edge_inputs.sweep_tail_assumed
        )));
    }
    losses
}

fn collection_has_empty_item<'a>(
    kind: &PmDcFeaturePropertyKind,
    property_at: &impl Fn(crate::pmdc::PmDcReference) -> Option<&'a PmDcFeaturePropertyKind>,
) -> bool {
    collection_items(kind).is_some_and(|items| {
        items
            .iter()
            .any(|reference| is_empty_item(property_at(*reference)) == Some(true))
    })
}

fn empty_item_losses(
    inventory: &super::FeatureInventory,
    nodes: super::node::Nodes<'_>,
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let native = unique_index(nodes.native().filter_map(|(node, family)| {
        let family = match family {
            "Fillet" => super::PmDcFeatureReferenceFamily::FilletEdgeSets,
            "Chamfer" => super::PmDcFeatureReferenceFamily::EdgeCollection,
            _ => return None,
        };
        Some((node.record.as_str(), family))
    }));
    if native.is_empty() {
        return Vec::new();
    }
    let labels = unique_index(inventory.labels.iter().map(|label| {
        (
            (
                label.identity.segment_token.as_str(),
                label.header.owner.record_ordinal(),
            ),
            label,
        )
    }));
    let properties = unique_index(inventory.properties.iter().map(|property| {
        (
            (
                property.identity.segment_token.as_str(),
                property.identity.record_ordinal,
            ),
            &property.kind,
        )
    }));
    let count = inventory
        .features
        .iter()
        .filter(|source| {
            let source_id = source.id();
            let Some(Some(expected_family)) = native.get(source_id.as_str()) else {
                return false;
            };
            // A corner round or corner chamfer reports its own operand loss.
            if labels
                .get(&(
                    source.identity.segment_token.as_str(),
                    Some(source.identity.record_ordinal),
                ))
                .is_some_and(|label| {
                    label.is_some_and(|label| {
                        matches!(
                            label.class_id(),
                            super::CORNER_ROUND_CLASS_ID | super::CORNER_CHAMFER_CLASS_ID
                        )
                    })
                })
            {
                return false;
            }
            let property_at = |reference: crate::pmdc::PmDcReference| {
                properties
                    .get(&(
                        source.identity.segment_token.as_str(),
                        reference.record_ordinal()?,
                    ))?
                    .as_ref()
                    .copied()
            };
            let Some(kind) = source
                .properties
                .references()
                .first()
                .and_then(|reference| property_at(*reference))
            else {
                return false;
            };
            if !matches!(kind, PmDcFeaturePropertyKind::References { family, .. }
                if family == expected_family)
            {
                return false;
            }
            if let PmDcFeaturePropertyKind::References {
                family: super::PmDcFeatureReferenceFamily::FilletEdgeSets,
                items,
            } = kind
            {
                return items.references().iter().any(|reference| {
                    let Some(PmDcFeaturePropertyKind::FilletEdgeSet { edges, .. }) =
                        property_at(*reference)
                    else {
                        return false;
                    };
                    property_at(*edges)
                        .is_some_and(|kind| collection_has_empty_item(kind, &property_at))
                });
            }
            collection_has_empty_item(kind, &property_at)
        })
        .count();
    if count == 0 {
        Vec::new()
    } else {
        vec![crate::loss::InventorLossCode::FeatureEdgeSelectionEmptyItemsNative.note(format!(
            "Retained {count} edge-treatment feature(s) with empty edge-item index-reference lists; their input-edge naming joins are unresolved."
        ))]
    }
}

/// Reports the projected fillets that omit an edge set with only empty items,
/// and the projected fillets that omit the empty items of an edge set that also
/// lists items.
fn empty_set_losses(
    inventory: &super::FeatureInventory,
    operations: &Operations,
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let projected: HashSet<&str> = operations
        .iter()
        .filter(|(_, operation)| matches!(operation, Operation::Fillet { .. }))
        .map(|(record, _)| record.as_str())
        .collect();
    if projected.is_empty() {
        return Vec::new();
    }
    let properties = unique_index(inventory.properties.iter().map(|property| {
        (
            (
                property.identity.segment_token.as_str(),
                property.identity.record_ordinal,
            ),
            property,
        )
    }));
    let projected_sources = || {
        inventory
            .features
            .iter()
            .filter(|source| projected.contains(source.id().as_str()))
    };
    let property_of = |source: &super::PmDcFeature| {
        let token = source.identity.segment_token.clone();
        let properties = &properties;
        move |reference: crate::pmdc::PmDcReference| {
            properties
                .get(&(token.as_str(), reference.record_ordinal()?))?
                .as_ref()
                .copied()
        }
    };
    let sets = projected_sources()
        .filter(|source| super::fillet::empty_sets(source, property_of(source)) > 0)
        .count();
    // The omission is real only for a set whose typed selection is the
    // resolved listed items; a native selection keeps every item.
    let items = projected_sources()
        .filter(|source| {
            let Some(Operation::Fillet { sets }) = operations.get(&source.id()) else {
                return false;
            };
            super::fillet::listed_set_forms(source, property_of(source))
                .into_iter()
                .zip(sets)
                .any(|(partial, set)| partial && !matches!(set.edges, EdgeRead::Native(_)))
        })
        .count();
    let mut losses = Vec::new();
    if sets > 0 {
        losses.push(crate::loss::InventorLossCode::FeatureFilletEmptyEdgeSetsOmitted.note(format!(
            "{sets} fillet feature(s) omit an edge set whose items all store empty index-reference lists; the set selects no edge."
        )));
    }
    if items > 0 {
        losses.push(crate::loss::InventorLossCode::FeatureFilletEmptyEdgeItemsOmitted.note(format!(
            "{items} fillet feature(s) omit edge items that store empty index-reference lists beside listed items of the same edge set; an empty item selects no edge."
        )));
    }
    losses
}

/// Keeps a generated edge operand only where every edge names an earlier
/// feature.
fn retain_producers(edges: &mut EdgeRead, ordinal: u64, producers: &HashMap<String, u64>) {
    let EdgeRead::Generated {
        edges: members,
        native,
    } = edges
    else {
        return;
    };
    let later = members.iter().any(|edge| {
        producers
            .get(edge.feature.as_str())
            .is_none_or(|producer| *producer >= ordinal)
    });
    if later {
        *edges = EdgeRead::Native(std::mem::take(native));
    }
}

/// Keeps the generated edges that earlier features produce, and names each on
/// the result of its producer.
pub(super) fn bind_generated(
    nodes: &[Node],
    operations: &mut Operations,
    results: &mut [FeatureResult],
) {
    let producers = nodes
        .iter()
        .map(|node| (node.id.as_str().to_owned(), node.ordinal))
        .collect::<HashMap<_, _>>();
    let mut positions = HashMap::new();
    for (position, result) in results.iter().enumerate() {
        positions
            .entry(result.output_of.clone())
            .or_insert(position);
    }
    for node in nodes {
        let Some(operation) = operations.get_mut(&node.record) else {
            continue;
        };
        for edges in operation.edges_mut() {
            retain_producers(edges, node.ordinal, &producers);
        }
        for edges in operation.edges() {
            let EdgeRead::Generated { edges, .. } = edges else {
                continue;
            };
            for edge in edges {
                let result = positions
                    .get(&edge.feature)
                    .and_then(|position| results.get_mut(*position));
                if let Some(result) = result {
                    if !result.edges.contains(&edge.local_id) {
                        result.edges.push(edge.local_id.clone());
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
