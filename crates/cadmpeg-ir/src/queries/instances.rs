// SPDX-License-Identifier: Apache-2.0
//! The product graph of a document in which each instance that shows its own
//! bodies or nested placements is an occurrence of a definition of its own
//! (CADIR v11 §9.4).

use std::borrow::Cow;
use std::cell::OnceCell;
use std::collections::{BTreeMap, HashMap, HashSet};

use crate::appearance::AppearanceTarget;
use crate::design::nested_override::NestedOverride;
use crate::design::selection::{OccurrencePath, PathStep, StepRef};
use crate::ids::{AppearanceBindingId, BodyId, OccurrenceId, ProductDefinitionId, TessellationId};
use crate::pmi::PmiTarget;
use crate::presentation::PresentationItem;
use crate::products::{first_listing, Occurrence, ProductDefinition, Storage};
use crate::queries::effective::holding_body;
use crate::references::InstanceTarget;
use crate::tessellation::Meshed;
use crate::topology::Topology;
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
    lower(ir, Hidden::Stated)
}

/// What a use that only shows or hides something inside it is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Hidden {
    /// A statement about that use, listed in [`ProductGraph::metadata`].
    Stated,
    /// A definition of its own, for a format that states nothing about a use.
    Splits,
}

fn lower(ir: &CadIr, hidden: Hidden) -> (ProductGraph<'_>, Vec<OccurrenceId>) {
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
        hidden,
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
/// Each body and mesh that more than one of those definitions shows goes to
/// one definition that they all place, and the appearances, layers and
/// annotations of a copied definition or occurrence name its copies too. A
/// selected representation stays an override. `None` where `ir` states no
/// nested override, where a path names no instance, and where a definition
/// places itself.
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
    let (mut graph, origins) = lower(ir, Hidden::Splits);
    if !graph.unresolved.is_empty() || !graph.cyclic_occurrences.is_empty() {
        return None;
    }
    let origins: HashMap<OccurrenceId, OccurrenceId> = graph
        .occurrences
        .iter()
        .map(|occurrence| occurrence.id.clone())
        .zip(origins)
        .collect();
    graph.prune(ir);
    let sources: HashMap<_, _> = ir
        .model
        .occurrences
        .iter()
        .map(|occurrence| (&occurrence.id, occurrence))
        .collect();
    let mut expanded = ir.clone();
    expanded.model.product_definitions = graph
        .definitions
        .into_iter()
        .map(|definition| {
            let mut definition = definition.into_owned();
            definition.instance_bodies.clear();
            definition
        })
        .collect();
    expanded.model.occurrences = graph
        .occurrences
        .into_iter()
        .map(|occurrence| {
            let mut occurrence = occurrence.into_owned();
            occurrence.overrides = origins
                .get(&occurrence.id)
                .and_then(|origin| sources.get(origin))
                .into_iter()
                .flat_map(|source| &source.overrides)
                .filter(|nested| nested.representation.is_some())
                .map(|nested| NestedOverride {
                    transform: None,
                    suppressed: None,
                    visible: None,
                    ..nested.clone()
                })
                .collect();
            occurrence
        })
        .collect();
    let mut products = graph.shared_products;
    share_shapes(&mut expanded, &mut products)?;
    keep_unshown_bodies(ir, &mut expanded, &graph.omitted);
    name_copies(&mut expanded, &origins, &products)?;
    expanded.finalize();
    Some(expanded)
}

/// Give each body and definition mesh that several copies of one definition
/// show to one definition that each of them places. `products` names the
/// definition that each copy is of, and gains the definitions made here.
fn share_shapes(
    ir: &mut CadIr,
    products: &mut HashMap<ProductDefinitionId, ProductDefinitionId>,
) -> Option<()> {
    let mut families: BTreeMap<ProductDefinitionId, Vec<usize>> = products
        .values()
        .map(|base| (base.clone(), Vec::new()))
        .collect();
    for (position, definition) in ir.model.product_definitions.iter().enumerate() {
        let base = products.get(&definition.id).unwrap_or(&definition.id);
        if let Some(family) = families.get_mut(base) {
            family.push(position);
        }
    }
    for (base, family) in families {
        let mut shown = Vec::<(BodyId, Vec<usize>)>::new();
        let mut positions = HashMap::new();
        for &member in &family {
            for body in &ir.model.product_definitions[member].bodies {
                let at = *positions.entry(body.clone()).or_insert_with(|| {
                    shown.push((body.clone(), Vec::new()));
                    shown.len() - 1
                });
                shown[at].1.push(member);
            }
        }
        let meshed = ir.model.tessellations.iter().any(
            |mesh| matches!(&mesh.of, Meshed::Definition { definition, .. } if *definition == base),
        );
        let mut groups = Vec::<(Vec<usize>, Vec<BodyId>, bool)>::new();
        if meshed && !family.is_empty() {
            groups.push((family.clone(), Vec::new(), true));
        }
        for (body, members) in shown {
            match groups.iter_mut().find(|group| group.0 == members) {
                Some(group) => group.1.push(body),
                None => groups.push((members, vec![body], false)),
            }
        }
        for (ordinal, (members, bodies, meshed)) in groups.into_iter().enumerate() {
            let owner = if let [member] = members[..] {
                ir.model.product_definitions[member].id.clone()
            } else {
                let tail = format!("-shape{}", ordinal + 1);
                let mut shape = ir.model.product_definitions[members[0]].clone();
                shape.id = ProductDefinitionId::mint(format!("{}{tail}", base.as_str())).ok()?;
                shape.storage = Storage::Embedded;
                shape.occurrences.clear();
                shape.instance_bodies.clear();
                shape.bodies.clone_from(&bodies);
                for &member in &members {
                    let definition = &mut ir.model.product_definitions[member];
                    definition.bodies.retain(|body| !bodies.contains(body));
                    let id =
                        OccurrenceId::mint(format!("{}{tail}-use", definition.id.as_str())).ok()?;
                    definition.occurrences.push(id.clone());
                    ir.model.occurrences.push(Occurrence::new(
                        id,
                        shape.id.clone(),
                        Some(Transform::identity()),
                    ));
                }
                products.insert(shape.id.clone(), base.clone());
                let id = shape.id.clone();
                ir.model.product_definitions.push(shape);
                id
            };
            if meshed {
                for mesh in &mut ir.model.tessellations {
                    if let Meshed::Definition { definition, .. } = &mut mesh.of {
                        if *definition == base {
                            definition.clone_from(&owner);
                        }
                    }
                }
            }
        }
    }
    Some(())
}

/// Keep each definition of `ir` whose bodies no instance shows, as a hidden
/// holder of those bodies.
fn keep_unshown_bodies(
    ir: &CadIr,
    expanded: &mut CadIr,
    omitted: &[(ProductDefinitionId, Vec<BodyId>)],
) {
    for (id, bodies) in omitted.iter().filter(|(_, bodies)| !bodies.is_empty()) {
        let Some(source) = ir
            .model
            .product_definitions
            .iter()
            .find(|definition| definition.id == *id)
        else {
            continue;
        };
        let mut holder = source.clone();
        holder.bodies.clone_from(bodies);
        holder.occurrences.clear();
        holder.instance_bodies.clear();
        expanded.model.product_definitions.push(holder);
        for body in &mut expanded.geometry.bodies {
            if bodies.contains(&body.id) {
                body.visible = Some(false);
            }
        }
    }
}

/// The copies of each definition and occurrence of the source, and what the
/// definitions of the expanded document place and show.
struct Copies<'a> {
    definitions: HashMap<ProductDefinitionId, Vec<ProductDefinitionId>>,
    occurrences: HashMap<OccurrenceId, Vec<OccurrenceId>>,
    /// The occurrence of the source that each copied occurrence stands for.
    origins: &'a HashMap<OccurrenceId, OccurrenceId>,
    /// The occurrences that each definition places.
    places: HashMap<ProductDefinitionId, Vec<OccurrenceId>>,
    /// The definition that each occurrence places.
    prototypes: HashMap<OccurrenceId, ProductDefinitionId>,
    /// The bodies that each definition shows.
    bodies: HashMap<ProductDefinitionId, HashSet<BodyId>>,
    /// The definition of each definition mesh.
    meshes: HashMap<TessellationId, ProductDefinitionId>,
    topology: &'a Topology,
}

impl Copies<'_> {
    /// `steps` as they lead from `definition` in the expanded document, and
    /// the definition they reach. `None` where a step names nothing there.
    fn walk(
        &self,
        definition: &ProductDefinitionId,
        steps: &[PathStep],
    ) -> Option<(Vec<PathStep>, ProductDefinitionId)> {
        let mut current = definition.clone();
        let mut walked = Vec::new();
        for step in steps {
            let StepRef::Occurrence(named) = &step.occurrence else {
                walked.extend_from_slice(&steps[walked.len()..]);
                break;
            };
            let id = (self.places.get(&current)?.iter())
                .find(|id| self.origins.get(*id).unwrap_or(id) == named)?;
            current = self.prototypes.get(id)?.clone();
            walked.push(PathStep {
                occurrence: StepRef::Occurrence(id.clone()),
                ..step.clone()
            });
        }
        Some((walked, current))
    }

    /// Each path of the expanded document that `path` stands for, and the
    /// definition it reaches.
    fn paths(&self, path: &OccurrencePath) -> Vec<(Vec<PathStep>, ProductDefinitionId)> {
        let Some((first, rest)) = path.0.split_first() else {
            return Vec::new();
        };
        let StepRef::Occurrence(named) = &first.occurrence else {
            return Vec::new();
        };
        (self.occurrences.get(named).into_iter().flatten())
            .filter_map(|id| {
                let (mut walked, reached) = self.walk(self.prototypes.get(id)?, rest)?;
                let first = PathStep {
                    occurrence: StepRef::Occurrence(id.clone()),
                    ..first.clone()
                };
                walked.insert(0, first);
                Some((walked, reached))
            })
            .collect()
    }

    /// The step from `definition` to the shared shape that holds `carrier`,
    /// where `definition` does not hold it itself.
    fn shape_step(
        &self,
        definition: &ProductDefinitionId,
        carrier: &AppearanceTarget,
    ) -> Option<PathStep> {
        let body = holding_body(self.topology, carrier);
        let mesh = match carrier {
            AppearanceTarget::Tessellation(id)
            | AppearanceTarget::TriangleGroup {
                tessellation: id, ..
            } => self.meshes.get(id),
            _ => None,
        };
        let holds = |definition: &ProductDefinitionId| {
            mesh == Some(definition)
                || body.as_ref().is_some_and(|body| {
                    (self.bodies.get(definition)).is_some_and(|bodies| bodies.contains(body))
                })
        };
        if holds(definition) {
            return None;
        }
        (self.places.get(definition)?.iter())
            .filter(|id| !self.origins.contains_key(*id))
            .find(|id| self.prototypes.get(*id).is_some_and(holds))
            .map(|id| PathStep::new(StepRef::Occurrence(id.clone())))
    }

    /// What stands for `target` in the expanded document. `carrier` names the
    /// geometry that an entity is.
    fn of<E: Clone>(
        &self,
        target: &InstanceTarget<E>,
        entities: impl Fn(&Self, &E) -> Option<Vec<E>>,
        carrier: impl Fn(&E) -> Option<AppearanceTarget>,
    ) -> Vec<InstanceTarget<E>> {
        let Some(path) = &target.path else {
            let Some(copies) = entities(self, &target.entity) else {
                return vec![target.clone()];
            };
            return copies
                .into_iter()
                .map(|entity| InstanceTarget {
                    entity,
                    ..target.clone()
                })
                .collect();
        };
        let mut found = Vec::new();
        for (mut steps, reached) in self.paths(path) {
            if let Some(step) =
                carrier(&target.entity).and_then(|carrier| self.shape_step(&reached, &carrier))
            {
                steps.push(step);
            }
            // The copy of a targeted occurrence is the one that the reached
            // definition places.
            let mut entities: Vec<E> = (entities(self, &target.entity).into_iter().flatten())
                .filter(|entity| {
                    matches!(carrier(entity), Some(AppearanceTarget::Occurrence(id))
                        if self.places.get(&reached).is_some_and(|ids| ids.contains(&id)))
                })
                .collect();
            if entities.is_empty() {
                entities.push(target.entity.clone());
            }
            found.extend(entities.into_iter().map(|entity| InstanceTarget {
                entity,
                path: Some(OccurrencePath(steps.clone())),
                ..target.clone()
            }));
        }
        if found.is_empty() {
            found.push(target.clone());
        }
        found
    }

    fn appearance(&self, target: &AppearanceTarget) -> Option<Vec<AppearanceTarget>> {
        let copies = match target {
            AppearanceTarget::Definition(id) => (self.definitions.get(id)?.iter())
                .map(|id| AppearanceTarget::Definition(id.clone()))
                .collect(),
            AppearanceTarget::Occurrence(id) => (self.occurrences.get(id)?.iter())
                .map(|id| AppearanceTarget::Occurrence(id.clone()))
                .collect(),
            _ => return None,
        };
        Some(copies)
    }

    fn item(&self, target: &PresentationItem) -> Option<Vec<PresentationItem>> {
        let copies = match target {
            PresentationItem::Product { product } => (self.definitions.get(product)?.iter())
                .map(|product| PresentationItem::Product {
                    product: product.clone(),
                })
                .collect(),
            PresentationItem::Occurrence { occurrence } => (self.occurrences.get(occurrence)?)
                .iter()
                .map(|occurrence| PresentationItem::Occurrence {
                    occurrence: occurrence.clone(),
                })
                .collect(),
            _ => return None,
        };
        Some(copies)
    }

    fn annotated(&self, target: &PmiTarget) -> Option<Vec<PmiTarget>> {
        let copies = match target {
            PmiTarget::Product { product } => (self.definitions.get(product)?.iter())
                .map(|product| PmiTarget::Product {
                    product: product.clone(),
                })
                .collect(),
            PmiTarget::Occurrence { occurrence } => (self.occurrences.get(occurrence)?.iter())
                .map(|occurrence| PmiTarget::Occurrence {
                    occurrence: occurrence.clone(),
                })
                .collect(),
            _ => return None,
        };
        Some(copies)
    }
}

fn item_carrier(item: &PresentationItem) -> Option<AppearanceTarget> {
    Some(match item {
        PresentationItem::Body { body } => AppearanceTarget::Body(body.clone()),
        PresentationItem::Face { face } => AppearanceTarget::Face(face.clone()),
        PresentationItem::Edge { edge } => AppearanceTarget::Edge(edge.clone()),
        PresentationItem::Vertex { vertex } => AppearanceTarget::Vertex(vertex.clone()),
        PresentationItem::Occurrence { occurrence } => {
            AppearanceTarget::Occurrence(occurrence.clone())
        }
        _ => return None,
    })
}

fn annotated_carrier(target: &PmiTarget) -> Option<AppearanceTarget> {
    Some(match target {
        PmiTarget::Body { body } => AppearanceTarget::Body(body.clone()),
        PmiTarget::Face { face } => AppearanceTarget::Face(face.clone()),
        PmiTarget::Edge { edge } => AppearanceTarget::Edge(edge.clone()),
        PmiTarget::Vertex { vertex } => AppearanceTarget::Vertex(vertex.clone()),
        PmiTarget::Occurrence { occurrence } => AppearanceTarget::Occurrence(occurrence.clone()),
        _ => return None,
    })
}

/// Name in each appearance binding, layer and annotation the copies that
/// stand for a definition or an occurrence.
fn name_copies(
    ir: &mut CadIr,
    origins: &HashMap<OccurrenceId, OccurrenceId>,
    products: &HashMap<ProductDefinitionId, ProductDefinitionId>,
) -> Option<()> {
    let model = &ir.model;
    let mut copies = Copies {
        definitions: HashMap::new(),
        occurrences: HashMap::new(),
        origins,
        places: (model.product_definitions.iter())
            .map(|definition| (definition.id.clone(), definition.occurrences.clone()))
            .collect(),
        prototypes: (model.occurrences.iter())
            .map(|occurrence| (occurrence.id.clone(), occurrence.prototype.clone()))
            .collect(),
        bodies: (model.product_definitions.iter())
            .map(|definition| {
                let bodies = definition.bodies.iter().cloned().collect();
                (definition.id.clone(), bodies)
            })
            .collect(),
        meshes: (model.tessellations.iter())
            .filter_map(|mesh| match &mesh.of {
                Meshed::Definition { definition, .. } => {
                    Some((mesh.id.clone(), definition.clone()))
                }
                _ => None,
            })
            .collect(),
        topology: &ir.geometry,
    };
    for definition in &ir.model.product_definitions {
        let origin = products.get(&definition.id).unwrap_or(&definition.id);
        let entry = copies.definitions.entry(origin.clone()).or_default();
        entry.push(definition.id.clone());
    }
    for occurrence in &ir.model.occurrences {
        let origin = origins.get(&occurrence.id).unwrap_or(&occurrence.id);
        let entry = copies.occurrences.entry(origin.clone()).or_default();
        entry.push(occurrence.id.clone());
    }
    // Only a definition that places others orders its colour against theirs.
    let leaves: HashSet<ProductDefinitionId> = (ir.model.product_definitions.iter())
        .filter(|definition| definition.occurrences.is_empty())
        .map(|definition| definition.id.clone())
        .collect();
    let mut bindings = Vec::with_capacity(ir.model.appearance_bindings.len());
    for binding in std::mem::take(&mut ir.model.appearance_bindings) {
        let targets = copies.of(&binding.target, Copies::appearance, |target| {
            Some(target.clone())
        });
        for (ordinal, target) in targets.into_iter().enumerate() {
            let mut copy = binding.clone();
            if let AppearanceTarget::Definition(id) = &target.entity {
                if leaves.contains(id) {
                    copy.precedence = None;
                }
            }
            copy.target = target;
            if ordinal > 0 {
                let id = format!("{}-instance{ordinal}", binding.id.as_str());
                copy.id = AppearanceBindingId::mint(id).ok()?;
            }
            bindings.push(copy);
        }
    }
    ir.model.appearance_bindings = bindings;
    for layer in &mut ir.model.presentation_layers {
        layer.items = (layer.items.iter())
            .flat_map(|item| copies.of(item, Copies::item, item_carrier))
            .collect();
    }
    for annotation in &mut ir.model.pmi {
        annotation.targets = (annotation.targets.iter())
            .flat_map(|target| copies.of(target, Copies::annotated, annotated_carrier))
            .collect();
    }
    // The path of a kept override leads from the definition of its occurrence.
    for occurrence in &mut ir.model.occurrences {
        for nested in &mut occurrence.overrides {
            if let Some((steps, _)) = copies.walk(&occurrence.prototype, &nested.path.0) {
                nested.path = OccurrencePath(steps);
            }
        }
    }
    Some(())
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
        let definitions = graph.definitions.iter().map(AsRef::as_ref);
        let owners: HashMap<_, _> =
            first_listing(definitions, |definition| &definition.occurrences);
        let mut incoming = HashMap::new();
        let mut children = HashMap::<_, Vec<_>>::new();
        for occurrence in &graph.occurrences {
            *incoming.entry(&occurrence.prototype).or_insert(0usize) += 1;
            if let Some(owner) = owners.get(&occurrence.id) {
                children
                    .entry(&owner.id)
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
    hidden: Hidden,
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
                || self.hidden == Hidden::Splits
                    && nested
                        .visible
                        .is_some_and(|value| value != occurrence.visible.unwrap_or(true))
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
