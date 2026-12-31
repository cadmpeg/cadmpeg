// SPDX-License-Identifier: Apache-2.0
//! The product graph of a document in which each instance that shows its own
//! bodies or nested placements is an occurrence of a definition of its own
//! (CADIR v11 §9.4).

use std::borrow::Cow;
use std::cell::OnceCell;
use std::collections::{BTreeMap, HashMap, HashSet};

use crate::design::selection::{OccurrencePath, StepRef};
use crate::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use crate::products::{Occurrence, ProductDefinition, Storage};
use crate::tessellation::Meshed;
use crate::transform::Transform;
use crate::CadIr;
use cadmpeg_core::graph::{dependency_order, Descent};

/// The definitions and occurrences of a document with each nested override
/// stated as a definition of its own.
#[derive(Debug, Clone)]
pub struct ProductGraph<'a> {
    /// The definitions, those of the variants last.
    pub definitions: Vec<Cow<'a, ProductDefinition>>,
    /// The occurrences, the copies of the variants last.
    pub occurrences: Vec<Cow<'a, Occurrence>>,
    /// For each variant, the definition it was copied from.
    pub shared_products: HashMap<ProductDefinitionId, ProductDefinitionId>,
    /// Each variant with the path of the instance it stands for.
    pub split: Vec<(ProductDefinitionId, String)>,
    /// The override paths that name no instance.
    pub unresolved: Vec<String>,
    /// The definitions that nothing places, each with its bodies that no kept definition shows.
    pub omitted: Vec<(ProductDefinitionId, Vec<BodyId>)>,
    /// The suppressed occurrences left out.
    pub suppressed: Vec<OccurrenceId>,
    /// The rolled-back occurrences left out.
    pub rolled_back: Vec<OccurrenceId>,
    /// The definitions left out because of suppression alone.
    pub suppressed_definitions: HashSet<ProductDefinitionId>,
    /// The occurrences that place a definition inside itself.
    pub cyclic_occurrences: Vec<OccurrenceId>,
    /// The hidden instances whose definition needs no variant.
    pub metadata: Vec<String>,
}

#[derive(Default)]
struct Instance {
    bodies: Option<Vec<BodyId>>,
    placement: Option<Transform>,
    suppressed: Option<bool>,
    visible: Option<bool>,
    nested: BTreeMap<OccurrenceId, Instance>,
}

impl Instance {
    fn at(&mut self, path: &[OccurrenceId]) -> &mut Self {
        path.iter().fold(self, |instance, occurrence| {
            instance.nested.entry(occurrence.clone()).or_default()
        })
    }
}

/// State each nested override of `ir` as a definition of its own. The second
/// value names, for each occurrence in order, the occurrence of `ir` that it
/// is or copies.
#[must_use]
pub fn expand(ir: &CadIr) -> (ProductGraph<'_>, Vec<OccurrenceId>) {
    let graph = ProductGraph {
        definitions: ir
            .model
            .product_definitions
            .iter()
            .map(Cow::Borrowed)
            .collect(),
        occurrences: ir.model.occurrences.iter().map(Cow::Borrowed).collect(),
        shared_products: HashMap::new(),
        split: Vec::new(),
        unresolved: Vec::new(),
        omitted: Vec::new(),
        suppressed: Vec::new(),
        rolled_back: Vec::new(),
        suppressed_definitions: HashSet::new(),
        cyclic_occurrences: Vec::new(),
        metadata: Vec::new(),
    };
    let mut lowering = Lowering {
        by_origin: graph.definitions.iter().map(|_| OnceCell::new()).collect(),
        definition_index: index(&graph.definitions, |definition| &definition.id),
        occurrence_index: index(&graph.occurrences, |occurrence| &occurrence.id),
        origins: ir
            .model
            .occurrences
            .iter()
            .map(|occurrence| occurrence.id.clone())
            .collect(),
        graph,
    };
    let document = Document::new(ir);
    let (ordered, cyclic_occurrences) = placement_order(ir);
    lowering.graph.cyclic_occurrences = cyclic_occurrences;
    for definition in ordered {
        let mut root = Instance::default();
        for instance in &definition.instance_bodies {
            match document.resolve(&definition.id, &instance.occurrence) {
                Some(path) => root.at(&path).bodies = Some(instance.bodies.clone()),
                None => lowering
                    .graph
                    .unresolved
                    .push(display(&definition.id, &instance.occurrence)),
            }
        }
        for occurrence in definition
            .occurrences
            .iter()
            .filter_map(|id| document.occurrences.get(id).copied())
        {
            for nested in &occurrence.overrides {
                if nested.transform.is_none()
                    && nested.suppressed.is_none()
                    && nested.visible.is_none()
                {
                    continue;
                }
                match document.resolve(&occurrence.prototype, &nested.path) {
                    Some(path) => {
                        let instance = root.at(std::slice::from_ref(&occurrence.id)).at(&path);
                        if let Some(value) = nested.transform {
                            instance.placement = Some(value);
                        }
                        if let Some(value) = nested.suppressed {
                            instance.suppressed = Some(value);
                        }
                        if let Some(value) = nested.visible {
                            instance.visible = Some(value);
                        }
                    }
                    None => lowering
                        .graph
                        .unresolved
                        .push(display(&definition.id, &nested.path)),
                }
            }
        }
        let Some(&owner) = lowering.definition_index.get(&definition.id) else {
            continue;
        };
        for (occurrence, instance) in root.nested {
            lowering.apply(owner, &occurrence, instance, definition.id.as_str());
        }
    }
    (lowering.graph, lowering.origins)
}

/// `ir` with its nested overrides stated as definitions of their own, for a
/// format whose instance states a placement and nothing inside its definition.
/// `None` where `ir` states no nested override, and where one cannot be stated
/// this way: a path names no instance, a definition places itself, or a
/// variant would need a second copy of bodies or meshes.
#[must_use]
pub fn without_nested_overrides(ir: &CadIr) -> Option<CadIr> {
    if ir
        .model
        .occurrences
        .iter()
        .all(|occurrence| occurrence.overrides.is_empty())
    {
        return None;
    }
    let (mut graph, _) = expand(ir);
    let meshed: HashSet<_> = ir
        .model
        .tessellations
        .iter()
        .filter_map(|mesh| match &mesh.of {
            Meshed::Definition { definition, .. } => Some(definition),
            _ => None,
        })
        .collect();
    let copies_shape = graph.definitions.iter().any(|definition| {
        graph
            .shared_products
            .get(&definition.id)
            .is_some_and(|base| !definition.bodies.is_empty() || meshed.contains(base))
    });
    if copies_shape || !graph.unresolved.is_empty() || !graph.cyclic_occurrences.is_empty() {
        return None;
    }
    graph.prune(ir);
    let mut expanded = ir.clone();
    expanded.model.product_definitions =
        graph.definitions.into_iter().map(Cow::into_owned).collect();
    expanded.model.occurrences = graph
        .occurrences
        .into_iter()
        .map(|occurrence| {
            let mut occurrence = occurrence.into_owned();
            occurrence.overrides.clear();
            occurrence
        })
        .collect();
    Some(expanded)
}

impl ProductGraph<'_> {
    /// The definitions that `ir` places and that no kept occurrence does.
    #[must_use]
    pub fn dropped_definitions(&self, ir: &CadIr) -> HashSet<ProductDefinitionId> {
        let graph = self;
        let mut placed = ir
            .model
            .occurrences
            .iter()
            .map(|occurrence| &occurrence.prototype)
            .collect::<HashSet<_>>();
        placed.extend(graph.shared_products.keys());
        let mut owners = HashMap::<&OccurrenceId, &ProductDefinitionId>::new();
        for definition in &graph.definitions {
            for occurrence in &definition.occurrences {
                owners.entry(occurrence).or_insert(&definition.id);
            }
        }
        let mut incoming = HashMap::new();
        let mut children = HashMap::<_, Vec<_>>::new();
        for occurrence in &graph.occurrences {
            *incoming.entry(&occurrence.prototype).or_insert(0usize) += 1;
            if let Some(&owner) = owners.get(&occurrence.id) {
                children
                    .entry(owner)
                    .or_default()
                    .push(&occurrence.prototype);
            }
        }
        let mut pending: Vec<_> = graph
            .definitions
            .iter()
            .map(|definition| &definition.id)
            .filter(|id| placed.contains(id) && !incoming.contains_key(id))
            .collect();
        let mut dropped = HashSet::<ProductDefinitionId>::new();
        while let Some(id) = pending.pop() {
            if !dropped.insert(id.clone()) {
                continue;
            }
            for child in children.remove(id).unwrap_or_default() {
                let Some(count) = incoming.get_mut(child) else {
                    continue;
                };
                *count -= 1;
                if *count == 0 && placed.contains(child) {
                    pending.push(child);
                }
            }
        }
        dropped
    }

    /// Leave out the dropped definitions and their occurrences.
    pub fn prune(&mut self, ir: &CadIr) {
        let dropped = self.dropped_definitions(ir);
        let graph = self;
        if dropped.is_empty() {
            return;
        }
        let owned_occurrences = graph
            .definitions
            .iter()
            .filter(|definition| dropped.contains(&definition.id))
            .flat_map(|definition| definition.occurrences.iter().cloned())
            .collect::<HashSet<_>>();
        graph
            .occurrences
            .retain(|occurrence| !owned_occurrences.contains(&occurrence.id));
        let (omitted, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut graph.definitions)
            .into_iter()
            .partition(|definition| dropped.contains(&definition.id));
        let shown = kept
            .iter()
            .flat_map(|definition| definition.bodies.iter())
            .collect::<HashSet<_>>();
        graph.omitted = omitted
            .iter()
            .map(|definition| {
                let bodies = definition
                    .bodies
                    .iter()
                    .filter(|body| !shown.contains(body))
                    .cloned()
                    .collect();
                (definition.id.clone(), bodies)
            })
            .collect();
        graph.definitions = kept;
    }
}

struct Lowering<'a> {
    by_origin: Vec<OnceCell<HashMap<OccurrenceId, usize>>>,
    graph: ProductGraph<'a>,
    definition_index: HashMap<ProductDefinitionId, usize>,
    occurrence_index: HashMap<OccurrenceId, usize>,
    origins: Vec<OccurrenceId>,
}

impl Lowering<'_> {
    fn target(&self, owner: usize, step: &OccurrenceId) -> Option<usize> {
        self.by_origin[owner]
            .get_or_init(|| {
                let mut targets = HashMap::new();
                for id in &self.graph.definitions[owner].occurrences {
                    if let Some(&index) = self.occurrence_index.get(id) {
                        targets.entry(self.origins[index].clone()).or_insert(index);
                    }
                }
                targets
            })
            .get(step)
            .copied()
    }
    fn apply(&mut self, owner: usize, step: &OccurrenceId, instance: Instance, prefix: &str) {
        let path = format!("{prefix}/{}", step.as_str());
        let Some(target) = self.target(owner, step) else {
            self.graph.unresolved.push(path);
            return;
        };
        let prototype = self.graph.occurrences[target].prototype.clone();
        let variant = if self.needs_variant(&prototype, &instance) {
            let Some(variant) = self.split(&prototype, instance.bodies) else {
                self.graph.unresolved.push(path);
                return;
            };
            Some(variant)
        } else {
            None
        };
        if let Some(transform) = instance.placement {
            self.graph.occurrences[target].to_mut().transform = Some(transform);
        }
        if let Some(suppressed) = instance.suppressed {
            self.graph.occurrences[target].to_mut().suppressed = Some(suppressed);
        }
        if let Some(visible) = instance.visible {
            self.graph.occurrences[target].to_mut().visible = Some(visible);
        }
        let Some(variant) = variant else {
            for (nested, value) in &instance.nested {
                self.note_metadata(nested, value, &path);
            }
            return;
        };
        let variant_id = self.graph.definitions[variant].id.clone();
        self.graph.occurrences[target].to_mut().prototype = variant_id.clone();
        self.graph.split.push((variant_id, path.clone()));
        for (nested, instance) in instance.nested {
            self.apply(variant, &nested, instance, &path);
        }
    }

    fn needs_variant(&self, prototype: &ProductDefinitionId, instance: &Instance) -> bool {
        let Some(&position) = self.definition_index.get(prototype) else {
            return !instance.nested.is_empty() || instance.bodies.is_some();
        };
        if instance.bodies.is_some() {
            return true;
        }
        instance.nested.iter().any(|(id, nested)| {
            let Some(occurrence) = self
                .target(position, id)
                .map(|index| &self.graph.occurrences[index])
            else {
                return true;
            };
            nested
                .placement
                .is_some_and(|value| value != occurrence.transform.unwrap_or_default())
                || nested
                    .suppressed
                    .is_some_and(|value| value != occurrence.suppressed.unwrap_or(false))
                || self.needs_variant(&occurrence.prototype, nested)
        })
    }

    fn note_metadata(&mut self, id: &OccurrenceId, instance: &Instance, prefix: &str) {
        let path = format!("{prefix}/{}", id.as_str());
        if instance.visible == Some(false) {
            self.graph.metadata.push(path.clone());
        }
        for (child, nested) in &instance.nested {
            self.note_metadata(child, nested, &path);
        }
    }

    fn split(
        &mut self,
        prototype: &ProductDefinitionId,
        bodies: Option<Vec<BodyId>>,
    ) -> Option<usize> {
        let base = *self.definition_index.get(prototype)?;
        let ordinal = self.graph.shared_products.len() + 1;
        let tail = format!("-instance{ordinal}");
        let mut variant = self.graph.definitions[base].clone().into_owned();
        variant.id = ProductDefinitionId::mint(format!("{}{tail}", prototype.as_str())).ok()?;
        variant.storage = Storage::Embedded;
        variant.instance_bodies.clear();
        if let Some(bodies) = bodies {
            variant.bodies = bodies;
        }
        let mut copies = Vec::with_capacity(variant.occurrences.len());
        for id in &variant.occurrences {
            let source = *self.occurrence_index.get(id)?;
            let mut copy = self.graph.occurrences[source].clone().into_owned();
            copy.id = OccurrenceId::mint(format!("{}{tail}", id.as_str())).ok()?;
            copy.overrides.clear();
            copies.push((copy, self.origins[source].clone()));
        }
        variant.occurrences = copies.iter().map(|(copy, _)| copy.id.clone()).collect();
        for (copy, origin) in copies {
            if self
                .occurrence_index
                .insert(copy.id.clone(), self.graph.occurrences.len())
                .is_some()
            {
                for cache in &mut self.by_origin {
                    cache.take();
                }
            }
            self.graph.occurrences.push(Cow::Owned(copy));
            self.origins.push(origin);
        }
        let product = self
            .graph
            .shared_products
            .get(prototype)
            .cloned()
            .unwrap_or_else(|| prototype.clone());
        self.graph
            .shared_products
            .insert(variant.id.clone(), product);
        self.definition_index
            .insert(variant.id.clone(), self.graph.definitions.len());
        self.graph.definitions.push(Cow::Owned(variant));
        self.by_origin.push(OnceCell::new());
        Some(self.graph.definitions.len() - 1)
    }
}

fn index<T, K: Clone + Eq + std::hash::Hash>(
    items: &[Cow<'_, T>],
    key: impl Fn(&T) -> &K,
) -> HashMap<K, usize>
where
    T: Clone,
{
    items
        .iter()
        .enumerate()
        .map(|(position, item)| (key(item).clone(), position))
        .collect()
}

fn placement_order(ir: &CadIr) -> (Vec<&ProductDefinition>, Vec<OccurrenceId>) {
    let definitions = ir
        .model
        .product_definitions
        .iter()
        .enumerate()
        .map(|(index, definition)| (&definition.id, index))
        .collect::<HashMap<_, _>>();
    let prototypes = ir
        .model
        .occurrences
        .iter()
        .map(|occurrence| (&occurrence.id, &occurrence.prototype))
        .collect::<HashMap<_, _>>();
    let placed: Vec<Vec<(&OccurrenceId, usize)>> = ir
        .model
        .product_definitions
        .iter()
        .map(|definition| {
            definition
                .occurrences
                .iter()
                .filter_map(|id| {
                    let child = *definitions.get(prototypes.get(id)?)?;
                    Some((id, child))
                })
                .collect()
        })
        .collect();
    let mut cyclic_occs = HashSet::new();
    let mut walk = Descent::new(u64::MAX);
    for start in 0..placed.len() {
        walk.start(start);
        while let Some((at, edge)) = walk.next_edge(|at: usize| placed[at].len()) {
            let (occ_id, proto) = placed[at][edge];
            if walk.enter(proto).is_err() {
                cyclic_occs.insert(occ_id);
            }
        }
    }
    let order = dependency_order(
        placed.len(),
        |at| {
            placed[at]
                .iter()
                .filter(|(occ_id, _)| !cyclic_occs.contains(occ_id))
                .map(|(_, proto)| *proto)
        },
        |at| at,
    )
    .into_iter()
    .map(|at| &ir.model.product_definitions[at])
    .collect();
    let mut cyclic: Vec<OccurrenceId> = cyclic_occs.into_iter().cloned().collect();
    cyclic.sort();
    (order, cyclic)
}

struct Document<'a> {
    definitions: HashMap<&'a ProductDefinitionId, HashSet<&'a OccurrenceId>>,
    occurrences: HashMap<&'a OccurrenceId, &'a Occurrence>,
}

impl<'a> Document<'a> {
    fn new(ir: &'a CadIr) -> Self {
        Self {
            definitions: ir
                .model
                .product_definitions
                .iter()
                .map(|definition| (&definition.id, definition.occurrences.iter().collect()))
                .collect(),
            occurrences: ir
                .model
                .occurrences
                .iter()
                .map(|occurrence| (&occurrence.id, occurrence))
                .collect(),
        }
    }

    fn resolve(
        &self,
        owner: &'a ProductDefinitionId,
        path: &OccurrencePath,
    ) -> Option<Vec<OccurrenceId>> {
        if path.0.is_empty() {
            return None;
        }
        let mut current = owner;
        path.0
            .iter()
            .map(|step| {
                if step.configuration.is_some() {
                    return None;
                }
                let StepRef::Occurrence(id) = &step.occurrence else {
                    return None;
                };
                if !self.definitions.get(current)?.contains(id) {
                    return None;
                }
                current = &self.occurrences.get(id)?.prototype;
                Some(id.clone())
            })
            .collect()
    }
}

fn display(owner: &ProductDefinitionId, path: &OccurrencePath) -> String {
    std::iter::once(owner.as_str().to_owned())
        .chain(path.0.iter().map(|step| match &step.occurrence {
            StepRef::Occurrence(id) => id.as_str().to_owned(),
            StepRef::Native(name) => format!("{:?}", name.value),
        }))
        .collect::<Vec<_>>()
        .join("/")
}
