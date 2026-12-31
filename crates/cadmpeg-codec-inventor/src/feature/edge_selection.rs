// SPDX-License-Identifier: Apache-2.0
//! Persistent edge operands joined through NMX matching attributes.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::naming_attribute::{is_custom, leading_class, owner, NamingAttribute};
use super::node::Node;
use super::operation::operands::{EdgeRead, GeneratedEdge};
use super::operation::{Operation, Operations};
use super::result::FeatureResult;
use super::{PmDcFeature, PmDcFeatureProperty, PmDcFeaturePropertyKind, ProjectionIndex};
use crate::loss::InventorLossCode;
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
    pub(super) names: HashMap<(String, historical::EdgeKey), Option<EdgeName>>,
    pub(super) geometry: HashMap<(String, historical::EdgeKey), geometry::EdgeGeometry>,
    pub(super) fitted_geometry: HashSet<(String, historical::EdgeKey)>,
    pub(super) generated_sources: Option<HashMap<u32, SourceNames>>,
    pub(super) generated_sources_complete: bool,
    pub(super) historical: HashMap<(String, historical::EdgeKey), historical::SelectedEdge>,
    pub(super) input_state:
        std::cell::RefCell<HashMap<(String, historical::EdgeKey), historical::SelectedEdge>>,
    pub(super) selectors: Vec<historical::StoredSelector>,
    pub(super) state_join: Option<StateJoin>,
    pub(super) historical_generators: HashMap<(String, historical::EdgeKey), Vec<u32>>,
    pub(super) unavailable: Option<Unavailable>,
    pub(super) faces: HashMap<(String, u32), super::face_selection::SelectedFace>,
    pub(super) match_qualifier_assumed: usize,
    pub(super) sweep_tail_assumed: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct StateJoin {
    pub(super) token: String,
    pub(super) schema: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Unavailable {
    Carrier,
    Schema,
    Segments,
    Selectors,
    Archive,
    ArchiveIncomplete,
}

impl Unavailable {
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
        let Some((owner, _, generators)) = source_names(record, schema) else {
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
            let entry = sources.entry(source).or_default();
            if super::naming_attribute::record_head(owner) == "face" {
                match entry.face_revisions.checked_add(1) {
                    Some(next) => entry.face_revisions = next,
                    None => complete = false,
                }
            }
            if is_edge(owner) {
                match entry.edge_revisions.checked_add(1) {
                    Some(next) => entry.edge_revisions = next,
                    None => complete = false,
                }
            }
        }
    }
    complete &= duplicate_owners.iter().all(|owner| {
        named_owners.contains(owner)
            && usize::try_from(*owner)
                .ok()
                .and_then(|owner| records.get(owner))
                .is_some_and(|owner| {
                    matches!(
                        super::naming_attribute::record_head(owner),
                        "face" | "edge" | "tedge" | "vertex"
                    )
                })
    });
    (sources, complete)
}

fn duplicate_owner(record: &Record, fields: &[&Token], schema: u32) -> Option<i64> {
    if !is_custom(record) || schema != 44 {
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
    if is_custom(record) {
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

pub(super) const fn legacy_schema(schema: u32) -> bool {
    matches!(schema, 38 | 40 | 41 | 42)
}

pub(super) const SPLIT_NAME_FAMILIES: [&str; 3] = [
    "INV_NMX_SPLIT_VERTEX_TAG",
    "INV_NMX_SPLIT_EDGE_TAG",
    "INV_NMX_SPLIT_FACE_TAG",
];

pub(super) fn source_names(record: &Record, schema: u32) -> Option<(i64, &str, HashSet<u32>)> {
    let naming = NamingAttribute::of_record(record)?;
    if naming.custom {
        if !matches!(schema, 41 | 44)
            || (!matches!(
                naming.family,
                "INV_NMX_GEN_TAG"
                    | "INV_NMX_SWEEPGENERATED_TAG"
                    | "INV_NMX_BLEND_TAG"
                    | "INV_NMX_FLANGE_TAG"
                    | "INV_NMX_BEND_TAG"
                    | "INV_NMX_FEATURE_TAG"
            ) && !SPLIT_NAME_FAMILIES.contains(&naming.family))
        {
            return None;
        }
    } else {
        let tail_len = match naming.family {
            "NMx_Generated_Brep_tag" => 3,
            "NMx_Sweep_Generated_Brep_tag" => 10,
            "NMx_flange_tag" | "NMx_blend_tag" => 7,
            "NMx_bend_tag" => 8,
            "NMx_Hole_Brep_tag" => 2,
            _ => return None,
        };
        if !class_chain_matched_schema(schema)
            || naming.schema != i64::from(schema)
            || naming.tail()?.len() != tail_len
        {
            return None;
        }
    }
    Some((owner(record)?, naming.family, naming.sources()?))
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Selector {
    edge: historical::EdgeKey,
    generator: u32,
    key: u32,
}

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
                edge: stored.key()?,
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

/// Whether a carrier schema stores the matching attribute `NMx_Matched_Entity`
/// in the class-chain form. Schema 43 stores it in the form of schemas 38,
/// 40, and 42, with its own schema number as the stored schema.
pub(super) const fn class_chain_matched_schema(schema: u32) -> bool {
    legacy_schema(schema) || schema == 43
}

pub(super) fn records_by_index<R: AsRef<Record>>(records: &[R]) -> HashMap<i64, &Record> {
    cadmpeg_core::decode::unique_entries(records.iter().filter_map(|record| {
        let record = record.as_ref();
        Some((i64::try_from(record.index).ok()?, record))
    }))
}

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Matched {
    pub(super) attributes: usize,
    pub(super) qualifier_assumed: bool,
}

#[derive(Default)]
pub(super) struct MatchedOwners(HashMap<(u32, u32), HashMap<i64, Matched>>);

impl MatchedOwners {
    pub(super) fn of<R: AsRef<Record>>(
        records: &[R],
        schema: u32,
        usual_qualifier: i64,
        admit: impl Fn(i64) -> bool,
    ) -> Self {
        let mut owners = Self::default();
        for record in records {
            let Some((source, key, owner, qualifier)) = matched_qualified(record.as_ref(), schema)
            else {
                continue;
            };
            if !admit(owner) {
                continue;
            }
            let matched = owners
                .0
                .entry((source, key))
                .or_default()
                .entry(owner)
                .or_default();
            // Only tested for > 1 (repeated matching attribute on an owner).
            if matched.attributes < 2 {
                matched.attributes = match matched.attributes {
                    0 => 1,
                    _ => 2,
                };
            }
            matched.qualifier_assumed |= qualifier != usual_qualifier;
        }
        owners
    }

    pub(super) fn get(&self, source: u32, key: u32) -> Option<&HashMap<i64, Matched>> {
        self.0.get(&(source, key))
    }
}

pub(super) fn matched_qualified(record: &Record, schema: u32) -> Option<(u32, u32, i64, i64)> {
    let fields = values(record);
    let (owner, source, key, qualifier) = if class_chain_matched_schema(schema) {
        if leading_class(record)? != "NMx_Matched_Entity" {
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
        if schema != 44 || !is_custom(record) {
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

fn generated(record: &Record, schema: u32) -> Option<(i64, EdgeName, bool)> {
    let naming = NamingAttribute::of_record(record)?;
    let (plain, sweep) = if naming.custom {
        if legacy_schema(schema) && schema != 41 {
            return None;
        }
        ("INV_NMX_GEN_TAG", "INV_NMX_SWEEPGENERATED_TAG")
    } else {
        if !legacy_schema(schema) || naming.schema != i64::from(schema) {
            return None;
        }
        ("NMx_Generated_Brep_tag", "NMx_Sweep_Generated_Brep_tag")
    };
    if naming.family != plain && naming.family != sweep {
        return None;
    }
    let [(generator, -1)] = naming.pairs()?[..] else {
        return None;
    };
    let values = naming.tail()?;
    let [associative_id, 0, role, ref tail @ ..] = values[..] else {
        return None;
    };
    let tail_assumed = if naming.family == plain {
        if !tail.is_empty() || !matches!(role, 2 | 10 | 18) {
            return None;
        }
        false
    } else {
        if !matches!(role, 10 | 18 | 4106) {
            return None;
        }
        !matches!(role, 10 | 18) || tail != [0; 7]
    };
    let owner = owner(record)?;
    if owner < 0 || associative_id < 0 {
        return None;
    }
    Some((
        owner,
        EdgeName {
            generator: u32::try_from(generator).ok()?,
            family: naming.family.to_owned(),
            associative_id,
            role,
        },
        tail_assumed,
    ))
}

fn is_edge(record: &Record) -> bool {
    matches!(
        super::naming_attribute::record_head(record),
        "edge" | "tedge"
    )
}

pub(in crate::feature) struct InventoryLookup<'a> {
    pub(super) sources: HashMap<String, Option<&'a PmDcFeature>>,
    pub(super) properties: HashMap<String, Option<&'a PmDcFeatureProperty>>,
    pub(super) by_ordinal: HashMap<(&'a str, u32), Option<&'a PmDcFeatureProperty>>,
}

impl<'a> InventoryLookup<'a> {
    pub(in crate::feature) fn new(inventory: &'a super::FeatureInventory) -> Self {
        Self {
            sources: crate::record_identity::records_by_id(&inventory.features),
            properties: crate::record_identity::records_by_id(&inventory.properties),
            by_ordinal: crate::record_identity::record_index(&inventory.properties),
        }
    }
}

type EdgeNamesResult = (HashMap<historical::EdgeKey, Option<EdgeName>>, usize, usize);

fn names(
    records: &[Record],
    matches: &MatchedOwners,
    selectors: &[Selector],
    schema: u32,
) -> Result<EdgeNamesResult, CodecError> {
    let mut generated_names: HashMap<i64, HashSet<EdgeName>> = HashMap::new();
    let mut tail_assumed_owners: HashSet<i64> = HashSet::new();
    for record in records {
        if let Some((owner, name, tail_assumed)) = generated(record, schema) {
            generated_names.entry(owner).or_default().insert(name);
            if tail_assumed {
                tail_assumed_owners.insert(owner);
            }
        }
    }
    let mut match_qualifier_assumed = 0_usize;
    let mut sweep_tail_assumed = 0_usize;
    let mut joined: HashMap<historical::EdgeKey, Option<EdgeName>> = HashMap::new();
    for selector in selectors {
        let Some(owners) = matches.get(selector.edge.source, selector.key) else {
            continue;
        };
        let mut candidates = HashSet::new();
        let mut qualifier_assumed = false;
        let mut tail_assumed = false;
        let mut complete = true;
        for (owner, matched) in owners {
            let Some(names) = generated_names.get(owner) else {
                complete = false;
                break;
            };
            if names.len() != 1 {
                complete = false;
                break;
            }
            qualifier_assumed |= matched.qualifier_assumed;
            tail_assumed |= tail_assumed_owners.contains(owner);
            candidates.extend(names.iter().cloned());
        }
        if !complete {
            continue;
        }
        let mut candidates = candidates.into_iter();
        let Some(name) = candidates.next() else {
            continue;
        };
        if name.generator == selector.generator && candidates.next().is_none() {
            match_qualifier_assumed = match_qualifier_assumed
                .checked_add(usize::from(qualifier_assumed))
                .ok_or_else(|| {
                    CodecError::malformed("Inventor edge qualifier assumption count overflow")
                })?;
            sweep_tail_assumed = sweep_tail_assumed
                .checked_add(usize::from(tail_assumed))
                .ok_or_else(|| {
                    CodecError::malformed("Inventor edge sweep-tail assumption count overflow")
                })?;
            cadmpeg_core::decode::insert_unique(&mut joined, selector.edge, name);
        }
    }
    Ok((joined, match_qualifier_assumed, sweep_tail_assumed))
}

const fn corner_names_joined(schema: u32, has_flange: bool) -> bool {
    has_flange && matches!(schema, 38 | 40 | 41 | 42 | 43 | 44)
}

const fn names_joined(schema: u32, has_flange: bool) -> bool {
    schema == 44 || (legacy_schema(schema) && has_flange)
}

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
    let tokens = document
        .segments
        .iter()
        .filter(|segment| segment.kind == SegmentKind::PmDc)
        .map(|segment| segment.pair.token.key().as_str().to_owned())
        .collect::<HashSet<_>>();
    for (segment, version, table) in document.readable_tables(&[SegmentKind::PmDc]) {
        let targets = super::face_selection::SelectorTargets::of(table, version);
        let mut record_sources = HashSet::<u32>::new();
        let stored_start = stored_selectors.len();
        let face_start = face_selectors.len();
        let mut face_sources = HashMap::<u32, Option<()>>::new();
        for record in &table.records {
            has_flange |= record.type_id == super::sheet_metal::flange::TYPE;
            sample_geometry |= record.type_id == super::sheet_metal::flange::TYPE
                && super::sheet_metal::style::prefix_len(version).is_some();
            if record.type_id == super::FEATURE_TYPE
                || super::PATTERN_FEATURE_TYPES.contains(&record.type_id)
            {
                if let Ok(source) = crate::pmdc::state_source_index(record.payload, version) {
                    record_sources.insert(source);
                }
            } else if record.type_id == super::derived::COMPONENT_RECORD_TYPE {
                if let Some(source) =
                    super::derived::component_source_index(ctx, record.payload, version)?
                {
                    record_sources.insert(source);
                }
            }
            if matches!(
                record.type_id,
                super::face_selection::SELECTOR_TYPE | super::face_selection::DIRECT_SELECTOR_TYPE
            ) {
                if let Ok(source) = crate::pmdc::state_source_index(record.payload, version) {
                    cadmpeg_core::decode::insert_unique(&mut face_sources, source, ());
                }
                let parsed = if record.type_id == super::face_selection::DIRECT_SELECTOR_TYPE {
                    super::face_selection::parse_direct(ctx, record.payload, version)
                } else {
                    super::face_selection::parse(ctx, record.payload, version)
                };
                match parsed {
                    Ok(Some(face)) => {
                        if super::face_selection::selector_links(
                            [face.body(), face.item(), face.context()],
                            face.topology(),
                            crate::pmdc::class_offsets::FACE_ITEM_TYPE,
                            |ordinal| targets.type_at(ordinal),
                            |ordinal| targets.body_source_at(ordinal),
                        ) {
                            face_selectors.push(face);
                        }
                    }
                    Ok(None) => {}
                    Err(error) => refused(ctx, issues, segment, record, error)?,
                }
                continue;
            }
            if record.type_id != crate::sketch::projection::SELECTOR_TYPE {
                continue;
            }
            let stored = match historical::parse(ctx, record.payload, version) {
                Ok(stored) => stored,
                Err(error) => {
                    refused(ctx, issues, segment, record, error)?;
                    None
                }
            };
            if let Some(stored) = stored {
                if let ([generator], [], Some(edge)) = (
                    stored.generators.as_slice(),
                    stored.secondary.as_slice(),
                    stored.key(),
                ) {
                    selectors.push(Selector {
                        edge,
                        generator: *generator,
                        key: stored.key,
                    });
                }
                if super::face_selection::selector_links(
                    [stored.body, stored.item, stored.context],
                    stored.body_source,
                    crate::pmdc::class_offsets::EDGE_ITEM_TYPE,
                    |ordinal| targets.type_at(ordinal),
                    |ordinal| targets.body_source_at(ordinal),
                ) {
                    stored_selectors.push(stored);
                }
            }
        }
        let face_tail = face_selectors.split_off(face_start);
        face_selectors.extend(
            face_tail
                .into_iter()
                .filter(|face| face_sources.get(&face.source) == Some(&Some(()))),
        );
        let keys_once = cadmpeg_core::decode::unique_keys(
            stored_selectors[stored_start..]
                .iter()
                .map(historical::StoredSelector::key),
        );
        let stored_tail = stored_selectors.split_off(stored_start);
        stored_selectors.extend(stored_tail.into_iter().filter(|selector| {
            keys_once.contains(&selector.key())
                && historical::secondary_names_known(selector, &record_sources)
        }));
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
    let by_index = records_by_index(&records);
    let edge_matches = MatchedOwners::of(&records, carrier.schema, 0, |owner| {
        by_index.get(&owner).is_some_and(|record| is_edge(record))
    });
    let subtypes = ((archive_complete && !stored_selectors.is_empty()) || sample_geometry)
        .then(|| SubtypeTable::from_records(&records));
    let historical: HashMap<_, _> =
        match (archive_complete && !stored_selectors.is_empty(), &subtypes) {
            (true, Some(subtypes)) => historical::selected_with_index(
                ctx,
                &by_index,
                &edge_matches,
                subtypes,
                &stored_selectors,
            )?
            .into_iter()
            .map(|(key, edge)| ((token.clone(), key), edge))
            .collect(),
            _ => HashMap::new(),
        };
    let historical_generators = stored_selectors
        .iter()
        .filter_map(|selector| Some(((token.clone(), selector.key()?), selector)))
        .filter(|(key, _)| historical.contains_key(key))
        .map(|(key, selector)| (key, selector.generators.clone()))
        .collect();
    let faces = if archive_complete {
        super::face_selection::selected(&records, &by_index, &face_selectors, carrier.schema)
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
        names(&records, &edge_matches, &selectors, carrier.schema)?;
    let (mut geometry, mut fitted_geometry) = (HashMap::new(), HashSet::new());
    if let (true, Some(subtypes)) = (sample_geometry, &subtypes) {
        for (edge, (sample, fitted)) in
            geometry::selected(ctx, &by_index, &edge_matches, subtypes, &selectors, &names)?
        {
            let key = (token.clone(), edge);
            if fitted {
                fitted_geometry.insert(key.clone());
            }
            geometry.insert(key, sample);
        }
    }
    Ok(EdgeInventory {
        names: names
            .into_iter()
            .map(|(edge, name)| ((token.clone(), edge), name))
            .collect(),
        geometry,
        fitted_geometry,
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

pub(super) fn generated_names(
    inventory: &super::FeatureInventory,
    history: &super::history::History,
    sketches: &crate::sketch::SketchInventory,
    consumed: &std::collections::BTreeMap<(String, u32), cadmpeg_ir::design::ids::FeatureId>,
) -> HashMap<(String, historical::EdgeKey), Option<GeneratedEdge>> {
    let features = unique_index(inventory.features.iter().map(|feature| {
        (
            (
                feature.identity.segment_token.as_str(),
                feature.header.source_index,
            ),
            feature,
        )
    }));
    let labels = crate::label::labels_by_owner(&inventory.labels);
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
    let entities = crate::record_identity::record_index(&sketches.entities);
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
        .filter_map(|((token, edge), name)| {
            let name = name.as_ref()?;
            let feature: &PmDcFeature =
                features.get(&(token.as_str(), name.generator))?.as_ref()?;
            history.placement(feature.identity.record_ordinal)?;
            let entity = sketch_entity(feature, name)?;
            let feature = match consumed.get(&(token.clone(), feature.identity.record_ordinal)) {
                Some(contour) => contour.clone(),
                None => crate::record_identity::history_feature_id(&feature.identity).ok()?,
            };
            let local_id = NonBlankString::new(format!(
                "inventor:nmx:{}:sketch-entity:{}:role:{}",
                name.family, entity, name.role
            ))?;
            Some((
                (token.clone(), *edge),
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
            let key = historical::EdgeKey {
                item: property.identity.record_ordinal,
                source: *source,
            };
            let Some(Some(edge)) = index.edge_names.get(&(token.to_owned(), key)) else {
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

pub(super) fn collection_items(
    kind: &PmDcFeaturePropertyKind,
) -> Option<&[crate::pmdc::PmDcReference]> {
    match kind {
        PmDcFeaturePropertyKind::References {
            family: super::PmDcFeatureReferenceFamily::EdgeCollection,
            items,
        } => Some(items.references()),
        _ => None,
    }
}

fn is_empty_item(kind: Option<&PmDcFeaturePropertyKind>) -> Option<bool> {
    match kind? {
        PmDcFeaturePropertyKind::EdgeItem {
            index_references, ..
        } => Some(index_references.values().is_empty()),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ItemCounts {
    pub(crate) listed: usize,
    pub(crate) empty: usize,
}

pub(crate) fn item_counts_and_empty<'a>(
    collection: &PmDcFeatureProperty,
    property: &impl Fn(crate::pmdc::PmDcReference) -> Option<&'a PmDcFeatureProperty>,
) -> (Option<ItemCounts>, bool) {
    let Some(items) = collection_items(&collection.kind).filter(|items| !items.is_empty()) else {
        return (None, false);
    };
    let mut counts = ItemCounts {
        listed: 0,
        empty: 0,
    };
    let mut all_known = true;
    for reference in items {
        match is_empty_item(property(*reference).map(|p| &p.kind)) {
            Some(true) => match counts.empty.checked_add(1) {
                Some(next) => counts.empty = next,
                None => all_known = false,
            },
            Some(false) => match counts.listed.checked_add(1) {
                Some(next) => counts.listed = next,
                None => all_known = false,
            },
            None => all_known = false,
        }
    }
    let any_empty = counts.empty > 0;
    (all_known.then_some(counts), any_empty)
}

pub(crate) fn count_items<'a>(
    collection: &PmDcFeatureProperty,
    property: &impl Fn(crate::pmdc::PmDcReference) -> Option<&'a PmDcFeatureProperty>,
) -> Option<ItemCounts> {
    item_counts_and_empty(collection, property).0
}

pub(crate) fn collection_has_empty_item<'a>(
    kind: &PmDcFeaturePropertyKind,
    property: &impl Fn(crate::pmdc::PmDcReference) -> Option<&'a PmDcFeaturePropertyKind>,
) -> bool {
    collection_items(kind).is_some_and(|items| {
        items
            .iter()
            .any(|reference| is_empty_item(property(*reference)) == Some(true))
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
    losses.extend(historical::joined_losses(inventory, operations));
    losses.extend(InventorLossCode::FeatureEdgeMatchQualifierAssumed.counted(inventory.edge_inputs.match_qualifier_assumed, |count| format!("{count} generated edge name join(s) read a matching attribute whose last integer is not zero; the join assumes that the qualifier does not change the matched edge.")));
    losses.extend(InventorLossCode::FeatureEdgeSweepTailAssumed.counted(inventory.edge_inputs.sweep_tail_assumed, |count| format!("{count} generated edge name join(s) rest on a sweep generated name whose role or trailing integers differ from the verified form; the join assumes that they do not change the named edge.")));
    losses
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
    let labels = crate::label::labels_by_owner(&inventory.labels);
    let properties = crate::record_identity::record_index(&inventory.properties);
    let count = inventory
        .features
        .iter()
        .filter(|source| {
            let source_id = source.id();
            let Some(Some(expected_family)) = native.get(source_id.as_str()) else {
                return false;
            };
            if labels
                .get(&(
                    source.identity.segment_token.as_str(),
                    source.identity.record_ordinal,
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
            let property = |reference: crate::pmdc::PmDcReference| {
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
                .and_then(|reference| property(*reference))
                .map(|property| &property.kind)
            else {
                return false;
            };
            if !matches!(kind, PmDcFeaturePropertyKind::References { family, .. }
                if family == expected_family)
            {
                return false;
            }
            if matches!(
                kind,
                PmDcFeaturePropertyKind::References {
                    family: super::PmDcFeatureReferenceFamily::FilletEdgeSets,
                    ..
                }
            ) {
                return super::fillet::edge_set_summary(source, property).2;
            }
            collection_has_empty_item(kind, &|reference| property(reference).map(|p| &p.kind))
        })
        .count();
    if count == 0 {
        Vec::new()
    } else {
        vec![InventorLossCode::FeatureEdgeSelectionEmptyItemsNative.note(format!(
            "Retained {count} edge-treatment feature(s) with empty edge-item index-reference lists; their input-edge naming joins are unresolved."
        ))]
    }
}

fn empty_set_losses(
    inventory: &super::FeatureInventory,
    operations: &Operations,
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let projected: HashSet<&str> = operations
        .iter()
        .filter(|(_, operation)| {
            matches!(
                operation,
                Operation::Fillet { .. } | Operation::Chamfer { .. }
            )
        })
        .map(|(record, _)| record.as_str())
        .collect();
    if projected.is_empty() {
        return Vec::new();
    }
    let properties = crate::record_identity::record_index(&inventory.properties);
    let mut sets = Some(0_usize);
    let mut items = Some(0_usize);
    let mut chamfers = Some(0_usize);
    let bump = |count: &mut Option<usize>| {
        *count = count.and_then(|n| n.checked_add(1));
    };
    for source in inventory
        .features
        .iter()
        .filter(|source| projected.contains(source.id().as_str()))
    {
        let token = source.identity.segment_token.as_str();
        let property = |reference: crate::pmdc::PmDcReference| {
            properties
                .get(&(token, reference.record_ordinal()?))?
                .as_ref()
                .copied()
        };
        match operations.get(&source.id()) {
            Some(Operation::Fillet { sets: op_sets }) => {
                let (empty, listed, _) = super::fillet::edge_set_summary(source, property);
                if empty > 0 {
                    bump(&mut sets);
                }
                if listed
                    .into_iter()
                    .zip(op_sets)
                    .any(|(partial, set)| partial && !matches!(set.edges, EdgeRead::Native(_)))
                {
                    bump(&mut items);
                }
            }
            Some(Operation::Chamfer { edges, .. })
                if !matches!(edges, EdgeRead::Native(_))
                    && source
                        .properties
                        .references()
                        .first()
                        .and_then(|slot| count_items(property(*slot)?, &property))
                        .is_some_and(|counts| counts.empty > 0) =>
            {
                bump(&mut chamfers);
            }
            _ => {}
        }
    }
    let note = |code: InventorLossCode,
                count: Option<usize>,
                counted: fn(usize) -> String,
                overflow: &'static str| match count {
        Some(count) => code.counted(count, counted),
        None => Some(code.note(overflow)),
    };
    [
        note(
            InventorLossCode::FeatureFilletEmptyEdgeSetsOmitted,
            sets,
            |sets| {
                format!("{sets} fillet feature(s) omit an edge set whose items all store empty index-reference lists; the set selects no edge.")
            },
            "Fillet feature(s) (count overflows usize) omit an edge set whose items all store empty index-reference lists; the set selects no edge.",
        ),
        note(
            InventorLossCode::FeatureFilletEmptyEdgeItemsOmitted,
            items,
            |items| {
                format!("{items} fillet feature(s) omit edge items that store empty index-reference lists beside listed items of the same edge set; an empty item selects no edge.")
            },
            "Fillet feature(s) (count overflows usize) omit edge items that store empty index-reference lists beside listed items of the same edge set; an empty item selects no edge.",
        ),
        note(
            InventorLossCode::FeatureChamferEmptyEdgeItemsOmitted,
            chamfers,
            |chamfers| {
                format!("{chamfers} chamfer feature(s) omit edge items that store empty index-reference lists beside listed items of the same edge collection; the reader assumes that an empty item selects no edge.")
            },
            "Chamfer feature(s) (count overflows usize) omit edge items that store empty index-reference lists beside listed items of the same edge collection; the reader assumes that an empty item selects no edge.",
        ),
    ]
    .into_iter()
    .flatten()
    .collect()
}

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
