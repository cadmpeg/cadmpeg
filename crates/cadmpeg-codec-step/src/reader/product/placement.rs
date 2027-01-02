// SPDX-License-Identifier: Apache-2.0
//! The placement of each assembly usage.
//!
//! Every statement about a usage is collected with its source. `decide` then
//! gives the one answer, and `charge` takes every loss from it.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::unique_keys;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::{Transform, TransformError};
use cadmpeg_ir::unknown::part::Cause;

use super::{join_product_references, mapped_item_definition, mapped_item_transform, Usage};
use crate::loss::StepLossCode;
use crate::parse::{Exchange, RawRecord};
use crate::reader::geometry::GeometryData;
use crate::reader::representation::{self, RepresentationLinks};
use crate::reader::{named_parameter, RecordExt, ValueExt};

const RELATION: &str = "CONTEXT_DEPENDENT_SHAPE_REPRESENTATION";

/// Two placements each compose two written directions; with six decimals each
/// direction can be off by at most 0.87e-6, which gives about 3.5e-6.
const AXIS_ROUNDING: f64 = 4.0e-6;
/// Fixed limit in millimetres: `same_placement` decides whether two statements
/// count as one, so the limit does not grow with distance.
const TRANSLATION_ROUNDING: f64 = 1.0e-3;

fn same_placement(left: Transform, right: Transform) -> bool {
    left.agrees_with(right, TRANSLATION_ROUNDING, AXIS_ROUNDING)
}

fn all_agree(statements: &[Statement]) -> bool {
    let Some(first) = statements.first() else {
        return false;
    };
    statements[1..]
        .iter()
        .all(|other| same_placement(first.transform, other.transform))
}

/// What states a placement, strongest first: the table in
/// `docs/formats/step.md`, "Order of the placement statements".
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Rank {
    /// A relation between the representations of the two definitions, or a
    /// `MAPPED_ITEM` in the representation of the usage.
    Usage,
    /// A relation through a linked representation in the same context.
    Link,
    /// A relation through a linked representation in another context.
    LinkAcrossContexts,
    /// A `MAPPED_ITEM` in the representation of the assembly.
    AssemblyItem,
}

/// What a placement holds under, beyond the records that state it.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Assumption {
    AssemblyItem,
    EqualFrames,
    ItemOrder,
    EndOrder,
}

impl Assumption {
    const fn text(self) -> &'static str {
        match self {
            Self::AssemblyItem => "take their placement from a parent representation's MAPPED_ITEM that no STEP relationship associates with them",
            Self::EqualFrames => "take their placement from a representation in another context than the product's own, which an untransformed SHAPE_REPRESENTATION_RELATIONSHIP joins to it; the two coordinate systems are assumed to agree",
            Self::ItemOrder => "have a placement whose two transformation items are each listed by the representation at the other end of the relation; the items are assumed to follow the order of the two ends",
            Self::EndOrder => "relate a product definition to itself; the first end of the relation is assumed to be the component",
        }
    }
}

struct Statement {
    record: u64,
    transform: Transform,
    assumed: Vec<Assumption>,
}

#[derive(Default)]
struct Statements {
    by_rank: BTreeMap<Rank, Vec<Statement>>,
    /// Records that name the usage and state no placement that resolves.
    unread: Vec<u64>,
    /// Mapped items of the assembly place the component, which the assembly
    /// uses more than once.
    shared_items: bool,
}

impl Statements {
    fn add(&mut self, rank: Rank, statement: Statement) {
        self.by_rank.entry(rank).or_default().push(statement);
    }

    /// The strongest rank that states one placement places the usage. Equal
    /// statements of one link rank count as one when all agree with the first
    /// in record order; several statements of rank 1 leave it ambiguous, also
    /// when they agree.
    fn decide(mut self) -> UsagePlacement {
        if let Some(own) = self.by_rank.get(&Rank::Usage).filter(|own| own.len() > 1) {
            let mut records = own.iter().map(|own| own.record).collect::<Vec<_>>();
            records.sort_unstable();
            records.dedup();
            return UsagePlacement::Ambiguous(records);
        }
        let chosen_rank = self.by_rank.iter().find_map(|(&rank, statements)| {
            let single = match rank {
                Rank::Usage | Rank::AssemblyItem => statements.len() == 1,
                Rank::Link | Rank::LinkAcrossContexts => all_agree(statements),
            };
            single.then_some(rank)
        });
        let Some((rank, chosen)) = chosen_rank.and_then(|rank| {
            let first = self.by_rank.remove(&rank)?.into_iter().next()?;
            Some((rank, first))
        }) else {
            let of = |rank| self.by_rank.get(&rank).into_iter().flatten();
            return UsagePlacement::NotStated(NotStated {
                several_links: of(Rank::Link)
                    .chain(of(Rank::LinkAcrossContexts))
                    .map(|link| link.record)
                    .collect(),
                several_items: self.shared_items || of(Rank::AssemblyItem).next().is_some(),
                unread: self.unread,
            });
        };
        let Statement {
            record,
            transform,
            mut assumed,
        } = chosen;
        match rank {
            Rank::Usage | Rank::Link => {}
            Rank::LinkAcrossContexts => assumed.push(Assumption::EqualFrames),
            Rank::AssemblyItem => assumed.push(Assumption::AssemblyItem),
        }
        let mut contradicted_by = Vec::new();
        for (&other_rank, statements) in &self.by_rank {
            if (rank, other_rank) == (Rank::Usage, Rank::AssemblyItem) {
                continue;
            }
            if matches!(other_rank, Rank::Link | Rank::LinkAcrossContexts)
                && all_agree(statements)
                && statements
                    .first()
                    .is_some_and(|first| same_placement(transform, first.transform))
            {
                continue;
            }
            contradicted_by.extend(
                statements
                    .iter()
                    .filter(|other| !same_placement(transform, other.transform))
                    .map(|other| other.record),
            );
        }
        UsagePlacement::Placed(Placed {
            record,
            transform,
            assumed,
            contradicted_by,
            unread: self.unread,
        })
    }
}

/// The answer for one usage.
enum UsagePlacement {
    Placed(Placed),
    /// These records of the usage itself compete.
    Ambiguous(Vec<u64>),
    NotStated(NotStated),
}

struct Placed {
    record: u64,
    transform: Transform,
    assumed: Vec<Assumption>,
    contradicted_by: Vec<u64>,
    unread: Vec<u64>,
}

struct NotStated {
    several_links: Vec<u64>,
    several_items: bool,
    unread: Vec<u64>,
}

/// The placement of each usage of an exchange.
#[derive(Default)]
pub(in crate::reader) struct UsagePlacements {
    by_usage: BTreeMap<u64, UsagePlacement>,
    /// Placement records whose transformation is not one.
    invalid: BTreeMap<u64, (&'static str, TransformError)>,
    /// Unresolvable mapped items (not in `invalid`) of each representation
    /// named by a usage's `SHAPE_DEFINITION_REPRESENTATION`.
    unread_items: BTreeMap<u64, BTreeSet<u64>>,
    /// Maps each `SHAPE_DEFINITION_REPRESENTATION` that contributed to
    /// `unread_items` to its representation.
    unread_representation_by_sdr: BTreeMap<u64, u64>,
}

impl UsagePlacements {
    pub(in crate::reader) fn transform(&self, usage: u64) -> Option<Transform> {
        match self.by_usage.get(&usage)? {
            UsagePlacement::Placed(placed) => Some(placed.transform),
            UsagePlacement::Ambiguous(_) | UsagePlacement::NotStated(_) => None,
        }
    }

    pub(super) fn is_ambiguous(&self, usage: u64) -> bool {
        matches!(
            self.by_usage.get(&usage),
            Some(UsagePlacement::Ambiguous(_))
        )
    }

    /// The records that stay opaque: an ambiguous usage with the records that
    /// compete for it, and each `MAPPED_ITEM` whose transformation is not one.
    pub(super) fn opaque(&self) -> impl Iterator<Item = u64> + '_ {
        let ambiguous = self
            .by_usage
            .iter()
            .filter_map(|(&usage, placement)| match placement {
                UsagePlacement::Ambiguous(records) => Some((usage, records)),
                UsagePlacement::Placed(_) | UsagePlacement::NotStated(_) => None,
            })
            .flat_map(|(usage, records)| std::iter::once(usage).chain(records.iter().copied()));
        let items = self
            .invalid
            .iter()
            .filter(|(_, (kind, _))| *kind == "MAPPED_ITEM")
            .map(|(&item, _)| item);
        ambiguous.chain(items)
    }

    /// Reports every loss about a placement. `is_occurrence` tells whether the
    /// document has an occurrence of a usage.
    pub(super) fn charge(
        &self,
        exchange: &Exchange,
        is_occurrence: impl Fn(u64) -> bool,
        losses: &mut Vec<LossNote>,
    ) {
        for (record, (kind, error)) in &self.invalid {
            losses.push(StepLossCode::DecodeWarning.note(format!(
                "{kind} #{record} has an invalid placement: {error}"
            )));
        }
        let mut assumed = BTreeMap::<Assumption, Vec<u64>>::new();
        let mut charged_representations = BTreeSet::new();
        for (&usage, placement) in &self.by_usage {
            match placement {
                UsagePlacement::Placed(placed) => {
                    for &assumption in &placed.assumed {
                        assumed.entry(assumption).or_default().push(usage);
                    }
                    placed.charge(usage, exchange, losses);
                    charged_representations.extend(
                        placed
                            .unread
                            .iter()
                            .filter_map(|sdr| self.unread_representation_by_sdr.get(sdr).copied()),
                    );
                }
                UsagePlacement::Ambiguous(records) => {
                    give_up_ambiguous(usage, records, exchange);
                }
                UsagePlacement::NotStated(missing) => {
                    let occurrence = is_occurrence(usage);
                    missing.charge(usage, occurrence, exchange, losses);
                    if occurrence {
                        charged_representations.extend(
                            missing.unread.iter().filter_map(|sdr| {
                                self.unread_representation_by_sdr.get(sdr).copied()
                            }),
                        );
                    }
                }
            }
        }
        for representation in charged_representations {
            let items = &self.unread_items[&representation];
            losses.push(StepLossCode::DecodeWarning.note(format!(
                "shape representation #{representation} has mapped item(s) with no resolved placement: {}",
                join_product_references(items.iter().copied())
            )));
        }
        for (assumption, usages) in assumed {
            losses.push(StepLossCode::OccurrencePlacementInferred.note(format!(
                "{} NEXT_ASSEMBLY_USAGE_OCCURRENCE record(s) {}: {}",
                usages.len(),
                assumption.text(),
                join_product_references(usages.iter().copied())
            )));
        }
    }
}

fn split_unread(exchange: &Exchange, records: &[u64]) -> (Vec<u64>, Vec<u64>) {
    records.iter().copied().partition(|&id| {
        exchange
            .records()
            .get(id)
            .is_some_and(|record| record.partial("SHAPE_DEFINITION_REPRESENTATION").is_some())
    })
}

impl Placed {
    fn charge(&self, usage: u64, exchange: &Exchange, losses: &mut Vec<LossNote>) {
        let record = self.record;
        if !self.contradicted_by.is_empty() {
            losses.push(StepLossCode::OccurrencePlacementContradicted.note(format!(
                "NAUO #{usage} has the placement of #{record}; another placement is stated by {}",
                join_product_references(self.contradicted_by.iter().copied())
            )));
        }
        if !self.unread.is_empty() {
            let (item_records, relations) = split_unread(exchange, &self.unread);
            let mut parts = Vec::new();
            if !relations.is_empty() {
                parts.push(format!(
                    "no placement resolves for {}, which also name(s) the usage",
                    join_product_references(relations)
                ));
            }
            if !item_records.is_empty() {
                parts.push(format!(
                    "no placement resolves from the mapped items of {}",
                    join_product_references(item_records)
                ));
            }
            losses.push(StepLossCode::OccurrencePlacementUnread.note(format!(
                "NAUO #{usage} has the placement of #{record}; {}",
                parts.join("; ")
            )));
        }
    }
}

impl NotStated {
    fn charge(
        &self,
        usage: u64,
        is_occurrence: bool,
        exchange: &Exchange,
        losses: &mut Vec<LossNote>,
    ) {
        if self.several_items {
            losses.push(StepLossCode::DecodeWarning.note(format!(
                "NAUO #{usage} has an ambiguous mapped-item placement"
            )));
        }
        if !is_occurrence {
            return;
        }
        let reason = |text: &str, records: &[u64]| {
            if records.is_empty() {
                String::new()
            } else {
                let records = join_product_references(records.iter().copied());
                format!("; {text} {records}")
            }
        };
        let (item_records, relations) = split_unread(exchange, &self.unread);
        losses.push(StepLossCode::NauoPlacementUnresolved.note(format!(
            "NAUO #{usage} has no resolved occurrence transform{}{}{}",
            reason(
                "several relations reach its products through linked representations:",
                &self.several_links
            ),
            reason("no placement resolves for", &relations),
            reason(
                "no placement resolves from the mapped items of",
                &item_records
            ),
        )));
    }
}

fn give_up_ambiguous(usage: u64, records: &[u64], exchange: &Exchange) {
    let relations = records
        .iter()
        .filter(|&&id| {
            exchange
                .records()
                .get(id)
                .is_some_and(|record| record.partial(RELATION).is_some())
        })
        .count();
    let compete = if relations == records.len() {
        "multiple resolved CONTEXT_DEPENDENT_SHAPE_REPRESENTATION placements"
    } else if relations == 0 {
        "multiple resolved occurrence-owned mapped placements"
    } else {
        "resolved context-dependent and occurrence-owned mapped placements"
    };
    let records = join_product_references(records.iter().copied());
    exchange.lost().give_up(
        usage,
        Cause::Undecoded,
        format!("NAUO #{usage} has {compete} ({records}); no neutral occurrence was admitted and the source placement relations remain opaque"),
    );
}

/// The definitions, usages and representations of an exchange.
#[derive(Clone, Copy)]
pub(super) struct ProductRecords<'a> {
    pub(super) exchange: &'a Exchange,
    pub(super) geometry: &'a GeometryData,
    /// The definition or the usage of each `PRODUCT_DEFINITION_SHAPE`.
    pub(super) pds: &'a BTreeMap<u64, u64>,
    pub(super) definition_representations: &'a BTreeMap<u64, BTreeSet<u64>>,
    pub(super) usages: &'a BTreeMap<u64, Usage>,
}

pub(super) fn usage_placements(records: ProductRecords<'_>) -> UsagePlacements {
    let mut definitions_by_representation = BTreeMap::<u64, BTreeSet<u64>>::new();
    for (&definition, representations) in records.definition_representations {
        for &representation in representations {
            let definitions = definitions_by_representation
                .entry(representation)
                .or_default();
            definitions.insert(definition);
        }
    }
    let mut statements = records
        .usages
        .keys()
        .map(|&usage| (usage, Statements::default()))
        .collect::<BTreeMap<_, _>>();
    let mut invalid = BTreeMap::new();
    collect_relations(
        records,
        &definitions_by_representation,
        &mut statements,
        &mut invalid,
    );
    let mut items = MappedItems {
        records,
        by_representation: BTreeMap::new(),
        invalid,
    };
    let mut unread_items = BTreeMap::new();
    let mut unread_representation_by_sdr = BTreeMap::new();
    collect_usage_items(
        &mut items,
        &mut statements,
        &mut unread_items,
        &mut unread_representation_by_sdr,
    );
    collect_assembly_items(&mut items, &definitions_by_representation, &mut statements);
    UsagePlacements {
        by_usage: statements
            .into_iter()
            .map(|(usage, statements)| (usage, statements.decide()))
            .collect(),
        invalid: items.invalid,
        unread_items,
        unread_representation_by_sdr,
    }
}

fn related_usage(record: &RawRecord, records: ProductRecords<'_>) -> Option<u64> {
    let shape = named_parameter(record, RELATION, 1)?.reference()?;
    let usage = *records.pds.get(&shape)?;
    records.usages.contains_key(&usage).then_some(usage)
}

fn collect_relations(
    records: ProductRecords<'_>,
    definitions_by_representation: &BTreeMap<u64, BTreeSet<u64>>,
    statements: &mut BTreeMap<u64, Statements>,
    invalid: &mut BTreeMap<u64, (&'static str, TransformError)>,
) {
    let named = records
        .exchange
        .entities(RELATION)
        .filter_map(|(id, record)| Some((id, related_usage(record, records)?, record)))
        .collect::<Vec<_>>();
    let relationships = named
        .iter()
        .filter_map(|(_, _, record)| named_parameter(record, RELATION, 0)?.reference())
        .collect();
    let mut relations = Relations {
        records,
        links: RepresentationLinks::new(
            records.exchange,
            definitions_by_representation,
            &relationships,
        ),
        items: BTreeMap::new(),
    };
    for (id, usage, record) in named {
        let read = relations
            .read(id, record, &records.usages[&usage])
            .unwrap_or_else(|error| {
                invalid.insert(id, (RELATION, error));
                None
            });
        let statements = statements.entry(usage).or_default();
        match read {
            Some((rank, statement)) => statements.add(rank, statement),
            None => statements.unread.push(id),
        }
    }
}

/// The relations that name usages, read against the product definitions.
struct Relations<'a> {
    records: ProductRecords<'a>,
    links: RepresentationLinks,
    items: BTreeMap<u64, BTreeSet<u64>>,
}

impl Relations<'_> {
    /// The placement that a relation states for `usage`, or nothing if its ends
    /// do not reach the two definitions or it has no transformation.
    fn read(
        &mut self,
        id: u64,
        record: &RawRecord,
        usage: &Usage,
    ) -> Result<Option<(Rank, Statement)>, TransformError> {
        let Some(ends) = self.ends(record, usage) else {
            return Ok(None);
        };
        let Some(transform) = self.transform(&ends)? else {
            return Ok(None);
        };
        let mut assumed = Vec::new();
        if transform
            .try_inverse_affine()
            .map_or(true, |reversed| !same_placement(transform, reversed))
        {
            if self.items_are_crossed(&ends) {
                assumed.push(Assumption::ItemOrder);
            }
            if usage.parent_definition == usage.child_definition {
                assumed.push(Assumption::EndOrder);
            }
        }
        Ok(Some((
            ends.rank,
            Statement {
                record: id,
                transform,
                assumed,
            },
        )))
    }

    fn ends(&self, record: &RawRecord, usage: &Usage) -> Option<RelationEnds> {
        let representations = self.records.definition_representations;
        let child = representations.get(&usage.child_definition)?;
        let parent = representations.get(&usage.parent_definition)?;
        let relation = self
            .records
            .exchange
            .records()
            .get(named_parameter(record, RELATION, 0)?.reference()?)?;
        let ends = representation::relationship_endpoints(relation)?;
        let operator = relation
            .partial("REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION")?
            .parameters
            .first()?
            .reference()?;
        let first = self.links.stands_for(ends.0);
        let second = self.links.stands_for(ends.1);
        let rank = if (first.representation, second.representation) == ends {
            Rank::Usage
        } else if self.links.connect(ends.0, ends.1) {
            return None;
        } else if first.same_context && second.same_context {
            Rank::Link
        } else {
            Rank::LinkAcrossContexts
        };
        let child_first =
            child.contains(&first.representation) && parent.contains(&second.representation);
        let parent_first =
            parent.contains(&first.representation) && child.contains(&second.representation);
        // Both orders fit a usage of a definition by itself.
        let child_first = match (child_first, parent_first) {
            (true, true) if usage.parent_definition == usage.child_definition => true,
            (true, true) | (false, false) => return None,
            (child_first, _) => child_first,
        };
        Some(RelationEnds {
            rank,
            ends,
            child_first,
            operator,
        })
    }

    fn transform(&self, ends: &RelationEnds) -> Result<Option<Transform>, TransformError> {
        let geometry = self.records.geometry;
        if let Some((first, second)) = self.transformation_items(ends) {
            return if ends.child_first {
                mapped_item_transform(first, second, geometry)
            } else {
                mapped_item_transform(second, first, geometry)
            };
        }
        let is_operator = self
            .records
            .exchange
            .records()
            .get(ends.operator)
            .is_some_and(|record| {
                record
                    .partial("CARTESIAN_TRANSFORMATION_OPERATOR_3D")
                    .is_some()
            });
        let Some(&operator) = geometry
            .transformation_operators
            .get(&ends.operator)
            .filter(|_| is_operator)
        else {
            return Ok(None);
        };
        if ends.child_first {
            Ok(Some(operator))
        } else {
            operator.try_inverse_affine().map(Some)
        }
    }

    fn transformation_items(&self, ends: &RelationEnds) -> Option<(u64, u64)> {
        let record = self.records.exchange.records().get(ends.operator)?;
        let item = |index| {
            named_parameter(record, "ITEM_DEFINED_TRANSFORMATION", index)
                .and_then(ValueExt::reference)
        };
        Some((item(2)?, item(3)?))
    }

    /// Whether `rep_2` alone lists `transform_item_1` and `rep_1` alone lists
    /// `transform_item_2`. ISO 10303-43
    /// `representation_relationship_with_transformation` WR2 requires the
    /// opposite.
    fn items_are_crossed(&mut self, ends: &RelationEnds) -> bool {
        let Some((first, second)) = self.transformation_items(ends) else {
            return false;
        };
        let (rep_1, rep_2) = ends.ends;
        self.lists(rep_1, second)
            && self.lists(rep_2, first)
            && !self.lists(rep_1, first)
            && !self.lists(rep_2, second)
    }

    fn lists(&mut self, representation: u64, item: u64) -> bool {
        self.items
            .entry(representation)
            .or_insert_with(|| {
                self.records
                    .exchange
                    .records()
                    .get(representation)
                    .and_then(representation::items)
                    .into_iter()
                    .flatten()
                    .collect()
            })
            .contains(&item)
    }
}

/// The two ends of a relation that reaches both definitions of its usage.
struct RelationEnds {
    rank: Rank,
    ends: (u64, u64),
    /// `rep_1` is the component and `rep_2` the assembly.
    child_first: bool,
    operator: u64,
}

/// What the `MAPPED_ITEM`s of one representation state for a representation
/// that they map.
#[derive(Default)]
struct Mapped {
    /// The first placement.
    first: Option<(u64, Transform)>,
    /// The first placement that differs from `first` under `same_placement`.
    different: Option<Box<(u64, Transform)>>,
    /// Whether the representation holds more than one placement.
    several: bool,
    unread: Option<u64>,
}

impl Mapped {
    fn push(&mut self, item: u64, transform: Transform) {
        let Some((_, first)) = self.first else {
            self.first = Some((item, transform));
            return;
        };
        self.several = true;
        if self.different.is_none() && !same_placement(first, transform) {
            self.different = Some(Box::new((item, transform)));
        }
    }
}

/// The mapped items of each representation, each representation read once.
struct MappedItems<'a> {
    records: ProductRecords<'a>,
    by_representation: BTreeMap<u64, BTreeMap<u64, Mapped>>,
    invalid: BTreeMap<u64, (&'static str, TransformError)>,
}

impl MappedItems<'_> {
    fn all_in(&mut self, representation: u64) -> &BTreeMap<u64, Mapped> {
        if !self.by_representation.contains_key(&representation) {
            let mapped = self.read(representation);
            self.by_representation.insert(representation, mapped);
        }
        &self.by_representation[&representation]
    }

    /// Visits what the items of `representation` state for the representations
    /// `of` that they map until `visit` returns `false`.
    fn for_each_in(
        &mut self,
        representation: u64,
        of: &BTreeSet<u64>,
        mut visit: impl FnMut(&Mapped) -> bool,
    ) {
        let mapped = self.all_in(representation);
        // The smaller side bounds the work where many usages share the larger.
        if mapped.len() <= of.len() {
            for (id, entry) in mapped {
                if of.contains(id) && !visit(entry) {
                    break;
                }
            }
        } else {
            for id in of {
                if let Some(entry) = mapped.get(id) {
                    if !visit(entry) {
                        break;
                    }
                }
            }
        }
    }

    fn read(&mut self, representation: u64) -> BTreeMap<u64, Mapped> {
        let mut result = BTreeMap::<u64, Mapped>::new();
        let exchange = self.records.exchange;
        let items = exchange
            .records()
            .get(representation)
            .and_then(representation::items);
        for id in items.into_iter().flatten() {
            let Some((mapped_representation, origin, target)) = exchange
                .records()
                .get(id)
                .filter(|item| item.partial("MAPPED_ITEM").is_some())
                .and_then(|item| mapped_item_definition(item, exchange))
            else {
                continue;
            };
            let transform = mapped_item_transform(origin, target, self.records.geometry)
                .unwrap_or_else(|error| {
                    self.invalid.insert(id, ("MAPPED_ITEM", error));
                    None
                });
            let mapped = result.entry(mapped_representation).or_default();
            let Some(transform) = transform else {
                mapped.unread.get_or_insert(id);
                continue;
            };
            mapped.push(id, transform);
        }
        result
    }
}

fn collect_usage_items(
    items: &mut MappedItems<'_>,
    statements: &mut BTreeMap<u64, Statements>,
    unread_items: &mut BTreeMap<u64, BTreeSet<u64>>,
    unread_representation_by_sdr: &mut BTreeMap<u64, u64>,
) {
    let records = items.records;
    for (id, record) in records.exchange.entities("SHAPE_DEFINITION_REPRESENTATION") {
        let parameter = |index| {
            named_parameter(record, "SHAPE_DEFINITION_REPRESENTATION", index)
                .and_then(ValueExt::reference)
        };
        let (Some(shape), Some(representation)) = (parameter(0), parameter(1)) else {
            continue;
        };
        let Some((usage_id, usage)) = records
            .pds
            .get(&shape)
            .and_then(|usage| records.usages.get_key_value(usage))
        else {
            continue;
        };
        let Some(child) = records
            .definition_representations
            .get(&usage.child_definition)
        else {
            continue;
        };
        let statements = statements.entry(*usage_id).or_default();
        // Two statements from one record suffice to mark rank 1 ambiguous and
        // still name every competing record. Unreadable items are kept once per
        // representation and each record appears at most once per usage.
        let mut first_added = false;
        let mut ambiguous = false;
        let mut saw_unread = false;
        let mut rep_unread = Vec::new();
        items.for_each_in(representation, child, |mapped| {
            for (_, transform) in mapped
                .first
                .into_iter()
                .chain(mapped.several.then_some(mapped.first).flatten())
            {
                statements.add(
                    Rank::Usage,
                    Statement {
                        record: id,
                        transform,
                        assumed: Vec::new(),
                    },
                );
                if first_added {
                    ambiguous = true;
                    return false;
                }
                first_added = true;
            }
            if let Some(item) = mapped.unread {
                saw_unread = true;
                rep_unread.push(item);
            }
            true
        });
        if !ambiguous && saw_unread {
            statements.unread.push(id);
            let mut has_new_unread = false;
            for item in rep_unread {
                if !items.invalid.contains_key(&item) {
                    unread_items.entry(representation).or_default().insert(item);
                    has_new_unread = true;
                }
            }
            if has_new_unread {
                unread_representation_by_sdr.insert(id, representation);
            }
        }
    }
}

fn push_distinct(distinct: &mut Vec<(u64, Transform)>, item: u64, transform: Transform) {
    if distinct.len() < 2
        && distinct
            .iter()
            .all(|(_, other)| !same_placement(*other, transform))
    {
        distinct.push((item, transform));
    }
}

/// A mapped item of an assembly names no usage. It identifies the component by
/// the mapped representation, where that has one definition, and the usage where
/// the assembly uses the component once.
fn collect_assembly_items(
    items: &mut MappedItems<'_>,
    definitions_by_representation: &BTreeMap<u64, BTreeSet<u64>>,
    statements: &mut BTreeMap<u64, Statements>,
) {
    let records = items.records;
    let pair = |usage: &Usage| (usage.parent_definition, usage.child_definition);
    let single_usages = unique_keys(records.usages.values().map(pair));
    let mut by_parent = BTreeMap::<u64, BTreeMap<u64, Vec<(u64, Transform)>>>::new();
    for (usage_id, usage) in records.usages {
        let Some(parent) = records
            .definition_representations
            .get(&usage.parent_definition)
        else {
            continue;
        };
        let by_child = by_parent.entry(usage.parent_definition).or_insert_with(|| {
            let mut by_child = BTreeMap::<u64, Vec<(u64, Transform)>>::new();
            for &representation in parent {
                for (mapped_representation, mapped) in items.all_in(representation) {
                    let Some(definitions) =
                        definitions_by_representation.get(mapped_representation)
                    else {
                        continue;
                    };
                    if definitions.len() != 1 {
                        continue;
                    }
                    let Some(&child) = definitions.first() else {
                        continue;
                    };
                    let distinct = by_child.entry(child).or_default();
                    for (item, transform) in mapped
                        .first
                        .into_iter()
                        .chain(mapped.different.as_deref().copied())
                    {
                        push_distinct(distinct, item, transform);
                    }
                }
            }
            by_child
        });
        let Some(placed) = by_child.get(&usage.child_definition) else {
            continue;
        };
        let statements = statements.entry(*usage_id).or_default();
        if single_usages.contains(&pair(usage)) {
            for &(record, transform) in placed {
                statements.add(
                    Rank::AssemblyItem,
                    Statement {
                        record,
                        transform,
                        assumed: Vec::new(),
                    },
                );
            }
        } else {
            statements.shared_items = !placed.is_empty();
        }
    }
}

#[cfg(test)]
mod tests;
