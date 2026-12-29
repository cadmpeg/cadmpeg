// SPDX-License-Identifier: Apache-2.0
//! The layup of composite parts: the products and definitions that state it,
//! and the records that only it uses.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;

use super::product::{
    LAMINATE_TABLE_TYPES, PRODUCT_DEFINITION_FORMATION_TYPES, PRODUCT_DEFINITION_TYPES,
};
use super::{representation, string_text, RecordExt, ValueExt};
use crate::loss::StepLossCode;
use crate::parse::{Exchange, PartialRecord, RawRecord};

const ZONE_TYPES: [&str; 4] = [
    "ZONE_STRUCTURAL_MAKEUP",
    "THICKNESS_LAMINATE_TABLE",
    "PERCENTAGE_LAMINATE_TABLE",
    "SMEARED_MATERIAL_DEFINITION",
];
const SEQUENCE_TYPES: [&str; 2] = [
    "PLY_LAMINATE_SEQUENCE_DEFINITION",
    "COMPOSITE_ASSEMBLY_SEQUENCE_DEFINITION",
];
const PERCENTAGE_PLY: &str = "PERCENTAGE_PLY_DEFINITION";
const PLY: &str = "ply";
const CORE_AND_FILAMENT: [&str; 2] = ["processed_core", "filament_laminate"];
/// A composite part has one of these categories too, so only its use in a
/// layup makes such a product a constituent.
const LAMINATES: [&str; 2] = ["ply_laminate", "composite_assembly"];
const OCCURRENCE: &str = "NEXT_ASSEMBLY_USAGE_OCCURRENCE";
const MADE_FROM: &str = "MAKE_FROM_USAGE_OPTION";
const DEFINITION_REPRESENTATIONS: [&str; 4] = [
    "SHAPE_DEFINITION_REPRESENTATION",
    "PROPERTY_DEFINITION_REPRESENTATION",
    "MATERIAL_PROPERTY_REPRESENTATION",
    "FEA_MATERIAL_PROPERTY_REPRESENTATION",
];

pub(super) struct Composites {
    pub(super) withheld: BTreeSet<u64>,
    pub(super) loss: LossNote,
}

pub(super) fn find(
    exchange: &Exchange,
    ctx: &DecodeContext<'_>,
) -> Result<Option<Composites>, CodecError> {
    let categories = Categories::read(exchange);
    if categories.plies.is_empty()
        && categories.cores.is_empty()
        && !exchange.has_entity_matching(|name| layup_role(name).is_some())
    {
        return Ok(None);
    }
    let structure = Structure::read(exchange, categories);
    let constituents = structure.constituents();
    let products = structure.products(&constituents);
    let views = structure.part_tables(&constituents, &products);
    let layup = |role: Role| {
        structure
            .definitions
            .iter()
            .filter(move |(_, definition)| definition.role == role)
            .map(|(id, _)| *id)
    };

    let mut stated = constituents;
    stated.extend(&products);
    stated.extend(
        structure
            .formations
            .iter()
            .filter(|(_, product)| products.contains(product))
            .map(|(formation, _)| *formation),
    );
    let mut withheld = stated.clone();
    withheld.extend(
        [Role::Table, Role::Zone, Role::Sequence]
            .into_iter()
            .flat_map(layup)
            .filter(|definition| !views.contains(definition)),
    );
    for usage in &structure.usages {
        if structure.is_layup(usage.parent)
            || withheld.contains(&usage.parent)
            || withheld.contains(&usage.child)
        {
            stated.insert(usage.record);
        }
    }
    withheld.extend(&stated);
    let users = Users::read(exchange, ctx)?;
    users.withhold_statements(stated, &mut withheld);
    let exclusive = exclusive_items(exchange, &withheld, ctx)?;
    withheld.extend(&exclusive);
    users.withhold_statements(exclusive, &mut withheld);

    let plies = products.intersection(&structure.categories.plies).count();
    let loss = StepLossCode::CompositeOmitted.note(format!(
        "the composite layup and the shapes that only it uses are not transferred: {plies} plies, \
         {} other constituents and stock materials, {} laminate tables, and {} layup sequences",
        products.len() - plies,
        layup(Role::Table).chain(layup(Role::Zone)).count(),
        layup(Role::Sequence).count(),
    ));
    Ok(Some(Composites { withheld, loss }))
}

#[derive(Default)]
struct Categories {
    plies: BTreeSet<u64>,
    cores: BTreeSet<u64>,
    laminates: BTreeSet<u64>,
}

impl Categories {
    fn read(exchange: &Exchange) -> Self {
        const NAME: &str = "PRODUCT_RELATED_PRODUCT_CATEGORY";
        let mut categories = Self::default();
        for (id, record) in exchange.entities(NAME) {
            let name = record
                .partial("PRODUCT_CATEGORY")
                .map_or(record.parameters(), |partial| &partial.parameters)
                .first()
                .and_then(|name| string_text(exchange, name, id, "product category").ok()?)
                .map(|name| name.trim().to_ascii_lowercase().replace(' ', "_"));
            let members = match name.as_deref() {
                Some(PLY) => &mut categories.plies,
                Some(name) if CORE_AND_FILAMENT.contains(&name) => &mut categories.cores,
                Some(name) if LAMINATES.contains(&name) => &mut categories.laminates,
                _ => continue,
            };
            members.extend(
                record
                    .partial(NAME)
                    .and_then(|partial| partial.parameters.iter().find_map(ValueExt::list))
                    .into_iter()
                    .flatten()
                    .filter_map(ValueExt::reference),
            );
        }
        categories
    }

    fn always_constituent(&self, product: u64) -> bool {
        self.plies.contains(&product) || self.cores.contains(&product)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    View,
    Table,
    Zone,
    Sequence,
    PercentagePly,
}

fn layup_role(name: &str) -> Option<Role> {
    if LAMINATE_TABLE_TYPES.contains(&name) {
        Some(Role::Table)
    } else if ZONE_TYPES.contains(&name) {
        Some(Role::Zone)
    } else if SEQUENCE_TYPES.contains(&name) {
        Some(Role::Sequence)
    } else if name == PERCENTAGE_PLY {
        Some(Role::PercentagePly)
    } else {
        None
    }
}

struct Definition {
    role: Role,
    product: Option<u64>,
}

struct Usage {
    record: u64,
    parent: u64,
    child: u64,
    places: bool,
}

struct Structure {
    categories: Categories,
    formations: BTreeMap<u64, u64>,
    definitions: BTreeMap<u64, Definition>,
    usages: Vec<Usage>,
}

impl Structure {
    fn read(exchange: &Exchange, categories: Categories) -> Self {
        let inherited = |record: &RawRecord, name: &str, index: usize| {
            record
                .partial(name)
                .map_or(record.parameters(), |partial| &partial.parameters)
                .get(index)
                .and_then(ValueExt::reference)
        };
        let formations = exchange
            .entities_any(PRODUCT_DEFINITION_FORMATION_TYPES)
            .filter_map(|(id, record)| {
                Some((id, inherited(record, "PRODUCT_DEFINITION_FORMATION", 2)?))
            })
            .collect::<BTreeMap<_, _>>();
        let definitions = exchange
            .matching_entity_ids(|name| {
                PRODUCT_DEFINITION_TYPES.contains(&name) || layup_role(name).is_some()
            })
            .filter_map(|id| {
                let record = exchange.records().get(id)?;
                let definition = Definition {
                    role: record
                        .partials
                        .iter()
                        .find_map(|partial| layup_role(&partial.name))
                        .unwrap_or(Role::View),
                    product: inherited(record, "PRODUCT_DEFINITION", 2)
                        .and_then(|formation| formations.get(&formation).copied()),
                };
                Some((id, definition))
            })
            .collect();
        let usages = exchange
            .entities_any(&[OCCURRENCE, MADE_FROM])
            .filter_map(|(id, record)| {
                let end = |index: usize| {
                    record
                        .partial("PRODUCT_DEFINITION_RELATIONSHIP")
                        .or_else(|| record.partial(OCCURRENCE))
                        .or_else(|| record.partial(MADE_FROM))?
                        .parameters
                        .get(index)?
                        .reference()
                };
                Some(Usage {
                    record: id,
                    parent: end(3)?,
                    child: end(4)?,
                    places: record.partial(OCCURRENCE).is_some(),
                })
            })
            .collect();
        Self {
            categories,
            formations,
            definitions,
            usages,
        }
    }

    fn role(&self, definition: u64) -> Option<Role> {
        self.definitions
            .get(&definition)
            .map(|definition| definition.role)
    }

    fn product(&self, definition: u64) -> Option<u64> {
        self.definitions.get(&definition)?.product
    }

    fn is_layup(&self, definition: u64) -> bool {
        self.role(definition).is_some_and(|role| role != Role::View)
    }

    fn describes_product(&self, definition: u64) -> bool {
        matches!(self.role(definition), Some(Role::View | Role::Table))
    }

    /// The definitions of plies, cores, and filament laminates, of what they
    /// are made of, and of each laminate that a layup alone uses.
    fn constituents(&self) -> BTreeSet<u64> {
        let mut children = BTreeMap::<u64, Vec<u64>>::new();
        for usage in &self.usages {
            children.entry(usage.parent).or_default().push(usage.child);
        }
        let children = |definition: u64| children.get(&definition).into_iter().flatten().copied();
        let stated = self
            .definitions
            .iter()
            .filter(|(_, definition)| match definition.role {
                Role::PercentagePly => true,
                Role::View | Role::Table => definition
                    .product
                    .is_some_and(|product| self.categories.always_constituent(product)),
                Role::Zone | Role::Sequence => false,
            })
            .map(|(id, _)| *id)
            .collect::<BTreeSet<_>>();
        let mut pending = stated.iter().copied().collect::<Vec<_>>();
        pending.extend(
            self.usages
                .iter()
                .filter(|usage| self.is_layup(usage.parent) && self.describes_product(usage.child))
                .filter(|usage| {
                    self.product(usage.child)
                        .is_some_and(|product| self.categories.laminates.contains(&product))
                })
                .map(|usage| usage.child),
        );
        let mut constituents = BTreeSet::new();
        while let Some(definition) = pending.pop() {
            if constituents.insert(definition) {
                pending.extend(children(definition).filter(|&child| self.describes_product(child)));
            }
        }
        pending.extend(
            self.usages
                .iter()
                .filter(|usage| {
                    self.role(usage.parent) == Some(Role::View)
                        && !constituents.contains(&usage.parent)
                })
                .map(|usage| usage.child),
        );
        while let Some(shared) = pending.pop() {
            if !stated.contains(&shared) && constituents.remove(&shared) {
                pending.extend(children(shared));
            }
        }
        constituents
    }

    fn products(&self, constituents: &BTreeSet<u64>) -> BTreeSet<u64> {
        let mut products = self
            .categories
            .plies
            .union(&self.categories.cores)
            .copied()
            .collect::<BTreeSet<_>>();
        products.extend(constituents.iter().filter_map(|id| self.product(*id)));
        for (id, definition) in &self.definitions {
            if let (Role::View, Some(product)) = (definition.role, definition.product) {
                if !constituents.contains(id) {
                    products.remove(&product);
                }
            }
        }
        products
    }

    /// The laminate tables that an assembly places as the composite part, and
    /// the first table of each part that has no other definition.
    fn part_tables(&self, constituents: &BTreeSet<u64>, products: &BTreeSet<u64>) -> BTreeSet<u64> {
        let tables = self.definitions.iter().filter_map(|(id, definition)| {
            let product = definition.product?;
            (definition.role == Role::Table
                && !constituents.contains(id)
                && !products.contains(&product))
            .then_some((*id, product))
        });
        let mut viewed = self
            .definitions
            .iter()
            .filter(|(id, definition)| definition.role == Role::View && !constituents.contains(id))
            .filter_map(|(_, definition)| definition.product)
            .collect::<BTreeSet<_>>();
        let mut views = BTreeSet::new();
        let tables = tables.collect::<BTreeMap<_, _>>();
        for usage in self.usages.iter().filter(|usage| usage.places) {
            let Some(&product) = tables.get(&usage.child) else {
                continue;
            };
            if self.role(usage.parent) == Some(Role::View)
                && !constituents.contains(&usage.parent)
                && self.product(usage.parent) != Some(product)
            {
                viewed.insert(product);
                views.insert(usage.child);
            }
        }
        for (table, product) in tables {
            if viewed.insert(product) {
                views.insert(table);
            }
        }
        views
    }
}

/// Whether a record joins or annotates the records it names, and holds none
/// of them.
fn joins(name: &str) -> bool {
    name == MADE_FROM
        || [
            "_RELATIONSHIP",
            "USAGE_OCCURRENCE",
            "_ITEM_SPECIFIC_USAGE",
            "_REPRESENTATION_USAGE",
            "_ITEM_ASSOCIATION",
        ]
        .iter()
        .any(|suffix| name.ends_with(suffix))
}

/// Whether `partial` states a property, shape, placement, or style of the
/// record `subject`.
fn states(partial: &PartialRecord, simple: bool, subject: u64) -> bool {
    let at =
        |index: usize| partial.parameters.get(index).and_then(ValueExt::reference) == Some(subject);
    match partial.name.as_str() {
        "PROPERTY_DEFINITION"
        | "PRODUCT_DEFINITION_SHAPE"
        | "MATERIAL_PROPERTY"
        | "SHAPE_ASPECT" => at(2),
        "CONTEXT_DEPENDENT_SHAPE_REPRESENTATION" | "REPRESENTATION_MAP" => at(1),
        "MAPPED_ITEM" => at(usize::from(simple)),
        name if DEFINITION_REPRESENTATIONS.contains(&name) => at(0),
        name if name.ends_with("STYLED_ITEM") => at(if simple { 2 } else { 1 }),
        name if joins(name) => partial
            .parameters
            .iter()
            .any(|value| value.reference() == Some(subject)),
        _ => false,
    }
}

struct Users<'a> {
    exchange: &'a Exchange,
    by_record: BTreeMap<u64, Vec<u64>>,
}

impl<'a> Users<'a> {
    fn read(exchange: &'a Exchange, ctx: &DecodeContext<'_>) -> Result<Self, CodecError> {
        let mut by_record = BTreeMap::<u64, Vec<u64>>::new();
        for (&id, record) in exchange.records() {
            references(record, ctx, |used| {
                by_record.entry(used).or_default().push(id);
            })?;
        }
        Ok(Self {
            exchange,
            by_record,
        })
    }

    fn withhold_statements(&self, subjects: BTreeSet<u64>, withheld: &mut BTreeSet<u64>) {
        let mut pending = subjects.into_iter().collect::<Vec<_>>();
        while let Some(subject) = pending.pop() {
            for &user in self.by_record.get(&subject).into_iter().flatten() {
                let stated = self.exchange.records().get(user).is_some_and(|record| {
                    let simple = record.partials.len() == 1;
                    record
                        .partials
                        .iter()
                        .any(|partial| states(partial, simple, subject))
                });
                if stated && withheld.insert(user) {
                    pending.push(user);
                }
            }
        }
    }
}

fn references(
    record: &RawRecord,
    ctx: &DecodeContext<'_>,
    mut visit: impl FnMut(u64),
) -> Result<(), CodecError> {
    for value in record
        .partials
        .iter()
        .flat_map(|partial| &partial.parameters)
    {
        super::reference::each_entity(value, ctx, "step_composite_reference_walk", &mut visit)?;
    }
    Ok(())
}

/// The representations of the withheld statements and the items below them
/// that no other record holds.
fn exclusive_items(
    exchange: &Exchange,
    withheld: &BTreeSet<u64>,
    ctx: &DecodeContext<'_>,
) -> Result<BTreeSet<u64>, CodecError> {
    let below = |id: u64, pending: &mut Vec<u64>| match exchange.records().get(id) {
        Some(record) => match representation::items(record) {
            Some(items) => {
                pending.extend(items);
                Ok(())
            }
            None => references(record, ctx, |used| pending.push(used)),
        },
        None => Ok(()),
    };
    let own = withheld
        .iter()
        .filter_map(|id| {
            super::first_partial(exchange.records().get(*id)?, &DEFINITION_REPRESENTATIONS)?
                .parameters
                .get(1)?
                .reference()
        })
        .collect::<BTreeSet<_>>();
    let related = representation::related(exchange);
    let shape = own
        .iter()
        .flat_map(|id| representation::joined(*id, &related))
        .collect::<BTreeSet<_>>();
    let mut items = BTreeSet::new();
    let mut pending = own.iter().copied().collect::<Vec<_>>();
    while let Some(id) = pending.pop() {
        if exchange.records().contains_key(id) && !withheld.contains(&id) && items.insert(id) {
            below(id, &mut pending)?;
            pending.extend(related.get(&id).into_iter().flatten());
        }
    }
    for (id, record) in exchange.records() {
        let holds = !items.contains(id)
            && !withheld.contains(id)
            && !record.partials.iter().any(|partial| {
                joins(&partial.name)
                    || partial.name.ends_with("STYLED_ITEM")
                    || partial.name.ends_with("_ASSIGNMENT")
            });
        if holds {
            let maps = record.partial("REPRESENTATION_MAP").is_some();
            references(record, ctx, |used| {
                if items.contains(&used) && !(maps && shape.contains(&used)) {
                    pending.push(used);
                }
            })?;
        }
    }
    while let Some(id) = pending.pop() {
        if items.remove(&id) {
            below(id, &mut pending)?;
            pending.extend(
                related
                    .get(&id)
                    .into_iter()
                    .flatten()
                    .filter(|id| !own.contains(id)),
            );
        }
    }
    Ok(items)
}

#[cfg(test)]
mod tests;
