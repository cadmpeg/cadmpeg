// SPDX-License-Identifier: Apache-2.0
//! The current product of a document: each definition once for each way in
//! which its instances show it (§4, §5.5, §5.11, §8.1).
//!
//! An instance is resolved as [`CadIr::effective_transform`] resolves it. A
//! definition is entered once for each context that decides what lies below
//! it, and two contexts that show the same content give one entry, so the
//! work and the result grow with what differs and not with the paths. What
//! leaves the values of an instance open is a part of that context and of that
//! content.

use std::collections::{HashMap, HashSet};

use super::super::configured::configured_statements;
use super::{Below, Level, PathResolver};
use crate::design::ids::{ArrangementId, ConfigurationId};
use crate::design::nested_override::RepresentationRef;
use crate::design::selection::OccurrencePath;
use crate::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use crate::products::{Occurrence, ProductDefinition, RepresentationContent};
use crate::queries::design::first_by;
use crate::queries::presence::{Absence, Presence};
use crate::queries::{Standing, Unsettled};
use crate::transform::Transform;
use crate::CadIr;

/// The product that a document shows in its current state.
#[derive(Debug)]
pub struct CurrentProducts<'ir> {
    /// What the instances show, each entry after those that it places.
    pub definitions: Vec<CurrentDefinition<'ir>>,
    /// The entries of the root definitions, and of the definitions that no
    /// state places, by their index.
    pub tops: Vec<usize>,
    /// The definitions that some state of the document places and its current
    /// state does not. They are parts of another state, and not parts that
    /// the document stores and places nowhere. An occurrence whose prototype
    /// is open can place any of them.
    pub elsewhere: Standing<'ir, Vec<&'ir ProductDefinition>>,
}

/// A definition as some of its instances show it.
#[derive(Debug, Clone)]
pub struct CurrentDefinition<'ir> {
    /// The record of the definition. The bodies and the occurrences that it
    /// lists are those of its full content, and not what the instances show.
    pub stored: &'ir ProductDefinition,
    /// The bodies that the instances show.
    pub bodies: Standing<'ir, &'ir [BodyId]>,
    /// The occurrences that the instances show, and those that are out of
    /// the product.
    pub occurrences: Vec<CurrentOccurrence<'ir>>,
}

/// An occurrence as the instances of its owner show it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CurrentOccurrence<'ir> {
    /// The record of the occurrence. Its placement, prototype, suppression
    /// and visibility are base values, and not those of the current state.
    pub stored: &'ir Occurrence,
    /// Its current values. One record leaves all of them open, with those of
    /// each occurrence below it.
    pub state: Standing<'ir, OccurrenceState<'ir>>,
}

/// The current values of an occurrence.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OccurrenceState<'ir> {
    /// The placement in the owner.
    pub placement: Placement,
    /// Whether the occurrence is visible; `None` where nothing states it.
    pub visible: Option<bool>,
    /// Whether the source fixes the occurrence in its owner; `None` where
    /// nothing states it.
    pub grounded: Option<bool>,
    /// Whether the joints of the sub-assembly move what is inside it; `None`
    /// where nothing states it.
    pub flexible: Option<bool>,
    /// The definition in force at the occurrence.
    pub prototype: &'ir ProductDefinitionId,
    /// What the instances show.
    pub shows: Shows,
}

/// Where an occurrence is in the definition that owns it.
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
    /// The instance that `path` reaches from a top, by its occurrences, through
    /// the parts that the records hold.
    #[must_use]
    pub fn at(&self, path: &[&OccurrenceId]) -> Option<&CurrentOccurrence<'ir>> {
        let (last, above) = path.split_last()?;
        let find = |entry: usize, id: &OccurrenceId| {
            (self.definitions[entry].occurrences.iter()).find(|held| &held.stored.id == id)
        };
        self.tops.iter().find_map(|&top| {
            let entry = above.iter().try_fold(top, |entry, id| {
                match find(entry, id)?.state.or_as_held().shows {
                    Shows::Definition(child) => Some(child),
                    Shows::Nothing(_) | Shows::Unheld | Shows::Cyclic => None,
                }
            })?;
            find(entry, last)
        })
    }

    /// The occurrences of the product by what the records hold that they
    /// place.
    pub(crate) fn holders(&self) -> Holders<'ir> {
        let mut holders = Holders::default();
        for (entry, definition) in self.definitions.iter().enumerate() {
            for (index, occurrence) in definition.occurrences.iter().enumerate() {
                let held = Held { entry, index };
                match occurrence.state.or_as_held().shows {
                    Shows::Nothing(_) => continue,
                    Shows::Definition(child) => {
                        holders.placing.entry(child).or_default().push(held);
                    }
                    Shows::Unheld | Shows::Cyclic => {}
                }
                let id = &occurrence.stored.id;
                holders.shown.entry(id).or_default().push(held);
            }
        }
        holders
    }

    pub(crate) fn occurrence(&self, held: Held) -> CurrentOccurrence<'ir> {
        self.definitions[held.entry].occurrences[held.index]
    }
}

/// An occurrence of an entry of [`CurrentProducts::definitions`].
#[derive(Debug, Clone, Copy)]
pub(crate) struct Held {
    pub(crate) entry: usize,
    index: usize,
}

/// The occurrences that stand in a product, by what they place.
#[derive(Debug, Default)]
pub(crate) struct Holders<'ir> {
    /// The entries that show each occurrence.
    pub(crate) shown: HashMap<&'ir OccurrenceId, Vec<Held>>,
    /// The occurrences that show each entry.
    pub(crate) placing: HashMap<usize, Vec<Held>>,
}

/// One instance of a document in its current state, and what is inside it.
#[derive(Debug)]
pub struct CurrentInstance<'ir> {
    /// What its path leads to.
    pub shown: Standing<'ir, ShownInstance<'ir>>,
    /// What is inside the instance.
    pub products: CurrentProducts<'ir>,
}

/// What the path of an instance leads to.
#[derive(Debug)]
pub struct ShownInstance<'ir> {
    /// The placement of each occurrence of its path in its owner.
    pub placements: Vec<Placement>,
    /// The definition in force at its last occurrence.
    pub prototype: &'ir ProductDefinitionId,
    /// The entry of [`CurrentInstance::products`] that it shows; `None` where
    /// the document does not hold its prototype, or where the instance is
    /// inside that definition.
    pub entry: Option<usize>,
}

/// What decides the content of an instance and is not a statement for one
/// path above it.
#[derive(PartialEq, Eq, Hash)]
struct Context<'ir> {
    shown: Shown<'ir>,
    scope: Option<&'ir ProductDefinitionId>,
    configuration: Option<&'ir ConfigurationId>,
    arrangements: Vec<&'ir ArrangementId>,
    unsettled: Option<Unsettled<'ir>>,
}

/// The part of a definition that an instance shows.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Shown<'ir> {
    definition: &'ir ProductDefinitionId,
    bodies: &'ir [BodyId],
    listed: Option<&'ir [OccurrenceId]>,
}

type Content<'ir> = (
    &'ir ProductDefinitionId,
    Standing<'ir, &'ir [BodyId]>,
    Vec<(
        &'ir OccurrenceId,
        Option<Unsettled<'ir>>,
        &'ir ProductDefinitionId,
        Option<[u64; 12]>,
        [Option<bool>; 3],
        Shows,
    )>,
);

/// A definition whose occurrences the walk reads.
struct Frame<'ir> {
    definition: &'ir ProductDefinition,
    shown: Shown<'ir>,
    /// What leaves open that the instance shows the definition.
    unsettled: Option<Unsettled<'ir>>,
    below: Below<'ir>,
    context: Option<Context<'ir>>,
    /// The number of its occurrences that the walk has read.
    read: usize,
    occurrences: Vec<CurrentOccurrence<'ir>>,
}

struct Walk<'ir, 'x> {
    ir: &'ir CadIr,
    resolver: &'x PathResolver<'ir>,
    presence: Presence<'ir>,
    definitions: HashMap<&'ir ProductDefinitionId, &'ir ProductDefinition>,
    entered: HashMap<Context<'ir>, usize>,
    known: HashMap<Content<'ir>, usize>,
    /// The definitions that are open, outermost first: the owner of each
    /// occurrence of `ids`, and the one whose occurrences the walk reads.
    owners: Vec<Option<&'ir ProductDefinition>>,
    open: HashSet<&'ir ProductDefinitionId>,
    levels: Vec<Level<'ir>>,
    ids: Vec<&'ir OccurrenceId>,
    /// Whether the walk goes into the instances that are out of the product.
    through_absent: bool,
    entries: Vec<CurrentDefinition<'ir>>,
}

impl CadIr {
    /// The product that the document shows in its current state.
    #[must_use]
    pub fn current_products(&self) -> CurrentProducts<'_> {
        self.products(false)
    }

    /// The one path to `occurrence` from a root definition in the current
    /// state, by its occurrences, where `above` lists the last of those above
    /// it. The path can go through instances that are out of the product, and
    /// it follows the parts that the records hold: [`CadIr::current_instance`]
    /// says whether the document leaves one of them open.
    /// `None` where there is no such path, and where there are several.
    #[must_use]
    pub fn path_from_root(
        &self,
        above: &[OccurrenceId],
        occurrence: &OccurrenceId,
    ) -> Option<Vec<&OccurrenceId>> {
        let products = self.products(true);
        let holders = products.holders();
        let sole = |held: Option<&Vec<Held>>| match held.map(Vec::as_slice) {
            Some([only]) => Some(*only),
            _ => None,
        };
        let mut steps = above.iter().chain([occurrence]);
        let first = sole(holders.shown.get(steps.next()?))?;
        let mut path = vec![&products.occurrence(first).stored.id];
        let mut entry = first.entry;
        while !products.definitions[entry].stored.is_root() {
            let held = sole(holders.placing.get(&entry))?;
            path.push(&products.occurrence(held).stored.id);
            entry = held.entry;
        }
        path.reverse();
        let mut shows = products.occurrence(first).state.or_as_held().shows;
        for step in steps {
            let Shows::Definition(entry) = shows else {
                return None;
            };
            let mut inside = products.definitions[entry].occurrences.iter();
            let held = inside.find(|held| &held.stored.id == step)?;
            path.push(&held.stored.id);
            shows = held.state.or_as_held().shows;
        }
        Some(path)
    }

    /// The instance at `path`, by its occurrences from any definition, whether
    /// or not it is out of the product. `None` where the path is empty and
    /// where the document has no such instance in its current state.
    #[must_use]
    pub fn current_instance(&self, path: &[&OccurrenceId]) -> Option<CurrentInstance<'_>> {
        let resolver = PathResolver::indexed(self);
        let mut walk = Walk::new(self, &resolver, false);
        let mut placements = Vec::with_capacity(path.len());
        for id in path {
            let stored = resolver.record(id)?;
            let owner = match walk.levels.last() {
                None => resolver.owner(id),
                Some(above) => Some(*walk.definitions.get(above.prototype)?),
            };
            let inside = |owner: &ProductDefinition| owner.occurrences.contains(&stored.id);
            if !walk.levels.is_empty() && !owner.is_some_and(inside) {
                return None;
            }
            let scope = owner
                .and_then(|owner| resolver.scope(&owner.id))
                .or(walk.levels.last().and_then(|level| level.scope));
            let below = resolver.below(&walk.levels, &walk.ids, scope, None);
            let level = Level::new(&walk.levels, owner, stored, &below);
            walk.owners.push(owner);
            walk.open.extend(owner.map(|owner| &owner.id));
            walk.levels.push(level);
            walk.ids.push(&stored.id);
            let state = resolver.resolve_level(&walk.levels, &walk.ids, placements.len());
            placements.push(state.transform.map_or(Placement::Unstated, Placement::At));
        }
        let last = walk.levels.last()?;
        let (prototype, unsettled) = (last.prototype, last.unsettled);
        let definition = walk.definitions.get(prototype).copied();
        let entry = definition
            .filter(|definition| !walk.open.contains(&definition.id))
            .map(|definition| {
                let shown = walk.shown(definition);
                walk.enter(definition, shown)
            });
        let shown = ShownInstance {
            placements,
            prototype,
            entry,
        };
        Some(CurrentInstance {
            shown: Standing::new(shown, unsettled),
            products: CurrentProducts {
                definitions: walk.entries,
                tops: Vec::from_iter(entry),
                elsewhere: Standing::Settled(Vec::new()),
            },
        })
    }

    fn products(&self, through_absent: bool) -> CurrentProducts<'_> {
        let resolver = PathResolver::indexed(self);
        let definitions = &self.model.product_definitions;
        let mut walk = Walk::new(self, &resolver, through_absent);
        let placed = self.placed_in_some_state();
        let mut tops = Vec::new();
        for top in definitions {
            if top.is_root() || !placed.contains(&top.id) {
                let whole = Shown {
                    definition: &top.id,
                    bodies: &top.bodies,
                    listed: None,
                };
                tops.push(walk.enter(top, whole));
            }
        }
        let entries = walk.entries;
        let shown: HashSet<_> = entries.iter().map(|entry| &entry.stored.id).collect();
        let elsewhere = definitions.iter();
        let elsewhere = elsewhere.filter(|definition| !shown.contains(&definition.id));
        let mut occurrences = entries.iter().flat_map(|entry| &entry.occurrences);
        let unsettled = occurrences.find_map(|occurrence| occurrence.state.reason());
        CurrentProducts {
            elsewhere: Standing::new(elsewhere.collect(), unsettled),
            definitions: entries,
            tops,
        }
    }

    fn placed_in_some_state(&self) -> HashSet<&ProductDefinitionId> {
        let occurrences = self.model.occurrences.iter();
        let configurations = self.design.configurations.iter();
        let configured = configurations
            .flat_map(|configuration| configuration.overrides.occurrences.values())
            .filter_map(|entry| entry.prototype.as_ref());
        occurrences
            .map(|occurrence| &occurrence.prototype)
            .chain(configured)
            .collect()
    }
}

impl<'ir, 'x> Walk<'ir, 'x> {
    fn new(ir: &'ir CadIr, resolver: &'x PathResolver<'ir>, through_absent: bool) -> Self {
        let definitions = &ir.model.product_definitions;
        Self {
            ir,
            resolver,
            presence: Presence::new(ir),
            definitions: first_by(definitions, |held| &held.id, |_, held| held),
            entered: HashMap::new(),
            known: HashMap::new(),
            owners: Vec::new(),
            open: HashSet::new(),
            levels: Vec::new(),
            ids: Vec::new(),
            through_absent,
            entries: Vec::new(),
        }
    }

    /// The entry of `shown`, the part of `definition` that the instance at
    /// `ids` shows, and, before it, those of all that is below it.
    fn enter(&mut self, definition: &'ir ProductDefinition, shown: Shown<'ir>) -> usize {
        let mut frames: Vec<Frame<'ir>> = Vec::new();
        let mut entry = self.open(&mut frames, definition, shown);
        loop {
            if let Some(entry) = entry {
                let Some(above) = frames.last_mut() else {
                    return entry;
                };
                if let Some(last) = above.occurrences.last_mut() {
                    let (Standing::Settled(state) | Standing::Open { held: state, .. }) =
                        &mut last.state;
                    state.shows = Shows::Definition(entry);
                }
                self.levels.pop();
                self.ids.pop();
            }
            let below = frames.last_mut().and_then(|frame| self.advance(frame));
            entry = match below {
                Some((definition, shown)) => self.open(&mut frames, definition, shown),
                None => frames.pop().map(|frame| self.close(frame)),
            };
        }
    }

    /// The entry of `definition`, the prototype in force of the instance that
    /// `ids` reaches. Where it has none yet, a frame reads its occurrences.
    fn open(
        &mut self,
        frames: &mut Vec<Frame<'ir>>,
        definition: &'ir ProductDefinition,
        shown: Shown<'ir>,
    ) -> Option<usize> {
        let last = self.levels.last();
        let unsettled = last.and_then(|level| level.unsettled);
        let scope = (self.resolver.scope(&definition.id)).or(last.and_then(|level| level.scope));
        let below = self.resolver.below(&self.levels, &self.ids, scope, None);
        let context = (!self.stated_below()).then(|| Context {
            shown,
            scope: below.scope.map(|scope| &scope.definition),
            configuration: below.configuration,
            arrangements: below.arrangements.iter().map(|held| &held.id).collect(),
            unsettled,
        });
        if let Some(&entry) = context.as_ref().and_then(|held| self.entered.get(held)) {
            return Some(entry);
        }
        self.owners.push(Some(definition));
        self.open.insert(&definition.id);
        frames.push(Frame {
            definition,
            shown,
            unsettled,
            below,
            context,
            read: 0,
            occurrences: Vec::with_capacity(definition.occurrences.len()),
        });
        None
    }

    /// Reads the occurrences of `frame` up to the first that shows a
    /// definition, and gives that definition. The occurrence is then the last
    /// of the path.
    fn advance(&mut self, frame: &mut Frame<'ir>) -> Option<(&'ir ProductDefinition, Shown<'ir>)> {
        while let Some(id) = frame.definition.occurrences.get(frame.read) {
            frame.read += 1;
            if frame
                .shown
                .listed
                .is_some_and(|listed| !listed.contains(id))
            {
                continue;
            }
            let Some(stored) = self.resolver.record(id) else {
                continue;
            };
            let level = Level::new(&self.levels, Some(frame.definition), stored, &frame.below);
            self.levels.push(level);
            self.ids.push(id);
            let (occurrence, below) = self.occurrence(stored);
            frame.occurrences.push(occurrence);
            if below.is_some() {
                return below;
            }
            self.levels.pop();
            self.ids.pop();
        }
        None
    }

    /// The entry of `frame`, whose occurrences are read.
    fn close(&mut self, frame: Frame<'ir>) -> usize {
        self.owners.pop();
        self.open.remove(&frame.definition.id);
        let bodies = Standing::new(frame.shown.bodies, frame.unsettled);
        let occurrences = frame.occurrences.iter().map(|occurrence| {
            let state = occurrence.state.or_as_held();
            let lanes = match state.placement {
                Placement::Unstated => None,
                Placement::At(placement) => {
                    let rows = placement.affine_rows();
                    Some(std::array::from_fn(|at| rows[at / 4][at % 4].to_bits()))
                }
            };
            (
                &occurrence.stored.id,
                occurrence.state.reason(),
                state.prototype,
                lanes,
                [state.visible, state.grounded, state.flexible],
                state.shows,
            )
        });
        let content = (&frame.definition.id, bodies, occurrences.collect());
        let entries = &mut self.entries;
        let entry = *self.known.entry(content).or_insert_with(|| {
            entries.push(CurrentDefinition {
                stored: frame.definition,
                bodies,
                occurrences: frame.occurrences,
            });
            entries.len() - 1
        });
        if let Some(context) = frame.context {
            self.entered.insert(context, entry);
        }
        entry
    }

    /// The last instance of the path, whose record is `stored`, and the
    /// definition that it shows. Until that definition has an entry, the
    /// instance shows none.
    fn occurrence(
        &self,
        stored: &'ir Occurrence,
    ) -> (
        CurrentOccurrence<'ir>,
        Option<(&'ir ProductDefinition, Shown<'ir>)>,
    ) {
        let at = self.levels.len() - 1;
        let level = &self.levels[at];
        let prototype = level.prototype;
        let state = self.resolver.resolve_level(&self.levels, &self.ids, at);
        let absence = self
            .presence
            .absence_of(&stored.id, prototype, state.suppressed)
            .filter(|_| !self.through_absent);
        let definition = self.definitions.get(prototype).copied();
        let (shows, below) = match (absence, definition) {
            (Some(absence), _) => (Shows::Nothing(absence), None),
            (None, None) => (Shows::Unheld, None),
            (None, Some(_)) if self.open.contains(prototype) => (Shows::Cyclic, None),
            (None, Some(definition)) => (Shows::Unheld, Some((definition, self.shown(definition)))),
        };
        let current = OccurrenceState {
            placement: state.transform.map_or(Placement::Unstated, Placement::At),
            visible: state.visible,
            grounded: level.design_state(|entry| entry.grounded, |own| own.grounded),
            flexible: level.design_state(|entry| entry.flexible, |own| own.flexible),
            prototype,
            shows,
        };
        let occurrence = CurrentOccurrence {
            stored,
            state: Standing::new(current, level.unsettled),
        };
        (occurrence, below)
    }

    /// The part of `definition` that the last instance shows: the bodies that
    /// a definition above it lists for its path, else those that its
    /// representation lists, else all.
    fn shown(&self, definition: &'ir ProductDefinition) -> Shown<'ir> {
        let listed = self
            .representation()
            .or(definition.default_representation.as_ref())
            .and_then(|shown| match shown {
                RepresentationRef::Full => None,
                RepresentationRef::Named(name) => {
                    let mut named = definition.representations.iter().flatten();
                    named.find(|held| &held.name == name)
                }
            })
            .and_then(|held| match &held.content {
                Some(RepresentationContent::Listed(content)) => Some(content),
                _ => None,
            });
        Shown {
            definition: &definition.id,
            bodies: self
                .instance_bodies()
                .or(listed.map(|content| content.bodies.as_slice()))
                .unwrap_or(&definition.bodies),
            listed: listed.map(|content| content.occurrences.as_slice()),
        }
    }

    fn representation(&self) -> Option<&'ir RepresentationRef> {
        let (level, above) = self.levels.split_last()?;
        let nested = above.iter().enumerate().find_map(|(depth, holder)| {
            holder
                .nested()
                .filter(|entry| entry.path.names(self.ids[depth + 1..].iter().copied()))
                .find_map(|entry| entry.representation.as_ref())
        });
        nested.or_else(|| {
            self.ir.shown_of(
                level.prototype,
                &level.arrangements,
                &configured_statements(&level.chain, level.record),
                level.record,
            )
        })
    }

    fn instance_bodies(&self) -> Option<&'ir [BodyId]> {
        self.owners.iter().enumerate().find_map(|(depth, owner)| {
            let mut listed = (*owner)?.instance_bodies.iter();
            listed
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
        let listed = self.owners.iter().enumerate().any(|(depth, owner)| {
            let mut listed = owner.iter().flat_map(|owner| &owner.instance_bodies);
            listed.any(|held| leads(&held.occurrence, depth))
        });
        let stated = |(at, level): (usize, &Level<'ir>)| {
            let arranged = || {
                level
                    .arrangements
                    .iter()
                    .flat_map(|arrangement| &arrangement.nested)
            };
            level.nested().any(|entry| leads(&entry.path, at + 1))
                || (level.start)
                    .is_some_and(|start| arranged().any(|entry| leads(&entry.path, start)))
        };
        // An occurrence below that has another scope has its poses there.
        let posed = |level: &Level<'ir>| {
            let (scope, start) = (level.scope?, level.start?);
            Some(self.resolver.poses_below(scope, &self.ids[start..]))
        };
        listed
            || self.levels.iter().enumerate().any(stated)
            || self.levels.last().and_then(posed) == Some(true)
    }
}
