//! The product graph the writer emits: the product that the document shows in
//! its current state, with each definition once for each way in which its
//! instances show it (CADIR v11 §9.4).

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap, HashSet};

use cadmpeg_ir::design::selection::{OccurrencePath, StepRef};
use cadmpeg_ir::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::queries::presence::Absence;
use cadmpeg_ir::queries::{CurrentDefinition, CurrentProducts, Placement, Shows};
use cadmpeg_ir::CadIr;

#[derive(Clone, Default)]
pub(super) struct ProductGraph<'a> {
    pub(super) definitions: Vec<Cow<'a, ProductDefinition>>,
    pub(super) occurrences: Vec<Cow<'a, Occurrence>>,
    /// The occurrences whose placement the document does not state.
    pub(super) unstated: BTreeSet<OccurrenceId>,
    pub(super) shared_products: HashMap<ProductDefinitionId, ProductDefinitionId>,
    pub(super) split: Vec<(ProductDefinitionId, String)>,
    pub(super) unresolved: Vec<String>,
    /// The instances that show their base values, with the reason.
    pub(super) unknown: Vec<(String, String)>,
    pub(super) unheld: BTreeSet<OccurrenceId>,
    pub(super) cyclic_occurrences: BTreeSet<OccurrenceId>,
    pub(super) omitted: Vec<(ProductDefinitionId, Vec<BodyId>)>,
    pub(super) suppressed: Vec<OccurrenceId>,
    pub(super) rolled_back: Vec<OccurrenceId>,
    pub(super) suppressed_definitions: HashSet<ProductDefinitionId>,
    pub(super) metadata: Vec<String>,
}

/// One entry of the current products as it is written.
struct Written {
    /// The entry that is written for this one. STEP holds no visibility for
    /// one use of a definition, so entries that differ in it alone are one.
    entry: usize,
    /// The entry states what the document stores for the definition.
    stored: bool,
}

pub(super) fn lower(ir: &CadIr) -> ProductGraph<'_> {
    let products = ir.current_products();
    let written = written(&products);
    let mut graph = ProductGraph {
        unresolved: unresolved(ir),
        unknown: products
            .unresolved
            .iter()
            .map(|(at, error)| (display(None, at), error.to_string()))
            .collect(),
        ..ProductGraph::default()
    };
    let mut own = HashMap::<&ProductDefinitionId, usize>::new();
    for (at, entry) in products.definitions.iter().enumerate() {
        if written[at].entry == at {
            let kept = own.entry(&entry.record.id).or_insert(at);
            if written[at].stored {
                *kept = at;
            }
        }
    }
    let mut order: Vec<_> = ir
        .model
        .product_definitions
        .iter()
        .filter_map(|definition| own.get(&definition.id).copied())
        .collect();
    let bases = order.len();
    order.extend(
        (0..products.definitions.len()).filter(|&at| {
            written[at].entry == at && own[&products.definitions[at].record.id] != at
        }),
    );
    let tails: HashMap<usize, String> = order
        .iter()
        .enumerate()
        .map(|(position, &at)| match position.checked_sub(bases) {
            None => (at, String::new()),
            Some(split) => (at, format!("-instance{}", split + 1)),
        })
        .collect();
    let mut suppressed = BTreeSet::new();
    let mut rolled_back = BTreeSet::new();
    let mut unheld = BTreeSet::new();
    let mut absent = Vec::new();
    for &at in &order {
        let entry = &products.definitions[at];
        let tail = &tails[&at];
        let mut occurrences = Vec::with_capacity(entry.occurrences.len());
        for occurrence in &entry.occurrences {
            let id = &occurrence.record.id;
            let child = match occurrence.shows {
                Shows::Definition(child) => written[child].entry,
                Shows::Nothing(Absence::RolledBack) => {
                    rolled_back.insert(id.clone());
                    absent.push(occurrence.prototype);
                    continue;
                }
                Shows::Nothing(Absence::Suppressed | Absence::Inactive) => {
                    suppressed.insert(id.clone());
                    absent.push(occurrence.prototype);
                    continue;
                }
                Shows::Unheld => {
                    unheld.insert(id.clone());
                    continue;
                }
                Shows::Cyclic => {
                    graph.cyclic_occurrences.insert(id.clone());
                    continue;
                }
            };
            let Some(prototype) = minted(products.definitions[child].record, &tails[&child]) else {
                continue;
            };
            let Ok(id) = OccurrenceId::mint(format!("{id}{tail}")) else {
                continue;
            };
            let transform = match occurrence.placement {
                Placement::At(placement) => Some(placement),
                Placement::Unstated => {
                    graph.unstated.insert(id.clone());
                    None
                }
            };
            occurrences.push(id.clone());
            graph.occurrences.push(Cow::Owned(Occurrence {
                id,
                prototype,
                transform,
                visible: occurrence.visible,
                suppressed: None,
                representation: None,
                overrides: Vec::new(),
                ..occurrence.record.clone()
            }));
        }
        let Some(id) = minted(entry.record, tail) else {
            continue;
        };
        let base = &entry.record.id;
        let mut definition = Cow::Borrowed(entry.record);
        if !tail.is_empty() {
            graph.shared_products.insert(id.clone(), base.clone());
            graph
                .split
                .push((id.clone(), display(owner(ir, entry), &entry.at)));
            definition.to_mut().id = id;
            definition.to_mut().storage = Storage::Embedded;
        }
        if definition.occurrences != occurrences {
            definition.to_mut().occurrences = occurrences;
        }
        if definition.bodies != entry.bodies {
            definition.to_mut().bodies = entry.bodies.to_vec();
        }
        graph.definitions.push(definition);
    }
    hidden(&products, &written, &mut graph);
    graph.suppressed = suppressed.into_iter().collect();
    graph.rolled_back = rolled_back.into_iter().collect();
    graph.unheld = unheld;
    omit(ir, &products, &absent, &mut graph);
    graph
}

fn minted(definition: &ProductDefinition, tail: &str) -> Option<ProductDefinitionId> {
    ProductDefinitionId::mint(format!("{}{tail}", definition.id)).ok()
}

fn written(products: &CurrentProducts<'_>) -> Vec<Written> {
    let mut known = HashMap::new();
    let mut written: Vec<Written> = Vec::with_capacity(products.definitions.len());
    for (at, entry) in products.definitions.iter().enumerate() {
        let children: Vec<_> = entry
            .occurrences
            .iter()
            .map(|occurrence| {
                let place = match occurrence.placement {
                    Placement::Unstated => None,
                    Placement::At(place) => Some(
                        place
                            .affine_rows()
                            .as_flattened()
                            .iter()
                            .map(|lane| lane.to_bits())
                            .collect::<Vec<_>>(),
                    ),
                };
                let shows = match occurrence.shows {
                    Shows::Definition(child) => Shows::Definition(written[child].entry),
                    shows => shows,
                };
                (&occurrence.record.id, place, shows)
            })
            .collect();
        let first = *known
            .entry((&entry.record.id, entry.bodies, children))
            .or_insert(at);
        let stored = entry.bodies == entry.record.bodies
            && (entry.occurrences.iter().map(|held| &held.record.id)).eq(&entry.record.occurrences)
            && entry.occurrences.iter().all(|held| {
                held.prototype == &held.record.prototype
                    && held.placement
                        == held
                            .record
                            .transform
                            .map_or(Placement::Unstated, Placement::At)
                    && match held.shows {
                        Shows::Definition(child) => written[child].stored,
                        Shows::Nothing(_) => held.record.suppressed == Some(true),
                        Shows::Unheld | Shows::Cyclic => true,
                    }
            });
        written.push(Written {
            entry: first,
            stored,
        });
    }
    written
}

/// Reports the visibility that an instance does not share with the definition
/// that is written for it.
fn hidden(products: &CurrentProducts<'_>, written: &[Written], graph: &mut ProductGraph<'_>) {
    for (at, entry) in products.definitions.iter().enumerate() {
        let shown = &products.definitions[written[at].entry];
        for (own, kept) in entry.occurrences.iter().zip(&shown.occurrences) {
            if own.visible == Some(false) && kept.visible != Some(false) {
                let mut path = entry.at.clone();
                path.push(&own.record.id);
                graph.metadata.push(display(None, &path));
            }
        }
    }
}

/// Records the bodies that the document gives to a definition and that no
/// written definition shows.
fn omit(
    ir: &CadIr,
    products: &CurrentProducts<'_>,
    absent: &[&ProductDefinitionId],
    graph: &mut ProductGraph<'_>,
) {
    let shown: HashSet<&BodyId> = products
        .definitions
        .iter()
        .flat_map(|entry| entry.bodies)
        .collect();
    let written: HashSet<_> = products
        .definitions
        .iter()
        .map(|entry| &entry.record.id)
        .collect();
    let stored: HashMap<_, _> = ir
        .model
        .product_definitions
        .iter()
        .map(|definition| (&definition.id, definition))
        .collect();
    let prototypes: HashMap<_, _> = ir
        .model
        .occurrences
        .iter()
        .map(|occurrence| (&occurrence.id, &occurrence.prototype))
        .collect();
    let below = cadmpeg_core::graph::reached(absent.iter().copied(), |id| {
        stored
            .get(id)
            .into_iter()
            .flat_map(|definition| &definition.occurrences)
            .filter_map(|id| prototypes.get(id).copied())
    });
    for definition in &ir.model.product_definitions {
        let bodies: Vec<_> = definition
            .bodies
            .iter()
            .filter(|body| !shown.contains(body))
            .cloned()
            .collect();
        if bodies.is_empty() && written.contains(&definition.id) {
            continue;
        }
        if !written.contains(&definition.id) && below.contains(&definition.id) {
            graph.suppressed_definitions.insert(definition.id.clone());
        }
        graph.omitted.push((definition.id.clone(), bodies));
    }
}

/// The definition that a path of `entry` starts in.
fn owner<'a>(ir: &'a CadIr, entry: &CurrentDefinition<'_>) -> Option<&'a ProductDefinitionId> {
    let first = entry.at.first()?;
    Some(&cadmpeg_ir::products::owner(&ir.model.product_definitions, first)?.id)
}

/// The paths of the stored product that no state of it holds.
fn unresolved(ir: &CadIr) -> Vec<String> {
    if ir
        .model
        .occurrences
        .iter()
        .all(|occurrence| occurrence.overrides.is_empty())
        && (ir.model.product_definitions.iter())
            .all(|definition| definition.instance_bodies.is_empty())
    {
        return Vec::new();
    }
    let definitions: HashMap<_, HashSet<_>> = ir
        .model
        .product_definitions
        .iter()
        .map(|definition| (&definition.id, definition.occurrences.iter().collect()))
        .collect();
    let mut prototypes = HashMap::<_, Vec<_>>::new();
    for occurrence in &ir.model.occurrences {
        prototypes
            .entry(&occurrence.id)
            .or_default()
            .push(&occurrence.prototype);
    }
    for configuration in &ir.design.configurations {
        for (id, entry) in &configuration.overrides.occurrences {
            if let (Some(held), Some(prototype)) = (prototypes.get_mut(id), &entry.prototype) {
                held.push(prototype);
            }
        }
    }
    let holds = |owners: &[&ProductDefinitionId], path: &OccurrencePath| {
        let mut owners = owners.to_vec();
        !path.0.is_empty()
            && path.0.iter().all(|step| {
                let StepRef::Occurrence(id) = &step.occurrence else {
                    return false;
                };
                let held = step.configuration.is_none()
                    && (owners.iter())
                        .any(|owner| definitions.get(owner).is_some_and(|ids| ids.contains(id)));
                owners = prototypes.get(id).cloned().unwrap_or_default();
                held
            })
    };
    let mut unresolved = Vec::new();
    for definition in &ir.model.product_definitions {
        for held in &definition.instance_bodies {
            if !holds(&[&definition.id], &held.occurrence) {
                unresolved.push(stated(&definition.id, &held.occurrence));
            }
        }
    }
    for occurrence in &ir.model.occurrences {
        for nested in &occurrence.overrides {
            if !holds(&prototypes[&occurrence.id], &nested.path) {
                unresolved.push(stated(&occurrence.prototype, &nested.path));
            }
        }
    }
    unresolved
}

fn stated(owner: &ProductDefinitionId, path: &OccurrencePath) -> String {
    std::iter::once(owner.as_str().to_owned())
        .chain(path.0.iter().map(|step| match &step.occurrence {
            StepRef::Occurrence(id) => id.as_str().to_owned(),
            StepRef::Native(name) => format!("{:?}", name.value),
        }))
        .collect::<Vec<_>>()
        .join("/")
}

fn display(owner: Option<&ProductDefinitionId>, path: &[&OccurrenceId]) -> String {
    owner
        .map(ProductDefinitionId::as_str)
        .into_iter()
        .chain(path.iter().map(|id| id.as_str()))
        .collect::<Vec<_>>()
        .join("/")
}
