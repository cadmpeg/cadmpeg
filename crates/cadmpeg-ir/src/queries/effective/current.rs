// SPDX-License-Identifier: Apache-2.0
//! The current product of a document: each definition once for each way in
//! which its instances show it (§4, §5.5, §5.11, §8.1).
//!
//! An instance is resolved as [`CadIr::effective_transform`] resolves it. A
//! definition is entered once for each context that decides what lies below
//! it, and two contexts that show the same content give one entry, so the
//! work and the result grow with what differs and not with the paths.

use std::collections::{BTreeSet, HashMap, HashSet};

use super::super::configured::{configured_statements, nested_statements, occurrence_overrides};
use super::{Below, EditError, Level, PathResolver};
use crate::design::ids::{ArrangementId, ConfigurationId};
use crate::design::nested_override::RepresentationRef;
use crate::design::selection::OccurrencePath;
use crate::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use crate::products::{Occurrence, ProductDefinition, RepresentationContent};
use crate::queries::presence::{Absence, Presence};
use crate::transform::Transform;
use crate::CadIr;

/// The product that a document shows in its current state.
#[derive(Debug, Default)]
pub struct CurrentProducts<'ir> {
    /// What the instances show, each entry after those that it places.
    pub definitions: Vec<CurrentDefinition<'ir>>,
    /// The entries of the definitions that no state places, by their index.
    pub tops: Vec<usize>,
    /// The definitions that some state of the document places and its current
    /// state does not. They are parts of another state, and not parts that
    /// the document stores and places nowhere.
    pub elsewhere: Vec<&'ir ProductDefinition>,
    /// The instances whose state the document does not state in full: each
    /// shows its base values.
    pub unresolved: Vec<(Vec<&'ir OccurrenceId>, EditError)>,
}

/// A definition as some of its instances show it.
#[derive(Debug, Clone)]
pub struct CurrentDefinition<'ir> {
    /// The definition of the document.
    pub record: &'ir ProductDefinition,
    /// The bodies that the instances show.
    pub bodies: &'ir [BodyId],
    /// The occurrences that the instances show, and those that are out of
    /// the product.
    pub occurrences: Vec<CurrentOccurrence<'ir>>,
    /// The first of the instances, by its occurrences from the top.
    pub at: Vec<&'ir OccurrenceId>,
}

/// An occurrence as the instances of its owner show it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CurrentOccurrence<'ir> {
    /// The occurrence of the document.
    pub record: &'ir Occurrence,
    /// The placement in the owner.
    pub placement: Placement,
    /// Whether the instance is visible; `None` where nothing states it.
    pub visible: Option<bool>,
    /// The definition in force at the occurrence.
    pub prototype: &'ir ProductDefinitionId,
    /// What the instance shows.
    pub shows: Shows,
}

/// Where an instance is in the definition that owns it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Placement {
    /// At this placement.
    At(Transform),
    /// The document does not state it. It is not the owner's origin.
    Unstated,
}

/// What an instance shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Shows {
    /// The entry of [`CurrentProducts::definitions`] at this index.
    Definition(usize),
    /// Nothing: the instance is out of the product.
    Nothing(Absence),
    /// A definition that the document does not hold.
    Unheld,
    /// A definition that the instance is itself inside.
    Cyclic,
}

impl<'ir> CurrentProducts<'ir> {
    /// The instance that `path` reaches from a top, by its occurrences.
    #[must_use]
    pub fn at(&self, path: &[&OccurrenceId]) -> Option<&CurrentOccurrence<'ir>> {
        let (last, above) = path.split_last()?;
        let find = |entry: usize, id: &OccurrenceId| {
            (self.definitions[entry].occurrences.iter()).find(|held| &held.record.id == id)
        };
        self.tops.iter().find_map(|&top| {
            let entry = above
                .iter()
                .try_fold(top, |entry, id| match find(entry, id)?.shows {
                    Shows::Definition(child) => Some(child),
                    Shows::Nothing(_) | Shows::Unheld | Shows::Cyclic => None,
                })?;
            find(entry, last)
        })
    }
}

/// What decides the content of an instance and is not a statement for one
/// path above it.
#[derive(PartialEq, Eq, Hash)]
struct Context<'ir> {
    definition: &'ir ProductDefinitionId,
    scope: Option<&'ir ProductDefinitionId>,
    configuration: Option<ConfigurationId>,
    arrangements: Vec<&'ir ArrangementId>,
    bodies: &'ir [BodyId],
    listed: Option<&'ir [OccurrenceId]>,
}

type Content<'ir> = (
    &'ir ProductDefinitionId,
    &'ir [BodyId],
    Vec<(
        &'ir OccurrenceId,
        &'ir ProductDefinitionId,
        Option<[u64; 12]>,
        Option<bool>,
        Shows,
    )>,
);

struct Walk<'ir, 'x> {
    ir: &'ir CadIr,
    resolver: &'x PathResolver<'ir>,
    presence: Presence<'ir>,
    definitions: HashMap<&'ir ProductDefinitionId, &'ir ProductDefinition>,
    entered: HashMap<Context<'ir>, usize>,
    known: HashMap<Content<'ir>, usize>,
    levels: Vec<Level<'ir>>,
    ids: Vec<&'ir OccurrenceId>,
    products: CurrentProducts<'ir>,
}

impl CadIr {
    /// The product that the document shows in its current state.
    #[must_use]
    pub fn current_products(&self) -> CurrentProducts<'_> {
        let resolver = PathResolver::indexed(self);
        let mut walk = Walk {
            ir: self,
            resolver: &resolver,
            presence: Presence::new(self),
            definitions: self
                .model
                .product_definitions
                .iter()
                .map(|definition| (&definition.id, definition))
                .collect(),
            entered: HashMap::new(),
            known: HashMap::new(),
            levels: Vec::new(),
            ids: Vec::new(),
            products: CurrentProducts::default(),
        };
        let placed = self.placed_in_some_state();
        for top in &self.model.product_definitions {
            if top.is_root() || !placed.contains(&top.id) {
                let entry = walk.enter(top, &top.bodies, None);
                walk.products.tops.push(entry);
            }
        }
        let shown: HashSet<_> = walk
            .products
            .definitions
            .iter()
            .map(|entry| &entry.record.id)
            .collect();
        let elsewhere = self
            .model
            .product_definitions
            .iter()
            .filter(|definition| !shown.contains(&definition.id))
            .collect();
        CurrentProducts {
            elsewhere,
            ..walk.products
        }
    }

    fn placed_in_some_state(&self) -> BTreeSet<&ProductDefinitionId> {
        let stored = self
            .model
            .occurrences
            .iter()
            .map(|occurrence| &occurrence.prototype);
        let configured = self
            .design
            .configurations
            .iter()
            .flat_map(|configuration| configuration.overrides.occurrences.values())
            .filter_map(|entry| entry.prototype.as_ref());
        stored.chain(configured).collect()
    }
}

impl<'ir> Walk<'ir, '_> {
    /// The entry of the instance that `ids` reaches, whose prototype in force
    /// is `definition`.
    fn enter(
        &mut self,
        definition: &'ir ProductDefinition,
        bodies: &'ir [BodyId],
        listed: Option<&'ir [OccurrenceId]>,
    ) -> usize {
        let scope = (self.ir.design.design_scope(&definition.id))
            .or(self.levels.last().and_then(|level| level.scope));
        let below = match self.resolver.below(&self.levels, &self.ids, scope, None) {
            Ok(below) => below,
            Err(error) => {
                let unresolved = &mut self.products.unresolved;
                if !unresolved.iter().any(|(_, known)| *known == error) {
                    unresolved.push((self.ids.clone(), error));
                }
                Below {
                    scope,
                    configuration: None,
                    arrangements: Vec::new(),
                    chain: Vec::new(),
                }
            }
        };
        let context = (!self.stated_below()).then(|| Context {
            definition: &definition.id,
            scope: below.scope.map(|scope| &scope.definition),
            configuration: below.configuration.clone(),
            arrangements: below.arrangements.iter().map(|held| &held.id).collect(),
            bodies,
            listed,
        });
        if let Some(&entered) = context.as_ref().and_then(|held| self.entered.get(held)) {
            return entered;
        }
        let mut occurrences = Vec::with_capacity(definition.occurrences.len());
        for id in &definition.occurrences {
            if listed.is_some_and(|listed| !listed.contains(id)) {
                continue;
            }
            let Some(record) = self.resolver.record(id) else {
                continue;
            };
            let level = Level::new(record, &below);
            let prototype = level.prototype;
            self.levels.push(level);
            self.ids.push(id);
            occurrences.push(self.occurrence(record, prototype));
            self.levels.pop();
            self.ids.pop();
        }
        let content = (
            &definition.id,
            bodies,
            occurrences
                .iter()
                .map(|occurrence| {
                    let lanes = match occurrence.placement {
                        Placement::Unstated => None,
                        Placement::At(placement) => {
                            let rows = placement.affine_rows();
                            Some(std::array::from_fn(|at| rows[at / 4][at % 4].to_bits()))
                        }
                    };
                    (
                        &occurrence.record.id,
                        occurrence.prototype,
                        lanes,
                        occurrence.visible,
                        occurrence.shows,
                    )
                })
                .collect(),
        );
        let entries = &mut self.products.definitions;
        let entry = *self.known.entry(content).or_insert_with(|| {
            entries.push(CurrentDefinition {
                record: definition,
                bodies,
                occurrences,
                at: self.ids.clone(),
            });
            entries.len() - 1
        });
        if let Some(context) = context {
            self.entered.insert(context, entry);
        }
        entry
    }

    fn occurrence(
        &mut self,
        record: &'ir Occurrence,
        prototype: &'ir ProductDefinitionId,
    ) -> CurrentOccurrence<'ir> {
        let at = self.levels.len() - 1;
        let state = self.resolver.resolve_level(&self.levels, &self.ids, at);
        let shows = if let Some(absence) =
            self.presence
                .absence_of(&record.id, prototype, state.suppressed)
        {
            Shows::Nothing(absence)
        } else {
            let inside_itself = self.owners().any(|(_, above)| &above.id == prototype);
            match self.definitions.get(prototype).copied() {
                Some(_) if inside_itself => Shows::Cyclic,
                Some(definition) => {
                    let (bodies, listed) = self.content(definition);
                    Shows::Definition(self.enter(definition, bodies, listed))
                }
                None => Shows::Unheld,
            }
        };
        CurrentOccurrence {
            record,
            placement: state.transform.map_or(Placement::Unstated, Placement::At),
            visible: state.visible,
            prototype,
            shows,
        }
    }

    /// The bodies and the occurrences of `definition` that the last instance
    /// shows: those that a definition above it lists for its path, else those
    /// that its representation lists, else all.
    fn content(
        &self,
        definition: &'ir ProductDefinition,
    ) -> (&'ir [BodyId], Option<&'ir [OccurrenceId]>) {
        let listed = self
            .representation()
            .or(definition.default_representation.as_ref())
            .and_then(|shown| match shown {
                RepresentationRef::Full => None,
                RepresentationRef::Named(name) => definition
                    .representations
                    .iter()
                    .flatten()
                    .find(|held| &held.name == name),
            })
            .and_then(|held| match &held.content {
                Some(RepresentationContent::Listed(content)) => Some(content),
                _ => None,
            });
        let bodies = self
            .instance_bodies()
            .or(listed.map(|content| content.bodies.as_slice()))
            .unwrap_or(&definition.bodies);
        (bodies, listed.map(|content| content.occurrences.as_slice()))
    }

    fn representation(&self) -> Option<&'ir RepresentationRef> {
        let at = self.levels.len() - 1;
        let nested = (0..at).find_map(|above| {
            let holder = &self.levels[above];
            let levels = occurrence_overrides(&holder.arrangements, &holder.chain);
            nested_statements(levels, holder.record)
                .filter(|entry| entry.path.names(self.ids[above + 1..].iter().copied()))
                .find_map(|entry| entry.representation.as_ref())
        });
        let level = &self.levels[at];
        nested.or_else(|| {
            self.ir.shown_of(
                level.prototype,
                &level.arrangements,
                &configured_statements(&level.chain, level.record),
                level.record,
            )
        })
    }

    /// The definitions that own the occurrences of the path, outermost first,
    /// each with the depth of its occurrence.
    fn owners(&self) -> impl Iterator<Item = (usize, &'ir ProductDefinition)> + '_ {
        (0..self.ids.len()).filter_map(|depth| {
            let owner = match depth.checked_sub(1) {
                Some(above) => self.levels[above].prototype,
                None => &self.resolver.owner(self.ids[0])?.id,
            };
            Some((depth, *self.definitions.get(owner)?))
        })
    }

    fn instance_bodies(&self) -> Option<&'ir [BodyId]> {
        self.owners().find_map(|(depth, owner)| {
            owner
                .instance_bodies
                .iter()
                .find(|held| held.occurrence.names(self.ids[depth..].iter().copied()))
                .map(|held| held.bodies.as_slice())
        })
    }

    /// Whether a record above states something for an instance below the last
    /// one by its path.
    fn stated_below(&self) -> bool {
        let leads = |path: &OccurrencePath, from: usize| {
            path.past(self.ids[from..].iter().copied())
                .is_some_and(|rest| !rest.is_empty())
        };
        self.owners().any(|(depth, owner)| {
            owner
                .instance_bodies
                .iter()
                .any(|held| leads(&held.occurrence, depth))
        }) || self.levels.iter().enumerate().any(|(at, level)| {
            let overrides = occurrence_overrides(&level.arrangements, &level.chain);
            nested_statements(overrides, level.record).any(|entry| leads(&entry.path, at + 1))
                || level.scope.is_some_and(|scope| {
                    self.resolver
                        .path_start(&self.ids[..=at], scope)
                        .is_some_and(|from| {
                            self.resolver.poses_below(scope, &self.ids[from..=at])
                                || level
                                    .arrangements
                                    .iter()
                                    .flat_map(|arrangement| &arrangement.nested)
                                    .any(|entry| leads(&entry.path, from))
                        })
                })
        })
    }
}
